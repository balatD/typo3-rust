//! `formvh:translateElementProperty` and `formvh:translateElementError`.

use std::any::Any;

use typo3_fluid::view_helper::ArgumentDefinitions;
use typo3_fluid::{Exception, Invocation, Result, ViewHelper};
use typo3_fluid_typo3::php::{to_int, value_to_string};
use typo3_php::Value;

use super::render::target;
use super::{ROOT_RENDERABLE, argument, form_runtime, required};
use crate::class;
use crate::translation_frontend::{translate_element_error, translate_element_value};

pub(super) struct TranslateElementProperty;

impl ViewHelper for TranslateElementProperty {
    fn class_name(&self) -> &str {
        class!("ViewHelpers\\TranslateElementPropertyViewHelper")
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        required(arguments, "element", ROOT_RENDERABLE)?;
        argument(arguments, "property", "mixed")?;
        argument(arguments, "renderingOptionProperty", "mixed")?;
        argument(arguments, "languageKey", "string")
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let mut path = None;
        for name in ["property", "renderingOptionProperty"] {
            let value = this.argument(name);
            if !matches!(value, Value::Null | Value::String(_) | Value::Array(_)) {
                return Err(Exception::new(
                    "TYPO3\\CMS\\Extbase\\Mvc\\Exception\\InvalidArgumentValueException",
                    format!("Arguments \"{name}\" either must be string or array"),
                    1504871830,
                ));
            }
            if value.to_bool() {
                path = path.or(Some(value));
            }
        }
        let path = match path {
            None => Vec::new(),
            Some(Value::Array(parts)) => {
                parts.values().map(value_to_string).collect::<Result<_>>()?
            }
            Some(part) => vec![value_to_string(&part)?],
        };
        let path: Vec<&str> = path.iter().map(String::as_str).collect();
        let locale = match this.argument("languageKey") {
            Value::Null => None,
            locale => Some(value_to_string(&locale)?),
        };
        let target = target(this, "element")?;
        let runtime = form_runtime(this)?;
        Ok(translate_element_value(
            &target,
            &path,
            &runtime,
            locale.as_deref(),
        )?)
    }
}

pub(super) struct TranslateElementError;

impl ViewHelper for TranslateElementError {
    fn class_name(&self) -> &str {
        class!("ViewHelpers\\TranslateElementErrorViewHelper")
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        required(arguments, "element", ROOT_RENDERABLE)?;
        required(arguments, "error", "TYPO3\\CMS\\Extbase\\Error\\Error")
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let Value::Object(error) = this.argument("error") else {
            return Err(typo3_fluid_typo3::unsupported("an error that is no object"));
        };
        let get = |method: &str| error.call_method(method, Vec::new());
        let Value::Array(arguments) = get("getArguments")? else {
            return Err(typo3_fluid_typo3::unsupported("an error without arguments"));
        };
        let text = translate_element_error(
            &target(this, "element")?,
            to_int(&get("getCode")?),
            &arguments,
            &value_to_string(&get("__toString")?)?,
            &form_runtime(this)?,
        )?;
        Ok(text.into())
    }
}
