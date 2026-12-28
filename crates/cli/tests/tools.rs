//! The commands of `typo3-rust` for developers. A script stands in for Cargo, so that the tests
//! need no build; `a_new_extension_works` does everything for real.

#[path = "../../extbase/tests/oracle_extension/mod.rs"]
mod oracle_extension;
#[path = "../../server/tests/support/mod.rs"]
mod support;

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value as Json;
use support::{get, repository, snapshot, start, try_get};
use tempfile::TempDir;
use typo3_authentication::password_hashing::{Algorithm, PasswordHash};
use typo3_database::Connection;
use typo3_server::{Config, Registration};

const TOOL: &str = env!("CARGO_BIN_EXE_typo3-rust");
/// Part of every address of the reload script.
const RELOAD: &str = "/_typo3-rust/";

/// "Builds" a script that runs the test `site` below as development server, or fails while the
/// file `broken` exists.
const CARGO: &str = r#"#!/bin/sh
echo "$*" >> "$PROJECT/cargo.log"
if [ -e "$PROJECT/broken" ]; then echo "error: broken on purpose" >&2; exit 101; fi
while [ $# -gt 0 ]; do
  case "$1" in --target-dir) target=$2;; --bin) bin=$2;; esac
  shift
done
mkdir -p "$target/debug"
rm -f "$target/debug/$bin"
printf '#!/bin/sh\necho "$*" >> "$PROJECT/starts.log"\nSITE="$*" exec "%s" --exact site --nocapture\n' "$TEST_BINARY" > "$target/debug/$bin"
chmod +x "$target/debug/$bin"
"#;

fn register(registration: &mut Registration) {
    registration
        .extensions
        .extend(oracle_extension::extensions());
}

/// The development server the script above starts.
#[test]
fn site() {
    if let Ok(arguments) = std::env::var("SITE") {
        let _ = typo3_dev_server::run(arguments.split(' ').map(str::to_string), register);
    }
}

/// A project with the extension "book_list" and its instance.
struct Project {
    root: TempDir,
}

impl Project {
    fn new() -> Self {
        let project = Self::empty();
        let created = project.run(&["make", "extension", "packages/book_list", "--sample"]);
        assert!(created.status.success(), "{created:?}");
        let created = project.run(&["update"]);
        assert!(created.status.success(), "{created:?}");
        project
    }

    fn path(&self, path: &str) -> PathBuf {
        self.root.path().join(path)
    }

    /// A directory with the script that stands in for Cargo, but without extensions.
    fn empty() -> Self {
        let project = Self {
            root: TempDir::new().unwrap(),
        };
        project.write("cargo", CARGO);
        let executable = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        std::fs::set_permissions(project.path("cargo"), executable).unwrap();
        project
    }

    fn command(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new(TOOL);
        command
            .args(arguments)
            .current_dir(self.root.path())
            .env("TYPO3_RUST_HOME", self.path("home"))
            .env("CARGO", self.path("cargo"))
            .env("CARGO_TARGET_DIR", self.path("target"))
            .env("PROJECT", self.root.path())
            .env("TEST_BINARY", std::env::current_exe().unwrap());
        command
    }

    fn run(&self, arguments: &[&str]) -> Output {
        self.command(arguments).output().unwrap()
    }

