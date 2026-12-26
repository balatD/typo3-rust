//! Projects on a database server, on every server `TYPO3_RUST_TEST_DATABASES` names. Without
//! it nothing runs here; SQLite is the subject of `projects.rs`.

#[path = "../../database/tests/services/mod.rs"]
mod services;
#[path = "../../server/tests/support/mod.rs"]
mod support;

use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use serde_json::Value as Json;
use support::get;
use tempfile::TempDir;
use typo3_database::{Connection, ConnectionParameters};

const PASSWORD: &str = "typo3rust";

struct Home {
    root: TempDir,
}

impl Home {
    fn new() -> Self {
        Self {
            root: TempDir::new().unwrap(),
        }
    }

    fn path(&self, path: &str) -> PathBuf {
        self.root.path().canonicalize().unwrap().join(path)
    }

    fn command(&self, directory: &str, arguments: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_typo3-rust"));
        command
            .args(arguments)
            .current_dir(self.path(directory))
            .env("HOME", self.path(""))
            .env("TYPO3_RUST_HOME", self.path("home"))
            .env("CARGO", "/nowhere/cargo")
            .env("TYPO3_DB_PASSWORD", PASSWORD)
            .stdin(Stdio::null());
        command
    }

    fn run(&self, directory: &str, arguments: &[&str]) -> Output {
        self.command(directory, arguments).output().unwrap()
    }

    fn json(&self, directory: &str, arguments: &[&str]) -> Json {
        let arguments = [arguments, &["--json"]].concat();
        let output = self.run(directory, &arguments);
        assert!(output.status.success(), "{arguments:?}: {output:?}");
        serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{output:?}"))
    }

    fn error(&self, directory: &str, arguments: &[&str]) -> (String, String) {
        let output = self.run(directory, &[arguments, &["--json"]].concat());
        assert!(!output.status.success(), "{arguments:?}: {output:?}");
        let error: Json =
            serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{output:?}"));
        let text = |name: &str| error[name].as_str().unwrap_or_default().to_string();
        (text("error"), text("next"))
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = self.run("", &["stop", "--all"]);
    }
}

fn user(server: &services::Server) -> &'static str {
    match server.system {
        "postgres" => "typo3rust",
        _ => "root",
    }
}

/// A connection of the test itself, to look into a database.
fn connection(server: &services::Server, database: &str) -> Connection {
    let (user, port) = (user(server), server.port);
    let url = match server.system {
        "postgres" => {
            format!("postgres://{user}:{PASSWORD}@127.0.0.1:{port}/{database}?sslmode=disable")
        }
        _ => format!("mysql://{user}:{PASSWORD}@127.0.0.1:{port}/{database}?charset=utf8mb4"),
    };
    Connection::connect(&ConnectionParameters::from_url(&url).unwrap()).unwrap()
}

fn strs(arguments: &[String]) -> Vec<&str> {
    arguments.iter().map(String::as_str).collect()
}

#[test]
fn a_project_on_a_database_server() {
    for server in services::selected() {
        let name = server.name();
        let home = Home::new();
        // The name of a database that does not exist yet: the tool creates it.
        let existing = server.create();
        let database = format!("{}_new", existing.name);
        let port = server.port.to_string();
        let arguments = |directory: &'static str, database: &str| {
            let fixed = [
                "new",
                directory,
                "--no-start",
                "--yes",
                "--database",
                server.system,
            ];
            let mut arguments: Vec<String> =
                fixed.iter().map(|argument| argument.to_string()).collect();
            for (option, value) in [
                ("--database-port", port.as_str()),
                ("--database-name", database),
                ("--database-user", user(server)),
            ] {
                arguments.extend([option.to_string(), value.to_string()]);
            }
            arguments
        };

        let created = arguments("site", &database);
        let result = home.json("", &strs(&created));
        assert_eq!(result["name"], "site", "{name}");
        let settings = home.path("site/instance/typo3conf/system/settings.yaml");
        let settings = std::fs::read_to_string(settings).unwrap();
        assert!(
            settings.contains("env: TYPO3_DB_PASSWORD")
                && !settings.contains("password: typo3rust"),
            "{name}: {settings}"
        );
        assert!(
            !home.path("site/instance/database.sqlite").exists(),
            "{name}"
        );
        let look = connection(server, &database);
        let users = look
            .fetch_all("SELECT username FROM be_users", &[])
            .unwrap();
        assert_eq!(users.len(), 1, "{name}");
        assert!(look.table_names().unwrap().len() > 30, "{name}");
        drop(look);

        // It runs: the frontend, the login of the backend, the tools.
        let started = home.json("site", &["start"]);
        let address = started["url"].as_str().unwrap_or_default().to_string();
        let site_port: u16 = address
            .rsplit(':')
            .next()
            .and_then(|port| port.trim_end_matches('/').parse().ok())
            .unwrap_or_else(|| panic!("{name}: {started}"));
        let (status, _, body) = get(site_port, "/");
        assert_eq!(status, 200, "{name}: {body}");
        let (status, _, body) = get(site_port, "/typo3/login");
        assert_eq!(status, 200, "{name}: {body}");
        let list = home.json("site", &["user", "list"]);
        assert!(list.to_string().contains("admin"), "{name}: {list}");
        home.json("site", &["update"]);
        home.json("site", &["stop"]);

        // A database with tables belongs to somebody: nothing is created, nothing changes.
        let again = arguments("other", &database);
        let (error, next) = home.error("", &strs(&again));
        assert!(error.contains("tables already"), "{name}: {error}");
        assert!(next.contains("--database-with-tables"), "{name}: {next}");
        assert!(!home.path("other").exists(), "{name}");

        // Without the password, or with a wrong one, the error says so and shows none.
        let empty = arguments("third", &existing.name);
        let output = home
            .command("", &[&strs(&empty)[..], &["--json"]].concat())
            .env_remove("TYPO3_DB_PASSWORD")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        assert!(
            !output.status.success() && text.contains("TYPO3_DB_PASSWORD"),
            "{name}: {text}"
        );
        let output = home
            .command("", &[&strs(&empty)[..], &["--json"]].concat())
            .env("TYPO3_DB_PASSWORD", "wrong-secret")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        assert!(
            !output.status.success() && !text.contains("wrong-secret"),
            "{name}: {text}"
        );
        assert!(!home.path("third").exists(), "{name}");

        // An existing, empty database is used.
        home.json("", &strs(&empty));
        assert!(
            connection(server, &existing.name)
                .table_names()
                .unwrap()
                .len()
                > 30,
            "{name}"
        );

        let admin = connection(
            server,
            if server.system == "postgres" {
                "postgres"
            } else {
                ""
            },
        );
        admin
            .execute_batch(&format!("DROP DATABASE {database}"))
            .unwrap();
    }
}
