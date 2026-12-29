//! The record history of `typo3/cms-backend` (`record_history`): `ElementHistoryController` with
//! the change log of a record or page, the differences since an entry and their rollback
//! (`RecordHistory`, `RecordHistoryRollback`), for the live workspace.

use std::cell::RefCell;
use std::collections::HashMap;

use typo3_authentication::user::Permission;
use typo3_backend_utility::diff::{Granularity, diff};
use typo3_backend_utility::php::{get, get_int, get_string};
use typo3_backend_utility::processed_value::{Request as ProcessedValue, get_processed_value};
use typo3_backend_utility::{TcaSchema, record as records};
use typo3_database::{Order, Restriction, Restrictions};
use typo3_fluid_typo3::icon::IconSize;
use typo3_frontend::Response;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::data_handler::{
    data_handler_error, set_update_signal, with_data_handler, with_environment,
};
use crate::event::{AfterHistoryRollbackFinishedEvent, BeforeHistoryRollbackStartEvent};
use crate::php::{key_string, strip_tags, to_int, to_string};
use crate::shell::Shell;
use crate::simple_data_handler::parameter;
use crate::template::{
    Breadcrumb, Button, DropDownButton, DropDownItem, DropDownKind, LinkButton, ModuleTemplate,
};

const LABELS: &str = "LLL:EXT:backend/Resources/Private/Language/locallang_show_rechis.xlf:";

/// `RecordHistoryStore::ACTION_*`.
mod action {
    pub const ADD: i64 = 1;
    pub const MODIFY: i64 = 2;
    pub const MOVE: i64 = 3;
    pub const DELETE: i64 = 4;
    pub const UNDELETE: i64 = 5;
    pub const STAGE_CHANGE: i64 = 6;
    pub const PUBLISH: i64 = 7;
}

fn array_of(array: &Array, key: &str) -> Array {
    array.array_at(&[key]).cloned().unwrap_or_default()
}

/// `$array[$key] ?? null` as a filled value.
fn value_of(array: &Array, key: &str) -> Option<Value> {
    get(array, key).filter(|value| !value.is_null()).cloned()
}

/// `explode(':', $element)` of a table and uid.
fn split_element(element: &str) -> (String, i64) {
    let mut parts = element.split(':');
    let table = parts.next().unwrap_or_default().to_string();
    (
        table,
        to_int(&Value::from(parts.next().unwrap_or_default())),
    )
}

/// `RecordHistory::sanitizeElementValue()`.
fn sanitize_element(element: &str) -> String {
    let valid = element.split_once(':').is_some_and(|(table, uid)| {
        !table.is_empty()
            && table
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.'))
            && !uid.is_empty()
            && uid.bytes().all(|byte| byte.is_ascii_digit())
    });
    if valid {
        element.to_string()
    } else {
        String::new()
    }
}

/// `RecordHistory::getCreationInformationForRecord()`: the oldest "add" entry of a record.
pub(crate) fn creation_information(
    scope: &Scope<'_>,
    table: &str,
    uid: i64,
) -> Result<Option<Array>, Error> {
    let mut query = scope.database.query_builder(Default::default());
    let table = query.create_named_parameter(table);
    let uid = query.create_named_parameter(uid);
    let kind = query.create_named_parameter(action::ADD);
    let conditions = [
        query.expr().eq("tablename", &table),
        query.expr().eq("recuid", &uid),
        query.expr().eq("actiontype", &kind),
    ];
    query
        .select_literal(vec!["*".into()])
        .from("sys_history", None);
    for condition in conditions {
        query.and_where(condition);
    }
    query.order_by("uid", Order::Asc).set_max_results(1);
    Ok(query
        .fetch_one()
        .map_err(typo3_backend_utility::database_error)?
        .map(|row| typo3_authentication::row_to_array(&row)))
}

/// `RecordHistory`.
struct RecordHistory<'h, 's, 'a> {
    shell: &'h Shell<'s, 'a>,
    utility: &'h typo3_backend_utility::Context<'h>,
    element: String,
    last_entry: i64,
    show_sub_elements: bool,
    max_steps: usize,
    page_access: RefCell<HashMap<i64, bool>>,
}

/// The page of an element, and its translations as `table:uid` with their language.
type Translations = (i64, Vec<(String, i64)>);

/// `getDiff()`: the merged changes by `table:uid`.
#[derive(Default)]
struct Differences {
    new_data: Array,
    old_data: Array,
    inserts_deletes: Array,
    moves: Array,
}

