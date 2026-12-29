use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use indexmap::IndexMap;

use crate::driver::Backend;
use crate::driver::mysql::Mysql;
use crate::driver::postgres::Postgres;
use crate::driver::sqlite::Sqlite;
use crate::expression::ExpressionBuilder;
use crate::schema::{ColumnInfo, ColumnType, ParameterType, TableInfo, declared_type_name};
use crate::sql::{self, Token};
use crate::{ConnectionParameters, Driver, Error, ErrorKind, Platform, Value};

/// A fetched row: column name → value, in select order.
pub type Row = IndexMap<String, Value>;

/// A database connection to SQLite, MariaDB, MySQL or PostgreSQL.
pub struct Connection {
    platform: Platform,
    server_version: String,
    backend: RefCell<Box<dyn Backend>>,
    /// For connecting again when the server went away; `None` for SQLite.
    parameters: Option<ConnectionParameters>,
    table_info: RefCell<HashMap<String, Rc<TableInfo>>>,
    transaction_nesting: Cell<u32>,
    available: Cell<bool>,
    last_used: Cell<Instant>,
    closed: Cell<bool>,
    discards: Cell<bool>,
}

/// Servers close connections nobody uses, and restart.
const IDLE_BEFORE_CHECK: Duration = Duration::from_secs(30);

/// The system and the place, never the user or the password.
impl std::fmt::Debug for Connection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let parameters = self.parameters.as_ref();
        f.debug_struct("Connection")
            .field("platform", &self.platform)
            .field("server_version", &self.server_version)
            .field("host", &parameters.map(|parameters| &parameters.host))
            .field("port", &parameters.and_then(|parameters| parameters.port))
            .field("dbname", &parameters.map(|parameters| &parameters.dbname))
            .field("transaction_nesting", &self.transaction_nesting.get())
            .finish_non_exhaustive()
    }
}

impl Connection {
    /// Connects to the database of the parameters and runs their `initCommands`.
    pub fn connect(parameters: &ConnectionParameters) -> Result<Self, Error> {
        Self::connect_with(parameters, false)
    }

    fn connect_with(parameters: &ConnectionParameters, read_only: bool) -> Result<Self, Error> {
        let (backend, platform, server_version) = backend(parameters, read_only)?;
        let server = parameters.driver != Driver::Sqlite;
        Ok(Self {
            platform,
            server_version,
            backend: RefCell::new(backend),
            parameters: server.then(|| parameters.clone()),
            table_info: RefCell::new(HashMap::new()),
            transaction_nesting: Cell::new(0),
            available: Cell::new(true),
            last_used: Cell::new(Instant::now()),
            closed: Cell::new(false),
            discards: Cell::new(false),
        })
    }

    /// A connection that cannot change anything and sees the database as it was at its first
    /// statement: the session is read-only, also after connecting again, and one transaction
    /// with repeatable reads stays open.
    pub fn connect_read_only(parameters: &ConnectionParameters) -> Result<Self, Error> {
        let mut parameters = parameters.clone();
        let commands: &[&str] = match parameters.driver {
            Driver::Sqlite => &["PRAGMA query_only = ON"],
            Driver::Mysql => &[
                "SET SESSION TRANSACTION READ ONLY",
                "SET SESSION TRANSACTION ISOLATION LEVEL REPEATABLE READ",
            ],
            Driver::Postgres => &[
                "SET SESSION CHARACTERISTICS AS TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY",
            ],
        };
        let commands = commands.iter().map(|command| command.to_string());
        parameters.init_commands.extend(commands);
        let connection = Self::connect_with(&parameters, true)?;
        connection.begin_transaction()?;
        Ok(connection)
    }

    pub fn open(path: &str) -> Result<Self, Error> {
        Self::connect(&ConnectionParameters::sqlite(path))
    }

    pub fn open_in_memory() -> Result<Self, Error> {
        Self::connect(&ConnectionParameters::sqlite_in_memory())
    }

    /// Ends the connection to a server now, with its open transaction, whoever else still
    /// holds this value. Statements fail afterwards.
    pub fn close(&self) {
        if self.parameters.is_some() {
            self.transaction_nesting.set(0);
            self.closed.set(true);
            if let Ok(memory) = rusqlite::Connection::open_in_memory() {
                *self.backend.borrow_mut() = Box::new(Sqlite(memory));
            }
        }
    }

    /// The system that answers.
    pub fn platform(&self) -> Platform {
        self.platform
    }

    /// `getServerVersion()`: the version as the server reports it, such as
    /// `10.4.34-MariaDB-1:10.4.34+maria~ubu2004`, `8.4.13` or `18.7`.
    pub fn server_version(&self) -> &str {
        &self.server_version
    }

    /// `getPlatformServerVersion()`: `MySQL 10.4.34-MariaDB-…` (also for MariaDB),
    /// `PostgreSQL 18.7`, `SQLite 3.46.0`.
    pub fn platform_server_version(&self) -> String {
        let name = match self.platform {
            Platform::Sqlite => "SQLite",
            Platform::MariaDb | Platform::MySql => "MySQL",
            Platform::PostgreSql => "PostgreSQL",
        };
        format!("{name} {}", self.server_version.trim())
            .trim_end()
            .to_string()
    }

    /// `defaultTableOptions` of the settings of MariaDB and MySQL: `charset`, `collation`,
    /// `engine`. Empty on the other systems.
    pub fn default_table_options(&self) -> &[(String, String)] {
        match &self.parameters {
            Some(parameters) => &parameters.default_table_options,
            None => &[],
        }
    }

    /// The version as numbers to compare, `(10, 4, 34)`. The prefix `5.5.5-` of MariaDB is
    /// skipped and missing parts are 0.
    pub fn server_version_number(&self) -> (u32, u32, u32) {
        let version = &self.server_version;
        let version = version.strip_prefix("5.5.5-").unwrap_or(version);
        let mut parts = version
            .split(|character: char| !character.is_ascii_digit())
            .map(|part| part.parse().unwrap_or(0));
        let mut next = || parts.next().unwrap_or(0);
        (next(), next(), next())
    }

    /// Whether the server answered the last statement. False while it is away: then every
    /// statement first tries to connect again.
    pub fn is_available(&self) -> bool {
        self.available.get()
    }

    fn reconnect(&self) -> bool {
        let Some(parameters) = &self.parameters else {
            return false;
        };
        match backend(parameters, false) {
            Ok((backend, ..)) => {
                *self.backend.borrow_mut() = backend;
                true
            }
            Err(_) => false,
        }
    }

