//! Compares with symfony/console, recorded by `Build/Scripts/rustOracle.sh console`.

use serde_json::{Map, Value as Json, json};
use typo3_console::{
    Argument, Cell, Definition, Error, Formatter, Input, Opt, Output, Row, Style, Table, Verbosity,
    escape, parameters_to_string,
};
use typo3_php::{Array, Key, Value};

fn recording() -> Json {
    serde_json::from_str(include_str!("fixtures/oracle.json")).unwrap()
}

fn oracle(name: &str) -> Vec<Json> {
    recording()[name].as_array().unwrap().clone()
}

fn definition(name: &str) -> Definition {
    let definition = Definition::new();
    let command = Argument::required("command", "");
    match name {
        "command" => definition
            .argument(command)
            .argument(Argument::optional("site", "").default("main"))
            .option(Opt::optional("task", Some("i"), "").array())
            .option(Opt::flag("force", Some("f"), ""))
            .option(Opt::flag("stop", Some("s"), ""))
            .option(Opt::required("days", Some("d"), "").default("14"))
            .option(Opt::optional("watch", Some("w"), ""))
            .option(Opt::flag("verbose", Some("v|vv|vvv"), ""))
            .option(Opt::negatable("ansi", None, "")),
        "only command" => definition.argument(command),
        "folders" => {
            let list: Array = ["a", "b"].into_iter().map(Value::from).collect();
            definition
                .argument(Argument::required("first", ""))
                .argument(Argument::required("folders", "").array())
                .option(Opt::required("list", Some("l"), "").array().default(list))
                .option(Opt::flag("x", None, ""))
        }
        _ => definition,
    }
}

fn to_php(value: &Json) -> Value {
    match value {
        Json::Null => Value::Null,
        Json::Bool(value) => (*value).into(),
        Json::Number(value) => value.as_i64().unwrap().into(),
        Json::String(value) => value.as_str().into(),
        Json::Array(values) => values.iter().map(to_php).collect::<Array>().into(),
        Json::Object(values) => {
            let mut array = Array::new();
            for (key, value) in values {
                array.insert(key.as_str(), to_php(value));
            }
            array.into()
        }
    }
}

fn to_json(value: &Value) -> Json {
    match value {
        Value::Null => Json::Null,
        Value::Bool(value) => (*value).into(),
        Value::Int(value) => (*value).into(),
        Value::String(value) => String::from_utf8_lossy(value).into(),
        Value::Array(values) if values.keys().all(|key| matches!(key, Key::Int(_))) => {
            values.values().map(to_json).collect()
        }
        other => panic!("unexpected {other:?}"),
    }
}

fn error(error: &Error) -> Json {
    json!({"exception": error.class(), "message": error.message})
}

