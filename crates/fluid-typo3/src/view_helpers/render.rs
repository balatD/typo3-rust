//! `f:render.contentArea`, `f:render.record` and `f:render.text`: records of the Record API
//! rendered with the frontend's content object renderer.

use std::rc::Rc;

use typo3_fluid::view_helper::ArgumentDefinitions;
use typo3_fluid::{
    Exception, Invocation, ScopedVariableProvider, StandardVariableProvider, ViewHelper,
};
use typo3_php::{Array, Key, Value};

use super::{arg, arg_default, arg_required, class, request, services, string};
use crate::Result;

pub(super) const RECORD_INTERFACE: &str = "TYPO3\\CMS\\Core\\Domain\\RecordInterface";
const CONTENT_AREA: &str = "TYPO3\\CMS\\Core\\Page\\ContentArea";
const PAGE_INFORMATION: &str = "TYPO3\\CMS\\Frontend\\Page\\PageInformation";

fn call(object: &Value, method: &str, arguments: Vec<Value>) -> Result<Value> {
    match object {
        Value::Object(object) => Ok(object.call_method(method, arguments)?),
        _ => Ok(Value::Null),
    }
}

/// `RecordViewHelper::renderRecord()`.
fn render_record(this: &Invocation, record: &Value) -> Result<String> {
    let Some(request) = request(this) else {
        return Err(super::runtime(
            "Required request not found in RenderingContext",
            1769508877,
        ));
    };
    let table = string(&call(record, "getMainType", Vec::new())?)?;
    let raw = call(record, "getRawRecord", Vec::new())?;
    let data = match call(&raw, "toArray", vec![Value::Bool(true)])? {
        Value::Array(data) => data,
        _ => match call(record, "toArray", Vec::new())? {
            Value::Array(data) => data,
            _ => Array::new(),
        },
    };
    let Some(typoscript) = request.typoscript.as_ref().filter(|t| !t.setup.is_empty()) else {
        return Err(super::runtime(
            "Full TypoScript setup is not available in the current request. The \"f:render.record\" ViewHelper can only be used in Frontend rendering context.",
            1781223613,
        ));
    };
    if typoscript.setup.get(&Key::from(table.as_str())).is_none() {
        return Err(Exception::invalid_argument_value(
            format!("No Content Object definition found at TypoScript object path \"{table}\""),
            1769184455,
        ));
    }
    let services = services(this)?;
    let Some(renderer) = services.content_object_renderer.clone() else {
        return Err(crate::unsupported(
            "f:render.record without content object renderer",
        ));
    };
    renderer.render_record(&request, &table, &data)
}

fn is_instance(value: &Value, class: &str) -> bool {
    matches!(value, Value::Object(object) if object.instance_of(class))
}

/// `f:render.contentArea`.
#[derive(Default)]
pub struct ContentArea;

impl ViewHelper for ContentArea {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Render\\ContentAreaViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg(
            arguments,
            "contentArea",
            CONTENT_AREA,
            "A content area from the page-content processor",
        )?;
        arg(
            arguments,
            "recordAs",
            "string",
            "Name of the variable to store the current record in, if you want to use it in the before/after content.",
        )
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let mut area = this.argument("contentArea");
        if area.is_null() {
            area = this.render_children()?;
        }
        if !is_instance(&area, CONTENT_AREA) {
            return Err(Exception::invalid_argument_value(
                format!("The \"contentArea\" argument must be an instance of {CONTENT_AREA}"),
                1770212183,
            ));
        }
        let records = match call(&area, "getRecords", Vec::new())? {
            Value::Array(records) => records,
            _ => Array::new(),
        };
        let mut result = String::new();
        let record_as = this.argument("recordAs");
        if !record_as.is_null() {
            let name = string(&record_as)?;
            let context = this.rendering_context();
            let global = context.variable_provider();
            for record in records.values() {
                let local: Array = [(Key::from(name.as_str()), record.clone())]
                    .into_iter()
                    .collect();
                context.set_variable_provider(Rc::new(ScopedVariableProvider::new(
                    global.clone(),
                    StandardVariableProvider::from_array(local),
                )));
                let content = this.render_children();
                context.set_variable_provider(global.clone());
                result.push_str(&string(&content?)?);
            }
        } else {
            for record in records.values() {
                if !is_instance(record, RECORD_INTERFACE) {
                    return Err(Exception::invalid_argument_value(
                        format!(
                            "The argument \"record\" was registered with type \"{RECORD_INTERFACE}\", but is of type \"{}\" in view helper \"TYPO3\\CMS\\Fluid\\ViewHelpers\\Render\\RecordViewHelper\".",
                            type_or_class(record)
                        ),
                        1256475113,
                    ));
                }
                result.push_str(&render_record(this, record)?);
            }
        }
        Ok(Value::from(result))
    }
}

