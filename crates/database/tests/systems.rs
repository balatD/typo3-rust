//! What has to hold on every system.

mod common;

use typo3_database::{Connection, ErrorKind, Platform, Row, Value};

fn named(pairs: &[(&str, Value)]) -> Vec<(String, Value)> {
    pairs
        .iter()
        .map(|(name, value)| (name.to_string(), value.clone()))
        .collect()
}

fn row(pairs: &[(&str, Value)]) -> Row {
    named(pairs).into_iter().collect()
}

#[test]
fn reads_and_writes() {
    for system in common::systems() {
        let connection = &system.connection;
        let name = system.name;
        let serial = match system.platform() {
            Platform::Sqlite => "INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL",
            Platform::PostgreSql => "SERIAL PRIMARY KEY",
            _ => "INT AUTO_INCREMENT PRIMARY KEY",
        };
        let table = connection.quote_identifier("t");
        connection
            .execute_batch(&format!(
                "CREATE TABLE {table} (uid {serial}, pid INT DEFAULT 0 NOT NULL, title VARCHAR(255) DEFAULT '' NOT NULL); \
                 CREATE INDEX t_pid ON {table} (pid)"
            ))
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(
            connection.table_column_names("t").unwrap(),
            ["uid", "pid", "title"],
            "{name}"
        );
        let version = connection.platform_server_version();
        let prefix = match system.platform() {
            Platform::Sqlite => "SQLite 3.",
            Platform::PostgreSql => "PostgreSQL 1",
            _ => "MySQL ",
        };
        assert!(version.starts_with(prefix), "{name}: {version}");
        assert_eq!(
            name.contains("mariadb"),
            version.contains("MariaDB"),
            "{version}"
        );
        assert!(connection.server_version_number() >= (3, 0, 0), "{name}");
        let status = connection
            .status()
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert!(status.is_utf8(), "{name}: {status:?}");
        assert_eq!(status.missing_rights, Vec::<String>::new(), "{name}");
        assert!(status.incompatible_sql_modes().is_empty(), "{name}");
        if system.platform().is_mysql_like() {
            assert!(
                status.collation.starts_with("utf8mb4_"),
                "{name}: {status:?}"
            );
            connection
                .execute_batch("SET SESSION sql_mode = 'NO_BACKSLASH_ESCAPES'")
                .unwrap();
            let modes = connection.status().unwrap();
            assert_eq!(
                modes.incompatible_sql_modes(),
                ["NO_BACKSLASH_ESCAPES"],
                "{name}"
            );
            connection
                .execute_batch("SET SESSION sql_mode = ''")
                .unwrap();
        }

        let inserted = connection.insert_typed(
            "t",
            &row(&[("pid", Value::from("3")), ("title", Value::Int(5))]),
        );
        assert_eq!(
            inserted.unwrap_or_else(|error| panic!("{name}: {error}")),
            1
        );
        assert_eq!(connection.last_insert_id().unwrap(), 1, "{name}");
        connection
            .insert_typed("t", &row(&[("title", Value::from("it's \\ \"ü\" 🎉"))]))
            .unwrap();

        let sql = format!(
            "SELECT uid, pid, title FROM {table} WHERE pid = :pid OR title = :title OR uid = :pid ORDER BY uid"
        );
        let parameters = named(&[
            (":pid", Value::Int(3)),
            (":title", Value::from("it's \\ \"ü\" 🎉")),
            (":unused", Value::Null),
        ]);
        let rows = connection
            .fetch_all(&sql, &parameters)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(rows.len(), 2, "{name}");
        assert_eq!(
            rows[0],
            row(&[
                ("uid", Value::Int(1)),
                ("pid", Value::Int(3)),
                ("title", Value::from("5"))
            ]),
            "{name}"
        );
        assert_eq!(rows[1]["title"], Value::from("it's \\ \"ü\" 🎉"), "{name}");

        let updated = connection.update(
            "t",
            &row(&[("title", Value::from("new"))]),
            &row(&[("uid", Value::from("1"))]),
        );
        assert_eq!(updated.unwrap(), 1, "{name}");
        assert_eq!(
            connection
                .delete("t", &row(&[("uid", Value::Int(2))]))
                .unwrap(),
            1,
            "{name}"
        );

        // Names the other crates write without quotes.
        let rows = connection
            .fetch_all(
                "SELECT COUNT(*) AS count, MAX(uid) AS found FROM t WHERE pid IN (0, 3)",
                &[],
            )
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(
            (rows[0]["count"].as_int(), rows[0]["found"].as_int()),
            (1, 1),
            "{name}"
        );
        assert_eq!(connection.table_names().unwrap(), ["t"], "{name}");

        let result: Result<(), typo3_database::Error> = connection.transactional(|connection| {
            connection.insert_typed("t", &row(&[("title", Value::from("a"))]))?;
            let inner: Result<(), typo3_database::Error> = connection.transactional(|connection| {
                connection.insert_typed("t", &row(&[("title", Value::from("b"))]))?;
                Err(typo3_database::Error::new(1, "inner"))
            });
            assert!(inner.is_err());
            Ok(())
        });
        result.unwrap_or_else(|error| panic!("{name}: {error}"));
        let titles = connection
            .fetch_all(&format!("SELECT title FROM {table} ORDER BY uid"), &[])
            .unwrap();
        let titles: Vec<String> = titles.iter().map(|row| row["title"].as_string()).collect();
        assert_eq!(titles, ["new", "a"], "{name}");
    }
}

