//! `f:form` and `f:form.*`. Without an Extbase request (which is not ported) `f:form` fails,
//! and the fields that read submitted values fail where upstream asks for the request.

use typo3_fluid::view_helper::ArgumentDefinitions;
use typo3_fluid::{Exception, Invocation, TagBased, ViewHelper};
use typo3_php::{Array, Value};

use super::link::tag_based;
use super::{arg, arg_default, arg_required, class, string};
use crate::Result;

const FORM_VIEW_HELPER: &str = "TYPO3\\CMS\\Fluid\\ViewHelpers\\FormViewHelper";
const SELECT_VIEW_HELPER: &str = "TYPO3\\CMS\\Fluid\\ViewHelpers\\Form\\SelectViewHelper";

fn extbase_request_missing() -> Exception {
    super::runtime(
        "Form ViewHelpers are Extbase specific and need an Extbase Request to work",
        1663617170,
    )
}

fn field_arguments(arguments: &mut ArgumentDefinitions) -> Result<()> {
    TagBased::register_arguments(arguments)?;
    arg(arguments, "name", "string", "Name of input tag")?;
    arg(arguments, "value", "mixed", "Value of input tag")?;
    arg(
        arguments,
        "property",
        "string",
        "Name of Object Property. If used in conjunction with <f:form object=\"...\">, the \"name\" property will be ignored, while \"value\" can be used to specify a default field value instead of the object property value.",
    )
}

/// `getName()` outside an `f:form` (no object accessor mode, no prefix).
fn name(this: &Invocation) -> Result<String> {
    let container = this.rendering_context().view_helper_variable_container();
    if container.exists(FORM_VIEW_HELPER, "formObjectName")
        || container.exists(FORM_VIEW_HELPER, "fieldNamePrefix")
    {
        return Err(crate::unsupported("form fields inside f:form"));
    }
    if matches!(this.argument("value"), Value::Object(_)) {
        return Err(crate::unsupported("domain objects as form field values"));
    }
    match this.argument("name") {
        Value::Null => Ok(String::new()),
        other => string(&other),
    }
}

/// `registerFieldNameForFormTokenGeneration()`.
fn register_field_name(this: &Invocation, name: &str) {
    let container = this.rendering_context().view_helper_variable_container();
    let mut names = match container.get(FORM_VIEW_HELPER, "formFieldNames") {
        Value::Array(names) => names,
        _ => Array::new(),
    };
    names.push(name);
    container.add_or_update(FORM_VIEW_HELPER, "formFieldNames", Value::Array(names));
}

/// `getValueAttribute()` without submitted data.
fn value_attribute(this: &Invocation) -> Value {
    this.argument("value")
}

macro_rules! form_field {
    ($name:ident, $tag:literal) => {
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
    };
}

form_field!(Button, "button");
form_field!(Submit, "input");
form_field!(Hidden, "input");
form_field!(Password, "input");
form_field!(Textfield, "input");
form_field!(Textarea, "textarea");
form_field!(Checkbox, "input");
form_field!(Radio, "input");
form_field!(Option, "option");
form_field!(Optgroup, "optgroup");
form_field!(Form, "form");

impl ViewHelper for Button {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Form\\ButtonViewHelper");
    tag_based!();

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        field_arguments(arguments)?;
        arg_default(
            arguments,
            "type",
            "string",
            "Specifies the type of button (e.g. \"button\", \"reset\" or \"submit\")",
            "submit",
        )
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let name = name(this)?;
        register_field_name(this, &name);
        let value = string(&value_attribute(this))?;
        let content = string(&this.render_children()?)?;
        let mut tag = self.tag.tag();
        tag.add_attribute("type", &this.argument("type"), true)?;
        tag.add_attribute("name", &Value::from(name), true)?;
        tag.add_attribute("value", &Value::from(value), true)?;
        tag.set_content(Some(content.into_bytes()));
        tag.force_closing_tag(true);
        Ok(Value::String(tag.render()))
    }
}

impl ViewHelper for Submit {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Form\\SubmitViewHelper");
    tag_based!();

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        field_arguments(arguments)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let name = name(this)?;
        register_field_name(this, &name);
        let value = string(&value_attribute(this))?;
        let mut tag = self.tag.tag();
        tag.add_attribute("type", &Value::from("submit"), true)?;
        tag.add_attribute("value", &Value::from(value), true)?;
        if !crate::php::php_empty(&name) {
            tag.add_attribute("name", &Value::from(name), true)?;
        }
        Ok(Value::String(tag.render()))
    }
}

impl ViewHelper for Hidden {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Form\\HiddenViewHelper");
    tag_based!();

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        field_arguments(arguments)?;
        arg_default(
            arguments,
            "respectSubmittedDataValue",
            "bool",
            "enable or disable the usage of the submitted values",
            true,
        )
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let name = name(this)?;
        register_field_name(this, &name);
        if this.argument("respectSubmittedDataValue").to_bool() {
            return Err(extbase_request_missing());
        }
        let value = string(&value_attribute(this))?;
        let mut tag = self.tag.tag();
        tag.add_attribute("type", &Value::from("hidden"), true)?;
        tag.add_attribute("name", &Value::from(name), true)?;
        tag.add_attribute("value", &Value::from(value), true)?;
        Ok(Value::String(tag.render()))
    }
}

