//! `NewRecordController::mainAction()` (`db_new`): the links creating pages inside or after the
//! current page and records of the tables allowed on it, grouped like upstream, with FormEngine
//! (`record_edit`) as target, and `newPageAction()` (`db_new_pages`) with the page position map.
//! Record type groups of extensions (their titles and icons from the package meta data) are not
//! ported.

use typo3_fluid_typo3::icon::IconSize;
use typo3_frontend::Response;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::php::{key_string, path, to_int, to_string};
use crate::shell::Shell;
use crate::simple_data_handler::{parameter, sanitize_local_url};
use crate::template::{Breadcrumb, Button, LinkButton, ModuleTemplate};
use typo3_authentication::user::Permission;

const MISC: &str = "LLL:EXT:core/Resources/Private/Language/locallang_misc.xlf:";
const CORE: &str = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:";

fn trim_explode(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(|item| item.trim().to_string())
        .filter(|item| !item.is_empty())
        .collect()
}

/// The state `init()` sets up.
struct NewRecord<'h, 's, 'a> {
    shell: &'h Shell<'s, 'a>,
    id: i64,
    return_url: String,
    page_info: Array,
    pid_info: Array,
    perms_clause: String,
    new_pages_into: bool,
    new_content_into: bool,
    new_pages_after: bool,
    allowed_new_tables: Vec<String>,
    denied_new_tables: Vec<String>,
}

/// `mainAction()`.
pub(crate) fn main_action(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    if request
        .query
        .get(&Key::from("pagesOnly"))
        .is_some_and(Value::to_bool)
    {
        let shell = Shell::new(scope, request)?;
        let parameters: Array = [
            (
                "id",
                Value::Int(request.query.get(&Key::from("id")).map(to_int).unwrap_or(0)),
            ),
            (
                "returnUrl",
                request
                    .query
                    .get(&Key::from("returnUrl"))
                    .cloned()
                    .unwrap_or(Value::Null),
            ),
        ]
        .into_iter()
        .collect();
        let uri = shell.uri("db_new_pages", &parameters)?;
        return Ok(Response::redirect(&uri, 301, &[]));
    }
    let shell = Shell::new(scope, request)?;
    let mut view = ModuleTemplate::new(&shell, "db_new")?;
    let controller = NewRecord::init(&shell, request, &mut view)?;
    let is_admin = shell.is_admin();
    if !controller
        .page_info
        .get(&Key::from("uid"))
        .is_some_and(Value::to_bool)
        && !is_admin
    {
        return view.render_response(Some("NewRecord/NewRecord"), None, Array::new());
    }
    let groups = controller.record_controls()?;
    if groups.len() == 1
        && let Some((_, Value::Array(group))) = groups.iter().next()
        && let Some(Value::Array(items)) = group.get(&Key::from("items"))
        && items.len() == 1
        && let Some((_, Value::Array(item))) = items.iter().next()
        && let Some(url) = item.get(&Key::from("url"))
    {
        return Ok(Response::redirect(&to_string(url), 301, &[]));
    }
    controller.buttons(&mut view)?;
    let variables: Array = [("recordTypeGroups", Value::Array(groups))]
        .into_iter()
        .collect();
    view.render_response(Some("NewRecord/NewRecord"), None, variables)
}

/// `newPageAction()`.
pub(crate) fn new_page_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    const TEMPLATE: Option<&str> = Some("NewRecord/NewPagePosition");
    let shell = Shell::new(scope, request)?;
    let mut view = ModuleTemplate::new(&shell, "db_new_pages")?;
    let controller = NewRecord::init(&shell, request, &mut view)?;
    let has_page = controller
        .page_info
        .get(&Key::from("uid"))
        .is_some_and(Value::to_bool);
    if (!has_page && !shell.is_admin()) || !controller.is_creation_allowed("pages", &[], &[]) {
        return view.render_response(TEMPLATE, None, Array::new());
    }
    if !pages_exist(scope)? {
        let id: Array = [("id", controller.id)].into_iter().collect();
        let mut parameters = Array::new();
        parameters.set_at(&["edit", "pages", "0"], "new");
        parameters.insert("returnNewPageId", 1);
        parameters.insert("returnUrl", shell.uri("db_new_pages", &id)?);
        let url = shell.uri("record_edit", &parameters)?;
        return Ok(Response::redirect(&url, 302, &[]));
    }
    let position_map = crate::page_position_map::position_tree(
        &shell,
        controller.id,
        &controller.page_info,
        &controller.perms_clause,
        &controller.return_url,
    )?;
    controller.buttons(&mut view)?;
    let variables: Array = [("pagePositionMapForPagesOnly", position_map)]
        .into_iter()
        .collect();
    view.render_response(TEMPLATE, None, variables)
}

