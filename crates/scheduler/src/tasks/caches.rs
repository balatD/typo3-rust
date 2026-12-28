//! `CachingFrameworkGarbageCollectionTask`.

use typo3_database::QueryBuilder;
use typo3_extbase::command::CommandContext;
use typo3_extbase::{Error, Result};
use typo3_fluid_typo3::php::get;
use typo3_php::{Array, Value};

use super::{array, joined, on_table, parts, value};
use crate::task::{Task, TaskClass, Tasks, set, text};

pub(super) struct GarbageCollection;

const NAMESPACE: &str = "TYPO3\\CMS\\Core\\Cache\\Backend\\";

/// The backends whose `collectGarbage()` does nothing.
const WITHOUT_GARBAGE: [&str; 5] = [
    "ApcuBackend",
    "MemcachedBackend",
    "NullBackend",
    "SimpleFileBackend",
    "TransientMemoryBackend",
];

impl TaskClass for GarbageCollection {
    fn parameters(&self, _: &Array, given: &Array) -> Array {
        let backends = joined(value(given, "selectedBackends", "cache_backends"));
        array([("cache_backends", backends.as_str().into())])
    }

    fn additional_information(&self, parameters: &Array, _: &Tasks) -> Result<String> {
        Ok(parts(parameters, "cache_backends").join(", "))
    }

    fn execute(&self, task: &Task, context: &CommandContext) -> Result<bool> {
        let selected = parts(&task.parameters, "cache_backends");
        let configuration = context.extbase.services().configuration_variables();
        let path = ["SYS", "caching", "cacheConfigurations"];
        let caches = path
            .into_iter()
            .try_fold(Value::Array(configuration), |value, name| match value {
                Value::Array(array) => get(&array, name).cloned(),
                _ => None,
            });
        let Some(Value::Array(caches)) = caches else {
            return Ok(true);
        };
        for (cache, configuration) in caches.iter() {
            let backend = match configuration {
                Value::Array(configuration) => set(configuration, "backend"),
                _ => None,
            };
            let database = format!("{NAMESPACE}Typo3DatabaseBackend");
            let backend = backend.map_or(database, |backend| text(Some(backend)));
            if !selected.contains(&backend) {
                continue;
            }
            match backend.strip_prefix(NAMESPACE) {
                Some("Typo3DatabaseBackend") => {
                    collect(context, &format!("cache_{}", text(Some(&cache.to_value()))))?;
                }
                Some(name) if WITHOUT_GARBAGE.contains(&name) => {}
                _ => return Err(Error::unsupported(format!("the cache backend {backend}"))),
            }
        }
        Ok(true)
    }
}

/// `Typo3DatabaseBackend::collectGarbage()`: expired entries with their tags, and tags without an entry.
fn collect(context: &CommandContext, cache: &str) -> Result<()> {
    let tags = format!("{cache}_tags");
    let now = context.extbase.services().exec_time();
    on_table(context, cache, |on| {
        let expr = on.query().expr();
        let without_tags = |rows: QueryBuilder| -> Result<()> {
            for row in rows.fetch_all()? {
                let mut delete = on.query();
                delete.delete(&tags);
                let identifier = delete.create_named_parameter(row["identifier"].clone());
                delete.and_where(expr.eq("identifier", &identifier));
                delete.execute_statement()?;
            }
            Ok(())
        };
        let mut expired = on.query();
        expired.select(&["identifier"]).from(cache, None);
        let time = expired.create_named_parameter(now);
        expired.and_where(expr.lt("expires", &time));
        expired.group_by(&["identifier"]);
        without_tags(expired)?;
        let mut delete = on.query();
        delete.delete(cache);
        let time = delete.create_named_parameter(now);
        delete.and_where(expr.lt("expires", &time));
        delete.execute_statement()?;

        let mut orphans = on.query();
        orphans
            .select(&["tags.identifier"])
            .from(&tags, Some("tags"));
        let identifier = orphans.quote_identifier("cache.identifier");
        orphans.left_join(cache, "cache", expr.eq("tags.identifier", &identifier));
        orphans.and_where(expr.is_null("cache.identifier"));
        orphans.group_by(&["tags.identifier"]);
        without_tags(orphans)
    })
}
