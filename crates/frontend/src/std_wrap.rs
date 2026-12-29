//! `stdWrap()` with its fixed order of functions and the `stdWrap_*` methods.

use std::collections::HashSet;

use indexmap::IndexMap;
use typo3_core::php::trim;
use typo3_fluid_typo3::icu;
use typo3_php::datetime::{DateTime, TimeZone, default_timezone};
use typo3_typoscript::{ArrayValue, TypoScriptArray};

use crate::php;
use crate::renderer::{
    ContentObjectRenderer, conf_array, conf_string, conf_truthy, conf_value, ts_value, user_regex,
};
use crate::request::NotCachedElement;
use crate::utility;
use crate::{Error, Value};

const BEFORE_INITIALIZED: &str =
    "TYPO3\\CMS\\Frontend\\ContentObject\\Event\\BeforeStdWrapFunctionsInitializedEvent";
const AFTER_INITIALIZED: &str =
    "TYPO3\\CMS\\Frontend\\ContentObject\\Event\\AfterStdWrapFunctionsInitializedEvent";
const BEFORE_EXECUTED: &str =
    "TYPO3\\CMS\\Frontend\\ContentObject\\Event\\BeforeStdWrapFunctionsExecutedEvent";
const AFTER_EXECUTED: &str =
    "TYPO3\\CMS\\Frontend\\ContentObject\\Event\\AfterStdWrapFunctionsExecutedEvent";

/// `ContentObjectRenderer::STD_WRAP_ORDER`.
const STD_WRAP_ORDER: &[(&str, &str)] = &[
    (BEFORE_INITIALIZED, "event"),
    ("cacheRead", "hook"),
    ("setContentToCurrent", "boolean"),
    ("setContentToCurrent.", "array"),
    ("addPageCacheTags", "string"),
    ("addPageCacheTags.", "array"),
    ("setCurrent", "string"),
    ("setCurrent.", "array"),
    ("lang.", "array"),
    ("data", "getText"),
    ("data.", "array"),
    ("field", "fieldName"),
    ("field.", "array"),
    ("current", "boolean"),
    ("current.", "array"),
    ("cObject", "cObject"),
    ("cObject.", "array"),
    ("numRows.", "array"),
    ("preUserFunc", "functionName"),
    (AFTER_INITIALIZED, "event"),
    ("override", "string"),
    ("override.", "array"),
    ("preIfEmptyListNum", "listNum"),
    ("preIfEmptyListNum.", "array"),
    ("ifNull", "string"),
    ("ifNull.", "array"),
    ("ifEmpty", "string"),
    ("ifEmpty.", "array"),
    ("ifBlank", "string"),
    ("ifBlank.", "array"),
    ("listNum", "listNum"),
    ("listNum.", "array"),
    ("trim", "boolean"),
    ("trim.", "array"),
    ("strPad.", "array"),
    ("stdWrap", "stdWrap"),
    ("stdWrap.", "array"),
    (BEFORE_EXECUTED, "event"),
    ("required", "boolean"),
    ("required.", "array"),
    ("if.", "array"),
    ("fieldRequired", "fieldName"),
    ("fieldRequired.", "array"),
    ("csConv", "string"),
    ("csConv.", "array"),
    ("parseFunc", "objectpath"),
    ("parseFunc.", "array"),
    ("HTMLparser", "boolean"),
    ("HTMLparser.", "array"),
    ("split.", "array"),
    ("replacement.", "array"),
    ("prioriCalc", "boolean"),
    ("prioriCalc.", "array"),
    ("char", "integer"),
    ("char.", "array"),
    ("intval", "boolean"),
    ("intval.", "array"),
    ("hash", "string"),
    ("hash.", "array"),
    ("round", "boolean"),
    ("round.", "array"),
    ("numberFormat.", "array"),
    ("expandList", "boolean"),
    ("expandList.", "array"),
    ("date", "dateconf"),
    ("date.", "array"),
    ("strtotime", "strtotimeconf"),
    ("strtotime.", "array"),
    ("strftime", "strftimeconf"),
    ("strftime.", "array"),
    ("formattedDate", "formattedDateconf"),
    ("formattedDate.", "array"),
    ("age", "boolean"),
    ("age.", "array"),
    ("case", "case"),
    ("case.", "array"),
    ("bytes", "boolean"),
    ("bytes.", "array"),
    ("substring", "parameters"),
    ("substring.", "array"),
    ("cropHTML", "crop"),
    ("cropHTML.", "array"),
    ("stripHtml", "boolean"),
    ("stripHtml.", "array"),
    ("crop", "crop"),
    ("crop.", "array"),
    ("rawUrlEncode", "boolean"),
    ("rawUrlEncode.", "array"),
    ("htmlSpecialChars", "boolean"),
    ("htmlSpecialChars.", "array"),
    ("encodeForJavaScriptValue", "boolean"),
    ("encodeForJavaScriptValue.", "array"),
    ("doubleBrTag", "string"),
    ("doubleBrTag.", "array"),
    ("br", "boolean"),
    ("br.", "array"),
    ("brTag", "string"),
    ("brTag.", "array"),
    ("encapsLines.", "array"),
    ("keywords", "boolean"),
    ("keywords.", "array"),
    ("innerWrap", "wrap"),
    ("innerWrap.", "array"),
    ("innerWrap2", "wrap"),
    ("innerWrap2.", "array"),
    ("preCObject", "cObject"),
    ("preCObject.", "array"),
    ("postCObject", "cObject"),
    ("postCObject.", "array"),
    ("wrapAlign", "align"),
    ("wrapAlign.", "array"),
    ("typolink.", "array"),
    ("wrap", "wrap"),
    ("wrap.", "array"),
    ("noTrimWrap", "wrap"),
    ("noTrimWrap.", "array"),
    ("wrap2", "wrap"),
    ("wrap2.", "array"),
    ("dataWrap", "dataWrap"),
    ("dataWrap.", "array"),
    ("prepend", "cObject"),
    ("prepend.", "array"),
    ("append", "cObject"),
    ("append.", "array"),
    ("wrap3", "wrap"),
    ("wrap3.", "array"),
    ("orderedStdWrap", "stdWrap"),
    ("orderedStdWrap.", "array"),
    ("outerWrap", "wrap"),
    ("outerWrap.", "array"),
    ("insertData", "boolean"),
    ("insertData.", "array"),
    ("postUserFunc", "functionName"),
    ("postUserFuncInt", "functionName"),
    ("prefixComment", "string"),
    ("prefixComment.", "array"),
    ("htmlSanitize", "boolean"),
    ("htmlSanitize.", "array"),
    ("cacheStore", "hook"),
    (AFTER_EXECUTED, "event"),
    ("debug", "boolean"),
    ("debug.", "array"),
    ("debugFunc", "boolean"),
    ("debugFunc.", "array"),
    ("debugData", "boolean"),
    ("debugData.", "array"),
];

