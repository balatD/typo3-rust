//! The routes of the field controls that lead to another form or list: `AddController`
//! (`wizard_add`), `EditController` (`wizard_edit`) and `ListController` (`wizard_list`).

use typo3_datahandler::context::Ctx;
use typo3_frontend::Response;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::data_handler::{data_handler_error, with_data_handler, with_environment};
use crate::edit_document::sanitize_local_url;
use crate::form_engine::FormEngine;
use crate::form_engine::data::CompilerInput;
use crate::php::{can_be_interpreted_as_integer, htmlspecialchars, to_int, to_string};
use crate::shell::Shell;

fn parameter(request: &BackendRequest, name: &str) -> Option<Value> {
    let from = |array: &Array| {
        let value = array.get(&Key::from(name));
        value.filter(|value| !value.is_null()).cloned()
    };
    request
        .body
        .as_ref()
        .and_then(from)
        .or_else(|| from(&request.query))
}

fn control_parameters(request: &BackendRequest) -> Array {
    match parameter(request, "P") {
        Some(Value::Array(parameters)) => parameters,
        _ => Array::new(),
    }
}

fn text(array: &Array, path: &[&str]) -> String {
    array.at(path).map(to_string).unwrap_or_default()
}

/// `ListController::mainAction()`.
pub(crate) fn list_action(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let parameters = control_parameters(request);
    let page = text(&parameters, &["params", "pid"]);
    if page.starts_with("###") && page.ends_with("###") {
        return Err(Error::unsupported("TSconfig markers as pid of listModule"));
    }
    let return_url = sanitize_local_url(scope, request, &text(&parameters, &["returnUrl"]))?;
    let id = parameter(request, "id").map(|id| to_string(&id));
    if id.is_some_and(|id| !id.is_empty()) {
        return Ok(Response::redirect(&return_url, 302, &[]));
    }
    let has_return_url = parameters
        .get(&Key::from("returnUrl"))
        .is_some_and(Value::to_bool);
    let return_url = match has_return_url {
        true => return_url,
        false => request.normalized_params.request_uri.clone(),
    };
    let list: Array = [
        ("id", Value::Int(to_int(&Value::from(page)))),
        (
            "table",
            Value::from(text(&parameters, &["params", "table"])),
        ),
        ("returnUrl", Value::from(return_url)),
    ]
    .into_iter()
    .collect();
    Ok(Response::redirect(&shell.uri("records", &list)?, 302, &[]))
}

/// `EditController::mainAction()`: the form of the selected records, or a page that closes its
/// window.
pub(crate) fn edit_action(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let close = || -> Result<Response, Error> {
        let helper = "EXT:backend/Resources/Public/JavaScript/helper.js";
        let helper = crate::page::system_resource_uri(scope, request, helper)?;
        let html = format!(
            "<script src=\"{}\" data-action=\"window.close\"></script>",
            htmlspecialchars(&helper)
        );
        Ok(Response::html(&html, 200, &[]))
    };
    if parameter(request, "doClose").is_some_and(|value| value.to_bool()) {
        return close();
    }
    let parameters = control_parameters(request);
    if !text(&parameters, &["flexFormDataStructureIdentifier"]).is_empty() {
        return Err(Error::unsupported("editPopup in flex forms"));
    }
    let (table, field) = (text(&parameters, &["table"]), text(&parameters, &["field"]));
    let schema = shell.utility().schema(&table);
    let schema = schema.ok_or_else(|| {
        Error::exception(
            "TYPO3\\CMS\\Core\\Schema\\Exception\\UndefinedSchemaException",
            1661540376,
            format!("No TCA schema exists for the name \"{table}\"."),
        )
    })?;
    let config = schema
        .field(&field)
        .map(|field| field.configuration.clone());
    let config = config.ok_or_else(|| {
        Error::exception(
            "TYPO3\\CMS\\Core\\Schema\\Exception\\UndefinedFieldException",
            1661615151,
            format!("The field \"{field}\" is not defined for the TCA schema \"{table}\"."),
        )
    })?;

    let doing_close: Array = [("doClose", 1)].into_iter().collect();
    let return_url = shell.uri("wizard_edit", &doing_close)?;
    let mut form: Array = [("returnUrl", return_url)].into_iter().collect();
    let kind = text(&config, &["type"]);
    let foreign_table = text(&config, &["foreign_table"]);
    let current = text(&parameters, &["currentValue"]);
    let is_single = kind == "select"
        && !config.at(&["MM"]).is_some_and(Value::to_bool)
        && config.at(&["maxitems"]).map_or(0, to_int) <= 1;
    if is_single
        && can_be_interpreted_as_integer(&current)
        && current != "0"
        && !foreign_table.is_empty()
    {
        form.insert(format!("edit[{foreign_table}][{current}]").as_str(), "edit");
        return Ok(Response::redirect(
            &shell.uri("record_edit", &form)?,
            302,
            &[],
        ));
    }
    let tables = match kind.as_str() {
        "select" => foreign_table,
        "group" => text(&config, &["allowed"]),
        _ => String::new(),
    };
    let selected = text(&parameters, &["currentSelectedValues"]);
    if tables.is_empty() || selected.is_empty() || selected == "0" {
        return close();
    }
    let records = FormEngine::new(&shell).with_relation_handler(|handler| {
        handler.start(&selected, &tables, "", &Value::Int(0), "", &Array::new())?;
        Ok(handler.value_array(true))
    })?;
    for record in records {
        let (table, uid) = record.rsplit_once('_').unwrap_or((&record, ""));
        form.insert(format!("edit[{table}][{uid}]").as_str(), "edit");
    }
    Ok(Response::redirect(
        &shell.uri("record_edit", &form)?,
        302,
        &[],
    ))
}

