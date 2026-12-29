//! The TypoScript modules: `web_ts` of `typo3/cms-tstemplate` (`AbstractTemplateModuleController`
//! and its controllers) and `pagetsconfig` of `typo3/cms-backend`.

mod active;
mod analyzer;
mod constant_comments;
mod constant_editor;
mod info_modify;
pub(crate) mod page_ts_config;
mod records;
pub(crate) mod view;

use std::collections::HashMap;

use typo3_authentication::user::be_root_line;
use typo3_backend_utility::php::{get, get_int, get_string};
use typo3_backend_utility::record::{get_record_title, read_page_access};
use typo3_database::{Order, Restriction, Restrictions, Visibility};
use typo3_frontend::Response;
use typo3_php::{Array, Key, Value};
use typo3_typoscript::include_tree::{IncludeTree, SiteTypoScript, SysTemplateRow, TreeType};
use typo3_typoscript::{include_tree, lossless, sys_template_repository};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::data_handler::{data_handler_error, with_data_handler};
use crate::page_context::BackendSite;
use crate::php::{to_int, to_string};
use crate::shell::Shell;
use crate::template::{Breadcrumb, Menu, ModuleTemplate};

const RECORDS_OVERVIEW: &str = "web_typoscript_recordsoverview";

/// The actions of the controllers in `TYPO3\CMS\Tstemplate\Controller`.
pub(crate) fn dispatch(
    scope: &Scope<'_>,
    request: &BackendRequest,
    target: &str,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let mut module = Module::new(&shell);
    match target {
        "TemplateRecordsOverviewController::handleRequest" => records::handle_request(&module),
        "InfoModifyController::handleRequest" => info_modify::handle_request(&mut module),
        "ConstantEditorController::handleRequest" => constant_editor::handle_request(&mut module),
        "TemplateAnalyzerController::indexAction" => analyzer::index_action(&mut module),
        "TemplateAnalyzerController::sourceAction" => analyzer::source_action(&module),
        "TemplateAnalyzerController::sourceWithIncludesAction" => {
            analyzer::source_with_includes_action(&module)
        }
        "ActiveTypoScriptController::indexAction" => active::index_action(&mut module),
        "ActiveTypoScriptController::editAction" => active::edit_action(&mut module),
        "ActiveTypoScriptController::updateAction" => active::update_action(&module),
        other => Err(Error::unsupported(format!("the controller {other}"))),
    }
}

fn exception(class: &str, code: i64, message: &str) -> Error {
    Error::exception(class, code, message)
}

fn typoscript_error(error: typo3_typoscript::Error) -> Error {
    exception("RuntimeException", error.code as i64, &error.message)
}

/// An argument of the wrong type under strict types.
fn type_error(what: &str) -> Error {
    Error::engine(format!("{what} must be of type string, array given"))
}

/// A module request.
struct Module<'h, 's, 'a> {
    shell: &'h Shell<'s, 'a>,
    /// `$currentModule->getIdentifier()`.
    identifier: String,
    /// `(int)($queryParams['id'] ?? 0)`.
    page_uid: i64,
    /// The `moduleData` attribute.
    data: Array,
}

impl<'h, 's, 'a> Module<'h, 's, 'a> {
    fn new(shell: &'h Shell<'s, 'a>) -> Self {
        Self {
            shell,
            identifier: shell.request.module.clone().unwrap_or_default(),
            page_uid: get_int(&shell.request.query, "id"),
            data: crate::modules::module_data_of(shell.request),
        }
    }

    fn query(&self, name: &str) -> Option<&Value> {
        get(&self.shell.request.query, name)
    }

    fn body(&self, name: &str) -> Option<&Value> {
        self.shell
            .request
            .body
            .as_ref()
            .and_then(|body| get(body, name))
    }

    /// `readPageAccess($pageUid, '1=1')`.
    fn page_record(&self, page_uid: i64) -> Result<Option<Array>, Error> {
        read_page_access(&self.shell.utility(), page_uid, "1=1")
    }

    fn redirect(&self, route: &str, parameters: &Array) -> Result<Response, Error> {
        Ok(Response::redirect(
            &self.shell.uri(route, parameters)?,
            302,
            &[],
        ))
    }

