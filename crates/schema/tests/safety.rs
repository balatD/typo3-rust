//! An update that fails leaves the database file as it was and usable.

mod common;

use std::path::Path;

use common::*;
use serde_json::{Value as Json, json};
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

const OLD_ON_SERVERS: &str = "CREATE TABLE page (uid INT AUTO_INCREMENT, title VARCHAR(20) DEFAULT '' NOT NULL, old TEXT, PRIMARY KEY (uid), KEY title (title));
CREATE TABLE unused (id INT, content MEDIUMBLOB);";
const NEW_ON_SERVERS: &str = "CREATE TABLE item (uid INT AUTO_INCREMENT PRIMARY KEY, name VARCHAR(40), KEY name (name));
CREATE TABLE page (uid INT AUTO_INCREMENT, title VARCHAR(20) DEFAULT '' NOT NULL, slug VARCHAR(100), sorting INT DEFAULT 1 NOT NULL, note TEXT, PRIMARY KEY (uid), KEY title (title), KEY slug (slug), UNIQUE sorted (sorting, uid));
CREATE TABLE last (id INT, KEY id (id));";

fn tables_on(server: &ServerDatabase, sql: &str) -> Vec<Table> {
    let tca = Tca::new(Default::default());
    typo3_schema::expected_tables_for(&create_table_statements(sql), &tca, &server.target).unwrap()
}

/// The old database with content, a view and a table of somebody else.
fn create_on(server: &ServerDatabase) {
    server.clear();
    update(&server.connection, &tables_on(server, OLD_ON_SERVERS)).unwrap();
    server.run("CREATE TABLE own_table (a INT, b VARCHAR(10))");
    server.fill();
    server.run("CREATE VIEW titles AS SELECT title FROM page");
}

/// MariaDB and MySQL end the transaction with each statement, so an update can stop after any
/// of them. Whatever is done then is complete, the content is as before, and the next update
/// does exactly the rest.
#[test]
fn on_the_servers_an_update_continues_after_any_statement() {
    for server in server_databases() {
        create_on(&server);
        let expected = tables_on(&server, NEW_ON_SERVERS);
        let steps = plan(&server.connection, &expected).unwrap().changes;
        assert!(steps.len() >= 7, "{}: {steps:?}", server.name());
        let before = server.content();
        update(&server.connection, &expected).unwrap();
        server.assert_content_kept(&before, &server.name());
        let complete = (server.stored(), server.content());

        for done in 0..=steps.len() {
            let name = format!("{} after {done} statements", server.name());
            create_on(&server);
            for (_, statement) in &steps[..done] {
                server.run(statement);
            }
            server.assert_content_kept(&before, &name);
            // An index of a new table comes after the new tables, once its table is there
            let by_statement = |changes: &[(Change, String)]| {
                let mut changes = changes.to_vec();
                changes.sort_by(|a, b| a.1.cmp(&b.1));
                changes
            };
            let rest = update(&server.connection, &expected).unwrap();
            assert_eq!(
                by_statement(&rest.changes),
                by_statement(&steps[done..]),
                "{name}"
            );
            server.assert_content_kept(&before, &name);
            assert_eq!((server.stored(), server.content()), complete, "{name}");
        }
    }
}

