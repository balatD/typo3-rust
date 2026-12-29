//! The tables of a database as they are, for another database, also one of another system.

use std::collections::HashMap;

use typo3_database::{Connection, Platform};
use typo3_php::Value;

use crate::expected::column_name;
use crate::platform::Target;
use crate::table::{Column, Index, Table, Type};
use crate::{Error, mysql, postgres, sqlite};

/// The longest text column MariaDB and MySQL take into an index without a length.
const INDEXED: i64 = 768;
/// The longest `VARCHAR` of the original; longer texts get a text type.
const LONGEST_STRING: i64 = 4000;

/// A table of a database without what only its system has.
#[derive(Debug, Clone)]
pub struct StoredTable {
    pub table: Table,
    /// Columns whose type Doctrine does not know, with the type.
    pub unknown: Vec<(String, String)>,
    /// The length of the longest value in columns of texts whose type sets no limit, by the
    /// lower-case name, see [`measure`]. Characters of a `VARCHAR`, bytes elsewhere.
    pub longest: HashMap<String, i64>,
}

/// All tables of a database, and the names of its views.
pub fn stored_tables(connection: &Connection) -> Result<(Vec<StoredTable>, Vec<String>), Error> {
    let target = Target::of(connection)?;
    let current = match target.platform {
        Platform::Sqlite => sqlite::introspect(connection)?,
        Platform::MariaDb | Platform::MySql => mysql::introspect(connection, &target)?,
        Platform::PostgreSql => postgres::introspect(connection, &target)?,
    };
    let years = match target.platform.is_mysql_like() {
        true => mysql::year_columns(connection)?,
        false => Vec::new(),
    };
    let mut tables = Vec::new();
    for current in current.tables {
        let mut table = Table::new(&current.name);
        table.comment = current.options.get("comment").cloned().unwrap_or_default();
        let mut unknown = Vec::new();
        for (name, column) in current.columns {
            match column {
                Ok(mut column) => {
                    let key = (current.name.clone(), name);
                    if years.contains(&key) {
                        column.column_type = Type::SmallInt;
                        column.length = None;
                    }
                    table.add_column(neutral_column(column))?;
                }
                Err(declared) => unknown.push((name, declared)),
            }
        }
        for index in current.indexes {
            if index.condition.is_none()
                && (index.columns.iter()).all(|column| table.has_column(column_name(column)))
            {
                table.add_index(neutral_index(&current.name, index))?;
            }
        }
        tables.push(StoredTable {
            table,
            unknown,
            longest: HashMap::new(),
        });
    }
    Ok((tables, current.views))
}

/// Finds the longest values of a table, as SQLite and PostgreSQL have texts without a limit, and
/// SQLite ignores the limit of a `VARCHAR`.
pub fn measure(connection: &Connection, stored: &mut StoredTable) -> Result<(), Error> {
    if connection.platform().is_mysql_like() {
        return Ok(());
    }
    let mut names = Vec::new();
    let mut fields = Vec::new();
    for column in stored.table.columns() {
        let name = connection.quote_identifier(&column.name);
        let length = match (column.column_type, connection.platform()) {
            (Type::String, _) => format!("LENGTH({name})"),
            (Type::Text | Type::Blob | Type::Binary, Platform::Sqlite) => {
                format!("LENGTH(CAST({name} AS BLOB))")
            }
            (Type::Text | Type::Blob | Type::Binary, _) => format!("OCTET_LENGTH({name})"),
            _ => continue,
        };
        fields.push(format!("MAX({length}) AS l{}", names.len()));
        names.push(column.name.to_ascii_lowercase());
    }
    if fields.is_empty() {
        return Ok(());
    }
    let table = connection.quote_identifier(&stored.table.name);
    let sql = format!("SELECT {} FROM {table}", fields.join(", "));
    let rows = connection.fetch_all(&sql, &[])?;
    let values = rows.first().map(|row| row.values()).into_iter().flatten();
    stored.longest = names
        .into_iter()
        .zip(values.map(|value| value.as_int()))
        .collect();
    Ok(())
}

