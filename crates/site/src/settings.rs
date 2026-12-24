//! `TYPO3\CMS\Core\Settings`: setting definitions, the setting types with their value
//! coercion, `SettingsFactory`, `SiteSettingsProvider`, `SiteSettings` and categories.

use std::cmp::Ordering;
use std::sync::LazyLock;

use indexmap::IndexMap;
use regex::Regex;

use crate::Error;
use crate::uri::filter_validate_url;
use crate::value::{
    Array, Key, Value, flatten_plain, float_to_int, float_to_string, get_value_by_path, identical,
    path_segments, remove_by_path, set_value_by_path,
};

pub const INVALID_SETTING_DEFINITION_EXCEPTION: &str =
    "TYPO3\\CMS\\Core\\Settings\\InvalidSettingDefinitionException";

/// `SettingDefinition`.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingDefinition {
    pub key: String,
    pub r#type: String,
    pub default: Value,
    pub label: String,
    pub description: Option<String>,
    pub readonly: bool,
    pub r#enum: Array,
    pub category: Option<String>,
    pub tags: Array,
    pub options: Array,
}

/// A constructor parameter as `ReflectionParameter` describes it.
pub(crate) struct Parameter {
    pub name: &'static str,
    /// Accepted PHP types ("string", "int", "float", "bool", "array", "object"); empty = mixed.
    pub types: &'static [&'static str],
    pub nullable: bool,
    pub optional: bool,
}

impl Parameter {
    /// Whether a strict-types call accepts the value.
    fn accepts(&self, value: &Value) -> bool {
        if value.is_null() {
            return self.nullable;
        }
        self.types.is_empty()
            || self.types.iter().any(|ty| {
                matches!(
                    (*ty, value),
                    ("string", Value::String(_))
                        | ("int", Value::Int(_))
                        | ("bool", Value::Bool(_))
                        | ("float", Value::Float(_) | Value::Int(_))
                        | ("array", Value::Array(_))
                        | ("object", Value::Object(_))
                )
            })
    }

    /// `YamlSetDefinitionProvider::typeMatches()`, which compares `gettype()` with type names,
    /// so only "string" and "array" ever match.
    fn type_matches(&self, value: &Value) -> bool {
        self.types
            .iter()
            .any(|ty| *ty != "object" && *ty == value.gettype())
    }
}

/// Checks a named-argument constructor call (`new X(...$arguments)`) under strict types.
/// On failure returns what `getObjectConstructionErrors()` reports.
pub(crate) fn check_construction(
    arguments: &Array,
    parameters: &[Parameter],
) -> Result<(), String> {
    let known = |key: &Key| {
        parameters
            .iter()
            .any(|parameter| key.as_str() == Some(parameter.name))
    };
    let throws = arguments.keys().any(|key| !known(key))
        || parameters
            .iter()
            .any(|parameter| match arguments.get(parameter.name) {
                None => !parameter.optional,
                Some(value) => !parameter.accepts(value),
            });
    if !throws {
        return Ok(());
    }
    let mut rest = arguments.clone();
    let mut missing = Vec::new();
    let mut type_errors = Vec::new();
    for parameter in parameters {
        if arguments.isset(parameter.name) {
            let value = rest.remove(parameter.name).expect("argument");
            if !parameter.type_matches(&value) {
                type_errors.push(parameter.name);
            }
        } else if !parameter.optional {
            missing.push(parameter.name);
        }
    }
    let mut errors = Vec::new();
    if !missing.is_empty() {
        errors.push(format!("Missing properties: {}", missing.join(", ")));
    }
    if !rest.is_empty() {
        let names: Vec<String> = rest.keys().map(Key::to_php_string).collect();
        errors.push(format!("Invalid properties: {}", names.join(", ")));
    }
    if !type_errors.is_empty() {
        errors.push(format!("Invalid type: {}", type_errors.join(", ")));
    }
    Err(if errors.is_empty() {
        "Invalid arguments".to_string()
    } else {
        errors.join("; ")
    })
}

const SETTING_DEFINITION_PARAMETERS: &[Parameter] = &[
    Parameter {
        name: "key",
        types: &["string"],
        nullable: false,
        optional: false,
    },
    Parameter {
        name: "type",
        types: &["string"],
        nullable: false,
        optional: false,
    },
    Parameter {
        name: "default",
        types: &["string", "int", "float", "bool", "array", "object"],
        nullable: true,
        optional: false,
    },
    Parameter {
        name: "label",
        types: &["string"],
        nullable: false,
        optional: false,
    },
    Parameter {
        name: "description",
        types: &["string"],
        nullable: true,
        optional: true,
    },
    Parameter {
        name: "readonly",
        types: &["bool"],
        nullable: false,
        optional: true,
    },
    Parameter {
        name: "enum",
        types: &["array"],
        nullable: false,
        optional: true,
    },
    Parameter {
        name: "category",
        types: &["string"],
        nullable: true,
        optional: true,
    },
    Parameter {
        name: "tags",
        types: &["array"],
        nullable: false,
        optional: true,
    },
    Parameter {
        name: "options",
        types: &["array"],
        nullable: false,
        optional: true,
    },
];

