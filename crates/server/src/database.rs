//! The database of an instance: `DB.Connections.Default` of its settings, or the file
//! `database.sqlite` in its directory when nothing is set.

use std::time::{Duration, Instant};

use serde_json::Value as Json;
use typo3_database::{Connection, ConnectionParameters, Driver, ErrorKind};

use crate::environment::assemble_parts;
use crate::{Config, Error};

/// The file of an instance without settings for a database.
pub const SQLITE_FILE: &str = "database.sqlite";

/// How long a server may take to come up when the HTTP server starts: a container that was
/// started at the same moment.
pub const WAIT_AT_START: Duration = Duration::from_secs(30);

/// `WAIT_AT_START`, or the seconds of `TYPO3_RUST_DATABASE_WAIT`.
pub fn wait_at_start() -> Duration {
    let seconds = std::env::var("TYPO3_RUST_DATABASE_WAIT").ok();
    let seconds = seconds.and_then(|seconds| seconds.parse().ok());
    seconds.map_or(WAIT_AT_START, Duration::from_secs)
}

/// The parameters from `DB.Connections.Default`, as it is after `settings.yaml` and
/// `additional.yaml`; `None` or empty means the SQLite file of the instance.
pub fn parameters_of(
    config: &Config,
    settings: Option<&Json>,
) -> Result<ConnectionParameters, Error> {
    let settings = settings.cloned().map(without_admin_panel);
    let settings = settings.as_ref();
    let empty = |settings: &&Json| settings.as_object().is_none_or(|map| map.is_empty());
    // Settings that choose no system are broken, not SQLite.
    if let Some(map) = settings
        .and_then(Json::as_object)
        .filter(|map| !map.is_empty())
    {
        let chosen = ["driver", "url"];
        if !chosen.iter().any(|key| map.contains_key(*key)) {
            let names: Vec<&str> = map.keys().map(String::as_str).collect();
            return Err(Error(format!(
                "typo3conf/system: DB.Connections.Default has {} but no `driver` (mysqli, pdo_mysql, pdo_pgsql or pdo_sqlite). Name the driver, or remove these settings to use the file of SQLite.",
                names.join(", ")
            )));
        }
    }
    match settings.filter(|settings| !empty(settings)) {
        None => Ok(ConnectionParameters::sqlite(
            config.instance.join(SQLITE_FILE),
        )),
        Some(settings) => {
            let mut parameters =
                ConnectionParameters::from_settings(settings).map_err(|error| {
                    Error(format!("typo3conf/system/settings.yaml: {}", error.message))
                })?;
            // A relative file of SQLite lies in the instance.
            if let Some(path) = parameters.path.take() {
                parameters.path = Some(config.instance.join(path));
            }
            Ok(parameters)
        }
    }
}

/// The admin panel, which is not ported, registers a middleware that writes a log of statements.
/// It is among the registrations without Rust code, and says nothing about the database.
fn without_admin_panel(mut settings: Json) -> Json {
    if let Some(connection) = settings.as_object_mut()
        && let Some(Json::Object(middlewares)) = connection.get_mut("driverMiddlewares")
    {
        middlewares.shift_remove("adminpanel_loggingmiddleware");
        if middlewares.is_empty() {
            connection.shift_remove("driverMiddlewares");
        }
    }
    settings
}

/// The parameters of the database of an instance.
pub fn parameters(config: &Config) -> Result<ConnectionParameters, Error> {
    match crate::environment::extension_keys(&config.instance)? {
        // An instance PHP recorded has its file.
        None => parameters_of(config, None),
        Some(keys) => Ok(assemble_parts(config, &keys)?.1),
    }
}

/// What a message may say about the database: never the user or the password.
pub fn describe(parameters: &ConnectionParameters) -> String {
    let system = match parameters.driver {
        Driver::Sqlite => {
            let file = parameters.path.as_deref();
            return file.map_or("SQLite in memory".into(), |file| {
                format!("SQLite, {}", file.display())
            });
        }
        Driver::Mysql => "MariaDB/MySQL",
        Driver::Postgres => "PostgreSQL",
    };
    let place = match (&parameters.unix_socket, parameters.port) {
        (Some(socket), _) => format!("socket {}", socket.display()),
        (None, Some(port)) => format!("{}:{port}", parameters.host),
        (None, None) => parameters.host.clone(),
    };
    format!("{system} at {place}, database \"{}\"", parameters.dbname)
}

/// `DB.Connections.Default` as it counts, to be shown: the password is only said to be there.
pub fn for_display(parameters: &ConnectionParameters) -> Json {
    let mut shown = serde_json::Map::new();
    let driver = match (parameters.driver, parameters.pdo_mysql) {
        (Driver::Sqlite, _) => "pdo_sqlite",
        (Driver::Postgres, _) => "pdo_pgsql",
        (Driver::Mysql, true) => "pdo_mysql",
        (Driver::Mysql, false) => "mysqli",
    };
    shown.insert("driver".into(), driver.into());
    if let Some(path) = &parameters.path {
        shown.insert("path".into(), path.to_string_lossy().into());
    }
    if parameters.driver != Driver::Sqlite {
        shown.insert("host".into(), parameters.host.as_str().into());
        if let Some(port) = parameters.port {
            shown.insert("port".into(), port.into());
        }
        if let Some(socket) = &parameters.unix_socket {
            shown.insert("unix_socket".into(), socket.to_string_lossy().into());
        }
        shown.insert("dbname".into(), parameters.dbname.as_str().into());
        shown.insert("user".into(), parameters.user.as_str().into());
        if !parameters.password.is_empty() {
            shown.insert("password".into(), "(not shown)".into());
        }
        shown.insert("charset".into(), parameters.charset.as_str().into());
        let options = parameters.default_table_options.iter();
        let options: serde_json::Map<String, Json> = options
            .map(|(name, value)| (name.clone(), value.as_str().into()))
            .collect();
        if !options.is_empty() {
            shown.insert("defaultTableOptions".into(), options.into());
        }
        shown.insert("tls".into(), format!("{:?}", parameters.tls.mode).into());
    }
    shown.into()
}

