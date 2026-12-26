//! The database a schema is made for: its system, the version of the server and the default
//! options of tables, which decide the SQL as the platform classes of Doctrine DBAL do.

use typo3_database::{Connection, Platform};

use crate::migrator::CurrentTable;
use crate::table::{Column, Index, Table};
use crate::{Error, mysql, postgres};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub platform: Platform,
    /// Major, minor and patch version of the server.
    pub version: (u32, u32, u32),
    /// `defaultTableOptions` of the connection: `charset`, `collation` and `engine`.
    pub default_table_options: Vec<(String, String)>,
}

impl Target {
    pub fn sqlite() -> Self {
        Self {
            platform: Platform::Sqlite,
            version: (0, 0, 0),
            default_table_options: Vec::new(),
        }
    }

    /// `version` as the server reports it, such as `10.4.34-MariaDB-1:10.4.34+maria~ubu2004`.
    pub fn new(platform: Platform, version: &str, default_table_options: &[(&str, &str)]) -> Self {
        // MariaDB behind a replication prefix reports "5.5.5-10.4.34-MariaDB"
        let version = version.strip_prefix("5.5.5-").unwrap_or(version);
        let mut numbers = version
            .split(|character: char| !character.is_ascii_digit())
            .map(|number| number.parse().unwrap_or(0));
        let mut next = || numbers.next().unwrap_or(0);
        Self {
            platform,
            version: (next(), next(), next()),
            default_table_options: default_table_options
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
        }
    }

    /// The target of a connection with the default options of its tables.
    pub fn of(
        connection: &Connection,
        default_table_options: &[(&str, &str)],
    ) -> Result<Self, Error> {
        let version = match connection.platform() {
            Platform::Sqlite => String::new(),
            _ => connection.server_version().to_string(),
        };
        Ok(Self::new(
            connection.platform(),
            &version,
            default_table_options,
        ))
    }

    pub(crate) fn default_option(&self, name: &str) -> Option<&str> {
        self.default_table_options
            .iter()
            .find(|(option, _)| option == name)
            .map(|(_, value)| value.as_str())
    }

    pub(crate) fn quote(&self, identifier: &str) -> String {
        self.platform.quote_single_identifier(identifier)
    }

    /// `quoteStringLiteral()`.
    pub(crate) fn literal(&self, value: &str) -> String {
        let value = if self.platform.is_mysql_like() {
            value.replace('\\', "\\\\")
        } else {
            value.to_string()
        };
        format!("'{}'", value.replace('\'', "''"))
    }

    /// `normalizeTablesForTargetConnection()` for one table.
    pub(crate) fn normalize(&self, table: Table) -> Table {
        match self.platform {
            Platform::Sqlite => crate::expected::for_sqlite(table),
            Platform::MariaDb | Platform::MySql => mysql::normalize(table, self),
            Platform::PostgreSql => postgres::normalize(table),
        }
    }

    /// `getColumnDeclarationSQL()` without the name.
    pub(crate) fn declaration(&self, column: &Column) -> Result<String, Error> {
        match self.platform {
            Platform::Sqlite => column.declaration(),
            Platform::MariaDb | Platform::MySql => mysql::declaration(column, self),
            Platform::PostgreSql => postgres::declaration(column, self),
        }
    }

    /// `getCreateTableSQL()`: the table with its indexes and comments.
    pub(crate) fn create_sql(&self, table: &Table) -> Result<Vec<String>, Error> {
        if table.columns().next().is_none() {
            let message = format!("No columns specified for table \"{}\".", table.name);
            return Err(Error::new(0, message));
        }
        match self.platform {
            Platform::Sqlite => table.create_sql(),
            Platform::MariaDb | Platform::MySql => mysql::create_sql(table, self),
            Platform::PostgreSql => postgres::create_sql(table, self),
        }
    }

    /// The statements that add a column to a table. The original does not quote the name of a
    /// column it first took for a renamed one (`soft`), unless it is a reserved word.
    pub(crate) fn add_column_sql(
        &self,
        table: &str,
        column: &Column,
        soft: bool,
    ) -> Result<Vec<String>, Error> {
        let quoted = self.quote(table);
        let name = if soft {
            self.soft_quote(&column.name)
        } else {
            self.quote(&column.name)
        };
        Ok(match self.platform {
            Platform::Sqlite => vec![column.add_sql(table)?],
            Platform::MariaDb | Platform::MySql => vec![format!(
                "ALTER TABLE {quoted} ADD {name} {}",
                mysql::declaration(column, self)?
            )],
            Platform::PostgreSql => {
                let declaration = postgres::declaration(column, self)?;
                let mut statements = vec![format!("ALTER TABLE {quoted} ADD {name} {declaration}")];
                if !column.comment.is_empty() {
                    statements.push(postgres::comment_sql(table, column, self));
                }
                statements
            }
        })
    }

