//! Control flow and variable ViewHelpers.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use typo3_php::string::{ENT_COMPAT, htmlspecialchars};
use typo3_php::{Array, Key, Value, format as php_format, pcre};

use super::{append, class};
use crate::error::{Exception, Result};
use crate::node::evaluate;
use crate::php;
use crate::variables::{
    ScopedVariableProvider, StandardVariableProvider, VariableProvider, get_by_path_from,
};
use crate::view_helper::{
    ArgumentDefinition as Arg, ArgumentDefinitions, Invocation, ViewHelper, render_condition,
};

const SWITCH: &str = "TYPO3Fluid\\Fluid\\ViewHelpers\\SwitchViewHelper";
const CYCLE: &str = "TYPO3Fluid\\Fluid\\ViewHelpers\\CycleViewHelper";

fn condition_arguments(arguments: &mut ArgumentDefinitions) -> Result<()> {
    arguments.register(
        Arg::new(
            "then",
            "mixed",
            "Value to be returned if the condition if met.",
        )
        .escape(true),
    )?;
    arguments.register(
        Arg::new(
            "else",
            "mixed",
            "Value to be returned if the condition if not met.",
        )
        .escape(true),
    )?;
    Ok(())
}

/// `f:if`.
#[derive(Default)]
pub struct If;

impl ViewHelper for If {
    class!("IfViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        condition_arguments(arguments)?;
        arguments.register(
            Arg::new(
                "condition",
                "boolean",
                "Condition expression conforming to Fluid boolean rules",
            )
            .default(false),
        )?;
        Ok(())
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        render_condition(this, this.argument("condition").to_bool())
    }
}

/// Registers `then`/`else` for condition ViewHelpers defined elsewhere.
pub fn register_condition_arguments(arguments: &mut ArgumentDefinitions) -> Result<()> {
    condition_arguments(arguments)
}

/// `f:then`.
#[derive(Default)]
pub struct Then;

impl ViewHelper for Then {
    class!("ThenViewHelper");

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        this.render_children()
    }
}

/// `f:else`.
#[derive(Default)]
pub struct Else;

impl ViewHelper for Else {
    class!("ElseViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new(
            "if",
            "boolean",
            "Condition expression conforming to Fluid boolean rules",
        ))?;
        Ok(())
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        this.render_children()
    }
}

fn identifier(value: &Value) -> Result<Vec<u8>> {
    php::to_string(value)
}

/// `f:for`.
#[derive(Default)]
pub struct For;