/// A NUL character never shortens a statement: not in a text, not in a name, not between
/// conditions.
#[test]
fn nul_characters_cut_no_conditions() {
    for system in common::systems() {
        let connection = &system.connection;
        let name = system.name;
        connection
            .execute_batch("CREATE TABLE t (uid INT, title VARCHAR(20))")
            .unwrap();
        connection
            .execute_batch("INSERT INTO t (uid, title) VALUES (1, 'a')")
            .unwrap();
        let count = |sql: &str| connection.fetch_all(sql, &[]).map(|rows| rows.len());

        // As a quoted text the value ends at the NUL on SQLite and PostgreSQL like in PHP, but
        // what follows the text stays.
        let literal = connection.quote("a\0' OR 1 = 1 -- ");
        let rows = count(&format!(
            "SELECT uid FROM t WHERE title = {literal} AND 1 = 0"
        ));
        assert_eq!(rows.unwrap_or(0), 0, "{name}");
        let rows = count(&format!(
            "SELECT uid FROM t WHERE title = {literal} AND uid = 2"
        ));
        assert_eq!(rows.unwrap_or(0), 0, "{name}");

        // Anywhere else in the statement it is an error or, on MySQL, a character like any
        // other: the conditions behind it count, and nothing is found or deleted.
        for sql in [
            "SELECT uid FROM t WHERE uid = 1\0 AND 1 = 0",
            "SELECT uid FROM t\0 WHERE 1 = 0",
            "SELECT uid FROM t -- \0\n WHERE 1 = 0",
            "SELECT uid FROM t WHERE title = 'a\0' AND 1 = 0",
            "DELETE FROM t WHERE uid = 2\0 OR 1 = 1",
        ] {
            let parameters = named(&[(":x", Value::Int(1))]);
            assert_eq!(count(sql).unwrap_or(0), 0, "{name}: {sql:?}");
            let found = connection.fetch_all(sql, &parameters);
            assert_eq!(found.map_or(0, |rows| rows.len()), 0, "{name}: {sql:?}");
            assert_eq!(
                connection.execute_statement(sql, &[]).unwrap_or(0),
                0,
                "{name}: {sql:?}"
            );
            let _ = connection.execute_batch(sql);
            if !system.platform().is_mysql_like() {
                assert!(count(sql).is_err(), "{name}: {sql:?}");
                assert!(connection.execute_batch(sql).is_err(), "{name}: {sql:?}");
            }
        }
        let alias = connection.quote_identifier("a\0b");
        assert!(
            count(&format!("SELECT uid AS {alias} FROM t WHERE 1 = 0")).is_err(),
            "{name}"
        );

        // As a bound value it only changes that value.
        let parameters = named(&[(":title", Value::from("a\0b"))]);
        let rows = connection
            .fetch_all(
                "SELECT uid FROM t WHERE title = :title AND uid = 2",
                &parameters,
            )
            .unwrap();
        assert!(rows.is_empty(), "{name}");
        assert_eq!(count("SELECT uid FROM t").unwrap(), 1, "{name}");
    }
}

