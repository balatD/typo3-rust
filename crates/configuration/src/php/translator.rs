//! Translates a file into a value or a list of operations, as `converter/Translator.php` does.

use std::collections::HashMap;
use std::rc::Rc;

use super::method::{EXTBASE, MANAGEMENT, find as find_method};
use super::parser::{
    Argument, Callee, Class, Closure, Constant, Expression, Item, Kind as Node, Part, Statement,
    StatementKind, parse, variables,
};
use super::value::{
    Condition, as_key, choice, conditional, constant, dynamic, enum_case, get, is_dynamic,
    is_identical, key_value, mapping, part, path_value, single, to_yaml,
};
use typo3_php::datetime::TimeZone;

use super::{Classes, Span, Unsupported, function};
use crate::array::{merge, replace_recursive};
use crate::packages::TYPO3_VERSION;
use crate::{Array, Key, Value};

mod policy;

type Result<T> = std::result::Result<T, Unsupported>;

/// What a file is, and what its operations and references start in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Returns data that is used as it is
    Data,
    /// Returns data that may refer to the environment
    Settings,
    /// `ContentSecurityPolicies.php`
    Policies,
    /// Returns a table, which may refer to other values
    Table,
    TcaOverrides,
    SiteOverrides,
    /// `ext_localconf.php` and `additional.php`
    Localconf,
}

impl Kind {
    /// The kind of a file TYPO3 loads, named without suffix.
    pub fn of(name: &str) -> Self {
        let is_in = |directory: &str| name.starts_with(directory);
        match name {
            "ext_localconf" => Kind::Localconf,
            "Configuration/ContentSecurityPolicies" => Kind::Policies,
            _ if is_in("Configuration/TCA/Overrides/") => Kind::TcaOverrides,
            _ if is_in("Configuration/SiteConfiguration/Overrides/") => Kind::SiteOverrides,
            _ if is_in("Configuration/TCA/") || is_in("Configuration/SiteConfiguration/") => {
                Kind::Table
            }
            _ => Kind::Data,
        }
    }

    pub fn has_operations(self) -> bool {
        self.root().is_some()
    }

    /// The key of `$GLOBALS` the operations change.
    fn root(self) -> Option<&'static str> {
        match self {
            Kind::TcaOverrides => Some("TCA"),
            Kind::SiteOverrides => Some("SiteConfiguration"),
            Kind::Localconf => Some("TYPO3_CONF_VARS"),
            Kind::Data | Kind::Settings | Kind::Policies | Kind::Table => None,
        }
    }

    /// The reference for a key of `$GLOBALS`.
    fn reference(self, global: &Key) -> Option<&'static str> {
        let global = global.as_str()?;
        match self {
            Kind::Data | Kind::Settings | Kind::Policies => None,
            _ if global == "TYPO3_CONF_VARS" => Some("conf"),
            _ if Some(global) == self.root() => Some("tca"),
            _ => None,
        }
    }

    fn is_table_or_operations(self) -> bool {
        !matches!(self, Kind::Data | Kind::Settings | Kind::Policies)
    }
}

/// A part of a file that has no counterpart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unfinished {
    pub line: usize,
    pub reason: String,
    /// The part of the code it is about, empty for all of it. It may have secrets.
    pub quote: String,
    /// The PHP code, which may have secrets.
    pub source: String,
}

impl Unfinished {
    /// The reason with the code it is about.
    pub fn message(&self) -> String {
        match self.quote.as_str() {
            "" => self.reason.clone(),
            quote => format!("{}: {quote}", self.reason),
        }
    }
}

/// The content of a YAML file.
#[derive(Debug, Clone, PartialEq)]
pub struct Translation {
    pub value: Value,
    /// The data a file returns without the statements that are not understood, with marks for other
    /// parts.
    pub partial: Option<Value>,
    /// The line of each operation in the list.
    pub lines: Vec<usize>,
    pub unfinished: Vec<Unfinished>,
}

const UTILITY: &str = "TYPO3\\CMS\\Core\\Utility\\GeneralUtility";
const VERSIONS: &str = "TYPO3\\CMS\\Core\\Utility\\VersionNumberUtility";
const SELECT_ITEM: &str = "TYPO3\\CMS\\Core\\Schema\\Struct\\SelectItem";
const EXTENSION_CONFIGURATION: &str = "TYPO3\\CMS\\Core\\Configuration\\ExtensionConfiguration";
const VERSION: &str = "TYPO3\\CMS\\Core\\Information\\Typo3Version";
const PACKAGES: &str = "TYPO3\\CMS\\Core\\Package\\PackageManager";
const CONTEXT: &str = "TYPO3\\CMS\\Core\\Core\\ApplicationContext";
/// The classes with methods whose result is known.
const OBJECTS: [&str; 4] = [EXTENSION_CONFIGURATION, VERSION, PACKAGES, CONTEXT];

/// The constants of `LogLevel`, whose values are these names in lower case.
const LOG_LEVELS: [&str; 8] = [
    "EMERGENCY",
    "ALERT",
    "CRITICAL",
    "ERROR",
    "WARNING",
    "NOTICE",
    "INFO",
    "DEBUG",
];

/// How many bytes a file may calculate altogether.
const EFFORT: usize = 256 * 1024 * 1024;
const DEPTH: usize = 100;

const START: Span = Span {
    start: 0,
    end: 0,
    line: 1,
};

/// The value of a file that returns data, or the first thing that is not understood.
pub fn read(bytes: &[u8], kind: Kind) -> Result<Value> {
    let source = super::source(bytes)?;
    let classes = Classes::default();
    let mut translator = Translator::new(kind, source, &classes);
    translator.is_strict = true;
    let value = translator.data_file(&parse(source)?)?;
    Ok(to_yaml(&value))
}

/// The value or the list of operations of a file, as it is written to YAML.
pub fn translate(bytes: &[u8], kind: Kind, classes: &Classes) -> Translation {
    let parsed = super::source(bytes).and_then(|source| Ok((source, parse(source)?)));
    let (source, statements) = match parsed {
        Ok(parsed) => parsed,
        Err(error) => {
            let unfinished = vec![Unfinished {
                line: error.line,
                reason: error.reason,
                quote: String::new(),
                source: String::new(),
            }];
            let entry = unfinished_value(&unfinished[0]);
            let value = match kind.has_operations() {
                true => Array::list([mapping([("$unfinished", entry)])]).into(),
                false => unfinished_data(&unfinished),
            };
            return Translation {
                value,
                partial: None,
                lines: vec![unfinished[0].line],
                unfinished,
            };
        }
    };
    let mut translator = Translator::new(kind, source, classes);
    let mut lines = Vec::new();
    let value = if kind.has_operations() {
        let mut operations = Vec::new();
        for (index, statement) in statements.iter().enumerate() {
            let rest = &statements[index + 1..];
            let is_last = translator.ends_body(statement, rest, &mut operations);
            if !is_last {
                translator.statement_or_mark(statement, &mut operations);
            }
            lines.resize(operations.len(), statement.span.line);
            if is_last {
                break;
            }
        }
        Array::list(operations).into()
    } else {
        translator.data_file(&statements).unwrap_or_else(|error| {
            if translator.unfinished.is_empty() {
                translator.unfinished(error.span, error);
            }
            unfinished_data(&translator.unfinished)
        })
    };
    Translation {
        value: to_yaml(&value),
        partial: translator.partial.as_ref().map(to_yaml),
        lines,
        unfinished: translator.unfinished,
    }
}

/// Whether an operation has marks at most inside of columns, where the rest is good without them.
fn has_parts_only_in_columns(operation: &Value) -> bool {
    fn is_marked(value: &Value) -> bool {
        match value {
            Value::Array(array) | Value::Object(array) => {
                array.contains_key("$unfinished") || array.values().any(is_marked)
            }
            _ => false,
        }
    }
    if !is_marked(operation) || operation.get("addTCAcolumns").is_some() {
        return true;
    }
    if part(operation, "yaml").is_some_and(|mark| mark.get("$unfinished").is_some()) {
        return true;
    }
    if let Some(Value::Array(nested)) = operation.get("operations") {
        let otherwise = operation.get("else").and_then(Value::as_array);
        let otherwise = otherwise.into_iter().flat_map(Array::values);
        return nested
            .values()
            .chain(otherwise)
            .all(has_parts_only_in_columns);
    }
    ["set", "merge"].iter().any(|name| {
        let path = operation.get(*name).and_then(|set| set.get("path"));
        let path = path.and_then(Value::as_array);
        path.is_some_and(|path| path.values().nth(1).and_then(Value::as_str) == Some("columns"))
    })
}

