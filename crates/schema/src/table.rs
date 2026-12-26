//! Tables, columns and indexes of Doctrine DBAL, how `Parser\TableBuilder` creates them from a
//! `CREATE TABLE` statement, and their SQL for SQLite (`SQLitePlatform`).

use indexmap::IndexMap;
use typo3_datahandler::php;
use typo3_php::Value;

use crate::parser::{ColumnDefinition, CreateTable, IndexDefinition, Item};
use crate::{Error, unsupported};

/// The Doctrine types of the parser, the TCA and of existing SQLite columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Type {
    SmallInt,
    Integer,
    BigInt,
    Boolean,
    Binary,
    Blob,
    Date,
    DateTime,
    Time,
    Decimal,
    Float,
    SmallFloat,
    Text,
    String,
    Enum,
    Set,
    Json,
    Guid,
}

#[derive(Debug, Clone)]
pub struct Column {
    pub name: String,
    pub column_type: Type,
    pub length: Option<i64>,
    pub precision: Option<i64>,
    pub scale: i64,
    pub unsigned: bool,
    pub fixed: bool,
    pub not_null: bool,
    /// `Value::Null` for none.
    pub default: Value,
    pub auto_increment: bool,
    pub comment: String,
    /// The values of `ENUM` and `SET`.
    pub values: Vec<String>,
    /// Of text columns on MariaDB and MySQL.
    pub charset: Option<String>,
    pub collation: Option<String>,
}

impl Column {
    pub fn new(name: impl Into<String>, column_type: Type) -> Self {
        Self {
            name: name.into(),
            column_type,
            length: None,
            precision: None,
            scale: 0,
            unsigned: false,
            fixed: false,
            not_null: true,
            default: Value::Null,
            auto_increment: false,
            comment: String::new(),
            values: Vec::new(),
            charset: None,
            collation: None,
        }
    }

    /// `getColumnDeclarationSQL()` without name, collation and comment.
    pub(crate) fn declaration(&self) -> Result<String, Error> {
        let mut sql = self.type_declaration()?;
        sql += &self.default_declaration();
        if self.not_null {
            sql += " NOT NULL";
        }
        Ok(sql)
    }

    /// The declaration for a new table. Migrations set the collation of every text column.
    fn create_sql(&self) -> Result<String, Error> {
        let mut sql = format!("{} {}", quote(&self.name), self.declaration()?);
        if matches!(
            self.column_type,
            Type::String | Type::Text | Type::Json | Type::Guid
        ) {
            sql += " COLLATE \"BINARY\"";
        }
        if !self.comment.is_empty() {
            sql += &format!(" {}", comment_sql(&self.comment));
        }
        Ok(sql)
    }

    /// The statement that adds the column to an existing table.
    pub(crate) fn add_sql(&self, table: &str) -> Result<String, Error> {
        // SQLite appends the text to the statement of the table, so a comment cannot be at the end
        Ok(format!(
            "ALTER TABLE {} ADD COLUMN {} {}{}",
            quote(table),
            quote(&self.name),
            comment_sql(&self.comment),
            self.declaration()?
        ))
    }

    fn type_declaration(&self) -> Result<String, Error> {
        let integer = |name: &str| {
            if self.auto_increment {
                "INTEGER PRIMARY KEY AUTOINCREMENT".to_string()
            } else if self.unsigned {
                format!("{name} UNSIGNED")
            } else {
                name.to_string()
            }
        };
        let with_length = |name: &str, length: Option<i64>| match length {
            Some(length) => format!("{name}({length})"),
            None => name.to_string(),
        };
        Ok(match self.column_type {
            Type::SmallInt => integer("SMALLINT"),
            Type::Integer => integer("INTEGER"),
            Type::BigInt => integer("BIGINT"),
            Type::Boolean => "BOOLEAN".into(),
            Type::Binary | Type::Blob => "BLOB".into(),
            Type::Date => "DATE".into(),
            Type::DateTime => "DATETIME".into(),
            Type::Time => "TIME".into(),
            Type::Decimal => match self.precision {
                Some(precision) => format!("NUMERIC({precision}, {})", self.scale),
                None => {
                    let message = format!("Column \"{}\" has invalid type", quote(&self.name));
                    return Err(Error::new(0, message));
                }
            },
            Type::Float => "DOUBLE PRECISION".into(),
            Type::SmallFloat => "REAL".into(),
            Type::Text => "CLOB".into(),
            Type::String if self.fixed => with_length("CHAR", self.length),
            Type::String => with_length("VARCHAR", self.length),
            Type::Enum => {
                let length = self.values.iter().map(|value| value.chars().count()).max();
                with_length("VARCHAR", length.map(|length| length as i64))
            }
            Type::Set => {
                let values: Vec<String> = self.values.iter().map(|v| quote_literal(v)).collect();
                format!("SET({})", values.join(", "))
            }
            Type::Json => "JSON".into(),
            Type::Guid => "UUID".into(),
        })
    }

