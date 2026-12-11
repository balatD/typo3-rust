//! `ContextualRecordEditController` of `typo3/cms-backend` (route `record_edit_contextual`): the
//! edit form of one record in the contextual sidebar of the Page module, saving through the
//! DataHandler with POST-redirect-GET to itself.

use typo3_fluid_typo3::messaging::{FlashMessage, Severity};
use typo3_frontend::Response;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::edit_document::{FormAction, add_assets, lock_record, sanitize_local_url};
use crate::form_engine::data::CompilerInput;
use crate::form_engine::{FormEngine, exception};
use crate::php::{htmlspecialchars, key_string, to_int, to_string};
use crate::shell::Shell;
use crate::template::ModuleTemplate;

/// `ContextualRecordEditController::mainAction()`.
pub(crate) fn main_action(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    if scope
        .user
        .borrow()
        .as_ref()
        .is_some_and(|user| user.workspace > 0)
    {
        return Err(Error::unsupported("editing records in a workspace"));
    }
    if request.server.method == "POST" {
        persist_action(&shell, request)
    } else {
        render_action(&shell, request)
    }
}

/// `parseAndValidateEditConf()`: the first record of the `edit` parameter the user may edit.
fn edit_conf(shell: &Shell<'_, '_>, request: &BackendRequest) -> Result<(String, i64), Error> {
    let edit = match request.query.get(&Key::from("edit")) {
        None | Some(Value::Null) => Array::new(),
        Some(Value::Array(edit)) => edit.clone(),
        Some(_) => {
            return Err(Error::exception(
                "InvalidArgumentException",
                1772580316,
                "Invalid edit configuration",
            ));
        }
    };
    for (table, conf) in edit.iter() {
        let table = key_string(table);
        let Value::Array(conf) = conf else {
            continue;
        };
        if !shell.scope.instance.tca.has(&table) {
            continue;
        }
        let allowed = shell
            .scope
            .user
            .borrow()
            .as_ref()
            .is_some_and(|user| user.check("tables_modify", &table));
        if !allowed {
            continue;
        }
        for (uid, command) in conf.iter() {
            if !matches!(command, Value::String(s) if s == b"edit") {
                continue;
            }
            let uid = to_int(&Value::from(key_string(uid)));
            if uid > 0 {
                return Ok((table, uid));
            }
        }
    }
    Err(Error::exception(
        "InvalidArgumentException",
        1772580317,
        "ContextualRecordEditController requires exactly one existing record to edit",
    ))
}

/// `resolveOverlayUid()` in the live workspace.
fn resolve_overlay_uid(shell: &Shell<'_, '_>, table: &str, uid: i64) -> Result<i64, Error> {
    let utility = shell.utility();
    let schema = utility.schema(table).expect("table schema");
    let fields = if schema.is_workspace_aware() {
        "uid,pid,t3ver_oid"
    } else {
        "uid,pid"
    };
    Ok(typo3_backend_utility::record::get_record(
        &utility,
        table,
        &Value::Int(uid),
        fields,
        "",
        true,
    )?
    .and_then(|record| record.get(&Key::from("uid")).map(to_int))
    .unwrap_or(uid))
}

/// `redirectToSelf()`.
fn redirect_to_self(
    shell: &Shell<'_, '_>,
    request: &BackendRequest,
    additional: Array,
) -> Result<Response, Error> {
    let mut parameters = request.query.clone();
    for (key, value) in additional.iter() {
        parameters.insert(key.clone(), value.clone());
    }
    let url = shell.uri("record_edit_contextual", &parameters)?;
    Ok(Response::redirect(&url, 302, &[]))
}

fn persist_action(shell: &Shell<'_, '_>, request: &BackendRequest) -> Result<Response, Error> {
    let (table, uid) = edit_conf(shell, request)?;
    let uid = resolve_overlay_uid(shell, &table, uid)?;
    let action = FormAction::from_request(request);
    if action.should_handle_document_closing() {
        return redirect_to_self(shell, request, [("closed", "1")].into_iter().collect());
    }
    let mut saved = false;
    if action.should_process_data() {
        saved = process_data(shell, request, &table, uid)?;
        if saved && action.should_close_after_save() {
            return redirect_to_self(
                shell,
                request,
                [("closed", "1"), ("justSaved", "1")].into_iter().collect(),
            );
        }
    }
    let mut flags = Array::new();
    flags.set_at(&["edit", &table, &uid.to_string()], "edit");
    if saved {
        flags.insert("justSaved", "1");
        enqueue_save_notification(shell, &table, uid)?;
    }
    redirect_to_self(shell, request, flags)
}