    /// `getQuotedName()` of a name that was not quoted: only reserved words get quotes.
    pub(crate) fn soft_quote(&self, name: &str) -> String {
        let reserved = match self.platform {
            Platform::Sqlite => true,
            Platform::MariaDb | Platform::MySql => mysql::is_keyword(name, self),
            Platform::PostgreSql => postgres::is_keyword(name),
        };
        if reserved {
            self.quote(name)
        } else {
            name.to_string()
        }
    }

    /// An unused table or field gets this prefix before it is dropped.
    const DELETED: &'static str = "zzz_deleted_";

    /// `PlatformInformation::getMaxIdentifierLength()` cuts the new name.
    fn deleted_name(&self, name: &str) -> String {
        let mut name = format!("{}{name}", Self::DELETED);
        let mut length = self.platform.max_identifier_length().min(name.len());
        while !name.is_char_boundary(length) {
            length -= 1;
        }
        name.truncate(length);
        name
    }

    /// `getUnusedTableUpdateSuggestions()` and `getDropTableUpdateSuggestions()`.
    pub(crate) fn unused_table_sql(&self, table: &str) -> Vec<String> {
        if self.platform == Platform::Sqlite {
            return Vec::new();
        }
        let quoted = self.quote(table);
        if table.starts_with(Self::DELETED) {
            return vec![format!("DROP TABLE {quoted}")];
        }
        let renamed = self.quote(&self.deleted_name(table));
        vec![format!("ALTER TABLE {quoted} RENAME TO {renamed}")]
    }

    /// `getUnusedFieldUpdateSuggestions()` and `getDropFieldUpdateSuggestions()`. `column` is
    /// missing for a type Doctrine does not know, which has no statement.
    pub(crate) fn unused_field_sql(
        &self,
        table: &str,
        field: &str,
        column: Option<&Column>,
    ) -> Result<Vec<String>, Error> {
        let (table, name) = (self.quote(table), self.quote(field));
        if self.platform == Platform::Sqlite {
            return Ok(Vec::new());
        }
        if field.starts_with(Self::DELETED) {
            return Ok(vec![format!("ALTER TABLE {table} DROP {name}")]);
        }
        let renamed = self.quote(&self.deleted_name(field));
        Ok(match (self.platform, column) {
            (Platform::PostgreSql, _) => {
                vec![format!(
                    "ALTER TABLE {table} RENAME COLUMN {name} TO {renamed}"
                )]
            }
            (_, Some(column)) => vec![format!(
                "ALTER TABLE {table} CHANGE {name} {renamed} {}",
                mysql::declaration(column, self)?
            )],
            (_, None) => Vec::new(),
        })
    }

    /// `getChangedFieldUpdateSuggestions()` for a column.
    pub(crate) fn changed_field_sql(
        &self,
        table: &str,
        old: &Column,
        new: &Column,
    ) -> Result<Vec<String>, Error> {
        Ok(match self.platform {
            Platform::Sqlite => Vec::new(),
            Platform::MariaDb | Platform::MySql => vec![format!(
                "ALTER TABLE {} CHANGE {} {} {}",
                self.quote(table),
                self.quote(&old.name),
                self.quote(&new.name),
                mysql::declaration(new, self)?
            )],
            Platform::PostgreSql => postgres::changed_field_sql(table, old, new, self)?,
        })
    }

    /// The statements for an index with other columns or another kind.
    pub(crate) fn changed_index_sql(
        &self,
        table: &CurrentTable,
        new: &Index,
    ) -> Result<Vec<String>, Error> {
        let name = self.soft_quote(&table.name);
        let add = |index: &Index| match self.platform {
            Platform::PostgreSql => postgres::add_index_on(&name, index, self),
            _ => mysql::add_index_on(&name, index, self),
        };
        Ok(match self.platform {
            Platform::Sqlite => Vec::new(),
            Platform::PostgreSql => {
                vec![format!("DROP INDEX {}", self.quote(&new.name)), add(new)]
            }
            Platform::MariaDb | Platform::MySql => {
                let mut statements = mysql::without_auto_increment(table, new, self)?;
                statements.push(format!("DROP INDEX {} ON {name}", self.quote(&new.name)));
                statements.push(add(new));
                statements
            }
        })
    }