impl ViewHelper for For {
    class!("ForViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(
            Arg::new(
                "each",
                "array",
                "The array or \\SplObjectStorage to iterated over",
            )
            .required(),
        )?;
        arguments
            .register(Arg::new("as", "string", "The name of the iteration variable").required())?;
        arguments.register(Arg::new("key", "string", "Variable to assign array key to"))?;
        arguments.register(
            Arg::new("reverse", "boolean", "If true, iterates in reverse").default(false),
        )?;
        arguments.register(Arg::new(
            "iteration",
            "string",
            "The name of the variable to store iteration information (index, cycle, total, isFirst, isLast, isEven, isOdd)",
        ))?;
        Ok(())
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        if !this.has_argument("each") {
            return Ok(Value::from(""));
        }
        if let Value::Object(object) = this.argument("each")
            && object.iterate().is_none()
        {
            return Err(Exception::invalid_argument_value(
                "ForViewHelper only supports arrays and objects implementing \\Traversable interface",
                1248728393,
            ));
        }
        if matches!(this.argument("reverse"), Value::Bool(true)) {
            let items = php::iterator_to_array(&this.argument("each"), true)?;
            let reversed: Array = items
                .iter()
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            this.set_argument("each", Value::Array(reversed));
        }
        let mut iteration = Array::new();
        let mut total = 0;
        if this.has_argument("iteration") {
            total = match php::count(&this.argument("each")) {
                Some(count) => count,
                None => {
                    return Err(Exception::new(
                        "TypeError",
                        format!(
                            "count(): Argument #1 ($value) must be of type Countable|array, {} given",
                            php::debug_type(&this.argument("each"))
                        ),
                        0,
                    ));
                }
            };
            iteration.insert("index", 0);
            iteration.insert("cycle", 1);
            iteration.insert("total", total);
        }
        let context = this.rendering_context();
        let global = context.variable_provider();
        let local: Rc<dyn VariableProvider> =
            Rc::new(StandardVariableProvider::new(Value::Array(Array::new())));
        context.set_variable_provider(Rc::new(ScopedVariableProvider::new(
            global.clone(),
            local.clone(),
        )));
        let mut output = Vec::new();
        let (mut index, mut cycle) = (0i64, 1i64);
        for (key, element) in php::iterate(&this.argument("each")).unwrap_or_default() {
            local.add(&identifier(&this.argument("as"))?, element)?;
            if this.has_argument("key") {
                local.add(&identifier(&this.argument("key"))?, key)?;
            }
            if this.has_argument("iteration") {
                iteration.insert("index", index);
                iteration.insert("cycle", cycle);
                iteration.insert("isFirst", cycle == 1);
                iteration.insert("isLast", cycle == total);
                iteration.insert("isEven", cycle % 2 == 0);
                iteration.insert("isOdd", cycle % 2 != 0);
                local.add(
                    &identifier(&this.argument("iteration"))?,
                    Value::Array(iteration.clone()),
                )?;
                index += 1;
                cycle += 1;
            }
            append(&mut output, &this.render_children()?)?;
        }
        context.set_variable_provider(global);
        Ok(Value::String(output))
    }
}

/// `f:alias`.
#[derive(Default)]
pub struct Alias;

impl ViewHelper for Alias {
    class!("AliasViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(
            Arg::new(
                "map",
                "array",
                "Array that specifies which variables should be mapped to which alias",
            )
            .required(),
        )?;
        Ok(())
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let context = this.rendering_context();
        let global = context.variable_provider();
        let map = this.argument("map");
        if !matches!(map, Value::Array(_)) {
            return Err(Exception::new(
                "TypeError",
                format!(
                    "TYPO3Fluid\\Fluid\\Core\\Variables\\StandardVariableProvider::__construct(): Argument #1 ($variables) must be of type array, {} given",
                    php::debug_type(&map)
                ),
                0,
            ));
        }
        let local: Rc<dyn VariableProvider> = Rc::new(StandardVariableProvider::new(map));
        context.set_variable_provider(Rc::new(ScopedVariableProvider::new(global.clone(), local)));
        let output = this.render_children()?;
        context.set_variable_provider(global);
        Ok(output)
    }
}

/// `f:variable`.
#[derive(Default)]
pub struct Variable;

impl ViewHelper for Variable {
    class!("VariableViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new(
            "value",
            "mixed",
            "Value to assign. If not in arguments then taken from tag content",
        ))?;
        arguments.register(Arg::new("name", "string", "Name of variable to create").required())?;
        Ok(())
    }

    fn content_argument_name(&self) -> Option<&str> {
        Some("value")
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let value = this.render_children()?;
        let name = identifier(&this.argument("name"))?;
        this.rendering_context()
            .variable_provider()
            .add(&name, value)?;
        Ok(Value::from(""))
    }
}

/// `f:switch`; the backups are instance properties upstream and survive between renderings.
pub struct Switch {
    backup_expression: RefCell<Value>,
    backup_break: Cell<bool>,
}

impl Default for Switch {
    fn default() -> Self {
        Self {
            backup_expression: RefCell::new(Value::Null),
            backup_break: Cell::new(false),
        }
    }
}

