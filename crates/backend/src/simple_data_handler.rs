//! `SimpleDataHandlerController` (`tce_db` with redirect, `record_process` for AJAX) with its
//! clipboard commands, and `RecordListController::toggleRecordVisibilityAction()`
//! (`record_toggle_visibility`): the data and command maps of small forms, links, drag & drop and
//! the page tree, sent to the DataHandler.

use typo3_frontend::Response;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::clipboard::Clipboard;
use crate::data_handler::{
    FLASH_MESSAGES, data_handler_error, messages_json, print_log_error_messages, set_update_signal,
    take_all_flash_messages, with_data_handler,
};
use crate::php::{to_int, to_string};
use crate::shell::Shell;

/// `$parsedBody[$name] ?? $queryParams[$name]`.
pub(crate) fn parameter(request: &BackendRequest, name: &str) -> Option<Value> {
    request
        .body
        .as_ref()
        .and_then(|body| body.get(&Key::from(name)))
        .filter(|value| !value.is_null())
        .or_else(|| {
            request
                .query
                .get(&Key::from(name))
                .filter(|value| !value.is_null())
        })
        .cloned()
}

/// PHP's `(array)` cast.
pub(crate) fn to_array(value: Option<Value>) -> Array {
    match value {
        Some(Value::Array(array)) => array,
        None | Some(Value::Null) => Array::new(),
        Some(other) => [other].into_iter().collect(),
    }
}

/// The request variables of `init()`.
struct Controller {
    flags: Array,
    data: Array,
    cmd: Array,
    mirror: Array,
    cache_cmd: String,
    clipboard_command: Array,
    redirect: String,
}

impl Controller {
    /// `init()`.
    fn init(request: &BackendRequest, environment: &typo3_core::Environment) -> Self {
        Self {
            flags: to_array(parameter(request, "flags")),
            data: to_array(parameter(request, "data")),
            cmd: to_array(parameter(request, "cmd")),
            mirror: to_array(parameter(request, "mirror")),
            cache_cmd: parameter(request, "cacheCmd")
                .map(|value| to_string(&value))
                .unwrap_or_default(),
            clipboard_command: to_array(parameter(request, "CB")),
            redirect: sanitize_local_url(
                &parameter(request, "redirect")
                    .map(|value| to_string(&value))
                    .unwrap_or_default(),
                request,
                environment,
            ),
        }
    }

    fn clipboard_value(&self, name: &str) -> Option<&Value> {
        self.clipboard_command.get(&Key::from(name))
    }

    /// `initializeClipboard()`: pasting and deleting the elements of the clipboard.
    fn initialize_clipboard(&mut self, shell: &Shell<'_, '_>) -> Result<(), Error> {
        if self.clipboard_command.is_empty() {
            return Ok(());
        }
        let mut clipboard = Clipboard::initialize(shell)?;
        let pad = self
            .clipboard_value("pad")
            .map(to_string)
            .unwrap_or_default();
        if self.clipboard_value("paste").is_some_and(Value::to_bool) {
            clipboard.set_current_pad(&pad);
            self.set_paste_cmd(shell, &mut clipboard)?;
        }
        if self.clipboard_value("delete").is_some_and(Value::to_bool) {
            clipboard.set_current_pad(&pad);
            self.set_delete_cmd(shell, &mut clipboard)?;
        }
        Ok(())
    }

    /// `setPasteCmd()`.
    fn set_paste_cmd(
        &mut self,
        shell: &Shell<'_, '_>,
        clipboard: &mut Clipboard,
    ) -> Result<(), Error> {
        let reference = self
            .clipboard_value("paste")
            .map(to_string)
            .unwrap_or_default();
        let mut parts = reference.splitn(2, '|');
        let paste_table = parts.next().unwrap_or_default().to_string();
        let Some(paste_uid) = parts.next() else {
            return Err(Error::engine("Undefined array key 1"));
        };
        let paste_uid = to_int(&Value::from(paste_uid));
        let empty_table = paste_table.is_empty() || paste_table == "0";
        if empty_table && paste_uid < 0 {
            return Ok(());
        }
        let mut elements = clipboard.el_from_table(&paste_table);
        elements.reverse();
        let mode = if clipboard.current_mode() == "copy" {
            "copy"
        } else {
            "move"
        };
        let update = match self.clipboard_value("update") {
            Some(Value::Array(update)) => Some(update.clone()),
            _ => None,
        };
        for (key, _) in elements {
            let mut parts = key.splitn(2, '|');
            let table = parts.next().unwrap_or_default().to_string();
            let uid = parts.next().unwrap_or_default().to_string();
            if !matches!(
                self.cmd.get(&Key::from(table.as_str())),
                Some(Value::Array(_))
            ) {
                self.cmd.insert(table.as_str(), Array::new());
            }
            let value = match &update {
                Some(update) => Value::Array(
                    [
                        ("action", Value::from("paste")),
                        ("target", Value::Int(paste_uid)),
                        ("update", Value::Array(update.clone())),
                    ]
                    .into_iter()
                    .collect(),
                ),
                None => Value::Int(paste_uid),
            };
            set_command(&mut self.cmd, &table, &uid, mode, value);
            if mode == "move" {
                clipboard.remove_element(&key);
            }
        }
        clipboard.end_clipboard(shell)
    }