/// The value of a constant expression, such as an argument of an attribute.
pub fn constant_expression(expression: &Expression, classes: &Classes) -> Result<Value> {
    let mut translator = Translator::new(Kind::Data, "", classes);
    translator.is_strict = true;
    let value = translator.value(expression)?;
    Ok(to_yaml(&value))
}

fn unfinished_value(entry: &Unfinished) -> Value {
    mapping([
        ("line", Value::Int(entry.line as i64)),
        ("reason", entry.message().into()),
        ("source", entry.source.as_str().into()),
    ])
}

fn unfinished_data(entries: &[Unfinished]) -> Value {
    let entries = Array::list(entries.iter().map(unfinished_value));
    mapping([("$unfinished", entries.into())])
}

#[derive(Clone)]
enum Variable {
    Value(Rc<Value>),
    Closure(Rc<Closure>),
    /// An object of one of `OBJECTS`
    Object(&'static str),
}

/// Local variables, with the number of writes when they were set.
type Variables = HashMap<String, (Variable, usize)>;

fn is_same(a: &Variables, b: &Variables, name: &str) -> bool {
    match (a.get(name), b.get(name)) {
        (Some((Variable::Value(a), _)), Some((Variable::Value(b), _))) => {
            Rc::ptr_eq(a, b) || is_identical(a, b)
        }
        (Some((Variable::Closure(a), _)), Some((Variable::Closure(b), _))) => Rc::ptr_eq(a, b),
        (Some((Variable::Object(a), _)), Some((Variable::Object(b), _))) => a == b,
        (None, None) => true,
        _ => false,
    }
}

struct Translator<'a> {
    kind: Kind,
    source: &'a str,
    classes: &'a Classes,
    /// Whether the first thing that is not understood ends all
    is_strict: bool,
    /// Whether parts of an array may be marked although the file has operations
    takes_parts: bool,
    /// What `self` is
    class: Option<String>,
    unfinished: Vec<Unfinished>,
    partial: Option<Value>,
    /// The last value of variables a statement may have changed that is not understood
    forgotten: Variables,
    variables: Variables,
    /// All variables of the file with their places, when they were needed
    names: Option<Vec<(usize, String)>>,
    /// What the operations so far changed: a path, or `None` for anything
    writes: Vec<Option<Vec<Key>>>,
    effort: usize,
    /// How many constants refer to each other
    depth: usize,
}

impl<'a> Translator<'a> {
    fn new(kind: Kind, source: &'a str, classes: &'a Classes) -> Self {
        Self {
            kind,
            source,
            classes,
            is_strict: false,
            takes_parts: false,
            class: None,
            unfinished: Vec::new(),
            partial: None,
            forgotten: Variables::new(),
            variables: Variables::new(),
            names: None,
            writes: Vec::new(),
            effort: 0,
            depth: 0,
        }
    }

    fn data_file(&mut self, statements: &[Statement]) -> Result<Value> {
        for statement in statements {
            if let StatementKind::Return(Some(expression)) = &statement.kind {
                let is_known = self.unfinished.is_empty();
                if !is_known {
                    for (name, variable) in std::mem::take(&mut self.forgotten) {
                        self.variables.entry(name).or_insert(variable);
                    }
                }
                let value = self.part(expression, |t| t.value(expression))?;
                if is_known && self.kind == Kind::Policies {
                    return policy::policies(expression, value);
                }
                // Without the statements before, the value may be wrong
                return match is_known {
                    true => Ok(value),
                    false => {
                        // Policies are translated as a whole or not
                        if self.kind != Kind::Policies {
                            self.partial = Some(value);
                        }
                        unsupported(expression, "the statements before are not understood")
                    }
                };
            }
            let operations = match self.is_strict {
                true => self.statement(statement)?,
                false => self.statements(std::slice::from_ref(statement), false),
            };
            if !operations.is_empty() && self.unfinished.is_empty() {
                let reason = "a file that returns data cannot have operations";
                return Err(Unsupported::new(statement.span, reason));
            }
        }
        Err(Unsupported::new(START, "the file returns nothing"))
    }

    // Reporting

    fn unfinished(&mut self, span: Span, error: Unsupported) -> Value {
        let source_of = |span: Span| self.source.get(span.start..span.end).unwrap_or_default();
        let mut quote = error.quote;
        if error.span != span {
            let part = source_of(error.span).lines().next().unwrap_or_default();
            quote = part.trim().to_string();
        }
        let entry = Unfinished {
            line: span.line,
            reason: error.reason,
            quote,
            source: source_of(span).to_string(),
        };
        let mark = unfinished_value(&entry);
        self.unfinished.push(entry);
        dynamic(mapping([("$unfinished", mark)]), None)
    }

    /// The result, or a marker when a part has no counterpart.
    fn part(
        &mut self,
        expression: &Expression,
        translate: impl FnOnce(&mut Self) -> Result<Value>,
    ) -> Result<Value> {
        let before = self.unfinished.len();
        match translate(self) {
            Err(error) if !self.is_strict && self.kind != Kind::Policies => {
                // Marks inside of what is not understood are not in the result
                self.unfinished.truncate(before);
                let is_array = matches!(expression.kind, Node::Array(_));
                let span = if is_array {
                    error.span
                } else {
                    expression.span
                };
                Ok(self.unfinished(span, error))
            }
            result => result,
        }
    }

    /// Refuses files that calculate very much.
    fn spend(&mut self, effort: usize, span: Span) -> Result<()> {
        self.effort = self.effort.saturating_add(effort);
        if self.effort > EFFORT {
            return Err(Unsupported::new(span, "the file calculates too much"));
        }
        Ok(())
    }

    /// Counts the values and bytes of a value, and checks its depth.
    fn measure(&mut self, value: &Value, depth: usize, span: Span) -> Result<()> {
        if depth > DEPTH {
            return Err(Unsupported::new(span, "nested too deeply"));
        }
        match value {
            // About the bytes in memory
            Value::String(text) => self.spend(32 + text.len(), span),
            Value::Array(array) | Value::Object(array) => {
                self.spend(256, span)?;
                let mut values = array.values();
                values.try_for_each(|value| self.measure(value, depth + 1, span))
            }
            _ => self.spend(32, span),
        }
    }

    // Statements

    /// The operations. `is_body` is for the statements of a file or function, where a return ends
    /// all.
    fn statements(&mut self, statements: &[Statement], is_body: bool) -> Vec<Value> {
        let mut operations = Vec::new();
        for (index, statement) in statements.iter().enumerate() {
            if is_body && self.ends_body(statement, &statements[index + 1..], &mut operations) {
                break;
            }
            self.statement_or_mark(statement, &mut operations);
        }
        operations
    }

    /// Whether a statement ends a file or function. The operations of the rest are added then.
    fn ends_body(
        &mut self,
        statement: &Statement,
        rest: &[Statement],
        operations: &mut Vec<Value>,
    ) -> bool {
        if is_return_without_effect(statement) {
            return true;
        }
        let Some(condition) = early_return(statement) else {
            return false;
        };
        match self.condition(condition).map(Condition::negate) {
            Err(error) => {
                operations.push(self.unfinished(statement.span, error));
                operations.extend(self.statements(rest, true));
            }
            Ok(Condition::Known(false)) => {}
            Ok(condition) => {
                let rest = self.statements(rest, true);
                operations.extend(conditional(condition, rest, Vec::new()));
            }
        }
        true
    }

    /// Adds the operations of a statement, or a marker when it has no counterpart.
    fn statement_or_mark(&mut self, statement: &Statement, operations: &mut Vec<Value>) {
        let variables = self.variables.clone();
        let (writes, unfinished) = (self.writes.len(), self.unfinished.len());
        let mut result = self.statement(statement);
        if result.is_err() && self.kind == Kind::TcaOverrides && !self.takes_parts {
            // A column can do without a part, and the others without the column
            self.variables = variables.clone();
            self.writes.truncate(writes);
            self.unfinished.truncate(unfinished);
            self.takes_parts = true;
            let parts = self.statement(statement);
            self.takes_parts = false;
            if let Ok(operations) = parts
                && operations.iter().all(has_parts_only_in_columns)
            {
                result = Ok(operations);
            }
        }
        match result {
            Ok(new) => operations.extend(new),
            Err(error) => {
                self.variables = variables;
                self.writes.truncate(writes);
                self.unfinished.truncate(unfinished);
                // It may have changed any variable it names
                let names = self
                    .names
                    .get_or_insert_with(|| self::variables(self.source));
                let first = names.partition_point(|(place, _)| *place < statement.span.start);
                let named = names[first..].iter();
                for (_, name) in named.take_while(|(place, _)| *place < statement.span.end) {
                    if let Some(variable) = self.variables.remove(name) {
                        self.forgotten.insert(name.clone(), variable);
                    }
                }
                self.writes.push(None);
                operations.push(self.unfinished(statement.span, error));
            }
        }
    }

