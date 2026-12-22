//! `f:form.select`.

use typo3_fluid::error::MISSING_ARGUMENT_EXCEPTION;
use typo3_fluid::view_helper::ArgumentDefinitions;
use typo3_fluid::{Exception, Invocation, TagBased, ViewHelper};
use typo3_fluid_typo3::php::{hsc_bytes, loose_equals, value_to_bytes};
use typo3_php::{Array, Key, Value};

use super::field::{
    Field, container, entries_of, enum_value, field_with_errors, identifier, is_new_object,
    plain_value, register_field_name, values_of,
};
use super::{Result, argument, argument_default, optional, string, tag_based};
use crate::domain_object::DomainObject;
use crate::persistence::ObjectStorage;
use crate::reflection::ObjectAccess;

const SELECT: &str = "TYPO3\\CMS\\Fluid\\ViewHelpers\\Form\\SelectViewHelper";
const FIELD_NAME: &str = "registerFieldNameForFormTokenGeneration";
const INVALID_VALUE: &str = "TYPO3\\CMS\\Extbase\\Mvc\\Exception\\InvalidArgumentValueException";

pub struct Select {
    tag: TagBased,
}

impl Default for Select {
    fn default() -> Self {
        Self {
            tag: TagBased::new("select"),
        }
    }
}

/// `(string)$object` if the object has `__toString()`.
fn to_php_string(value: &Value) -> Option<Value> {
    match value {
        Value::Object(object) => object.to_php_string().map(Value::String),
        _ => None,
    }
}

fn class_name(value: &Value) -> String {
    crate::reflection::value_name(value)
}

/// A value as array key.
fn to_key(value: &Value) -> Result<Key> {
    Ok(match value {
        Value::Int(int) => Key::Int(*int),
        Value::Bool(bool) => Key::Int(i64::from(*bool)),
        value => Key::from_bytes(&value_to_bytes(value)?),
    })
}

/// `getOptions()`: labels by value.
fn options(this: &Invocation) -> Result<Array> {
    let value_field = optional(this, "optionValueField")?;
    let label_field = optional(this, "optionLabelField")?;
    let mut options = Array::new();
    for (key, option) in entries_of(&this.argument("options"))?.unwrap_or_default() {
        match &option {
            Value::Array(_) => {
                let missing = |name: &str, code| {
                    Exception::new(
                        MISSING_ARGUMENT_EXCEPTION,
                        format!(
                            "Missing parameter \"{name}\" in SelectViewHelper for array value options."
                        ),
                        code,
                    )
                };
                let value_field = value_field
                    .as_deref()
                    .ok_or_else(|| missing("optionValueField", 1682693720))?;
                let label_field = label_field
                    .as_deref()
                    .ok_or_else(|| missing("optionLabelField", 1682693721))?;
                let key = ObjectAccess::get_property_path(&option, value_field)?;
                let label = ObjectAccess::get_property_path(&option, label_field)?;
                options.insert(to_key(&key)?, label);
            }
            Value::Object(_) => {
                let key = option_key(this, &option, value_field.as_deref())?;
                options.insert(
                    to_key(&key)?,
                    option_label(this, &option, label_field.as_deref())?,
                );
            }
            _ => options.insert(key, option),
        }
    }
    if this.argument("sortByOptionLabel").to_bool() {
        return Err(typo3_fluid_typo3::unsupported(
            "sortByOptionLabel of f:form.select (collation of the locale)",
        ));
    }
    Ok(options)
}

fn option_key(this: &Invocation, option: &Value, field: Option<&str>) -> Result<Value> {
    if let Some(field) = field {
        let key = ObjectAccess::get_property_path(option, field)?;
        if !matches!(key, Value::Object(_)) {
            return Ok(key);
        }
        return to_php_string(&key).ok_or_else(|| {
            Exception::new(
                INVALID_VALUE,
                format!(
                    "Identifying value for object of class \"{}\" was an object.",
                    class_name(option)
                ),
                1247827428,
            )
        });
    }
    if !is_new_object(this, option)? {
        return Ok(identifier(this, option)?.into());
    }
    to_php_string(option).ok_or_else(|| {
        Exception::new(
            INVALID_VALUE,
            format!(
                "No identifying value for object of class \"{}\" found.",
                class_name(option)
            ),
            1247826696,
        )
    })
}

fn option_label(this: &Invocation, option: &Value, field: Option<&str>) -> Result<Value> {
    if let Some(field) = field {
        let label = ObjectAccess::get_property_path(option, field)?;
        if !matches!(label, Value::Object(_)) {
            return Ok(label);
        }
        return to_php_string(&label).ok_or_else(|| {
            Exception::new(
                INVALID_VALUE,
                format!(
                    "Label value for object of class \"{}\" was an object without a __toString() method.",
                    class_name(&label)
                ),
                1247827553,
            )
        });
    }
    if let Some(label) = to_php_string(option) {
        return Ok(label);
    }
    if !is_new_object(this, option)? {
        return Ok(identifier(this, option)?.into());
    }
    Ok(option.clone())
}