    /// `setDeleteCmd()`.
    fn set_delete_cmd(
        &mut self,
        shell: &Shell<'_, '_>,
        clipboard: &mut Clipboard,
    ) -> Result<(), Error> {
        for (key, _) in clipboard.el_from_table("") {
            let mut parts = key.splitn(2, '|');
            let table = parts.next().unwrap_or_default().to_string();
            let uid = parts.next().unwrap_or_default().to_string();
            if !matches!(
                self.cmd.get(&Key::from(table.as_str())),
                Some(Value::Array(_))
            ) {
                self.cmd.insert(table.as_str(), Array::new());
            }
            set_command(&mut self.cmd, &table, &uid, "delete", Value::Int(1));
            clipboard.remove_element(&key);
        }
        clipboard.end_clipboard(shell)
    }

    /// `processRequest()`.
    fn process_request(&mut self, shell: &Shell<'_, '_>) -> Result<(), Error> {
        let cache_cmd = std::mem::take(&mut self.cache_cmd);
        let data = std::mem::take(&mut self.data);
        let cmd = std::mem::take(&mut self.cmd);
        let reverse_order = self
            .flags
            .get(&Key::from("reverseOrder"))
            .is_some_and(Value::to_bool);
        let mirror = std::mem::take(&mut self.mirror);
        let page_tree_needs_refresh = with_data_handler(shell, |data_handler| {
            if reverse_order {
                data_handler.state.reverse_order = true;
            }
            data_handler.start(data, cmd).map_err(data_handler_error)?;
            if !mirror.is_empty() {
                data_handler.set_mirror(&mirror);
            }
            data_handler.process_datamap().map_err(data_handler_error)?;
            data_handler.process_cmdmap().map_err(data_handler_error)?;
            if !cache_cmd.is_empty() && cache_cmd != "0" {
                data_handler
                    .clear_cache_cmd(&cache_cmd)
                    .map_err(data_handler_error)?;
            }
            Ok(data_handler.state.pagetree_needs_refresh)
        })?;
        if page_tree_needs_refresh {
            set_update_signal(shell, "updatePageTree", Value::from(""))?;
        }
        Ok(())
    }
}

/// `$this->cmd[$table][$uid][$command] = $value`.
fn set_command(cmd: &mut Array, table: &str, uid: &str, command: &str, value: Value) {
    let mut records = match cmd.get(&Key::from(table)) {
        Some(Value::Array(records)) => records.clone(),
        _ => Array::new(),
    };
    let uid_key = Key::from(uid);
    let mut commands = match records.get(&uid_key) {
        Some(Value::Array(commands)) => commands.clone(),
        _ => Array::new(),
    };
    commands.insert(command, value);
    records.insert(uid_key, Value::Array(commands));
    cmd.insert(table, Value::Array(records));
}

/// `mainAction()`: processes the request and redirects to `redirect`.
pub(crate) fn main_action(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let mut controller = Controller::init(request, &scope.instance.environment);
    controller.initialize_clipboard(&shell)?;
    controller.process_request(&shell)?;
    print_log_error_messages(&shell)?;
    if !controller.redirect.is_empty() {
        return Ok(Response::redirect(
            &location_header_url(&controller.redirect, request),
            303,
            &[],
        ));
    }
    Ok(Response::html("", 200, &[]))
}

