//! `DatabaseRecordList`: the tables of a page with their records, columns, sorting,
//! pagination, search, localizations, the control section of each record and the clipboard and
//! multi record selection markup.

use std::collections::HashMap;
use std::rc::Rc;

use indexmap::IndexMap;
use typo3_authentication::Permission;
use typo3_backend_utility::TcaSchema;
use typo3_backend_utility::php::{get, get_int, get_string, sprintf, trim_explode};
use typo3_database::{Order, QueryBuilder};
use typo3_fluid_typo3::icon::{Icon, IconFactory, IconSize};
use typo3_php::{Array, Key, Value};

use super::translation::{self, SystemLanguage};
use crate::Error;
use crate::clipboard::Clipboard;
use crate::event::{
    AfterRecordListRowPreparedEvent, BackendUris, ModifyDatabaseQueryForRecordListingEvent,
    ModifyRecordListRecordActionsEvent, ModifyRecordListTableActionsEvent, RecordAction,
    RecordActions,
};
use crate::page_context::{Language, PageContext};
use crate::php::{htmlspecialchars, to_int, to_string};
use crate::shell::Shell;
use crate::template::{
    Attributes, Button, ButtonEnvironment, DropDownItem, DropDownKind, GenericButton, LinkButton,
};
use crate::view::fluid_error;

const CORE: &str = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:";
const LIST: &str = "LLL:EXT:core/Resources/Private/Language/locallang_mod_web_list.xlf:";

/// An action of the control section (`ComponentGroup` item).
enum Action {
    Generic(GenericButton),
    Link(LinkButton),
    Divider,
}

/// The actions of a group after the listeners.
type ListedActions = Vec<(String, Option<Action>)>;

/// The actions of a group by identifier; without an action a placeholder is shown.
type CoreActions = IndexMap<&'static str, Option<Action>>;

/// `DatabaseRecordList`.
pub(crate) struct DatabaseRecordList<'h, 's, 'a> {
    pub shell: &'h Shell<'s, 'a>,
    pub utility: typo3_backend_utility::Context<'h>,
    icons: Rc<IconFactory>,
    environment: ButtonEnvironment,
    pub page_context: Rc<PageContext>,
    pub module_data: Array,
    pub allowed_new_tables: Vec<String>,
    pub denied_new_tables: Vec<String>,
    pub show_clipboard_actions: bool,
    pub no_control_panels: bool,
    pub click_menu_enabled: bool,
    pub disable_single_table_view: bool,
    pub list_only_in_single_table_mode: bool,
    pub page_row: Array,
    pub hide_translations: String,
    rec_path_cache: HashMap<i64, String>,
    pub sort_field: String,
    pub id: i64,
    /// Whether `start()` has set the page; upstream's `$id` is null before.
    started: bool,
    duplicate_stack: Vec<String>,
    /// `mod.web_list` without dots.
    pub mod_ts_config: Array,
    add_element_td_css_class: IndexMap<String, String>,
    current_table_prev: IndexMap<i64, i64>,
    current_table_next: IndexMap<i64, i64>,
    current_table_prev_uid: IndexMap<i64, i64>,
    pub show_limit: i64,
    pub field_array: Vec<String>,
    pub hide_tables: String,
    pub perms_clause: String,
    pub return_url: String,
    pub table: String,
    pub calc_perms: i64,
    pub click_title_mode: String,
    search_levels: i64,
    pub table_ts_config_over_tca: Array,
    pub set_fields: Array,
    page: i64,
    module_page_id: Option<i64>,
    pub search_string: String,
    pub sort_rev: bool,
    duplicate_field: String,
    pub table_list: String,
    pub clip_obj: Option<Clipboard>,
    reference_count: HashMap<(String, i64), i64>,
    editable: bool,
    table_display_order: Array,
    show_only_translated_records: bool,
    possible_translations: Vec<i64>,
    languages_allowed_for_user: IndexMap<i64, Language>,
    orphaned_language_ids: Vec<i64>,
    page_perms_cache: HashMap<i64, i64>,
    show_localize_column: HashMap<String, bool>,
    system_languages: HashMap<i64, IndexMap<i64, SystemLanguage>>,
    /// The flash messages `getTablesToRender()` adds (title, message).
    pub messages: Vec<(String, String)>,
    pub display_record_download: bool,
    /// The route `listURL()` builds on (`buildUriFromRequest()`) and `setOverrideUrlParameters()`.
    pub route: String,
    pub override_url_parameters: Array,
    /// `ElementBrowserRecordList` with its relating table and field.
    pub element_browser: Option<(String, String)>,
    /// The uid of the record of the current link (`$currentLink`).
    pub current_link: Option<i64>,
}

fn key_string(key: &Key) -> String {
    match key {
        Key::Int(i) => i.to_string(),
        Key::String(s) => String::from_utf8_lossy(s).into_owned(),
    }
}

impl<'h, 's, 'a> DatabaseRecordList<'h, 's, 'a> {
    pub fn new(shell: &'h Shell<'s, 'a>, page_context: Rc<PageContext>) -> Self {
        Self {
            shell,
            utility: shell.utility(),
            icons: shell.scope.backend.icon_factory.clone(),
            environment: ButtonEnvironment {
                icons: shell.scope.backend.icon_factory.clone(),
                renderer: shell.renderer.clone(),
            },
            page_context,
            module_data: Array::new(),
            allowed_new_tables: Vec::new(),
            denied_new_tables: Vec::new(),
            show_clipboard_actions: false,
            no_control_panels: false,
            click_menu_enabled: true,
            disable_single_table_view: false,
            list_only_in_single_table_mode: false,
            page_row: Array::new(),
            hide_translations: String::new(),
            rec_path_cache: HashMap::new(),
            sort_field: String::new(),
            id: 0,
            started: false,
            duplicate_stack: Vec::new(),
            mod_ts_config: Array::new(),
            add_element_td_css_class: IndexMap::new(),
            current_table_prev: IndexMap::new(),
            current_table_next: IndexMap::new(),
            current_table_prev_uid: IndexMap::new(),
            show_limit: 0,
            field_array: Vec::new(),
            hide_tables: String::new(),
            perms_clause: String::new(),
            return_url: String::new(),
            table: String::new(),
            calc_perms: 0,
            click_title_mode: String::new(),
            search_levels: 0,
            table_ts_config_over_tca: Array::new(),
            set_fields: Array::new(),
            page: 0,
            module_page_id: None,
            search_string: String::new(),
            sort_rev: false,
            duplicate_field: String::new(),
            table_list: String::new(),
            clip_obj: None,
            reference_count: HashMap::new(),
            editable: true,
            table_display_order: Array::new(),
            show_only_translated_records: false,
            possible_translations: Vec::new(),
            languages_allowed_for_user: IndexMap::new(),
            orphaned_language_ids: Vec::new(),
            page_perms_cache: HashMap::new(),
            show_localize_column: HashMap::new(),
            system_languages: HashMap::new(),
            messages: Vec::new(),
            display_record_download: true,
            route: "records".into(),
            override_url_parameters: Array::new(),
            element_browser: None,
            current_link: None,
        }
    }

    /// `setIsEditable()`.
    pub fn set_is_editable(&mut self, editable: bool) {
        self.editable = editable;
    }

    /// `ElementBrowserRecordList::setRelatingTableAndField()`.
    pub fn set_relating_table_and_field(&mut self, table: &str, field: &str) {
        let mut relating = (String::new(), String::new());
        if let Some(schema) = self.utility.schema(table) {
            relating.0 = table.to_string();
            if schema.field(field).is_some() {
                relating.1 = field.to_string();
            }
        }
        self.element_browser = Some(relating);
    }

    /// `isRowListingConditionFulfilled()`.
    fn is_row_listing_condition_fulfilled(&self) -> Result<bool, Error> {
        let Some((table, field)) = &self.element_browser else {
            return Ok(true);
        };
        if field.is_empty() || table.is_empty() {
            return Ok(true);
        }
        let schema = self.schema(table)?;
        let field = schema.field(field).expect("relating field");
        if field.config("filter").is_some_and(Value::to_bool) {
            return Err(Error::unsupported(
                "filters of relating fields in the record browser",
            ));
        }
        if field.config("type").map(to_string).as_deref() == Some("file") {
            return Err(Error::unsupported(
                "file fields relating to the record browser",
            ));
        }
        Ok(true)
    }

    fn sl(&self, label: &str) -> Result<String, Error> {
        self.shell.sl(label)
    }

    fn icon(&self, identifier: &str, size: IconSize) -> Result<Rc<Icon>, Error> {
        self.icons
            .get_icon(identifier, size, None, None)
            .map_err(fluid_error)
    }

    fn render_icon(&self, identifier: &str) -> Result<String, Error> {
        self.icon(identifier, IconSize::Small)?
            .render(None)
            .map_err(fluid_error)
    }

    pub fn schema(&self, table: &str) -> Result<Rc<TcaSchema>, Error> {
        self.utility.schema(table).ok_or_else(|| {
            Error::exception(
                "TYPO3\\CMS\\Core\\Schema\\Exception\\UndefinedSchemaException",
                1661540376,
                format!("No TCA schema exists for the name \"{table}\"."),
            )
        })
    }

    fn user<R>(&self, f: impl FnOnce(&typo3_authentication::BackendUser) -> R) -> R {
        let user = self.shell.scope.user.borrow();
        f(user.as_ref().expect("backend user"))
    }

    fn is_admin(&self) -> bool {
        self.user(|user| user.is_admin())
    }

    fn check(&self, kind: &str, value: &str) -> bool {
        self.user(|user| user.check(kind, value))
    }

    fn workspace(&self) -> i64 {
        self.user(|user| user.workspace)
    }

    fn granted(permissions: i64, permission: i64) -> bool {
        permissions & permission == permission
    }

    pub fn set_languages_allowed_for_user(&mut self, languages: IndexMap<i64, Language>) {
        self.languages_allowed_for_user = languages;
    }

    pub fn set_orphaned_language_ids(&mut self, ids: Vec<i64>) {
        self.orphaned_language_ids = ids;
    }

    pub fn show_only_translated_records(&mut self, value: bool) {
        self.show_only_translated_records = value;
    }

    pub fn is_showing_only_translated_records(&self) -> bool {
        self.show_only_translated_records
    }

    /// `setTableDisplayOrder()`.
    pub fn set_table_display_order(&mut self, order: &Array) -> Result<(), Error> {
        let mut prepared = Array::new();
        for (table, configuration) in order.iter() {
            let mut configuration = match configuration {
                Value::Array(configuration) => configuration.clone(),
                other => {
                    prepared.insert(table.clone(), other.clone());
                    continue;
                }
            };
            for (relation, code) in [("before", 1504793406), ("after", 1504793407)] {
                match configuration.get(&Key::from(relation)) {
                    None | Some(Value::Null) => {}
                    Some(Value::String(list)) => {
                        let list: Array = trim_explode(",", &String::from_utf8_lossy(list), true)
                            .into_iter()
                            .map(Value::from)
                            .collect();
                        configuration.insert(relation, Value::Array(list));
                    }
                    Some(Value::Array(_)) => {}
                    Some(_) => {
                        return Err(Error::exception(
                            "UnexpectedValueException",
                            code,
                            format!(
                                "The specified \"{relation}\" order configuration for table \"{}\" is invalid.",
                                key_string(table)
                            ),
                        ));
                    }
                }
            }
            prepared.insert(table.clone(), Value::Array(configuration));
        }
        self.table_display_order = prepared;
        Ok(())
    }

    /// `getSelectedLanguageIds()`.
    fn selected_language_ids(&self) -> Vec<i64> {
        self.page_context.selected_language_ids.clone()
    }

    fn system_languages(&mut self, page_id: i64) -> Result<IndexMap<i64, SystemLanguage>, Error> {
        if let Some(languages) = self.system_languages.get(&page_id) {
            return Ok(languages.clone());
        }
        let languages = translation::system_languages(self.shell, page_id)?;
        self.system_languages.insert(page_id, languages.clone());
        Ok(languages)
    }

    /// `start()`.
    pub fn start(
        &mut self,
        id: i64,
        table: &str,
        pointer: i64,
        search: &str,
        levels: i64,
        show_limit: i64,
    ) -> Result<(), Error> {
        self.id = id;
        self.started = true;
        if self.utility.schema(table).is_some() {
            self.table = table.to_string();
        }
        if table == "pages_translated" {
            self.table = "pages".into();
            self.show_only_translated_records = true;
        }
        self.page = pointer.clamp(1, 10_000_000);
        self.show_limit = show_limit.clamp(0, 10_000);
        self.search_string = search.trim().to_string();
        self.search_levels = levels;
        let parameter = |name: &str| {
            self.shell
                .request
                .body
                .as_ref()
                .and_then(|body| body.get(&Key::from(name)).cloned())
                .or_else(|| self.shell.request.query.get(&Key::from(name)).cloned())
        };
        self.sort_field = parameter("sortField")
            .map(|v| to_string(&v))
            .unwrap_or_default();
        self.sort_rev = parameter("sortRev").is_some_and(|v| v.to_bool());
        self.duplicate_field = parameter("duplicateField")
            .map(|v| to_string(&v))
            .unwrap_or_default();
        let mut perms_clause = self.utility.page_perms_clause(Permission::PAGE_SHOW);
        let ts_config = self.utility.user_ts_config()?;
        let hidden = crate::php::path(&ts_config, &["options.", "hideRecords.", "pages"])
            .map(to_string)
            .unwrap_or_default();
        let hidden = typo3_backend_utility::php::int_explode(&hidden, true);
        if !hidden.is_empty() {
            let list: Vec<String> = hidden.iter().map(i64::to_string).collect();
            perms_clause = format!(
                "({perms_clause}) AND (pages.uid NOT IN ({}))",
                list.join(", ")
            );
        }
        self.perms_clause = perms_clause;
        self.possible_translations = self.possible_translations(self.id)?;
        let display_fields =
            self.user(|user| user.module_data(&self.shell.scope.auth(), "list/displayFields", ""));
        self.set_fields = match display_fields {
            Some(Value::Array(fields)) => fields,
            _ => Array::new(),
        };
        Ok(())
    }

    /// `getPossibleTranslations()`.
    fn possible_translations(&mut self, page_uid: i64) -> Result<Vec<i64>, Error> {
        let available: Vec<String> = self
            .system_languages(page_uid)?
            .keys()
            .map(i64::to_string)
            .collect();
        if available.is_empty() {
            return Ok(Vec::new());
        }
        let schema = self.schema("pages")?;
        if !schema.is_language_aware() {
            return Ok(Vec::new());
        }
        let parent = schema
            .translation_origin_pointer_field()
            .unwrap_or_default();
        let language = schema.language_field().unwrap_or_default();
        let mut query = self
            .shell
            .scope
            .database
            .query_builder(translation::live_restrictions(self.shell));
        let parameter = query.create_named_parameter(page_uid);
        let expression = query.expr();
        let zero = query.create_named_parameter(0);
        let condition = expression.and(vec![
            expression.eq(&parent, &parameter),
            expression.in_list(&language, &available),
            expression.gt(&language, &zero),
        ]);
        query
            .select(&["*"])
            .from("pages", None)
            .and_where(condition);
        Ok(query
            .fetch_all()
            .map_err(typo3_authentication::database::database_error)?
            .iter()
            .map(|row| {
                row.get(&language)
                    .map(typo3_database::Value::as_int)
                    .unwrap_or(0)
            })
            .collect())
    }

    /// `generateList()`.
    pub fn generate_list(&mut self) -> Result<String, Error> {
        let mut output = String::new();
        for table in self.tables_to_render()? {
            output.push_str(&self.get_table(&table)?);
        }
        Ok(output)
    }

    /// `getTablesToRender()`.
    fn tables_to_render(&mut self) -> Result<Vec<String>, Error> {
        let hide_tables = trim_explode(",", &self.hide_tables, false);
        let mut items = Array::new();
        for schema in self.utility.schemas() {
            let table = schema.name().to_string();
            let mut hide = (!self.table.is_empty() && table != self.table)
                || (!self.table_list.is_empty()
                    && !typo3_backend_utility::php::in_list(&self.table_list, &table))
                || !self.check("tables_select", &table);
            if !hide {
                hide = schema.is_hidden_in_ui()
                    || hide_tables.contains(&table)
                    || hide_tables.iter().any(|hidden| hidden == "*");
                if let Some(Value::Array(over)) = self
                    .table_ts_config_over_tca
                    .get(&Key::from(table.as_str()))
                    && let Some(value) = over.get(&Key::from("hideTable")).filter(|v| !v.is_null())
                {
                    hide = value.to_bool();
                }
            }
            if hide {
                continue;
            }
            let order = self
                .table_display_order
                .get(&Key::from(table.as_str()))
                .filter(|value| !value.is_null())
                .cloned()
                .unwrap_or(Value::Array(Array::new()));
            items.insert(table.as_str(), order);
        }
        match typo3_page_renderer::ordering::order_by_dependencies(&items) {
            Ok(order) => Ok(order.iter().map(key_string).collect()),
            Err(error) if error.code == 1381960494 => {
                self.messages.push((
                    self.sl(&format!("{CORE}warning.tableDisplayOrder.title"))?,
                    self.sl(&format!("{CORE}warning.tableDisplayOrder.message"))?,
                ));
                Ok(items.iter().map(|(key, _)| key_string(key)).collect())
            }
            Err(error) => Err(crate::page::page_renderer_error(error)),
        }
    }

