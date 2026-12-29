//! MariaDB and MySQL: `AbstractMySQLPlatform` of Doctrine DBAL with the platform classes of
//! TYPO3, and what `ConnectionMigrator` normalizes for them.

use std::collections::HashMap;

use indexmap::IndexMap;
use typo3_database::{Connection, Platform, Row};
use typo3_datahandler::php;
use typo3_php::Value;

use crate::Error;
use crate::migrator::{Current, CurrentTable};
use crate::platform::{Target, default_declaration, invalid_type, set_declaration};
use crate::table::{Column, Index, Table, Type};

/// The length Doctrine reads for `LONGTEXT` and `LONGBLOB`.
pub(crate) const LONG: i64 = 2147483647;

/// Whether TYPO3 gives the column the character set of the table: `StringType` and `TextType`.
fn has_charset(column_type: Type) -> bool {
    matches!(column_type, Type::String | Type::Text | Type::Guid)
}

/// `applyDefaultOptionsToTable()`, `applyDefaultPlatformOptionsToColumns()`,
/// `normalizeDecimalTypeColumnDefaultValue()` and `normalizeTableForMariaDBOrMySQL()`.
pub(crate) fn normalize(mut table: Table, target: &Target) -> Table {
    for name in ["charset", "collation"] {
        if let Some(value) = target.default_option(name)
            && !table.options.contains_key(name)
        {
            table.options.insert(name.into(), value.into());
        }
    }
    let engine = target.default_option("engine").unwrap_or("InnoDB");
    for (name, value) in [("engine", engine), ("row_format", "Dynamic")] {
        if !table.options.contains_key(name) {
            table.options.insert(name.into(), value.into());
        }
    }
    let default = |name: &str| {
        target
            .default_option(name)
            .filter(|value| !value.is_empty())
    };
    for column in table.columns_mut() {
        if has_charset(column.column_type) {
            if let Some(collation) = default("collation")
                && column.collation.as_deref().is_none_or(str::is_empty)
            {
                column.collation = Some(collation.into());
            }
            if let Some(charset) = default("charset")
                && column.charset.as_deref().is_none_or(str::is_empty)
            {
                column.charset = Some(charset.into());
            }
        }
        if column.column_type == Type::Decimal && (column.not_null || !column.default.is_null()) {
            let number = typo3_php::format::number_format(
                php::float(&column.default),
                column.scale,
                b".",
                b"",
            );
            column.default = Value::from(String::from_utf8_lossy(&number).into_owned());
        }
        match column.column_type {
            Type::String | Type::Guid | Type::Binary => {
                column.length = Some(column.length.unwrap_or(255).min(4000));
            }
            Type::Blob | Type::Text => column.length = Some(column.length.unwrap_or(LONG)),
            _ => {}
        }
    }
    table
}