impl ViewHelper for Switch {
    class!("SwitchViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new("expression", "mixed", "Expression to switch").required())?;
        Ok(())
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let expression = this.argument("expression");
        let context = this.rendering_context();
        let container = context.view_helper_variable_container();
        if container.exists(SWITCH, "switchExpression") {
            *self.backup_expression.borrow_mut() = container.get(SWITCH, "switchExpression");
        }
        if container.exists(SWITCH, "break") {
            self.backup_break
                .set(container.get(SWITCH, "break").to_bool());
        }
        container.add_or_update(SWITCH, "switchExpression", expression);
        container.add_or_update(SWITCH, "break", Value::Bool(false));
        let mut content = Value::Null;
        let mut default_case = None;
        for child in this.node().map(|n| n.children()).unwrap_or_default() {
            let class = child
                .as_view_helper()
                .map(|vh| vh.view_helper_class_name().to_owned());
            if class.as_deref() == Some("TYPO3Fluid\\Fluid\\ViewHelpers\\DefaultCaseViewHelper") {
                default_case = Some(child.clone());
            }
            if class.as_deref() != Some("TYPO3Fluid\\Fluid\\ViewHelpers\\CaseViewHelper") {
                continue;
            }
            content = evaluate(&child, &this.rendering_context())?;
            let container = this.rendering_context().view_helper_variable_container();
            if matches!(container.get(SWITCH, "break"), Value::Bool(true)) {
                default_case = None;
                break;
            }
        }
        if let Some(default_case) = default_case {
            content = evaluate(&default_case, &this.rendering_context())?;
        }
        let container = context.view_helper_variable_container();
        if container.exists(SWITCH, "switchExpression") {
            container.remove(SWITCH, "switchExpression");
        }
        if container.exists(SWITCH, "break") {
            container.remove(SWITCH, "break");
        }
        let backup = self.backup_expression.borrow().clone();
        if !backup.is_null() {
            container.add_or_update(SWITCH, "switchExpression", backup);
        }
        if self.backup_break.get() {
            container.add_or_update(SWITCH, "break", Value::Bool(true));
        }
        Ok(if content.is_null() {
            Value::from("")
        } else {
            content
        })
    }
}

/// `f:case`.
#[derive(Default)]
pub struct Case;

impl ViewHelper for Case {
    class!("CaseViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new("value", "mixed", "Value to match in this case").required())?;
        Ok(())
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let value = this.argument("value");
        let container = this.rendering_context().view_helper_variable_container();
        if !container.exists(SWITCH, "switchExpression") {
            return Err(Exception::view_helper(
                "The \"case\" ViewHelper can only be used within a switch ViewHelper",
                1368112037,
            ));
        }
        if php::loose_equals(&container.get(SWITCH, "switchExpression"), &value) {
            container.add_or_update(SWITCH, "break", Value::Bool(true));
            return this.render_children();
        }
        Ok(Value::from(""))
    }
}

/// `f:defaultCase`.
#[derive(Default)]
pub struct DefaultCase;

impl ViewHelper for DefaultCase {
    class!("DefaultCaseViewHelper");

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let container = this.rendering_context().view_helper_variable_container();
        if !container.exists(SWITCH, "switchExpression") {
            return Err(Exception::view_helper(
                "The \"default case\" ViewHelper can only be used within a switch ViewHelper",
                1368112037,
            ));
        }
        this.render_children()
    }
}

/// `f:cycle`.
#[derive(Default)]
pub struct Cycle;