impl SettingDefinition {
    /// `new SettingDefinition(...$arguments)`; the error is `getObjectConstructionErrors()`.
    pub fn from_arguments(arguments: &Array) -> Result<Self, String> {
        check_construction(arguments, SETTING_DEFINITION_PARAMETERS)?;
        let string = |name: &str| {
            arguments
                .get(name)
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        let array = |name: &str| {
            arguments
                .get(name)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        };
        Ok(Self {
            key: string("key").unwrap_or_default(),
            r#type: string("type").unwrap_or_default(),
            default: arguments.get("default").cloned().unwrap_or(Value::Null),
            label: string("label").unwrap_or_default(),
            description: string("description"),
            readonly: matches!(arguments.get("readonly"), Some(Value::Bool(true))),
            r#enum: array("enum"),
            category: string("category"),
            tags: array("tags"),
            options: array("options"),
        })
    }

    fn option(&self, name: &str) -> Option<&Value> {
        self.options.get(name)
    }
}

/// `CategoryDefinition`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CategoryDefinition {
    pub key: String,
    pub label: String,
    pub description: Option<String>,
    pub icon: Option<String>,
    pub parent: Option<String>,
}

const CATEGORY_DEFINITION_PARAMETERS: &[Parameter] = &[
    Parameter {
        name: "key",
        types: &["string"],
        nullable: false,
        optional: false,
    },
    Parameter {
        name: "label",
        types: &["string"],
        nullable: false,
        optional: false,
    },
    Parameter {
        name: "description",
        types: &["string"],
        nullable: true,
        optional: true,
    },
    Parameter {
        name: "icon",
        types: &["string"],
        nullable: true,
        optional: true,
    },
    Parameter {
        name: "parent",
        types: &["string"],
        nullable: true,
        optional: true,
    },
];

impl CategoryDefinition {
    /// `new CategoryDefinition(...$arguments)`.
    pub fn from_arguments(arguments: &Array) -> Result<Self, String> {
        check_construction(arguments, CATEGORY_DEFINITION_PARAMETERS)?;
        let string = |name: &str| {
            arguments
                .get(name)
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        Ok(Self {
            key: string("key").unwrap_or_default(),
            label: string("label").unwrap_or_default(),
            description: string("description"),
            icon: string("icon"),
            parent: string("parent"),
        })
    }
}

/// The value type of a `SettingsTypeOption`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OptionType {
    String,
    Int,
    Number,
}

impl OptionType {
    fn name(self) -> &'static str {
        match self {
            OptionType::String => "string",
            OptionType::Int => "int",
            OptionType::Number => "number",
        }
    }

    fn accepts(self, value: &Value) -> bool {
        match self {
            OptionType::String => matches!(value, Value::String(_)),
            OptionType::Int => matches!(value, Value::Int(_)),
            OptionType::Number => matches!(value, Value::Int(_) | Value::Float(_)),
        }
    }
}

/// The registered `settings.type` services.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsType {
    Bool,
    Color,
    Int,
    Number,
    Page,
    StringList,
    String,
    Text,
    Url,
}

impl SettingsType {
    /// `SettingsTypeRegistry::get()`.
    pub fn get(name: &str) -> Option<Self> {
        Some(match name {
            "bool" => SettingsType::Bool,
            "color" => SettingsType::Color,
            "int" => SettingsType::Int,
            "number" => SettingsType::Number,
            "page" => SettingsType::Page,
            "stringlist" => SettingsType::StringList,
            "string" => SettingsType::String,
            "text" => SettingsType::Text,
            "url" => SettingsType::Url,
            _ => return None,
        })
    }