    fn statement(&mut self, statement: &Statement) -> Result<Vec<Value>> {
        self.spend(1 + self.variables.len(), statement.span)?;
        match &statement.kind {
            StatementKind::Expression(expression) => self.expression(expression),
            StatementKind::If {
                condition,
                then,
                otherwise,
            } => self.if_statement(condition, then, otherwise),
            StatementKind::Foreach {
                values,
                variables,
                body,
            } => self.foreach(statement.span, values, variables.as_ref(), body),
            StatementKind::Unset(variables) => self.unset(variables),
            _ => {
                let reason = "no counterpart for this kind of statement";
                Err(Unsupported::new(statement.span, reason))
            }
        }
    }

    fn expression(&mut self, expression: &Expression) -> Result<Vec<Value>> {
        match &expression.kind {
            // defined('TYPO3') or die();
            Node::Binary("or" | "||", left, right) => {
                if right.kind == Node::Exit && self.condition(left)? == Condition::Known(true) {
                    return Ok(Vec::new());
                }
                unsupported(expression, "no counterpart for this condition")
            }
            Node::Call(callee, arguments) => self.call_closure(expression, callee, arguments),
            Node::StaticCall(class, name, arguments)
                if is_class(class, MANAGEMENT) && name == "addPiFlexFormValue" =>
            {
                self.add_flex_form(expression, arguments)
            }
            Node::StaticCall(..) => Ok(vec![self.method(expression)?.0]),
            Node::Assign(target, value) => self.assign(expression, target, value),
            Node::AssignOperator(operator @ ("." | "??"), target, value) => {
                self.assign_operator(expression, operator, target, value)
            }
            _ => unsupported(expression, "no counterpart for this expression"),
        }
    }

    fn assign_operator(
        &mut self,
        expression: &Expression,
        operator: &str,
        target: &Expression,
        value: &Expression,
    ) -> Result<Vec<Value>> {
        let Some(path) = self.target(target)? else {
            let (".", Node::Variable(name)) = (operator, &target.kind) else {
                return unsupported(expression, "no counterpart for this expression");
            };
            let mut text = self.text(target)?;
            text.push_str(&self.text(value)?);
            self.set_variable(name, text.into(), expression.span)?;
            return Ok(Vec::new());
        };
        if operator == "." {
            let value = match self.value(value)? {
                value if value.is_scalar() => value.to_php_string().into(),
                value => value,
            };
            return Ok(vec![self.operation("concat", path, value)]);
        }
        let Some(reference) = self.reference(target)? else {
            return unsupported(target, "this global is not known in this file");
        };
        let is_missing = Condition::Yaml(mapping([("isset", reference)])).negate();
        let value = self.value(value)?;
        let set = self.operation("set", path, value);
        Ok(conditional(is_missing, vec![set], Vec::new()))
    }

    fn assign(
        &mut self,
        assign: &Expression,
        target: &Expression,
        value: &Expression,
    ) -> Result<Vec<Value>> {
        if let Node::Variable(name) = &target.kind {
            if name == "GLOBALS" {
                return unsupported(target, "no counterpart for a change of this value");
            }
            if let Node::Closure(closure) = &value.kind {
                let closure = Variable::Closure(closure.clone());
                let entry = (closure, self.writes.len());
                self.variables.insert(name.clone(), entry);
                return Ok(Vec::new());
            }
            if let Some(object) = self.object(value)? {
                let entry = (Variable::Object(object), self.writes.len());
                self.variables.insert(name.clone(), entry);
                return Ok(Vec::new());
            }
            let mut operations = Vec::new();
            let value = match &value.kind {
                Node::StaticCall(class, method, _)
                    if is_class(class, EXTBASE) && method == "registerPlugin" =>
                {
                    let (operation, signature) = self.method(value)?;
                    operations.push(operation);
                    signature
                }
                _ => self.value(value)?,
            };
            self.set_variable(name, value, assign.span)?;
            return Ok(operations);
        }
        let (is_append, list) = match &target.kind {
            Node::Index(list, None) => (true, list.as_ref()),
            _ => (false, target),
        };
        let Some(path) = self.target(list)? else {
            return self.assign_element(target, value);
        };
        if is_append {
            let value = self.value(value)?;
            return Ok(vec![self.operation("append", path, value)]);
        }
        if let Node::Call(callee, arguments) = &value.kind
            && is_function(callee, "array_replace_recursive")
            && let [first, others @ ..] = arguments.as_slice()
            && !others.is_empty()
            && self.path_below(&first.value, "GLOBALS")? == self.path_below(target, "GLOBALS")?
        {
            let mut operations = Vec::new();
            for argument in others {
                if argument.is_spread || argument.name.is_some() {
                    return unsupported(value, "no counterpart for these arguments");
                }
                let value = Value::Array(self.array(&argument.value)?);
                operations.push(self.operation("merge", path.clone(), value));
            }
            return Ok(operations);
        }
        if path.is_empty() {
            return unsupported(assign, "the whole configuration cannot be replaced");
        }
        let value = self.value(value)?;
        Ok(vec![self.operation("set", path, value)])
    }

    /// `$variable['a']['b'] = …` and `$variable['a'][] = …` on data.
    fn assign_element(&mut self, target: &Expression, value: &Expression) -> Result<Vec<Value>> {
        let mut keys = Vec::new();
        let mut variable = target;
        while let Node::Index(array, key) = &variable.kind {
            keys.push(key.as_deref().map(|key| self.key(key)).transpose()?);
            variable = array;
        }
        keys.reverse();
        let name = match &variable.kind {
            Node::Variable(name) if !keys.is_empty() => name,
            _ => return unsupported(target, "no counterpart for a change of this value"),
        };
        let mut array = match self.variables.contains_key(name) {
            true => self.value(variable)?,
            false => Array::new().into(),
        };
        let new = self.value(value)?;
        let mut element = &mut array;
        for key in keys {
            if element.is_null() {
                *element = Array::new().into();
            }
            let Value::Array(array) = element else {
                let reason = "a value that is only known later cannot be changed";
                return unsupported(target, reason);
            };
            let key = match key {
                Some(key) => key,
                None => {
                    array.push(Value::Null);
                    array.keys().next_back().cloned().expect("just added")
                }
            };
            if !array.contains_key(key.clone()) {
                array.insert(key.clone(), Value::Null);
            }
            element = array.get_mut(key).expect("just added");
        }
        *element = new;
        self.set_variable(name, array, target.span)?;
        Ok(Vec::new())
    }

    fn set_variable(&mut self, name: &str, value: Value, span: Span) -> Result<()> {
        self.measure(&value, 0, span)?;
        let entry = (Variable::Value(Rc::new(value)), self.writes.len());
        self.variables.insert(name.to_string(), entry);
        Ok(())
    }

    fn if_statement(
        &mut self,
        condition: &Expression,
        then: &[Statement],
        otherwise: &[Statement],
    ) -> Result<Vec<Value>> {
        let empty = match &condition.kind {
            Node::Empty(variable) => Some(variable),
            _ => None,
        };
        let condition = self.condition(condition)?;
        if let Condition::Known(result) = condition {
            return Ok(self.statements(if result { then } else { otherwise }, false));
        }
        let before = self.variables.clone();
        let operations = self.statements(then, false);
        let after = std::mem::replace(&mut self.variables, before.clone());
        let other = self.statements(otherwise, false);
        let after_other = std::mem::replace(&mut self.variables, before.clone());
        // Variables with another value depend on the condition now
        self.variables.retain(|name, _| {
            is_same(&before, &after, name) && is_same(&before, &after_other, name)
        });
        // if (empty($path)) { $path = …; }
        if let Some(variable) = empty
            && otherwise.is_empty()
            && let [operation] = operations.as_slice()
            && let Some(set) = single(operation, "set")
        {
            let path = self.target(variable)?.map(path_value);
            if set.get("path") == path.as_ref() {
                return Ok(vec![mapping([("setIfEmpty", set.clone())])]);
            }
        }
        Ok(conditional(condition, operations, other))
    }

    fn foreach(
        &mut self,
        span: Span,
        values: &Expression,
        variables: Option<&(Option<String>, String)>,
        body: &[Statement],
    ) -> Result<Vec<Value>> {
        let Value::Array(array) = self.value(values)? else {
            return unsupported(values, "the values of the loop are only known later");
        };
        let Some((key_variable, value_variable)) = variables else {
            return Err(Unsupported::new(
                span,
                "no counterpart for this kind of loop",
            ));
        };
        let mut operations = Vec::new();
        for (key, value) in array {
            self.set_variable(value_variable, value, span)?;
            if let Some(variable) = key_variable {
                self.set_variable(variable, key_value(key), span)?;
            }
            let count = self.unfinished.len();
            operations.extend(self.statements(body, false));
            if let Some(first) = self.unfinished.get(count) {
                return Err(Unsupported {
                    quote: first.quote.clone(),
                    ..Unsupported::new(span, first.reason.clone())
                });
            }
        }
        Ok(operations)
    }

