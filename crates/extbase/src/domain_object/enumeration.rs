//! Backed enums as property types and values.

use std::rc::Rc;

use typo3_php::{Array, Object, Value};

use crate::reflection::value_name;
use crate::{Error, Result};

struct EnumCase {
    class: Rc<str>,
    name: String,
    /// `None` for enums that are not backed.
    value: Option<Value>,
}

impl Object for EnumCase {
    fn class_name(&self) -> &str {
        &self.class
    }

    fn property(&self, name: &str) -> Option<Value> {
        self.properties().get(&name.into()).cloned()
    }

    fn properties(&self) -> Array {
        let mut properties: Array = [("name", self.name.as_str())].into_iter().collect();
        if let Some(value) = &self.value {
            properties.insert("value", value.clone());
        }
        properties
    }

    fn instance_of(&self, class: &str) -> bool {
        let class = class.trim_start_matches('\\');
        let backed = self.value.is_some() && class.eq_ignore_ascii_case("BackedEnum");
        backed
            || [&*self.class, "UnitEnum"]
                .iter()
                .any(|name| name.eq_ignore_ascii_case(class))
    }
}

/// An enum, usually a backed one. Its cases are singletons: declare an enum once and clone it, so that cases
/// stay identical.
#[derive(Clone)]
pub struct BackedEnum {
    class: Rc<str>,
    cases: Rc<Vec<(String, Value, Value)>>,
}

impl BackedEnum {
    pub fn new<V: Into<Value>>(
        class: &str,
        cases: impl IntoIterator<Item = (&'static str, V)>,
    ) -> Self {
        Self::with_cases(
            class,
            cases.into_iter().map(|(n, value)| (n, Some(value.into()))),
        )
    }

    /// An enum without values.
    pub fn unbacked(class: &str, cases: impl IntoIterator<Item = &'static str>) -> Self {
        Self::with_cases(class, cases.into_iter().map(|name| (name, None)))
    }

    fn with_cases(class: &str, cases: impl Iterator<Item = (&'static str, Option<Value>)>) -> Self {
        let class: Rc<str> = class.trim_start_matches('\\').into();
        let cases = cases
            .map(|(name, value)| {
                let case = Value::object(EnumCase {
                    class: class.clone(),
                    name: name.to_owned(),
                    value: value.clone(),
                });
                (name.to_owned(), value.unwrap_or(Value::Null), case)
            })
            .collect();
        Self {
            class,
            cases: Rc::new(cases),
        }
    }

    pub fn class_name(&self) -> &str {
        &self.class
    }

    /// `Enum::NAME`.
    pub fn case(&self, name: &str) -> Result<Value> {
        self.cases
            .iter()
            .find(|(case, _, _)| case == name)
            .map(|(_, _, object)| object.clone())
            .ok_or_else(|| {
                Error::new(
                    typo3_php::Error::ERROR,
                    0,
                    format!("Undefined constant {}::{name}", self.class),
                )
            })
    }

    /// `Enum::cases()`.
    pub fn cases(&self) -> impl Iterator<Item = &Value> {
        self.cases.iter().map(|(_, _, object)| object)
    }

    /// `Enum::tryFrom()` or `Enum::from()` in a file with strict types.
    pub(crate) fn case_of(&self, value: &Value, nullable: bool) -> Result<Value> {
        let backing = self.cases.first().map(|(_, value, _)| value_name(value));
        let given = value_name(value);
        if let Some(backing) = backing.filter(|backing| *backing != given) {
            let method = if nullable { "tryFrom" } else { "from" };
            return Err(Error::new(
                typo3_php::Error::TYPE_ERROR,
                0,
                format!(
                    "{}::{method}(): Argument #1 ($value) must be of type {backing}, {given} given",
                    self.class
                ),
            ));
        }
        match self.try_from(value) {
            Some(case) => Ok(case),
            None if nullable => Ok(Value::Null),
            None => {
                let value = match value {
                    Value::String(_) => format!("{:?}", value.as_str().unwrap_or_default()),
                    value => typo3_datahandler::php::string(value),
                };
                Err(Error::new(
                    "ValueError",
                    0,
                    format!(
                        "{value} is not a valid backing value for enum {}",
                        self.class
                    ),
                ))
            }
        }
    }

    /// `Enum::tryFrom()` for a value of the backing type.
    pub fn try_from(&self, value: &Value) -> Option<Value> {
        self.cases
            .iter()
            .find(|(_, backing, _)| typo3_php::compare::identical(backing, value))
            .map(|(_, _, object)| object.clone())
    }
}