fn function_type(name: &str) -> &'static str {
    STD_WRAP_ORDER
        .iter()
        .find(|(key, _)| *key == name)
        .map_or("", |(_, t)| t)
}

fn has_std_wrap_keys(conf: &TypoScriptArray) -> bool {
    conf.keys()
        .any(|key| STD_WRAP_ORDER.iter().any(|(name, _)| name == key))
}

/// A `stdWrap_*` argument that PHP declares as `string`: null and arrays are a `TypeError`.
fn typed_string(value: &Value, function: &str) -> Result<String, Error> {
    match value {
        Value::Null | Value::Array(_) => Err(Error::type_error(format!(
            "{function}(): Argument #1 must be of type string"
        ))),
        other => Ok(other.to_php_string()),
    }
}

/// The configuration a cache-enabled stdWrap works with: `cache.` with evaluated values.
struct CacheConfiguration {
    key: Value,
    tags: Value,
    lifetime: Value,
    properties: TypoScriptArray,
}

impl<'r> ContentObjectRenderer<'r> {
    /// `stdWrap()`. The result is null where upstream's is (e.g. `field` of a missing field).
    pub fn std_wrap(
        &mut self,
        content: &str,
        conf: &TypoScriptArray,
    ) -> Result<Option<String>, Error> {
        self.std_wrap_internal(content.to_string(), Some(conf))
    }

    pub(crate) fn std_wrap_internal(
        &mut self,
        content: String,
        conf: Option<&TypoScriptArray>,
    ) -> Result<Option<String>, Error> {
        let Some(conf) = conf.filter(|c| !c.is_empty()) else {
            return Ok(Some(content));
        };
        let cache = match conf.get("cache.") {
            Some(ArrayValue::Array(cache)) => Some(CacheConfiguration {
                key: self.std_wrap_value("key", cache, Value::from(""))?,
                tags: self.std_wrap_value("tags", cache, Value::from(""))?,
                lifetime: self.std_wrap_value("lifetime", cache, Value::from(""))?,
                properties: cache.clone(),
            }),
            _ => None,
        };
        let present = |name: &str| match function_type(name) {
            "event" => true,
            "hook" => cache.is_some(),
            _ => conf.contains_key(name),
        };
        let sorted: Vec<&str> = STD_WRAP_ORDER
            .iter()
            .map(|(name, _)| *name)
            .filter(|name| present(name))
            .collect();
        let mut overrides: IndexMap<String, Value> = IndexMap::new();
        let mut executed: HashSet<String> = HashSet::new();
        let mut content = Value::String(content);
        self.stop_rendering.push(false);
        let level = self.stop_rendering.len() - 1;
        let result = (|| -> Result<Value, Error> {
            for name in sorted {
                if executed.contains(name) || self.stop_rendering[level] {
                    continue;
                }
                let function = name.trim_end_matches('.');
                let properties_key = format!("{function}.");
                let kind = function_type(function);
                let properties = conf_array(conf, &properties_key);
                // stdWrap() adds the events and cache hooks to $conf with the value 1.
                let value_of = |overrides: &IndexMap<String, Value>| match kind {
                    "event" | "hook" => Value::Int(1),
                    _ => overrides
                        .get(function)
                        .cloned()
                        .unwrap_or_else(|| conf_value(conf, function)),
                };
                let nested_allowed = !utility::in_list("cObject,functionName,stdWrap", kind);
                if nested_allowed
                    && let Some(ArrayValue::Value(scalar)) = conf.get(&properties_key)
                    && Value::from(scalar.as_str()).truthy()
                {
                    return Err(Error::type_error(
                        "array_intersect_key(): Argument #2 must be of type array, string given",
                    ));
                }
                if let Some(nested) = properties.filter(|p| !p.is_empty())
                    && nested_allowed
                    && has_std_wrap_keys(nested)
                {
                    if (function == "ifBlank" && content.to_php_string() != "")
                        || (function == "ifEmpty"
                            && Value::from(trim(&content.to_php_string())).truthy())
                    {
                        continue;
                    }
                    let current = value_of(&overrides);
                    let current = if current.is_null() {
                        String::new()
                    } else {
                        current.to_php_string()
                    };
                    let wrapped = self.std_wrap_internal(current, Some(nested))?;
                    overrides.insert(function.to_string(), Value::from(wrapped));
                }
                let value = value_of(&overrides);
                let properties_truthy = conf
                    .get(&properties_key)
                    .is_some_and(|p| ts_value(p).truthy());
                if (!value.is_null() || properties_truthy) && (kind != "boolean" || value.truthy())
                {
                    executed.insert(function.to_string());
                    executed.insert(properties_key.clone());
                    content = if kind == "event" {
                        match content {
                            Value::Array(_) => {
                                return Err(Error::type_error(
                                    "EnhanceStdWrapEvent::__construct(): Argument #1 ($content) must be of type ?string",
                                ));
                            }
                            other => Value::from(other.to_nullable_string()),
                        }
                    } else {
                        self.std_wrap_function(
                            function,
                            content,
                            &value,
                            properties,
                            conf,
                            cache.as_ref(),
                        )?
                    };
                } else if kind == "boolean" && !value.truthy() {
                    executed.insert(function.to_string());
                    executed.insert(properties_key.clone());
                }
            }
            Ok(content)
        })();
        self.stop_rendering.truncate(level);
        Ok(result?.to_nullable_string())
    }

