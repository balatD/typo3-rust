//! The `f:format.*` ViewHelpers.

use typo3_php::Value;
use typo3_php::format::{self as php_format, FormatArguments, JSON_FORCE_OBJECT, JSON_HEX_TAG};
use typo3_php::string::{self, ENT_NOQUOTES, ENT_QUOTES};

use super::class;
use crate::error::{Exception, Result};
use crate::php;
use crate::view_helper::{ArgumentDefinition as Arg, ArgumentDefinitions, Invocation, ViewHelper};

/// `f:format.raw`.
#[derive(Default)]
pub struct Raw;

impl ViewHelper for Raw {
    class!("Format\\RawViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new("value", "mixed", "The value to output").escape(false))?;
        Ok(())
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
        this.render_children()
    }
}

/// `f:format.htmlspecialchars`.
#[derive(Default)]
pub struct Htmlspecialchars;

impl ViewHelper for Htmlspecialchars {
    class!("Format\\HtmlspecialcharsViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new("value", "string", "Value to format"))?;
        arguments.register(
            Arg::new(
                "keepQuotes",
                "boolean",
                "If true quotes will not be replaced (ENT_NOQUOTES)",
            )
            .default(false),
        )?;
        arguments.register(Arg::new("encoding", "string", "Encoding").default("UTF-8"))?;
        arguments.register(
            Arg::new(
                "doubleEncode",
                "boolean",
                "If false, html entities will not be encoded",
            )
            .default(true),
        )?;
        Ok(())
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn escape_children(&self) -> Option<bool> {
        Some(false)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let mut value = this.argument("value");
        if value.is_null() {
            value = this.render_children()?;
        }
        let text = match &value {
            Value::String(s) => s.clone(),
            Value::Object(o) => match o.to_php_string() {
                Some(s) => s,
                None => return Ok(value),
            },
            _ => return Ok(value),
        };
        let flags = if this.argument("keepQuotes").to_bool() {
            ENT_NOQUOTES
        } else {
            ENT_QUOTES
        };
        let encoding = php::to_string(&this.argument("encoding"))?;
        let double = this.argument("doubleEncode").to_bool();
        Ok(Value::String(php::with(|w| {
            string::htmlspecialchars(&text, flags, &encoding, double, w)
        })))
    }
}

/// `f:format.cdata`.
#[derive(Default)]
pub struct Cdata;

impl ViewHelper for Cdata {
    class!("Format\\CdataViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new("value", "mixed", "The value to output"))?;
        Ok(())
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
        let content = php::to_string(&this.render_children()?)?;
        Ok(Value::String(
            [b"<![CDATA[".as_slice(), &content, b"]]>"].concat(),
        ))
    }
}

/// `f:format.json`.
#[derive(Default)]
pub struct Json;

impl ViewHelper for Json {
    class!("Format\\JsonViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new(
            "value",
            "mixed",
            "The incoming data to convert, or null if VH children should be used",
        ))?;
        arguments.register(
            Arg::new(
                "forceObject",
                "bool",
                "Outputs an JSON object rather than an array",
            )
            .default(false),
        )?;
        Ok(())
    }

    fn escape_children(&self) -> Option<bool> {
        Some(false)
    }

    fn content_argument_name(&self) -> Option<&str> {
        Some("value")
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let value = this.render_children()?;
        let mut options = JSON_HEX_TAG;
        if !matches!(this.argument("forceObject"), Value::Bool(false)) {
            options |= JSON_FORCE_OBJECT;
        }
        Ok(match php_format::json_encode(&value, options) {
            Some(json) => Value::String(json),
            None => Value::Bool(false),
        })
    }
}

/// `f:format.nl2br`.
#[derive(Default)]
pub struct Nl2br;