    /// Runs a function on the driver. When the server went away outside of a transaction, the
    /// connection is opened again; `retry` then runs the function once more, which only
    /// statements that change nothing ask for. Before other statements a connection that was
    /// idle is asked whether it still lives, so that a server that restarted between two
    /// requests costs no write.
    fn with_backend<T>(
        &self,
        retry: bool,
        function: impl Fn(&mut dyn Backend) -> Result<T, Error>,
    ) -> Result<T, Error> {
        if self.closed.get() {
            return Err(Error {
                kind: ErrorKind::Connection,
                ..Error::new(0, "The connection is closed.")
            });
        }
        let server = self.parameters.is_some();
        let in_transaction = self.transaction_nesting.get() > 0;
        if server && !in_transaction {
            let idle = self.last_used.get().elapsed() > IDLE_BEFORE_CHECK;
            let alive = self.available.get()
                && (retry || !idle || self.backend.borrow_mut().batch("SELECT 1").is_ok());
            if !alive {
                self.reconnect();
            }
        }
        let mut result = function(self.backend.borrow_mut().as_mut());
        let lost = |result: &Result<T, Error>| {
            let kind = result.as_ref().err().map(|error| error.kind);
            server && kind == Some(ErrorKind::ConnectionLost)
        };
        if lost(&result) {
            let was_in_transaction = self.transaction_nesting.replace(0) > 0;
            let connected = self.reconnect();
            if connected && retry && !was_in_transaction {
                result = function(self.backend.borrow_mut().as_mut());
            }
            self.available.set(connected);
        } else {
            self.available.set(true);
        }
        self.last_used.set(Instant::now());
        result
    }

    /// From now on statements that write are left out and count as done with no row, and
    /// no id is generated: for a look at the site whose caches and sessions nobody needs. The
    /// read-only session of `connect_read_only()` stays behind it.
    pub fn discard_writes(&self) {
        self.discards.set(true);
    }

    /// Runs a statement that is not repeated when the connection was lost.
    fn write<T: Default>(
        &self,
        function: impl Fn(&mut dyn Backend) -> Result<T, Error>,
    ) -> Result<T, Error> {
        match self.discards.get() {
            true => Ok(T::default()),
            false => self.with_backend(false, function),
        }
    }

    /// A NUL character ends a statement for the C libraries of SQLite and PostgreSQL in PHP,
    /// which then fails where the NUL stood in a quoted name or text. Here no statement with
    /// one reaches them, so that nothing can ever cut conditions off: the error is the one of
    /// that failure.
    fn refuse_nul(&self, sql: &str) -> Result<(), Error> {
        let (code, sqlstate, kind) = match self.platform {
            // MySQL gets statements with their length and reads a NUL like any character.
            Platform::MariaDb | Platform::MySql => return Ok(()),
            _ if !sql.contains('\0') => return Ok(()),
            Platform::Sqlite => (1, "HY000", ErrorKind::Other),
            Platform::PostgreSql => (7, "42601", ErrorKind::SyntaxError),
        };
        Err(Error {
            kind,
            sqlstate: Some(sqlstate.to_string()),
            ..Error::new(code, "The statement contains a NUL character.")
        })
    }

    /// Runs statements without parameters, separated by `;`, in the SQL of the platform.
    pub fn execute_batch(&self, sql: &str) -> Result<(), Error> {
        self.refuse_nul(sql)?;
        self.table_info.borrow_mut().clear();
        self.write(|backend| backend.batch(sql))
    }

    /// `quoteIdentifier()`: "a.b" becomes `"a"."b"`, with the quotes of the platform; only
    /// "*" alone stays unquoted.
    pub fn quote_identifier(&self, identifier: &str) -> String {
        if identifier == "*" {
            return identifier.to_string();
        }
        let parts = identifier.split('.');
        let quoted: Vec<String> = parts
            .map(|part| self.platform.quote_single_identifier(part))
            .collect();
        quoted.join(".")
    }

    /// `quote()` of a string literal, as the driver of PHP escapes it.
    pub fn quote(&self, value: &str) -> String {
        let backslashes = self.backend.borrow().backslash_escapes();
        match self.platform {
            // `sqlite3_mprintf("'%q'")` and `PQescapeStringConn()` end at a NUL character.
            Platform::Sqlite | Platform::PostgreSql => {
                let value = value.split('\0').next().unwrap_or_default();
                let quoted = value.replace('\'', "''");
                match backslashes {
                    true => format!("'{}'", quoted.replace('\\', "\\\\")),
                    false => format!("'{quoted}'"),
                }
            }
            Platform::MariaDb | Platform::MySql if !backslashes => {
                format!("'{}'", value.replace('\'', "''"))
            }
            // `mysql_real_escape_string()`
            Platform::MariaDb | Platform::MySql => {
                let mut quoted = String::with_capacity(value.len() + 2);
                quoted.push('\'');
                for character in value.chars() {
                    match character {
                        '\0' => quoted.push_str("\\0"),
                        '\n' => quoted.push_str("\\n"),
                        '\r' => quoted.push_str("\\r"),
                        '\x1a' => quoted.push_str("\\Z"),
                        '\\' | '\'' | '"' => {
                            quoted.push('\\');
                            quoted.push(character);
                        }
                        other => quoted.push(other),
                    }
                }
                quoted.push('\'');
                quoted
            }
        }
    }