/// `processData()`: whether the record was saved without errors.
fn process_data(
    shell: &Shell<'_, '_>,
    request: &BackendRequest,
    table: &str,
    uid: i64,
) -> Result<bool, Error> {
    let body = request.body.clone().unwrap_or_default();
    let array_parameter = |name: &str| -> Result<Array, Error> {
        match body.get(&Key::from(name)) {
            None | Some(Value::Null) => Ok(Array::new()),
            Some(Value::Array(array)) => Ok(array.clone()),
            Some(_) => Err(Error::unsupported(format!(
                "a \"{name}\" parameter that is not an array (TypeError)"
            ))),
        }
    };
    let data_map = array_parameter("data")?;
    let command_map = array_parameter("cmd")?;
    let control = array_parameter("control")?;
    crate::data_handler::with_data_handler(shell, |data_handler| {
        data_handler.set_control(control);
        data_handler
            .start(data_map.clone(), command_map)
            .map_err(crate::data_handler::data_handler_error)?;
        if let Some(Value::Array(mirror)) = body.get(&Key::from("mirror")) {
            data_handler.set_mirror(mirror);
        }
        data_handler
            .process_datamap()
            .map_err(crate::data_handler::data_handler_error)?;
        data_handler
            .process_cmdmap()
            .map_err(crate::data_handler::data_handler_error)
    })?;
    let erroneous = crate::data_handler::print_log_error_messages(shell)?;
    Ok(!erroneous.contains(&format!("{table}.{uid}"))
        && data_map
            .at(&[table, &uid.to_string()])
            .is_some_and(|value| !value.is_null()))
}

/// `enqueueSaveNotification()`.
fn enqueue_save_notification(shell: &Shell<'_, '_>, table: &str, uid: i64) -> Result<(), Error> {
    let utility = shell.utility();
    let schema = utility.schema(table).expect("table schema");
    let fields = schema.all_label_field_names();
    let mut row: Array = [("uid", Value::Int(uid))].into_iter().collect();
    if !fields.is_empty()
        && let Some(record) = typo3_backend_utility::record::get_record(
            &utility,
            table,
            &Value::Int(uid),
            &fields.join(","),
            "",
            true,
        )?
    {
        row = typo3_php::array::array_merge(&[&row, &record]);
    }
    let title =
        typo3_backend_utility::record::get_record_title(&utility, table, &row, false, false)?;
    let length = to_int(
        &shell
            .uc()
            .get(&Key::from("titleLen"))
            .cloned()
            .unwrap_or(Value::Null),
    );
    let title = typo3_backend_utility::php::fixed_lgd_cs(&title, length);
    let language = shell.language();
    let arguments: Array = [Value::from(title)].into_iter().collect();
    let message = language
        .translate(
            "notification.record_saved.message",
            "backend.alt_doc",
            &arguments,
            None,
        )
        .map_err(crate::controller::localization_error)?
        .unwrap_or_default();
    let label = language
        .translate(
            "notification.record_saved.title.singular",
            "backend.alt_doc",
            &Array::new(),
            None,
        )
        .map_err(crate::controller::localization_error)?
        .unwrap_or_default();
    crate::data_handler::enqueue_in_session(
        shell,
        crate::template::NOTIFICATION_QUEUE,
        FlashMessage {
            message,
            title: label,
            severity: Severity::Ok,
            store_in_session: true,
        },
    )
}