    /// `getJavaScriptModule()`.
    pub fn java_script_module(self) -> &'static str {
        match self {
            SettingsType::Bool => "@typo3/backend/settings/type/bool.js",
            SettingsType::Color => "@typo3/backend/settings/type/color.js",
            SettingsType::Int => "@typo3/backend/settings/type/int.js",
            SettingsType::Number => "@typo3/backend/settings/type/number.js",
            SettingsType::Page => "@typo3/backend/settings/type/page.js",
            SettingsType::StringList => "@typo3/backend/settings/type/stringlist.js",
            SettingsType::String | SettingsType::Text => "@typo3/backend/settings/type/string.js",
            SettingsType::Url => "@typo3/backend/settings/type/url.js",
        }
    }

    /// `getSupportedOptions()` of types implementing `SettingsTypeOptionAwareInterface`.
    fn supported_options(self) -> Option<&'static [(&'static str, OptionType)]> {
        match self {
            SettingsType::Int => Some(&[
                ("min", OptionType::Int),
                ("max", OptionType::Int),
                ("step", OptionType::Int),
            ]),
            SettingsType::Number => Some(&[
                ("min", OptionType::Number),
                ("max", OptionType::Number),
                ("step", OptionType::Number),
            ]),
            SettingsType::String | SettingsType::Text => {
                Some(&[("min", OptionType::Int), ("max", OptionType::Int)])
            }
            SettingsType::Url => Some(&[("pattern", OptionType::String)]),
            _ => None,
        }
    }

    pub fn validate(self, value: &Value, definition: &SettingDefinition) -> bool {
        match self {
            SettingsType::Bool => bool_from(value).is_some(),
            SettingsType::Color => {
                validate_string(value, definition)
                    && normalize_color(&transform_string(value)).is_some()
            }
            SettingsType::Int => validate_int(value, definition),
            SettingsType::Number => validate_number(value, definition),
            SettingsType::Page => page_from(value).is_some(),
            SettingsType::StringList => {
                string_list(value).is_some_and(|list| validate_string_list(&list, definition))
            }
            SettingsType::String | SettingsType::Text => validate_string(value, definition),
            SettingsType::Url => validate_url(value, definition),
        }
    }

    /// `transformValue()` of a value that passed `validate()`.
    pub fn transform_value(self, value: &Value, definition: &SettingDefinition) -> Value {
        if !self.validate(value, definition) {
            return definition.default.clone();
        }
        match self {
            SettingsType::Bool => Value::Bool(bool_from(value).unwrap_or(false)),
            SettingsType::Color => normalize_color(&transform_string(value))
                .map_or_else(|| definition.default.clone(), Value::String),
            SettingsType::Int => Value::Int(value.to_int()),
            SettingsType::Number => match value {
                Value::String(string) if can_be_interpreted_as_integer(value) => {
                    Value::Int(crate::value::string_to_int(string))
                }
                Value::String(string) => Value::Float(crate::value::string_to_float(string)),
                value => value.clone(),
            },
            SettingsType::Page => Value::Int(value.to_int()),
            SettingsType::StringList => {
                let list = string_list(value).unwrap_or_default();
                Value::Array(
                    list.into_iter()
                        .map(|(key, item)| (key, Value::String(transform_string(&item))))
                        .collect(),
                )
            }
            SettingsType::String | SettingsType::Text => Value::String(transform_string(value)),
            SettingsType::Url => Value::String(value.to_php_string()),
        }
    }

    /// `validateOptions()`.
    fn validate_options(self, definition: &SettingDefinition) -> bool {
        let option = |name: &str| {
            definition
                .option(name)
                .filter(|value| !value.is_null())
                .map(number)
        };
        match self {
            SettingsType::Int => {
                let (min, max, step) = (option("min"), option("max"), option("step"));
                if let (Some(min), Some(max)) = (min, max)
                    && min.compare(max) == Ordering::Greater
                {
                    return false;
                }
                if let (Some(min), Some(max), Some(step)) = (min, max, step) {
                    let range = max.sub(min);
                    if range.compare(step) == Ordering::Less {
                        return false;
                    }
                    if step.to_int() == 0 || range.to_int().wrapping_rem(step.to_int()) != 0 {
                        return false;
                    }
                }
                true
            }
            SettingsType::Number => {
                let (min, max, step) = (option("min"), option("max"), option("step"));
                if let (Some(min), Some(max)) = (min, max)
                    && min.compare(max) == Ordering::Greater
                {
                    return false;
                }
                if let (Some(min), Some(max), Some(step)) = (min, max, step) {
                    let range = max.sub(min);
                    if range.compare(step) == Ordering::Less {
                        return false;
                    }
                    let steps = range.div(step);
                    if steps.int_string() != steps.to_php_string() {
                        return false;
                    }
                }
                true
            }
            SettingsType::String | SettingsType::Text => {
                let (min, max) = (option("min"), option("max"));
                if min.is_some_and(|min| min.compare(Number::Int(0)) == Ordering::Less)
                    || max.is_some_and(|max| max.compare(Number::Int(1)) == Ordering::Less)
                {
                    return false;
                }
                !matches!((min, max), (Some(min), Some(max)) if min.compare(max) == Ordering::Greater)
            }
            SettingsType::Url => match definition.option("pattern") {
                Some(pattern) => url_pattern(&pattern.to_php_string()).is_some(),
                None => true,
            },
            _ => true,
        }
    }
}