    fn unset(&mut self, variables: &[Expression]) -> Result<Vec<Value>> {
        let mut operations = Vec::new();
        for variable in variables {
            if let Node::Variable(name) = &variable.kind {
                self.variables.remove(name);
                continue;
            }
            let path = self.target(variable)?.filter(|path| !path.is_empty());
            let Some(path) = path else {
                return unsupported(variable, "no counterpart for the removal of this value");
            };
            self.writes.push(Some(path.clone()));
            operations.push(mapping([("unset", mapping([("path", path_value(path))]))]));
        }
        Ok(operations)
    }

    /// `call_user_func(function () {…})`, `(function () {…})()` and `$function()`.
    fn call_closure(
        &mut self,
        call: &Expression,
        callee: &Callee,
        mut arguments: &[Argument],
    ) -> Result<Vec<Value>> {
        let mut function = match callee {
            Callee::Expression(expression) => Some(expression),
            Callee::Name(_) => None,
        };
        if is_function(callee, "call_user_func")
            && let [first, others @ ..] = arguments
        {
            function = Some(&first.value);
            arguments = others;
        }
        let closure = match function.map(|function| &function.kind) {
            Some(Node::Closure(closure)) => Some(closure.clone()),
            Some(Node::Variable(name)) => match self.variables.get(name) {
                Some((Variable::Closure(closure), _)) => Some(closure.clone()),
                _ => None,
            },
            _ => None,
        };
        let Some(closure) = closure.filter(|closure| !closure.returns_reference) else {
            return unsupported(call, "no counterpart for a call of this function");
        };
        let mut inner = Vec::new();
        for (name, is_reference) in &closure.uses {
            if *is_reference {
                return unsupported(call, "no counterpart for a variable by reference");
            }
            inner.push((name, self.variable(name, call.span)?));
        }
        for (index, parameter) in closure.parameters.iter().enumerate() {
            let argument = arguments.get(index);
            if parameter.is_reference
                || parameter.is_variadic
                || argument.is_some_and(|argument| argument.is_spread || argument.name.is_some())
            {
                return unsupported(call, "no counterpart for these arguments");
            }
            let argument = argument.map(|argument| &argument.value);
            let Some(argument) = argument.or(parameter.default.as_ref()) else {
                return unsupported(call, "an argument is missing");
            };
            inner.push((&parameter.name, self.value(argument)?));
        }
        // After an error the variables are restored
        let outer = std::mem::take(&mut self.variables);
        for (name, value) in inner {
            self.set_variable(name, value, call.span)?;
        }
        let operations = self.statements(&closure.body, true);
        self.variables = outer;
        Ok(operations)
    }

    /// The operation of a method and what it returns.
    fn method(&mut self, call: &Expression) -> Result<(Value, Value)> {
        let (class, name, given) = match &call.kind {
            Node::StaticCall(class, name, given) => (class.as_ref(), name, given),
            _ => return unsupported(call, "no operation for this method"),
        };
        let method = match class {
            Class::Name(class) => find_method(class, name),
            Class::Expression(_) => None,
        };
        let Some((root, parameters)) = method else {
            return unsupported(call, "no operation for this method");
        };
        if Some(root) != self.kind.root() {
            return unsupported(call, "this method has no effect in this file");
        }
        let mut arguments = Array::new();
        for (index, argument) in given.iter().enumerate() {
            if argument.is_spread {
                return unsupported(call, "no counterpart for these arguments");
            }
            let parameter = match &argument.name {
                None => parameters.get(index),
                Some(name) => parameters.iter().find(|parameter| parameter.0 == name),
            };
            let Some((name, types, default)) = parameter else {
                return unsupported(call, "the method has no such parameter");
            };
            let value = self.value(&argument.value)?;
            let kind = match &value {
                Value::Null => "null",
                Value::Bool(_) => "bool",
                Value::Int(_) => "int",
                Value::Float(_) => "float",
                Value::String(_) => "string",
                Value::Array(_) => "array",
                Value::Object(_) => "enum",
            };
            if part(&value, "yaml").is_none() && !types.split('|').any(|name| name == kind) {
                let reason = format!("the argument {name} is of type {kind}");
                return unsupported(&argument.value, reason);
            }
            if !default.is_some_and(|default| default.is(&value)) {
                arguments.insert(*name, value);
            }
        }
        let missing = parameters
            .iter()
            .find(|(name, _, default)| default.is_none() && !arguments.contains_key(*name));
        if let Some((name, ..)) = missing {
            return unsupported(call, format!("the argument {name} is missing"));
        }
        let mut result = Value::Null;
        if name == "registerPlugin" {
            let text = |name: &str| arguments.get(name).and_then(Value::as_str);
            let (Some(extension), Some(plugin)) = (text("extensionName"), text("pluginName"))
            else {
                return unsupported(call, "the name of the plugin is only known later");
            };
            let extension = extension.replace(['_', ' '], "").to_ascii_lowercase();
            result = format!("{extension}_{}", plugin.to_ascii_lowercase()).into();
        }
        self.writes.push(None);
        Ok((mapping([(name, arguments.into())]), result))
    }

    /// `addPiFlexFormValue()`, whose first parameter has no effect any more.
    fn add_flex_form(&mut self, call: &Expression, arguments: &[Argument]) -> Result<Vec<Value>> {
        if self.kind.root() != Some("TCA") {
            return unsupported(call, "this method has no effect in this file");
        }
        if arguments
            .iter()
            .any(|argument| argument.is_spread || argument.name.is_some())
        {
            return unsupported(call, "no counterpart for these arguments");
        }
        let mut texts = Vec::new();
        for argument in arguments {
            texts.push(self.data(&argument.value)?);
        }
        let (structure, element) = match texts.as_slice() {
            [Value::String(_), Value::String(_)] => return Ok(Vec::new()),
            [
                Value::String(_),
                Value::String(structure),
                Value::String(element),
            ] => (structure, element),
            _ => return unsupported(call, "no counterpart for these arguments"),
        };
        if structure.is_empty() || element.is_empty() {
            return Ok(Vec::new());
        }
        let path = [
            "tt_content",
            "types",
            element,
            "columnsOverrides",
            "pi_flexform",
            "config",
            "ds",
        ];
        let path = path.into_iter().map(Key::from).collect();
        Ok(vec![self.operation("set", path, structure.as_str().into())])
    }

    fn operation(&mut self, name: &str, path: Vec<Key>, value: Value) -> Value {
        self.writes.push(Some(path.clone()));
        let argument = mapping([("path", path_value(path)), ("value", value)]);
        mapping([(name, argument)])
    }
}

