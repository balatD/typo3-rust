//! Replays the scenarios of `oracle/scenarios/` that `oracle/systems.php` recorded with TYPO3's
//! classes on every system: the SQL text, the rows with their types, affected rows, generated
//! ids and errors have to be those of PHP on the same system. Without servers only SQLite runs.

mod common;

use serde_json::Value as Json;
use typo3_core::Tca;
use typo3_database::expression::{Length, TrimMode};
use typo3_database::{
    Connection, Error, ErrorKind, Order, Platform, QueryBuilder, Restrictions, Row, Value,
};

fn value(json: &Json) -> Value {
    match json {
        Json::Null => Value::Null,
        Json::Bool(value) => Value::Bool(*value),
        Json::Number(number) => match number.as_i64() {
            Some(integer) => Value::Int(integer),
            None => Value::Float(number.as_f64().unwrap()),
        },
        Json::String(text) => Value::Text(text.clone()),
        Json::Object(map) => {
            if let Some(hex) = map.get("$bytes") {
                let hex = hex.as_str().unwrap();
                let bytes = (0..hex.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap());
                Value::Blob(bytes.collect())
            } else {
                let repeat = map["$repeat"].as_array().unwrap();
                Value::Text(
                    repeat[0]
                        .as_str()
                        .unwrap()
                        .repeat(repeat[1].as_u64().unwrap() as usize),
                )
            }
        }
        Json::Array(_) => panic!("no value: {json}"),
    }
}

fn row(json: &Json) -> Row {
    // PHP writes an empty row as a list.
    let pairs = json.as_object().into_iter().flatten();
    pairs
        .map(|(name, json)| (name.clone(), value(json)))
        .collect()
}

fn text(json: &Json) -> &str {
    json.as_str().unwrap_or_default()
}

fn operand(query: &mut QueryBuilder, node: &Json) -> Result<String, Error> {
    let Some(list) = node.as_array() else {
        return Ok(match node {
            Json::String(text) => text.clone(),
            other => other.to_string(),
        });
    };
    Ok(match text(&list[0]) {
        "param" => query.create_named_parameter(value(&list[1])),
        "likeParam" => {
            let escaped = query.connection().escape_like_wildcards(text(&list[2]));
            query.create_named_parameter(format!("{}{escaped}{}", text(&list[1]), text(&list[3])))
        }
        "id" => query.quote_identifier(text(&list[1])),
        "lit" => query.expr().literal(&value(&list[1]).as_string()),
        "raw" => text(&list[1]).to_string(),
        _ => expression(query, list)?,
    })
}

fn operands(query: &mut QueryBuilder, nodes: &Json) -> Result<Vec<String>, Error> {
    let nodes = nodes.as_array().unwrap().iter();
    nodes.map(|node| operand(query, node)).collect()
}