    fn write(&self, path: &str, content: &str) {
        let path = self.path(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    fn append(&self, path: &str, text: &str) {
        let content = std::fs::read_to_string(self.path(path)).unwrap();
        self.write(path, &(content + text));
    }
}

fn errors(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// `typo3-rust dev`, stopped when it is dropped.
struct Dev<'p> {
    project: &'p Project,
    process: Child,
    port: u16,
}

impl<'p> Dev<'p> {
    fn start(project: &'p Project) -> Self {
        let port = support::free_port();
        let log = std::fs::File::create(project.path("dev.log")).unwrap();
        let process = project
            .command(&["dev", "--port", &port.to_string()])
            .stderr(log)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let dev = Self {
            project,
            process,
            port,
        };
        dev.wait("the server", |dev| dev.is_running());
        // Events of the files written before
        std::thread::sleep(Duration::from_millis(1000));
        dev
    }

    fn is_running(&self) -> bool {
        std::net::TcpStream::connect(("127.0.0.1", self.port)).is_ok()
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.project.path("dev.log")).unwrap()
    }

    fn wait(&self, what: &str, condition: impl Fn(&Self) -> bool) {
        let start = Instant::now();
        while !condition(self) {
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "no {what}:\n{}",
                self.log()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Id and message as the reload script gets them, empty while the server restarts.
    fn state(&self) -> (String, String) {
        let (_, _, body) = try_get(self.port, "/_typo3-rust/state?").unwrap_or_default();
        let state: Json = serde_json::from_str(&body).unwrap_or_default();
        let text = |name: &str| state[name].as_str().unwrap_or_default().to_string();
        (text("id"), text("message"))
    }

    /// Waits for another boot of the site and returns its id.
    fn wait_for_boot(&self, id: &str) -> String {
        self.wait("new boot", |dev| {
            !["", id].contains(&dev.state().0.as_str())
        });
        self.state().0
    }
}

impl Drop for Dev<'_> {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

#[test]
fn development_server_follows_the_files() {
    let project = Project::new();
    let mut dev = Dev::start(&project);
    let (id, message) = dev.state();
    assert_eq!(message, "");
    let (status, head, body) = get(dev.port, "/");
    assert_eq!(status, 200, "{body}");
    assert!(body.contains(&format!(
        "<script src=\"{RELOAD}reload.js?id={id}\"></script></body>"
    )));
    assert!(head.contains("cache-control: no-store"), "{head}");

    // The backend has a Content Security Policy with a nonce
    let (_, head, body) = get(dev.port, "/typo3/login");
    let nonce = body.split("reload.js?id=").nth(1).unwrap();
    let nonce = nonce.split('"').nth(2).unwrap().to_ascii_lowercase();
    assert!(
        nonce.len() > 20 && head.contains(&format!("'nonce-{nonce}'")),
        "{head}"
    );

    // Several files at once are one reload
    let boots = dev.log().matches("Reloaded in").count();
    let site = "instance/typo3conf/sites/main/config.yaml";
    let config = std::fs::read_to_string(project.path(site)).unwrap();
    for number in 0..5 {
        project.write(
            &format!("packages/book_list/Resources/Public/{number}.css"),
            "a{}",
        );
        std::thread::sleep(Duration::from_millis(40));
    }
    project.write(site, &config.replace("en_US", "de_DE"));
    dev.wait_for_boot(&id);
    assert!(get(dev.port, "/").2.contains("lang=\"de-DE\""));
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        dev.log().matches("Reloaded in").count(),
        boots + 1,
        "{}",
        dev.log()
    );

    // An instance that does not boot leaves the old one running
    let extension = "packages/book_list";
    for (file, broken, parts) in [
        (
            "instance/typo3conf/system/settings.yaml".to_string(),
            "SYS: [",
            ["settings.yaml", ""],
        ),
        (
            format!("{extension}/ext_localconf.yaml"),
            "- nothing: {}",
            ["EXT:book_list/ext_localconf.yaml", "entry 1"],
        ),
        (
            format!("{extension}/Configuration/JavaScriptModules.yaml"),
            "imports: [",
            ["EXT:book_list/Configuration/JavaScriptModules.yaml", ""],
        ),
    ] {
        let content = std::fs::read_to_string(project.path(&file)).unwrap_or_default();
        let id = dev.state().0;
        project.write(&file, broken);
        dev.wait("message", |dev| {
            parts.iter().all(|part| dev.state().1.contains(part))
        });
        assert_eq!(get(dev.port, "/").0, 200);
        assert_eq!(dev.state().0, id);
        project.write(&file, &content);
        dev.wait_for_boot(&id);
        assert_eq!(dev.state().1, "", "{file}");
    }

    // A new field comes into the database, which is copied before
    let database = || {
        let path = project.path("instance/database.sqlite");
        Connection::open(&path.to_string_lossy()).unwrap()
    };
    let id = dev.state().0;
    let table = "tx_booklist_domain_model_item";
    database()
        .execute_batch(&format!(
            "INSERT INTO {table} (pid, title) VALUES (1, 'kept')"
        ))
        .unwrap();
    project.write(
        &format!("{extension}/Configuration/TCA/Overrides/item.yaml"),
        &format!(
            "- addTCAcolumns:\n    table: {table}\n    columnArray: {{subtitle: {{label: Subtitle, config: {{type: input}}}}}}\n"
        ),
    );
    dev.wait_for_boot(&id);
    let rows = database()
        .fetch_all(&format!("SELECT title, subtitle FROM {table}"), &[])
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["title"].as_string(), "kept");
    let copies = |project: &Project| {
        std::fs::read_dir(project.path("instance"))
            .unwrap()
            .filter(|entry| {
                let name = entry.as_ref().unwrap().file_name();
                name.to_string_lossy().starts_with("database.sqlite.2")
            })
            .count()
    };
    assert_eq!(copies(&project), 1, "{}", dev.log());

    // A hook that nothing calls is named once
    let id = dev.state().0;
    let localconf = format!("{extension}/ext_localconf.yaml");
    project.append(
        &localconf,
        "\n- set: {path: [SC_OPTIONS, t3lib/class.t3lib_tcemain.php, processDatamapClass, mine], value: Vendor\\Guard}\n",
    );
    let id = dev.wait_for_boot(&id);
    let uncalled = "book_list: hook processDatamapClass (t3lib/class.t3lib_tcemain.php): Vendor\\Guard: this check does not take place";
    assert_eq!(dev.log().matches(uncalled).count(), 1, "{}", dev.log());
    project.write("packages/book_list/Resources/Public/a.css", "a{}");
    dev.wait_for_boot(&id);
    assert_eq!(dev.log().matches(uncalled).count(), 1, "{}", dev.log());

    // Files of the server and of PHP classes do not boot the site
    let id = dev.state().0;
    project.write("instance/typo3temp/assets/a.css", "a{}");
    project.write("packages/book_list/Classes/A.php", "<?php");
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(dev.state().0, id);

    // While the build fails, the old server answers
    project.write("broken", "");
    project.append("packages/book_list/src/lib.rs", "// changed\n");
    dev.wait("message", |dev| dev.state().1.contains("does not compile"));
    assert!(
        dev.log().contains("error: broken on purpose"),
        "{}",
        dev.log()
    );
    assert_eq!(dev.state().0, id);
    assert_eq!(get(dev.port, "/").0, 200);

    std::fs::remove_file(project.path("broken")).unwrap();
    project.append("packages/book_list/src/lib.rs", "// repaired\n");
    let id = dev.wait_for_boot(&id);
    let starts = std::fs::read_to_string(project.path("starts.log")).unwrap();
    let starts: Vec<bool> = starts.lines().map(|line| line == "--help").collect();
    assert_eq!(
        starts,
        [true, false, true, false],
        "first start of a binary"
    );
    assert_ne!(id, "");
    assert_eq!(dev.state().1, "");

    dev.process.kill().unwrap();
    dev.wait("end of the server", |dev| !dev.is_running());
}

#[test]
fn development_server_is_for_this_machine_only() {
    let project = Project::new();
    for address in ["0.0.0.0:0", "[::]:0", "192.0.2.1:0"] {
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "site", "--nocapture"])
            .env(
                "SITE",
                format!(
                    "--instance {} --listen {address}",
                    project.path("instance").display()
                ),
            )
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(
            errors(&output).contains("only for this machine"),
            "{output:?}"
        );
    }
}