    fn redirect_to_page(&self, route: &str) -> Result<Response, Error> {
        let parameters: Array = [("id", self.page_uid)].into_iter().collect();
        self.redirect(route, &parameters)
    }

    /// The page is gone: the overview opens and the page tree reloads.
    fn redirect_without_page(&self, overview: &str) -> Result<Response, Error> {
        crate::data_handler::set_update_signal(self.shell, "updatePageTree", Value::from(""))?;
        self.redirect(overview, &Array::new())
    }

    fn data(&self, name: &str) -> Option<&Value> {
        get(&self.data, name)
    }

    /// `(array)$moduleData->get($name)`.
    fn data_array(&self, name: &str) -> Array {
        match self.data(name) {
            Some(Value::Array(value)) => value.clone(),
            Some(value) => [value.clone()].into_iter().collect(),
            None => Array::new(),
        }
    }

    /// `$moduleData->set()` and `pushModuleData()`.
    fn save_data(&mut self, name: &str, value: Value) -> Result<(), Error> {
        self.data.insert(name, value);
        let scope = self.shell.scope;
        let mut user = scope.user.borrow_mut();
        let user = user.as_mut().expect("backend user");
        let data = Value::Array(self.data.clone());
        user.push_module_data(&scope.auth(), &self.identifier, data, false)
    }