/// `f:render.record`.
#[derive(Default)]
pub struct Record;

impl ViewHelper for Record {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Render\\RecordViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg(
            arguments,
            "record",
            RECORD_INTERFACE,
            "The record to be rendered",
        )
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn content_argument_name(&self) -> Option<&str> {
        Some("record")
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let record = this.render_children()?;
        if !is_instance(&record, RECORD_INTERFACE) {
            return Err(Exception::invalid_argument_value(
                format!("The \"record\" argument must be an instance of {RECORD_INTERFACE}"),
                1770215699,
            ));
        }
        Ok(Value::from(render_record(this, &record)?))
    }
}

/// `f:render.text`.
#[derive(Default)]
pub struct Text;

impl ViewHelper for Text {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Render\\TextViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg(
            arguments,
            "record",
            "TYPO3\\CMS\\Frontend\\Page\\PageInformation|TYPO3\\CMS\\Core\\Domain\\RecordInterface|TYPO3\\CMS\\Extbase\\DomainObject\\DomainObjectInterface",
            "A Record API Object or extbase model",
        )?;
        arg_required(
            arguments,
            "field",
            "string",
            "The database field that should be rendered (even if extbase model is used).",
        )?;
        arg_default(
            arguments,
            "optional",
            "boolean",
            "If the provided field does not exist in the record, null will be returned.",
            false,
        )
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn escape_children(&self) -> Option<bool> {
        Some(false)
    }

    fn content_argument_name(&self) -> Option<&str> {
        Some("record")
    }

