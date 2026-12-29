//! An extension keeps records of tt_content together in a hook of the command map, as b13/container
//! does. Without its Rust code no command tears them apart.

mod support;

use std::path::Path;

use support::{repository, snapshot};
use tempfile::TempDir;
use typo3_database::{Connection, Row};
use typo3_datahandler::DataHandlerHook;
use typo3_extbase::Extension;
use typo3_server::environment::{extension_keys, load_environment, migrate, write_extension_keys};
use typo3_server::local::LocalInstance;
use typo3_server::{Config, Registration};

struct Ported;
impl DataHandlerHook for Ported {}

struct Site {
    directory: TempDir,
    config: Config,
}

fn write(path: &Path, content: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

impl Site {
    /// Two boxes on page 2: 10 with the elements 11 and 12, its translation 40 with 41, and the empty
    /// 20. Box 50 was deleted with 51.
    fn new(register: fn(&mut Registration)) -> Self {
        let directory = TempDir::new().unwrap();
        snapshot(directory.path());
        let config = Config {
            instance: directory.path().to_path_buf(),
            repository: repository(),
            extensions: directory.path().join("extensions"),
            register,
        };
        let recording = directory.path().join("instance.json");
        let content = std::fs::read_to_string(&recording).unwrap();
        let mut environment: serde_json::Value = serde_json::from_str(&content).unwrap();
        let packages = environment["packages"].as_array_mut().unwrap();
        packages.retain(|package| {
            !["json_response", "private_container"].contains(&package["key"].as_str().unwrap())
        });
        std::fs::write(&recording, environment.to_string()).unwrap();
        assert!(migrate(&config, &[]).unwrap());
        std::fs::remove_file(&recording).unwrap();

        let extension = config.extensions.join("my_box");
        write(
            &extension.join("composer.json"),
            r#"{"name": "acme/my-box", "type": "typo3-cms-extension", "version": "1.0.0", "extra": {"typo3/cms": {"extension-key": "my_box"}}}"#,
        );
        write(
            &extension.join("ext_localconf.yaml"),
            "- set: {path: [SC_OPTIONS, 't3lib/class.t3lib_tcemain.php', processCmdmapClass, my_box], value: 'Acme\\MyBox\\Hook'}\n",
        );
        write(
            &extension.join("Configuration/TCA/Overrides/tt_content.yaml"),
            "- set:\n    path: [tt_content, columns, tx_mybox_parent]\n    value: {label: Box, config: {type: select, renderType: selectSingle, foreign_table: tt_content, default: 0}}\n- set:\n    path: [tt_content, columns, tx_mybox_related]\n    value: {label: Related, config: {type: group, allowed: tt_content}}\n",
        );
        let mut keys = extension_keys(directory.path()).unwrap().unwrap();
        keys.push("my_box".into());
        write_extension_keys(directory.path(), &keys).unwrap();

        let database = connection(&directory);
        let mut sql = String::from(
            "ALTER TABLE tt_content ADD tx_mybox_parent INTEGER DEFAULT 0 NOT NULL;
            ALTER TABLE tt_content ADD tx_mybox_related TEXT;
            INSERT INTO pages (uid, pid, title, slug, doktype) VALUES (2, 1, 'Boxes', '/boxes', 1), (3, 1, 'Other', '/other', 1);",
        );
        for (uid, parent, language, original, deleted) in [
            (10, 0, 0, 0, 0),
            (11, 10, 0, 0, 0),
            (12, 10, 0, 0, 0),
            (20, 0, 0, 0, 0),
            (30, 0, 0, 0, 0),
            (40, 0, 1, 10, 0),
            (41, 10, 1, 11, 0),
            (50, 0, 0, 0, 1),
            (51, 50, 0, 0, 1),
        ] {
            sql += &format!(
                "INSERT INTO tt_content (uid, pid, sorting, CType, colPos, header, tx_mybox_parent, sys_language_uid, l18n_parent, deleted) VALUES ({uid}, 2, {uid}, 'text', 0, 'e{uid}', {parent}, {language}, {original}, {deleted});"
            );
        }
        database.execute_batch(&sql).unwrap();
        Self { directory, config }
    }

    fn rows(&self) -> Vec<Row> {
        let sql = "SELECT uid, pid, deleted, sys_language_uid, tx_mybox_parent, header FROM tt_content ORDER BY uid";
        connection(&self.directory).fetch_all(sql, &[]).unwrap()
    }

    /// Runs commands such as "tt_content:10:delete=1" as the administrator and returns the new
    /// errors in the log.
    fn run(&self, commands: &[&str]) -> Vec<String> {
        let sql = "SELECT details FROM sys_log WHERE error > 0 ORDER BY uid";
        let log = || connection(&self.directory).fetch_all(sql, &[]).unwrap();
        let before = log().len();
        let body = commands.iter().map(|command| {
            let (path, value) = command.split_once('=').unwrap();
            let path: String = path
                .split(':')
                .map(|part| format!("%5B{part}%5D"))
                .collect();
            format!("cmd{path}={value}")
        });
        self.post("tce_db", "", body.collect::<Vec<_>>().join("&"));
        let new = log().into_iter().skip(before);
        new.map(|row| row["details"].as_string()).collect()
    }

    /// A form of the backend, sent as the administrator.
    fn post(&self, route: &str, query: &str, body: String) -> String {
        let site = LocalInstance::boot(&self.config).unwrap();
        let session = site.log_in("admin", "localhost").unwrap();
        let url = session.url(route, query).unwrap();
        let response = site.request(&session.request(&url, Some(body)));
        assert!(response.status < 400, "{}", response.body);
        response.body
    }

    /// Takes the last change of an element back in its history.
    fn roll_back(&self, uid: i64) -> String {
        let sql = format!(
            "SELECT MAX(uid) AS uid FROM sys_history WHERE tablename = 'tt_content' AND recuid = {uid}"
        );
        let entry = connection(&self.directory).fetch_all(&sql, &[]).unwrap()[0]["uid"].as_int();
        let query = format!("&element=tt_content%3A{uid}&historyEntry={entry}");
        self.post(
            "record_history",
            &query,
            format!("rollbackFields=tt_content%3A{uid}"),
        )
    }

    fn deleted(&self) -> Vec<i64> {
        let rows = self.rows().into_iter();
        let rows = rows.filter(|row| row["deleted"].as_int() == 1);
        rows.map(|row| row["uid"].as_int()).collect()
    }
}

fn connection(directory: &TempDir) -> Connection {
    Connection::open(&directory.path().join("database.sqlite").to_string_lossy()).unwrap()
}

#[test]
fn commands_that_tear_records_apart_are_refused() {
    let site = Site::new(|_| {});
    let before = site.rows();
    for (command, expected) in [
        (
            "tt_content:10:copy=3",
            "Not copied: 3 other records belong to this one, and the extension my_box, which keeps them together, has no Rust code.",
        ),
        ("tt_content:10:move=3", "Not moved: 3 other records"),
        (
            "tt_content:10:delete=1",
            "has no Rust code. Delete those first.",
        ),
        (
            "tt_content:10:localize=1",
            "Not translated: 3 other records",
        ),
        (
            "tt_content:10:copyToLanguage=1",
            "Not translated: 3 other records",
        ),
        (
            "tt_content:40:delete=1",
            "Not deleted: 1 other record belongs to this one",
        ),
        (
            "tt_content:50:undelete=1",
            "has no Rust code. Restore those first.",
        ),
        (
            "tt_content:11:copy=3",
            "Not copied: this record belongs to the record 10",
        ),
        (
            "tt_content:11:move=3",
            "Not moved: this record belongs to the record 10",
        ),
        (
            "tt_content:11:localize=1",
            "Not translated: this record belongs to the record 10",
        ),
        (
            "tt_content:30:move=-11",
            "Not moved: the record before the new place belongs to the record 10",
        ),
        (
            "tt_content:30:copy:target=-11&cmd%5Btt_content%5D%5B30%5D%5Bcopy%5D%5Baction%5D=paste",
            "Not copied: the record before the new place",
        ),
    ] {
        let log = site.run(&[command]);
        assert_eq!(log.len(), 1, "{command}: {log:?}");
        assert!(log[0].contains(expected), "{command}: {log:?}");
        assert_eq!(site.rows(), before, "{command}");
    }
}

#[test]
fn everything_else_is_done() {
    let site = Site::new(|_| {});
    // A refused command does not stop the others
    let log = site.run(&["tt_content:10:delete=1", "tt_content:20:delete=1"]);
    assert_eq!(log.len(), 1, "{log:?}");
    assert_eq!(site.deleted(), [20, 50, 51]);
    assert!(site.run(&["tt_content:51:undelete=1"]).is_empty());
    assert!(site.run(&["tt_content:50:undelete=1"]).is_empty());
    assert_eq!(site.deleted(), [20]);
    let count = site.rows().len();
    assert!(site.run(&["tt_content:30:copy=3"]).is_empty());
    assert_eq!(site.rows().len(), count + 1);
    // All that belong together
    let all = [10, 11, 12, 41].map(|uid| format!("tt_content:{uid}:delete=1"));
    let log = site.run(&all.each_ref().map(String::as_str));
    assert!(log.is_empty(), "{log:?}");
    assert!(
        [10, 11, 12, 41]
            .iter()
            .all(|uid| site.deleted().contains(uid))
    );
}

/// The history restores and deletes with the same commands.
#[test]
fn the_history_does_not_tear_records_apart() {
    let site = Site::new(|_| {});
    let all = [10, 11, 12, 41].map(|uid| format!("tt_content:{uid}:delete=1"));
    assert!(site.run(&all.each_ref().map(String::as_str)).is_empty());
    let deleted = site.deleted();
    let refused = "Not restored: 3 other records belong to this one";
    assert!(site.roll_back(10).contains(refused));
    assert_eq!(site.deleted(), deleted);
    for uid in [11, 12, 41, 10] {
        assert!(!site.roll_back(uid).contains("Not restored"), "{uid}");
    }
    // TYPO3 deletes the translation with the record, but does not restore it
    assert_eq!(site.deleted(), [40, 50, 51]);

    // Back to the place before
    assert!(site.run(&["tt_content:20:move=3"]).is_empty());
    let sql = "UPDATE tt_content SET tx_mybox_parent = 20 WHERE uid = 30";
    connection(&site.directory).execute_batch(sql).unwrap();
    let rows = site.rows();
    assert!(
        site.roll_back(20)
            .contains("Not moved: 1 other record belongs to this one")
    );
    assert_eq!(site.rows(), rows);
}

/// The reason why commands for pages are not refused.
#[test]
fn pages_take_the_records_along() {
    let site = Site::new(|_| {});
    // The site has one language
    let sql = "DELETE FROM tt_content WHERE sys_language_uid = 1";
    connection(&site.directory).execute_batch(sql).unwrap();
    let log = site.run(&["pages:2:copy=1"]);
    assert!(log.is_empty(), "{log:?}");
    let rows = site.rows();
    let copy = |header: &str| {
        let mut rows = rows.iter();
        rows.find(|row| row["pid"].as_int() > 3 && row["header"].as_string() == header)
            .unwrap_or_else(|| panic!("no copy of {header}: {rows:?}"))
    };
    let new = copy("e10")["uid"].as_int();
    for child in ["e11", "e12"] {
        assert_eq!(copy(child)["tx_mybox_parent"].as_int(), new, "{child}");
    }
    assert!(site.run(&["pages:2:move=3"]).is_empty());
    assert!(site.run(&["pages:2:delete=1"]).is_empty());
    let rows = site.rows();
    let mut left = rows.iter().filter(|row| row["pid"].as_int() == 2);
    assert!(left.all(|row| row["deleted"].as_int() == 1), "{rows:?}");
}

/// With the hook in Rust nothing is refused any more; other code of the extension does not change it.
#[test]
fn the_guard_ends_with_the_rust_code() {
    let site = Site::new(|registration| {
        let hook = Extension::new("my_box").data_handler_hook("Acme\\MyBox\\Hook", Ported);
        registration.extensions.push(hook);
    });
    assert!(site.run(&["tt_content:10:delete=1"]).is_empty());
    // One of two hooks is not enough
    let path = site.config.extensions.join("my_box/ext_localconf.yaml");
    let hooks = std::fs::read_to_string(&path).unwrap();
    let second = hooks
        .replace("MyBox\\Hook", "MyBox\\Second")
        .replace(", my_box]", ", second]");
    std::fs::write(&path, hooks + &second).unwrap();
    assert_eq!(site.run(&["tt_content:50:undelete=1"]).len(), 1);
    let other = Site::new(|registration| registration.extensions.push(Extension::new("my_box")));
    assert_eq!(other.run(&["tt_content:10:delete=1"]).len(), 1);
}

/// The column is enough when the registration of the hook is missing.
#[test]
fn the_guard_does_not_need_the_hook() {
    let without_hook = |register| {
        let site = Site::new(register);
        std::fs::remove_file(site.config.extensions.join("my_box/ext_localconf.yaml")).unwrap();
        site.run(&["tt_content:10:delete=1"]).len()
    };
    assert_eq!(without_hook(|_| {}), 1);
    // Who wrote its Rust code knows what it needs
    let register = |registration: &mut Registration| {
        registration.extensions.push(Extension::new("my_box"));
    };
    assert_eq!(without_hook(register), 0);
}

#[test]
fn the_registration_names_the_tables() {
    let site = Site::new(|_| {});
    let environment = load_environment(&site.config).unwrap();
    let found = typo3_backend::snapshot::uncalled(&environment).unwrap();
    assert_eq!(found.len(), 1);
    let expected = [("tt_content".to_string(), "tx_mybox_parent".to_string())];
    assert_eq!(found[0].holds, expected);
    let text = found[0].to_string();
    assert!(text.contains("Protects data") && text.contains("refused for records of tt_content"));
}