pub(crate) fn neutral_column(mut column: Column) -> Column {
    // The comparison by bytes has a meaning, language rules are those of the new database.
    // JSON of MariaDB is a text with it, which is no part of the type.
    let is_binary = column.collation.as_deref() == Some("utf8mb4_bin")
        && matches!(column.column_type, Type::String | Type::Text);
    column.charset = is_binary.then(|| "utf8mb4".into());
    column.collation = is_binary.then(|| "utf8mb4_bin".into());
    // Every TINYINT of MariaDB and MySQL is read as a boolean, whatever it holds.
    if column.column_type == Type::Boolean {
        column.column_type = Type::SmallInt;
        column.default = match typo3_datahandler::php::string(&column.default).as_str() {
            "true" => Value::Int(1),
            "false" => Value::Int(0),
            _ => column.default,
        };
    }
    column
}

/// The names of indexes of SQLite and PostgreSQL end with a hash that belongs to the table.
fn neutral_index(table: &str, mut index: Index) -> Index {
    if index.primary {
        index.name = "primary".into();
        return index;
    }
    if let Some((name, hash)) = index.name.rsplit_once('_')
        && hash
            == format!(
                "{:08x}",
                crc32fast::hash(format!("{table}_{name}").as_bytes())
            )
    {
        index.name = name.to_string();
    }
    index
}

impl StoredTable {
    /// The table for another database. What an instance expects there (`expected`) decides about
    /// the columns it knows, except that none gets shorter; other columns come after them.
    pub fn for_target(&self, expected: Option<&Table>, target: &Target) -> Result<Table, Error> {
        let Some(expected) = expected else {
            let mut table = self.table.clone();
            for column in table.columns_mut() {
                let measured = self.longest.get(&column.name.to_ascii_lowercase());
                if let Some(longest) = measured.filter(|longest| **longest > limit(column)) {
                    column.length = Some(*longest);
                }
            }
            return Ok(target.normalize(portable(table, target)));
        };
        let mut table = expected.clone();
        for column in table.columns_mut() {
            let Some(stored) = self.table.column(&column.name) else {
                continue;
            };
            if !has_limit(column.column_type) || !has_limit(stored.column_type) {
                continue;
            }
            let measured = self.longest.get(&column.name.to_ascii_lowercase());
            let longest = measured.copied().unwrap_or_else(|| limit(stored));
            if longest > limit(column) {
                column.length = Some(longest);
                column.column_type = match column.column_type {
                    Type::String if longest > LONGEST_STRING => Type::Text,
                    Type::Binary if longest > LONGEST_STRING => Type::Blob,
                    other => other,
                };
            }
        }
        let additional = portable(self.table.clone(), target);
        for column in additional.columns() {
            if !table.has_column(&column.name) {
                let mut column = column.clone();
                column.auto_increment = false;
                table.add_column(column)?;
            }
        }
        Ok(table)
    }
}

/// Whether MariaDB and MySQL limit the length of the type.
fn has_limit(column_type: Type) -> bool {
    matches!(
        column_type,
        Type::String | Type::Text | Type::Binary | Type::Blob
    )
}

fn limit(column: &Column) -> i64 {
    match (column.column_type, column.length) {
        (_, Some(length)) => length,
        (Type::String | Type::Binary, None) => 255,
        _ => mysql::LONG,
    }
}

/// Replaces what the target has no counterpart for.
fn portable(mut table: Table, target: &Target) -> Table {
    let primary: Vec<String> = table
        .primary_key()
        .map(|index| index.columns.clone())
        .unwrap_or_default();
    let is_mysql_like = target.platform.is_mysql_like();
    for column in table.columns_mut() {
        let is_primary = primary.len() == 1 && primary[0].eq_ignore_ascii_case(&column.name);
        column.auto_increment &= is_primary;
        if !is_mysql_like {
            column.charset = None;
            column.collation = None;
            if column.column_type == Type::Set {
                let length: usize = column.values.iter().map(|v| v.chars().count() + 1).sum();
                column.column_type = Type::String;
                column.length = Some(length as i64);
            }
        }
        if column.column_type == Type::String && column.length.unwrap_or(255) > LONGEST_STRING {
            column.column_type = Type::Text;
        }
        // PostgreSQL has no year zero
        let default = typo3_datahandler::php::string(&column.default);
        if target.platform == Platform::PostgreSql
            && matches!(column.column_type, Type::Date | Type::DateTime)
        {
            if default.starts_with("0000-") {
                column.default = Value::Null;
            }
            column.not_null &= primary.contains(&column.name);
        }
    }
    if is_mysql_like {
        let long: Vec<String> = table
            .columns()
            .filter(|column| match column.column_type {
                Type::Text | Type::Blob | Type::Json => true,
                Type::String | Type::Binary => column.length.unwrap_or(255) > INDEXED,
                _ => false,
            })
            .map(|column| column.name.clone())
            .collect();
        table.replace_indexes(|mut index| {
            for column in &mut index.columns {
                if long.contains(column) && !index.fulltext {
                    *column += "(191)";
                }
            }
            index
        });
    }
    table
}