    /// `getExpressionBuilder()`
    pub fn expr(&self) -> ExpressionBuilder<'_> {
        ExpressionBuilder { connection: self }
    }

    /// The statement with the placeholders of the driver and their values in order. A name
    /// that occurs twice is bound twice; values the statement does not name are left out,
    /// like Doctrine's parameter expansion does.
    fn positional(
        &self,
        sql: &str,
        parameters: &[(String, Value)],
    ) -> Result<(String, Vec<Value>), Error> {
        self.refuse_nul(sql)?;
        // Without values Doctrine hands the statement to the driver as it is. pdo_pgsql still
        // numbers its placeholders, and the server then misses their values.
        let postgres = self.platform == Platform::PostgreSql;
        if parameters.is_empty() && !postgres {
            return Ok((sql.to_string(), Vec::new()));
        }
        let mut statement = String::with_capacity(sql.len());
        let mut values = Vec::with_capacity(parameters.len());
        let mut count = 0;
        let mut placeholder = |statement: &mut String| {
            count += 1;
            if postgres {
                statement.push_str(&format!("${count}"));
            } else {
                statement.push('?');
            }
        };
        for token in sql::tokens(sql, self.platform.is_mysql_like()) {
            match token {
                Token::Other(text) => statement.push_str(text),
                Token::Positional => placeholder(&mut statement),
                Token::Named(name) => {
                    let found = parameters
                        .iter()
                        .find(|(known, _)| known == name || *known == name[1..]);
                    if found.is_none() && parameters.is_empty() {
                        placeholder(&mut statement);
                        continue;
                    }
                    let Some((_, value)) = found else {
                        let message = format!(
                            "Named parameter \"{}\" does not have a bound value.",
                            &name[1..]
                        );
                        return Err(Error::new(0, message));
                    };
                    values.push(self.driver_value(value));
                    placeholder(&mut statement);
                }
            }
        }
        Ok((statement, values))
    }

    /// Booleans are 1 and 0 where the system has no boolean values.
    fn driver_value(&self, value: &Value) -> Value {
        match value {
            Value::Bool(value) if self.platform != Platform::PostgreSql => {
                Value::Int(i64::from(*value))
            }
            other => other.clone(),
        }
    }

    /// Runs a query with named parameters (`:name`).
    pub fn fetch_all(&self, sql: &str, parameters: &[(String, Value)]) -> Result<Vec<Row>, Error> {
        let (sql, values) = self.positional(sql, parameters)?;
        self.with_backend(true, |backend| backend.query(&sql, &values))
    }

    /// `fetch_all()` that hands the rows over one after another, as the server sends them,
    /// for tables that are larger than memory should be. Nothing else can be asked on this
    /// connection meanwhile, and a lost connection is not opened again in the middle.
    pub fn fetch_each(
        &self,
        sql: &str,
        parameters: &[(String, Value)],
        each: &mut dyn FnMut(Row),
    ) -> Result<(), Error> {
        let (sql, values) = self.positional(sql, parameters)?;
        let each = RefCell::new(each);
        self.with_backend(false, |backend| {
            backend.query_each(&sql, &values, &mut |row| (each.borrow_mut())(row))
        })
    }

    /// `executeStatement()`: runs a data manipulation statement with named parameters (`:name`)
    /// and returns the number of affected rows.
    pub fn execute_statement(
        &self,
        sql: &str,
        parameters: &[(String, Value)],
    ) -> Result<u64, Error> {
        let (sql, values) = self.positional(sql, parameters)?;
        self.write(|backend| backend.execute(&sql, &values))
    }

    /// `SchemaInformation::listTableColumnNames()`: the columns in table order.
    pub fn table_column_names(&self, table: &str) -> Result<Vec<String>, Error> {
        Ok(self
            .table_info(table)?
            .column_names()
            .map(str::to_string)
            .collect())
    }

    /// `SchemaInformation::getTableInfo()`: the columns of a table with their Doctrine types.
    /// The result is cached per connection; an unknown table has no columns.
    pub fn table_info(&self, table: &str) -> Result<Rc<TableInfo>, Error> {
        if let Some(info) = self.table_info.borrow().get(table) {
            return Ok(info.clone());
        }
        let mut columns = IndexMap::new();
        let name = (":table".to_string(), Value::from(table));
        let text =
            |row: &Row, column: &str| row.get(column).map(Value::as_string).unwrap_or_default();
        // Only of `CHAR` and `VARCHAR`: the text types of MySQL have a length, too.
        let character_length = |row: &Row| {
            let is_character = matches!(text(row, "type").as_str(), "char" | "varchar" | "bpchar");
            let length = row
                .get("length")
                .filter(|length| is_character && !length.is_null());
            length.map(|length| length.as_int() as usize)
        };
        let optional = |row: &Row, column: &str| {
            row.get(column)
                .filter(|value| !value.is_null())
                .map(Value::as_string)
        };
        match self.platform {
            Platform::Sqlite => {
                let sql = format!("PRAGMA table_info({})", self.quote_identifier(table));
                for row in self.fetch_all(&sql, &[])? {
                    let declared = text(&row, "type").to_ascii_uppercase();
                    let length = declared
                        .strip_prefix("VARCHAR(")
                        .or_else(|| declared.strip_prefix("CHAR("))
                        .and_then(|rest| rest.strip_suffix(')'))
                        .and_then(|length| length.parse().ok());
                    columns.insert(
                        text(&row, "name"),
                        ColumnInfo {
                            name: text(&row, "name"),
                            column_type: ColumnType::from_sqlite(&declared_type_name(&declared)),
                            not_null: row.get("notnull").map(Value::as_int) == Some(1),
                            default: optional(&row, "dflt_value"),
                            length,
                        },
                    );
                }
            }
            Platform::MariaDb | Platform::MySql => {
                // MariaDB keeps JSON as `longtext` with a check, which is how Doctrine's
                // `MariaDBPlatform::getColumnTypeSQLSnippet()` tells it apart.
                let data_type = match self.platform {
                    Platform::MariaDb => {
                        "IF(c.DATA_TYPE = 'longtext' AND EXISTS(\
                            SELECT * FROM information_schema.CHECK_CONSTRAINTS i \
                            WHERE i.CONSTRAINT_SCHEMA = DATABASE() AND i.TABLE_NAME = c.TABLE_NAME \
                            AND i.CHECK_CLAUSE = CONCAT('json_valid(`', c.COLUMN_NAME, '`)')\
                        ), 'json', c.DATA_TYPE)"
                    }
                    _ => "c.DATA_TYPE",
                };
                let sql = format!(
                    "SELECT c.COLUMN_NAME AS name, {data_type} AS type, c.IS_NULLABLE AS nullable, \
                     c.COLUMN_DEFAULT AS dflt, c.CHARACTER_MAXIMUM_LENGTH AS length \
                     FROM information_schema.COLUMNS c \
                     WHERE c.TABLE_SCHEMA = DATABASE() AND c.TABLE_NAME = :table \
                     ORDER BY c.ORDINAL_POSITION"
                );
                let sql = sql.as_str();
                for row in self.fetch_all(sql, &[name])? {
                    columns.insert(
                        text(&row, "name"),
                        ColumnInfo {
                            name: text(&row, "name"),
                            column_type: ColumnType::from_mysql(
                                &text(&row, "type").to_ascii_lowercase(),
                            ),
                            not_null: text(&row, "nullable") == "NO",
                            default: optional(&row, "dflt"),
                            length: character_length(&row),
                        },
                    );
                }
            }
            Platform::PostgreSql => {
                let sql = "SELECT column_name AS name, udt_name AS type, is_nullable AS nullable, \
                    column_default AS dflt, character_maximum_length AS length \
                    FROM information_schema.columns \
                    WHERE table_schema = current_schema() AND table_name = :table ORDER BY ordinal_position";
                for row in self.fetch_all(sql, &[name])? {
                    columns.insert(
                        text(&row, "name"),
                        ColumnInfo {
                            name: text(&row, "name"),
                            column_type: ColumnType::from_postgres(&text(&row, "type")),
                            not_null: text(&row, "nullable") == "NO",
                            default: optional(&row, "dflt"),
                            length: character_length(&row),
                        },
                    );
                }
            }
        }
        let info = Rc::new(TableInfo {
            name: table.to_string(),
            columns,
        });
        self.table_info
            .borrow_mut()
            .insert(table.to_string(), info.clone());
        Ok(info)
    }

    /// The tables of the database, without those the system keeps for itself.
    pub fn table_names(&self) -> Result<Vec<String>, Error> {
        let sql = match self.platform {
            Platform::Sqlite => {
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' \
                 ORDER BY name"
            }
            Platform::MariaDb | Platform::MySql => {
                "SELECT TABLE_NAME AS name FROM information_schema.TABLES \
                 WHERE TABLE_SCHEMA = DATABASE() AND TABLE_TYPE = 'BASE TABLE' ORDER BY TABLE_NAME"
            }
            Platform::PostgreSql => {
                "SELECT table_name AS name FROM information_schema.tables \
                 WHERE table_schema = current_schema() AND table_type = 'BASE TABLE' \
                 ORDER BY table_name"
            }
        };
        let rows = self.fetch_all(sql, &[])?;
        Ok(rows.iter().map(|row| row["name"].as_string()).collect())
    }

    /// The tables `OPTIMIZE TABLE` can work on, by name; none on SQLite and PostgreSQL.
    pub fn optimizable_tables(&self) -> Result<Vec<String>, Error> {
        if !matches!(self.platform, Platform::MariaDb | Platform::MySql) {
            return Ok(Vec::new());
        }
        let rows = self.fetch_all(
            "SELECT TABLE_NAME AS name FROM information_schema.TABLES WHERE TABLE_TYPE = 'BASE TABLE' \
             AND ENGINE IN ('InnoDB', 'MyISAM', 'ARCHIVE') AND TABLE_SCHEMA = DATABASE()",
            &[],
        )?;
        let mut tables: Vec<String> = rows.iter().map(|row| row["name"].as_string()).collect();
        tables.sort_unstable();
        Ok(tables)
    }

    /// What the checks of TYPO3's install tool look at, and the rights the user lacks.
    pub fn status(&self) -> Result<Status, Error> {
        let text = |row: &Row, name: &str| row.get(name).map(Value::as_string).unwrap_or_default();
        let mut status = Status::default();
        match self.platform {
            Platform::Sqlite => {
                status.charset = "utf8".into();
            }
            Platform::MariaDb | Platform::MySql => {
                let rows = self.fetch_all(
                    "SELECT @@character_set_database AS a, @@collation_database AS b, \
                     @@character_set_server AS c, @@SESSION.sql_mode AS d, CURRENT_USER() AS e, \
                     DATABASE() AS f",
                    &[],
                )?;
                let row = &rows[0];
                status.charset = text(row, "a");
                status.collation = text(row, "b");
                status.server_charset = text(row, "c");
                let modes = text(row, "d");
                status.sql_modes = modes
                    .split(',')
                    .filter(|m| !m.is_empty())
                    .map(str::to_string)
                    .collect();
                // The grants for everything and for this database. A grant for a pattern of
                // names is not found here, so that a missing right is only a hint.
                let (user, host) = text(row, "e")
                    .rsplit_once('@')
                    .map_or_else(Default::default, |(u, h)| (u.to_string(), h.to_string()));
                let grantee = format!("'{user}'@'{host}'");
                let parameters = [
                    (":grantee".to_string(), Value::from(grantee)),
                    (":database".to_string(), Value::from(text(row, "f"))),
                ];
                let granted = self.fetch_all(
                    "SELECT PRIVILEGE_TYPE AS p FROM information_schema.USER_PRIVILEGES WHERE GRANTEE = :grantee \
                     UNION SELECT PRIVILEGE_TYPE FROM information_schema.SCHEMA_PRIVILEGES \
                     WHERE GRANTEE = :grantee AND TABLE_SCHEMA = :database",
                    &parameters,
                )?;
                let granted: Vec<String> = granted.iter().map(|row| text(row, "p")).collect();
                for right in [
                    "SELECT", "INSERT", "UPDATE", "DELETE", "CREATE", "DROP", "INDEX", "ALTER",
                ] {
                    if !granted.iter().any(|name| name == right) {
                        status.missing_rights.push(right.to_string());
                    }
                }
            }
            Platform::PostgreSql => {
                let rows = self.fetch_all(
                    "SELECT pg_encoding_to_char(encoding) AS a, datcollate AS b, \
                     current_setting('server_encoding') AS c, \
                     has_schema_privilege(current_schema(), 'CREATE') AS d, \
                     has_schema_privilege(current_schema(), 'USAGE') AS e, \
                     (SELECT COUNT(*) FROM pg_tables WHERE schemaname = current_schema() \
                      AND tableowner <> current_user) AS f \
                     FROM pg_database WHERE datname = current_database()",
                    &[],
                )?;
                let row = &rows[0];
                status.charset = text(row, "a");
                status.collation = text(row, "b");
                status.server_charset = text(row, "c");
                if row.get("d") != Some(&Value::Bool(true)) {
                    status.missing_rights.push("CREATE in the schema".into());
                }
                if row.get("e") != Some(&Value::Bool(true)) {
                    status.missing_rights.push("USAGE of the schema".into());
                }
                let foreign = row.get("f").map_or(0, Value::as_int);
                if foreign > 0 {
                    status.missing_rights.push(format!(
                        "ownership of {foreign} tables, which changing them needs"
                    ));
                }
            }
        }
        Ok(status)
    }

    /// MariaDB and MySQL: creates a table from the text `SHOW CREATE TABLE` gave for another
    /// one, under the name `name`. Returns the name the text has.
    pub fn create_table_like_statement(
        &self,
        statement: &str,
        name: &str,
    ) -> Result<String, Error> {
        let (original, rest) = statement
            .strip_prefix("CREATE TABLE `")
            .and_then(|rest| {
                // a backtick in a name is doubled
                let mut original = String::new();
                let mut characters = rest.char_indices().peekable();
                while let Some((index, character)) = characters.next() {
                    match (character, characters.peek()) {
                        ('`', Some((_, '`'))) => {
                            original.push('`');
                            characters.next();
                        }
                        ('`', _) => return Some((original, &rest[index + 1..])),
                        (other, _) => original.push(other),
                    }
                }
                None
            })
            .filter(|_| self.platform.is_mysql_like())
            .ok_or_else(|| {
                Error::unsupported("a statement that creates no table of MariaDB or MySQL")
            })?;
        let sql = format!("CREATE TABLE {}{rest}", self.quote_identifier(name));
        self.execute_batch(&sql)?;
        Ok(original)
    }

    /// MariaDB and MySQL: gives tables other names, all at once or none.
    pub fn rename_tables(&self, names: &[(String, String)]) -> Result<(), Error> {
        if !self.platform.is_mysql_like() {
            return Err(Error::unsupported("renaming several tables at once"));
        }
        let pairs: Vec<String> = names
            .iter()
            .map(|(from, to)| {
                format!(
                    "{} TO {}",
                    self.quote_identifier(from),
                    self.quote_identifier(to)
                )
            })
            .collect();
        match pairs.is_empty() {
            true => Ok(()),
            false => self.execute_batch(&format!("RENAME TABLE {}", pairs.join(", "))),
        }
    }

    /// The file of an SQLite database; `None` in memory and for a server.
    pub fn database_file(&self) -> Option<std::path::PathBuf> {
        if self.platform != Platform::Sqlite {
            return None;
        }
        let rows = self.fetch_all("PRAGMA database_list", &[]).ok()?;
        let file = rows.first()?.get("file")?.as_string();
        (!file.is_empty()).then(|| file.into())
    }

    /// Copies an SQLite database as it is at one moment into a new file, also while somebody
    /// writes to it. An existing file is an error. The database of a server is not copied.
    pub fn copy_into(&self, target: &std::path::Path) -> Result<(), Error> {
        if self.platform != Platform::Sqlite {
            return Err(Error::unsupported("copies of the database of a server"));
        }
        let target = self.quote(&target.to_string_lossy());
        self.execute_batch(&format!("VACUUM INTO {target}"))
    }

    /// Gives the space of deleted rows of an SQLite database back.
    pub fn vacuum(&self) -> Result<(), Error> {
        if self.platform != Platform::Sqlite {
            return Err(Error::unsupported("VACUUM on a server"));
        }
        self.execute_batch("VACUUM")
    }

    /// What SQLite finds wrong in its file: "ok" or the damage.
    pub fn integrity_check(&self) -> Result<String, Error> {
        if self.platform != Platform::Sqlite {
            return Err(Error::unsupported("the integrity check of a server"));
        }
        let rows = self.fetch_all("PRAGMA quick_check", &[])?;
        let value = rows.first().and_then(|row| row.values().next());
        Ok(value.map(Value::as_string).unwrap_or_default())
    }

    /// Raw `INSERT` of one row: values are bound as they are, without type conversion.
    pub fn insert(&self, table: &str, row: &Row) -> Result<(), Error> {
        self.insert_bound(table, row.iter().map(|(c, v)| (c.as_str(), v.clone())))
            .map(|_| ())
    }

    fn insert_bound<'v>(
        &self,
        table: &str,
        values: impl Iterator<Item = (&'v str, Value)>,
    ) -> Result<u64, Error> {
        let (columns, values): (Vec<String>, Vec<Value>) = values
            .map(|(column, value)| (self.quote_identifier(column), value))
            .unzip();
        let table = self.quote_identifier(table);
        // Without columns this is `() VALUES ()` like Doctrine's, which only MySQL takes.
        let placeholders = self.placeholders(1, columns.len());
        let sql = format!(
            "INSERT INTO {table} ({}) VALUES ({placeholders})",
            columns.join(", ")
        );
        let values: Vec<Value> = values
            .iter()
            .map(|value| self.driver_value(value))
            .collect();
        self.write(|backend| backend.execute(&sql, &values))
    }

    /// `count` placeholders of the driver, the first with the number `first`.
    fn placeholders(&self, first: usize, count: usize) -> String {
        let placeholders: Vec<String> = (first..first + count)
            .map(|number| match self.platform {
                Platform::PostgreSql => format!("${number}"),
                _ => "?".to_string(),
            })
            .collect();
        placeholders.join(", ")
    }

    /// Converts a value for a column like `Connection::ensureDatabaseValueTypes()` with the
    /// Doctrine type of the column; columns not in the table are bound as strings.
    pub fn database_value(&self, table: &str, column: &str, value: &Value) -> Result<Value, Error> {
        let binding = self
            .table_info(table)?
            .column_type(column)
            .map_or(ParameterType::String, ColumnType::binding);
        let pdo_mysql = self.parameters.as_ref().is_some_and(|p| p.pdo_mysql);
        if pdo_mysql && binding == ParameterType::Boolean && !value.is_null() {
            // pdo_mysql writes what PHP takes as true as 1, mysqli the number.
            let truth = match value {
                Value::Text(text) => !text.is_empty() && text != "0",
                Value::Blob(bytes) => !bytes.is_empty() && bytes != b"0",
                Value::Float(float) => *float != 0.0,
                other => other.as_int() != 0,
            };
            return Ok(Value::Int(i64::from(truth)));
        }
        binding.bind_on(value, self.platform)
    }

    fn typed(&self, table: &str, data: &Row) -> Result<Vec<(String, Value)>, Error> {
        data.iter()
            .map(|(column, value)| Ok((column.clone(), self.database_value(table, column, value)?)))
            .collect()
    }

    /// `Connection::insert()`: inserts one row with the values converted to their column types,
    /// returns the number of affected rows.
    pub fn insert_typed(&self, table: &str, data: &Row) -> Result<u64, Error> {
        let values = self.typed(table, data)?;
        self.insert_bound(table, values.iter().map(|(c, v)| (c.as_str(), v.clone())))
    }

    /// `Connection::bulkInsert()`: inserts rows of values for the given columns, as many in
    /// one statement as half of the placeholders the platform allows.
    pub fn bulk_insert(
        &self,
        table: &str,
        rows: &[Vec<Value>],
        columns: &[&str],
    ) -> Result<u64, Error> {
        self.insert_rows(table, rows, columns, true)
    }

    /// `bulk_insert()` with the values bound as they are, for rows that come from a table
    /// with the same columns.
    pub fn bulk_insert_raw(
        &self,
        table: &str,
        rows: &[Vec<Value>],
        columns: &[&str],
    ) -> Result<u64, Error> {
        self.insert_rows(table, rows, columns, false)
    }

    fn insert_rows(
        &self,
        table: &str,
        rows: &[Vec<Value>],
        columns: &[&str],
        typed: bool,
    ) -> Result<u64, Error> {
        if columns.is_empty() {
            return Err(Error::unsupported("bulkInsert() without column names"));
        }
        if let Some(row) = rows.iter().find(|row| row.len() != columns.len()) {
            let message = format!(
                "No value specified for column(s) or too many values: {} values for {} columns.",
                row.len(),
                columns.len()
            );
            return Err(Error::new(0, message));
        }
        let names: Vec<String> = columns.iter().map(|c| self.quote_identifier(c)).collect();
        let chunk_size = (self.platform.max_bind_parameters() / columns.len() / 2).max(1);
        let mut affected = 0;
        for chunk in rows.chunks(chunk_size) {
            let mut values = Vec::with_capacity(chunk.len() * columns.len());
            let mut groups = Vec::with_capacity(chunk.len());
            for row in chunk {
                groups.push(format!(
                    "({})",
                    self.placeholders(values.len() + 1, row.len())
                ));
                for (column, value) in columns.iter().zip(row) {
                    let value = match typed {
                        true => self.database_value(table, column, value)?,
                        false => value.clone(),
                    };
                    values.push(self.driver_value(&value));
                }
            }
            let sql = format!(
                "INSERT INTO {} ({}) VALUES {}",
                self.quote_identifier(table),
                names.join(", "),
                groups.join(", ")
            );
            affected += self.write(|backend| backend.execute(&sql, &values))?;
        }
        Ok(affected)
    }

    /// Moves the counters of generated ids behind the highest id of their tables. PostgreSQL
    /// needs it after rows were inserted with their ids, where its sequences stay behind; the
    /// other systems count on by themselves.
    pub fn advance_identities(&self) -> Result<(), Error> {
        self.advance(None)
    }

    /// The next id each table generates, for the tables that have a counter with a memory.
    pub fn next_identities(&self) -> Result<Vec<(String, i64)>, Error> {
        let sql = match self.platform {
            Platform::Sqlite if !self.has_sequences()? => return Ok(Vec::new()),
            Platform::Sqlite => "SELECT name, seq + 1 AS next FROM sqlite_sequence",
            Platform::MariaDb | Platform::MySql => {
                if self.platform == Platform::MySql {
                    // Otherwise the numbers can be a day old
                    self.with_backend(false, |backend| {
                        backend.batch("SET SESSION information_schema_stats_expiry = 0")
                    })?;
                }
                "SELECT TABLE_NAME AS name, AUTO_INCREMENT AS next FROM information_schema.TABLES \
                 WHERE TABLE_SCHEMA = DATABASE() AND AUTO_INCREMENT IS NOT NULL"
            }
            Platform::PostgreSql => {
                "SELECT c.relname::text AS name, s.last_value + 1 AS next FROM pg_sequences s \
                 JOIN pg_class q ON q.relname = s.sequencename AND q.relkind = 'S' \
                 JOIN pg_namespace n ON n.oid = q.relnamespace AND n.nspname = s.schemaname \
                 JOIN pg_depend d ON d.objid = q.oid AND d.deptype IN ('a', 'i') \
                 JOIN pg_class c ON c.oid = d.refobjid \
                 WHERE s.schemaname = current_schema() AND s.last_value IS NOT NULL"
            }
        };
        let rows = self.fetch_all(sql, &[])?;
        Ok(rows
            .iter()
            .map(|row| (row["name"].as_string(), row["next"].as_int()))
            .collect())
    }

    fn has_sequences(&self) -> Result<bool, Error> {
        let sql = "SELECT name FROM sqlite_master WHERE name = 'sqlite_sequence'";
        Ok(!self.fetch_all(sql, &[])?.is_empty())
    }

    /// Moves the counter of a table forward, so that ids another database gave to rows that are
    /// gone are not used again. A counter never goes back.
    pub fn set_next_identity(&self, table: &str, column: &str, next: i64) -> Result<(), Error> {
        let present = self.next_identities()?;
        if present
            .iter()
            .any(|(name, present)| name == table && *present >= next)
        {
            return Ok(());
        }
        let name = [(":table".to_string(), Value::from(table))];
        match self.platform {
            Platform::Sqlite => {
                if !self.has_sequences()? {
                    return Ok(());
                }
                let used =
                    self.fetch_all("SELECT seq FROM sqlite_sequence WHERE name = :table", &name)?;
                let sql = match used.first() {
                    Some(_) => "UPDATE sqlite_sequence SET seq = :seq WHERE name = :table",
                    None => "INSERT INTO sqlite_sequence (name, seq) VALUES (:table, :seq)",
                };
                let [table] = name;
                self.execute_statement(sql, &[table, (":seq".into(), Value::Int(next - 1))])?;
            }
            Platform::MariaDb | Platform::MySql => self.execute_batch(&format!(
                "ALTER TABLE {} AUTO_INCREMENT = {next}",
                self.quote_identifier(table)
            ))?,
            Platform::PostgreSql if next < 2 => {}
            Platform::PostgreSql => {
                self.advance_identity(table)?;
                let (table, column) = (self.quote_identifier(table), self.quote(column));
                self.fetch_all(
                    &format!(
                        "SELECT setval(s, GREATEST({next}, nextval(s)) - 1) FROM \
                         (SELECT pg_get_serial_sequence({}, {column})::regclass AS s) AS q \
                         WHERE s IS NOT NULL",
                        self.quote(&table)
                    ),
                    &[],
                )?;
            }
        }
        Ok(())
    }

    /// The bytes the values of one statement may have: `max_allowed_packet` of MariaDB and
    /// MySQL without room for the statement itself, no limit that matters elsewhere.
    pub fn statement_limit(&self) -> Result<usize, Error> {
        if !self.platform.is_mysql_like() {
            return Ok(usize::MAX);
        }
        let rows = self.fetch_all("SELECT @@max_allowed_packet AS bytes", &[])?;
        let bytes = rows.first().map_or(0, |row| row["bytes"].as_int());
        Ok(usize::try_from(bytes).unwrap_or(0).saturating_sub(64 << 10))
    }

    /// `advance_identities()` for one table, as `DataHandler::postProcessPostgresqlInsert()`
    /// does it after an insert with a given uid.
    pub fn advance_identity(&self, table: &str) -> Result<(), Error> {
        self.advance(Some(table))
    }

    fn advance(&self, table: Option<&str>) -> Result<(), Error> {
        if self.platform != Platform::PostgreSql {
            return Ok(());
        }
        let mut sql = "SELECT table_name AS name, column_name AS field \
             FROM information_schema.columns WHERE table_schema = current_schema() \
             AND (is_identity = 'YES' OR column_default LIKE 'nextval(%')"
            .to_string();
        let mut parameters = Vec::new();
        if let Some(table) = table {
            sql.push_str(" AND table_name = :table");
            parameters.push((":table".to_string(), Value::from(table)));
        }
        for column in self.fetch_all(&sql, &parameters)? {
            let table = self.quote_identifier(&column["name"].as_string());
            let field = self.quote_identifier(&column["field"].as_string());
            let names = [
                (":table".to_string(), Value::from(table.as_str())),
                (":field".to_string(), column["field"].clone()),
            ];
            let sequence = self.fetch_all(
                "SELECT pg_get_serial_sequence(:table, :field) AS name",
                &names,
            )?;
            let Some(Value::Text(sequence)) = sequence.first().map(|row| row["name"].clone())
            else {
                continue;
            };
            // The counter never goes back: ids of rows that are gone stay used.
            let position = self.fetch_all(
                &format!("SELECT last_value AS last, is_called AS called FROM {sequence}"),
                &[],
            )?;
            let used = match position.first() {
                Some(row) if row["called"] == Value::Bool(true) => row["last"].as_int(),
                Some(row) => row["last"].as_int() - 1,
                None => 0,
            };
            let highest =
                self.fetch_all(&format!("SELECT MAX({field}) AS highest FROM {table}"), &[])?;
            let highest = highest.first().map_or(0, |row| row["highest"].as_int());
            if highest > used {
                let values = [
                    (":sequence".to_string(), Value::from(sequence.as_str())),
                    (":highest".to_string(), Value::Int(highest)),
                ];
                self.fetch_all("SELECT setval(:sequence, :highest)", &values)?;
            }
        }
        Ok(())
    }

    /// `Connection::truncate()`. Sequences of PostgreSQL go on counting.
    pub fn truncate(&self, table: &str, cascade: bool) -> Result<u64, Error> {
        let table = self.quote_identifier(table);
        let sql = match self.platform {
            Platform::Sqlite => format!("DELETE FROM {table}"),
            Platform::PostgreSql if cascade => format!("TRUNCATE {table} CASCADE"),
            _ => format!("TRUNCATE {table}"),
        };
        self.execute_statement(&sql, &[])
    }

    /// `Connection::escapeLikeWildcards()`: `addcslashes($value, '_%')`.
    pub fn escape_like_wildcards(&self, value: &str) -> String {
        value.replace('_', "\\_").replace('%', "\\%")
    }

    /// `Connection::update()`: `UPDATE table SET data WHERE identifiers`, with the values of
    /// both converted to their column types. Returns the number of affected rows.
    pub fn update(&self, table: &str, data: &Row, identifiers: &Row) -> Result<u64, Error> {
        if data.is_empty() {
            return Ok(0);
        }
        let mut parameters = Vec::new();
        let mut assignments = Vec::new();
        for (index, (column, value)) in self.typed(table, data)?.into_iter().enumerate() {
            assignments.push(format!("{} = :v{index}", self.quote_identifier(&column)));
            parameters.push((format!(":v{index}"), value));
        }
        let conditions = self.conditions(table, identifiers, &mut parameters)?;
        let mut sql = format!(
            "UPDATE {} SET {}",
            self.quote_identifier(table),
            assignments.join(", ")
        );
        if !conditions.is_empty() {
            sql.push_str(&format!(" WHERE {}", conditions.join(" AND ")));
        }
        self.execute_statement(&sql, &parameters)
    }

    /// `Connection::delete()`: `DELETE FROM table WHERE identifiers`. Returns the number of
    /// affected rows.
    pub fn delete(&self, table: &str, identifiers: &Row) -> Result<u64, Error> {
        let mut parameters = Vec::new();
        let conditions = self.conditions(table, identifiers, &mut parameters)?;
        let mut sql = format!("DELETE FROM {}", self.quote_identifier(table));
        if !conditions.is_empty() {
            sql.push_str(&format!(" WHERE {}", conditions.join(" AND ")));
        }
        self.execute_statement(&sql, &parameters)
    }

    fn conditions(
        &self,
        table: &str,
        identifiers: &Row,
        parameters: &mut Vec<(String, Value)>,
    ) -> Result<Vec<String>, Error> {
        let mut conditions = Vec::new();
        for (index, (column, value)) in self.typed(table, identifiers)?.into_iter().enumerate() {
            if value.is_null() {
                conditions.push(format!("{} IS NULL", self.quote_identifier(&column)));
            } else {
                conditions.push(format!("{} = :w{index}", self.quote_identifier(&column)));
                parameters.push((format!(":w{index}"), value));
            }
        }
        Ok(conditions)
    }

    /// `lastInsertId()`: the generated value of the last inserted row, and an error when the
    /// last statement generated none; on PostgreSQL when the session has not used a sequence yet.
    pub fn last_insert_id(&self) -> Result<i64, Error> {
        if self.discards.get() {
            return Ok(0);
        }
        match self.with_backend(false, |backend| backend.last_insert_id())? {
            // `Doctrine\DBAL\Driver\Exception\NoIdentityValue`
            0 => Err(Error::new(
                0,
                "No identity value was generated by the last statement.",
            )),
            id => Ok(id),
        }
    }

    fn transaction_statement(&self, sql: &str) -> Result<(), Error> {
        self.with_backend(false, |backend| backend.batch(sql))
    }

    /// `beginTransaction()`; nested calls create savepoints like Doctrine does.
    pub fn begin_transaction(&self) -> Result<(), Error> {
        let level = self.transaction_nesting.get();
        if level == 0 {
            // Outside of a transaction a lost connection is opened again here.
            let begin = match self.platform.is_mysql_like() {
                true => "START TRANSACTION",
                false => "BEGIN",
            };
            self.with_backend(true, |backend| backend.batch(begin))?;
        } else {
            self.transaction_statement(&format!("SAVEPOINT DOCTRINE_{}", level + 1))?;
        }
        self.transaction_nesting.set(level + 1);
        Ok(())
    }

    /// `commit()` of the innermost transaction.
    pub fn commit(&self) -> Result<(), Error> {
        let level = self.transaction_nesting.get();
        match level {
            0 => return Err(Error::new(0, "There is no active transaction.")),
            1 => self.transaction_statement("COMMIT")?,
            _ => self.transaction_statement(&format!("RELEASE SAVEPOINT DOCTRINE_{level}"))?,
        }
        self.transaction_nesting.set(level - 1);
        Ok(())
    }

    /// `rollBack()` of the innermost transaction.
    pub fn roll_back(&self) -> Result<(), Error> {
        let level = self.transaction_nesting.get();
        match level {
            0 => return Err(Error::new(0, "There is no active transaction.")),
            1 => self.transaction_statement("ROLLBACK")?,
            _ => self.transaction_statement(&format!("ROLLBACK TO SAVEPOINT DOCTRINE_{level}"))?,
        }
        self.transaction_nesting.set(level - 1);
        Ok(())
    }

    pub fn is_transaction_active(&self) -> bool {
        self.transaction_nesting.get() > 0
    }

    /// `transactional()`: runs the function in a transaction that is committed when it returns
    /// `Ok` and rolled back when it returns `Err`.
    pub fn transactional<T, E: From<Error>>(
        &self,
        function: impl FnOnce(&Self) -> Result<T, E>,
    ) -> Result<T, E> {
        self.begin_transaction()?;
        match function(self) {
            Ok(value) => {
                self.commit()?;
                Ok(value)
            }
            Err(error) => {
                self.roll_back()?;
                Err(error)
            }
        }
    }
}

