//! The status modules of EXT:info: `PageInformationController` (`web_info_overview`) and
//! `TranslationStatusController` (`web_info_translations`).

use std::cell::OnceCell;

use indexmap::IndexMap;
use typo3_authentication::Permission;
use typo3_authentication::user::{PageReference, be_root_line};
use typo3_backend_utility::processed_value::{Request as ProcessedValue, get_processed_value};
use typo3_backend_utility::record::{
    get_record_icon_alt_text, get_record_wsol, record_translations, wrap_click_menu_on_icon,
};
use typo3_database::{Order, Restriction, Restrictions};
use typo3_fluid_typo3::icon::{IconSize, IconState};
use typo3_frontend::Response;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::page_context::{BackendSite, Language, site_of_page};
use crate::page_layout::backend_layout::{
    BackendLayoutCache, backend_layout_for_page, backend_layout_items,
};
use crate::php::{htmlspecialchars, key_string, path, to_int, to_string};
use crate::record_list::translation::live_restrictions;
use crate::record_list::{dispatcher_attributes, previewable_page};
use crate::shell::Shell;
use crate::template::{Breadcrumb, ModuleTemplate};
use crate::view::fluid_error;

const CORE: &str = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:";
const LAYOUT: &str = "LLL:EXT:backend/Resources/Private/Language/locallang_layout.xlf:";
const WEBINFO: &str = "LLL:EXT:info/Resources/Private/Language/locallang_webinfo.xlf:";
/// Tables the count of records never shows.
const HIDDEN_TABLES: [&str; 4] = ["pages", "sys_filemounts", "be_users", "be_groups"];

fn text(row: &Array, field: &str) -> String {
    row.get(&Key::from(field))
        .map(to_string)
        .unwrap_or_default()
}

fn int(row: &Array, field: &str) -> i64 {
    row.get(&Key::from(field)).map_or(0, to_int)
}

fn database_error(error: typo3_database::Error) -> Error {
    typo3_authentication::database::database_error(error)
}

/// A named list of fields of page TSconfig (`mod.web_info.fieldDefinitions`).
struct FieldGroup {
    key: Key,
    label: String,
    fields: Vec<String>,
}

struct Controller<'h, 's, 'a> {
    shell: &'h Shell<'s, 'a>,
    utility: typo3_backend_utility::Context<'h>,
    module: &'static str,
    page_id: i64,
    page: Array,
    has_access: bool,
    site: BackendSite,
    layouts: BackendLayoutCache,
    ts_config: OnceCell<Array>,
}

impl<'h, 's, 'a> Controller<'h, 's, 'a> {
    fn new(shell: &'h Shell<'s, 'a>, module: &'static str) -> Result<Self, Error> {
        let request = shell.request;
        let id = request
            .query
            .get(&Key::from("id"))
            .or_else(|| request.body.as_ref()?.get(&Key::from("id")));
        let page_id = id.map_or(0, to_int);
        let mut page = crate::modules::read_page_access(shell.scope, page_id)?.unwrap_or_default();
        let is_admin = shell.is_admin();
        let has_access = (page_id > 0 && !page.is_empty()) || (is_admin && page_id == 0);
        if page_id == 0 && is_admin {
            page = [
                ("title", Value::from("[root-level]")),
                ("uid", Value::Int(0)),
                ("pid", Value::Int(0)),
            ]
            .into_iter()
            .collect();
        }
        Ok(Self {
            shell,
            utility: shell.utility(),
            module,
            page_id,
            page,
            has_access,
            site: site_of_page(shell.scope, page_id)?,
            layouts: BackendLayoutCache::default(),
            ts_config: OnceCell::new(),
        })
    }

    fn sl(&self, label: &str) -> Result<String, Error> {
        self.shell.sl(label)
    }

    fn icon(&self, identifier: &str) -> Result<String, Error> {
        let icons = &self.shell.scope.backend.icon_factory;
        icons
            .get_icon(identifier, IconSize::Small, None, None)
            .and_then(|icon| icon.render(None))
            .map_err(fluid_error)
    }

    /// `$backendUser->check($type, $value)`.
    fn check(&self, kind: &str, value: &str) -> bool {
        let user = self.shell.scope.user.borrow();
        user.as_ref().is_some_and(|user| user.check(kind, value))
    }

    fn may_edit(&self, row: &Array) -> Result<bool, Error> {
        let user = self.shell.scope.user.borrow();
        let user = user.as_ref().expect("backend user");
        user.does_user_have_access(&self.shell.scope.auth(), row, Permission::PAGE_EDIT)
    }

    /// `options.pageTree.showPageIdWithTitle`.
    fn shows_page_id(&self) -> Result<bool, Error> {
        if self.ts_config.get().is_none() {
            let _ = self.ts_config.set(self.shell.ts_config()?);
        }
        let ts_config = self.ts_config.get().expect("set");
        Ok(
            path(ts_config, &["options.", "pageTree.", "showPageIdWithTitle"])
                .is_some_and(Value::to_bool),
        )
    }

    /// The pages the user may see, that match the condition.
    fn pages(&self, conditions: &[(&str, i64)], sorted: bool) -> Result<Vec<Array>, Error> {
        let mut query = self
            .shell
            .scope
            .database
            .query_builder(live_restrictions(self.shell));
        query.select(&["*"]).from("pages", None);
        for (field, value) in conditions {
            let parameter = query.create_named_parameter(*value);
            let condition = query.expr().eq(field, &parameter);
            query.and_where(condition);
        }
        query.and_where(self.utility.page_perms_clause(Permission::PAGE_SHOW));
        if sorted {
            query.order_by("sorting", Order::Asc);
        }
        let rows = query.fetch_all().map_err(database_error)?;
        Ok(rows
            .iter()
            .map(typo3_authentication::row_to_array)
            .collect())
    }