    /// `BackendUtility::getAllowedFieldsForTable()`.
    fn allowed_fields(&self, table: &str, check_user_access: bool) -> Result<Vec<String>, Error> {
        let schema = self.schema(table)?;
        if schema.fields().is_empty() {
            return Ok(Vec::new());
        }
        let admin = self.is_admin();
        let mut fields: Vec<String> = Vec::new();
        for field in schema.fields() {
            if field.is_type("none") {
                continue;
            }
            if !check_user_access
                || ((!field.supports_access_control()
                    || self.check("non_exclude_fields", &format!("{table}:{}", field.name)))
                    && !field.is_type("passthrough"))
            {
                fields.push(field.name.clone());
            }
        }
        fields.push("uid".into());
        fields.push("pid".into());
        if let Some(tstamp) = schema.ctrl("tstamp").filter(|v| v.to_bool()) {
            fields.push(to_string(tstamp));
        }
        if let Some(crdate) = schema.ctrl("crdate").filter(|v| v.to_bool()) {
            fields.push(to_string(crdate));
        }
        if !check_user_access || admin {
            if let Some(sortby) = schema.sort_by_field() {
                fields.push(sortby);
            }
            if let Some(delete) = schema.soft_delete_field() {
                fields.push(delete);
            }
            if let Some(description) = schema.description_field() {
                fields.push(description);
            }
            if schema.is_workspace_aware() {
                for field in ["t3ver_state", "t3ver_stage", "t3ver_wsid", "t3ver_oid"] {
                    fields.push(field.into());
                }
            }
            if schema.is_language_aware() {
                fields.push(schema.language_field().unwrap_or_default());
                fields.push(
                    schema
                        .translation_origin_pointer_field()
                        .unwrap_or_default(),
                );
                if let Some(source) = schema.translation_source_field() {
                    fields.push(source);
                }
                if let Some(diff) = self.diff_source_field(&schema) {
                    fields.push(diff);
                }
            }
        }
        let mut unique: Vec<String> = Vec::new();
        for field in fields {
            if !unique.contains(&field) {
                unique.push(field);
            }
        }
        Ok(unique)
    }

    /// `BackendUtility::getAllowedFieldsForTable($table)` with the user's access.
    pub fn allowed_fields_for_table(&self, table: &str) -> Result<Vec<String>, Error> {
        self.allowed_fields(table, true)
    }

    fn diff_source_field(&self, schema: &TcaSchema) -> Option<String> {
        let name = schema.ctrl_string("transOrigDiffSourceField");
        (schema.is_language_aware() && schema.has_field(&name)).then_some(name)
    }

    /// `getColumnsToRender()`.
    pub fn columns_to_render(
        &self,
        table: &str,
        include_meta_columns: bool,
    ) -> Result<Vec<String>, Error> {
        let schema = self.schema(table)?;
        let mut columns: Vec<String> = Vec::new();
        if let Some(label) = schema.label_field().filter(|label| !label.is_empty()) {
            columns.push(label);
        }
        let mut row_list: Vec<String> = Vec::new();
        if let Some(Value::Array(selected)) = self.set_fields.get(&Key::from(table)) {
            let mut allowed = self.allowed_fields(table, true)?;
            if include_meta_columns {
                allowed.push("_PATH_".into());
                allowed.push("_REF_".into());
            }
            let selected: Vec<String> = selected.values().map(to_string).collect();
            row_list = allowed
                .into_iter()
                .filter(|field| selected.contains(field))
                .collect();
        }
        if let Some(description) = schema.description_field()
            && row_list.is_empty()
        {
            row_list.push(description);
        }
        if include_meta_columns {
            columns.insert(0, "icon".into());
            if !self.no_control_panels {
                columns.insert(0, "_SELECTOR_".into());
                columns.push("_CONTROL_".into());
            }
            if !row_list.iter().any(|field| field == "_PATH_") && self.search_levels != 0 {
                columns.push("_PATH_".into());
            }
            if schema.is_language_aware() {
                columns.push("_LOCALIZATION_".into());
                if !self.show_only_translated_records {
                    columns.push("_LOCALIZATION_b".into());
                }
            }
        }
        let mut out: Vec<String> = Vec::new();
        for column in columns.into_iter().chain(row_list) {
            if !out.contains(&column) {
                out.push(column);
            }
        }
        Ok(out)
    }

    /// `getFieldsToSelect()`.
    pub fn fields_to_select(&self, table: &str, columns: &[String]) -> Result<Vec<String>, Error> {
        let schema = self.schema(table)?;
        let mut fields: Vec<String> = columns.to_vec();
        fields.push("uid".into());
        fields.push("pid".into());
        if table == "pages" {
            for field in [
                "module",
                "extendToSubpages",
                "nav_hide",
                "doktype",
                "shortcut",
                "shortcut_mode",
                "mount_pid",
                "is_siteroot",
            ] {
                fields.push(field.into());
            }
        }
        if table == "tt_content" {
            fields.push("colPos".into());
        }
        for field in [
            schema.disabled_field(),
            schema.end_time_field(),
            schema.start_time_field(),
            schema.user_group_field(),
            schema.created_at_field(),
            schema.updated_at_field(),
            schema.soft_delete_field(),
            schema.sort_by_field(),
            schema.description_field(),
            schema.edit_lock_field(),
        ]
        .into_iter()
        .flatten()
        {
            fields.push(field);
        }
        if schema.supports_sub_schema() {
            if schema.type_is_foreign_pointer() {
                return Err(Error::unsupported("record types from foreign records"));
            }
            fields.push(schema.type_field().unwrap_or_default());
        }
        if let Some(column) = schema.ctrl("typeicon_column").filter(|v| v.to_bool()) {
            fields.push(to_string(column));
        }
        if schema.is_workspace_aware() {
            for field in ["t3ver_stage", "t3ver_state", "t3ver_wsid", "t3ver_oid"] {
                fields.push(field.into());
            }
        }
        if schema.is_language_aware() {
            fields.push(schema.language_field().unwrap_or_default());
            fields.push(
                schema
                    .translation_origin_pointer_field()
                    .unwrap_or_default(),
            );
            if let Some(source) = schema.translation_source_field() {
                fields.push(source);
            }
            if let Some(diff) = self.diff_source_field(&schema) {
                fields.push(diff);
            }
        }
        let label_fields = label_fields_of_all_types(&schema);
        let mut unique: Vec<String> = Vec::new();
        for field in fields.into_iter().chain(label_fields) {
            if !unique.contains(&field) {
                unique.push(field);
            }
        }
        let allowed = self.allowed_fields(table, false)?;
        let mut selected: Vec<String> = unique
            .into_iter()
            .filter(|field| allowed.contains(field))
            .collect();
        if schema.is_language_aware() && schema.has_field("l10n_state") {
            selected.push("l10n_state".into());
        }
        Ok(selected)
    }

