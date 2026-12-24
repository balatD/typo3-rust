//! `FormInlineAjaxController` (AJAX routes `record_inline_*`) and `FormFilesAjaxController`
//! (`file_reference_*`) of `typo3/cms-backend`: inline records and file references of FormEngine
//! created, opened, localized and expanded or collapsed by the `inline-control-container`
//! element. Both controllers do the same for their kind of children.

use typo3_backend_utility::php::can_be_interpreted_as_integer;
use typo3_frontend::Response;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::data_handler::{FLASH_MESSAGES, data_handler_error};
use crate::form_engine::data::CompilerInput;
use crate::form_engine::data::relations::{child_child_table, uses_combination};
use crate::form_engine::inline::{
    add_ajax_configuration, inline_first_pid_from_dom_object_id, structure_level,
    unstable_structure,
};
use crate::form_engine::render::NodeResult;
use crate::form_engine::{FormData, FormEngine, list, string_of};
use crate::php::{to_int, to_string};
use crate::shell::Shell;

const FILE_REFERENCE_TABLE: &str = "sys_file_reference";

/// The children a controller handles.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Children {
    /// `FormInlineAjaxController`
    Records,
    /// `FormFilesAjaxController`
    Files,
}

impl Children {
    fn render_type(self) -> &'static str {
        match self {
            Children::Records => "inlineRecordContainer",
            Children::Files => "fileReferenceContainer",
        }
    }

    /// `jsonResponse()`, for records the `JsonResponse` with its flags.
    fn json_response(self, json: &Value) -> Response {
        let flags = match self {
            Children::Records => crate::tree::JSON_RESPONSE_FLAGS,
            Children::Files => 0,
        };
        crate::controller::json_response(&crate::shell::json(json, flags), 200)
    }

    /// The `ajax` arguments of the parsed body, where the controller reads them also of the
    /// query.
    fn arguments(self, request: &BackendRequest, query_fallback: bool) -> Array {
        let from_body = request
            .body
            .as_ref()
            .and_then(|body| body.get(&Key::from("ajax")));
        let arguments = if self == Children::Records || query_fallback {
            from_body.or_else(|| request.query.get(&Key::from("ajax")))
        } else {
            from_body
        };
        match arguments {
            Some(Value::Array(arguments)) => arguments.clone(),
            _ => Array::new(),
        }
    }
}

pub(crate) fn argument(arguments: &Array, key: impl Into<Key>) -> String {
    arguments
        .get(&key.into())
        .map(to_string)
        .unwrap_or_default()
}

/// `extractSignedParentConfigFromRequest()`.
fn signed_parent_config(
    children: Children,
    shell: &Shell<'_, '_>,
    arguments: &Array,
) -> Result<Array, Error> {
    let (scope, codes) = match children {
        Children::Records => ("InlineContext", [1489751361, 1489751362, 1489751363]),
        Children::Files => ("FilesContext", [1664486783, 1664486790, 1664486791]),
    };
    signed_config(shell, arguments, scope, codes)
}

/// The configuration in the `context` argument, whose signature has to be valid.
pub(crate) fn signed_config(
    shell: &Shell<'_, '_>,
    arguments: &Array,
    scope: &str,
    codes: [i64; 3],
) -> Result<Array, Error> {
    let exception = |code: i64, message: &str| Error::exception("RuntimeException", code, message);
    let context = argument(arguments, "context");
    if context.is_empty() {
        return Err(exception(codes[0], "Empty context string given"));
    }
    let context = match crate::shell::json_decode(&context) {
        Some(Value::Array(context)) => context,
        _ => Array::new(),
    };
    let config = string_of(&context, "config");
    if config.is_empty() || config == "0" {
        return Err(exception(codes[1], "Empty context config section given"));
    }
    let hmac = shell.scope.backend.hash.hmac(
        &config,
        scope,
        typo3_authentication::security::HashAlgo::Sha1,
    );
    if hmac != string_of(&context, "hmac") {
        return Err(exception(codes[2], "Hash does not validate"));
    }
    Ok(match crate::shell::json_decode(&config) {
        Some(Value::Array(config)) => config,
        _ => Array::new(),
    })
}