#[test]
fn inputs_are_parsed() {
    let mut differences = Vec::new();
    for case in oracle("inputs") {
        let definition = definition(case["definition"].as_str().unwrap());
        let input = match case["tokens"].as_array() {
            Some(tokens) => {
                let tokens = tokens
                    .iter()
                    .map(|token| token.as_str().unwrap().to_string());
                Input::from_tokens(&tokens.collect::<Vec<_>>(), definition.clone())
            }
            None => {
                let Value::Array(parameters) = to_php(&case["parameters"]) else {
                    unreachable!()
                };
                assert_eq!(parameters_to_string(&parameters), case["text"], "{case}");
                Input::from_parameters(&parameters, definition.clone())
            }
        };
        let actual = match input {
            Err(exception) => error(&exception),
            Ok(input) => {
                let arguments = definition
                    .arguments
                    .iter()
                    .map(|one| (one.name.clone(), to_json(&input.argument(&one.name))));
                let options = definition
                    .options
                    .iter()
                    .map(|one| (one.name.clone(), to_json(&input.option(&one.name))));
                json!({
                    "arguments": arguments.collect::<Map<_, _>>(),
                    "options": options.collect::<Map<_, _>>(),
                })
            }
        };
        let mut expected = case.clone();
        for key in ["definition", "tokens", "parameters", "text"] {
            expected.as_object_mut().unwrap().remove(key);
        }
        if actual != expected {
            differences.push(format!("{case}\n  actual: {actual}"));
        }
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

#[test]
fn definitions_have_a_synopsis() {
    for (name, synopsis) in recording()["synopses"].as_object().unwrap() {
        assert_eq!(definition(name).synopsis(), *synopsis);
    }
}

#[test]
fn messages_are_formatted() {
    for case in oracle("formatted") {
        let message = case["message"].as_str().unwrap();
        let formatter = Formatter::new(case["decorated"].as_bool().unwrap());
        match formatter.format(message) {
            Ok(result) => {
                assert_eq!(result, case["result"], "{case}");
                assert_eq!(escape(message), case["escaped"], "{case}");
            }
            Err(exception) => {
                assert_eq!(exception.class(), case["exception"], "{case}");
                assert_eq!(exception.message, case["error"], "{case}");
            }
        }
    }
}

#[test]
fn styles_write_blocks() {
    for case in oracle("styles") {
        let is_decorated = case["decorated"].as_bool().unwrap();
        let output = Output::buffer(Verbosity::Normal, is_decorated);
        let columns = case["columns"].as_u64().unwrap() as usize;
        let style = Style::with_columns(&output, columns);
        for call in case["calls"].as_array().unwrap() {
            let argument = &call[1];
            let text = argument.as_str().unwrap_or_default();
            let list = argument.as_array().into_iter().flatten();
            let list: Vec<String> = list.map(|one| one.as_str().unwrap().into()).collect();
            match call[0].as_str().unwrap() {
                "success" => style.success(text),
                "error" if !list.is_empty() => style.errors(&list),
                "error" => style.error(text),
                "warning" => style.warning(text),
                "note" => style.note(text),
                "info" => style.info(text),
                "comment" => style.comment(text),
                "section" => style.section(text),
                "title" => style.title(text),
                "text" => style.text(text),
                "writeln" => style.writeln(text),
                "write" => style.write(text),
                "listing" => style.listing(&list),
                "newLine" => style.new_line(argument.as_u64().unwrap() as usize),
                other => panic!("{other}"),
            }
            .unwrap();
        }
        let expected = case["result"].as_str().unwrap();
        assert_eq!(output.fetch(), expected, "{case}");
    }
}

fn row(row: &Json) -> Row {
    if row["separator"] == true {
        return Row::Separator;
    }
    let cells = row.as_array().unwrap().iter().map(|cell| {
        let colspan = cell["colspan"].as_u64().unwrap_or(1) as usize;
        match cell.as_str() {
            Some(text) => text.into(),
            None if cell["separator"] == true => Cell::separator(colspan),
            None => Cell::spanning(cell["text"].as_str().unwrap(), colspan),
        }
    });
    Row::Cells(cells.collect())
}

#[test]
fn tables_are_drawn() {
    for case in oracle("tables") {
        let output = Output::buffer(Verbosity::Normal, case["decorated"].as_bool().unwrap());
        let headers = case["headers"].as_array().unwrap().iter();
        let maximum = case["maximum"].as_object().into_iter().flatten();
        let mut table = Table::new(headers.map(|one| one.as_str().unwrap()));
        table.rows = case["rows"].as_array().unwrap().iter().map(row).collect();
        for (column, width) in maximum {
            let width = width.as_u64().unwrap() as usize;
            table.max_widths.insert(column.parse().unwrap(), width);
        }
        for result in ["result", "again"] {
            table.render(&output).unwrap();
            let (actual, expected) = (output.fetch(), case[result].as_str().unwrap());
            assert!(actual == expected, "{}\n{actual}\n{expected}", case["rows"]);
        }
    }
}