impl ViewHelper for Cycle {
    class!("CycleViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new(
            "values",
            "array",
            "The array or object implementing \\ArrayAccess (for example \\SplObjectStorage) to iterated over",
        ))?;
        arguments
            .register(Arg::new("as", "string", "The name of the iteration variable").required())?;
        Ok(())
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let values = this.argument("values");
        let as_name = identifier(&this.argument("as"))?;
        if values.is_null() {
            return this.render_children();
        }
        let values = match &values {
            Value::Array(a) => php::array_values(a),
            Value::Object(o) if o.iterate().is_some() => php::iterator_to_array(&values, false)?,
            _ => {
                return Err(Exception::invalid_argument_value(
                    "CycleViewHelper only supports arrays and objects implementing \\Traversable interface",
                    1248728393,
                ));
            }
        };
        let context = this.rendering_context();
        let container = context.view_helper_variable_container();
        let as_key = String::from_utf8_lossy(&as_name).into_owned();
        let mut index = if container.exists(CYCLE, &as_key) {
            php::to_int(&container.get(CYCLE, &as_key))
        } else {
            0
        };
        let current = values.get(&Key::Int(index)).cloned().unwrap_or(Value::Null);
        let mut local = Array::new();
        local.insert(Key::from_bytes(&as_name), current);
        let global = context.variable_provider();
        context.set_variable_provider(Rc::new(ScopedVariableProvider::new(
            global.clone(),
            Rc::new(StandardVariableProvider::new(Value::Array(local))),
        )));
        let output = this.render_children()?;
        context.set_variable_provider(global);
        index += 1;
        if values.get(&Key::Int(index)).is_none_or(Value::is_null) {
            index = 0;
        }
        container.add_or_update(CYCLE, &as_key, Value::Int(index));
        Ok(output)
    }
}

/// `f:groupedFor`.
#[derive(Default)]
pub struct GroupedFor;

impl ViewHelper for GroupedFor {
    class!("GroupedForViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(
            Arg::new(
                "each",
                "array",
                "The array or \\SplObjectStorage to iterated over",
            )
            .required(),
        )?;
        arguments
            .register(Arg::new("as", "string", "The name of the iteration variable").required())?;
        arguments.register(Arg::new("groupBy", "string", "Group by this property").required())?;
        arguments.register(
            Arg::new(
                "groupKey",
                "string",
                "The name of the variable to store the current group",
            )
            .default("groupKey"),
        )?;
        Ok(())
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let mut each = this.argument("each");
        let as_name = identifier(&this.argument("as"))?;
        let group_by = identifier(&this.argument("groupBy"))?;
        let group_key = identifier(&this.argument("groupKey"))?;
        if each.is_null() {
            return Ok(Value::from(""));
        }
        if let Value::Object(object) = &each {
            if object.iterate().is_none() {
                return Err(Exception::invalid_argument_value(
                    "GroupedForViewHelper only supports arrays and objects implementing \\Traversable interface",
                    1253108907,
                ));
            }
            each = Value::Array(php::iterator_to_array(&each, true)?);
        }
        let Value::Array(elements) = each else {
            return Ok(Value::from(""));
        };
        let mut keys = Array::new();
        let mut groups: Vec<(Key, Array)> = Vec::new();
        for (key, value) in elements.iter() {
            if !matches!(value, Value::Array(_) | Value::Object(_)) {
                return Err(Exception::invalid_argument_value(
                    "GroupedForViewHelper only supports multi-dimensional arrays and objects",
                    1253120365,
                ));
            }
            let group_value = get_by_path_from(value.clone(), &group_by)?;
            let index = match &group_value {
                Value::Object(o) => Value::String(
                    format!("{:032x}", Rc::as_ptr(o) as *const () as usize).into_bytes(),
                ),
                Value::Null => Value::from(""),
                other => other.clone(),
            };
            let index = php::with(|w| typo3_php::php::array_key(&index, w))?;
            if let Value::Float(_) = get_by_path_from(value.clone(), &group_by)? {
                php::with(|w| typo3_php::php::array_key(&group_value, w))?;
            }
            keys.insert(index.clone(), group_value);
            match groups.iter_mut().find(|(k, _)| *k == index) {
                Some((_, group)) => group.insert(key.clone(), value.clone()),
                None => {
                    let mut group = Array::new();
                    group.insert(key.clone(), value.clone());
                    groups.push((index, group));
                }
            }
        }
        let context = this.rendering_context();
        let global = context.variable_provider();
        let local: Rc<dyn VariableProvider> =
            Rc::new(StandardVariableProvider::new(Value::Array(Array::new())));
        context.set_variable_provider(Rc::new(ScopedVariableProvider::new(
            global.clone(),
            local.clone(),
        )));
        let mut output = Vec::new();
        for (index, group) in groups {
            local.add(&group_key, keys.get(&index).cloned().unwrap_or(Value::Null))?;
            local.add(&as_name, Value::Array(group))?;
            append(&mut output, &this.render_children()?)?;
        }
        context.set_variable_provider(global);
        Ok(Value::String(output))
    }
}