    fn stop(&mut self) {
        if let Some(stop) = self.stop_rendering.last_mut() {
            *stop = true;
        }
    }

    /// Dispatches to `stdWrap_<function>()`.
    fn std_wrap_function(
        &mut self,
        function: &str,
        content: Value,
        value: &Value,
        properties: Option<&TypoScriptArray>,
        conf: &TypoScriptArray,
        cache: Option<&CacheConfiguration>,
    ) -> Result<Value, Error> {
        let empty = TypoScriptArray::new();
        let props = properties.unwrap_or(&empty);
        let prop = |key: &str| properties.map_or(Value::Null, |p| conf_value(p, key));
        Ok(match function {
            "cacheRead" => {
                if let Some(cache) = cache
                    && self.request.cache_instruction.is_caching_allowed()
                {
                    self.cache_lookup(&cache.key, &cache.properties)?;
                }
                content
            }
            "setContentToCurrent" => {
                self.set_current_val(content.clone());
                content
            }
            "addPageCacheTags" => {
                let tags = self
                    .std_wrap_value_of(value, properties, Value::from(""))?
                    .to_php_string();
                if Value::from(tags.as_str()).truthy() {
                    for tag in typo3_core::php::trim_explode(",", &tags, true) {
                        self.request
                            .cache_collector
                            .borrow_mut()
                            .add_unlimited_tag(tag);
                    }
                }
                content
            }
            "setCurrent" => {
                self.set_current_val(value.clone());
                content
            }
            "lang" => self.std_wrap_lang(content, props)?,
            "data" => match value {
                Value::String(data) => {
                    let record = self.data.clone();
                    self.get_data(data, Some(&record))?
                }
                _ => Value::from(""),
            },
            "field" => self.get_field_val(&value.to_php_string()),
            "current" => self.current_val(),
            "cObject" => {
                let name = if value.is_null() {
                    String::new()
                } else {
                    value.to_php_string()
                };
                Value::String(self.cobj_get_single_internal(&name, properties)?)
            }
            "numRows" => Value::Int(self.num_rows(props)?),
            "preUserFunc" | "postUserFunc" => {
                let name = typed_string(value, "callUserFunction")?;
                self.call_user_function(&name, props, content)?
            }
            "override" => {
                if trim(&value.to_php_string()).is_empty() {
                    content
                } else {
                    value.clone()
                }
            }
            "preIfEmptyListNum" | "listNum" => {
                let list_num = if value.is_null() {
                    "0".to_string()
                } else {
                    value.to_php_string()
                };
                let split_char = match properties.and_then(|p| p.get("splitChar")) {
                    Some(split_char) => ts_value(split_char).to_php_string(),
                    None => ",".to_string(),
                };
                Value::String(self.list_num(&content.to_php_string(), &list_num, &split_char)?)
            }
            "ifNull" => {
                if content.is_null() {
                    value.clone()
                } else {
                    content
                }
            }
            "ifEmpty" => {
                if Value::from(trim(&content.to_php_string())).truthy() {
                    content
                } else {
                    value.clone()
                }
            }
            "ifBlank" => {
                if trim(&content.to_php_string()).is_empty() {
                    value.clone()
                } else {
                    content
                }
            }
            "trim" => Value::String(trim(&content.to_php_string()).to_string()),
            "strPad" => {
                let length = self
                    .std_wrap_value("length", props, Value::Int(0))?
                    .to_int();
                let pad = self
                    .std_wrap_value("padWith", props, Value::from(" "))?
                    .to_php_string();
                let mut pad_type = "right".to_string();
                if conf_truthy(props, "type") {
                    let kind = php::strtolower(
                        &self
                            .std_wrap_value("type", props, Value::from(""))?
                            .to_php_string(),
                    );
                    if kind == "left" || kind == "both" {
                        pad_type = kind;
                    }
                }
                let content = typed_string(&content, "multibyteStringPad")?;
                Value::String(utility::multibyte_string_pad(
                    &content, length, &pad, &pad_type,
                ))
            }
            "stdWrap" => Value::from(self.std_wrap_internal(content.to_php_string(), properties)?),
            "required" => {
                if content.to_php_string().is_empty() {
                    self.stop();
                    Value::from("")
                } else {
                    content
                }
            }
            "if" => {
                if props.is_empty() || self.check_if(props)? {
                    content
                } else {
                    self.stop();
                    Value::from("")
                }
            }
            "fieldRequired" => {
                let field = value.to_php_string();
                let field_value = self.data.get(&field).cloned().unwrap_or(Value::Null);
                if !field.is_empty()
                    && !Value::from(trim(&string_argument(&field_value, "trim")?)).truthy()
                {
                    self.stop();
                    Value::from("")
                } else {
                    content
                }
            }
            "csConv" => {
                if !value.truthy() {
                    return Ok(content);
                }
                let charset = php::strtolower(trim(&value.to_php_string()));
                let converted = convert_to_utf8(&content.to_php_string(), &charset)?;
                if converted.is_empty() {
                    content
                } else {
                    Value::String(converted)
                }
            }
            "parseFunc" => {
                let reference = conf.get("parseFunc").map(crate::renderer::ts_value);
                let reference = reference.map(|value| value.to_php_string());
                Value::String(self.parse_func(
                    &content.to_php_string(),
                    properties,
                    reference.as_deref(),
                )?)
            }
            "HTMLparser" => match properties {
                Some(properties) => {
                    Value::String(self.html_parser_ts_bridge(&content.to_php_string(), properties)?)
                }
                None => content,
            },
            "split" => match self.split_obj(content, props)? {
                Value::Null | Value::Array(_) => {
                    return Err(Error::type_error(
                        "stdWrap_split(): Return value must be of type string|int",
                    ));
                }
                other => other,
            },
            "replacement" => self.std_wrap_replacement(content, props)?,
            "prioriCalc" => {
                let calculated = utility::calculate_with_parentheses(&typed_string(
                    &content,
                    "calculateWithParentheses",
                )?)?;
                if value.truthy() && *value == Value::from("intval") {
                    Value::Int(php::string_to_int(&calculated))
                } else {
                    Value::String(calculated)
                }
            }
            "char" => Value::String(php::chr(value.to_int()).ok_or(Error::NotUtf8)?),
            "intval" => Value::Int(content.to_int()),
            "hash" => {
                let algorithm = self
                    .std_wrap_value_of(value, properties, Value::from(""))?
                    .to_php_string();
                if !php::hash::ALGORITHMS.contains(&algorithm.as_str()) {
                    return Ok(Value::from(""));
                }
                let data = string_argument(&content, "hash")?;
                Value::String(
                    php::hash::hash(&algorithm, data.as_bytes())
                        .ok_or_else(|| Error::unsupported(format!("hash algorithm {algorithm}")))?,
                )
            }
            "round" => {
                let decimals = self
                    .std_wrap_value("decimals", props, Value::Int(0))?
                    .to_int();
                let kind = self.std_wrap_value("roundType", props, Value::from(""))?;
                let number = content.to_float();
                Value::Float(match kind.as_str() {
                    Some("ceil") => number.ceil(),
                    Some("floor") => number.floor(),
                    _ => php::number::round(number, decimals),
                })
            }
            "numberFormat" => Value::String(self.number_format(content.to_float(), props)?),
            "expandList" => Value::String(utility::expand_list(&content.to_php_string())),
            "date" => {
                let timestamp = timestamp_of(&content, self.request.exec_time);
                let gmt = properties.is_some_and(|p| conf_truthy(p, "GMT"));
                let format = if value.is_null() {
                    String::new()
                } else {
                    value.to_php_string()
                };
                Value::String(php::date::date(&format, timestamp, !gmt))
            }
            "strtotime" => {
                let mut text = content.to_php_string();
                let value = value.to_php_string();
                if value != "1" {
                    text = format!("{text} {value}");
                }
                if text.is_empty() {
                    Value::Bool(false)
                } else {
                    let timestamp =
                        typo3_fluid_typo3::date::strtotime(&text, self.request.exec_time)
                            .map_err(|_| Error::unsupported(format!("strtotime(\"{text}\")")))?;
                    Value::Int(timestamp)
                }
            }
            "strftime" => {
                let timestamp = timestamp_of(&content, self.request.exec_time);
                let format = if value.is_null() {
                    String::new()
                } else {
                    value.to_php_string()
                };
                let zone = match properties.is_some_and(|p| conf_truthy(p, "GMT")) {
                    true => TimeZone::Utc,
                    false => default_timezone(),
                };
                let date = DateTime::new(timestamp, zone);
                let locale = &self.request.system_locale;
                let formatted = icu::strftime(&format, date, locale).map_err(date_error)?;
                let charset = prop("charset");
                if charset.truthy() {
                    let converted = convert_to_utf8(
                        &formatted,
                        &php::strtolower(trim(&charset.to_php_string())),
                    )?;
                    Value::String(if Value::from(converted.as_str()).truthy() {
                        converted
                    } else {
                        formatted
                    })
                } else {
                    Value::String(formatted)
                }
            }
            "formattedDate" => {
                let format = match value.is_null() {
                    true => "LONG".to_string(),
                    false => value.to_php_string(),
                };
                let request = &self.request;
                let language = request.language.as_ref();
                let language =
                    language.or(request.site.as_ref().map(|site| &site.default_language));
                let locale = match prop("locale") {
                    Value::Null => language.map(|language| language.locale.name.clone()),
                    locale => Some(locale.to_php_string()),
                };
                let locale = locale.unwrap_or_default();
                let text = content.to_php_string();
                let now = self.request.exec_time;
                let timestamp = match text.as_str() {
                    "" | "0" => now,
                    _ if utility::can_be_interpreted_as_integer(&content) => content.to_int(),
                    text => typo3_fluid_typo3::date::strtotime(text, now).map_err(date_error)?,
                };
                let date = DateTime::new(timestamp, default_timezone());
                Value::String(icu::format(&format, date, &locale).map_err(date_error)?)
            }
            "age" => {
                let seconds = self.request.exec_time.wrapping_sub(content.to_int());
                Value::String(self.calc_age(seconds, value))
            }
            "case" => {
                Value::String(self.html_caseshift(&content.to_php_string(), &value.to_php_string()))
            }
            "bytes" => {
                let decimals = properties
                    .and_then(|p| p.get("decimals"))
                    .map(|d| ts_value(d).to_int());
                let labels = prop("labels").to_php_string();
                let base = prop("base").to_int();
                Value::String(self.format_size(content.to_int(), &labels, base, decimals)?)
            }
            "substring" => {
                let options = utility::int_explode(",", &format!("{},", value.to_php_string()));
                let content = content.to_php_string();
                Value::String(if options[1] != 0 {
                    php::mb_substr(&content, options[0], Some(options[1]))
                } else {
                    php::mb_substr(&content, options[0], None)
                })
            }
            "cropHTML" => {
                let content = typed_string(&content, "cropHTML")?;
                let (chars, ellipsis, to_space) = crop_options(&value.to_php_string());
                Value::String(crate::cropper::crop_html(
                    &content, chars, &ellipsis, to_space,
                )?)
            }
            "stripHtml" => Value::String(php::html::strip_tags(&content.to_php_string())),
            "crop" => {
                let (chars, ellipsis, to_space) = crop_options(&value.to_php_string());
                let content = typed_string(&content, "crop")?;
                Value::String(crate::cropper::crop_text(
                    &content, chars, &ellipsis, to_space,
                ))
            }
            "rawUrlEncode" => Value::String(php::rawurlencode(&string_argument(
                &content,
                "rawurlencode",
            )?)),
            "htmlSpecialChars" => {
                let content = content.to_php_string();
                Value::String(if prop("preserveEntities").truthy() {
                    php::html::htmlspecialchars(&content, php::html::ENT_COMPAT, false)
                } else {
                    php::html::htmlspecialchars(&content, php::html::ENT_QUOTES, true)
                })
            }
            "encodeForJavaScriptValue" => Value::String(utility::quote_js_value(&typed_string(
                &content,
                "quoteJSvalue",
            )?)),
            "doubleBrTag" => {
                static DOUBLE_BR: std::sync::OnceLock<php::preg::Regex> =
                    std::sync::OnceLock::new();
                let regex = php::preg::cached(&DOUBLE_BR, r"/\R{1,2}[\t\x20]*\R{1,2}/");
                let replacement = value.to_php_string();
                let subject = string_argument(&content, "preg_replace")?;
                let replaced = regex
                    .replace(subject.as_bytes(), replacement.as_bytes(), None)
                    .map_err(|_| Error::unsupported("PCRE match limit"))?;
                Value::String(String::from_utf8(replaced).map_err(|_| Error::NotUtf8)?)
            }
            "br" => Value::String(php::html::nl2br(
                &string_argument(&content, "nl2br")?,
                self.request.is_xml_compliant(),
            )),
            "brTag" => Value::String(
                string_argument(&content, "str_replace")?.replace('\n', &value.to_php_string()),
            ),
            "encapsLines" => Value::String(self.encaps_line_split(&content, props)?),
            "keywords" => Value::String(self.keywords(&content.to_php_string())),
            "innerWrap" | "innerWrap2" | "outerWrap" => self.wrap(content, value, "|")?,
            "wrap" | "wrap2" | "wrap3" => {
                let split_char = properties
                    .and_then(|p| p.get("splitChar"))
                    .map_or("|".to_string(), |c| ts_value(c).to_php_string());
                self.wrap(content, value, &split_char)?
            }
            "preCObject" | "postCObject" | "prepend" | "append" => {
                let name = typed_string(value, "cObjGetSingle")?;
                let rendered = self.cobj_get_single_internal(&name, properties)?;
                let content = content.to_php_string();
                Value::String(if function == "preCObject" || function == "prepend" {
                    format!("{rendered}{content}")
                } else {
                    format!("{content}{rendered}")
                })
            }
            "wrapAlign" => {
                let align = typed_string(
                    &if value.is_null() {
                        Value::from("")
                    } else {
                        value.clone()
                    },
                    "trim",
                )?;
                let align = trim(&align);
                if Value::from(align).truthy() {
                    let wrap = format!(
                        "<div style=\"text-align:{};\">|</div>",
                        php::html::htmlspecialchars(align, true, true)
                    );
                    self.wrap(content, &Value::String(wrap), "|")?
                } else {
                    content
                }
            }
            "typolink" => Value::String(self.typo_link(&content.to_php_string(), props)?),
            "noTrimWrap" => {
                let split_char = match properties {
                    Some(p) if p.contains_key("splitChar.") => {
                        let split_char = conf_string(p, "splitChar");
                        Value::from(
                            self.std_wrap_internal(split_char, conf_array(p, "splitChar."))?,
                        )
                    }
                    Some(p) => conf_value(p, "splitChar"),
                    None => Value::Null,
                };
                let split_char = if split_char.is_null() || split_char.to_php_string().is_empty() {
                    "|".to_string()
                } else {
                    split_char.to_php_string()
                };
                self.no_trim_wrap(content, value, &split_char)?
            }
            "dataWrap" => {
                let wrap = value.to_php_string();
                self.data_wrap(content, &wrap)?
            }
            "orderedStdWrap" => {
                let Some(ordered) = properties else {
                    return Err(Error::type_error(
                        "filterAndSortByNumericKeys(): Argument #1 ($setupArr) must be of type array, null given",
                    ));
                };
                let mut content = content.to_php_string();
                for key in utility::filter_and_sort_by_numeric_keys(ordered, true) {
                    content = self
                        .std_wrap_internal(content, conf_array(ordered, &format!("{key}.")))?
                        .unwrap_or_default();
                }
                Value::String(content)
            }
            "insertData" => Value::String(self.insert_data(&content.to_php_string())?),
            "postUserFuncInt" => {
                let subst_key = format!("INT_SCRIPT.{}", self.unique_hash());
                self.request.page_parts.not_cached.push(NotCachedElement {
                    subst_key: subst_key.clone(),
                    kind: "POSTUSERFUNC".to_string(),
                    conf: props.clone(),
                    content: content.to_php_string(),
                    post_user_func: value.to_php_string(),
                    state: self.state(),
                });
                Value::String(format!("<!--{subst_key}-->"))
            }
            "prefixComment" => {
                let disabled = conf_truthy(&self.request.config, "disablePrefixComment");
                if !disabled && value.truthy() {
                    let comment = value.to_php_string();
                    Value::String(self.prefix_comment(&comment, &content.to_php_string())?)
                } else {
                    content
                }
            }
            "htmlSanitize" => {
                let content = match &content {
                    Value::Array(_) => {
                        return Err(Error::type_error(
                            "stdWrap_htmlSanitize(): Argument #1 ($content) must be of type string, array given",
                        ));
                    }
                    other => other.to_php_string(),
                };
                // stdWrap hands over its single configuration, which has no "build" key.
                Value::String(self.html_sanitize(&content, &TypoScriptArray::new())?)
            }
            "cacheStore" => {
                if let Some(cache) = cache
                    && self.request.cache_instruction.is_caching_allowed()
                {
                    let key = self.cache_key(&cache.key, &cache.properties)?;
                    if key.truthy() {
                        self.cache_store(&key, &cache.tags, &cache.lifetime, &cache.properties)?;
                    }
                }
                match content {
                    Value::Array(_) => {
                        return Err(Error::type_error(
                            "stdWrap_cacheStore(): Return value must be of type ?string, array returned",
                        ));
                    }
                    other => Value::from(other.to_nullable_string()),
                }
            }
            "debug" => Value::String(format!(
                "<pre>{}</pre>",
                php::html::htmlspecialchars(&content.to_php_string(), true, true)
            )),
            "debugFunc" | "debugData" => {
                // debug() prints an HTML dump (not modelled), which emits the stylesheet.
                self.request.debugger_stylesheet_echoed = true;
                content
            }
            other => unreachable!("{other} is not in STD_WRAP_ORDER: {conf:?}"),
        })
    }

