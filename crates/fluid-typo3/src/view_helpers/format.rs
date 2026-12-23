//! `f:format.*` of TYPO3 (`TYPO3\CMS\Fluid\ViewHelpers\Format`).

use typo3_fluid::view_helper::ArgumentDefinitions;
use typo3_fluid::{Exception, Invocation, ViewHelper};
use typo3_php::datetime::DateTime;
use typo3_php::format::{RoundingMode, number_format, round};
use typo3_php::string::{ENT_COMPAT, ENT_NOQUOTES, ENT_QUOTES};
use typo3_php::{Key, Object, Value};

use super::{arg, arg_default, arg_required, class, request, services, string};
use crate::Result;
use crate::context::{BackendUser, Request, Services};
use crate::date::{PhpDateTime, strtotime, timezone};
use crate::php::{to_float, to_int};

/// `is_numeric()`.
fn is_numeric(value: &Value) -> bool {
    match value {
        Value::Int(_) | Value::Float(_) => true,
        Value::String(s) => typo3_php::php::is_numeric(s).is_some(),
        _ => false,
    }
}

/// `f:format.bytes`.
#[derive(Default)]
pub struct Bytes;

impl ViewHelper for Bytes {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Format\\BytesViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg(
            arguments,
            "value",
            "int|float|string",
            "The incoming data to convert, or NULL if VH children should be used",
        )?;
        arg_default(
            arguments,
            "decimals",
            "int",
            "The number of digits after the decimal point",
            0,
        )?;
        arg_default(
            arguments,
            "decimalSeparator",
            "string",
            "The decimal point character",
            ".",
        )?;
        arg_default(
            arguments,
            "thousandsSeparator",
            "string",
            "The character for grouping the thousand digits",
            ",",
        )?;
        arg(
            arguments,
            "units",
            "string",
            "comma separated list of available units, default is LocalizationUtility::translate('viewhelper.format.bytes.units', 'fluid')",
        )
    }

    fn escape_children(&self) -> Option<bool> {
        Some(false)
    }

    fn content_argument_name(&self) -> Option<&str> {
        Some("value")
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let units = this.argument("units");
        let units = if units.is_null() {
            let services = services(this)?;
            let request = request(this);
            let locale = services.locale_from_request(request.as_deref());
            typo3_localization::extbase::translate(
                &services.localization,
                "viewhelper.format.bytes.units",
                Some("fluid"),
                None,
                typo3_localization::LocaleArgument::Locale(&locale),
                crate::view_helpers::translate::typoscript_request(request.as_deref(), ""),
            )
            .map_err(crate::view_helpers::translate::localization_error)?
            .unwrap_or_default()
        } else {
            string(&units)?
        };
        let units = crate::php::trim_explode(",", &units, true);
        let value = this.render_children()?;
        let value = if is_numeric(&value) {
            to_float(&value)
        } else {
            0.0
        };
        let mut bytes = value.max(0.0);
        let pow = (if bytes != 0.0 { bytes.ln() } else { 0.0 } / 1024f64.ln()).floor();
        let pow = pow.min(units.len() as f64 - 1.0);
        bytes /= 2f64.powf(10.0 * pow);
        let decimals = to_int(&this.argument("decimals"));
        let formatted = number_format(
            round(bytes, 4 * decimals, RoundingMode::HalfUp),
            decimals,
            &crate::php::value_to_bytes(&this.argument("decimalSeparator"))?,
            &crate::php::value_to_bytes(&this.argument("thousandsSeparator"))?,
        );
        let unit = if pow >= 0.0 {
            units.get(pow as usize).cloned().unwrap_or_default()
        } else {
            String::new()
        };
        Ok(Value::from(format!(
            "{} {unit}",
            String::from_utf8_lossy(&formatted)
        )))
    }
}

/// `f:format.crop`.
#[derive(Default)]
pub struct Crop;