    /// `getDefaultValueDeclarationSQL()`.
    fn default_declaration(&self) -> String {
        if self.default.is_null() {
            return if self.not_null { "" } else { " DEFAULT NULL" }.into();
        }
        let text = php::string(&self.default);
        let unquoted = match self.column_type {
            Type::SmallInt | Type::Integer | Type::BigInt => true,
            Type::DateTime => text == "CURRENT_TIMESTAMP",
            Type::Time => text == "CURRENT_TIME",
            Type::Date => text == "CURRENT_DATE",
            _ => matches!(self.default, Value::Int(_) | Value::Float(_)),
        };
        if unquoted {
            format!(" DEFAULT {text}")
        } else {
            format!(" DEFAULT {}", quote_literal(&text))
        }
    }
}

/// An index; the names of its columns may end with a length like `title(10)`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Index {
    pub name: String,
    pub columns: Vec<String>,
    pub unique: bool,
    pub primary: bool,
    pub fulltext: bool,
    pub spatial: bool,
    /// The `WHERE` of a partial index on PostgreSQL, which no expected index has.
    pub condition: Option<String>,
}

impl Index {
    pub(crate) fn create_sql(&self, table: &str) -> String {
        format!(
            "CREATE {}INDEX {} ON {} ({})",
            if self.unique { "UNIQUE " } else { "" },
            quote(&self.name),
            quote(table),
            quote_list(&self.columns)
        )
    }

    /// Whether `Comparator::diffIndex()` finds no difference.
    pub(crate) fn equals(&self, other: &Index) -> bool {
        self.unique == other.unique
            && self.primary == other.primary
            && self.condition == other.condition
            && self.columns.len() == other.columns.len()
            && (self.columns.iter().zip(&other.columns)).all(|(a, b)| a.eq_ignore_ascii_case(b))
    }
}

#[derive(Debug, Clone)]
pub struct Table {
    pub name: String,
    pub comment: String,
    /// `engine`, `charset`, `collate`, `collation`, `auto_increment` and `row_format`, which
    /// only MariaDB and MySQL use.
    pub options: IndexMap<String, String>,
    /// By lower-case name.
    columns: IndexMap<String, Column>,
    /// By lower-case name.
    indexes: IndexMap<String, Index>,
}

