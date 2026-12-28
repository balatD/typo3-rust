//! `AbstractFormFieldViewHelper` with the fields of `f:form.*`.

use std::rc::Rc;

use typo3_authentication::security::HashAlgo;
use typo3_fluid::view_helper::{ArgumentDefinitions, ViewHelperVariableContainer};
use typo3_fluid::{Invocation, TagBased, ViewHelper};
use typo3_fluid_typo3::php::{hsc, hsc_bytes, loose_equals, php_empty, value_to_bytes};
use typo3_php::array::ArrayPath;
use typo3_php::format::json_encode;
use typo3_php::operators::to_array;
use typo3_php::{Array, Key, Value};

use super::form::ending_slash;
use super::{
    ExtbaseView, Result, argument, argument_default, argument_required, optional, runtime, string,
    tag_based,
};
use crate::configuration::text;
use crate::domain::FILE_REFERENCE;
use crate::domain_object::DomainObject;
use crate::error::ErrorResult;
use crate::mvc::extension_service::plugin_namespace;
use crate::persistence::LazyLoadingProxy;
use crate::property::file_upload::DELETE_IDENTIFIER;
use crate::property::trusted_properties;
use crate::reflection::ObjectAccess;

pub(super) const FORM: &str = "TYPO3\\CMS\\Fluid\\ViewHelpers\\FormViewHelper";

pub(super) fn container(this: &Invocation) -> Rc<ViewHelperVariableContainer> {
    this.rendering_context().view_helper_variable_container()
}

/// `prefixFieldName()`: "blog[title]" becomes "tx_blog_plugin[blog][title]".
pub fn prefix_field_name(this: &Invocation, name: &str) -> Result<String> {
    let prefix = string(&container(this).get(FORM, "fieldNamePrefix"))?;
    if name.is_empty() || prefix.is_empty() {
        return Ok(name.to_owned());
    }
    Ok(match name.split_once('[') {
        Some((first, rest)) => format!("{prefix}[{first}][{rest}"),
        None => format!("{prefix}[{name}]"),
    })
}

/// `registerFieldNameForFormTokenGeneration()`.
pub fn register_field_name(this: &Invocation, name: &str) {
    let container = container(this);
    let mut names = to_array(&container.get(FORM, "formFieldNames"));
    names.push(name);
    container.add_or_update(FORM, "formFieldNames", names.into());
}

/// `renderHiddenIdentityField()`.
pub(super) fn render_hidden_identity_field(
    this: &Invocation,
    object: &Value,
    name: &str,
) -> Result<String> {
    let object = LazyLoadingProxy::resolve(object.clone())?;
    let Some(object) = DomainObject::from_value(&object) else {
        return Ok(String::new());
    };
    if object.is_new() && !object.is_clone() {
        return Ok(String::new());
    }
    let Some(uid) = object.uid() else {
        return Ok(format!(
            "\n<!-- Object of type {} is without identity -->\n",
            object.schema().class_name()
        ));
    };
    let name = format!("{}[__identity]", prefix_field_name(this, name)?);
    register_field_name(this, &name);
    Ok(format!(
        "\n<input type=\"hidden\" name=\"{}\" value=\"{uid}\" {}>\n",
        hsc(&name),
        ending_slash(this)
    ))
}

/// The methods of `AbstractFormFieldViewHelper`.
pub struct Field<'a, 'b> {
    pub this: &'a Invocation<'b>,
    pub tag: &'a TagBased,
}

impl Field<'_, '_> {
    /// `isObjectAccessorMode()`.
    pub fn is_object_accessor_mode(&self) -> bool {
        self.this.has_argument("property") && container(self.this).exists(FORM, "formObjectName")
    }

    fn property(&self) -> Result<String> {
        string(&self.this.argument("property"))
    }