#[test]
fn normal_server_has_no_reload_script() {
    // Only the crates of the tool and the second binary of a project link it
    let project = Project::new();
    assert!(project.run(&["test"]).status.success());
    let has = |file: PathBuf| {
        let content = std::fs::read_to_string(file).unwrap();
        content.contains("dev-server") || content.contains("dev_server")
    };
    let manifest = |name: &str| repository().join("crates").join(name).join("Cargo.toml");
    assert!(has(project.path("build/src/dev.rs")));
    assert!(!has(project.path("build/src/main.rs")));
    assert!(has(manifest("cli")));
    assert!(!has(manifest("server")));
    let (_runtime, port) = start(Config {
        instance: project.path("instance"),
        repository: repository(),
        extensions: project.path("packages"),
        register,
    });
    let (status, _, body) = get(port, "/");
    assert_eq!(status, 200, "{body}");
    assert!(!body.contains(RELOAD), "{body}");
    assert_eq!(get(port, "/_typo3-rust/reload.js").0, 404);
}

#[test]
fn only_public_files_of_an_extension_outside_of_the_checkout() {
    let project = Project::new();
    project.write("packages/book_list/Resources/Public/a.css", "public");
    project.write("packages/book_list/Resources/Private/a.css", "private");
    project.write("packages/other/Resources/Public/a.css", "private");
    let link = |target: &str, name: &str| {
        let public = project.path("packages/book_list/Resources/Public");
        std::os::unix::fs::symlink(project.path(target), public.join(name)).unwrap();
    };
    link("packages/book_list/Resources/Private/a.css", "link.css");
    link("packages/other", "other");
    let (_runtime, port) = start(Config {
        instance: project.path("instance"),
        repository: repository(),
        extensions: project.path("packages"),
        register,
    });
    let resources = "/typo3conf/ext/book_list/Resources";
    assert_eq!(get(port, &format!("{resources}/Public/a.css")).2, "public");
    let private = project.path("packages/book_list/Resources/Private/a.css");
    for path in [
        format!("{resources}/Private/a.css"),
        format!("{resources}/Public/../Private/a.css"),
        format!("{resources}/Public/%2e%2e/Private/a.css"),
        format!("{resources}/Public/..%2fPrivate/a.css"),
        format!("{resources}/Public/{}", private.display()),
        format!("{resources}/Public/link.css"),
        format!("{resources}/Public/other/Resources/Public/a.css"),
        "/typo3conf/ext/other/Resources/Public/a.css".into(),
        "/typo3conf/ext/book_list/composer.json".into(),
        "/typo3conf/ext/book_list/src/lib.rs".into(),
        "/typo3conf/sites/main/config.yaml".into(),
        "/typo3conf/system/settings.yaml".into(),
        "/typo3conf/system/extensions.yaml".into(),
    ] {
        let (status, _, body) = get(port, &path);
        assert_ne!(status, 200, "{path}: {body}");
        assert!(!body.contains("private"), "{path}: {body}");
    }
}