/// `getOptionValueScalar()`.
fn option_value(this: &Invocation, element: Value) -> Result<Value> {
    if !matches!(element, Value::Object(_)) {
        return Ok(element);
    }
    if let Some(field) = optional(this, "optionValueField")? {
        return Ok(ObjectAccess::get_property_path(&element, &field)?);
    }
    if !is_new_object(this, &element)? {
        if let Some(uid) = DomainObject::from_value(&element).and_then(|object| object.uid()) {
            return Ok(uid.into());
        }
        return Ok(identifier(this, &element)?.into());
    }
    if let Some(value) = enum_value(&element) {
        return Ok(value);
    }
    Ok(value_to_bytes(&element)?.into())
}

/// `getSelectedValue()`.
fn selected_value(field: &Field) -> Result<Value> {
    let this = field.this;
    let mut value = field.raw_value(true)?;
    if enum_value(&value).is_none() || !this.has_argument("optionValueField") {
        value = plain_value(this, value)?;
    }
    match values_of(&value)? {
        Some(values) => {
            let values: Result<Array> = values
                .into_iter()
                .map(|value| option_value(this, value))
                .collect();
            Ok(values?.into())
        }
        None => option_value(this, value),
    }
}

/// `isSelected()`.
fn is_selected(this: &Invocation, value: &Value, selected: &Value) -> Result<bool> {
    let text = Value::String(value_to_bytes(value)?);
    Ok(match selected {
        Value::Null => {
            this.argument("multiple").to_bool() && this.argument("selectAllByDefault").to_bool()
        }
        Value::Array(selected) => {
            this.has_argument("multiple") && selected.values().any(|s| loose_equals(value, s))
        }
        Value::Int(selected) => matches!(value, Value::Int(value) if value == selected),
        Value::String(selected) => matches!(&text, Value::String(text) if text == selected),
        _ => false,
    })
}

/// `renderOptionTag()`.
fn option_tag(value: &Value, label: &Value, selected: bool) -> Result<Vec<u8>> {
    let mut html = b"<option value=\"".to_vec();
    html.extend(hsc_bytes(&value_to_bytes(value)?));
    html.push(b'"');
    if selected {
        html.extend(b" selected=\"selected\"");
    }
    html.push(b'>');
    html.extend(hsc_bytes(&value_to_bytes(label)?));
    html.extend(b"</option>\n");
    Ok(html)
}

impl ViewHelper for Select {
    tag_based!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Form\\SelectViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        field_with_errors(arguments)?;
        argument(arguments, "options", "array")?;
        for name in [
            "optionsAfterContent",
            "sortByOptionLabel",
            "selectAllByDefault",
            "multiple",
            "required",
        ] {
            argument_default(arguments, name, "boolean", false)?;
        }
        for name in [
            "optionValueField",
            "optionLabelField",
            "prependOptionLabel",
            "prependOptionValue",
        ] {
            argument(arguments, name, "string")?;
        }
        Ok(())
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let field = Field {
            this,
            tag: &self.tag,
        };
        if this.argument("required").to_bool() {
            field.attribute("required", "required")?;
        }
        let mut name = field.name()?;
        let multiple = this.argument("multiple").to_bool();
        if multiple {
            field.attribute("multiple", "multiple")?;
            name += "[]";
        } else if field.is_object_accessor_mode() {
            let value = field.property_value()?;
            if matches!(value, Value::Array(_)) || ObjectStorage::from_value(&value).is_some() {
                name += "[]";
            }
        }
        field.attribute("name", name.as_str())?;
        let options = options(this)?;
        field.add_additional_identity_properties()?;
        field.set_error_class()?;
        let container = container(this);
        let mut html = Vec::new();
        register_field_name(this, &name);
        if multiple {
            html.extend(field.hidden_field_for_empty_value()?.into_bytes());
            // Each selected option submits the field once.
            for _ in 1..options.len() {
                register_field_name(this, &name);
            }
            container.add_or_update(SELECT, FIELD_NAME, name.into());
        }
        let selected = selected_value(&field)?;
        container.add_or_update(SELECT, "selectedValue", selected.clone());

        let mut content = Vec::new();
        if this.has_argument("prependOptionLabel") {
            let value = string(&this.argument("prependOptionValue"))?.into();
            content.extend(option_tag(
                &value,
                &this.argument("prependOptionLabel"),
                false,
            )?);
        }
        let mut generated = Vec::new();
        for (value, label) in options.iter() {
            let value = value.to_value();
            let selected = is_selected(this, &value, &selected)?;
            generated.extend(option_tag(&value, label, selected)?);
        }
        let children = value_to_bytes(&this.render_children()?)?;
        container.remove(SELECT, "selectedValue");
        container.remove(SELECT, FIELD_NAME);
        if this.argument("optionsAfterContent").to_bool() {
            content.extend(children);
            content.extend(generated);
        } else {
            content.extend(generated);
            content.extend(children);
        }
        let mut tag = self.tag.tag();
        tag.force_closing_tag(true);
        tag.set_content(Some(content));
        html.extend(tag.render());
        Ok(Value::String(html))
    }
}