impl RecordHistory<'_, '_, '_> {
    /// The table and uid of the last entry (`getHistoryEntry()`).
    fn element_of_entry(&self, entry: i64) -> Result<Option<String>, Error> {
        let mut query = self.shell.scope.database.query_builder(Default::default());
        let uid = query.create_named_parameter(entry);
        let condition = query.expr().eq("uid", &uid);
        query
            .select(&["uid", "tablename", "recuid"])
            .from("sys_history", None)
            .and_where(condition);
        Ok(query
            .fetch_one()
            .map_err(typo3_backend_utility::database_error)?
            .map(|row| {
                let row = typo3_authentication::row_to_array(&row);
                format!(
                    "{}:{}",
                    get_string(&row, "tablename"),
                    get_int(&row, "recuid")
                )
            }))
    }

    /// `getChangeLog()`, newest first.
    fn change_log(&self) -> Result<Vec<Array>, Error> {
        if self.element.is_empty() {
            return Ok(Vec::new());
        }
        let (table, uid) = split_element(&self.element);
        let mut entries = self.record_entries(&table, uid)?;
        if table == "pages" && self.show_sub_elements && self.has_page_access("pages", uid)? {
            for schema in self.utility.schemas() {
                let sub_table = schema.table();
                let mut query = self.shell.scope.database.query_builder(Default::default());
                let pid = query.create_named_parameter(uid);
                let condition = query.expr().eq("pid", &pid);
                query
                    .select(&["uid"])
                    .from(sub_table, None)
                    .and_where(condition);
                for row in query
                    .fetch_all()
                    .map_err(typo3_backend_utility::database_error)?
                {
                    let uid = get_int(&typo3_authentication::row_to_array(&row), "uid");
                    entries.extend(self.record_entries(sub_table, uid)?);
                }
            }
        }
        let key = |entry: &Array| (get_int(entry, "tstamp"), get_int(entry, "uid"));
        entries.sort_by_key(|entry| std::cmp::Reverse(key(entry)));
        entries.dedup_by_key(|entry| get_int(entry, "uid"));
        entries.truncate(self.max_steps);
        Ok(entries)
    }

    /// `getHistoryDataForRecord()` with `findEventsForRecord()`.
    fn record_entries(&self, table: &str, uid: i64) -> Result<Vec<Array>, Error> {
        let may_select = self
            .shell
            .scope
            .user
            .borrow()
            .as_ref()
            .expect("backend user")
            .check("tables_select", table);
        if self.utility.schema(table).is_none()
            || !may_select
            || !self.has_page_access(table, uid)?
        {
            return Ok(Vec::new());
        }
        let mut query = self.shell.scope.database.query_builder(Default::default());
        let table = query.create_named_parameter(table);
        let uid = query.create_named_parameter(uid);
        let mut conditions = vec![
            query.expr().eq("tablename", &table),
            query.expr().eq("recuid", &uid),
            query.expr().eq("workspace", 0),
        ];
        if self.last_entry != 0 {
            let entry = query.create_named_parameter(self.last_entry);
            conditions.push(query.expr().gte("uid", &entry));
        }
        query
            .select_literal(vec!["*".into()])
            .from("sys_history", None);
        for condition in conditions {
            query.and_where(condition);
        }
        query
            .set_max_results(self.max_steps as u64)
            .order_by("tstamp", Order::Desc);
        Ok(query
            .fetch_all()
            .map_err(typo3_backend_utility::database_error)?
            .iter()
            .map(|row| prepare_entry(typo3_authentication::row_to_array(row)))
            .collect())
    }

    /// `hasPageAccess()`.
    fn has_page_access(&self, table: &str, uid: i64) -> Result<bool, Error> {
        let record = |table: &str, uid: i64| {
            records::get_record(self.utility, table, &Value::Int(uid), "*", "", false)
        };
        let page = if table == "pages" {
            uid
        } else {
            record(table, uid)?.map_or(0, |record| get_int(&record, "pid"))
        };
        if page == 0
            && self
                .utility
                .schema(table)
                .is_some_and(|schema| schema.ignores_root_level_restriction())
        {
            return Ok(true);
        }
        if let Some(access) = self.page_access.borrow().get(&page) {
            return Ok(*access);
        }
        let deleted_field = self
            .utility
            .schema("pages")
            .and_then(|schema| schema.soft_delete_field())
            .unwrap_or_default();
        let deleted_page = record("pages", page)?
            .filter(|row| get(row, &deleted_field).is_some_and(Value::to_bool));
        let access = match deleted_page {
            Some(mut row) => {
                // the parent of the deleted page has to be in a web mount
                let parent = get_int(&row, "pid");
                row.insert("uid", parent);
                let scope = self.shell.scope;
                scope
                    .user
                    .borrow()
                    .as_ref()
                    .expect("backend user")
                    .does_user_have_access(&scope.auth(), &row, Permission::PAGE_SHOW)?
            }
            None => {
                let clause = self.utility.page_perms_clause(Permission::PAGE_SHOW);
                records::read_page_access(self.utility, page, &clause)?.is_some()
            }
        };
        self.page_access.borrow_mut().insert(page, access);
        Ok(access)
    }

    /// `getTranslations()`.
    fn translations(&self, element: &str) -> Result<Option<Translations>, Error> {
        let (table, uid) = split_element(element);
        let Some(schema) = self.utility.schema(&table) else {
            return Ok(None);
        };
        let (Some(language_field), Some(parent_field)) = (
            schema.language_field(),
            schema.translation_origin_pointer_field(),
        ) else {
            return Ok(None);
        };
        let record = |uid: i64| -> Result<Array, Error> {
            Ok(
                records::get_record(self.utility, &table, &Value::Int(uid), "*", "", true)?
                    .unwrap_or_default(),
            )
        };
        let mut root = record(uid)?;
        let mut default_uid = uid;
        let parent = get_int(&root, &parent_field);
        if parent != 0 && parent != uid {
            default_uid = parent;
            root = record(parent)?;
        }
        let page = if table == "pages" {
            default_uid
        } else {
            get_int(&root, "pid")
        };
        let mut translations = vec![(
            format!("{table}:{default_uid}"),
            get_int(&root, &language_field),
        )];
        let mut query = self.shell.scope.database.query_builder(
            crate::record_list::translation::live_restrictions(self.shell),
        );
        let parameter = query.create_named_parameter(default_uid);
        let condition = query.expr().eq(&parent_field, &parameter);
        query
            .select_literal(vec!["*".into()])
            .from(&table, None)
            .and_where(condition);
        for row in query
            .fetch_all()
            .map_err(typo3_backend_utility::database_error)?
        {
            let row = typo3_authentication::row_to_array(&row);
            translations.push((
                format!("{table}:{}", get_int(&row, "uid")),
                get_int(&row, &language_field),
            ));
        }
        Ok(Some((page, translations)))
    }
}