    /// The view of the module with its title, the breadcrumb of the page and the module menu.
    fn view(
        &self,
        page: &Array,
        title_context: &str,
        menu: bool,
    ) -> Result<ModuleTemplate<'h, 's, 'a>, Error> {
        let shell = self.shell;
        let registry = &shell.scope.backend.modules;
        let mut view = ModuleTemplate::new(shell, &self.identifier)?;
        view.shared_icons = true;
        let title = registry
            .module(&self.identifier)
            .map(|module| module.title.clone())
            .unwrap_or_default();
        view.set_title(&shell.sl(&title)?, title_context);
        if get(page, "uid").is_some() {
            view.doc_header.breadcrumb = Breadcrumb::Page(page.clone());
        }
        if menu {
            view.doc_header.menu = self.menu()?;
        }
        Ok(view)
    }

    /// `makeDocHeaderModuleMenu(['id' => $pageUid])`.
    fn menu(&self) -> Result<Option<Menu>, Error> {
        let shell = self.shell;
        let registry = &shell.scope.backend.modules;
        let Some(parent) = registry.parent(&self.identifier) else {
            return Ok(None);
        };
        let menu_module = {
            let user = shell.scope.user.borrow();
            let user = user.as_ref().expect("backend user");
            shell
                .modules()
                .module_for_menu(parent, &shell.module_user(user)?)
        };
        let Some(menu_module) = menu_module else {
            return Ok(None);
        };
        let parameters: Array = [("id", self.page_uid)].into_iter().collect();
        let mut menu = Menu {
            label: shell.sl("backend.messages:moduleMenu.dropdown.label")?,
            items: Vec::new(),
        };
        for module in &menu_module.sub_modules {
            let title = registry
                .module(&module.identifier)
                .map(|module| module.title.clone())
                .unwrap_or_default();
            menu.items.push((
                shell.sl(&title)?,
                shell.uri(&module.identifier, &parameters)?,
                module.identifier == self.identifier,
            ));
        }
        Ok(Some(menu))
    }

    /// `addPreviewButtonToDocHeader()`.
    fn add_preview_button(
        &self,
        view: &mut ModuleTemplate<'h, 's, 'a>,
        page: &Array,
    ) -> Result<(), Error> {
        let Some((page_id, language)) = crate::record_list::previewable_page(self.shell, page)?
        else {
            return Ok(());
        };
        let uri = crate::preview::page_uri(self.shell.scope, page_id, language)?;
        let attributes = if uri.is_empty() {
            Vec::new()
        } else {
            crate::record_list::dispatcher_attributes(self.shell, &uri)?
        };
        let button = view.view_button(&attributes)?;
        view.doc_header.add_button(button, "left", 99);
        Ok(())
    }

    /// `addShortcutButtonToDocHeader()`.
    fn set_shortcut(
        &self,
        view: &mut ModuleTemplate<'h, 's, 'a>,
        page: &Array,
        page_uid: i64,
        module_title: &str,
    ) -> Result<(), Error> {
        let title = get_record_title(&self.shell.utility(), "pages", page, false, true)?;
        view.set_shortcut_context(
            &self.identifier,
            &format!("{module_title}: {title} [{page_uid}]"),
            &[("id", page_uid)].into_iter().collect(),
        )
    }

    /// The view of a page of the tstemplate modules; `label` is the title of the shortcut.
    fn page_view(&self, page: &Array, label: &str) -> Result<ModuleTemplate<'h, 's, 'a>, Error> {
        let mut view = self.view(page, &get_string(page, "title"), true)?;
        self.add_preview_button(&mut view, page)?;
        let label = self.shell.sl(&format!(
            "LLL:EXT:tstemplate/Resources/Private/Language/{label}"
        ))?;
        self.set_shortcut(&mut view, page, self.page_uid, &label)?;
        Ok(view)
    }

    /// The `site` attribute.
    fn site(&self) -> Result<BackendSite, Error> {
        let id = self
            .query("id")
            .or_else(|| self.body("id"))
            .map(to_string)
            .filter(|id| crate::php::can_be_interpreted_as_integer(id))
            .map_or(0, |id| to_int(&Value::from(id)));
        crate::page_context::site_of_page(self.shell.scope, id)
    }

    /// `getAllTemplateRecordsOnPage()`.
    fn templates(&self, page_uid: i64) -> Result<Vec<Array>, Error> {
        if page_uid == 0 {
            return Ok(Vec::new());
        }
        let mut templates = Vec::new();
        let sites = self.shell.scope.instance.sites();
        if let Ok(site) = sites.by_root_page_id(page_uid)
            && site.is_typoscript_root()
        {
            let source = |source: fn(&typo3_site::site::SiteTypoScriptFiles) -> &Option<String>| {
                let source = site
                    .typoscript
                    .as_ref()
                    .and_then(|files| source(files).clone());
                Value::from(source.unwrap_or_default())
            };
            let mut template: Array = [
                ("type", Value::from("site")),
                ("pid", Value::Int(page_uid)),
                ("constants", source(|files| &files.constants)),
                ("config", source(|files| &files.setup)),
            ]
            .into_iter()
            .collect();
            add_site(&mut template, site);
            templates.push(template);
        }
        for mut row in self.template_rows(page_uid)? {
            let reason = self.inactive_reason(&row);
            row.insert("type", "sys_template");
            row.insert("inactiveReason", reason);
            templates.push(row);
        }
        Ok(templates)
    }

    /// `getTemplateQueryBuilder()`.
    fn template_rows(&self, page_uid: i64) -> Result<Vec<Array>, Error> {
        let mut restrictions = Restrictions::default();
        restrictions.add(Restriction::Deleted);
        let mut query = self.shell.scope.database.query_builder(restrictions);
        let parameter = query.create_named_parameter(page_uid);
        let condition = query.expr().eq("pid", &parameter);
        query
            .select(&["*"])
            .from("sys_template", None)
            .and_where(condition);
        let schema = self.shell.utility().schema("sys_template");
        if let Some(field) = schema.and_then(|schema| schema.sort_by_field()) {
            query.order_by(&field, Order::Asc);
        }
        let rows = query
            .fetch_all()
            .map_err(typo3_authentication::database::database_error)?;
        Ok(rows
            .iter()
            .map(typo3_authentication::row_to_array)
            .collect())
    }

    /// `getInactiveReason()`.
    fn inactive_reason(&self, row: &Array) -> &'static str {
        let Some(schema) = self.shell.utility().schema("sys_template") else {
            return "";
        };
        let value = |field: Option<String>| field.map_or(0, |field| get_int(row, &field));
        let now = self.shell.scope.globals.exec_time;
        let end_time = value(schema.end_time_field());
        if value(schema.disabled_field()) != 0 {
            "hidden"
        } else if value(schema.start_time_field()) > now {
            "starttime"
        } else if end_time != 0 && end_time <= now {
            "endtime"
        } else {
            ""
        }
    }

    /// The uid of the selected template: the requested one, else that of the module data, else
    /// the first one.
    fn selected_template(&self, templates: &[Array], requested: Option<&Value>) -> i64 {
        let stored = self.data_array("selectedTemplatePerPage");
        let selected = requested
            .or_else(|| stored.get(&Key::Int(self.page_uid)))
            .map_or(0, to_int);
        if template(templates, selected).is_some() {
            return selected;
        }
        templates.first().map_or(0, |first| get_int(first, "uid"))
    }

    /// [`Self::selected_template()`], remembered in the module data.
    fn select_template(
        &mut self,
        templates: &[Array],
        requested: Option<Value>,
    ) -> Result<i64, Error> {
        let selected = self.selected_template(templates, requested.as_ref());
        let mut stored = self.data_array("selectedTemplatePerPage");
        let current = match stored.get(&Key::Int(self.page_uid)) {
            Some(value) if !value.is_null() => value.clone(),
            _ => Value::Int(0),
        };
        if !matches!(current, Value::Int(uid) if uid == selected) {
            stored.insert(self.page_uid, selected);
            self.save_data("selectedTemplatePerPage", Value::Array(stored))?;
        }
        Ok(selected)
    }

    /// `getClosestAncestorPageWithTemplateRecord()`.
    fn closest_page_with_template(&self) -> Result<Array, Error> {
        for page in be_root_line(&self.shell.scope.auth(), self.page_uid, "", &[])? {
            let uid = get_int(&page, "uid");
            if uid != 0 && !self.template_rows(uid)?.is_empty() {
                return Ok(page);
            }
        }
        Ok(Array::new())
    }

    /// The records and the site the trees of the page are built from; `scoped` ends the root line
    /// at the root page of the site (`getScopedRootline()`).
    fn trees(&self, template_uid: i64, scoped: bool) -> Result<Trees<'h>, Error> {
        let scope = self.shell.scope;
        let instance = scope.instance;
        let flag =
            |name: &str| crate::php::path(&instance.frontend, &[name]).is_some_and(Value::to_bool);
        let globals = typo3_page::Globals {
            sim_exec_time: scope.globals.exec_time,
            sim_access_time: scope.globals.access_time(),
            enable_mount_pids: flag("enable_mount_pids"),
            hide_pages_if_not_translated_by_default: flag("hidePagesIfNotTranslatedByDefault"),
        };
        let root_line = typo3_page::RootlineUtility::new(
            self.page_uid,
            "",
            &instance.connection,
            &instance.tca,
            crate::extbase::context(scope),
            globals,
        )
        .and_then(|utility| utility.get())
        .map_err(|error| {
            let class = match error.code {
                1343464101 => "TYPO3\\CMS\\Core\\Exception\\Page\\PageNotFoundException",
                _ => "RuntimeException",
            };
            Error::exception(class, error.code as i64, error.message)
        })?;
        let mut uids: Vec<i64> = root_line
            .iter()
            .map(|page| page.get("uid").map_or(0, typo3_page::Field::as_int))
            .collect();
        let site = match self.site()? {
            BackendSite::Site(site) => Some(site),
            BackendSite::Null => None,
        };
        if scoped
            && let Some(site) = site.as_ref().filter(|site| site.is_typoscript_root())
            && let Some(root) = uids.iter().position(|uid| *uid == site.root_page_id)
        {
            uids.truncate(root + 1);
        }
        // the records of the root line as in the frontend, those of "basedOn" with hidden ones
        let visibility = |include_hidden_content| Visibility {
            include_hidden_pages: true,
            include_hidden_content,
            include_scheduled_records: false,
        };
        let access_time = scope.globals.access_time();
        let rows = sys_template_repository::rows_by_rootline_with_uid_override(
            &instance.connection,
            &instance.tca,
            &uids,
            template_uid,
            access_time,
            visibility(false),
        )
        .map_err(typo3_authentication::database::database_error)?;
        let based_on = sys_template_repository::enabled_by_uid(
            &instance.connection,
            &instance.tca,
            access_time,
            visibility(true),
        )
        .map_err(typo3_authentication::database::database_error)?;
        Ok(Trees {
            context: instance.typoscript_context(),
            rows: rows.iter().map(SysTemplateRow::from_row).collect(),
            based_on,
            site: site.map(|site| site.typoscript_site(&instance.set_registry)),
        })
    }

    /// Writes a record of `sys_template` with the DataHandler.
    fn save_template(&self, uid: Value, fields: Array) -> Result<(), Error> {
        let records: Array = [(to_string(&uid), fields)].into_iter().collect();
        let data: Array = [("sys_template", records)].into_iter().collect();
        with_data_handler(self.shell, |data_handler| {
            data_handler
                .start(data, Array::new())
                .map_err(data_handler_error)?;
            data_handler.process_datamap().map_err(data_handler_error)
        })?;
        Ok(())
    }

    /// `createExtensionTemplateAction()` and `createNewWebsiteTemplateAction()`, if the form of a
    /// page without template asks for them.
    fn create_template(&self) -> Result<Option<Response>, Error> {
        let mut fields: Array = [("pid", self.page_uid)].into_iter().collect();
        match self.body("action") {
            Some(Value::String(action)) if action == b"createExtensionTemplate" => {
                fields.insert("title", "+ext");
            }
            Some(Value::String(action)) if action == b"createNewWebsiteTemplate" => {
                fields.insert("title", self.shell.sl("LLL:EXT:tstemplate/Resources/Private/Language/locallang.xlf:noRecordFound.createRootTypoScriptRecord.title.placeholder")?);
                fields.insert("sorting", 0);
                fields.insert("root", 1);
                fields.insert("clear", 3);
                fields.insert(
                    "config",
                    "\n# Default PAGE object:\npage = PAGE\npage.10 = TEXT\npage.10.value = HELLO WORLD!\n",
                );
            }
            _ => return Ok(None),
        }
        self.save_template(Value::from("NEW"), fields)?;
        self.redirect_to_page(&self.identifier).map(Some)
    }

    /// `noTemplateAction()`.
    fn no_template_action(&self, label: &str, template: &str) -> Result<Response, Error> {
        let Some(page) = self.page_record(self.page_uid)? else {
            return self.redirect_without_page(RECORDS_OVERVIEW);
        };
        let view = self.page_view(&page, label)?;
        let variables: Array = [
            ("pageUid", Value::Int(self.page_uid)),
            ("moduleIdentifier", Value::from(self.identifier.as_str())),
            (
                "previousPage",
                Value::Array(self.closest_page_with_template()?),
            ),
        ]
        .into_iter()
        .collect();
        view.render_response(Some(template), None, variables)
    }
}