    /// `getNameWithoutPrefix()`.
    fn name_without_prefix(&self) -> Result<String> {
        let mut name = if self.is_object_accessor_mode() {
            let property = self.property()?;
            let object_name = string(&container(self.this).get(FORM, "formObjectName"))?;
            if php_empty(&object_name) {
                property
            } else {
                let path: String = property
                    .split('.')
                    .map(|part| format!("[{part}]"))
                    .collect();
                format!("{object_name}{path}")
            }
        } else {
            string(&self.this.argument("name"))?
        };
        let value = self.this.argument("value");
        if matches!(value, Value::Object(_)) && !is_new_object(self.this, &value)? {
            name += "[__identity]";
        }
        Ok(name)
    }

    /// `getName()`.
    pub fn name(&self) -> Result<String> {
        prefix_field_name(self.this, &self.name_without_prefix()?)
    }

    /// `getName()` and `registerFieldNameForFormTokenGeneration()`.
    fn registered_name(&self) -> Result<String> {
        let name = self.name()?;
        register_field_name(self.this, &name);
        Ok(name)
    }

    /// `getValueAttribute()` before `convertToPlainValue()`.
    pub fn raw_value(&self, respect_submitted_data: bool) -> Result<Value> {
        if respect_submitted_data
            && let Some(submitted) = self.submitted_value()?
            && !submitted.is_null()
        {
            return Ok(submitted);
        }
        if self.this.has_argument("value") {
            return Ok(self.this.argument("value"));
        }
        if self.is_object_accessor_mode() {
            return self.property_value();
        }
        Ok(Value::Null)
    }

    /// `getValueAttribute()`.
    pub fn value(&self, respect_submitted_data: bool) -> Result<Value> {
        plain_value(self.this, self.raw_value(respect_submitted_data)?)
    }

    /// `getLastSubmittedFormData()` after an error, `None` without one.
    fn submitted_value(&self) -> Result<Option<Value>> {
        let view = ExtbaseView::for_form(self.this)?;
        let Some(request) = &view.request.original_request else {
            return Ok(None);
        };
        let name = self.name_without_prefix()?;
        let path = name.replace("][", ".").replace(['[', ']'], ".");
        let arguments = Value::Array(request.arguments.clone());
        let path = path.trim_end_matches('.');
        Ok(Some(ObjectAccess::get_property_path(&arguments, path)?))
    }

    /// `getPropertyValue()`.
    pub fn property_value(&self) -> Result<Value> {
        let container = container(self.this);
        if !self.this.has_argument("property") || !container.exists(FORM, "formObject") {
            return Ok(Value::Null);
        }
        let object = container.get(FORM, "formObject");
        Ok(ObjectAccess::get_property_path(&object, &self.property()?)?)
    }

    /// `addAdditionalIdentityPropertiesIfNeeded()`: the identity of the objects on the path of
    /// a property like "blog.author.name".
    pub fn add_additional_identity_properties(&self) -> Result<()> {
        let container = container(self.this);
        if !self.is_object_accessor_mode() || !container.exists(FORM, "formObject") {
            return Ok(());
        }
        let property = self.property()?;
        let segments: Vec<&str> = property.split('.').collect();
        let form_object = container.get(FORM, "formObject");
        let mut name = string(&container.get(FORM, "formObjectName"))?;
        for count in 1..segments.len() {
            let object =
                ObjectAccess::get_property_path(&form_object, &segments[..count].join("."))?;
            name = format!("{name}[{}]", segments[count - 1]);
            let identity = render_hidden_identity_field(self.this, &object, &name)?;
            let mut identities = to_array(&container.get(FORM, "additionalIdentityProperties"));
            identities.insert(name.as_str(), identity);
            container.add_or_update(FORM, "additionalIdentityProperties", identities.into());
        }
        Ok(())
    }

    /// `setErrorClassAttribute()`.
    pub fn set_error_class(&self) -> Result<()> {
        if !self.mapping_results()?.has_errors() {
            return Ok(());
        }
        let mut class = match self.tag.additional_arguments().get(&"class".into()) {
            Some(class) if !class.is_null() => format!("{} ", string(class)?),
            _ => String::new(),
        };
        class += &optional(self.this, "errorClass")?.unwrap_or_else(|| "error".into());
        self.tag.tag().add_attribute("class", &class.into(), true)
    }

