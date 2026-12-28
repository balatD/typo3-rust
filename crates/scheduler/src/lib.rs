//! `typo3/cms-scheduler`: tasks that run once or again and again, started by cron.

mod command_task;
mod commands;
pub mod cron;
pub mod execution;
mod form;
mod hook;
mod items;
mod listeners;
mod module;
pub mod repository;
pub mod scheduler;
pub mod task;
mod tasks;
mod wizard;

use typo3_extbase::{Error, Extension, Result};

pub use module::CliScript;
pub use scheduler::{AfterTaskExecutionEvent, Scheduler};
pub use task::{FrozenClock, Task, TaskClass, TaskDefinition, TaskType, Tasks};
pub use wizard::{ModifyNewSchedulerTaskWizardItemsEvent, WizardItem};

pub(crate) const TABLE: &str = "tx_scheduler_task";

const INVALID_TASK: &str = "TYPO3\\CMS\\Scheduler\\Exception\\InvalidTaskException";
const INVALID_DATE: &str = "TYPO3\\CMS\\Scheduler\\Exception\\InvalidDateException";

/// The classes of the extension.
pub fn extension() -> Extension {
    let extension = Extension::new("scheduler").data_handler_hook(
        "TYPO3\\CMS\\Scheduler\\Hooks\\SchedulerTaskPersistenceValidator",
        hook::PersistenceValidator,
    );
    let extension = tasks::provide(extension);
    let extension = module::register(extension);
    let extension = wizard::register(extension);
    let extension = form::register(extension);
    let extension = listeners::register(extension);
    let extension = items::register(extension);
    commands::all()
        .into_iter()
        .fold(extension, Extension::command)
}

/// An exception with its code.
fn exception<T>(class: &'static str, code: i64, message: &str) -> Result<T> {
    Err(Error::new(class, code, message))
}

fn invalid_task<T>(code: i64, message: &str) -> Result<T> {
    exception(INVALID_TASK, code, message)
}

fn strtotime(text: &str, now: i64) -> Option<i64> {
    let zone = typo3_php::datetime::default_timezone();
    typo3_php::strtotime::strtotime(text, now, zone)
}