/// Conditions
impl Translator<'_> {
    fn condition(&mut self, expression: &Expression) -> Result<Condition> {
        match &expression.kind {
            Node::Unary("!", operand) => Ok(self.condition(operand)?.negate()),
            Node::Cast(kind, operand) if matches!(kind.as_str(), "bool" | "boolean") => {
                self.condition(operand)
            }
            Node::Binary("&&" | "and", left, right) => self.combine("all", left, right),
            Node::Binary("||" | "or", left, right) => self.combine("any", left, right),
            Node::Isset(variables) => {
                let mut conditions = Vec::new();
                for variable in variables {
                    let Some(reference) = self.reference(variable)? else {
                        return unsupported(variable, "no counterpart for this check");
                    };
                    conditions.push(mapping([("isset", reference)]));
                }
                Ok(Condition::Yaml(match conditions.len() {
                    1 => conditions.remove(0),
                    _ => mapping([("all", Array::list(conditions).into())]),
                }))
            }
            Node::Empty(variable) => match self.reference(variable)? {
                Some(reference) => Ok(Condition::Yaml(mapping([("enabled", reference)])).negate()),
                None => Ok(self.condition(variable)?.negate()),
            },
            Node::Call(callee, arguments) if is_function(callee, "defined") => {
                let name = only_argument(expression, arguments)?;
                match self.data(name)?.as_str() {
                    Some("TYPO3") => Ok(Condition::Known(true)),
                    _ => unsupported(expression, "the constant is only known in PHP"),
                }
            }
            // Whether a class of another version of TYPO3 is there
            Node::Call(callee, arguments)
                if is_function(callee, "class_exists") || is_function(callee, "enum_exists") =>
            {
                let name = self.data(only_argument(expression, arguments)?)?;
                match name.as_str().and_then(|name| self.classes.find(name)) {
                    Some(_) => Ok(Condition::Known(true)),
                    None => unsupported(expression, "the class is only known in PHP"),
                }
            }
            Node::Call(callee, arguments) if is_function(callee, "is_array") => {
                let mut argument = only_argument(expression, arguments)?;
                if let Node::Binary("??", left, right) = &argument.kind
                    && !matches!(self.data(right)?, Value::Array(_))
                {
                    argument = left;
                }
                Ok(match self.reference(argument)? {
                    Some(reference) => Condition::Yaml(mapping([("isArray", reference)])),
                    None => Condition::Known(matches!(self.data(argument)?, Value::Array(_))),
                })
            }
            Node::StaticCall(class, name, arguments)
                if is_class(class, MANAGEMENT) && name == "isLoaded" =>
            {
                match self.data(only_argument(expression, arguments)?)? {
                    key @ Value::String(_) => Ok(Condition::Yaml(mapping([("extension", key)]))),
                    _ => unsupported(expression, "no counterpart for this check"),
                }
            }
            Node::MethodCall(object, name, arguments)
                if name == "isPackageActive" && self.object(object)? == Some(PACKAGES) =>
            {
                match self.data(only_argument(expression, arguments)?)? {
                    // Not the name of Composer, which the configuration does not know
                    Value::String(key) if !key.contains('/') => {
                        Ok(Condition::Yaml(mapping([("extension", key.into())])))
                    }
                    _ => unsupported(expression, "no counterpart for this check"),
                }
            }
            Node::MethodCall(object, name, _) if self.object(object)? == Some(CONTEXT) => {
                let context = match name.as_str() {
                    "isDevelopment" => "Development",
                    "isProduction" => "Production",
                    "isTesting" => "Testing",
                    _ => {
                        let reason = "no counterpart for this check of the context";
                        return unsupported(expression, reason);
                    }
                };
                Ok(Condition::Yaml(mapping([("context", context.into())])))
            }
            _ => {
                let value = self.value(expression)?;
                let Some(yaml) = part(&value, "yaml") else {
                    return Ok(Condition::Known(value.truthy()));
                };
                if let Some(condition) = part(&value, "condition") {
                    return Ok(Condition::Yaml(condition.clone()));
                }
                let Some(Value::Array(reference)) = yaml.get("$get") else {
                    return unsupported(expression, "no counterpart for this condition");
                };
                let mut reference = reference.clone();
                let default = reference.remove("default");
                if default.is_some_and(|default| default.truthy()) {
                    let reason = "no counterpart for a default value that is true";
                    return unsupported(expression, reason);
                }
                Ok(Condition::Yaml(mapping([("enabled", reference.into())])))
            }
        }
    }

    fn combine(&mut self, name: &str, left: &Expression, right: &Expression) -> Result<Condition> {
        // The result that decides alone: false for "all", true for "any"
        let decisive = Condition::Known(name == "any");
        let left = self.condition(left)?;
        if left == decisive {
            return Ok(decisive);
        }
        Ok(match (left, self.condition(right)?) {
            (_, right) if right == decisive => decisive,
            (Condition::Known(_), right) => right,
            (left, Condition::Known(_)) => left,
            (Condition::Yaml(left), Condition::Yaml(right)) => {
                let mut conditions = Vec::new();
                for condition in [left, right] {
                    match single(&condition, name).and_then(Value::as_array) {
                        Some(parts) => conditions.extend(parts.values().cloned()),
                        None => conditions.push(condition),
                    }
                }
                Condition::Yaml(mapping([(name, Array::list(conditions).into())]))
            }
        })
    }
}

