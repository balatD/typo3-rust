//! `Scheduler`: runs tasks and notes that they run.

use std::rc::Rc;

use typo3_extbase::command::CommandContext;
use typo3_extbase::event::Event;
use typo3_extbase::mvc::ModuleHost;
use typo3_extbase::{Error, Extbase, Result};
use typo3_fluid_typo3::php::{get, to_int};
use typo3_php::serialize::serialize;
use typo3_php::{Array, Value};

use crate::command_task;
use crate::task::{Runner, Task, Tasks, not_implemented, options};

/// `AfterTaskExecutionEvent`.
pub struct AfterTaskExecutionEvent {
    pub task: Task,
    pub is_success: bool,
    pub error: Option<Error>,
}

impl Event for AfterTaskExecutionEvent {
    const CLASS: &'static str = "TYPO3\\CMS\\Scheduler\\Event\\AfterTaskExecutionEvent";
}

pub struct Scheduler<'s> {
    tasks: &'s Tasks<'s>,
    context: CommandContext<'s>,
    is_cli: bool,
}

/// Calls the function with the tasks of the instance.
pub fn with_tasks<T>(
    extbase: &Rc<Extbase>,
    host: &dyn ModuleHost,
    run: impl FnOnce(&Tasks) -> Result<T>,
) -> Result<T> {
    let services = extbase.services();
    let (connection, tca) = (services.connection(), services.tca());
    let utility = host.utility();
    let label = |label: &str| utility.language.sl(label).unwrap_or_else(|_| label.into());
    let options = options(extbase);
    let tasks = Tasks::new(
        &connection,
        &tca,
        extbase.registry(),
        options.as_ref(),
        services.exec_time(),
        &label,
    );
    run(&tasks)
}

/// The message of a thrown exception.
pub(crate) fn message(error: &Error) -> String {
    match error {
        Error::Exception(exception) => exception.message.clone(),
        error => error.to_string(),
    }
}

impl Tasks<'_> {
    /// `cleanExecutionArrays()` with `maxLifetime` in the settings of the extensions.
    pub(crate) fn forget_dead_executions(&self, extensions: &Array) -> Result<()> {
        let minutes = match get(extensions, "scheduler") {
            Some(Value::Array(settings)) => get(settings, "maxLifetime").cloned(),
            _ => None,
        };
        let minutes = minutes.filter(Value::to_bool);
        self.clean_executions(minutes.map_or(1440, |minutes| to_int(&minutes)) * 60)
    }
}

impl<'s> Scheduler<'s> {
    /// Also forgets the executions that are older than `maxLifetime` minutes.
    pub fn new(
        tasks: &'s Tasks<'s>,
        extbase: &'s Rc<Extbase>,
        host: &'s dyn ModuleHost,
        is_cli: bool,
    ) -> Result<Self> {
        let configuration = extbase.services().configuration_variables();
        let extensions = match get(&configuration, "EXTENSIONS") {
            Some(Value::Array(extensions)) => extensions.clone(),
            _ => Array::new(),
        };
        tasks.forget_dead_executions(&extensions)?;
        Ok(Self {
            tasks,
            context: CommandContext { extbase, host },
            is_cli,
        })
    }

    /// `executeTask()`: `false` if the task runs already and may run only once at a time. A task
    /// without Rust implementation is an error, and its record does not change.
    pub fn execute(&self, task: &mut Task) -> Result<bool> {
        if !task.is_implemented() {
            return Err(not_implemented(task));
        }
        task.runs_on_next_cron_job = false;
        let is_single = !task.execution.is_recurring();
        self.tasks
            .update_execution(task, is_single, self.context.host)?;
        let number = self.tasks.add_execution(task.uid, self.is_cli)?;
        if !task.execution.multiple && number > 0 {
            self.tasks.remove_execution(task.uid, number, None)?;
            return Ok(false);
        }
        let result = match &task.runner {
            Runner::Class(class) => class.clone().execute(task, &self.context),
            _ => command_task::execute(task, &self.context),
        };
        let result = result.and_then(|is_success| match is_success {
            true => Ok(()),
            false => Err(Error::new(
                "TYPO3\\CMS\\Scheduler\\FailedExecutionException",
                1250596541,
                format!(
                    "Task failed to execute successfully. Task Type: {}, UID: {}",
                    task.task_type, task.uid
                ),
            )),
        });
        let error = result.err();
        let failure = error.as_ref().map_or(Vec::new(), failure);
        self.tasks
            .remove_execution(task.uid, number, Some(&failure))?;
        self.context.extbase.dispatch(|| AfterTaskExecutionEvent {
            task: task.clone(),
            is_success: error.is_none(),
            error: error.clone(),
        })?;
        error.map_or(Ok(true), Err)
    }

    /// `recordLastRun()`: `kind` is "cron", "manual" or "cli-by-id".
    pub fn record_last_run(&self, kind: &str) -> Result<()> {
        let mut run = Array::new();
        run.insert("start", self.tasks.exec_time);
        run.insert("end", self.tasks.time());
        run.insert("type", kind);
        let utility = self.context.host.utility();
        let run = Value::from(run);
        typo3_authentication::form_protection::registry_set(
            &utility.auth,
            "tx_scheduler",
            "lastRun",
            &run,
        )?;
        Ok(())
    }
}

/// `lastexecution_failure`: file, line and trace are those of PHP code and stay empty.
fn failure(error: &Error) -> Vec<u8> {
    let mut failure = Array::new();
    failure.insert("code", error.code());
    failure.insert("message", message(error).as_str());
    failure.insert("file", "");
    failure.insert("line", 0);
    failure.insert("traceString", "");
    serialize(&failure.into())
}
