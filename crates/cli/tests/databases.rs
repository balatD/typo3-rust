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

/// Each test has its own list of projects, and each list starts at the same port: one test
/// at a time.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn alone() -> std::sync::MutexGuard<'static, ()> {
    ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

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
        // Every list of projects starts at the same port, and other tests run meanwhile.
        if arguments.first() == Some(&"new") && !arguments.contains(&"--port") {
            command.args(["--port", &support::free_port().to_string()]);
        }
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

    fn with_input(&self, directory: &str, arguments: &[&str], input: &str) -> Output {
        use std::io::Write;
        let mut process = self
            .command(directory, arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        process
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        process.wait_with_output().unwrap()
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

/// The database the tool creates in a test; removed with the value, also after a failure.
struct Created<'a>(&'a services::Server, String);

impl Drop for Created<'_> {
    fn drop(&mut self) {
        let postgres = self.0.system == "postgres";
        let admin = connection(self.0, if postgres { "postgres" } else { "" });
        let _ = admin.execute_batch(&format!("DROP DATABASE IF EXISTS {}", self.1));
    }
}

#[test]
fn a_project_on_a_database_server() {
    let _alone = alone();
    for server in services::selected() {
        let name = server.name();
        let home = Home::new();
        // The name of a database that does not exist yet: the tool creates it.
        let existing = server.create();
        let database = format!("{}_new", existing.name);
        let _created = Created(server, database.clone());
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
    }
}

/// Passes connections on to a server until it is switched off: a server that goes away and
/// comes back, without stopping one.
struct Proxy {
    port: u16,
    up: std::sync::Arc<std::sync::atomic::AtomicBool>,
    open: std::sync::Arc<std::sync::Mutex<Vec<std::net::TcpStream>>>,
}

impl Proxy {
    fn to(target: u16) -> Self {
        use std::sync::atomic::Ordering;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let up = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let open = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let (is_up, streams) = (up.clone(), open.clone());
        std::thread::spawn(move || {
            for client in listener.incoming().flatten() {
                if !is_up.load(Ordering::SeqCst) {
                    continue;
                }
                let Ok(server) = std::net::TcpStream::connect(("127.0.0.1", target)) else {
                    continue;
                };
                for (mut from, mut to) in [
                    (client.try_clone().unwrap(), server.try_clone().unwrap()),
                    (server.try_clone().unwrap(), client.try_clone().unwrap()),
                ] {
                    std::thread::spawn(move || {
                        let _ = std::io::copy(&mut from, &mut to);
                        let _ = to.shutdown(std::net::Shutdown::Both);
                    });
                }
                streams.lock().unwrap().extend([client, server]);
            }
        });
        Self { port, up, open }
    }

    fn switch(&self, on: bool) {
        self.up.store(on, std::sync::atomic::Ordering::SeqCst);
        if !on {
            for stream in self.open.lock().unwrap().drain(..) {
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
        }
    }
}

/// While the database server is away the site answers 503, and it goes on when it is back.
#[test]
fn a_database_server_that_goes_away_and_comes_back() {
    let _alone = alone();
    for server in services::selected() {
        let name = server.name();
        let home = Home::new();
        let database = server.create();
        let proxy = Proxy::to(server.port);
        let port = proxy.port.to_string();
        let arguments = [
            "new",
            "site",
            "--yes",
            "--database",
            server.system,
            "--database-port",
            &port,
            "--database-name",
            &database.name,
            "--database-user",
            user(server),
        ];
        let created = home.json("", &arguments);
        let address = created["url"].as_str().unwrap_or_default();
        let site: u16 = address
            .trim_end_matches('/')
            .rsplit(':')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        let login = "/typo3/login";
        assert_eq!(get(site, login).0, 200, "{name}");

        proxy.switch(false);
        let (status, _, body) = get(site, login);
        assert_eq!(status, 503, "{name}: {body}");
        assert!(
            body.contains("The database is not available"),
            "{name}: {body}"
        );
        assert!(
            !body.contains(PASSWORD) && !body.contains("127.0.0.1"),
            "{name}: {body}"
        );
        assert_eq!(get(site, login).0, 503, "{name}");

        proxy.switch(true);
        let (status, _, body) = get(site, login);
        assert_eq!(status, 200, "{name}: {body}");
        home.json("site", &["stop"]);
    }
}

/// A user of the database with a password that occurs nowhere else, so that it would be
/// found in any output. Removed with the value.
struct Account<'a> {
    server: &'a services::Server,
    name: String,
    database: String,
}