    /// `getDropFieldUpdateSuggestions()` for an index.
    pub(crate) fn drop_index_sql(
        &self,
        table: &CurrentTable,
        index: &Index,
    ) -> Result<Vec<String>, Error> {
        let (name, quoted) = (self.quote(&table.name), self.quote(&index.name));
        Ok(match self.platform {
            Platform::Sqlite => Vec::new(),
            Platform::PostgreSql if index.primary => {
                vec![format!("ALTER TABLE {name} DROP CONSTRAINT {quoted}")]
            }
            Platform::PostgreSql => vec![format!("DROP INDEX {quoted}")],
            _ if index.primary => {
                let mut statements = mysql::without_auto_increment(table, index, self)?;
                for statement in &mut statements {
                    let unquoted = format!("ALTER TABLE {} ", self.soft_quote(&table.name));
                    *statement = statement.replacen(&unquoted, &format!("ALTER TABLE {name} "), 1);
                }
                statements.push(format!("ALTER TABLE {name} DROP PRIMARY KEY"));
                statements
            }
            _ => vec![format!("DROP INDEX {quoted} ON {name}")],
        })
    }

    /// `getRenameIndexSQL()`: MariaDB before 10.5.2 cannot rename an index.
    pub(crate) fn renamed_index_sql(&self, table: &str, old: &str, new: &Index) -> Vec<String> {
        let (table, old) = (self.soft_quote(table), self.soft_quote(old));
        let quoted = self.quote(&new.name);
        match self.platform {
            Platform::Sqlite => Vec::new(),
            Platform::PostgreSql => vec![format!("ALTER INDEX {old} RENAME TO {quoted}")],
            Platform::MariaDb if self.version < (10, 5, 2) => vec![
                format!("DROP INDEX {old} ON {table}"),
                mysql::add_index_on(&table, new, self),
            ],
            _ => vec![format!(
                "ALTER TABLE {table} RENAME INDEX {old} TO {quoted}"
            )],
        }
    }

    /// `getCreateIndexSQL()`.
    pub(crate) fn add_index_sql(&self, table: &str, index: &Index) -> String {
        match self.platform {
            Platform::Sqlite => index.create_sql(table),
            Platform::MariaDb | Platform::MySql => mysql::add_index_sql(table, index, self),
            Platform::PostgreSql => postgres::add_index_sql(table, index, self),
        }
    }
}

/// The statements that create all tables in an empty database, in the order of the original.
pub fn create_statements(tables: &[Table], target: &Target) -> Result<Vec<String>, Error> {
    let mut statements = Vec::new();
    for table in tables {
        statements.extend(target.create_sql(table)?);
    }
    Ok(statements)
}

/// `getDefaultValueDeclarationSQL()` of `AbstractPlatform`.
pub(crate) fn default_declaration(column: &Column, target: &Target) -> String {
    use crate::table::Type;
    use typo3_datahandler::php;
    use typo3_php::Value;

    if column.default.is_null() {
        return if column.not_null { "" } else { " DEFAULT NULL" }.into();
    }
    // `convertBooleans()`
    if let Value::Bool(default) = column.default
        && column.column_type == Type::Boolean
        && target.platform == Platform::PostgreSql
    {
        return format!(" DEFAULT {default}");
    }
    let text = php::string(&column.default);
    let unquoted = match column.column_type {
        Type::SmallInt | Type::Integer | Type::BigInt | Type::Boolean => true,
        Type::DateTime => text == "CURRENT_TIMESTAMP",
        Type::Time => text == "CURRENT_TIME",
        Type::Date => text == "CURRENT_DATE",
        _ => matches!(column.default, Value::Int(_) | Value::Float(_)),
    };
    if unquoted {
        format!(" DEFAULT {text}")
    } else {
        format!(" DEFAULT {}", target.literal(&text))
    }
}

/// `VARCHAR(n)` of the longest value: `getEnumDeclarationSQL()` of systems without `ENUM`.
pub(crate) fn enum_length(column: &Column) -> Option<i64> {
    let length = column
        .values
        .iter()
        .map(|value| value.chars().count())
        .max();
    length.map(|length| length as i64)
}

/// `SET('a', 'b')` of `Types\SetType`.
pub(crate) fn set_declaration(column: &Column, target: &Target) -> String {
    let values: Vec<String> = column.values.iter().map(|v| target.literal(v)).collect();
    format!("SET({})", values.join(", "))
}

pub(crate) fn invalid_type(column: &Column, target: &Target) -> Error {
    let name = target.quote(&column.name);
    Error::new(0, format!("Column \"{name}\" has invalid type"))
}