    /// `getQueryBuilder()`.
    pub fn query_builder(
        &self,
        table: &str,
        fields: &[String],
        add_sorting: bool,
        first_result: i64,
        max_result: i64,
    ) -> Result<QueryBuilder<'h>, Error> {
        let schema = self.schema(table)?;
        let mut query = self
            .shell
            .scope
            .database
            .query_builder(translation::live_restrictions(self.shell));
        let fields: Vec<&str> = fields.iter().map(String::as_str).collect();
        if fields == ["*"] {
            query.select_literal(vec!["*".into()]);
        } else {
            query.select(&fields);
        }
        query.from(table, None);
        if schema.is_language_aware() {
            let language_field = schema.language_field().unwrap_or_default();
            let pointer_field = schema
                .translation_origin_pointer_field()
                .unwrap_or_default();
            let filter = self.selected_language_ids();
            if !filter.is_empty() {
                let mut allowed = vec![-1];
                allowed.extend(filter.iter().copied());
                let placeholders = query.create_named_parameter_array(allowed);
                let mut constraint = query.expr().in_list(&language_field, &placeholders);
                if !self.orphaned_language_ids.is_empty()
                    && (table != "pages" || self.show_only_translated_records)
                {
                    let placeholders =
                        query.create_named_parameter_array(self.orphaned_language_ids.clone());
                    let mut orphaned = query.expr().in_list(&language_field, &placeholders);
                    if table != "pages" {
                        let pid = query.create_named_parameter(self.id);
                        let expression = query.expr();
                        orphaned = expression.and(vec![expression.eq("pid", &pid), orphaned]);
                    }
                    constraint = query.expr().or(vec![constraint, orphaned]);
                }
                query.and_where(constraint);
                if table != "pages" {
                    let condition = query.expr().eq(&pointer_field, 0);
                    query.and_where(condition);
                }
            } else if self.search_string.is_empty() && !self.show_only_translated_records {
                let expression = query.expr();
                let condition = expression.or(vec![
                    expression.lte(&language_field, 0),
                    expression.eq(&pointer_field, 0),
                ]);
                query.and_where(condition);
            }
        }
        if table == "pages" && self.show_only_translated_records && schema.is_language_aware() {
            let mut ids: Vec<i64> = self.languages_allowed_for_user.keys().copied().collect();
            ids.extend(self.orphaned_language_ids.iter().copied());
            // no language at all is `IN (NULL)`, which finds nothing
            let ids = query.create_named_parameter_array(ids);
            let condition = query
                .expr()
                .in_list(&schema.language_field().unwrap_or_default(), &ids);
            query.and_where(condition);
        }
        if max_result > 0 {
            query.set_max_results(max_result as u64);
        }
        if first_result > 0 {
            query.set_first_result(first_result as u64);
        }
        if add_sorting {
            if !self.sort_field.is_empty()
                && self
                    .allowed_fields(table, false)?
                    .contains(&self.sort_field)
            {
                query.order_by(
                    &self.sort_field,
                    if self.sort_rev {
                        Order::Desc
                    } else {
                        Order::Asc
                    },
                );
            } else {
                let order_by = schema
                    .sort_by_field()
                    .or_else(|| schema.default_sorting())
                    .unwrap_or_default();
                for (field, order) in parse_order_by(&order_by) {
                    query.order_by(&field, order);
                }
                if table == "pages" && schema.is_language_aware() {
                    query.order_by("pid", Order::Asc);
                    query.order_by(&schema.language_field().unwrap_or_default(), Order::Asc);
                    query.order_by("uid", Order::Asc);
                }
            }
        }
        self.add_page_id_constraint(table, &mut query)?;
        let search = self.search_constraint(table, self.id, &mut query)?;
        if !search.is_empty() {
            query.and_where(search);
        }
        if table == "pages" && !self.perms_clause.is_empty() {
            query.and_where(self.perms_clause.clone());
        }
        if schema.is_language_aware()
            && (typo3_backend_utility::php::in_list(&self.hide_translations, table)
                || self.hide_translations == "*")
        {
            let condition = query.expr().eq(
                &schema
                    .translation_origin_pointer_field()
                    .unwrap_or_default(),
                0,
            );
            query.and_where(condition);
        } else if schema.is_language_aware() && self.show_only_translated_records {
            let parameter = query.create_named_parameter(self.id);
            let condition = query.expr().eq(
                &schema
                    .translation_origin_pointer_field()
                    .unwrap_or_default(),
                &parameter,
            );
            query.and_where(condition);
        }
        let events = &self.shell.scope.instance.events;
        let event = events.dispatch(|| ModifyDatabaseQueryForRecordListingEvent {
            table: table.to_string(),
            page_id: self.id,
            fields: fields.iter().map(ToString::to_string).collect(),
            first_result,
            max_results: max_result,
            conditions: Vec::new(),
        })?;
        for condition in event.into_iter().flat_map(|event| event.conditions) {
            query.and_where(condition);
        }
        Ok(query)
    }

    /// `addPageIdConstraint()`.
    fn add_page_id_constraint(
        &self,
        table: &str,
        query: &mut QueryBuilder<'h>,
    ) -> Result<(), Error> {
        let levels = if self.search_levels == -1 {
            999
        } else {
            self.search_levels
        };
        let pid_field = format!("{table}.pid");
        if table == "pages" && self.show_only_translated_records {
            let page = typo3_backend_utility::record::get_record_wsol(
                &self.utility,
                "pages",
                self.id,
                "*",
            )?;
            let pid = page.map(|page| get_int(&page, "pid")).unwrap_or(0);
            let parameter = query.create_named_parameter(pid);
            let condition = query.expr().eq(&pid_field, &parameter);
            query.and_where(condition);
        } else if levels == 0 {
            let parameter = query.create_named_parameter(self.id);
            let condition = query.expr().eq(&pid_field, &parameter);
            query.and_where(condition);
        } else if levels > 0 {
            let mounts = self.searchable_webmounts(self.id, levels)?;
            let placeholders = query.create_named_parameter_array(mounts);
            let condition = query.expr().in_list(&pid_field, &placeholders);
            query.and_where(condition);
        }
        Ok(())
    }

    /// `getSearchableWebmounts()`.
    fn searchable_webmounts(&self, id: i64, depth: i64) -> Result<Vec<i64>, Error> {
        let mut ids = if !self.is_admin() && id == 0 {
            self.user(|user| user.webmounts())
        } else {
            vec![id]
        };
        for page in flattened_pages(self.shell, &ids, depth, &self.perms_clause)? {
            if !ids.contains(&page) {
                ids.push(page);
            }
        }
        Ok(ids)
    }

    /// `makeSearchString()`.
    fn search_constraint(
        &self,
        table: &str,
        current_pid: i64,
        query: &mut QueryBuilder<'h>,
    ) -> Result<String, Error> {
        if self.search_string.is_empty() || self.search_string == "0" {
            return Ok(String::new());
        }
        let constraints = self.search_constraints(table, table, current_pid, query)?;
        if constraints.is_empty() {
            return Ok("0=1".into());
        }
        let mut constraint = query.expr().or(constraints);
        let translation = self.translation_search_constraint(table, current_pid)?;
        if !translation.is_empty() {
            constraint = query.expr().or(vec![constraint, translation]);
        }
        Ok(constraint)
    }

    /// `makeTranslationSearchConstraint()`.
    fn translation_search_constraint(
        &self,
        table: &str,
        current_pid: i64,
    ) -> Result<String, Error> {
        let schema = self.schema(table)?;
        if table == "pages"
            || !schema.is_language_aware()
            || self.hide_translations == "*"
            || typo3_backend_utility::php::in_list(&self.hide_translations, table)
        {
            return Ok(String::new());
        }
        let language_field = schema.language_field().unwrap_or_default();
        let pointer_field = schema
            .translation_origin_pointer_field()
            .unwrap_or_default();
        let alias = "translation";
        let mut sub = self
            .shell
            .scope
            .database
            .query_builder(translation::live_restrictions(self.shell));
        let constraints = self.search_constraints(table, alias, current_pid, &mut sub)?;
        if constraints.is_empty() {
            return Ok(String::new());
        }
        let languages: Vec<String> = self
            .selected_language_ids()
            .iter()
            .map(i64::to_string)
            .collect();
        sub.select(&[&format!("{alias}.{pointer_field}")])
            .from(table, Some(alias));
        let expression = sub.expr();
        sub.and_where(expression.gt(&format!("{alias}.{pointer_field}"), 0));
        sub.and_where(expression.in_list(&format!("{alias}.{language_field}"), &languages));
        sub.and_where(expression.or(constraints));
        if !sub.parameters().is_empty() {
            return Err(Error::unsupported("parameters in the translation search"));
        }
        let sql = sub
            .get_sql()
            .map_err(typo3_authentication::database::database_error)?;
        Ok(format!(
            "{} IN ({sql})",
            self.shell
                .scope
                .instance
                .connection
                .quote_identifier(&format!("{table}.uid"))
        ))
    }

    /// `makeSearchConstraints()`.
    fn search_constraints(
        &self,
        table: &str,
        alias: &str,
        current_pid: i64,
        query: &mut QueryBuilder<'h>,
    ) -> Result<Vec<String>, Error> {
        let schema = self.schema(table)?;
        let connection = &self.shell.scope.instance.connection;
        let expression = query.expr();
        let pid_field = if table == "pages" { "uid" } else { "pid" };
        let fields: Vec<&typo3_backend_utility::Field> = schema
            .fields()
            .iter()
            .filter(|field| is_searchable(field))
            .collect();
        let (divisor, field_types) = types_of_fields(&schema);
        let restrict = |field: &str, constraint: String| -> String {
            match field_types.get(field) {
                Some(types) if !divisor.is_empty() && !types.is_empty() => {
                    let quoted: Vec<String> =
                        types.iter().map(|value| connection.quote(value)).collect();
                    expression.and(vec![
                        constraint,
                        format!(
                            "{} IN ({})",
                            connection.quote_identifier(&format!("{alias}.{divisor}")),
                            quoted.join(",")
                        ),
                    ])
                }
                _ => constraint,
            }
        };
        let mut constraints = Vec::new();
        if typo3_backend_utility::php::can_be_interpreted_as_integer(&Value::from(
            self.search_string.as_str(),
        )) {
            let number = to_int(&Value::from(self.search_string.as_str()));
            constraints.push(expression.eq(&format!("{alias}.uid"), number));
            for field in &fields {
                let constraint = if field.is_type("number") || field.is_type("datetime") {
                    expression.and(vec![
                        expression.eq(&format!("{alias}.{}", field.name), number),
                        expression.eq(&format!("{alias}.{pid_field}"), current_pid),
                    ])
                } else {
                    expression.like(
                        &format!("{alias}.{}", field.name),
                        connection.quote(&format!("%{}%", self.search_string)),
                    )
                };
                constraints.push(restrict(&field.name, constraint));
            }
        } else if !fields.is_empty() {
            let escaped = self
                .search_string
                .replace('\\', "\\\\")
                .replace('_', "\\_")
                .replace('%', "\\%");
            let like = connection.quote(&format!("%{escaped}%"));
            for field in &fields {
                let text = connection
                    .expr()
                    .cast_field_to_text_type(&format!("{alias}.{}", field.name));
                let constraint = format!("LOWER({text}) LIKE LOWER({like})");
                constraints.push(restrict(&field.name, constraint));
            }
        }
        Ok(constraints)
    }

    /// `listURL($altId, $table, $exclList)`.
    pub fn list_url(
        &self,
        alt_id: Option<&str>,
        table: Option<&str>,
        exclude: &[&str],
    ) -> Result<String, Error> {
        let mut parameters = Array::new();
        match alt_id.filter(|id| !id.is_empty()) {
            Some(id) => parameters.insert("id", Value::from(id)),
            None if self.started || self.id != 0 => {
                parameters.insert("id", Value::Int(self.module_page_id.unwrap_or(self.id)))
            }
            None => {}
        };
        parameters.insert("table", Value::from(table.unwrap_or(&self.table)));
        if !self.return_url.is_empty() {
            parameters.insert("returnUrl", Value::from(self.return_url.as_str()));
        }
        let excluded = |name: &str| !exclude.is_empty() && exclude.contains(&name);
        if !excluded("searchTerm") && !self.search_string.is_empty() && self.search_string != "0" {
            parameters.insert("searchTerm", Value::from(self.search_string.as_str()));
        }
        if self.search_levels != 0 {
            parameters.insert("search_levels", Value::Int(self.search_levels));
        }
        if !excluded("pointer") && self.page != 0 {
            parameters.insert("pointer", Value::Int(self.page));
        }
        if !excluded("sortField") && !self.sort_field.is_empty() && self.sort_field != "0" {
            parameters.insert("sortField", Value::from(self.sort_field.as_str()));
        }
        if !excluded("sortRev") && self.sort_rev {
            parameters.insert("sortRev", Value::Bool(true));
        }
        if !excluded("languages") {
            parameters.insert(
                "languages",
                Value::Array(
                    self.selected_language_ids()
                        .into_iter()
                        .map(Value::Int)
                        .collect(),
                ),
            );
        }
        for (key, value) in self.override_url_parameters.iter() {
            parameters.insert(key.clone(), value.clone());
        }
        self.shell.uri(&self.route, &parameters)
    }

    /// `getTable()`.
    pub fn get_table(&mut self, table: &str) -> Result<String, Error> {
        let total_query = self.query_builder(table, &["*".to_string()], false, 0, 1)?;
        let mut total_query = total_query;
        total_query.count("*");
        let total_items = total_query
            .fetch_one_value()
            .map_err(typo3_authentication::database::database_error)?
            .map(|value| value.as_int())
            .unwrap_or(0);
        if total_items == 0 {
            return Ok(String::new());
        }
        let schema = self.schema(table)?;
        let limit = |name: &str, default: i64| {
            self.mod_ts_config
                .get(&Key::from(name))
                .filter(|v| !v.is_null())
                .map(to_int)
                .unwrap_or(default)
                .clamp(0, 10_000)
        };
        let items_limit_single_table = limit("itemsLimitSingleTable", 100);
        let items_limit_per_table = limit("itemsLimitPerTable", 20);
        let mut items_per_page = if self.show_limit != 0 {
            self.show_limit
        } else if !self.table.is_empty() {
            items_limit_single_table
        } else {
            items_limit_per_table
        };
        let l10n_enabled = schema.is_language_aware();
        self.field_array = self.columns_to_render(table, true)?;
        let select_fields = self.fields_to_select(table, &self.field_array.clone())?;
        let mut first_element = (self.page - 1) * items_per_page;
        let rows = if first_element > 2 && items_per_page > 0 {
            first_element -= 2;
            items_per_page += 2;
            let query =
                self.query_builder(table, &select_fields, true, first_element, items_per_page)?;
            first_element += 2;
            items_per_page -= 2;
            query.fetch_all()
        } else {
            self.query_builder(table, &select_fields, true, first_element, items_per_page)?
                .fetch_all()
        }
        .map_err(typo3_authentication::database::database_error)?;
        let mut rows: std::collections::VecDeque<Array> = rows
            .iter()
            .map(typo3_authentication::row_to_array)
            .collect();
        let only_single_table_mode = self.list_only_in_single_table_mode && self.table.is_empty();
        let db_count = if only_single_table_mode {
            total_items
        } else if first_element + items_per_page <= total_items {
            items_per_page + 2
        } else {
            total_items - first_element + 2
        };
        if db_count == 0 {
            return Ok(String::new());
        }
        let (table_title, table_identifier) =
            if table == "pages" && self.show_only_translated_records {
                (
                    htmlspecialchars(&self.sl(&format!("{CORE}pageTranslation"))?),
                    "pages_translated".to_string(),
                )
            } else {
                let mut title = htmlspecialchars(&self.sl(&schema.title())?);
                if title.is_empty() {
                    title = table.to_string();
                }
                (title, table.to_string())
            };
        let header = if self.disable_single_table_view {
            format!("{table_title} (<span>{total_items}</span>)")
        } else {
            let (identifier, label) = if self.table.is_empty() {
                ("actions-view-table-expand", "expandView")
            } else {
                ("actions-view-table-collapse", "contractView")
            };
            let icon = self.icon(identifier, IconSize::Small)?;
            icon.set_title(Some(&self.sl(&format!("{LIST}{label}"))?));
            let icon = icon.render(None).map_err(fluid_error)?;
            self.link_wrap_table(
                table,
                &format!("{table_title} (<span>{total_items}</span>) {icon}"),
            )?
        };
        let mut table_actions = String::new();
        if !only_single_table_mode {
            if let Some(button) = self.action_button_new_record(table)? {
                table_actions.push_str(&button.render(&self.environment)?);
            }
            if let Some(button) = self.action_button_download(table, total_items)? {
                table_actions.push_str(&button.render()?);
            }
            if let Some(button) = self.action_button_column_selector(table)? {
                table_actions.push_str(&button.render()?);
            }
            if let Some(button) = self.action_button_collapse(table)? {
                table_actions.push_str(&button.render()?);
            }
        }
        let mut current_ids: Vec<i64> = Vec::new();
        let mut row_output = String::new();
        let mut columns_output = String::new();
        if !only_single_table_mode || !self.table.is_empty() {
            self.current_table_prev.clear();
            self.current_table_next.clear();
            self.current_table_prev_uid.clear();
            let manual_sorting = schema.sort_by_field().is_some() && self.sort_field.is_empty();
            let mut prev_uid = 0;
            let mut prev_prev_uid = 0;
            if first_element > 2 && items_per_page > 0 {
                if let Some(row) = rows.pop_front() {
                    prev_prev_uid = -get_int(&row, "uid");
                }
                if let Some(row) = rows.pop_front() {
                    prev_uid = get_int(&row, "uid");
                }
            }
            let mut records = Vec::new();
            for row in rows {
                if !self.is_row_listing_condition_fulfilled()? {
                    continue;
                }
                let uid = get_int(&row, "uid");
                current_ids.push(uid);
                if manual_sorting {
                    if prev_uid != 0 {
                        self.current_table_prev.insert(uid, prev_prev_uid);
                        self.current_table_next.insert(prev_uid, -uid);
                        self.current_table_prev_uid.insert(uid, prev_uid);
                    }
                    prev_prev_uid = if self.current_table_prev.contains_key(&uid) {
                        -prev_uid
                    } else {
                        get_int(&row, "pid")
                    };
                    prev_uid = uid;
                }
                records.push(row);
            }
            let result_uids: Vec<i64> = current_ids.clone();
            let list_translated = l10n_enabled
                && !(self.hide_translations == "*"
                    || typo3_backend_utility::php::in_list(&self.hide_translations, table));
            let mut counter = 0;
            for record in &records {
                if counter >= items_per_page {
                    continue;
                }
                counter += 1;
                let mut translations: Vec<(i64, Array)> = Vec::new();
                let mut translation_enabled = false;
                let language_field = schema.language_field().unwrap_or_default();
                let filter_languages = self.selected_language_ids();
                let mut translation_filter = filter_languages.clone();
                if table != "pages" && get_int(record, "pid") == self.id {
                    translation_filter.extend(self.orphaned_language_ids.iter().copied());
                }
                let row_language = if language_field.is_empty() {
                    None
                } else {
                    get(record, &language_field).map(to_int)
                };
                if l10n_enabled
                    && row_language != Some(-1)
                    && let Some(all) = translation::translation_info(
                        self.shell,
                        &schema,
                        get_int(record, "uid"),
                        record,
                    )?
                {
                    translation_enabled = true;
                    translations = all
                        .into_iter()
                        .filter(|(_, translation)| {
                            translation_filter.contains(
                                &get(translation, &language_field).map(to_int).unwrap_or(0),
                            )
                        })
                        .collect();
                }
                row_output.push_str(&self.render_list_row(
                    table,
                    record,
                    0,
                    &translations,
                    translation_enabled,
                )?);
                if list_translated {
                    for (_, translation_row) in &translations {
                        if result_uids.contains(&get_int(translation_row, "uid")) {
                            continue;
                        }
                        let language = get(translation_row, &language_field)
                            .map(to_int)
                            .unwrap_or(0);
                        if !self.user(|user| user.check_language_access(language)) {
                            continue;
                        }
                        if !self.is_row_listing_condition_fulfilled()? {
                            continue;
                        }
                        current_ids.push(get_int(translation_row, "uid"));
                        row_output.push_str(&self.render_list_row(
                            table,
                            translation_row,
                            1,
                            &[],
                            false,
                        )?);
                    }
                }
            }
            if !self.table.is_empty() {
                let pagination =
                    self.render_list_navigation(&self.table.clone(), total_items, items_per_page)?;
                row_output = format!("{pagination}{row_output}{pagination}");
            } else if total_items > items_limit_per_table {
                row_output.push_str(&format!(
                    "\n                    <tr data-multi-record-selection-element=\"true\">\n                        <td colspan=\"{}\">\n                            <a href=\"{}\" class=\"btn btn-sm btn-default\">\n                                {}\n                                {}\n                            </a>\n                        </td>\n                    </tr>",
                    self.field_array.len(),
                    htmlspecialchars(&self.list_url(None, Some(&table_identifier), &[])?),
                    self.render_icon("actions-caret-down")?,
                    self.sl(&format!("{CORE}labels.expandTable"))?
                ));
            }
            columns_output = self.render_list_header(table, &current_ids)?;
        }
        let mut multi_record_selection_actions = String::new();
        if !self.no_control_panels {
            multi_record_selection_actions = format!(
                "\n                <div class=\"recordlist-heading-row t3js-multi-record-selection-actions hidden\">\n                    <div class=\"recordlist-heading-title\">\n                        <strong>{}</strong>\n                    </div>\n                    <div class=\"recordlist-heading-actions\">\n                        {}\n                    </div>\n                </div>\n            ",
                htmlspecialchars(&self.sl(&format!("{CORE}labels.selection"))?),
                self.render_multi_record_selection_actions(table, &current_ids)?
            );
        }
        if self.workspace() > 0 {
            return Err(Error::unsupported("the record list in a workspace"));
        }
        let collapsed = match self.module_data.get(&Key::from("collapsedTables")) {
            Some(Value::Array(collapsed)) => collapsed
                .get(&Key::from(table_identifier.as_str()))
                .is_some_and(Value::to_bool),
            _ => false,
        };
        let (collapse_class, data_state) = if collapsed && self.table.is_empty() {
            ("collapse", "collapsed")
        } else {
            ("collapse show", "expanded")
        };
        let identifier = htmlspecialchars(&table_identifier);
        Ok(format!(
            "\n            <div class=\"recordlist\" id=\"t3-table-{identifier}\" data-multi-record-selection-identifier=\"t3-table-{identifier}\">\n                <form action=\"{}#t3-table-{identifier}\" method=\"post\" name=\"list-table-form-{identifier}\">\n                    <input type=\"hidden\" name=\"cmd_table\" value=\"{identifier}\" />\n                    <input type=\"hidden\" name=\"cmd\" />\n                    <div class=\"recordlist-heading {}\">\n                        <div class=\"recordlist-heading-row\">\n                            <div class=\"recordlist-heading-title\">{header}</div>\n                            <div class=\"recordlist-heading-actions\">{table_actions}</div>\n                        </div>\n                        {multi_record_selection_actions}\n                    </div>\n                    \n                    <div class=\"{collapse_class}\" data-state=\"{data_state}\" id=\"recordlist-{identifier}\">\n                        <div class=\"table-fit\">\n                            <table data-table=\"{}\" class=\"table table-striped table-hover\">\n                                <thead>\n                                    {columns_output}\n                                </thead>\n                                <tbody data-multi-record-selection-row-selection=\"true\">\n                                    {row_output}\n                                </tbody>\n                            </table>\n                        </div>\n                    </div>\n                </form>\n            </div>\n        ",
            htmlspecialchars(&self.list_url(None, None, &[])?),
            if multi_record_selection_actions.is_empty() {
                ""
            } else {
                "multi-record-selection-panel"
            },
            htmlspecialchars(table)
        ))
    }

    /// `createActionButtonNewRecord()`.
    pub fn action_button_new_record(&self, table: &str) -> Result<Option<Button>, Error> {
        if !self.is_editable(table, "")? || !self.show_new_record_link(table) {
            return Ok(None);
        }
        let needed = if table == "pages" {
            Permission::PAGE_NEW
        } else {
            Permission::CONTENT_EDIT
        };
        if !Self::granted(self.calc_perms, needed) || table == "tt_content" {
            return Ok(None);
        }
        let schema = self.schema(table)?;
        let label = sprintf(
            &self.sl(&format!("{LIST}newRecordOfType"))?,
            &[&self.sl(&schema.title())?],
        );
        if table == "pages" {
            let configuration: Array = [
                ("preventPositionAutoAdvance", Value::Bool(true)),
                (
                    "positionData",
                    Value::Array(
                        [
                            ("pageUid", Value::Int(self.id)),
                            ("insertPosition", Value::from("inside")),
                        ]
                        .into_iter()
                        .collect(),
                    ),
                ),
            ]
            .into_iter()
            .collect();
            return Ok(Some(Button::Generic(
                GenericButton {
                    tag: "typo3-backend-new-page-wizard-button".into(),
                    label,
                    show_label_text: true,
                    attributes: Attributes::from([(
                        "configuration",
                        crate::shell::json(&Value::Array(configuration), 0),
                    )]),
                    ..Default::default()
                }
                .with_icon(self.icon("actions-page-new", IconSize::Small)?),
            )));
        }
        let mut new: Array = Array::new();
        new.insert(Key::Int(self.id), "new");
        let parameters: Array = [
            (
                "edit",
                Value::Array([(table, Value::Array(new))].into_iter().collect()),
            ),
            ("module", Value::from(self.module_identifier())),
            ("returnUrl", Value::from(self.list_url(None, None, &[])?)),
        ]
        .into_iter()
        .collect();
        let mut attributes = Attributes::new();
        attributes.set("data-recordlist-action", "new");
        Ok(Some(Button::Link(LinkButton {
            title: label,
            show_label_text: true,
            icon: Some(self.icon("actions-plus", IconSize::Small)?),
            href: self.shell.uri("record_edit", &parameters)?,
            attributes,
            ..Default::default()
        })))
    }

    fn module_identifier(&self) -> String {
        self.shell.request.module.clone().unwrap_or_default()
    }

    /// `createActionButtonDownload()`.
    fn action_button_download(
        &self,
        table: &str,
        total_items: i64,
    ) -> Result<Option<GenericButton>, Error> {
        if !self.display_record_download || self.show_only_translated_records {
            return Ok(None);
        }
        let mut render = true;
        if let Some(value) = self
            .mod_ts_config
            .get(&Key::from("displayRecordDownload"))
            .filter(|v| !v.is_null())
        {
            render = value.to_bool();
        }
        if let Some(Value::Array(over)) = self.table_ts_config_over_tca.get(&Key::from(table))
            && let Some(value) = over
                .get(&Key::from("displayRecordDownload"))
                .filter(|v| !v.is_null())
        {
            render = value.to_bool();
        }
        if !render {
            return Ok(None);
        }
        let schema = self.schema(table)?;
        let download = "LLL:EXT:backend/Resources/Private/Language/locallang_download.xlf:";
        let label = self.sl(&format!("{download}download"))?;
        let title = sprintf(
            &self.sl(&format!(
                "{download}{}",
                if total_items == 1 {
                    "downloadRecord"
                } else {
                    "downloadRecords"
                }
            ))?,
            &[&total_items.to_string()],
        );
        let cancel = self.sl(&format!("{CORE}labels.cancel"))?;
        let parameters: Array = [
            ("id", Value::Int(self.id)),
            ("table", Value::from(table)),
            ("searchString", Value::from(self.search_string.as_str())),
            ("searchLevels", Value::Int(self.search_levels)),
            ("sortField", Value::from(self.sort_field.as_str())),
            ("sortRev", Value::Bool(self.sort_rev)),
        ]
        .into_iter()
        .collect();
        let url = self
            .shell
            .uri("ajax_record_download_settings", &parameters)?;
        let table_title = self.sl(&schema.title())?;
        let subject = sprintf(
            &self.sl(&format!(
                "{download}{}",
                if total_items == 1 {
                    "downloadRecordSettings"
                } else {
                    "downloadRecordsSettings"
                }
            ))?,
            &[
                if table_title.is_empty() {
                    table
                } else {
                    &table_title
                },
                &total_items.to_string(),
            ],
        );
        Ok(Some(
            GenericButton {
                tag: "typo3-recordlist-record-download-button".into(),
                label,
                show_label_text: true,
                attributes: Attributes::from([
                    ("url", url),
                    ("subject", subject),
                    ("ok", title),
                    ("close", cancel),
                    ("data-recordlist-action", "download".to_string()),
                ]),
                ..Default::default()
            }
            .with_icon(self.icon("actions-download", IconSize::Small)?),
        ))
    }

    /// `createActionButtonColumnSelector()`.
    fn action_button_column_selector(&self, table: &str) -> Result<Option<GenericButton>, Error> {
        let mut render = true;
        if let Some(value) = self
            .mod_ts_config
            .get(&Key::from("displayColumnSelector"))
            .filter(|v| !v.is_null())
        {
            render = value.to_bool();
        }
        if !render {
            return Ok(None);
        }
        let schema = self.schema(table)?;
        let identifier = format!(
            "{table}{}",
            if table == "pages" && self.show_only_translated_records {
                "_translated"
            } else {
                ""
            }
        );
        let parameters: Array = [("id", Value::Int(self.id)), ("table", Value::from(table))]
            .into_iter()
            .collect();
        let url = self.shell.uri("ajax_show_columns_selector", &parameters)?;
        let selector = "LLL:EXT:backend/Resources/Private/Language/locallang_column_selector.xlf:";
        let table_title = self.sl(&schema.title())?;
        let title = sprintf(
            &self.sl(&format!("{selector}showColumnsSelection"))?,
            &[if table_title.is_empty() {
                table
            } else {
                &table_title
            }],
        );
        Ok(Some(
            GenericButton {
                tag: "typo3-backend-column-selector-button".into(),
                label: self.sl(&format!("{selector}showColumns"))?,
                show_label_text: true,
                attributes: Attributes::from([
                    ("data-url", url),
                    (
                        "data-target",
                        format!("{}#t3-table-{identifier}", self.list_url(None, None, &[])?),
                    ),
                    ("data-title", title),
                    (
                        "data-button-ok",
                        self.sl(&format!("{selector}updateColumnView"))?,
                    ),
                    (
                        "data-button-close",
                        self.sl(&format!("{CORE}labels.cancel"))?,
                    ),
                    (
                        "data-error-message",
                        self.sl(&format!("{selector}updateColumnView.error"))?,
                    ),
                    ("data-recordlist-action", "columns".to_string()),
                ]),
                ..Default::default()
            }
            .with_icon(self.icon("actions-options", IconSize::Small)?),
        ))
    }

    /// `createActionButtonCollapse()`.
    fn action_button_collapse(&self, table: &str) -> Result<Option<GenericButton>, Error> {
        if !self.table.is_empty() {
            return Ok(None);
        }
        let schema = self.schema(table)?;
        let identifier = format!(
            "{table}{}",
            if table == "pages" && self.show_only_translated_records {
                "_translated"
            } else {
                ""
            }
        );
        let collapsed = match self.module_data.get(&Key::from("collapsedTables")) {
            Some(Value::Array(collapsed)) => collapsed
                .get(&Key::from(identifier.as_str()))
                .is_some_and(Value::to_bool),
            _ => false,
        };
        Ok(Some(
            GenericButton {
                label: sprintf(
                    &self.sl(&format!("{LIST}collapseExpandTable"))?,
                    &[&self.sl(&schema.title())?],
                ),
                classes: "t3js-toggle-recordlist".into(),
                attributes: Attributes::from([
                    (
                        "aria-expanded",
                        if collapsed { "false" } else { "true" }.to_string(),
                    ),
                    ("data-table", identifier.clone()),
                    ("data-recordlist-action", "toggle".to_string()),
                    ("data-bs-toggle", "collapse".to_string()),
                    ("data-bs-target", format!("#recordlist-{identifier}")),
                ]),
                ..Default::default()
            }
            .with_icon(self.icon(
                if collapsed {
                    "actions-view-list-expand"
                } else {
                    "actions-view-list-collapse"
                },
                IconSize::Small,
            )?),
        ))
    }

    /// `renderListRow()`.
    fn render_list_row(
        &mut self,
        table: &str,
        record: &Array,
        indent: i64,
        translations: &[(i64, Array)],
        translation_enabled: bool,
    ) -> Result<String, Error> {
        let schema = self.schema(table)?;
        let title_column = schema.label_field().unwrap_or_default();
        let uid = get_int(record, "uid");
        let pid = get_int(record, "pid");
        let original_id = self.id;
        if !self.search_string.is_empty() {
            self.id = pid;
            self.module_page_id = Some(original_id);
        }
        let mut classes = Vec::new();
        if self.current_link == Some(uid)
            && typo3_backend_utility::php::in_list(&self.table_list, table)
        {
            classes.push("active".to_string());
        }
        classes.push("t3js-entity".into());
        if self.is_record_in_orphaned_language(table, record)? {
            classes.push("outdated".into());
        }
        let mut data: IndexMap<String, String> = IndexMap::new();
        // delete placeholders only exist in workspaces, which the record list does not support
        let delete_placeholder_class = "";
        for column in self.field_array.clone() {
            if column == title_column {
                let title = typo3_backend_utility::record::get_record_title(
                    &self.utility,
                    table,
                    record,
                    false,
                    true,
                )?;
                let mut warning = String::new();
                if let Some(message) =
                    typo3_backend_utility::record::is_record_locked(&self.utility, table, uid)?
                {
                    let message = htmlspecialchars(&message);
                    let icon = self
                        .icons
                        .get_icon(
                            "status-user-backend",
                            IconSize::Small,
                            Some("overlay-edit"),
                            None,
                        )
                        .map_err(fluid_error)?
                        .render(None)
                        .map_err(fluid_error)?;
                    warning = format!(
                        "<span tabindex=\"0\" title=\"{message}\" aria-label=\"{message}\">{icon}</span>"
                    );
                }
                let linked = warning + &self.link_wrap_items(table, uid, &title, record)?;
                data.insert(column.clone(), linked.clone());
                data.insert("__label".into(), linked);
            } else if column == "pid" {
                data.insert(column.clone(), pid.to_string());
            } else if column == "_SELECTOR_" {
                if table != "pages" || !self.show_only_translated_records {
                    let checkbox = self.make_checkbox(table, record)?;
                    data.insert(column.clone(), checkbox);
                } else {
                    self.field_array.remove(0);
                }
            } else if column == "icon" {
                let icon = self
                    .icons
                    .get_icon_for_record(table, record, IconSize::Small)
                    .map_err(fluid_error)?;
                let alt = typo3_backend_utility::record::get_record_icon_alt_text(
                    &self.utility,
                    record,
                    table,
                    false,
                )?;
                icon.set_title(Some(&alt));
                let icon = icon.render(Some("inline")).map_err(fluid_error)?;
                let indent = if indent != 0 {
                    format!(
                        "<span class=\"indent indent-inline-block\" style=\"--indent-level: {indent}\"></span> "
                    )
                } else {
                    String::new()
                };
                let wrapped = if self.click_menu_enabled {
                    typo3_backend_utility::record::wrap_click_menu_on_icon(
                        &self.utility,
                        &icon,
                        table,
                        &Value::Int(uid),
                        "",
                        None,
                    )?
                } else {
                    icon
                };
                data.insert(column.clone(), format!("{indent}{wrapped}"));
            } else if column == "_PATH_" {
                let path = self.rec_path(pid)?;
                data.insert(column.clone(), path);
            } else if column == "_REF_" {
                let tooltip = self.reference_tooltip(table, uid)?;
                data.insert(column.clone(), tooltip);
            } else if column == "_CONTROL_" {
                let control = self.make_control(table, record)?;
                data.insert(column.clone(), control);
            } else if column == "_LOCALIZATION_" {
                let flag = self.language_flag(table, record)?;
                data.insert(column.clone(), flag);
                let panel = if translation_enabled {
                    self.make_localization_panel(table, record, translations)?
                } else {
                    String::new()
                };
                if !panel.is_empty() {
                    data.insert(
                        "_LOCALIZATION_b".into(),
                        format!("<div class=\"btn-group\">{panel}</div>"),
                    );
                    self.show_localize_column.insert(table.to_string(), true);
                }
            } else if column != "_LOCALIZATION_b" {
                let page_id = if table == "pages" { uid } else { pid };
                let value = record.get(&Key::from_bytes(column.as_bytes())).cloned();
                let field_value = value.clone().unwrap_or(Value::from(""));
                let processed = typo3_backend_utility::processed_value::get_processed_value_extra(
                    &self.utility,
                    table,
                    &column,
                    &field_value,
                    100,
                    &Value::Int(uid),
                    page_id,
                    record,
                )?;
                data.insert(
                    column.clone(),
                    link_url_mail(
                        &htmlspecialchars(&to_string(&processed)),
                        &to_string(&field_value),
                    ),
                );
            }
        }
        if !self.search_string.is_empty() {
            self.id = original_id;
            self.module_page_id = None;
        }
        for (name, class) in [
            ("_SELECTOR_", "col-checkbox".to_string()),
            (
                title_column.as_str(),
                format!("col-title col-responsive{delete_placeholder_class}"),
            ),
        ] {
            self.add_element_td_css_class
                .insert(name.to_string(), class);
        }
        let title_class = self
            .add_element_td_css_class
            .get(&title_column)
            .cloned()
            .unwrap_or_default();
        self.add_element_td_css_class
            .insert("__label".into(), title_class);
        for (name, class) in [
            ("icon", "col-icon"),
            ("_CONTROL_", "col-control"),
            ("_PATH_", "col-path"),
            ("_LOCALIZATION_", "col-localizationa"),
            ("_LOCALIZATION_b", "col-localizationb"),
        ] {
            self.add_element_td_css_class
                .insert(name.into(), class.into());
        }
        let mut l10n_parent = None;
        if schema.is_language_aware() {
            l10n_parent = Some(get_int(
                record,
                &schema
                    .translation_origin_pointer_field()
                    .unwrap_or_default(),
            ));
        }
        let attributes = vec![
            ("class".to_string(), classes.join(" ")),
            ("data-table".to_string(), table.to_string()),
            ("title".to_string(), format!("id={uid}")),
        ];
        if self.has_listeners::<AfterRecordListRowPreparedEvent>() {
            let list_url = self.list_url(None, None, &[])?;
            let events = &self.shell.scope.instance.events;
            let event = events.dispatch(|| AfterRecordListRowPreparedEvent {
                table: table.to_string(),
                record: record.clone(),
                data: data.clone(),
                list_url,
                uris: BackendUris(self.shell.uri.clone()),
            })?;
            data = event.map_or(data, |event| event.data);
        }
        Ok(self.add_element(
            &data,
            uid,
            l10n_parent.unwrap_or(0),
            &typo3_backend_utility::php::implode_attributes(&attributes),
            "td",
        ))
    }

    /// `addElement()`.
    fn add_element(
        &self,
        data: &IndexMap<String, String>,
        uid: i64,
        l10n_parent: i64,
        row_parameters: &str,
        column_type: &str,
    ) -> String {
        let data_uid = if column_type == "td" { uid } else { 0 };
        let mut out = format!(
            "<tr {row_parameters} data-uid=\"{data_uid}\" data-l10nparent=\"{l10n_parent}\" data-multi-record-selection-element=\"true\">"
        );
        let mut fields = self.field_array.clone();
        if column_type == "td" && data.contains_key("__label") {
            let index = fields
                .iter()
                .position(|field| field == "icon")
                .map_or(0, |p| p as i64)
                + 1;
            let index = index as usize;
            if index < fields.len() {
                fields[index] = "__label".into();
            } else {
                fields.push("__label".into());
            }
        }
        let mut last_key = String::new();
        let mut colspan = String::new();
        let mut count = 0;
        for key in &fields {
            if data.contains_key(key) {
                if !last_key.is_empty() {
                    let class = self
                        .add_element_td_css_class
                        .get(&last_key)
                        .cloned()
                        .unwrap_or_default();
                    out.push_str(&format!(
                        "\n\t\t\t\t\t\t<{column_type} class=\"{class} nowrap\"{colspan}>{}</{column_type}>",
                        data[&last_key]
                    ));
                }
                last_key = key.clone();
                count = 1;
            } else {
                if last_key.is_empty() {
                    last_key = key.clone();
                }
                count += 1;
            }
            colspan = if count > 1 {
                format!(" colspan=\"{count}\"")
            } else {
                String::new()
            };
        }
        if !last_key.is_empty() {
            let class = self
                .add_element_td_css_class
                .get(&last_key)
                .cloned()
                .unwrap_or_default();
            out.push_str(&format!(
                "\n\t\t\t\t<{column_type} class=\"{class} nowrap\"{colspan}>{}</{column_type}>",
                data.get(&last_key).cloned().unwrap_or_default()
            ));
        }
        out.push_str("\n\t\t</tr>");
        out
    }

    /// `renderListHeader()`.
    fn render_list_header(&mut self, table: &str, current_ids: &[i64]) -> Result<String, Error> {
        let mut data: IndexMap<String, String> = IndexMap::new();
        for field in self.field_array.clone() {
            match field.as_str() {
                "_SELECTOR_" => {
                    if table != "pages" || !self.show_only_translated_records {
                        data.insert(field.clone(), self.render_checkbox_actions()?);
                    } else {
                        self.field_array.remove(0);
                    }
                }
                "icon" => {
                    if !self.field_array.iter().any(|f| f == "_SELECTOR_")
                        || (table == "pages" && self.show_only_translated_records)
                    {
                        data.insert(field.clone(), String::new());
                    }
                }
                "_CONTROL_" => {
                    let mut content = format!(
                        "<i class=\"hidden\">{}</i>",
                        htmlspecialchars(&self.sl(&format!("{CORE}labels._CONTROL_"))?)
                    );
                    if !self.table.is_empty()
                        && self.can_edit_table(table)?
                        && !current_ids.is_empty()
                        && self.is_editable(table, "")?
                    {
                        let label = htmlspecialchars(&self.sl(&format!("{LIST}editShownColumns"))?);
                        let columns: Array = self
                            .field_array
                            .iter()
                            .map(|f| Value::from(f.as_str()))
                            .collect();
                        content = format!(
                            "<button type=\"button\" class=\"btn btn-default t3js-record-edit-multiple\" title=\"{label}\" aria-label=\"{label}\" data-return-url=\"{}\" data-columns-only=\"{}\">{}</button>",
                            htmlspecialchars(&self.list_url(None, None, &[])?),
                            htmlspecialchars(&crate::shell::json_for_html_attribute(
                                &Value::Array(columns)
                            )),
                            self.render_icon("actions-document-open")?
                        );
                    }
                    data.insert(field.clone(), content);
                }
                "_LOCALIZATION_b" => {
                    if self
                        .show_localize_column
                        .get(table)
                        .copied()
                        .unwrap_or(false)
                    {
                        data.insert(
                            field.clone(),
                            format!(
                                "<i>{}</i>",
                                htmlspecialchars(&self.sl(&format!("{LIST}Localize"))?)
                            ),
                        );
                    }
                }
                _ => {
                    let header = self.render_list_table_field_header(table, &field, current_ids)?;
                    data.insert(field.clone(), header);
                }
            }
        }
        Ok(self.add_element(&data, 0, 0, "", "th"))
    }

    /// `renderListTableFieldHeader()`.
    fn render_list_table_field_header(
        &self,
        table: &str,
        field: &str,
        current_ids: &[i64],
    ) -> Result<String, Error> {
        let schema = self.schema(table)?;
        let label = self.field_label(&schema, field)?;
        if [
            "_SELECTOR_",
            "_CONTROL_",
            "_REF_",
            "_LOCALIZATION_",
            "_PATH_",
        ]
        .contains(&field)
        {
            return Ok(format!("<i>{label}</i>"));
        }
        let mut extra: Vec<String> = Vec::new();
        if !current_ids.is_empty() {
            if !self.table.is_empty()
                && !self.no_control_panels
                && self.clipboard_functionality_enabled(table, None)?
                && self
                    .clip_obj
                    .as_ref()
                    .is_some_and(|clipboard| clipboard.current != "normal")
            {
                let title = self.sl(&format!("{LIST}clip_duplicates"))?;
                let attributes = vec![
                    ("class".to_string(), "dropdown-item".to_string()),
                    (
                        "href".to_string(),
                        format!("{}&duplicateField={field}", self.list_url(None, None, &[])?),
                    ),
                    ("title".to_string(), title.clone()),
                    ("aria-label".to_string(), title.clone()),
                ];
                extra.push(format!(
                    "\n                    <a {}>\n                        <span class=\"dropdown-item-columns\">\n                            <span class=\"dropdown-item-column dropdown-item-column-icon\">\n                                {}\n                            </span>\n                            <span class=\"dropdown-item-column dropdown-item-column-title\">\n                                {}\n                            </span>\n                        </span>\n                    </a>\n                ",
                    typo3_backend_utility::php::implode_attributes(&attributes),
                    self.render_icon("actions-document-duplicates-select")?,
                    htmlspecialchars(&title)
                ));
            }
            if self.is_editable(table, field)? && self.can_edit_table(table)? {
                let title = sprintf(&self.sl(&format!("{LIST}editThisColumn"))?, &[&label]);
                let columns: Array = [Value::from(field)].into_iter().collect();
                let attributes = vec![
                    ("type".to_string(), "button".to_string()),
                    (
                        "class".to_string(),
                        "dropdown-item t3js-record-edit-multiple".to_string(),
                    ),
                    ("title".to_string(), title.clone()),
                    ("aria-label".to_string(), title.clone()),
                    (
                        "data-return-url".to_string(),
                        self.list_url(None, None, &[])?,
                    ),
                    (
                        "data-columns-only".to_string(),
                        crate::shell::json(&Value::Array(columns), 0),
                    ),
                ];
                extra.push(format!(
                    "\n                    <button {}>\n                        <span class=\"dropdown-item-columns\">\n                            <span class=\"dropdown-item-column dropdown-item-column-icon\">\n                                {}\n                            </span>\n                            <span class=\"dropdown-item-column dropdown-item-column-title\">\n                                {}\n                            </span>\n                        </span>\n                    </button>\n                ",
                    typo3_backend_utility::php::implode_attributes(&attributes),
                    self.render_icon("actions-document-open")?,
                    htmlspecialchars(&title)
                ));
            }
        }
        let mut sorting: Vec<String> = Vec::new();
        if !self.disable_single_table_view {
            for (label_key, reverse) in
                [("labels.sorting.asc", false), ("labels.sorting.desc", true)]
            {
                let title = self.sl(&format!("{CORE}{label_key}"))?;
                let attributes = vec![
                    ("class".to_string(), "dropdown-item".to_string()),
                    (
                        "href".to_string(),
                        format!(
                            "{}&sortField={field}&sortRev={}",
                            self.list_url(
                                None,
                                Some(table),
                                &["sortField", "sortRev", "table", "pointer"]
                            )?,
                            i64::from(reverse)
                        ),
                    ),
                    ("title".to_string(), title.clone()),
                    ("aria-label".to_string(), title.clone()),
                ];
                let dot = if self.sort_field == field && self.sort_rev == reverse {
                    self.render_icon("actions-dot")?
                } else {
                    String::new()
                };
                sorting.push(format!(
                    "\n                <a {}>\n                    <span class=\"dropdown-item-columns\">\n                        <span class=\"dropdown-item-column dropdown-item-column-icon text-primary\">\n                            {dot}\n                        </span>\n                        <span class=\"dropdown-item-column dropdown-item-column-title\">\n                            {}\n                        </span>\n                    </span>\n                </a>\n            ",
                    typo3_backend_utility::php::implode_attributes(&attributes),
                    htmlspecialchars(&title)
                ));
            }
        }
        if extra.is_empty() && sorting.is_empty() {
            return Ok(label);
        }
        let mut icon = String::new();
        if !sorting.is_empty() {
            icon = if self.sort_field == field {
                self.render_icon(&format!(
                    "actions-sort-amount-{}",
                    if self.sort_rev { "down" } else { "up" }
                ))?
            } else {
                self.render_icon("empty-empty")?
            };
        }
        let list = |items: &[String]| {
            items
                .iter()
                .map(|item| format!("<li>{item}</li>"))
                .collect::<String>()
        };
        Ok(format!(
            "\n            <div class=\"dropdown dropdown-static\">\n                <button\n                    class=\"dropdown-toggle dropdown-toggle-link\"\n                    type=\"button\"\n                    data-bs-toggle=\"dropdown\"\n                    aria-expanded=\"false\"\n                >\n                    {label} <div class=\"{}\">{icon}</div>\n                </button>\n                <ul class=\"dropdown-menu\">\n                    {}\n                    {}\n                    {}\n                </ul>\n            </div>\n        ",
            if self.sort_field == field {
                "text-primary"
            } else {
                ""
            },
            list(&sorting),
            if !extra.is_empty() && !sorting.is_empty() {
                "<li><hr class=\"dropdown-divider\" aria-hidden=\"true\"></li>"
            } else {
                ""
            },
            list(&extra)
        ))
    }

    /// `renderListNavigation()`.
    fn render_list_navigation(
        &self,
        table: &str,
        total_items: i64,
        items_per_page: i64,
    ) -> Result<String, Error> {
        let current_page = self.page;
        let total_pages = (total_items as f64 / items_per_page as f64).ceil() as i64;
        if total_pages <= 1 {
            return Ok(String::new());
        }
        let last_element = if total_items > current_page * items_per_page {
            current_page * items_per_page
        } else {
            total_items
        };
        let view = self.shell.view_with_renderer(self.shell.renderer.clone())?;
        let variables: Array = [
            (
                "currentUrl",
                Value::from(self.list_url(None, Some(table), &["pointer"])?),
            ),
            ("currentPage", Value::Int(current_page)),
            ("totalPages", Value::Int(total_pages)),
            (
                "firstElement",
                Value::Int((current_page - 1) * items_per_page + 1),
            ),
            ("lastElement", Value::Int(last_element)),
            ("colspan", Value::Int(self.field_array.len() as i64)),
        ]
        .into_iter()
        .collect();
        view.assign_multiple(&variables).map_err(fluid_error)?;
        Ok(crate::view::value_string(
            &view.render(Some("ListNavigation")).map_err(fluid_error)?,
        ))
    }

    /// The permissions of the page of a record (`getPagePermissionsForRecord()`).
    fn page_permissions_for_record(&mut self, table: &str, record: &Array) -> Result<i64, Error> {
        let mut page_id = get_int(record, "pid");
        let schema = self.schema(table)?;
        if schema.is_language_aware() && table == "pages" {
            let pointer = schema
                .translation_origin_pointer_field()
                .unwrap_or_default();
            if record.get(&Key::from(pointer.as_str())).is_some() {
                let parent = get_int(record, &pointer);
                page_id = if parent != 0 {
                    parent
                } else {
                    get_int(record, "uid")
                };
            }
        }
        if let Some(permissions) = self.page_perms_cache.get(&page_id) {
            return Ok(*permissions);
        }
        let page = typo3_backend_utility::record::get_record(
            &self.utility,
            "pages",
            &Value::Int(page_id),
            "*",
            "",
            true,
        )?
        .unwrap_or_default();
        let permissions = self.user(|user| user.calc_perms(&self.shell.scope.auth(), &page))?;
        self.page_perms_cache.insert(page_id, permissions);
        Ok(permissions)
    }

    /// `isEditable()`.
    fn is_editable(&self, table: &str, field: &str) -> Result<bool, Error> {
        let schema = self.schema(table)?;
        Ok(!schema.is_read_only()
            && self.editable
            && self.check("tables_modify", table)
            && (schema.is_workspace_aware() || self.workspace() <= 0)
            && (field.is_empty()
                || schema
                    .field(field)
                    .is_some_and(|field| !field.config("readOnly").is_some_and(Value::to_bool))))
    }

    /// `canEditTable()`.
    fn can_edit_table(&self, table: &str) -> Result<bool, Error> {
        let permission = if table == "pages" {
            Permission::PAGE_EDIT
        } else {
            Permission::CONTENT_EDIT
        };
        Ok(Self::granted(self.calc_perms, permission)
            && self.overlay_edit_lock_permissions(table, None, true)?)
    }

    /// `overlayEditLockPermissions()`.
    fn overlay_edit_lock_permissions(
        &self,
        table: &str,
        record: Option<&Array>,
        edit_permission: bool,
    ) -> Result<bool, Error> {
        if !edit_permission || self.is_admin() {
            return Ok(edit_permission);
        }
        let pages = self.schema("pages")?;
        let lock_field = pages.edit_lock_field().unwrap_or_default();
        let page_locked = get(&self.page_row, &lock_field).is_some_and(Value::to_bool);
        let Some(record) = record else {
            return Ok(table == "pages" || !page_locked);
        };
        if (table == "pages"
            && !lock_field.is_empty()
            && get(record, &lock_field).is_some_and(Value::to_bool))
            || (table != "pages" && page_locked)
        {
            return Ok(false);
        }
        let schema = self.schema(table)?;
        if let Some(field) = schema.edit_lock_field()
            && get(record, &field).is_some_and(Value::to_bool)
        {
            return Ok(false);
        }
        Ok(edit_permission)
    }

    /// `showNewRecLink()`.
    fn show_new_record_link(&self, table: &str) -> bool {
        if self.allowed_new_tables.is_empty() && self.denied_new_tables.is_empty() {
            return true;
        }
        !self.denied_new_tables.iter().any(|t| t == table)
            && (self.allowed_new_tables.is_empty()
                || self.allowed_new_tables.iter().any(|t| t == table))
    }

    /// `isRecordCurrentBackendUser()`.
    fn is_record_current_backend_user(&self, table: &str, record: &Array) -> bool {
        table == "be_users" && Some(get_int(record, "uid")) == self.user(|user| user.user_id())
    }

    /// `isClipboardFunctionalityEnabled()`.
    fn clipboard_functionality_enabled(
        &self,
        table: &str,
        record: Option<&Array>,
    ) -> Result<bool, Error> {
        let schema = self.schema(table)?;
        let pointer = schema
            .translation_origin_pointer_field()
            .unwrap_or_default();
        Ok(self.clip_obj.is_some()
            && (table != "pages" || !self.show_only_translated_records)
            && record.is_none_or(|record| {
                pointer.is_empty()
                    || (record.get(&Key::from(pointer.as_str())).is_some()
                        && get_int(record, &pointer) == 0)
            })
            && (schema.is_workspace_aware() || self.workspace() <= 0))
    }

    /// `linkWrapTable()`.
    fn link_wrap_table(&self, table: &str, label: &str) -> Result<String, Error> {
        let url = if self.table != table {
            self.list_url(Some(""), Some(table), &["pointer"])?
        } else {
            self.list_url(
                Some(""),
                Some(""),
                &["sortField", "sortRev", "table", "pointer"],
            )?
        };
        Ok(format!(
            "<a href=\"{}\">{label}</a>",
            htmlspecialchars(&url)
        ))
    }

    /// `linkWrapItems()`.
    fn link_wrap_items(
        &mut self,
        table: &str,
        uid: i64,
        code: &str,
        record: &Array,
    ) -> Result<String, Error> {
        if self.element_browser.is_some() {
            return self.link_wrap_items_of_element_browser(table, uid, code, record);
        }
        let original = code.to_string();
        let mut code = if code.is_empty() {
            format!(
                "<i>[{}]</i> - {}",
                htmlspecialchars(&self.sl(&format!("{CORE}labels.no_title"))?),
                htmlspecialchars(&typo3_backend_utility::record::get_record_title(
                    &self.utility,
                    table,
                    record,
                    false,
                    true
                )?)
            )
        } else {
            htmlspecialchars(code)
        };
        match self.click_title_mode.as_str() {
            "edit" => {
                let permissions_edit = if table == "pages" {
                    Self::granted(
                        self.page_permissions_for_record(table, record)?,
                        Permission::PAGE_EDIT,
                    )
                } else {
                    Self::granted(self.calc_perms, Permission::CONTENT_EDIT)
                        && typo3_backend_utility::access::check_record_edit_access(
                            &self.utility,
                            table,
                            record,
                            false,
                            false,
                        )?
                        .is_allowed
                };
                if permissions_edit && self.is_editable(table, "")? {
                    let mut edit = Array::new();
                    edit.insert(Key::Int(uid), "edit");
                    let parameters: Array = [
                        (
                            "edit",
                            Value::Array([(table, Value::Array(edit))].into_iter().collect()),
                        ),
                        ("module", Value::from(self.module_identifier())),
                        ("returnUrl", Value::from(self.list_url(None, None, &[])?)),
                    ]
                    .into_iter()
                    .collect();
                    let link = self.shell.uri("record_edit", &parameters)?;
                    let label = htmlspecialchars(&self.sl(&format!("{LIST}edit"))?);
                    code = format!(
                        "<a href=\"{}\" title=\"{label}\" aria-label=\"{label}\">{code}</a>",
                        htmlspecialchars(&link)
                    );
                }
            }
            "show" => {
                return Err(Error::unsupported("clickTitleMode show"));
            }
            "info" => {
                let label = htmlspecialchars(&self.sl(&format!("{LIST}showInfo"))?);
                code = format!(
                    "<a href=\"#\" role=\"button\"{} title=\"{label}\" aria-label=\"{label}\" aria-haspopup=\"dialog\">{code}</a>",
                    show_item_attributes(&format!("{table},{uid}"))
                );
            }
            _ => {
                if table == "pages" {
                    code = format!(
                        "<a href=\"{}\">{code}</a>",
                        htmlspecialchars(&self.list_url(
                            Some(&uid.to_string()),
                            None,
                            &["pointer"]
                        )?)
                    );
                } else {
                    code = link_url_mail(&code, &original);
                }
            }
        }
        Ok(code)
    }

    /// `ElementBrowserRecordList::linkWrapItems()`.
    fn link_wrap_items_of_element_browser(
        &self,
        table: &str,
        uid: i64,
        code: &str,
        record: &Array,
    ) -> Result<String, Error> {
        let code = if code.is_empty() {
            format!(
                "<i>[{}]</i>",
                htmlspecialchars(&self.sl(&format!("{CORE}labels.no_title"))?)
            )
        } else {
            typo3_backend_utility::record::get_record_title_prep(&self.utility, code, 0)
        };
        let title = typo3_backend_utility::record::get_record_title(
            &self.utility,
            table,
            record,
            false,
            true,
        )?;
        let label = htmlspecialchars(&self.sl(
            "LLL:EXT:backend/Resources/Private/Language/locallang_browse_links.xlf:addToList",
        )?);
        Ok(format!(
            "<span data-uid=\"{}\" data-table=\"{}\" data-title=\"{}\"><a href=\"#\" data-close=\"0\" title=\"{label}\">{}</a><a href=\"#\" data-close=\"1\" title=\"{label}\">{code}</a></span>",
            htmlspecialchars(&uid.to_string()),
            htmlspecialchars(table),
            htmlspecialchars(&title),
            self.render_icon("actions-plus")?
        ))
    }

    /// `makeCheckbox()`.
    fn make_checkbox(&mut self, table: &str, record: &Array) -> Result<String, Error> {
        let schema = self.schema(table)?;
        if let Some(pointer) = schema.translation_origin_pointer_field()
            && let Some(value) = record.get(&Key::from(pointer.as_str()))
            && !matches!(value, Value::Int(0))
        {
            return Ok(String::new());
        }
        if self.clip_obj.is_none() {
            return Ok("\n                <span class=\"form-check form-check-type-toggle\">\n                    <input class=\"form-check-input t3js-multi-record-selection-check\" type=\"checkbox\" />\n                </span>".into());
        }
        let identifier = format!("{table}|{}", get_int(record, "uid"));
        let mut selected = false;
        if !self.duplicate_field.is_empty()
            && let Some(value) = record.get(&Key::from(self.duplicate_field.as_str()))
        {
            let value = to_string(value);
            selected = self.duplicate_stack.contains(&value);
            self.duplicate_stack.push(value);
        }
        Ok(format!(
            "\n            <span class=\"form-check form-check-type-toggle\">\n                <input class=\"form-check-input t3js-multi-record-selection-check\" type=\"checkbox\" name=\"CBC[{identifier}]\" value=\"1\" {}/>\n            </span>",
            if selected { "checked=\"checked\" " } else { "" }
        ))
    }

    /// `makeControl()`.
    fn make_control(&mut self, table: &str, record: &Array) -> Result<String, Error> {
        let schema = self.schema(table)?;
        let user_ts_config = self.utility.user_ts_config()?;
        let uid = get_int(record, "uid");
        let pid = get_int(record, "pid");
        let mut primary = CoreActions::new();
        let mut secondary = CoreActions::new();
        let language_field = schema.language_field().unwrap_or_default();
        let pointer_field = schema
            .translation_origin_pointer_field()
            .unwrap_or_default();
        let is_l10n_overlay = !pointer_field.is_empty()
            && record.get(&Key::from(pointer_field.as_str())).is_some()
            && get_int(record, &pointer_field) > 0;
        let local_calc_perms = self.page_permissions_for_record(table, record)?;
        let permissions_edit = if table == "pages" {
            let language = if record.get(&Key::from(language_field.as_str())).is_some()
                && !language_field.is_empty()
            {
                get_int(record, &language_field)
            } else {
                0
            };
            self.user(|user| user.check_language_access(language))
                && Self::granted(local_calc_perms, Permission::PAGE_EDIT)
        } else {
            Self::granted(local_calc_perms, Permission::CONTENT_EDIT)
                && typo3_backend_utility::access::check_record_edit_access(
                    &self.utility,
                    table,
                    record,
                    false,
                    false,
                )?
                .is_allowed
        };
        let permissions_edit =
            self.overlay_edit_lock_permissions(table, Some(record), permissions_edit)?;
        // "Show" link: the preview of records needs PreviewUriBuilder::createForRecordPreview()
        let view = self.view_action(table, record)?;
        secondary.insert("view", view);
        let mut edit = None;
        if permissions_edit && self.is_editable(table, "")? {
            let mut edits = Array::new();
            edits.insert(Key::Int(uid), "edit");
            let mut parameters: Array = [
                (
                    "edit",
                    Value::Array([(table, Value::Array(edits))].into_iter().collect()),
                ),
                ("module", Value::from(self.module_identifier())),
            ]
            .into_iter()
            .collect();
            let mut icon = "actions-open";
            if table == "pages" {
                let language = if record.get(&Key::from(language_field.as_str())).is_some() {
                    record
                        .get(&Key::from(language_field.as_str()))
                        .cloned()
                        .unwrap_or(Value::Int(0))
                } else {
                    Value::Int(0)
                };
                let over: Array = [(
                    "pages",
                    Value::Array([("sys_language_uid", language)].into_iter().collect()),
                )]
                .into_iter()
                .collect();
                parameters.insert("overrideVals", Value::Array(over));
                icon = "actions-page-open";
            }
            parameters.insert("returnUrl", Value::from(self.list_url(None, None, &[])?));
            edit = Some(Action::Link(LinkButton {
                icon: Some(self.icon(icon, IconSize::Small)?),
                title: self.sl(&format!("{LIST}edit"))?,
                href: self.shell.uri("record_edit", &parameters)?,
                ..Default::default()
            }));
        }
        primary.insert("edit", edit);
        let label = self.sl(&format!("{LIST}showInfo"))?;
        let mut info_attributes = Attributes::new();
        info_attributes.set("data-dispatch-action", "TYPO3.InfoWindow.showItem");
        info_attributes.set("data-dispatch-args-list", format!("{table},{uid}"));
        info_attributes.set("aria-haspopup", "dialog");
        secondary.insert(
            "info",
            Some(Action::Generic(
                GenericButton {
                    title: Some(label),
                    attributes: info_attributes,
                    ..Default::default()
                }
                .with_icon(self.icon("actions-document-info", IconSize::Small)?),
            )),
        );
        if permissions_edit
            && (table == "tt_content" || table == "pages")
            && self.is_editable(table, "")?
        {
            let mut move_button = None;
            if !is_l10n_overlay {
                let (title, icon, url) = if table == "pages" {
                    let parameters: Array = [
                        ("uid", Value::Int(uid)),
                        ("table", Value::from(table)),
                        ("expandPage", Value::Int(pid)),
                    ]
                    .into_iter()
                    .collect();
                    (
                        self.sl(&format!("{LIST}move_page"))?,
                        "actions-page-move",
                        self.shell.uri("move_page", &parameters)?,
                    )
                } else {
                    let parameters: Array = [
                        ("uid", Value::Int(uid)),
                        ("originalPid", Value::Int(pid)),
                        ("expandPage", Value::Int(pid)),
                        ("returnUrl", Value::from(self.list_url(None, None, &[])?)),
                    ]
                    .into_iter()
                    .collect();
                    (
                        self.sl(&format!("{LIST}move_record"))?,
                        "actions-document-move",
                        self.shell.uri("move_element", &parameters)?,
                    )
                };
                move_button = Some(Action::Generic(
                    GenericButton {
                        tag: "typo3-backend-dispatch-modal-button".into(),
                        title: Some(title.clone()),
                        attributes: Attributes::from([
                            ("subject", title.clone()),
                            ("url", url),
                            ("aria-label", title),
                        ]),
                        ..Default::default()
                    }
                    .with_icon(self.icon(icon, IconSize::Small)?),
                ));
            }
            secondary.insert("move", move_button);
        }
        if self.is_editable(table, "")? {
            let show_history =
                crate::php::path(&user_ts_config, &["options.", "showHistory.", table])
                    .or_else(|| crate::php::path(&user_ts_config, &["options.", "showHistory"]))
                    .map(to_string)
                    .unwrap_or_else(|| "1".into());
            let show_history = show_history.trim();
            if !show_history.is_empty() && show_history != "0" {
                let parameters: Array = [
                    ("element", Value::from(format!("{table}:{uid}"))),
                    ("returnUrl", Value::from(self.list_url(None, None, &[])?)),
                ]
                .into_iter()
                .collect();
                secondary.insert(
                    "history",
                    Some(Action::Link(LinkButton {
                        icon: Some(self.icon("actions-document-history-open", IconSize::Small)?),
                        title: self.sl(&format!("{LIST}history"))?,
                        href: format!("{}#latest", self.shell.uri("record_history", &parameters)?),
                        ..Default::default()
                    })),
                );
            }
            if table == "pages" && self.module_access("permissions_pages")? {
                let mut permissions_button = None;
                if !is_l10n_overlay {
                    let parameters: Array = [
                        ("id", Value::Int(uid)),
                        ("action", Value::from("edit")),
                        ("returnUrl", Value::from(self.list_url(None, None, &[])?)),
                    ]
                    .into_iter()
                    .collect();
                    permissions_button = Some(Action::Link(LinkButton {
                        icon: Some(self.icon("actions-document-history-open", IconSize::Small)?),
                        title: self.sl(&format!("{LIST}permissions"))?,
                        href: self.shell.uri("permissions_pages", &parameters)?,
                        ..Default::default()
                    }));
                }
                secondary.insert("perms", permissions_button);
            }
            let use_columns_for_defaults = schema
                .ctrl("useColumnsForDefaultValues")
                .is_some_and(Value::to_bool);
            if (schema.sort_by_field().is_some() || use_columns_for_defaults) && permissions_edit {
                let needed = if table == "pages" {
                    Permission::PAGE_NEW
                } else {
                    Permission::CONTENT_EDIT
                };
                if Self::granted(self.calc_perms, needed) {
                    let mut new_button = None;
                    if !is_l10n_overlay && self.show_new_record_link(table) {
                        let icon = self.icon(
                            if table == "pages" {
                                "actions-page-new"
                            } else {
                                "actions-plus"
                            },
                            IconSize::Small,
                        )?;
                        let mut title = self.sl(&format!("{LIST}new"))?;
                        if schema.sort_by_field().is_some() {
                            title = self.sl(&format!(
                                "{LIST}{}",
                                if table == "pages" {
                                    "newPage"
                                } else {
                                    "newRecord"
                                }
                            ))?;
                        }
                        if table == "pages" {
                            let configuration: Array = [(
                                "positionData",
                                Value::Array(
                                    [
                                        ("pageUid", Value::Int(uid)),
                                        ("insertPosition", Value::from("after")),
                                    ]
                                    .into_iter()
                                    .collect(),
                                ),
                            )]
                            .into_iter()
                            .collect();
                            new_button = Some(Action::Generic(
                                GenericButton {
                                    tag: "typo3-backend-new-page-wizard-button".into(),
                                    title: Some(title),
                                    attributes: Attributes::from([(
                                        "configuration",
                                        crate::shell::json(&Value::Array(configuration), 0),
                                    )]),
                                    ..Default::default()
                                }
                                .with_icon(icon),
                            ));
                        } else {
                            let mut new = Array::new();
                            new.insert(Key::Int(-uid), "new");
                            let parameters: Array = [
                                (
                                    "edit",
                                    Value::Array(
                                        [(table, Value::Array(new))].into_iter().collect(),
                                    ),
                                ),
                                ("module", Value::from(self.module_identifier())),
                                ("returnUrl", Value::from(self.list_url(None, None, &[])?)),
                            ]
                            .into_iter()
                            .collect();
                            new_button = Some(Action::Link(LinkButton {
                                icon: Some(icon),
                                title,
                                href: self.shell.uri("record_edit", &parameters)?,
                                ..Default::default()
                            }));
                        }
                    }
                    secondary.insert("new", new_button);
                }
            }
            if let Some(hidden_field) = schema.disabled_field().filter(|field| !field.is_empty())
                && (!schema
                    .field(&hidden_field)
                    .is_some_and(|field| field.supports_access_control())
                    || self.check("non_exclude_fields", &format!("{table}:{hidden_field}")))
            {
                let mut hide_button = None;
                if permissions_edit
                    && !self.is_record_current_backend_user(table, record)
                    && !self.is_synchronized(&schema, &hidden_field, record)
                {
                    let suffix = if table == "pages" { "Page" } else { "" };
                    let visible_title = self.sl(&format!("{LIST}hide{suffix}"))?;
                    let hidden_title = self.sl(&format!("{LIST}unHide{suffix}"))?;
                    let hidden = get(record, &hidden_field).is_some_and(Value::to_bool);
                    let (title, icon, status) = if hidden {
                        (hidden_title.clone(), "actions-edit-unhide", "hidden")
                    } else {
                        (visible_title.clone(), "actions-edit-hide", "visible")
                    };
                    hide_button = Some(Action::Generic(
                        GenericButton {
                            title: Some(title),
                            attributes: Attributes::from([
                                ("data-datahandler-action", "visibility".to_string()),
                                ("data-datahandler-status", status.to_string()),
                                ("data-datahandler-visible-label", visible_title),
                                ("data-datahandler-visible-value", "0".to_string()),
                                ("data-datahandler-hidden-label", hidden_title),
                                ("data-datahandler-hidden-value", "1".to_string()),
                            ]),
                            ..Default::default()
                        }
                        .with_icon(self.icon(icon, IconSize::Small)?),
                    ));
                }
                primary.insert("hide", hide_button);
            }
            if permissions_edit
                && schema.sort_by_field().is_some()
                && self.sort_field.is_empty()
                && self.search_levels == 0
            {
                let mut up = None;
                if !is_l10n_overlay && let Some(target) = self.current_table_prev.get(&uid).copied()
                {
                    up = Some(Action::Link(LinkButton {
                        icon: Some(self.icon("actions-move-up", IconSize::Small)?),
                        title: self.sl(&format!("{LIST}moveUp"))?,
                        href: self.move_url(table, uid, target)?,
                        ..Default::default()
                    }));
                }
                primary.insert("moveUp", up);
                let mut down = None;
                if !is_l10n_overlay
                    && let Some(target) = self
                        .current_table_next
                        .get(&uid)
                        .copied()
                        .filter(|target| *target != 0)
                {
                    down = Some(Action::Link(LinkButton {
                        icon: Some(self.icon("actions-move-down", IconSize::Small)?),
                        title: self.sl(&format!("{LIST}moveDown"))?,
                        href: self.move_url(table, uid, target)?,
                        ..Default::default()
                    }));
                }
                primary.insert("moveDown", down);
            }
            let mut delete_button = None;
            let disable_delete =
                crate::php::path(&user_ts_config, &["options.", "disableDelete.", table])
                    .or_else(|| crate::php::path(&user_ts_config, &["options.", "disableDelete"]))
                    .map(to_string)
                    .unwrap_or_default();
            let disable_delete = !disable_delete.trim().is_empty() && disable_delete.trim() != "0";
            if permissions_edit
                && !disable_delete
                && ((table == "pages" && Self::granted(local_calc_perms, Permission::PAGE_DELETE))
                    || (table != "pages"
                        && Self::granted(self.calc_perms, Permission::CONTENT_EDIT)))
                && !self.is_record_current_backend_user(table, record)
            {
                let mut info = typo3_backend_utility::record::get_record_title(
                    &self.utility,
                    table,
                    record,
                    false,
                    true,
                )?;
                if self.utility.shall_display_debug_information() {
                    info.push_str(&format!(" [{table}:{uid}]"));
                }
                let references = self.reference_count(table, uid)?;
                let mut message = String::new();
                if references != 0 {
                    message = sprintf(
                        &format!(
                            "\n{}",
                            self.sl(&format!("{CORE}labels.referencesToRecord"))?
                        ),
                        &[&references.to_string()],
                    );
                }
                let translations =
                    translation::record_translation_count(self.shell, &schema, record)?;
                if translations > 0 {
                    message.push_str(&format!(
                        "\n{}",
                        sprintf(
                            &self.sl(&format!("{CORE}labels.translationsOfRecord"))?,
                            &[&translations.to_string()]
                        )
                    ));
                }
                let warning = format!(
                    "{}{message}",
                    sprintf(&self.sl(&format!("{LIST}deleteWarning"))?, &[info.trim()])
                );
                let link_title = self.sl(&format!("{LIST}delete"))?;
                let mut delete = Array::new();
                delete.insert("delete", true);
                let mut uids = Array::new();
                uids.insert(Key::Int(uid), Value::Array(delete));
                let parameters: Array = [
                    (
                        "cmd",
                        Value::Array([(table, Value::Array(uids))].into_iter().collect()),
                    ),
                    ("redirect", Value::from(self.list_url(None, None, &[])?)),
                ]
                .into_iter()
                .collect();
                delete_button = Some(Action::Generic(
                    GenericButton {
                        title: Some(link_title.clone()),
                        classes: "t3js-modal-trigger".into(),
                        attributes: Attributes::from([
                            ("data-severity", "warning".to_string()),
                            ("aria-haspopup", "dialog".to_string()),
                            ("data-button-ok-text", link_title),
                            ("data-button-close-text", self.sl("LLL:EXT:core/Resources/Private/Language/locallang_common.xlf:cancel")?),
                            ("data-content", warning),
                            ("data-uri", self.shell.uri("tce_db", &parameters)?),
                            (
                                "data-title",
                                self.sl("LLL:EXT:backend/Resources/Private/Language/locallang_alt_doc.xlf:label.confirm.delete_record.title")?,
                            ),
                        ]),
                        ..Default::default()
                    }
                    .with_icon(self.icon("actions-edit-delete", IconSize::Small)?),
                ));
            }
            primary.insert("delete", delete_button);
            if permissions_edit && table == "pages" && self.search_levels == 0 {
                if Self::granted(self.calc_perms, Permission::PAGE_NEW) {
                    let mut left = None;
                    if !is_l10n_overlay {
                        left = Some(Action::Link(LinkButton {
                            icon: Some(self.icon("actions-move-left", IconSize::Small)?),
                            title: self.sl(&format!("{LIST}prevLevel"))?,
                            href: self.move_url(table, uid, -self.id)?,
                            ..Default::default()
                        }));
                    }
                    secondary.insert("moveLeft", left);
                }
                let mut right = None;
                if !is_l10n_overlay
                    && let Some(previous) = self
                        .current_table_prev_uid
                        .get(&uid)
                        .copied()
                        .filter(|p| *p != 0)
                {
                    let previous_page = typo3_backend_utility::record::get_record(
                        &self.utility,
                        "pages",
                        &Value::Int(previous),
                        "*",
                        "",
                        true,
                    )?
                    .unwrap_or_default();
                    let permissions = self.page_permissions_for_record("pages", &previous_page)?;
                    if Self::granted(permissions, Permission::PAGE_NEW) {
                        right = Some(Action::Link(LinkButton {
                            icon: Some(self.icon("actions-move-right", IconSize::Small)?),
                            title: self.sl(&format!("{LIST}nextLevel"))?,
                            href: self.move_url(table, uid, previous)?,
                            ..Default::default()
                        }));
                    }
                }
                secondary.insert("moveRight", right);
            }
        }
        let clipboard_actions = self.make_clip(table, record)?;
        if !clipboard_actions.is_empty() {
            secondary.insert("divider", Some(Action::Divider));
            for (identifier, action) in clipboard_actions {
                secondary.insert(identifier, action);
            }
        }
        let (primary, secondary) = self.modify_actions(table, record, primary, secondary)?;
        let empty_icon = self.icon("empty-empty", IconSize::Medium)?;
        let mut empty = GenericButton {
            tag: "span".into(),
            classes: "disabled".into(),
            attributes: Attributes::from([("aria-hidden", "true".to_string())]),
            ..Default::default()
        }
        .with_icon(empty_icon);
        let mut output = " <div class=\"btn-group\">".to_string();
        for (_, action) in primary {
            match action {
                Some(Action::Generic(mut button)) => {
                    button.medium = true;
                    output.push_str(&button.render()?);
                }
                Some(Action::Link(mut button)) => {
                    button.medium = true;
                    output.push_str(&button.render()?);
                }
                Some(Action::Divider) => output.push_str("<hr class=\"dropdown-divider\">"),
                None => {
                    empty.medium = true;
                    output.push_str(&empty.render()?);
                }
            }
        }
        output.push_str("</div>");
        let mut cells = String::new();
        for (_, action) in secondary {
            match action {
                None => {}
                Some(Action::Divider) => cells.push_str("<li><hr class=\"dropdown-divider\"></li>"),
                Some(Action::Generic(button)) => {
                    let mut item = DropDownItem::new(DropDownKind::Item);
                    item.tag = button.tag.clone();
                    let label = if button.label.is_empty() || button.label == "0" {
                        button.title.clone().unwrap_or_else(|| button.label.clone())
                    } else {
                        button.label.clone()
                    };
                    item.label = Some(label);
                    if let Some(icon) = button.icon.clone() {
                        item = item.with_icon(icon);
                    }
                    item.href = button.href.clone();
                    let mut attributes = Attributes::new();
                    for (name, value) in button.attributes.iter() {
                        attributes.set(name, value.clone());
                    }
                    attributes.set("class", button.classes.clone());
                    item.attributes = attributes;
                    cells.push_str(&format!("<li>{}</li>", item.render(&self.environment)?));
                }
                Some(Action::Link(button)) => {
                    let mut item =
                        DropDownItem::new(DropDownKind::Item).with_label(button.title.clone());
                    if let Some(icon) = button.icon.clone() {
                        item = item.with_icon(icon);
                    }
                    item.href = Some(button.href.clone());
                    let mut attributes = Attributes::new();
                    for (name, value) in button.attributes.iter() {
                        attributes.set(name, value.clone());
                    }
                    attributes.set("class", button.classes.clone());
                    attributes.set("role", "button");
                    item.attributes = attributes;
                    cells.push_str(&format!("<li>{}</li>", item.render(&self.environment)?));
                }
            }
        }
        if !cells.is_empty() {
            let icon = self.render_icon("actions-menu-alternative")?;
            let title = htmlspecialchars(&self.sl(&format!("{CORE}cm.more"))?);
            output.push_str(&format!(
                " <div class=\"btn-group dropdown\"><button type=\"button\" aria-haspopup=\"menu\" aria-label=\"{title}\" title=\"{title}\" popovertarget=\"actions-{table}_{uid}\" class=\"btn btn-default dropdown-toggle dropdown-toggle-no-chevron\">{icon}</button><ul id=\"actions-{table}_{uid}\" class=\"dropdown-menu\" popover>{cells}</ul></div>"
            ));
        } else {
            output.push_str(&format!(" <div>{}</div>", empty.render()?));
        }
        Ok(output)
    }

    /// The "view" action of a record (`PreviewUriBuilder::createForRecordPreview()`).
    fn view_action(&self, table: &str, record: &Array) -> Result<Option<Action>, Error> {
        let page_id = if table == "pages" {
            get_int(record, "uid")
        } else {
            get_int(&self.page_row, "uid")
        };
        if table != "pages" && table != "tt_content" {
            // isPreviewable(): other tables need TCEMAIN.preview.<table> in page TSconfig
            let page_ts_config =
                typo3_backend_utility::tsconfig::pages_ts_config(&self.utility, page_id.max(0))?;
            if crate::php::path(
                &page_ts_config,
                &["TCEMAIN.", "preview.", &format!("{table}.")],
            )
            .is_some()
            {
                return Err(Error::unsupported(
                    "record previews configured by TCEMAIN.preview",
                ));
            }
            return Ok(None);
        }
        let Some(attributes) =
            super::record_preview_attributes(self.shell, table, record, page_id)?
        else {
            return Ok(None);
        };
        let mut button_attributes = Attributes::new();
        for (name, value) in attributes {
            button_attributes.set(&format!("data-{name}"), value);
        }
        let icon = self.icon(
            if table == "pages" {
                "actions-view-page"
            } else {
                "actions-view"
            },
            IconSize::Medium,
        )?;
        Ok(Some(Action::Generic(
            GenericButton {
                title: Some(self.sl(&format!("{CORE}labels.showPage"))?),
                attributes: button_attributes,
                ..Default::default()
            }
            .with_icon(icon),
        )))
    }

    fn module_access(&self, module: &str) -> Result<bool, Error> {
        let user = self.shell.scope.user.borrow();
        let user = user.as_ref().expect("backend user");
        Ok(self
            .shell
            .modules()
            .access_granted(module, &self.shell.module_user(user)?))
    }

    fn move_url(&self, table: &str, uid: i64, target: i64) -> Result<String, Error> {
        let mut command = Array::new();
        command.insert("move", target);
        let mut uids = Array::new();
        uids.insert(Key::Int(uid), Value::Array(command));
        let parameters: Array = [
            ("redirect", Value::from(self.list_url(None, None, &[])?)),
            (
                "cmd",
                Value::Array([(table, Value::Array(uids))].into_iter().collect()),
            ),
        ]
        .into_iter()
        .collect();
        self.shell.uri("tce_db", &parameters)
    }

    /// `SynchronizedTranslationField::isSynchronized()`.
    fn is_synchronized(&self, schema: &TcaSchema, field: &str, record: &Array) -> bool {
        let Some(pointer) = schema.translation_origin_pointer_field() else {
            return false;
        };
        if get_int(record, &pointer) == 0 {
            return false;
        }
        let mode = schema
            .field(field)
            .and_then(|field| field.definition.get(&Key::from("l10n_mode")).map(to_string))
            .unwrap_or_default();
        let allow_language_synchronization = schema
            .field(field)
            .and_then(|field| field.config("behaviour").cloned())
            .is_some_and(|behaviour| match behaviour {
                Value::Array(behaviour) => behaviour
                    .get(&Key::from("allowLanguageSynchronization"))
                    .is_some_and(Value::to_bool),
                _ => false,
            });
        if mode == "exclude" {
            return true;
        }
        if !allow_language_synchronization {
            return false;
        }
        let state = get_string(record, "l10n_state");
        match crate::shell::json_decode(&state) {
            Some(Value::Array(state)) => {
                state.get(&Key::from(field)).map(to_string).as_deref() != Some("custom")
            }
            _ => true,
        }
    }

    /// `makeClip()`.
    fn make_clip(
        &mut self,
        table: &str,
        record: &Array,
    ) -> Result<Vec<(&'static str, Option<Action>)>, Error> {
        if !self.clipboard_functionality_enabled(table, Some(record))? {
            return Ok(Vec::new());
        }
        let uid = get_int(record, "uid");
        let editable = self.is_editable(table, "")?;
        let schema = self.schema(table)?;
        let mut actions: Vec<(&'static str, Option<Action>)> = Vec::new();
        let current = self
            .clip_obj
            .as_ref()
            .map(|clipboard| clipboard.current.clone())
            .unwrap_or_default();
        if current == "normal" {
            let selected = self
                .clip_obj
                .as_ref()
                .map(|clipboard| clipboard.is_selected(table, &uid.to_string()))
                .unwrap_or_default();
            let copy_title = self.sl(&format!(
                "{CORE}cm.{}",
                if selected == "copy" {
                    "copyrelease"
                } else {
                    "copy"
                }
            ))?;
            let copy_url = self.clip_obj.as_ref().expect("clipboard").sel_url_db(
                self.shell,
                table,
                uid,
                true,
                selected == "copy",
            )?;
            actions.push((
                "copy",
                Some(Action::Link(LinkButton {
                    icon: Some(self.icon(
                        if selected == "copy" {
                            "actions-edit-copy-release"
                        } else {
                            "actions-edit-copy"
                        },
                        IconSize::Small,
                    )?),
                    title: copy_title,
                    href: copy_url,
                    ..Default::default()
                })),
            ));
            let permissions_edit = if table == "pages" {
                Self::granted(
                    self.page_permissions_for_record(table, record)?,
                    Permission::PAGE_EDIT,
                )
            } else {
                Self::granted(self.calc_perms, Permission::CONTENT_EDIT)
                    && typo3_backend_utility::access::check_record_edit_access(
                        &self.utility,
                        table,
                        record,
                        false,
                        false,
                    )?
                    .is_allowed
            };
            if !editable
                || !self.overlay_edit_lock_permissions(table, Some(record), permissions_edit)?
            {
                actions.push(("cut", None));
            } else {
                let cut_title = self.sl(&format!(
                    "{CORE}cm.{}",
                    if selected == "cut" {
                        "cutrelease"
                    } else {
                        "cut"
                    }
                ))?;
                let cut_url = self.clip_obj.as_ref().expect("clipboard").sel_url_db(
                    self.shell,
                    table,
                    uid,
                    false,
                    selected == "cut",
                )?;
                actions.push((
                    "cut",
                    Some(Action::Link(LinkButton {
                        icon: Some(self.icon(
                            if selected == "cut" {
                                "actions-edit-cut-release"
                            } else {
                                "actions-edit-cut"
                            },
                            IconSize::Small,
                        )?),
                        title: cut_title,
                        href: cut_url,
                        ..Default::default()
                    })),
                ));
            }
        }
        let has_table_elements = self
            .clip_obj
            .as_ref()
            .is_some_and(|clipboard| !clipboard.el_from_table(table).is_empty());
        if editable
            && schema.sort_by_field().is_some()
            && has_table_elements
            && self.overlay_edit_lock_permissions(table, Some(record), true)?
        {
            actions.push(("divider", Some(Action::Divider)));
            let clipboard = self.clip_obj.as_ref().expect("clipboard");
            let url = clipboard.paste_url(self.shell, table, &(-uid).to_string(), true, None)?;
            let content = clipboard.confirm_msg_text(
                self.shell,
                table,
                Some(record),
                "after",
                crate::clipboard::CountMode::Current,
            )?;
            let title = self.sl(&format!("{LIST}clip_pasteAfter"))?;
            actions.push((
                "pasteAfter",
                Some(Action::Generic(
                    GenericButton {
                        title: Some(title),
                        classes: "t3js-modal-trigger".into(),
                        attributes: Attributes::from([
                            ("data-severity", "warning".to_string()),
                            ("aria-haspopup", "dialog".to_string()),
                            ("data-uri", url),
                            ("data-content", content),
                        ]),
                        ..Default::default()
                    }
                    .with_icon(self.icon("actions-document-paste-after", IconSize::Small)?),
                )),
            ));
        }
        let has_elements = self
            .clip_obj
            .as_ref()
            .is_some_and(|clipboard| !clipboard.el_from_table("").is_empty());
        if table == "pages" && editable && has_elements {
            let clipboard = self.clip_obj.as_ref().expect("clipboard");
            let url = clipboard.paste_url(self.shell, "", &uid.to_string(), true, None)?;
            let content = clipboard.confirm_msg_text(
                self.shell,
                table,
                Some(record),
                "into",
                crate::clipboard::CountMode::Current,
            )?;
            let title = self.sl(&format!("{LIST}clip_pasteInto"))?;
            actions.push((
                "pasteInto",
                Some(Action::Generic(
                    GenericButton {
                        title: Some(title),
                        classes: "t3js-modal-trigger".into(),
                        attributes: Attributes::from([
                            ("data-severity", "warning".to_string()),
                            ("aria-haspopup", "dialog".to_string()),
                            ("data-uri", url),
                            ("data-content", content),
                        ]),
                        ..Default::default()
                    }
                    .with_icon(self.icon("actions-document-paste-into", IconSize::Small)?),
                )),
            ));
        }
        Ok(actions)
    }

    /// `makeLocalizationPanel()`.
    fn make_localization_panel(
        &mut self,
        table: &str,
        record: &Array,
        translations: &[(i64, Array)],
    ) -> Result<String, Error> {
        let mut possible = self.possible_translations.clone();
        if table == "pages" {
            possible = self
                .languages_allowed_for_user
                .keys()
                .copied()
                .filter(|id| *id > 0)
                .collect();
        }
        let selected = self.selected_language_ids();
        let selected_without_default: Vec<i64> =
            selected.iter().copied().filter(|id| *id > 0).collect();
        if selected.len() == 1 && selected.contains(&0) {
            possible = Vec::new();
        } else if !selected_without_default.is_empty() {
            possible.retain(|id| selected_without_default.contains(id));
        }
        let page_id = if table == "pages" {
            get_int(record, "uid")
        } else {
            get_int(record, "pid")
        };
        let languages = self.system_languages(page_id)?;
        let mut out = String::new();
        for language in possible {
            if self.is_editable(table, "")?
                && !translations.iter().any(|(id, _)| *id == language)
                && self.user(|user| user.check_language_access(language))
            {
                if table == "tt_content"
                    && let Some(column) = record.get(&Key::from("colPos")).filter(|v| !v.is_null())
                {
                    let content_type = get_string(record, "CType");
                    if !super::is_content_type_allowed_in_column(
                        self.shell,
                        &content_type,
                        to_int(column),
                        get_int(record, "pid"),
                    )? {
                        continue;
                    }
                }
                let entry = languages.get(&language);
                let title =
                    htmlspecialchars(&entry.map(|entry| entry.title.clone()).unwrap_or_default());
                let flag = entry
                    .map(|entry| entry.flag_icon.clone())
                    .unwrap_or_default();
                let content = if !flag.is_empty() {
                    let icon = self.icon(&flag, IconSize::Small)?;
                    icon.set_title(Some(&title));
                    icon.render(None).map_err(fluid_error)?
                } else {
                    title
                };
                let fragment = format!(
                    "t3-table-{table}{}",
                    if table == "pages" && self.show_only_translated_records {
                        "_translated"
                    } else {
                        ""
                    }
                );
                out.push_str(&format!(
                    "<typo3-backend-localization-button class=\"btn btn-default\" record-type=\"{table}\" record-uid=\"{}\" target-language=\"{language}\" return-url=\"{}\">{content}</typo3-backend-localization-button>",
                    get_int(record, "uid"),
                    htmlspecialchars(&format!("{}#{fragment}", self.list_url(None, None, &[])?))
                ));
            }
        }
        Ok(out)
    }

    /// `recPath()`.
    fn rec_path(&mut self, pid: i64) -> Result<String, Error> {
        if let Some(path) = self.rec_path_cache.get(&pid) {
            return Ok(path.clone());
        }
        let path = typo3_backend_utility::record::get_record_path(
            &self.utility,
            pid,
            &self.perms_clause,
            20,
        )?;
        self.rec_path_cache.insert(pid, path.clone());
        Ok(path)
    }

    fn reference_count(&mut self, table: &str, uid: i64) -> Result<i64, Error> {
        let key = (table.to_string(), uid);
        if let Some(count) = self.reference_count.get(&key) {
            return Ok(*count);
        }
        let count = typo3_backend_utility::record::reference_count(&self.utility, table, uid)?;
        self.reference_count.insert(key, count);
        Ok(count)
    }

    /// `generateReferenceToolTip()`.
    fn reference_tooltip(&mut self, table: &str, uid: i64) -> Result<String, Error> {
        let count = self.reference_count(table, uid)?;
        if count == 0 {
            return Ok("<button type=\"button\" class=\"btn btn-default\" disabled><span style=\"display:inline-block;min-width:16px\">-</span></button>".into());
        }
        let show =
            self.sl("LLL:EXT:backend/Resources/Private/Language/locallang.xlf:show_references")?;
        Ok(format!(
            "<button type=\"button\" class=\"btn btn-default\" aria-haspopup=\"dialog\" {} title=\"{} ({count})\"><span style=\"display:inline-block;min-width:16px\">{count}<span class=\"visually-hidden\">{show}</span></span></button>",
            show_item_attributes(&format!("{table},{uid}")),
            htmlspecialchars(&show)
        ))
    }

    /// `languageFlag()`.
    fn language_flag(&mut self, table: &str, record: &Array) -> Result<String, Error> {
        let schema = self.schema(table)?;
        let mut page_id = get_int(record, "pid");
        let mut language = 0;
        if schema.is_language_aware() {
            let pointer = schema
                .translation_origin_pointer_field()
                .unwrap_or_default();
            if table == "pages" && record.get(&Key::from(pointer.as_str())).is_some() {
                let parent = get_int(record, &pointer);
                page_id = if parent != 0 {
                    parent
                } else {
                    get_int(record, "uid")
                };
            }
            let language_field = schema.language_field().unwrap_or_default();
            if record.get(&Key::from(language_field.as_str())).is_some() {
                language = get_int(record, &language_field);
            }
        }
        let languages = self.system_languages(page_id)?;
        let indent = if !self.show_only_translated_records && self.is_localized(&schema, record) {
            "<span class=\"indent indent-inline-block\" style=\"--indent-level: 1\"></span> "
        } else {
            ""
        };
        let mut title = htmlspecialchars(
            &languages
                .get(&language)
                .map(|entry| entry.title.clone())
                .unwrap_or_default(),
        );
        let mut flag = languages
            .get(&language)
            .map(|entry| entry.flag_icon.clone())
            .unwrap_or_default();
        let mut warning_icon = String::new();
        if self.is_record_in_orphaned_language(table, record)? {
            let warning = if languages.contains_key(&language) {
                self.sl("core.mod_web_list:orphanedLanguage.noPageTranslation")?
            } else {
                let warning = sprintf(
                    &self.sl("core.mod_web_list:orphanedLanguage")?,
                    &[&language.to_string()],
                );
                title = htmlspecialchars(&warning);
                flag = String::new();
                warning
            };
            let icon = self.icon("actions-exclamation-triangle", IconSize::Small)?;
            icon.set_title(Some(&warning));
            warning_icon = format!("{} ", icon.render(None).map_err(fluid_error)?);
        }
        if !flag.is_empty() {
            let icon = self.icon(&flag, IconSize::Small)?;
            icon.set_title(Some(&title));
            return Ok(format!(
                "{indent}{warning_icon}{} {title}",
                icon.render(None).map_err(fluid_error)?
            ));
        }
        Ok(if warning_icon.is_empty() {
            title
        } else {
            format!("{indent}{warning_icon}{title}")
        })
    }

    /// `isRecordInOrphanedLanguage()`.
    fn is_record_in_orphaned_language(&self, table: &str, record: &Array) -> Result<bool, Error> {
        let schema = self.schema(table)?;
        if self.orphaned_language_ids.is_empty() || !schema.is_language_aware() {
            return Ok(false);
        }
        if if table == "pages" {
            !self.show_only_translated_records
        } else {
            get_int(record, "pid") != self.id
        } {
            return Ok(false);
        }
        let language_field = schema.language_field().unwrap_or_default();
        Ok(self
            .orphaned_language_ids
            .contains(&get_int(record, &language_field)))
    }

    /// `isLocalized()` of a `Record`.
    fn is_localized(&self, schema: &TcaSchema, record: &Array) -> bool {
        let Some(language_field) = schema.language_field() else {
            return false;
        };
        let pointer = schema
            .translation_origin_pointer_field()
            .unwrap_or_default();
        get_int(record, &language_field) > 0 && get_int(record, &pointer) > 0
    }

    /// `renderCheckboxActions()`.
    fn render_checkbox_actions(&self) -> Result<String, Error> {
        let item = |action: &str, label: &str, icon: &str| -> Result<String, Error> {
            let label = htmlspecialchars(&self.sl(&format!("{CORE}{label}"))?);
            Ok(format!(
                "\n            <li>\n                <button type=\"button\" class=\"dropdown-item\" disabled data-multi-record-selection-check-action=\"{action}\" title=\"{label}\">\n                    {}\n                    {label}\n                </button>\n            </li>",
                self.render_icon(icon)?
            ))
        };
        let items = [
            item(
                "check-all",
                "labels.checkAll",
                "actions-selection-elements-all",
            )?,
            item(
                "check-none",
                "labels.uncheckAll",
                "actions-selection-elements-none",
            )?,
            item(
                "toggle",
                "labels.toggleSelection",
                "actions-selection-elements-invert",
            )?,
        ];
        Ok(format!(
            "\n            <div class=\"dropdown\">\n                <button type=\"button\" class=\"dropdown-toggle dropdown-toggle-link t3js-multi-record-selection-check-actions-toggle\" data-bs-toggle=\"dropdown\" data-bs-boundary=\"window\" aria-expanded=\"false\" aria-label=\"{}\">\n                    {}\n                </button>\n                <ul class=\"dropdown-menu t3js-multi-record-selection-check-actions\">\n                    {}\n                </ul>\n            </div>",
            htmlspecialchars(&self.sl(&format!("{CORE}labels.openSelectionOptions"))?),
            self.render_icon("actions-selection")?,
            items.join("\n")
        ))
    }

    /// `renderMultiRecordSelectionActions()`.
    fn render_multi_record_selection_actions(
        &self,
        table: &str,
        _current_ids: &[i64],
    ) -> Result<String, Error> {
        let schema = self.schema(table)?;
        let user_ts_config = self.utility.user_ts_config()?;
        let add_clipboard_actions =
            self.show_clipboard_actions && self.clipboard_functionality_enabled(table, None)?;
        let permission = if table == "pages" {
            Permission::PAGE_EDIT
        } else {
            Permission::CONTENT_EDIT
        };
        let edit_permission = Self::granted(self.calc_perms, permission)
            && self.overlay_edit_lock_permissions(table, None, true)?;
        let mut actions: Vec<(&str, String)> = Vec::new();
        if edit_permission && self.is_editable(table, "")? {
            let return_url = self.list_url(None, None, &[])?;
            let configuration: Array = [
                ("idField", Value::from("uid")),
                ("tableName", Value::from(table)),
                ("returnUrl", Value::from(return_url.as_str())),
            ]
            .into_iter()
            .collect();
            let mut columns_configuration = configuration.clone();
            columns_configuration.insert(
                "columnsOnly",
                Value::Array(
                    self.columns_to_render(table, false)?
                        .into_iter()
                        .map(Value::from)
                        .collect(),
                ),
            );
            let edit = htmlspecialchars(&self.sl(&format!("{CORE}cm.edit"))?);
            let edit_columns = htmlspecialchars(&self.sl(&format!("{CORE}cm.editColumns"))?);
            let icon = self.render_icon("actions-document-open")?;
            actions.push((
                "edit",
                format!(
                    "\n                <div class=\"btn-group\">\n                    <button\n                        type=\"button\"\n                        title=\"{edit}\"\n                        class=\"btn btn-sm btn-default\"\n                        data-multi-record-selection-action=\"edit\"\n                        data-multi-record-selection-action-config=\"{}\"\n                    >\n                        {icon}\n                        {edit}\n                    </button>\n                    <button\n                        type=\"button\"\n                        title=\"{edit_columns}\"\n                        class=\"btn btn-sm btn-default\"\n                        data-multi-record-selection-action=\"edit\"\n                        data-multi-record-selection-action-config=\"{}\"\n                    >\n                        {icon}\n                        {edit_columns}\n                    </button>\n                </div>",
                    htmlspecialchars(&crate::shell::json_for_html_attribute(&Value::Array(configuration))),
                    htmlspecialchars(&crate::shell::json_for_html_attribute(&Value::Array(columns_configuration))),
                ),
            ));
            let disable_delete =
                crate::php::path(&user_ts_config, &["options.", "disableDelete.", table])
                    .or_else(|| crate::php::path(&user_ts_config, &["options.", "disableDelete"]))
                    .map(to_string)
                    .unwrap_or_default();
            if disable_delete.trim().is_empty() || disable_delete.trim() == "0" {
                let configuration: Array = [
                    ("idField", Value::from("uid")),
                    ("tableName", Value::from(table)),
                    ("ok", Value::from(self.sl(&format!("{LIST}button.delete"))?)),
                    (
                        "cancel",
                        Value::from(self.sl(&format!("{LIST}button.cancel"))?),
                    ),
                    (
                        "title",
                        Value::from(self.sl(&format!("{LIST}clip_deleteMarked"))?),
                    ),
                    (
                        "content",
                        Value::from(sprintf(
                            &self.sl(&format!("{LIST}clip_deleteMarkedWarning"))?,
                            &[&self.sl(&schema.title())?],
                        )),
                    ),
                ]
                .into_iter()
                .collect();
                let delete = htmlspecialchars(&self.sl(&format!("{CORE}cm.delete"))?);
                actions.push((
                    "delete",
                    format!(
                        "\n                    <button\n                        type=\"button\"\n                        title=\"{delete}\"\n                        class=\"btn btn-sm btn-default\"\n                        data-multi-record-selection-action=\"delete\"\n                        data-multi-record-selection-action-config=\"{}\"\n                        aria-haspopup=\"dialog\"\n                    >\n                        {}\n                        {delete}\n                    </button>",
                        htmlspecialchars(&crate::shell::json_for_html_attribute(&Value::Array(configuration))),
                        self.render_icon("actions-edit-delete")?
                    ),
                ));
            }
        }
        let clipboard_enabled = get_string(&self.mod_ts_config, "enableClipBoard") != "deactivated";
        if add_clipboard_actions
            && clipboard_enabled
            && self
                .clip_obj
                .as_ref()
                .is_some_and(|clipboard| clipboard.current != "normal")
        {
            let marked_button = |action: &str, label: &str, icon: String| -> String {
                let label = htmlspecialchars(label);
                format!(
                    "\n                <button type=\"button\"\n                    class=\"btn btn-sm btn-default\"\n                    title=\"{label}\"\n                    data-multi-record-selection-action=\"{action}\"\n                >\n                    {icon}\n                    {label}\n                </button>"
                )
            };
            let copy_marked = marked_button(
                "copyMarked",
                &self.sl(&format!("{CORE}cm.transferToClipboard"))?,
                self.render_icon("actions-edit-copy")?,
            );
            let remove_marked = marked_button(
                "removeMarked",
                &self.sl(&format!("{CORE}cm.removeFromClipboard"))?,
                self.render_icon("actions-minus")?,
            );
            match actions.iter().position(|(name, _)| *name == "edit") {
                // upstream adds only "copy marked" when there is no "edit" action
                None => actions.insert(0, ("copyMarked", copy_marked)),
                Some(position) => {
                    actions.insert(position + 1, ("copyMarked", copy_marked));
                    actions.insert(position + 2, ("removeMarked", remove_marked));
                }
            }
        }
        let events = &self.shell.scope.instance.events;
        let event = events.dispatch(|| ModifyRecordListTableActionsEvent {
            table: table.to_string(),
            actions: actions.iter().map(|(name, _)| name.to_string()).collect(),
        })?;
        if let Some(event) = event {
            actions.retain(|(name, _)| event.actions.iter().any(|action| action == name));
        }
        if actions.is_empty() {
            return Ok(format!(
                "\n                <span class=\"badge badge-info\">\n                    {}\n                </span>\n                ",
                htmlspecialchars(&self.sl(&format!("{CORE}labels.noActionAvailable"))?)
            ));
        }
        Ok(actions
            .into_iter()
            .map(|(_, html)| html)
            .collect::<Vec<_>>()
            .join("\n"))
    }

    fn has_listeners<E: typo3_core::CoreEvent>(&self) -> bool {
        self.shell.scope.instance.events.has_listeners(E::CLASS)
    }

    /// The actions of a record after the listeners.
    fn modify_actions(
        &self,
        table: &str,
        record: &Array,
        primary: CoreActions,
        secondary: CoreActions,
    ) -> Result<(ListedActions, ListedActions), Error> {
        let core = |actions: CoreActions| -> ListedActions {
            let actions = actions.into_iter();
            actions
                .map(|(name, action)| (name.into(), action))
                .collect()
        };
        if !self.has_listeners::<ModifyRecordListRecordActionsEvent>() {
            return Ok((core(primary), core(secondary)));
        }
        let of_core = |actions: &CoreActions| -> RecordActions {
            let identifiers = actions.keys().map(ToString::to_string);
            identifiers.map(|name| (name, RecordAction::Core)).collect()
        };
        let list_url = self.list_url(None, None, &[])?;
        let events = &self.shell.scope.instance.events;
        let event = events.dispatch(|| ModifyRecordListRecordActionsEvent {
            table: table.to_string(),
            record: record.clone(),
            primary: of_core(&primary),
            secondary: of_core(&secondary),
            list_url,
            uris: BackendUris(self.shell.uri.clone()),
        })?;
        let Some(event) = event else {
            return Ok((core(primary), core(secondary)));
        };
        let modify = |mut actions: CoreActions, modified: RecordActions| {
            let mut result = ListedActions::new();
            for (identifier, action) in modified {
                let action = match action {
                    RecordAction::Core => actions.shift_remove(identifier.as_str()).flatten(),
                    RecordAction::Link { icon, title, href } => Some(Action::Link(LinkButton {
                        icon: Some(self.icon(&icon, IconSize::Small)?),
                        title: self.sl(&title)?,
                        href,
                        ..Default::default()
                    })),
                };
                result.push((identifier, action));
            }
            Ok::<_, Error>(result)
        };
        Ok((
            modify(primary, event.primary)?,
            modify(secondary, event.secondary)?,
        ))
    }

    /// `getFieldLabel()`.
    fn field_label(&self, schema: &TcaSchema, field: &str) -> Result<String, Error> {
        let table = schema.name();
        if let Some(definition) = schema
            .field(field)
            .filter(|definition| !definition.label.is_empty())
        {
            let page_ts_config =
                typo3_backend_utility::tsconfig::pages_ts_config(&self.utility, self.id)?;
            let field_config = match crate::php::path(
                &page_ts_config,
                &["TCEFORM.", &format!("{table}."), &format!("{field}.")],
            ) {
                Some(Value::Array(config)) => config.clone(),
                _ => Array::new(),
            };
            let input = field_config
                .get(&Key::from("label."))
                .cloned()
                .unwrap_or(Value::Array(Array::new()));
            let fallback = field_config
                .get(&Key::from("label"))
                .map(to_string)
                .unwrap_or_else(|| definition.label.clone());
            let label = self
                .shell
                .language()
                .translate_label(&input, &fallback)
                .map_err(crate::controller::localization_error)?;
            return Ok(htmlspecialchars(label.trim().trim_end_matches(':')));
        }
        let special = self.sl(&format!("{CORE}labels.{field}"))?;
        if !special.is_empty() {
            return Ok(htmlspecialchars(&special));
        }
        Ok(format!(
            "[{}]",
            htmlspecialchars(field).trim().trim_end_matches(':')
        ))
    }
}