fn expression(query: &mut QueryBuilder, node: &[Json]) -> Result<String, Error> {
    let name = text(&node[0]);
    let arguments = &node[1..];
    let argument = |index: usize| arguments.get(index).unwrap_or(&Json::Null);
    let field = text(argument(0));
    Ok(match name {
        "eq" | "neq" | "lt" | "lte" | "gt" | "gte" | "like" | "notLike" => {
            let value = operand(query, argument(1))?;
            let expr = query.expr();
            match name {
                "eq" => expr.eq(field, value),
                "neq" => expr.neq(field, value),
                "lt" => expr.lt(field, value),
                "lte" => expr.lte(field, value),
                "gt" => expr.gt(field, value),
                "gte" => expr.gte(field, value),
                "like" => expr.like(field, value),
                _ => expr.not_like(field, value),
            }
        }
        "in" => query.expr().in_list(field, &operands(query, argument(1))?),
        "notIn" => query
            .expr()
            .not_in_list(field, &operands(query, argument(1))?),
        "isNull" => query.expr().is_null(field),
        "isNotNull" => query.expr().is_not_null(field),
        "inSet" | "notInSet" => {
            let value = operand(query, argument(1))?;
            let expr = query.expr();
            match (name, argument(2).as_bool().unwrap_or(false)) {
                ("inSet", false) => expr.in_set(field, &value)?,
                ("inSet", true) => expr.in_set_column(field, &value)?,
                (_, false) => expr.not_in_set(field, &value)?,
                (_, true) => expr.not_in_set_column(field, &value)?,
            }
        }
        "bitAnd" => query.expr().bit_and(field, argument(1).as_i64().unwrap()),
        "min" | "max" | "avg" | "sum" | "count" | "length" => {
            let alias = argument(1).as_str();
            let expr = query.expr();
            match name {
                "min" => expr.min(field, alias),
                "max" => expr.max(field, alias),
                "avg" => expr.avg(field, alias),
                "sum" => expr.sum(field, alias),
                "count" => expr.count(field, alias),
                _ => expr.length(field, alias),
            }
        }
        "as" => query
            .expr()
            .alias(&operand(query, argument(0))?, text(argument(1))),
        "concat" => query.expr().concat(&operands(query, argument(0))?),
        "castInt" => query
            .expr()
            .cast_int(&operand(query, argument(0))?, text(argument(1))),
        "castText" => query
            .expr()
            .cast_text(&operand(query, argument(0))?, text(argument(1))),
        "castFieldToTextType" => query.expr().cast_field_to_text_type(field),
        "castVarchar" => {
            let length = argument(1).as_u64().unwrap_or(255) as u32;
            query
                .expr()
                .cast_varchar(&operand(query, argument(0))?, length, text(argument(2)))
        }
        "trim" => {
            let mode = match argument(1).as_str() {
                None | Some("UNSPECIFIED") => TrimMode::Unspecified,
                Some("LEADING") => TrimMode::Leading,
                Some("TRAILING") => TrimMode::Trailing,
                _ => TrimMode::Both,
            };
            query.expr().trim(field, mode, argument(2).as_str())
        }
        "left" | "right" | "space" | "repeat" | "leftPad" | "rightPad" => {
            let position = usize::from(name.ends_with("Pad"));
            let expression = match argument(position).as_i64() {
                Some(_) => String::new(),
                None => operand(query, argument(position))?,
            };
            let length = match argument(position).as_i64() {
                Some(number) => Length::Number(number),
                None => Length::Expression(&expression),
            };
            match name {
                "left" => {
                    query
                        .expr()
                        .left(length, &operand(query, argument(1))?, text(argument(2)))
                }
                "right" => {
                    query
                        .expr()
                        .right(length, &operand(query, argument(1))?, text(argument(2)))
                }
                "space" => query.expr().space(length, text(argument(1))),
                "repeat" => {
                    query
                        .expr()
                        .repeat(length, &operand(query, argument(1))?, text(argument(2)))
                }
                _ => {
                    let value = operand(query, argument(0))?;
                    let padding = operand(query, argument(2))?;
                    let expr = query.expr();
                    match name {
                        "leftPad" => expr.left_pad(&value, length, &padding, text(argument(3)))?,
                        _ => expr.right_pad(&value, length, &padding, text(argument(3)))?,
                    }
                }
            }
        }
        "if" => {
            let (condition, then) = (operand(query, argument(0))?, operand(query, argument(1))?);
            let otherwise = operand(query, argument(2))?;
            query
                .expr()
                .if_(&condition, &then, &otherwise, argument(3).as_str())
        }
        "and" => query.expr().and(operands(query, argument(0))?),
        "or" => query.expr().or(operands(query, argument(0))?),
        other => panic!("unknown expression {other}"),
    })
}

