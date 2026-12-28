//! `SchedulerTaskRepository`: the tasks in the database.

use indexmap::IndexMap;
use typo3_authentication::user::row_to_array;
use typo3_backend_utility::TcaSchema;
use typo3_database::{Order, QueryBuilder, Restriction, Restrictions, Row, Value as DbValue};
use typo3_extbase::mvc::ModuleHost;
use typo3_extbase::{Error, Result};
use typo3_fluid_typo3::php::{get, to_int};
use typo3_php::format::{FormatArguments, sprintf};
use typo3_php::serialize::{serialize, unserialize};
use typo3_php::{Array, Key, Value, Warnings};

use crate::task::{Runner, Task, Tasks, set, text};
use crate::{TABLE, exception};

const NO_TASK: &str = "Could not unserialize task";

/// `ContextualFeedbackSeverity` of a [`TaskStatus`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Notice,
    Info,
    Warning,
    Error,
}

/// `TaskStatus`; label and message are references of labels.
#[derive(Debug, Clone)]
pub struct TaskStatus {
    pub kind: &'static str,
    pub severity: Severity,
    pub state: &'static str,
    pub label: &'static str,
    pub message: &'static str,
    pub arguments: Vec<String>,
}

impl TaskStatus {
    fn new(
        kind: &'static str,
        severity: Severity,
        state: &'static str,
        label: &'static str,
    ) -> Self {
        Self {
            kind,
            severity,
            state,
            label,
            message: "",
            arguments: Vec::new(),
        }
    }

    /// The message with its arguments.
    pub fn report(&self, label: &dyn Fn(&str) -> String) -> Result<String> {
        let arguments: Vec<Value> = self
            .arguments
            .iter()
            .map(|argument| argument.as_str().into())
            .collect();
        let text = sprintf(
            label(self.message).as_bytes(),
            &arguments,
            FormatArguments::Array,
            &mut Warnings(&mut Vec::new()),
        )?;
        Ok(String::from_utf8_lossy(&text).into_owned())
    }
}

/// A task of [`GroupedTasks`].
#[derive(Debug, Clone, Default)]
pub struct TaskData {
    pub uid: i64,
    pub task_type: String,
    pub last_execution_time: i64,
    pub last_execution_context: String,
    pub description: String,
    /// Why the task is among the [`GroupedTasks::invalid`] ones.
    pub error_message: String,
    pub full_title: String,
    pub additional_information: String,
    /// Whether the port can run the task.
    pub is_implemented: bool,
    pub progress: Option<f64>,
    pub is_disabled: bool,
    pub is_running: bool,
    pub next_execution: i64,
    pub is_recurring: bool,
    /// The cron expression or the interval in seconds.
    pub frequency: String,
    pub is_parallel: bool,
    pub priority: i64,
    /// The label of the priority, or its number.
    pub priority_label: String,
    pub has_failed: bool,
    pub failure_code: String,
    pub failure_message: String,
    pub statuses: Vec<TaskStatus>,
}

/// A group with its tasks, 0 for those without a group.
#[derive(Debug, Clone, Default)]
pub struct TaskGroup {
    pub uid: Option<i64>,
    pub name: Option<String>,
    pub description: String,
    pub color: String,
    pub is_hidden: bool,
    pub tasks: Vec<TaskData>,
}

/// `getGroupedTasks()`.
#[derive(Debug, Clone, Default)]
pub struct GroupedTasks {
    pub groups: IndexMap<i64, TaskGroup>,
    pub invalid: Vec<TaskData>,
}

fn is_empty(value: &DbValue) -> bool {
    matches!(value.as_string().as_str(), "" | "0")
}

/// The running executions: their start by their number.
fn executions(value: &DbValue) -> Result<Array> {
    if value.as_string().is_empty() {
        return Ok(Array::new());
    }
    match unserialize(value.as_string().as_bytes()) {
        Some(Value::Array(executions)) => Ok(executions),
        _ => exception("TypeError", 0, "The executions of a task are no array"),
    }
}