/// `PageTreeRepository::getFlattenedPages()`: the pages and their subpages down to a depth.
pub(crate) fn flattened_pages(
    shell: &Shell<'_, '_>,
    pages: &[i64],
    depth: i64,
    perms_clause: &str,
) -> Result<Vec<i64>, Error> {
    let fetch = |field: &str, pages: &[i64]| -> Result<Vec<i64>, Error> {
        let restrictions = translation::live_restrictions(shell);
        let mut query = shell.scope.database.query_builder(restrictions);
        let placeholders = query.create_named_parameter_array(pages.to_vec());
        let expr = query.expr();
        let conditions = [
            expr.eq("sys_language_uid", 0),
            typo3_backend_utility::record::strip_logical_operator_prefix(perms_clause),
            expr.in_list(field, &placeholders),
        ];
        query.select(&["uid"]).from("pages", None);
        for condition in conditions {
            if !condition.is_empty() {
                query.and_where(condition);
            }
        }
        query
            .order_by("sorting", Order::Asc)
            .order_by("uid", Order::Asc);
        let rows = query
            .fetch_all()
            .map_err(typo3_authentication::database::database_error)?;
        let uid = |row: &typo3_database::Row| row.get("uid").map_or(0, |uid| uid.as_int());
        Ok(rows.iter().map(uid).collect())
    };
    let mut result = fetch("uid", pages)?;
    let mut parents = pages.to_vec();
    for _ in 0..depth {
        if parents.is_empty() {
            break;
        }
        parents = fetch("pid", &parents)?;
        result.extend_from_slice(&parents);
    }
    Ok(result)
}