impl ViewHelper for Password {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Form\\PasswordViewHelper");
    tag_based!();

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        field_arguments(arguments)?;
        arg_default(
            arguments,
            "errorClass",
            "string",
            "CSS class to set if there are errors for this ViewHelper",
            "f3-form-error",
        )?;
        arg_default(
            arguments,
            "respectSubmittedDataValue",
            "bool",
            "If set to false (default), any user-submitted data is not displayed in the output. If set to true, the password is emitted as clear text in the response. This is not recommended from a security point of view.",
            false,
        )
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let name = name(this)?;
        register_field_name(this, &name);
        if this.argument("respectSubmittedDataValue").to_bool() {
            return Err(extbase_request_missing());
        }
        let value = string(&value_attribute(this))?;
        let mut tag = self.tag.tag();
        tag.add_attribute("type", &Value::from("password"), true)?;
        tag.add_attribute("name", &Value::from(name), true)?;
        tag.add_attribute("value", &Value::from(value), true)?;
        Ok(Value::String(tag.render()))
    }
}

pub struct Upload {
    tag: TagBased,
    multiple: std::cell::RefCell<bool>,
}

impl Default for Upload {
    fn default() -> Self {
        Self {
            tag: TagBased::new("input"),
            multiple: std::cell::RefCell::new(false),
        }
    }
}

impl ViewHelper for Upload {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Form\\UploadViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        field_arguments(arguments)?;
        arg_default(
            arguments,
            "errorClass",
            "string",
            "CSS class to set if there are errors for this ViewHelper",
            "f3-form-error",
        )
    }

    fn validate_additional_arguments(
        &self,
        _node: &typo3_fluid::node::ViewHelperNode,
        _arguments: &[typo3_php::Key],
    ) -> Result<()> {
        Ok(())
    }

    fn handle_additional_arguments(&self, _this: &Invocation, arguments: Array) -> Result<()> {
        *self.multiple.borrow_mut() = arguments
            .get(&typo3_php::Key::from("multiple"))
            .is_some_and(|v| !v.is_null());
        self.tag.handle_additional_arguments(arguments);
        Ok(())
    }

    fn initialize(&self, this: &Invocation) -> Result<()> {
        self.tag.initialize(this)
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let multiple = *self.multiple.borrow();
        let name = name(this)?;
        for field in ["name", "type", "tmp_name", "error", "size"] {
            let token = if multiple {
                format!("{name}[*][{field}]")
            } else {
                format!("{name}[{field}]")
            };
            register_field_name(this, &token);
        }
        let mut tag = self.tag.tag();
        tag.add_attribute("type", &Value::from("file"), true)?;
        let name = if multiple { format!("{name}[]") } else { name };
        tag.add_attribute("name", &Value::from(name), true)?;
        Ok(Value::String(tag.render()))
    }
}

impl ViewHelper for Textfield {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Form\\TextfieldViewHelper");
    tag_based!();

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        field_arguments(arguments)?;
        arg_default(
            arguments,
            "errorClass",
            "string",
            "CSS class to set if there are errors for this ViewHelper",
            "f3-form-error",
        )?;
        arg_default(
            arguments,
            "required",
            "bool",
            "If the field is required or not",
            false,
        )?;
        arg_default(
            arguments,
            "type",
            "string",
            "The field type, e.g. \"text\", \"email\", \"url\" etc.",
            "text",
        )
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let name = name(this)?;
        register_field_name(this, &name);
        Err(extbase_request_missing())
    }
}

impl ViewHelper for Textarea {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Form\\TextareaViewHelper");
    tag_based!();

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        field_arguments(arguments)?;
        arg_default(
            arguments,
            "errorClass",
            "string",
            "CSS class to set if there are errors for this ViewHelper",
            "f3-form-error",
        )?;
        arg_default(
            arguments,
            "required",
            "bool",
            "Specifies whether the textarea is required",
            false,
        )
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let name = name(this)?;
        register_field_name(this, &name);
        Err(extbase_request_missing())
    }
}

impl ViewHelper for Checkbox {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Form\\CheckboxViewHelper");
    tag_based!();

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        field_arguments(arguments)?;
        arg_default(
            arguments,
            "errorClass",
            "string",
            "CSS class to set if there are errors for this ViewHelper",
            "f3-form-error",
        )?;
        arg_required(
            arguments,
            "value",
            "string",
            "Value of input tag. Required for checkboxes",
        )?;
        arg(
            arguments,
            "checked",
            "bool",
            "Specifies that the input element should be preselected",
        )?;
        arg_default(
            arguments,
            "multiple",
            "bool",
            "Specifies whether this checkbox belongs to a multivalue (is part of a checkbox group)",
            false,
        )
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        name(this)?;
        Err(extbase_request_missing())
    }
}

