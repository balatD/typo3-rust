//! `typo3-rust convert`. A script stands in for Docker, which is only used for PHP code the Rust code
//! does not understand; `an_extension_is_converted` uses the real one.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{Value as Json, json};
use tempfile::TempDir;

const REPOSITORY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

struct Project {
    root: TempDir,
}

impl Project {
    /// A project with the extension `my` and a "Docker" that returns this.
    fn new(result: &Json) -> Self {
        let project = Self {
            root: TempDir::new().unwrap(),
        };
        project.write("repository/vendor/autoload.php", "");
        project.write("my/composer.json", "{}");
        project.write("my/ext_localconf.php", "<?php\nfoo(1);\nbar();\n");
        project.write("result.json", &result.to_string());
        let script = "#!/bin/sh\necho \"$*\" > \"$ROOT/docker.log\"\ncat \"$ROOT/result.json\"\n";
        project.write("docker", script);
        let executable = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(project.path("docker"), executable).unwrap();
        project
    }

    fn path(&self, path: &str) -> PathBuf {
        self.root.path().join(path)
    }

    fn write(&self, path: &str, content: &str) {
        let path = self.path(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    fn read(&self, path: &str) -> Option<String> {
        std::fs::read_to_string(self.path(path)).ok()
    }

    fn convert(&self, arguments: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_typo3-rust"))
            .args(["convert", "my", "--repository", "repository"])
            .args(arguments)
            .current_dir(self.root.path())
            .env("DOCKER", self.path("docker"))
            .env("ROOT", self.root.path())
            .output()
            .unwrap()
    }
}

fn file(path: &str, yaml: &str, value: Json) -> Json {
    json!({"path": path, "yaml": yaml, "value": value, "unfinished": []})
}

fn result(files: &[Json]) -> Json {
    json!({"files": files, "migrations": [], "hasOverrides": false, "overrideMigrations": [], "notes": []})
}

fn output(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned() + &String::from_utf8_lossy(&output.stderr)
}

#[test]
fn files_are_written_but_never_replaced_without_force() {
    let mut localconf = file("ext_localconf.yaml", "- a: 1\n", json!([{"a": 1}]));
    localconf["unfinished"] = json!([{"line": 7, "reason": "why", "source": "foo(\n1);"}]);
    let icons = file("Configuration/Icons.yaml", "b: '2'\n", json!({"b": "2"}));
    let project = Project::new(&result(&[localconf, icons]));
    project.write("my/Configuration/Icons.php", "<?php return foo();");
    project.write("my/Configuration/Icons.yaml", "own");

    let first = project.convert(&[]);
    assert!(first.status.success(), "{first:?}");
    let text = output(&first);
    assert!(
        text.contains(
            "ext_localconf.yaml: written\n  ext_localconf.php:7: why\n    foo(\n    1);\n"
        )
    );
    assert!(text.contains("Configuration/Icons.yaml: exists, not changed"));
    assert!(text.contains("1 statements have no counterpart"));
    assert_eq!(project.read("my/ext_localconf.yaml").unwrap(), "- a: 1\n");
    assert_eq!(project.read("my/Configuration/Icons.yaml").unwrap(), "own");
    let php = project.read("my/ext_localconf.php").unwrap();
    assert_eq!(php, "<?php\nfoo(1);\nbar();\n");

    // A link is replaced, not the file it leads to
    project.write("elsewhere", "untouched");
    let icons = project.path("my/Configuration/Icons.yaml");
    std::fs::remove_file(&icons).unwrap();
    std::os::unix::fs::symlink(project.path("elsewhere"), &icons).unwrap();
    assert!(!output(&project.convert(&[])).contains("written"));
    assert!(project.convert(&["--force"]).status.success());
    assert_eq!(project.read("elsewhere").unwrap(), "untouched");
    assert_eq!(
        project.read("my/Configuration/Icons.yaml").unwrap(),
        "b: '2'\n"
    );
}

/// What the Rust code reads itself needs no Docker.
#[test]
fn registrations_nothing_calls_are_named() {
    let project = Project::new(&Json::Null);
    project.write("docker", "#!/bin/sh\ntouch \"$ROOT/docker.log\"\nexit 3\n");
    project.write(
        "my/ext_localconf.php",
        r"<?php
$GLOBALS['TYPO3_CONF_VARS']['SC_OPTIONS']['t3lib/class.t3lib_tcemain.php']['processDatamapClass'][] = \My\Guard::class;",
    );
    project.write(
        "my/Configuration/TCA/Overrides/a.php",
        r"<?php
use TYPO3\CMS\Core\Utility\ExtensionManagementUtility;
ExtensionManagementUtility::addRecordType(['label' => 'x', 'value' => \My\Task::class], '', table: 'tx_scheduler_task');",
    );
    project.write(
        "my/Configuration/RequestMiddlewares.php",
        r"<?php return ['frontend' => ['my/a' => ['target' => \My\Middleware::class]]];",
    );
    let composer = r#"{"extra": {"typo3/cms": {"extension-key": "my_ext"}}}"#;
    project.write("my/composer.json", composer);
    let converted = project.convert(&[]);
    assert!(converted.status.success(), "{converted:?}");
    let expected = "\
- my_ext: hook processDatamapClass (t3lib/class.t3lib_tcemain.php): My\\Guard: this check does not take place
- my_ext: middleware (frontend): My\\Middleware
- my_ext: scheduler task: My\\Task
";
    let text = output(&converted);
    assert!(text.contains(expected), "{text}");
    assert_eq!(project.read("docker.log"), None);
    assert!(!output(&Project::new(&result(&[])).convert(&[])).contains("no Rust code calls"));
}

#[test]
fn event_listeners_are_named_with_what_is_possible() {
    let access = "TYPO3\\CMS\\IndexedSearch\\Event\\BeforeFinalSearchQueryIsExecutedEvent";
    let mail = "TYPO3\\CMS\\Core\\Mail\\Event\\BeforeMailerSentMessageEvent";
    let project = Project::new(&result(&[]));
    project.write(
        "my/Classes/Listener.php",
        &format!(
            r"<?php
namespace My;
use TYPO3\CMS\Core\Attribute\AsEventListener;
final class Listener {{
    #[AsEventListener(before: 'a')]
    public function mail(\{mail} $event): void {{}}
    #[AsEventListener]
    public function __invoke(\{access} $event): void {{}}
}}"
        ),
    );
    let text = output(&project.convert(&[]));
    let expected = format!(
        "\
- my: {access}: My\\Listener::__invoke: this check does not take place (the Rust code does not dispatch this event yet)
- my: {mail}: My\\Listener::mail, before a (possible in Rust now)
"
    );
    assert!(text.contains(&expected), "{text}");
}

#[test]
fn php_runs_without_network_and_cannot_write() {
    let project = Project::new(&result(&[]));
    project.write("other/composer.json", "{}");
    project.write("typo3-rust.json", r#"{"extensions": ["my", "other"]}"#);
    assert!(project.convert(&[]).status.success());
    let command = project.read("docker.log").unwrap();
    for option in [
        "--network none",
        "--read-only",
        "--cap-drop ALL",
        "--security-opt no-new-privileges",
    ] {
        assert!(command.contains(option), "{command}");
    }
    let mounts: Vec<&str> = command
        .split(' ')
        .filter(|argument| argument.starts_with("type="))
        .collect();
    let targets: Vec<&str> = mounts
        .iter()
        .map(|mount| {
            assert!(mount.ends_with(",readonly"), "{mount}");
            mount.split("target=").nth(1).unwrap()
        })
        .collect();
    assert_eq!(
        targets,
        [
            "/app/vendor,readonly",
            "/app/typo3/sysext,readonly",
            "/app/crates/configuration/converter,readonly",
            "/extensions/0,readonly",
            "/extensions/1,readonly"
        ]
    );
    assert!(mounts[3].contains("/my,") && mounts[4].contains("/other,"));
}

#[test]
fn a_wrong_result_of_php_is_not_used() {
    let good = file("ext_localconf.yaml", "- a: 1\n", json!([{"a": 1}]));
    for (path, message) in [
        ("../a.yaml", "invalid path: ../a.yaml"),
        ("/tmp/a.yaml", "invalid path"),
        ("composer.json", "invalid path"),
    ] {
        let project = Project::new(&result(&[good.clone(), file(path, "", Json::Null)]));
        let converted = project.convert(&[]);
        assert!(output(&converted).contains(message), "{converted:?}");
        let localconf = project.read("my/ext_localconf.yaml").unwrap();
        assert_eq!(localconf.matches("$unfinished").count(), 2, "{localconf}");
    }
    let project = Project::new(&Json::Null);
    project.write("docker", "#!/bin/sh\nexit 3\n");
    let text = output(&project.convert(&[]));
    assert!(text.contains("The converter failed"), "{text}");
    assert!(text.contains("2 statements have no counterpart"), "{text}");
}

/// Outdated tables go to the migration without the extension.
#[test]
fn outdated_tables_are_migrated() {
    let migrated = json!({"tables": {"tx_a": {"ctrl": {"title": "new"}}}, "migrations": ["why"]});
    let project = Project::new(&migrated);
    project.write("my/ext_localconf.php", "<?php");
    project.write(
        "my/Configuration/TCA/tx_a.php",
        "<?php return ['ctrl' => ['title' => 'a', 'searchFields' => 'x']];",
    );
    let text = output(&project.convert(&[]));
    assert!(
        text.contains("migrated in the files written now:\n- why"),
        "{text}"
    );
    let table = project.read("my/Configuration/TCA/tx_a.yaml").unwrap();
    assert_eq!(table, "ctrl:\n  title: new\n");
    let command = project.read("docker.log").unwrap();
    assert!(command.contains("converter/migrate.php") && !command.contains("/extensions/"));
}

#[test]
#[ignore = "needs Docker"]
fn an_extension_is_converted() {
    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.path().is_dir() {
                copy(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), target).unwrap();
            }
        }
    }
    let configuration = Path::new(REPOSITORY).join("crates/configuration");
    let recording = configuration.join("tests/fixtures/converted.json");
    let recording: Json =
        serde_json::from_str(&std::fs::read_to_string(recording).unwrap()).unwrap();
    for key in ["test_conversion", "test_conversion_unfinished"] {
        let root = TempDir::new().unwrap();
        let extension = root.path().join(key);
        copy(
            &configuration.join("oracle/Extensions").join(key),
            &extension,
        );
        let converted = Command::new(env!("CARGO_BIN_EXE_typo3-rust"))
            .args(["convert", key, "--repository", REPOSITORY])
            .current_dir(root.path())
            .output()
            .unwrap();
        assert!(converted.status.success(), "{converted:?}");
        let files = recording[key]["files"].as_object().unwrap();
        assert!(!files.is_empty());
        for (path, file) in files {
            // The Rust code has a counterpart for one statement more
            if key == "test_conversion_unfinished" && path.ends_with("Overrides/pages.yaml") {
                continue;
            }
            let written = std::fs::read_to_string(extension.join(path)).unwrap();
            assert_eq!(written, file["yaml"].as_str().unwrap(), "{key}/{path}");
        }
    }
}