/// `processAjaxRequest()`: processes the request and answers with the messages of the
/// DataHandler.
pub(crate) fn process_ajax_request(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let mut controller = Controller::init(request, &scope.instance.environment);
    controller.initialize_clipboard(&shell)?;
    controller.process_request(&shell)?;
    print_log_error_messages(&shell)?;
    let messages = take_all_flash_messages(&shell, FLASH_MESSAGES)?;
    let (messages, has_errors) = messages_json(&messages);
    let content: Array = [
        ("redirect", Value::from(controller.redirect.as_str())),
        ("messages", messages),
        ("hasErrors", Value::Bool(has_errors)),
    ]
    .into_iter()
    .collect();
    Ok(crate::tree::json_response(&Value::Array(content)))
}

/// `RecordListController::toggleRecordVisibilityAction()`.
pub(crate) fn toggle_record_visibility_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let response = match toggle_record_visibility(&shell, request) {
        Ok(response) => response,
        Err(Error::Unsupported(what)) => return Err(Error::Unsupported(what)),
        Err(error) => {
            let message = match &error {
                Error::Exception { message, .. } | Error::Status { message, .. } => message.clone(),
                Error::Engine(message) => message.clone(),
                Error::Unsupported(_) => unreachable!(),
            };
            let entry: Array = [
                ("title", Value::from("An exception occurred")),
                ("message", Value::from(message)),
                ("severity", Value::Int(2)),
            ]
            .into_iter()
            .collect();
            [
                (
                    "messages",
                    Value::Array([Value::Array(entry)].into_iter().collect()),
                ),
                ("hasErrors", Value::Bool(true)),
            ]
            .into_iter()
            .collect()
        }
    };
    let status = if response
        .get(&Key::from("hasErrors"))
        .is_some_and(Value::to_bool)
    {
        400
    } else {
        200
    };
    Ok(crate::controller::json_response(
        &crate::shell::json(&Value::Array(response), crate::tree::JSON_RESPONSE_FLAGS),
        status,
    ))
}

fn bad_request(code: i64, message: String) -> Error {
    Error::exception(
        "TYPO3\\CMS\\Core\\Http\\Error\\BadRequestException",
        code,
        message,
    )
}

