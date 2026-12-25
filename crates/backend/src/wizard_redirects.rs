//! The routes of the field controls that lead to another form or list: `AddController`
//! (`wizard_add`), `EditController` (`wizard_edit`) and `ListController` (`wizard_list`).

use typo3_backend_utility::record::get_record;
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

/// The page of the option `pid`, or the one a marker like `###PAGE_TSCONFIG_ID###` names in the
/// page TSconfig of the field (`FormEngineUtility::getTCEFORM_TSconfig()`).
fn target_page(
    shell: &Shell<'_, '_>,
    parameters: &Array,
    table: &str,
    row: &Array,
) -> Result<i64, Error> {
    let page = text(parameters, &["params", "pid"]);
    if !page.starts_with("###") || !page.ends_with("###") {
        return Ok(to_int(&Value::from(page)));
    }
    let keyword = page.trim_matches('#');
    let utility = shell.utility();
    // getTSconfig_pidValue()
    let pid = row.at(&["pid"]).cloned().unwrap_or(Value::Int(0));
    let pid = match can_be_interpreted_as_integer(&to_string(&pid)) {
        false => -1,
        true => match to_int(&pid) {
            reference if reference < 0 => {
                let uid = Value::Int(-reference);
                let record = get_record(&utility, table, &uid, "pid", "", true)?;
                record.map_or(-2, |record| record.at(&["pid"]).map_or(0, to_int))
            }
            pid => pid,
        },
    };
    let uid = row.at(&["uid"]).map_or(0, to_int);
    if !keyword.starts_with("PAGE_TSCONFIG_") {
        return Ok(match keyword {
            "CURRENT_PID" => pid,
            "THIS_UID" => uid,
            _ => 0,
        });
    }
    let page = if table == "pages" { uid } else { pid };
    if page < 0 {
        return Ok(0);
    }
    let ts_config = typo3_backend_utility::tsconfig::pages_ts_config(&utility, page)?;
    let field = format!("{}.", text(parameters, &["field"]));
    let field = ts_config.at(&["TCEFORM.", &format!("{table}."), &field]);
    let Some(Value::Array(field)) = field else {
        return Ok(0);
    };
    let schema = utility.schema(table);
    let record_type = schema.and_then(|schema| schema.record_type_of(row));
    let of_type = record_type
        .and_then(|record_type| field.at(&["types.", &format!("{record_type}."), keyword]));
    Ok(of_type.or_else(|| field.at(&[keyword])).map_or(0, to_int))
}

/// The segments of a path for `ArrayUtility`.
fn path_segments(path: &str) -> Vec<String> {
    let segments = typo3_php::standard::str_getcsv(path.as_bytes(), b'/', b'"', Some(b'\\'));
    let segments = segments.iter();
    segments
        .map(|segment| String::from_utf8_lossy(segment).into_owned())
        .collect()
}

/// `ArrayUtility::getValueByPath()`.
fn value_by_path(array: &Value, path: &str) -> Result<Value, Error> {
    let mut value = array;
    if path.is_empty() {
        return Err(Error::exception(
            "RuntimeException",
            1341397767,
            "Path must not be empty",
        ));
    }
    for segment in path_segments(path) {
        let next = match value {
            Value::Array(array) => array.at(&[&segment]),
            _ => None,
        };
        value = next.ok_or_else(|| {
            Error::exception(
                "TYPO3\\CMS\\Core\\Utility\\Exception\\MissingArrayPathException",
                1341397869,
                format!("Segment {segment} of path {path} does not exist in array"),
            )
        })?;
    }
    Ok(value.clone())
}