/// `doPageRecordsExistInSystem()`.
fn pages_exist(scope: &Scope<'_>) -> Result<bool, Error> {
    let mut restrictions = typo3_database::Restrictions::default();
    restrictions.add(typo3_database::Restriction::Deleted);
    let mut query = scope.database.query_builder(restrictions);
    query.count("*").from("pages", None);
    let count = query
        .fetch_one_value()
        .map_err(typo3_backend_utility::database_error)?;
    Ok(count.is_some_and(|count| count.as_int() > 0))
}

impl<'h, 's, 'a> NewRecord<'h, 's, 'a> {
    /// `init()`.
    fn init(
        shell: &'h Shell<'s, 'a>,
        request: &BackendRequest,
        view: &mut ModuleTemplate<'_, '_, '_>,
    ) -> Result<Self, Error> {
        let scope = shell.scope;
        let id = parameter(request, "id")
            .map(|value| to_int(&value))
            .unwrap_or(0);
        let return_url = sanitize_local_url(
            &parameter(request, "returnUrl")
                .map(|value| to_string(&value))
                .unwrap_or_default(),
            request,
            &scope.instance.environment,
        );
        {
            let mut renderer = shell.renderer.borrow_mut();
            for module in [
                "@typo3/backend/context-menu.js",
                "@typo3/backend/new-content-element-wizard-button.js",
                "@typo3/backend/page-wizard/new-page-wizard-button.js",
            ] {
                renderer
                    .load_java_script_module(module)
                    .map_err(crate::page::page_renderer_error)?;
            }
        }
        let utility = shell.utility();
        let mut perms_clause = utility.page_perms_clause(Permission::PAGE_SHOW);
        if let Some(hidden) = path(&shell.ts_config()?, &["options.", "hideRecords.", "pages"])
            .filter(|hidden| hidden.to_bool())
        {
            let hidden: Vec<String> =
                typo3_backend_utility::php::int_explode(&to_string(hidden), false)
                    .iter()
                    .map(i64::to_string)
                    .collect();
            let query = scope.database.query_builder(Default::default());
            perms_clause.push_str(&format!(
                " AND {}",
                query.expr().not_in_list("pages.uid", &hidden)
            ));
        }
        let page_info = if id > 0 {
            typo3_backend_utility::record::read_page_access(&utility, id, &perms_clause)?
                .unwrap_or_default()
        } else {
            Array::new()
        };
        let is_admin = shell.is_admin();
        let mut pid_info = Array::new();
        let (mut into, content, mut after);
        if page_info.get(&Key::from("uid")).is_some_and(Value::to_bool) {
            pid_info = typo3_backend_utility::record::get_record(
                &utility,
                "pages",
                page_info.get(&Key::from("pid")).unwrap_or(&Value::Int(0)),
                "*",
                "",
                true,
            )?
            .unwrap_or_default();
            let access = |row: &Array, permission: i64| -> Result<bool, Error> {
                let user = scope.user.borrow();
                user.as_ref().expect("backend user").does_user_have_access(
                    &scope.auth(),
                    row,
                    permission,
                )
            };
            into = access(&page_info, Permission::PAGE_NEW)?;
            content = access(&page_info, Permission::CONTENT_EDIT)?;
            after = (is_admin || !pid_info.is_empty()) && access(&pid_info, Permission::PAGE_NEW)?;
            view.doc_header.breadcrumb = Breadcrumb::Page(page_info.clone());
        } else if is_admin {
            into = true;
            content = true;
            after = false;
        } else {
            into = false;
            content = false;
            after = false;
        }
        let title = if page_info.get(&Key::from("uid")).is_some_and(Value::to_bool) {
            crate::php::strip_tags(&typo3_backend_utility::record::get_record_title(
                &utility, "pages", &page_info, false, true,
            )?)
        } else {
            crate::page::sitename(scope)
        };
        view.set_title(&title, "");
        let web_list = |page: i64| -> Result<(Vec<String>, Vec<String>), Error> {
            let ts_config = typo3_backend_utility::tsconfig::pages_ts_config(&utility, page)?;
            let list = |name: &str| {
                path(&ts_config, &["mod.", "web_list.", name])
                    .map(to_string)
                    .map(|value| trim_explode(&value))
                    .unwrap_or_default()
            };
            Ok((list("allowedNewTables"), list("deniedNewTables")))
        };
        let field = |name: &str| page_info.get(&Key::from(name)).map(to_int).unwrap_or(0);
        let (allowed_new_tables, denied_new_tables) = web_list(field("uid"))?;
        let (allowed_pid, denied_pid) = web_list(field("pid"))?;
        drop(utility);
        let controller = Self {
            shell,
            id,
            return_url,
            page_info: page_info.clone(),
            pid_info,
            perms_clause,
            new_pages_into: false,
            new_content_into: content,
            new_pages_after: false,
            allowed_new_tables,
            denied_new_tables,
        };
        if !controller.is_creation_allowed("pages", &[], &[]) {
            into = false;
        }
        if !controller.is_creation_allowed("pages", &allowed_pid, &denied_pid) {
            after = false;
        }
        Ok(Self {
            new_pages_into: into,
            new_pages_after: after,
            ..controller
        })
    }