/// `f:comment`.
#[derive(Default)]
pub struct Comment;

impl ViewHelper for Comment {
    class!("CommentViewHelper");

    fn escape_output(&self) -> bool {
        false
    }

    fn escape_children(&self) -> Option<bool> {
        Some(false)
    }

    fn render(&self, _this: &Invocation) -> Result<Value> {
        Ok(Value::from(""))
    }
}

/// `f:spaceless`.
#[derive(Default)]
pub struct Spaceless;

impl ViewHelper for Spaceless {
    class!("SpacelessViewHelper");

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let children = php::to_string(&this.render_children()?)?;
        let replaced = pcre::preg_replace(br"/\>\s+\</", b"><", &children, -1).unwrap_or_default();
        Ok(Value::String(typo3_php::string::trim(&replaced).to_vec()))
    }
}

/// `f:cache.disable`.
#[derive(Default)]
pub struct CacheDisable;

impl ViewHelper for CacheDisable {
    class!("Cache\\DisableViewHelper");

    fn escape_output(&self) -> bool {
        false
    }

    fn escape_children(&self) -> Option<bool> {
        Some(false)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        this.render_children()
    }
}

/// `f:cache.static`.
#[derive(Default)]
pub struct CacheStatic;

impl ViewHelper for CacheStatic {
    class!("Cache\\StaticViewHelper");

    fn escape_output(&self) -> bool {
        false
    }

    fn escape_children(&self) -> Option<bool> {
        Some(false)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        this.render_children()
    }
}

/// `f:inline`.
#[derive(Default)]
pub struct Inline;

impl ViewHelper for Inline {
    class!("InlineViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new(
            "code",
            "string",
            "Fluid code to be rendered as if it were part of the template rendering it. Can be passed as inline argument or tag content",
        ))?;
        Ok(())
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn escape_children(&self) -> Option<bool> {
        Some(false)
    }

    fn content_argument_name(&self) -> Option<&str> {
        Some("code")
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let code = php::to_string(&this.render_children()?)?;
        let context = this.rendering_context();
        let parsed = context.parse(&code, "", None)?;
        parsed.render(&context)
    }
}

/// `f:or`.
#[derive(Default)]
pub struct Or;

impl ViewHelper for Or {
    class!("OrViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new("content", "mixed", "Content to check if null"))?;
        arguments.register(Arg::new(
            "alternative",
            "mixed",
            "Alternative if content is null",
        ))?;
        arguments.register(Arg::new(
            "arguments",
            "array",
            "Arguments to be replaced in the resulting string, using sprintf",
        ))?;
        Ok(())
    }

    fn content_argument_name(&self) -> Option<&str> {
        Some("content")
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let alternative = this.argument("alternative");
        let arguments = typo3_php::operators::to_array(&this.argument("arguments"));
        let mut content = this.render_children()?;
        if content.is_null() {
            content = alternative;
        }
        if content.to_bool() && !arguments.is_empty() {
            let format = match &content {
                Value::Array(_) | Value::Object(_) if !php::is_stringable(&content) => {
                    return Err(Exception::new(
                        "TypeError",
                        format!(
                            "vsprintf(): Argument #1 ($format) must be of type string, {} given",
                            php::debug_type(&content)
                        ),
                        0,
                    ));
                }
                _ => php::to_string(&content)?,
            };
            let values: Vec<Value> = arguments.values().cloned().collect();
            content = Value::String(php::with(|w| {
                php_format::sprintf(&format, &values, php_format::FormatArguments::Array, w)
            })?);
        }
        Ok(content)
    }
}

