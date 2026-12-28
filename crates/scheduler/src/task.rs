//! `AbstractTask`, `TaskService` and `TaskSerializer`: the types of tasks and a task of the table
//! `tx_scheduler_task`.

use std::rc::Rc;
use std::time::Instant;

use indexmap::IndexMap;
use typo3_backend_utility::TcaSchema;
use typo3_core::Tca;
use typo3_database::Connection;
use typo3_extbase::command::CommandContext;
use typo3_extbase::{Error, Extbase, Registry, Result};
use typo3_fluid_typo3::php::{get, json_to_value, to_int, trim_explode, value_to_string};
use typo3_php::sort::compare_keys;
use typo3_php::{Array, Key, Value};

use crate::command_task;
use crate::execution::Execution;
use crate::{TABLE, exception, invalid_task, strtotime};

/// A class of tasks. An extension brings it with `Extension::provide(TaskDefinition::new(…))` and
/// registers the type in the TCA of `tx_scheduler_task`, as in PHP.
pub trait TaskClass {
    /// `setTaskParameters()` and then `getTaskParameters()`: the values as the record has them.
    /// `current` are those before, for a new task what this returns for nothing at all.
    fn parameters(&self, current: &Array, given: &Array) -> Array;

    /// `getAdditionalInformation()`.
    fn additional_information(&self, parameters: &Array, tasks: &Tasks) -> Result<String> {
        let _ = (parameters, tasks);
        Ok(String::new())
    }

    /// `ProgressProviderInterface::getProgress()` in percent.
    fn progress(&self, parameters: &Array, tasks: &Tasks) -> Result<Option<f64>> {
        let _ = (parameters, tasks);
        Ok(None)
    }

    /// `execute()`: whether the task was successful.
    fn execute(&self, task: &Task, context: &CommandContext) -> Result<bool>;
}

/// A task class with its PHP name.
#[derive(Clone)]
pub struct TaskDefinition {
    pub class: String,
    pub task: Rc<dyn TaskClass>,
}

impl TaskDefinition {
    pub fn new(class: &str, task: impl TaskClass + 'static) -> Self {
        Self {
            class: class.trim_start_matches('\\').to_string(),
            task: Rc::new(task),
        }
    }
}

/// Provided by tests: `time()` is the time of the request, and `sleep()` ends with an error once it was
/// called this often.
pub struct FrozenClock {
    pub naps: std::cell::Cell<usize>,
}

/// What a task runs.
#[derive(Clone)]
pub(crate) enum Runner {
    Class(Rc<dyn TaskClass>),
    /// `ExecuteSchedulableCommandTask`.
    Command,
    /// The class, or the command, has no Rust implementation. The task is shown, never run.
    Missing,
}

/// `AbstractTask`.
#[derive(Clone)]
pub struct Task {
    pub uid: i64,
    /// `getTaskType()`, for commands `commandIdentifier`.
    pub task_type: String,
    pub class: String,
    pub is_disabled: bool,
    pub runs_on_next_cron_job: bool,
    pub execution: Execution,
    pub execution_time: i64,
    pub description: String,
    pub group: i64,
    pub parameters: Array,
    pub(crate) runner: Runner,
}

impl Task {
    /// Whether the port can run the task.
    pub fn is_implemented(&self) -> bool {
        !matches!(self.runner, Runner::Missing)
    }

    /// `setTaskParameters()`.
    pub(crate) fn set_parameters(&mut self, given: &Array, tasks: &Tasks) {
        match &self.runner {
            Runner::Class(class) => self.parameters = class.parameters(&self.parameters, given),
            Runner::Command => command_task::set_parameters(self, given, tasks),
            // Everything stays as it is in the record
            Runner::Missing => self.parameters = replace(&self.parameters, given),
        }
    }

    pub fn additional_information(&self, tasks: &Tasks) -> Result<String> {
        match &self.runner {
            Runner::Class(class) => class.additional_information(&self.parameters, tasks),
            Runner::Command => command_task::additional_information(self, tasks),
            Runner::Missing => Ok(self.missing()),
        }
    }

    pub(crate) fn missing(&self) -> String {
        if self.class == command_task::CLASS {
            let command = &self.task_type;
            return format!(
                "not run: the command {command} has no Rust implementation or is not for tasks"
            );
        }
        format!(
            "not run: the class {} has no Rust implementation",
            self.class
        )
    }
}

/// `array_replace()`.
fn replace(array: &Array, replacements: &Array) -> Array {
    let mut array = array.clone();
    for (key, value) in replacements.iter() {
        array.insert(key.clone(), value.clone());
    }
    array
}

