//! `SchedulerTaskPersistenceValidator`: checks every task before the DataHandler saves it.

use typo3_datahandler::log::{action, error};
use typo3_datahandler::php::can_be_interpreted_as_integer;
use typo3_datahandler::{DataHandlerHook, Error as DataHandlerError, HookContext};
use typo3_extbase::{Error, Registry};
use typo3_fluid_typo3::php::{compare, json_to_value, php_trim, to_int};
use typo3_php::array::array_merge;
use typo3_php::standard::array_replace_recursive;
use typo3_php::{Array, Value};

use crate::TABLE;
use crate::command_task;
use crate::cron::normalize;
use crate::task::{Runner, Task, Tasks, running_type, set, text};

pub(crate) struct PersistenceValidator;

/// What `$dataHandler->log()` gets.
struct Message {
    text: String,
    arguments: Array,
    level: i64,
    page: i64,
}

fn labelled(tasks: &Tasks, label: &str) -> Message {
    let file = "LLL:EXT:scheduler/Resources/Private/Language/locallang.xlf";
    Message {
        text: tasks.label(&format!("{file}:{label}")),
        arguments: Array::new(),
        level: error::USER_ERROR,
        page: 0,
    }
}

fn data_handler_error(error: Error) -> DataHandlerError {
    match error {
        Error::Exception(exception) => {
            DataHandlerError::exception(&exception.class, exception.code, exception.message)
        }
        Error::Unsupported(what) => DataHandlerError::unsupported(what),
    }
}

fn with_tasks<T>(
    context: &HookContext,
    run: impl FnOnce(&Tasks) -> T,
) -> Result<T, DataHandlerError> {
    let registry = context.instance.registry.clone();
    let registry = registry.and_then(|registry| registry.downcast::<Registry>().ok());
    let Some(registry) = registry else {
        return Err(DataHandlerError::unsupported("tasks without the registry"));
    };
    let label = |reference: &str| context.label(reference);
    Ok(run(&Tasks::new(
        context.connection,
        context.tca,
        &registry,
        set(&context.instance.options, "scheduler"),
        context.exec_time,
        &label,
    )))
}

impl DataHandlerHook for PersistenceValidator {
    /// The class of the original needs the scheduler, which cleans up when it is created: at every change
    /// of any record.
    fn before_datamap(&self, context: &mut HookContext) -> Result<(), DataHandlerError> {
        let extensions = &context.instance.extensions;
        with_tasks(context, |tasks| tasks.forget_dead_executions(extensions))?
            .map_err(data_handler_error)
    }

    fn pre_process_field_array(
        &self,
        fields: &mut Array,
        table: &str,
        id: &Value,
        context: &mut HookContext,
    ) -> Result<bool, DataHandlerError> {
        if table != TABLE {
            return Ok(true);
        }
        let mut messages = Vec::new();
        let result = with_tasks(context, |tasks| process(fields, id, tasks, &mut messages))?;
        let uid = to_int(id).abs();
        let action = match can_be_interpreted_as_integer(id) {
            true => action::UPDATE,
            false => action::INSERT,
        };
        for message in messages {
            let Message {
                text,
                arguments,
                level,
                page,
            } = message;
            context.log(TABLE, uid, action, level, &text, arguments, page);
        }
        result.map_err(data_handler_error)
    }
}

