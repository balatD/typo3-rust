//! Tables of a database for another one, also of another system.

mod common;

use typo3_database::{Connection, Platform};
use typo3_schema::{
    Column, StoredTable, Table, Target, Type, create_table, measure, stored_tables,
    table_from_statement,
};

const MARIADB: &str = "CREATE TABLE `tx_legacy_items` (
  `uid` int(10) unsigned NOT NULL AUTO_INCREMENT,
  `title` varchar(100) NOT NULL DEFAULT 'a, \\'b\\' GENERATED;',
  `price` decimal(10,2) DEFAULT NULL,
  `day` date NOT NULL DEFAULT '0000-00-00',
  `changed` timestamp NOT NULL DEFAULT current_timestamp() ON UPDATE current_timestamp(),
  `born` year(4) DEFAULT NULL,
  `kind` enum('a','b''s') DEFAULT 'a',
  `flags` set('x','y') DEFAULT NULL,
  `data` blob DEFAULT NULL,
  `info` longtext CHARACTER SET utf8mb4 COLLATE utf8mb4_bin DEFAULT NULL CHECK (json_valid(`info`)),
  `flag` tinyint(1) DEFAULT 1,
  `place` point DEFAULT NULL,
  `both` int(11) GENERATED ALWAYS AS (`uid` + 1) VIRTUAL,
  `old` varchar(50) CHARACTER SET latin1 COLLATE latin1_swedish_ci DEFAULT NULL,
  PRIMARY KEY (`uid`),
  UNIQUE KEY `kind_title` (`kind`,`title`),
  KEY `title` (`title`(20)),
  KEY `both` (`both`),
  CONSTRAINT `fk` FOREIGN KEY (`price`) REFERENCES `other` (`uid`) ON DELETE CASCADE
) ENGINE=InnoDB AUTO_INCREMENT=4001 DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_uca1400_ai_ci COMMENT='AUTO_INCREMENT=7 ';";