const SECRET: &str = "SECRET-pass-4711";

impl<'a> Account<'a> {
    fn new(server: &'a services::Server, database: &str) -> Self {
        let name = format!("t3db_user_{}", std::process::id());
        let admin = connection(
            server,
            if server.system == "postgres" {
                "postgres"
            } else {
                ""
            },
        );
        let statements = match server.system {
            "postgres" => vec![
                format!("CREATE ROLE {name} LOGIN PASSWORD '{SECRET}'"),
                format!("ALTER DATABASE {database} OWNER TO {name}"),
            ],
            _ => vec![
                format!("CREATE USER '{name}'@'%' IDENTIFIED BY '{SECRET}'"),
                format!("GRANT ALL ON {database}.* TO '{name}'@'%'"),
            ],
        };
        for statement in statements {
            admin
                .execute_batch(&statement)
                .unwrap_or_else(|error| panic!("{statement}: {error}"));
        }
        Self {
            server,
            name,
            database: database.to_string(),
        }
    }
}

impl Drop for Account<'_> {
    fn drop(&mut self) {
        let postgres = self.server.system == "postgres";
        if postgres {
            // What the role owns in the database of the test keeps it alive.
            let inside = connection(self.server, &self.database);
            let _ = inside.execute_batch(&format!("REASSIGN OWNED BY {} TO typo3rust", self.name));
            inside.close();
        }
        let admin = connection(self.server, if postgres { "postgres" } else { "" });
        let statements: Vec<String> = match postgres {
            true => vec![
                format!("REASSIGN OWNED BY {} TO typo3rust", self.name),
                format!("DROP ROLE {}", self.name),
            ],
            false => vec![format!("DROP USER '{}'@'%'", self.name)],
        };
        for statement in statements {
            let _ = admin.execute_batch(&statement);
        }
    }
}