/// Creates a table with its indexes.
pub fn create_table(connection: &Connection, table: &Table) -> Result<(), Error> {
    for statement in Target::of(connection)?.create_sql(table)? {
        connection.execute_batch(&statement)?;
    }
    Ok(())
}

/// A table from the text `SHOW CREATE TABLE` gives on MariaDB and MySQL, as it is in their dumps:
/// the table, the names of all columns in their order, and the next id.
pub fn table_from_statement(
    statement: &str,
) -> Result<(StoredTable, Vec<String>, Option<i64>), Error> {
    let mut lines = Vec::new();
    let mut names = Vec::new();
    let mut unknown = Vec::new();
    // These programs write each column and each index into a line of its own.
    for line in statement.lines() {
        let item = line.trim();
        let Some((name, declaration)) = column_line(item) else {
            let is_constraint = item.starts_with("CONSTRAINT ") || item.starts_with("CHECK ");
            if !is_constraint {
                lines.push(line.to_string());
            }
            continue;
        };
        let declared = declaration
            .split([' ', ','])
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let base = declared.split('(').next().unwrap_or_default();
        let is_known = KNOWN_TYPES.contains(&base) && !has_word(declaration, "GENERATED");
        names.push(name.clone());
        if !is_known {
            unknown.push((name, declared));
            continue;
        }
        // Doctrine takes a year for a date
        let year = declaration[..declared.len()].to_string();
        let declaration = match base {
            "year" => &declaration.replacen(&year, "smallint", 1),
            _ => declaration,
        };
        let nullable = match has_word(declaration, "NOT NULL") {
            true => "NOT NULL",
            false => "DEFAULT NULL",
        };
        lines.push(match declaration.find(" CHECK (json_valid(") {
            Some(_) => format!("`{}` json {nullable},", name.replace('`', "``")),
            None => format!(
                "`{}` {}",
                name.replace('`', "``"),
                without_words(declaration)
            ),
        });
    }
    let mut text = lines.join("\n");
    // The last item may have been a constraint
    if let Some(end) = text.rfind("\n)")
        && text[..end].trim_end().ends_with(',')
    {
        let kept = text[..end].trim_end().trim_end_matches(',').len();
        text.replace_range(kept..end, "");
    }
    let options = text.rfind("\n)").map_or("", |end| &text[end..]);
    let next = options
        .split_once("AUTO_INCREMENT=")
        .and_then(|(_, rest)| rest.split(' ').next()?.trim_end().parse().ok());
    if let Some(end) = text.rfind("\n)") {
        text.truncate(end + 2);
        text.push(';');
    }
    let definition = crate::parser::parse(&text)?;
    let parsed = Table::from_definition(&definition)?;
    let mut table = Table::new(&parsed.name);
    for column in parsed.columns() {
        table.add_column(neutral_column(column.clone()))?;
    }
    for index in parsed.indexes() {
        if (index.columns.iter()).all(|column| table.has_column(column_name(column))) {
            table.add_index(index.clone())?;
        }
    }
    let stored = StoredTable {
        table,
        unknown,
        longest: HashMap::new(),
    };
    Ok((stored, names, next))
}

/// Whether a statement of a dump, given by its first words in capitals, only prepares a server for
/// the tables that follow. Nobody runs it.
pub fn is_dump_housekeeping(words: &[&str]) -> bool {
    matches!(
        words,
        ["DROP", "TABLE" | "VIEW" | "TRIGGER", "IF", "EXISTS", ..]
            | ["LOCK", "TABLES", ..]
            | ["UNLOCK", "TABLES"]
            | ["START", "TRANSACTION"]
            | ["BEGIN"]
            | ["COMMIT"]
            | ["CREATE", "DATABASE", ..]
            | ["ALTER", "TABLE", _, "DISABLE" | "ENABLE", "KEYS"]
    )
}