/// `AddController::mainAction()`: the form of a new record, then its relation in the record the
/// user came from.
pub(crate) fn add_action(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let parameters = control_parameters(request);
    let table = text(&parameters, &["params", "table"]);
    let page = text(&parameters, &["params", "pid"]);
    if page.starts_with("###") && page.ends_with("###") {
        return Err(Error::unsupported("TSconfig markers as pid of addRecord"));
    }
    let edited = parameter(request, "returnEditConf").map(|edited| to_string(&edited));
    let Some(edited) = edited.filter(|edited| !edited.is_empty() && edited != "0") else {
        let page = to_int(&Value::from(page));
        let form: Array = [
            ("returnEditConf".to_string(), Value::Int(1)),
            (format!("edit[{table}][{page}]"), Value::from("new")),
            (
                "returnUrl".to_string(),
                Value::from(request.normalized_params.request_uri.clone()),
            ),
        ]
        .into_iter()
        .map(|(name, value)| (Key::from(name.as_str()), value))
        .collect();
        return Ok(Response::redirect(
            &shell.uri("record_edit", &form)?,
            302,
            &[],
        ));
    };
    let edited = match crate::shell::json_decode(&edited) {
        Some(Value::Array(edited)) => edited,
        _ => Array::new(),
    };
    let new_record = match edited.get(&Key::from(table.as_str())) {
        Some(Value::Array(records)) => records.iter().next().map(|(uid, command)| {
            let uid = match uid {
                Key::Int(uid) => *uid,
                Key::String(_) => 0,
            };
            (uid, to_string(command))
        }),
        _ => None,
    };
    let [parent_table, field, uid, set_value] = [
        &["table"][..],
        &["field"],
        &["uid"],
        &["params", "setValue"],
    ]
    .map(|path| text(&parameters, path));
    if let Some((new_uid, command)) = new_record
        && command == "edit"
        && new_uid != 0
        && can_be_interpreted_as_integer(&uid)
        && uid != "0"
        && ![&parent_table, &field, &set_value].contains(&&String::new())
    {
        if !text(&parameters, &["flexFormPath"]).is_empty() {
            return Err(Error::unsupported("addRecord in flex forms"));
        }
        let parent = FormEngine::new(&shell).compile(CompilerInput {
            table: parent_table.clone(),
            vanilla_uid: Value::Int(to_int(&Value::from(uid.as_str()))),
            command: "edit".into(),
            return_url: None,
            default_values: None,
            override_values: None,
            extra: Array::new(),
        })?;
        let mut relations: Vec<String> = match parent.at(&["databaseRow", &field]) {
            Some(Value::Array(items)) => items
                .values()
                .map(|item| match item {
                    Value::Array(item) => {
                        format!("{}_{}", text(item, &["table"]), text(item, &["uid"]))
                    }
                    item => format!("{table}_{}", to_string(item)),
                })
                .collect(),
            value => crate::form_engine::data::trim_explode(
                ",",
                &value.map(to_string).unwrap_or_default(),
                true,
            )
            .into_iter()
            .map(|item| format!("{table}_{item}"))
            .collect(),
        };
        let live = with_environment(&shell, |environment, user| {
            Ctx::new(environment, user)
                .db
                .live_version_id_of_record(&table, &Value::Int(new_uid))
                .map_err(data_handler_error)
        })?;
        let record = format!("{table}_{}", live.unwrap_or(new_uid));
        match set_value.as_str() {
            "set" => relations = vec![record],
            "append" => relations.push(record),
            "prepend" => relations.insert(0, record),
            _ => {}
        }
        with_data_handler(&shell, |data_handler| {
            let mut data = Array::new();
            data.set_at(&[&parent_table, &uid, &field], relations.join(","));
            data_handler
                .start(data, Array::new())
                .map_err(data_handler_error)?;
            data_handler.process_datamap().map_err(data_handler_error)
        })?;
    }
    let return_url = sanitize_local_url(scope, request, &text(&parameters, &["returnUrl"]))?;
    Ok(Response::redirect(&return_url, 302, &[]))
}
