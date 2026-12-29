//! `SchedulerModuleController`: the list of tasks with its actions, and the setup check.

use std::path::Path;

use typo3_authentication::form_protection::registry_get;
use typo3_backend_utility::php::int_explode;
use typo3_database::{Order, QueryBuilder, Restriction, Restrictions};
use typo3_extbase::mvc::{
    ModuleCommand, ModuleCommandKind, ModuleShortcut, ModuleView, Response, RouteContext,
};
use typo3_extbase::{Error, Extbase, Extension, Result, is_php_error};
use typo3_fluid_typo3::messaging::{FlashMessage, Severity};
use typo3_fluid_typo3::php::{get, hsc, to_int, value_to_string};
use typo3_php::array::ArrayPath;
use typo3_php::format::{FormatArguments, sprintf};
use typo3_php::{Array, Key, Value, Warnings};

use crate::command_task::LABELS;
use crate::exception;
use crate::execution::Execution;
use crate::repository::{GroupedTasks, TaskData, TaskGroup};
use crate::scheduler::{Scheduler, message, with_tasks};
use crate::task::{Task, Tasks, set};

const CONTROLLER: &str = "TYPO3\\CMS\\Scheduler\\Controller\\SchedulerModuleController";
const GROUPS: &str = "tx_scheduler_task_group";
pub(crate) const MODULE: &str = "scheduler";

/// Provided by tests: the script the setup check names instead of this server.
pub struct CliScript {
    pub path: String,
    pub is_executable: bool,
}

pub(crate) fn register(extension: Extension) -> Extension {
    extension
        .backend_route(&format!("{CONTROLLER}::handleRequest"), handle_request)
        .backend_route(&format!("{CONTROLLER}::setupCheckAction"), setup_check)
}

/// What an action works with.
struct Actions<'a> {
    context: &'a RouteContext<'a>,
    tasks: &'a Tasks<'a>,
    scheduler: &'a Scheduler<'a>,
    messages: Vec<FlashMessage>,
}

/// `sL()` of a label of the module.
fn label(context: &RouteContext, name: &str) -> Result<String> {
    Ok(context.host.utility().sl(&format!("{LABELS}{name}"))?)
}

/// `sprintf()`.
pub(crate) fn format(text: &str, arguments: &[Value]) -> Result<String> {
    let text = sprintf(
        text.as_bytes(),
        arguments,
        FormatArguments::Variadic,
        &mut Warnings(&mut Vec::new()),
    )?;
    Ok(String::from_utf8_lossy(&text).into_owned())
}

/// The formats of dates and times.
pub(crate) fn date_format(extbase: &Extbase) -> Array {
    let configuration = extbase.services().configuration_variables();
    let format = |name: &str, default: &str| {
        let format = configuration.at(&["SYS", name]).cloned();
        format
            .filter(|format| !format.is_null())
            .unwrap_or(default.into())
    };
    [
        ("day", format("ddmmyy", "d-m-y")),
        ("time", format("hhmm", "H:i")),
    ]
    .into_iter()
    .collect()
}

/// `handleRequest()`.
fn handle_request(context: &RouteContext) -> Result<Response> {
    with_tasks(context.extbase, context.host, |tasks| {
        let scheduler = Scheduler::new(tasks, context.extbase, context.host, false)?;
        let mut actions = Actions {
            context,
            tasks,
            scheduler: &scheduler,
            messages: Vec::new(),
        };
        let body = context.request.parsed_body.as_ref();
        if let Some(action) = body.and_then(|body| body.array_at(&["action"])) {
            actions.run(action)?;
        }
        let mut view = list(context, tasks)?;
        view.flash_messages = actions.messages;
        Ok(context.module_response(view))
    })
}

