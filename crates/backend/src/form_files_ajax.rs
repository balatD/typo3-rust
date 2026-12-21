//! `FormFilesAjaxController` of `typo3/cms-backend` (AJAX routes `file_reference_create`,
//! `file_reference_details`, `file_reference_synchronizelocalize` and
//! `file_reference_expandcollapse`): file references of FormEngine created, opened, localized
//! and expanded or collapsed by the `inline-control-container` element.

use typo3_frontend::Response;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::form_engine::data::CompilerInput;
use crate::form_engine::inline::{
    add_ajax_configuration, inline_first_pid_from_dom_object_id, structure_level,
    unstable_structure,
};
use crate::form_engine::render::NodeResult;
use crate::form_engine::{FormData, FormEngine};
use crate::php::{to_int, to_string};
use crate::shell::Shell;

const FILE_REFERENCE_TABLE: &str = "sys_file_reference";

/// The `ajax` arguments of the parsed body (or, for `details`, of the query).
fn arguments(request: &BackendRequest, query_fallback: bool) -> Array {
    let from_body = request
        .body
        .as_ref()
        .and_then(|body| body.get(&Key::from("ajax")))
        .cloned();
    let value = match from_body {
        Some(value) => Some(value),
        None if query_fallback => request.query.get(&Key::from("ajax")).cloned(),
        None => None,
    };
    match value {
        Some(Value::Array(arguments)) => arguments,
        _ => Array::new(),
    }
}

fn argument(arguments: &Array, key: impl Into<Key>) -> String {
    arguments.get(&key.into()).map(to_string).unwrap_or_default()
}

/// `jsonResponse()`.
fn json_response(json: &Value) -> Response {
    crate::controller::json_response(&crate::shell::json(json, 0), 200)
}

/// `extractSignedParentConfigFromRequest()`.
fn signed_parent_config(shell: &Shell<'_, '_>, context: &str) -> Result<Array, Error> {
    if context.is_empty() {
        return Err(Error::exception(
            "RuntimeException",
            1664486783,
            "Empty context string given",
        ));
    }
    let context = match crate::shell::json_decode(context) {
        Some(Value::Array(context)) => context,
        _ => Array::new(),
    };
    let config = context.get(&Key::from("config")).cloned();
    if !config.as_ref().is_some_and(Value::to_bool) {
        return Err(Error::exception(
            "RuntimeException",
            1664486790,
            "Empty context config section given",
        ));
    }
    let config = to_string(&config.unwrap_or(Value::Null));
    let hmac = shell.scope.backend.hash.hmac(
        &config,
        "FilesContext",
        typo3_authentication::security::HashAlgo::Sha1,
    );
    let given = context
        .get(&Key::from("hmac"))
        .map(to_string)
        .unwrap_or_default();
    if hmac != given {
        return Err(Error::exception(
            "RuntimeException",
            1664486791,
            "Hash does not validate",
        ));
    }
    Ok(match crate::shell::json_decode(&config) {
        Some(Value::Array(config)) => config,
        _ => Array::new(),
    })
}

/// `mergeFileReferenceResultIntoJsonResult()`.
fn merge_into_json(json: &mut Array, items: &mut Vec<Value>, result: NodeResult) -> Result<(), Error> {
    let data = json.get(&Key::from("data")).map(to_string).unwrap_or_default();
    json.insert("data", format!("{data}{}", result.html));
    if !result.stylesheet_files.is_empty() {
        return Err(Error::unsupported(
            "stylesheet files of FormEngine AJAX responses",
        ));
    }
    json.insert("stylesheetFiles", Array::new());
    if !result.inline_data.is_empty() {
        json.insert("inlineData", result.inline_data);
    }
    if !result.inline_language_label_files.is_empty() {
        return Err(Error::unsupported(
            "language labels of FormEngine AJAX responses",
        ));
    }
    for module in result.java_script_modules {
        let item: Array = [
            ("type", Value::from("javaScriptModuleInstruction")),
            ("payload", Value::Array(module.state())),
        ]
        .into_iter()
        .collect();
        items.push(Value::Array(item));
    }
    Ok(())
}

/// The JSON of a response with its `scriptItems` (`JavaScriptItems`).
fn json_with_items(mut json: Array, items: Vec<Value>) -> Value {
    json.insert("scriptItems", items.into_iter().collect::<Array>());
    // keep the key order of upstream: data, stylesheetFiles, scriptItems, the rest
    let mut ordered = Array::new();
    for key in ["data", "stylesheetFiles", "scriptItems"] {
        if let Some(value) = json.get(&Key::from(key)) {
            ordered.insert(key, value.clone());
        }
    }
    for (key, value) in json.iter() {
        if !ordered.contains_key(key) {
            ordered.insert(key.clone(), value.clone());
        }
    }
    Value::Array(ordered)
}