/// Values
impl Translator<'_> {
    /// Data, possibly with parts that are only known later.
    fn value(&mut self, expression: &Expression) -> Result<Value> {
        self.spend(1, expression.span)?;
        match &expression.kind {
            Node::Int(number) => Ok(Value::Int(*number)),
            Node::Float(number) => Ok(Value::Float(*number)),
            Node::String(text) => {
                self.spend(text.len(), expression.span)?;
                Ok(text.as_str().into())
            }
            Node::Template(parts) => {
                let mut text = String::new();
                for part in parts {
                    match part {
                        Part::Text(part) => text.push_str(part),
                        Part::Code(expression) => text.push_str(&self.text(expression)?),
                    }
                }
                self.spend(text.len(), expression.span)?;
                Ok(text.into())
            }
            Node::Array(items) => self.array_literal(expression, items),
            Node::Variable(name) => self.variable(name, expression.span),
            Node::Constant(name) => match constant(name) {
                Some(value) => Ok(value),
                None => unsupported(expression, "the constant is only known in PHP"),
            },
            Node::ClassConstant(class, name) => self.class_constant(expression, class, name),
            Node::Property(object, name) => {
                let case = self.value(object)?;
                match part(&case, name).filter(|_| ["name", "value"].contains(&name.as_str())) {
                    Some(part) => Ok(part.clone()),
                    None => unsupported(expression, "the value is only known in PHP"),
                }
            }
            Node::Index(array, key) => self.element(expression, array, key.as_deref()),
            Node::Binary("??", left, right) => {
                let Some(Value::Array(mut reference)) = self.reference(left)? else {
                    return unsupported(expression, "no counterpart for a default of this value");
                };
                reference.insert("default", self.value(right)?);
                Ok(get(reference.into()))
            }
            Node::Binary("&&" | "||" | "and" | "or", ..)
            | Node::Unary("!", _)
            | Node::Isset(_)
            | Node::Empty(_) => self.truth(expression),
            Node::StaticCall(class, name, _)
                if is_class(class, MANAGEMENT) && name == "isLoaded" =>
            {
                self.truth(expression)
            }
            Node::Binary(operator, left, right) => {
                self.calculate(expression, operator, left, right)
            }
            Node::StaticCall(class, name, arguments)
                if is_class(class, UTILITY) && name != "makeInstance" =>
            {
                let mut values = Vec::new();
                for argument in arguments {
                    if argument.is_spread || argument.name.is_some() {
                        return unsupported(expression, "no counterpart for these arguments");
                    }
                    values.push(self.data(&argument.value)?);
                }
                match function::utility(name, &values) {
                    Some(value) => {
                        self.measure(&value, 0, expression.span)?;
                        Ok(value)
                    }
                    None => unsupported(expression, "the value is only known in PHP"),
                }
            }
            Node::StaticCall(class, name, arguments) if is_class(class, VERSIONS) => {
                let result = match (name.as_str(), arguments.as_slice()) {
                    ("getCurrentTypo3Version" | "getNumericTypo3Version", []) => {
                        Some(TYPO3_VERSION.into())
                    }
                    ("convertVersionNumberToInteger", [version]) => {
                        let version = self.data(&version.value)?;
                        version.as_str().and_then(function::version_number)
                    }
                    _ => None,
                };
                match result {
                    Some(value) => Ok(value),
                    None => unsupported(expression, "the value is only known in PHP"),
                }
            }
            Node::Unary(operator, operand) => {
                let result = match (*operator, self.data(operand)?) {
                    ("-", Value::Int(number)) => number.checked_neg().map(Value::Int),
                    ("-", Value::Float(number)) => Some(Value::Float(-number)),
                    ("+", number @ (Value::Int(_) | Value::Float(_))) => Some(number),
                    ("~", Value::Int(number)) => Some(Value::Int(!number)),
                    _ => None,
                };
                calculated(expression, result)
            }
            Node::Ternary(condition, then, otherwise) => {
                self.ternary(expression, condition, then.as_deref(), otherwise)
            }
            Node::Cast(kind, operand) => {
                let result = match (kind.as_str(), self.data(operand)?) {
                    ("array", value @ Value::Array(_)) => Some(value),
                    ("array", Value::Null) => Some(Array::new().into()),
                    (_, Value::Array(_) | Value::Object(_)) => None,
                    ("array", value) => Some(Array::list([value]).into()),
                    ("bool" | "boolean", value) => Some(Value::Bool(value.truthy())),
                    ("string", value) => Some(value.to_php_string().into()),
                    ("int" | "integer", value) => Some(Value::Int(value.to_int())),
                    ("float" | "double", value) => Some(Value::Float(value.to_float())),
                    _ => None,
                };
                match result {
                    Some(value) => Ok(value),
                    None => unsupported(expression, "no counterpart for this conversion"),
                }
            }
            Node::Call(callee, arguments) => self.function(expression, callee, arguments),
            Node::New(class, arguments) if self.kind == Kind::Policies => {
                self.policy(expression, class, None, arguments)
            }
            Node::StaticCall(class, name, arguments) if self.kind == Kind::Policies => {
                self.policy(expression, class, Some(name), arguments)
            }
            Node::MethodCall(object, name, arguments) if self.kind == Kind::Policies => {
                self.policy_method(expression, object, name, arguments)
            }
            Node::New(class, arguments) => self.select_item(expression, class, arguments),
            Node::MethodCall(object, name, arguments) => {
                match (self.object(object)?, name.as_str()) {
                    (Some(EXTENSION_CONFIGURATION), "get") => {
                        self.extension_configuration(expression, arguments)
                    }
                    (Some(VERSION), "getVersion") => Ok(TYPO3_VERSION.into()),
                    (Some(VERSION), "getBranch") => Ok(branch().into()),
                    (Some(VERSION), "getMajorVersion") => {
                        Ok(Value::Int(Value::from(TYPO3_VERSION).to_int()))
                    }
                    (Some(CONTEXT | PACKAGES), _) => self.truth(expression),
                    _ => unsupported(expression, "the result of the method is only known in PHP"),
                }
            }
            _ => unsupported(expression, "the value is only known in PHP"),
        }
    }

    /// A function for lists of which one is only known later, `None` for anything else.
    fn lists(&self, name: &str, lists: &[&Value]) -> Option<Value> {
        let is_later = |value: &&Value| part(value, "yaml").is_some();
        let is_list = |value: &&Value| matches!(value, Value::Array(_)) || is_later(value);
        if !self.kind.is_table_or_operations()
            || !lists.iter().any(is_later)
            || !lists.iter().all(is_list)
        {
            return None;
        }
        let lists = Array::list(lists.iter().map(|value| (*value).clone()));
        Some(dynamic(mapping([(name, lists.into())]), None))
    }

    /// The result of a condition as value.
    fn truth(&mut self, expression: &Expression) -> Result<Value> {
        let condition = self.condition(expression)?;
        Ok(choice(condition, Value::Bool(true), Value::Bool(false)))
    }

    /// A value that does not depend on the instance.
    fn data(&mut self, expression: &Expression) -> Result<Value> {
        let value = self.value(expression)?;
        known(expression, value)
    }

    /// `(string)` of data.
    fn text(&mut self, expression: &Expression) -> Result<String> {
        match self.data(expression)? {
            Value::Array(_) | Value::Object(_) => {
                unsupported(expression, "no counterpart for this conversion")
            }
            value => Ok(value.to_php_string()),
        }
    }

    fn array(&mut self, expression: &Expression) -> Result<Array> {
        match self.value(expression)? {
            Value::Array(array) => Ok(array),
            _ => unsupported(expression, "this has to be an array"),
        }
    }

    fn key(&mut self, expression: &Expression) -> Result<Key> {
        match self.data(expression)? {
            Value::Bool(key) => Ok(Key::Int(i64::from(key))),
            Value::Null => Ok(Key::from("")),
            value => as_key(&value).ok_or_else(|| {
                Unsupported::new(expression.span, "no counterpart for this key of an array")
            }),
        }
    }

    fn array_literal(&mut self, literal: &Expression, items: &[Item]) -> Result<Value> {
        let mut result = Array::new();
        for item in items {
            if item.is_reference {
                return unsupported(literal, "no counterpart for this array");
            }
            if item.is_spread {
                result = merge(&result, &self.array(&item.value)?);
                continue;
            }
            let value = match self.kind.has_operations() && !self.takes_parts {
                true => self.value(&item.value)?,
                false => self.part(&item.value, |t| t.value(&item.value))?,
            };
            match &item.key {
                Some(key) => {
                    let key = self.key(key)?;
                    result.insert(key, value);
                }
                // The next number depends on the version of PHP
                None if result.keys().any(|key| matches!(key, Key::Int(..0))) => {
                    return unsupported(literal, "no counterpart for this array");
                }
                None => result.push(value),
            }
        }
        let special = ["$get", "$if", "$unfinished"];
        if special.iter().any(|key| result.contains_key(*key)) {
            return unsupported(literal, "the key has a meaning in YAML");
        }
        Ok(result.into())
    }

    fn variable(&mut self, name: &str, span: Span) -> Result<Value> {
        let error = |reason: &str| Err(Unsupported::new(span, reason));
        let (value, after) = match self.variables.get(name) {
            Some((Variable::Value(value), after)) => (value.clone(), *after),
            Some((Variable::Closure(_), _)) => return error("a function is no value"),
            Some((Variable::Object(_), _)) => return error("an object is no data"),
            None => return error("the variable has no value that is known here"),
        };
        let mut reads = Vec::new();
        self.reads(&value, &mut reads);
        let writes = &self.writes[after.min(self.writes.len())..];
        let is_changed = reads.iter().any(|read| {
            writes.iter().any(|write| match write {
                None => true,
                Some(write) => write.iter().zip(read).all(|(write, read)| write == read),
            })
        });
        if is_changed {
            return error("the configuration may have changed since the variable was set");
        }
        self.measure(&value, 0, span)?;
        Ok(value.as_ref().clone())
    }

    /// The paths a value refers to in what the operations change.
    fn reads(&self, value: &Value, reads: &mut Vec<Vec<Key>>) {
        let (Value::Array(array) | Value::Object(array)) = value else {
            return;
        };
        let path = |name: &str| -> Option<Vec<Key>> {
            let list = array.get(name)?.as_array()?;
            let keys = list.values().map(as_key);
            keys.collect::<Option<_>>().filter(|_| list.is_list())
        };
        if self.kind == Kind::Localconf {
            reads.extend(path("conf"));
            if let Some(keys) = path("extensionConfiguration") {
                reads.push([vec![Key::from("EXTENSIONS")], keys].concat());
            }
        } else {
            reads.extend(path("tca"));
        }
        for value in array.values() {
            self.reads(value, reads);
        }
    }

    fn class_constant(
        &mut self,
        expression: &Expression,
        class: &Class,
        name: &str,
    ) -> Result<Value> {
        let unknown = "the constant is only known in PHP";
        let class = match class {
            Class::Name(class) if class == "self" => self.class.clone(),
            Class::Name(class) if class != "static" && class != "parent" => Some(class.clone()),
            _ => None,
        };
        let Some(class) = class.filter(|_| self.depth < 10) else {
            return unsupported(expression, unknown);
        };
        if name.eq_ignore_ascii_case("class") {
            return Ok(class.into());
        }
        if ["Psr\\Log\\LogLevel", "TYPO3\\CMS\\Core\\Log\\LogLevel"].contains(&class.as_str())
            && LOG_LEVELS.contains(&name)
        {
            return Ok(name.to_ascii_lowercase().into());
        }
        if self.classes.find(&class).is_none() {
            return unsupported(expression, format!("the class {class} was not found"));
        }
        let Some((owner, constant)) = self.find_constant(&class, name, 0) else {
            return unsupported(expression, unknown);
        };
        let Some(value) = &constant.value else {
            return unsupported(expression, "an object is no data");
        };
        let mut inner = Translator::new(Kind::Data, "", self.classes);
        inner.is_strict = true;
        inner.class = Some(owner);
        inner.effort = self.effort;
        inner.depth = self.depth + 1;
        let value = inner.value(value);
        self.effort = inner.effort;
        let Ok(value) = value else {
            return unsupported(expression, unknown);
        };
        self.measure(&value, 0, expression.span)?;
        Ok(match constant.is_case {
            true => enum_case(&class, name, value),
            false => value,
        })
    }

    /// The constant with the class that declares it.
    fn find_constant(&self, class: &str, name: &str, depth: usize) -> Option<(String, Constant)> {
        let declaration = self.classes.find(class).filter(|_| depth < 10)?;
        let mut constants = declaration.constants.iter();
        if let Some(constant) = constants.find(|constant| constant.name == name) {
            return Some((class.to_string(), constant.clone()));
        }
        let traits = declaration.traits.iter();
        let mut parents = traits
            .chain(&declaration.parent)
            .chain(&declaration.interfaces);
        parents.find_map(|parent| self.find_constant(parent, name, depth + 1))
    }

    fn element(
        &mut self,
        expression: &Expression,
        array: &Expression,
        key: Option<&Expression>,
    ) -> Result<Value> {
        if let Some(reference) = self.reference(expression)? {
            return Ok(get(reference));
        }
        let array = self.value(array)?;
        let key = key.map(|key| self.key(key)).transpose()?;
        match key.and_then(|key| array.get(key)) {
            Some(value) => Ok(value.clone()),
            None => unsupported(expression, "the value is not known here"),
        }
    }

    fn ternary(
        &mut self,
        expression: &Expression,
        condition: &Expression,
        then: Option<&Expression>,
        otherwise: &Expression,
    ) -> Result<Value> {
        let result = self.condition(condition)?;
        let then = match (then, &result) {
            (Some(then), _) => self.value(then)?,
            // $value ?: $else and ($value ?? '') ?: $else
            (None, Condition::Known(_)) => self.value(condition)?,
            (None, Condition::Yaml(yaml)) => match single(yaml, "enabled") {
                Some(reference) => get(reference.clone()),
                None => return unsupported(expression, "no counterpart for this condition"),
            },
        };
        Ok(choice(result, then, self.value(otherwise)?))
    }

    fn calculate(
        &mut self,
        expression: &Expression,
        operator: &str,
        left: &Expression,
        right: &Expression,
    ) -> Result<Value> {
        if operator == "." {
            let mut text = self.text(left)?;
            text.push_str(&self.text(right)?);
            self.spend(text.len(), expression.span)?;
            return Ok(text.into());
        }
        let (a, b) = (self.value(left)?, self.value(right)?);
        if operator == "+"
            && let Some(sum) = self.lists("$arrayAdd", &[&a, &b])
        {
            return Ok(sum);
        }
        if let ("+", Value::Array(a), Value::Array(b)) = (operator, &a, &b) {
            let mut sum = a.clone();
            for (key, value) in b.iter() {
                if !sum.contains_key(key.clone()) {
                    sum.insert(key.clone(), value.clone());
                }
            }
            return Ok(sum.into());
        }
        let (a, b) = (known(left, a)?, known(right, b)?);
        let result = match (operator, &a, &b) {
            ("===", a, b) => Some(Value::Bool(is_identical(a, b))),
            ("==" | "!=" | "<>", Value::Int(_), Value::Int(_)) => {
                Some(Value::Bool((a == b) == (operator == "==")))
            }
            ("<", Value::Int(a), Value::Int(b)) => Some(Value::Bool(a < b)),
            ("<=", Value::Int(a), Value::Int(b)) => Some(Value::Bool(a <= b)),
            (">", Value::Int(a), Value::Int(b)) => Some(Value::Bool(a > b)),
            (">=", Value::Int(a), Value::Int(b)) => Some(Value::Bool(a >= b)),
            ("!==", a, b) => Some(Value::Bool(!is_identical(a, b))),
            ("+", Value::Int(a), Value::Int(b)) => a.checked_add(*b).map(Value::Int),
            ("-", Value::Int(a), Value::Int(b)) => a.checked_sub(*b).map(Value::Int),
            ("*", Value::Int(a), Value::Int(b)) => a.checked_mul(*b).map(Value::Int),
            ("|", Value::Int(a), Value::Int(b)) => Some(Value::Int(a | b)),
            ("&", Value::Int(a), Value::Int(b)) => Some(Value::Int(a & b)),
            ("/", Value::Int(a), Value::Int(b)) if a.checked_rem(*b) == Some(0) => {
                Some(Value::Int(a / b))
            }
            (
                "+" | "-" | "*" | "/",
                Value::Int(_) | Value::Float(_),
                Value::Int(_) | Value::Float(_),
            ) => {
                let result = match (operator, a.to_float(), b.to_float()) {
                    ("+", a, b) => a + b,
                    ("-", a, b) => a - b,
                    ("*", a, b) => a * b,
                    (_, a, b) => a / b,
                };
                // Overflows and divisions by zero
                let is_exact =
                    matches!((&a, &b), (Value::Int(_), Value::Int(_))) && operator != "/";
                (result.is_finite() && !is_exact).then_some(Value::Float(result))
            }
            _ => None,
        };
        calculated(expression, result)
    }

    fn function(
        &mut self,
        call: &Expression,
        callee: &Callee,
        arguments: &[Argument],
    ) -> Result<Value> {
        let unknown = "the result of the function is only known in PHP";
        let name = match callee {
            Callee::Name(name) => name.as_str(),
            Callee::Expression(_) => return unsupported(call, unknown),
        };
        match (name, arguments) {
            ("time", []) if self.kind.is_table_or_operations() => {
                return Ok(get(mapping([("rust", "time".into())])));
            }
            ("getenv", [name]) if self.kind != Kind::Data => {
                let Value::String(name) = self.data(&name.value)? else {
                    return unsupported(call, unknown);
                };
                let default = ("default", Value::Bool(false));
                return Ok(get(mapping([("env", name.into()), default])));
            }
            ("is_array" | "defined" | "class_exists" | "enum_exists", _) => {
                return self.truth(call);
            }
            ("mktime" | "strtotime", _) => return self.date(call, name, arguments),
            _ if !function::NAMES.contains(&name) => return unsupported(call, unknown),
            _ => {}
        }
        let mut values = Vec::new();
        for argument in arguments {
            if argument.is_spread || argument.name.is_some() {
                return unsupported(call, "no counterpart for these arguments");
            }
            // Only the first level matters, so parts may be known later
            values.push(match name {
                "array_merge" | "array_replace" => self.value(&argument.value)?,
                _ => self.data(&argument.value)?,
            });
        }
        let lists: Vec<&Value> = values.iter().collect();
        let joined = match name {
            "array_merge" => self.lists("$arrayMerge", &lists),
            "array_replace" => self.lists("$arrayReplace", &lists),
            _ => None,
        };
        if let Some(joined) = joined {
            return Ok(joined);
        }
        let Some(result) = function::call(name, &values) else {
            return unsupported(call, "no counterpart for these arguments");
        };
        self.measure(&result, 0, call.span)?;
        Ok(result)
    }

    /// `mktime()` and `strtotime()` with a fixed date, whose time zone is that of the instance.
    fn date(&mut self, call: &Expression, name: &str, arguments: &[Argument]) -> Result<Value> {
        let mut values = Vec::new();
        for argument in arguments {
            if argument.is_spread || argument.name.is_some() {
                return unsupported(call, "no counterpart for these arguments");
            }
            values.push(self.data(&argument.value)?);
        }
        let date = match (name, values.as_slice()) {
            ("strtotime", [Value::String(text)]) => function::absolute_date(text),
            ("strtotime", _) => None,
            _ => function::date_numbers(&values).map(|numbers| (numbers, false)),
        };
        match date {
            Some((numbers, true)) => Ok(Value::Int(TimeZone::Utc.mktime(numbers))),
            Some((numbers, false)) if self.kind.is_table_or_operations() => {
                let numbers = Array::list(numbers.map(Value::Int)).into();
                Ok(dynamic(mapping([("$mktime", numbers)]), None))
            }
            Some(_) => unsupported(call, "the time zone is only known when the file is loaded"),
            None => unsupported(call, "the result depends on the present"),
        }
    }

    /// `new SelectItem(…)` as `toArray()` returns it.
    fn select_item(
        &mut self,
        expression: &Expression,
        class: &Class,
        arguments: &[Argument],
    ) -> Result<Value> {
        if !is_class(class, SELECT_ITEM) {
            return unsupported(expression, "an object is no data");
        }
        // Others are only for items of the type "check"
        let names = ["type", "label", "value", "icon", "group", "description"];
        let mut given = Array::new();
        for (index, argument) in arguments.iter().enumerate() {
            let name = argument.name.as_deref().or(names.get(index).copied());
            let is_known = |name: &&str| names.contains(name) || *name == "iconOverlay";
            let name = name.filter(is_known).filter(|_| !argument.is_spread);
            let Some(name) = name else {
                return unsupported(expression, "no counterpart for these arguments");
            };
            let value = self.data(&argument.value)?;
            given.insert(name, value);
        }
        let text = |name: &str| given.get(name).and_then(Value::as_str);
        let keys: &[&str] = match text("type") {
            Some("radio") => &["label", "value"],
            Some("select") => &[
                "label",
                "value",
                "icon",
                "iconOverlay",
                "group",
                "description",
            ],
            _ => return unsupported(expression, "no counterpart for this kind of item"),
        };
        if text("label").is_none() || !given.contains_key("value") {
            return unsupported(expression, "no counterpart for these arguments");
        }
        let item = keys.iter().map(|key| {
            let value = given.get(*key).cloned().unwrap_or(Value::Null);
            (Key::from(*key), value)
        });
        Ok(Value::Array(item.collect()))
    }

    /// The class of an object with methods whose result is known.
    fn object(&mut self, expression: &Expression) -> Result<Option<&'static str>> {
        let name = match &expression.kind {
            Node::Variable(name) => {
                return Ok(match self.variables.get(name) {
                    Some((Variable::Object(class), _)) => Some(class),
                    _ => None,
                });
            }
            Node::New(class, arguments) if arguments.is_empty() => match class.as_ref() {
                Class::Name(name) => name.clone(),
                Class::Expression(_) => return Ok(None),
            },
            Node::StaticCall(class, name, arguments)
                if is_class(class, UTILITY) && name == "makeInstance" =>
            {
                match arguments.as_slice() {
                    [class] => self.data(&class.value)?.to_php_string(),
                    _ => return Ok(None),
                }
            }
            Node::StaticCall(class, name, _)
                if is_class(class, "TYPO3\\CMS\\Core\\Core\\Environment")
                    && name == "getContext" =>
            {
                return Ok(Some(CONTEXT));
            }
            _ => return Ok(None),
        };
        let mut objects = OBJECTS.into_iter().filter(|object| *object != CONTEXT);
        Ok(objects.find(|object| *object == name))
    }

    /// `ExtensionConfiguration::get('extension', 'path')`
    fn extension_configuration(
        &mut self,
        call: &Expression,
        arguments: &[Argument],
    ) -> Result<Value> {
        if !self.kind.is_table_or_operations() {
            return unsupported(call, "the result of the method is only known in PHP");
        }
        let mut path = Vec::new();
        for argument in arguments {
            match self.data(&argument.value)? {
                Value::String(key) if path.is_empty() => path.push(Value::String(key)),
                Value::String(key) if arguments.len() == 2 => {
                    path.extend(key.split('/').map(Value::from));
                }
                _ => return unsupported(call, "no counterpart for these arguments"),
            }
        }
        let path = Array::list(path).into();
        Ok(get(mapping([("extensionConfiguration", path)])))
    }
}