fn select<'a>(
    connection: &'a Connection,
    tca: &'a Tca,
    step: &Json,
) -> Result<QueryBuilder<'a>, Error> {
    let mut query = QueryBuilder::new(connection, tca, Restrictions::default());
    let names = |json: &Json| -> Vec<String> {
        json.as_array()
            .unwrap()
            .iter()
            .map(|name| text(name).to_string())
            .collect()
    };
    if let Some(field) = step.get("count") {
        query.count(text(field));
    } else if let Some(nodes) = step.get("selectLiteral") {
        let mut expressions = Vec::new();
        for node in nodes.as_array().unwrap() {
            expressions.push(operand(&mut query, node)?);
        }
        query.select_literal(expressions);
    } else {
        let fields = names(&step["select"]);
        query.select(&fields.iter().map(String::as_str).collect::<Vec<_>>());
    }
    if let Some(fields) = step.get("addSelect") {
        let fields = names(fields);
        query.add_select(&fields.iter().map(String::as_str).collect::<Vec<_>>());
    }
    let from = names(&step["from"]);
    query.from(&from[0], from.get(1).map(String::as_str));
    for join in step
        .get("joins")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
    {
        let condition = operand(&mut query, &join[4])?;
        match text(&join[0]) {
            "innerJoin" => query.inner_join(text(&join[2]), text(&join[3]), condition),
            _ => query.left_join(text(&join[2]), text(&join[3]), condition),
        };
    }
    for node in step
        .get("where")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
    {
        let condition = operand(&mut query, node)?;
        query.and_where(condition);
    }
    if let Some(fields) = step.get("groupBy") {
        let fields = names(fields);
        query.group_by(&fields.iter().map(String::as_str).collect::<Vec<_>>());
    }
    for order in step
        .get("orderBy")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
    {
        let direction = match text(&order[1]) {
            "DESC" => Order::Desc,
            _ => Order::Asc,
        };
        query.order_by(text(&order[0]), direction);
    }
    if let Some(limit) = step.get("limit") {
        query.set_max_results(limit.as_u64().unwrap());
    }
    if let Some(offset) = step.get("offset") {
        query.set_first_result(offset.as_u64().unwrap());
    }
    Ok(query)
}

/// A result value as the recording writes it.
fn recorded(value: &Value) -> Json {
    match value {
        Value::Null => Json::Null,
        Value::Bool(value) => Json::Bool(*value),
        Value::Int(integer) => Json::from(*integer),
        Value::Float(float) => serde_json::json!({"$float": float}),
        Value::Text(text) => Json::String(text.clone()),
        Value::Blob(bytes) => match std::str::from_utf8(bytes) {
            Ok(text) => Json::String(text.to_string()),
            Err(_) => {
                let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
                serde_json::json!({"$bytes": hex})
            }
        },
    }
}

fn rows(rows: Vec<Row>) -> Json {
    let rows = rows.iter().map(|row| {
        let values = row
            .iter()
            .map(|(name, value)| (name.clone(), recorded(value)));
        Json::Object(values.collect())
    });
    Json::Array(rows.collect())
}

/// Floats are written by PHP; they are compared as numbers.
fn normalized(json: &Json) -> Json {
    match json {
        Json::Object(map) if map.contains_key("$float") => {
            let float = match &map["$float"] {
                Json::String(text) => text.parse::<f64>().unwrap(),
                other => other.as_f64().unwrap(),
            };
            serde_json::json!({"$float": float})
        }
        Json::Object(map) => Json::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), normalized(v)))
                .collect(),
        ),
        Json::Array(list) => Json::Array(list.iter().map(normalized).collect()),
        other => other.clone(),
    }
}

fn family(platform: Platform) -> &'static str {
    match platform {
        Platform::Sqlite => "sqlite",
        Platform::MariaDb | Platform::MySql => "mysql",
        Platform::PostgreSql => "postgres",
    }
}