impl Actions<'_> {
    fn add(&mut self, message: String, severity: Severity) {
        self.messages.push(FlashMessage {
            message,
            title: String::new(),
            severity,
            store_in_session: true,
        });
    }

    fn say(&mut self, name: &str, arguments: &[Value], severity: Severity) -> Result<()> {
        let text = label(self.context, name)?;
        let text = match arguments {
            [] => text,
            arguments => format(&text, arguments)?,
        };
        self.add(text, severity);
        Ok(())
    }

    /// The first of the actions that has a value.
    fn run(&mut self, action: &Array) -> Result<()> {
        let value = |name: &str| set(action, name).filter(|value| value.to_bool());
        let uid = |value: &Value, code| match to_int(value) {
            uid if uid > 0 => Ok(uid),
            _ => exception("RuntimeException", code, "Expecting a valid task uid"),
        };
        if let Some(value) = value("toggleHidden") {
            self.toggle(uid(value, 1641670373)?)
        } else if let Some(value) = value("stop") {
            self.stop(uid(value, 1641670375)?)
        } else if let Some(value) = value("execute") {
            let uids = uids(value, 1641715832)?;
            uids.into_iter().try_for_each(|uid| self.execute(uid))
        } else if let Some(value) = value("scheduleCron") {
            let uids = uids(value, 1641715833)?;
            uids.into_iter().try_for_each(|uid| self.schedule(uid))
        } else if let Some(Value::Array(group)) = value("group")
            && let Some(uid) = set(group, "uid").filter(|uid| uid.to_bool())
        {
            let is_hidden = set(group, "hidden").map_or(0, to_int);
            self.change_group(to_int(uid), "hidden", is_hidden)?;
            Ok(())
        } else if let Some(value) = value("delete") {
            self.delete(uid(value, 1641670374)?)
        } else if let Some(value) = value("groupRemove") {
            match self.change_group(to_int(value), "deleted", 1)? {
                0 => self.say("msg.group.delete.failed", &[], Severity::Warning),
                _ => self.say("msg.group.deleted", &[], Severity::Ok),
            }
        } else {
            Ok(())
        }
    }

    /// The task, or `None` after a message about a task that does not exist or cannot be read. `failed`
    /// is the label for the latter.
    fn find(&mut self, uid: i64, failed: &str) -> Result<Option<Task>> {
        match self.tasks.find(uid) {
            Ok(task) => Ok(Some(task)),
            Err(error) => {
                self.failed(uid, error, failed)?;
                Ok(None)
            }
        }
    }

    fn failed(&mut self, uid: i64, error: Error, label: &str) -> Result<()> {
        match &error {
            Error::Exception(exception) if exception.class == "OutOfBoundsException" => {
                self.say("msg.taskNotFound", &[uid.into()], Severity::Error)
            }
            Error::Exception(exception) if exception.class == "UnexpectedValueException" => {
                let arguments = [uid.into(), message(&error).as_str().into()];
                self.say(label, &arguments, Severity::Error)
            }
            _ => Err(error),
        }
    }

    /// `getHumanReadableTaskName()`.
    fn name(&self, task: &Task) -> Result<String> {
        match self
            .tasks
            .types()
            .find(|known| known.task_type == task.task_type)
        {
            Some(known) => Ok(known.full_title()),
            None => exception(
                "RuntimeException",
                1641658569,
                &format!(
                    "Task Type {} not found in list of registered tasks",
                    task.task_type
                ),
            ),
        }
    }

    /// `toggleDisabledFlag()`: a task for a single execution that is enabled again waits for cron.
    fn toggle(&mut self, uid: i64) -> Result<()> {
        let Some(mut task) = self.find(uid, "msg.toggleDisableFailed")? else {
            return Ok(());
        };
        let name = self.name(&task)?;
        let label = match (task.is_disabled, task.execution.is_recurring()) {
            (true, false) => {
                task.runs_on_next_cron_job = true;
                task.execution = Execution::single(self.tasks.exec_time);
                "msg.taskEnabledAndQueuedForExecution"
            }
            (true, true) => "msg.taskEnabled",
            (false, _) => "msg.taskDisabled",
        };
        task.is_disabled = !task.is_disabled;
        self.say(label, &[name.into(), uid.into()], Severity::Ok)?;
        self.tasks
            .update_execution(&mut task, false, self.context.host)
    }

    /// `stopTask()`: only forgets that the task runs.
    fn stop(&mut self, uid: i64) -> Result<()> {
        if self.find(uid, "msg.stopTaskFailed")?.is_none() {
            return Ok(());
        }
        if !self.tasks.is_running(uid)? {
            return self.say("msg.maynotStopNonRunningTask", &[], Severity::Warning);
        }
        match self.tasks.remove_all_executions(uid)? {
            true => self.say("msg.stopSuccess", &[], Severity::Ok),
            false => self.say("msg.stopError", &[], Severity::Error),
        }
    }

    /// `deleteTask()`, also of tasks that cannot be read.
    fn delete(&mut self, uid: i64) -> Result<()> {
        let severity = match self.tasks.find(uid) {
            Ok(_) if self.tasks.is_running(uid)? => {
                return self.say("msg.canNotDeleteRunningTask", &[], Severity::Error);
            }
            Ok(_) => Severity::Ok,
            Err(Error::Exception(error)) if error.class == "UnexpectedValueException" => {
                Severity::Error
            }
            Err(error) => return self.failed(uid, error, ""),
        };
        match self.tasks.remove(uid, self.context.host)? {
            true => self.say("msg.deleteSuccess", &[], Severity::Ok),
            false => self.say("msg.deleteError", &[], severity),
        }
    }

    /// One of `executeTasks()`.
    fn execute(&mut self, uid: i64) -> Result<()> {
        let run = || -> Result<(String, bool)> {
            let mut task = self.tasks.find(uid)?;
            let name = self.name(&task)?;
            let was_executed = self.scheduler.execute(&mut task)?;
            self.scheduler.record_last_run("manual")?;
            Ok((name, was_executed))
        };
        match run() {
            Ok((name, was_executed)) => {
                let (label, severity) = match was_executed {
                    true => ("msg.executed", Severity::Ok),
                    false => ("msg.notExecuted", Severity::Error),
                };
                self.say(label, &[name.into(), uid.into()], severity)
            }
            Err(Error::Exception(error)) if is_php_error(&error.class) => {
                Err(Error::Exception(error))
            }
            Err(Error::Exception(error)) if error.class == "OutOfBoundsException" => {
                self.say("msg.taskNotFound", &[uid.into()], Severity::Error)
            }
            Err(error) => {
                let arguments = [uid.into(), message(&error).as_str().into()];
                self.say("msg.executionFailed", &arguments, Severity::Error)
            }
        }
    }

    /// One of `scheduleCrons()`.
    fn schedule(&mut self, uid: i64) -> Result<()> {
        let Some(mut task) = self.find(uid, "msg.schedulingFailed")? else {
            return Ok(());
        };
        let name = self.name(&task)?;
        task.runs_on_next_cron_job = true;
        let label = match std::mem::take(&mut task.is_disabled) {
            true => "msg.taskEnabledAndQueuedForExecution",
            false => "msg.taskQueuedForExecution",
        };
        self.say(label, &[name.into(), uid.into()], Severity::Ok)?;
        self.tasks
            .update_execution(&mut task, false, self.context.host)
    }

    /// `groupDisable()` and `groupRemove()`: the number of changed groups.
    fn change_group(&self, uid: i64, column: &str, value: i64) -> Result<u64> {
        let restrictions = Restrictions::default();
        let mut query = QueryBuilder::new(self.tasks.connection, self.tasks.tca, restrictions);
        query.update(GROUPS);
        query.set(column, typo3_database::Value::Int(value));
        let uid = query.create_named_parameter(uid);
        let condition = query.expr().eq("uid", &uid);
        query.and_where(condition);
        Ok(query.execute_statement()?)
    }
}