/// `SettingDefinitionValidation::validate()`.
pub fn validate_definition(definition: &SettingDefinition) -> Result<(), Error> {
    let error = |code: i64, message: String| {
        Err(Error::new(
            INVALID_SETTING_DEFINITION_EXCEPTION,
            code,
            message,
        ))
    };
    let (key, type_name) = (&definition.key, &definition.r#type);
    let Some(settings_type) = SettingsType::get(type_name) else {
        return error(
            1732181103,
            format!("Invalid settings type \"{type_name}\" in setting \"{key}\""),
        );
    };
    if let Some(supported) = settings_type.supported_options() {
        let mut options = definition.options.clone();
        for (name, option_type) in supported {
            let Some(value) = definition.options.get(*name) else {
                continue;
            };
            if !option_type.accepts(value) {
                return error(
                    1732181109,
                    format!(
                        "Invalid value for option \"{name}\" in setting \"{key}\": expected {}, got {}",
                        option_type.name(),
                        value.gettype()
                    ),
                );
            }
            options.remove(*name);
        }
        if !options.is_empty() {
            let unsupported: Vec<String> = options.keys().map(Key::to_php_string).collect();
            let names: Vec<&str> = supported.iter().map(|(name, _)| *name).collect();
            return error(
                1732181108,
                format!(
                    "Unsupported options [{}] for type \"{type_name}\" in setting \"{key}\". Supported options: [{}]",
                    unsupported.join(", "),
                    names.join(", ")
                ),
            );
        }
        if !settings_type.validate_options(definition) {
            return error(
                1752821671,
                format!(
                    "Setting definition options for type \"{type_name}\" in setting \"{key}\" could not be validated."
                ),
            );
        }
    }
    if !settings_type.validate(&definition.default, definition) {
        return error(
            1732181102,
            format!("Invalid default value in setting \"{key}\""),
        );
    }
    Ok(())
}

/// An `int|float` operand of PHP arithmetic.
#[derive(Debug, Clone, Copy)]
enum Number {
    Int(i64),
    Float(f64),
}

fn number(value: &Value) -> Number {
    match value {
        Value::Float(float) => Number::Float(*float),
        value => Number::Int(value.to_int()),
    }
}

impl Number {
    fn to_float(self) -> f64 {
        match self {
            Number::Int(int) => int as f64,
            Number::Float(float) => float,
        }
    }

    fn to_int(self) -> i64 {
        match self {
            Number::Int(int) => int,
            Number::Float(float) => float_to_int(float),
        }
    }

    fn compare(self, other: Number) -> Ordering {
        match (self, other) {
            (Number::Int(a), Number::Int(b)) => a.cmp(&b),
            (a, b) => a
                .to_float()
                .partial_cmp(&b.to_float())
                .unwrap_or(Ordering::Equal),
        }
    }

    fn sub(self, other: Number) -> Number {
        match (self, other) {
            (Number::Int(a), Number::Int(b)) => a
                .checked_sub(b)
                .map_or(Number::Float(a as f64 - b as f64), Number::Int),
            (a, b) => Number::Float(a.to_float() - b.to_float()),
        }
    }

    fn div(self, other: Number) -> Number {
        match (self, other) {
            (Number::Int(a), Number::Int(b)) if b != 0 && a.wrapping_rem(b) == 0 => {
                Number::Int(a / b)
            }
            (a, b) => Number::Float(a.to_float() / b.to_float()),
        }
    }

    fn to_php_string(self) -> String {
        match self {
            Number::Int(int) => int.to_string(),
            Number::Float(float) => float_to_string(float),
        }
    }

    /// `(string)(int)$number`.
    fn int_string(self) -> String {
        self.to_int().to_string()
    }
}

/// `MathUtility::canBeInterpretedAsInteger()`.
pub fn can_be_interpreted_as_integer(value: &Value) -> bool {
    match value {
        Value::Int(_) => true,
        Value::Bool(bool) => *bool,
        Value::String(string) => crate::value::string_to_int(string).to_string() == *string,
        Value::Float(float) => {
            !float.is_nan() && float_to_int(*float).to_string() == float_to_string(*float)
        }
        _ => false,
    }
}

static FLOAT_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A[+-]?(([0-9]+|([0-9]*[\.][0-9]+)|([0-9]+[\.][0-9]*))([eE][+-]?[0-9]+)?)\n?\z")
        .expect("float pattern")
});

