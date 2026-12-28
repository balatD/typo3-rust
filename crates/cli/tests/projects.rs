//! The commands for projects as somebody uses them: without own Rust code the tool itself is the
//! server, so that nothing is built.

#[path = "../../server/tests/support/mod.rs"]
mod support;

use std::io::Write;
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value as Json;
use support::{free_port, get, try_get};
use tempfile::TempDir;
use typo3_database::Connection;

/// A home directory of its own. All projects in it are stopped at the end.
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
            // Nothing here may need it
            .env("CARGO", "/nowhere/cargo")
            .stdin(Stdio::null());
        // Every list of projects starts at the same port, and other tests run meanwhile.
        let named = arguments.get(1).is_some_and(|name| !name.starts_with('-'));
        if arguments.first() == Some(&"new") && named && !arguments.contains(&"--port") {
            command.args(["--port", &free_port().to_string()]);
        }
        command
    }

    fn run(&self, directory: &str, arguments: &[&str]) -> Output {
        self.command(directory, arguments).output().unwrap()
    }

    /// The result of a command that has to succeed.
    fn json(&self, directory: &str, arguments: &[&str]) -> Json {
        let arguments = [arguments, &["--json"]].concat();
        let output = self.run(directory, &arguments);
        assert!(output.status.success(), "{arguments:?}: {output:?}");
        serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{output:?}"))
    }

    /// The error and the next step of a command that has to fail.
    fn error(&self, directory: &str, arguments: &[&str]) -> (String, String) {
        let output = self.run(directory, &[arguments, &["--json"]].concat());
        assert!(!output.status.success(), "{arguments:?}: {output:?}");
        let error: Json = serde_json::from_slice(&output.stdout).unwrap();
        let text = |name: &str| error[name].as_str().unwrap_or_default().to_string();
        (text("error"), text("next"))
    }

    fn with_input(&self, directory: &str, arguments: &[&str], input: &str) -> Output {
        let mut process = self
            .command(directory, arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = process.stdin.take().unwrap();
        stdin.write_all(input.as_bytes()).unwrap();
        drop(stdin);
        process.wait_with_output().unwrap()
    }

    fn state(&self, name: &str) -> String {
        let list = self.json("", &["list"]);
        let projects = list["projects"].as_array().unwrap();
        let project = projects.iter().find(|project| project["name"] == name);
        project
            .map_or("", |project| project["state"].as_str().unwrap())
            .to_string()
    }

    fn log(&self, name: &str) -> String {
        std::fs::read_to_string(self.path(&format!("home/run/{name}/log"))).unwrap_or_default()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = self.run("", &["stop", "--all"]);
    }
}

fn wait(what: &str, condition: impl Fn() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(start.elapsed() < Duration::from_secs(20), "no {what}");
        std::thread::sleep(Duration::from_millis(30));
    }
}

fn mode(path: &Path) -> u32 {
    path.metadata().unwrap().permissions().mode() & 0o777
}