    /// `getMappingResultsForProperty()`.
    pub fn mapping_results(&self) -> Result<Rc<ErrorResult>> {
        if !self.is_object_accessor_mode() {
            return Ok(ErrorResult::new());
        }
        let view = ExtbaseView::for_form(self.this)?;
        let Some(results) = &view.request.original_request_mapping_results else {
            return Ok(ErrorResult::new());
        };
        let object_name = string(&container(self.this).get(FORM, "formObjectName"))?;
        Ok(results
            .for_property(&object_name)
            .for_property(&self.property()?))
    }

    /// `renderHiddenFieldForEmptyValue()`: once for each name.
    pub fn hidden_field_for_empty_value(&self) -> Result<String> {
        let container = container(self.this);
        let mut names = to_array(&container.get(FORM, "renderedHiddenFields"));
        let name = self.name()?;
        let name = name.strip_suffix("[]").unwrap_or(&name);
        if names.values().any(|known| known.as_str() == Some(name)) {
            return Ok(String::new());
        }
        names.push(name);
        container.add_or_update(FORM, "renderedHiddenFields", names.into());
        Ok(format!(
            "<input type=\"hidden\" name=\"{}\" value=\"\" />",
            hsc(name)
        ))
    }

    pub fn attribute(&self, name: &str, value: impl Into<Value>) -> Result<()> {
        self.tag.tag().add_attribute(name, &value.into(), true)
    }
}

/// `PersistenceManager::isNewObject()`.
pub(super) fn is_new_object(this: &Invocation, object: &Value) -> Result<bool> {
    let Some(object) = DomainObject::from_value(object) else {
        // Only domain objects have an identity.
        return Ok(true);
    };
    let view = ExtbaseView::for_form(this)?;
    Ok(view.extbase.persistence_manager().is_new_object(&object)?)
}

/// `PersistenceManager::getIdentifierByObject()`.
pub(super) fn identifier(this: &Invocation, object: &Value) -> Result<Option<String>> {
    let Some(object) = DomainObject::from_value(object) else {
        return Ok(None);
    };
    let view = ExtbaseView::for_form(this)?;
    Ok(view
        .extbase
        .persistence_manager()
        .get_identifier_by_object(&object)?)
}

/// The value or name of an enum case.
pub(super) fn enum_value(value: &Value) -> Option<Value> {
    match value {
        Value::Object(object) if object.instance_of("UnitEnum") => {
            object.property("value").or_else(|| object.property("name"))
        }
        _ => None,
    }
}

/// `convertToPlainValue()`.
pub(super) fn plain_value(this: &Invocation, value: Value) -> Result<Value> {
    if !matches!(value, Value::Object(_)) {
        return Ok(value);
    }
    if let Some(value) = enum_value(&value) {
        return Ok(value);
    }
    if let Some(uid) = DomainObject::from_value(&value).and_then(|object| object.uid()) {
        return Ok(uid.into());
    }
    Ok(match identifier(this, &value)? {
        Some(identifier) => identifier.into(),
        None => value,
    })
}

fn field_arguments(arguments: &mut ArgumentDefinitions) -> Result<()> {
    TagBased::register_arguments(arguments)?;
    argument(arguments, "name", "string")?;
    argument(arguments, "value", "mixed")?;
    argument(arguments, "property", "string")
}

/// The arguments of `AbstractFormFieldViewHelper` with "errorClass".
pub fn field_with_errors(arguments: &mut ArgumentDefinitions) -> Result<()> {
    field_arguments(arguments)?;
    argument_default(arguments, "errorClass", "string", "f3-form-error")
}

macro_rules! field {
    ($name:ident, $tag:literal, $class:literal, $arguments:expr, $render:expr) => {
        pub struct $name {
            tag: TagBased,
        }

        impl Default for $name {
            fn default() -> Self {
                Self {
                    tag: TagBased::new($tag),
                }
            }
        }

        impl ViewHelper for $name {
            tag_based!($class);

            fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
                let register: fn(&mut ArgumentDefinitions) -> Result<()> = $arguments;
                register(arguments)
            }

            fn render(&self, this: &Invocation) -> Result<Value> {
                let render: fn(&Field) -> Result<String> = $render;
                let field = Field {
                    this,
                    tag: &self.tag,
                };
                let before = render(&field)?;
                let mut html = before.into_bytes();
                html.extend(self.tag.tag().render());
                Ok(Value::String(html))
            }
        }
    };
}