impl Tasks<'_> {
    fn query(&self, restrictions: Vec<Restriction>) -> QueryBuilder<'_> {
        let restrictions = Restrictions {
            restrictions,
            ..Restrictions::default()
        };
        QueryBuilder::new(self.connection, self.tca, restrictions)
    }

    /// `BackendUtility::getRecord()`.
    fn row(&self, uid: i64) -> Result<Option<Row>> {
        if uid <= 0 {
            return Ok(None);
        }
        let mut query = self.query(vec![Restriction::Deleted]);
        query.select(&["*"]).from(TABLE, None);
        let uid = query.create_named_parameter(uid);
        let condition = query.expr().eq("uid", &uid);
        query.and_where(condition);
        Ok(query.fetch_one()?)
    }

    /// `findRecordByUid()`.
    pub fn find_record(&self, uid: i64) -> Result<Option<Array>> {
        Ok(self.row(uid)?.map(|row| row_to_array(&row)))
    }

    /// `findByUid()`. A task that cannot be read is disabled.
    pub fn find(&self, uid: i64) -> Result<Task> {
        match self.find_record(uid)? {
            Some(row) => self.valid_task(&row),
            None => exception(
                "OutOfBoundsException",
                1422044826,
                &format!("No task with id {uid} found"),
            ),
        }
    }

    /// `createValidTaskObjectOrDisableTask()`.
    fn valid_task(&self, row: &Array) -> Result<Task> {
        match self.deserialize(row) {
            Err(Error::Exception(error)) if error.class == crate::INVALID_TASK => {}
            result => return result,
        }
        if !get(row, "disable").is_some_and(Value::to_bool) {
            let changes = Row::from([("disable".to_string(), DbValue::Int(1))]);
            let uid = get(row, "uid").map_or(0, to_int);
            self.update_row(changes, uid, None)?;
        }
        exception("UnexpectedValueException", 1255083671, NO_TASK)
    }

    /// Changes a task, with `executions` only if it still has these.
    fn update_row(&self, changes: Row, uid: i64, executions: Option<&DbValue>) -> Result<u64> {
        let mut query = self.query(Vec::new());
        query.update(TABLE);
        for (column, value) in changes {
            query.set(&column, value);
        }
        let expr = query.expr();
        let uid = query.create_named_parameter(uid);
        query.and_where(expr.eq("uid", &uid));
        match executions {
            None => {}
            Some(DbValue::Null) => {
                query.and_where(expr.is_null("serialized_executions"));
            }
            // As it was read: SQLite tells a text from the same bytes
            Some(executions) => {
                let executions = query.create_named_parameter(executions.clone());
                query.and_where(expr.eq("serialized_executions", &executions));
            }
        }
        Ok(query.execute_statement()?)
    }

    /// `findNextExecutableTask()`: the task with the highest priority that is due. Those in `without`
    /// are left out.
    pub fn find_next(&self, without: &[i64]) -> Result<Option<Task>> {
        let mut query = self.query(Vec::new());
        query
            .select(&["t.*"])
            .from(TABLE, Some("t"))
            .set_max_results(1);
        let expr = query.expr();
        let group = expr.cast_int(&query.quote_identifier("t.task_group"), "");
        query.left_join("tx_scheduler_task_group", "g", expr.eq("g.uid", &group));
        let zero = query.create_named_parameter(0);
        let now = query.create_named_parameter(self.exec_time);
        let mut conditions = vec![
            expr.eq("t.disable", &zero),
            expr.neq("t.nextexecution", &zero),
            expr.lte("t.nextexecution", &now),
            expr.or(vec![expr.eq("g.hidden", &zero), expr.is_null("g.hidden")]),
            expr.eq("t.deleted", &zero),
        ];
        conditions.extend(without.iter().map(|uid| expr.neq("t.uid", uid)));
        for condition in conditions {
            query.and_where(condition);
        }
        query.order_by("t.priority", Order::Desc);
        query.order_by("t.nextexecution", Order::Asc);
        let row = query.fetch_one()?;
        row.map(|row| self.valid_task(&row_to_array(&row)))
            .transpose()
    }

    /// `findNextExecutableTaskForUid()`.
    pub fn find_next_by_uid(&self, uid: i64) -> Result<Option<Task>> {
        let mut query = self.query(vec![Restriction::Deleted, Restriction::Hidden]);
        query.select(&["*"]).from(TABLE, None);
        let uid = query.create_named_parameter(uid);
        let zero = query.create_named_parameter(0);
        let now = query.create_named_parameter(self.exec_time);
        let expr = query.expr();
        query.and_where(expr.eq("uid", &uid));
        query.and_where(expr.neq("nextexecution", &zero));
        query.and_where(expr.lte("nextexecution", &now));
        let Some(row) = query.fetch_one()? else {
            return Ok(None);
        };
        match self.deserialize(&row_to_array(&row)) {
            Err(Error::Exception(error)) if error.class == crate::INVALID_TASK => Ok(None),
            result => result.map(Some),
        }
    }

    /// `hasTasks()`.
    pub fn has_tasks(&self) -> Result<bool> {
        let mut query = self.query(vec![Restriction::Deleted]);
        query.count("*").from(TABLE, None);
        let count = query.fetch_one_value()?;
        Ok(count.is_some_and(|count| count.as_int() > 0))
    }

    /// `add()`: whether the task was created.
    pub fn add(&self, task: &mut Task, host: &dyn ModuleHost) -> Result<bool> {
        if task.uid != 0 {
            return Ok(false);
        }
        let mut fields = self.fields_for_record(task);
        if self.type_of_task(task).is_some_and(|known| known.is_native) {
            let mut all = task.parameters.clone();
            for (key, value) in fields.iter() {
                all.insert(key.clone(), value.clone());
            }
            fields = all;
        }
        fields.insert("pid", 0);
        let changes = host.change_records(data_map("NEW1", fields), Array::new())?;
        task.uid = get(&changes.new_ids, "NEW1").map_or(0, to_int);
        Ok(task.uid != 0)
    }

    /// `remove()`.
    pub fn remove(&self, uid: i64, host: &dyn ModuleHost) -> Result<bool> {
        if uid == 0 {
            return Ok(false);
        }
        let command = Array::from_iter([("delete", Value::Int(1))]);
        let changes = host.change_records(Array::new(), data_map(uid, command))?;
        Ok(changes.errors.is_empty())
    }

    /// `update()`.
    pub fn update(&self, task: &mut Task, host: &dyn ModuleHost) -> Result<bool> {
        if task.uid == 0 {
            return Ok(false);
        }
        let fields = self.fields_for_record(task);
        host.change_records(data_map(task.uid, fields), Array::new())?;
        Ok(true)
    }

    /// `updateExecution()`: the time of the next execution, without the log and the history.
    pub fn update_execution(
        &self,
        task: &mut Task,
        disable: bool,
        host: &dyn ModuleHost,
    ) -> Result<()> {
        if task.uid == 0 {
            return Ok(());
        }
        let all = self.fields_for_record(task);
        let mut fields = Array::new();
        for name in ["nextexecution", "disable", "execution_details"] {
            fields.insert(name, get(&all, name).cloned().unwrap_or(Value::Null));
        }
        if disable {
            fields.insert("disable", true);
        }
        host.change_records_with(data_map(task.uid, fields), Array::new(), false)?;
        Ok(())
    }

    /// `isTaskMarkedAsRunning()`.
    pub fn is_running(&self, uid: i64) -> Result<bool> {
        let row = self.row(uid)?;
        let executions = row
            .as_ref()
            .and_then(|row| row.get("serialized_executions"));
        Ok(executions.is_some_and(|value| !is_empty(value)))
    }

    /// `addExecutionToTask()`: the number of the execution, 0 if the task was not running. Of two
    /// processes that start a task at once each gets a number of its own.
    pub fn add_execution(&self, uid: i64, is_cli: bool) -> Result<i64> {
        loop {
            let Some(row) = self.row(uid)? else {
                return exception(
                    "InvalidArgumentException",
                    1741257045,
                    "Given task must have a persistence record associated with it",
                );
            };
            let previous = row.get("serialized_executions").cloned();
            let previous = previous.unwrap_or(DbValue::Null);
            let mut running = executions(&previous)?;
            let number = running.len() as i64;
            running.insert(number, self.time());
            let context = if is_cli { "CLI" } else { "BE" };
            let changes = Row::from([
                (
                    "serialized_executions".to_string(),
                    DbValue::Blob(serialize(&running.into())),
                ),
                ("lastexecution_time".into(), DbValue::Int(self.time())),
                ("lastexecution_context".into(), context.into()),
            ]);
            if self.update_row(changes, uid, Some(&previous))? == 1 {
                return Ok(number);
            }
        }
    }

    /// `removeExecutionOfTask()`: `failure` is what `lastexecution_failure` gets, empty for a success.
    /// Without running executions, those of a task that was stopped, nothing changes.
    pub fn remove_execution(&self, uid: i64, number: i64, failure: Option<&[u8]>) -> Result<()> {
        let mut last = None;
        while let Some(row) = self.row(uid)? {
            let previous = row.get("serialized_executions").cloned();
            let previous = previous.unwrap_or(DbValue::Null);
            // MySQL counts only rows that change: the same ones again have what they should have
            if previous.as_string().is_empty() || last.as_ref() == Some(&previous) {
                break;
            }
            last = Some(previous.clone());
            let mut running = executions(&previous)?;
            running.remove(&Key::Int(number));
            let serialized = match running.is_empty() {
                true => Vec::new(),
                false => serialize(&running.into()),
            };
            let mut changes = Row::from([(
                "serialized_executions".to_string(),
                DbValue::Blob(serialized),
            )]);
            if let Some(failure) = failure {
                let failure = String::from_utf8_lossy(failure).into_owned();
                changes.insert("lastexecution_failure".into(), DbValue::Text(failure));
            }
            if self.update_row(changes, uid, Some(&previous))? == 1 {
                break;
            }
        }
        Ok(())
    }

    /// `removeAllRegisteredExecutionsForTask()`: the task counts as stopped. A process that runs it
    /// goes on.
    pub fn remove_all_executions(&self, uid: i64) -> Result<bool> {
        self.set_executions(uid, Vec::new())
    }

    fn set_executions(&self, uid: i64, serialized: Vec<u8>) -> Result<bool> {
        let changes = Row::from([(
            "serialized_executions".to_string(),
            DbValue::Blob(serialized),
        )]);
        Ok(self.update_row(changes, uid, None)? > 0)
    }

    /// `Scheduler::cleanExecutionArrays()`: executions that started longer ago than `max_duration`
    /// seconds are taken for dead.
    pub(crate) fn clean_executions(&self, max_duration: i64) -> Result<()> {
        let restrictions = Restrictions::default_container(self.exec_time - self.exec_time % 60);
        let mut query = QueryBuilder::new(self.connection, self.tca, restrictions);
        query.select(&["*"]).from(TABLE, None);
        let empty = query.create_named_parameter("");
        let zero = query.create_named_parameter(0);
        let expr = query.expr();
        query.and_where(expr.neq("serialized_executions", &empty));
        query.and_where(expr.eq("deleted", &zero));
        for row in query.fetch_all()? {
            let serialized = row["serialized_executions"].as_string();
            if serialized.is_empty() {
                continue;
            }
            let running = unserialize(serialized.as_bytes());
            let mut alive = Array::new();
            if let Some(Value::Array(running)) = &running {
                let is_alive = |start: &&Value| self.exec_time - to_int(start) < max_duration;
                running
                    .values()
                    .filter(is_alive)
                    .for_each(|start| alive.push(start.clone()));
                if alive.len() == running.len() {
                    continue;
                }
            }
            let serialized = match alive.is_empty() {
                true => Vec::new(),
                false => serialize(&alive.into()),
            };
            self.set_executions(row["uid"].as_int(), serialized)?;
        }
        Ok(())
    }

    /// `getGroupedTasks()`.
    pub fn grouped(&self) -> Result<GroupedTasks> {
        let mut query = self.query(Vec::new());
        let expr = query.expr();
        let name = |name: &str| self.connection.quote_identifier(name);
        let columns = [
            ("groupName", "group_name"),
            ("description", "group_description"),
            ("uid", "group_uid"),
            ("color", "group_color"),
            ("deleted", "group_deleted"),
            ("hidden", "group_hidden"),
        ];
        let mut selected = vec![format!("{}.*", name("t"))];
        selected.extend(
            columns.map(|(column, alias)| {
                format!("{}.{} AS {}", name("g"), name(column), name(alias))
            }),
        );
        query.select_literal(selected).from(TABLE, Some("t"));
        let group = expr.cast_int(&query.quote_identifier("t.task_group"), "");
        query.left_join("tx_scheduler_task_group", "g", expr.eq("g.uid", &group));
        query.and_where(expr.eq("t.deleted", "0"));
        query.order_by("g.sorting", Order::Asc);
        let mut grouped = GroupedTasks::default();
        for row in query.fetch_all()? {
            let row = row_to_array(&row);
            let task = self.task_data(&row)?;
            if !task.error_message.is_empty() {
                grouped.invalid.push(task);
                continue;
            }
            let is_deleted = set(&row, "group_deleted").is_none_or(|value| to_int(value) == 1);
            let index = match is_deleted {
                true => 0,
                false => get(&row, "task_group").map_or(0, to_int),
            };
            let new_group = || TaskGroup {
                uid: set(&row, "group_uid").map(to_int),
                name: set(&row, "group_name").map(|name| text(Some(name))),
                description: text(set(&row, "group_description")),
                color: text(set(&row, "group_color")),
                is_hidden: set(&row, "group_hidden").is_some_and(Value::to_bool),
                tasks: Vec::new(),
            };
            let group = grouped.groups.entry(index).or_insert_with(new_group);
            group.tasks.push(task);
        }
        Ok(grouped)
    }

    fn task_data(&self, row: &Array) -> Result<TaskData> {
        let int = |name: &str| set(row, name).map_or(0, to_int);
        let string = |name: &str| text(set(row, name));
        let is_filled = |name: &str| set(row, name).is_some_and(Value::to_bool);
        let mut data = TaskData {
            uid: int("uid"),
            last_execution_time: int("lastexecution_time"),
            last_execution_context: string("lastexecution_context"),
            description: string("description"),
            ..TaskData::default()
        };
        let task = match self.deserialize(row) {
            Ok(task) => task,
            Err(Error::Exception(error)) if error.class == crate::INVALID_TASK => {
                data.error_message = error.message;
                data.task_type = string("tasktype");
                if !is_filled("tasktype") {
                    data.task_type = class_name(&string("serialized_task_object"));
                }
                return Ok(data);
            }
            Err(error) => return Err(error),
        };
        data.task_type = task.task_type.clone();
        let Some(information) = self.type_of_task(&task) else {
            data.error_message = format!("The task {} is not a registered task", task.task_type);
            return Ok(data);
        };
        data.full_title = information.full_title();
        data.is_implemented = task.is_implemented();
        if let Runner::Class(class) = &task.runner {
            let progress = class.progress(&task.parameters, self)?;
            data.progress = progress.map(|progress| (progress * 100.0).round() / 100.0);
        }
        data.additional_information = task.additional_information(self)?;
        data.is_disabled = is_filled("disable");
        data.is_running = is_filled("serialized_executions");
        data.next_execution = int("nextexecution");
        let execution = &task.execution;
        if execution.is_recurring() {
            data.is_recurring = true;
            data.frequency = match execution.cron.as_str() {
                "" | "0" => execution.interval.to_string(),
                cron => cron.to_string(),
            };
        }
        data.is_parallel = execution.multiple;
        data.priority = int("priority");
        data.priority_label = self.priority_label(data.priority);
        if is_filled("lastexecution_failure") {
            data.has_failed = true;
            let failure = unserialize(string("lastexecution_failure").as_bytes());
            if let Some(Value::Array(failure)) = failure {
                data.failure_code = text(get(&failure, "code"));
                data.failure_message = text(get(&failure, "message"));
            }
        }
        data.statuses = self.statuses(&data, is_filled("group_hidden"));
        Ok(data)
    }

    /// `buildTaskStatuses()`.
    fn statuses(&self, task: &TaskData, is_group_hidden: bool) -> Vec<TaskStatus> {
        let mut statuses = Vec::new();
        if task.is_running {
            let label = "scheduler.messages:status.running";
            statuses.push(TaskStatus::new("running", Severity::Info, "running", label));
        }
        let is_due = task.next_execution != 0 && task.next_execution < self.exec_time;
        if is_due && !is_group_hidden && !task.is_disabled {
            let label = "scheduler.messages:status.late";
            statuses.push(TaskStatus::new("late", Severity::Warning, "warning", label));
        }
        if task.is_disabled && !task.is_running {
            let label = "scheduler.messages:status.disabled";
            statuses.push(TaskStatus::new(
                "disabled",
                Severity::Notice,
                "disabled",
                label,
            ));
        }
        if is_group_hidden && !task.is_running {
            let label = "scheduler.messages:status.disabledByGroup";
            let kind = "disabledByGroup";
            statuses.push(TaskStatus::new(kind, Severity::Notice, "disabled", label));
        }
        if task.has_failed {
            let label = "scheduler.messages:status.failure";
            let failure = TaskStatus::new("failure", Severity::Error, "default", label);
            statuses.push(match task.failure_message.is_empty() {
                true => TaskStatus {
                    message: "scheduler.messages:msg.executionFailureDefault",
                    ..failure
                },
                false => TaskStatus {
                    state: "danger",
                    message: "scheduler.messages:msg.executionFailureReport",
                    arguments: vec![task.failure_code.clone(), task.failure_message.clone()],
                    ..failure
                },
            });
        }
        statuses
    }

    fn priority_label(&self, priority: i64) -> String {
        let schema = TcaSchema::get(self.tca, TABLE);
        let field = schema.as_ref().and_then(|schema| schema.field("priority"));
        let items = field.and_then(|field| field.config("items"));
        let items = items.into_iter().filter_map(|items| match items {
            Value::Array(items) => Some(items.values()),
            _ => None,
        });
        for item in items.flatten() {
            if let Value::Array(item) = item
                && get(item, "value").map_or(0, to_int) == priority
            {
                return text(get(item, "label"));
            }
        }
        priority.to_string()
    }
}

/// `extractClassName()` of an object that was stored before TYPO3 14.
fn class_name(serialized: &str) -> String {
    let class = || {
        let (length, rest) = serialized.strip_prefix("O:")?.split_once(":\"")?;
        let is_length = !length.is_empty() && length.bytes().all(|c| c.is_ascii_digit());
        let (class, _) = rest.split_once('"')?;
        is_length.then(|| class.to_string())
    };
    class().unwrap_or_default()
}

/// The data map or command map for a task.
fn data_map(id: impl Into<Key>, fields: Array) -> Array {
    let mut records = Array::new();
    records.insert(id, fields);
    let mut map = Array::new();
    map.insert(TABLE, records);
    map
}