/// `GeneralUtility::intExplode()` of the uids of an action.
fn uids(value: &Value, code: i64) -> Result<Vec<i64>> {
    match int_explode(&value_to_string(value)?, true) {
        uids if uids.is_empty() => {
            exception("RuntimeException", code, "Expecting a list of task uids")
        }
        uids => Ok(uids),
    }
}

/// `renderListTasksView()`.
fn list(context: &RouteContext, tasks: &Tasks) -> Result<ModuleView> {
    let GroupedTasks { groups, invalid } = tasks.grouped()?;
    let module_data = context.host.module_data().borrow().clone();
    let is_collapsed = |name: &str| {
        let value = set(&module_data, &format!("task-group-{name}"));
        value.is_some_and(Value::to_bool)
    };
    let used: Vec<i64> = groups.values().filter_map(|group| group.uid).collect();
    let mut list = Array::new();
    let without_group = groups
        .values()
        .next()
        .is_some_and(|group| group.uid.is_none());
    for (index, (key, group)) in groups.iter().enumerate() {
        let group = group_view(group, is_collapsed(&key.to_string()));
        list.insert(index as i64, group);
    }
    if without_group {
        // "Not assigned to a group" at the end
        let first = list.remove(&Key::Int(0));
        list.insert(0, first.unwrap_or(Value::Null));
    }
    let has_types = tasks.types().next().is_some();
    let mut view = context.module_view("ListTasks");
    let utility = context.host.utility();
    let title = label(context, "function.scheduler")?;
    let invalid: Array = invalid.iter().map(invalid_view).collect();
    let variables: [(&str, Value); 7] = [
        ("dateFormat", date_format(context.extbase).into()),
        ("groups", list.into()),
        ("groupsWithoutTasks", unused_groups(tasks, &used)?.into()),
        ("hasAvailableTaskTypes", has_types.into()),
        ("errorClasses", invalid.into()),
        ("returnUrl", context.uri(MODULE, &Array::new())?.into()),
        ("errorClassesCollapsed", is_collapsed("missing").into()),
    ];
    view.variables = variables.into_iter().collect();
    view.java_script_modules = vec![
        "@typo3/scheduler/new-scheduler-task-wizard-button.js".into(),
        "@typo3/scheduler/setup-check-button.js".into(),
    ];
    view.title = utility.sl("scheduler.module:title")?;
    view.title_context.clone_from(&title);
    view.shows_module_menu = true;
    if has_types {
        let request_uri = context.request.normalized_params.request_uri.as_str();
        let parameters = [("returnUrl", request_uri)].into_iter().collect();
        let url = context.uri("ajax_new_scheduler_task_wizard", &parameters)?;
        view.variables.insert("addTaskUrl", url.as_str());
        view.commands = commands(context, url)?;
    }
    view.shortcut = Some(ModuleShortcut {
        route: MODULE.into(),
        display_name: title,
        arguments: Array::new(),
    });
    Ok(view)
}