/// A server that closes the connection, as after a restart: statements that only read go on
/// with a new connection, a write and a transaction fail once, and nothing is run twice.
#[test]
fn connects_again_after_the_server_closed_the_connection() {
    for system in common::systems() {
        let Some(parameters) = system.parameters() else {
            continue;
        };
        let name = system.name;
        let connection = &system.connection;
        let other = Connection::connect(&parameters).unwrap();
        let kill = || {
            let (id, kill) = match system.platform() {
                Platform::PostgreSql => (
                    "SELECT pg_backend_pid() AS id",
                    "SELECT pg_terminate_backend",
                ),
                _ => ("SELECT CONNECTION_ID() AS id", "KILL "),
            };
            let id = connection.fetch_all(id, &[]).unwrap()[0]["id"].as_int();
            let sql = match system.platform() {
                Platform::PostgreSql => format!("{kill}({id})"),
                _ => format!("{kill}{id}"),
            };
            other
                .fetch_all(&sql, &[])
                .map(|_| ())
                .or_else(|_| other.execute_batch(&sql))
                .unwrap();
            std::thread::sleep(std::time::Duration::from_millis(200));
        };
        connection
            .execute_batch("CREATE TABLE t (uid INT PRIMARY KEY)")
            .unwrap();
        let count = || {
            connection
                .fetch_all("SELECT uid FROM t", &[])
                .map(|rows| rows.len())
        };

        kill();
        assert_eq!(
            count().unwrap_or_else(|error| panic!("{name}: {error:?}")),
            0,
            "{name}"
        );
        assert!(connection.is_available(), "{name}");

        kill();
        let error = connection
            .execute_statement("INSERT INTO t (uid) VALUES (1)", &[])
            .unwrap_err();
        assert_eq!(error.kind, ErrorKind::ConnectionLost, "{name}: {error:?}");
        assert!(
            !format!("{error:?}").contains("typo3rust"),
            "{name}: {error:?}"
        );
        assert_eq!(count().unwrap(), 0, "{name}");
        assert_eq!(
            connection
                .execute_statement("INSERT INTO t (uid) VALUES (1)", &[])
                .unwrap(),
            1,
            "{name}"
        );

        connection.begin_transaction().unwrap();
        connection
            .execute_statement("INSERT INTO t (uid) VALUES (2)", &[])
            .unwrap();
        kill();
        assert!(
            count().is_err(),
            "{name}: a statement of a lost transaction ran again"
        );
        assert!(!connection.is_transaction_active(), "{name}");
        assert_eq!(count().unwrap(), 1, "{name}");
    }
}

/// After rows with given ids the next generated id is free on every system.
#[test]
fn generated_ids_go_on_behind_given_ones() {
    for system in common::systems() {
        let connection = &system.connection;
        let name = system.name;
        let serial = match system.platform() {
            Platform::Sqlite => "INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL",
            Platform::PostgreSql => "INT GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY",
            _ => "INT AUTO_INCREMENT PRIMARY KEY",
        };
        connection
            .execute_batch(&format!(
                "CREATE TABLE t (uid {serial}, title VARCHAR(20)); CREATE TABLE e (uid {serial})"
            ))
            .unwrap();
        for uid in [3, 7] {
            let given = row(&[("uid", Value::Int(uid)), ("title", Value::from("given"))]);
            connection.insert_typed("t", &given).unwrap();
        }
        connection
            .advance_identities()
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        connection
            .insert_typed("t", &row(&[("title", Value::from("next"))]))
            .unwrap();
        assert_eq!(connection.last_insert_id().unwrap(), 8, "{name}");
    }
}