/// `prepareEventDataFromQueryBuilder()` of a row.
fn prepare_entry(mut row: Array) -> Array {
    let Some(data) = value_of(&row, "history_data").map(|data| to_string(&data)) else {
        return row;
    };
    let data = if data.starts_with('a') {
        typo3_php::serialize::unserialize(data.as_bytes())
    } else {
        crate::shell::json_decode(&data)
    }
    .unwrap_or(Value::Null);
    if let Value::Array(data) = &data {
        for name in ["newRecord", "oldRecord"] {
            if let Some(record) = value_of(data, name) {
                row.insert(name, record);
            }
        }
    }
    row.insert("history_data", data);
    row
}

/// `getDiff()` of a change log from new to old.
fn differences(change_log: &[Array]) -> Differences {
    let mut result = Differences::default();
    for entry in change_log {
        let element = format!(
            "{}:{}",
            get_string(entry, "tablename"),
            get_int(entry, "recuid")
        );
        match get_int(entry, "actiontype") {
            action::MODIFY => {
                let old = array_of(entry, "oldRecord");
                if get(&result.new_data, &element).is_none() {
                    result
                        .new_data
                        .insert(element.as_str(), array_of(entry, "newRecord"));
                    result.old_data.insert(element.as_str(), old);
                } else {
                    let merged = typo3_php::array::array_merge(&[
                        &array_of(&result.old_data, &element),
                        &old,
                    ]);
                    result.old_data.insert(element.as_str(), merged);
                }
            }
            action::MOVE => {
                let previous = entry
                    .array_at(&["history_data", "oldData"])
                    .cloned()
                    .unwrap_or_default();
                if value_of(&previous, "pid").is_some() {
                    result.moves.insert(element.as_str(), previous);
                }
            }
            kind @ (action::ADD | action::UNDELETE | action::DELETE) => {
                let change = if kind == action::DELETE { -1 } else { 1 };
                let count = get_int(&result.inserts_deletes, &element) + change;
                if count == 0 {
                    result.inserts_deletes.remove(&Key::from(element.as_str()));
                } else {
                    result.inserts_deletes.insert(element.as_str(), count);
                }
            }
            _ => {}
        }
    }
    // the fields without an effective change
    let elements: Vec<Key> = result.new_data.iter().map(|(key, _)| key.clone()).collect();
    for element in elements {
        let name = key_string(&element);
        let mut new = array_of(&result.new_data, &name);
        let mut old = array_of(&result.old_data, &name);
        let unchanged: Vec<Key> = new
            .iter()
            .filter(|(field, value)| {
                typo3_php::compare::identical(value, old.get(field).unwrap_or(&Value::Null))
            })
            .map(|(field, _)| field.clone())
            .collect();
        for field in &unchanged {
            new.remove(field);
            old.remove(field);
        }
        if new.is_empty() && old.is_empty() {
            result.new_data.remove(&element);
            result.old_data.remove(&element);
        } else {
            result.new_data.insert(element.clone(), new);
            result.old_data.insert(element, old);
        }
    }
    result
}

/// `ElementHistoryController`.
struct Controller<'h, 's, 'a> {
    shell: &'h Shell<'s, 'a>,
    utility: &'h typo3_backend_utility::Context<'h>,
    history: RecordHistory<'h, 's, 'a>,
    return_url: String,
    show_differences: bool,
    variables: Array,
}

/// `processSettings()`: the settings of the user, updated by the submitted form.
fn settings(shell: &Shell<'_, '_>, request: &BackendRequest) -> Result<Array, Error> {
    let scope = shell.scope;
    let ctx = scope.auth();
    let mut user = scope.user.borrow_mut();
    let user = user.as_mut().expect("backend user");
    let mut settings = match user.module_data(&ctx, "history", "") {
        Some(Value::Array(settings)) => settings,
        _ => [
            ("maxSteps", Value::from("")),
            ("showDiff", Value::Int(1)),
            ("showSubElements", Value::Int(1)),
        ]
        .into_iter()
        .collect(),
    };
    let submitted = request
        .body
        .as_ref()
        .map(|body| array_of(body, "settings"))
        .unwrap_or_default();
    if !submitted.is_empty() {
        settings = typo3_php::array::array_merge(&[&settings, &submitted]);
        user.push_module_data(&ctx, "history", Value::Array(settings.clone()), false)?;
    }
    Ok(settings)
}

