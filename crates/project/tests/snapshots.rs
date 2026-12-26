//! Snapshots of a project on a database server, on every server `TYPO3_RUST_TEST_DATABASES`
//! names: database and files come back together, also when the restoration stops anywhere.

#[path = "../../database/tests/services/mod.rs"]
mod services;

use std::path::{Path, PathBuf};

use tempfile::TempDir;
use typo3_project::database::{Password, Server, System};
use typo3_project::{Project, snapshots, update};

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

#[test]
fn database_and_files_come_back_together() {
    // Snapshots lock the instance in the directory of the tool
    let home = TempDir::new().unwrap();
    // SAFETY: the only test of this file, set before any thread starts
    unsafe { std::env::set_var("TYPO3_RUST_HOME", home.path()) };
    another_file_of_sqlite_is_refused();
    for server in services::selected() {
        let name = server.name();
        let database = server.create();
        let root = TempDir::new().unwrap();
        let file = root.path().join(typo3_project::project::PROJECT_FILE);
        std::fs::write(file, "{\n  \"extensions\": []\n}\n").unwrap();
        let (system, user) = match server.system {
            "postgres" => (System::Postgres, "typo3rust"),
            "mysql" => (System::MySql, "root"),
            _ => (System::MariaDb, "root"),
        };
        let settings = Server {
            system,
            host: "127.0.0.1".into(),
            port: server.port,
            name: database.name.clone(),
            user: user.into(),
            password: Password::Settings("typo3rust".into()),
        }
        .settings();
        let project = Project::load(root.path(), None, repository()).unwrap();
        let new = update::NewInstance {
            site_name: "Our Club",
            password: "A-password-12345",
            database: Some(&settings),
        };
        update::create(&project, &new).unwrap_or_else(|error| panic!("{name}: {error}"));

        // The state of the site: a file and a row that say the same word.
        let note = project.instance.join("fileadmin/note.txt");
        let connection = database.connect();
        let set = |word: &str| {
            std::fs::write(&note, word).unwrap();
            let parameters = [(":word".to_string(), typo3_database::Value::from(word))];
            let sql = "UPDATE pages SET title = :word WHERE pid = 0";
            connection
                .execute_statement(sql, &parameters)
                .unwrap_or_else(|error| panic!("{name}: {error}"));
        };
        let state = || {
            let rows = connection
                .fetch_all("SELECT title FROM pages WHERE pid = 0 ORDER BY uid", &[])
                .unwrap();
            let tables = connection.table_names().unwrap();
            let leftovers: Vec<&String> = tables
                .iter()
                .filter(|table| table.starts_with("typo3_"))
                .collect();
            assert!(leftovers.is_empty(), "{name}: {leftovers:?}");
            (
                std::fs::read_to_string(&note).unwrap_or_default(),
                rows[0]["title"].as_string(),
            )
        };
        set("saved");
        let saved = snapshots::create(&project, Some("the saved state"), None)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert!(
            root.path()
                .join("snapshots")
                .join(&saved.name)
                .join("database.dump.gz")
                .is_file(),
            "{name}"
        );
        assert!(
            !root
                .path()
                .join("snapshots")
                .join(&saved.name)
                .join("database.sqlite")
                .exists(),
            "{name}"
        );

        // A restoration that stops at each of its steps. The next command finishes or undoes
        // it; the file and the row always say the same word.
        let mut restored = 0;
        for stop in 1..=6 {
            set("changed");
            let mut count = 0;
            let mut step = |_: &str| {
                count += 1;
                match count == stop {
                    true => Err("stopped by the test".to_string()),
                    false => Ok(()),
                }
            };
            let result = snapshots::restore_with(&project, None, "the saved state", &mut step);
            // What every command does first.
            snapshots::create(&project, None, Some("after the stop"))
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            let (file, row) = state();
            assert_eq!(
                file, row,
                "{name}: stopped at step {stop}, the file says {file} and the database {row}"
            );
            match stop {
                1..=3 => assert!(
                    result.is_err() && file == "changed",
                    "{name}, step {stop}: {file}, {result:?}"
                ),
                _ => assert_eq!(file, "saved", "{name}, step {stop}"),
            }
            restored += usize::from(file == "saved");
            assert!(
                !project.instance.join(".restore").exists(),
                "{name}, step {stop}"
            );
        }
        assert_eq!(restored, 3, "{name}");

        // The state before a restoration was saved by it, and comes back the same way.
        set("later");
        let before = snapshots::restore(&project, None, "the saved state").unwrap();
        assert_eq!(
            state(),
            ("saved".to_string(), "saved".to_string()),
            "{name}"
        );
        snapshots::restore(&project, None, &before.name).unwrap();
        assert_eq!(
            state(),
            ("later".to_string(), "later".to_string()),
            "{name}"
        );
        // The server and the login still work with what came back.
        let users = typo3_project::users::list(&project).unwrap();
        assert_eq!(users.len(), 1, "{name}");
    }
}

/// Only `database.sqlite` of the instance is saved: a project whose settings name another
/// file gets no snapshot with the wrong database in it.
fn another_file_of_sqlite_is_refused() {
    let root = TempDir::new().unwrap();
    let file = root.path().join(typo3_project::project::PROJECT_FILE);
    std::fs::write(file, "{\n  \"extensions\": []\n}\n").unwrap();
    let project = Project::load(root.path(), None, repository()).unwrap();
    let new = update::NewInstance {
        site_name: "Our Club",
        password: "A-password-12345",
        database: None,
    };
    update::create(&project, &new).unwrap();
    snapshots::create(&project, Some("the usual file"), None).unwrap();

    let settings = project.instance.join("typo3conf/system/settings.yaml");
    let original = std::fs::read_to_string(&settings).unwrap();
    std::fs::create_dir(project.instance.join("data")).unwrap();
    std::fs::rename(
        project.instance.join("database.sqlite"),
        project.instance.join("data/site.sqlite"),
    )
    .unwrap();
    let database = "DB: {Connections: {Default: {driver: pdo_sqlite, path: data/site.sqlite}}}";
    std::fs::write(&settings, format!("{original}\n{database}\n")).unwrap();
    let before = snapshots::list(&project).unwrap().len();
    let error = snapshots::create(&project, Some("another file"), None)
        .err()
        .expect("refused")
        .to_string();
    assert!(
        error.starts_with("unsupported: snapshots of a SQLite file other than database.sqlite"),
        "{error}"
    );
    assert!(error.contains("data/site.sqlite"), "{error}");
    assert_eq!(snapshots::list(&project).unwrap().len(), before);
    let error = snapshots::restore(&project, None, "the usual file")
        .err()
        .expect("refused")
        .to_string();
    assert!(
        error.starts_with("unsupported: snapshots of a SQLite file"),
        "{error}"
    );
    assert!(project.instance.join("data/site.sqlite").is_file());
}