/// `ListController::mainAction()`.
pub(crate) fn list_action(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let parameters = control_parameters(request);
    let (own_table, uid) = (text(&parameters, &["table"]), text(&parameters, &["uid"]));
    let row = get_record(
        &shell.utility(),
        &own_table,
        &Value::from(uid),
        "*",
        "",
        true,
    )?;
    let row = row.unwrap_or_else(|| {
        let pid = parameters.at(&["pid"]).filter(|pid| !pid.is_null());
        [("pid", pid.cloned().unwrap_or(Value::Int(0)))]
            .into_iter()
            .collect()
    });
    let page = target_page(&shell, &parameters, &own_table, &row)?;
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
        ("id", Value::Int(page)),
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
    let (table, field) = (text(&parameters, &["table"]), text(&parameters, &["field"]));
    let schema = shell.utility().schema(&table);
    let schema = schema.ok_or_else(|| {
        Error::exception(
            "TYPO3\\CMS\\Core\\Schema\\Exception\\UndefinedSchemaException",
            1661540376,
            format!("No TCA schema exists for the name \"{table}\"."),
        )
    })?;
    let structure = text(&parameters, &["flexFormDataStructureIdentifier"]);
    let config = if structure.is_empty() || structure == "0" {
        let config = schema
            .field(&field)
            .map(|field| field.configuration.clone());
        config.ok_or_else(|| {
            Error::exception(
                "TYPO3\\CMS\\Core\\Schema\\Exception\\UndefinedFieldException",
                1661615151,
                format!("The field \"{field}\" is not defined for the TCA schema \"{table}\"."),
            )
        })?
    } else {
        let engine = FormEngine::new(&shell);
        let elements = engine.data_structure_by_identifier(&structure)?;
        let path = text(&parameters, &["flexFormDataStructurePath"]);
        match value_by_path(&Value::Array(elements.unwrap_or_default()), &path)? {
            Value::Array(config) => config,
            _ => {
                return Err(Error::exception(
                    "RuntimeException",
                    1537356346,
                    format!(
                        "Something went wrong finding flex path {path} in data structure identified by {structure}"
                    ),
                ));
            }
        }
    };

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
    let [parent_table, field, uid, set_value] = [
        &["table"][..],
        &["field"],
        &["uid"],
        &["params", "setValue"],
    ]
    .map(|path| text(&parameters, path));
    let edited = parameter(request, "returnEditConf").map(|edited| to_string(&edited));
    let Some(edited) = edited.filter(|edited| !edited.is_empty() && edited != "0") else {
        let own_uid = Value::from(uid.as_str());
        let row = get_record(&shell.utility(), &parent_table, &own_uid, "*", "", true)?;
        let row = row.unwrap_or_else(|| {
            let pid = to_int(&Value::from(text(&parameters, &["params", "pid"])));
            [("pid", pid)].into_iter().collect()
        });
        let page = target_page(&shell, &parameters, &parent_table, &row)?;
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
    if let Some((new_uid, command)) = new_record
        && command == "edit"
        && new_uid != 0
        && can_be_interpreted_as_integer(&uid)
        && uid != "0"
        && ![&parent_table, &field, &set_value].contains(&&String::new())
    {
        let parent = FormEngine::new(&shell).compile(CompilerInput {
            table: parent_table.clone(),
            vanilla_uid: Value::Int(to_int(&Value::from(uid.as_str()))),
            command: "edit".into(),
            return_url: None,
            default_values: None,
            override_values: None,
            extra: Array::new(),
        })?;
        let flex_path = text(&parameters, &["flexFormPath"]);
        let is_flex = !flex_path.is_empty() && flex_path != "0";
        let value = parent.at(&["databaseRow", &field]).cloned();
        let value = match is_flex {
            true => Some(value_by_path(&value.unwrap_or(Value::Null), &flex_path)?),
            false => value,
        };
        let mut relations: Vec<String> = match value {
            Some(Value::Array(items)) => items
                .values()
                .map(|item| match item {
                    Value::Array(item) => {
                        format!("{}_{}", text(item, &["table"]), text(item, &["uid"]))
                    }
                    item if is_flex => to_string(item),
                    item => format!("{table}_{}", to_string(item)),
                })
                .collect(),
            _ if is_flex => Vec::new(),
            value => {
                let value = value.as_ref().map(to_string).unwrap_or_default();
                let items = crate::form_engine::data::trim_explode(",", &value, true);
                items.iter().map(|item| format!("{table}_{item}")).collect()
            }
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
            _ if is_flex => relations.clear(),
            _ => {}
        }
        let mut value = Value::from(relations.join(","));
        if is_flex {
            for segment in path_segments(&flex_path).iter().rev() {
                value = Value::Array([(segment.as_str(), value)].into_iter().collect());
            }
        }
        with_data_handler(&shell, |data_handler| {
            let mut data = Array::new();
            data.set_at(&[&parent_table, &uid, &field], value);
            data_handler
                .start(data, Array::new())
                .map_err(data_handler_error)?;
            data_handler.process_datamap().map_err(data_handler_error)
        })?;
    }
    let return_url = sanitize_local_url(scope, request, &text(&parameters, &["returnUrl"]))?;
    Ok(Response::redirect(&return_url, 302, &[]))
}