/// Whether the record is saved.
fn process(
    fields: &mut Array,
    id: &Value,
    tasks: &Tasks,
    messages: &mut Vec<Message>,
) -> typo3_extbase::Result<bool> {
    let is_new = !can_be_interpreted_as_integer(id);
    let given_type = set(fields, "tasktype").cloned();
    let mut has_new_type = true;
    let mut task_type = text(given_type.as_ref());
    let mut task = if is_new {
        let task = match tasks.create(&task_type) {
            Ok(task) if task.is_implemented() => task,
            result => {
                let text = match result {
                    Ok(task) => format!("The task is {}", task.missing()),
                    Err(_) => format!(
                        "Task can not be further processed since task type {task_type} is not valid"
                    ),
                };
                messages.push(Message {
                    text,
                    arguments: Array::new(),
                    level: error::WARNING,
                    page: -1,
                });
                return Ok(false);
            }
        };
        task
    } else {
        // `updateExecution()`
        let is_execution = ["nextexecution", "disable", "execution_details"]
            .iter()
            .all(|name| set(fields, name).is_some());
        if fields.len() == 3 && is_execution {
            return Ok(true);
        }
        let record = tasks.find_record(to_int(id))?.unwrap_or_default();
        let known_type = set(&record, "tasktype");
        has_new_type = match (&given_type, known_type) {
            (Some(given), Some(known)) => !typo3_php::compare::identical(given, known),
            (given, known) => given.is_some() || known.is_some(),
        };
        if given_type.is_none() {
            task_type = text(known_type);
        }
        if set(&record, "serialized_executions").is_some_and(Value::to_bool) {
            messages.push(labelled(tasks, "msg.maynotEditRunningTask"));
        }
        tasks.find(to_int(id))?
    };
    let data = decode(fields);
    if !is_valid(&data, &task, tasks, messages)? {
        return Ok(false);
    }
    tasks.set_data(&mut task, &data)?;
    let record = tasks.fields_for_record(&mut task);
    *fields = array_replace_recursive(fields, &record);
    if is_new {
        fields.insert("pid", 0);
    } else if has_new_type {
        fields.insert("parameters", Array::new());
        fields.insert("tasktype", task_type.as_str());
    }
    Ok(true)
}

/// `decodeValues()`: the values in the JSON of two fields beside the fields themselves, which win.
fn decode(fields: &Array) -> Array {
    let mut fields = fields.clone();
    for name in ["execution_details", "parameters"] {
        let mut value = set(&fields, name).cloned().unwrap_or(Value::Null);
        if let Value::String(text) = &value
            && !text.is_empty()
            && let Ok(decoded) = serde_json::from_slice(text)
        {
            value = json_to_value(&decoded);
            fields.insert(name, value.clone());
        }
        if let Value::Array(values) = &value
            && !values.is_empty()
        {
            fields = array_merge(&[values, &fields]);
        }
    }
    fields
}

/// `isSubmittedTaskDataValid()`.
fn is_valid(
    data: &Array,
    task: &Task,
    tasks: &Tasks,
    messages: &mut Vec<Message>,
) -> typo3_extbase::Result<bool> {
    let known = messages.len();
    let mut refuse = |label: &str| messages.push(labelled(tasks, label));
    let running_type = running_type(data);
    let is_recurring = running_type == 2;
    if !matches!(running_type, 1 | 2) {
        refuse("msg.invalidRunningType");
    }
    let zero = Value::Int(0);
    let mut start = set(data, "start").unwrap_or(&zero).clone();
    let mut end = set(data, "end").unwrap_or(&zero).clone();
    if !start.to_bool() {
        refuse("msg.noStartDate");
    } else if let Some(timestamp) = tasks.timestamp(Some(&start)) {
        start = timestamp.into();
    } else {
        refuse("msg.invalidStartDate");
    }
    if is_recurring && end.to_bool() {
        match tasks.timestamp(Some(&end)) {
            Some(timestamp) => end = timestamp.into(),
            // As in PHP, not a message of its own
            None => refuse("msg.invalidStartDate"),
        }
    }
    if is_recurring && compare(&end, &zero) > 0 && compare(&end, &start) < 0 {
        refuse("msg.endDateSmallerThanStartDate");
    }
    if is_recurring {
        let frequency = set(data, "frequency").or_else(|| set(data, "cronCmd"));
        let frequency = text(frequency);
        let frequency = php_trim(&frequency);
        if matches!(frequency, "" | "0") {
            refuse("msg.noFrequency");
        } else if typo3_php::php::is_numeric(frequency.as_bytes()).is_none()
            && let Err(error) = normalize(frequency)
        {
            let mut message = labelled(tasks, "msg.frequencyError");
            message
                .arguments
                .push(crate::scheduler::message(&error).as_str());
            message.arguments.push(error.code());
            messages.push(message);
        }
    }
    let provider = tasks.type_of(&task.task_type).map(|known| &known.provider);
    if let Some(provider) = provider.filter(|provider| !provider.is_empty()) {
        return Err(Error::unsupported(format!(
            "the additional fields of {provider}"
        )));
    }
    if messages.len() > known {
        return Ok(false);
    }
    if matches!(task.runner, Runner::Command) {
        messages.extend(
            command_task::validate(task, data, tasks)
                .into_iter()
                .map(|text| Message {
                    text,
                    arguments: Array::new(),
                    level: error::USER_ERROR,
                    page: -1,
                }),
        );
    }
    Ok(messages.len() == known)
}