fn type_declaration(column: &Column, target: &Target) -> Result<String, Error> {
    let unsigned = if column.unsigned { " UNSIGNED" } else { "" };
    let integer = |name: &str| {
        let counting = if column.auto_increment {
            " AUTO_INCREMENT"
        } else {
            ""
        };
        format!("{name}{unsigned}{counting}")
    };
    let length = column.length.filter(|length| *length != 0);
    let by_length = |names: [&str; 4]| {
        match length {
            Some(..=255) => names[0],
            Some(..=65535) => names[1],
            Some(..=16777215) => names[2],
            _ => names[3],
        }
        .to_string()
    };
    let with_length = |name: &str| match column.length {
        Some(length) => Ok(format!("{name}({length})")),
        None => Err(invalid_type(column, target)),
    };
    Ok(match column.column_type {
        Type::SmallInt => integer("SMALLINT"),
        Type::Integer => integer("INT"),
        Type::BigInt => integer("BIGINT"),
        Type::Boolean => "TINYINT".into(),
        Type::Binary if column.fixed => match column.length {
            Some(length) => format!("BINARY({length})"),
            None => "BINARY".into(),
        },
        Type::Binary => with_length("VARBINARY")?,
        Type::Blob => by_length(["TINYBLOB", "BLOB", "MEDIUMBLOB", "LONGBLOB"]),
        Type::Date => "DATE".into(),
        Type::DateTime => "DATETIME".into(),
        Type::Time => "TIME".into(),
        Type::Decimal => match column.precision {
            Some(precision) => format!("NUMERIC({precision}, {}){unsigned}", column.scale),
            None => return Err(invalid_type(column, target)),
        },
        Type::Float => format!("DOUBLE PRECISION{unsigned}"),
        Type::SmallFloat => format!("FLOAT{unsigned}"),
        Type::Text => by_length(["TINYTEXT", "TEXT", "MEDIUMTEXT", "LONGTEXT"]),
        Type::String if column.fixed => match column.length {
            Some(length) => format!("CHAR({length})"),
            None => "CHAR".into(),
        },
        Type::String => with_length("VARCHAR")?,
        Type::Enum => {
            let values: Vec<String> = column.values.iter().map(|v| target.literal(v)).collect();
            format!("ENUM({})", values.join(", "))
        }
        Type::Set => set_declaration(column, target),
        Type::Json => "JSON".into(),
        Type::Guid => "CHAR(36)".into(),
    })
}

/// `MySQLDefaultValueDeclarationSQLOverrideTrait`: MySQL takes defaults of texts, JSON and blobs
/// only as expressions.
fn mysql_default(column: &Column, target: &Target) -> String {
    if !matches!(column.column_type, Type::Text | Type::Json | Type::Blob) {
        return default_declaration(column, target);
    }
    match &column.default {
        Value::Null if column.not_null => String::new(),
        Value::Null => " DEFAULT (NULL)".into(),
        Value::Int(_) | Value::Float(_) => format!(" DEFAULT ({})", php::string(&column.default)),
        value => format!(" DEFAULT ({})", target.literal(&php::string(value))),
    }
}

/// The comment with the type TYPO3 stores in it, as the database has it.
pub(crate) fn stored_comment(column: &Column) -> String {
    match column.column_type {
        Type::Guid => format!("{}(DC2Type:guid)", column.comment),
        _ => column.comment.clone(),
    }
}

pub(crate) fn declaration(column: &Column, target: &Target) -> Result<String, Error> {
    let mut sql = type_declaration(column, target)?;
    // MariaDB keeps JSON as a text with a collation, which `MariaDBPlatform` leaves out
    let is_text = column.column_type != Type::Json || target.platform != Platform::MariaDb;
    let (charset, collation) = match is_text {
        true => (column.charset.as_deref(), column.collation.as_deref()),
        false => (None, None),
    };
    if let Some(charset) = charset.filter(|c| !c.is_empty()) {
        sql += &format!(" CHARACTER SET {charset}");
    }
    sql += &if target.platform == Platform::MySql {
        mysql_default(column, target)
    } else {
        default_declaration(column, target)
    };
    if column.not_null {
        sql += " NOT NULL";
    }
    if let Some(collation) = collation.filter(|c| !c.is_empty()) {
        sql += &format!(" COLLATE {}", target.quote(collation));
    }
    let comment = stored_comment(column);
    if !comment.is_empty() {
        sql += &format!(" COMMENT {}", target.literal(&comment));
    }
    Ok(sql)
}

const KEYWORDS: [(&str, &str); 6] = [
    ("mysql", include_str!("keywords/mysql.txt")),
    ("mysql80", include_str!("keywords/mysql80.txt")),
    ("mysql84", include_str!("keywords/mysql84.txt")),
    ("mariadb", include_str!("keywords/mariadb.txt")),
    ("mariadb117", include_str!("keywords/mariadb117.txt")),
    ("mariadb123", include_str!("keywords/mariadb123.txt")),
];

