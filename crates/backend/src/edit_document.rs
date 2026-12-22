//! `EditDocumentController` of `typo3/cms-backend` (route `record_edit`): the edit form of one or
//! more records built by FormEngine, saving through the DataHandler ("save", "save and close",
//! "save and view", "save and new", "duplicate", commands), closing with redirects, the buttons
//! of the document header and the language switch.

use typo3_fluid_typo3::icon::IconSize;
use typo3_fluid_typo3::messaging::{FlashMessage, Severity};
use typo3_frontend::Response;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::form_engine::data::CompilerInput;
use crate::form_engine::render::NodeResult;
use crate::form_engine::{FormEngine, exception};
use crate::php::{htmlspecialchars, key_string, to_int, to_string};
use crate::shell::Shell;
use crate::template::{
    Attributes, Breadcrumb, Button, DropDownButton, DropDownItem, DropDownKind, GenericButton,
    InputButton, LinkButton, ModuleTemplate,
};

const PARAMETERS_KEPT_FROM_THE_BODY: [&str; 4] =
    ["columnsOnly", "defVals", "overrideVals", "returnEditConf"];

const LOCALLANG_ALT_DOC: &str = "LLL:EXT:backend/Resources/Private/Language/locallang_alt_doc.xlf:";
const LOCALLANG_CORE: &str = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:";

/// `FormElementData`: a record of the form.
#[derive(Debug, Clone)]
struct ElementData {
    title: String,
    table: String,
    /// An integer, or the `NEW...` id of a new record.
    uid: Value,
    pid: i64,
    record: Array,
    view_id: i64,
    command: String,
    user_permission_on_page: i64,
}

impl ElementData {
    /// `hasDeleteAccess()`.
    fn has_delete_access(&self) -> bool {
        let permission = if self.table == "pages" {
            typo3_authentication::Permission::PAGE_DELETE
        } else {
            typo3_authentication::Permission::CONTENT_EDIT
        };
        self.user_permission_on_page & permission == permission
    }

    /// `isSavedRecord()`.
    fn is_saved_record(&self) -> bool {
        self.command != "new"
            && !self.table.is_empty()
            && typo3_backend_utility::php::can_be_interpreted_as_integer(&self.uid)
    }

    fn uid_string(&self) -> String {
        to_string(&self.uid)
    }
}

/// `FormAction`: what the submitted buttons ask for.
pub(crate) struct FormAction {
    body: Array,
    is_post_request: bool,
    close_doc: i64,
}

impl FormAction {
    pub(crate) fn from_request(request: &BackendRequest) -> Self {
        let body = request.body.clone().unwrap_or_default();
        let close_doc = body
            .get(&Key::from("closeDoc"))
            .filter(|v| !v.is_null())
            .or_else(|| {
                request
                    .query
                    .get(&Key::from("closeDoc"))
                    .filter(|v| !v.is_null())
            })
            .map(to_int)
            .unwrap_or(0);
        Self {
            body,
            is_post_request: request.server.method == "POST",
            close_doc,
        }
    }

    fn flag(&self, name: &str) -> bool {
        self.body.get(&Key::from(name)).is_some_and(Value::to_bool)
    }

    fn savedokview(&self) -> bool {
        self.flag("_savedokview") && self.is_post_request
    }

    fn savedoknew(&self) -> bool {
        self.flag("_savedoknew")
    }

    fn duplicatedoc(&self) -> bool {
        self.flag("_duplicatedoc")
    }

    fn savedokaddrecord(&self) -> bool {
        self.flag("_savedokaddrecord")
    }

    pub(crate) fn should_process_data(&self) -> bool {
        self.is_post_request
            && (self.flag("_savedok")
                || self.flag("_saveandclosedok")
                || self.savedokview()
                || self.savedoknew()
                || self.duplicatedoc()
                || self.savedokaddrecord())
    }

    pub(crate) fn should_handle_document_closing(&self) -> bool {
        self.close_doc > 0
    }

    pub(crate) fn should_close_after_save(&self) -> bool {
        self.close_doc < 0 || self.flag("_saveandclosedok")
    }

    fn should_close_with_a_redirect(&self) -> bool {
        self.close_doc == 0 || self.close_doc == 1
    }
}

/// The state of the controller during one request.
struct Controller<'h, 's, 'a> {
    shell: &'h Shell<'s, 'a>,
    request: &'h BackendRequest,
    /// The module of the `module` parameter.
    module: Option<String>,
    engine: FormEngine<'h, 's, 'a>,
    editconf: Array,
    columns_only: Array,
    def_vals: Value,
    override_vals: Value,
    return_url: String,
    ret_url: String,
    return_new_page_id: bool,
    pop_view_id: i64,
    return_edit_conf: bool,
    pageinfo: Array,
    elements: Vec<ElementData>,
    first_el: Option<ElementData>,
    number_of_errors: i64,
}

/// `EditDocumentController::mainAction()`.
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
    let mut view = ModuleTemplate::new(&shell, "record_edit")?;
    view.layout = "normal";
    view.ui_block = true;
    view.shared_icons = true;
    let utility = shell.utility();
    typo3_backend_utility::record::unlock_records(&utility)?;
    // ModuleProvider::getModule(): the module when the user may access it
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
    let mut controller = Controller {
        shell: &shell,
        request,
        module,
        engine: FormEngine::new(&shell),
        editconf: Array::new(),
        columns_only: Array::new(),
        def_vals: Value::Null,
        override_vals: Value::Null,
        return_url: String::new(),
        ret_url: String::new(),
        return_new_page_id: false,
        pop_view_id: 0,
        return_edit_conf: false,
        pageinfo: Array::new(),
        elements: Vec::new(),
        first_el: None,
        number_of_errors: 0,
    };
    let edit_conf = match parameter(request, "edit") {
        Some(Value::Array(edit)) => edit,
        _ => Array::new(),
    };
    controller.editconf = controller.sanitize_edit_conf(&edit_conf)?;
    controller.def_vals = parameter(request, "defVals").unwrap_or(Value::Null);
    controller.override_vals = parameter(request, "overrideVals").unwrap_or(Value::Null);
    controller.return_url = sanitize_local_url(
        scope,
        request,
        &parameter(request, "returnUrl")
            .map(|v| to_string(&v))
            .unwrap_or_default(),
    )?;
    controller.return_edit_conf = parameter(request, "returnEditConf").is_some_and(|v| v.to_bool());
    controller.columns_only = controller.prepare_columns_only_configuration()?;
    controller.pop_view_id = parameter(request, "popViewId")
        .map(|v| to_int(&v))
        .unwrap_or(0);
    if !matches!(controller.def_vals, Value::Array(_))
        && matches!(controller.override_vals, Value::Array(_))
    {
        controller.def_vals = controller.override_vals.clone();
    }
    controller.ret_url = if controller.return_url.is_empty() {
        controller.resolve_default_return_url()?
    } else {
        controller.return_url.clone()
    };
    let action = FormAction::from_request(request);
    if action.should_handle_document_closing()
        && let Some(response) = controller.close_and_possibly_redirect(&action)?
    {
        return Ok(response);
    }
    if action.should_process_data() {
        controller.process_data()?;
        if action.should_close_after_save() {
            return Ok(controller
                .close_and_possibly_redirect(&action)?
                .unwrap_or_else(|| Response::new(200)));
        }
    }
    let mut url_parameters = request.query.clone();
    if let Some(body) = &request.body {
        for name in PARAMETERS_KEPT_FROM_THE_BODY {
            if let Some(value) = body.get(&Key::from(name)).filter(|v| !v.is_null()) {
                url_parameters.insert(name, value.clone());
            }
        }
    }
    url_parameters.insert("edit", Value::Array(controller.editconf.clone()));
    url_parameters.insert("returnUrl", controller.ret_url.as_str());
    if action.should_process_data() {
        let has_unresolved_new_records = controller.editconf.values().any(|commands| {
            matches!(commands, Value::Array(commands) if commands.values().any(|command| matches!(command, Value::String(s) if s == b"new")))
        });
        if !has_unresolved_new_records {
            url_parameters.remove(&Key::from("defVals"));
        }
    }
    let mut body = String::new();
    if controller.pop_view_id != 0
        && request
            .query
            .get(&Key::from("showPreview"))
            .is_some_and(Value::to_bool)
    {
        body = controller.preview_immediate_action()?;
        url_parameters.remove(&Key::from("showPreview"));
        url_parameters.remove(&Key::from("popViewId"));
    }
    if action.is_post_request {
        if action.savedokview() {
            url_parameters.insert("showPreview", true);
            url_parameters.insert("popViewId", controller.pop_view_id);
        }
        let url = shell.uri("record_edit", &url_parameters)?;
        return Ok(Response::redirect(&url, 302, &[]));
    }
    let mut variables = Array::new();
    controller.set_module_context(&mut view, &mut variables);
    {
        let mut renderer = shell.renderer.borrow_mut();
        renderer.add_inline_language_label_file(
            "EXT:backend/Resources/Private/Language/locallang_alt_doc.xlf",
            "",
            "",
        );
        renderer
            .add_inline_setting(
                Some("ShowItem"),
                "moduleUrl",
                Value::from(shell.uri("show_item", &Array::new())?),
            )
            .map_err(crate::page::page_renderer_error)?;
    }
    let current_editing_url = shell.uri("record_edit", &url_parameters)?;
    let results = controller.make_edit_form(&view, &current_editing_url)?;
    if !results.is_empty() {
        controller.first_el = controller.elements.first().cloned();
        let last_view_id = controller
            .elements
            .last()
            .map(|element| element.view_id.to_string())
            .unwrap_or_default();
        add_assets(&shell, &results)?;
        let html: String = results.iter().map(|result| result.html.as_str()).collect();
        body.push_str(&format!(
            "\n            <form\n                action=\"{}\"\n                method=\"post\"\n                enctype=\"multipart/form-data\"\n                name=\"editform\"\n                id=\"EditDocumentController\"\n            >\n            {html}\n            <input type=\"hidden\" name=\"returnUrl\" value=\"{}\" />\n            <input type=\"hidden\" name=\"popViewId\" value=\"{}\" />\n            <input type=\"hidden\" name=\"closeDoc\" value=\"0\" />\n            <input type=\"hidden\" name=\"returnNewPageId\" value=\"{}\" />",
            htmlspecialchars(&current_editing_url),
            htmlspecialchars(&controller.ret_url),
            htmlspecialchars(&last_view_id),
            if controller.return_new_page_id { 1 } else { 0 }
        ));
        body.push_str("</form>");
    }
    if controller.first_el.is_none() {
        view.ui_block = false;
        body.push_str(&controller.infobox(
            &shell.sl(&format!("{LOCALLANG_ALT_DOC}noEditForm.message"))?,
            Some(&shell.sl(&format!("{LOCALLANG_ALT_DOC}noEditForm"))?),
        )?);
    }
    let view_id = controller
        .first_el
        .as_ref()
        .map_or(0, |element| element.view_id);
    let perms_clause = controller.shell.utility().page_perms_clause(1);
    controller.pageinfo =
        typo3_backend_utility::record::read_page_access(&utility, view_id, &perms_clause)?
            .unwrap_or_default();
    let document_title = controller.resolve_document_title()?;
    controller.create_breadcrumb(&mut view, &mut variables)?;
    controller.get_buttons(&mut view, &current_editing_url, &document_title)?;
    if controller.elements.len() == 1
        && controller
            .first_el
            .as_ref()
            .is_some_and(ElementData::is_saved_record)
    {
        let element = controller.first_el.clone().expect("first element");
        controller.language_switch(&mut view, &element)?;
    }
    view.set_title(&document_title, "");
    variables.insert("bodyHtml", body);
    view.render_response(Some("Form/EditDocument"), None, variables)
}