/// `Connection::status()`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    /// The character set of the database: `utf8mb4`, `UTF8`.
    pub charset: String,
    pub collation: String,
    pub server_charset: String,
    /// The SQL modes of the session of MariaDB and MySQL.
    pub sql_modes: Vec<String>,
    /// Rights the user was not found to have.
    pub missing_rights: Vec<String>,
}

impl Status {
    /// `databaseCharsetToCheck` of the install tool: the character set holds all of Unicode
    /// or its three byte part.
    pub fn is_utf8(&self) -> bool {
        let charset = self.charset.to_ascii_lowercase();
        ["utf8", "utf8mb3", "utf8mb4"].contains(&charset.as_str())
    }

    /// `incompatibleSqlModes` of the install tool.
    pub fn incompatible_sql_modes(&self) -> Vec<&str> {
        let modes = self.sql_modes.iter().map(String::as_str);
        modes
            .filter(|mode| *mode == "NO_BACKSLASH_ESCAPES")
            .collect()
    }
}

/// Connects and runs the `initCommands`. `read_only` is about the file of SQLite, which is then
/// neither created nor changed.
fn backend(
    parameters: &ConnectionParameters,
    read_only: bool,
) -> Result<(Box<dyn Backend>, Platform, String), Error> {
    let (mut backend, platform, version): (Box<dyn Backend>, _, _) = match parameters.driver {
        Driver::Sqlite => {
            let sqlite = match &parameters.path {
                Some(path) if read_only => {
                    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
                    rusqlite::Connection::open_with_flags(path, flags)?
                }
                Some(path) => rusqlite::Connection::open(path)?,
                None => rusqlite::Connection::open_in_memory()?,
            };
            let version = rusqlite::version().to_string();
            (Box::new(Sqlite(sqlite)), Platform::Sqlite, version)
        }
        Driver::Mysql => {
            let mut mysql = Mysql::connect(parameters)?;
            let rows = mysql.query("SELECT VERSION() AS v", &[])?;
            let version = rows
                .first()
                .map(|row| row["v"].as_string())
                .unwrap_or_default();
            let platform = match version.to_ascii_lowercase().contains("mariadb") {
                true => Platform::MariaDb,
                false => Platform::MySql,
            };
            (Box::new(mysql), platform, version)
        }
        Driver::Postgres => {
            let postgres = Postgres::connect(parameters)?;
            let version = postgres.server_version.clone();
            (Box::new(postgres), Platform::PostgreSql, version)
        }
    };
    for command in &parameters.init_commands {
        backend.batch(command)?;
    }
    Ok((backend, platform, version))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connection() -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE \"t\" (\"uid\" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, \
                 \"pid\" INTEGER UNSIGNED DEFAULT 0 NOT NULL, \"title\" VARCHAR(255) DEFAULT '' NOT NULL, \
                 \"data\" BLOB DEFAULT NULL)",
            )
            .unwrap();
        connection
    }

    fn row(pairs: &[(&str, Value)]) -> Row {
        pairs
            .iter()
            .map(|(column, value)| (column.to_string(), value.clone()))
            .collect()
    }

    #[test]
    fn writes_with_column_types() {
        let connection = connection();
        let affected = connection
            .insert_typed(
                "t",
                &row(&[
                    ("pid", Value::from("3abc")),
                    ("title", Value::Int(5)),
                    ("data", Value::from("x")),
                ]),
            )
            .unwrap();
        assert_eq!(affected, 1);
        assert_eq!(connection.last_insert_id().unwrap(), 1);
        let stored = connection
            .fetch_all("SELECT pid, title, typeof(data) AS kind FROM t", &[])
            .unwrap();
        assert_eq!(stored[0]["pid"], Value::Int(3));
        assert_eq!(stored[0]["title"], Value::from("5"));
        assert_eq!(stored[0]["kind"], Value::from("blob"));

        let updated = connection
            .update(
                "t",
                &row(&[("title", Value::from("new"))]),
                &row(&[("uid", Value::from("1"))]),
            )
            .unwrap();
        assert_eq!(updated, 1);
        assert_eq!(
            connection
                .update(
                    "t",
                    &row(&[("title", Value::from("x"))]),
                    &row(&[("uid", Value::Int(9))])
                )
                .unwrap(),
            0
        );
        assert_eq!(
            connection
                .delete("t", &row(&[("uid", Value::Int(1))]))
                .unwrap(),
            1
        );
    }

    #[test]
    fn ignores_unreferenced_parameters() {
        let connection = connection();
        let parameters = [
            (":dcValue1".to_string(), Value::Int(0)),
            (":dcValue2".to_string(), Value::from("a")),
        ];
        let rows = connection
            .fetch_all("SELECT :dcValue2 AS title", &parameters)
            .unwrap();
        assert_eq!(rows[0]["title"], Value::from("a"));
    }

    #[test]
    fn rolls_back_transactions() {
        let connection = connection();
        let result: Result<(), Error> = connection.transactional(|connection| {
            connection.insert_typed("t", &row(&[("title", Value::from("a"))]))?;
            connection.transactional(|connection| {
                connection.insert_typed("t", &row(&[("title", Value::from("b"))]))?;
                Err::<(), Error>(Error::new(1, "inner"))
            })?;
            Ok(())
        });
        assert!(result.is_err());
        assert!(!connection.is_transaction_active());
        let count = connection
            .fetch_all("SELECT COUNT(*) AS c FROM t", &[])
            .unwrap();
        assert_eq!(count[0]["c"], Value::Int(0));
    }
}