    fn count(&self, table: &str, conditions: &[(&str, i64)]) -> Result<i64, Error> {
        let mut query = self
            .shell
            .scope
            .database
            .query_builder(live_restrictions(self.shell));
        query.count("uid").from(table, None);
        for (field, value) in conditions {
            let parameter = query.create_named_parameter(*value);
            let condition = query.expr().eq(field, &parameter);
            query.and_where(condition);
        }
        let row = query.fetch_one().map_err(database_error)?;
        Ok(row
            .and_then(|row| row.values().next().map(typo3_database::Value::as_int))
            .unwrap_or(0))
    }

    /// `ModuleData::cleanUp()` with the data stored for the user when something was not allowed.
    fn clean_up(&self, allowed: &[(&str, Vec<Key>)]) -> Result<Array, Error> {
        let mut data = crate::modules::module_data_of(self.shell.request);
        let registry = &self.shell.scope.backend.modules;
        let defaults = &registry
            .module(self.module)
            .expect("registered module")
            .default_module_data;
        let mut cleaned = false;
        for (name, values) in allowed {
            let Some(current) = data.get(&Key::from(*name)) else {
                continue;
            };
            let is_allowed = |value: &Value| {
                values
                    .iter()
                    .any(|allowed| typo3_datahandler::php::loose_equals(value, &allowed.to_value()))
            };
            if is_allowed(current) {
                continue;
            }
            let default = defaults
                .get(&Key::from(*name))
                .filter(|value| is_allowed(value));
            let value = match (default, values.first()) {
                (Some(default), _) => default.clone(),
                (None, Some(first)) => first.to_value(),
                (None, None) => {
                    return Err(Error::exception(
                        "InvalidArgumentException",
                        1644600511,
                        "Define at least one allowed value.",
                    ));
                }
            };
            data.insert(*name, value);
            cleaned = true;
        }
        if cleaned {
            let scope = self.shell.scope;
            let mut user = scope.user.borrow_mut();
            let user = user.as_mut().expect("backend user");
            user.push_module_data(
                &scope.auth(),
                self.module,
                Value::Array(data.clone()),
                false,
            )?;
        }
        Ok(data)
    }

    fn depths(&self) -> Result<Array, Error> {
        let mut depths = Array::new();
        for (depth, label) in [
            (0, "0"),
            (1, "1"),
            (2, "2"),
            (3, "3"),
            (4, "4"),
            (999, "infi"),
        ] {
            depths.insert(
                Key::Int(depth),
                self.sl(&format!("{CORE}labels.depth_{label}"))?,
            );
        }
        Ok(depths)
    }

    /// The page in the document header, with the menu of the module and the view button.
    fn view(&self) -> Result<ModuleTemplate<'h, 's, 'a>, Error> {
        let shell = self.shell;
        let mut view = ModuleTemplate::new(shell, self.module)?;
        if !self.has_access {
            return Ok(view);
        }
        let registry = &shell.scope.backend.modules;
        let title = self.sl(&registry
            .module(self.module)
            .expect("registered module")
            .title)?;
        let page_title = match self.page_id {
            0 => String::new(),
            _ => text(&self.page, "title"),
        };
        view.set_title(&title, &page_title);
        if self.page_id > 0 {
            view.doc_header.breadcrumb = Breadcrumb::Page(self.page.clone());
        }
        let id: Array = [("id", self.page_id)].into_iter().collect();
        view.add_module_menu(&id)?;
        view.set_shortcut_context(self.module, &format!("{title} [{}]", self.page_id), &id)?;
        if previewable_page(shell, &self.page)?.is_some() {
            let attributes = self.preview_attributes(&self.page, None)?;
            let button = view.view_button(&attributes.unwrap_or_default())?;
            view.doc_header.add_button(button, "left", 2);
        }
        Ok(view)
    }

    /// `PreviewUriBuilder::create($page)->withLanguage($language)->buildDispatcherAttributes()`.
    fn preview_attributes(
        &self,
        page: &Array,
        language: Option<i64>,
    ) -> Result<Option<Vec<(String, String)>>, Error> {
        let Some((page_id, language_of_page)) = previewable_page(self.shell, page)? else {
            return Ok(None);
        };
        let language = language.unwrap_or(language_of_page);
        // the site is that of the root line of the translation, which a translated root page is not in
        let uid = int(page, "uid");
        if uid != page_id {
            let scope = self.shell.scope;
            let root_line = be_root_line(&scope.auth(), uid, "", &[])?;
            let uids: Vec<i64> = root_line.iter().map(|page| int(page, "uid")).collect();
            if scope.instance.sites().by_page_id(page_id, &uids).is_err() {
                return Ok(None);
            }
        }
        let uri = crate::preview::page_uri(self.shell.scope, page_id, language)?;
        if uri.is_empty() {
            return Ok(None);
        }
        dispatcher_attributes(self.shell, &uri).map(Some)
    }

    /// The button that opens a page in the frontend, disabled where there is none.
    fn preview_button(
        &self,
        page: &Array,
        language: Option<i64>,
        title: &str,
        icon: &str,
    ) -> Result<String, Error> {
        let attributes = match self.preview_attributes(page, language)? {
            Some(attributes) => {
                let attributes: Vec<(String, String)> = attributes
                    .into_iter()
                    .map(|(name, value)| (format!("data-{name}"), value))
                    .collect();
                format!(
                    " {}",
                    typo3_backend_utility::php::implode_attributes(&attributes)
                )
            }
            None => "disabled=\"true\"".to_string(),
        };
        Ok(format!(
            "<button {attributes} class=\"btn btn-default\" title=\"{title}\">{}</button>",
            self.icon(icon)?
        ))
    }

    /// The link to the form of pages, for all or some of their columns.
    fn edit_uri(&self, uids: &str, columns: &[&str]) -> Result<String, Error> {
        let mut parameters = Array::new();
        parameters.set_at(&["edit", "pages", uids], "edit");
        if !columns.is_empty() {
            let columns: Array = columns.iter().map(|column| Value::from(*column)).collect();
            parameters.set_at(&["columnsOnly", "pages"], columns);
        }
        parameters.insert("module", self.module);
        parameters.insert(
            "returnUrl",
            self.shell.request.normalized_params.request_uri.as_str(),
        );
        self.shell.uri("record_edit", &parameters)
    }

    fn render(
        &self,
        view: ModuleTemplate<'_, '_, '_>,
        template: &str,
        content: String,
        variables: Vec<(&str, Value)>,
    ) -> Result<Response, Error> {
        let mut all: Array = [("hasAccess", Value::Bool(self.has_access))]
            .into_iter()
            .collect();
        if self.has_access {
            all.insert("pageUid", self.page_id);
            all.insert("content", content);
            for (name, value) in variables {
                all.insert(name, value);
            }
            all.insert("headerContent", "");
            all.insert("footerContent", "");
        }
        view.render_response(Some(template), None, all)
    }
}

