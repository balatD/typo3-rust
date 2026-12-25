//! install.sh and `self update` in a home directory of their own, with a small repository and a
//! script that stands in for Cargo.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value as Json;
use tempfile::TempDir;

const TOOL: &str = env!("CARGO_BIN_EXE_typo3-rust");
const SCRIPT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../install.sh");

/// "Builds" a program that says the version in the checkout, or fails with the version "broken".
const CARGO: &str = r#"#!/bin/sh
echo "$*" >> "$ROOT/cargo.log"
if [ "$(cat version)" = broken ]; then echo "error: broken on purpose" >&2; exit 101; fi
mkdir -p target/release
printf '#!/bin/sh\necho "typo3-rust %s"\n' "$(cat version)" > target/release/typo3-rust
chmod +x target/release/typo3-rust
"#;

struct Machine {
    root: TempDir,
}

impl Machine {
    fn new() -> Self {
        let machine = Self {
            root: TempDir::new().unwrap(),
        };
        for directory in ["user/.local/bin", "repository/typo3/sysext/core"] {
            std::fs::create_dir_all(machine.path(directory)).unwrap();
        }
        machine.write("cargo", CARGO);
        let executable = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(machine.path("cargo"), executable).unwrap();
        machine.write("repository/.gitignore", "/target/\n");
        machine.git(&["init", "--quiet", "--initial-branch", "main"]);
        machine.publish("one");
        machine
    }

    fn path(&self, path: &str) -> PathBuf {
        self.root.path().canonicalize().unwrap().join(path)
    }

    fn write(&self, path: &str, content: &str) {
        std::fs::write(self.path(path), content).unwrap();
    }

    fn git(&self, arguments: &[&str]) {
        let status = Command::new("git")
            .args(["-c", "user.name=a", "-c", "user.email=a@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(arguments)
            .current_dir(self.path("repository"))
            .status()
            .unwrap();
        assert!(status.success(), "{arguments:?}");
    }

    fn publish(&self, version: &str) {
        self.write("repository/version", version);
        self.git(&["add", "."]);
        self.git(&["commit", "--quiet", "-m", version]);
    }

    /// The program with only the environment of this machine.
    fn command(&self, program: &str, path: &str) -> Command {
        let mut command = Command::new(program);
        command
            .env("HOME", self.path("user"))
            .env("TYPO3_RUST_HOME", self.path("user/tool"))
            .env(
                "TYPO3_RUST_REPOSITORY",
                format!("file://{}", self.path("repository").display()),
            )
            .env("CARGO", self.path("cargo"))
            .env("ROOT", self.path(""))
            .env("PATH", format!("{path}:/usr/bin:/bin"));
        command
    }

    fn install(&self, path: &str) -> Output {
        self.command("sh", path).arg(SCRIPT).output().unwrap()
    }

    fn update(&self) -> (bool, Json) {
        let mut command = self.command(TOOL, "/nowhere");
        let output = command.args(["self", "update", "--json"]).output().unwrap();
        let json = serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{output:?}"));
        (output.status.success(), json)
    }

    fn version(&self, program: &Path) -> String {
        let output = Command::new(program).output().unwrap();
        String::from_utf8(output.stdout).unwrap().trim().to_string()
    }
}

#[test]
fn installation_and_update() {
    let machine = Machine::new();
    let bin = machine.path("user/.local/bin");
    let output = machine.install(&bin.to_string_lossy());
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(output.status.success(), "{output:?}");
    assert!(text.contains("Installed typo3-rust one"), "{text}");
    assert!(!text.contains("is not in your PATH"), "{text}");
    let program = bin.join("typo3-rust");
    assert_eq!(machine.version(&program), "typo3-rust one");
    let mode = machine
        .path("user/tool")
        .metadata()
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700);
    // Nothing else is in the home directory, above all no changed file of a shell
    let mut names: Vec<_> = std::fs::read_dir(machine.path("user"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    assert_eq!(names, [".local", "tool"]);

    let (is_good, result) = machine.update();
    assert!(is_good && result["isNew"] == false, "{result}");
    machine.publish("two");
    let (is_good, result) = machine.update();
    assert!(is_good && result["isNew"] == true, "{result}");
    assert_eq!(machine.version(&program), "typo3-rust two");

    // A version that cannot be built changes nothing, and the next one is found
    machine.publish("broken");
    for _ in 0..2 {
        let (is_good, result) = machine.update();
        assert!(!is_good);
        assert!(
            result["error"]
                .as_str()
                .unwrap()
                .contains("broken on purpose"),
            "{result}"
        );
        assert_eq!(machine.version(&program), "typo3-rust two");
        let version = std::fs::read_to_string(machine.path("user/tool/source/version"));
        assert_eq!(version.unwrap(), "two");
    }
    machine.publish("three");
    // The script updates, too
    assert!(machine.install(&bin.to_string_lossy()).status.success());
    assert_eq!(machine.version(&program), "typo3-rust three");
    assert_eq!(machine.update().1["isNew"], false);

    machine.write("user/tool/source/version", "mine");
    let (is_good, result) = machine.update();
    assert!(
        !is_good
            && result["error"]
                .as_str()
                .unwrap()
                .contains("There are changes"),
        "{result}"
    );
    assert!(!machine.install(&bin.to_string_lossy()).status.success());
}

#[test]
fn installation_says_what_is_missing() {
    let machine = Machine::new();
    let output = machine.install("/nowhere");
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(output.status.success(), "{output:?}");
    assert!(
        text.contains("is not in your PATH") && text.contains("fish_add_path"),
        "{text}"
    );

    let bin = machine.path("user/.local/bin");
    std::fs::remove_file(bin.join("typo3-rust")).unwrap();
    std::fs::write(bin.join("typo3-rust"), "another program").unwrap();
    let output = machine.install(&bin.to_string_lossy());
    assert!(!output.status.success());
    let kept = std::fs::read_to_string(bin.join("typo3-rust")).unwrap();
    assert_eq!(kept, "another program");

    let mut command = machine.command("sh", "/nowhere");
    let output = command
        .arg(SCRIPT)
        .env("CARGO", "/nowhere/cargo")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("https://rustup.rs"),
        "{output:?}"
    );
}

#[test]
fn another_checkout_is_not_updated() {
    let machine = Machine::new();
    let (is_good, result) = machine.update();
    assert!(!is_good);
    assert!(
        result["error"]
            .as_str()
            .unwrap()
            .contains("not installed by install.sh"),
        "{result}"
    );
}