#[test]
fn new_extension_and_generated_crate() {
    let project = Project::new();
    let list = std::fs::read_to_string(project.path("typo3-rust.json")).unwrap();
    let list: Json = serde_json::from_str(&list).unwrap();
    assert_eq!(
        list["extensions"],
        serde_json::json!(["packages/book_list"])
    );
    let mut directories = vec![project.path("packages/book_list")];
    let mut files = 0;
    while let Some(directory) = directories.pop() {
        for entry in std::fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            assert!(!path.to_string_lossy().contains("__"), "{path:?}");
            if path.is_dir() {
                directories.push(path);
            } else {
                files += 1;
                let content = std::fs::read_to_string(&path).unwrap();
                assert!(!content.contains("__"), "{path:?}");
            }
        }
    }
    assert_eq!(files, 14);

    for (arguments, message) in [
        (
            ["make", "extension", "packages/book_list", "--sample"],
            "has an extension book_list",
        ),
        (
            ["make", "extension", "packages/BookList", "--sample"],
            "extension key",
        ),
        (
            ["make", "extension", "packages/9", "--sample"],
            "extension key",
        ),
        (
            ["make", "extension", "packages/felogin", "--sample"],
            "TYPO3 has an extension",
        ),
    ] {
        let output = project.run(&arguments);
        assert!(!output.status.success());
        assert!(errors(&output).contains(message), "{output:?}");
    }

    // An extension without Rust code, such as a theme, is only linked
    project.write(
        "theme/composer.json",
        r#"{"name": "a/theme", "type": "typo3-cms-extension", "extra": {"typo3/cms": {"extension-key": "my_theme"}}}"#,
    );
    project.write(
        "typo3-rust.json",
        r#"{"extensions": ["packages/book_list", "theme"]}"#,
    );
    let output = project.run(&["test"]);
    assert!(
        errors(&output).contains("does not know the extension my_theme"),
        "{output:?}"
    );
    let output = project.run(&["update"]);
    assert!(output.status.success(), "{output:?}");
    let output = project.run(&["test"]);
    assert!(output.status.success(), "{output:?}");
    let theme = project.path("theme").canonicalize().unwrap();
    assert_eq!(
        std::fs::read_link(project.path("build/extensions/my_theme")).unwrap(),
        theme
    );
    let source = std::fs::read_to_string(project.path("build/src/main.rs")).unwrap();
    assert!(
        source.contains("book_list::register(registration);"),
        "{source}"
    );
    assert!(!source.contains("my_theme"), "{source}");

    // Cargo accepts the generated workspace
    let metadata = Command::new(env!("CARGO"))
        .args([
            "metadata",
            "--no-deps",
            "--format-version",
            "1",
            "--manifest-path",
        ])
        .arg(project.path("build/Cargo.toml"))
        .output()
        .unwrap();
    assert!(metadata.status.success(), "{metadata:?}");
    let metadata: Json = serde_json::from_slice(&metadata.stdout).unwrap();
    let packages = metadata["packages"].as_array().unwrap();
    assert!(
        packages
            .iter()
            .any(|package| package["name"] == "book-list")
    );
}

