//! `typo3-rust import` as people use it, with the recorded project of `typo3-project`.

#[path = "../../server/tests/support/mod.rs"]
mod support;

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::Value as Json;
use tempfile::TempDir;

const SECRETS: [&str; 2] = ["typo3rust-import", "mail-password-of-the-test"];

struct Home {
    root: TempDir,
}

impl Home {
    fn new() -> Self {
        let root = TempDir::new().unwrap();
        copy(&fixtures().join("classic"), &root.path().join("shop"));
        Self { root }
    }

    fn path(&self, path: &str) -> PathBuf {
        self.root.path().canonicalize().unwrap().join(path)
    }

    fn command(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_typo3-rust"));
        command
            .args(arguments)
            .current_dir(self.path(""))
            .env("HOME", self.path(""))
            .env("TYPO3_RUST_HOME", self.path("home"))
            .stdin(Stdio::null());
        command
    }

    /// The output, in which no secret of the project may be.
    fn run(&self, arguments: &[&str]) -> (bool, String, String) {
        let output: Output = self.command(arguments).output().unwrap();
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        let (out, err) = (text(&output.stdout), text(&output.stderr));
        for secret in SECRETS {
            assert!(!out.contains(secret) && !err.contains(secret), "{out}{err}");
        }
        (output.status.success(), out, err)
    }

    fn json(&self, arguments: &[&str]) -> Json {
        let (ok, out, err) = self.run(&[arguments, &["--json"]].concat());
        assert!(ok, "{arguments:?}: {out}{err}");
        serde_json::from_str(&out).unwrap_or_else(|_| panic!("{out}{err}"))
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = self.command(&["stop", "--all"]).output();
    }
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../project/tests/fixtures/import")
}

fn dump() -> String {
    fixtures().join("classic.sql.gz").display().to_string()
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        match entry.path().is_dir() {
            true => copy(&entry.path(), &target),
            false => {
                std::fs::copy(entry.path(), target).unwrap();
            }
        }
    }
}

#[test]
fn a_check_and_an_import() {
    let home = Home::new();
    let dump = dump();
    let checked = home.json(&["import", "shop", "--check", "--dump", &dump]);
    assert_eq!(checked["version"], "14.3.13");
    assert!(checked["findings"].as_array().unwrap().len() > 10);
    assert!(!home.path("shop-rust").exists());
    assert_eq!(home.json(&["list"])["projects"], Json::Array(Vec::new()));

    let port = support::free_port().to_string();
    let imported = home.json(&["import", "shop", "--dump", &dump, "--port", &port]);
    assert_eq!(imported["name"], "shop-rust");
    assert_eq!(
        Path::new(imported["directory"].as_str().unwrap()),
        home.path("shop-rust")
    );
    // It runs, and answers for the host the site has
    let mut stream = std::net::TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
    use std::io::{Read, Write};
    write!(
        stream,
        "GET /texts HTTP/1.1\r\nHost: 127.0.0.1:13423\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    assert!(answer.contains("Größe: 5 €"), "{answer}");
}

#[test]
fn mistakes_say_what_to_do() {
    let home = Home::new();
    let dump = dump();
    std::fs::create_dir_all(home.path("empty/public")).unwrap();
    std::fs::write(home.path("empty/composer.json"), "{}").unwrap();
    for (arguments, expected) in [
        (vec!["import", "nowhere"], "nowhere"),
        (vec!["import", "empty"], "composer install"),
        (vec!["import", "empty/public"], "composer.json"),
        (
            vec!["import", "shop", "shop/new", "--dump", &dump],
            "directory of the original",
        ),
        // The server of the recorded project is in a container that does not run
        (vec!["import", "shop"], "ddev export-db"),
        (
            vec![
                "import",
                "shop",
                "--source-password-env",
                "NOT_SET_ANYWHERE",
            ],
            "NOT_SET_ANYWHERE",
        ),
        (
            vec!["import", "shop", "--dump", "missing.sql"],
            "missing.sql",
        ),
        (
            vec!["import", "shop", "--dump", &dump, "--source-host", "a"],
            "--source-host",
        ),
    ] {
        let (ok, out, err) = home.run(&arguments);
        assert!(!ok, "{arguments:?}");
        assert!(
            format!("{out}{err}").contains(expected),
            "{arguments:?}: {out}{err}"
        );
        assert!(!home.path("shop-rust").exists(), "{arguments:?}");
    }
}

/// The process is killed while it works, at several moments.
#[test]
fn a_killed_import_can_be_repeated() {
    let home = Home::new();
    let dump = dump();
    let arguments = ["import", "shop", "new", "--dump", &dump, "--no-start"];
    let mark = home.path("new/.typo3-rust-import.json");
    let mut killed = 0;
    for wait in [0, 50, 150, 300] {
        let mut process = home
            .command(&arguments)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        while !mark.exists() && process.try_wait().unwrap().is_none() {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        std::thread::sleep(std::time::Duration::from_millis(wait));
        process.kill().unwrap();
        process.wait().unwrap();
        if !mark.exists() {
            break;
        }
        killed += 1;
    }
    assert!(killed > 0);
    if mark.exists() {
        home.json(&arguments);
    }
    assert!(!mark.exists());
    let database = home.path("new/instance/database.sqlite");
    let database = typo3_database::Connection::open(&database.to_string_lossy()).unwrap();
    let rows = database
        .fetch_all("SELECT uid FROM tx_legacy_items", &[])
        .unwrap();
    assert_eq!(rows.len(), 2);
}