/// `f:debug`.
#[derive(Default)]
pub struct Debug;

fn debug_type_label(value: &Value) -> String {
    match value {
        Value::Object(o) => o.class_name().to_owned(),
        Value::Null => "NULL".into(),
        Value::Bool(_) => "boolean".into(),
        Value::Int(_) => "integer".into(),
        Value::Float(_) => "double".into(),
        Value::String(_) => "string".into(),
        Value::Array(_) => "array".into(),
    }
}

fn debug_values(value: &Value) -> Result<Vec<(Vec<u8>, Value)>> {
    let key_text = |key: &Key| match key {
        Key::Int(i) => i.to_string().into_bytes(),
        Key::String(s) => s.clone(),
    };
    Ok(match value {
        Value::Array(a) => a.iter().map(|(k, v)| (key_text(k), v.clone())).collect(),
        Value::Object(o) if o.instance_of("ArrayObject") || o.instance_of("Iterator") => {
            php::iterator_to_array(value, true)?
                .iter()
                .map(|(k, v)| (key_text(k), v.clone()))
                .collect()
        }
        Value::Object(o) => {
            let mut values = Vec::new();
            for (name, _) in o.properties().iter() {
                let name = key_text(name);
                values.push((name.clone(), get_by_path_from(value.clone(), &name)?));
            }
            values
        }
        _ => Vec::new(),
    })
}

fn dump_variable(value: &Value, html: bool, level: i64, levels: i64) -> Result<Vec<u8>> {
    let label = debug_type_label(value);
    let mut out = Vec::new();
    if !html {
        if php::is_scalar(value) {
            out.extend_from_slice(label.as_bytes());
            out.push(b' ');
            out.extend_from_slice(&php_format::var_export_scalar(value));
            out.push(b'\n');
        } else if value.is_null() {
            out.extend_from_slice(b"null\n");
        } else {
            out.extend_from_slice(format!("{label}: ").as_bytes());
            if level > levels {
                out.extend_from_slice(b"*Recursion limited*");
            } else {
                out.push(b'\n');
                for (name, item) in debug_values(value)? {
                    out.extend_from_slice(&b"  ".repeat(level.max(0) as usize));
                    out.push(b'"');
                    out.extend_from_slice(&name);
                    out.extend_from_slice(b"\": ");
                    out.extend_from_slice(&dump_variable(&item, html, level + 1, levels)?);
                }
            }
        }
    } else if php::is_scalar(value) || value.is_null() {
        let exported = php_format::var_export_scalar(value);
        let escaped = php::with(|w| htmlspecialchars(&exported, ENT_COMPAT, b"UTF-8", false, w));
        out.extend_from_slice(format!("<code>{label} = ").as_bytes());
        out.extend_from_slice(&escaped);
        out.extend_from_slice(b"</code>");
    } else {
        out.extend_from_slice(format!("<code>{label}</code>").as_bytes());
        if level > levels {
            out.extend_from_slice(b"<i>Recursion limited</i>");
        } else {
            out.extend_from_slice(b"<ul>");
            for (name, item) in debug_values(value)? {
                out.extend_from_slice(b"<li>");
                out.extend_from_slice(&name);
                out.extend_from_slice(b": ");
                out.extend_from_slice(&dump_variable(&item, html, level + 1, levels)?);
                out.extend_from_slice(b"</li>");
            }
            out.extend_from_slice(b"</ul>");
        }
    }
    Ok(out)
}

impl ViewHelper for Debug {
    class!("DebugViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(
            Arg::new(
                "typeOnly",
                "boolean",
                "If true, debugs only the type of variables",
            )
            .default(false),
        )?;
        arguments.register(
            Arg::new(
                "levels",
                "integer",
                "Levels to render when rendering nested objects/arrays",
            )
            .default(5),
        )?;
        arguments.register(
            Arg::new(
                "html",
                "boolean",
                "Render HTML. If false, output is indented plaintext",
            )
            .default(false),
        )?;
        Ok(())
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn escape_children(&self) -> Option<bool> {
        Some(false)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let value = this.render_children()?;
        if matches!(this.argument("typeOnly"), Value::Bool(true)) {
            return Ok(Value::String(debug_type_label(&value).into_bytes()));
        }
        let html = this.argument("html").to_bool();
        let levels = php::to_int(&this.argument("levels"));
        Ok(Value::String(dump_variable(&value, html, 1, levels)?))
    }
}