/// The reserved words of the platform class `AbstractMySQLDriver` chooses for the server.
pub(crate) fn is_keyword(word: &str, target: &Target) -> bool {
    let (major, minor, _) = target.version;
    let list = match target.platform {
        Platform::MariaDb if (major, minor) >= (12, 3) => "mariadb123",
        Platform::MariaDb if (major, minor) >= (11, 7) => "mariadb117",
        Platform::MariaDb => "mariadb",
        _ if (major, minor) >= (8, 4) => "mysql84",
        _ if major >= 8 => "mysql80",
        _ => "mysql",
    };
    let word = word.to_uppercase();
    let (_, words) = KEYWORDS.iter().find(|(name, _)| *name == list).unwrap();
    words.lines().any(|keyword| keyword == word)
}

/// `Index::getQuotedColumns()`: the column of an index is only quoted when it is a reserved word.
/// A column with a length is never one, so MariaDB and MySQL refuse reserved words there.
fn index_columns(index: &Index, target: &Target) -> String {
    let columns = index.columns.iter().map(|column| {
        let parts = column.split('.').map(|part| {
            if is_keyword(part, target) {
                target.quote(part)
            } else {
                part.to_string()
            }
        });
        parts.collect::<Vec<_>>().join(".")
    });
    crate::table::unique(columns).join(", ")
}

/// `getCreateIndexSQLFlags()`.
fn index_kind(index: &Index) -> &'static str {
    if index.unique {
        "UNIQUE "
    } else if index.fulltext {
        "FULLTEXT "
    } else if index.spatial {
        "SPATIAL "
    } else {
        ""
    }
}

pub(crate) fn add_index_sql(table: &str, index: &Index, target: &Target) -> String {
    add_index_on(&target.quote(table), index, target)
}

/// `getCreateIndexSQL()` for a table name that is quoted already, or not.
pub(crate) fn add_index_on(table: &str, index: &Index, target: &Target) -> String {
    let columns = index_columns(index, target);
    if index.primary {
        return format!("ALTER TABLE {table} ADD PRIMARY KEY ({columns})");
    }
    format!(
        "CREATE {}INDEX {} ON {table} ({columns})",
        index_kind(index),
        target.quote(&index.name)
    )
}

/// `getPreAlterTableAlterPrimaryKeySQL()` and `getPreAlterTableAlterIndexForeignKeySQL()`: a
/// counting column has to be in a key, so it stops counting before its primary key changes.
pub(crate) fn without_auto_increment(
    table: &CurrentTable,
    index: &Index,
    target: &Target,
) -> Result<Vec<String>, Error> {
    if !index.primary {
        return Ok(Vec::new());
    }
    let counting = |name: &str| {
        let mut columns = table.columns.iter();
        let found = columns.find(|(column, _)| column.eq_ignore_ascii_case(name));
        found.and_then(|(_, column)| column.as_ref().ok().filter(|column| column.auto_increment))
    };
    let mut columns: Vec<&Column> = index
        .columns
        .iter()
        .filter_map(|name| counting(name))
        .collect();
    let primary = table.indexes.iter().find(|index| index.primary);
    for name in primary.into_iter().flat_map(|primary| &primary.columns) {
        if let Some(column) = counting(name)
            && !index.columns.contains(name)
        {
            columns.push(column);
        }
    }
    let mut statements = Vec::new();
    for column in columns {
        let mut column = target_normalized(column);
        column.auto_increment = false;
        statements.push(format!(
            "ALTER TABLE {} MODIFY {} {}",
            soft_quote(&table.name, target),
            soft_quote(&column.name, target),
            declaration(&column, target)?
        ));
    }
    Ok(statements)
}

/// An integer column has neither character set nor collation.
fn target_normalized(column: &Column) -> Column {
    let mut column = column.clone();
    column.charset = None;
    column.collation = None;
    column
}