/// `$parsedBody[$name] ?? $queryParams[$name] ?? null`.
fn parameter(request: &BackendRequest, name: &str) -> Option<Value> {
    request
        .body
        .as_ref()
        .and_then(|body| body.get(&Key::from(name)))
        .filter(|value| !value.is_null())
        .or_else(|| request.query.get(&Key::from(name)))
        .filter(|value| !value.is_null())
        .cloned()
}

/// `FormResultHandler::addAssets()` of a `FormResultCollection`.
pub(crate) fn add_assets(shell: &Shell<'_, '_>, results: &[NodeResult]) -> Result<(), Error> {
    let mut renderer = shell.renderer.borrow_mut();
    let mut stylesheets: Vec<&String> = Vec::new();
    for result in results {
        for file in &result.stylesheet_files {
            if !stylesheets.contains(&file) {
                stylesheets.push(file);
            }
        }
    }
    for file in stylesheets {
        renderer
            .add_css_file(file.as_str(), Default::default())
            .map_err(crate::page::page_renderer_error)?;
    }
    let mut instruction = typo3_page_renderer::JavaScriptModuleInstruction::create(
        "@typo3/backend/form-engine.js",
        None,
    );
    instruction.invoke(
        Some("initialize"),
        vec![Value::from(
            shell.uri("wizard_element_browser", &Array::new())?,
        )],
    );
    renderer
        .add_java_script_module_instruction(instruction)
        .map_err(crate::page::page_renderer_error)?;
    for result in results {
        for module in &result.java_script_modules {
            renderer
                .add_java_script_module_instruction(module.clone())
                .map_err(crate::page::page_renderer_error)?;
        }
    }
    let mut label_files: Vec<&String> = Vec::new();
    for result in results {
        for file in &result.inline_language_label_files {
            if !label_files.contains(&file) {
                label_files.push(file);
            }
        }
    }
    for file in label_files {
        renderer.add_inline_language_label_file(file, "", "");
    }
    let mut inline_data = Array::new();
    for result in results {
        typo3_page_renderer::util::merge_recursive_with_overrule(
            &mut inline_data,
            &result.inline_data,
        );
    }
    if !inline_data.is_empty() {
        renderer
            .add_inline_setting_array(Some("FormEngineInline"), &inline_data)
            .map_err(crate::page::page_renderer_error)?;
    }
    Ok(())
}

impl Controller<'_, '_, '_> {
    fn sl(&self, label: &str) -> Result<String, Error> {
        self.shell.sl(label)
    }

    fn user<R>(&self, f: impl FnOnce(&typo3_authentication::BackendUser) -> R) -> R {
        let user = self.shell.scope.user.borrow();
        f(user.as_ref().expect("backend user"))
    }

    /// `sanitizeEditConf()` with `fixWSversioningInEditConf()`.
    fn sanitize_edit_conf(&mut self, edit_conf: &Array) -> Result<Array, Error> {
        let mut configuration = Array::new();
        for (table, conf) in edit_conf.iter() {
            let table = key_string(table);
            let Value::Array(conf) = conf else {
                continue;
            };
            if !self.engine.has_table(&table) {
                continue;
            }
            if !self.user(|user| user.check("tables_modify", &table)) {
                self.number_of_errors += 1;
                continue;
            }
            for (ids, command) in conf.iter() {
                let command = match command {
                    Value::String(command) if command == b"edit" || command == b"new" => {
                        String::from_utf8_lossy(command).into_owned()
                    }
                    _ => continue,
                };
                for id in typo3_backend_utility::php::trim_explode(",", &key_string(ids), true) {
                    configuration.set_at(&[&table, &id], command.as_str());
                }
            }
        }
        self.fix_ws_versioning_in_edit_conf(&configuration)
    }

    /// `fixWSversioningInEditConf()` in the live workspace: the uids of existing records.
    fn fix_ws_versioning_in_edit_conf(&self, edit_conf: &Array) -> Result<Array, Error> {
        let utility = self.shell.utility();
        let mut result = Array::new();
        for (table, conf) in edit_conf.iter() {
            let table_name = key_string(table);
            let mut new_conf = Array::new();
            if let Value::Array(conf) = conf {
                for (uid, command) in conf.iter() {
                    let mut uid = uid.clone();
                    if matches!(command, Value::String(s) if s == b"edit") {
                        let schema = utility.schema(&table_name).expect("table schema");
                        let fields = if schema.is_workspace_aware() {
                            "uid,pid,t3ver_oid"
                        } else {
                            "uid,pid"
                        };
                        if let Some(record) = typo3_backend_utility::record::get_record(
                            &utility,
                            &table_name,
                            &Value::Int(to_int(&uid.to_value())),
                            fields,
                            "",
                            true,
                        )? {
                            uid = Key::Int(record.get(&Key::from("uid")).map(to_int).unwrap_or(0));
                        }
                    }
                    new_conf.insert(uid, command.clone());
                }
            }
            result.insert(table.clone(), Value::Array(new_conf));
        }
        Ok(result)
    }

    /// `prepareColumnsOnlyConfigurationFromRequest()`.
    fn prepare_columns_only_configuration(&self) -> Result<Array, Error> {
        let Some(Value::Array(columns_only)) = parameter(self.request, "columnsOnly") else {
            return Ok(Array::new());
        };
        if columns_only.is_empty() {
            return Ok(Array::new());
        }
        let used_tables: Vec<String> = match self.request.query.get(&Key::from("edit")) {
            Some(Value::Array(edit)) => edit.keys().map(key_string).collect(),
            _ => Vec::new(),
        };
        let mut result = Array::new();
        for (table, fields) in columns_only.iter() {
            let fields = match fields {
                Value::Array(fields) => fields.clone(),
                other => typo3_backend_utility::php::trim_explode(",", &to_string(other), true)
                    .into_iter()
                    .map(Value::from)
                    .collect(),
            };
            result.insert(table.clone(), Value::Array(fields));
        }
        // addSlugFieldsToColumnsOnly()
        for table in used_tables {
            let Some(Value::Array(fields)) = result.get(&Key::from(table.as_str())).cloned() else {
                continue;
            };
            if fields.is_empty() || !self.engine.has_table(&table) {
                continue;
            }
            let Some(tca) = self.engine.tca(&table) else {
                continue;
            };
            for field in fields.values() {
                let field = to_string(field);
                let Some(Value::Array(configuration)) =
                    tca.at(&["columns", &field, "config"]).cloned()
                else {
                    continue;
                };
                if configuration
                    .get(&Key::from("type"))
                    .map(to_string)
                    .as_deref()
                    == Some("slug")
                {
                    return Err(Error::unsupported(
                        "slug fields in columnsOnly (hidden generator fields)",
                    ));
                }
            }
        }
        Ok(result)
    }

    /// `setModuleContext()`: the module of the request and the main module it belongs to.
    fn set_module_context(&self, view: &mut ModuleTemplate<'_, '_, '_>, variables: &mut Array) {
        variables.insert("moduleContext", "");
        variables.insert("moduleContextId", "");
        let Some(module) = &self.module else {
            return;
        };
        view.module_name = module.clone();
        let registry = &self.shell.scope.backend.modules;
        let standalone = registry
            .module(module)
            .is_some_and(|module| module.standalone);
        let mut parent = if standalone {
            Some(module.as_str())
        } else {
            registry.parent(module)
        };
        while let Some(next) = parent.and_then(|identifier| registry.parent(identifier)) {
            parent = Some(next);
        }
        let Some(parent) = parent else {
            return;
        };
        // the file list uses "media" as context of the module state storage
        let context = if parent == "file" { "media" } else { parent };
        variables.insert("moduleContext", context);
    }

    /// `resolveDefaultReturnUrl()`.
    fn resolve_default_return_url(&self) -> Result<String, Error> {
        let route = {
            let user = self.shell.scope.user.borrow();
            let user = user.as_ref().expect("backend user");
            let module_user = self.shell.module_user(user)?;
            self.shell
                .modules()
                .first_accessible_module(&module_user)
                .map(|module| module.identifier.clone())
        };
        self.shell
            .uri(route.as_deref().unwrap_or("dummy"), &Array::new())
    }

    /// `closeAndPossiblyRedirectAction()`.
    fn close_and_possibly_redirect(
        &mut self,
        action: &FormAction,
    ) -> Result<Option<Response>, Error> {
        if action.should_close_with_a_redirect() {
            if self.return_edit_conf && !self.should_redirect_to_empty_page()? {
                let json = crate::shell::json(&Value::Array(self.editconf.clone()), 0);
                self.ret_url.push_str(&format!(
                    "&returnEditConf={}",
                    String::from_utf8_lossy(&typo3_php::string::rawurlencode(json.as_bytes()))
                ));
            }
            return Ok(Some(Response::redirect(&self.ret_url, 303, &[])));
        }
        if self.ret_url.is_empty() {
            return Ok(None);
        }
        Ok(Some(Response::redirect(&self.return_url, 303, &[])))
    }

    /// `shouldRedirectToEmptyPage()`.
    fn should_redirect_to_empty_page(&self) -> Result<bool, Error> {
        Ok(self.ret_url == self.shell.uri("dummy", &Array::new())?)
    }

    /// `getCloseUrl()`.
    fn close_url(&self) -> Result<String, Error> {
        crate::page::system_resource_uri(
            self.shell.scope,
            self.request,
            "EXT:backend/Resources/Public/Html/Close.html",
        )
    }

    /// `getTsConfigOption($table, $key, $default)`.
    fn ts_config_option(&self, table: &str, key: &str, default: &str) -> Result<String, Error> {
        let ts_config = self.shell.ts_config()?;
        Ok(ts_config
            .at(&["options.", &format!("{key}."), table])
            .filter(|v| !v.is_null())
            .or_else(|| ts_config.at(&["options.", key]).filter(|v| !v.is_null()))
            .map(to_string)
            .unwrap_or_else(|| default.to_string())
            .trim()
            .to_string())
    }

    /// The preview code of "save and view" (`buildImmediateActionElement()`).
    fn preview_immediate_action(&self) -> Result<String, Error> {
        let (table, record_id) = self.first_edit_conf_entry();
        if table.is_empty() {
            return Err(Error::unsupported("previews without a table"));
        }
        // getPreviewUrlParameters() reads the record of an id
        let record = typo3_backend_utility::record::get_record(
            &self.shell.utility(),
            &table,
            &Value::Int(record_id),
            "*",
            "",
            true,
        )?
        .unwrap_or_default();
        let mut record = record;
        record.insert("uid", record_id);
        let Some(uri) =
            crate::record_list::record_preview_uri(self.shell, &table, &record, self.pop_view_id)?
        else {
            return Ok(String::new());
        };
        self.shell
            .renderer
            .borrow_mut()
            .load_java_script_module("@typo3/backend/element/immediate-action-element.js")
            .map_err(crate::page::page_renderer_error)?;
        let arguments: Array = [
            Value::from(uri),
            Value::Null,
            Value::from("newTYPO3frontendWindow"),
        ]
        .into_iter()
        .collect();
        let mut immediate = Attributes::new();
        immediate.set("action", "TYPO3.WindowManager.localOpen");
        immediate.set("args", crate::shell::json(&Value::Array(arguments), 0));
        Ok(format!(
            "<typo3-immediate-action {}></typo3-immediate-action>",
            immediate.implode()
        ))
    }

    /// The first table of the edit configuration and its first uid.
    fn first_edit_conf_entry(&self) -> (String, i64) {
        let Some((table, conf)) = self.editconf.iter().next() else {
            return (String::new(), 0);
        };
        let uid = match conf {
            Value::Array(conf) => conf
                .keys()
                .next()
                .map(|key| to_int(&key.to_value()))
                .unwrap_or(0),
            _ => 0,
        };
        (key_string(table), uid)
    }

    /// `getInfobox()`.
    fn infobox(&self, message: &str, title: Option<&str>) -> Result<String, Error> {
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
            "<div class=\"callout callout-danger\"><div class=\"callout-icon\"><span class=\"icon-emphasized\">{}</span></div><div class=\"callout-content\">{title}<div class=\"callout-body\">{}</div></div></div>",
            self.engine.icon_html("actions-close")?,
            htmlspecialchars(message)
        ))
    }
}