/// The `try` block of `toggleRecordVisibilityAction()`.
fn toggle_record_visibility(
    shell: &Shell<'_, '_>,
    request: &BackendRequest,
) -> Result<Array, Error> {
    let body_value = |name: &str| {
        request
            .body
            .as_ref()
            .and_then(|body| body.get(&Key::from(name)))
            .filter(|value| !value.is_null())
            .cloned()
    };
    let (Some(table), Some(uid), Some(action)) =
        (body_value("table"), body_value("uid"), body_value("action"))
    else {
        return Err(bad_request(
            1729161415,
            "Any of the mandatory argument \"table\", \"uid\", \"action\" is missing".into(),
        ));
    };
    let action = to_string(&action);
    if action != "show" && action != "hide" {
        return Err(bad_request(
            1729161479,
            format!(
                "Passed \"action\" value must be either \"show\" or \"hide\", \"{action}\" given"
            ),
        ));
    }
    let table = to_string(&table);
    let utility = shell.utility();
    let Some(schema) = utility.schema(&table) else {
        return Err(bad_request(
            1738593519,
            format!("Cannot execute action for non-existent table \"{table}\""),
        ));
    };
    let Some(hidden_field) = schema.disabled_field() else {
        return Err(Error::exception(
            "InvalidArgumentException",
            1729166628,
            format!("TCA table \"{table}\" does not support record visibility"),
        ));
    };
    let may_modify = shell
        .scope
        .user
        .borrow()
        .as_ref()
        .is_some_and(|user| user.check("tables_modify", &table));
    if !may_modify {
        return Err(bad_request(
            1739376254,
            format!("User has no modify access to table \"{table}\""),
        ));
    }
    let uid_text = to_string(&uid);
    let Some(record) =
        typo3_backend_utility::record::get_record(&utility, &table, &uid, "uid,pid", "", true)?
    else {
        return Err(bad_request(
            1739376253,
            format!(
                "A record with uid {} was not found",
                to_int(&Value::from(uid_text.as_str()))
            ),
        ));
    };
    let field = |name: &str| record.get(&Key::from(name)).map(to_int).unwrap_or(0);
    let pid = if table == "pages" {
        field("uid")
    } else {
        field("pid")
    };
    if pid != 0 || !schema.ignores_root_level_restriction() {
        let clause = utility.page_perms_clause(1);
        if typo3_backend_utility::record::read_page_access(&utility, pid, &clause)?.is_none() {
            return Err(bad_request(
                1739376255,
                format!(
                    "User has no access to record with uid {}",
                    to_int(&Value::from(uid_text.as_str()))
                ),
            ));
        }
    }
    drop(utility);
    let mut fields = Array::new();
    fields.insert(
        hidden_field.as_str(),
        Value::Int(if action == "show" { 0 } else { 1 }),
    );
    let mut records = Array::new();
    records.insert(Key::from(uid_text.as_str()), Value::Array(fields));
    let mut data_map = Array::new();
    data_map.insert(table.as_str(), Value::Array(records));
    let page_tree_needs_refresh = with_data_handler(shell, |data_handler| {
        data_handler
            .start(data_map, Array::new())
            .map_err(data_handler_error)?;
        data_handler.process_datamap().map_err(data_handler_error)?;
        Ok(data_handler.state.pagetree_needs_refresh)
    })?;
    print_log_error_messages(shell)?;
    let mut response: Array = [
        ("messages", Value::Array(Array::new())),
        ("hasErrors", Value::Bool(false)),
        ("pageTreeNeedsRefresh", Value::Bool(page_tree_needs_refresh)),
    ]
    .into_iter()
    .collect();
    let mut select = vec!["uid", "pid", hidden_field.as_str()];
    if table == "pages" {
        select.extend([
            "module",
            "extendToSubpages",
            "nav_hide",
            "doktype",
            "shortcut",
            "shortcut_mode",
            "mount_pid",
            "is_siteroot",
        ]);
    }
    let utility = shell.utility();
    let row = typo3_backend_utility::record::get_record_wsol(
        &utility,
        &table,
        to_int(&Value::from(uid_text.as_str())),
        &select.join(","),
    )?;
    if let Some(row) = row {
        let icon = shell
            .scope
            .backend
            .icon_factory
            .get_icon_for_record(&table, &row, typo3_fluid_typo3::icon::IconSize::Small)
            .and_then(|icon| icon.render(None))
            .map_err(crate::view::fluid_error)?;
        response.insert("icon", icon);
        let hidden = row
            .get(&Key::from(hidden_field.as_str()))
            .map(to_int)
            .unwrap_or(0);
        response.insert("isVisible", Value::Bool(hidden == 0));
    }
    let messages = take_all_flash_messages(shell, FLASH_MESSAGES)?;
    let (messages, has_errors) = messages_json(&messages);
    response.insert("messages", messages);
    if has_errors {
        response.insert("hasErrors", Value::Bool(true));
    }
    Ok(response)
}

/// `RecordListController::deleteRecords()`: deletes the records selected in a table of the
/// List module.
pub(crate) fn delete_records(
    shell: &Shell<'_, '_>,
    request: &BackendRequest,
    clipboard: &Clipboard,
) -> Result<(), Error> {
    let body = request.body.clone().unwrap_or_default();
    let selected = to_array(body.get(&Key::from("CBC")).cloned());
    let cmd_table = body
        .get(&Key::from("cmd_table"))
        .map(to_string)
        .unwrap_or_default();
    let items = clipboard.clean_up_cbc(&selected, &cmd_table, true);
    if items.is_empty() {
        return Ok(());
    }
    let mut cmd = Array::new();
    for (reference, _) in items.iter() {
        let reference = crate::php::key_string(reference);
        let mut parts = reference.split('|');
        let table = parts.next().unwrap_or_default().to_string();
        let Some(uid) = parts.next() else {
            return Err(Error::engine("Undefined array key 1"));
        };
        set_command(&mut cmd, &table, uid, "delete", Value::Int(1));
    }
    let has_pages = cmd.get(&Key::from("pages")).is_some();
    with_data_handler(shell, |data_handler| {
        data_handler
            .start(Array::new(), cmd)
            .map_err(data_handler_error)?;
        data_handler.process_cmdmap().map_err(data_handler_error)
    })?;
    if has_pages {
        set_update_signal(shell, "updatePageTree", Value::from(""))?;
    }
    print_log_error_messages(shell)?;
    Ok(())
}

