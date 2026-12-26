//! The database server of a new project: its settings, whether it can be used, and creating
//! the database where the user may. Nothing here drops a database or touches one with tables.

use std::time::Duration;

use serde_json::{Value as Json, json};
use typo3_database::{Connection, ConnectionParameters, Driver, Platform};
use typo3_server::database::{connect, describe};

use crate::Error;

/// The systems a project can use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum System {
    Sqlite,
    MariaDb,
    MySql,
    Postgres,
}

impl System {
    pub fn default_port(self) -> u16 {
        match self {
            System::Postgres => 5432,
            _ => 3306,
        }
    }

    pub fn default_user(self) -> &'static str {
        match self {
            System::Postgres => "postgres",
            _ => "root",
        }
    }
}

/// Where the server gets the password of the database user from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Password {
    /// The environment variable with this name; `settings.yaml` only has the name.
    Environment(String),
    /// In `settings.yaml`, which only its owner can read and Git ignores.
    Settings(String),
}

/// The environment variable `new` proposes for the password.
pub const PASSWORD_VARIABLE: &str = "TYPO3_DB_PASSWORD";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    pub system: System,
    pub host: String,
    pub port: u16,
    pub name: String,
    pub user: String,
    pub password: Password,
}

impl Server {
    /// `DB.Connections.Default` for `settings.yaml`, with the character set TYPO3's installer
    /// chooses.
    pub fn settings(&self) -> Json {
        let password = match &self.password {
            Password::Environment(name) => json!({"$get": {"env": name}}),
            Password::Settings(password) => json!(password),
        };
        let mut settings = json!({
            "driver": if self.system == System::Postgres { "pdo_pgsql" } else { "mysqli" },
            "host": self.host,
            "port": self.port,
            "dbname": self.name,
            "user": self.user,
            "password": password,
            "charset": if self.system == System::Postgres { "utf8" } else { "utf8mb4" },
        });
        if self.system != System::Postgres {
            settings["defaultTableOptions"] =
                json!({"charset": "utf8mb4", "collation": "utf8mb4_unicode_ci"});
        }
        settings
    }

    /// The parameters with the password as it is now: of the variable or of the settings.
    pub fn parameters(&self) -> Result<ConnectionParameters, Error> {
        let mut settings = self.settings();
        if let Password::Environment(name) = &self.password {
            let password = std::env::var(name).map_err(|_| {
                Error::new(format!(
                    "The environment variable {name} with the password of the database is not set."
                ))
                .next(format!(
                    "Set it, for example with `export {name}=…`, and try again."
                ))
            })?;
            settings["password"] = password.into();
        }
        ConnectionParameters::from_settings(&settings).map_err(|error| Error::new(error.message))
    }
}

/// The oldest versions TYPO3 v14 accepts.
fn minimum(platform: Platform) -> (u32, u32, u32) {
    match platform {
        Platform::MariaDb => (10, 4, 3),
        Platform::MySql => (8, 0, 17),
        Platform::PostgreSql => (10, 0, 0),
        Platform::Sqlite => (3, 8, 3),
    }
}

/// An error when the server is older than TYPO3 v14 supports.
pub fn check_version(connection: &Connection) -> Result<(), Error> {
    let (major, minor, patch) = minimum(connection.platform());
    if connection.server_version_number() < (major, minor, patch) {
        return Err(Error::new(format!(
            "{} is too old: TYPO3 v14 needs at least {major}.{minor}.{patch}.",
            connection.platform_server_version()
        )));
    }
    Ok(())
}

/// What `prepare()` found.
#[derive(Debug, PartialEq, Eq)]
pub enum Found {
    /// The database exists and has no tables.
    Empty,
    /// The database did not exist and was created.
    Created,
    /// The database has these tables. It is not touched without the word of the user.
    Tables(Vec<String>),
}

/// The statement that creates the database, as TYPO3's installer writes it.
pub fn create_statement(connection: &Connection, name: &str) -> String {
    let name = connection.quote_identifier(name);
    match connection.platform() {
        Platform::PostgreSql => {
            format!("CREATE DATABASE {name} ENCODING 'UTF8' TEMPLATE template0")
        }
        _ => format!("CREATE DATABASE {name} CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci"),
    }
}

fn is_missing_database(error: &typo3_database::Error) -> bool {
    error.code == 1049 || error.sqlstate.as_deref() == Some("3D000")
}

/// Connects to the database of the parameters and creates it when it is missing and the user
/// may. A database with tables is reported and left alone.
pub fn prepare(parameters: &ConnectionParameters) -> Result<Found, Error> {
    let place = describe(parameters);
    let refused = |error: typo3_database::Error| {
        Error::new(format!(
            "The database cannot be opened ({place}): {}",
            error.message
        ))
    };
    match Connection::connect(parameters) {
        Ok(connection) => {
            check_version(&connection)?;
            let tables = connection.table_names().map_err(refused)?;
            Ok(match tables.is_empty() {
                true => Found::Empty,
                false => Found::Tables(tables),
            })
        }
        Err(error) if is_missing_database(&error) => {
            // The server itself: without a database, or the one every PostgreSQL has.
            let mut server = parameters.clone();
            server.dbname = match parameters.driver {
                Driver::Postgres => "postgres".into(),
                _ => String::new(),
            };
            let connection =
                connect(&server, Duration::ZERO).map_err(|error| Error::new(error.0))?;
            check_version(&connection)?;
            let statement = create_statement(&connection, &parameters.dbname);
            connection.execute_batch(&statement).map_err(|error| {
                Error::new(format!(
                    "The database \"{}\" does not exist, and this user may not create it: {}",
                    parameters.dbname, error.message
                ))
                .next(format!(
                    "An administrator of the server can run `{statement}` and give the user all rights on it."
                ))
            })?;
            Ok(Found::Created)
        }
        Err(error) => Err(refused(error)),
    }
}

/// Removes the tables of a failed attempt from a database that had none before, so that the
/// next attempt starts from the beginning. The database itself stays.
pub fn remove_own_tables(connection: &Connection) {
    for table in connection.table_names().unwrap_or_default() {
        let _ = connection.execute_batch(&format!(
            "DROP TABLE {}",
            connection.quote_identifier(&table)
        ));
    }
}