/// Paths below `$GLOBALS`
impl Translator<'_> {
    /// The keys below a variable, `None` for anything else.
    fn path_below(&mut self, expression: &Expression, name: &str) -> Result<Option<Vec<Key>>> {
        let mut keys = Vec::new();
        let mut variable = expression;
        while let Node::Index(array, key) = &variable.kind {
            keys.push(key.as_deref());
            variable = array;
        }
        if keys.is_empty() || !matches!(&variable.kind, Node::Variable(found) if found == name) {
            return Ok(None);
        }
        let mut path = Vec::new();
        for key in keys.into_iter().rev() {
            let Some(key) = key else {
                return unsupported(expression, "[] is only possible at the end");
            };
            path.push(self.key(key)?);
        }
        Ok(Some(path))
    }

    /// The path an operation changes, `None` if the expression is no global.
    fn target(&mut self, expression: &Expression) -> Result<Option<Vec<Key>>> {
        let Some(mut path) = self.path_below(expression, "GLOBALS")? else {
            return Ok(None);
        };
        let global = path.remove(0);
        if self
            .kind
            .root()
            .is_none_or(|root| global != Key::from(root))
        {
            return unsupported(expression, "this global cannot be changed in this file");
        }
        Ok(Some(path))
    }

    fn reference(&mut self, expression: &Expression) -> Result<Option<Value>> {
        for name in ["_ENV", "_SERVER"] {
            let Some(path) = self.path_below(expression, name)? else {
                continue;
            };
            return match path.as_slice() {
                [Key::String(variable)]
                    if self.kind != Kind::Data && (name == "_ENV" || is_environment(variable)) =>
                {
                    Ok(Some(mapping([("env", variable.as_str().into())])))
                }
                _ => unsupported(expression, "the value is only known in PHP"),
            };
        }
        let Some(mut path) = self.path_below(expression, "GLOBALS")? else {
            return self.reference_in_configuration(expression);
        };
        let global = path.remove(0);
        match self.kind.reference(&global) {
            Some(reference) if !path.is_empty() => {
                Ok(Some(mapping([(reference, path_value(path))])))
            }
            _ => unsupported(expression, "this global is not known in this file"),
        }
    }

    /// The place of an element of `$settings = ExtensionConfiguration::get('extension')`.
    fn reference_in_configuration(&mut self, expression: &Expression) -> Result<Option<Value>> {
        let mut keys = Vec::new();
        let mut variable = expression;
        while let Node::Index(array, Some(key)) = &variable.kind {
            keys.push(key.as_ref());
            variable = array;
        }
        let Node::Variable(name) = &variable.kind else {
            return Ok(None);
        };
        let is_dynamic = |variable: &Variable| match variable {
            Variable::Value(value) => part(value, "yaml").is_some(),
            _ => false,
        };
        let is_known = self
            .variables
            .get(name)
            .is_some_and(|(value, _)| is_dynamic(value));
        if keys.is_empty() || !is_known {
            return Ok(None);
        }
        let value = self.variable(name, variable.span)?;
        let reference = part(&value, "yaml").and_then(|yaml| single(yaml, "$get"));
        let extension = reference.and_then(|reference| single(reference, "extensionConfiguration"));
        let Some(extension) = extension.and_then(Value::as_array) else {
            return Ok(None);
        };
        let mut path = vec![Key::from("EXTENSIONS")];
        path.extend(extension.values().filter_map(as_key));
        for key in keys.into_iter().rev() {
            path.push(self.key(key)?);
        }
        Ok(Some(mapping([("conf", path_value(path))])))
    }
}