/// Whether an error at connecting can pass by itself: the server does not answer or says
/// that it is starting. A refused login or a missing database does not.
fn can_pass(error: &typo3_database::Error) -> bool {
    let unreachable = matches!(
        error.sqlstate.as_deref(),
        None | Some("08006" | "57P03" | "08001")
    );
    let kind = matches!(
        error.kind,
        ErrorKind::Connection | ErrorKind::ConnectionLost
    );
    kind && (unreachable || matches!(error.code, 2002 | 2003 | 2006 | 2013 | 1040 | 1053))
}

/// Tries until it works, the error is one that stays, or the time is over. `waiting` is told
/// once that this takes time.
fn patiently<T>(
    wait: Duration,
    mut connect: impl FnMut() -> Result<T, typo3_database::Error>,
    mut waiting: impl FnMut(&typo3_database::Error),
) -> Result<T, typo3_database::Error> {
    let start = Instant::now();
    let mut told = false;
    loop {
        match connect() {
            Ok(connected) => return Ok(connected),
            Err(error) if !can_pass(&error) || start.elapsed() >= wait => return Err(error),
            Err(error) => {
                if !std::mem::replace(&mut told, true) {
                    waiting(&error);
                }
                std::thread::sleep(Duration::from_millis(500).min(wait));
            }
        }
    }
}

/// Opens the database. A server that does not answer gets `wait` to come up. The error names
/// the place and the reason, and no credentials.
pub fn connect(parameters: &ConnectionParameters, wait: Duration) -> Result<Connection, Error> {
    let place = describe(parameters);
    let wait = match parameters.driver {
        Driver::Sqlite => Duration::ZERO,
        _ => wait,
    };
    let waiting = |_: &typo3_database::Error| {
        eprintln!(
            "The database does not answer yet ({place}). Waiting up to {} seconds.",
            wait.as_secs()
        );
    };
    patiently(wait, || Connection::connect(parameters), waiting).map_err(|error| {
        let hint = match parameters.driver {
            Driver::Sqlite => "",
            _ => " It is set in DB.Connections.Default of typo3conf/system/settings.yaml.",
        };
        Error(format!(
            "The database cannot be opened ({place}): {}.{hint}",
            error.message.trim_end_matches('.')
        ))
    })
}

/// Opens the database of an instance without waiting for a server.
pub fn open(config: &Config) -> Result<Connection, Error> {
    connect(&parameters(config)?, Duration::ZERO)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn error(kind: ErrorKind, code: u64, sqlstate: Option<&str>) -> typo3_database::Error {
        typo3_database::Error {
            kind,
            sqlstate: sqlstate.map(str::to_string),
            ..typo3_database::Error::new(code, "no")
        }
    }

    #[test]
    fn waits_for_a_server_that_starts_and_not_for_a_refusal() {
        let wait = Duration::from_secs(5);
        let attempts = Cell::new(0);
        let told = Cell::new(0);
        let starting = || {
            attempts.set(attempts.get() + 1);
            match attempts.get() {
                1 => Err(error(ErrorKind::Connection, 7, Some("08006"))),
                2 => Err(error(ErrorKind::Connection, 7, Some("57P03"))),
                3 => Err(error(ErrorKind::Connection, 2006, None)),
                _ => Ok(()),
            }
        };
        patiently(wait, starting, |_| told.set(told.get() + 1)).unwrap();
        assert_eq!((attempts.get(), told.get()), (4, 1));

        for refusal in [
            error(ErrorKind::Connection, 1045, Some("28000")),
            error(ErrorKind::Connection, 7, Some("28P01")),
            error(ErrorKind::DatabaseDoesNotExist, 7, Some("3D000")),
            error(ErrorKind::Connection, 1049, Some("42000")),
            error(ErrorKind::Unsupported, 0, None),
        ] {
            let attempts = Cell::new(0);
            let connect = || {
                attempts.set(attempts.get() + 1);
                Err::<(), _>(typo3_database::Error {
                    ..error(refusal.kind, refusal.code, refusal.sqlstate.as_deref())
                })
            };
            assert!(patiently(wait, connect, |_| panic!("waits")).is_err());
            assert_eq!(attempts.get(), 1, "{refusal:?}");
        }

        let start = Instant::now();
        let never = || Err::<(), _>(error(ErrorKind::Connection, 2006, None));
        assert!(patiently(Duration::from_millis(700), never, |_| {}).is_err());
        assert!(start.elapsed() >= Duration::from_millis(700));
    }

    #[test]
    fn names_the_place_and_no_credentials() {
        // a port of this machine nothing listens on
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        for scheme in ["mysql", "postgres"] {
            let url = format!(
                "{scheme}://secret-user:secret-password@127.0.0.1:{port}/site?sslmode=disable"
            );
            let parameters = ConnectionParameters::from_url(&url).unwrap();
            let error = connect(&parameters, Duration::from_millis(600))
                .err()
                .unwrap()
                .0;
            assert!(
                error.contains(&format!("127.0.0.1:{port}, database \"site\"")),
                "{error}"
            );
            assert!(error.contains("DB.Connections.Default"), "{error}");
            assert!(!error.contains("secret"), "{error}");
        }
    }
}