/// `buildTableOptions()`.
fn table_options(table: &Table, target: &Target) -> String {
    let option = |name: &str| table.options.get(name);
    let mut options = Vec::new();
    if let Some(charset) = option("charset") {
        options.push(format!("DEFAULT CHARACTER SET {charset}"));
    }
    if let Some(collation) = option("collation") {
        options.push(format!("COLLATE {}", target.quote(collation)));
    }
    if let Some(engine) = option("engine") {
        options.push(format!("ENGINE = {engine}"));
    }
    if let Some(start) = option("auto_increment") {
        options.push(format!("AUTO_INCREMENT = {start}"));
    }
    if !table.comment.is_empty() {
        options.push(format!("COMMENT = {} ", target.literal(&table.comment)));
    }
    if let Some(format) = option("row_format") {
        options.push(format!("ROW_FORMAT = {format}"));
    }
    options.join(" ")
}

/// `_getCreateTableSQL()`.
pub(crate) fn create_sql(table: &Table, target: &Target) -> Result<Vec<String>, Error> {
    let mut fields = Vec::new();
    for column in table.columns() {
        fields.push(format!(
            "{} {}",
            target.quote(&column.name),
            declaration(column, target)?
        ));
    }
    for index in table.indexes().filter(|index| !index.primary) {
        fields.push(format!(
            "{}INDEX {} ({})",
            index_kind(index),
            target.quote(&index.name),
            index_columns(index, target)
        ));
    }
    if let Some(primary) = table.primary_key() {
        fields.push(format!("PRIMARY KEY ({})", index_columns(primary, target)));
    }
    let mut sql = format!(
        "CREATE TABLE {} ({})",
        target.quote(&table.name),
        fields.join(", ")
    );
    let options = table_options(table, target);
    if !options.is_empty() {
        sql += &format!(" {options}");
    }
    Ok(vec![sql])
}

/// What `MySQL\Comparator` asks the server about character sets.
#[derive(Default)]
pub(crate) struct Charsets {
    /// `@@character_set_database` and `@@collation_database`.
    database: (String, String),
    /// The default collation of each character set.
    collations: HashMap<String, String>,
    /// The character set of each collation.
    charsets: HashMap<String, String>,
}

impl Charsets {
    fn load(connection: &Connection) -> Result<Self, Error> {
        let pairs = |sql: &str| -> Result<HashMap<String, String>, Error> {
            let rows = connection.fetch_all(sql, &[])?;
            Ok(rows
                .iter()
                .filter(|row| !row["name"].is_null() && !row["value"].is_null())
                .map(|row| (row["name"].as_string(), row["value"].as_string()))
                .collect())
        };
        let database = connection.fetch_all(
            "SELECT @@character_set_database AS name, @@collation_database AS value",
            &[],
        )?;
        Ok(Self {
            database: database
                .first()
                .map(|row| (row["name"].as_string(), row["value"].as_string()))
                .unwrap_or_default(),
            collations: pairs(
                "SELECT CHARACTER_SET_NAME AS name, DEFAULT_COLLATE_NAME AS value FROM information_schema.CHARACTER_SETS",
            )?,
            charsets: pairs(
                "SELECT COLLATION_NAME AS name, CHARACTER_SET_NAME AS value FROM information_schema.COLLATIONS",
            )?,
        })
    }

    /// The other half of a character set or a collation.
    fn complete(
        &self,
        charset: Option<String>,
        collation: Option<String>,
    ) -> (Option<String>, Option<String>) {
        match (charset, collation) {
            (None, Some(collation)) => (self.charsets.get(&collation).cloned(), Some(collation)),
            (Some(charset), None) => {
                let collation = self.collations.get(&charset).cloned();
                (Some(charset), collation)
            }
            both => both,
        }
    }

    /// `normalizeTable()`: a column without the character set and the collation it has from
    /// its table, whose options are `options`.
    pub(crate) fn normalized(&self, column: &Column, options: &IndexMap<String, String>) -> Column {
        let option = |name: &str| options.get(name).cloned();
        let table = match self.complete(option("charset"), option("collation")) {
            (None, None) => (Some(self.database.0.clone()), Some(self.database.1.clone())),
            table => table,
        };
        let mut column = column.clone();
        let (charset, collation) = self.complete(column.charset.take(), column.collation.take());
        column.charset = charset.filter(|charset| Some(charset) != table.0.as_ref());
        column.collation = collation.filter(|collation| Some(collation) != table.1.as_ref());
        column
    }
}