impl ViewHelper for Crop {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Format\\CropViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg_required(
            arguments,
            "maxCharacters",
            "int",
            "Place where to truncate the string",
        )?;
        arg_default(
            arguments,
            "append",
            "string",
            "What to append, if truncation happened",
            "&hellip;",
        )?;
        arg_default(
            arguments,
            "respectWordBoundaries",
            "bool",
            "If TRUE and division is in the middle of a word, the remains of that word is removed.",
            true,
        )?;
        arg_default(
            arguments,
            "respectHtml",
            "bool",
            "If TRUE the cropped string will respect HTML tags and entities. Technically that means, that cropHTML() is called rather than crop()",
            true,
        )
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let max = to_int(&this.argument("maxCharacters"));
        let append = string(&this.argument("append"))?;
        let word_boundaries = this.argument("respectWordBoundaries").to_bool();
        let html = this.argument("respectHtml").to_bool();
        let content = string(&this.render_children()?)?;
        Ok(Value::from(if html {
            crate::cropper::crop_html(&content, max, &append, word_boundaries)
        } else {
            crate::cropper::crop_text(&content, max, &append, word_boundaries)
        }))
    }
}

/// `f:format.currency`.
#[derive(Default)]
pub struct Currency;

impl ViewHelper for Currency {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Format\\CurrencyViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg_default(
            arguments,
            "currencySign",
            "string",
            "The currency sign, eg $ or €.",
            "",
        )?;
        arg_default(
            arguments,
            "decimalSeparator",
            "string",
            "The separator for the decimal point.",
            ",",
        )?;
        arg_default(
            arguments,
            "thousandsSeparator",
            "string",
            "The thousands separator.",
            ".",
        )?;
        arg_default(
            arguments,
            "prependCurrency",
            "bool",
            "Select if the currency sign should be prepended",
            false,
        )?;
        arg_default(
            arguments,
            "separateCurrency",
            "bool",
            "Separate the currency sign from the number by a single space, defaults to true due to backwards compatibility",
            true,
        )?;
        arg_default(arguments, "decimals", "int", "Set decimals places.", 2)?;
        arg_default(
            arguments,
            "useDash",
            "bool",
            "Use the dash instead of decimal 00",
            false,
        )
    }

    fn escape_children(&self) -> Option<bool> {
        Some(false)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let sign = crate::php::value_to_bytes(&this.argument("currencySign"))?;
        let decimal_separator = crate::php::value_to_bytes(&this.argument("decimalSeparator"))?;
        let thousands_separator = crate::php::value_to_bytes(&this.argument("thousandsSeparator"))?;
        let prepend = matches!(this.argument("prependCurrency"), Value::Bool(true));
        let separate = this.argument("separateCurrency").to_bool();
        let decimals = to_int(&this.argument("decimals"));
        let use_dash = this.argument("useDash").to_bool();
        let value = this.render_children()?;
        let float = if value.to_bool() {
            to_float(&value)
        } else {
            0.0
        };
        let mut output = number_format(float, decimals, &decimal_separator, &thousands_separator);
        if use_dash && float == float.floor() {
            if decimal_separator.is_empty() {
                return Err(Exception::new(
                    "ValueError",
                    "explode(): Argument #1 ($separator) cannot be empty",
                    0,
                ));
            }
            let first = typo3_php::string::explode(&decimal_separator, &output, i64::MAX)?
                .into_iter()
                .next()
                .unwrap_or_default();
            output = [first.as_slice(), &decimal_separator, "—".as_bytes()].concat();
        }
        if !sign.is_empty() {
            let separator: &[u8] = if separate { b" " } else { b"" };
            output = if prepend {
                [sign.as_slice(), separator, &output].concat()
            } else {
                [output.as_slice(), separator, &sign].concat()
            };
        }
        Ok(Value::String(output))
    }
}