#[test]
fn package_has_all_the_server_needs_and_nothing_else() {
    let project = Project::new();
    let database = Connection::open(&project.path("instance/database.sqlite").to_string_lossy());
    let database = database.unwrap();
    database
        .execute_batch(
            "DELETE FROM be_sessions; INSERT INTO be_sessions (ses_id) VALUES ('secret')",
        )
        .unwrap();
    let hash = PasswordHash::new(Algorithm::Argon2i, &typo3_php::Array::new()).unwrap();
    let hash = hash.hashed_password(b"password").unwrap().unwrap();
    database
        .execute_batch(&format!("UPDATE be_users SET password = '{hash}'"))
        .unwrap();
    let extension = "packages/book_list";
    project.write("outside.txt", "secret");
    project.write(&format!("{extension}/.env"), "secret");
    project.write(&format!("{extension}/Classes/A.php"), "secret");
    project.write(&format!("{extension}/Resources/Public/a.css"), "public");
    let link = project.path(&format!("{extension}/Resources/Public/link.txt"));
    std::os::unix::fs::symlink(project.path("outside.txt"), link).unwrap();
    project.write("instance/fileadmin/a.txt", "a file");
    project.write("instance/fileadmin/_processed_/a.txt", "secret");
    project.write("instance/typo3temp/var/a.txt", "secret");
    project.write("instance/backup.sql", "secret");

    let settings = project.path("instance/typo3conf/system/settings.yaml");
    let mode = |path: &Path| {
        std::os::unix::fs::PermissionsExt::mode(&path.metadata().unwrap().permissions()) & 0o777
    };
    assert_eq!(mode(&settings), 0o600);
    let output = project.run(&["package", "--debug", "--output", "out/site"]);
    assert!(output.status.success(), "{output:?}");
    let log = errors(&output);
    assert!(log.contains("has the password \"password\""), "{log}");
    assert!(log.contains("answers to any host name"), "{log}");
    assert!(project.path("out/site.tar.gz").is_file());

    let listed = Command::new("tar")
        .arg("-tzf")
        .arg(project.path("out/site.tar.gz"))
        .output()
        .unwrap();
    let listed = String::from_utf8(listed.stdout).unwrap();
    let files: Vec<&str> = listed.lines().filter(|file| !file.ends_with('/')).collect();
    let of_extension: Vec<&&str> = files
        .iter()
        .filter(|file| file.contains("/extensions/"))
        .collect();
    for file in &of_extension {
        let path = file.strip_prefix("site/extensions/book_list/").unwrap();
        assert!(
            ["composer.json", "ext_localconf.yaml"].contains(&path)
                || path.starts_with("Configuration/")
                || path.starts_with("Resources/"),
            "{file}"
        );
    }
    assert!(of_extension.len() > 5);
    let mut instance: Vec<&str> = files
        .iter()
        .filter_map(|file| file.strip_prefix("site/instance/"))
        .collect();
    instance.sort();
    assert_eq!(
        instance,
        [
            "database.sqlite",
            "fileadmin/a.txt",
            "typo3conf/sites/main/config.yaml",
            "typo3conf/sites/main/setup.typoscript",
            "typo3conf/system/extensions.yaml",
            "typo3conf/system/settings.yaml",
        ]
    );
    let packaged = "out/site/instance/typo3conf/system/settings.yaml";
    assert_eq!(mode(&project.path(packaged)), 0o600);
    std::fs::create_dir(project.path("unpacked")).unwrap();
    let unpacked = Command::new("tar")
        .arg("-xzf")
        .arg(project.path("out/site.tar.gz"))
        .arg("-C")
        .arg(project.path("unpacked"))
        .status()
        .unwrap();
    assert!(unpacked.success());
    let unpacked = "unpacked/site/instance/typo3conf/system/settings.yaml";
    assert_eq!(mode(&project.path(unpacked)), 0o600);
    for file in ["typo3-rust", "LICENSE.txt"] {
        assert!(files.contains(&format!("site/{file}").as_str()), "{file}");
    }
    assert!(!listed.contains("link.txt"));
    assert!(!listed.contains("/Classes/"));
    let copy = Connection::open(
        &project
            .path("out/site/instance/database.sqlite")
            .to_string_lossy(),
    );
    let copy = copy.unwrap();
    assert!(
        copy.fetch_all("SELECT * FROM be_sessions", &[])
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        database
            .fetch_all("SELECT * FROM be_sessions", &[])
            .unwrap()
            .len(),
        1
    );

    // It may hold the data of a running instance
    project.write("out/site/LICENSE.txt", "untouched");
    let again = project.run(&["package", "--debug", "--output", "out/site"]);
    assert!(!again.status.success());
    let license = std::fs::read_to_string(project.path("out/site/LICENSE.txt"));
    assert_eq!(license.unwrap(), "untouched");

    // The database is older than the configuration
    let sql = format!("{extension}/ext_tables.sql");
    project.write(&sql, "CREATE TABLE tx_new (a int);");
    let output = project.run(&["package", "--debug", "--output", "out/stale"]);
    let warning = "database is out of date (new table tx_new)";
    assert!(errors(&output).contains(warning), "{output:?}");
    std::fs::remove_file(project.path(&sql)).unwrap();

    // With other passwords and a host name there is nothing to warn about
    database
        .execute_batch("UPDATE be_users SET password = ''")
        .unwrap();
    let content = std::fs::read_to_string(&settings).unwrap();
    let pattern = "trustedHostsPattern: '.*'";
    assert!(content.contains(pattern), "{content}");
    let content = content.replace(pattern, "trustedHostsPattern: 'example\\.com'");
    std::fs::write(&settings, content).unwrap();
    let output = project.run(&["package", "--debug", "--output", "out/safe"]);
    assert!(output.status.success(), "{output:?}");
    assert!(!errors(&output).contains("WARNING"), "{output:?}");

    // The key of the PHP tests is public
    let content = std::fs::read_to_string(&settings).unwrap();
    let key = content.split("encryptionKey: ").nth(1).unwrap();
    let key = key.lines().next().unwrap();
    std::fs::write(
        &settings,
        content.replace(key, "i-am-not-a-secure-encryption-key"),
    )
    .unwrap();
    let output = project.run(&["package", "--debug", "--output", "out/public"]);
    assert!(!output.status.success());
    assert!(errors(&output).contains("encryption key"), "{output:?}");
    assert!(!project.path("out/public").exists());

    // The page comes from the package alone
    drop(std::fs::remove_dir_all(project.path("packages")));
    let (_runtime, port) = start(Config {
        instance: project.path("out/site/instance"),
        repository: project.path("out/site/repository"),
        extensions: project.path("out/site/extensions"),
        register,
    });
    let (status, _, body) = get(port, "/");
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("Hello from TYPO3 Rust"), "{body}");
    let (status, _, body) = get(port, "/typo3/login");
    assert_eq!(status, 200, "{body}");
    let css = get(port, "/typo3conf/ext/book_list/Resources/Public/a.css");
    assert_eq!(css.2, "public");
}

