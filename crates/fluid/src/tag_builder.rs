//! `TagBuilder` and the shared part of `AbstractTagBasedViewHelper`.

use std::cell::RefCell;

use indexmap::IndexMap;
use typo3_php::string::{ENT_DEFAULT, htmlspecialchars};
use typo3_php::{Array, Key, Value, pcre};

use crate::error::{Exception, PHP_INVALID_ARGUMENT_EXCEPTION, Result};
use crate::php;
use crate::view_helper::{ArgumentDefinition, ArgumentDefinitions, Invocation};

/// `TagBuilder`: an HTML tag with escaped attributes.
#[derive(Clone, Debug, Default)]
pub struct TagBuilder {
    tag_name: String,
    content: Option<Vec<u8>>,
    attributes: IndexMap<String, Vec<u8>>,
    force_closing_tag: bool,
    ignore_empty_attributes: bool,
}

impl TagBuilder {
    pub fn new(tag_name: &str, content: Option<&[u8]>) -> Self {
        Self {
            tag_name: tag_name.to_owned(),
            content: Some(content.map(<[u8]>::to_vec).unwrap_or_default()),
            ..Self::default()
        }
    }

    pub fn set_tag_name(&mut self, tag_name: &str) {
        self.tag_name = tag_name.to_owned();
    }

    pub fn tag_name(&self) -> &str {
        &self.tag_name
    }

    pub fn set_content(&mut self, content: Option<Vec<u8>>) {
        self.content = content;
    }

    pub fn content(&self) -> Option<&[u8]> {
        self.content.as_deref()
    }

    pub fn has_content(&self) -> bool {
        self.content.as_ref().is_some_and(|c| !c.is_empty())
    }

    pub fn force_closing_tag(&mut self, force: bool) {
        self.force_closing_tag = force;
    }

    pub fn has_attribute(&self, name: &str) -> bool {
        self.attributes.contains_key(name)
    }

    pub fn attribute(&self, name: &str) -> Option<&[u8]> {
        self.attributes.get(name).map(Vec::as_slice)
    }

    pub fn attributes(&self) -> &IndexMap<String, Vec<u8>> {
        &self.attributes
    }

    /// `ignoreEmptyAttributes()`: also drops the empty attributes already set.
    pub fn ignore_empty_attributes(&mut self, ignore: bool) {
        self.ignore_empty_attributes = ignore;
        if ignore {
            self.attributes
                .retain(|_, value| !typo3_php::string::trim(value).is_empty());
        }
    }

    /// `addAttribute()`: `data`/`aria` arrays expand, `null`/`false` remove, `true` repeats
    /// the name, values are escaped unless `escape` is false.
    pub fn add_attribute(&mut self, name: &str, value: &Value, escape: bool) -> Result<()> {
        let invalid = pcre::preg_match(
            br"/[^0-9A-Za-z!#\$%()*+,\.:;?@\[\]\^_`{|}~-]/",
            name.as_bytes(),
        );
        if matches!(invalid, Ok(Some(_))) {
            return Err(Exception::new(
                PHP_INVALID_ARGUMENT_EXCEPTION,
                format!("Invalid attribute name provided: {name}"),
                1721982367,
            ));
        }
        if let Some(items) = php::iterate(value) {
            if name != "data" && name != "aria" {
                return Err(Exception::new(
                    PHP_INVALID_ARGUMENT_EXCEPTION,
                    format!("Value of tag attribute \"{name}\" cannot be of type array."),
                    1709565127,
                ));
            }
            for (key, item) in items {
                let key = String::from_utf8_lossy(&php::to_string(&key)?).into_owned();
                self.add_attribute(&format!("{name}-{key}"), &item, escape)?;
            }
            return Ok(());
        }
        let text = match value {
            Value::Null | Value::Bool(false) => {
                self.remove_attribute(name);
                return Ok(());
            }
            Value::Bool(true) => name.as_bytes().to_vec(),
            other => php::to_string(other)?,
        };
        if self.ignore_empty_attributes && typo3_php::string::trim(&text).is_empty() {
            return Ok(());
        }
        let text = if escape {
            php::with(|w| htmlspecialchars(&text, ENT_DEFAULT, b"", true, w))
        } else {
            text
        };
        self.attributes.insert(name.to_owned(), text);
        Ok(())
    }

