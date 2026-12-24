//! `SqlReader` and the listeners of `AlterTableDefinitionStatementsEvent` in the system
//! extensions: tables of the caching framework and the full text index of indexed_search.

use std::path::Path;

use serde_json::Value as Json;
use typo3_core::PackageManager;

use crate::{Error, unsupported};

const CACHE_SQL: &str = "Resources/Private/Sql/Cache/Backend/Typo3DatabaseBackend";

/// Cache backends of the core that need no tables.
const OTHER_CACHE_BACKENDS: [&str; 7] = [
    "ApcuBackend",
    "FileBackend",
    "MemcachedBackend",
    "NullBackend",
    "RedisBackend",
    "SimpleFileBackend",
    "TransientMemoryBackend",
];

/// `getTablesDefinitionString()`: the `ext_tables.sql` of the active packages in loading order.
/// `conf_vars` is `$GLOBALS['TYPO3_CONF_VARS']`.
pub fn tables_definition(packages: &PackageManager, conf_vars: &Json) -> Result<String, Error> {
    let mut definitions = Vec::new();
    for package in &packages.active {
        let file = Path::new(&package.path).join("ext_tables.sql");
        if file.exists() {
            definitions.push(read(&file)?);
        }
    }
    definitions.push(cache_tables(packages, conf_vars)?);
    let configuration = &conf_vars["EXTENSIONS"]["indexed_search"]["useMysqlFulltext"];
    if packages.is_active("indexed_search") && typo3_core::tca::php_bool(configuration) {
        definitions.push(
            "CREATE TABLE index_fulltext (\nfulltextdata mediumtext,\nFULLTEXT fulltextdata (fulltextdata),\n) ENGINE=MyISAM;"
                .into(),
        );
    }
    Ok(definitions.join("\n\n"))
}

/// `Cache\DatabaseSchemaService::getCachingFrameworkRequiredDatabaseSchema()`.
fn cache_tables(packages: &PackageManager, conf_vars: &Json) -> Result<String, Error> {
    let mut definitions = String::new();
    let configurations = &conf_vars["SYS"]["caching"]["cacheConfigurations"];
    let mut templates = None;
    for (name, configuration) in configurations.as_object().into_iter().flatten() {
        let backend = configuration["backend"]
            .as_str()
            .unwrap_or("TYPO3\\CMS\\Core\\Cache\\Backend\\Typo3DatabaseBackend")
            .trim_start_matches('\\');
        match backend.strip_prefix("TYPO3\\CMS\\Core\\Cache\\Backend\\") {
            Some("Typo3DatabaseBackend") => {}
            Some(backend) if OTHER_CACHE_BACKENDS.contains(&backend) => continue,
            _ => {
                return Err(unsupported(format!(
                    "backend {backend} of the cache {name}"
                )));
            }
        }
        if templates.is_none() {
            let core = packages
                .get("core")
                .ok_or_else(|| Error::new(0, "The extension core is not active."))?;
            let template =
                |kind: &str| read(&Path::new(&core.path).join(format!("{CACHE_SQL}{kind}.sql")));
            templates = Some((template("Cache")?, template("Tags")?));
        }
        if let Some((cache, tags)) = &templates {
            definitions += &format!(
                "\n{}\n\n{}\n",
                cache.replace("###CACHE_TABLE###", &format!("cache_{name}")),
                tags.replace("###TAGS_TABLE###", &format!("cache_{name}_tags"))
            );
        }
    }
    Ok(definitions)
}

fn read(file: &Path) -> Result<String, Error> {
    std::fs::read_to_string(file)
        .map_err(|error| Error::new(0, format!("{}: {error}", file.display())))
}

/// `getCreateTableStatementArray()`: the `CREATE TABLE` statements, each on one line.
pub fn create_table_statements(sql: &str) -> Vec<String> {
    let mut statements = Vec::new();
    let mut statement = String::new();
    let mut in_comment = false;
    for line in sql.split('\n') {
        let line = typo3_datahandler::php::trim(line);
        let comment = line.starts_with("/*");
        if line.is_empty()
            || line.starts_with('#')
            || line.starts_with("--")
            || comment
            || in_comment
        {
            in_comment = (in_comment || comment) && !line.ends_with("*/");
            continue;
        }
        statement += line;
        if line.ends_with(';') {
            let complete = std::mem::take(&mut statement);
            if complete
                .get(..12)
                .is_some_and(|start| start.eq_ignore_ascii_case("CREATE TABLE"))
            {
                statements.push(complete);
            }
        } else {
            statement.push(' ');
        }
    }
    // Text after the last semicolon is always a statement, which the parser then rejects
    if !statement.is_empty() {
        statements.push(statement);
    }
    statements
}