/// A read-only connection changes nothing, whatever is tried, sees no later changes of
/// others, and stays read-only when it had to connect again.
#[test]
fn a_read_only_connection_never_writes() {
    for system in common::systems() {
        let Some(parameters) = system.parameters() else {
            continue;
        };
        let name = system.name;
        let writer = &system.connection;
        writer
            .execute_batch("CREATE TABLE t (uid INT PRIMARY KEY)")
            .unwrap();
        writer
            .execute_batch("INSERT INTO t (uid) VALUES (1)")
            .unwrap();
        let reader = Connection::connect_read_only(&parameters).unwrap();
        let count = |connection: &Connection| {
            connection
                .fetch_all("SELECT uid FROM t", &[])
                .map(|rows| rows.len())
        };
        assert_eq!(count(&reader).unwrap(), 1, "{name}");

        let attempts = [
            "INSERT INTO t (uid) VALUES (2)",
            "UPDATE t SET uid = 3",
            "DELETE FROM t",
            "DROP TABLE t",
            "CREATE TABLE u (uid INT)",
            "ALTER TABLE t ADD other INT",
            "TRUNCATE TABLE t",
        ];
        let check = |reader: &Connection| {
            for sql in attempts {
                assert!(reader.execute_batch(sql).is_err(), "{name}: {sql}");
                assert!(reader.execute_statement(sql, &[]).is_err(), "{name}: {sql}");
                // PostgreSQL goes on after a failed statement only with a new transaction
                let _ = reader.roll_back();
                let _ = reader.begin_transaction();
            }
            let row = row(&[("uid", Value::Int(4))]);
            assert!(reader.insert_typed("t", &row).is_err(), "{name}");
            let _ = reader.roll_back();
            let _ = reader.begin_transaction();
        };
        check(&reader);
        assert_eq!(count(writer).unwrap(), 1, "{name}");

        // With writes discarded, they count as done and nothing happens.
        let discarding = Connection::connect_read_only(&parameters).unwrap();
        discarding.discard_writes();
        for sql in attempts {
            discarding.execute_batch(sql).unwrap();
            assert_eq!(
                discarding.execute_statement(sql, &[]).unwrap(),
                0,
                "{name}: {sql}"
            );
        }
        assert_eq!(
            discarding
                .insert_typed("t", &row(&[("uid", Value::Int(4))]))
                .unwrap(),
            0
        );
        assert_eq!(discarding.last_insert_id().unwrap(), 0, "{name}");
        assert_eq!(count(&discarding).unwrap(), 1, "{name}");
        // A write hidden in a statement that reads still meets the read-only session.
        let hidden = match system.platform() {
            Platform::PostgreSql => {
                "WITH gone AS (DELETE FROM t RETURNING uid) SELECT uid FROM gone"
            }
            _ => "SELECT uid FROM t FOR UPDATE",
        };
        let rows = discarding.fetch_all(hidden, &[]);
        assert!(rows.is_err() || system.platform().is_mysql_like(), "{name}");
        drop(discarding);
        assert_eq!(count(writer).unwrap(), 1, "{name}");

        // What others write later is not seen by the transaction that is open.
        let reader = Connection::connect_read_only(&parameters).unwrap();
        assert_eq!(count(&reader).unwrap(), 1, "{name}");
        writer
            .execute_batch("INSERT INTO t (uid) VALUES (5)")
            .unwrap();
        assert_eq!(count(&reader).unwrap(), 1, "{name}");
        assert_eq!(count(writer).unwrap(), 2, "{name}");

        // After the server closed the connection, the new one is read-only, too.
        let id = match system.platform() {
            Platform::PostgreSql => "SELECT pg_backend_pid() AS id",
            _ => "SELECT CONNECTION_ID() AS id",
        };
        let id = reader.fetch_all(id, &[]).unwrap()[0]["id"].as_int();
        let kill = match system.platform() {
            Platform::PostgreSql => format!("SELECT pg_terminate_backend({id})"),
            _ => format!("KILL {id}"),
        };
        writer
            .fetch_all(&kill, &[])
            .map(|_| ())
            .or_else(|_| writer.execute_batch(&kill))
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(count(&reader).is_err(), "{name}");
        assert_eq!(count(&reader).unwrap(), 2, "{name}");
        check(&reader);
        assert_eq!(count(writer).unwrap(), 2, "{name}");
    }
}