/// `GeneralUtility::sanitizeLocalUrl()`: the URL if it stays on this TYPO3 installation, ""
/// otherwise.
pub(crate) fn sanitize_local_url(
    url: &str,
    request: &BackendRequest,
    environment: &typo3_core::Environment,
) -> String {
    if url.is_empty() || url == "0" {
        return String::new();
    }
    let valid = |c: char| c.is_ascii_alphanumeric() || "%:/?#[]@!$&'()*+,;=-._~".contains(c);
    if !url.chars().all(valid) {
        return String::new();
    }
    let decoded =
        String::from_utf8_lossy(&typo3_routing::php::rawurldecode(url.as_bytes())).into_owned();
    if decoded != decoded.trim_start_matches([' ', '\t', '\u{b}']) {
        return String::new();
    }
    let params = &request.normalized_params;
    let local = |candidate: &str| {
        is_local_url(
            candidate,
            &params.site_url,
            &params.site_path,
            &params.script_name,
            environment,
        )
    };
    if local(&decoded) && local(url) {
        url.to_string()
    } else {
        String::new()
    }
}

/// `GeneralUtility::isLocalUrl()`.
fn is_local_url(
    url: &str,
    site_url: &str,
    site_path: &str,
    script_name: &str,
    environment: &typo3_core::Environment,
) -> bool {
    let Some(parsed) = typo3_site::uri::parse_url(url) else {
        return false;
    };
    if is_valid_url(url) {
        let Some(site) = typo3_site::uri::parse_url(site_url) else {
            return false;
        };
        return match (&site.scheme, &site.host, &parsed.host) {
            (Some(site_scheme), Some(site_host), Some(host)) => {
                parsed.user.is_none()
                    && parsed.pass.is_none()
                    && parsed
                        .scheme
                        .as_deref()
                        .is_some_and(|scheme| scheme.eq_ignore_ascii_case(site_scheme))
                    && host.eq_ignore_ascii_case(site_host)
                    && parsed.port == site.port
                    && parsed.path.as_deref().unwrap_or("").starts_with(site_path)
            }
            _ => false,
        };
    }
    let browser_url: String = url
        .trim_start_matches(|c: char| c <= ' ')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect();
    if browser_url
        .chars()
        .take_while(|c| *c == '/' || *c == '\\')
        .count()
        > 1
    {
        return false;
    }
    if typo3_core::path::is_absolute_path(url)
        && typo3_core::path::is_allowed_abs_path(environment, url)
    {
        return true;
    }
    if url.starts_with('/') {
        return resolve_back_path(url).starts_with(site_path);
    }
    let script_directory = match script_name.rfind('/') {
        Some(0) => "/".to_string(),
        Some(position) => script_name[..position].to_string(),
        None => ".".to_string(),
    };
    parsed.scheme.as_deref().unwrap_or("").is_empty()
        && !url.contains(['*', ':', '|', '"', '<', '>'])
        && !url.contains("\\\\")
        && resolve_back_path(&format!("{script_directory}/{url}")).starts_with(site_path)
}

/// `GeneralUtility::isValidUrl()` for the URLs a redirect can carry: a scheme and a host of
/// ASCII letters, digits, dots and dashes.
fn is_valid_url(url: &str) -> bool {
    let Some(parsed) = typo3_site::uri::parse_url(url) else {
        return false;
    };
    let Some(scheme) = parsed.scheme.as_deref() else {
        return false;
    };
    if !url.starts_with(&format!("{scheme}://")) {
        return false;
    }
    parsed.host.as_deref().is_some_and(|host| {
        !host.is_empty()
            && host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
    })
}

/// `GeneralUtility::resolveBackPath()`.
fn resolve_back_path(path: &str) -> String {
    if !path.contains("..") {
        return path.to_string();
    }
    let mut output: Vec<&str> = Vec::new();
    let mut depth = 0;
    for part in path.split('/') {
        if part == ".." {
            if depth > 0 {
                output.pop();
                depth -= 1;
            } else {
                output.push(part);
            }
        } else {
            depth += 1;
            output.push(part);
        }
    }
    output.join("/")
}

/// `GeneralUtility::locationHeaderUrl()`.
pub(crate) fn location_header_url(path: &str, request: &BackendRequest) -> String {
    if path.starts_with("//") {
        return path.to_string();
    }
    if path.starts_with('/') {
        return format!("{}{path}", request.normalized_params.request_host);
    }
    let has_scheme = typo3_site::uri::parse_url(path)
        .and_then(|parts| parts.scheme)
        .is_some_and(|scheme| !scheme.is_empty());
    if !has_scheme {
        return format!("{}{path}", request.normalized_params.request_dir);
    }
    path.to_string()
}
