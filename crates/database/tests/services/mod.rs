//! Databases of their own on the servers `Build/Scripts/rustDatabases.sh up` starts, for tests
//! that run on every system `TYPO3_RUST_TEST_DATABASES` names. Included by the tests of all
//! crates: `#[path = "../../database/tests/services/mod.rs"] mod services;`

#![allow(dead_code)]

use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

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
        self.create_as("ENCODING 'UTF8' TEMPLATE template0")
    }

    /// A new database; `options` are those of PostgreSQL's `CREATE DATABASE`.
    fn create_as(&'static self, options: &str) -> TestDatabase {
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
            "postgres" => format!("CREATE DATABASE {name} {options}"),
            _ => format!("CREATE DATABASE {name} CHARACTER SET utf8mb4"),
        };
        self.administer(&create)
            .unwrap_or_else(|error| panic!("{error}"));
        TestDatabase {
            server: self,
            name,
            pool: None,
        }
    }

    /// The databases of the scenarios of one recording: all with the tables of `statements`.
    pub fn databases(&'static self, statements: Vec<String>) -> Databases {
        Databases(Arc::new(Pool {
            server: self,
            statements,
            idle: Mutex::new(Vec::new()),
            template: Mutex::new(None),
        }))
    }
}

/// Databases with the same tables on one server. Creating some hundred tables for every
/// scenario takes most of the time of a replay, so the tables are created once: PostgreSQL
/// copies that database as a template, MariaDB and MySQL get a database back whose tables
/// are emptied before the next scenario. `TYPO3_RUST_TEST_FRESH_DATABASES=1` creates the
/// tables every time instead.
#[derive(Clone)]
pub struct Databases(Arc<Pool>);

#[derive(Debug)]
struct Pool {
    server: &'static Server,
    statements: Vec<String>,
    /// Databases of MariaDB and MySQL that a scenario has given back.
    idle: Mutex<Vec<TestDatabase>>,
    /// The database PostgreSQL copies.
    template: Mutex<Option<TestDatabase>>,
}

impl Databases {
    pub fn server(&self) -> &'static Server {
        self.0.server
    }

    /// A database with empty tables and fresh counters, and a connection to it. It goes
    /// back to these databases or is dropped with the returned value.
    pub fn open(&self) -> (Connection, TestDatabase) {
        let pool = &self.0;
        let fresh = std::env::var_os("TYPO3_RUST_TEST_FRESH_DATABASES").is_some();
        if !fresh && pool.server.system == "postgres" {
            let mut template = pool.template.lock().unwrap();
            if template.is_none() {
                let database = pool.server.create();
                // closed again before the first copy: PostgreSQL copies no database in use
                pool.create_tables(&database.connect());
                *template = Some(database);
            }
            let mut database = pool
                .server
                .create_as(&format!("TEMPLATE {}", template.as_ref().unwrap().name));
            database.pool = None;
            return (database.connect(), database);
        }
        let idle = pool.idle.lock().unwrap().pop();
        let (mut database, reused) = match idle {
            Some(database) if !fresh => (database, true),
            _ => (pool.server.create(), false),
        };
        let connection = database.connect();
        match reused {
            true => empty_tables(&connection),
            false => pool.create_tables(&connection),
        }
        if !fresh {
            database.pool = Some(self.0.clone());
        }
        (connection, database)
    }
}

impl Pool {
    fn create_tables(&self, connection: &Connection) {
        for statement in &self.statements {
            connection
                .execute_batch(statement)
                .unwrap_or_else(|error| panic!("{}: {statement}: {error}", self.server.name()));
        }
    }
}

/// Empties the tables of a database of MariaDB or MySQL that have rows or a counter that
/// has moved, so that the next scenario finds it as new. A scenario that failed halfway
/// leaves nothing else behind: its connection is closed, which ends its transaction.
fn empty_tables(connection: &Connection) {
    // MySQL 8 answers from a cache otherwise; MariaDB does not know the setting
    let _ = connection.execute_batch("SET SESSION information_schema_stats_expiry = 0");
    let tables = connection
        .fetch_all(
            "SELECT TABLE_NAME AS name, COALESCE(AUTO_INCREMENT, 1) AS counter \
             FROM information_schema.TABLES WHERE TABLE_SCHEMA = DATABASE()",
            &[],
        )
        .expect("tables");
    for table in tables {
        let name = connection.quote_identifier(&table["name"].as_string());
        let moved = table["counter"].as_int() > 1;
        let has_rows = || {
            let rows = connection.fetch_all(&format!("SELECT 1 FROM {name} LIMIT 1"), &[]);
            !rows.expect("rows").is_empty()
        };
        if moved || has_rows() {
            connection
                .execute_batch(&format!("TRUNCATE TABLE {name}"))
                .expect("truncate");
        }
    }
}

/// A database of one test.
#[derive(Debug)]
pub struct TestDatabase {
    pub server: &'static Server,
    pub name: String,
    /// The databases this one goes back to instead of being dropped.
    pool: Option<Arc<Pool>>,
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
        if let Some(pool) = self.pool.take() {
            let database = TestDatabase {
                server: self.server,
                name: std::mem::take(&mut self.name),
                pool: None,
            };
            pool.idle.lock().unwrap().push(database);
            return;
        }
        if self.name.is_empty() {
            return;
        }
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

/// The connection of a scenario with the tables of `statements`: SQLite in memory, or a
/// database on the server of that name (as `Server::name` gives it). For loaders that run
/// their scenarios one after the other on one thread: the database of the scenario before
/// is given back when the next one asks, and all are dropped when the thread ends.
pub fn connection(server: Option<&str>, statements: &[&str]) -> Connection {
    type Open = (Databases, Option<TestDatabase>);
    thread_local! {
        static DATABASES: std::cell::RefCell<Vec<(String, Open)>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    let Some(name) = server else {
        let connection = Connection::open_in_memory().expect("SQLite");
        for statement in statements {
            connection
                .execute_batch(statement)
                .expect("schema statement");
        }
        return connection;
    };
    let key = format!("{name} {}", statements.concat());
    DATABASES.with(|databases| {
        let mut databases = databases.borrow_mut();
        let position = databases.iter().position(|(known, _)| *known == key);
        let position = position.unwrap_or_else(|| {
            let mut servers = SERVERS.iter();
            let server = servers
                .find(|server| server.name() == name)
                .expect("server");
            let statements = statements.iter().map(|statement| statement.to_string());
            databases.push((key, (server.databases(statements.collect()), None)));
            databases.len() - 1
        });
        let (pool, open) = &mut databases[position].1;
        // the scenario before is over: its database first, then the next one
        open.take();
        let (connection, database) = pool.open();
        *open = Some(database);
        connection
    })
}