/// The buttons for a new task, a new group and the setup check.
fn commands(context: &RouteContext, wizard: String) -> Result<Vec<ModuleCommand>> {
    let element = |tag: &str, icon: &str, name: &str, url: String, is_right, group| {
        let text = label(context, name)?;
        Ok::<_, Error>(ModuleCommand {
            kind: ModuleCommandKind::Element {
                tag: tag.into(),
                is_right,
            },
            icon: icon.into(),
            label: text.clone(),
            classes: String::new(),
            attributes: vec![("url".into(), url), ("subject".into(), text)],
            shows_label: true,
            group,
        })
    };
    let check = context.uri("ajax_scheduler_setup_check", &Array::new())?;
    let wizard_tag = "typo3-scheduler-new-task-wizard-button";
    let check_tag = "typo3-scheduler-setup-check-button";
    Ok(vec![
        element(wizard_tag, "actions-plus", "function.add", wizard, false, 2)?,
        ModuleCommand {
            kind: ModuleCommandKind::Input {
                name: "createSchedulerGroup".into(),
                value: "1".into(),
            },
            icon: "actions-plus".into(),
            label: label(context, "function.group.add")?,
            classes: "t3js-create-group".into(),
            attributes: Vec::new(),
            shows_label: true,
            group: 3,
        },
        element(
            check_tag,
            "actions-window-cog",
            "function.check",
            check,
            true,
            0,
        )?,
    ])
}

/// An entry of `getGroupedTasks()` for the template.
fn group_view(group: &TaskGroup, is_collapsed: bool) -> Array {
    let list: Array = group.tasks.iter().map(task_view).collect();
    let mut view = Array::new();
    view.insert("uid", group.uid.map_or(Value::Null, Value::Int));
    view.insert("groupName", group.name.as_deref().unwrap_or_default());
    view.insert("description", group.description.as_str());
    view.insert("color", group.color.as_str());
    view.insert("hidden", group.is_hidden);
    view.insert("tasks", list);
    view.insert("taskGroupCollapsed", is_collapsed);
    view
}