/// The statement for other options of a table: `compareTableOptions()` of TYPO3's comparator and
/// `getCustomAlterTableSQLEngineOptions()`.
pub(crate) fn table_options_sql(
    current: &CurrentTable,
    expected: &Table,
    target: &Target,
) -> Option<String> {
    if !target.platform.is_mysql_like() {
        return None;
    }
    let changed = |name: &str| {
        let value = expected.options.get(name)?;
        (current.options.get(name) != Some(value)).then_some(value)
    };
    let mut options = String::new();
    if let Some(engine) = changed("engine") {
        options += &format!(" ENGINE = {engine}");
    }
    if let Some(format) = changed("row_format") {
        options += &format!(" ROW_FORMAT = {format}");
    } else if changed("engine").is_some()
        && let Some(format) = current.options.get("row_format")
    {
        options += &format!(" ROW_FORMAT = {format}");
    }
    if let Some(charset) = changed("charset") {
        options += &format!(" DEFAULT CHARACTER SET = {charset}");
    }
    if let Some(collation) = changed("collation") {
        options += &format!(" COLLATE = {collation}");
    }
    (!options.is_empty())
        .then(|| format!("ALTER TABLE {}{options}", soft_quote(&current.name, target)))
}

fn soft_quote(name: &str, target: &Target) -> String {
    target.soft_quote(name)
}

const MARIADB_ESCAPES: [(&str, &str); 12] = [
    ("\\0", "\0"),
    ("\\'", "'"),
    ("\\\"", "\""),
    ("\\b", "\x08"),
    ("\\n", "\n"),
    ("\\r", "\r"),
    ("\\t", "\t"),
    ("\\Z", "\x1a"),
    ("\\\\", "\\"),
    ("\\%", "%"),
    ("\\_", "_"),
    ("''", "'"),
];

/// `strtr()` with pairs: at each place the longest key wins. All keys here have two bytes.
fn unescape(text: &str, pairs: &[(&str, &str)]) -> String {
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(character) = rest.chars().next() {
        match pairs.iter().find(|(from, _)| rest.starts_with(from)) {
            Some((from, to)) => {
                result += to;
                rest = &rest[from.len()..];
            }
            None => {
                result.push(character);
                rest = &rest[character.len_utf8()..];
            }
        }
    }
    result
}

/// `getMariaDBColumnDefault()`.
fn mariadb_default(default: &str) -> Option<String> {
    if default == "NULL" {
        return None;
    }
    if default.len() >= 2 && default.starts_with('\'') && default.ends_with('\'') {
        // The pattern of the original does not match a text with a line break
        let text = &default[1..default.len() - 1];
        if !text.contains('\n') {
            return Some(unescape(text, &MARIADB_ESCAPES));
        }
    }
    Some(
        match default {
            "current_timestamp()" => "CURRENT_TIMESTAMP",
            "curdate()" => "CURRENT_DATE",
            "curtime()" => "CURRENT_TIME",
            other => other,
        }
        .to_string(),
    )
}

/// `getMySQLTextAndBlobColumnDefault()`: MySQL stores such a default as an expression like
/// `_utf8mb4\'text\'`.
fn mysql_expression_default(default: &str) -> Option<String> {
    if default == "NULL" {
        return None;
    }
    let mut default = default;
    if default.starts_with('_')
        && let Some(quote) = default.find('\'')
    {
        default = &default[quote.saturating_sub(1)..];
    }
    if default == "\\'\\'" {
        return Some(String::new());
    }
    let trimmed = php::trim(default);
    if let Some(text) = trimmed
        .strip_prefix("\\'")
        .and_then(|text| text.strip_suffix("\\'"))
        .filter(|text| !text.contains('\n'))
    {
        let text = unescape(text, &MARIADB_ESCAPES);
        return Some(unescape(&text, &[("\\'", "'"), ("\\\"", "\"")]));
    }
    Some(default.to_string())
}