/// The fields of a template that stands for the TypoScript of a site.
fn add_site(template: &mut Array, site: &typo3_site::Site) {
    let title = match site.configuration.get("websiteTitle") {
        Some(title) if !title.is_null() => Value::from(title.to_php_string()),
        _ => Value::Null,
    };
    let configuration: Array = [("websiteTitle", title.clone())].into_iter().collect();
    let site: Array = [
        ("identifier", Value::from(site.identifier.as_str())),
        ("configuration", Value::Array(configuration)),
    ]
    .into_iter()
    .collect();
    for (name, value) in [
        ("root", Value::Int(1)),
        ("clear", Value::Int(1)),
        ("sorting", Value::Int(-1)),
        ("uid", Value::Int(-1)),
        ("site", Value::Array(site)),
        (
            "title",
            if title.is_null() {
                Value::from("")
            } else {
                title
            },
        ),
    ] {
        template.insert(name, value);
    }
}

fn template(templates: &[Array], uid: i64) -> Option<&Array> {
    templates
        .iter()
        .find(|template| get_int(template, "uid") == uid)
}

fn template_title(templates: &[Array], uid: i64) -> Value {
    template(templates, uid)
        .and_then(|template| get(template, "title").cloned())
        .unwrap_or_else(|| Value::from(""))
}

