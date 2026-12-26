//! The systems the tests run on: SQLite always, and the servers of
//! `Build/Scripts/rustDatabases.sh` that `TYPO3_RUST_TEST_DATABASES` names, each with a
//! database of its own that is dropped afterwards.
#![allow(dead_code)]

use typo3_database::{Connection, ConnectionParameters, Platform};

pub struct System {
    /// `sqlite`, `mariadb-10.4`, `mysql-8.4-pdo` (the driver pdo_mysql), `postgres-18`, ...
    pub name: &'static str,
    pub connection: Connection,
    admin: Option<(ConnectionParameters, String)>,
}

impl System {
    pub fn platform(&self) -> Platform {
        self.connection.platform()
    }

    /// The parameters of this database, for a second connection.
    pub fn parameters(&self) -> Option<ConnectionParameters> {
        let (admin, database) = self.admin.as_ref()?;
        let mut parameters = admin.clone();
        parameters.dbname = database.clone();
        Some(parameters)
    }
}

impl Drop for System {
    fn drop(&mut self) {
        if let Some((admin, database)) = &self.admin {
            // PostgreSQL does not drop a database somebody is connected to.
            let _ = std::mem::replace(&mut self.connection, Connection::open_in_memory().unwrap());
            if let Ok(connection) = Connection::connect(admin) {
                let _ = connection.execute_batch(&format!("DROP DATABASE {database}"));
            }
        }
    }
}

const SERVERS: [(&str, &str, &str); 8] = [
    (
        "mariadb",
        "mariadb-10.4",
        "mysqli://root:typo3rust@127.0.0.1:13310/?charset=utf8mb4",
    ),
    (
        "mariadb",
        "mariadb-10.4-pdo",
        "pdo-mysql://root:typo3rust@127.0.0.1:13310/?charset=utf8mb4",
    ),
    (
        "mariadb",
        "mariadb-11.8",
        "mysqli://root:typo3rust@127.0.0.1:13311/?charset=utf8mb4",
    ),
    (
        "mysql",
        "mysql-8.0",
        "mysqli://root:typo3rust@127.0.0.1:13320/?charset=utf8mb4",
    ),
    (
        "mysql",
        "mysql-8.4",
        "mysqli://root:typo3rust@127.0.0.1:13321/?charset=utf8mb4",
    ),
    (
        "mysql",
        "mysql-8.4-pdo",
        "pdo-mysql://root:typo3rust@127.0.0.1:13321/?charset=utf8mb4",
    ),
    (
        "postgres",
        "postgres-10",
        "postgres://typo3rust:typo3rust@127.0.0.1:13330/postgres?sslmode=disable",
    ),
    (
        "postgres",
        "postgres-18",
        "postgres://typo3rust:typo3rust@127.0.0.1:13331/postgres?sslmode=disable",
    ),
];

/// The names of the servers `TYPO3_RUST_TEST_DATABASES` selects.
pub fn server_names() -> Vec<&'static str> {
    let selected = std::env::var("TYPO3_RUST_TEST_DATABASES").unwrap_or_default();
    let selected: Vec<&str> = selected.split(',').map(str::trim).collect();
    let names = SERVERS
        .iter()
        .filter(|(system, ..)| selected.contains(system));
    names.map(|(_, name, _)| *name).collect()
}

pub fn system(name: &str) -> System {
    if name == "sqlite" {
        let connection = Connection::open_in_memory().unwrap();
        return System {
            name: "sqlite",
            connection,
            admin: None,
        };
    }
    let (_, name, url) = SERVERS.iter().find(|(_, known, _)| *known == name).unwrap();
    let admin = ConnectionParameters::from_url(url).unwrap();
    static NUMBER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let number = NUMBER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let database = format!("t3db_{}_{number}", std::process::id());
    let connection = Connection::connect(&admin).unwrap_or_else(|error| panic!("{name}: {error}"));
    let options = match connection.platform() {
        Platform::PostgreSql => "ENCODING 'UTF8' TEMPLATE template0",
        _ => "CHARACTER SET utf8mb4",
    };
    connection
        .execute_batch(&format!("CREATE DATABASE {database} {options}"))
        .unwrap();
    let mut parameters = admin.clone();
    parameters.dbname = database.clone();
    let connection = Connection::connect(&parameters).unwrap();
    System {
        name,
        connection,
        admin: Some((admin, database)),
    }
}

/// SQLite and the selected servers.
pub fn systems() -> Vec<System> {
    let mut names = vec!["sqlite"];
    names.extend(server_names());
    names.into_iter().map(system).collect()
}