const MYSQL: &str = "CREATE TABLE `a` (
  `uid` int unsigned NOT NULL AUTO_INCREMENT,
  `info` json DEFAULT NULL,
  `text` text COLLATE utf8mb4_unicode_ci DEFAULT (_utf8mb4'x'),
  PRIMARY KEY (`uid`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci";

fn kinds(table: &Table) -> Vec<(&str, Type)> {
    table
        .columns()
        .map(|column| (column.name.as_str(), column.column_type))
        .collect()
}

#[test]
fn tables_of_dumps() {
    let (stored, names, next) = table_from_statement(MARIADB).unwrap();
    assert_eq!(
        kinds(&stored.table),
        [
            ("uid", Type::Integer),
            ("title", Type::String),
            ("price", Type::Decimal),
            ("day", Type::Date),
            ("changed", Type::DateTime),
            ("born", Type::SmallInt),
            ("kind", Type::Enum),
            ("flags", Type::Set),
            ("data", Type::Blob),
            ("info", Type::Json),
            ("flag", Type::SmallInt),
            ("old", Type::String),
        ]
    );
    let unknown = [("place", "point"), ("both", "int(11)")];
    assert_eq!(
        stored.unknown,
        unknown.map(|(name, declared)| (name.to_string(), declared.to_string()))
    );
    // The rows of a dump have all columns
    assert_eq!(names.len(), 14);
    assert_eq!((names[11].as_str(), names[13].as_str()), ("place", "old"));
    assert_eq!(next, Some(4001));
    let title = stored.table.column("title").unwrap();
    assert_eq!(title.default.as_str(), Some("a, 'b' GENERATED;"));
    let indexes: Vec<&str> = stored.table.indexes().map(|i| i.name.as_str()).collect();
    assert_eq!(indexes, ["primary", "kind_title", "title"]);

    for broken in [
        "CREATE TABLE `a`",
        "CREATE TABLE `a` (\n  `b` int(11) nonsense\n)",
        "",
    ] {
        assert!(table_from_statement(broken).is_err(), "{broken}");
    }
}

#[test]
fn tables_of_mysql_dumps() {
    let (stored, _, next) = table_from_statement(MYSQL).unwrap();
    assert_eq!(
        kinds(&stored.table),
        [
            ("uid", Type::Integer),
            ("info", Type::Json),
            ("text", Type::Text)
        ]
    );
    assert_eq!(next, None);
}

/// What is created there can be read and created again, on every system.
#[test]
fn tables_for_every_system() {
    let check = |connection: &Connection| {
        let (stored, ..) = table_from_statement(MARIADB).unwrap();
        let name = connection.platform_server_version();
        let target = Target::of(connection).unwrap();
        let table = stored.for_target(None, &target).unwrap();
        create_table(connection, &table)
            .unwrap_or_else(|error| panic!("{name}: {}", error.message));
        let (tables, _) = stored_tables(connection).unwrap();
        let again = tables
            .iter()
            .find(|t| t.table.name == "tx_legacy_items")
            .unwrap();
        assert!(again.unknown.is_empty(), "{name}: {:?}", again.unknown);
        let names = |table: &Table| -> Vec<String> {
            table.columns().map(|column| column.name.clone()).collect()
        };
        assert_eq!(names(&again.table), names(&stored.table), "{name}");
        let indexes: Vec<String> = again
            .table
            .indexes()
            .map(|index| index.name.to_lowercase())
            .collect();
        for index in ["primary", "kind_title", "title"] {
            assert!(
                indexes.iter().any(|name| name == index),
                "{name}: {indexes:?}"
            );
        }
        assert!(again.table.column("uid").unwrap().auto_increment, "{name}");
        let not_null = again.table.column("day").unwrap().not_null;
        assert_eq!(
            not_null,
            connection.platform() != Platform::PostgreSql,
            "{name}"
        );
    };
    check(&Connection::open_in_memory().unwrap());
    common::on_each_server(|server| {
        if !server.is_postgres() {
            // As the import has it: dates like 0000-00-00 are allowed
            server.run("SET SESSION sql_mode = 'STRICT_ALL_TABLES'");
        }
        check(&server.connection);
    });
}

/// A table as one system describes it, created on every other one.
#[test]
fn tables_from_every_system_to_every_other() {
    let prepare = |server: &common::ServerDatabase| {
        if !server.is_postgres() {
            server.run("SET SESSION sql_mode = 'STRICT_ALL_TABLES'");
        }
    };
    common::on_each_server(|target| {
        prepare(&target);
        for source in common::services::selected() {
            let source = common::server_database(source);
            prepare(&source);
            let name = format!("{} to {}", source.name(), target.name());
            let (stored, ..) = table_from_statement(MARIADB).unwrap();
            let table = stored.for_target(None, &source.target).unwrap();
            create_table(&source.connection, &table).unwrap();
            let (tables, _) = stored_tables(&source.connection).unwrap();
            let stored = tables.iter().find(|t| t.table.name == "tx_legacy_items");
            let stored = stored.unwrap();
            assert!(stored.unknown.is_empty(), "{name}: {:?}", stored.unknown);
            let table = stored.for_target(None, &target.target).unwrap();
            create_table(&target.connection, &table)
                .unwrap_or_else(|error| panic!("{name}: {}", error.message));
            target.run("DROP TABLE tx_legacy_items");
        }
    });
}

fn column(name: &str, column_type: Type, length: Option<i64>) -> Column {
    let mut column = Column::new(name, column_type);
    column.length = length;
    column
}

fn table(columns: Vec<Column>) -> Table {
    let mut table = Table::new("a");
    for column in columns {
        table.add_column(column).unwrap();
    }
    table
}

/// Columns the instance expects stay as it wants them, unless content would be cut off.
#[test]
fn expected_columns_get_no_shorter() {
    let connection = Connection::open_in_memory().unwrap();
    let long = "x".repeat(300);
    connection
        .execute_batch(&format!(
            "CREATE TABLE a (short VARCHAR(20), long VARCHAR(20), huge VARCHAR(20), text CLOB, blob BLOB, own VARCHAR(5));
             INSERT INTO a VALUES ('ä', '{long}', '{}', '{}', x'00', '{long}')",
            "y".repeat(5000),
            "ä".repeat(40000),
        ))
        .unwrap();
    let (mut tables, _) = stored_tables(&connection).unwrap();
    let mut stored: StoredTable = tables.remove(0);
    measure(&connection, &mut stored).unwrap();
    let expected = table(vec![
        column("short", Type::String, Some(10)),
        column("long", Type::String, Some(255)),
        column("huge", Type::String, Some(255)),
        column("text", Type::Text, Some(65535)),
        column("blob", Type::Blob, Some(65535)),
    ]);
    let target = Target::new(Platform::MariaDb, "11.8.0", &[]);
    let result = stored.for_target(Some(&expected), &target).unwrap();
    let found: Vec<_> = result
        .columns()
        .map(|column| (column.name.as_str(), column.column_type, column.length))
        .collect();
    assert_eq!(
        found,
        [
            ("short", Type::String, Some(10)),
            ("long", Type::String, Some(300)),
            ("huge", Type::Text, Some(5000)),
            ("text", Type::Text, Some(80000)),
            ("blob", Type::Blob, Some(65535)),
            ("own", Type::String, Some(5)),
        ]
    );
    let alone = stored.for_target(None, &target).unwrap();
    assert_eq!(alone.column("own").unwrap().length, Some(300));
}