/// `mainAction()`.
pub(crate) fn main_action(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    if scope
        .user
        .borrow()
        .as_ref()
        .is_some_and(|user| user.workspace > 0)
    {
        return Err(Error::unsupported("the record history in a workspace"));
    }
    let mut view = ModuleTemplate::new(&shell, "record_history")?;
    let utility = shell.utility();
    let return_url = crate::edit_document::sanitize_local_url(
        scope,
        request,
        &parameter(request, "returnUrl")
            .map(|url| to_string(&url))
            .unwrap_or_default(),
    )?;
    let last_entry = parameter(request, "historyEntry").map_or(0, |entry| to_int(&entry));
    let rollback_fields = request
        .body
        .as_ref()
        .and_then(|body| value_of(body, "rollbackFields"))
        .map(|fields| to_string(&fields));
    let element = parameter(request, "element").map(|element| to_string(&element));
    let settings = settings(&shell, request)?;
    let enabled = |name: &str| get(&settings, name).is_some_and(Value::to_bool);
    let max_steps = if enabled("maxSteps") {
        get_int(&settings, "maxSteps")
    } else {
        20
    };
    let mut history = RecordHistory {
        shell: &shell,
        utility: &utility,
        element: sanitize_element(element.as_deref().unwrap_or_default()),
        last_entry,
        show_sub_elements: enabled("showSubElements"),
        // `$maxSteps ?: 0` and negative numbers do not limit the change log
        max_steps: usize::try_from(max_steps)
            .ok()
            .filter(|steps| *steps > 0)
            .unwrap_or(i64::MAX as usize),
        page_access: RefCell::new(HashMap::new()),
    };
    if last_entry != 0
        && history.element.is_empty()
        && let Some(element) = history.element_of_entry(last_entry)?
    {
        history.element = element;
    }
    let mut controller = Controller {
        shell: &shell,
        utility: &utility,
        history,
        return_url,
        show_differences: enabled("showDiff"),
        variables: [("isUserInWorkspace", Value::Bool(false))]
            .into_iter()
            .collect(),
    };
    let change_log = controller.history.change_log()?;
    if !change_log.is_empty() {
        if let Some(fields) = rollback_fields {
            rollback(&shell, &utility, &fields, differences(&change_log))?;
        } else if last_entry != 0 {
            controller.display_differences(&differences(&change_log))?;
            let button = LinkButton {
                href: controller.url(&[("historyEntry", "")])?,
                title: shell.sl(&format!("{LABELS}fullView"))?,
                show_label_text: true,
                icon: Some(view.icon("actions-view-go-back", IconSize::Small)?),
                ..Default::default()
            };
            view.doc_header.add_button(Button::Link(button), "left", 1);
        }
        controller.display_history(&change_log)?;
    }
    let mut edit_lock = false;
    if !controller.history.element.is_empty() {
        let (table, uid) = split_element(&controller.history.element);
        let row = records::get_record(&utility, &table, &Value::Int(uid), "*", "", false)?;
        controller.set_page_path(&mut view, &table, uid, row.as_ref())?;
        edit_lock = controller.edit_lock(&table, uid, row.as_ref())?;
        let page = row.map_or(0, |row| get_int(&row, "pid"));
        if table != "pages"
            && page > 0
            && records::read_page_access(
                &utility,
                page,
                &utility.page_perms_clause(Permission::PAGE_SHOW),
            )?
            .is_some()
        {
            let element = format!("pages:{page}");
            let button = LinkButton {
                href: controller.url(&[("element", &element), ("historyEntry", "")])?,
                title: shell.sl(&format!("{LABELS}elementHistory_link"))?,
                show_label_text: true,
                icon: Some(view.icon("apps-pagetree-page-default", IconSize::Small)?),
                ..Default::default()
            };
            view.doc_header.add_button(Button::Link(button), "left", 2);
        }
    }
    if let Some(element) = &element {
        controller.add_language_switcher(&mut view, element)?;
    }
    let form_url = controller.url(&[])?;
    if !controller.return_url.is_empty() {
        let button = LinkButton {
            href: controller.return_url.clone(),
            title: shell
                .sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:rm.closeDoc")?,
            show_label_text: true,
            icon: Some(view.icon("actions-close", IconSize::Small)?),
            ..Default::default()
        };
        view.doc_header.add_button(Button::Link(button), "left", 1);
    }
    let mut variables = controller.variables;
    variables.insert("editLock", edit_lock);
    variables.insert("moduleSettings", settings);
    variables.insert("settingsFormUrl", form_url);
    view.render_response(Some("RecordHistory/Main"), None, variables)
}