fn run(connection: &Connection, tca: &Tca, step: &Json) -> Result<Json, Error> {
    let named = |json: Option<&Json>| -> Vec<(String, Value)> {
        let pairs = json.and_then(Json::as_object).into_iter().flatten();
        pairs
            .map(|(name, json)| (name.clone(), value(json)))
            .collect()
    };
    let table = text(&step["table"]);
    Ok(match text(&step["op"]) {
        "batch" => {
            let sql = step["sql"]
                .get(family(connection.platform()))
                .unwrap_or(&step["sql"]["all"]);
            match sql {
                Json::Array(statements) => {
                    for statement in statements {
                        connection.execute_batch(text(statement))?;
                    }
                }
                statement => connection.execute_batch(text(statement))?,
            }
            serde_json::json!([])
        }
        "insert" => {
            let affected = match step.get("typed").and_then(Json::as_bool).unwrap_or(true) {
                true => connection.insert_typed(table, &row(&step["row"]))?,
                false => connection.insert(table, &row(&step["row"])).map(|()| 1)?,
            };
            let id = match connection.last_insert_id() {
                Ok(id) => Json::String(id.to_string()),
                Err(_) => serde_json::json!({"$error": "DriverException"}),
            };
            serde_json::json!({"affected": affected, "lastInsertId": id})
        }
        "bulkInsert" => {
            let values: Vec<Vec<Value>> = step["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row.as_array().unwrap().iter().map(value).collect())
                .collect();
            let columns: Vec<&str> = step["columns"]
                .as_array()
                .unwrap()
                .iter()
                .map(text)
                .collect();
            serde_json::json!({"affected": connection.bulk_insert(table, &values, &columns)?})
        }
        "update" => {
            serde_json::json!({"affected": connection.update(table, &row(&step["data"]), &row(&step["where"]))?})
        }
        "delete" => {
            serde_json::json!({"affected": connection.delete(table, &row(&step["where"]))?})
        }
        "truncate" => {
            connection.truncate(table, false)?;
            serde_json::json!([])
        }
        "select" => {
            let query = select(connection, tca, step)?;
            let sql = query.get_sql()?;
            serde_json::json!({"sql": sql, "rows": rows(query.fetch_all()?)})
        }
        "expression" => {
            let mut query = QueryBuilder::new(connection, tca, Restrictions::default());
            serde_json::json!({"sql": operand(&mut query, &step["expression"])?})
        }
        "sql" => {
            let parameters = named(step.get("params"));
            match step
                .get("statement")
                .and_then(Json::as_bool)
                .unwrap_or(false)
            {
                true => {
                    serde_json::json!({"affected": connection.execute_statement(text(&step["sql"]), &parameters)?})
                }
                false => {
                    serde_json::json!({"rows": rows(connection.fetch_all(text(&step["sql"]), &parameters)?)})
                }
            }
        }
        "selectAs" => {
            let sql = format!(
                "SELECT 1 AS {}",
                connection.quote_identifier(text(&step["value"]))
            );
            serde_json::json!({"sql": sql, "rows": rows(connection.fetch_all(&sql, &[])?)})
        }
        "selectQuoted" => {
            let sql = format!(
                "SELECT {} AS v",
                connection.quote(&value(&step["value"]).as_string())
            );
            serde_json::json!({"sql": sql, "rows": rows(connection.fetch_all(&sql, &[])?)})
        }
        "lastInsertId" => match connection.last_insert_id() {
            Ok(id) => serde_json::json!({"lastInsertId": id.to_string()}),
            Err(_) => serde_json::json!({"lastInsertId": {"$error": "DriverException"}}),
        },
        "tableInfo" => {
            let info = connection.table_info(table)?;
            let columns: Vec<Json> = info
                .columns
                .values()
                .map(|column| {
                    serde_json::json!([column.name, column.column_type.map(|t| t.name())])
                })
                .collect();
            serde_json::json!({"columns": columns})
        }
        "builder" => {
            let mut query = QueryBuilder::new(connection, tca, Restrictions::default());
            match text(&step["type"]) {
                "update" => query.update(table),
                _ => query.delete(table),
            };
            for pair in step
                .get("set")
                .and_then(Json::as_array)
                .into_iter()
                .flatten()
            {
                query.set(text(&pair[0]), value(&pair[1]));
            }
            for pair in step
                .get("setLiteral")
                .and_then(Json::as_array)
                .into_iter()
                .flatten()
            {
                let expression = operand(&mut query, &pair[1])?;
                query.set_literal(text(&pair[0]), &expression);
            }
            for node in step
                .get("where")
                .and_then(Json::as_array)
                .into_iter()
                .flatten()
            {
                let condition = operand(&mut query, node)?;
                query.and_where(condition);
            }
            serde_json::json!({"sql": query.get_sql()?, "affected": query.execute_statement()?})
        }
        "quote" => serde_json::json!({"sql": connection.quote(&value(&step["value"]).as_string())}),
        "quoteIdentifier" => {
            serde_json::json!({"sql": connection.quote_identifier(text(&step["value"]))})
        }
        "begin" => connection
            .begin_transaction()
            .map(|()| serde_json::json!([]))?,
        "commit" => connection.commit().map(|()| serde_json::json!([]))?,
        "rollback" => connection.roll_back().map(|()| serde_json::json!([]))?,
        other => panic!("unknown operation {other}"),
    })
}

/// The exception class of Doctrine for a kind of error.
fn class(kind: ErrorKind) -> Option<&'static str> {
    Some(match kind {
        ErrorKind::Other => "DriverException",
        ErrorKind::Connection => "ConnectionException",
        ErrorKind::ConnectionLost => "ConnectionLost",
        ErrorKind::UniqueConstraintViolation => "UniqueConstraintViolationException",
        ErrorKind::NotNullConstraintViolation => "NotNullConstraintViolationException",
        ErrorKind::ForeignKeyConstraintViolation => "ForeignKeyConstraintViolationException",
        ErrorKind::TableNotFound => "TableNotFoundException",
        ErrorKind::TableExists => "TableExistsException",
        ErrorKind::DatabaseDoesNotExist => "DatabaseDoesNotExist",
        ErrorKind::InvalidFieldName => "InvalidFieldNameException",
        ErrorKind::NonUniqueFieldName => "NonUniqueFieldNameException",
        ErrorKind::SyntaxError => "SyntaxErrorException",
        ErrorKind::Deadlock => "DeadlockException",
        ErrorKind::LockWaitTimeout => "LockWaitTimeoutException",
        ErrorKind::ReadOnly => "ReadOnlyException",
        ErrorKind::Unsupported => return None,
    })
}