/// `PageInformationController::handleRequest()`.
pub(crate) fn overview_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let controller = Controller::new(&shell, "web_info_overview")?;
    let mut languages = IndexMap::new();
    let default = match &controller.site {
        BackendSite::Site(site) => site.default_language().map(|language| Language {
            language_id: language.language_id,
            title: language.title.clone(),
            flag_identifier: language.flag_identifier.clone(),
        }),
        BackendSite::Null => controller.site.all_languages().into_iter().next(),
    };
    if let Some(default) = default {
        languages.insert(default.language_id, default);
    }
    languages.extend(
        controller
            .site
            .available_languages(&shell, false, controller.page_id)?,
    );
    let groups = controller.field_groups()?;
    let depths = controller.depths()?;
    let data = controller.clean_up(&[
        (
            "pages",
            groups.iter().map(|group| group.key.clone()).collect(),
        ),
        ("depth", depths.keys().cloned().collect()),
        ("lang", languages.keys().map(|id| Key::Int(*id)).collect()),
    ])?;
    let depth = int(&data, "depth");
    let group = data
        .get(&Key::from("pages"))
        .filter(|value| !value.is_null())
        .map_or_else(|| "0".into(), to_string);
    let language = int(&data, "lang");
    let fields: &[String] = groups
        .iter()
        .find(|candidate| candidate.key == Key::from(group.as_str()))
        .map_or(&[], |group| &group.fields);
    let content = controller.page_table(depth, language, &languages, fields)?;
    let view = controller.view()?;
    let options: Array = groups
        .iter()
        .map(|group| (group.key.clone(), Value::from(group.label.as_str())))
        .collect();
    let titles: Array = languages
        .iter()
        .map(|(id, language)| (Key::Int(*id), Value::from(language.title.as_str())))
        .collect();
    controller.render(
        view,
        "PageInformation",
        content,
        vec![
            ("depthDropdownOptions", Value::Array(depths)),
            ("depthDropdownCurrentValue", Value::Int(depth)),
            ("pagesDropdownOptions", Value::Array(options)),
            ("pagesDropdownCurrentValue", Value::from(group)),
            ("langDropdownOptions", Value::Array(titles)),
            ("langDropdownCurrentValue", Value::Int(language)),
        ],
    )
}

