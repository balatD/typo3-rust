//! `SiteInlineAjaxController`: new and opened inline rows of the site configuration form.

use typo3_backend_utility::php::can_be_interpreted_as_integer;
use typo3_frontend::Response;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::form_engine::FormEngine;
use crate::form_engine::data::CompilerInput;
use crate::form_engine::data::site::{SITE_GROUP, language_defaults};
use crate::form_engine::inline::{
    add_ajax_configuration, inline_first_pid_from_dom_object_id, unstable_structure,
};
use crate::form_engine::string_of;
use crate::form_inline_ajax::{
    argument, child_input, empty_json, json_with_items, level_value, levels, merge_into_json,
    signed_config,
};
use crate::php::{to_int, to_string};
use crate::shell::Shell;

const RENDER_TYPE: &str = "inlineRecordContainer";

fn ajax_arguments(request: &BackendRequest) -> Array {
    let key = Key::from("ajax");
    let arguments = request
        .body
        .as_ref()
        .and_then(|body| body.get(&key))
        .or_else(|| request.query.get(&key));
    match arguments {
        Some(Value::Array(arguments)) => arguments.clone(),
        _ => Array::new(),
    }
}

/// The signed configuration of the parent field, the structure of the row and the pid of new rows.
fn context(
    engine: &FormEngine<'_, '_, '_>,
    arguments: &Array,
) -> Result<(Array, Array, Value), Error> {
    let config = signed_config(
        engine.shell,
        arguments,
        "InlineContext",
        [1522771624, 1522771632, 1522771640],
    )?;
    if config.at(&["foreign_selector"]).is_some_and(Value::to_bool)
        && config
            .at(&["appearance", "useCombination"])
            .is_some_and(Value::to_bool)
    {
        return Err(Error::exception(
            "RuntimeException",
            1522493094,
            "useCombination not implemented in sites module",
        ));
    }
    let object_id = argument(arguments, 0);
    let structure = engine.structure_from_string(&object_id)?;
    let structure = add_ajax_configuration(structure, &config);
    let first_pid = inline_first_pid_from_dom_object_id(&object_id).map_or(Value::Null, |pid| {
        Value::Int(to_int(&Value::from(pid.as_str())))
    });
    Ok((config, structure, first_pid))
}

/// `newInlineChildAction()`.
pub(crate) fn new_inline_child_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let engine = FormEngine::for_sites(&shell)?;
    let arguments = ajax_arguments(request);
    let (parent_config, structure, first_pid) = context(&engine, &arguments)?;
    let mut child_child_uid = arguments
        .get(&Key::Int(1))
        .filter(|uid| can_be_interpreted_as_integer(uid))
        .map(to_int);
    let vanilla_uid = match unstable_structure(&structure)?.get(&Key::from("uid")) {
        Some(uid) if can_be_interpreted_as_integer(uid) => -to_int(uid).abs(),
        _ => to_int(&first_pid),
    };
    let table = string_of(&parent_config, "foreign_table");
    let mut row = Array::new();
    if table == "site_language" {
        if let Some(uid) = child_child_uid {
            let language = scope
                .instance
                .sites()
                .sites
                .values()
                .find_map(|site| site.languages.get(&uid));
            if let Some(language) = language {
                row = language_defaults(language);
                row.insert("languageId", language.language_id);
                if language.base.path != "/" {
                    row.insert(
                        "base",
                        format!("/{}/", language.locale.name().to_lowercase()),
                    );
                }
            } else if uid != 0 {
                return Err(Error::exception(
                    "RuntimeException",
                    1521783937,
                    "Referenced language not found",
                ));
            }
        } else {
            // the placeholder of new languages, saving replaces it with the next free id
            child_child_uid = Some(i64::MAX);
            row =
                crate::site_language_presets::details(&argument(&arguments, 2)).unwrap_or_default();
        }
    }
    let mut extra = child_input(&parent_config, &structure, &first_pid);
    extra.insert("databaseRow", row);
    if let Some(uid) = child_child_uid.filter(|uid| *uid != 0) {
        extra.insert("inlineChildChildUid", uid);
    }
    let mut data = engine.compile_group(
        CompilerInput {
            table,
            vanilla_uid: Value::Int(vanilla_uid),
            command: "new".into(),
            return_url: None,
            default_values: None,
            override_values: None,
            extra,
        },
        SITE_GROUP,
    )?;
    let (_, parent) = levels(&structure);
    data.set(&["inlineParentUid"], to_int(&level_value(&parent, "uid")));
    data.set(&["renderType"], RENDER_TYPE);
    let mut json = empty_json();
    json.set_at(
        &["compilerInput", "uid"],
        level_value(&data.array(&["databaseRow"]), "uid"),
    );
    json.set_at(
        &["compilerInput", "childChildUid"],
        child_child_uid.map_or(Value::Null, Value::Int),
    );
    let mut items = Vec::new();
    merge_into_json(&engine, &mut json, &mut items, engine.render(&data)?)?;
    Ok(crate::tree::json_response(&json_with_items(json, items)))
}

/// `openInlineChildAction()`.
pub(crate) fn open_inline_child_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let engine = FormEngine::for_sites(&shell)?;
    let (mut parent_config, structure, first_pid) = context(&engine, &ajax_arguments(request))?;
    parent_config.insert("renderFieldsOnly", true);
    let child = unstable_structure(&structure)?;
    let mut extra = child_input(&parent_config, &structure, &first_pid);
    extra.insert("isInlineAjaxOpeningContext", true);
    let mut data = engine.compile_group(
        CompilerInput {
            table: string_of(&child, "table"),
            vanilla_uid: Value::Int(child.get(&Key::from("uid")).map_or(0, to_int)),
            command: "edit".into(),
            return_url: parent_config
                .get(&Key::from("originalReturnUrl"))
                .filter(|url| !url.is_null())
                .map(to_string),
            default_values: None,
            override_values: None,
            extra,
        },
        SITE_GROUP,
    )?;
    let (_, parent) = levels(&structure);
    data.set(&["inlineParentUid"], to_int(&level_value(&parent, "uid")));
    data.set(&["renderType"], RENDER_TYPE);
    let mut json = empty_json();
    let mut items = Vec::new();
    merge_into_json(&engine, &mut json, &mut items, engine.render(&data)?)?;
    Ok(crate::tree::json_response(&json_with_items(json, items)))
}