    fn validate_additional_arguments(
        &self,
        _node: &typo3_fluid::node::ViewHelperNode,
        _arguments: &[Key],
    ) -> Result<()> {
        Ok(())
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let input = this.render_children()?;
        let field = string(&this.argument("field"))?;
        if is_instance(&input, PAGE_INFORMATION) {
            return Err(crate::unsupported("f:render.text of page information"));
        }
        if !is_instance(&input, RECORD_INTERFACE) {
            return Err(Exception::invalid_argument_value(
                format!(
                    "The record argument must be an instance of {PAGE_INFORMATION} or {RECORD_INTERFACE} or TYPO3\\CMS\\Extbase\\DomainObject\\DomainObjectInterface . Given: {}",
                    debug_type(&input)
                ),
                1770539910,
            ));
        }
        let table = string(&call(&input, "getMainType", Vec::new())?)?;
        let full_type = string(&call(&input, "getFullType", Vec::new())?)?;
        if !call(&input, "has", vec![Value::from(field.as_str())])?.to_bool() {
            if this.argument("optional").to_bool() {
                return Ok(Value::Null);
            }
            return Err(Exception::invalid_argument_value(
                format!("Record property \"{field}\" is not available."),
                1775553111,
            ));
        }
        let value = match call(&input, "get", vec![Value::from(field.as_str())])? {
            Value::Null => Value::from(""),
            value => value,
        };
        let Value::String(text) = &value else {
            return Err(Exception::invalid_argument_value(
                format!(
                    "The value of the field \"{table}.{field}\" must be a string. Given: {}",
                    debug_type(&value)
                ),
                1770321858,
            ));
        };
        let text = String::from_utf8_lossy(text).into_owned();
        let services = services(this)?;
        let configuration = field_configuration(&services.tca, &full_type, &field);
        let kind = configuration
            .as_ref()
            .and_then(|config| config.get("type"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        match kind {
            "input" => Ok(unsafe_html(crate::php::hsc_bytes(text.as_bytes()))),
            "text" => {
                let rich = configuration
                    .as_ref()
                    .and_then(|config| config.get("enableRichtext"))
                    .is_some_and(typo3_core::tca::php_bool);
                if !rich {
                    let escaped = crate::php::hsc_bytes(text.as_bytes());
                    return Ok(unsafe_html(typo3_php::string::nl2br(&escaped)));
                }
                let request = request(this);
                if request.as_ref().is_some_and(|r| r.is_backend()) {
                    return Err(crate::unsupported(
                        "f:render.text of rich text in the backend (f:sanitize.html, f:transform.html)",
                    ));
                }
                let Some(renderer) = services.content_object_renderer.clone() else {
                    return Err(crate::unsupported(
                        "f:render.text of rich text without content object renderer",
                    ));
                };
                Ok(unsafe_html(
                    renderer
                        .parse_func(
                            request.as_deref(),
                            &Array::new(),
                            "",
                            None,
                            &text,
                            "< lib.parseFunc_RTE",
                        )?
                        .into_bytes(),
                ))
            }
            _ => Err(Exception::invalid_argument_value(
                format!(
                    "The field \"{table}.{field}\" is not supported. Given: {}",
                    field_type_class(kind)
                ),
                1770618219,
            )),
        }
    }
}

/// The TCA column `config` of a field in a record type, with `columnsOverrides`.
fn field_configuration(
    tca: &typo3_core::Tca,
    full_type: &str,
    field: &str,
) -> Option<serde_json::Map<String, serde_json::Value>> {
    let (table, record_type) = match full_type.split_once('.') {
        Some((table, record_type)) => (table, Some(record_type)),
        None => (full_type, None),
    };
    let mut config = tca
        .columns(table)?
        .get(field)?
        .get("config")?
        .as_object()?
        .clone();
    if let Some(overrides) = record_type
        .and_then(|record_type| tca.types(table)?.get(record_type))
        .and_then(|configuration| configuration.get("columnsOverrides"))
        .and_then(|overrides| overrides.get(field))
        .and_then(|column| column.get("config"))
        .and_then(serde_json::Value::as_object)
    {
        merge(&mut config, overrides);
    }
    Some(config)
}

fn merge(
    target: &mut serde_json::Map<String, serde_json::Value>,
    source: &serde_json::Map<String, serde_json::Value>,
) {
    for (key, value) in source {
        match (target.get_mut(key), value) {
            (Some(serde_json::Value::Object(existing)), serde_json::Value::Object(nested)) => {
                merge(existing, nested);
            }
            _ => {
                target.insert(key.clone(), value.clone());
            }
        }
    }
}

/// The `FieldTypeInterface` class `get_debug_type()` names for a TCA type.
fn field_type_class(kind: &str) -> String {
    let name = match kind {
        "check" => "CheckboxFieldType",
        "select" => "StaticSelectFieldType",
        "number" => "NumberFieldType",
        "email" => "EmailFieldType",
        "link" => "LinkFieldType",
        "datetime" => "DateTimeFieldType",
        "file" => "FileFieldType",
        "group" => "GroupFieldType",
        "inline" => "InlineFieldType",
        "flex" => "FlexFormFieldType",
        "category" => "CategoryFieldType",
        "slug" => "SlugFieldType",
        "color" => "ColorFieldType",
        "radio" => "RadioFieldType",
        "language" => "LanguageFieldType",
        "passthrough" => "PassthroughFieldType",
        "none" => "NoneFieldType",
        "user" => "UserFieldType",
        "json" => "JsonFieldType",
        "uuid" => "UuidFieldType",
        "password" => "PasswordFieldType",
        "imageManipulation" => "ImageManipulationFieldType",
        "country" => "CountryFieldType",
        "folder" => "FolderFieldType",
        _ => return "null".to_string(),
    };
    format!("TYPO3\\CMS\\Core\\Schema\\Field\\{name}")
}

/// `get_debug_type()`.
fn debug_type(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(_) => "bool".into(),
        Value::Int(_) => "int".into(),
        Value::Float(_) => "float".into(),
        Value::String(_) => "string".into(),
        Value::Array(_) => "array".into(),
        Value::Object(o) => o.class_name().into(),
    }
}

/// `gettype()`, or the class name of objects, as Fluid's messages print it.
fn type_or_class(value: &Value) -> String {
    match value {
        Value::Null => "NULL".into(),
        Value::Bool(_) => "boolean".into(),
        Value::Int(_) => "integer".into(),
        Value::Float(_) => "double".into(),
        Value::String(_) => "string".into(),
        Value::Array(_) => "array".into(),
        Value::Object(o) => o.class_name().into(),
    }
}

/// `UnsafeHTMLString`: HTML Fluid outputs without escaping.
#[derive(Debug)]
struct UnsafeHtmlString(Vec<u8>);

impl typo3_php::Object for UnsafeHtmlString {
    fn class_name(&self) -> &str {
        "TYPO3Fluid\\Fluid\\Core\\Parser\\UnsafeHTMLString"
    }

    fn instance_of(&self, class: &str) -> bool {
        class.eq_ignore_ascii_case(self.class_name())
            || class.eq_ignore_ascii_case(typo3_fluid::node::UNSAFE_HTML)
            || class.eq_ignore_ascii_case("Stringable")
    }

    fn to_php_string(&self) -> Option<Vec<u8>> {
        Some(self.0.clone())
    }
}

fn unsafe_html(html: Vec<u8>) -> Value {
    Value::object(UnsafeHtmlString(html))
}