/// The types `table_from_statement()` reads.
const KNOWN_TYPES: [&str; 31] = [
    "tinyint",
    "smallint",
    "mediumint",
    "int",
    "integer",
    "bigint",
    "year",
    "decimal",
    "numeric",
    "float",
    "double",
    "real",
    "date",
    "datetime",
    "timestamp",
    "time",
    "char",
    "varchar",
    "binary",
    "varbinary",
    "tinyblob",
    "blob",
    "mediumblob",
    "longblob",
    "tinytext",
    "text",
    "mediumtext",
    "longtext",
    "enum",
    "set",
    "json",
];

/// The name and the declaration of "`name` int(11) NOT NULL,".
fn column_line(item: &str) -> Option<(String, &str)> {
    let rest = item.strip_prefix('`')?;
    let mut name = String::new();
    let mut characters = rest.char_indices().peekable();
    while let Some((index, character)) = characters.next() {
        match character {
            '`' if characters.peek().is_some_and(|(_, next)| *next == '`') => {
                characters.next();
                name.push('`');
            }
            '`' => return Some((name, rest[index + 1..].trim_start())),
            other => name.push(other),
        }
    }
    None
}

/// The parts of a declaration outside of texts, and the texts.
fn parts(declaration: &str) -> Vec<(bool, String)> {
    let mut parts = vec![(false, String::new())];
    let mut characters = declaration.chars().peekable();
    while let Some(character) = characters.next() {
        let is_text = parts.last().is_some_and(|(is_text, _)| *is_text);
        if character == '\'' && !is_text {
            parts.push((true, "'".into()));
            continue;
        }
        if let Some((_, part)) = parts.last_mut() {
            part.push(character);
            if !is_text {
                continue;
            }
            match character {
                '\\' => part.extend(characters.next()),
                '\'' if characters.peek() == Some(&'\'') => part.extend(characters.next()),
                '\'' => parts.push((false, String::new())),
                _ => {}
            }
        }
    }
    parts
}

fn has_word(declaration: &str, word: &str) -> bool {
    let mut parts = parts(declaration).into_iter();
    parts.any(|(is_text, part)| !is_text && part.to_ascii_uppercase().contains(word))
}

/// The declaration as the parser of `ext_tables.sql` knows it: without words that say nothing
/// here, with quotes doubled instead of escaped, and defaults without the parentheses of MySQL.
fn without_words(declaration: &str) -> String {
    let mut result = String::new();
    let mut is_expression = false;
    for (is_text, part) in parts(declaration) {
        if is_text {
            result += &doubled_quotes(&part);
            continue;
        }
        let mut part = part
            .replace(" /*!80023 INVISIBLE */", "")
            .replace(" INVISIBLE", "")
            .replace(" ON UPDATE current_timestamp()", "")
            .replace(" ON UPDATE CURRENT_TIMESTAMP", "")
            .replace("current_timestamp()", "CURRENT_TIMESTAMP")
            .replace(" zerofill", "")
            .replace("DEFAULT (NULL)", "DEFAULT NULL");
        if is_expression && let Some(rest) = part.strip_prefix(')') {
            part = rest.to_string();
        }
        is_expression = part.ends_with("DEFAULT (_utf8mb4");
        if is_expression {
            part.truncate(part.len() - "(_utf8mb4".len());
        }
        // Another expression cannot be computed here
        if let Some(start) = part.find("DEFAULT (") {
            let mut depth = 0;
            let end = part[start..].find(|character| {
                depth += match character {
                    '(' => 1,
                    ')' => -1,
                    _ => 0,
                };
                character == ')' && depth == 0
            });
            if let Some(end) = end {
                part.replace_range(start..=start + end, "");
            }
        }
        result += &part;
    }
    result
}

/// `'it\'s'` as `'it''s'`.
fn doubled_quotes(text: &str) -> String {
    let inner = text
        .strip_prefix('\'')
        .and_then(|text| text.strip_suffix('\''))
        .unwrap_or(text);
    let mut value = String::new();
    let mut characters = inner.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\\' => value.push(match characters.next() {
                Some('n') => '\n',
                Some('r') => '\r',
                Some('t') => '\t',
                Some('0') => '\0',
                Some(other) => other,
                None => '\\',
            }),
            '\'' => {
                characters.next_if_eq(&'\'');
                value.push('\'');
            }
            other => value.push(other),
        }
    }
    format!("'{}'", value.replace('\'', "''"))
}