fn unsupported<T>(expression: &Expression, reason: impl Into<String>) -> Result<T> {
    Err(Unsupported::new(expression.span, reason))
}

/// Refuses a value with parts that are only known later.
fn known(expression: &Expression, value: Value) -> Result<Value> {
    if is_dynamic(&value) {
        let reason = "the value is only known when the configuration is loaded";
        return unsupported(expression, reason);
    }
    Ok(value)
}

fn calculated(expression: &Expression, value: Option<Value>) -> Result<Value> {
    match value {
        Some(value) => Ok(value),
        None => unsupported(expression, "no counterpart for this calculation"),
    }
}

fn only_argument<'a>(call: &Expression, arguments: &'a [Argument]) -> Result<&'a Expression> {
    match arguments {
        [argument] if !argument.is_spread => Ok(&argument.value),
        _ => unsupported(call, "no counterpart for these arguments"),
    }
}

fn is_class(class: &Class, name: &str) -> bool {
    matches!(class, Class::Name(class) if class == name)
}

fn is_function(callee: &Callee, name: &str) -> bool {
    matches!(callee, Callee::Name(callee) if callee == name)
}

/// "14.3"
fn branch() -> &'static str {
    TYPO3_VERSION
        .rsplit_once('.')
        .map_or("", |(branch, _)| branch)
}

/// Whether a key of `$_SERVER` does not come from the request or the web server.
fn is_environment(name: &str) -> bool {
    let of_requests = [
        "HTTP",
        "REQUEST_",
        "SERVER_",
        "REMOTE_",
        "QUERY_",
        "SCRIPT_",
        "PHP_",
        "DOCUMENT_",
        "GATEWAY_",
        "CONTENT_",
        "PATH_",
        "ORIG_",
        "REDIRECT_",
        "AUTH_",
        "SSL_",
        "arg",
    ];
    !of_requests.iter().any(|prefix| name.starts_with(prefix))
}

fn is_return_without_effect(statement: &Statement) -> bool {
    match &statement.kind {
        StatementKind::Return(None) => true,
        StatementKind::Return(Some(value)) => !matches!(
            value.kind,
            Node::Assign(..)
                | Node::AssignOperator(..)
                | Node::Call(..)
                | Node::StaticCall(..)
                | Node::MethodCall(..)
                | Node::New(..)
                | Node::Other
        ),
        _ => false,
    }
}

/// The condition of `if (…) { return; }`.
fn early_return(statement: &Statement) -> Option<&Expression> {
    match &statement.kind {
        StatementKind::If {
            condition,
            then,
            otherwise,
        } if otherwise.is_empty() => match then.as_slice() {
            [only] if only.kind == StatementKind::Return(None) => Some(condition),
            _ => None,
        },
        _ => None,
    }
}

/// What a list of operations writes, as if it were the configuration.
pub fn added(operations: &Value) -> Array {
    let mut result = Array::new();
    for operation in operations.as_array().into_iter().flat_map(Array::values) {
        for nested in ["operations", "else"] {
            if let Some(nested) = operation.get(nested) {
                replace_recursive(&mut result, &added(nested));
            }
        }
        let argument = |name: &str, key: &str| operation.get(name)?.get(key);
        let mut changes = Vec::new();
        if let Some(table) = argument("addTCAcolumns", "table").and_then(as_key)
            && let Some(columns) = argument("addTCAcolumns", "columnArray")
        {
            changes.push((vec![table, "columns".into()], columns));
        }
        for name in ["set", "merge", "setIfEmpty"] {
            if let (Some(Value::Array(path)), Some(value)) =
                (argument(name, "path"), argument(name, "value"))
            {
                changes.push((path.values().filter_map(as_key).collect(), value));
            }
        }
        for (path, value) in changes {
            let mut value = value.clone();
            for key in path.into_iter().rev() {
                value = Value::Array([(key, value)].into_iter().collect());
            }
            if let Value::Array(value) = &value {
                replace_recursive(&mut result, value);
            }
        }
    }
    result
}
