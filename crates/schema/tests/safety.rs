//! An update that fails leaves the database file as it was and usable.

mod common;

use std::path::Path;

use common::*;
use serde_json::json;
use typo3_core::Tca;
use typo3_database::Connection;
use typo3_schema::reader::create_table_statements;
use typo3_schema::{Change, Error, Plan, Table, expected_tables, plan, update};

const OLD: &str = "CREATE TABLE page (uid INT AUTO_INCREMENT, title VARCHAR(20) DEFAULT '' NOT NULL, old TEXT, PRIMARY KEY (uid), KEY title (title));
CREATE TABLE unused (id INT);";
const NEW: &str = "CREATE TABLE item (uid INT AUTO_INCREMENT PRIMARY KEY, name TEXT, KEY name (name));
CREATE TABLE page (uid INT AUTO_INCREMENT, title VARCHAR(20) DEFAULT '' NOT NULL, slug TEXT, sorting INT DEFAULT 1 NOT NULL, PRIMARY KEY (uid), KEY title (title), KEY slug (slug), UNIQUE sorted (sorting, uid));
CREATE TABLE last (id INT, KEY id (id));";

fn tables(sql: &str) -> Vec<Table> {
    let tca = Tca::new(Default::default());
    expected_tables(&create_table_statements(sql), &tca).unwrap()
}

fn open(path: &Path) -> Connection {
    Connection::open(&path.to_string_lossy()).unwrap()
}

/// A database with content, a view, a trigger and a table of somebody else.
fn create(path: &Path) {
    let connection = open(path);
    update(&connection, &tables(OLD)).unwrap();
    connection
        .execute_batch(
            "INSERT INTO page (title, old) VALUES ('Home', 'kept'), ('It''s', NULL), ('deleted', '');
             DELETE FROM page WHERE title = 'deleted';
             INSERT INTO unused VALUES (5);
             CREATE TABLE \"Own table\" (a, b PRIMARY KEY) WITHOUT ROWID;
             INSERT INTO \"Own table\" VALUES (x'00ff', 1.5);
             CREATE VIEW titles AS SELECT title FROM page;
             CREATE TRIGGER log AFTER INSERT ON page BEGIN INSERT INTO unused VALUES (new.uid); END;",
        )
        .unwrap();
}

fn snapshot(path: &Path) -> serde_json::Value {
    let connection = open(path);
    let check = connection.fetch_all("PRAGMA integrity_check", &[]).unwrap();
    assert_eq!(check[0][0].as_string(), "ok");
    let mut dump = Vec::new();
    for table in names(&connection, "table") {
        let order = if table == "Own table" { "b" } else { "rowid" };
        let sql = format!("SELECT * FROM \"{table}\" ORDER BY {order}");
        dump.push(format!(
            "{table}: {:?}",
            connection.fetch_all(&sql, &[]).unwrap()
        ));
    }
    let sequence = connection
        .fetch_all("SELECT * FROM sqlite_sequence", &[])
        .unwrap();
    json!([stored(&connection), dump, format!("{sequence:?}")])
}