    /// `calculateCacheKey()`: `stdWrapValue('key')` on the cache configuration.
    pub(crate) fn cache_key(
        &mut self,
        key: &Value,
        properties: &TypoScriptArray,
    ) -> Result<Value, Error> {
        let key = if key.is_null() {
            Value::from("")
        } else {
            key.clone()
        };
        self.std_wrap_value_of(&key, conf_array(properties, "key."), Value::from(""))
    }

    /// `getFromCache()` against a cache that never hits: only the key is evaluated and,
    /// like `VariableFrontend::get()`, validated.
    pub(crate) fn cache_lookup(
        &mut self,
        key: &Value,
        properties: &TypoScriptArray,
    ) -> Result<(), Error> {
        let key = self.cache_key(key, properties)?;
        if key.truthy() && !valid_cache_identifier(&key.to_php_string()) {
            return Err(Error::exception(
                1233058294,
                format!(
                    "\"{}\" is not a valid cache entry identifier.",
                    key.to_php_string()
                ),
            ));
        }
        Ok(())
    }

    /// Storing into the cache: `calculateCacheTags()` and `calculateCacheLifetime()`, the
    /// validation of `VariableFrontend::set()` and the tags handed to the cache collector.
    pub(crate) fn cache_store(
        &mut self,
        key: &Value,
        tags: &Value,
        lifetime: &Value,
        properties: &TypoScriptArray,
    ) -> Result<(), Error> {
        let tags = if tags.is_null() {
            Value::from("")
        } else {
            tags.clone()
        };
        let tags = self
            .std_wrap_value_of(&tags, conf_array(properties, "tags."), Value::from(""))?
            .to_php_string();
        let tags: Vec<String> = if Value::from(tags.as_str()).truthy() {
            typo3_core::php::trim_explode(",", &tags, false)
                .into_iter()
                .map(str::to_string)
                .collect()
        } else {
            Vec::new()
        };
        let lifetime = if lifetime.is_null() {
            Value::from("")
        } else {
            lifetime.clone()
        };
        let lifetime = self
            .std_wrap_value_of(
                &lifetime,
                conf_array(properties, "lifetime."),
                Value::from(""),
            )?
            .to_php_string();
        let lifetime = self.cache_lifetime(&lifetime);
        let key = key.to_php_string();
        if !valid_cache_identifier(&key) {
            return Err(Error::exception(
                1233058264,
                format!("\"{key}\" is not a valid cache entry identifier."),
            ));
        }
        if let Some(tag) = tags.iter().find(|tag| !valid_cache_identifier(tag)) {
            return Err(Error::exception(
                1233058269,
                format!("\"{tag}\" is not a valid tag for a cache entry."),
            ));
        }
        let mut collector = self.request.cache_collector.borrow_mut();
        if tags.is_empty() {
            collector.restrict_maximum_lifetime(lifetime);
        }
        for tag in tags {
            collector.add_tag(&tag, lifetime);
        }
        Ok(())
    }

