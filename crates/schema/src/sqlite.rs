//! `SQLiteSchemaManager`: the tables of an SQLite database as Doctrine DBAL reads them.

use typo3_database::{Connection, Row, Value};
use typo3_php::pcre::{preg_match, preg_quote, preg_replace};

use crate::Error;
use crate::migrator::{Current, CurrentTable, strings};
use crate::table::{Column, Index, Type, quote};

pub(crate) fn introspect(connection: &Connection) -> Result<Current, Error> {
    let views = strings(
        connection,
        "SELECT name FROM sqlite_master WHERE type = 'view'",
        "name",
    )?;
    let rows = connection.fetch_all(
        "SELECT name, sql FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        &[],
    )?;
    let mut tables = Vec::new();
    for row in &rows {
        tables.push(table(connection, row)?);
    }
    Ok(Current {
        tables,
        views,
        ..Current::default()
    })
}

/// `SQLiteSchemaManager`: the columns and indexes of a table, without collations.
fn table(connection: &Connection, row: &Row) -> Result<CurrentTable, Error> {
    let name = row["name"].as_string();
    let sql = row["sql"].as_string();
    let table = quote(&name);
    let rows = connection.fetch_all(&format!("PRAGMA table_info({table})"), &[])?;
    let integer_keys: Vec<String> = rows
        .iter()
        .filter(|row| row["pk"].as_int() != 0 && row["type"].as_string() == "INTEGER")
        .map(|row| row["name"].as_string())
        .collect();
    let mut columns = Vec::new();
    for row in &rows {
        let field = row["name"].as_string();
        let column = column(row).map(|mut column| {
            column.auto_increment = integer_keys == [field.as_str()];
            column.comment = comment(&field, &sql);
            column
        });
        columns.push((field, column.ok_or_else(|| row["type"].as_string())));
    }

    let mut indexes = Vec::new();
    let mut primary: Vec<&Row> = rows.iter().filter(|row| row["pk"].as_int() > 0).collect();
    primary.sort_by_key(|row| row["pk"].as_int());
    if !primary.is_empty() {
        indexes.push(Index {
            name: "primary".into(),
            columns: primary.iter().map(|row| row["name"].as_string()).collect(),
            unique: true,
            primary: true,
            ..Index::default()
        });
    }
    for row in connection.fetch_all(&format!("PRAGMA index_list({table})"), &[])? {
        let index = row["name"].as_string();
        if index.starts_with("sqlite_") {
            continue;
        }
        let pragma = format!("PRAGMA index_info({})", quote(&index));
        indexes.push(Index {
            name: index,
            columns: strings(connection, &pragma, "name")?,
            unique: row["unique"].as_int() == 1,
            primary: false,
            ..Index::default()
        });
    }
    Ok(CurrentTable {
        name,
        columns,
        indexes,
        ..CurrentTable::default()
    })
}

/// `_getPortableTableColumnDefinition()`, `None` for unknown types.
fn column(row: &Row) -> Option<Column> {
    let declared = row["type"].as_string().to_ascii_lowercase();
    let (name, numbers) = match declared.split_once('(') {
        Some((name, rest)) => {
            let numbers: Result<Vec<i64>, _> = rest
                .strip_suffix(')')?
                .split(',')
                .map(|number| number.trim().parse())
                .collect();
            (name.trim(), numbers.ok()?)
        }
        None => (declared.as_str(), Vec::new()),
    };
    let type_name = name.replace(" unsigned", "");
    let column_type = match type_name.as_str() {
        "bigint" | "bigserial" => Type::BigInt,
        "blob" => Type::Blob,
        "boolean" | "tinyint" => Type::Boolean,
        "char" | "image" | "longvarchar" | "ntext" | "nvarchar" | "string" | "varchar"
        | "varchar2" => Type::String,
        "clob" | "longtext" | "mediumtext" | "text" | "tinytext" => Type::Text,
        "date" => Type::Date,
        "datetime" | "timestamp" => Type::DateTime,
        "decimal" | "numeric" => Type::Decimal,
        "double" | "double precision" | "float" => Type::Float,
        "int" | "integer" | "mediumint" | "serial" => Type::Integer,
        "json" => Type::Json,
        "real" => Type::SmallFloat,
        "smallint" => Type::SmallInt,
        "time" => Type::Time,
        "uuid" => Type::Guid,
        _ => return None,
    };
    let mut column = Column::new(row["name"].as_string(), column_type);
    match numbers[..] {
        [] => {}
        [length] => column.length = Some(length),
        [precision, scale] => (column.precision, column.scale) = (Some(precision), scale),
        _ => return None,
    }
    if column_type == Type::Decimal && column.precision.is_none() {
        return None;
    }
    column.unsigned = type_name != name;
    column.fixed = type_name == "char";
    column.not_null = row["notnull"].as_int() == 1;
    let default = row["dflt_value"].as_string();
    if row["dflt_value"] != Value::Null && default != "NULL" {
        let text = default
            .strip_prefix('\'')
            .and_then(|text| text.strip_suffix('\''));
        column.default = text
            .map_or(default.clone(), |text| text.replace("''", "'"))
            .into();
    }
    Some(column)
}

/// `parseColumnCommentFromSQL()`.
fn comment(column: &str, sql: &str) -> String {
    if !sql.contains("--") {
        return String::new();
    }
    let quoted =
        |name: &str| String::from_utf8_lossy(&preg_quote(name.as_bytes(), Some(b'/'))).into_owned();
    let pattern = format!(
        r"{{[\s(,](?:\W{}\W|\W{}\W)(?:\([^)]*?\)|[^,(])*?,?((?:(?!\n))(?:\s*--[^\n]*\n?)+)}}i",
        quoted(column),
        quoted(&quote(column))
    );
    let Ok(Some(found)) = preg_match(pattern.as_bytes(), sql.as_bytes()) else {
        return String::new();
    };
    let comment = String::from_utf8_lossy(found.get(1).unwrap_or_default()).into_owned();
    preg_replace(
        br"{^\s*--}m",
        b"",
        comment.trim_end_matches('\n').as_bytes(),
        -1,
    )
    .map(|comment| String::from_utf8_lossy(&comment).into_owned())
    .unwrap_or(comment)
}
