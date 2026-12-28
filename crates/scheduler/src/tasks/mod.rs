//! The tasks of the extension itself.

mod caches;
mod files;
pub(crate) mod tables;

use typo3_core::Tca;
use typo3_database::{Connection, QueryBuilder, Restrictions};
use typo3_extbase::command::CommandContext;
use typo3_extbase::{Error, Extension, Result};
use typo3_fluid_typo3::php::{get, to_int};
use typo3_php::{Array, Value};

use crate::scheduler::{message, with_tasks};
use crate::task::{TaskDefinition, set, text};

pub(crate) const NAMESPACE: &str = "TYPO3\\CMS\\Scheduler\\Task\\";

pub(crate) fn provide(extension: Extension) -> Extension {
    let class = |name: &str| format!("{NAMESPACE}{name}");
    let garbage = tables::TableGarbageCollection { batch: 10000 };
    extension
        .provide(TaskDefinition::new(
            &class("CachingFrameworkGarbageCollectionTask"),
            caches::GarbageCollection,
        ))
        .provide(TaskDefinition::new(
            &class("FileStorageExtractionTask"),
            files::Extraction,
        ))
        .provide(TaskDefinition::new(
            &class("FileStorageIndexingTask"),
            files::Indexing,
        ))
        .provide(TaskDefinition::new(
            &class("IpAnonymizationTask"),
            tables::IpAnonymization,
        ))
        .provide(TaskDefinition::new(
            &class("OptimizeDatabaseTableTask"),
            tables::Optimization,
        ))
        .provide(TaskDefinition::new(
            &class("RecyclerGarbageCollectionTask"),
            files::RecyclerGarbageCollection,
        ))
        .provide(TaskDefinition::new(
            &class("TableGarbageCollectionTask"),
            garbage,
        ))
}

/// `$parameters[$old] ?? $parameters[$name]`: the property a task had before its columns, or the column.
fn value<'a>(parameters: &'a Array, old: &str, name: &str) -> Option<&'a Value> {
    set(parameters, old).or_else(|| set(parameters, name))
}

fn int(parameters: &Array, old: &str, name: &str, default: i64) -> i64 {
    value(parameters, old, name).map_or(default, to_int)
}

fn array<const N: usize>(values: [(&str, Value); N]) -> Array {
    values.into_iter().collect()
}

/// A list as the text that is stored, without empty parts unless it is an array already.
fn joined(value: Option<&Value>) -> String {
    let list = value.map(|value| crate::task::list(value, true));
    let list = list.unwrap_or_default();
    let parts: Vec<String> = list.values().map(|part| text(Some(part))).collect();
    parts.join(",")
}

fn parts(parameters: &Array, name: &str) -> Vec<String> {
    let list = crate::task::list(get(parameters, name).unwrap_or(&"".into()), true);
    list.values().map(|part| text(Some(part))).collect()
}

fn failed<T>(class: &str, code: i64, message: impl AsRef<str>) -> Result<T> {
    let message = format!("{NAMESPACE}{class} {}", message.as_ref());
    Err(Error::new("RuntimeException", code, message))
}

/// `time()`.
fn now(context: &CommandContext) -> Result<i64> {
    with_tasks(context.extbase, context.host, |tasks| Ok(tasks.time()))
}

/// The connection of a table.
struct Table<'t> {
    connection: &'t Connection,
    tca: &'t Tca,
}

impl<'t> Table<'t> {
    fn query(&self) -> QueryBuilder<'t> {
        QueryBuilder::new(self.connection, self.tca, Restrictions::default())
    }
}

/// Runs statements on the table, without restrictions. Tables on another connection are not supported.
fn on_table<T>(
    context: &CommandContext,
    table: &str,
    run: impl FnOnce(&Table) -> Result<T>,
) -> Result<T> {
    let configuration = context.extbase.services().configuration_variables();
    if let Some(Value::Array(database)) = get(&configuration, "DB")
        && let Some(Value::Array(mapping)) = get(database, "TableMapping")
        && set(mapping, table).is_some_and(|connection| text(Some(connection)) != "Default")
    {
        return Err(Error::unsupported(format!(
            "the table {table} on another connection"
        )));
    }
    let services = context.extbase.services();
    let (connection, tca) = (services.connection(), services.tca());
    run(&Table {
        connection: &connection,
        tca: &tca,
    })
}

/// A database error of a table as the exception of the task.
fn table_error<T>(class: &str, code: i64, table: &str, result: Result<T>) -> Result<T> {
    result.or_else(|error| {
        let what = message(&error);
        failed(
            class,
            code,
            format!("failed for table {table} with error: {what}"),
        )
    })
}