fn task_view(task: &TaskData) -> Value {
    let statuses = task.statuses.iter().map(|status| {
        let arguments = status.arguments.iter();
        let arguments: Array = arguments.map(|one| Value::from(one.as_str())).collect();
        let entries: [(&str, Value); 4] = [
            ("state", status.state.into()),
            ("label", status.label.into()),
            ("message", status.message.into()),
            ("messageArguments", arguments.into()),
        ];
        Value::Array(entries.into_iter().collect())
    });
    let running_type = match task.is_recurring {
        true => "recurring",
        false => "single",
    };
    let entries: [(&str, Value); 17] = [
        ("uid", task.uid.into()),
        ("lastExecutionTime", task.last_execution_time.into()),
        (
            "lastExecutionContext",
            task.last_execution_context.as_str().into(),
        ),
        ("description", task.description.as_str().into()),
        ("taskType", task.task_type.as_str().into()),
        ("progress", task.progress.map_or(Value::Null, Value::Float)),
        ("fullTitle", task.full_title.as_str().into()),
        (
            "additionalInformation",
            task.additional_information.as_str().into(),
        ),
        ("disabled", task.is_disabled.into()),
        ("isRunning", task.is_running.into()),
        ("nextExecution", task.next_execution.into()),
        ("runningType", running_type.into()),
        ("frequency", task.frequency.as_str().into()),
        ("multiple", task.is_parallel.into()),
        ("priority", task.priority.into()),
        ("priorityLabel", task.priority_label.as_str().into()),
        ("statuses", statuses.collect::<Array>().into()),
    ];
    Value::Array(entries.into_iter().collect())
}

/// A task of an unknown type. The template asks for its `class`, which the original does not have either.
fn invalid_view(task: &TaskData) -> Value {
    let entries: [(&str, Value); 3] = [
        ("uid", task.uid.into()),
        ("taskType", task.task_type.as_str().into()),
        ("errorMessage", task.error_message.as_str().into()),
    ];
    Value::Array(entries.into_iter().collect())
}

/// `getGroupsWithoutTasks()`.
fn unused_groups(tasks: &Tasks, used: &[i64]) -> Result<Array> {
    let restrictions = Restrictions {
        restrictions: vec![Restriction::Deleted],
        ..Restrictions::default()
    };
    let mut query = QueryBuilder::new(tasks.connection, tasks.tca, restrictions);
    query.select(&["*"]).from(GROUPS, None);
    query.order_by("groupName", Order::Asc);
    if !used.is_empty() {
        let uids: Vec<String> = used.iter().map(ToString::to_string).collect();
        let condition = query.expr().not_in_list("uid", &uids);
        query.and_where(condition);
    }
    let rows = query.fetch_all()?;
    let rows = rows.iter().map(typo3_authentication::user::row_to_array);
    Ok(rows.map(Value::Array).collect())
}

/// `setupCheckAction()`.
fn setup_check(context: &RouteContext) -> Result<Response> {
    with_tasks(context.extbase, context.host, |tasks| {
        Scheduler::new(tasks, context.extbase, context.host, false).map(|_| ())
    })?;
    let mut view = context.module_view("CheckScreen");
    let (run_label, run_arguments, run_severity) = last_run(context)?;
    let script = match context.extbase.registry().provided::<CliScript>().next() {
        Some(script) => (script.path.clone(), script.is_executable),
        None => own_script(),
    };
    let (script_label, script_severity) = match script.1 {
        true => ("msg.cliScriptExecutable", Severity::Ok),
        false => ("msg.cliScriptNotExecutable", Severity::Error),
    };
    let variables: [(&str, Value); 8] = [
        ("dateFormat", date_format(context.extbase).into()),
        ("composerMode", false.into()),
        ("script", script.0.into()),
        ("lastRunMessageLabel", run_label.into()),
        ("lastRunMessageLabelArguments", run_arguments.into()),
        ("lastRunSeverity", run_severity.value().into()),
        ("isExecutableMessageLabel", script_label.into()),
        ("isExecutableSeverity", script_severity.value().into()),
    ];
    view.variables = variables.into_iter().collect();
    Ok(context.module_response(view))
}