#[test]
fn an_error_in_any_statement_undoes_all() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("database.sqlite");
    create(&path);
    let steps = plan(&open(&path), &tables(NEW)).unwrap().changes;
    assert_eq!(steps.len(), 8);
    let before = snapshot(&path);
    for (step, (change, _)) in steps.iter().enumerate() {
        // Something that lets exactly this statement fail
        let mut sql = NEW.to_string();
        let obstacle = match change {
            Change::Table { table } => Some(format!("INDEX \"{table}\"")),
            Change::Index { index, .. } => Some(format!("INDEX \"{index}\"")),
            Change::Comment { .. } => unreachable!("SQLite has no comment statements"),
            Change::Field { field, .. } => {
                let field = format!("{field} ");
                sql = sql.replacen(&field, &format!("{field}INT DEFAULT 'a b', x{field}"), 1);
                None
            }
        };
        if let Some(obstacle) = &obstacle {
            open(&path)
                .execute_batch(&format!("CREATE {obstacle} ON unused (id)"))
                .unwrap();
        }
        let blocked = snapshot(&path);

        let connection = open(&path);
        let error = update(&connection, &tables(&sql)).unwrap_err();
        assert!(
            error.message.starts_with(&format!("{change}: ")),
            "step {step}: {error}"
        );
        assert!(!connection.is_transaction_active());
        drop(connection);
        assert_eq!(snapshot(&path), blocked, "step {step}");
        if let Some(obstacle) = obstacle {
            open(&path)
                .execute_batch(&format!("DROP {obstacle}"))
                .unwrap();
        }
        assert_eq!(snapshot(&path), before, "step {step}");
    }

    // The old database is usable, and the update succeeds without the obstacles
    let connection = open(&path);
    connection
        .execute_batch("INSERT INTO page (title) VALUES ('new')")
        .unwrap();
    let result = update(&connection, &tables(NEW)).unwrap();
    assert_eq!(result.changes, steps);
    let rows = connection
        .fetch_all(
            "SELECT uid, title, old, slug, sorting FROM page ORDER BY uid",
            &[],
        )
        .unwrap();
    let rows: Vec<Vec<String>> = rows
        .iter()
        .map(|row| row.values().map(|value| value.as_string()).collect())
        .collect();
    // 3 was the uid of the deleted record
    assert_eq!(
        rows,
        [
            ["1", "Home", "kept", "", "1"],
            ["2", "It's", "", "", "1"],
            ["4", "new", "", "", "1"]
        ]
    );
    assert_eq!(names(&connection, "view"), ["titles"]);
    assert_eq!(names(&connection, "trigger"), ["log"]);
}

#[test]
fn an_interrupted_update_is_undone_when_the_database_is_opened() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("database.sqlite");
    create(&path);
    let before = snapshot(&path);
    let file = std::fs::read(&path).unwrap();
    let connection = open(&path);
    connection
        .execute_batch("PRAGMA cache_size = 1; PRAGMA cache_spill = 1")
        .unwrap();
    let result: Result<(), Error> = connection.transactional(|connection| {
        update(connection, &tables(NEW))?;
        // Fills the page cache, so that SQLite writes to the file before the end
        connection.execute_batch(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 5000)
             INSERT INTO last SELECT i FROM n",
        )?;
        let copy = directory.path().join("copy.sqlite");
        std::fs::copy(&path, &copy).unwrap();
        std::fs::copy(
            directory.path().join("database.sqlite-journal"),
            directory.path().join("copy.sqlite-journal"),
        )
        .unwrap();
        assert_ne!(std::fs::read(&copy).unwrap(), file);
        assert_eq!(snapshot(&copy), before);
        Err(Error::new(0, "stop"))
    });
    assert_eq!(result.unwrap_err().message, "stop");
    assert_eq!(snapshot(&path), before);
}

#[test]
fn messages_name_what_changes() {
    let connection = Connection::open_in_memory().unwrap();
    update(&connection, &tables(OLD)).unwrap();
    let result: Plan = update(&connection, &tables(&NEW.replace("(20)", "(30)"))).unwrap();
    let changes: Vec<String> = result.changes.iter().map(|(c, _)| c.to_string()).collect();
    assert_eq!(
        changes,
        [
            "new table item",
            "new index name_96133afd of item",
            "new table last",
            "new index id_d1fd94e6 of last",
            "new field page.sorting",
            // Taken for the renamed field "old", which TYPO3 adds after the others
            "new field page.slug",
            "new index slug_1f5987b8 of page",
            "new index sorted_885b5a76 of page",
        ]
    );
    let pending: Vec<String> = result.pending.iter().map(ToString::to_string).collect();
    assert_eq!(
        pending,
        [
            "field page.title is VARCHAR(20) DEFAULT '' NOT NULL instead of VARCHAR(30) DEFAULT '' NOT NULL",
            "unused field page.old",
            "unused table unused",
        ]
    );
}