/// `parseEnumExpression()`: the values of `enum('a','b')`.
fn values(column_type: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut rest = column_type;
    while let Some(start) = rest.find('\'') {
        rest = &rest[start + 1..];
        let mut value = String::new();
        loop {
            match rest.find('\'') {
                Some(end) if rest[end + 1..].starts_with('\'') => {
                    value += &rest[..=end];
                    rest = &rest[end + 2..];
                }
                Some(end) => {
                    value += &rest[..end];
                    rest = &rest[end + 1..];
                    break;
                }
                None => return values,
            }
        }
        values.push(value);
    }
    values
}

/// `_getPortableTableColumnDefinition()` of TYPO3's `MySQLSchemaManager`, `Err` with the type
/// of the server for one Doctrine does not know.
fn column(row: &Row, target: &Target) -> Result<Column, String> {
    let text = |name: &str| row[name].as_string();
    let number =
        |name: &str| (!row[name].is_null()).then(|| row[name].as_string().parse().unwrap_or(0));
    let declared = text("column_type");
    let db_type = text("type").to_ascii_lowercase();
    let mut comment = if row["comment"].is_null() {
        None
    } else {
        Some(text("comment"))
    };
    let mut column_type = match db_type.as_str() {
        "bigint" => Type::BigInt,
        "binary" | "varbinary" => Type::Binary,
        "blob" | "longblob" | "mediumblob" | "tinyblob" => Type::Blob,
        "char" | "string" | "varchar" => Type::String,
        "date" | "year" => Type::Date,
        "datetime" | "timestamp" => Type::DateTime,
        "decimal" | "numeric" => Type::Decimal,
        "double" | "real" => Type::Float,
        "enum" => Type::Enum,
        "float" => Type::SmallFloat,
        "int" | "integer" | "mediumint" => Type::Integer,
        "json" => Type::Json,
        "longtext" | "mediumtext" | "text" | "tinytext" => Type::Text,
        "set" => Type::Set,
        "smallint" => Type::SmallInt,
        "time" => Type::Time,
        "tinyint" => Type::Boolean,
        _ => return Err(declared),
    };
    // `ColumnTypeCommentMethodsTrait`: the comment can name the type
    if let Some(text) = &comment
        && let Some(start) = text.find("(DC2Type:")
        && let Some(length) = text[start + 9..].find(')').filter(|length| *length > 0)
    {
        let name = &text[start + 9..start + 9 + length];
        if name != "guid" {
            return Err(format!("{declared} (DC2Type:{name})"));
        }
        column_type = Type::Guid;
        comment = Some(text.replace("(DC2Type:guid)", ""));
    }
    let mut column = Column::new(text("field"), column_type);
    column.length = match db_type.as_str() {
        "char" | "varchar" => number("character_maximum_length"),
        "binary" | "varbinary" => number("character_octet_length"),
        "tinytext" | "tinyblob" => Some(255),
        "text" | "blob" => Some(65535),
        "mediumtext" | "mediumblob" => Some(16777215),
        // `buildExistingSchemaDefinitions()`
        _ if matches!(column_type, Type::Text | Type::Blob) => Some(LONG),
        _ => None,
    };
    if matches!(
        db_type.as_str(),
        "float" | "double" | "real" | "numeric" | "decimal"
    ) {
        column.precision = number("numeric_precision");
        column.scale = number("numeric_scale").unwrap_or(0);
    }
    column.fixed = matches!(db_type.as_str(), "char" | "binary");
    if matches!(db_type.as_str(), "enum" | "set") {
        column.values = values(&declared);
    }
    let default = (!row["default"].is_null()).then(|| text("default"));
    let default = match default {
        None => None,
        Some(default) if target.platform == Platform::MariaDb => mariadb_default(&default),
        Some(default) if matches!(column_type, Type::Text | Type::Blob | Type::Json) => {
            mysql_expression_default(&default)
        }
        Some(default) => Some(default),
    };
    column.default = default.map_or(Value::Null, Value::from);
    column.unsigned = declared.contains("unsigned");
    column.not_null = text("nullable") != "YES";
    column.auto_increment = text("extra").contains("auto_increment");
    column.comment = comment.unwrap_or_default();
    column.charset = (!row["characterset"].is_null()).then(|| text("characterset"));
    column.collation = (!row["collation"].is_null()).then(|| text("collation"));
    Ok(column)
}