/// `MathUtility::canBeInterpretedAsFloat()`.
pub fn can_be_interpreted_as_float(value: &Value) -> bool {
    match value {
        Value::String(string) if string.is_empty() => false,
        Value::Array(_) | Value::Object(_) => false,
        value => FLOAT_PATTERN.is_match(&value.to_php_string()),
    }
}

fn bool_from(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(bool) => Some(*bool),
        Value::Int(0) => Some(false),
        Value::Int(1) => Some(true),
        Value::String(string) => match string.as_str() {
            "0" | "false" | "off" | "no" => Some(false),
            "1" | "true" | "on" | "yes" => Some(true),
            _ => None,
        },
        _ => None,
    }
}

fn page_from(value: &Value) -> Option<i64> {
    match value {
        Value::Int(int) => Some(*int),
        Value::String(_) if can_be_interpreted_as_integer(value) => Some(value.to_int()),
        _ => None,
    }
}

/// `IntType::validate()`.
fn validate_int(value: &Value, definition: &SettingDefinition) -> bool {
    let int = match value {
        Value::Int(int) => *int,
        Value::String(_) if can_be_interpreted_as_integer(value) => value.to_int(),
        _ => return false,
    };
    if let Some(min) = definition.option("min")
        && Number::Int(int).compare(number(min)) == Ordering::Less
    {
        return false;
    }
    if let Some(max) = definition.option("max")
        && Number::Int(int).compare(number(max)) == Ordering::Greater
    {
        return false;
    }
    if let Some(step) = definition.option("step") {
        let base = definition.option("min").map_or(Number::Int(0), number);
        let step = number(step).to_int();
        let difference = base.sub(Number::Int(value.to_int())).to_int();
        if step == 0 || difference.wrapping_rem(step) != 0 {
            return false;
        }
    }
    true
}

/// `NumberType::validate()`.
fn validate_number(value: &Value, definition: &SettingDefinition) -> bool {
    let numeric = match value {
        Value::Int(_) | Value::Float(_) => value.to_float(),
        Value::String(_)
            if can_be_interpreted_as_integer(value) || can_be_interpreted_as_float(value) =>
        {
            value.to_float()
        }
        _ => return false,
    };
    if let Some(min) = definition.option("min")
        && Number::Float(numeric).compare(number(min)) == Ordering::Less
    {
        return false;
    }
    if let Some(max) = definition.option("max")
        && Number::Float(numeric).compare(number(max)) == Ordering::Greater
    {
        return false;
    }
    if let Some(step) = definition.option("step") {
        let base = definition.option("min").map_or(Number::Float(0.0), number);
        let offset = base.sub(Number::Float(numeric)).to_float() / number(step).to_float();
        if float_to_int(offset).to_string() != float_to_string(offset) {
            return false;
        }
    }
    true
}

/// `StringType::validate()`.
fn validate_string(value: &Value, definition: &SettingDefinition) -> bool {
    if matches!(value, Value::Object(_)) {
        return false;
    }
    let length = value.to_php_string().chars().count() as i64;
    if let Some(min) = definition.option("min")
        && length < min.to_int()
    {
        return false;
    }
    if let Some(max) = definition.option("max")
        && length > max.to_int()
    {
        return false;
    }
    true
}

/// `StringType::transformValue()` of a valid value.
fn transform_string(value: &Value) -> String {
    match value {
        Value::Bool(true) => "true".to_string(),
        Value::Bool(false) => "false".to_string(),
        value => value.to_php_string(),
    }
}

/// `StringListType::decodeJsonAsFallback()`, `None` unless it yields an array.
fn string_list(value: &Value) -> Option<Array> {
    match value {
        Value::Array(array) => Some(array.clone()),
        Value::String(string) => match crate::value::json_decode(string, 2)? {
            Value::Array(array) => Some(array),
            _ => None,
        },
        _ => None,
    }
}

fn validate_string_list(list: &Array, definition: &SettingDefinition) -> bool {
    list.is_list() && list.values().all(|item| validate_string(item, definition))
}