/// What `getAllTaskTypes()` knows of a type.
#[derive(Debug, Clone)]
pub struct TaskType {
    pub class: String,
    pub task_type: String,
    pub category: String,
    pub icon: String,
    pub icon_overlay: String,
    pub title: String,
    pub description: String,
    /// `AdditionalFieldProviderInterface`, deprecated and not ported.
    pub provider: String,
    /// Registered in the TCA, not in `SC_OPTIONS`.
    pub is_native: bool,
    /// The columns of the table with parameters of the task.
    pub additional_fields: Vec<String>,
}

impl TaskType {
    pub fn full_title(&self) -> String {
        format!("{} [{}]", self.title, self.category)
    }
}

/// `TaskService` with `TaskSerializer`, and `SchedulerTaskRepository` in [`crate::repository`].
pub struct Tasks<'t> {
    pub connection: &'t Connection,
    pub tca: &'t Tca,
    pub registry: &'t Registry,
    /// `$GLOBALS['EXEC_TIME']`.
    pub exec_time: i64,
    started: Instant,
    label: &'t dyn Fn(&str) -> String,
    types: IndexMap<String, TaskType>,
}

const DEFAULT_FIELDS: [&str; 11] = [
    "tasktype",
    "task_group",
    "description",
    "parameters",
    "execution_details",
    "nextexecution",
    "lastexecution_context",
    "lastexecution_time",
    "lastexecution_failure",
    "disable",
    "priority",
];

pub(crate) fn text(value: Option<&Value>) -> String {
    let text = value.map(|value| value_to_string(value).unwrap_or_default());
    text.unwrap_or_default()
}

pub(crate) fn is_set(array: &Array, key: &str) -> bool {
    get(array, key).is_some_and(|value| !value.is_null())
}

/// `$array[$key] ?? null`.
pub(crate) fn set<'a>(array: &'a Array, key: &str) -> Option<&'a Value> {
    get(array, key).filter(|value| !value.is_null())
}

fn json(value: Option<&Value>) -> Option<Value> {
    let decoded = serde_json::from_str(&text(value)).ok()?;
    Some(json_to_value(&decoded)).filter(|value| !value.is_null())
}

impl<'t> Tasks<'t> {
    /// `options` is `SC_OPTIONS/scheduler`, `label` is `$GLOBALS['LANG']->sL()`.
    pub fn new(
        connection: &'t Connection,
        tca: &'t Tca,
        registry: &'t Registry,
        options: Option<&Value>,
        exec_time: i64,
        label: &'t dyn Fn(&str) -> String,
    ) -> Self {
        let mut tasks = Self {
            connection,
            tca,
            registry,
            exec_time,
            started: Instant::now(),
            label,
            types: IndexMap::new(),
        };
        if let Some(Value::Array(options)) = options
            && let Some(Value::Array(registered)) = get(options, "tasks")
        {
            tasks.add_registered_types(registered);
        }
        tasks.add_native_types();
        let key = |name: &String| Key::from(name.as_str());
        tasks
            .types
            .sort_by(|a, _, b, _| compare_keys(&key(a), &key(b)).cmp(&0));
        tasks
    }

    fn add_registered_types(&mut self, registered: &Array) {
        for (class, registration) in registered.iter() {
            let class = text(Some(&class.to_value()));
            let Value::Array(registration) = registration else {
                continue;
            };
            let value = |name: &str| text(set(registration, name));
            let label = |name: &str| (self.label)(&value(name));
            let task_type = TaskType {
                class: class.clone(),
                task_type: class.clone(),
                category: value("extension"),
                icon: value("icon"),
                icon_overlay: String::new(),
                title: label("title"),
                description: label("description"),
                provider: value("additionalFields"),
                is_native: false,
                additional_fields: Vec::new(),
            };
            self.types.insert(class, task_type);
        }
    }

    fn add_native_types(&mut self) {
        let Some(schema) = TcaSchema::get(self.tca, TABLE) else {
            return;
        };
        let items = schema
            .field("tasktype")
            .and_then(|field| field.config("items"));
        let Some(Value::Array(items)) = items else {
            return;
        };
        for item in items.values() {
            let Value::Array(item) = item else {
                continue;
            };
            let value = |name: &str| text(set(item, name));
            let task_type = value("value");
            if task_type == "div" {
                continue;
            }
            let mut class = task_type.clone();
            let mut additional_fields = Vec::new();
            if let Some(sub_schema) = schema.sub_schema(&task_type) {
                if let Some(Value::Array(options)) = sub_schema.ctrl("taskOptions")
                    && let Some(name) = get(options, "className").filter(|name| name.to_bool())
                {
                    class = text(Some(name));
                }
                let fields = sub_schema.fields().iter();
                let additional = fields.filter(|field| {
                    !DEFAULT_FIELDS.contains(&field.name.as_str()) && !field.is_type("none")
                });
                additional_fields = additional.map(|field| field.name.clone()).collect();
            }
            let entry = TaskType {
                class,
                task_type: task_type.clone(),
                category: value("group"),
                icon: value("icon"),
                icon_overlay: value("iconOverlay"),
                title: (self.label)(&value("label")),
                description: (self.label)(&value("description")),
                provider: String::new(),
                is_native: true,
                additional_fields,
            };
            self.types.insert(task_type, entry);
        }
    }