    /// `isRecordCreationAllowedForTable()`.
    fn is_creation_allowed(&self, table: &str, allowed: &[String], denied: &[String]) -> bool {
        let user = self.shell.scope.user.borrow();
        let user = user.as_ref().expect("backend user");
        if !user.check("tables_modify", table) {
            return false;
        }
        let utility = self.shell.utility();
        let Some(schema) = utility.schema(table) else {
            return false;
        };
        if schema.is_read_only()
            || schema.is_hidden_in_ui()
            || (schema.is_admin_only() && !user.is_admin())
        {
            return false;
        }
        let allowed = if allowed.is_empty() {
            &self.allowed_new_tables
        } else {
            allowed
        };
        let denied = if denied.is_empty() {
            &self.denied_new_tables
        } else {
            denied
        };
        if allowed.is_empty() && denied.is_empty() {
            return true;
        }
        !denied.iter().any(|item| item == table)
            && (allowed.is_empty() || allowed.iter().any(|item| item == table))
    }

    /// `isTableAllowedOnPage()`.
    fn is_table_allowed_on_page(&self, table: &str, page: &Array) -> bool {
        let utility = self.shell.utility();
        let Some(schema) = utility.schema(table) else {
            return false;
        };
        let matches = (schema.can_exist_on_root_level() && self.id == 0)
            || (self.id != 0 && schema.can_exist_on_pages());
        if page.is_empty() {
            return matches && self.shell.is_admin();
        }
        let doktype = page.get(&Key::from("doktype")).map(to_int).unwrap_or(0);
        matches && self.is_record_type_allowed_for_doktype(table, doktype)
    }