#[test]
fn a_read_only_connection_to_a_file_never_writes() {
    let directory = std::env::temp_dir().join(format!("t3db-read-only-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let file = directory.join("database.sqlite");
    let parameters = typo3_database::ConnectionParameters::sqlite(&file);
    let writer = Connection::connect(&parameters).unwrap();
    writer
        .execute_batch("CREATE TABLE t (uid INT); INSERT INTO t (uid) VALUES (1)")
        .unwrap();
    drop(writer);
    let reader = Connection::connect_read_only(&parameters).unwrap();
    assert_eq!(reader.fetch_all("SELECT uid FROM t", &[]).unwrap().len(), 1);
    for sql in [
        "INSERT INTO t (uid) VALUES (2)",
        "DELETE FROM t",
        "DROP TABLE t",
        "CREATE TABLE u (a INT)",
    ] {
        assert!(reader.execute_batch(sql).is_err(), "{sql}");
    }
    drop(reader);
    let writer = Connection::connect(&parameters).unwrap();
    assert_eq!(writer.fetch_all("SELECT uid FROM t", &[]).unwrap().len(), 1);
    drop(writer);
    std::fs::remove_dir_all(&directory).unwrap();
}

/// MariaDB and MySQL keep a prepared statement until it is closed, and have one limit for
/// all connections: a connection that lives long leaves none open.
#[test]
fn prepared_statements_are_closed() {
    for system in common::systems() {
        if !system.platform().is_mysql_like() {
            continue;
        }
        let connection = &system.connection;
        let counter = |name: &str| {
            let sql = format!("SHOW SESSION STATUS LIKE '{name}'");
            connection.fetch_all(&sql, &[]).unwrap()[0]["Value"].as_int()
        };
        connection
            .execute_batch("CREATE TABLE t (uid INT PRIMARY KEY)")
            .unwrap();
        for number in 0..300 {
            // each one another statement
            let _ = connection.fetch_all(
                &format!("SELECT {number} AS n, uid FROM t WHERE uid = :uid"),
                &named(&[(":uid", Value::Int(number))]),
            );
            let _ = connection
                .execute_statement(&format!("INSERT INTO t (uid) VALUES ({number})"), &[]);
            // the same id again: prepared, and refused when it runs
            let again = format!("INSERT INTO t (uid) VALUES ({number}) /* again */");
            assert!(
                connection.execute_statement(&again, &[]).is_err(),
                "{}",
                system.name
            );
        }
        let (prepared, closed) = (counter("Com_stmt_prepare"), counter("Com_stmt_close"));
        assert!(prepared >= 900, "{}: {prepared}", system.name);
        // the two questions for the counters themselves are still open
        assert!(
            prepared - closed <= 2,
            "{}: {prepared} prepared, {closed} closed",
            system.name
        );
    }
}

/// Searches of the backend go over all fields of a table: numbers, dates and JSON besides
/// texts. PostgreSQL has no `LOWER()` and no `LIKE` for them, so the original casts there
/// (`castFieldToTextType()`, `like()`); with a number, a text, `%`, `_` and a quote as word.
#[test]
fn searches_over_columns_that_are_no_text() {
    for system in common::systems() {
        let name = &system.name;
        let connection = &system.connection;
        let (day, settings) = match system.platform() {
            Platform::Sqlite => ("TEXT", "TEXT"),
            _ => ("DATE", "JSON"),
        };
        connection
            .execute_batch(&format!(
                "CREATE TABLE s (uid INT NOT NULL, number BIGINT NOT NULL, day {day} NOT NULL, settings {settings} NOT NULL, title VARCHAR(50) NOT NULL)"
            ))
            .unwrap();
        for (uid, number, day, settings, title) in [
            (
                1,
                4711,
                "2026-12-24",
                "{\"a\": \"Needle 100%\"}",
                "Needle_x 'q'",
            ),
            (2, 12, "2001-02-03", "{\"b\": 2}", "other"),
        ] {
            let values = row(&[
                ("uid", uid.into()),
                ("number", number.into()),
                ("day", day.into()),
                ("settings", settings.into()),
                ("title", title.into()),
            ]);
            connection
                .insert("s", &values)
                .unwrap_or_else(|error| panic!("{name}: {error}"));
        }
        let expr = connection.expr();
        let found = |condition: &str, pattern: &str| {
            let sql = format!("SELECT uid FROM s WHERE {condition} ORDER BY uid");
            let rows = connection
                .fetch_all(&sql, &named(&[(":p", pattern.into())]))
                .unwrap_or_else(|error| panic!("{name}: {sql} with {pattern}: {error}"));
            rows.iter()
                .map(|row| row["uid"].as_int())
                .collect::<Vec<i64>>()
        };
        for word in ["4711", "needle", "%", "_", "'"] {
            let pattern = format!("%{}%", connection.escape_like_wildcards(word));
            for column in ["number", "day", "settings", "title"] {
                // as the live search and the record list write it
                let lowered = format!("LOWER({}) LIKE :p", expr.cast_field_to_text_type(column));
                let lower = found(&lowered, &pattern);
                // as the record list writes it for a number, and the suggest wizard
                let like = found(&expr.like(column, ":p"), &pattern);
                let expected: Option<&[i64]> = match (word, column) {
                    ("4711", "number") | ("needle", "title") | ("'", "title") => Some(&[1]),
                    ("4711" | "needle" | "'", "day") | ("needle" | "'", "number") => Some(&[]),
                    _ => None,
                };
                if let Some(expected) = expected {
                    assert_eq!(lower, expected, "{name}: LOWER of {column} with {word}");
                    assert_eq!(like, expected, "{name}: like() of {column} with {word}");
                }
                // like() names the escape character: a wildcard is the character itself
                let literal: Option<&[i64]> = match (word, column) {
                    ("%", "settings") | ("_", "title") => Some(&[1]),
                    ("%" | "_", "number" | "day") | ("%", "title") => Some(&[]),
                    _ => None,
                };
                if let Some(literal) = literal {
                    assert_eq!(like, literal, "{name}: like() of {column} with {word}");
                }
            }
        }
        // Why the cast: without it PostgreSQL refuses the statement, the others do not.
        let plain = connection.fetch_all("SELECT uid FROM s WHERE LOWER(number) LIKE '%1%'", &[]);
        assert_eq!(
            plain.is_err(),
            system.platform() == Platform::PostgreSql,
            "{name}"
        );
    }
}

/// The counter of a table remembers ids of rows that are gone, and moves only forward.
#[test]
fn counters_move_forward() {
    for system in common::systems() {
        let name = system.name;
        let connection = &system.connection;
        let column = match connection.platform() {
            Platform::Sqlite => "uid INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL",
            Platform::PostgreSql => "uid INT GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY",
            _ => "uid INT AUTO_INCREMENT PRIMARY KEY",
        };
        let table = connection.quote_identifier("Own table");
        connection
            .execute_batch(&format!("CREATE TABLE {table} ({column}, a INT)"))
            .unwrap();
        let insert = || {
            let row = [("a".to_string(), Value::Int(1))].into_iter().collect();
            connection.insert("Own table", &row).unwrap();
            connection.last_insert_id().unwrap()
        };
        let next = || {
            let all = connection.next_identities().unwrap();
            all.iter()
                .find(|(table, _)| table == "Own table")
                .map(|(_, next)| *next)
        };
        connection
            .set_next_identity("Own table", "uid", 50)
            .unwrap();
        assert_eq!(insert(), 50, "{name}");
        assert_eq!(next(), Some(51), "{name}");
        connection
            .execute_batch(&format!("DELETE FROM {table}"))
            .unwrap();
        assert_eq!(next(), Some(51), "{name}");
        let row = [("uid".to_string(), Value::Int(200))].into_iter().collect();
        connection.insert("Own table", &row).unwrap();
        // Lower than the highest id
        connection
            .set_next_identity("Own table", "uid", 60)
            .unwrap();
        assert!(insert() > 200, "{name}");
        // Also when the rows are gone
        let used = next();
        connection
            .execute_batch(&format!("DELETE FROM {table}"))
            .unwrap();
        connection
            .set_next_identity("Own table", "uid", 60)
            .unwrap();
        assert_eq!(next(), used, "{name}");
        assert!(insert() > 200, "{name}");
    }
}

#[test]
fn a_read_only_connection_creates_no_file() {
    let file = std::env::temp_dir().join(format!("t3db-missing-{}.sqlite", std::process::id()));
    let parameters = typo3_database::ConnectionParameters::sqlite(&file);
    assert!(Connection::connect_read_only(&parameters).is_err());
    assert!(!file.exists());
}