/// `GeneralUtility::sanitizeLocalUrl($url, $request)`: the URL when it is local, empty
/// otherwise.
pub(crate) fn sanitize_local_url(
    scope: &Scope<'_>,
    request: &BackendRequest,
    url: &str,
) -> Result<String, Error> {
    if url.is_empty() || url == "0" {
        return Ok(String::new());
    }
    let valid = |c: char| c.is_ascii_alphanumeric() || "%:/?#[]@!$&'()*+,;=-._~".contains(c);
    if !url.chars().all(valid) {
        return Ok(String::new());
    }
    let decoded =
        String::from_utf8_lossy(&typo3_routing::php::rawurldecode(url.as_bytes())).into_owned();
    if decoded != decoded.trim_start_matches([' ', '\t', '\x0b']) {
        return Ok(String::new());
    }
    let params = &request.normalized_params;
    if is_local_url(scope, &decoded, &params.site_path, &params.script_name)?
        && is_local_url(scope, url, &params.site_path, &params.script_name)?
    {
        return Ok(url.to_string());
    }
    Ok(String::new())
}

/// `GeneralUtility::isLocalUrl()`.
fn is_local_url(
    scope: &Scope<'_>,
    url: &str,
    site_path: &str,
    script_name: &str,
) -> Result<bool, Error> {
    let Some(parsed) = typo3_site::uri::parse_url(url) else {
        return Ok(false);
    };
    if parsed.scheme.is_some() {
        return Err(Error::unsupported(
            "return URLs with a scheme (GeneralUtility::isValidUrl)",
        ));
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
        return Ok(false);
    }
    if url.starts_with('/') {
        let project_path = &scope.instance.environment.project_path;
        let path = format!("{}/", url.trim_end_matches('/'));
        let valid_path = !path.contains("//")
            && !path.contains('\\')
            && !path.starts_with("..")
            && !path.contains("/../")
            && !path.chars().any(|c| c.is_control());
        if valid_path && path.starts_with(&format!("{project_path}/")) {
            return Ok(true);
        }
        if scope
            .backend
            .be(&["lockRootPath"])
            .is_some_and(Value::to_bool)
        {
            return Err(Error::unsupported("BE.lockRootPath of local URLs"));
        }
        return Ok(resolve_back_path(url).starts_with(site_path));
    }
    let directory = match script_name.rsplit_once('/') {
        Some((directory, _)) => directory,
        None => "",
    };
    Ok(!url.contains(['*', ':', '|', '"', '<', '>'])
        && !url.contains("\\\\")
        && resolve_back_path(&format!("{directory}/{url}")).starts_with(site_path))
}

/// `GeneralUtility::resolveBackPath()`.
fn resolve_back_path(path: &str) -> String {
    if !path.contains("..") {
        return path.to_string();
    }
    let mut output: Vec<&str> = Vec::new();
    let mut count = 0;
    for part in path.split('/') {
        if part == ".." {
            if count > 0 {
                output.pop();
                count -= 1;
            } else {
                output.push(part);
            }
        } else {
            count += 1;
            output.push(part);
        }
    }
    output.join("/")
}

/// `(int)$value` of a value of the processed database row: arrays (of select fields) cast to 0
/// or 1.
fn int_cast(value: Option<&Value>) -> i64 {
    match value {
        Some(Value::Array(array)) => i64::from(!array.is_empty()),
        Some(value) => to_int(value),
        None => 0,
    }
}