thread_local! {
    static CONSTANTS: RefCell<HashMap<String, Value>> = RefCell::new(default_constants());
}

fn default_constants() -> HashMap<String, Value> {
    let entries: [(&str, Value); 26] = [
        ("PHP_EOL", "\n".into()),
        ("PHP_INT_MAX", i64::MAX.into()),
        ("PHP_INT_MIN", i64::MIN.into()),
        ("PHP_INT_SIZE", 8.into()),
        ("PHP_FLOAT_EPSILON", f64::EPSILON.into()),
        ("PHP_FLOAT_MAX", f64::MAX.into()),
        ("PHP_FLOAT_DIG", 15.into()),
        ("M_PI", std::f64::consts::PI.into()),
        ("M_E", std::f64::consts::E.into()),
        ("E_ALL", 32767.into()),
        ("E_ERROR", 1.into()),
        ("E_WARNING", 2.into()),
        ("E_NOTICE", 8.into()),
        ("E_DEPRECATED", 8192.into()),
        ("ENT_QUOTES", 3.into()),
        ("ENT_COMPAT", 2.into()),
        ("ENT_NOQUOTES", 0.into()),
        ("ENT_HTML5", 48.into()),
        ("JSON_HEX_TAG", 1.into()),
        ("JSON_PRETTY_PRINT", 128.into()),
        ("SORT_STRING", 2.into()),
        ("DIRECTORY_SEPARATOR", "/".into()),
        ("TRUE", true.into()),
        ("FALSE", false.into()),
        ("NULL", Value::Null),
        (
            "TYPO3Fluid\\Fluid\\ViewHelpers\\SlotViewHelper::DEFAULT_SLOT",
            "default".into(),
        ),
    ];
    entries
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect()
}

/// Registers a constant for `f:constant`, which reads PHP constants upstream.
pub fn register_constant(name: &str, value: Value) {
    CONSTANTS.with(|c| {
        c.borrow_mut()
            .insert(name.trim_start_matches('\\').to_owned(), value)
    });
}

/// `f:constant`.
#[derive(Default)]
pub struct Constant;

impl ViewHelper for Constant {
    class!("ConstantViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(Arg::new(
            "name",
            "string",
            "String representation of a PHP constant or enum",
        ))?;
        Ok(())
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let mut name = this.argument("name");
        if name.is_null() {
            name = this.render_children()?;
        }
        if name.is_null() {
            php::with(|w| {
                w.deprecated(
                    "constant(): Passing null to parameter #1 ($name) of type string is deprecated",
                )
            });
        }
        if matches!(name, Value::Array(_))
            || matches!(&name, Value::Object(o) if o.to_php_string().is_none())
        {
            return Err(Exception::new(
                "TypeError",
                format!(
                    "constant(): Argument #1 ($name) must be of type string, {} given",
                    php::debug_type(&name)
                ),
                0,
            ));
        }
        let name = String::from_utf8_lossy(&php::to_string(&name)?).into_owned();
        let lookup = name.trim_start_matches('\\');
        let upper = lookup.to_ascii_uppercase();
        let found = CONSTANTS.with(|c| {
            let constants = c.borrow();
            constants.get(lookup).cloned().or_else(|| {
                matches!(upper.as_str(), "TRUE" | "FALSE" | "NULL")
                    .then(|| constants.get(&upper).cloned())
                    .flatten()
            })
        });
        found.ok_or_else(|| Exception::new("Error", format!("Undefined constant \"{name}\""), 0))
    }
}