    /// `getAllTaskTypes()`.
    pub fn types(&self) -> impl Iterator<Item = &TaskType> {
        self.types.values()
    }

    /// `getTaskDetailsFromTaskType()`.
    pub fn type_of(&self, task_type: &str) -> Option<&TaskType> {
        let by_class = || self.types.values().find(|known| known.class == task_type);
        self.types.get(task_type).or_else(by_class)
    }

    /// `getTaskDetailsFromTask()`.
    pub fn type_of_task(&self, task: &Task) -> Option<&TaskType> {
        let known = self.types.get(&task.task_type);
        known.or_else(|| self.type_of(&task.class))
    }

    pub fn label(&self, reference: &str) -> String {
        (self.label)(reference)
    }

    /// `time()`.
    pub fn time(&self) -> i64 {
        match self.registry.provided::<FrozenClock>().next() {
            Some(_) => self.exec_time,
            None => self.exec_time + self.started.elapsed().as_secs() as i64,
        }
    }

    fn new_task(&self, task_type: &str, information: &TaskType) -> Task {
        let class = information.class.as_str();
        let runner = if class == command_task::CLASS {
            let command = command_task::find(self.registry, task_type);
            command.map_or(Runner::Missing, |_| Runner::Command)
        } else {
            let mut definitions = self.registry.provided::<TaskDefinition>();
            match definitions.find(|one| one.class.eq_ignore_ascii_case(class)) {
                Some(definition) => Runner::Class(definition.task.clone()),
                None => Runner::Missing,
            }
        };
        let mut task = Task {
            uid: 0,
            task_type: match class == command_task::CLASS {
                true => task_type.to_string(),
                false => class.to_string(),
            },
            class: class.to_string(),
            is_disabled: false,
            runs_on_next_cron_job: false,
            execution: Execution::default(),
            execution_time: 0,
            description: String::new(),
            group: 0,
            parameters: Array::new(),
            runner,
        };
        task.set_parameters(&Array::new(), self);
        task
    }

    /// `createNewTask()`.
    pub fn create(&self, task_type: &str) -> Result<Task> {
        match self.type_of(task_type) {
            Some(information) => Ok(self.new_task(task_type, information)),
            None => invalid_task(
                1758885935,
                &format!("Can not create task for unknown type {task_type}."),
            ),
        }
    }

    /// `TaskSerializer::deserialize()`.
    pub fn deserialize(&self, row: &Array) -> Result<Task> {
        let value = |name: &str| set(row, name);
        let int = |name: &str| value(name).map_or(0, to_int);
        let task_type = value("tasktype").filter(|name| name.to_bool());
        let Some(task_type) = task_type.map(|name| text(Some(name))) else {
            let message = format!("No task type given for task ID : {}", int("uid"));
            return invalid_task(1740514192, &message);
        };
        let Some(information) = self.type_of(&task_type) else {
            let message = format!("Task type {task_type} not found. Probably not registered?");
            return invalid_task(1742584362, &message);
        };
        let mut task = self.new_task(&task_type, information);
        task.uid = int("uid");
        let mut parameters = match json(value("parameters")) {
            Some(Value::Array(parameters)) => parameters,
            _ => Array::new(),
        };
        if information.is_native {
            for field in &information.additional_fields {
                if !is_set(&parameters, field) {
                    let column = value(field).cloned().unwrap_or(Value::Null);
                    parameters.insert(field.as_str(), column);
                }
            }
        }
        task.set_parameters(&parameters, self);
        task.description = text(value("description"));
        task.execution_time = int("nextexecution");
        task.group = int("task_group");
        task.is_disabled = value("disable").is_some_and(Value::to_bool);
        match json(value("execution_details")) {
            Some(Value::Array(details)) => task.execution = Execution::from_details(&details),
            Some(_) => {
                return exception(
                    "TypeError",
                    0,
                    "The execution details of a task are no array",
                );
            }
            None => {}
        }
        Ok(task)
    }