/// `MathUtility::canBeInterpretedAsInteger()`.
fn can_be_interpreted_as_integer(value: &Value) -> bool {
    match value {
        Value::String(s) if s.is_empty() => false,
        Value::Object(_) | Value::Array(_) => false,
        Value::Int(_) => true,
        Value::Null => false,
        other => {
            let as_string = crate::php::value_to_string(other).unwrap_or_default();
            to_int(other).to_string() == as_string
        }
    }
}

/// `f:format.date`.
#[derive(Default)]
pub struct Date;

impl ViewHelper for Date {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Format\\DateViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg(
            arguments,
            "date",
            "mixed",
            "Either an object implementing DateTimeInterface or a string that is accepted by DateTime constructor",
        )?;
        arg_default(
            arguments,
            "format",
            "string",
            "Format String which is taken to format the Date/Time",
            "",
        )?;
        arg(
            arguments,
            "pattern",
            "string",
            "Format date based on unicode ICO format pattern given see https://unicode-org.github.io/icu/userguide/format_parse/datetime/#datetime-format-syntax. If both \"pattern\" and \"format\" arguments are given, pattern will be used.",
        )?;
        arg(
            arguments,
            "locale",
            "string",
            "A locale format such as \"nl-NL\" to format the date in a specific locale, if none given, uses the current locale of the current request. Only works when pattern argument is given",
        )?;
        arg(
            arguments,
            "base",
            "mixed",
            "A base time (an object implementing DateTimeInterface or a string) used if $date is a relative date specification. Defaults to current time.",
        )?;
        arg(arguments, "timezone", "string", "Timezone for the date")
    }

    fn escape_children(&self) -> Option<bool> {
        Some(false)
    }

    fn content_argument_name(&self) -> Option<&str> {
        Some("date")
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let services = services(this)?;
        let mut format = string(&this.argument("format"))?;
        let pattern = this.argument("pattern");
        let mut base = this.argument("base");
        if base.is_null() {
            base = Value::Int(services.exec_time);
        }
        if let Value::String(s) = &base {
            base = Value::String(typo3_php::string::trim(s).to_vec());
        }
        if format.is_empty() {
            format = if crate::php::php_empty(&services.configuration.ddmmyy) {
                "Y-m-d".to_string()
            } else {
                services.configuration.ddmmyy.clone()
            };
        }
        let mut date = this.render_children()?;
        if date.is_null() {
            return Ok(Value::from(""));
        }
        if let Value::String(s) = &date {
            date = Value::String(typo3_php::string::trim(s).to_vec());
        }
        if matches!(&date, Value::String(s) if s.is_empty()) {
            date = Value::Int(services.exec_time);
        }
        let zone_argument = this.argument("timezone");
        let zone = if zone_argument.to_bool() {
            let name = string(&zone_argument)?;
            Some(timezone(&name).ok_or_else(|| crate::unsupported(format!("time zone {name}")))?)
        } else {
            None
        };
        let date_time: std::rc::Rc<dyn Object> = match &date {
            Value::Object(object) if object.instance_of("DateTimeInterface") => match zone {
                Some(zone) if object.instance_of("DateTime") => {
                    object.call_method("setTimezone", vec![Value::from(zone.name())])?;
                    object.clone()
                }
                Some(zone) => {
                    let timestamp = to_int(&object.call_method("getTimestamp", Vec::new())?);
                    std::rc::Rc::new(PhpDateTime::new(timestamp, zone, true))
                }
                None => object.clone(),
            },
            _ => {
                let base_timestamp = match &base {
                    Value::Object(object) if object.instance_of("DateTimeInterface") => {
                        to_int(&object.call_method("getTimestamp", Vec::new())?)
                    }
                    other => {
                        let prefix = if can_be_interpreted_as_integer(other) {
                            "@"
                        } else {
                            ""
                        };
                        strtotime(&format!("{prefix}{}", string(other)?), services.exec_time)
                            .unwrap_or(0)
                    }
                };
                let prefix = if can_be_interpreted_as_integer(&date) {
                    "@"
                } else {
                    ""
                };
                let text = format!("{prefix}{}", string(&date)?);
                let timestamp = strtotime(&text, base_timestamp)?;
                let default_zone = timezone(&services.timezone).ok_or_else(|| {
                    crate::unsupported(format!("time zone {}", services.timezone))
                })?;
                std::rc::Rc::new(PhpDateTime::new(
                    timestamp,
                    zone.unwrap_or(default_zone),
                    false,
                ))
            }
        };
        let locale = || match this.argument("locale") {
            Value::Null => Ok(date_locale(&services, request(this).as_deref())),
            other => string(&other),
        };
        if !pattern.is_null() {
            let timestamp = to_int(&date_time.call_method("getTimestamp", Vec::new())?);
            // IntlDateFormatter uses its own time zone, not the one of the date
            let zone = timezone(&services.timezone)
                .ok_or_else(|| crate::unsupported(format!("time zone {}", services.timezone)))?;
            return Ok(Value::from(icu_format(
                &string(&pattern)?,
                DateTime::new(timestamp, zone),
                &locale()?,
            )?));
        }
        if format.contains('%') {
            let locale = locale()?;
            return Ok(Value::from(strftime(&format, &*date_time, &locale)?));
        }
        Ok(date_time.call_method("format", vec![Value::from(format)])?)
    }
}