    /// `calculateCacheLifetime()`.
    fn cache_lifetime(&self, configured: &str) -> i64 {
        let seconds = php::string_to_int(configured);
        match configured.to_ascii_lowercase().as_str() {
            "unlimited" => 31536000,
            name if name != "default" && seconds > 0 => seconds,
            _ => conf_value(&self.request.config, "cache_period")
                .to_nullable_string()
                .map_or(86400, |period| php::string_to_int(&period)),
        }
    }

    fn std_wrap_lang(
        &mut self,
        content: Value,
        properties: &TypoScriptArray,
    ) -> Result<Value, Error> {
        let code = self.site_language()?.typo3_language.clone();
        if code.is_empty() {
            return Ok(content);
        }
        if let Some(translation) = properties.get(&code) {
            return Ok(ts_value(translation));
        }
        for language in self.locale_dependencies(&code) {
            if let Some(translation) = properties.get(&language) {
                return Ok(ts_value(translation));
            }
        }
        Ok(content)
    }

    fn std_wrap_replacement(
        &mut self,
        content: Value,
        configuration: &TypoScriptArray,
    ) -> Result<Value, Error> {
        let mut actions: Vec<(&String, &ArrayValue)> = configuration.iter().collect();
        // ksort($configuration, SORT_NUMERIC): non-numeric keys sort as 0, ties keep no order.
        actions.sort_by(|a, b| {
            php::string_to_float(a.0)
                .partial_cmp(&php::string_to_float(b.0))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let mut content = content;
        for (index, action) in actions {
            let ArrayValue::Array(action) = action else {
                continue;
            };
            let has =
                |key: &str| action.contains_key(key) || action.contains_key(&format!("{key}."));
            if !(index.ends_with('.')
                && utility::str_is_integer(&index[..index.len() - 1])
                && has("search")
                && has("replace"))
            {
                continue;
            }
            let search = self
                .std_wrap_value("search", action, Value::from(""))?
                .to_php_string();
            let replace = self
                .std_wrap_value("replace", action, Value::Null)?
                .to_php_string();
            let use_regex = self
                .std_wrap_value("useRegExp", action, Value::Bool(false))?
                .truthy();
            let option_split = self
                .std_wrap_value("useOptionSplitReplace", action, Value::Bool(false))?
                .truthy();
            let subject = content.to_php_string();
            let replaced: Vec<u8> = if use_regex {
                let Some(&separator) = search.as_bytes().first() else {
                    continue;
                };
                let mut pattern = search.clone();
                if let Some(start) = search.rfind(separator as char).filter(|&p| p > 0) {
                    let modifiers = search[start + 1..].replace('e', "");
                    pattern = format!("{}{modifiers}", &search[..=start]);
                }
                let Some(regex) = user_regex(&pattern) else {
                    continue;
                };
                if option_split {
                    let count = regex
                        .count(subject.as_bytes())
                        .map_err(|_| Error::unsupported("PCRE match limit"))?;
                    let replacements =
                        utility::explode_option_split(&[("0", Some(&replace))], count);
                    let mut n = 0;
                    let mut failed = false;
                    let result = regex
                        .replace_with(subject.as_bytes(), None, |captures| {
                            n += 1;
                            let matched = php::preg::group(subject.as_bytes(), captures, 0);
                            let item = replacements
                                .get(n - 1)
                                .and_then(|r| r.get("0"))
                                .cloned()
                                .unwrap_or_default();
                            regex
                                .replace(matched, item.as_bytes(), None)
                                .unwrap_or_else(|_| {
                                    failed = true;
                                    Vec::new()
                                })
                        })
                        .map_err(|_| Error::unsupported("PCRE match limit"))?;
                    if failed {
                        return Err(Error::unsupported("PCRE match limit"));
                    }
                    result
                } else {
                    regex
                        .replace(subject.as_bytes(), replace.as_bytes(), None)
                        .map_err(|_| Error::unsupported("PCRE match limit"))?
                }
            } else if option_split {
                let regex =
                    php::preg::Regex::new(&format!("#{}#", php::preg::quote(&search, Some('#'))))
                        .expect("quoted pattern");
                let count = regex
                    .count(subject.as_bytes())
                    .map_err(|_| Error::unsupported("PCRE match limit"))?;
                let replacements = utility::explode_option_split(&[("0", Some(&replace))], count);
                let mut n = 0;
                regex
                    .replace_with(subject.as_bytes(), None, |_| {
                        n += 1;
                        replacements
                            .get(n - 1)
                            .and_then(|r| r.get("0"))
                            .cloned()
                            .unwrap_or_default()
                            .into_bytes()
                    })
                    .map_err(|_| Error::unsupported("PCRE match limit"))?
            } else {
                typo3_core::php::str_replace(&search, &replace, &subject).into_bytes()
            };
            content = Value::String(String::from_utf8(replaced).map_err(|_| Error::NotUtf8)?);
        }
        Ok(content)
    }

    /// `getFieldVal()`.
    pub(crate) fn get_field_val(&self, field: &str) -> Value {
        if !field.contains("//") {
            return self.data.get(trim(field)).cloned().unwrap_or(Value::Null);
        }
        for section in typo3_core::php::trim_explode("//", field, true) {
            if let Some(value) = self.data.get(section)
                && !value.to_php_string().is_empty()
            {
                return value.clone();
            }
        }
        Value::from("")
    }

    /// `GeneralUtility::formatSize()`.
    fn format_size(
        &self,
        size: i64,
        labels: &str,
        base: i64,
        decimals: Option<i64>,
    ) -> Result<String, Error> {
        let labels = if labels.is_empty() || labels == "0" {
            "iec"
        } else {
            labels
        };
        let (base, labels): (i64, Vec<String>) = match labels {
            "iec" => (
                1024,
                [" ", " Ki", " Mi", " Gi", " Ti", " Pi", " Ei", " Zi", " Yi"]
                    .map(str::to_string)
                    .to_vec(),
            ),
            "si" => (
                1000,
                [" ", " k", " M", " G", " T", " P", " E", " Z", " Y"]
                    .map(str::to_string)
                    .to_vec(),
            ),
            other => (
                if base == 1000 || base == 1024 {
                    base
                } else {
                    1024
                },
                other
                    .replace('"', "")
                    .split('|')
                    .map(str::to_string)
                    .collect(),
            ),
        };
        let size = size.max(0) as f64;
        let base_f = base as f64;
        let mut multiplier = (if size != 0.0 { size.ln() } else { 0.0 } / base_f.ln()).floor();
        let units = size / base_f.powf(multiplier);
        if units > base_f * 0.9 {
            multiplier += 1.0;
        }
        multiplier = multiplier.min((labels.len() - 1) as f64);
        let units = size / base_f.powf(multiplier);
        let decimals = decimals.unwrap_or(if multiplier > 0.0 && units < 20.0 {
            2
        } else {
            0
        });
        Ok(format!(
            "{}{}",
            php::number::number_format(units, decimals, ".", ""),
            labels[multiplier as usize]
        ))
    }
}

/// `FrontendInterface::PATTERN_ENTRYIDENTIFIER` and `PATTERN_TAG`.
fn valid_cache_identifier(identifier: &str) -> bool {
    (1..=250).contains(&identifier.len())
        && identifier
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'%' | b'-' | b'&'))
}