impl Controller<'_, '_, '_> {
    /// `getFieldConfiguration()`.
    fn field_groups(&self) -> Result<Vec<FieldGroup>, Error> {
        let ts_config =
            typo3_backend_utility::tsconfig::pages_ts_config(&self.utility, self.page_id)?;
        let Some(Value::Array(definitions)) =
            path(&ts_config, &["mod.", "web_info.", "fieldDefinitions."])
        else {
            return Ok(Vec::new());
        };
        let mut tables = self.shell.scope.instance.tca.table_names();
        tables.sort();
        let tables: Vec<String> = tables
            .into_iter()
            .filter(|table| {
                let hidden = self
                    .utility
                    .schema(table)
                    .is_none_or(|schema| schema.is_hidden_in_ui());
                !hidden
                    && !HIDDEN_TABLES.contains(&table.as_str())
                    && self.check("tables_select", table)
            })
            .map(|table| format!("table_{table}"))
            .collect();
        let tables = tables.join(",");
        let mut groups: Vec<FieldGroup> = Vec::new();
        for (key, definition) in definitions.iter() {
            let Value::Array(definition) = definition else {
                return Err(Error::engine("a field definition is not an array"));
            };
            let key = key_string(key);
            let key = key.trim_matches('.');
            let label = text(definition, "label");
            let label = if label.is_empty() || label == "0" {
                key.to_string()
            } else {
                self.sl(&label)?
            };
            let fields = text(definition, "fields").replace("###ALL_TABLES###", &tables);
            groups.push(FieldGroup {
                key: Key::from(key),
                label,
                fields: crate::form_engine::data::trim_explode(",", &fields, true),
            });
        }
        Ok(groups)
    }

    /// `renderMainTable()`.
    fn page_table(
        &self,
        depth: i64,
        language: i64,
        languages: &IndexMap<i64, Language>,
        fields: &[String],
    ) -> Result<String, Error> {
        let mut restrictions = Restrictions::default();
        restrictions.add(Restriction::Deleted);
        let mut query = self.shell.scope.database.query_builder(restrictions);
        let parameter = query.create_named_parameter(self.page_id);
        let condition = query.expr().eq("uid", &parameter);
        query
            .select(&["*"])
            .from("pages", None)
            .and_where(condition)
            .and_where(self.utility.page_perms_clause(Permission::PAGE_SHOW));
        let Some(row) = query.fetch_one().map_err(database_error)? else {
            return Ok(String::new());
        };
        let page = typo3_authentication::row_to_array(&row);
        let translated = language > 0
            && record_translations(&self.utility, "pages", &page)?.contains_key(&language);
        let uid = int(&page, "uid");
        let mut rows = Vec::new();
        self.collect_pages(uid, depth, language, "", &mut rows)?;
        let root = if translated {
            self.pages(
                &[("l10n_parent", uid), ("sys_language_uid", language)],
                false,
            )?
        } else {
            self.pages(&[("uid", uid)], false)?
        };
        let Some(root) = root.into_iter().next() else {
            return Err(Error::engine("the page of the table is not accessible"));
        };
        let mut edit_uids = Vec::new();
        let mut out = String::new();
        for row in std::iter::once(&root).chain(&rows) {
            if self.may_edit(row)? {
                edit_uids.push(text(row, "uid"));
            }
            out.push_str(&self.page_row(row, languages, fields)?);
        }
        let header = self.page_header(&edit_uids.join(","), fields)?;
        Ok(format!(
            "\n            <div class=\"table-fit\">\n                <table class=\"table table-striped table-hover\" id=\"PageInformationControllerTable\">\n                    <thead>\n                        {}\n                    </thead>\n                    <tbody>\n                        {out}\n                    </tbody>\n                </table>\n            </div>",
            table_row(&header, fields)
        ))
    }

    /// The header cells with the buttons to edit a column of all pages.
    fn page_header(&self, uids: &str, fields: &[String]) -> Result<Array, Error> {
        let schema = self.utility.schema("pages").expect("pages have a schema");
        let mut cells = Array::new();
        for field in fields {
            let label = match schema.field(field) {
                Some(column) => Some(self.sl(&column.label)?),
                None => None,
            };
            let mut button = String::new();
            if let Some(label) = &label
                && !uids.is_empty()
                && uids != "0"
                && self.check("tables_modify", "pages")
                && self.check("non_exclude_fields", &format!("pages:{field}"))
            {
                let title = crate::form_engine::sprintf(
                    &self.sl(&format!("{LAYOUT}editThisColumn"))?,
                    &[Value::from(label.trim().trim_end_matches(':'))],
                );
                button = format!(
                    "<a class=\"btn btn-default\" href=\"{}\" title=\"{}\">{}</a>",
                    htmlspecialchars(&self.edit_uri(uids, &[field])?),
                    htmlspecialchars(&title),
                    self.icon("actions-document-open")?
                );
            }
            let cell = match field.as_str() {
                "title" => format!(
                    "{button}&nbsp;<strong>{}</strong>",
                    label.unwrap_or_default()
                ),
                "uid" => String::new(),
                "actual_backend_layout" => {
                    htmlspecialchars(&self.sl(&format!("{WEBINFO}actual_backend_layout"))?)
                }
                field => match field.strip_prefix("table_") {
                    Some(table) => {
                        let Some(schema) = self.utility.schema(table) else {
                            continue;
                        };
                        let mut title = self.sl(&schema.title())?;
                        if title.is_empty() || title == "0" {
                            title = table.to_string();
                        }
                        let icon = self
                            .shell
                            .scope
                            .backend
                            .icon_factory
                            .get_icon_for_record(table, &Array::new(), IconSize::Small)
                            .and_then(|icon| icon.render(None))
                            .map_err(fluid_error)?;
                        format!(
                            "&nbsp;<span title=\"{}\">{icon}</span>",
                            htmlspecialchars(&title)
                        )
                    }
                    None => format!(
                        "{button}&nbsp;<strong>{}</strong>",
                        htmlspecialchars(label.as_deref().unwrap_or(field))
                    ),
                },
            };
            cells.insert(field.as_str(), cell);
        }
        Ok(cells)
    }

    /// `getPageRecordsRecursive()`: the pages below a page with the lines of the tree.
    fn collect_pages(
        &self,
        pid: i64,
        depth: i64,
        language: i64,
        prefix: &str,
        rows: &mut Vec<Array>,
    ) -> Result<(), Error> {
        if depth <= 0 {
            return Ok(());
        }
        let pages = self.pages(&[("pid", pid), ("sys_language_uid", 0)], true)?;
        let mut count = 0;
        for page in &pages {
            let uid = int(page, "uid");
            let mut row = page.clone();
            if language > 0 {
                match record_translations(&self.utility, "pages", page)?.swap_remove(&language) {
                    Some(translation) => row = translation,
                    None => continue,
                }
            }
            count += 1;
            let is_last = pages.len() == count;
            row.insert(
                "treeIcons",
                format!(
                    "{prefix}<span class=\"treeline-icon treeline-icon-join{}\"></span>",
                    if is_last { "bottom" } else { "" }
                ),
            );
            let stops = row
                .get(&Key::from("php_tree_stop"))
                .is_some_and(Value::to_bool);
            rows.push(row);
            let prefix = format!(
                "{prefix}<span class=\"treeline-icon treeline-icon-{}\"></span>",
                if is_last { "clear" } else { "line" }
            );
            let depth = if stops { 0 } else { depth - 1 };
            self.collect_pages(uid, depth, language, &prefix, rows)?;
        }
        Ok(())
    }

    /// `getProcessedValue('pages', $field, ...)` of a page.
    fn processed(&self, row: &Array, field: &str) -> Result<String, Error> {
        let value = get_processed_value(
            &self.utility,
            &ProcessedValue {
                table: "pages",
                column: field,
                value: row.get(&Key::from(field)).cloned().unwrap_or(Value::Null),
                full_row: Some(row),
                ..Default::default()
            },
        )?;
        Ok(value.as_ref().map(to_string).unwrap_or_default())
    }

    /// `pages_drawItem()`.
    fn page_row(
        &self,
        row: &Array,
        languages: &IndexMap<i64, Language>,
        fields: &[String],
    ) -> Result<String, Error> {
        let mut cells = Array::new();
        let icon = self.page_icon(row)?;
        for field in fields {
            let cell = match field.as_str() {
                "title" => format!(
                    "<div class=\"treeline-container\">{}{icon}<span class=\"treeline-label\">{}{}</span></div>",
                    text(row, "treeIcons"),
                    if self.shows_page_id()? {
                        format!("[{}] ", text(row, "uid"))
                    } else {
                        String::new()
                    },
                    htmlspecialchars(&self.processed(row, field)?)
                ),
                "sys_language_uid" => match languages.get(&int(row, field)) {
                    Some(language) if languages.len() != 1 => {
                        let icon = self
                            .shell
                            .scope
                            .backend
                            .icon_factory
                            .get_icon(&language.flag_identifier, IconSize::Small, None, None)
                            .map_err(fluid_error)?;
                        icon.set_title(Some(&language.title));
                        format!(
                            "{} {}",
                            icon.render(None).map_err(fluid_error)?,
                            language.title
                        )
                    }
                    _ => String::new(),
                },
                "php_tree_stop" | "TSconfig" => {
                    let is_set = row
                        .get(&Key::from(field.as_str()))
                        .is_some_and(Value::to_bool);
                    if is_set {
                        "<strong>x</strong>".into()
                    } else {
                        "&nbsp;".into()
                    }
                }
                "actual_backend_layout" => {
                    let layout =
                        backend_layout_for_page(self.shell, &self.layouts, int(row, "uid"))?;
                    htmlspecialchars(&self.sl(&layout.title)?)
                }
                "backend_layout" | "backend_layout_next_level" => {
                    self.backend_layout(row, field)?
                }
                "uid" => {
                    let mut uid = 0;
                    let mut buttons = String::new();
                    if self.may_edit(row)? && int(row, "uid") > 0 {
                        uid = int(row, "uid");
                        let title = self.sl(&format!("{CORE}labels.showPage"))?;
                        buttons = self.preview_button(
                            row,
                            None,
                            &htmlspecialchars(&title),
                            "actions-view-page",
                        )?;
                        if self.check("tables_modify", "pages") {
                            buttons.push_str(&format!(
                                "<a class=\"btn btn-default\" href=\"{}\" title=\"{}\">{}</a>",
                                htmlspecialchars(&self.edit_uri(&uid.to_string(), &[])?),
                                htmlspecialchars(&self.sl(&format!("{LAYOUT}editPageProperties"))?),
                                self.icon("actions-page-open")?
                            ));
                        }
                    }
                    cells.insert("_UID_", uid);
                    format!("<div class=\"btn-group btn-group-sm\" role=\"group\">{buttons}</div>")
                }
                "shortcut" | "shortcut_mode" => {
                    if int(row, "doktype") != 4 {
                        continue;
                    }
                    htmlspecialchars(&self.processed(row, field)?)
                }
                field => match field.strip_prefix("table_") {
                    Some(table) => {
                        if self.utility.schema(table).is_none() {
                            continue;
                        }
                        match self.count(table, &[("pid", int(row, "uid"))])? {
                            0 => String::new(),
                            count => count.to_string(),
                        }
                    }
                    None => htmlspecialchars(&self.processed(row, field)?),
                },
            };
            cells.insert(field.as_str(), cell);
        }
        Ok(table_row(&cells, fields))
    }

    /// `getIcon()`: the icon of a page, with the context menu for pages the user may edit.
    fn page_icon(&self, row: &Array) -> Result<String, Error> {
        let icon = self
            .shell
            .scope
            .backend
            .icon_factory
            .get_icon_for_record("pages", row, IconSize::Small)
            .and_then(|icon| icon.render(None))
            .map_err(fluid_error)?;
        let icon = format!(
            "<span title=\"{}\">{icon}</span>",
            get_record_icon_alt_text(&self.utility, row, "pages", true)?
        );
        self.with_context_menu(icon, row)
    }

    fn with_context_menu(&self, icon: String, row: &Array) -> Result<String, Error> {
        let access = typo3_backend_utility::access::check_record_edit_access(
            &self.utility,
            "pages",
            row,
            false,
            false,
        )?;
        if !access.is_allowed {
            return Ok(icon);
        }
        let uid = row.get(&Key::from("uid")).cloned().unwrap_or(Value::Null);
        wrap_click_menu_on_icon(&self.utility, &icon, "pages", &uid, "", None)
    }

    /// `getBackendLayouts()` and `resolveBackendLayoutValue()`: the title of the layout, or a
    /// note for a layout that no longer exists.
    fn backend_layout(&self, row: &Array, field: &str) -> Result<String, Error> {
        let value = text(row, field);
        let items = backend_layout_items(self.shell, int(row, "uid"), field)?;
        let item = items.iter().rev().find(|(label, identifier, _)| {
            *identifier == value
                && !["", "0"].contains(&label.as_str())
                && !["", "0"].contains(&identifier.as_str())
        });
        if let Some((label, _, _)) = item {
            let translated = self.sl(label)?;
            let title = if translated.is_empty() {
                label
            } else {
                &translated
            };
            return Ok(htmlspecialchars(title));
        }
        let value = htmlspecialchars(&self.processed(row, field)?);
        if value.is_empty() {
            return Ok(value);
        }
        Ok(crate::form_engine::sprintf(
            &self.sl(&format!("{CORE}labels.noMatchingValue"))?,
            &[Value::from(value)],
        ))
    }
}