/// `DateViewHelper::resolveLocale()`.
fn date_locale(services: &Services, request: Option<&Request>) -> String {
    if let Some(request) = request.filter(|request| request.is_frontend()) {
        return match &request.language {
            Some(language) => language.locale.name().to_string(),
            None => "en".into(),
        };
    }
    match services.backend_user.as_ref().map(BackendUser::lang) {
        Some(language) if !crate::php::php_empty(&language) => {
            typo3_localization::Locale::new(&language, None)
                .name()
                .to_string()
        }
        _ => "en".into(),
    }
}

/// `DateFormatter::format()` with "SHORTDATE" or a pattern of numeric date fields.
fn icu_format(format: &str, date: DateTime, locale: &str) -> Result<String> {
    let unsupported =
        || crate::unsupported(format!("the ICU date format \"{format}\" in {locale}"));
    let locale = if locale == "C" { "en-US" } else { locale };
    let short = short_date_pattern(locale).ok_or_else(unsupported)?;
    let pattern = match format.to_ascii_uppercase().as_str() {
        "SHORTDATE" => short,
        "FULL" | "FULLDATE" | "FULLTIME" | "LONG" | "LONGDATE" | "LONGTIME" | "MEDIUM"
        | "MEDIUMDATE" | "MEDIUMTIME" | "SHORT" | "SHORTTIME" => return Err(unsupported()),
        _ => format,
    };
    let bytes = pattern.as_bytes();
    let mut out = Vec::new();
    let mut quoted = false;
    let mut index = 0;
    while index < bytes.len() {
        let letter = bytes[index];
        let length = bytes[index..].iter().take_while(|b| **b == letter).count();
        if letter == b'\'' {
            // Two quotes are one quote, inside of a quoted text as well
            if length > 1 {
                out.push(letter);
                index += 2;
            } else {
                quoted = !quoted;
                index += 1;
            }
            continue;
        }
        if quoted || !letter.is_ascii_alphabetic() {
            out.push(letter);
            index += 1;
            continue;
        }
        let php: &[u8] = match (letter, length) {
            (b'd', 1) => b"j",
            (b'd', 2) => b"d",
            (b'M', 1) => b"n",
            (b'M', 2) => b"m",
            (b'y', 1 | 4) => b"Y",
            (b'y', 2) => b"y",
            _ => return Err(unsupported()),
        };
        out.extend(date.format(php));
        index += length;
    }
    String::from_utf8(out).map_err(|_| unsupported())
}