#[test]
#[ignore = "builds the whole server"]
fn a_new_extension_works() {
    let root = TempDir::new().unwrap();
    for arguments in [
        &["make", "extension", "packages/book_list", "--sample"][..],
        &["make", "module", "Statistics"],
        &["update"],
        &["test"],
    ] {
        let status = Command::new(TOOL)
            .args(arguments)
            .current_dir(root.path())
            .status()
            .unwrap();
        assert!(status.success(), "{arguments:?}");
    }
}

/// The records of all tables besides those the tools and logins write.
fn records(instance: &Path) -> Vec<String> {
    let path = instance.join("database.sqlite");
    let connection = Connection::open(&path.to_string_lossy()).unwrap();
    let tables = connection
        .fetch_all(
            "SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name",
            &[],
        )
        .unwrap();
    tables
        .iter()
        .map(|table| {
            let name = table["name"].as_string();
            let rows = connection
                .fetch_all(&format!("SELECT * FROM \"{name}\""), &[])
                .unwrap();
            format!("{name}: {rows:?}")
        })
        .collect()
}

#[test]
fn an_update_keeps_everything() {
    let project = Project::new();
    let instance = project.path("instance");
    let settings = instance.join("typo3conf/system/settings.yaml");
    let key = std::fs::read_to_string(&settings).unwrap();
    let key = key.split("encryptionKey: ").nth(1).unwrap();
    assert!(key.lines().next().unwrap().trim_matches('\'').len() == 96);
    std::fs::write(
        &settings,
        format!("# mine\nSYS: {{encryptionKey: {}}}\n", "ab".repeat(48)),
    )
    .unwrap();
    project.write(
        "instance/typo3conf/sites/main/config.yaml",
        "rootPageId: 1\nbase: /mine/\n",
    );
    let before = records(&instance);
    let state = |file: &str| std::fs::read_to_string(instance.join(file)).unwrap();
    let files = [
        "typo3conf/system/settings.yaml",
        "typo3conf/sites/main/config.yaml",
    ];
    let contents = files.map(state);

    // Nothing to do, no copy of the database
    let output = project.run(&["update"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(errors(&output), "");
    assert_eq!(records(&instance), before);

    // A new extension
    let output = project.run(&["make", "extension", "packages/films", "--sample"]);
    assert!(output.status.success(), "{output:?}");
    let output = project.run(&["update"]);
    let log = errors(&output);
    assert!(output.status.success(), "{log}");
    assert!(
        log.contains("Copy of the database: database.sqlite."),
        "{log}"
    );
    assert!(
        log.contains("new table tx_films_domain_model_item"),
        "{log}"
    );
    assert!(state("typo3conf/system/extensions.yaml").ends_with("- book_list\n- films\n"));
    let after = records(&instance);
    for table in &before {
        assert!(after.contains(table), "{table}");
    }

    // An extension that is gone, its table stays
    project.write(
        "typo3-rust.json",
        r#"{"extensions": ["packages/book_list"]}"#,
    );
    let output = project.run(&["update"]);
    let log = errors(&output);
    assert!(output.status.success(), "{log}");
    assert!(log.contains("The extension films is gone."), "{log}");
    assert!(
        log.contains("not changed: unused table tx_films_domain_model_item"),
        "{log}"
    );
    assert!(state("typo3conf/system/extensions.yaml").ends_with("- book_list\n"));
    assert_eq!(records(&instance), after);
    assert_eq!(files.map(state), contents);

    // An error changes neither the list nor the database
    project.write(
        "typo3-rust.json",
        r#"{"extensions": ["packages/book_list", "packages/films"]}"#,
    );
    project.write("packages/films/ext_localconf.yaml", "- nothing: {}");
    let output = project.run(&["update"]);
    assert!(!output.status.success());
    assert!(
        errors(&output).contains("EXT:films/ext_localconf.yaml"),
        "{output:?}"
    );
    assert!(state("typo3conf/system/extensions.yaml").ends_with("- book_list\n"));
}

#[test]
fn an_instance_of_php_is_taken_over() {
    let directory = TempDir::new().unwrap();
    let project = Project::empty();
    snapshot(directory.path());
    let path = directory.path().join("instance.json");
    let recorded = std::fs::read_to_string(&path).unwrap();
    let mut environment: Json = serde_json::from_str(&recorded).unwrap();
    let packages = environment["packages"].as_array_mut().unwrap();
    packages.retain(|package| {
        !["json_response", "private_container"].contains(&package["key"].as_str().unwrap())
    });
    std::fs::write(&path, environment.to_string()).unwrap();
    let recorded = std::fs::read_to_string(&path).unwrap();
    let before = records(directory.path());
    let instance = directory.path().to_string_lossy().into_owned();
    let output = project.run(&["update", "--instance", &instance]);
    assert!(output.status.success(), "{output:?}");
    assert!(errors(&output).contains("files of its own"), "{output:?}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), recorded);
    let after = records(directory.path());
    for table in &before {
        assert!(after.contains(table), "{table}");
    }
    let (_runtime, port) = start(Config {
        instance: directory.path().to_path_buf(),
        repository: repository(),
        extensions: PathBuf::new(),
        register,
    });
    assert!(get(port, "/").2.contains("Hello from Rust"));
}

#[test]
fn demo_instances() {
    let project = Project::empty();
    let mut keys = Vec::new();
    for (name, text) in [("demo", "Rendered by the Rust port"), ("camino", "Camino")] {
        let output = project.run(&["demo", name, name]);
        let log = errors(&output);
        assert!(output.status.success(), "{log}");
        assert!(
            log.contains("admin") && log.contains("the password \"password\""),
            "{log}"
        );
        let again = project.run(&["demo", name, name]);
        assert!(errors(&again).contains("not empty"), "{again:?}");

        let settings = project.path(&format!("{name}/typo3conf/system/settings.yaml"));
        let settings = std::fs::read_to_string(settings).unwrap();
        keys.push(
            settings
                .split("encryptionKey: ")
                .nth(1)
                .unwrap()
                .lines()
                .next()
                .unwrap()
                .to_string(),
        );
        let mbox = settings.split("transport_mbox_file: /instance/").nth(1);
        assert_eq!(mbox.is_some(), name == "demo", "{settings}");
        // The transport does not create the directory
        let takes_mails = |instance: &str| {
            let mbox = mbox.and_then(|rest| rest.lines().next());
            let file = mbox.map(|mbox| project.path(instance).join(mbox));
            file.is_none_or(|file| file.parent().unwrap().is_dir())
        };
        assert!(takes_mails(name), "{settings}");
        let (_runtime, port) = start(Config {
            instance: project.path(name),
            repository: repository(),
            extensions: PathBuf::new(),
            register: |_| {},
        });
        for path in ["/", "/de/", "/typo3/login"] {
            let (status, _, body) = get(port, path);
            assert_eq!(status, 200, "{name} {path}: {body}");
        }
        let (_, _, body) = get(port, "/");
        assert!(body.contains(text), "{body}");
        // The records are complete: nothing to add, nothing that has no table
        let output = project.run(&["update", "--instance", name]);
        assert!(output.status.success(), "{output:?}");
        assert_eq!(errors(&output), "", "{name}");

        // The package has the extension the instance links to
        let out = format!("out/{name}");
        let output = project.run(&["package", "--debug", "--instance", name, "--output", &out]);
        assert!(output.status.success(), "{output:?}");
        let (_runtime, port) = start(Config {
            instance: project.path(&format!("{out}/instance")),
            repository: project.path(&format!("{out}/repository")),
            extensions: project.path(&format!("{out}/extensions")),
            register: |_| {},
        });
        let (status, _, page) = get(port, "/");
        assert_eq!(status, 200, "{page}");
        assert!(page.contains(text), "{page}");
        assert!(takes_mails(&format!("{out}/instance")), "{settings}");
        assert!(
            !project
                .path(&format!("{out}/instance/typo3conf/ext"))
                .exists()
        );
    }
    assert_ne!(keys[0], keys[1]);
}