impl Controller<'_, '_, '_> {
    /// `buildUrl()`.
    fn url(&self, overrides: &[(&str, &str)]) -> Result<String, Error> {
        let mut parameters = Array::new();
        if !self.history.element.is_empty() {
            parameters.insert("element", self.history.element.as_str());
        }
        parameters.insert("historyEntry", self.history.last_entry);
        if !self.return_url.is_empty() {
            parameters.insert("returnUrl", self.return_url.as_str());
        }
        for (name, value) in overrides {
            parameters.insert(*name, *value);
        }
        self.shell.uri("record_history", &parameters)
    }

    fn schema(&self, table: &str) -> Result<std::rc::Rc<TcaSchema>, Error> {
        self.utility.schema(table).ok_or_else(|| {
            Error::exception(
                "TYPO3\\CMS\\Core\\Schema\\Exception\\UndefinedSchemaException",
                1661540376,
                format!("No TCA schema exists for the name \"{table}\"."),
            )
        })
    }

    /// `generateTitle()`.
    fn title(&self, table: &str, uid: i64) -> Result<String, Error> {
        if !self.schema(table)?.has_label() {
            return Ok(String::new());
        }
        let record = records::get_record(self.utility, table, &Value::Int(uid), "*", "", false)?
            .unwrap_or_default();
        records::get_record_title(self.utility, table, &record, false, true)
    }

    /// `generatePageTitle()`.
    fn page_title(&self, page: i64) -> Result<String, Error> {
        let title = if page > 0 {
            self.title("pages", page)?
        } else {
            String::new()
        };
        Ok(if title.is_empty() {
            format!("[{page}]")
        } else {
            format!("{title} [{page}]")
        })
    }

    /// `setPagePath()`.
    fn set_page_path(
        &mut self,
        view: &mut ModuleTemplate<'_, '_, '_>,
        table: &str,
        uid: i64,
        row: Option<&Array>,
    ) -> Result<(), Error> {
        let page = if table == "pages" {
            uid
        } else {
            row.map_or(0, |row| get_int(row, "pid"))
        };
        let clause = self.utility.page_perms_clause(Permission::PAGE_SHOW);
        if let Some(page) = records::read_page_access(self.utility, page, &clause)?
            && get(&page, "uid").is_some()
        {
            view.doc_header.breadcrumb = Breadcrumb::Page(page);
        }
        let title = self.shell.sl(&self.schema(table)?.title())?;
        let record_title = self.title(table, uid)?;
        self.variables.insert("recordTable", table);
        self.variables.insert("recordTableReadable", title);
        self.variables.insert("recordUid", uid);
        self.variables.insert("recordTitle", record_title);
        Ok(())
    }

    /// `getEditLockFromElement()`.
    fn edit_lock(&self, table: &str, uid: i64, row: Option<&Array>) -> Result<bool, Error> {
        if self.shell.is_admin() {
            return Ok(false);
        }
        let schema = self.schema(table)?;
        if uid == 0 {
            return Ok(!schema.ignores_root_level_restriction());
        }
        let Some(field) = schema.edit_lock_field() else {
            return Ok(false);
        };
        let page = if table == "pages" {
            row.cloned()
        } else {
            let pid = row.map_or(0, |row| get_int(row, "pid"));
            records::get_record(self.utility, "pages", &Value::Int(pid), "*", "", false)?
        };
        Ok(page.is_some_and(|page| get(&page, &field).is_some_and(Value::to_bool)))
    }

    /// `addLanguageSwitcher()`.
    fn add_language_switcher(
        &self,
        view: &mut ModuleTemplate<'_, '_, '_>,
        element: &str,
    ) -> Result<(), Error> {
        let Some((page, translations)) = self.history.translations(element)? else {
            return Ok(());
        };
        let languages = crate::page_context::site_of_page(self.shell.scope, page)?
            .available_languages(self.shell, false, page)?;
        let mut button = DropDownButton {
            label: self.shell.sl("core.core:labels.language")?,
            show_label_text: true,
            ..Default::default()
        };
        for (translation, language) in translations {
            let Some(language) = languages.get(&language) else {
                continue;
            };
            let active = translation == element;
            let parameters: Array = [
                ("element", translation.as_str()),
                ("returnUrl", self.return_url.as_str()),
            ]
            .into_iter()
            .collect();
            button.items.push(
                DropDownItem::new(DropDownKind::Radio)
                    .with_active(active)
                    .with_icon(view.icon(&language.flag_identifier, IconSize::Medium)?)
                    .with_href(self.shell.uri("record_history", &parameters)?)
                    .with_label(language.title.clone()),
            );
            if active {
                button.label = language.title.clone();
            }
        }
        view.doc_header.language_selector = Some(Button::DropDown(button));
        Ok(())
    }

    /// The labels of changed fields, comma separated.
    fn field_names(&self, table: &str, fields: &Array) -> Result<String, Error> {
        let schema = self.utility.schema(table);
        let mut names = Vec::new();
        for (field, _) in fields.iter() {
            let label = schema
                .as_ref()
                .and_then(|schema| schema.field(&key_string(field)))
                .map(|field| self.shell.sl(&field.label))
                .transpose()?
                .unwrap_or_default()
                .replace(':', "");
            if !label.is_empty() && label != "0" {
                names.push(label);
            }
        }
        Ok(names.join(","))
    }

    /// Adds the names or the differences of the changed fields to a line.
    fn add_changes(
        &self,
        line: &mut Array,
        table: &str,
        uid: i64,
        (old, new): (&Array, &Array),
        with_rollback: bool,
    ) -> Result<(), Error> {
        if self.show_differences {
            let differences = self.render_differences(table, uid, (old, new), with_rollback)?;
            line.insert("differences", differences);
        } else {
            line.insert("fieldNames", self.field_names(table, new)?);
        }
        Ok(())
    }

    /// `renderDiff()`.
    fn render_differences(
        &self,
        table: &str,
        uid: i64,
        (old, new): (&Array, &Array),
        with_rollback: bool,
    ) -> Result<Array, Error> {
        let mut lines = Array::new();
        let Some(schema) = self.utility.schema(table) else {
            return Ok(lines);
        };
        for (name, _) in new.iter() {
            let name = key_string(name);
            let Some(field) = schema.field(&name) else {
                continue;
            };
            if field.is_type("passthrough") {
                continue;
            }
            let value = |record: &Array| value_of(record, &name).unwrap_or_else(|| Value::from(""));
            let result = if field.is_type("flex") {
                let format = |record: &Array| -> Result<String, Error> {
                    let text = crate::flex_form_value::format(
                        self.shell,
                        table,
                        &name,
                        &to_string(&value(record)),
                        uid,
                        &field.configuration,
                    )?;
                    Ok(strip_tags(&text))
                };
                diff(&format(old)?, &format(new)?, Granularity::Character)
            } else if field.config("MM").is_some_and(Value::to_bool) {
                let titles = |record: &Array| {
                    self.relation_titles(table, &field.configuration, &value(record))
                };
                diff(&titles(old)?, &titles(new)?, Granularity::Word)
            } else {
                let format = |record: &Array| -> Result<String, Error> {
                    let processed = get_processed_value(
                        self.utility,
                        &ProcessedValue {
                            table,
                            column: &name,
                            value: value(record),
                            default_passthrough: true,
                            uid: Value::Int(uid),
                            ..Default::default()
                        },
                    )?;
                    Ok(strip_tags(
                        &processed.map(|value| to_string(&value)).unwrap_or_default(),
                    ))
                };
                diff(&format(old)?, &format(new)?, Granularity::Word)
            };
            let rollback_fields = if uid != 0 && with_rollback {
                format!("{table}:{uid}:{name}")
            } else {
                String::new()
            };
            let line: Array = [
                ("title", self.shell.sl(&field.label)?),
                ("rollbackFields", rollback_fields),
                (
                    "result",
                    result.replace("\\r\\n", "\\n").replace("\\n", "\n"),
                ),
            ]
            .into_iter()
            .collect();
            lines.push(line);
        }
        Ok(lines)
    }

    /// `resolveRelationTitles()`.
    fn relation_titles(
        &self,
        table: &str,
        configuration: &Array,
        uids: &Value,
    ) -> Result<String, Error> {
        let related = with_environment(self.shell, |environment, user| {
            let ctx = typo3_datahandler::context::Ctx::new(environment, user);
            let mut handler = typo3_datahandler::relation::RelationHandler::new(&ctx, 0);
            handler
                .initialize_for_field(
                    table,
                    configuration,
                    &Value::Int(0),
                    &Value::from(to_string(uids)),
                )
                .map_err(data_handler_error)?;
            let rows = handler.from_db().map_err(data_handler_error)?;
            Ok(handler
                .item_array
                .iter()
                .filter_map(|item| {
                    let row = rows.get(&item.table)?.get(&item.id_int())?;
                    Some((item.table.clone(), row.clone()))
                })
                .collect::<Vec<_>>())
        })?;
        let titles = related
            .iter()
            .map(|(table, row)| records::get_record_title(self.utility, table, row, false, true))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(titles.join(", "))
    }

    /// `displayMultipleDiff()`: what a rollback would change.
    fn display_differences(&mut self, differences: &Differences) -> Result<(), Error> {
        let mut elements: Vec<String> = Vec::new();
        for part in [
            &differences.new_data,
            &differences.inserts_deletes,
            &differences.old_data,
            &differences.moves,
        ] {
            for (element, _) in part.iter() {
                let element = key_string(element);
                if !elements.contains(&element) {
                    elements.push(element);
                }
            }
        }
        let mut lines = Array::new();
        for element in &elements {
            let (table, uid) = split_element(element);
            let mut line = Array::new();
            match get_int(&differences.inserts_deletes, element) {
                1 => line.insert("insertDelete", "delete"),
                -1 => line.insert("insertDelete", "insert"),
                _ => {}
            }
            let new = array_of(&differences.new_data, element);
            if !new.is_empty() {
                let old = array_of(&differences.old_data, element);
                self.add_changes(&mut line, &table, uid, (&new, &old), true)?;
            }
            if let Some(Value::Array(previous)) = get(&differences.moves, element) {
                let page = get_int(previous, "pid");
                let current =
                    records::get_record(self.utility, &table, &Value::Int(uid), "pid", "", false)?;
                if current.is_some_and(|current| get_int(&current, "pid") == page) {
                    line.insert("movedBackWithinPage", true);
                } else {
                    line.insert("movedBackToPage", self.page_title(page)?);
                }
            }
            line.insert("rollbackFields", element.as_str());
            line.insert("title", self.title(&table, uid)?);
            line.insert("recordTable", table);
            line.insert("recordUid", uid);
            lines.push(line);
        }
        if !elements.is_empty() {
            let url = self.url(&[])?;
            self.variables.insert("rollbackFormUrl", url);
            self.variables.insert("multipleDiff", lines);
        }
        self.variables.insert("showDifferences", true);
        Ok(())
    }

    /// The user name and real name of a backend user, empty for deleted ones.
    fn user_names(&self, uid: i64) -> Result<(String, String), Error> {
        let Some(user) = records::get_record(
            self.utility,
            "be_users",
            &Value::Int(uid),
            "username,realName,usergroup,uid",
            "pid=0",
            true,
        )?
        else {
            return Ok(Default::default());
        };
        Ok((
            records::get_record_title(self.utility, "be_users", &user, false, true)?,
            get_string(&user, "realName"),
        ))
    }

    /// `displayHistory()`.
    fn display_history(&mut self, change_log: &[Array]) -> Result<(), Error> {
        let mut lines = Array::new();
        for entry in change_log {
            let mut line = Array::new();
            let field = |name: &str| get(entry, name).cloned().unwrap_or(Value::Null);
            match get_string(entry, "usertype").as_str() {
                "BE" => {
                    let (name, real_name) = self.user_names(get_int(entry, "userid"))?;
                    line.insert("backendUserUid", field("userid"));
                    line.insert("backendUserName", name);
                    line.insert("backendUserRealName", real_name);
                    let original = get_int(entry, "originaluserid");
                    if original != 0 {
                        let (name, real_name) = self.user_names(original)?;
                        line.insert("originalBackendUserUid", original);
                        line.insert("originalBackendUserName", name);
                        line.insert("originalBackendRealName", real_name);
                    }
                }
                "FE" => line.insert("frontendUserUid", get_int(entry, "userid")),
                _ => {}
            }
            let (table, uid) = (get_string(entry, "tablename"), get_int(entry, "recuid"));
            let entry_uid = get_int(entry, "uid").to_string();
            line.insert("isChangedInWorkspace", get_int(entry, "workspace") > 0);
            line.insert("diffUrl", self.url(&[("historyEntry", &entry_uid)])?);
            line.insert(
                "day",
                typo3_backend_utility::date::date(self.utility, get_int(entry, "tstamp")),
            );
            line.insert("timestamp", field("tstamp"));
            line.insert("title", self.title(&table, uid)?);
            line.insert("recordTable", table.as_str());
            line.insert("recordUid", field("recuid"));
            line.insert(
                "elementUrl",
                self.url(&[("element", &format!("{table}:{uid}"))])?,
            );
            line.insert("actiontype", field("actiontype"));
            let data = array_of(entry, "history_data");
            match get_int(entry, "actiontype") {
                action::MOVE => {
                    let page = |name: &str| data.at(&[name, "pid"]).map_or(0, to_int);
                    let (from, to) = (page("oldData"), page("newData"));
                    if from == to {
                        line.insert("movedWithinPage", true);
                    } else {
                        line.insert("movedFromPage", self.page_title(from)?);
                        line.insert("movedToPage", self.page_title(to)?);
                    }
                }
                action::STAGE_CHANGE => {
                    line.insert("stageComment", get_string(&data, "comment").trim());
                    line.insert(
                        "previousStage",
                        self.stage_title(get_int(&data, "current"))?,
                    );
                    line.insert("nextStage", self.stage_title(get_int(&data, "next"))?);
                }
                action::MODIFY | action::PUBLISH => {
                    let old = array_of(entry, "oldRecord");
                    let new = array_of(entry, "newRecord");
                    self.add_changes(&mut line, &table, uid, (&old, &new), false)?;
                }
                _ => {}
            }
            lines.push(line);
        }
        self.variables.insert("history", lines);
        Ok(())
    }

    /// `getStageTitle()` of the stages every workspace has.
    fn stage_title(&self, stage: i64) -> Result<String, Error> {
        match stage {
            0 => self.shell.sl("workspaces.mod:stage_editing"),
            -10 => self.shell.sl("workspaces.mod:stage_ready_to_publish"),
            -20 => self.shell.sl("workspaces.mod:stage_publish"),
            stage => {
                let title = records::get_record(
                    self.utility,
                    "sys_workspace_stage",
                    &Value::Int(stage),
                    "title",
                    "",
                    true,
                )?;
                Ok(title.map_or_else(
                    || format!("#{stage}"),
                    |record| get_string(&record, "title"),
                ))
            }
        }
    }
}