/// `LabelCapability::getLabelFieldNamesOfAllRecordTypes()`.
pub(crate) fn label_fields_of_all_types(schema: &TcaSchema) -> Vec<String> {
    let mut fields = schema.all_label_field_names();
    if let Some(Value::Array(types)) = schema.definition().get(&Key::from("types")) {
        for (record_type, _) in types.iter() {
            if let Some(sub) = schema.sub_schema(&key_string(record_type)) {
                for name in sub.all_label_field_names() {
                    if !fields.contains(&name) {
                        fields.push(name);
                    }
                }
            }
        }
    }
    fields
}

/// `TcaSchema` fields the search matches (`isSearchable()`).
pub(crate) fn is_searchable(field: &typo3_backend_utility::Field) -> bool {
    let searchable = || field.config("searchable").is_none_or(Value::to_bool);
    match field.kind().as_str() {
        "input" | "text" | "json" | "flex" | "email" | "link" | "color" | "slug" | "uuid" => {
            searchable()
        }
        "datetime" => {
            !matches!(
                field.config("dbType").map(to_string).as_deref(),
                Some("date" | "datetime" | "time")
            ) && searchable()
        }
        "number" => field.config("format").map(to_string).as_deref() == Some("integer"),
        _ => false,
    }
}

/// `SearchableSchemaFieldsCollector::getSchemaFieldSubSchemaTypes()`: the type field, and the types
/// of the fields that not every type shows.
pub(crate) fn types_of_fields(schema: &TcaSchema) -> (String, IndexMap<String, Vec<String>>) {
    let mut field_types: IndexMap<String, Vec<String>> = IndexMap::new();
    if !schema.supports_sub_schema() || schema.type_is_foreign_pointer() {
        return (String::new(), field_types);
    }
    let mut count = 0;
    if let Some(Value::Array(types)) = schema.definition().get(&Key::from("types")) {
        for (record_type, _) in types.iter() {
            count += 1;
            let record_type = key_string(record_type);
            if let Some(sub) = schema.sub_schema(&record_type) {
                for field in sub.fields() {
                    field_types
                        .entry(field.name.clone())
                        .or_default()
                        .push(record_type.clone());
                }
            }
        }
    }
    field_types.retain(|_, types| types.len() < count);
    (schema.type_field().unwrap_or_default(), field_types)
}