/// The short date pattern of a locale or its closest parent; `None` for unknown locales and
/// those with other digits than the Latin ones.
fn short_date_pattern(locale: &str) -> Option<&'static str> {
    const PATTERNS: &str = include_str!("../short_date_patterns.tsv");
    let locale = locale.replace('-', "_");
    let mut name = locale.as_str();
    loop {
        let found = PATTERNS
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .find(|(candidate, _)| *candidate == name);
        if let Some((_, pattern)) = found {
            return Some(pattern).filter(|pattern| !pattern.is_empty());
        }
        name = name.rsplit_once('_')?.0;
    }
}

/// `f:format.htmlentitiesDecode`.
#[derive(Default)]
pub struct HtmlentitiesDecode;

impl ViewHelper for HtmlentitiesDecode {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Format\\HtmlentitiesDecodeViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg(arguments, "value", "string", "string to format")?;
        arg_default(
            arguments,
            "keepQuotes",
            "bool",
            "If TRUE, single and double quotes won't be replaced (sets ENT_NOQUOTES flag).",
            false,
        )?;
        arg(
            arguments,
            "encoding",
            "string",
            "Define the encoding used when converting characters (Default: UTF-8).",
        )
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn escape_children(&self) -> Option<bool> {
        Some(false)
    }

    fn content_argument_name(&self) -> Option<&str> {
        Some("value")
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let value = this.render_children()?;
        let text = match &value {
            Value::String(s) => s.clone(),
            Value::Object(object) => match object.to_php_string() {
                Some(s) => s,
                None => return Ok(value),
            },
            _ => return Ok(value),
        };
        check_encoding(&this.argument("encoding"))?;
        let flags = if this.argument("keepQuotes").to_bool() {
            ENT_NOQUOTES
        } else {
            ENT_COMPAT
        };
        Ok(Value::String(typo3_php::entities::html_entity_decode(
            &text, flags,
        )))
    }
}

fn check_encoding(encoding: &Value) -> Result<()> {
    if encoding.is_null() {
        return Ok(());
    }
    let encoding = string(encoding)?;
    if encoding.eq_ignore_ascii_case("utf-8") || encoding.eq_ignore_ascii_case("utf8") {
        return Ok(());
    }
    Err(crate::unsupported(format!("the encoding {encoding}")))
}

/// `f:format.htmlentities`.
#[derive(Default)]
pub struct Htmlentities;

impl ViewHelper for Htmlentities {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Format\\HtmlentitiesViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg(arguments, "value", "string", "string to format")?;
        arg_default(
            arguments,
            "keepQuotes",
            "bool",
            "If TRUE, single and double quotes won't be replaced (sets ENT_NOQUOTES flag).",
            false,
        )?;
        arg(
            arguments,
            "encoding",
            "string",
            "Define the encoding used when converting characters (Default: UTF-8",
        )?;
        arg_default(
            arguments,
            "doubleEncode",
            "bool",
            "If FALSE existing html entities won't be encoded, the default is to convert everything.",
            true,
        )
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn escape_children(&self) -> Option<bool> {
        Some(false)
    }

    fn content_argument_name(&self) -> Option<&str> {
        Some("value")
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let value = this.render_children()?;
        let text = match &value {
            Value::String(s) => s.clone(),
            Value::Object(object) => match object.to_php_string() {
                Some(s) => s,
                None => return Ok(value),
            },
            _ => return Ok(value),
        };
        check_encoding(&this.argument("encoding"))?;
        let flags = if this.argument("keepQuotes").to_bool() {
            ENT_NOQUOTES
        } else {
            ENT_QUOTES
        };
        Ok(Value::String(typo3_php::entities::htmlentities(
            &text,
            flags,
            this.argument("doubleEncode").to_bool(),
        )))
    }
}

/// `f:format.html`: parseFunc of the frontend's content object renderer.
#[derive(Default)]
pub struct Html;

