//! The `itemsProcFunc`s of the tasks.

use std::rc::Rc;

use typo3_database::Platform;
use typo3_extbase::{Error, Extbase, Extension, Result};
use typo3_fluid_typo3::php::get;
use typo3_php::array::ArrayPath;
use typo3_php::sort::compare_keys;
use typo3_php::standard::strnatcasecmp;
use typo3_php::{Array, Value};

use crate::task::{options, set, text};
use crate::tasks::NAMESPACE;
use crate::tasks::tables::{ANONYMIZATION, GARBAGE, tables};

pub(crate) fn register(extension: Extension) -> Extension {
    let name = |class: &str, method: &str| format!("{NAMESPACE}{class}->{method}");
    extension
        .items_processor(
            "TYPO3\\CMS\\Scheduler\\Service\\TaskService->getTaskTypesForTcaItems",
            task_types,
        )
        .items_processor(&name(GARBAGE, "getCleanableTables"), |extbase, _, items| {
            Ok(table_items(extbase, GARBAGE, "expirePeriod", items))
        })
        .items_processor(
            &name(ANONYMIZATION, "getAnonymizableTables"),
            |extbase, _, items| Ok(table_items(extbase, ANONYMIZATION, "ipField", items)),
        )
        .items_processor(
            &name("OptimizeDatabaseTableTask", "getOptimizableTables"),
            optimizable_tables,
        )
        .items_processor(
            &name(
                "CachingFrameworkGarbageCollectionTask",
                "getRegisteredBackends",
            ),
            cache_backends,
        )
}

fn item(label: &str, value: &str) -> Array {
    [("label", label), ("value", value)].into_iter().collect()
}

/// `getTaskTypesForTcaItems()`: adds the classes in `SC_OPTIONS/scheduler/tasks` to the types of the TCA,
/// by group and label.
fn task_types(extbase: &Rc<Extbase>, _: &Array, items: Array) -> Result<Array> {
    let fluid = extbase.services().fluid();
    let language = fluid.services().backend_language_service();
    let options = options(extbase);
    let registered = match &options {
        Some(Value::Array(options)) => options.array_at(&["tasks"]),
        _ => None,
    };
    let mut classes = Vec::new();
    for (class, registration) in registered.into_iter().flat_map(Array::iter) {
        let Value::Array(registration) = registration else {
            continue;
        };
        let value = |name: &str| text(set(registration, name));
        let group = value("extension");
        let label = format!("{} [{group}]", language.sl(&value("title"))?);
        let mut item = item(&label, "");
        item.insert("value", class.to_value());
        item.insert("group", group);
        item.insert("description", language.sl(&value("description"))?);
        classes.push((class, item));
    }
    classes.sort_by(|a, b| compare_keys(a.0, b.0).cmp(&0));
    let mut items: Vec<Value> = items.values().cloned().collect();
    items.extend(classes.into_iter().map(|(_, item)| Value::Array(item)));
    let part = |item: &Value, name: &str| match item {
        Value::Array(item) => text(set(item, name)),
        _ => String::new(),
    };
    items.sort_by(|a, b| {
        let compare = |name| {
            let (a, b) = (part(a, name), part(b, name));
            strnatcasecmp(a.as_bytes(), b.as_bytes()).cmp(&0)
        };
        compare("group").then_with(|| compare("label"))
    });
    Ok(items.into_iter().collect())
}

/// `getCleanableTables()` and `getAnonymizableTables()`.
fn table_items(extbase: &Extbase, class: &str, field: &str, mut items: Array) -> Array {
    for (table, configuration) in tables(extbase, class).iter() {
        let table = text(Some(&table.to_value()));
        let mut label = table.clone();
        for name in [field, "dateField"] {
            if let Value::Array(configuration) = configuration
                && let Some(value) = get(configuration, name).filter(|value| value.to_bool())
            {
                label.push_str(&format!(" [{name}: {}]", text(Some(value))));
            }
        }
        items.push(item(&label, &table));
    }
    items
}

/// `getOptimizableTables()`: those of MariaDB and MySQL.
fn optimizable_tables(extbase: &Rc<Extbase>, _: &Array, mut items: Array) -> Result<Array> {
    let configuration = extbase.services().configuration_variables();
    let mapping = configuration.at(&["DB", "TableMapping"]);
    if mapping.is_some_and(Value::to_bool) {
        return Err(Error::unsupported("optimizing tables on other connections"));
    }
    let connection = extbase.services().connection();
    if !matches!(connection.platform(), Platform::MariaDb | Platform::MySql) {
        return Ok(items);
    }
    let tables = connection.fetch_all(
        "SELECT TABLE_NAME AS name FROM information_schema.TABLES WHERE TABLE_TYPE = 'BASE TABLE' AND ENGINE IN ('InnoDB', 'MyISAM', 'ARCHIVE') AND TABLE_SCHEMA = DATABASE()",
        &[],
    )?;
    let mut tables: Vec<String> = tables.iter().map(|row| row["name"].as_string()).collect();
    tables.sort_unstable();
    for table in tables {
        items.push(item(&table, &table));
    }
    Ok(items)
}

/// `getRegisteredBackends()`.
fn cache_backends(extbase: &Rc<Extbase>, _: &Array, mut items: Array) -> Result<Array> {
    let configuration = extbase.services().configuration_variables();
    let caches = configuration.array_at(&["SYS", "caching", "cacheConfigurations"]);
    let mut backends = Vec::new();
    for cache in caches.into_iter().flat_map(Array::values) {
        let backend = match cache {
            Value::Array(cache) => set(cache, "backend").map(|backend| text(Some(backend))),
            _ => None,
        };
        let backend = backend
            .unwrap_or_else(|| "TYPO3\\CMS\\Core\\Cache\\Backend\\Typo3DatabaseBackend".into());
        if !backends.contains(&backend) {
            items.push(item(&backend, &backend));
            backends.push(backend);
        }
    }
    Ok(items)
}
