//! `SchemaMigrator::parseCreateTableStatements()` and
//! `ConnectionMigrator::normalizeTablesForTargetConnection()`: the tables an instance should have.

use std::collections::HashSet;

use indexmap::IndexMap;
use typo3_core::Tca;
use typo3_database::Platform;
use typo3_datahandler::schema::{Schema, SchemaFactory};

use crate::Error;
use crate::parser::parse;
use crate::platform::Target;
use crate::table::{Column, Index, Table, Type, unique};
use crate::tca::{SystemFields, Tables, enrich};

/// The tables of the statements (see [`crate::reader`]) and the TCA, as SQLite stores them.
pub fn expected_tables(statements: &[String], tca: &Tca) -> Result<Vec<Table>, Error> {
    expected_tables_for(statements, tca, &Target::sqlite())
}

/// The tables of the statements and the TCA, as the database of `target` stores them.
pub fn expected_tables_for(
    statements: &[String],
    tca: &Tca,
    target: &Target,
) -> Result<Vec<Table>, Error> {
    let schemata = SchemaFactory::new(tca);
    let mut tables = Tables::new();
    for statement in statements {
        let definition = parse(statement).map_err(|error| {
            let message = format!("{} in statement: \n{statement}", error.message);
            Error::new(1476171315, message)
        })?;
        let table = Table::from_definition(&definition)?;
        match tables.get_mut(&table.name) {
            Some(current) => *current = merge(current, table)?,
            None => {
                tables.insert(table.name.clone(), table);
            }
        }
    }
    for name in schemata.names() {
        if !tables.contains_key(&name) {
            tables.insert(name.clone(), Table::new(name));
        }
    }
    enrich(&mut tables, &schemata, target.platform)?;

    let mut names = HashSet::new();
    let mut result = Vec::new();
    for (name, mut table) in tables {
        if let Some(schema) = schemata.get(&name) {
            table = with_system_fields_first(table, schema)?;
        }
        assert_index_columns(&table)?;
        if !names.insert(name.to_ascii_lowercase()) {
            let schema = match target.platform {
                Platform::PostgreSql => "public.",
                _ => "",
            };
            let message = format!("The table with name \"{schema}{name}\" already exists.");
            return Err(Error::new(0, message));
        }
        result.push(target.normalize(table));
    }
    Ok(result)
}

/// `mergeTableDefinitions()`: a later definition of a field or index replaces the first one.
fn merge(current: &Table, table: Table) -> Result<Table, Error> {
    let mut columns: IndexMap<&str, &Column> = IndexMap::new();
    for column in current.columns().chain(table.columns()) {
        columns.insert(&column.name, column);
    }
    let mut indexes: IndexMap<&str, &Index> = IndexMap::new();
    for index in current.indexes().chain(table.indexes()) {
        indexes.insert(&index.name, index);
    }
    let mut merged = Table::new(&current.name);
    merged.comment = if table.comment.is_empty() {
        current.comment.clone()
    } else {
        table.comment.clone()
    };
    merged.options = current.options.clone();
    merged.options.extend(table.options.clone());
    for column in columns.into_values() {
        merged.add_column(column.clone())?;
    }
    for index in indexes.into_values() {
        merged.add_index(index.clone())?;
    }
    Ok(merged)
}

/// `ensureDefaultTCAFieldsAreOrdered()`.
fn with_system_fields_first(table: Table, schema: &Schema) -> Result<Table, Error> {
    let fields = SystemFields::new(schema)?;
    let mut names = vec!["uid".to_string(), "pid".to_string()];
    names.extend(
        [
            fields.created_at,
            fields.updated_at,
            fields.deleted,
            fields.disabled,
            fields.start_time,
            fields.end_time,
            fields.user_group,
            fields.sorting,
            fields.description,
            fields.edit_lock,
            fields.ancestor,
        ]
        .into_iter()
        .flatten(),
    );
    if let Some(language) = schema.language() {
        names.extend([
            language.language_field,
            language.translation_origin_pointer_field,
            "l10n_state".to_string(),
        ]);
        names.extend(language.translation_source_field);
        names.extend(language.diff_source_field);
    }
    if schema.is_workspace_aware() {
        names.extend(["t3ver_wsid", "t3ver_oid", "t3ver_state", "t3ver_stage"].map(String::from));
    }
    let (first, other): (Vec<&Column>, Vec<&Column>) = table
        .columns()
        .partition(|column| names.contains(&column.name));
    let mut ordered = Table::new(&table.name);
    ordered.comment = table.comment.clone();
    for column in first.into_iter().chain(other) {
        ordered.add_column(column.clone())?;
    }
    for index in table.indexes() {
        ordered.add_index(index.clone())?;
    }
    Ok(ordered)
}

/// The column of an index without its length.
pub(crate) fn column_name(column: &str) -> &str {
    column
        .strip_suffix(')')
        .and_then(|column| column.rsplit_once('('))
        .filter(|(_, length)| {
            !length.is_empty() && length.bytes().all(|byte| byte.is_ascii_digit())
        })
        .map_or(column, |(name, _)| name)
}

/// `assertIndexesCoverDeclaredColumnsOnly()`.
fn assert_index_columns(table: &Table) -> Result<(), Error> {
    for index in table.indexes() {
        for column in index.columns.iter().map(|column| column_name(column)) {
            if !table.has_column(column) {
                let message = format!(
                    "[Semantic Error] Index \"{}\" of table \"{}\" is defined over column \"{column}\", which the table does not have.",
                    index.name, table.name
                );
                return Err(Error::new(1786292528, message));
            }
        }
    }
    Ok(())
}

/// `normalizeTableForSQLite()` and `normalizeTableIndex()`: a single integer primary key counts
/// up, index names are unique in the database and SQLite has no index lengths.
pub(crate) fn for_sqlite(mut table: Table) -> Table {
    let primary = table.primary_key().map(|index| index.columns.clone());
    if let Some([name]) = primary.as_deref()
        && let Some(column) = table
            .columns_mut()
            .find(|c| c.name.eq_ignore_ascii_case(name))
        && column.column_type == Type::Integer
    {
        column.auto_increment = true;
    }
    let name = table.name.clone();
    table.replace_indexes(|index| {
        let hash = crc32fast::hash(format!("{name}_{}", index.name).as_bytes());
        Index {
            name: format!("{}_{hash:08x}", index.name),
            columns: unique(index.columns.iter().map(|c| column_name(c).to_string())),
            ..index
        }
    });
    table
}