fn list(templates: Vec<Array>) -> Value {
    Value::Array(templates.into_iter().collect())
}

/// `SysTemplateTreeBuilder` with the lossless tokenizer for the records of a page.
struct Trees<'a> {
    context: &'a include_tree::Context,
    rows: Vec<SysTemplateRow>,
    based_on: HashMap<i64, SysTemplateRow>,
    site: Option<SiteTypoScript>,
}

impl Trees<'_> {
    fn build(&self, tree_type: TreeType) -> Result<IncludeTree, Error> {
        include_tree::SysTemplateTreeBuilder {
            context: self.context,
            based_on: &self.based_on,
        }
        .build_with(
            lossless::tokenize,
            tree_type,
            &self.rows,
            self.site.as_ref(),
        )
        .map_err(typoscript_error)
    }
}

/// The parameters of `sourceAction()` and `sourceWithIncludesAction()`: the type of the tree and
/// the identifier of the include.
fn source_parameters(module: &Module<'_, '_, '_>) -> Option<(TreeType, String)> {
    let tree_type = match module.query("includeType") {
        Some(Value::String(name)) if name == b"constants" => TreeType::Constants,
        Some(Value::String(name)) if name == b"setup" => TreeType::Setup,
        _ => return None,
    };
    let identifier = module.query("identifier")?;
    (module.page_uid != 0).then(|| (tree_type, to_string(identifier)))
}