    /// `addAttributes()`.
    pub fn add_attributes(&mut self, attributes: &Array, escape: bool) -> Result<()> {
        for (key, value) in attributes.iter() {
            let name = match key {
                Key::Int(i) => i.to_string(),
                Key::String(s) => String::from_utf8_lossy(s).into_owned(),
            };
            self.add_attribute(&name, value, escape)?;
        }
        Ok(())
    }

    pub fn remove_attribute(&mut self, name: &str) {
        self.attributes.shift_remove(name);
    }

    /// `reset()`; keeps `ignoreEmptyAttributes` like upstream.
    pub fn reset(&mut self) {
        self.tag_name.clear();
        self.content = Some(Vec::new());
        self.attributes.clear();
        self.force_closing_tag = false;
    }

    /// `render()`.
    pub fn render(&self) -> Vec<u8> {
        if self.tag_name.is_empty() || self.tag_name == "0" {
            return Vec::new();
        }
        let mut output = format!("<{}", self.tag_name).into_bytes();
        for (name, value) in &self.attributes {
            output.extend_from_slice(format!(" {name}=\"").as_bytes());
            output.extend_from_slice(value);
            output.push(b'"');
        }
        if self.has_content() || self.force_closing_tag {
            output.push(b'>');
            output.extend_from_slice(self.content.as_deref().unwrap_or_default());
            output.extend_from_slice(format!("</{}>", self.tag_name).as_bytes());
        } else {
            output.extend_from_slice(b" />");
        }
        output
    }
}

/// The state and behaviour of `AbstractTagBasedViewHelper` for ViewHelpers to embed: they
/// call [`TagBased::register_arguments`] in `initialize_arguments`, delegate
/// `initialize` and `handle_additional_arguments`, accept any additional argument and
/// build their output with [`TagBased::tag`].
pub struct TagBased {
    tag_name: String,
    tag: RefCell<TagBuilder>,
    additional_arguments: RefCell<Array>,
}

impl TagBased {
    pub fn new(tag_name: &str) -> Self {
        Self {
            tag_name: tag_name.to_owned(),
            tag: RefCell::new(TagBuilder::new(tag_name, None)),
            additional_arguments: RefCell::new(Array::new()),
        }
    }

    /// The tag builder (`$this->tag`).
    pub fn tag(&self) -> std::cell::RefMut<'_, TagBuilder> {
        self.tag.borrow_mut()
    }

    /// `AbstractTagBasedViewHelper::initializeArguments()`.
    pub fn register_arguments(arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(ArgumentDefinition::new(
            "additionalAttributes",
            "array",
            "Additional tag attributes. They will be added directly to the resulting HTML tag.",
        ))?;
        arguments.register(ArgumentDefinition::new(
            "data",
            "array",
            "Additional data-* attributes. They will each be added with a \"data-\" prefix.",
        ))?;
        arguments.register(ArgumentDefinition::new(
            "aria",
            "array",
            "Additional aria-* attributes. They will each be added with a \"aria-\" prefix.",
        ))?;
        Ok(())
    }

    /// `AbstractTagBasedViewHelper::handleAdditionalArguments()`.
    pub fn handle_additional_arguments(&self, arguments: Array) {
        *self.additional_arguments.borrow_mut() = arguments;
    }

    /// `$this->additionalArguments`.
    pub fn additional_arguments(&self) -> Array {
        self.additional_arguments.borrow().clone()
    }

    /// `AbstractTagBasedViewHelper::initialize()`.
    pub fn initialize(&self, this: &Invocation) -> Result<()> {
        let mut tag = self.tag.borrow_mut();
        tag.reset();
        tag.set_tag_name(&self.tag_name);
        if let Value::Array(attributes) = this.argument("additionalAttributes") {
            tag.add_attributes(&attributes, true)?;
        }
        for prefix in ["data", "aria"] {
            if let Value::Array(values) = this.argument(prefix) {
                for (key, value) in values.iter() {
                    let key =
                        String::from_utf8_lossy(&php::to_string(&key.to_value())?).into_owned();
                    tag.add_attribute(&format!("{prefix}-{key}"), value, true)?;
                }
            }
        }
        for (key, value) in self.additional_arguments.borrow().iter() {
            if !value.is_null() && !matches!(value, Value::String(s) if s.is_empty()) {
                let name = String::from_utf8_lossy(&php::to_string(&key.to_value())?).into_owned();
                tag.add_attribute(&name, value, true)?;
            }
        }
        Ok(())
    }

    /// `AbstractTagBasedViewHelper::render()`.
    pub fn render(&self) -> Value {
        Value::String(self.tag.borrow().render())
    }
}