/// `ColorType::doColorNormalization()`.
fn normalize_color(value: &str) -> Option<String> {
    let explode = |delimiter: &str, s: &str| -> Vec<String> {
        typo3_core::php::trim_explode(delimiter, s, false)
            .into_iter()
            .map(str::to_string)
            .collect()
    };
    if let Some(inner) = value
        .strip_prefix("rgb(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        let mut values = explode(",", inner);
        if values.len() == 1 {
            let slashed = explode("/", &values[0]);
            if slashed.len() == 2 {
                let mut rgba = explode(" ", &slashed[0]);
                rgba.push(slashed[1].clone());
                return normalize_rgba(rgba);
            }
            values = explode(" ", &slashed[0]);
        }
        if values.len() != 3 || !values.iter().all(|value| is_color_channel(value)) {
            return None;
        }
        return Some(format!("rgb({})", values.join(",")));
    }
    if let Some(inner) = value
        .strip_prefix("rgba(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        return normalize_rgba(explode(",", inner));
    }
    let hex = value.strip_prefix('#')?;
    (matches!(hex.len(), 3 | 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| format!("#{hex}"))
}

fn is_color_channel(value: &str) -> bool {
    let value = Value::String(value.to_string());
    can_be_interpreted_as_integer(&value) && (0..=255).contains(&value.to_int())
}

fn normalize_rgba(mut values: Vec<String>) -> Option<String> {
    if values.len() != 4 {
        return None;
    }
    let alpha = values.pop()?;
    let alpha_value = Value::String(alpha.clone());
    if !can_be_interpreted_as_float(&alpha_value) || !(0.0..=1.0).contains(&alpha_value.to_float())
    {
        return None;
    }
    if !values.iter().all(|value| is_color_channel(value)) {
        return None;
    }
    values.push(alpha);
    Some(format!("rgba({})", values.join(",")))
}

/// The `pattern` option as `'/' . str_replace('/', '\/', $pattern) . '/'` compiles.
fn url_pattern(pattern: &str) -> Option<Regex> {
    Regex::new(pattern).ok()
}

/// `UrlType::validate()`.
fn validate_url(value: &Value, definition: &SettingDefinition) -> bool {
    match value {
        Value::Null => true,
        Value::String(string) if string.is_empty() => true,
        Value::String(string) => {
            filter_validate_url(string)
                && definition.option("pattern").is_none_or(|pattern| {
                    url_pattern(&pattern.to_php_string())
                        .is_some_and(|regex| regex.is_match(string))
                })
        }
        _ => false,
    }
}

/// `SettingValue`.
#[derive(Debug, Clone)]
struct SettingValue<'a> {
    value: Value,
    key: String,
    definition: Option<&'a SettingDefinition>,
}

/// `SiteSettingsProvider`: values of a set or a site, with the definitions known so far.
pub struct SiteSettingsProvider<'a> {
    pub settings: &'a Array,
    pub definitions: &'a [SettingDefinition],
}

impl<'a> SiteSettingsProvider<'a> {
    fn provided_settings(
        &self,
        current: &IndexMap<Key, &'a SettingDefinition>,
    ) -> Vec<SettingValue<'a>> {
        let defaults = self.definitions.iter().map(|definition| SettingValue {
            value: definition.default.clone(),
            key: definition.key.clone(),
            definition: Some(definition),
        });
        let mut settings = Vec::new();
        let mut tree = self.settings.clone();
        for (key, value) in self.settings.iter() {
            if let Some(definition) = current.get(key) {
                settings.push(SettingValue {
                    value: value.clone(),
                    key: key.to_php_string(),
                    definition: Some(definition),
                });
                tree.remove(key.clone());
            }
        }
        let mut legacy = Vec::new();
        for definition in current.values() {
            if tree.is_empty() {
                break;
            }
            let Some(value) = get_value_by_path(&tree, &definition.key, '.').cloned() else {
                continue;
            };
            remove_by_path(&mut tree, &definition.key, '.');
            legacy.push(SettingValue {
                value,
                key: definition.key.clone(),
                definition: Some(definition),
            });
        }
        for (key, value) in flatten_plain(&tree) {
            legacy.push(SettingValue {
                value,
                key: key.to_php_string(),
                definition: None,
            });
        }
        defaults.chain(legacy).chain(settings).collect()
    }
}