/// An argument PHP's internal functions coerce: null becomes "" (deprecated), arrays fail.
fn string_argument(value: &Value, function: &str) -> Result<String, Error> {
    match value {
        Value::Array(_) => Err(Error::type_error(format!(
            "{function}(): Argument must be of type string, array given"
        ))),
        other => Ok(other.to_php_string()),
    }
}

/// `(string)$content === '' ? $GLOBALS['EXEC_TIME'] : (int)$content`.
fn date_error(error: typo3_fluid_typo3::Exception) -> Error {
    match typo3_fluid_typo3::is_unsupported(&error) {
        true => Error::Unsupported(error.message),
        false => Error::exception(error.code.unsigned_abs(), error.message),
    }
}

fn timestamp_of(content: &Value, exec_time: i64) -> i64 {
    if content.to_php_string().is_empty() {
        exec_time
    } else {
        content.to_int()
    }
}

/// The "chars|ellipsis|toSpace" options of `crop` and `cropHTML`.
fn crop_options(options: &str) -> (i64, String, bool) {
    let parts: Vec<&str> = options.split('|').collect();
    (
        php::string_to_int(parts[0]),
        trim(parts.get(1).copied().unwrap_or("")).to_string(),
        trim(parts.get(2).copied().unwrap_or("")) == "1",
    )
}