impl ViewHelper for Html {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Format\\HtmlViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg_default(
            arguments,
            "parseFuncTSPath",
            "string",
            "Path to the TypoScript parseFunc setup.",
            "lib.parseFunc_RTE",
        )?;
        arg(
            arguments,
            "data",
            "mixed",
            "Initialize the content object with this set of data. Either an array or object.",
        )?;
        arg(
            arguments,
            "current",
            "string",
            "Initialize the content object with this value for current property.",
        )?;
        arg(
            arguments,
            "currentValueKey",
            "string",
            "Define the value key, used to locate the current value for the content object",
        )?;
        arg_default(
            arguments,
            "table",
            "string",
            "The table name associated with the \"data\" argument.",
            "",
        )
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn escape_children(&self) -> Option<bool> {
        Some(false)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let request = request(this);
        if request.as_ref().is_some_and(|r| r.is_backend()) {
            return Err(super::runtime(
                "Using f:format.html in backend context is not allowed. Use f:sanitize.html or f:transform.html instead.",
                1686813703,
            ));
        }
        let value = this.render_children()?;
        let value = if value.is_null() {
            String::new()
        } else {
            string(&value)?
        };
        let data = match this.argument("data") {
            Value::Array(data) => data,
            Value::Object(_) => return Err(crate::unsupported("objects as data of f:format.html")),
            Value::Null => typo3_php::Array::new(),
            other => [(0, other)].into_iter().collect(),
        };
        let current = this.argument("current");
        let current = if !current.is_null() {
            Some(current)
        } else {
            let key = this.argument("currentValueKey");
            if key.is_null() {
                None
            } else {
                data.get(&Key::from(string(&key)?.as_str()))
                    .filter(|v| !v.is_null())
                    .cloned()
            }
        };
        let services = services(this)?;
        let Some(renderer) = services.content_object_renderer.clone() else {
            return Err(crate::unsupported(
                "parseFunc (f:format.html) without content object renderer",
            ));
        };
        let path = string(&this.argument("parseFuncTSPath"))?;
        Ok(Value::from(renderer.parse_func(
            request.as_deref(),
            &data,
            &string(&this.argument("table"))?,
            current.as_ref(),
            &value,
            &format!("< {path}"),
        )?))
    }
}

/// `f:format.padding`.
#[derive(Default)]
pub struct Padding;

impl ViewHelper for Padding {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Format\\PaddingViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg(arguments, "value", "string", "string to format")?;
        arg_required(
            arguments,
            "padLength",
            "int",
            "Length of the resulting string. If the value of pad_length is negative or less than the length of the input string, no padding takes place.",
        )?;
        arg_default(arguments, "padString", "string", "The padding string", " ")?;
        arg_default(
            arguments,
            "padType",
            "string",
            "Append the padding at this site (Possible values: right,left,both. Default: right)",
            "right",
        )
    }

    fn escape_children(&self) -> Option<bool> {
        Some(false)
    }

    fn content_argument_name(&self) -> Option<&str> {
        Some("value")
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let value = string(&this.render_children()?)?;
        let pad_type = string(&this.argument("padType"))?;
        let pad_type = match pad_type.as_str() {
            "left" | "both" | "right" => pad_type,
            _ => "right".into(),
        };
        let length = to_int(&this.argument("padLength"));
        let pad = string(&this.argument("padString"))?;
        Ok(Value::from(multibyte_string_pad(
            &value, length, &pad, &pad_type,
        )?))
    }
}

/// `StringUtility::multibyteStringPad()`.
fn multibyte_string_pad(string: &str, length: i64, pad: &str, pad_type: &str) -> Result<String> {
    let current = string.chars().count() as i64;
    let pad_length = pad.chars().count() as i64;
    if length <= current || pad_length == 0 {
        return Ok(string.to_string());
    }
    let padding = |count: i64| -> String { pad.chars().cycle().take(count as usize).collect() };
    let missing = length - current;
    Ok(match pad_type {
        "left" => format!("{}{string}", padding(missing)),
        "both" => {
            let left = missing / 2;
            let right = missing - left;
            format!("{}{string}{}", padding(left), padding(right))
        }
        _ => format!("{string}{}", padding(missing)),
    })
}