/// `MySQLSchemaManager` of Doctrine DBAL and of TYPO3: the tables of the connected database.
pub(crate) fn introspect(connection: &Connection, target: &Target) -> Result<Current, Error> {
    let name = |row: &Row| row["table_name"].as_string();
    let rows = connection.fetch_all(
        "SELECT TABLE_NAME AS table_name FROM information_schema.TABLES WHERE TABLE_SCHEMA = DATABASE() AND TABLE_TYPE = 'BASE TABLE' ORDER BY TABLE_NAME",
        &[],
    )?;
    let mut tables: IndexMap<String, CurrentTable> = rows
        .iter()
        .map(|row| {
            let table = CurrentTable {
                name: name(row),
                ..CurrentTable::default()
            };
            (name(row), table)
        })
        .collect();

    // MariaDB has no JSON type: a text with this constraint is one
    let column_type = match target.platform {
        Platform::MariaDb => {
            "IF(c.DATA_TYPE = 'longtext' AND EXISTS(SELECT * FROM information_schema.CHECK_CONSTRAINTS i_c WHERE i_c.CONSTRAINT_SCHEMA = DATABASE() AND i_c.TABLE_NAME = c.TABLE_NAME AND i_c.CHECK_CLAUSE = CONCAT('json_valid(`', c.COLUMN_NAME, '`)')), 'json', c.DATA_TYPE)"
        }
        _ => "c.DATA_TYPE",
    };
    let rows = connection.fetch_all(
        &format!(
            "SELECT c.TABLE_NAME AS table_name, c.COLUMN_NAME AS field, {column_type} AS type, c.COLUMN_TYPE AS column_type, c.CHARACTER_MAXIMUM_LENGTH AS character_maximum_length, c.CHARACTER_OCTET_LENGTH AS character_octet_length, c.NUMERIC_PRECISION AS numeric_precision, c.NUMERIC_SCALE AS numeric_scale, c.IS_NULLABLE AS nullable, c.COLUMN_DEFAULT AS `default`, c.EXTRA AS extra, c.COLUMN_COMMENT AS comment, c.CHARACTER_SET_NAME AS characterset, c.COLLATION_NAME AS collation FROM information_schema.COLUMNS c WHERE c.TABLE_SCHEMA = DATABASE() ORDER BY c.TABLE_NAME, c.ORDINAL_POSITION"
        ),
        &[],
    )?;
    for row in &rows {
        if let Some(table) = tables.get_mut(&name(row)) {
            let field = row["field"].as_string();
            table.columns.push((field, column(row, target)));
        }
    }

    let rows = connection.fetch_all(
        "SELECT TABLE_NAME AS table_name, NON_UNIQUE AS non_unique, INDEX_NAME AS key_name, COLUMN_NAME AS column_name, SUB_PART AS sub_part, INDEX_TYPE AS index_type FROM information_schema.STATISTICS WHERE TABLE_SCHEMA = DATABASE() ORDER BY TABLE_NAME, SEQ_IN_INDEX",
        &[],
    )?;
    for row in &rows {
        let Some(table) = tables.get_mut(&name(row)) else {
            continue;
        };
        let key = row["key_name"].as_string();
        let kind = row["index_type"].as_string();
        let position = match table.indexes.iter().position(|index| index.name == key) {
            Some(position) => position,
            None => {
                table.indexes.push(Index {
                    name: key.clone(),
                    unique: row["non_unique"].as_string() == "0",
                    primary: key == "PRIMARY",
                    fulltext: kind.contains("FULLTEXT"),
                    spatial: !kind.contains("FULLTEXT") && kind.contains("SPATIAL"),
                    ..Index::default()
                });
                table.indexes.len() - 1
            }
        };
        let mut column = row["column_name"].as_string();
        // The prefix length belongs to the name, as in the tables of `ext_tables.sql`
        if !row["sub_part"].is_null() && !kind.contains("SPATIAL") {
            column += &format!("({})", row["sub_part"].as_string());
        }
        table.indexes[position].columns.push(column);
    }

    // `getTableOptions()`: MariaDB from 10.10 names collations of several character sets fully
    let full = connection.fetch_all(
        "SELECT COUNT(*) AS count FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = 'information_schema' AND TABLE_NAME = 'COLLATION_CHARACTER_SET_APPLICABILITY' AND COLUMN_NAME = 'FULL_COLLATION_NAME'",
        &[],
    )?;
    let collation_name = match full.first().map(|row| row["count"].as_string()).as_deref() {
        Some("0") | None => "COLLATION_NAME",
        Some(_) => "FULL_COLLATION_NAME",
    };
    let rows = connection.fetch_all(
        &format!(
            "SELECT t.TABLE_NAME AS table_name, t.ENGINE AS engine, t.ROW_FORMAT AS row_format, t.TABLE_COLLATION AS collation, t.TABLE_COMMENT AS comment, ccsa.CHARACTER_SET_NAME AS charset FROM information_schema.TABLES t INNER JOIN information_schema.COLLATION_CHARACTER_SET_APPLICABILITY ccsa ON ccsa.{collation_name} = t.TABLE_COLLATION WHERE t.TABLE_TYPE = 'BASE TABLE' AND t.TABLE_SCHEMA = DATABASE()"
        ),
        &[],
    )?;
    for row in &rows {
        let Some(table) = tables.get_mut(&name(row)) else {
            continue;
        };
        for (option, column) in [
            ("engine", "engine"),
            ("collation", "collation"),
            ("charset", "charset"),
            ("comment", "comment"),
            ("row_format", "row_format"),
            ("collate", "collation"),
        ] {
            if !row[column].is_null() {
                table.options.insert(option.into(), row[column].as_string());
            }
        }
    }

    let views = crate::migrator::strings(
        connection,
        "SELECT TABLE_NAME AS name FROM information_schema.VIEWS WHERE TABLE_SCHEMA = DATABASE()",
        "name",
    )?;
    Ok(Current {
        tables: tables.into_values().collect(),
        views,
        charsets: Charsets::load(connection)?,
    })
}