fn required_field(arguments: &mut ArgumentDefinitions) -> Result<()> {
    field_with_errors(arguments)?;
    argument_default(arguments, "required", "bool", false)
}

fn choice_field(arguments: &mut ArgumentDefinitions) -> Result<()> {
    TagBased::register_arguments(arguments)?;
    argument(arguments, "name", "string")?;
    argument(arguments, "property", "string")?;
    argument_default(arguments, "errorClass", "string", "f3-form-error")?;
    argument_required(arguments, "value", "string")?;
    argument(arguments, "checked", "bool")
}

field!(
    Button,
    "button",
    "TYPO3\\CMS\\Fluid\\ViewHelpers\\Form\\ButtonViewHelper",
    |arguments| {
        field_arguments(arguments)?;
        argument_default(arguments, "type", "string", "submit")
    },
    |field| {
        let name = field.registered_name()?;
        field.attribute("type", field.this.argument("type"))?;
        field.attribute("name", name)?;
        field.attribute("value", value_to_bytes(&field.value(false)?)?)?;
        let content = value_to_bytes(&field.this.render_children()?)?;
        let mut tag = field.tag.tag();
        tag.set_content(Some(content));
        tag.force_closing_tag(true);
        Ok(String::new())
    }
);

field!(
    Submit,
    "input",
    "TYPO3\\CMS\\Fluid\\ViewHelpers\\Form\\SubmitViewHelper",
    field_arguments,
    |field| {
        let name = field.registered_name()?;
        field.attribute("type", "submit")?;
        field.attribute("value", value_to_bytes(&field.value(false)?)?)?;
        if !php_empty(&name) {
            field.attribute("name", name)?;
        }
        Ok(String::new())
    }
);

field!(
    Hidden,
    "input",
    "TYPO3\\CMS\\Fluid\\ViewHelpers\\Form\\HiddenViewHelper",
    |arguments| {
        field_arguments(arguments)?;
        argument_default(arguments, "respectSubmittedDataValue", "bool", true)
    },
    |field| {
        let name = field.registered_name()?;
        let respect = field.this.argument("respectSubmittedDataValue").to_bool();
        field.attribute("type", "hidden")?;
        field.attribute("name", name)?;
        field.attribute("value", value_to_bytes(&field.value(respect)?)?)?;
        field.add_additional_identity_properties()?;
        Ok(String::new())
    }
);

field!(
    Password,
    "input",
    "TYPO3\\CMS\\Fluid\\ViewHelpers\\Form\\PasswordViewHelper",
    |arguments| {
        field_with_errors(arguments)?;
        argument_default(arguments, "respectSubmittedDataValue", "bool", false)
    },
    |field| {
        let name = field.registered_name()?;
        let respect = field.this.argument("respectSubmittedDataValue").to_bool();
        field.attribute("type", "password")?;
        field.attribute("name", name)?;
        field.attribute("value", value_to_bytes(&field.value(respect)?)?)?;
        field.add_additional_identity_properties()?;
        field.set_error_class()?;
        Ok(String::new())
    }
);

field!(
    Textfield,
    "input",
    "TYPO3\\CMS\\Fluid\\ViewHelpers\\Form\\TextfieldViewHelper",
    |arguments| {
        required_field(arguments)?;
        argument_default(arguments, "type", "string", "text")
    },
    |field| {
        let name = field.registered_name()?;
        field.attribute("type", field.this.argument("type"))?;
        field.attribute("name", name)?;
        let value = field.value(true)?;
        if !value.is_null() {
            field.attribute("value", value)?;
        }
        if field.this.argument("required").to_bool() {
            field.attribute("required", "required")?;
        }
        field.add_additional_identity_properties()?;
        field.set_error_class()?;
        Ok(String::new())
    }
);