impl Controller<'_, '_, '_> {
    /// `processData()`.
    fn process_data(&mut self) -> Result<(), Error> {
        let action = FormAction::from_request(self.request);
        let body = self.request.body.clone().unwrap_or_default();
        let array_parameter = |name: &str| -> Result<Array, Error> {
            match body.get(&Key::from(name)) {
                None | Some(Value::Null) => Ok(Array::new()),
                Some(Value::Array(array)) => Ok(array.clone()),
                Some(_) => Err(Error::unsupported(format!(
                    "a \"{name}\" parameter that is not an array (TypeError)"
                ))),
            }
        };
        let mut data_map = array_parameter("data")?;
        let command_map = array_parameter("cmd")?;
        let control = array_parameter("control")?;
        self.return_new_page_id = body
            .get(&Key::from("returnNewPageId"))
            .is_some_and(Value::to_bool);
        if let Value::Array(def_vals) = &self.def_vals {
            for (table, records) in data_map.clone().iter() {
                let (Some(Value::Array(defaults)), Value::Array(records)) =
                    (def_vals.get(table), records)
                else {
                    continue;
                };
                for (uid, record) in records.iter() {
                    if !key_string(uid).contains("NEW") {
                        continue;
                    }
                    let Value::Array(record) = record else {
                        return Err(Error::unsupported(
                            "records of the data map that are not arrays",
                        ));
                    };
                    let merged = typo3_php::array::array_merge(&[defaults, record]);
                    data_map.set_at(&[&key_string(table), &key_string(uid)], merged);
                }
            }
        }
        if body.get(&Key::from("savedokaddrecord")).is_some() || action.savedokaddrecord() {
            return Err(Error::unsupported(
                "saving before adding a record (Wizard/AddController)",
            ));
        }
        let state = crate::data_handler::with_data_handler(self.shell, |data_handler| {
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
                .map_err(crate::data_handler::data_handler_error)?;
            Ok(data_handler.state.clone())
        })?;
        let current_user_id = self.user(|user| user.user_id()).unwrap_or(0);
        if current_user_id != 0 {
            let language = data_map
                .at(&["be_users", &current_user_id.to_string(), "lang"])
                .map(to_string)
                .unwrap_or_default();
            let current =
                self.user(|user| user.user_field("lang").map(to_string).unwrap_or_default());
            if !language.is_empty() && language != current {
                return Err(Error::unsupported(
                    "changing the language of the current user",
                ));
            }
        }
        if state.pagetree_needs_refresh {
            crate::data_handler::set_update_signal(self.shell, "updatePageTree", Value::from(""))?;
        }
        if !state.subst_new_with_ids.is_empty() {
            if let Some(Value::Array(uc)) = parameter(self.request, "uc")
                && let Some(Value::Array(inline_view)) = uc.get(&Key::from("inlineView"))
            {
                self.update_inline_view(inline_view, &state)?;
            }
            let mut new_edit_conf = Array::new();
            for (table, commands) in self.editconf.clone().iter() {
                let table_name = key_string(table);
                let keys: Vec<Key> = state
                    .subst_new_with_ids_table
                    .iter()
                    .filter(|(_, value)| to_string(value) == table_name)
                    .map(|(key, _)| key.clone())
                    .collect();
                if keys.is_empty() {
                    new_edit_conf.insert(table.clone(), commands.clone());
                    continue;
                }
                for key in keys {
                    let edit_id = state
                        .subst_new_with_ids
                        .get(&key)
                        .cloned()
                        .unwrap_or(Value::Null);
                    let related = matches!(
                        state.new_related_ids.get(table),
                        Some(Value::Array(ids)) if ids.values().any(|id| to_string(id) == to_string(&edit_id))
                    );
                    if !related {
                        new_edit_conf.set_at(&[&table_name, &to_string(&edit_id)], "edit");
                    }
                    if table_name == "pages"
                        && !self.should_redirect_to_empty_page()?
                        && self.ret_url != self.close_url()?
                        && self.return_new_page_id
                    {
                        self.ret_url
                            .push_str(&format!("&id={}", to_string(&edit_id)));
                    }
                }
            }
            if !new_edit_conf.is_empty() {
                self.editconf = new_edit_conf;
            }
        }
        if !state.auto_version_id_map.is_empty() {
            return Err(Error::unsupported("records versioned into a workspace"));
        }
        if action.savedoknew() {
            let (table, _) = self.first_edit_conf_entry();
            let insert_on_top = self.ts_config_option(&table, "saveDocNew", "")? == "top";
            let ids: Vec<i64> = match self.editconf.get(&Key::from(table.as_str())) {
                Some(Value::Array(ids)) => ids.keys().map(|key| to_int(&key.to_value())).collect(),
                _ => Vec::new(),
            };
            let uid = if insert_on_top {
                ids.first().copied().unwrap_or(0)
            } else {
                ids.last().copied().unwrap_or(0)
            };
            let record = typo3_backend_utility::record::get_record(
                &self.shell.utility(),
                &table,
                &Value::Int(uid),
                "*",
                "",
                true,
            )?
            .unwrap_or_default();
            let related_page_id = if insert_on_top {
                to_string(record.get(&Key::from("pid")).unwrap_or(&Value::Null))
            } else if int_cast(record.get(&Key::from("t3ver_oid"))) == 0 {
                format!(
                    "-{}",
                    to_string(record.get(&Key::from("uid")).unwrap_or(&Value::Null))
                )
            } else {
                format!(
                    "-{}",
                    to_string(record.get(&Key::from("t3ver_oid")).unwrap_or(&Value::Null))
                )
            };
            let mut edit_conf = Array::new();
            edit_conf.set_at(&[&table, &related_page_id], "new");
            self.editconf = edit_conf;
        }
        // the saved records as notification
        let erroneous = crate::data_handler::print_log_error_messages(self.shell)?;
        let mut messages = Vec::new();
        let (table, _) = self.first_edit_conf_entry();
        let uids: Vec<i64> = match self.editconf.get(&Key::from(table.as_str())) {
            Some(Value::Array(ids)) => ids
                .keys()
                .map(|key| to_int(&key.to_value()).abs())
                .collect(),
            _ => Vec::new(),
        };
        for uid in uids {
            if erroneous.contains(&format!("{table}.{uid}")) {
                continue;
            }
            let real_uid_in_payload = state
                .subst_new_with_ids
                .iter()
                .find(|(_, value)| matches!(value, Value::Int(id) if *id == uid))
                .map(|(key, _)| key_string(key))
                .unwrap_or_else(|| uid.to_string());
            let row = data_map
                .at(&[&table, &uid.to_string()])
                .filter(|v| !v.is_null())
                .or_else(|| {
                    data_map
                        .at(&[&table, &real_uid_in_payload])
                        .filter(|v| !v.is_null())
                })
                .cloned();
            let Some(row) = row else {
                continue;
            };
            let Value::Array(mut row) = row else {
                return Err(Error::unsupported(
                    "records of the data map that are not arrays",
                ));
            };
            if row.get(&Key::from("uid")).is_none_or(Value::is_null) {
                let uid_value = if real_uid_in_payload.starts_with("NEW") {
                    Value::from(real_uid_in_payload.as_str())
                } else {
                    Value::Int(uid)
                };
                row.insert("uid", uid_value);
            }
            let label_fields = self.label_fields_of_all_record_types(&table);
            for field in &label_fields {
                if row
                    .get(&Key::from(field.as_str()))
                    .is_none_or(Value::is_null)
                {
                    if let Some(record) = typo3_backend_utility::record::get_record(
                        &self.shell.utility(),
                        &table,
                        &Value::Int(uid),
                        &label_fields.join(","),
                        "",
                        true,
                    )? {
                        row = typo3_php::array::array_merge(&[&row, &record]);
                    }
                    break;
                }
            }
            let utility = self.shell.utility();
            let title = typo3_backend_utility::record::get_record_title(
                &utility, &table, &row, false, false,
            )?;
            let title = typo3_backend_utility::record::crop_to_title_length(&utility, &title, 0);
            messages.push(crate::form_engine::sprintf(
                &self.sl(&format!(
                    "{LOCALLANG_ALT_DOC}notification.record_saved.message"
                ))?,
                &[Value::from(title)],
            ));
        }
        if !messages.is_empty() {
            let mut label = self.sl(&format!(
                "{LOCALLANG_ALT_DOC}notification.record_saved.title.plural"
            ))?;
            if messages.len() == 1 {
                label = self.sl(&format!(
                    "{LOCALLANG_ALT_DOC}notification.record_saved.title.singular"
                ))?;
            }
            if messages.len() > 10 {
                messages = vec![crate::form_engine::sprintf(
                    &self.sl(&format!(
                        "{LOCALLANG_ALT_DOC}notification.mass_saving.message"
                    ))?,
                    &[Value::Int(messages.len() as i64)],
                )];
            }
            crate::data_handler::enqueue_in_session(
                self.shell,
                crate::template::NOTIFICATION_QUEUE,
                FlashMessage {
                    message: messages.join("\n"),
                    title: label,
                    severity: Severity::Ok,
                    store_in_session: true,
                },
            )?;
        }
        if action.duplicatedoc() {
            self.duplicate(&state)?;
        }
        Ok(())
    }

    /// `updateInlineView()`: new inline records keep their expanded state (`uc[inlineView]`).
    fn update_inline_view(
        &self,
        submitted: &Array,
        state: &typo3_datahandler::State,
    ) -> Result<(), Error> {
        let mut inline_view = match self.user(|user| {
            typo3_backend_utility::php::get(&user.uc, "inlineView")
                .filter(|value| matches!(value, Value::String(_)))
                .map(|value| crate::shell::json_decode(&to_string(value)))
        }) {
            Some(Some(Value::Array(inline_view))) => inline_view,
            _ => Array::new(),
        };
        let entries = |value: &Value| match value {
            Value::Array(entries) => entries.clone(),
            _ => Array::new(),
        };
        for (top_table, top_records) in submitted.iter() {
            for (top_uid, child_elements) in entries(top_records).iter() {
                for (child_table, child_records) in entries(child_elements).iter() {
                    let table = key_string(child_table);
                    let mut expanded: Vec<Value> = Vec::new();
                    for (uid, expand) in entries(child_records).iter() {
                        let is_new_child = state
                            .subst_new_with_ids_table
                            .get(uid)
                            .is_some_and(|new_table| to_string(new_table) == table);
                        if expand.to_bool() && is_new_child {
                            expanded.extend(state.subst_new_with_ids.get(uid).cloned());
                        }
                    }
                    if expanded.is_empty() {
                        continue;
                    }
                    let (top_table, top_uid) = (key_string(top_table), key_string(top_uid));
                    let path = [top_table.as_str(), top_uid.as_str(), table.as_str()];
                    let current: Array = match inline_view.array_at(&path) {
                        // array_merge() renumbers the uids
                        Some(current) => typo3_php::standard::array_unique(
                            &current.values().cloned().chain(expanded).collect(),
                        ),
                        None => expanded.into_iter().collect(),
                    };
                    inline_view.set_at(&path, current);
                }
            }
        }
        let ctx = self.shell.scope.auth();
        let mut user = self.shell.scope.user.borrow_mut();
        let user = user.as_mut().expect("backend user");
        user.uc.insert(
            "inlineView",
            crate::shell::json(&Value::Array(inline_view), 0),
        );
        user.write_uc(&ctx)
    }

    /// The duplication of "duplicate" (`_duplicatedoc`).
    fn duplicate(&mut self, state: &typo3_datahandler::State) -> Result<(), Error> {
        let (table, _) = self.first_edit_conf_entry();
        let first = match self.editconf.get(&Key::from(table.as_str())) {
            Some(Value::Array(ids)) => ids.keys().next().map(Key::to_value),
            _ => None,
        }
        .unwrap_or(Value::Null);
        let uid = if typo3_backend_utility::php::can_be_interpreted_as_integer(&first) {
            to_int(&first)
        } else {
            state
                .subst_new_with_ids
                .get(&Key::from(to_string(&first).as_str()))
                .map(to_int)
                .unwrap_or(0)
        };
        let record = typo3_backend_utility::record::get_record(
            &self.shell.utility(),
            &table,
            &Value::Int(uid),
            "*",
            "",
            true,
        )?
        .unwrap_or_default();
        self.editconf = Array::new();
        let related_page_id = if int_cast(record.get(&Key::from("t3ver_oid"))) > 0 {
            -int_cast(record.get(&Key::from("t3ver_oid")))
        } else {
            -int_cast(record.get(&Key::from("uid")))
        };
        let mut command_map = Array::new();
        command_map.set_at(&[&table, &uid.to_string(), "copy"], related_page_id);
        let copy_mapping = crate::data_handler::with_data_handler(self.shell, |data_handler| {
            data_handler
                .start(Array::new(), command_map)
                .map_err(crate::data_handler::data_handler_error)?;
            data_handler.set_correlation_scope(&state.correlation_scope);
            data_handler
                .process_cmdmap()
                .map_err(crate::data_handler::data_handler_error)?;
            Ok(data_handler.state.copy_mapping_array.clone())
        })?;
        let duplicate = copy_mapping
            .at(&[&table, &uid.to_string()])
            .filter(|v| !v.is_null())
            .cloned();
        let message = match duplicate {
            Some(duplicate) => {
                if table == "pages" {
                    crate::data_handler::set_update_signal(
                        self.shell,
                        "updatePageTree",
                        Value::from(""),
                    )?;
                }
                self.editconf
                    .set_at(&[&table, &to_string(&duplicate)], "edit");
                FlashMessage {
                    message: self.sl(&format!("{LOCALLANG_CORE}labels.recordDuplicated"))?,
                    title: String::new(),
                    severity: Severity::Ok,
                    store_in_session: true,
                }
            }
            None => {
                self.number_of_errors += 1;
                FlashMessage {
                    message: self.sl(&format!("{LOCALLANG_CORE}labels.recordDuplicationFailed"))?,
                    title: String::new(),
                    severity: Severity::Error,
                    store_in_session: true,
                }
            }
        };
        crate::data_handler::enqueue_in_session(
            self.shell,
            crate::data_handler::FLASH_MESSAGES,
            message,
        )
    }

    /// `LabelCapability::getLabelFieldNamesOfAllRecordTypes()` with the type field.
    fn label_fields_of_all_record_types(&self, table: &str) -> Vec<String> {
        let utility = self.shell.utility();
        let Some(schema) = utility.schema(table) else {
            return Vec::new();
        };
        let mut fields = schema.all_label_field_names();
        let types: Vec<String> = match self
            .engine
            .tca(table)
            .and_then(|tca| tca.array_at(&["types"]).cloned())
        {
            Some(types) => types.keys().map(key_string).collect(),
            None => Vec::new(),
        };
        let mut of_types: Vec<String> = Vec::new();
        for record_type in types {
            if let Some(sub_schema) = schema.sub_schema(&record_type)
                && sub_schema.has_label()
            {
                for field in sub_schema.all_label_field_names() {
                    if !of_types.contains(&field) {
                        of_types.push(field);
                    }
                }
            }
        }
        for field in of_types {
            if !fields.contains(&field) {
                fields.push(field);
            }
        }
        if schema.supports_sub_schema()
            && let Some(type_field) = schema.type_field()
        {
            fields.push(type_field);
        }
        fields
    }

    /// `makeEditForm()`.
    fn make_edit_form(
        &mut self,
        view: &ModuleTemplate<'_, '_, '_>,
        current_url: &str,
    ) -> Result<Vec<NodeResult>, Error> {
        let mut results = Vec::new();
        for (table, conf) in self.editconf.clone().iter() {
            let table = key_string(table);
            let Value::Array(conf) = conf else {
                continue;
            };
            for (uid, command) in conf.iter() {
                let command = to_string(command);
                match self.edit_form_of(
                    view,
                    &table,
                    to_int(&uid.to_value()),
                    &command,
                    current_url,
                ) {
                    Ok(result) => results.push(result),
                    Err(Error::Exception { class, message, .. })
                        if class == exception::NO_FIELDS_TO_RENDER =>
                    {
                        let _ = message;
                        self.number_of_errors += 1;
                        results.push(NodeResult {
                            html: self.infobox(
                                &self
                                    .sl(&format!("{LOCALLANG_ALT_DOC}noFieldsEditForm.message"))?,
                                Some(&self.sl(&format!("{LOCALLANG_ALT_DOC}noFieldsEditForm"))?),
                            )?,
                            ..Default::default()
                        });
                    }
                    Err(error) if crate::form_engine::is_access_denied(&error) => {
                        self.number_of_errors += 1;
                        let Error::Exception { message, .. } = &error else {
                            return Err(error);
                        };
                        results.push(NodeResult {
                            html: self.infobox(
                                message,
                                Some(
                                    &self
                                        .sl(&format!("{LOCALLANG_CORE}labels.noEditPermission"))?,
                                ),
                            )?,
                            ..Default::default()
                        });
                    }
                    Err(Error::Exception { class, message, .. })
                        if class == exception::DATABASE_RECORD
                            || class
                                == "TYPO3\\CMS\\Backend\\Form\\Exception\\DatabaseRecordWorkspaceDeletePlaceholderException" =>
                    {
                        results.push(NodeResult {
                            html: self.infobox(&message, None)?,
                            ..Default::default()
                        });
                    }
                    Err(error) => return Err(error),
                }
            }
        }
        Ok(results)
    }

    /// The form of one record in `makeEditForm()`.
    fn edit_form_of(
        &mut self,
        view: &ModuleTemplate<'_, '_, '_>,
        table: &str,
        uid: i64,
        command: &str,
        current_url: &str,
    ) -> Result<NodeResult, Error> {
        let override_values = match &self.override_vals {
            Value::Array(values) => match values.get(&Key::from(table)) {
                Some(Value::Array(values)) => Some(values.clone()),
                _ => None,
            },
            _ => None,
        };
        let default_values = match &self.def_vals {
            Value::Array(values) if !values.is_empty() => Some(values.clone()),
            _ => None,
        };
        let mut form_data = self.engine.compile(CompilerInput {
            table: table.to_string(),
            vanilla_uid: Value::Int(uid),
            command: command.to_string(),
            return_url: Some(current_url.to_string()),
            default_values,
            override_values,
            extra: Array::new(),
        })?;
        let row_uid = form_data
            .at(&["databaseRow", "uid"])
            .cloned()
            .unwrap_or(Value::Null);
        let mut view_id = 0;
        if table == "pages" {
            if command != "new"
                && typo3_backend_utility::php::can_be_interpreted_as_integer(&row_uid)
            {
                view_id = to_int(&row_uid);
            }
        } else if form_data.filled(&["parentPageRow", "uid"]) {
            view_id = form_data.int(&["parentPageRow", "uid"]);
        }
        if command == "edit"
            && let Some(message) = typo3_backend_utility::record::is_record_locked(
                &self.shell.utility(),
                table,
                to_int(&row_uid),
            )?
        {
            view.add_flash_message(&message, "", Severity::Warning, true);
        }
        let element = ElementData {
            title: form_data.string(&["recordTitle"]),
            table: table.to_string(),
            uid: row_uid.clone(),
            pid: form_data
                .at(&["databaseRow", "pid"])
                .filter(|v| !v.is_null())
                .map(to_int)
                .unwrap_or(view_id),
            record: form_data.array(&["databaseRow"]),
            view_id,
            command: command.to_string(),
            user_permission_on_page: form_data.int(&["userPermissionOnPage"]),
        };
        self.elements.push(element.clone());
        if command != "new" {
            lock_record(
                self.shell,
                table,
                &element.uid,
                if table == "tt_content" {
                    element.pid
                } else {
                    0
                },
            )?;
        }
        if let Some(Value::Array(fields)) = self.columns_only.get(&Key::from(table))
            && !fields.is_empty()
        {
            let list: Vec<String> = fields.values().map(to_string).collect();
            form_data.set(&["fieldListToRender"], list.join(","));
        }
        form_data.set(&["renderType"], "formWrapContainer");
        let mut result = self.engine.render(&form_data)?;
        if command == "new" {
            let table_title = htmlspecialchars(&crate::template::record_type_label(
                self.shell,
                table,
                &element.record,
            )?);
            let heading = format!("{} {table_title}", self.sl("core.core:labels.createNew")?);
            result.html = format!("<h1>{heading}</h1>{}", result.html);
        } else {
            let mut title = element.title.clone();
            if title.trim().is_empty() {
                title = format!("[{}]", self.sl("core.core:labels.no_title")?);
            }
            let title = typo3_backend_utility::record::crop_to_title_length(
                &self.shell.utility(),
                &title,
                0,
            );
            let identity =
                crate::template::record_identity(self.shell, table, &element.record, false)?;
            result.html = format!(
                "<h1>{}</h1>{identity}{}",
                htmlspecialchars(&title),
                result.html
            );
        }
        if command == "new" {
            result.html.push_str(&format!(
                "<input type=\"hidden\" name=\"data[{}][{}][pid]\" value=\"{}\" />",
                htmlspecialchars(table),
                htmlspecialchars(&element.uid_string()),
                element.pid
            ));
        }
        let mut unique = Vec::new();
        for file in std::mem::take(&mut result.stylesheet_files) {
            if !unique.contains(&file) {
                unique.push(file);
            }
        }
        result.stylesheet_files = unique;
        Ok(result)
    }

    /// `resolveDocumentTitle()`.
    fn resolve_document_title(&self) -> Result<String, Error> {
        let Some(first) = self.elements.first() else {
            return self.sl("backend.alt_doc:noEditForm");
        };
        let type_label =
            crate::template::record_type_label(self.shell, &first.table, &first.record)?;
        if first.command == "new" {
            return Ok(format!(
                "{} {type_label}",
                self.sl("core.core:labels.createNew")?
            ));
        }
        let count = self.elements.len();
        if count > 1 {
            let arguments: Array = [("count", Value::Int(count as i64))].into_iter().collect();
            let records = self
                .shell
                .language()
                .translate("labels.records", "core.core", &arguments, None)
                .map_err(crate::controller::localization_error)?
                .unwrap_or_default();
            return Ok([
                self.sl("core.core:labels.editMultiple")?,
                type_label,
                records,
            ]
            .join(" · "));
        }
        let mut title = first.title.clone();
        if title.trim().is_empty() {
            title = format!("[{}]", self.sl("core.core:labels.no_title")?);
        }
        let title =
            typo3_backend_utility::record::crop_to_title_length(&self.shell.utility(), &title, 0);
        Ok([title, type_label, format!("#{}", first.uid_string())]
            .into_iter()
            .filter(|part| !part.is_empty() && part != "0")
            .collect::<Vec<_>>()
            .join(" · "))
    }

    /// `createBreadcrumb()` with the `BreadcrumbFactory` and `RecordBreadcrumbProvider`.
    fn create_breadcrumb(
        &self,
        view: &mut ModuleTemplate<'_, '_, '_>,
        variables: &mut Array,
    ) -> Result<(), Error> {
        // without a context: NullContextBreadcrumbProvider
        view.doc_header.breadcrumb = Breadcrumb::Nodes(self.null_breadcrumb()?);
        let Some(first) = &self.first_el else {
            return Ok(());
        };
        if first.table == "sys_file_metadata" && to_int(&first.uid) > 0 {
            let file_uid = match first.record.get(&Key::from("file")) {
                Some(Value::Array(values)) => values.values().next().map(to_int).unwrap_or(0),
                Some(value) => to_int(value),
                None => 0,
            };
            let fal = crate::fal::fal(self.shell)?;
            match typo3_resource::factory::get_file_object(&fal.fal, file_uid, None) {
                Ok(file) => {
                    let folder = file
                        .parent_folder(&fal.fal)
                        .map_err(crate::fal::fal_error)?;
                    variables.insert("moduleContextId", folder.combined_identifier());
                    view.doc_header.breadcrumb =
                        Breadcrumb::Nodes(self.resource_breadcrumb(&fal, &file)?);
                    return Ok(());
                }
                Err(error)
                    if error.is(typo3_resource::class::FILE_DOES_NOT_EXIST)
                        || error.is(typo3_resource::class::INSUFFICIENT_USER_PERMISSIONS) => {}
                Err(error) => return Err(crate::fal::fal_error(error)),
            }
        }
        if self.pageinfo.is_empty() {
            return Ok(());
        }
        let l10n_parent = int_cast(self.pageinfo.get(&Key::from("l10n_parent")));
        let page_uid = self
            .pageinfo
            .get(&Key::from("uid"))
            .cloned()
            .unwrap_or(Value::from(""));
        variables.insert(
            "moduleContextId",
            if l10n_parent != 0 {
                Value::Int(l10n_parent)
            } else {
                page_uid.clone()
            },
        );
        let utility = self.shell.utility();
        let nodes = if first.is_saved_record() {
            if self.elements.len() == 1 {
                // forEditAction()
                match typo3_backend_utility::record::get_record(
                    &utility,
                    &first.table,
                    &Value::Int(to_int(&first.uid)),
                    "*",
                    "",
                    true,
                )? {
                    Some(record) => self.record_breadcrumb(&first.table, &record, Vec::new())?,
                    None => self.null_breadcrumb()?,
                }
            } else {
                // forEditMultipleAction()
                let parent =
                    self.parent_page_record(int_cast(self.pageinfo.get(&Key::from("uid"))))?;
                let label = crate::form_engine::sprintf(
                    &self.sl(&format!("{LOCALLANG_CORE}labels.editMultiple"))?,
                    &[Value::from(self.schema_title(&first.table)?)],
                );
                let icon = self
                    .shell
                    .scope
                    .backend
                    .icon_factory
                    .get_icon_for_record(&first.table, &Array::new(), IconSize::Small)
                    .map_err(crate::view::fluid_error)?;
                let suffix = crate::modules::node(
                    &format!("edit-multiple-{}", first.table),
                    &label,
                    icon.identifier(),
                    None,
                    None,
                    false,
                );
                match parent {
                    Some(parent) => self.record_breadcrumb("pages", &parent, vec![suffix])?,
                    None => {
                        let mut nodes = self.null_breadcrumb()?;
                        nodes.push(suffix);
                        nodes
                    }
                }
            }
        } else {
            // forNewAction()
            let parent = self.parent_page_record(int_cast(self.pageinfo.get(&Key::from("uid"))))?;
            let defaults = match &self.def_vals {
                Value::Array(values) => match values.get(&Key::from(first.table.as_str())) {
                    Some(Value::Array(defaults)) => defaults.clone(),
                    _ => Array::new(),
                },
                _ => Array::new(),
            };
            let label = crate::form_engine::sprintf(
                &self.sl(&format!("{LOCALLANG_CORE}labels.createNew"))?,
                &[Value::from(self.schema_title(&first.table)?)],
            );
            let icon = self
                .shell
                .scope
                .backend
                .icon_factory
                .get_icon_for_record(&first.table, &defaults, IconSize::Small)
                .map_err(crate::view::fluid_error)?;
            let suffix = crate::modules::node(
                &format!("new-{}", first.table),
                &label,
                icon.identifier(),
                Some("overlay-new".to_string()),
                None,
                false,
            );
            match parent {
                Some(parent) => self.record_breadcrumb("pages", &parent, vec![suffix])?,
                None => {
                    let mut nodes = self.null_breadcrumb()?;
                    nodes.push(suffix);
                    nodes
                }
            }
        };
        view.doc_header.breadcrumb = Breadcrumb::Nodes(nodes);
        Ok(())
    }

    /// The title of the schema of a table (`getTitle($languageService->sL(...))`).
    fn schema_title(&self, table: &str) -> Result<String, Error> {
        match self.shell.utility().schema(table) {
            Some(schema) => self.sl(&schema.title()),
            None => Ok(table.to_string()),
        }
    }

    /// `BreadcrumbFactory::getParentPageRecord()`.
    fn parent_page_record(&self, pid: i64) -> Result<Option<Array>, Error> {
        if pid <= 0 {
            return Ok(None);
        }
        typo3_backend_utility::record::get_record(
            &self.shell.utility(),
            "pages",
            &Value::Int(pid),
            "*",
            "",
            true,
        )
    }

    /// `ResourceBreadcrumbProvider::generate()` of a file: its folders from the root, then the
    /// file, linked to the Filelist module.
    fn resource_breadcrumb(
        &self,
        fal: &crate::fal::BackendFal<'_>,
        file: &std::rc::Rc<typo3_resource::File>,
    ) -> Result<Array, Error> {
        if self.module.is_some() {
            return Err(Error::unsupported(
                "the module node of breadcrumbs of file metadata",
            ));
        }
        let mut folders = Vec::new();
        if let Ok(folder) = file.parent_folder(&fal.fal) {
            let mut current = folder.clone();
            folders.push(folder);
            for _ in 0..100 {
                let parent = match current.parent_folder(&fal.fal) {
                    Ok(parent) => parent,
                    Err(error)
                        if error
                            .is(typo3_resource::class::INSUFFICIENT_FOLDER_ACCESS_PERMISSIONS) =>
                    {
                        break;
                    }
                    Err(error) => return Err(crate::fal::fal_error(error)),
                };
                if parent.combined_identifier() == current.combined_identifier() {
                    break;
                }
                folders.push(parent.clone());
                current = parent;
            }
        }
        folders.reverse();
        let mut nodes = Array::new();
        let mut add = |identifiers: Result<(String, Option<String>), Error>,
                       identifier: String,
                       label: String|
         -> Result<(), Error> {
            let Ok(identifiers) = identifiers else {
                return Ok(());
            };
            let icon = crate::fal::icon(self.shell, &identifiers, IconSize::Small)?;
            let parameters: Array = [("id", identifier.as_str())].into_iter().collect();
            nodes.push(crate::modules::node(
                &identifier,
                &label,
                icon.identifier(),
                icon.overlay_icon()
                    .map(|overlay| overlay.identifier().to_string()),
                Some(self.shell.uri("media_management", &parameters)?),
                false,
            ));
            Ok(())
        };
        for folder in &folders {
            let storage = folder.storage();
            let label = if folder.identifier() == storage.root_level_folder(true).identifier() {
                storage.name()
            } else {
                folder.name().to_string()
            };
            add(
                crate::fal::folder_icon_identifiers(&fal.fal, folder, false, false),
                format!("{}:{}", storage.uid(), folder.identifier()),
                label,
            )?;
        }
        add(
            crate::fal::file_icon_identifiers(self.shell, &fal.fal, file),
            format!("{}:{}", file.storage().uid(), file.identifier()),
            file.name(),
        )?;
        Ok(nodes)
    }

    /// `NullContextBreadcrumbProvider::generate()` without a module.
    fn null_breadcrumb(&self) -> Result<Array, Error> {
        let mut nodes = self.module_hierarchy()?;
        if self.shows_root_line() {
            nodes.push(crate::modules::node(
                "0",
                &crate::page::sitename(self.shell.scope),
                "apps-pagetree-root",
                None,
                None,
                false,
            ));
        }
        Ok(nodes)
    }

    /// `shouldShowRootline()`: without a module or for modules of the page tree.
    fn shows_root_line(&self) -> bool {
        self.module.as_ref().is_none_or(|module| {
            self.shell
                .scope
                .backend
                .modules
                .navigation_component(module)
                == "@typo3/backend/tree/page-tree-element"
        })
    }

    /// `buildModuleHierarchy()`: the module and its parents without the main module.
    fn module_hierarchy(&self) -> Result<Array, Error> {
        let mut nodes = Array::new();
        let Some(module) = &self.module else {
            return Ok(nodes);
        };
        let registry = &self.shell.scope.backend.modules;
        let root_line = self.shows_root_line();
        let mut chain = vec![module.clone()];
        while let Some(parent) = chain.last().and_then(|last| registry.parent(last)) {
            chain.push(parent.to_string());
        }
        chain.reverse();
        if chain.len() > 1 {
            chain.remove(0);
        }
        for identifier in &chain {
            let definition = registry.module(identifier).expect("registered module");
            let parameters: Array = if root_line {
                [("id", "0")].into_iter().collect()
            } else {
                Array::new()
            };
            nodes.push(crate::modules::node(
                identifier,
                &self.sl(&definition.title)?,
                &registry.icon_identifier(identifier),
                None,
                Some(self.shell.uri(identifier, &parameters)?),
                true,
            ));
        }
        Ok(nodes)
    }

    /// `RecordBreadcrumbProvider::generate()` with the suffix nodes.
    fn record_breadcrumb(
        &self,
        table: &str,
        record: &Array,
        suffix: Vec<Value>,
    ) -> Result<Array, Error> {
        let scope = self.shell.scope;
        let utility = self.shell.utility();
        let target = self.module.clone().unwrap_or_else(|| "web_layout".into());
        let mut nodes = match &self.module {
            Some(_) => self.module_hierarchy()?,
            None => {
                let mut nodes = Array::new();
                let root: Array = [("id", "0")].into_iter().collect();
                nodes.push(crate::modules::node(
                    "0",
                    &crate::page::sitename(scope),
                    "apps-pagetree-root",
                    None,
                    Some(self.shell.uri(&target, &root)?),
                    false,
                ));
                nodes
            }
        };
        let pid = record.get(&Key::from("pid")).map(to_int).unwrap_or(0);
        let mut root_line = if self.shows_root_line() {
            typo3_authentication::user::be_root_line(&scope.auth(), pid, "", &[])?
        } else {
            Vec::new()
        };
        if !root_line.is_empty() {
            root_line.pop();
            root_line.reverse();
            for page in root_line {
                let Some(uid) = page
                    .get(&Key::from("uid"))
                    .filter(|v| !v.is_null())
                    .cloned()
                else {
                    continue;
                };
                let icon = scope
                    .backend
                    .icon_factory
                    .get_icon_for_record("pages", &page, IconSize::Small)
                    .map_err(crate::view::fluid_error)?;
                let title = page
                    .get(&Key::from("title"))
                    .map(to_string)
                    .unwrap_or_default();
                let parameters: Array = [("id", uid.clone())].into_iter().collect();
                nodes.push(crate::modules::node(
                    &to_string(&uid),
                    &typo3_backend_utility::record::crop_to_title_length(&utility, &title, 0),
                    icon.identifier(),
                    icon.overlay_icon()
                        .map(|overlay| overlay.identifier().to_string()),
                    Some(self.shell.uri(&target, &parameters)?),
                    false,
                ));
            }
        }
        let icon = scope
            .backend
            .icon_factory
            .get_icon_for_record(table, record, IconSize::Small)
            .map_err(crate::view::fluid_error)?;
        let title =
            typo3_backend_utility::record::get_record_title(&utility, table, record, false, false)?;
        let uid = record
            .get(&Key::from("uid"))
            .map(to_string)
            .unwrap_or_default();
        let url = if table == "pages" {
            let parameters: Array = [("id", uid.as_str())].into_iter().collect();
            Some(self.shell.uri(&target, &parameters)?)
        } else {
            None
        };
        nodes.push(crate::modules::node(
            &uid,
            &typo3_backend_utility::record::crop_to_title_length(&utility, &title, 0),
            icon.identifier(),
            icon.overlay_icon()
                .map(|overlay| overlay.identifier().to_string()),
            url,
            false,
        ));
        for node in suffix {
            nodes.push(node);
        }
        Ok(nodes)
    }
}