/// `getInfobox()` of this controller.
fn infobox(
    engine: &FormEngine<'_, '_, '_>,
    message: &str,
    title: Option<&str>,
) -> Result<String, Error> {
    let title = title
        .filter(|title| !title.is_empty() && *title != "0")
        .map(|title| {
            format!(
                "<div class=\"callout-title\">{}</div>",
                htmlspecialchars(title)
            )
        })
        .unwrap_or_default();
    Ok(format!(
        "\n            <div class=\"callout callout-danger\">\n                <div class=\"callout-icon\">\n                    <span class=\"icon-emphasized\">\n                        {}\n                    </span>\n                </div>\n                <div class=\"callout-content\">\n                    {title}\n                    <div class=\"callout-body\">\n                        {}\n                    </div>\n                </div>\n            </div>",
        engine.icon_html("actions-close")?,
        htmlspecialchars(message)
    ))
}

fn render_action(shell: &Shell<'_, '_>, request: &BackendRequest) -> Result<Response, Error> {
    let scope = shell.scope;
    let mut view = ModuleTemplate::new(shell, "record_edit_contextual")?;
    view.ui_block = true;
    view.shared_icons = true;
    let (table, uid) = edit_conf(shell, request)?;
    let uid = resolve_overlay_uid(shell, &table, uid)?;
    let return_url = sanitize_local_url(
        scope,
        request,
        &request
            .query
            .get(&Key::from("returnUrl"))
            .map(to_string)
            .unwrap_or_default(),
    )?;
    let override_values = match request.query.get(&Key::from("overrideVals")) {
        Some(Value::Array(values)) => match values.get(&Key::from(table.as_str())) {
            Some(Value::Array(values)) => Some(values.clone()),
            _ => None,
        },
        _ => None,
    };
    let columns_only: Vec<String> = match request.query.get(&Key::from("columnsOnly")) {
        Some(Value::Array(columns)) if !columns.is_empty() => {
            match columns.get(&Key::from(table.as_str())) {
                Some(Value::Array(fields)) => fields.values().map(to_string).collect(),
                Some(fields) => {
                    typo3_backend_utility::php::trim_explode(",", &to_string(fields), true)
                }
                None => Vec::new(),
            }
        }
        _ => Vec::new(),
    };
    let module = match request.query.get(&Key::from("module")).map(to_string) {
        Some(identifier) if !identifier.is_empty() => {
            let user = scope.user.borrow();
            let user = user.as_ref().expect("backend user");
            let module_user = shell.module_user(user)?;
            shell
                .modules()
                .access_granted(&identifier, &module_user)
                .then(|| scope.backend.modules.module(&identifier))
                .flatten()
                .map(|module| module.identifier.clone())
        }
        _ => None,
    };
    if let Some(module) = &module {
        view.module_name = module.clone();
    }
    let mut parameters = request.query.clone();
    let mut edit = Array::new();
    edit.set_at(&[&table, &uid.to_string()], "edit");
    parameters.insert("edit", Value::Array(edit.clone()));
    parameters.insert("returnUrl", return_url.as_str());
    let current_editing_url = shell.uri("record_edit_contextual", &parameters)?;
    let engine = FormEngine::new(shell);
    // compileForm()
    let compiled = (|| -> Result<(String, crate::form_engine::render::NodeResult), Error> {
        let mut form_data = engine.compile(CompilerInput {
            table: table.clone(),
            vanilla_uid: Value::Int(uid),
            command: "edit".into(),
            return_url: Some(current_editing_url.clone()),
            default_values: None,
            override_values,
            extra: Array::new(),
        })?;
        let row_uid = form_data
            .at(&["databaseRow", "uid"])
            .cloned()
            .unwrap_or(Value::Null);
        if let Some(message) = typo3_backend_utility::record::is_record_locked(
            &shell.utility(),
            &table,
            to_int(&row_uid),
        )? {
            view.add_flash_message(&message, "", Severity::Warning, true);
        }
        let pid = form_data
            .at(&["databaseRow", "pid"])
            .filter(|v| !v.is_null())
            .map(to_int)
            .unwrap_or(0);
        lock_record(
            shell,
            &table,
            &row_uid,
            if table == "tt_content" { pid } else { 0 },
        )?;
        if !columns_only.is_empty() {
            if columns_only.iter().any(|field| {
                engine
                    .tca(&table)
                    .and_then(|tca| tca.at(&["columns", field, "config", "type"]).map(to_string))
                    .as_deref()
                    == Some("slug")
            }) {
                return Err(Error::unsupported(
                    "slug fields in columnsOnly (hidden generator fields)",
                ));
            }
            form_data.set(&["fieldListToRender"], columns_only.join(","));
        }
        form_data.set(&["renderType"], "formWrapContainer");
        let title = form_data.string(&["recordTitle"]);
        let result = engine.render(&form_data)?;
        Ok((title, result))
    })();
    let mut record_title = None;
    let body = match compiled {
        Ok((title, result)) => {
            record_title = Some(title);
            add_assets(shell, std::slice::from_ref(&result))?;
            format!(
                "\n                <form action=\"{}\" method=\"post\" enctype=\"multipart/form-data\" name=\"editform\" id=\"ContextualRecordEditController\">\n                    {}\n                    <input type=\"hidden\" name=\"returnUrl\" value=\"{}\" />\n                    <input type=\"hidden\" name=\"closeDoc\" value=\"0\" />\n                    \n                </form>",
                htmlspecialchars(&current_editing_url),
                result.html,
                htmlspecialchars(&return_url)
            )
        }
        Err(Error::Exception { class, .. }) if class == exception::NO_FIELDS_TO_RENDER => {
            view.ui_block = false;
            infobox(
                &engine,
                &shell.sl("LLL:EXT:backend/Resources/Private/Language/locallang_alt_doc.xlf:noFieldsEditForm.message")?,
                Some(&shell.sl("LLL:EXT:backend/Resources/Private/Language/locallang_alt_doc.xlf:noFieldsEditForm")?),
            )?
        }
        Err(error) if crate::form_engine::is_access_denied(&error) => {
            view.ui_block = false;
            let Error::Exception { message, .. } = &error else {
                return Err(error);
            };
            infobox(
                &engine,
                message,
                Some(&shell.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.noEditPermission")?),
            )?
        }
        Err(Error::Exception { class, message, .. })
            if class == exception::DATABASE_RECORD
                || class
                    == "TYPO3\\CMS\\Backend\\Form\\Exception\\DatabaseRecordWorkspaceDeletePlaceholderException" =>
        {
            view.ui_block = false;
            infobox(&engine, &message, None)?
        }
        Err(error) => return Err(error),
    };
    let mut title = record_title.unwrap_or_default();
    if title.trim().is_empty() {
        title = format!("[{}]", shell.sl("core.core:labels.no_title")?);
    }
    let title = typo3_backend_utility::record::crop_to_title_length(&shell.utility(), &title, 0);
    let mut options = Array::new();
    if request
        .query
        .get(&Key::from("justSaved"))
        .is_some_and(Value::to_bool)
    {
        options.insert("justSaved", true);
        options.insert("savedRecordTitle", title.as_str());
    }
    if request
        .query
        .get(&Key::from("closed"))
        .is_some_and(Value::to_bool)
    {
        options.insert("closed", true);
    }
    {
        let mut renderer = shell.renderer.borrow_mut();
        let mut instruction = typo3_page_renderer::JavaScriptModuleInstruction::create(
            "@typo3/backend/contextual-record-edit.js",
            None,
        );
        instruction.instance(vec![Value::Array(options)]);
        renderer
            .add_java_script_module_instruction(instruction)
            .map_err(crate::page::page_renderer_error)?;
        for module in [
            "@typo3/backend/context-menu.js",
            "@typo3/backend/localization.js",
        ] {
            renderer
                .load_java_script_module(module)
                .map_err(crate::page::page_renderer_error)?;
        }
    }
    let mut full_edit: Array = [
        ("edit", Value::Array(edit)),
        ("returnUrl", Value::from(return_url.as_str())),
    ]
    .into_iter()
    .collect();
    if let Some(module) = &module {
        full_edit.insert("module", module.as_str());
    }
    let mut variables = Array::new();
    variables.insert("bodyHtml", body);
    variables.insert("recordTitle", title);
    variables.insert("fullEditUrl", shell.uri("record_edit", &full_edit)?);
    view.render_response(Some("Form/ContextualRecordEdit"), None, variables)
}