/// Full and abbreviated month names, full and abbreviated day names.
type IntlNames = (
    [&'static str; 12],
    [&'static str; 12],
    [&'static str; 7],
    [&'static str; 7],
);

/// The month and day names ICU formats with `MMMM`, `MMM`, `EEEE` and `EEE`, for the locales
/// the port knows.
fn intl_names(locale: &str) -> Option<IntlNames> {
    let language = locale.split(['-', '_']).next().unwrap_or("");
    match language {
        "en" | "" => Some((
            [
                "January",
                "February",
                "March",
                "April",
                "May",
                "June",
                "July",
                "August",
                "September",
                "October",
                "November",
                "December",
            ],
            [
                "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
            ],
            [
                "Sunday",
                "Monday",
                "Tuesday",
                "Wednesday",
                "Thursday",
                "Friday",
                "Saturday",
            ],
            ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"],
        )),
        "de" => Some((
            [
                "Januar",
                "Februar",
                "März",
                "April",
                "Mai",
                "Juni",
                "Juli",
                "August",
                "September",
                "Oktober",
                "November",
                "Dezember",
            ],
            [
                "Jan.", "Feb.", "März", "Apr.", "Mai", "Juni", "Juli", "Aug.", "Sept.", "Okt.",
                "Nov.", "Dez.",
            ],
            [
                "Sonntag",
                "Montag",
                "Dienstag",
                "Mittwoch",
                "Donnerstag",
                "Freitag",
                "Samstag",
            ],
            ["So.", "Mo.", "Di.", "Mi.", "Do.", "Fr.", "Sa."],
        )),
        _ => None,
    }
}

/// `DateFormatter::strftime()` on a date object.
fn strftime(format: &str, date: &dyn Object, locale: &str) -> Result<String> {
    let mut locale = if locale.is_empty() {
        "C".to_string()
    } else {
        locale.to_string()
    };
    if locale == "C" {
        locale = "en-US".into();
    }
    let end = locale
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
        .unwrap_or(locale.len());
    locale.truncate(end);
    let php_format = |letters: &str| -> Result<String> {
        string(&date.call_method("format", vec![Value::from(letters)])?)
    };
    let number =
        |letters: &str| -> Result<i64> { Ok(php_format(letters)?.parse::<i64>().unwrap_or(0)) };
    let bytes = format.as_bytes();
    let mut out = String::new();
    let mut index = 0;
    while index < bytes.len() {
        let c = bytes[index];
        let preceded_by_percent = index > 0 && bytes[index - 1] == b'%';
        if c != b'%' || preceded_by_percent {
            out.push(c as char);
            index += 1;
            continue;
        }
        let mut cursor = index + 1;
        let prefix = match bytes.get(cursor) {
            Some(b'_' | b'#' | b'-') => {
                cursor += 1;
                Some(bytes[cursor - 1])
            }
            _ => None,
        };
        let Some(&letter) = bytes.get(cursor).filter(|b| b.is_ascii_alphabetic()) else {
            out.push('%');
            index += 1;
            continue;
        };
        let names = || {
            intl_names(&locale).ok_or_else(|| {
                crate::unsupported(format!("month and day names of the locale {locale} (ICU)"))
            })
        };
        let result = match letter {
            b'n' => "\n".to_string(),
            b't' => "\t".to_string(),
            b'a' => names()?.3[number("w")? as usize].to_string(),
            b'A' => names()?.2[number("w")? as usize].to_string(),
            b'd' => php_format("d")?,
            b'e' => format!("{:>2}", number("j")?),
            b'j' => format!("{:03}", number("z")? + 1),
            b'u' => php_format("N")?,
            b'w' => php_format("w")?,
            b'V' => php_format("W")?,
            b'b' | b'h' => names()?.1[(number("n")? - 1) as usize].to_string(),
            b'B' => names()?.0[(number("n")? - 1) as usize].to_string(),
            b'm' => php_format("m")?,
            b'C' => (number("Y")?.div_euclid(100)).to_string(),
            b'g' => {
                let year = php_format("o")?;
                year[year.len().saturating_sub(2)..].to_string()
            }
            b'G' => php_format("o")?,
            b'y' => php_format("y")?,
            b'Y' => php_format("Y")?,
            b'H' => php_format("H")?,
            b'k' => format!("{:>2}", number("G")?),
            b'I' => php_format("h")?,
            b'l' => format!("{:>2}", number("g")?),
            b'M' => php_format("i")?,
            b'p' => php_format("A")?,
            b'P' => php_format("a")?,
            b'r' => php_format("h:i:s A")?,
            b'R' => php_format("H:i")?,
            b'S' => php_format("s")?,
            b'T' => php_format("H:i:s")?,
            b'z' => php_format("O")?,
            b'Z' => php_format("T")?,
            b'D' => php_format("m/d/Y")?,
            b'F' => php_format("Y-m-d")?,
            b's' => php_format("U")?,
            b'U' | b'W' | b'c' | b'x' | b'X' => {
                return Err(crate::unsupported(format!(
                    "the strftime() format %{} of the DateFormatter",
                    letter as char
                )));
            }
            other => {
                return Err(Exception::new(
                    "InvalidArgumentException",
                    format!("Format \"%{}\" is unknown in time format", other as char),
                    1679091475,
                ));
            }
        };
        let result = match prefix {
            Some(b'_') => {
                let mut chars: Vec<char> = result.chars().collect();
                let mut position = 0;
                while position + 1 < chars.len() && chars[position] == '0' {
                    chars[position] = ' ';
                    position += 1;
                }
                chars.into_iter().collect()
            }
            Some(_) => {
                let trimmed = result.trim_start_matches('0');
                if trimmed.is_empty() && !result.is_empty() {
                    "0".to_string()
                } else {
                    trimmed.to_string()
                }
            }
            _ => result,
        };
        out.push_str(&result);
        index = cursor + 1;
    }
    Ok(out.replace("%%", "%"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use typo3_php::datetime::TimeZone;

    /// Recorded by `oracle/DatePatternOracleTest.php`.
    #[test]
    fn formats_short_dates_like_icu() {
        let recorded: Vec<(String, i64, String)> =
            serde_json::from_str(include_str!("../../tests/fixtures/short-dates.json")).unwrap();
        assert!(recorded.len() > 2000);
        let mut unsupported = std::collections::BTreeSet::new();
        for (locale, timestamp, expected) in recorded {
            let date = DateTime::new(timestamp, TimeZone::Utc);
            match icu_format("SHORTDATE", date, &locale) {
                Ok(actual) => assert_eq!(actual, expected, "{locale}"),
                Err(_) => {
                    let digits = expected.bytes().any(|byte| byte.is_ascii_digit());
                    unsupported.insert(locale.clone());
                    assert!(!digits || locale.starts_with("ja"), "{locale}: {expected}");
                }
            }
        }
        assert!(!unsupported.contains("de-DE"), "{unsupported:?}");
    }

    #[test]
    fn formats_numeric_icu_patterns() {
        let date = DateTime::new(1_104_969_600, TimeZone::Utc);
        let format = |pattern| icu_format(pattern, date, "de-DE").ok();
        assert_eq!(format("dd.MM.yyyy").as_deref(), Some("06.01.2005"));
        assert_eq!(format("d/M/yy").as_deref(), Some("6/1/05"));
        assert_eq!(format("d 'of' ''M''").as_deref(), Some("6 of '1'"));
        assert_eq!(format("dd. MMMM y"), None);
        assert_eq!(format("LONGDATE"), None);
    }
}