/// The parts of the differences `rollbackFields` selects: everything, or one record.
fn selected(changes: &Array, fields: &str) -> Array {
    match fields.matches(':').count() {
        0 => changes.clone(),
        1 => match get(changes, fields).filter(|change| change.to_bool()) {
            Some(change) => [(fields, change.clone())].into_iter().collect(),
            None => Array::new(),
        },
        _ => Array::new(),
    }
}

/// `RecordHistoryRollback::performRollback()`.
fn rollback(
    shell: &Shell<'_, '_>,
    utility: &typo3_backend_utility::Context<'_>,
    fields: &str,
    differences: Differences,
) -> Result<(), Error> {
    let events = &shell.scope.instance.events;
    events.dispatch(|| BeforeHistoryRollbackStartEvent {
        rollback_fields: fields.to_string(),
    })?;
    let result = roll_back_changes(shell, utility, fields, differences);
    events.dispatch(|| AfterHistoryRollbackFinishedEvent {
        rollback_fields: fields.to_string(),
    })?;
    result
}

fn roll_back_changes(
    shell: &Shell<'_, '_>,
    utility: &typo3_backend_utility::Context<'_>,
    fields: &str,
    mut differences: Differences,
) -> Result<(), Error> {
    let mut commands = Array::new();
    for (element, change) in selected(&differences.inserts_deletes, fields).iter() {
        let (table, uid) = split_element(&key_string(element));
        match to_int(change) {
            1 => {
                let command = if is_version_of_live_record(utility, &table, uid)? {
                    "discard"
                } else {
                    "delete"
                };
                commands.set_at(&[&table, &uid.to_string(), command], 1);
                differences.old_data.remove(element);
                differences.new_data.remove(element);
            }
            -1 => commands.set_at(&[&table, &uid.to_string(), "undelete"], 1),
            _ => {}
        }
    }
    for (element, previous) in selected(&differences.moves, fields).iter() {
        let (table, uid) = split_element(&key_string(element));
        let uid_key = uid.to_string();
        let removed = ["delete", "discard"]
            .iter()
            .any(|command| commands.at(&[&table, &uid_key, command]).is_some());
        if removed {
            continue;
        }
        if let Value::Array(previous) = previous
            && let Some(target) = move_target(shell, utility, &table, uid, previous)?
        {
            commands.set_at(&[&table, &uid_key, "move"], target);
        }
    }
    let mut correlation = None;
    let mut is_refused = false;
    let moves_pages = get(&commands, "pages").is_some();
    if !commands.is_empty() {
        correlation = Some(with_data_handler(shell, |data_handler| {
            data_handler.state.dont_process_transformations = true;
            data_handler
                .start(Array::new(), commands)
                .map_err(data_handler_error)?;
            data_handler.process_cmdmap().map_err(data_handler_error)?;
            is_refused = crate::records_together::has_refused(&data_handler.state);
            Ok(data_handler.correlation_id().clone())
        })?);
        // TYPO3 shows no errors here, but knows no commands that are refused for this reason
        if is_refused {
            crate::data_handler::print_log_error_messages(shell)?;
        }
    }
    let mut changes_pages = false;
    if !differences.old_data.is_empty() {
        let mut data = Array::new();
        let parts: Vec<&str> = fields.split(':').collect();
        for (element, record) in differences.old_data.iter() {
            let (table, uid) = split_element(&key_string(element));
            let uid = uid.to_string();
            let is_element = parts.len() > 1 && parts[0] == table && parts[1] == uid;
            match parts.len() {
                1 => data.set_at(&[&table, &uid], record.clone()),
                2 if is_element => data.set_at(&[&table, &uid], record.clone()),
                3 if is_element => {
                    if let Value::Array(record) = record
                        && let Some(value) = value_of(record, parts[2])
                    {
                        data.set_at(&[&table, &uid, parts[2]], value);
                    }
                }
                _ => {}
            }
        }
        changes_pages = get(&data, "pages").is_some();
        with_data_handler(shell, |data_handler| {
            data_handler.state.dont_process_transformations = true;
            data_handler
                .start(data, Array::new())
                .map_err(data_handler_error)?;
            if let Some(correlation) = &correlation {
                data_handler.set_correlation_id(correlation.clone());
            }
            data_handler.process_datamap().map_err(data_handler_error)
        })?;
    }
    if moves_pages || changes_pages {
        set_update_signal(shell, "updatePageTree", Value::from(""))?;
    }
    Ok(())
}