impl Controller<'_, '_, '_> {
    /// `getButtons()`.
    fn get_buttons(
        &mut self,
        view: &mut ModuleTemplate<'_, '_, '_>,
        current_editing_url: &str,
        document_title: &str,
    ) -> Result<(), Error> {
        view.doc_header.automatic_reload_button = false;
        if let Some(main) = self.first_el.clone() {
            let utility = self.shell.utility();
            let schema = utility.schema(&main.table).expect("table schema");
            // registerCloseButtonToButtonBar()
            let close = GenericButton {
                tag: "button".into(),
                attributes: Attributes::from([("type", "button".to_string())]),
                classes: "t3js-editform-close".into(),
                label: self.sl(&format!("{LOCALLANG_CORE}rm.closeDoc"))?,
                show_label_text: true,
                ..Default::default()
            }
            .with_icon(self.engine.icon("actions-close", IconSize::Small)?);
            view.doc_header
                .add_button(Button::Generic(close), "left", 1);
            if self.number_of_errors == 0 && !schema.is_read_only() {
                let mut title = self.sl(&format!("{LOCALLANG_CORE}cm.save"))?;
                if title.is_empty() {
                    title = "Save".into();
                }
                let save = InputButton {
                    name: "_savedok".into(),
                    value: "1".into(),
                    title,
                    form: "EditDocumentController".into(),
                    show_label_text: true,
                    ..Default::default()
                }
                .with_icon(self.engine.icon("actions-document-save", IconSize::Small)?);
                view.doc_header.add_button(Button::Input(save), "left", 2);
                self.register_view_button(view)?;
                if main.command != "new" {
                    let language_field = schema.language_field();
                    let mut language_id = 0;
                    if main.is_saved_record()
                        && schema.is_language_aware()
                        && let Some(field) = &language_field
                        && main
                            .record
                            .get(&Key::from(field.as_str()))
                            .is_some_and(|v| !v.is_null())
                    {
                        language_id = int_cast(main.record.get(&Key::from(field.as_str())));
                    } else if let Value::Array(def_vals) = &self.def_vals
                        && let Some(value) = def_vals
                            .at(&[&main.table, "sys_language_uid"])
                            .filter(|v| !v.is_null())
                    {
                        language_id = to_int(value);
                    }
                    let mut l10n_parent = 0;
                    if schema.is_language_aware()
                        && let Some(pointer) = schema.translation_origin_pointer_field()
                        && let Some(value) = main
                            .record
                            .get(&Key::from(pointer.as_str()))
                            .filter(|v| !v.is_null())
                    {
                        let mut value = value.clone();
                        if let Value::Array(values) = value.clone() {
                            value = values
                                .values()
                                .next()
                                .cloned()
                                .unwrap_or(Value::Bool(false));
                        }
                        if let Value::Array(values) = value.clone()
                            && let Some(uid) =
                                values.get(&Key::from("uid")).filter(|v| !v.is_null())
                        {
                            value = uid.clone();
                        }
                        l10n_parent = int_cast(Some(&value));
                    }
                    let can_create_new_or_duplicate = if main.table == "tt_content" {
                        // isInconsistentLanguageHandlingAllowed() reads a key the TSconfig does
                        // not have ("mod" instead of "mod."): always false
                        self.is_page_content_free_translation_mode(&main, language_id)?
                    } else {
                        language_id == 0 || l10n_parent == 0
                    };
                    if can_create_new_or_duplicate {
                        self.register_new_button(view)?;
                        self.register_duplication_button(view)?;
                    }
                }
                if main.is_saved_record() {
                    self.register_history_button(view, current_editing_url)?;
                    self.register_delete_button(view)?;
                }
                self.register_columns_only_button(view, current_editing_url)?;
            }
        }
        self.register_info_button(view)?;
        self.register_open_in_new_window_button(view)?;
        // registerShortcutButtonToButtonBar()
        if self.return_url != self.close_url()? {
            let arguments = self.url_query_params_for_current_request();
            view.set_shortcut_context("record_edit", document_title, &arguments)?;
        }
        Ok(())
    }

    /// `isPageContentFreeTranslationMode()` with `getFreeTranslationMode()`.
    fn is_page_content_free_translation_mode(
        &self,
        element: &ElementData,
        language_id: i64,
    ) -> Result<bool, Error> {
        if element.table != "tt_content" {
            return Ok(false);
        }
        let page = int_cast(self.pageinfo.get(&Key::from("uid")));
        let column = if element.is_saved_record() {
            int_cast(element.record.get(&Key::from("colPos")))
        } else {
            match &self.def_vals {
                Value::Array(values) => int_cast(values.at(&["tt_content", "colPos"])),
                _ => 0,
            }
        };
        let workspace = self.user(|user| user.workspace.max(0));
        let mut restrictions = typo3_database::Restrictions::default();
        restrictions.add(typo3_database::Restriction::Deleted);
        restrictions.add(typo3_database::Restriction::Workspace {
            workspace_id: workspace,
            include_all_versioned_records: false,
        });
        let mut query = self.shell.scope.database.query_builder(restrictions);
        let page = query.create_named_parameter(page);
        let language = query.create_named_parameter(language_id);
        let column = query.create_named_parameter(column);
        let zero = query.create_named_parameter(0);
        let expression = query.expr();
        let conditions = vec![
            expression.eq("pid", &page),
            expression.eq("sys_language_uid", &language),
            expression.eq("colPos", &column),
            expression.gt("l18n_parent", &zero),
        ];
        query.select(&["uid"]).from("tt_content", None);
        for condition in conditions {
            query.and_where(condition);
        }
        let connected = query
            .fetch_all()
            .map_err(typo3_authentication::database::database_error)?
            .len();
        // the count of standalone translations is never negative
        Ok(connected == 0)
    }

    /// `registerViewButtonToButtonBar()`.
    fn register_view_button(&self, view: &mut ModuleTemplate<'_, '_, '_>) -> Result<(), Error> {
        let Some(first) = &self.first_el else {
            return Ok(());
        };
        if first.view_id == 0 || first.table.is_empty() {
            return Ok(());
        }
        let option = self.ts_config_option(&first.table, "saveDocView", "")?;
        if option.is_empty() || option == "0" {
            return Ok(());
        }
        let page_id = if self.pop_view_id != 0 {
            self.pop_view_id
        } else {
            first.view_id
        };
        let Some(url) = crate::record_list::record_preview_uri(
            self.shell,
            &first.table,
            &first.record,
            page_id,
        )?
        else {
            return Ok(());
        };
        let mut button = LinkButton {
            href: url,
            title: self.sl(&format!("{LOCALLANG_CORE}rm.viewDoc"))?,
            icon: Some(self.engine.icon("actions-view", IconSize::Small)?),
            classes: "t3js-editform-view".into(),
            show_label_text: true,
            ..Default::default()
        };
        if !first.is_saved_record() && first.table == "pages" {
            button.attributes.set("data-is-new", "");
        }
        view.doc_header.add_button(Button::Link(button), "left", 3);
        Ok(())
    }

    /// `registerNewButtonToButtonBar()`.
    fn register_new_button(&self, view: &mut ModuleTemplate<'_, '_, '_>) -> Result<(), Error> {
        let Some(first) = &self.first_el else {
            return Ok(());
        };
        if first.table.is_empty() || first.table == "sys_file_metadata" {
            return Ok(());
        }
        let option = self.ts_config_option(&first.table, "saveDocNew", "")?;
        if option.is_empty() || option == "0" {
            return Ok(());
        }
        let mut attributes = Attributes::from([("type", "button".to_string())]);
        if !first.is_saved_record() {
            attributes.set("data-is-new", "");
        }
        let button = GenericButton {
            tag: "button".into(),
            attributes,
            show_label_text: true,
            label: self.sl(&format!("{LOCALLANG_CORE}rm.newDoc"))?,
            classes: "t3js-editform-new".into(),
            ..Default::default()
        }
        .with_icon(self.engine.icon("actions-plus", IconSize::Small)?);
        view.doc_header
            .add_button(Button::Generic(button), "left", 4);
        Ok(())
    }

    /// `registerDuplicationButtonToButtonBar()`.
    fn register_duplication_button(
        &self,
        view: &mut ModuleTemplate<'_, '_, '_>,
    ) -> Result<(), Error> {
        if self.elements.len() != 1 {
            return Ok(());
        }
        let Some(first) = &self.first_el else {
            return Ok(());
        };
        if first.table.is_empty() || first.table == "sys_file_metadata" {
            return Ok(());
        }
        let option = self.ts_config_option(&first.table, "showDuplicate", "")?;
        if option.is_empty() || option == "0" {
            return Ok(());
        }
        let mut attributes = Attributes::from([("type", "button".to_string())]);
        if !first.is_saved_record() {
            attributes.set("data-is-new", "");
        }
        let button = GenericButton {
            tag: "button".into(),
            attributes,
            show_label_text: true,
            label: self.sl(&format!("{LOCALLANG_CORE}rm.duplicateDoc"))?,
            classes: "t3js-editform-duplicate".into(),
            ..Default::default()
        }
        .with_icon(
            self.engine
                .icon("actions-document-duplicates-select", IconSize::Small)?,
        );
        view.doc_header
            .add_button(Button::Generic(button), "left", 5);
        Ok(())
    }

    /// `registerDeleteButtonToButtonBar()`.
    fn register_delete_button(&self, view: &mut ModuleTemplate<'_, '_, '_>) -> Result<(), Error> {
        if self.elements.len() != 1 {
            return Ok(());
        }
        let Some(first) = self.first_el.clone() else {
            return Ok(());
        };
        if !first.is_saved_record() {
            return Ok(());
        }
        // getDisableDelete()
        let disable_delete = if first.table == "sys_file_metadata" {
            int_cast(first.record.get(&Key::from("sys_language_uid"))) == 0
        } else {
            let option = self.ts_config_option(&first.table, "disableDelete", "")?;
            !option.is_empty() && option != "0"
        };
        if disable_delete {
            return Ok(());
        }
        let user_id = self.user(|user| user.user_id()).unwrap_or(0);
        if first.table == "be_users" && to_int(&first.uid) == user_id {
            return Ok(());
        }
        if !first.has_delete_access() {
            return Ok(());
        }
        let mut return_url = self.ret_url.clone();
        if first.table == "pages"
            && let Some(parsed) = typo3_site::uri::parse_url(&return_url)
        {
            let entry_path =
                crate::application::backend_path_from_request(self.shell.scope, self.request);
            let route_path = parsed.path.unwrap_or_default().replace(&entry_path, "");
            let id = query_parameter(&parsed.query.unwrap_or_default(), "id");
            if !route_path.is_empty()
                && let Some(id) = id
                && first.uid_string() == id
                && let Some(route) = self.shell.scope.backend.router.match_path(&route_path)
            {
                let parameters: Array = [("id", 0)].into_iter().collect();
                return_url = self.shell.uri(&route.identifier, &parameters)?;
            }
        }
        if first.table == "sys_file" {
            return Err(Error::unsupported(
                "deleting files from the record form (FAL)",
            ));
        }
        let utility = self.shell.utility();
        let references = typo3_backend_utility::record::reference_count(
            &utility,
            &first.table,
            to_int(&first.uid),
        )?;
        let reference_message = if references > 0 {
            crate::form_engine::sprintf(
                &self.sl(&format!("{LOCALLANG_CORE}labels.referencesToRecord"))?,
                &[Value::from(references.to_string())],
            )
        } else {
            String::new()
        };
        let record: Array = [
            ("uid", Value::Int(to_int(&first.uid))),
            ("pid", Value::Int(first.pid)),
        ]
        .into_iter()
        .collect();
        let translations =
            typo3_backend_utility::record::record_translations(&utility, &first.table, &record)?
                .len();
        let translation_message = if translations > 0 {
            crate::form_engine::sprintf(
                &self.sl(&format!("{LOCALLANG_CORE}labels.translationsOfRecord"))?,
                &[Value::Int(translations as i64)],
            )
        } else {
            String::new()
        };
        let mut command = Array::new();
        command.set_at(&[&first.table, &first.uid_string(), "delete"], "1");
        let parameters: Array = [
            ("cmd", Value::Array(command)),
            ("redirect", Value::from(return_url)),
        ]
        .into_iter()
        .collect();
        let delete_url = self.shell.uri("tce_db", &parameters)?;
        let mut record_info = first.title.clone();
        if utility.shall_display_debug_information() {
            record_info.push_str(&format!(" [{}:{}]", first.table, first.uid_string()));
        }
        let mut attributes = Attributes::new();
        attributes.set("data-uid", first.uid_string());
        attributes.set("data-table", first.table.clone());
        attributes.set("data-record-info", record_info.trim().to_string());
        attributes.set("data-reference-count-message", reference_message);
        attributes.set("data-translation-count-message", translation_message);
        let button = LinkButton {
            href: delete_url,
            title: self.sl(&format!("{LOCALLANG_ALT_DOC}deleteItem"))?,
            icon: Some(self.engine.icon("actions-edit-delete", IconSize::Small)?),
            classes: "t3js-editform-delete-record".into(),
            show_label_text: true,
            attributes,
            ..Default::default()
        };
        view.doc_header.add_button(Button::Link(button), "left", 6);
        Ok(())
    }

    /// `registerInfoButtonToButtonBar()`.
    fn register_info_button(&self, view: &mut ModuleTemplate<'_, '_, '_>) -> Result<(), Error> {
        if self.elements.len() != 1 {
            return Ok(());
        }
        let Some(first) = &self.first_el else {
            return Ok(());
        };
        if !first.is_saved_record() {
            return Ok(());
        }
        let button = GenericButton {
            label: self.sl(
                "LLL:EXT:core/Resources/Private/Language/locallang_mod_web_list.xlf:showInfo",
            )?,
            attributes: Attributes::from([
                ("type", "button".to_string()),
                (
                    "data-dispatch-action",
                    "TYPO3.InfoWindow.showItem".to_string(),
                ),
                (
                    "data-dispatch-args-list",
                    format!("{},{}", first.table, first.uid_string()),
                ),
            ]),
            ..Default::default()
        }
        .with_icon(self.engine.icon("actions-document-info", IconSize::Small)?);
        view.doc_header
            .add_button(Button::Generic(button), "right", 2);
        Ok(())
    }

    /// `registerHistoryButtonToButtonBar()`.
    fn register_history_button(
        &self,
        view: &mut ModuleTemplate<'_, '_, '_>,
        current_editing_url: &str,
    ) -> Result<(), Error> {
        if self.elements.len() != 1 {
            return Ok(());
        }
        let Some(first) = &self.first_el else {
            return Ok(());
        };
        if first.table.is_empty() {
            return Ok(());
        }
        let option = self.ts_config_option(&first.table, "showHistory", "1")?;
        if option.is_empty() || option == "0" {
            return Ok(());
        }
        let parameters: Array = [
            ("element", format!("{}:{}", first.table, first.uid_string())),
            ("returnUrl", current_editing_url.to_string()),
        ]
        .into_iter()
        .collect();
        let button = LinkButton {
            href: self.shell.uri("record_history", &parameters)?,
            title: self.sl(&format!("{LOCALLANG_ALT_DOC}recordHistory"))?,
            icon: Some(
                self.engine
                    .icon("actions-document-history-open", IconSize::Small)?,
            ),
            ..Default::default()
        };
        view.doc_header.add_button(Button::Link(button), "right", 1);
        Ok(())
    }

    /// `registerColumnsOnlyButtonToButtonBar()`.
    fn register_columns_only_button(
        &self,
        view: &mut ModuleTemplate<'_, '_, '_>,
        current_editing_url: &str,
    ) -> Result<(), Error> {
        if self.elements.len() != 1 || self.columns_only.is_empty() {
            return Ok(());
        }
        let url = match current_editing_url.split_once('?') {
            Some((path, query)) => format!("{path}?{query}&columnsOnly="),
            None => format!("{current_editing_url}?&columnsOnly="),
        };
        let button = LinkButton {
            href: url,
            title: self.sl(&format!("{LOCALLANG_ALT_DOC}editWholeRecord"))?,
            icon: Some(self.engine.icon("actions-open", IconSize::Small)?),
            show_label_text: true,
            ..Default::default()
        };
        view.doc_header.add_button(Button::Link(button), "left", 7);
        Ok(())
    }

    /// `registerOpenInNewWindowButtonToButtonBar()`.
    fn register_open_in_new_window_button(
        &self,
        view: &mut ModuleTemplate<'_, '_, '_>,
    ) -> Result<(), Error> {
        let close_url = self.close_url()?;
        if self.return_url == close_url {
            return Ok(());
        }
        let mut arguments = self.url_query_params_for_current_request();
        arguments.insert("returnUrl", close_url.as_str());
        let request_uri = self.shell.uri("record_edit", &arguments)?;
        let window_arguments: Array = [
            Value::from(request_uri.as_str()),
            Value::Bool(true),
            Value::from(typo3_datahandler::php::md5(request_uri.as_bytes())),
            Value::from("width=670,height=500,status=0,menubar=0,scrollbars=1,resizable=1"),
        ]
        .into_iter()
        .collect();
        let button = GenericButton {
            tag: "button".into(),
            label: self.sl(&format!("{LOCALLANG_CORE}labels.openInNewWindow"))?,
            attributes: Attributes::from([
                ("type", "button".to_string()),
                (
                    "data-dispatch-action",
                    "TYPO3.WindowManager.localOpen".to_string(),
                ),
                (
                    "data-dispatch-args",
                    htmlspecialchars(&crate::shell::json_for_html_attribute(&Value::Array(
                        window_arguments,
                    ))),
                ),
            ]),
            ..Default::default()
        }
        .with_icon(self.engine.icon("actions-window-open", IconSize::Small)?);
        view.doc_header
            .add_button(Button::Generic(button), "right", 3);
        Ok(())
    }

    /// `getUrlQueryParamsForCurrentRequest()`.
    fn url_query_params_for_current_request(&self) -> Array {
        let mut arguments = Array::new();
        for name in [
            "edit",
            "defVals",
            "overrideVals",
            "columnsOnly",
            "returnNewPageId",
            "module",
        ] {
            if let Some(value) = self
                .request
                .query
                .get(&Key::from(name))
                .filter(|v| v.to_bool())
            {
                arguments.insert(name, value.clone());
            }
        }
        arguments
    }

    /// `languageSwitch()`.
    fn language_switch(
        &self,
        view: &mut ModuleTemplate<'_, '_, '_>,
        element: &ElementData,
    ) -> Result<(), Error> {
        let utility = self.shell.utility();
        let Some(schema) = utility.schema(&element.table) else {
            return Ok(());
        };
        if !schema.is_language_aware() {
            return Ok(());
        }
        let language_field = schema.language_field().unwrap_or_default();
        let pointer_field = schema
            .translation_origin_pointer_field()
            .unwrap_or_default();
        let table = element.table.as_str();
        if !self.user(|user| user.check("tables_modify", table)) {
            return Ok(());
        }
        let uid = to_int(&element.uid);
        let mut available = if table == "pages" {
            let parent = match element.record.get(&Key::from(pointer_field.as_str())) {
                Some(Value::Array(values)) => values
                    .values()
                    .next()
                    .cloned()
                    .unwrap_or(Value::Bool(false)),
                Some(value) => value.clone(),
                None => Value::Int(0),
            };
            let id = if parent.to_bool() {
                int_cast(Some(&parent))
            } else {
                uid
            };
            self.languages(id, table)?
        } else {
            self.languages(element.pid, table)?
        };
        if available.contains_key(&0) && !self.user(|user| user.check_language_access(0)) {
            available.shift_remove(&0);
        }
        if available.len() <= 1 {
            return Ok(());
        }
        let fields = format!("uid,{language_field},{pointer_field}");
        let Some(current) = typo3_backend_utility::record::get_record(
            &utility,
            table,
            &Value::Int(uid),
            &fields,
            "",
            true,
        )?
        else {
            return Err(Error::unsupported(
                "the language switch of a missing record",
            ));
        };
        let current_language = int_cast(current.get(&Key::from(language_field.as_str())));
        if current_language <= -1 {
            return Ok(());
        }
        let current_pointer = current
            .get(&Key::from(pointer_field.as_str()))
            .cloned()
            .unwrap_or(Value::Null);
        let mut rows_by_language: indexmap::IndexMap<i64, Option<Array>> =
            indexmap::IndexMap::new();
        if current_language != 0 && current_pointer.to_bool() {
            let default = typo3_backend_utility::record::get_record(
                &utility,
                table,
                &Value::Int(to_int(&current_pointer)),
                &fields,
                "",
                true,
            )?;
            rows_by_language.insert(0, default);
        } else {
            rows_by_language.insert(current_language, Some(current.clone()));
        }
        let default_uid = rows_by_language
            .get(&0)
            .and_then(|row| row.as_ref())
            .and_then(|row| row.get(&Key::from("uid")))
            .filter(|v| !v.is_null())
            .cloned();
        if current_pointer.to_bool() || current_language == 0 {
            let workspace = self.user(|user| user.workspace.max(0));
            let mut restrictions = typo3_database::Restrictions::default();
            restrictions.add(typo3_database::Restriction::Deleted);
            restrictions.add(typo3_database::Restriction::Workspace {
                workspace_id: workspace,
                include_all_versioned_records: false,
            });
            let mut query = self.shell.scope.database.query_builder(restrictions);
            let pid = query.create_named_parameter(element.pid);
            let zero = query.create_named_parameter(0);
            let parent =
                query.create_named_parameter(default_uid.as_ref().map(to_int).unwrap_or(0));
            let expression = query.expr();
            let conditions = vec![
                expression.eq("pid", &pid),
                expression.gt(&language_field, &zero),
                expression.eq(&pointer_field, &parent),
            ];
            query
                .select(&["uid", language_field.as_str(), pointer_field.as_str()])
                .from(table, None);
            for condition in conditions {
                query.and_where(condition);
            }
            for row in query
                .fetch_all()
                .map_err(typo3_authentication::database::database_error)?
            {
                let row = typo3_authentication::row_to_array(&row);
                rows_by_language.insert(
                    int_cast(row.get(&Key::from(language_field.as_str()))),
                    Some(row),
                );
            }
        }
        let mut button = DropDownButton {
            label: self.sl("core.core:labels.language")?,
            show_active_label_text: true,
            show_label_text: true,
            ..Default::default()
        };
        let mut existing_items = Vec::new();
        let mut new_items = Vec::new();
        let columns_only = self
            .columns_only
            .get(&Key::from(table))
            .filter(|v| v.to_bool())
            .cloned();
        for (language_id, language) in &available {
            let label = language.title.clone();
            let mut add_option = true;
            let mut link = String::new();
            match rows_by_language.get(language_id) {
                None => {
                    if columns_only.is_some() || default_uid.is_none() {
                        add_option = false;
                    }
                }
                Some(row) => {
                    let row_uid = row
                        .as_ref()
                        .and_then(|row| row.get(&Key::from("uid")))
                        .map(to_string)
                        .unwrap_or_default();
                    let mut parameters: Array = [
                        (format!("edit[{table}][{row_uid}]"), Value::from("edit")),
                        (
                            "module".to_string(),
                            Value::from(self.module.clone().unwrap_or_default()),
                        ),
                        ("returnUrl".to_string(), Value::from(self.ret_url.as_str())),
                    ]
                    .into_iter()
                    .map(|(key, value)| (Key::from(key.as_str()), value))
                    .collect();
                    if let Some(columns) = &columns_only {
                        let mut value = Array::new();
                        value.insert(table, columns.clone());
                        parameters.insert("columnsOnly", Value::Array(value));
                    }
                    if table == "pages" {
                        let mut value = Array::new();
                        value.set_at(&["pages", "sys_language_uid"], *language_id);
                        parameters.insert("overrideVals", Value::Array(value));
                    }
                    link = self.shell.uri("record_edit", &parameters)?;
                }
            }
            if !add_option {
                continue;
            }
            if link.is_empty() {
                let mut item = DropDownItem::new(DropDownKind::Item).with_label(label);
                item.tag = "typo3-backend-localization-button".into();
                item.attributes = Attributes::from([
                    ("record-type", table.to_string()),
                    (
                        "record-uid",
                        default_uid.as_ref().map(to_string).unwrap_or_default(),
                    ),
                    ("target-language", language_id.to_string()),
                ]);
                if !self.return_url.is_empty() && self.return_url != "0" {
                    item.attributes.set("return-url", self.return_url.clone());
                }
                if !language.flag_icon.is_empty() && language.flag_icon != "0" {
                    item = item.with_icon(self.engine.icon(&language.flag_icon, IconSize::Medium)?);
                }
                new_items.push(item);
            } else {
                let mut item = DropDownItem::new(DropDownKind::Radio)
                    .with_label(label)
                    .with_href(link)
                    .with_active(*language_id == current_language);
                if !language.flag_icon.is_empty() && language.flag_icon != "0" {
                    item = item.with_icon(self.engine.icon(&language.flag_icon, IconSize::Medium)?);
                }
                existing_items.push(item);
            }
        }
        button.items.extend(existing_items);
        if !new_items.is_empty() {
            button.items.push(DropDownItem::new(DropDownKind::Divider));
            button.items.push(
                DropDownItem::new(DropDownKind::Header)
                    .with_label(self.sl("core.core:labels.new_page_translation")?),
            );
            button.items.extend(new_items);
        }
        view.doc_header.language_selector = Some(Button::DropDown(button));
        Ok(())
    }

    /// `getLanguages($id, $table)`.
    fn languages(
        &self,
        id: i64,
        table: &str,
    ) -> Result<indexmap::IndexMap<i64, crate::record_list::translation::SystemLanguage>, Error>
    {
        let mut id = id;
        let page_id = if id < 0 && table != "pages" {
            match self
                .pageinfo
                .get(&Key::from("uid"))
                .filter(|v| !v.is_null())
            {
                Some(uid) => to_int(uid),
                None => typo3_backend_utility::record::get_record(
                    &self.shell.utility(),
                    table,
                    &Value::Int(id.abs()),
                    "*",
                    "",
                    true,
                )?
                .and_then(|record| record.get(&Key::from("pid")).map(to_int))
                .unwrap_or(0),
            }
        } else {
            if table == "pages" && id > 0 {
                let record = typo3_backend_utility::record::get_record(
                    &self.shell.utility(),
                    "pages",
                    &Value::Int(id),
                    "*",
                    "",
                    true,
                )?
                .unwrap_or_default();
                let original = int_cast(record.get(&Key::from("t3ver_oid")));
                id = if original != 0 {
                    original
                } else {
                    int_cast(record.get(&Key::from("uid")))
                };
            }
            id
        };
        let mut all = crate::record_list::translation::system_languages(self.shell, page_id)?;
        all.shift_remove(&-1);
        if table != "pages" && id > 0 {
            let mut available = indexmap::IndexMap::new();
            if let Some(default) = all.get(&0) {
                available.insert(0, default.clone());
            }
            let workspace = self.user(|user| user.workspace.max(0));
            let mut restrictions = typo3_database::Restrictions::default();
            restrictions.add(typo3_database::Restriction::Deleted);
            restrictions.add(typo3_database::Restriction::Workspace {
                workspace_id: workspace,
                include_all_versioned_records: false,
            });
            let mut query = self.shell.scope.database.query_builder(restrictions);
            let parameter = query.create_named_parameter(page_id);
            let condition = query.expr().eq("l10n_parent", &parameter);
            query
                .select(&["*"])
                .from("pages", None)
                .and_where(condition);
            let mut translated: indexmap::IndexMap<i64, Array> = indexmap::IndexMap::new();
            if page_id != 0 {
                for row in query
                    .fetch_all()
                    .map_err(typo3_authentication::database::database_error)?
                {
                    let row = typo3_authentication::row_to_array(&row);
                    if int_cast(row.get(&Key::from("t3ver_state"))) == 2 {
                        continue;
                    }
                    translated.insert(int_cast(row.get(&Key::from("sys_language_uid"))), row);
                }
            }
            for row in translated.values() {
                let language_id = int_cast(row.get(&Key::from("sys_language_uid")));
                if let Some(language) = all.get(&language_id) {
                    available.insert(language_id, language.clone());
                }
            }
            return Ok(available);
        }
        Ok(all)
    }
}

