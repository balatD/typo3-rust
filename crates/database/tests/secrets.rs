//! The password of a connection is in no error and no debug output, on any driver.

mod common;

use typo3_database::{Connection, ConnectionParameters, Driver};

const SECRET: &str = "SECRET-pass-4711";

/// URLs of each driver with a password nobody else uses; the ports of the servers that run.
fn urls() -> Vec<(String, String)> {
    let mut urls = vec![("sqlite".to_string(), "sqlite:///:memory:".to_string())];
    // a port of this machine nothing listens on, for every driver
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let closed = listener.local_addr().unwrap().port();
    drop(listener);
    let mut servers = vec![
        ("mysqli", closed),
        ("pdo-mysql", closed),
        ("pdo-pgsql", closed),
    ];
    for name in common::server_names() {
        let port = match name {
            "mariadb-10.4" | "mariadb-10.4-pdo" => 13310,
            "mariadb-11.8" => 13311,
            "mysql-8.0" => 13320,
            "mysql-8.4" | "mysql-8.4-pdo" => 13321,
            "postgres-10" => 13330,
            _ => 13331,
        };
        let scheme = match name {
            name if name.starts_with("postgres") => "pdo-pgsql",
            name if name.ends_with("-pdo") => "pdo-mysql",
            _ => "mysqli",
        };
        servers.push((scheme, port));
    }
    for (scheme, port) in servers {
        for user in ["root", "typo3rust", "nobody"] {
            let url =
                format!("{scheme}://{user}:{SECRET}@127.0.0.1:{port}/postgres?sslmode=disable");
            urls.push((format!("{scheme} {port} {user}"), url));
        }
    }
    urls
}

#[test]
fn parameters_and_connections_show_no_password() {
    for (name, url) in urls() {
        let mut parameters = ConnectionParameters::from_url(&url).unwrap();
        parameters.password = SECRET.into();
        parameters.connect_timeout = std::time::Duration::from_secs(2);
        let shown = format!("{parameters:?} {parameters:#?}");
        assert!(!shown.contains(SECRET), "{name}: {shown}");
        assert!(shown.contains("password"), "{name}: {shown}");
        match Connection::connect(&parameters) {
            // only SQLite, which has no login
            Ok(connection) => {
                assert_eq!(
                    parameters.driver,
                    Driver::Sqlite,
                    "{name}: logged in with a wrong password"
                );
                let shown = format!("{connection:?} {connection:#?}");
                assert!(!shown.contains(SECRET), "{name}: {shown}");
            }
            Err(error) => {
                let shown = format!("{error} {error:?} {error:#?} {}", error.message);
                assert!(!shown.contains(SECRET), "{name}: {shown}");
            }
        }
        // The same for a connection that cannot write.
        if let Err(error) = Connection::connect_read_only(&parameters) {
            assert!(!format!("{error} {error:?}").contains(SECRET), "{name}");
        }
    }
}

/// A connection that works, with the password of the test servers: its debug output and the
/// errors of its statements do not have it. On the servers of MariaDB and MySQL, where the
/// user has another name than the password.
#[test]
fn a_connection_that_works_shows_no_password() {
    for system in common::systems() {
        let connection = &system.connection;
        let shown = format!("{connection:?} {connection:#?}");
        let Some(parameters) = system.parameters() else {
            continue;
        };
        if parameters.user == parameters.password {
            continue;
        }
        assert!(!parameters.password.is_empty());
        assert!(
            !shown.contains(&parameters.password),
            "{}: {shown}",
            system.name
        );
        assert!(shown.contains(&parameters.host), "{}: {shown}", system.name);
        for sql in [
            "SELECT * FROM missing_table",
            "SELEC",
            "SELECT CURRENT_USER() AS u",
        ] {
            let text = match connection.fetch_all(sql, &[]) {
                Ok(rows) => format!("{rows:?}"),
                Err(error) => format!("{error} {error:?}"),
            };
            assert!(
                !text.contains(&parameters.password),
                "{}: {text}",
                system.name
            );
        }
    }
}