    /// `getFieldsForRecord()`. Computes the next execution, too; without one the task is disabled.
    pub fn fields_for_record(&self, task: &mut Task) -> Array {
        let zone = typo3_php::datetime::default_timezone();
        let next = match task.runs_on_next_cron_job {
            true => Ok(self.time()),
            false => task.execution.next(self.time(), zone),
        };
        let time = match next {
            Ok(time) => {
                task.execution_time = time;
                time
            }
            Err(_) => {
                task.is_disabled = true;
                0
            }
        };
        let mut fields = Array::new();
        fields.insert("nextexecution", time);
        fields.insert("disable", i64::from(task.is_disabled));
        fields.insert("description", task.description.as_str());
        fields.insert("task_group", task.group);
        fields.insert("tasktype", task.task_type.as_str());
        fields.insert("execution_details", task.execution.to_array());
        let mut parameters = task.parameters.clone();
        if let Some(information) = self.type_of_task(task).filter(|known| known.is_native) {
            for field in &information.additional_fields {
                if let Some(value) = parameters.remove(&Key::from(field.as_str())) {
                    fields.insert(field.as_str(), value);
                }
            }
        }
        fields.insert("parameters", parameters);
        fields
    }

    /// `setTaskDataFromRequest()`.
    pub fn set_data(&self, task: &mut Task, data: &Array) -> Result<()> {
        let (frequency, is_recurring) = frequency(data);
        let start = self.timestamp(set(data, "start"));
        let Some(start) = start else {
            return exception(crate::INVALID_DATE, 1746744540, "Invalid date");
        };
        task.execution = if is_recurring {
            let end = set(data, "end").filter(|end| end.to_bool());
            let Some(end) = end.map_or(Some(0), |end| self.timestamp(Some(end))) else {
                return exception(crate::INVALID_DATE, 1746744540, "Invalid date");
            };
            let is_interval = typo3_php::php::is_numeric(frequency.as_bytes()).is_some();
            let (interval, cron) = match is_interval {
                true => (to_int(&frequency.as_str().into()), ""),
                false => (0, frequency.as_str()),
            };
            let multiple = set(data, "multiple").is_some_and(Value::to_bool);
            Execution::recurring(start, interval, end, multiple, cron)
        } else {
            Execution::single(start)
        };
        task.is_disabled = set(data, "disable").is_some_and(Value::to_bool);
        task.description = text(set(data, "description"));
        let group = text(set(data, "task_group"));
        let group = group
            .strip_prefix("tx_scheduler_task_group_")
            .unwrap_or(&group);
        task.group = to_int(&group.into());
        let mut parameters = match get(data, "parameters") {
            Some(Value::Array(parameters)) => parameters.clone(),
            _ => Array::new(),
        };
        if let Some(information) = self.type_of_task(task) {
            for field in &information.additional_fields {
                if let Some(value) = get(data, field) {
                    parameters.insert(field.as_str(), value.clone());
                }
            }
        }
        let parameters = replace(&task.parameters, &parameters);
        task.set_parameters(&parameters, self);
        Ok(())
    }

    /// `getTimestampFromDateString()`, `None` for what is no date.
    pub(crate) fn timestamp(&self, value: Option<&Value>) -> Option<i64> {
        let value = match value {
            Some(Value::Array(_) | Value::Object(_)) => return None,
            value => text(value),
        };
        if value.is_empty() {
            return Some(0);
        }
        if typo3_datahandler::php::can_be_interpreted_as_integer(&value.as_str().into()) {
            return Some(to_int(&value.as_str().into()));
        }
        strtotime(&value, self.time())
    }
}

/// `$frequency` and whether `$runningType` is not that of a single execution.
fn frequency(data: &Array) -> (String, bool) {
    let frequency = set(data, "frequency").or_else(|| set(data, "cronCmd"));
    (text(frequency), running_type(data) != 1)
}

/// `$runningType`: 1 for a single, 2 for a recurring execution.
pub(crate) fn running_type(data: &Array) -> i64 {
    let frequency = set(data, "frequency").or_else(|| set(data, "cronCmd"));
    match set(data, "runningType") {
        Some(running_type) => to_int(running_type),
        None if frequency.is_some_and(Value::to_bool) => 2,
        None => 1,
    }
}

/// `GeneralUtility::trimExplode()` of a value that is not a list already.
pub(crate) fn list(value: &Value, remove_empty: bool) -> Array {
    match value {
        Value::Array(values) => values.clone(),
        value => {
            let parts = trim_explode(",", &text(Some(value)), remove_empty);
            parts
                .into_iter()
                .map(|part| Value::from(part.as_str()))
                .fold(Array::new(), |mut list, part| {
                    list.push(part);
                    list
                })
        }
    }
}

/// The part `SC_OPTIONS/scheduler` of the configuration of an instance.
pub(crate) fn options(extbase: &Extbase) -> Option<Value> {
    let configuration = extbase.services().configuration_variables();
    match get(&configuration, "SC_OPTIONS")? {
        Value::Array(options) => get(options, "scheduler").cloned(),
        _ => None,
    }
}

/// The error for a task that cannot run.
pub(crate) fn not_implemented(task: &Task) -> Error {
    Error::unsupported(format!(
        "the task #{} ({}) is {}; it stays as it is",
        task.uid,
        task.task_type,
        task.missing()
    ))
}