/// `mergeChildResultIntoJsonResult()` and `mergeFileReferenceResultIntoJsonResult()`.
pub(crate) fn merge_into_json(
    engine: &FormEngine<'_, '_, '_>,
    json: &mut Array,
    items: &mut Vec<Value>,
    result: NodeResult,
) -> Result<(), Error> {
    let data = string_of(json, "data");
    json.insert("data", format!("{data}{}", result.html));
    add_assets(engine, json, items, &result)?;
    if !result.inline_data.is_empty() {
        json.insert("inlineData", result.inline_data);
    }
    Ok(())
}

/// The style sheets and JavaScript modules of a rendered node for the JSON of a response.
pub(crate) fn add_assets(
    engine: &FormEngine<'_, '_, '_>,
    json: &mut Array,
    items: &mut Vec<Value>,
    result: &NodeResult,
) -> Result<(), Error> {
    if !result.inline_language_label_files.is_empty() {
        return Err(Error::unsupported(
            "language labels of FormEngine AJAX responses",
        ));
    }
    let mut stylesheets = Array::new();
    for file in &result.stylesheet_files {
        stylesheets.push(crate::page::system_resource_uri(
            engine.shell.scope,
            engine.shell.request,
            file,
        )?);
    }
    json.insert("stylesheetFiles", stylesheets);
    for module in &result.java_script_modules {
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
pub(crate) fn json_with_items(mut json: Array, items: Vec<Value>) -> Value {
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
pub(crate) fn levels(structure: &Array) -> (Array, Array) {
    (
        structure_level(structure, 0).unwrap_or_default(),
        structure_level(structure, -1).unwrap_or_default(),
    )
}

pub(crate) fn level_value(level: &Array, key: &str) -> Value {
    level.get(&Key::from(key)).cloned().unwrap_or(Value::Null)
}

/// The input of the `FormDataCompiler` all children have in common.
pub(crate) fn child_input(parent_config: &Array, structure: &Array, first_pid: &Value) -> Array {
    let (top, parent) = levels(structure);
    let mut extra = Array::new();
    extra.insert("isInlineChild", true);
    extra.insert("inlineStructure", structure.clone());
    extra.insert("inlineFirstPid", first_pid.clone());
    extra.insert("inlineParentConfig", parent_config.clone());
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
    extra.insert("inlineTopMostParentUid", level_value(&top, "uid"));
    extra.insert("inlineTopMostParentTableName", level_value(&top, "table"));
    extra.insert("inlineTopMostParentFieldName", level_value(&top, "field"));
    extra
}

/// `createAction()`.
pub(crate) fn create_action(
    children: Children,
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let engine = FormEngine::new(&shell);
    let arguments = children.arguments(request, false);
    if children == Children::Records
        && arguments
            .get(&Key::from("context"))
            .is_none_or(Value::is_null)
    {
        return Ok(crate::controller::json_response("", 204));
    }
    let parent_config = signed_parent_config(children, &shell, &arguments)?;
    let dom_object_id = argument(&arguments, 0);
    let first_pid = inline_first_pid_from_dom_object_id(&dom_object_id)
        .map(Value::from)
        .unwrap_or(Value::Null);
    if !can_be_interpreted_as_integer(&first_pid) && !to_string(&first_pid).starts_with("NEW") {
        return Err(Error::exception(
            "RuntimeException",
            match children {
                Children::Records => 1521220491,
                Children::Files => 1664440476,
            },
            "inlineFirstPid should either be an integer or a \"NEW...\" string",
        ));
    }
    let child_child_uid = arguments
        .get(&Key::Int(1))
        .filter(|value| can_be_interpreted_as_integer(value))
        .map(to_int);
    let structure = engine.structure_from_string(&dom_object_id)?;
    let structure = add_ajax_configuration(structure, &parent_config);
    let vanilla_uid = match unstable_structure(&structure)?.get(&Key::from("uid")) {
        Some(uid) if can_be_interpreted_as_integer(uid) => Value::Int(-to_int(uid).abs()),
        _ => first_pid.clone(),
    };
    let mut extra = child_input(&parent_config, &structure, &first_pid);
    let existing_child_child = child_child_uid.filter(|uid| *uid != 0);
    if let Some(uid) = existing_child_child {
        extra.insert("inlineChildChildUid", uid);
    }
    let compile_new = |table: String, vanilla_uid: Value, extra: Array| {
        engine.compile(CompilerInput {
            table,
            vanilla_uid,
            command: "new".into(),
            return_url: None,
            default_values: None,
            override_values: None,
            extra,
        })
    };
    let table = match children {
        Children::Records => string_of(&parent_config, "foreign_table"),
        Children::Files => FILE_REFERENCE_TABLE.into(),
    };
    let mut data = compile_new(table, vanilla_uid, extra)?;
    if children == Children::Records && uses_combination(&parent_config) {
        let selector = string_of(&parent_config, "foreign_selector");
        let combined = if let Some(uid) = existing_child_child {
            data.set(&["databaseRow", &selector], list([Value::Int(uid)]));
            compile_child_child(&engine, &data, &selector)?
        } else {
            let mut extra = Array::new();
            extra.insert("isInlineChild", true);
            extra.insert("isInlineAjaxOpeningContext", true);
            extra.insert("inlineStructure", structure.clone());
            extra.insert("inlineFirstPid", first_pid.clone());
            compile_new(child_child_table(&data, &selector), first_pid, extra)?
        };
        data.set(&["combinationChild"], combined.data);
    }
    let (_, parent) = levels(&structure);
    data.set(&["inlineParentUid"], level_value(&parent, "uid"));
    data.set(&["renderType"], children.render_type());
    let rendered = engine.render(&data)?;
    let mut json = empty_json();
    let mut compiler_input = Array::new();
    compiler_input.insert("uid", level_value(&data.array(&["databaseRow"]), "uid"));
    compiler_input.insert(
        "childChildUid",
        child_child_uid.map_or(Value::Null, Value::Int),
    );
    json.insert("compilerInput", compiler_input);
    let mut items = Vec::new();
    merge_into_json(&engine, &mut json, &mut items, rendered)?;
    Ok(children.json_response(&json_with_items(json, items)))
}

pub(crate) fn empty_json() -> Array {
    let mut json = Array::new();
    json.insert("data", "");
    json.insert("stylesheetFiles", Array::new());
    json
}

/// `detailsAction()`.
pub(crate) fn details_action(
    children: Children,
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let engine = FormEngine::new(&shell);
    let arguments = children.arguments(request, true);
    let dom_object_id = argument(&arguments, 0);
    let first_pid = inline_first_pid_from_dom_object_id(&dom_object_id)
        .map(Value::from)
        .unwrap_or(Value::Null);
    let mut parent_config = signed_parent_config(children, &shell, &arguments)?;
    let structure = engine.structure_from_string(&dom_object_id)?;
    let structure = add_ajax_configuration(structure, &parent_config);
    let child = unstable_structure(&structure)?;
    parent_config.insert("renderFieldsOnly", true);
    let return_url = parent_config
        .get(&Key::from("originalReturnUrl"))
        .filter(|v| !v.is_null())
        .map(to_string);
    let mut data = compile_child(
        children,
        &engine,
        &parent_config,
        &structure,
        &first_pid,
        child.get(&Key::from("uid")).map(to_int).unwrap_or(0),
        return_url,
    )?;
    let (_, parent) = levels(&structure);
    data.set(&["inlineParentUid"], to_int(&level_value(&parent, "uid")));
    data.set(&["renderType"], children.render_type());
    let mut json = empty_json();
    let mut items = Vec::new();
    merge_into_json(&engine, &mut json, &mut items, engine.render(&data)?)?;
    Ok(children.json_response(&json_with_items(json, items)))
}

/// `compileChild()` and `compileFileReference()`: an existing child of the parent given by the
/// last level of the structure.
fn compile_child(
    children: Children,
    engine: &FormEngine<'_, '_, '_>,
    parent_config: &Array,
    structure: &Array,
    first_pid: &Value,
    uid: i64,
    return_url: Option<String>,
) -> Result<FormData, Error> {
    let table = match children {
        Children::Records => string_of(&unstable_structure(structure)?, "table"),
        Children::Files => FILE_REFERENCE_TABLE.into(),
    };
    let mut extra = child_input(parent_config, structure, first_pid);
    extra.insert("isInlineAjaxOpeningContext", true);
    let mut child = engine.compile(CompilerInput {
        table,
        vanilla_uid: Value::Int(uid),
        command: "edit".into(),
        return_url,
        default_values: None,
        override_values: None,
        extra,
    })?;
    if children == Children::Records && uses_combination(parent_config) {
        let selector = string_of(parent_config, "foreign_selector");
        let combined = compile_child_child(engine, &child, &selector)?;
        child.set(&["combinationChild"], combined.data);
    }
    Ok(child)
}

/// `compileChildChild()` of the controller.
fn compile_child_child(
    engine: &FormEngine<'_, '_, '_>,
    child: &FormData,
    selector: &str,
) -> Result<FormData, Error> {
    let mut extra = Array::new();
    extra.insert("isInlineAjaxOpeningContext", true);
    // upstream casts the item of a group field, an array, to the uid 1
    let uid = match child.at(&["databaseRow", selector, "0"]) {
        Some(Value::Array(item)) => i64::from(!item.is_empty()),
        Some(uid) => to_int(uid),
        None => 0,
    };
    engine
        .compile_child_child(child, selector, uid, extra)
        .map_err(|(error, _)| error)
}

/// The uids of a list of related records (`getInlineRelatedRecordsUidArray()`).
fn related_uids(list: &Value) -> Vec<String> {
    typo3_backend_utility::php::trim_explode(",", &to_string(list), true)
        .into_iter()
        .map(|item| item.split('|').next().unwrap_or_default().to_string())
        .collect()
}

/// `array_diff()` of uids, the keys are kept.
fn uids_without(uids: &[String], others: &[String]) -> Vec<(i64, String)> {
    uids.iter()
        .enumerate()
        .filter(|(_, uid)| !others.contains(uid))
        .map(|(index, uid)| (index as i64, uid.clone()))
        .collect()
}

/// `synchronizeLocalizeAction()`: localizes one child or all children of the default language
/// record, or synchronizes the children with it.
pub(crate) fn synchronize_localize_action(
    children: Children,
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let engine = FormEngine::new(&shell);
    let arguments = children.arguments(request, false);
    let dom_object_id = argument(&arguments, 0);
    let kind = arguments.get(&Key::Int(1)).cloned().unwrap_or(Value::Null);
    let parent_config = signed_parent_config(children, &shell, &arguments)?;
    let structure = engine.structure_from_string(&dom_object_id)?;
    let structure = add_ajax_configuration(structure, &parent_config);
    let first_pid = inline_first_pid_from_dom_object_id(&dom_object_id)
        .map(Value::from)
        .unwrap_or(Value::Null);
    let mut json = empty_json();
    let mut compiler_input = Array::new();
    compiler_input.insert("localize", Array::new());
    json.insert("compilerInput", compiler_input.clone());
    let mut items = Vec::new();
    let single = can_be_interpreted_as_integer(&kind);
    if !single && !["localize", "synchronize"].contains(&to_string(&kind).as_str()) {
        return Ok(children.json_response(&json_with_items(json, items)));
    }

    let (_, parent) = levels(&structure);
    let parent_table = string_of(&parent, "table");
    let parent_uid = level_value(&parent, "uid");
    let parent_field = string_of(&parent, "field");
    let mut processed_tca = engine.tca(&parent_table).unwrap_or_default();
    processed_tca.set_at(&["columns", &parent_field, "config"], parent_config);
    let mut extra = Array::new();
    extra.insert("processedTca", processed_tca);
    extra.insert("inlineFirstPid", first_pid);
    extra.insert("columnsToProcess", list([parent_field.as_str()]));
    extra.insert("inlineStructure", structure.clone());
    extra.insert("inlineCompileExistingChildren", false);
    let parent_data = engine.compile(CompilerInput {
        table: parent_table.clone(),
        vanilla_uid: Value::Int(to_int(&parent_uid)),
        command: "edit".into(),
        return_url: None,
        default_values: None,
        override_values: None,
        extra,
    })?;
    let parent_config = parent_data.array(&["processedTca", "columns", &parent_field, "config"]);
    let language_field = parent_data.string(&["processedTca", "ctrl", "languageField"]);
    let language = match parent_data.at(&["databaseRow", &language_field]) {
        Some(Value::Array(values)) => {
            Value::from(values.values().map(to_string).collect::<Vec<_>>().join(","))
        }
        Some(language) => language.clone(),
        None => Value::Null,
    };
    let mut command = Array::new();
    command.insert("field", parent_field.as_str());
    command.insert("language", language);
    if single {
        command.insert("ids", list([kind]));
    } else {
        command.insert("action", kind);
    }
    let parent_uid = to_string(&parent_uid);
    let mut commands = Array::new();
    commands.set_at(
        &[&parent_table, &parent_uid, "inlineLocalizeSynchronize"],
        command,
    );
    let new_list = crate::data_handler::with_data_handler(&shell, |data_handler| {
        data_handler
            .start(Array::new(), commands)
            .map_err(data_handler_error)?;
        data_handler.process_cmdmap().map_err(data_handler_error)?;
        Ok(data_handler
            .state
            .register_db_list
            .at(&[&parent_table, &parent_uid, &parent_field])
            .cloned()
            .unwrap_or(Value::Null))
    })?;
    let old_uids = related_uids(
        parent_data
            .at(&["databaseRow", &parent_field])
            .unwrap_or(&Value::Null),
    );
    let new_uids = related_uids(&new_list);
    crate::data_handler::print_log_error_messages(&shell)?;
    let messages = crate::data_handler::take_all_flash_messages(&shell, FLASH_MESSAGES)?;
    if !messages.is_empty() {
        let (messages, has_errors) = crate::data_handler::messages_json(&messages);
        json.insert("messages", messages);
        if has_errors {
            json.insert("hasErrors", true);
        }
    }
    let removed: Array = uids_without(&old_uids, &new_uids)
        .into_iter()
        .map(|(index, uid)| (Key::Int(index), Value::from(uid)))
        .collect();
    compiler_input.insert("delete", removed);
    let mut localized = Array::new();
    for (index, uid) in uids_without(&new_uids, &old_uids) {
        let mut data = compile_child(
            children,
            &engine,
            &parent_config,
            &structure,
            &parent_data
                .at(&["inlineFirstPid"])
                .cloned()
                .unwrap_or(Value::Null),
            to_int(&Value::from(uid.as_str())),
            parent_data.at(&["returnUrl"]).map(to_string),
        )?;
        data.set(
            &["inlineParentUid"],
            to_int(&Value::from(parent_uid.as_str())),
        );
        data.set(&["renderType"], children.render_type());
        merge_into_json(&engine, &mut json, &mut items, engine.render(&data)?)?;
        let selector = match children {
            Children::Records => string_of(&parent_config, "foreign_selector"),
            Children::Files => "uid_local".into(),
        };
        let first_value = |field: &str| match data.at(&["databaseRow", field]) {
            Some(Value::Array(values)) => values.get(&Key::Int(0)).cloned(),
            value => value.cloned(),
        };
        let mut entry = Array::new();
        entry.insert("uid", uid);
        entry.insert(
            "selectedValue",
            first_value(&selector).unwrap_or(Value::Null),
        );
        let origin_field = data.string(&["processedTca", "ctrl", "transOrigPointerField"]);
        if data.filled(&["databaseRow", &origin_field]) {
            let origin = match first_value(&origin_field).unwrap_or(Value::Null) {
                Value::Array(item) if item.get(&Key::from("uid")).is_some_and(Value::to_bool) => {
                    level_value(&item, "uid")
                }
                origin => origin,
            };
            entry.insert("remove", origin);
        }
        localized.insert(index, entry);
    }
    compiler_input.insert("localize", localized);
    json.insert("compilerInput", compiler_input);
    Ok(children.json_response(&json_with_items(json, items)))
}

/// `expandOrCollapseAction()`: the state in `uc['inlineView']`.
pub(crate) fn expand_or_collapse_action(
    children: Children,
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let engine = FormEngine::new(&shell);
    let arguments = children.arguments(request, false);
    let dom_object_id = argument(&arguments, 0);
    let expand = argument(&arguments, 1);
    let collapse = argument(&arguments, 2);
    let structure = engine.structure_from_string(&dom_object_id)?;
    let current_table = unstable_structure(&structure)?
        .get(&Key::from("table"))
        .map(to_string)
        .unwrap_or_default();
    let (top, _) = levels(&structure);
    let top_table = top
        .get(&Key::from("table"))
        .map(to_string)
        .unwrap_or_default();
    let top_uid = top.get(&Key::from("uid")).cloned().unwrap_or(Value::Null);
    if can_be_interpreted_as_integer(&top_uid) {
        let top_uid = to_string(&top_uid);
        let ctx = scope.auth();
        let mut user = scope.user.borrow_mut();
        let user = user.as_mut().expect("logged-in user");
        let mut state = match typo3_backend_utility::php::get(&user.uc, "inlineView")
            .filter(|value| value.to_bool())
            .map(|value| crate::shell::json_decode(&to_string(value)))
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
            user.uc
                .insert("inlineView", crate::shell::json(&Value::Array(state), 0));
            user.write_uc(&ctx)?;
        }
    }
    Ok(children.json_response(&Value::Array(Array::new())))
}