/// `SettingsFactory::resolveSettings()`: the last valid value per key wins, the map is
/// built from the end, so later provided keys come first.
pub fn resolve_settings(providers: &[SiteSettingsProvider<'_>]) -> Array {
    let mut definitions: IndexMap<Key, &SettingDefinition> = IndexMap::new();
    let mut settings = Vec::new();
    for provider in providers {
        for definition in provider.definitions {
            definitions.insert(Key::from(definition.key.as_str()), definition);
        }
        settings.extend(provider.provided_settings(&definitions));
    }
    let mut map = Array::new();
    for setting in settings.iter().rev() {
        let key = Key::from(setting.key.as_str());
        if map.contains_key(key.clone()) {
            continue;
        }
        let mut value = setting.value.clone();
        if let Some(definition) = setting.definition {
            let Some(settings_type) = SettingsType::get(&definition.r#type) else {
                continue;
            };
            if !settings_type.validate(&value, definition) {
                continue;
            }
            value = settings_type.transform_value(&value, definition);
        }
        map.insert(key, value);
    }
    map
}

/// `SettingsFactory::createSettingsFromFormData()`: values that are not valid become the default,
/// those of read-only settings are ignored.
pub fn settings_from_form_data(
    settings: &Array,
    definitions: &IndexMap<Key, &SettingDefinition>,
) -> Result<Array, Error> {
    let mut result = Array::new();
    for (key, value) in settings.iter() {
        let Some(definition) = definitions.get(key) else {
            return Err(Error::new(
                "RuntimeException",
                1724067004,
                format!("Unexpected setting {} is not defined", key.to_php_string()),
            ));
        };
        if definition.readonly {
            continue;
        }
        let Some(settings_type) = SettingsType::get(&definition.r#type) else {
            return Err(Error::new(
                "RuntimeException",
                1712437727,
                format!("Setting type {} is not defined.", definition.r#type),
            ));
        };
        let value = if settings_type.validate(value, definition) {
            settings_type.transform_value(value, definition)
        } else {
            definition.default.clone()
        };
        result.insert(key.clone(), value);
    }
    Ok(result)
}

/// `SettingsDiff`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SettingsDiff {
    pub settings: Array,
    pub changes: Vec<String>,
    pub deletions: Vec<String>,
}

impl SettingsDiff {
    /// `SettingsDiff::create()`: the current settings with the target ones; those with their
    /// default value are removed when `defaults` are given.
    pub fn create(current: &Array, target: &Array, defaults: Option<&SiteSettings>) -> Self {
        let mut settings = current.clone();
        let mut changes = Vec::new();
        let mut deletions = Vec::new();
        for (key, value) in target.iter() {
            let path = key.to_php_string();
            if let Some(defaults) = defaults
                && identical(value, defaults.get(&path).unwrap_or(&Value::Null))
            {
                if get_value_by_path(&settings, &path, '.').is_some() {
                    remove_with_ancestors(&mut settings, &path);
                    deletions.push(path.clone());
                }
                if settings.remove(key.clone()).is_some() {
                    deletions.push(path);
                }
                continue;
            }
            if path.contains('.') && get_value_by_path(&settings, &path, '.').is_some() {
                remove_with_ancestors(&mut settings, &path);
            }
            if settings
                .get(key.clone())
                .is_none_or(|existing| !identical(existing, value))
            {
                settings.insert(key.clone(), value.clone());
                changes.push(path);
            }
        }
        Self {
            settings,
            changes,
            deletions,
        }
    }

    /// `json_encode($diff)`.
    pub fn to_json(&self) -> String {
        let list = |names: &[String]| {
            Value::Array(Array::list(
                names.iter().map(|name| Value::from(name.as_str())),
            ))
        };
        let mut object = Array::new();
        object.insert("settings", Value::Array(self.settings.clone()));
        object.insert("changes", list(&self.changes));
        object.insert("deletions", list(&self.deletions));
        crate::value::json_encode(&Value::Array(object)).unwrap_or_default()
    }
}

/// `removeByPathWithAncestors()`: arrays that are empty afterwards are removed, too.
fn remove_with_ancestors(array: &mut Array, path: &str) {
    remove_by_path(array, path, '.');
    if let Some((parent, _)) = path.rsplit_once('.')
        && matches!(get_value_by_path(array, parent, '.'), Some(Value::Array(rest)) if rest.is_empty())
    {
        remove_with_ancestors(array, parent);
    }
}

/// `SiteSettings`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SiteSettings {
    settings: Array,
    tree: Array,
    flattened_array_values: Array,
}

impl SiteSettings {
    /// `SiteSettings::create()`.
    pub fn create(settings: Array) -> Result<Self, Error> {
        let mut tree = Array::new();
        let mut flattened = Array::new();
        for (key, value) in settings.iter() {
            let path = key.to_php_string();
            if path.is_empty() {
                return Err(Error::new(
                    "RuntimeException",
                    1341406194,
                    "Path must not be empty",
                ));
            }
            if path_segments(&path, '.').iter().any(String::is_empty) {
                return Err(Error::new(
                    "RuntimeException",
                    1341406846,
                    "Invalid path segment specified",
                ));
            }
            set_value_by_path(&mut tree, &path, value.clone(), '.');
            if let Value::Array(array) = value {
                for (flat_key, flat_value) in flatten_plain(array) {
                    flattened.insert(format!("{path}.{}", flat_key.to_php_string()), flat_value);
                }
            }
        }
        Ok(Self {
            settings,
            tree,
            flattened_array_values: flattened,
        })
    }