/// `addElement()`: a row of the table; missing cells extend the one before.
fn table_row(data: &Array, fields: &[String]) -> String {
    let mut attributes = String::new();
    let mut tag = "th";
    if let Some(uid) = data.get(&Key::from("_UID_")) {
        attributes = format!(" data-uid=\"{}\" data-l10nparent=\"0\"", to_string(uid));
        tag = "td";
    }
    let mut out = format!("<tr{attributes}>");
    let cell = |field: &str| text(data, field);
    let mut columns = String::new();
    let mut last = "";
    let mut count = 0;
    for field in fields {
        if data.contains_key(&Key::from(field.as_str())) {
            if !last.is_empty() {
                let class = if last == "title" {
                    "col-title col-responsive"
                } else {
                    ""
                };
                out.push_str(&format!(
                    "<{tag} class=\"{class}\"{columns}>{}</{tag}>",
                    cell(last)
                ));
            }
            last = field;
            count = 1;
        } else {
            if last.is_empty() {
                last = field;
            }
            count += 1;
        }
        columns = if count > 1 {
            format!(" colspan=\"{count}\"")
        } else {
            String::new()
        };
    }
    if !last.is_empty() {
        let class = if last == "title" {
            "col-title-flexible"
        } else {
            ""
        };
        out.push_str(&format!(
            "<{tag} class=\"{class} nowrap\"{columns}>{}</{tag}>",
            cell(last)
        ));
    }
    out.push_str("</tr>");
    out
}