    /// `PageDoktypeRegistry::isRecordTypeAllowedForDoktype()`.
    fn is_record_type_allowed_for_doktype(&self, table: &str, doktype: i64) -> bool {
        let tca = &self.shell.scope.instance.tca;
        let pages = tca.table("pages");
        let configured: Vec<String> = pages
            .and_then(|pages| pages.get("types"))
            .and_then(|types| types.get(doktype.to_string()))
            .and_then(|configuration| configuration.get("allowedRecordTypes"))
            .and_then(|types| types.as_array())
            .map(|types| {
                types
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let allowed = if configured.is_empty() {
            let mut defaults: Vec<String> = [
                "pages",
                "sys_category",
                "sys_file_reference",
                "sys_file_collection",
                "",
            ]
            .iter()
            .map(|item| item.to_string())
            .collect();
            defaults.extend(
                pages
                    .and_then(|pages| pages.get("ctrl"))
                    .and_then(|ctrl| ctrl.get("defaultAllowedRecordTypes"))
                    .and_then(|types| types.as_array())
                    .into_iter()
                    .flatten()
                    .filter_map(|item| item.as_str().map(str::to_string)),
            );
            defaults
        } else {
            configured
        };
        allowed.iter().any(|item| item == "*") || allowed.iter().any(|item| item == table)
    }

    /// `getAllowedTables()`.
    fn allowed_tables(&self) -> Vec<String> {
        self.shell
            .scope
            .instance
            .tca
            .table_names()
            .iter()
            .filter(|table| match table.as_str() {
                "pages" => self.is_creation_allowed("pages", &[], &[]),
                "tt_content" => false,
                table => {
                    self.new_content_into
                        && self.is_creation_allowed(table, &[], &[])
                        && self.is_table_allowed_on_page(table, &self.page_info)
                }
            })
            .map(|table| table.to_string())
            .collect()
    }

    /// The small icon of a record as markup.
    fn record_icon(&self, table: &str, row: &Array) -> Result<String, Error> {
        self.shell
            .scope
            .backend
            .icon_factory
            .get_icon_for_record(table, row, IconSize::Small)
            .and_then(|icon| icon.render(None))
            .map_err(crate::view::fluid_error)
    }

    fn icon(&self, identifier: &str) -> Result<String, Error> {
        self.shell
            .scope
            .backend
            .icon_factory
            .get_icon(identifier, IconSize::Small, None, None)
            .and_then(|icon| icon.render(None))
            .map_err(crate::view::fluid_error)
    }

    /// `renderLink()`: FormEngine creating a record of the table on the page.
    fn render_link(&self, table: &str, pid: i64, defaults: Option<Array>) -> Result<String, Error> {
        let mut new = Array::new();
        new.insert(Key::Int(pid), Value::from("new"));
        let edit: Array = [(table, Value::Array(new))].into_iter().collect();
        let return_url = if self.return_url.is_empty() {
            self.shell.request.normalized_params.request_uri.clone()
        } else {
            self.return_url.clone()
        };
        let mut parameters: Array = [
            ("edit", Value::Array(edit)),
            ("returnUrl", Value::from(return_url)),
        ]
        .into_iter()
        .collect();
        if let Some(defaults) = defaults {
            parameters.insert("defVals", Value::Array(defaults));
        }
        self.shell.uri("record_edit", &parameters)
    }

    /// `getNewRecordControls()`.
    fn record_controls(&self) -> Result<Array, Error> {
        let shell = self.shell;
        let utility = shell.utility();
        let page_ts = typo3_backend_utility::tsconfig::pages_ts_config(&utility, self.id)?;
        let show = |name: &str| {
            path(
                &page_ts,
                &["mod.", "wizards.", "newRecord.", "pages.", "show.", name],
            )
            .is_some_and(Value::to_bool)
        };
        let display_into = self.new_pages_into && show("pageInside");
        let display_after = self.new_pages_after && show("pageAfter");
        let mut icon_file: Vec<(&str, String)> = vec![
            ("backendaccess", self.icon("status-user-group-backend")?),
            ("content", self.icon("content-panel")?),
            ("frontendaccess", self.icon("status-user-group-frontend")?),
            ("system", self.icon("apps-pagetree-root")?),
        ];
        let group_titles: Vec<(&str, String)> = vec![
            (
                "backendaccess",
                shell.sl(&format!("{MISC}recordgroup.backendaccess"))?,
            ),
            ("content", shell.sl(&format!("{MISC}recordgroup.content"))?),
            (
                "frontendaccess",
                shell.sl(&format!("{MISC}recordgroup.frontendaccess"))?,
            ),
            ("system", shell.sl(&format!("{MISC}system_records"))?),
        ];
        let lookup = |list: &Vec<(&str, String)>, name: &str| {
            list.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.clone())
        };
        let mut on_top = Array::new();
        let mut rows = Array::new();
        for table in self.allowed_tables() {
            let schema = utility
                .schema(&table)
                .ok_or_else(|| Error::unsupported("tables without TCA"))?;
            let title = schema.ctrl_string("title");
            if table == "pages" {
                let mut links = Array::new();
                for (position, display, page) in [
                    ("inside", display_into, &self.page_info),
                    ("after", display_after, &self.pid_info),
                ] {
                    if !display || !self.is_table_allowed_on_page("pages", page) {
                        continue;
                    }
                    let position_data: Array = [
                        ("pageUid", Value::Int(self.id)),
                        ("insertPosition", Value::from(position)),
                    ]
                    .into_iter()
                    .collect();
                    links.insert(
                        position,
                        Value::Array(
                            [
                                (
                                    "icon",
                                    Value::from(self.record_icon("pages", &Array::new())?),
                                ),
                                (
                                    "label",
                                    Value::from(format!(
                                        "{} ({})",
                                        shell.sl(&title)?,
                                        shell.sl(&format!("{CORE}db_new.php.{position}"))?
                                    )),
                                ),
                                (
                                    "wizardConfiguration",
                                    Value::Array(
                                        [("positionData", Value::Array(position_data))]
                                            .into_iter()
                                            .collect(),
                                    ),
                                ),
                            ]
                            .into_iter()
                            .collect(),
                        ),
                    );
                }
                if !links.is_empty() {
                    on_top.insert(
                        "pages",
                        Value::Array(
                            [
                                (
                                    "title",
                                    Value::from(shell.sl(&format!("{MISC}createNewPage"))?),
                                ),
                                ("icon", Value::from(self.icon("actions-page-new")?)),
                                ("items", Value::Array(links)),
                            ]
                            .into_iter()
                            .collect(),
                        ),
                    );
                }
                continue;
            }
            let name_parts: Vec<&str> = table.split('_').collect();
            let group_name = schema.ctrl_string("groupName");
            if lookup(&icon_file, &group_name).is_none()
                || name_parts[0] == "tx"
                || name_parts[0] == "tt"
            {
                return Err(Error::unsupported(format!(
                    "the record group of the table {table} in the new record wizard"
                )));
            }
            let mut group = match rows.get(&Key::from(group_name.as_str())) {
                Some(Value::Array(group)) => group.clone(),
                _ => Array::new(),
            };
            if group.get(&Key::from("title")).is_none() {
                group.insert(
                    "title",
                    lookup(&group_titles, &group_name).unwrap_or_default(),
                );
            }
            if group.get(&Key::from("icon")).is_none() {
                group.insert(
                    "icon",
                    lookup(&icon_file, &group_name)
                        .or_else(|| lookup(&icon_file, "system"))
                        .unwrap_or_default(),
                );
            }
            let mut items = match group.get(&Key::from("items")) {
                Some(Value::Array(items)) => items.clone(),
                _ => Array::new(),
            };
            let item = if schema.supports_sub_schema()
                && !schema.type_is_foreign_pointer()
                && has_record_types_for_direct_creation(&schema)
            {
                Value::Array(
                    [
                        ("label", Value::from(shell.sl(&title)?)),
                        (
                            "icon",
                            Value::from(self.record_icon(&table, &Array::new())?),
                        ),
                        ("types", Value::Array(self.record_types(&schema)?)),
                    ]
                    .into_iter()
                    .collect(),
                )
            } else {
                Value::Array(
                    [
                        ("url", Value::from(self.render_link(&table, self.id, None)?)),
                        (
                            "icon",
                            Value::from(self.record_icon(&table, &Array::new())?),
                        ),
                        ("label", Value::from(shell.sl(&title)?)),
                    ]
                    .into_iter()
                    .collect(),
                )
            };
            items.insert(table.as_str(), item);
            group.insert("items", Value::Array(items));
            rows.insert(group_name.as_str(), Value::Array(group));
        }
        icon_file.clear();
        let order = path(&page_ts, &["mod.", "wizards.", "newRecord.", "order"])
            .map(to_string)
            .map(|order| trim_explode(&order))
            .unwrap_or_default();
        let rows = sort_table_rows(&rows, &order);
        let mut groups = on_top;
        for (key, value) in rows.iter() {
            groups.insert(key.clone(), value.clone());
        }
        Ok(groups)
    }

    /// `getRecordTypesForDirectCreation()`.
    fn record_types(&self, schema: &typo3_backend_utility::TcaSchema) -> Result<Array, Error> {
        let shell = self.shell;
        let utility = shell.utility();
        let table = schema.table().to_string();
        let type_field = schema.type_field().unwrap_or_default();
        let page_ts = typo3_backend_utility::tsconfig::pages_ts_config(&utility, self.id)?;
        let column_ts = match path(
            &page_ts,
            &["TCEFORM.", &format!("{table}."), &format!("{type_field}.")],
        ) {
            Some(Value::Array(column)) => column.clone(),
            _ => Array::new(),
        };
        let mut types = Array::new();
        for (record_type, configuration) in record_type_definitions(schema).iter() {
            if !direct_creation_enabled(configuration) {
                continue;
            }
            let record_type = key_string(record_type);
            let defaults: Array = [(
                table.as_str(),
                Value::Array(
                    [(type_field.as_str(), Value::from(record_type.as_str()))]
                        .into_iter()
                        .collect(),
                ),
            )]
            .into_iter()
            .collect();
            let row: Array = [(type_field.as_str(), Value::from(record_type.as_str()))]
                .into_iter()
                .collect();
            let mut label = shell.sl(
                &typo3_backend_utility::processed_value::label_for_field_value(
                    &utility,
                    &table,
                    &type_field,
                    &record_type,
                    &Array::new(),
                    &column_ts,
                )?,
            )?;
            if label.is_empty() || label == "0" {
                label = schema
                    .sub_schema(&record_type)
                    .map(|sub_schema| shell.sl(&sub_schema.title()))
                    .transpose()?
                    .unwrap_or_default();
            }
            if label.is_empty() || label == "0" {
                label = record_type.clone();
            }
            types.insert(
                record_type.as_str(),
                Value::Array(
                    [
                        (
                            "url",
                            Value::from(self.render_link(&table, self.id, Some(defaults))?),
                        ),
                        ("icon", Value::from(self.record_icon(&table, &row)?)),
                        ("label", Value::from(label)),
                    ]
                    .into_iter()
                    .collect(),
                ),
            );
        }
        Ok(types)
    }

    /// `getButtons()`.
    fn buttons(&self, view: &mut ModuleTemplate<'_, '_, '_>) -> Result<(), Error> {
        let shell = self.shell;
        if !self.return_url.is_empty() {
            let button = LinkButton {
                href: self.return_url.clone(),
                title: shell.sl(&format!("{CORE}labels.goBack"))?,
                show_label_text: true,
                icon: Some(view.icon("actions-view-go-back", IconSize::Small)?),
                ..Default::default()
            };
            view.doc_header.add_button(Button::Link(button), "left", 10);
        }
        if self
            .page_info
            .get(&Key::from("uid"))
            .is_some_and(Value::to_bool)
            && let Some((page_id, language)) =
                crate::record_list::previewable_page(shell, &self.page_info)?
        {
            let uri = crate::preview::page_uri(shell.scope, page_id, language)?;
            let attributes = if uri.is_empty() {
                Vec::new()
            } else {
                crate::record_list::dispatcher_attributes(shell, &uri)?
            };
            let button = view.view_button(&attributes)?;
            view.doc_header.add_button(button, "left", 30);
        }
        Ok(())
    }
}

/// The `types` of a table in TCA order (`getSubSchemata()`).
fn record_type_definitions(schema: &typo3_backend_utility::TcaSchema) -> Array {
    match schema.definition().get(&Key::from("types")) {
        Some(Value::Array(types)) => types.clone(),
        _ => Array::new(),
    }
}

/// `(bool)($creationOptions['enableDirectRecordTypeCreation'] ?? true)`.
fn direct_creation_enabled(configuration: &Value) -> bool {
    match configuration {
        Value::Array(configuration) => match configuration.get(&Key::from("creationOptions")) {
            Some(Value::Array(options)) => options
                .get(&Key::from("enableDirectRecordTypeCreation"))
                .filter(|value| !value.is_null())
                .is_none_or(Value::to_bool),
            _ => true,
        },
        _ => true,
    }
}

/// `hasRecordTypesForDirectCreation()`.
fn has_record_types_for_direct_creation(schema: &typo3_backend_utility::TcaSchema) -> bool {
    let types = record_type_definitions(schema);
    types.len() > 1 && types.values().any(direct_creation_enabled)
}

/// `uksort($this->tRows, $this->sortTableRows(...))`, stable like PHP 8.
fn sort_table_rows(rows: &Array, order: &[String]) -> Array {
    let title = |key: &Key| -> String {
        match rows.get(key) {
            Some(Value::Array(group)) => group
                .get(&Key::from("title"))
                .map(to_string)
                .unwrap_or_default(),
            _ => String::new(),
        }
    };
    let position = |key: &str| order.iter().position(|item| item == key);
    let mut entries: Vec<(usize, Key, Value)> = rows
        .iter()
        .enumerate()
        .map(|(index, (key, value))| (index, key.clone(), value.clone()))
        .collect();
    let compare = |a: &(usize, Key, Value), b: &(usize, Key, Value)| -> i32 {
        let (name_a, name_b) = (key_string(&a.1), key_string(&b.1));
        let result = if order.is_empty() {
            natural_case(&title(&a.1), &title(&b.1))
        } else {
            match (position(&name_a), position(&name_b)) {
                // `($sub < 0 ? -1 : $sub == 0) ? 0 : 1`
                (Some(x), Some(y)) => i32::from(x > y),
                (Some(_), None) => -1,
                (None, Some(_)) => 1,
                (None, None) => natural_case(&title(&a.1), &title(&b.1)),
            }
        };
        if result == 0 {
            a.0.cmp(&b.0) as i32
        } else {
            result
        }
    };
    typo3_php::sort::zend_sort(&mut entries, &mut |a, b| compare(a, b));
    entries
        .into_iter()
        .map(|(_, key, value)| (key, value))
        .collect()
}

/// `strnatcasecmp()` as -1, 0 or 1.
fn natural_case(a: &str, b: &str) -> i32 {
    typo3_routing::php::strnatcasecmp(a.as_bytes(), b.as_bytes()) as i32
}