/// The columns of the type `YEAR`, which Doctrine takes for dates, with their tables.
pub(crate) fn year_columns(connection: &Connection) -> Result<Vec<(String, String)>, Error> {
    let rows = connection.fetch_all(
        "SELECT TABLE_NAME AS table_name, COLUMN_NAME AS field FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = DATABASE() AND DATA_TYPE = 'year'",
        &[],
    )?;
    let names = |row: &Row| (row["table_name"].as_string(), row["field"].as_string());
    Ok(rows.iter().map(names).collect())
}

/// `SHOW CREATE TABLE` of every table, then of every view.
pub(crate) fn stored_schema(connection: &Connection) -> Result<Vec<String>, Error> {
    let rows = connection.fetch_all(
        "SELECT TABLE_NAME AS name, TABLE_TYPE AS type FROM information_schema.TABLES WHERE TABLE_SCHEMA = DATABASE() ORDER BY TABLE_TYPE, TABLE_NAME",
        &[],
    )?;
    let quote = |name: &str| Platform::MySql.quote_single_identifier(name);
    let mut statements = Vec::new();
    for row in &rows {
        let sql = format!("SHOW CREATE TABLE {}", quote(&row["name"].as_string()));
        let created = connection.fetch_all(&sql, &[])?;
        // The second column: "Create Table" or "Create View"
        let statement = created.first().and_then(|row| row.values().nth(1));
        statements.extend(statement.map(|statement| statement.as_string()));
    }
    Ok(statements)
}