/// `TranslationStatusController::handleRequest()`.
pub(crate) fn translations_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let controller = Controller::new(&shell, "web_info_translations")?;
    let languages = controller
        .site
        .available_languages(&shell, false, controller.page_id)?;
    let depths = controller.depths()?;
    let data = controller.clean_up(&[
        ("depth", depths.keys().cloned().collect()),
        ("lang", languages.keys().map(|id| Key::Int(*id)).collect()),
    ])?;
    let depth = int(&data, "depth");
    let language = int(&data, "lang");
    let mut content = String::new();
    if controller.page_id > 0 {
        let page = get_record_wsol(&controller.utility, "pages", controller.page_id, "*")?;
        let mut tree = vec![TreeItem {
            row: page.unwrap_or_default(),
            lines: String::new(),
        }];
        if depth != 0 {
            controller.collect_tree(controller.page_id, depth, "", &mut tree)?;
        }
        content = controller.translation_table(&tree, &languages, language)?;
    }
    let view = controller.view()?;
    let mut titles = Array::new();
    for (id, entry) in &languages {
        let title = match id {
            0 => shell.sl(
                "LLL:EXT:core/Resources/Private/Language/locallang_general.xlf:LGL.allLanguages",
            )?,
            _ => entry.title.clone(),
        };
        titles.insert(Key::Int(*id), title);
    }
    controller.render(
        view,
        "TranslationStatus",
        content,
        vec![
            ("depthDropdownOptions", Value::Array(depths)),
            ("depthDropdownCurrentValue", Value::Int(depth)),
            ("langDropdownOptions", Value::Array(titles)),
            ("langDropdownCurrentValue", Value::Int(language)),
        ],
    )
}

/// `AbstractTreeView::$fieldArray`.
const TREE_FIELDS: [&str; 28] = [
    "uid",
    "pid",
    "title",
    "is_siteroot",
    "doktype",
    "nav_title",
    "mount_pid",
    "php_tree_stop",
    "t3ver_state",
    "hidden",
    "starttime",
    "endtime",
    "fe_group",
    "module",
    "extendToSubpages",
    "nav_hide",
    "t3ver_wsid",
    "crdate",
    "tstamp",
    "sorting",
    "deleted",
    "perms_userid",
    "perms_groupid",
    "perms_user",
    "perms_group",
    "perms_everybody",
    "editlock",
    "l18n_cfg",
];

/// A page of the `PageTreeView` with the lines before its icon.
struct TreeItem {
    row: Array,
    lines: String,
}