impl ViewHelper for Nl2br {
    class!("Format\\Nl2brViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new("value", "string", "string to format"))?;
        Ok(())
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn content_argument_name(&self) -> Option<&str> {
        Some("value")
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        Ok(Value::String(string::nl2br(&php::to_string(
            &this.render_children()?,
        )?)))
    }
}

/// `f:format.number`.
#[derive(Default)]
pub struct Number;

impl ViewHelper for Number {
    class!("Format\\NumberViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(
            Arg::new(
                "decimals",
                "int",
                "The number of digits after the decimal point",
            )
            .default(2),
        )?;
        arguments.register(
            Arg::new("decimalSeparator", "string", "The decimal point character").default("."),
        )?;
        arguments.register(
            Arg::new(
                "thousandsSeparator",
                "string",
                "The character for grouping the thousand digits",
            )
            .default(","),
        )?;
        Ok(())
    }

    fn escape_children(&self) -> Option<bool> {
        Some(false)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let decimals = php::to_int(&this.argument("decimals"));
        let point = match this.argument("decimalSeparator") {
            Value::Null => b".".to_vec(),
            other => php::to_string(&other)?,
        };
        let separator = match this.argument("thousandsSeparator") {
            Value::Null => b",".to_vec(),
            other => php::to_string(&other)?,
        };
        let number = php::to_float(&this.render_children()?);
        Ok(Value::String(php_format::number_format(
            number, decimals, &point, &separator,
        )))
    }
}

/// `f:format.printf`.
#[derive(Default)]
pub struct Printf;

impl ViewHelper for Printf {
    class!("Format\\PrintfViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new("value", "string", "String to format"))?;
        arguments.register(
            Arg::new("arguments", "array", "The arguments for vsprintf")
                .default(Value::Array(Default::default())),
        )?;
        Ok(())
    }

    fn content_argument_name(&self) -> Option<&str> {
        Some("value")
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let format = this.render_children()?;
        let format = match &format {
            Value::Null => {
                php::with(|w| {
                    w.deprecated("vsprintf(): Passing null to parameter #1 ($format) of type string is deprecated")
                });
                Vec::new()
            }
            Value::Array(_) => {
                return Err(Exception::new(
                    "TypeError",
                    "vsprintf(): Argument #1 ($format) must be of type string, array given",
                    0,
                ));
            }
            Value::Object(o) if o.to_php_string().is_none() => {
                return Err(Exception::new(
                    "TypeError",
                    format!(
                        "vsprintf(): Argument #1 ($format) must be of type string, {} given",
                        o.class_name()
                    ),
                    0,
                ));
            }
            other => php::to_string(other)?,
        };
        let arguments = match this.argument("arguments") {
            Value::Array(a) => a.values().cloned().collect::<Vec<_>>(),
            other => {
                return Err(Exception::new(
                    "TypeError",
                    format!(
                        "vsprintf(): Argument #2 ($values) must be of type array, {} given",
                        php::debug_type(&other)
                    ),
                    0,
                ));
            }
        };
        Ok(Value::String(php::with(|w| {
            php_format::sprintf(&format, &arguments, FormatArguments::Array, w)
        })?))
    }
}

/// `f:format.case`.
#[derive(Default)]
pub struct Case;

impl ViewHelper for Case {
    class!("Format\\CaseViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new(
            "value",
            "string",
            "The input value. If not given, the evaluated child nodes will be used.",
        ))?;
        arguments.register(
            Arg::new(
                "mode",
                "string",
                "The case to apply, must be one of this' CASE_* constants. Defaults to uppercase application.",
            )
            .default("upper"),
        )?;
        Ok(())
    }

    fn escape_children(&self) -> Option<bool> {
        Some(false)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let value = match this.argument("value") {
            Value::Null => php::to_string(&this.render_children()?)?,
            Value::String(s) => s,
            other => {
                let function = match this.argument("mode") {
                    Value::String(m) if m == b"lower" => "mb_strtolower",
                    Value::String(m) if m == b"capital" || m == b"uncapital" => "mb_substr",
                    Value::String(m) if m == b"capitalWords" => "mb_convert_case",
                    _ => "mb_strtoupper",
                };
                return Err(Exception::new(
                    "TypeError",
                    format!(
                        "{function}(): Argument #1 ($string) must be of type string, {} given",
                        php::debug_type(&other)
                    ),
                    0,
                ));
            }
        };
        let mode = php::to_string(&this.argument("mode"))?;
        let output = match mode.as_slice() {
            b"lower" => string::mb_strtolower(&value),
            b"upper" => string::mb_strtoupper(&value),
            b"capital" => {
                let mut first = string::mb_strtoupper(&string::mb_substr(&value, 0, Some(1)));
                first.extend_from_slice(&string::mb_substr(&value, 1, None));
                first
            }
            b"uncapital" => {
                let mut first = string::mb_strtolower(&string::mb_substr(&value, 0, Some(1)));
                first.extend_from_slice(&string::mb_substr(&value, 1, None));
                first
            }
            b"capitalWords" => string::mb_title_case(&value),
            _ => {
                return Err(Exception::invalid_argument_value(
                    format!(
                        "The case mode \"{}\" supplied to Fluid's format.case ViewHelper is not supported.",
                        String::from_utf8_lossy(&mode)
                    ),
                    1358349150,
                ));
            }
        };
        Ok(Value::String(output))
    }
}