/// A statement the server refuses: PostgreSQL has nothing of the update then. MariaDB and MySQL
/// have the changes before it, the message says how many, and the content is untouched.
#[test]
fn on_the_servers_a_refused_statement_loses_nothing() {
    for server in server_databases() {
        create_on(&server);
        let expected = tables_on(&server, NEW_ON_SERVERS);
        let steps = plan(&server.connection, &expected).unwrap().changes;
        update(&server.connection, &expected).unwrap();
        let complete = (server.stored(), server.content());
        let mut refused = 0;
        for (change, _) in &steps {
            // Something that lets exactly this statement fail
            let sql = match change {
                Change::Table { table } => {
                    let start = format!("CREATE TABLE {table} (");
                    NEW_ON_SERVERS.replacen(&start, &format!("{start}bad INT DEFAULT 'a b', "), 1)
                }
                Change::Field { field, .. } => {
                    let field = format!("{field} ");
                    NEW_ON_SERVERS.replacen(
                        &field,
                        &format!("{field}INT DEFAULT 'a b', x{field}"),
                        1,
                    )
                }
                // All records have the same value
                Change::Index { index, .. } if index.starts_with("sorted") => NEW_ON_SERVERS
                    .replace("UNIQUE sorted (sorting, uid)", "UNIQUE sorted (sorting)"),
                _ => continue,
            };
            let name = format!("{} {change}", server.name());
            create_on(&server);
            let before = (server.stored(), server.content());
            let failing = tables_on(&server, &sql);
            let planned = plan(&server.connection, &failing).unwrap().changes;
            let position = planned.iter().position(|(planned, _)| planned == change);
            let position = position.unwrap_or_else(|| panic!("{name}: {planned:?}"));

            let error = update(&server.connection, &failing).unwrap_err();
            assert!(
                error.message.starts_with(&format!("{change}: ")),
                "{name}: {error}"
            );
            assert!(!server.connection.is_transaction_active(), "{name}");
            server.assert_content_kept(&before.1, &name);
            if server.is_postgres() {
                assert_eq!((server.stored(), server.content()), before, "{name}");
            } else {
                let done = format!(
                    "({position} of {} changes are done and stay)",
                    planned.len()
                );
                assert_eq!(
                    error.message.ends_with(&done),
                    position > 0,
                    "{name}: {error}"
                );
                let rest = plan(&server.connection, &failing).unwrap().changes;
                assert_eq!(rest, planned[position..], "{name}");
            }

            // Without the obstacle the update completes from there
            update(&server.connection, &expected).unwrap();
            assert_eq!((server.stored(), server.content()), complete, "{name}");
            refused += 1;
        }
        assert!(refused >= 6, "{}: {refused}", server.name());
    }
}

/// The statements of `stored_schema()` create the same tables, views and counters in an empty
/// database.
#[test]
fn on_the_servers_the_stored_schema_creates_the_same_database() {
    for server in server_databases() {
        let name = server.name();
        create_on(&server);
        let expected = tables_on(&server, NEW_ON_SERVERS);
        update(&server.connection, &expected).unwrap();
        server.run("INSERT INTO item (name) VALUES ('one')");
        server.run("INSERT INTO item (name) VALUES ('two')");
        server.run(if server.is_postgres() {
            "COMMENT ON COLUMN page.title IS 'It''s a title'"
        } else {
            "ALTER TABLE page COMMENT = 'It''s a table'"
        });
        let stored = server.stored();
        let pending = plan(&server.connection, &expected).unwrap().pending;

        let statements = typo3_schema::stored_schema(&server.connection).unwrap();
        server.clear();
        assert_eq!(server.stored(), json!([]), "{name}");
        for statement in &statements {
            server.run(statement);
        }
        // MySQL shows the character set of a column only when the statement that made it
        // named one: an added column has it after it was created again
        let shown = |stored: Json| match server.system {
            "mysql" => json!(stored.to_string().replace(" CHARACTER SET utf8mb4", "")),
            _ => stored,
        };
        let (stored, created) = (shown(stored), shown(server.stored()));
        assert!(
            created == stored,
            "{name}\n{}",
            difference(&stored, &created)
        );
        let again = plan(&server.connection, &expected).unwrap();
        assert_eq!((again.changes.len(), again.pending), (0, pending), "{name}");
        server.run("INSERT INTO item (name) VALUES ('three')");
        let rows = server.connection.fetch_all("SELECT uid FROM item", &[]);
        assert_eq!(rows.unwrap()[0]["uid"].as_int(), 3, "{name}");
    }
}