field!(
    Textarea,
    "textarea",
    "TYPO3\\CMS\\Fluid\\ViewHelpers\\Form\\TextareaViewHelper",
    required_field,
    |field| {
        let name = field.registered_name()?;
        field.tag.tag().force_closing_tag(true);
        field.attribute("name", name)?;
        if field.this.argument("required").to_bool() {
            field.attribute("required", "required")?;
        }
        let value = value_to_bytes(&field.value(true)?)?;
        field.tag.tag().set_content(Some(hsc_bytes(&value)));
        field.add_additional_identity_properties()?;
        field.set_error_class()?;
        Ok(String::new())
    }
);

field!(
    Checkbox,
    "input",
    "TYPO3\\CMS\\Fluid\\ViewHelpers\\Form\\CheckboxViewHelper",
    |arguments| {
        choice_field(arguments)?;
        argument_default(arguments, "multiple", "bool", false)
    },
    |field| {
        field.attribute("type", "checkbox")?;
        let mut name = field.name()?;
        let value = field.value(false)?;
        let argument = field.this.argument("checked");
        let mut checked = argument.to_bool();
        let mut property = field.submitted_value()?.unwrap_or(Value::Null);
        if argument.is_null() && property.is_null() {
            property = field.property_value()?;
        }
        if let Some(values) = values_of(&property)? {
            if argument.is_null() {
                for element in values {
                    let element = plain_value(field.this, element)?;
                    checked |= loose_equals(&value, &element);
                }
            }
            name += "[]";
        } else if field.this.argument("multiple").to_bool() {
            name += "[]";
        } else if !property.is_null() {
            checked = property.to_bool() == value.to_bool();
        }
        register_field_name(field.this, &name);
        field.attribute("name", name)?;
        field.attribute("value", value_to_bytes(&value)?)?;
        if checked {
            field.attribute("checked", "checked")?;
        }
        field.set_error_class()?;
        field.hidden_field_for_empty_value()
    }
);

field!(
    Radio,
    "input",
    "TYPO3\\CMS\\Fluid\\ViewHelpers\\Form\\RadioViewHelper",
    choice_field,
    |field| {
        field.attribute("type", "radio")?;
        let name = field.name()?;
        let value = field.value(false)?;
        let argument = field.this.argument("checked");
        let mut checked = argument.to_bool();
        let mut property = field.submitted_value()?.unwrap_or(Value::Null);
        if argument.is_null() && property.is_null() {
            property = plain_value(field.this, field.property_value()?)?;
        }
        if !property.is_null() {
            checked = loose_equals(&property, &value);
        }
        register_field_name(field.this, &name);
        field.attribute("name", name)?;
        field.attribute("value", value_to_bytes(&value)?)?;
        if checked {
            field.attribute("checked", "checked")?;
        }
        field.set_error_class()?;
        Ok(String::new())
    }
);

field!(
    Upload,
    "input",
    "TYPO3\\CMS\\Fluid\\ViewHelpers\\Form\\UploadViewHelper",
    field_with_errors,
    |field| {
        let arguments = field.tag.additional_arguments();
        let multiple = arguments
            .get(&"multiple".into())
            .is_some_and(|multiple| !multiple.is_null());
        let name = field.name()?;
        let many = if multiple { "[*]" } else { "" };
        for part in ["name", "type", "tmp_name", "error", "size"] {
            register_field_name(field.this, &format!("{name}{many}[{part}]"));
        }
        field.attribute("type", "file")?;
        let suffix = if multiple { "[]" } else { "" };
        field.attribute("name", format!("{name}{suffix}"))?;
        field.set_error_class()?;
        Ok(String::new())
    }
);

/// `f:form.uploadDeleteCheckbox`: its signed value allows to delete one file reference.
pub struct UploadDeleteCheckbox {
    tag: TagBased,
}

impl Default for UploadDeleteCheckbox {
    fn default() -> Self {
        Self {
            tag: TagBased::new("input"),
        }
    }
}

const UPLOAD_DELETE_CHECKBOX: &str =
    "TYPO3\\CMS\\Fluid\\ViewHelpers\\Form\\UploadDeleteCheckboxViewHelper";

