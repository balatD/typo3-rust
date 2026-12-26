//! Databases of their own on the servers `Build/Scripts/rustDatabases.sh up` starts, for tests
//! that run on every system `TYPO3_RUST_TEST_DATABASES` names. Included by the tests of all
//! crates: `#[path = "../../database/tests/services/mod.rs"] mod services;`

#![allow(dead_code)]

use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

use typo3_database::{Connection, ConnectionParameters, Platform};

const PASSWORD: &str = "typo3rust";

/// A server of `rustDatabases.sh`.
#[derive(Debug)]
pub struct Server {
    pub system: &'static str,
    pub version: &'static str,
    pub port: u16,
}

pub static SERVERS: [Server; 6] = [
    Server::new("mariadb", "10.4", 13310),
    Server::new("mariadb", "11.8", 13311),
    Server::new("mysql", "8.0", 13320),
    Server::new("mysql", "8.4", 13321),
    Server::new("postgres", "10", 13330),
    Server::new("postgres", "18", 13331),
];

/// The servers of the systems `TYPO3_RUST_TEST_DATABASES` lists (`mariadb,mysql,postgres`), in
/// both versions; none without it, when tests run on SQLite only.
pub fn selected() -> Vec<&'static Server> {
    let systems = std::env::var("TYPO3_RUST_TEST_DATABASES").unwrap_or_default();
    let systems: Vec<&str> = systems
        .split(',')
        .map(str::trim)
        .filter(|system| !system.is_empty() && *system != "sqlite")
        .collect();
    for system in &systems {
        assert!(
            SERVERS.iter().any(|server| server.system == *system),
            "TYPO3_RUST_TEST_DATABASES names the unknown system {system:?}"
        );
    }
    SERVERS
        .iter()
        .filter(|server| systems.contains(&server.system))
        .collect()
}

impl Server {
    const fn new(system: &'static str, version: &'static str, port: u16) -> Self {
        Self {
            system,
            version,
            port,
        }
    }

    /// The name recordings use, like `mariadb-10.4`.
    pub fn name(&self) -> String {
        format!("{}-{}", self.system, self.version)
    }

    /// Runs a statement as administrator with the client inside the container, so that
    /// creating a database needs no driver.
    fn administer(&self, sql: &str) -> Result<(), String> {
        let container = format!("typo3-rust-test-{}", self.name());
        let client = match self.system {
            "postgres" => format!(
                "PGPASSWORD={PASSWORD} psql -h 127.0.0.1 -U typo3rust -d postgres -v ON_ERROR_STOP=1 -qc \"{sql}\""
            ),
            _ => format!(
                "MYSQL_PWD={PASSWORD} $(command -v mariadb || command -v mysql) -uroot -h127.0.0.1 -e \"{sql}\""
            ),
        };
        let output = Command::new("docker")
            .args(["exec", &container, "sh", "-c", &client])
            .output()
            .map_err(|error| format!("docker: {error}"))?;
        if output.status.success() {
            return Ok(());
        }
        Err(format!(
            "{container}: {} (is `Build/Scripts/rustDatabases.sh up` running?)",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }

    /// A new, empty database on this server; it is dropped with the returned value.
    pub fn create(&'static self) -> TestDatabase {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let nanoseconds = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |time| time.subsec_nanos());
        let name = format!(
            "t3rt_{}_{nanoseconds:08x}_{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        );
        let create = match self.system {
            "postgres" => format!("CREATE DATABASE {name} ENCODING 'UTF8' TEMPLATE template0"),
            _ => format!("CREATE DATABASE {name} CHARACTER SET utf8mb4"),
        };
        self.administer(&create)
            .unwrap_or_else(|error| panic!("{error}"));
        TestDatabase { server: self, name }
    }
}

/// A database of one test.
#[derive(Debug)]
pub struct TestDatabase {
    pub server: &'static Server,
    pub name: String,
}

impl TestDatabase {
    pub fn url(&self) -> String {
        let (name, port) = (&self.name, self.server.port);
        match self.server.system {
            "postgres" => {
                format!("postgres://typo3rust:{PASSWORD}@127.0.0.1:{port}/{name}?sslmode=disable")
            }
            _ => format!("mysql://root:{PASSWORD}@127.0.0.1:{port}/{name}?charset=utf8mb4"),
        }
    }

    /// A connection to this database; panics with the reason where the port has none yet.
    pub fn connect(&self) -> Connection {
        let parameters = ConnectionParameters::from_url(&self.url()).expect("valid URL");
        Connection::connect(&parameters)
            .unwrap_or_else(|error| panic!("{}: no connection: {error}", self.server.name()))
    }
}

impl Drop for TestDatabase {
    fn drop(&mut self) {
        // PostgreSQL refuses while a connection is open; `rustDatabases.sh clean` removes the rest
        let force = match (self.server.system, self.server.version) {
            ("postgres", "10") => "",
            ("postgres", _) => " WITH (FORCE)",
            _ => "",
        };
        if let Err(error) = self
            .server
            .administer(&format!("DROP DATABASE IF EXISTS {}{force}", self.name))
        {
            eprintln!("{error}");
        }
    }
}

/// PostgreSQL does not advance the sequence of a table for rows inserted with their `uid`.
/// Sets the sequences of these tables to their highest `uid`, as the testing framework of
/// TYPO3 does after it has loaded a data set.
pub fn advance_sequences<'a>(connection: &Connection, tables: impl Iterator<Item = &'a str>) {
    if !matches!(connection.platform(), Platform::PostgreSql) {
        return;
    }
    for table in tables {
        let statement = format!(
            "SELECT setval(pg_get_serial_sequence('\"{table}\"', 'uid'), (SELECT MAX(uid) FROM \"{table}\"))"
        );
        connection.execute_batch(&statement).expect("sequence");
    }
}

/// The connection of a replay: SQLite in memory, or a database of its own on the server of
/// that name (as `Server::name` gives it), which is dropped when the thread of the test ends.
pub fn connection(server: Option<&str>) -> Connection {
    thread_local! {
        static DATABASES: std::cell::RefCell<Vec<TestDatabase>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    let Some(name) = server else {
        return Connection::open_in_memory().expect("SQLite");
    };
    let mut servers = SERVERS.iter();
    let server = servers
        .find(|server| server.name() == name)
        .expect("server");
    let database = server.create();
    let connection = database.connect();
    DATABASES.with(|databases| databases.borrow_mut().push(database));
    connection
}
