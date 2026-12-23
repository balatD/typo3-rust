//! `Error\Result`: messages by property path.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use indexmap::IndexMap;
use typo3_php::{Array, Key, Object, Value};

use super::Message;
use crate::{Error, Result};

const CLASS: &str = "TYPO3\\CMS\\Extbase\\Error\\Result";

/// The three kinds of messages a result keeps apart.
#[derive(Clone, Copy)]
enum Severity {
    Error,
    Warning,
    Notice,
}

const SEVERITIES: [Severity; 3] = [Severity::Error, Severity::Warning, Severity::Notice];

/// A node of the result tree. Nodes are shared: `forProperty()` returns the node itself, and
/// `merge()` takes over the nodes of the other result.
pub struct ErrorResult {
    this: Weak<ErrorResult>,
    messages: [RefCell<Vec<Rc<Message>>>; 3],
    /// `errorsExist`, `warningsExist` and `noticesExist`, also set for messages below.
    exist: [Cell<bool>; 3],
    properties: RefCell<IndexMap<Key, Rc<ErrorResult>>>,
    parent: RefCell<Weak<ErrorResult>>,
}

impl ErrorResult {
    #[allow(clippy::new_ret_no_self)]
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|this| Self {
            this: this.clone(),
            messages: Default::default(),
            exist: Default::default(),
            properties: Default::default(),
            parent: Default::default(),
        })
    }

    pub fn from_value(value: &Value) -> Option<Rc<Self>> {
        match value {
            Value::Object(object) => object.as_any()?.downcast_ref::<Self>()?.this.upgrade(),
            _ => None,
        }
    }

    pub fn to_value(self: &Rc<Self>) -> Value {
        Value::Object(self.clone())
    }

    fn rc(&self) -> Rc<Self> {
        self.this
            .upgrade()
            .expect("a result lives in the Rc it is created in")
    }

    /// `setParent()`.
    pub fn set_parent(&self, parent: &Rc<ErrorResult>) {
        let weak = Rc::downgrade(parent);
        if self.parent.borrow().ptr_eq(&weak) {
            return;
        }
        *self.parent.borrow_mut() = weak;
        for severity in SEVERITIES {
            if self.has(severity) {
                parent.set_exist(severity);
            }
        }
    }

    fn set_exist(&self, severity: Severity) {
        self.exist[severity as usize].set(true);
        if let Some(parent) = self.parent.borrow().upgrade() {
            parent.set_exist(severity);
        }
    }

    fn add(&self, severity: Severity, message: Rc<Message>) {
        self.messages[severity as usize].borrow_mut().push(message);
        self.set_exist(severity);
    }

    pub fn add_error(&self, error: impl Into<Rc<Message>>) {
        self.add(Severity::Error, error.into());
    }

    pub fn add_warning(&self, warning: impl Into<Rc<Message>>) {
        self.add(Severity::Warning, warning.into());
    }

    pub fn add_notice(&self, notice: impl Into<Rc<Message>>) {
        self.add(Severity::Notice, notice.into());
    }

    fn list(&self, severity: Severity) -> Vec<Rc<Message>> {
        self.messages[severity as usize].borrow().clone()
    }

    /// `getErrors()`: of this node only.
    pub fn errors(&self) -> Vec<Rc<Message>> {
        self.list(Severity::Error)
    }

    pub fn warnings(&self) -> Vec<Rc<Message>> {
        self.list(Severity::Warning)
    }

    pub fn notices(&self) -> Vec<Rc<Message>> {
        self.list(Severity::Notice)
    }

    /// `forProperty()`: the node of a property path, created if needed.
    pub fn for_property(&self, path: &str) -> Rc<ErrorResult> {
        let mut result = self.rc();
        if path.is_empty() {
            return result;
        }
        for name in path.split('.') {
            let key = Key::from(name);
            let known = result.properties.borrow().get(&key).cloned();
            result = known.unwrap_or_else(|| {
                let child = Self::new();
                child.set_parent(&result);
                result.properties.borrow_mut().insert(key, child.clone());
                child
            });
        }
        result
    }

    /// `getSubResults()`.
    pub fn sub_results(&self) -> Vec<(Key, Rc<ErrorResult>)> {
        self.properties
            .borrow()
            .iter()
            .map(|(key, result)| (key.clone(), result.clone()))
            .collect()
    }

    fn has(&self, severity: Severity) -> bool {
        !self.messages[severity as usize].borrow().is_empty()
            || self.properties.borrow().values().any(|r| r.has(severity))
    }

    /// `hasErrors()`: here or below.
    pub fn has_errors(&self) -> bool {
        self.has(Severity::Error)
    }

    pub fn has_warnings(&self) -> bool {
        self.has(Severity::Warning)
    }

    pub fn has_notices(&self) -> bool {
        self.has(Severity::Notice)
    }

    /// `hasMessages()`.
    pub fn has_messages(&self) -> bool {
        self.exist.iter().any(Cell::get)
    }

    /// `clear()`.
    pub fn clear(&self) {
        for severity in SEVERITIES {
            self.messages[severity as usize].borrow_mut().clear();
            self.exist[severity as usize].set(false);
        }
        self.properties.borrow_mut().clear();
    }

    /// `merge()`: takes over the messages of the other result.
    pub fn merge(&self, other: &ErrorResult) {
        for severity in SEVERITIES {
            for message in other.list(severity) {
                self.add(severity, message);
            }
        }
        for (key, result) in other.sub_results() {
            let known = self.properties.borrow().get(&key).cloned();
            match known.filter(|known| known.has_messages()) {
                Some(known) => known.merge(&result),
                None => {
                    self.properties.borrow_mut().insert(key, result.clone());
                    result.set_parent(&self.rc());
                }
            }
        }
    }

    fn flatten(&self, severity: Severity) -> Vec<(String, Vec<Rc<Message>>)> {
        let mut flat = IndexMap::new();
        self.collect(severity, &mut Vec::new(), &mut flat);
        flat.into_iter().collect()
    }

    fn collect(
        &self,
        severity: Severity,
        path: &mut Vec<String>,
        flat: &mut IndexMap<String, Vec<Rc<Message>>>,
    ) {
        let messages = self.list(severity);
        if !messages.is_empty() {
            flat.insert(path.join("."), messages);
        }
        for (key, result) in self.sub_results() {
            path.push(match key {
                Key::Int(int) => int.to_string(),
                Key::String(name) => String::from_utf8_lossy(&name).into_owned(),
            });
            result.collect(severity, path, flat);
            path.pop();
        }
    }

    /// `getFlattenedErrors()`: all errors by property path, "" for this node.
    pub fn flattened_errors(&self) -> Vec<(String, Vec<Rc<Message>>)> {
        self.flatten(Severity::Error)
    }

    pub fn flattened_warnings(&self) -> Vec<(String, Vec<Rc<Message>>)> {
        self.flatten(Severity::Warning)
    }

    pub fn flattened_notices(&self) -> Vec<(String, Vec<Rc<Message>>)> {
        self.flatten(Severity::Notice)
    }

    fn call(&self, name: &str, arguments: &[Value]) -> Result<Value> {
        let result = || {
            arguments
                .first()
                .and_then(Self::from_value)
                .ok_or_else(|| Error::unsupported(format!("{CLASS}::{name}() of others")))
        };
        let list = |severity| Value::Array(messages_array(self.list(severity)));
        let first = |severity| {
            self.list(severity)
                .first()
                .map_or(Value::Bool(false), Message::to_value)
        };
        let flat = |severity| -> Value {
            self.flatten(severity)
                .into_iter()
                .map(|(path, messages)| (path, messages_array(messages)))
                .collect::<Array>()
                .into()
        };
        Ok(match name.to_ascii_lowercase().as_str() {
            "geterrors" => list(Severity::Error),
            "getwarnings" => list(Severity::Warning),
            "getnotices" => list(Severity::Notice),
            "getfirsterror" => first(Severity::Error),
            "getfirstwarning" => first(Severity::Warning),
            "getfirstnotice" => first(Severity::Notice),
            "getflattenederrors" => flat(Severity::Error),
            "getflattenedwarnings" => flat(Severity::Warning),
            "getflattenednotices" => flat(Severity::Notice),
            "haserrors" => self.has_errors().into(),
            "haswarnings" => self.has_warnings().into(),
            "hasnotices" => self.has_notices().into(),
            "hasmessages" => self.has_messages().into(),
            "getsubresults" => self
                .sub_results()
                .into_iter()
                .map(|(key, result)| (key, result.to_value()))
                .collect::<Array>()
                .into(),
            "forproperty" => {
                let path = arguments.first().and_then(Value::as_str);
                self.for_property(path.unwrap_or_default()).to_value()
            }
            "clear" => {
                self.clear();
                Value::Null
            }
            "merge" => {
                self.merge(&*result()?);
                Value::Null
            }
            "setparent" => {
                self.set_parent(&result()?);
                Value::Null
            }
            _ if self.has_method(name) => {
                return Err(Error::unsupported(format!("{CLASS}::{name}()")));
            }
            _ => {
                return Err(Error::new(
                    typo3_php::Error::ERROR,
                    0,
                    format!("Call to undefined method {CLASS}::{name}()"),
                ));
            }
        })
    }
}

fn messages_array(messages: Vec<Rc<Message>>) -> Array {
    messages.iter().map(Message::to_value).collect()
}

impl Object for ErrorResult {
    fn class_name(&self) -> &str {
        CLASS
    }

    fn has_method(&self, name: &str) -> bool {
        [
            "setParent",
            "addError",
            "addWarning",
            "addNotice",
            "getErrors",
            "getWarnings",
            "getNotices",
            "getFirstError",
            "getFirstWarning",
            "getFirstNotice",
            "forProperty",
            "recurseThroughResult",
            "hasMessages",
            "clear",
            "hasErrors",
            "hasWarnings",
            "hasNotices",
            "getFlattenedErrors",
            "getFlattenedWarnings",
            "getFlattenedNotices",
            "merge",
            "getSubResults",
        ]
        .iter()
        .any(|method| method.eq_ignore_ascii_case(name))
    }

    fn call_method(&self, name: &str, arguments: Vec<Value>) -> Result<Value, typo3_php::Error> {
        Ok(self.call(name, &arguments)?)
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}