/// The value of a top-level parameter of a query string as `parse_str()` reads it (the last
/// occurrence wins), `None` when it is missing or nested.
fn query_parameter(query: &str, name: &str) -> Option<String> {
    let mut found = None;
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let decode = |text: &str| {
            String::from_utf8_lossy(&typo3_routing::php::rawurldecode(
                text.replace('+', " ").as_bytes(),
            ))
            .into_owned()
        };
        if decode(key) == name {
            found = Some(decode(value));
        }
    }
    found
}

/// `BackendUtility::lockRecords($table, $uid, $pid)`.
pub(crate) fn lock_record(
    shell: &Shell<'_, '_>,
    table: &str,
    uid: &Value,
    pid: i64,
) -> Result<(), Error> {
    let (user_id, username) = {
        let user = shell.scope.user.borrow();
        let user = user.as_ref().expect("backend user");
        (
            user.user_id(),
            user.user_field("username")
                .map(to_string)
                .unwrap_or_default(),
        )
    };
    let Some(user_id) = user_id else {
        return Ok(());
    };
    if table.is_empty() || !uid.to_bool() {
        return Ok(());
    }
    shell.scope.database.execute(
        "INSERT INTO \"sys_lockedrecords\" (\"userid\", \"feuserid\", \"tstamp\", \"record_table\", \"record_uid\", \"username\", \"record_pid\") VALUES (:userid, :feuserid, :tstamp, :record_table, :record_uid, :username, :record_pid)",
        &[
            ("userid", typo3_database::Value::Int(user_id)),
            ("feuserid", typo3_database::Value::Int(0)),
            ("tstamp", typo3_database::Value::Int(shell.scope.globals.exec_time)),
            ("record_table", typo3_database::Value::Text(table.to_string())),
            ("record_uid", typo3_database::Value::Int(to_int(uid))),
            ("username", typo3_database::Value::Text(username)),
            ("record_pid", typo3_database::Value::Int(pid)),
        ],
    )
}
