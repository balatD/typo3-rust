//! The parser and the statements of SQL files against `oracle/generate.php`.

mod common;

use serde_json::{Map, Value as Json, json};
use typo3_php::Value;
use typo3_schema::parser::{
    ColumnDefinition, CreateTable, DataType, IndexColumn, Item, Options, Reference, parse,
};
use typo3_schema::reader::create_table_statements;

fn value(value: &Value) -> Json {
    match value {
        Value::Null => Json::Null,
        Value::Bool(value) => json!(value),
        Value::Int(value) => json!(value),
        Value::Float(value) => json!(value),
        other => json!(other.as_str().unwrap()),
    }
}

/// PHP encodes an empty array as list.
fn options(options: &Options) -> Json {
    if options.is_empty() {
        return json!([]);
    }
    let options = options
        .iter()
        .map(|(key, option)| (key.to_string(), value(option)));
    Json::Object(options.collect::<Map<_, _>>())
}

fn index_columns(columns: &[IndexColumn]) -> Json {
    let columns = columns.iter().map(|column| {
        json!({
            "class": "IndexColumnName",
            "columnName": column.name,
            "length": column.length,
            "direction": column.direction,
        })
    });
    columns.collect()
}

fn reference(reference: &Reference) -> Json {
    json!({
        "class": "ReferenceDefinition",
        "match": reference.match_type,
        "onDelete": reference.on_delete,
        "onUpdate": reference.on_update,
        "tableName": reference.table,
        "columnNames": index_columns(&reference.columns),
    })
}

fn data_type(data_type: &DataType) -> Json {
    json!({
        "class": format!("{}DataType", data_type.name),
        "length": data_type.length,
        "precision": data_type.precision,
        "scale": data_type.scale,
        "fixed": data_type.fixed,
        "unsigned": data_type.unsigned,
        "options": options(&data_type.options),
        "values": data_type.values,
    })
}

fn column(column: &ColumnDefinition) -> Json {
    json!({
        "class": "CreateColumnDefinitionItem",
        "allowNull": column.allow_null,
        "hasDefaultValue": column.default.is_some(),
        "defaultValue": column.default.as_ref().map(value),
        "autoIncrement": column.auto_increment,
        "index": column.index,
        "unique": column.unique,
        "primary": column.primary,
        "comment": column.comment,
        "columnFormat": column.column_format,
        "storage": column.storage,
        "reference": column.reference.as_ref().map(reference),
        "columnName": column.name,
        "dataType": data_type(&column.data_type),
    })
}

fn tree(table: &CreateTable) -> Json {
    let items: Json = table
        .items
        .iter()
        .map(|item| match item {
            Item::Column(item) => column(item),
            Item::Index(index) => json!({
                "class": "CreateIndexDefinitionItem",
                "indexType": index.index_type,
                "columnNames": index_columns(&index.columns),
                "options": options(&index.options),
                "indexName": index.name,
                "isPrimary": index.primary,
                "isUnique": index.unique,
                "isSpatial": index.spatial,
                "isFulltext": index.fulltext,
            }),
            Item::ForeignKey(key) => json!({
                "class": "CreateForeignKeyDefinitionItem",
                "indexName": key.name,
                "columnNames": index_columns(&key.columns),
                "reference": reference(&key.reference),
            }),
        })
        .collect();
    json!({
        "class": "CreateTableStatement",
        "tableName": table.name,
        "isTemporary": table.temporary,
        "tableOptions": options(&table.options),
        "createDefinition": {"class": "CreateDefinition", "items": items},
    })
}

#[test]
fn statements_have_the_recorded_syntax_tree() {
    let oracle = common::fixture("oracle.json");
    let mut failures = Vec::new();
    let cases = oracle["statements"].as_array().unwrap();
    for case in cases {
        let statement = case["statement"].as_str().unwrap();
        let (actual, expected) = match parse(statement) {
            Ok(table) => (tree(&table), case["ast"].clone()),
            Err(error) => (
                json!([error.code, error.message]),
                json!([case["code"], case["message"]]),
            ),
        };
        if actual != expected {
            failures.push(format!(
                "{statement}\nexpected {expected}\n     got {actual}"
            ));
        }
    }
    assert!(cases.len() > 800);
    assert!(
        failures.is_empty(),
        "{} failures\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}

#[test]
fn files_have_the_recorded_statements() {
    let oracle = common::fixture("oracle.json");
    for file in oracle["files"].as_array().unwrap() {
        let sql = file["sql"].as_str().unwrap();
        assert_eq!(
            create_table_statements(sql),
            common::strings(&file["statements"]),
            "{sql}"
        );
    }
}