/// `QueryHelper::parseOrderBy()`.
fn parse_order_by(input: &str) -> Vec<(String, Order)> {
    let input = input.trim();
    let input = input
        .strip_prefix("ORDER BY ")
        .or_else(|| input.strip_prefix("order by "))
        .unwrap_or(input);
    trim_explode(",", input, true)
        .into_iter()
        .map(|part| {
            let mut words = part.split_whitespace();
            let field = words.next().unwrap_or_default().to_string();
            let order = match words.next().map(str::to_ascii_uppercase).as_deref() {
                Some("DESC") => Order::Desc,
                _ => Order::Asc,
            };
            (field, order)
        })
        .collect()
}

/// `createShowItemTagAttributes()`.
fn show_item_attributes(arguments: &str) -> String {
    typo3_backend_utility::php::implode_attributes(&[
        (
            "data-dispatch-action".to_string(),
            "TYPO3.InfoWindow.showItem".to_string(),
        ),
        ("data-dispatch-args-list".to_string(), arguments.to_string()),
    ])
}

/// `linkUrlMail()`.
fn link_url_mail(code: &str, test: &str) -> String {
    let scheme = test
        .split_once(':')
        .map(|(scheme, _)| scheme.to_ascii_lowercase());
    if matches!(scheme.as_deref(), Some("http" | "https" | "ftp")) && test.contains("://") {
        return format!(
            "<a href=\"{}\" target=\"_blank\">{code}</a>",
            htmlspecialchars(test)
        );
    }
    if is_valid_email(test) {
        return format!(
            "<a href=\"mailto:{}\" target=\"_blank\">{code}</a>",
            htmlspecialchars(test)
        );
    }
    code.to_string()
}

/// A rough `GeneralUtility::validEmail()`.
fn is_valid_email(text: &str) -> bool {
    let Some((local, domain)) = text.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && domain.contains('.')
        && !text.contains(char::is_whitespace)
        && !domain.starts_with('.')
        && !domain.ends_with('.')
}