#[test]
fn a_project_from_the_beginning_to_the_end() {
    let home = Home::new();
    let port = free_port();
    let created = home.json("", &["new", "shop", "--port", &port.to_string()]);
    assert_eq!(created["name"], "shop");
    assert_eq!(created["isRunning"], true);
    let password = created["generatedPassword"].as_str().unwrap();
    assert!(password.len() > 15);
    let (status, _, body) = get(port, "/");
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("Hello from TYPO3 Rust"), "{body}");
    assert_eq!(home.state("shop"), "running");

    // Secrets are for the user alone, and not for Git
    for path in ["home", "home/run", "home/run/shop"] {
        assert_eq!(mode(&home.path(path)), 0o700, "{path}");
    }
    for path in [
        "home/projects.json",
        "home/run/shop/log",
        "shop/instance/typo3conf/system/settings.yaml",
    ] {
        assert_eq!(mode(&home.path(path)), 0o600, "{path}");
    }
    let ignored = std::fs::read_to_string(home.path("shop/.gitignore")).unwrap();
    assert!(ignored.contains("/instance/typo3conf/system/settings.yaml\n"));
    assert!(ignored.contains("/instance/mails.mbox\n"));
    assert!(!home.log("shop").contains(password));

    // The log has requests, but nothing secret
    get(port, "/?id=1&token=topsecret&email=me%40example.com");
    get(port, "/typo3/login?loginProvider=1");
    wait("request in the log", || {
        home.log("shop").contains("/typo3/login")
    });
    let log = home.log("shop");
    assert!(log.contains("GET /?id=1&token=…&email=… "), "{log}");
    assert!(
        !log.contains("topsecret") && !log.contains("example.com"),
        "{log}"
    );
    let status = &home.json("", &["list"])["projects"][0];
    assert!(status["requests"].as_u64().unwrap() >= 3, "{status}");

    // A changed file boots the site again
    let site = home.path("shop/instance/typo3conf/sites/main/config.yaml");
    let config = std::fs::read_to_string(&site).unwrap();
    std::fs::write(&site, config.replace("en_US", "de_DE")).unwrap();
    wait("reload", || get(port, "/").2.contains("lang=\"de-DE\""));

    // From below the directory, and a second start changes nothing
    let again = home.json("shop/instance", &["start"]);
    assert_eq!(again["wasRunning"], true);
    let (error, next) = home.error("shop", &["start", "--port", &free_port().to_string()]);
    assert!(
        error.contains("runs on port") && next.contains("stop shop"),
        "{error}"
    );
    assert_eq!(home.json("shop", &["stop"])["stopped"][0], "shop");
    assert_eq!(home.state("shop"), "stopped");
    assert!(try_get(port, "/").is_err());
    assert!(
        home.json("shop", &["stop"])["stopped"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    // It keeps its port, and a page is there as soon as the command ends
    let started = home.json("", &["start", "shop"]);
    assert_eq!(started["port"], port);
    assert_eq!(get(port, "/").0, 200);
    home.json("", &["restart", "shop"]);
    assert_eq!(get(port, "/").0, 200);

    let (error, _) = home.error("", &["remove", "shop"]);
    assert!(error.contains("runs. Stop it"), "{error}");
    home.json("", &["remove", "shop", "--yes"]);
    assert!(try_get(port, "/").is_err());
    assert_eq!(home.state("shop"), "");
    assert!(home.path("shop/instance/database.sqlite").is_file());
    assert_eq!(home.json("shop", &["add"])["name"], "shop");
}

#[test]
fn two_starts_at_once_are_one_server() {
    let home = Home::new();
    let port = free_port().to_string();
    home.json("", &["new", "shop", "--port", &port, "--no-start"]);
    let starts: Vec<_> = (0..4)
        .map(|_| {
            home.command("", &["start", "shop", "--json"])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    for start in starts {
        let output = start.wait_with_output().unwrap();
        assert!(output.status.success(), "{output:?}");
    }
    // The log is written beside the start
    let end = Instant::now() + Duration::from_secs(10);
    while !home.log("shop").contains(" running") && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50));
    }
    let starts = home.log("shop").matches(" running").count();
    assert_eq!(starts, 1, "{}", home.log("shop"));
}