impl ViewHelper for UploadDeleteCheckbox {
    tag_based!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Form\\UploadDeleteCheckboxViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        TagBased::register_arguments(arguments)?;
        argument(arguments, "id", "string")?;
        argument_required(arguments, "property", "string")?;
        argument_required(arguments, "fileReference", FILE_REFERENCE)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let reference = LazyLoadingProxy::resolve(this.argument("fileReference"))?;
        let Some(uid) = DomainObject::from_value(&reference)
            .filter(|reference| reference.schema().is_a(FILE_REFERENCE))
            .map(|reference| reference.uid())
        else {
            return Ok("".into());
        };
        let property = string(&this.argument("property"))?;
        let view = ExtbaseView::for_form(this)?;
        let request = &view.request;
        if request.extension_name.is_empty() || request.plugin_name.is_empty() {
            return Err(runtime(
                "ExtensionName or PluginName not set in Extbase request",
                1719660837,
            ));
        }
        let namespace = plugin_namespace(
            &view.extbase,
            Some(&request.extension_name),
            Some(&request.plugin_name),
        )?;
        let object_name = string(&container(this).get(FORM, "formObjectName"))?;
        if php_empty(&object_name) {
            return Err(runtime(
                "UploadDeleteCheckboxViewHelper can only be used on Fluid form context",
                1719655880,
            ));
        }
        let uid_text = uid.map(|uid| uid.to_string()).unwrap_or_default();
        let hash = trusted_properties::hash_service(&view.extbase)?;
        let identifier = hash.hmac(
            &format!("{property}{uid_text}"),
            UPLOAD_DELETE_CHECKBOX,
            HashAlgo::Sha1,
        );
        let data: Array = [
            ("property", Value::from(property)),
            ("fileReference", uid.into()),
        ]
        .into_iter()
        .collect();
        let data = json_encode(&data.into(), 0)
            .and_then(|json| String::from_utf8(json).ok())
            .ok_or_else(|| typo3_fluid_typo3::unsupported("property names that are not UTF-8"))?;
        let signature = hash.hmac(&data, DELETE_IDENTIFIER, HashAlgo::Sha1);
        let path = [&*namespace, DELETE_IDENTIFIER, &*object_name, &*identifier];
        let is_checked = request.original_request.is_some()
            && view
                .extbase
                .services()
                .request()
                .parsed_body
                .is_some_and(|body| body.at(&path).is_some_and(Value::to_bool));
        let field = Field {
            this,
            tag: &self.tag,
        };
        field.attribute("type", "checkbox")?;
        field.attribute("id", optional(this, "id")?.unwrap_or_default())?;
        let [namespace, delete, object_name, identifier] = path;
        field.attribute(
            "name",
            format!("{namespace}[{delete}][{object_name}][{identifier}]"),
        )?;
        field.attribute("value", format!("{data}{signature}"))?;
        if is_checked {
            field.attribute("checked", "checked")?;
        }
        Ok(Value::String(self.tag.tag().render()))
    }
}

/// The values of an array or a `Traversable`, `None` for others.
pub(super) fn values_of(value: &Value) -> Result<Option<Vec<Value>>> {
    Ok(entries_of(value)?.map(|entries| entries.into_iter().map(|(_, value)| value).collect()))
}

/// The entries `foreach` yields for an array or a `Traversable`, `None` for others.
pub(super) fn entries_of(value: &Value) -> Result<Option<Vec<(Key, Value)>>> {
    Ok(match value {
        Value::Array(array) => Some(owned_entries(array)),
        Value::Object(object) => {
            if let Some(storage) = crate::persistence::ObjectStorage::from_value(value) {
                let objects = storage.to_vec()?.into_iter().collect();
                return Ok(Some(owned_entries(&objects)));
            }
            object.iterate().map(|entries| {
                entries
                    .into_iter()
                    .map(|(key, value)| match key {
                        Value::Int(key) => (Key::Int(key), value),
                        key => (Key::from(text(Some(&key))), value),
                    })
                    .collect()
            })
        }
        _ => None,
    })
}

fn owned_entries(array: &Array) -> Vec<(Key, Value)> {
    array
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}