/// The source of the include with the identifier, 400 if the tree has none.
fn source_response(tree: &IncludeTree, identifiers: &[String], identifier: &str) -> Response {
    let include = identifiers.iter().rposition(|other| other == identifier);
    match include.and_then(|include| tree.nodes[include].lines.as_ref()) {
        Some(lines) => plain_text(typo3_typoscript::tokenizer::source_of_lines(lines)),
        None => Response::new(400),
    }
}

/// The source of the include with everything it includes; an empty identifier is the whole tree.
fn source_with_includes_response(
    tree: &IncludeTree,
    identifiers: &[String],
    identifier: &str,
) -> Response {
    if identifier.is_empty() || identifier == "0" {
        return plain_text(tree.source_with_includes(None));
    }
    let include = identifiers.iter().position(|other| other == identifier);
    plain_text(include.map_or_else(String::new, |id| tree.source_with_includes(Some(id))))
}

fn plain_text(source: String) -> Response {
    let mut response = Response::new(200);
    response
        .headers
        .set("Content-Type", vec!["text/plain".into()]);
    response.body = source;
    response
}

/// A condition of the TypoScript and whether the user switched it on for the preview.
struct Condition {
    value: String,
    original: Option<String>,
    hash: String,
    active: bool,
}

impl Module<'_, '_, '_> {
    /// `handleToggledConstantConditions()` and its likes: the conditions of a tree with the state
    /// the module data `name` holds, changed by the posted ones if `toggle` is set.
    fn toggled_conditions(
        &mut self,
        tree: &IncludeTree,
        name: &str,
        hash: fn(&str) -> String,
        toggle: bool,
    ) -> Result<Vec<Condition>, Error> {
        let posted = self.body(name).filter(|_| toggle).cloned();
        // array_flip()
        let mut active: Array = self
            .data_array(name)
            .values()
            .filter(|hash| matches!(hash, Value::Int(_) | Value::String(_)))
            .map(|hash| (Key::from(to_string(hash)), true))
            .collect();
        let mut conditions = Vec::new();
        for (value, original) in tree.conditions() {
            let hash = hash(&value);
            let key = Key::from(hash.as_str());
            // only conditions of the tree get into the module data
            let state = match &posted {
                Some(Value::Array(posted)) => posted.get(&key),
                _ => None,
            };
            match state {
                Some(Value::String(state)) if state == b"0" => {
                    active.remove(&key);
                }
                Some(Value::String(state)) if state == b"1" => active.insert(key.clone(), true),
                _ => {}
            }
            conditions.push(Condition {
                value,
                original,
                hash,
                active: active.contains_key(&key),
            });
        }
        if posted.is_some_and(|posted| posted.to_bool()) {
            let hashes: Array = active.keys().map(Key::to_value).collect();
            self.save_data(name, Value::Array(hashes))?;
        }
        Ok(conditions)
    }
}

fn enabled(conditions: &[Condition]) -> Vec<String> {
    conditions
        .iter()
        .filter(|condition| condition.active)
        .map(|condition| condition.value.clone())
        .collect()
}