#[test]
fn the_development_server_uses_the_given_checkout() {
    let home = Home::new();
    let port = free_port().to_string();
    home.json("", &["new", "shop", "--port", &port, "--no-start"]);
    let mut server = home
        .command("shop", &["dev", "--repository", "missing"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    let status = loop {
        match server.try_wait().unwrap() {
            None if Instant::now() < end => std::thread::sleep(Duration::from_millis(50)),
            status => break status,
        }
    };
    let _ = server.kill();
    let _ = server.wait();
    assert_eq!(status.and_then(|status| status.code()), Some(1));
}

#[test]
fn a_crash_leaves_nothing_behind() {
    let home = Home::new();
    let port = free_port();
    home.json("", &["new", "shop", "--port", &port.to_string()]);
    let processes = Command::new("pgrep")
        .args(["-f", "__run shop"])
        .output()
        .unwrap();
    let processes = String::from_utf8(processes.stdout).unwrap();
    // Other tests have a project with this name, too
    let ours = processes.lines().find(|process| {
        let files = Command::new("lsof")
            .args(["-p", process, "-Fn"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&files.stdout).contains(&*home.path("home").to_string_lossy())
    });
    let killed = Command::new("kill")
        .args(["-9", ours.unwrap()])
        .status()
        .unwrap();
    assert!(killed.success());
    wait("end of the server", || try_get(port, "/").is_err());
    assert_eq!(home.state("shop"), "stopped");
    home.json("", &["start", "shop"]);
    assert_eq!(get(port, "/").0, 200);
}

#[test]
fn a_taken_port_is_an_error_at_once() {
    let home = Home::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    let (error, next) = home.error("", &["new", "shop", "--port", &port]);
    assert!(
        error.starts_with(&format!("Port {port} is used by")),
        "{error}"
    );
    assert!(next.contains("typo3-rust new --port "), "{next}");
    assert!(!home.path("shop").exists());
    home.json("", &["new", "shop", "--no-start"]);
    for command in ["start", "dev"] {
        let start = Instant::now();
        let (error, next) = home.error("shop", &[command, "--port", &port]);
        assert!(start.elapsed() < Duration::from_secs(10));
        assert!(
            error.starts_with(&format!("Port {port} is used by")),
            "{error}"
        );
        assert!(next.contains("--port "), "{next}");
    }
    assert_eq!(home.state("shop"), "stopped");
    // It keeps its own one. Nobody gets the port of another project
    let used = home.json("", &["list"])["projects"][0]["port"].clone();
    assert_ne!(used.to_string(), port);
    let (error, _) = home.error(
        "",
        &["new", "third", "--no-start", "--port", &used.to_string()],
    );
    assert!(error.contains("belongs to the project `shop`"), "{error}");
    assert!(!home.path("third").exists());
    let other = home.json("", &["new", "other", "--no-start"]);
    assert_ne!(other["url"], format!("http://127.0.0.1:{used}/"));
}

#[test]
fn a_project_that_was_moved_or_deleted() {
    let home = Home::new();
    let port = free_port();
    home.json(
        "",
        &["new", "a/shop", "--port", &port.to_string(), "--no-start"],
    );
    std::fs::create_dir(home.path("b")).unwrap();
    std::fs::rename(home.path("a/shop"), home.path("b/shop")).unwrap();
    assert_eq!(home.state("shop"), "missing");
    let (error, next) = home.error("", &["start", "shop"]);
    assert!(
        error.contains("is not in") && next.contains("typo3-rust add"),
        "{error} {next}"
    );
    // The same project with its port
    let found = home.json("b/shop", &["add"]);
    assert_eq!(
        (found["name"].as_str(), found["port"].as_u64()),
        (Some("shop"), Some(port.into()))
    );
    // A server whose files are gone ends by itself
    home.json("", &["start", "shop"]);
    std::fs::remove_dir_all(home.path("b/shop")).unwrap();
    // The process ends after its server
    wait("end of the server", || {
        home.json("", &["list"])["projects"][0]["started"].is_null()
    });
    assert!(try_get(port, "/").is_err());
    home.json("", &["remove", "shop"]);
    assert_eq!(home.state("shop"), "");
}

#[test]
fn nothing_is_created_over_something_else() {
    let home = Home::new();
    std::fs::create_dir(home.path("full")).unwrap();
    std::fs::write(home.path("full/a.txt"), "mine").unwrap();
    let (error, _) = home.error("", &["new", "full"]);
    assert!(error.contains("not empty"), "{error}");
    assert_eq!(std::fs::read_dir(home.path("full")).unwrap().count(), 1);
    let (_, next) = home.error("", &["new"]);
    assert!(next.contains("typo3-rust new my-site"), "{next}");
    let (error, _) = home.error("", &["new", "x", "--extension-key", "felogin"]);
    assert!(error.contains("felogin"), "{error}");
    assert!(!home.path("x").exists());

    // An empty directory without a terminal: which command does it
    std::fs::create_dir(home.path("empty")).unwrap();
    let output = home.run("empty", &[]);
    assert!(output.status.success());
    let text = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(text.contains("typo3-rust new ."), "{text}");
}

#[test]
fn demo_and_sitepackage_with_a_typed_password() {
    let home = Home::new();
    let port = free_port();
    let arguments = [
        "new",
        "site",
        "--json",
        "--content",
        "camino",
        "--port",
        &port.to_string(),
        "--password-stdin",
    ];
    let output = home.with_input("", &arguments, "typed by me\n");
    assert!(output.status.success(), "{output:?}");
    assert!(!String::from_utf8_lossy(&output.stdout).contains("typed by me"));
    assert!(get(port, "/").2.contains("Camino"));
    home.json("", &["stop", "site"]);

    let created = home.json(
        "",
        &[
            "new",
            "own",
            "--extension",
            "sitepackage",
            "--title",
            "Own site",
            "--no-start",
        ],
    );
    assert_eq!(created["isRunning"], false);
    let list = std::fs::read_to_string(home.path("own/typo3-rust.json")).unwrap();
    assert!(list.contains("packages/own"), "{list}");
    let port = free_port();
    home.json("own", &["start", "--port", &port.to_string()]);
    let body = get(port, "/").2;
    assert!(body.contains("Own site"), "{body}");
}

#[test]
fn snapshots_of_a_running_site() {
    let home = Home::new();
    let port = free_port();
    home.json("", &["new", "shop", "--port", &port.to_string()]);
    let database =
        || Connection::open(&home.path("shop/instance/database.sqlite").to_string_lossy()).unwrap();
    let saved = home.json("shop", &["snapshot", "first"]);
    assert_eq!(saved["name"], "first");
    database()
        .execute_batch("UPDATE tt_content SET header = 'Changed'; DELETE FROM cache_pages")
        .ok();
    database()
        .execute_batch("UPDATE tt_content SET header = 'Changed'")
        .unwrap();
    home.json("shop", &["restart"]);
    let (error, _) = home.error("shop", &["snapshot", "restore", "first"]);
    assert!(error.contains("Replace the site"), "{error}");
    let restored = home.json("shop", &["snapshot", "restore", "first", "--yes"]);
    let before = restored["before"]["name"].as_str().unwrap();
    // The server runs again as soon as the command ends
    assert!(get(port, "/").2.contains("Hello from TYPO3 Rust"));
    assert_eq!(home.state("shop"), "running");
    home.json("shop", &["snapshot", "restore", before, "--yes"]);
    let rows = database()
        .fetch_all("SELECT header FROM tt_content", &[])
        .unwrap();
    assert_eq!(rows[0]["header"].as_string(), "Changed");
    let titled = home.json("shop", &["snapshot", "before design"]);
    assert_eq!(
        (titled["name"].as_str(), titled["title"].as_str()),
        (Some("before-design"), Some("before design"))
    );
    let list = home.json("shop", &["snapshot", "list"]);
    assert_eq!(list["snapshots"].as_array().unwrap().len(), 4);
    home.json("shop", &["snapshot", "delete", "before design", "--yes"]);
    home.json("shop", &["snapshot", "delete", "first", "--yes"]);
    let (_, next) = home.error("shop", &["snapshot", "restore", "first", "--yes"]);
    assert!(next.contains("snapshot list"), "{next}");

    // The old meaning
    std::fs::create_dir(home.path("bare")).unwrap();
    std::fs::write(home.path("bare/typo3-rust.json"), "{\"extensions\": []}").unwrap();
    let (_, next) = home.error("bare", &["snapshot"]);
    assert!(
        next.contains("typo3-rust update") && next.contains("typo3-rust new"),
        "{next}"
    );
}

#[test]
fn users_and_their_passwords() {
    let home = Home::new();
    home.json("", &["new", "shop", "--no-start"]);
    let path = home
        .path("shop/instance/database.sqlite")
        .to_string_lossy()
        .into_owned();
    let query = |sql: &str| {
        Connection::open(&path)
            .unwrap()
            .fetch_all(sql, &[])
            .unwrap()
    };
    let change = |sql: &str| Connection::open(&path).unwrap().execute_batch(sql).unwrap();
    let created = home.json(
        "shop",
        &["user", "create", "editor", "--email", "e@example.com"],
    );
    assert_eq!(created["user"]["isAdmin"], false);
    assert!(created["generatedPassword"].is_string());
    for name in ["editor", "Upper", "with space", ""] {
        home.error("shop", &["user", "create", name]);
    }
    let list = home.json("shop", &["user", "list"]);
    assert_eq!(list["users"].as_array().unwrap().len(), 2);

    change("INSERT INTO be_sessions (ses_id, ses_userid) VALUES ('a', 1), ('b', 1), ('c', 2)");
    let hash = query("SELECT password FROM be_users WHERE uid = 1")[0]["password"].as_string();
    let arguments = ["user", "password", "admin", "--password-stdin", "--json"];
    let output = home.with_input("shop", &arguments, "password\n");
    assert!(!output.status.success());
    let error = String::from_utf8(output.stdout).unwrap();
    assert!(
        error.contains("an upper case letter, a digit, a special character"),
        "{error}"
    );
    let same = query("SELECT password FROM be_users WHERE uid = 1")[0]["password"].as_string();
    assert_eq!(same, hash);
    assert_eq!(query("SELECT * FROM be_sessions").len(), 3);

    let output = home.with_input("shop", &arguments, "Better-1-password\n");
    assert!(output.status.success(), "{output:?}");
    let result: Json = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["endedSessions"], 2);
    assert!(!String::from_utf8_lossy(&output.stdout).contains("Better"));
    assert_eq!(
        query("SELECT ses_id FROM be_sessions")[0]["ses_id"].as_string(),
        "c"
    );
    let other = query("SELECT password FROM be_users WHERE uid = 1")[0]["password"].as_string();
    assert!(other.starts_with("$argon2i") && other != hash);
    home.error("shop", &["user", "password", "nobody"]);
}

#[test]
fn what_the_server_works_with() {
    let home = Home::new();
    home.json("", &["new", "shop", "--no-start"]);
    let settings = home.path("shop/instance/typo3conf/system/settings.yaml");
    let settings = std::fs::read_to_string(settings).unwrap();
    let key = settings
        .split("encryptionKey: ")
        .nth(1)
        .unwrap()
        .lines()
        .next()
        .unwrap();
    let key = key.trim_matches('\'');
    for arguments in [
        &["config", "show"][..],
        &["config", "show", "SYS"],
        &["config", "show", "SYS.encryptionKey"],
    ] {
        let output = home.run("shop", arguments);
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(text.contains("encryptionKey: \"(not shown)\""), "{text}");
        assert!(!text.contains(key));
    }
    assert_eq!(
        home.json("shop", &["config", "show", "SYS.sitename"]),
        "Shop"
    );
    let routes = home.json("shop", &["routes", "web_layout"]);
    assert_eq!(routes["routes"][0]["path"], "/typo3/module/web/layout");

    let checks = home.json("shop", &["doctor"]);
    assert_eq!(checks["isGood"], true, "{checks}");
    let file = home.path("shop/instance/typo3conf/system/settings.yaml");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
    let output = home.run("shop", &["doctor"]);
    assert_eq!(output.status.code(), Some(1));
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("chmod 600"), "{text}");
}