fn stringable_or_error(value: &Value, array_code: i64, object_code: i64) -> Result<Vec<u8>> {
    match value {
        Value::Array(_) => Err(Exception::invalid_argument_value(
            "Specified array cannot be converted to string.",
            array_code,
        )),
        Value::Object(o) if o.to_php_string().is_none() => Err(Exception::invalid_argument_value(
            "Specified object cannot be converted to string.",
            object_code,
        )),
        other => php::to_string(other),
    }
}

/// `f:format.stripTags`.
#[derive(Default)]
pub struct StripTags;

impl ViewHelper for StripTags {
    class!("Format\\StripTagsViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new("value", "string", "string to format"))?;
        arguments.register(Arg::new(
            "allowedTags",
            "string",
            "Optional string of allowed tags as required by PHPs strip_tags() function",
        ))?;
        Ok(())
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
        let allowed = match this.argument("allowedTags") {
            Value::Null => None,
            other => Some(php::to_string(&other)?),
        };
        let text = stringable_or_error(&value, 1700819707, 1700819706)?;
        Ok(Value::String(string::strip_tags(&text, allowed.as_deref())))
    }
}

/// `f:format.trim`.
#[derive(Default)]
pub struct Trim;

impl ViewHelper for Trim {
    class!("Format\\TrimViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new(
            "value",
            "string",
            "The string value to be trimmed. If not given, the evaluated child nodes will be used.",
        ))?;
        arguments.register(Arg::new(
            "characters",
            "string",
            "Optionally, the stripped characters can also be specified using the characters parameter. Simply list all characters that you want to be stripped. With .. you can specify a range of characters.",
        ))?;
        arguments.register(
            Arg::new(
                "side",
                "string",
                "The side to apply, must be one of this' CASE_* constants. Defaults to both application.",
            )
            .default("both"),
        )?;
        Ok(())
    }

    fn escape_children(&self) -> Option<bool> {
        Some(false)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let value = match this.argument("value") {
            Value::Null => php::to_string(&this.render_children()?)?,
            other => php::to_string(&other)?,
        };
        let characters = match this.argument("characters") {
            Value::Null => string::TRIM_CHARACTERS.to_vec(),
            other => php::to_string(&other)?,
        };
        let side = php::to_string(&this.argument("side"))?;
        let mode = match side.as_slice() {
            b"both" => 3,
            b"left" | b"start" => 1,
            b"right" | b"end" => 2,
            _ => {
                return Err(Exception::invalid_argument_value(
                    format!(
                        "The side \"{}\" supplied to Fluid's format.trim ViewHelper is not supported.",
                        String::from_utf8_lossy(&side)
                    ),
                    1669191560,
                ));
            }
        };
        Ok(Value::String(php::with(|w| {
            string::trim_with(&value, &characters, mode, w)
        })))
    }
}

/// `f:format.urlencode`.
#[derive(Default)]
pub struct Urlencode;

impl ViewHelper for Urlencode {
    class!("Format\\UrlencodeViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new("value", "string", "string to format"))?;
        Ok(())
    }

    fn escape_children(&self) -> Option<bool> {
        Some(false)
    }

    fn content_argument_name(&self) -> Option<&str> {
        Some("value")
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let value = this.render_children()?;
        let text = stringable_or_error(&value, 1700821579, 1700821578)?;
        Ok(Value::String(string::rawurlencode(&text)))
    }
}