impl Controller<'_, '_, '_> {
    /// `PageTreeView::getTree()`.
    fn collect_tree(
        &self,
        pid: i64,
        depth: i64,
        lines: &str,
        tree: &mut Vec<TreeItem>,
    ) -> Result<(), Error> {
        let pages = self.pages(&[("pid", pid), ("sys_language_uid", 0)], true)?;
        // `$res->rowCount()`: the servers count the rows of a result, SQLite answers 0, so
        // that no page is known as the last one there.
        let count = match self.shell.scope.instance.connection.platform() {
            typo3_database::Platform::Sqlite => 0,
            _ => pages.len(),
        };
        let mut shown = 0;
        for row in &pages {
            let is_mounted = {
                let user = self.shell.scope.user.borrow();
                let user = user.as_ref().expect("backend user");
                user.is_in_web_mount(&self.shell.scope.auth(), PageReference::Row(row))?
                    .is_some()
            };
            if !is_mounted {
                continue;
            }
            // without the fields left out the page has no context menu and no target of a shortcut
            let known =
                |(field, _): &(&Key, &Value)| TREE_FIELDS.iter().any(|f| **field == Key::from(*f));
            let fields = row.iter().filter(known);
            shown += 1;
            let is_last = shown == count;
            tree.push(TreeItem {
                row: fields
                    .map(|(field, value)| (field.clone(), value.clone()))
                    .collect(),
                lines: format!(
                    "{lines}<span class=\"treeline-icon treeline-icon-join{}\"></span>",
                    if is_last { "bottom" } else { "" }
                ),
            });
            let stops = row
                .get(&Key::from("php_tree_stop"))
                .is_some_and(Value::to_bool);
            if depth > 1 && !stops {
                let lines = format!(
                    "{lines}<span class=\"treeline-icon treeline-icon-{}\"></span>",
                    if is_last { "clear" } else { "line" }
                );
                self.collect_tree(int(row, "uid"), depth - 1, &lines, tree)?;
            }
        }
        Ok(())
    }

    /// The icon of a page with its title, as the translation status shows it.
    fn titled_icon(&self, row: &Array) -> Result<String, Error> {
        let icon = self
            .shell
            .scope
            .backend
            .icon_factory
            .get_icon_for_record("pages", row, IconSize::Small)
            .map_err(fluid_error)?;
        icon.set_title(Some(&get_record_icon_alt_text(
            &self.utility,
            row,
            "pages",
            false,
        )?));
        Ok(format!(
            "<span title=\"{}\">{}</span>",
            get_record_icon_alt_text(&self.utility, row, "pages", true)?,
            icon.render(None).map_err(fluid_error)?
        ))
    }

    /// The title of a page, linked to the Page module for users with access to it.
    fn module_link(
        &self,
        uid: i64,
        language: (&str, i64),
        view_mode: i64,
        title: &str,
        content: String,
    ) -> Result<String, Error> {
        let has_access = {
            let user = self.shell.scope.user.borrow();
            let user = self
                .shell
                .module_user(user.as_ref().expect("backend user"))?;
            self.shell.modules().access_granted("web_layout", &user)
        };
        if !has_access {
            return Ok(content);
        }
        let mut parameters = Array::new();
        parameters.insert("id", uid);
        parameters.set_at(&[language.0, "0"], language.1);
        parameters.insert("viewMode", view_mode);
        Ok(format!(
            "<a href=\"{}\" title=\"{}\">{content}</a>",
            htmlspecialchars(&self.shell.uri("web_layout", &parameters)?),
            self.sl(&format!("{WEBINFO}{title}"))?
        ))
    }

    fn nav_title(&self, row: &Array) -> String {
        match text(row, "nav_title") {
            title if title.is_empty() => title,
            title => format!(" [Nav: <em>{}</em>]", htmlspecialchars(&title)),
        }
    }

    fn content_count(&self, page: i64, language: i64) -> Result<String, Error> {
        let count = self.count(
            "tt_content",
            &[("pid", page), ("sys_language_uid", language)],
        )?;
        Ok(match count {
            0 => "-".into(),
            count => count.to_string(),
        })
    }

    fn uid_prefix(&self, row: &Array) -> Result<String, Error> {
        Ok(if self.shows_page_id()? {
            format!("[{}] ", int(row, "uid"))
        } else {
            String::new()
        })
    }

    /// `renderL10nTable()`.
    fn translation_table(
        &self,
        tree: &[TreeItem],
        languages: &IndexMap<i64, Language>,
        selected: i64,
    ) -> Result<String, Error> {
        let shown: Vec<&Language> = languages
            .values()
            .filter(|language| language.language_id != 0)
            .filter(|language| selected == 0 || selected == language.language_id)
            .collect();
        let mut uids: Vec<String> = Vec::new();
        let mut translated: IndexMap<i64, Vec<String>> = IndexMap::new();
        let mut rows = String::new();
        for item in tree {
            uids.push(text(&item.row, "uid"));
            rows.push_str("<tr>");
            rows.push_str(&self.default_cells(item)?);
            for language in &shown {
                rows.push_str(&self.language_cells(
                    &item.row,
                    language.language_id,
                    &mut translated,
                )?);
            }
            rows.push_str("</tr>");
        }
        let header = self.translation_header(languages, &shown, &uids, &translated)?;
        Ok(format!(
            "<div class=\"table-fit\"><table class=\"table table-striped table-hover\" id=\"langTable\"><thead><tr>{header}</tr></thead><tbody>{rows}</tbody></table></div>"
        ))
    }

    /// The cells of a page in the default language.
    fn default_cells(&self, item: &TreeItem) -> Result<String, Error> {
        let row = &item.row;
        let uid = int(row, "uid");
        let title = htmlspecialchars(&format!("{}{}", self.uid_prefix(row)?, text(row, "title")));
        let link = self.module_link(uid, ("languages", 0), 1, "lang_renderl10n_editPage", title)?;
        let icon = self.with_context_menu(self.titled_icon(row)?, row)?;
        let nav_title = match self.nav_title(row) {
            title if title.is_empty() => title,
            title => format!(" <span>{}</span>", title.trim_start()),
        };
        let visibility = int(row, "l18n_cfg");
        let hidden_in_default = visibility & 1 != 0;
        let status = if hidden_in_default {
            "danger"
        } else {
            "success"
        };
        let mut info = self.preview_button(
            row,
            None,
            &self.sl(&format!("{WEBINFO}lang_renderl10n_viewPage"))?,
            "actions-view-page",
        )?;
        if self.check("tables_modify", "pages") {
            info.push_str(&format!(
                "<a href=\"{}\" class=\"btn btn-default\" title=\"{}\">{}</a>",
                htmlspecialchars(&self.edit_uri(&uid.to_string(), &[])?),
                self.sl(&format!("{WEBINFO}lang_renderl10n_editPageProperties"))?,
                self.icon("actions-page-open")?
            ));
        }
        info.push_str("&nbsp;");
        for (is_set, number, letter) in [(hidden_in_default, 1, 'D'), (visibility & 2 != 0, 2, 'N')]
        {
            if !is_set {
                info.push_str("&nbsp;");
                continue;
            }
            let title = self.sl(&format!(
                "LLL:EXT:frontend/Resources/Private/Language/locallang_tca.xlf:pages.l18n_cfg.I.{number}"
            ))?;
            info.push_str(&format!(
                "<span title=\"{}\">{letter}</span>",
                htmlspecialchars(&title)
            ));
        }
        Ok(format!(
            "<td class=\"col-title col-responsive\"><div class=\"treeline-container\">{}{icon}<span class=\"treeline-label\">{link}{nav_title}</span></div></td><td class=\"{status} col-border-left col-nowrap\"><div class=\"btn-group btn-group-sm\">{info}</div></td><td class=\"{status}\" title=\"{}\" align=\"center\">{}</td>",
            item.lines,
            self.sl(&format!("{WEBINFO}lang_renderl10n_CEcount"))?,
            self.content_count(uid, 0)?
        ))
    }

    /// The cells of a page in another language: its translation or a checkbox to create it.
    fn language_cells(
        &self,
        page: &Array,
        language: i64,
        translated: &mut IndexMap<i64, Vec<String>>,
    ) -> Result<String, Error> {
        let uid = int(page, "uid");
        let mut status = if int(page, "l18n_cfg") & 3 != 0 {
            "danger"
        } else {
            ""
        };
        // getLangStatus()
        let mut query = self
            .shell
            .scope
            .database
            .query_builder(live_restrictions(self.shell));
        query.select(&["*"]).from("pages", None);
        for (field, value) in [("l10n_parent", uid), ("sys_language_uid", language)] {
            let parameter = query.create_named_parameter(value);
            let condition = query.expr().eq(field, &parameter);
            query.and_where(condition);
        }
        let rows = query.fetch_all().map_err(database_error)?;
        let Some(row) = rows.first().map(typo3_authentication::row_to_array) else {
            return Ok(format!(
                "<td class=\"{status} col-border-left\">&nbsp;</td><td class=\"{status}\">&nbsp;</td><td class=\"{status}\"><div class=\"form-check form-check-type-icon-toggle\"><input type=\"checkbox\" data-lang=\"{language}\" data-uid=\"{uid}\" name=\"newOL[{language}][{uid}]\" id=\"new-overlay-{language}-{uid}\" class=\"form-check-input\" value=\"1\" /><label class=\"form-check-label\" for=\"new-overlay-{language}-{uid}\"><span class=\"form-check-label-icon\"><span class=\"form-check-label-icon-checked\">{}</span><span class=\"form-check-label-icon-unchecked\">{}</span></span></label></div></td>",
                self.icon("actions-check")?,
                self.icon("empty-empty")?
            ));
        };
        translated
            .entry(language)
            .or_default()
            .push(text(&row, "uid"));
        let now = self.shell.scope.globals.exec_time;
        let end = int(&row, "endtime");
        let is_hidden =
            int(&row, "hidden") != 0 || (end > 0 && end < now) || now < int(&row, "starttime");
        if !is_hidden {
            status = "success";
        }
        let has_several = rows.len() > 1;
        if has_several {
            status = "warning";
        }
        let mut info = match self.uid_prefix(&row)? {
            prefix if prefix.is_empty() => prefix,
            prefix => format!(" {prefix}"),
        };
        info.push_str(&htmlspecialchars(&text(&row, "title")));
        info.push_str(&self.nav_title(&row));
        if has_several {
            info.push_str(&format!(
                "<div>{}</div>",
                self.sl(&format!("{WEBINFO}lang_renderl10n_badThingThereAre"))?
            ));
        }
        let link = self.module_link(
            uid,
            ("language", language),
            2,
            "lang_renderl10n_editTranslatedPage",
            info,
        )?;
        let translation = row.get(&Key::from("uid")).cloned().unwrap_or(Value::Null);
        let icon = wrap_click_menu_on_icon(
            &self.utility,
            &self.titled_icon(&row)?,
            "pages",
            &translation,
            "",
            None,
        )?;
        let label = |key: &str| self.sl(&format!("{WEBINFO}{key}"));
        let preview = self.preview_button(
            page,
            Some(language),
            &label("lang_renderl10n_viewTranslatedPage")?,
            "actions-view",
        )?;
        Ok(format!(
            "<td class=\"col-responsive col-border-left {status}\">{icon}{link}</td><td class=\"{status}\"><div class=\"btn-group btn-group-sm\">{preview}<a href=\"{}\" class=\"btn btn-default\" title=\"{}\">{}</a></div></td><td class=\"{status}\" title=\"{}\" align=\"center\">{}</td>",
            htmlspecialchars(&self.edit_uri(&to_string(&translation), &[])?),
            label("lang_renderl10n_editTranslatedPageProperties")?,
            self.icon("actions-open")?,
            label("lang_renderl10n_CEcount")?,
            self.content_count(uid, language)?
        ))
    }

    fn translation_header(
        &self,
        languages: &IndexMap<i64, Language>,
        shown: &[&Language],
        uids: &[String],
        translated: &IndexMap<i64, Vec<String>>,
    ) -> Result<String, Error> {
        let label = |key: &str| self.sl(&format!("{WEBINFO}{key}"));
        let edit_link = |uids: &[String], columns: &[&str], class: &str, title: &str| {
            Ok::<String, Error>(format!(
                "<a href=\"{}\" class=\"{class}\" title=\"{}\">{}</a>",
                htmlspecialchars(&self.edit_uri(&uids.join(","), columns)?),
                label(title)?,
                self.icon("actions-document-open")?
            ))
        };
        let edit = if self.check("tables_modify", "pages") {
            edit_link(
                uids,
                &["title", "nav_title", "l18n_cfg", "hidden"],
                "btn btn-default btn-sm",
                "lang_renderl10n_editAllPageProperties",
            )?
        } else {
            String::new()
        };
        let default = match languages.get(&0) {
            Some(language) => language.title.clone(),
            None => label("lang_renderl10n_default")?,
        };
        let mut header = format!(
            "<th>{}</th><th class=\"col-border-left\" colspan=\"2\">{}&nbsp;{edit}</th>",
            label("lang_renderl10n_page")?,
            htmlspecialchars(&default)
        );
        for language in shown {
            let id = language.language_id;
            let edit = match translated.get(&id) {
                Some(uids) => edit_link(
                    uids,
                    &["title", "nav_title", "hidden"],
                    "btn btn-default",
                    "lang_renderl10n_editAllTranslationedPageProperties",
                )?,
                None => String::new(),
            };
            let parameters: Array = [(
                "redirect",
                self.shell.request.normalized_params.request_uri.as_str(),
            )]
            .into_iter()
            .collect();
            let create = htmlspecialchars(&self.shell.uri("tce_db", &parameters)?);
            let icon = self
                .shell
                .scope
                .backend
                .icon_factory
                .get_icon(
                    "actions-document-new",
                    IconSize::Small,
                    None,
                    Some(IconState::Disabled),
                )
                .and_then(|icon| icon.render(None))
                .map_err(fluid_error)?;
            header.push_str(&format!(
                "<th class=\"col-border-left\">{}</th><th>{edit}</th><th><a href=\"{create}\" data-edit-url=\"{create}\" class=\"btn btn-default btn-sm disabled t3js-language-new\" data-lang=\"{id}\" title=\"{}\">{icon}</a></th>",
                htmlspecialchars(&language.title),
                label("lang_getlangsta_createNewTranslationHeaders")?
            ));
        }
        Ok(header)
    }
}