/// `mb_convert_encoding($s, 'utf-8', $charset)`: the bytes of `s` read in `charset`.
fn convert_to_utf8(s: &str, charset: &str) -> Result<String, Error> {
    let cp1252 = |b: u8| -> char {
        const HIGH: [char; 32] = [
            '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž',
            '\u{8F}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ',
            '\u{9D}', 'ž', 'Ÿ',
        ];
        if (0x80..0xA0).contains(&b) {
            HIGH[usize::from(b - 0x80)]
        } else {
            char::from(b)
        }
    };
    let latin9 = |b: u8| -> char {
        match b {
            0xA4 => '€',
            0xA6 => 'Š',
            0xA8 => 'š',
            0xB4 => 'Ž',
            0xB8 => 'ž',
            0xBC => 'Œ',
            0xBD => 'œ',
            0xBE => 'Ÿ',
            b => char::from(b),
        }
    };
    match charset {
        "utf-8" | "utf8" => Ok(s.to_string()),
        "iso-8859-1" | "latin1" | "iso8859-1" | "l1" => Ok(s.bytes().map(char::from).collect()),
        "iso-8859-15" | "latin9" | "iso8859-15" => Ok(s.bytes().map(latin9).collect()),
        "windows-1252" | "cp1252" => Ok(s.bytes().map(cp1252).collect()),
        "ascii" | "us-ascii" => Ok(s
            .bytes()
            .map(|b| if b.is_ascii() { b as char } else { '?' })
            .collect()),
        "big-5" | "big5" | "cp950" | "gb2312" | "euc-cn" | "gbk" | "cp936" | "gb18030"
        | "euc-jp" | "euc-kr" | "euc-tw" | "shift_jis" | "sjis" | "sjis-win" | "cp932"
        | "koi8-r" | "koi8-u" | "windows-1251" | "cp1251" | "cp866" | "iso-8859-2"
        | "iso-8859-3" | "iso-8859-4" | "iso-8859-5" | "iso-8859-6" | "iso-8859-7"
        | "iso-8859-8" | "iso-8859-9" | "iso-8859-10" | "iso-8859-13" | "iso-8859-14"
        | "iso-8859-16" | "windows-1254" | "cp1254"
            if s.is_ascii() =>
        {
            Ok(s.to_string())
        }
        other => Err(Error::unsupported(format!(
            "mb_convert_encoding() from {other}"
        ))),
    }
}