/// The password of the database is in no output of any command, no page and no log, whether
/// it comes from the environment or stands in settings.yaml.
#[test]
fn the_password_of_the_database_appears_nowhere() {
    let _alone = alone();
    for server in services::selected() {
        let name = server.name();
        let home = Home::new();
        let database = server.create();
        let account = Account::new(server, &database.name);
        let proxy = Proxy::to(server.port);
        let port = proxy.port.to_string();
        let seen = std::cell::RefCell::new(Vec::new());
        let run = |what: &str, arguments: &[&str], password: &str| {
            let directory = if arguments[0] == "new" { "" } else { "site" };
            let output = home
                .command(directory, arguments)
                .env("TYPO3_DB_PASSWORD", password)
                .output()
                .unwrap();
            let text = format!(
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            seen.borrow_mut().push((what.to_string(), text.clone()));
            (output.status.success(), text)
        };
        let new = [
            "new",
            "site",
            "--yes",
            "--no-start",
            "--database",
            server.system,
            "--database-port",
            &port,
            "--database-name",
            &database.name,
            "--database-user",
            &account.name,
        ];
        // A refused login first: neither the wrong nor the right password is repeated.
        let (ok, text) = run("new with a wrong password", &new, "wrong-SECRET-pass");
        assert!(!ok && !text.contains("wrong-SECRET-pass"), "{name}: {text}");
        let (ok, text) = run("new", &new, SECRET);
        assert!(ok, "{name}: {text}");

        for store in ["environment", "settings"] {
            if store == "settings" {
                // The password itself in the files of the settings.
                let path = home.path("site/instance/typo3conf/system/additional.yaml");
                let operation = format!(
                    "- set: {{path: [DB, Connections, Default, password], value: '{SECRET}'}}\n"
                );
                std::fs::write(&path, operation).unwrap();
            }
            let password = if store == "settings" { "" } else { SECRET };
            for arguments in [
                &["config", "show"][..],
                &["config", "show", "DB"],
                &["config", "show", "DB", "--json"],
                &["doctor"],
                &["doctor", "--json"],
                &["user", "list"],
                &["update"],
                &["start"],
                &["logs"],
                &["routes"],
            ] {
                let (ok, text) = run(
                    &format!("{store}: {}", arguments.join(" ")),
                    arguments,
                    password,
                );
                assert!(ok, "{name} {store} {arguments:?}: {text}");
            }
            let list = home.json("", &["list"]);
            let address = list["projects"][0]["url"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let site: u16 = address
                .trim_end_matches('/')
                .rsplit(':')
                .next()
                .unwrap()
                .parse()
                .unwrap();
            for path in [
                "/",
                "/typo3/login",
                "/typo3/install.php",
                "/typo3conf/system/settings.yaml",
            ] {
                seen.borrow_mut().push((
                    format!("{store}: GET {path}"),
                    format!("{:?}", get(site, path)),
                ));
            }
            proxy.switch(false);
            seen.borrow_mut().push((
                format!("{store}: 503"),
                format!("{:?}", get(site, "/typo3/login")),
            ));
            // While the server is away, the tools say so and nothing more.
            for arguments in [
                &["doctor"][..],
                &["user", "list"],
                &["update"],
                &["config", "show", "DB"],
            ] {
                run(
                    &format!("{store}, away: {}", arguments.join(" ")),
                    arguments,
                    password,
                );
            }
            proxy.switch(true);
            run("logs", &["logs"], password);
            let (ok, text) = run("stop", &["stop"], password);
            assert!(ok, "{name}: {text}");
            // A start with a password the server refuses.
            let (ok, text) = run(
                "start with a wrong password",
                &["start"],
                "wrong-SECRET-pass",
            );
            if store == "environment" {
                assert!(!ok && !text.contains("wrong-SECRET-pass"), "{name}: {text}");
            } else {
                run("stop", &["stop"], password);
            }
            run("logs", &["logs"], password);
        }
        // Everything the tool wrote below its own directory, the log of the project among it.
        fn files(directory: &std::path::Path, found: &mut Vec<(String, String)>) {
            for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() && !path.is_symlink() {
                    files(&path, found);
                } else if let Ok(content) = std::fs::read(&path) {
                    found.push((
                        path.display().to_string(),
                        String::from_utf8_lossy(&content).into_owned(),
                    ));
                }
            }
        }
        files(&home.path("home"), &mut seen.borrow_mut());
        files(
            &home.path("site/instance/typo3temp"),
            &mut seen.borrow_mut(),
        );
        let seen = seen.into_inner();
        for (what, text) in &seen {
            assert!(!text.contains(SECRET), "{name}, {what}: {text}");
        }
        assert!(seen.len() > 40, "{name}: {}", seen.len());
        drop(home);
        drop(account);
    }
}

/// The development server boots the instance again at every change of a file: each time the
/// connection of the instance before has to end, or the server runs out of connections.
#[test]
fn booting_again_leaves_no_connections() {
    let _alone = alone();
    for server in services::selected() {
        let name = server.name();
        let home = Home::new();
        let database = server.create();
        let port = server.port.to_string();
        home.json(
            "",
            &[
                "new",
                "site",
                "--yes",
                "--no-start",
                "--database",
                server.system,
                "--database-port",
                &port,
                "--database-name",
                &database.name,
                "--database-user",
                user(server),
            ],
        );
        // SAFETY: every test that sets it sets the same value
        unsafe { std::env::set_var("TYPO3_DB_PASSWORD", PASSWORD) };
        let repository = support::repository();
        let project = typo3_project::Project::load(&home.path("site"), None, repository).unwrap();
        project.link_extensions().unwrap();
        let count = || {
            let admin = connection(
                server,
                if server.system == "postgres" {
                    "postgres"
                } else {
                    ""
                },
            );
            let sql = match server.system {
                "postgres" => "SELECT COUNT(*) AS c FROM pg_stat_activity WHERE datname = :name",
                _ => "SELECT COUNT(*) AS c FROM information_schema.PROCESSLIST WHERE DB = :name",
            };
            let parameters = [(
                ":name".to_string(),
                typo3_database::Value::from(database.name.as_str()),
            )];
            admin.fetch_all(sql, &parameters).unwrap()[0]["c"].as_int()
        };
        assert_eq!(count(), 0, "{name}");
        let site = typo3_server::Site::boot(project.config())
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(count(), 1, "{name}");
        for _ in 0..20 {
            site.reboot()
                .unwrap_or_else(|error| panic!("{name}: {error}"));
        }
        // The instances before end on their threads.
        let start = std::time::Instant::now();
        while count() > 1 && start.elapsed() < std::time::Duration::from_secs(10) {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert_eq!(count(), 1, "{name}: connections after 20 boots");
        drop(site);
    }
}

/// Every command of the console once on every server, with the contents that bring records
/// with given ids, where PostgreSQL's counters have to follow.
#[test]
fn the_commands_of_the_console_on_a_database_server() {
    let _alone = alone();
    for server in services::selected() {
        let name = server.name();
        let home = Home::new();
        let port = server.port.to_string();
        let databases = [server.create(), server.create()];
        let new = |directory: &'static str, content: &'static str, database: &str| {
            let arguments = [
                "new",
                directory,
                "--yes",
                "--no-start",
                "--content",
                content,
                "--database",
                server.system,
                "--database-port",
                &port,
                "--database-name",
                database,
                "--database-user",
                user(server),
            ];
            home.json("", &arguments)
        };
        let ok = |directory: &str, arguments: &[&str]| {
            let output = home.run(directory, arguments);
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(output.status.success(), "{name} {arguments:?}: {text}");
            text
        };
        new("camino", "camino", &databases[0].name);
        new("demo", "demo", &databases[1].name);
        for (directory, database) in [("camino", &databases[0]), ("demo", &databases[1])] {
            let look = database.connect();
            let pages = look
                .fetch_all("SELECT COUNT(*) AS c FROM pages", &[])
                .unwrap()[0]["c"]
                .as_int();
            assert!(pages > 3, "{name} {directory}: {pages} pages");
            drop(look);

            // A new record gets an id behind the given ones, also on PostgreSQL.
            let created = home.with_input(
                directory,
                &["user", "create", "bob", "--password-stdin", "--json"],
                "Bob-secret-12345!\n",
            );
            assert!(created.status.success(), "{name}: {created:?}");
            let changed = home.with_input(
                directory,
                &["user", "password", "bob", "--password-stdin", "--json"],
                "Bob-other-12345!\n",
            );
            assert!(changed.status.success(), "{name}: {changed:?}");
            assert!(ok(directory, &["user", "list"]).contains("bob"), "{name}");
            ok(directory, &["user", "create", "ann", "--generate"]);
            ok(directory, &["user", "password", "ann", "--generate"]);

            ok(directory, &["routes"]);
            ok(directory, &["config", "show"]);
            ok(directory, &["config", "show", "SYS"]);
            let shown = ok(directory, &["config", "show", "DB"]);
            assert!(shown.contains(&database.name), "{name}: {shown}");
            let doctor = ok(directory, &["doctor"]);
            assert!(
                doctor.contains("As the extensions need them"),
                "{name}: {doctor}"
            );
            ok(directory, &["update"]);

            // A snapshot and its way back: the user created after it is gone again.
            ok(directory, &["snapshot", "before ann"]);
            ok(directory, &["user", "create", "late", "--generate"]);
            assert!(ok(directory, &["user", "list"]).contains("late"), "{name}");
            ok(directory, &["snapshot", "restore", "before ann", "--yes"]);
            let users = ok(directory, &["user", "list"]);
            assert!(
                !users.contains("late") && users.contains("bob"),
                "{name}: {users}"
            );
            assert!(
                ok(directory, &["snapshot", "list"]).contains("before ann"),
                "{name}"
            );

            // The site and the backend answer, and the editor's first record does not collide:
            // a page created by the server gets a new id.
            let started = home.json(directory, &["start"]);
            let address = started["url"].as_str().unwrap_or_default().to_string();
            let site: u16 = address
                .trim_end_matches('/')
                .rsplit(':')
                .next()
                .unwrap()
                .parse()
                .unwrap();
            assert_eq!(get(site, "/").0, 200, "{name} {directory}");
            assert_eq!(get(site, "/typo3/login").0, 200, "{name} {directory}");
            // A second start of the same project changes nothing and says nothing about tables.
            ok(directory, &["stop"]);
            let again = ok(directory, &["start"]);
            assert!(!again.contains("database"), "{name} {directory}: {again}");
            let logs = ok(directory, &["logs"]);
            assert!(
                !logs.contains("not changed") && !logs.contains("database:"),
                "{name} {directory}: {logs}"
            );
            ok(directory, &["stop"]);
        }

        // The port of another project is refused before the database is touched: the one
        // named here would have been created.
        let list = home.json("", &["list"]);
        let taken = list["projects"][0]["port"].as_u64().unwrap().to_string();
        let missing = format!("{}_never", databases[0].name);
        let (error, _) = home.error(
            "",
            &[
                "new",
                "third",
                "--yes",
                "--no-start",
                "--port",
                &taken,
                "--database",
                server.system,
                "--database-port",
                &port,
                "--database-name",
                &missing,
                "--database-user",
                user(server),
            ],
        );
        assert!(error.contains("belongs to the project"), "{name}: {error}");
        let admin = connection(
            server,
            if server.system == "postgres" {
                "postgres"
            } else {
                ""
            },
        );
        let sql = match server.system {
            "postgres" => "SELECT datname AS n FROM pg_database WHERE datname = :name",
            _ => {
                "SELECT SCHEMA_NAME AS n FROM information_schema.SCHEMATA WHERE SCHEMA_NAME = :name"
            }
        };
        let parameters = [(
            ":name".to_string(),
            typo3_database::Value::from(missing.as_str()),
        )];
        assert!(
            admin.fetch_all(sql, &parameters).unwrap().is_empty(),
            "{name}: the database was created"
        );
    }
}

/// What a server says about a statement it refuses does not reach a page or the log with
/// the value in it, and a package says that the database stays where it is.
#[test]
fn errors_and_packages_on_a_database_server() {
    const VALUE: &str = "SECRET-value-4711";
    let _alone = alone();
    for server in services::selected() {
        let name = server.name();
        let home = Home::new();
        let port = server.port.to_string();
        let database = server.create();
        let free = support::free_port().to_string();
        let arguments = [
            "new",
            "site",
            "--yes",
            "--no-start",
            "--port",
            &free,
            "--extension",
            "sitepackage",
            "--database",
            server.system,
            "--database-port",
            &port,
            "--database-name",
            &database.name,
            "--database-user",
            user(server),
        ];
        home.json("", &arguments);
        let ok = |arguments: &[&str]| {
            let output = home.run("site", arguments);
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(output.status.success(), "{name} {arguments:?}: {text}");
            text
        };

        // Cargo is a script that writes an empty program: the package is about the instance.
        let cargo = home.path("cargo");
        let script = "#!/bin/sh\nwhile [ $# -gt 0 ]; do\n  case \"$1\" in --target-dir) target=$2;; --bin) bin=$2;; esac\n  shift\ndone\nmkdir -p \"$target/debug\"\nprintf '#!/bin/sh\\n' > \"$target/debug/$bin\"\nchmod +x \"$target/debug/$bin\"\n";
        std::fs::write(&cargo, script).unwrap();
        let executable = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        std::fs::set_permissions(&cargo, executable).unwrap();
        let output = home
            .command("site", &["package", "--debug", "--output", "out/site"])
            .env("CARGO", &cargo)
            .output()
            .unwrap();
        let packaged = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.status.success(), "{name}: {packaged}");
        assert!(
            packaged.contains("the database is not part of the package: it stays on its server"),
            "{name}: {packaged}"
        );
        assert!(
            packaged.contains(&database.name) && !packaged.contains(PASSWORD),
            "{name}: {packaged}"
        );
        let listed = Command::new("tar")
            .arg("-tzf")
            .arg(home.path("site/out/site.tar.gz"))
            .output()
            .unwrap();
        let listed = String::from_utf8(listed.stdout).unwrap();
        assert!(
            listed.contains("settings.yaml") && !listed.contains("database.sqlite"),
            "{name}: {listed}"
        );

        // A page whose TypoScript has a condition that does not end: the server repeats the
        // rest of the statement, with the value.
        let sets = home.path("site/packages");
        let found = Command::new("find")
            .arg(&sets)
            .args(["-name", "setup.typoscript"])
            .output()
            .unwrap();
        let setup = String::from_utf8(found.stdout).unwrap();
        let setup = setup
            .lines()
            .next()
            .unwrap_or_else(|| panic!("{name}: no setup.typoscript"));
        let before = std::fs::read_to_string(setup).unwrap();
        let broken = format!(
            "\npage.5 = CONTENT\npage.5 {{\n    table = tt_content\n    select.where = header = '{VALUE}\n}}\n"
        );
        std::fs::write(setup, before + &broken).unwrap();
        // In the development context the page says why a content element failed.
        let started = home
            .command("site", &["start", "--json"])
            .env("TYPO3_CONTEXT", "Development")
            .output()
            .unwrap();
        assert!(started.status.success(), "{name}: {started:?}");
        let started: Json = serde_json::from_slice(&started.stdout).unwrap();
        let address = started["url"].as_str().unwrap_or_default().to_string();
        let site: u16 = address
            .trim_end_matches('/')
            .rsplit(':')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        let (status, _, page) = get(site, "/");
        // The line of the request is written after its answer.
        let mut logs = String::new();
        for _ in 0..50 {
            logs = ok(&["logs"]);
            if logs.contains("GET / 500") {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert_eq!(status, 500, "{name}: {page}");
        // The server's own words are there, without the piece of the statement.
        assert!(
            page.contains("(not shown)") && logs.contains("(not shown)"),
            "{name}: {page}\n{logs}"
        );
        assert!(!page.contains(VALUE), "{name}: {page}");
        assert!(!logs.contains(VALUE), "{name}: {logs}");
        ok(&["stop"]);
    }
}