impl ViewHelper for Radio {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Form\\RadioViewHelper");
    tag_based!();

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        field_arguments(arguments)?;
        arg_default(
            arguments,
            "errorClass",
            "string",
            "CSS class to set if there are errors for this ViewHelper",
            "f3-form-error",
        )?;
        arg(
            arguments,
            "checked",
            "bool",
            "Specifies that the input element should be preselected",
        )?;
        arg_required(
            arguments,
            "value",
            "string",
            "Value of input tag. Required for radio buttons",
        )
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        name(this)?;
        Err(extbase_request_missing())
    }
}

impl ViewHelper for Option {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Form\\Select\\OptionViewHelper");
    tag_based!();

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg(
            arguments,
            "selected",
            "boolean",
            "If set, overrides automatic detection of selected state for this option.",
        )?;
        arg(
            arguments,
            "additionalAttributes",
            "array",
            "Additional tag attributes. They will be added directly to the resulting HTML tag.",
        )?;
        arg(
            arguments,
            "data",
            "array",
            "Additional data-* attributes. They will each be added with a \"data-\" prefix.",
        )?;
        arg(
            arguments,
            "value",
            "mixed",
            "Value to be inserted in HTML tag - must be convertible to string!",
        )
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let children = this.render_children()?;
        let content = string(&children)?;
        let value = match this.argument("value") {
            Value::Null => children,
            value => value,
        };
        let value = string(&value)?;
        let container = this.rendering_context().view_helper_variable_container();
        let selected = match this.argument("selected") {
            Value::Null => {
                let selected_value = container.get(SELECT_VIEW_HELPER, "selectedValue");
                match selected_value {
                    Value::Array(values) => values
                        .values()
                        .map(string)
                        .collect::<Result<Vec<_>>>()?
                        .contains(&value),
                    Value::Object(_) => {
                        return Err(crate::unsupported("iterators as selected values"));
                    }
                    other => value == string(&other)?,
                }
            }
            selected => selected.to_bool(),
        };
        let mut tag = self.tag.tag();
        tag.set_content(Some(content.into_bytes()));
        if selected {
            tag.add_attribute("selected", &Value::from("selected"), true)?;
        }
        tag.add_attribute("value", &Value::from(value), true)?;
        drop(tag);
        let parent = container.get(
            SELECT_VIEW_HELPER,
            "registerFieldNameForFormTokenGeneration",
        );
        if parent.to_bool() {
            register_field_name(this, &string(&parent)?);
        }
        Ok(Value::String(self.tag.tag().render()))
    }
}

impl ViewHelper for Optgroup {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Form\\Select\\OptgroupViewHelper");
    tag_based!();

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg(
            arguments,
            "additionalAttributes",
            "array",
            "Additional tag attributes. They will be added directly to the resulting HTML tag.",
        )?;
        arg(
            arguments,
            "data",
            "array",
            "Additional data-* attributes. They will each be added with a \"data-\" prefix.",
        )?;
        arg_default(
            arguments,
            "disabled",
            "boolean",
            "If true, option group is rendered as disabled",
            false,
        )
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        if this.argument("disabled").to_bool() {
            self.tag
                .tag()
                .add_attribute("disabled", &Value::from("disabled"), true)?;
        }
        let children = this.render_children()?;
        let mut tag = self.tag.tag();
        tag.set_content(Some(crate::php::value_to_bytes(&children)?));
        Ok(Value::String(tag.render()))
    }
}

impl ViewHelper for Form {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\FormViewHelper");
    tag_based!();

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        TagBased::register_arguments(arguments)?;
        for (name, type_) in [
            ("action", "string"),
            ("arguments", "array"),
            ("extensionName", "string"),
            ("pluginName", "string"),
            ("pageUid", "int"),
            ("object", "mixed"),
            ("pageType", "int"),
            ("noCache", "bool"),
            ("section", "string"),
            ("format", "string"),
            ("additionalParams", "array"),
            ("absolute", "bool"),
            ("addQueryString", "string"),
            ("argumentsToBeExcludedFromQueryString", "array"),
            ("fieldNamePrefix", "string"),
            ("actionUri", "string"),
            ("objectName", "string"),
            ("hiddenFieldClassName", "string"),
            ("controller", "string"),
            ("name", "string"),
            ("enctype", "string"),
            ("method", "string"),
            ("onreset", "string"),
            ("onsubmit", "string"),
            ("target", "string"),
            ("novalidate", "bool"),
            ("requestToken", "mixed"),
            ("signingType", "string"),
        ] {
            arg(arguments, name, type_, name)?;
        }
        Ok(())
    }

    fn render(&self, _this: &Invocation) -> Result<Value> {
        Err(Exception::new(
            "RuntimeException",
            "ViewHelper f:form can be used only in extbase context and needs a request implementing extbase RequestInterface.",
            1639821904,
        ))
    }
}