/// Compares an error with the recorded exception: the class when it is one of Doctrine's
/// driver exceptions, the code, and the SQLSTATE of the servers.
fn same_error(error: &Error, expected: &Json) -> bool {
    let Some(expected) = expected.get("error") else {
        return false;
    };
    let expected_class = text(&expected["class"]);
    let driver = expected.get("sqlstate").is_some();
    if driver {
        let sqlstate = expected["sqlstate"].as_str();
        class(error.kind) == Some(expected_class)
            && expected["code"] == error.code
            && error.sqlstate.as_deref() == sqlstate
    } else {
        expected["code"] == error.code
    }
}

fn replay(name: &str) {
    let path = format!(
        "{}/tests/fixtures/systems/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let recording: Json = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let tca = Tca::new(Default::default());
    let mut failures = Vec::new();
    let mut compared = 0;
    for system in common::systems() {
        for (index, entry) in recording.as_array().unwrap().iter().enumerate() {
            let step = &entry["step"];
            let answers = entry["answers"].as_array().unwrap();
            let of = |name: &str| {
                let has = |answer: &&Json| {
                    answer["systems"]
                        .as_array()
                        .unwrap()
                        .contains(&Json::from(name))
                };
                answers.iter().find(has).map(|answer| &answer["answer"])
            };
            let Some(expected) = of(system.name) else {
                continue;
            };
            compared += 1;
            let problem = match run(&system.connection, &tca, step) {
                Ok(answer) if normalized(&answer) == normalized(expected) => continue,
                Ok(answer) => format!("got      {answer}"),
                Err(error) if same_error(&error, expected) => continue,
                Err(error) => format!("got error {error:?}"),
            };
            failures.push(format!(
                "{} step {index} {step}\n  expected {expected}\n  {problem}",
                system.name
            ));
        }
    }
    println!("{name}: {compared} answers compared");
    assert!(
        failures.is_empty(),
        "{name}: {} of {compared} differ\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn types() {
    replay("types");
}

#[test]
fn expressions() {
    replay("expressions");
}

#[test]
fn hostile() {
    replay("hostile");
}

#[test]
fn errors() {
    replay("errors");
}

#[test]
fn identity() {
    replay("identity");
}

#[test]
fn assumptions() {
    replay("assumptions");
}

#[test]
fn queries() {
    replay("queries");
}