/// `performRollback('ALL')` of all changes of a record since an entry, with `setLastHistoryEntryNumber()`.
pub(crate) fn roll_back_to(shell: &Shell<'_, '_>, entry: i64) -> Result<(), Error> {
    let utility = shell.utility();
    let mut history = RecordHistory {
        shell,
        utility: &utility,
        element: String::new(),
        last_entry: entry,
        show_sub_elements: true,
        max_steps: 20,
        page_access: RefCell::default(),
    };
    let Some(element) = history.element_of_entry(entry)? else {
        return Ok(());
    };
    history.element = element;
    let changes = differences(&history.change_log()?);
    rollback(shell, &utility, "ALL", changes)
}

/// `isVersionOfLiveRecord()`.
fn is_version_of_live_record(
    utility: &typo3_backend_utility::Context<'_>,
    table: &str,
    uid: i64,
) -> Result<bool, Error> {
    if !utility
        .schema(table)
        .is_some_and(|schema| schema.is_workspace_aware())
    {
        return Ok(false);
    }
    let record = records::get_record(utility, table, &Value::Int(uid), "t3ver_oid", "", false)?;
    Ok(record.is_some_and(|record| get_int(&record, "t3ver_oid") > 0))
}

/// `resolveMoveTarget()`: the page, or the negative uid of the record before the previous
/// position; `None` for unknown positions.
fn move_target(
    shell: &Shell<'_, '_>,
    utility: &typo3_backend_utility::Context<'_>,
    table: &str,
    uid: i64,
    previous: &Array,
) -> Result<Option<i64>, Error> {
    let page = value_of(previous, "pid").map_or(-1, |pid| to_int(&pid));
    if page < 0 {
        return Ok(None);
    }
    let Some(schema) = utility.schema(table) else {
        return Ok(None);
    };
    let Some((field, sorting)) = schema
        .sort_by_field()
        .and_then(|field| value_of(previous, &field).map(|sorting| (field, to_int(&sorting))))
    else {
        return Ok(Some(page));
    };
    let mut restrictions = Restrictions::default();
    restrictions.add(Restriction::Deleted);
    let mut query = shell.scope.database.query_builder(restrictions);
    let pid = query.create_named_parameter(page);
    let uid = query.create_named_parameter(uid);
    let sorting = query.create_named_parameter(sorting);
    let conditions = [
        query.expr().eq("pid", &pid),
        query.expr().neq("uid", &uid),
        query.expr().lt(&field, &sorting),
    ];
    query.select(&["uid"]).from(table, None);
    for condition in conditions {
        query.and_where(condition);
    }
    query.order_by(&field, Order::Desc).set_max_results(1);
    let predecessor = query
        .fetch_one_value()
        .map_err(typo3_backend_utility::database_error)?;
    Ok(Some(
        predecessor.map_or(page, |predecessor| -predecessor.as_int()),
    ))
}