    /// `SiteSettings::createFromSettingsTree()`.
    pub fn from_settings_tree(tree: Array) -> Self {
        Self {
            settings: flatten_plain(&tree),
            tree,
            flattened_array_values: Array::new(),
        }
    }

    pub fn has(&self, identifier: &str) -> bool {
        self.settings.contains_key(identifier)
            || self.tree.contains_key(identifier)
            || self.flattened_array_values.contains_key(identifier)
    }

    pub fn is_empty(&self) -> bool {
        self.settings.is_empty()
    }

    pub fn get(&self, identifier: &str) -> Option<&Value> {
        if let Some(value) = self.settings.get(identifier) {
            return Some(value);
        }
        self.flattened_array_values
            .get(identifier)
            .filter(|value| !value.is_null())
            .or_else(|| self.tree.get(identifier).filter(|value| !value.is_null()))
    }

    /// `getAll()`: the settings tree.
    pub fn all(&self) -> &Array {
        &self.tree
    }

    /// `getMap()`.
    pub fn map(&self) -> &Array {
        &self.settings
    }

    pub fn identifiers(&self) -> Vec<Key> {
        self.settings.keys().cloned().collect()
    }

    /// `getAllFlat()`.
    pub fn all_flat(&self) -> Array {
        let mut flat = Array::new();
        let scalars = self
            .settings
            .iter()
            .filter(|(_, value)| !matches!(value, Value::Array(_)));
        for (key, value) in self.flattened_array_values.iter().chain(scalars) {
            match key {
                Key::Int(_) => flat.push(value.clone()),
                Key::String(_) => flat.insert(key.clone(), value.clone()),
            }
        }
        flat
    }
}

/// `Category`.
#[derive(Debug, Clone, PartialEq)]
pub struct Category<'a> {
    pub key: String,
    pub label: String,
    pub description: Option<String>,
    pub icon: Option<String>,
    pub settings: Vec<&'a SettingDefinition>,
    pub categories: Vec<Category<'a>>,
}

/// `CategoryAccumulator::getCategories()`.
pub fn accumulate_categories<'a>(
    category_definitions: &[&CategoryDefinition],
    settings_definitions: &[&'a SettingDefinition],
) -> Result<Vec<Category<'a>>, Error> {
    struct Node {
        children: Vec<String>,
        parent: Option<String>,
        definition: CategoryDefinition,
    }
    let mut categories: IndexMap<String, Node> = IndexMap::new();
    for definition in category_definitions {
        categories.insert(
            definition.key.clone(),
            Node {
                children: Vec::new(),
                parent: definition.parent.clone(),
                definition: (*definition).clone(),
            },
        );
    }
    for definition in category_definitions {
        let Some(parent) = &definition.parent else {
            continue;
        };
        let Some(node) = categories.get_mut(parent) else {
            return Err(Error::new(
                "RuntimeException",
                1716291554,
                format!("Missing parent category: {parent}"),
            ));
        };
        node.children.push(definition.key.clone());
    }
    let mut categorized: IndexMap<String, Vec<&'a SettingDefinition>> = IndexMap::new();
    for definition in settings_definitions {
        let category = definition.category.clone().unwrap_or_default();
        let category = if categories.contains_key(&category) {
            category
        } else {
            "other".to_string()
        };
        categorized.entry(category).or_default().push(definition);
    }
    if categorized.contains_key("other") {
        categories.insert(
            "other".to_string(),
            Node {
                children: Vec::new(),
                parent: None,
                definition: CategoryDefinition {
                    key: "other".to_string(),
                    label: "LLL:EXT:backend/Resources/Private/Language/locallang_sitesettings.xlf:categories.other".to_string(),
                    description: Some(String::new()),
                    icon: None,
                    parent: None,
                },
            },
        );
    }
    fn instance<'a>(
        categories: &IndexMap<String, Node>,
        key: &str,
        categorized: &IndexMap<String, Vec<&'a SettingDefinition>>,
    ) -> Category<'a> {
        let node = &categories[key];
        Category {
            key: node.definition.key.clone(),
            label: node.definition.label.clone(),
            description: node.definition.description.clone(),
            icon: node.definition.icon.clone(),
            settings: categorized.get(key).cloned().unwrap_or_default(),
            categories: node
                .children
                .iter()
                .map(|child| instance(categories, child, categorized))
                .collect(),
        }
    }
    Ok(categories
        .iter()
        .filter(|(_, node)| node.parent.is_none())
        .map(|(key, _)| instance(&categories, key, &categorized))
        .collect())
}