/// The top-most and the parent level of a structure.
fn levels(structure: &Array) -> (Array, Array) {
    (
        structure_level(structure, 0).unwrap_or_default(),
        structure_level(structure, -1).unwrap_or_default(),
    )
}

fn level_value(level: &Array, key: &str) -> Value {
    level.get(&Key::from(key)).cloned().unwrap_or(Value::Null)
}

/// `FormFilesAjaxController::createAction()`.
pub(crate) fn create_action(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let engine = FormEngine::new(&shell);
    let arguments = arguments(request, false);
    let parent_config = signed_parent_config(&shell, &argument(&arguments, "context"))?;
    let dom_object_id = argument(&arguments, 0);
    let first_pid = inline_first_pid_from_dom_object_id(&dom_object_id);
    let first_pid_value = first_pid.clone().map(Value::from).unwrap_or(Value::Null);
    if !typo3_backend_utility::php::can_be_interpreted_as_integer(&first_pid_value)
        && !first_pid.as_deref().is_some_and(|pid| pid.starts_with("NEW"))
    {
        return Err(Error::exception(
            "RuntimeException",
            1664440476,
            "inlineFirstPid should either be an integer or a \"NEW...\" string",
        ));
    }
    let file_id = arguments
        .get(&Key::Int(1))
        .filter(|value| typo3_backend_utility::php::can_be_interpreted_as_integer(value))
        .map(to_int);
    let structure = engine.structure_from_string(&dom_object_id)?;
    let structure = add_ajax_configuration(structure, &parent_config);
    let (top, parent) = levels(&structure);
    let reference = unstable_structure(&structure)?;
    let vanilla_uid = match reference.get(&Key::from("uid")) {
        Some(uid) if typo3_backend_utility::php::can_be_interpreted_as_integer(uid) => {
            Value::Int(-to_int(uid).abs())
        }
        _ => first_pid_value.clone(),
    };
    let mut extra = Array::new();
    extra.insert("isInlineChild", true);
    extra.insert("inlineStructure", structure.clone());
    extra.insert("inlineFirstPid", first_pid_value);
    extra.insert("inlineParentUid", level_value(&parent, "uid"));
    extra.insert(
        "inlineParentRecordType",
        parent_config
            .at(&["inline", "parentRecordType"])
            .map(to_string)
            .unwrap_or_default(),
    );
    extra.insert("inlineParentTableName", level_value(&parent, "table"));
    extra.insert("inlineParentFieldName", level_value(&parent, "field"));
    extra.insert("inlineParentConfig", parent_config.clone());
    extra.insert("inlineTopMostParentUid", level_value(&top, "uid"));
    extra.insert("inlineTopMostParentTableName", level_value(&top, "table"));
    extra.insert("inlineTopMostParentFieldName", level_value(&top, "field"));
    if let Some(file_id) = file_id.filter(|id| *id != 0) {
        extra.insert("inlineChildChildUid", file_id);
    }
    let mut data = engine.compile(CompilerInput {
        table: FILE_REFERENCE_TABLE.into(),
        vanilla_uid,
        command: "new".into(),
        return_url: None,
        default_values: None,
        override_values: None,
        extra,
    })?;
    data.set(&["inlineParentUid"], level_value(&parent, "uid"));
    data.set(&["renderType"], "fileReferenceContainer");
    let uid = data
        .at(&["databaseRow", "uid"])
        .cloned()
        .unwrap_or(Value::Null);
    let rendered = engine.render(&data)?;
    let mut json = Array::new();
    json.insert("data", "");
    json.insert("stylesheetFiles", Array::new());
    let mut compiler_input = Array::new();
    compiler_input.insert("uid", uid);
    compiler_input.insert(
        "childChildUid",
        match file_id {
            Some(id) => Value::Int(id),
            None => Value::Null,
        },
    );
    json.insert("compilerInput", compiler_input);
    let mut items = Vec::new();
    merge_into_json(&mut json, &mut items, rendered)?;
    Ok(json_response(&json_with_items(json, items)))
}

/// `FormFilesAjaxController::detailsAction()`.
pub(crate) fn details_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let engine = FormEngine::new(&shell);
    let arguments = arguments(request, true);
    let dom_object_id = argument(&arguments, 0);
    let first_pid = inline_first_pid_from_dom_object_id(&dom_object_id)
        .map(Value::from)
        .unwrap_or(Value::Null);
    let mut parent_config = signed_parent_config(&shell, &argument(&arguments, "context"))?;
    let structure = engine.structure_from_string(&dom_object_id)?;
    let structure = add_ajax_configuration(structure, &parent_config);
    let (_, parent) = levels(&structure);
    let reference = unstable_structure(&structure)?;
    let parent_field = level_value(&parent, "field");
    parent_config.insert("renderFieldsOnly", true);
    let parent_uid = level_value(&parent, "uid");
    let mut data = compile_file_reference(
        &engine,
        &parent_config,
        &parent,
        &to_string(&parent_field),
        &first_pid,
        reference.get(&Key::from("uid")).map(to_int).unwrap_or(0),
        &structure,
    )?;
    data.set(&["inlineParentUid"], to_int(&parent_uid));
    data.set(&["renderType"], "fileReferenceContainer");
    let rendered = engine.render(&data)?;
    let mut json = Array::new();
    json.insert("data", "");
    json.insert("stylesheetFiles", Array::new());
    let mut items = Vec::new();
    merge_into_json(&mut json, &mut items, rendered)?;
    Ok(json_response(&json_with_items(json, items)))
}

