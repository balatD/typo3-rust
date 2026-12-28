//! `ExecuteSchedulableCommandTask`: a console command as a task.

use typo3_console::{ErrorKind, Input, Output, parameters_to_string};
use typo3_extbase::command::{Command, CommandContext};
use typo3_extbase::{Registry, Result};
use typo3_fluid_typo3::php::get;
use typo3_php::{Array, Key, Value};

use crate::exception;
use crate::task::{Runner, Task, Tasks, list, set, text};

pub(crate) const CLASS: &str = "TYPO3\\CMS\\Scheduler\\Task\\ExecuteSchedulableCommandTask";

const LABELS: &str = "LLL:EXT:scheduler/Resources/Private/Language/locallang.xlf:";

/// `sprintf()` with one argument.
fn labelled(tasks: &Tasks, label: &str, argument: &str) -> String {
    tasks
        .label(&format!("{LABELS}{label}"))
        .replacen("%s", argument, 1)
}

fn array<'a>(parameters: &'a Array, name: &str) -> Option<&'a Array> {
    match get(parameters, name) {
        Some(Value::Array(array)) => Some(array),
        _ => None,
    }
}

/// Not one with `#[AsNonSchedulableCommand]`, which TYPO3 only keeps out of the types: it runs a task
/// whose parameters name one.
pub(crate) fn find<'r>(registry: &'r Registry, name: &str) -> Option<&'r Command> {
    let command = registry.commands().get(name);
    command.filter(|command| command.is_schedulable)
}

fn command<'t>(task: &Task, tasks: &'t Tasks) -> Option<&'t Command> {
    find(tasks.registry, &task.task_type)
}

/// `setTaskParameters()`: only arguments and options the command has.
pub(crate) fn set_parameters(task: &mut Task, given: &Array, tasks: &Tasks) {
    if let Some(identifier) = set(given, "commandIdentifier") {
        task.task_type = text(Some(identifier));
    }
    let mut arguments = Array::new();
    let mut options = Array::new();
    let mut values = Array::new();
    if let Some(command) = command(task, tasks) {
        for (name, value) in array(given, "arguments").into_iter().flat_map(Array::iter) {
            let Some(argument) = command
                .definition
                .find_argument(&text(Some(&name.to_value())))
            else {
                continue;
            };
            let is_list = argument.is_array && matches!(value, Value::String(_));
            let value = match is_list {
                true => list(value, true).into(),
                false => value.clone(),
            };
            arguments.insert(name.clone(), value);
        }
        if let Some(given_options) = array(given, "options") {
            let given_values = array(given, "optionValues");
            for option in &command.definition.options {
                let name = option.name.as_str();
                let is_enabled = get(given_options, name).is_some_and(Value::to_bool);
                options.insert(name, is_enabled);
                let value = if option.accepts_value() || option.is_array {
                    let value = given_values.and_then(|values| set(values, name));
                    match value.unwrap_or(&option.default) {
                        value @ Value::String(_) if option.is_array => list(value, false).into(),
                        value => value.clone(),
                    }
                } else {
                    is_enabled.into()
                };
                values.insert(name, value);
            }
        }
    } else {
        task.runner = Runner::Missing;
    }
    let mut parameters = Array::new();
    parameters.insert("commandIdentifier", task.task_type.as_str());
    parameters.insert("arguments", arguments);
    parameters.insert("options", options);
    parameters.insert("optionValues", values);
    task.parameters = parameters;
}

/// `getParameters()`: the input of the command.
fn input(task: &Task, for_display: bool) -> Array {
    let mut input = array(&task.parameters, "arguments")
        .cloned()
        .unwrap_or_default();
    let values = array(&task.parameters, "optionValues");
    for (name, is_enabled) in array(&task.parameters, "options")
        .into_iter()
        .flat_map(Array::iter)
    {
        if !is_enabled.to_bool() {
            continue;
        }
        let value = values.and_then(|values| values.get(name)).cloned();
        let value = match value.unwrap_or(Value::Null) {
            Value::Bool(true) if for_display => "".into(),
            value => value,
        };
        let name = format!("--{}", text(Some(&name.to_value())));
        input.insert(Key::from(name.as_str()), value);
    }
    input
}

/// `getAdditionalInformation()`.
pub(crate) fn additional_information(task: &Task, tasks: &Tasks) -> Result<String> {
    let identifier = &task.task_type;
    let Some(command) = command(task, tasks) else {
        return Ok(task.missing());
    };
    let parameters = input(task, true);
    if let Err(error) = Input::from_parameters(&parameters, command.definition.clone()) {
        let label = match error.kind {
            ErrorKind::InvalidOption => "msg.errorParsingOptions",
            _ => "msg.errorParsingArguments",
        };
        let message = labelled(tasks, label, &error.message);
        return Ok(format!("{identifier}\n{message}"));
    }
    let arguments = parameters_to_string(&parameters);
    Ok(match arguments.is_empty() {
        true => String::new(),
        false => format!("{identifier} {arguments}"),
    })
}

/// `validateTaskParameters()`: the messages about what is missing.
pub(crate) fn validate(task: &Task, data: &Array, tasks: &Tasks) -> Vec<String> {
    let mut messages = Vec::new();
    let (arguments, options) = (array(data, "arguments"), array(data, "options"));
    let Some(command) = command(task, tasks) else {
        return messages;
    };
    if arguments.is_none() && options.is_none() {
        return messages;
    }
    let is_blank = |value: &Value| typo3_fluid_typo3::php::php_trim(&text(Some(value))).is_empty();
    let missing = |name: &str| labelled(tasks, "msg.mandatoryArgumentMissing", name);
    for argument in command
        .definition
        .arguments
        .iter()
        .filter(|one| one.is_required)
    {
        let value = arguments.and_then(|arguments| get(arguments, &argument.name));
        if value.is_some_and(is_blank) {
            messages.push(missing(&argument.name));
        }
    }
    for option in &command.definition.options {
        let is_enabled = options.and_then(|options| get(options, &option.name));
        if !is_enabled.is_some_and(Value::to_bool) || !option.is_value_required() {
            continue;
        }
        let values = array(data, "optionValues").and_then(|values| set(values, &option.name));
        let value = values.unwrap_or(&option.default);
        let blank = match option.is_array {
            true => list(value, false)
                .values()
                .filter(|value| is_blank(value))
                .count(),
            false => usize::from(is_blank(value)),
        };
        messages.extend(std::iter::repeat_n(missing(&option.name), blank));
    }
    messages
}

/// `execute()`: the command without output.
pub(crate) fn execute(task: &Task, context: &CommandContext) -> Result<bool> {
    let registry = context.extbase.registry().clone();
    let Some(command) = find(&registry, &task.task_type) else {
        return Err(crate::task::not_implemented(task));
    };
    let mut input = match Input::from_parameters(&input(task, false), command.definition.clone()) {
        Ok(input) => input,
        Err(error) => return exception(error.class(), 0, &error.message),
    };
    input.is_interactive = false;
    Ok((command.run)(context, &mut input, &Output::null())? == 0)
}