/// Replaces the directory of an installed release, `versions/<version>`, by the link `current` that
/// leads to it: updates remove old versions, and the line in the crontab stays.
fn use_current(server: &Path, words: &mut [String]) {
    let Some(version) = server
        .canonicalize()
        .ok()
        .and_then(|path| Some(path.parent()?.to_path_buf()))
    else {
        return;
    };
    let Some(versions) = version.parent().filter(|path| path.ends_with("versions")) else {
        return;
    };
    let current = versions.with_file_name("current");
    if current.canonicalize().ok().as_ref() != Some(&version) {
        return;
    }
    for word in words {
        if let Ok(rest) = Path::new(word.as_str()).strip_prefix(&version) {
            let path = match rest.as_os_str().is_empty() {
                true => current.clone(),
                false => current.join(rest),
            };
            *word = path.to_string_lossy().into_owned();
        }
    }
}

/// The command line that takes the place of `bin/typo3`: this server with its instance, and whether the file
/// exists. The template prints it as HTML.
fn own_script() -> (String, bool) {
    let server = std::env::current_exe().unwrap_or_else(|_| "typo3-rust".into());
    let mut words = vec![server.to_string_lossy().into_owned(), "command".into()];
    let arguments: Vec<String> = std::env::args_os()
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect();
    for pair in arguments.windows(2) {
        if ["--instance", "--repository", "--extensions"].contains(&pair[0].as_str()) {
            words.extend_from_slice(pair);
        }
    }
    use_current(&server, &mut words);
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "/._-+=:@,".contains(c);
    let words = words
        .into_iter()
        .map(|word| match word.chars().all(is_plain) {
            true => word,
            false => format!("'{}'", word.replace('\'', "'\\''")),
        });
    let line = words.collect::<Vec<_>>().join(" ");
    (hsc(&line), server.is_file())
}

/// The label about the last run with its arguments.
fn last_run(context: &RouteContext) -> Result<(&'static str, Array, Severity)> {
    let utility = context.host.utility();
    let run = registry_get(&utility.auth, "tx_scheduler", "lastRun")?;
    let Some(Value::Array(run)) = run else {
        return Ok(("msg.noLastRun", Array::new(), Severity::Warning));
    };
    let value = |name: &str| get(&run, name).filter(|value| value.to_bool());
    let (Some(start), Some(end), Some(kind)) = (value("start"), value("end"), value("type")) else {
        return Ok(("msg.incompleteLastRun", Array::new(), Severity::Warning));
    };
    let kind = match kind.as_str() {
        Some("manual") => "label.manually",
        _ => "label.automatically",
    };
    let formats = date_format(context.extbase);
    let mut arguments = Array::new();
    arguments.push(label(context, kind)?);
    for time in [start, end] {
        for format in formats.values() {
            let format = value_to_string(format)?;
            arguments.push(typo3_php::datetime::date(&format, to_int(time)));
        }
    }
    Ok(("msg.lastRun", arguments, Severity::Info))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_for_cron_survives_updates() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path().canonicalize().unwrap();
        for version in ["v0.1.0", "v0.2.0"] {
            std::fs::create_dir_all(home.join("versions").join(version)).unwrap();
            std::fs::write(home.join("versions").join(version).join("typo3-rust"), "").unwrap();
        }
        std::os::unix::fs::symlink("versions/v0.1.0", home.join("current")).unwrap();
        let path = |path: &str| home.join(path).to_string_lossy().into_owned();
        let line = |version: &str| {
            let mut words = vec![
                path(&format!("versions/{version}/typo3-rust")),
                "--repository".into(),
                path(&format!("versions/{version}")),
                "--instance".into(),
                "/srv/site/instance".into(),
            ];
            use_current(
                &home.join("versions").join(version).join("typo3-rust"),
                &mut words,
            );
            words
        };
        assert_eq!(
            line("v0.1.0"),
            [
                path("current/typo3-rust"),
                "--repository".into(),
                path("current"),
                "--instance".into(),
                "/srv/site/instance".into(),
            ]
        );
        // A server of another version than the installed one is named as it is
        assert_eq!(line("v0.2.0")[0], path("versions/v0.2.0/typo3-rust"));
        // Neither is a program outside of an installation changed
        let mut words = vec![path("typo3-rust")];
        std::fs::write(home.join("typo3-rust"), "").unwrap();
        use_current(&home.join("typo3-rust"), &mut words);
        assert_eq!(words, [path("typo3-rust")]);
    }
}