/// `FormFilesAjaxController::compileFileReference()` of a parent given by its structure level.
fn compile_file_reference(
    engine: &FormEngine<'_, '_, '_>,
    parent_config: &Array,
    parent: &Array,
    parent_field: &str,
    first_pid: &Value,
    uid: i64,
    structure: &Array,
) -> Result<FormData, Error> {
    let (top, _) = levels(structure);
    let mut extra = Array::new();
    extra.insert("isInlineChild", true);
    extra.insert("inlineStructure", structure.clone());
    extra.insert("inlineFirstPid", first_pid.clone());
    extra.insert("inlineParentConfig", parent_config.clone());
    extra.insert("isInlineAjaxOpeningContext", true);
    extra.insert("inlineParentUid", level_value(parent, "uid"));
    extra.insert(
        "inlineParentRecordType",
        parent_config
            .at(&["inline", "parentRecordType"])
            .map(to_string)
            .unwrap_or_default(),
    );
    extra.insert("inlineParentTableName", level_value(parent, "table"));
    extra.insert("inlineParentFieldName", parent_field);
    extra.insert("inlineTopMostParentUid", level_value(&top, "uid"));
    extra.insert("inlineTopMostParentTableName", level_value(&top, "table"));
    extra.insert("inlineTopMostParentFieldName", level_value(&top, "field"));
    engine.compile(CompilerInput {
        table: FILE_REFERENCE_TABLE.into(),
        vanilla_uid: Value::Int(uid),
        command: "edit".into(),
        return_url: parent_config
            .get(&Key::from("originalReturnUrl"))
            .filter(|v| !v.is_null())
            .map(to_string),
        default_values: None,
        override_values: None,
        extra,
    })
}

/// `FormFilesAjaxController::expandOrCollapseAction()`: the state in `uc['inlineView']`.
pub(crate) fn expand_or_collapse_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let engine = FormEngine::new(&shell);
    let arguments = arguments(request, false);
    let dom_object_id = argument(&arguments, 0);
    let expand = argument(&arguments, 1);
    let collapse = argument(&arguments, 2);
    let structure = engine.structure_from_string(&dom_object_id)?;
    let current_table = unstable_structure(&structure)?
        .get(&Key::from("table"))
        .map(to_string)
        .unwrap_or_default();
    let (top, _) = levels(&structure);
    let top_table = top.get(&Key::from("table")).map(to_string).unwrap_or_default();
    let top_uid = top.get(&Key::from("uid")).cloned().unwrap_or(Value::Null);
    if typo3_backend_utility::php::can_be_interpreted_as_integer(&top_uid) {
        let top_uid = to_string(&top_uid);
        let ctx = scope.auth();
        let mut user = scope.user.borrow_mut();
        let user = user.as_mut().expect("logged-in user");
        let mut state = match typo3_backend_utility::php::get(&user.uc, "inlineView")
            .filter(|value| value.to_bool())
            .map(|value| crate::shell::json_decode(&to_string(&value)))
        {
            Some(Some(Value::Array(state))) => state,
            _ => Array::new(),
        };
        let path = [top_table.as_str(), top_uid.as_str(), current_table.as_str()];
        for uid in typo3_backend_utility::php::trim_explode(",", &expand, false) {
            let mut list = state.array_at(&path).cloned().unwrap_or_default();
            list.push(uid);
            state.set_at(&path, list);
        }
        for uid in typo3_backend_utility::php::trim_explode(",", &collapse, false) {
            let mut list = state.array_at(&path).cloned().unwrap_or_default();
            // array_search() with loose comparison
            let found = list
                .iter()
                .find(|(_, value)| {
                    typo3_php::compare::equals(
                        value,
                        &Value::from(uid.as_str()),
                        &mut typo3_php::Warnings(&mut Vec::new()),
                    )
                })
                .map(|(key, _)| key.clone());
            if let Some(key) = found {
                list.remove(&key);
            }
            state.set_at(&path, list);
        }
        if let Some(list) = state.array_at(&path).cloned() {
            state.set_at(&path, typo3_php::standard::array_unique(&list));
            user.uc.insert(
                "inlineView",
                crate::shell::json(&Value::Array(state), 0),
            );
            user.write_uc(&ctx)?;
        }
    }
    Ok(json_response(&Value::Array(Array::new())))
}
