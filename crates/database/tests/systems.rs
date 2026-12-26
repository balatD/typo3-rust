//! What has to hold on every system.

mod common;

use typo3_database::{Platform, Row, Value};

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