impl Table {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            comment: String::new(),
            options: IndexMap::new(),
            columns: IndexMap::new(),
            indexes: IndexMap::new(),
        }
    }

    pub fn columns(&self) -> impl Iterator<Item = &Column> {
        self.columns.values()
    }

    pub(crate) fn columns_mut(&mut self) -> impl Iterator<Item = &mut Column> {
        self.columns.values_mut()
    }

    pub fn column(&self, name: &str) -> Option<&Column> {
        self.columns.get(&name.to_ascii_lowercase())
    }

    pub fn has_column(&self, name: &str) -> bool {
        self.column(name).is_some()
    }

    pub fn indexes(&self) -> impl Iterator<Item = &Index> {
        self.indexes.values()
    }

    pub(crate) fn replace_indexes(&mut self, replace: impl Fn(Index) -> Index) {
        let indexes = std::mem::take(&mut self.indexes).into_values().map(replace);
        self.indexes = indexes
            .map(|index| (index.name.to_ascii_lowercase(), index))
            .collect();
    }

    pub fn index(&self, name: &str) -> Option<&Index> {
        self.indexes.get(&name.to_ascii_lowercase())
    }

    pub fn primary_key(&self) -> Option<&Index> {
        self.indexes().find(|index| index.primary)
    }

    pub fn add_column(&mut self, column: Column) -> Result<(), Error> {
        let key = column.name.to_ascii_lowercase();
        if self.columns.contains_key(&key) {
            let message = format!(
                "The column \"{key}\" on table \"{}\" already exists.",
                self.name
            );
            return Err(Error::new(0, message));
        }
        self.columns.insert(key, column);
        Ok(())
    }

    pub fn add_index(&mut self, index: Index) -> Result<(), Error> {
        if index.primary && self.primary_key().is_some() {
            let message = format!(
                "Primary key was already defined on table \"{}\".",
                self.name
            );
            return Err(Error::new(0, message));
        }
        let key = index.name.to_ascii_lowercase();
        if self.indexes.contains_key(&key) {
            let message = format!(
                "An index with name \"{key}\" was already defined on table \"{}\".",
                self.name
            );
            return Err(Error::new(0, message));
        }
        self.indexes.insert(key, index);
        Ok(())
    }

    pub fn set_primary_key(&mut self, columns: &[&str]) -> Result<(), Error> {
        for column in columns {
            if !self.has_column(column) {
                let (name, length) = match column.split_once('(') {
                    Some((name, _)) => (name, &column[name.len()..]),
                    None => (*column, ""),
                };
                let message = format!(
                    "There is no column with name \"`{name}`{length}\" on table \"{}\".",
                    self.name
                );
                return Err(Error::new(0, message));
            }
        }
        self.add_index(Index {
            name: "primary".into(),
            columns: unique(columns.iter().map(|column| column.to_string())),
            unique: true,
            primary: true,
            ..Index::default()
        })?;
        for column in columns {
            if let Some(column) = self.columns.get_mut(&column.to_ascii_lowercase()) {
                column.not_null = true;
            }
        }
        Ok(())
    }

    /// `getCreateTableSQL()`: the table and its indexes.
    pub(crate) fn create_sql(&self) -> Result<Vec<String>, Error> {
        if self.columns.is_empty() {
            let message = format!("No columns specified for table \"{}\".", self.name);
            return Err(Error::new(0, message));
        }
        let mut fields = Vec::new();
        for column in self.columns() {
            fields.push(column.create_sql()?);
        }
        // The declaration of an AUTOINCREMENT column contains the primary key
        if let Some(primary) = self.primary_key()
            && !self.columns().any(|column| column.auto_increment)
        {
            fields.push(format!("PRIMARY KEY ({})", quote_list(&primary.columns)));
        }
        let mut statements = vec![format!(
            "CREATE TABLE {} {}({})",
            quote(&self.name),
            comment_sql(&self.comment),
            fields.join(", ")
        )];
        let indexes = self.indexes().filter(|index| !index.primary);
        statements.extend(indexes.map(|index| index.create_sql(&self.name)));
        Ok(statements)
    }

    /// `TableBuilder::create()`. Options of the storage engine have no meaning for SQLite.
    pub fn from_definition(definition: &CreateTable) -> Result<Self, Error> {
        let mut table = Self::new(definition.name.replace(['`', '"', '[', ']'], ""));
        if table.name.contains('.') {
            return Err(unsupported(format!("table name \"{}\"", table.name)));
        }
        if let Some(comment) = definition.options.get("comment").filter(|c| c.to_bool()) {
            table.comment = php::string(comment);
        }
        // `buildTableOptions()`
        for (option, name) in [
            ("engine", "engine"),
            ("character_set", "charset"),
            ("collation", "collate"),
            ("auto_increment", "auto_increment"),
            ("row_format", "row_format"),
        ] {
            if let Some(value) = definition.options.get(option).filter(|v| v.to_bool()) {
                table.options.insert(name.into(), php::string(value));
            }
        }
        for item in &definition.items {
            match item {
                Item::Column(column) => table.define_column(column)?,
                Item::Index(index) => table.define_index(index)?,
                Item::ForeignKey(_) => return Err(table.foreign_key()),
            }
        }
        Ok(table)
    }

    fn foreign_key(&self) -> Error {
        unsupported(format!("foreign key of table \"{}\"", self.name))
    }

    fn define_column(&mut self, item: &ColumnDefinition) -> Result<(), Error> {
        let data_type = &item.data_type;
        let column_type = match data_type.name {
            "TinyInt" | "SmallInt" | "Year" => Type::SmallInt,
            "MediumInt" | "Integer" => Type::Integer,
            "BigInt" => Type::BigInt,
            "Binary" | "VarBinary" => Type::Binary,
            "TinyBlob" | "Blob" | "MediumBlob" | "LongBlob" => Type::Blob,
            "Date" => Type::Date,
            "Timestamp" | "DateTime" => Type::DateTime,
            "Numeric" | "Decimal" => Type::Decimal,
            "Real" | "Float" | "Double" => Type::Float,
            "Time" => Type::Time,
            "TinyText" | "Text" | "MediumText" | "LongText" => Type::Text,
            "Char" | "VarChar" => Type::String,
            "Enum" => Type::Enum,
            "Set" => Type::Set,
            "Json" => Type::Json,
            "Uuid" => Type::Guid,
            name => {
                return Err(Error::new(
                    1472046376,
                    format!(
                        "Unsupported data type: TYPO3\\CMS\\Core\\Database\\Schema\\Parser\\AST\\DataType\\{name}DataType!"
                    ),
                ));
            }
        };
        let name = item.name.replace(['`', '"', '[', ']'], "");
        let mut column = Column::new(&name, column_type);
        column.not_null = !item.allow_null;
        column.auto_increment = item.auto_increment;
        column.comment = item.comment.clone().unwrap_or_default();
        if !item.auto_increment {
            column.default = item.default.clone().unwrap_or(Value::Null);
        }
        column.length = Some(data_type.length).filter(|length| *length != 0);
        column.precision = Some(data_type.precision).filter(|precision| *precision >= 0);
        column.scale = data_type.scale.max(0);
        column.unsigned = data_type.unsigned;
        column.fixed = data_type.fixed;
        column.values = data_type.values.clone();
        if matches!(
            data_type.name,
            "Char" | "VarChar" | "TinyText" | "Text" | "MediumText" | "LongText"
        ) {
            let option = |name: &str| {
                let value = data_type.options.get(name).filter(|value| value.to_bool());
                value.map(php::string)
            };
            column.charset = option("charset");
            column.collation = option("collation");
        }
        self.add_column(column)?;
        for (defined, unique, prefix) in [(item.index, false, "idx"), (item.unique, true, "uniq")] {
            if defined {
                self.add_index(Index {
                    name: generated_name(prefix, &[&self.name, &format!("`{}`", item.name)]),
                    columns: vec![name.clone()],
                    unique,
                    primary: false,
                    ..Index::default()
                })?;
            }
        }
        if item.primary {
            self.set_primary_key(&[&name])?;
        }
        if item.reference.is_some() {
            return Err(self.foreign_key());
        }
        Ok(())
    }

    fn define_index(&mut self, item: &IndexDefinition) -> Result<(), Error> {
        let columns = unique(item.columns.iter().map(|column| match column.length {
            0 => column.name.clone(),
            length => format!("{}({length})", column.name),
        }));
        if item.primary {
            return self.set_primary_key(&columns.iter().map(String::as_str).collect::<Vec<_>>());
        }
        // A later index of the same name replaces the first one
        self.indexes.insert(
            item.name.to_ascii_lowercase(),
            Index {
                name: item.name.clone(),
                columns,
                unique: item.unique,
                primary: false,
                fulltext: item.fulltext,
                spatial: !item.fulltext && item.spatial,
                condition: None,
            },
        );
        Ok(())
    }
}

/// `array_unique()`: Doctrine keeps the columns of an index by name.
pub(crate) fn unique(columns: impl Iterator<Item = String>) -> Vec<String> {
    php::unique(columns.collect())
}

/// `AbstractAsset::_generateIdentifierName()`.
fn generated_name(prefix: &str, parts: &[&str]) -> String {
    let hash: String = parts
        .iter()
        .map(|part| format!("{:x}", crc32fast::hash(part.as_bytes())))
        .collect();
    let name: String = format!("{prefix}_{hash}").chars().take(63).collect();
    name.to_uppercase()
}

pub(crate) fn quote(identifier: &str) -> String {
    format!("\"{}\"", identifier.replace('"', "\"\""))
}

fn quote_list(identifiers: &[String]) -> String {
    let quoted: Vec<String> = identifiers.iter().map(|name| quote(name)).collect();
    quoted.join(", ")
}

fn quote_literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

/// `getInlineCommentSQL()`.
fn comment_sql(comment: &str) -> String {
    if comment.is_empty() {
        return String::new();
    }
    format!("--{}\n", comment.replace('\n', "\n--"))
}
