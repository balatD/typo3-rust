//! `PageLayoutContext` with its `DrawingConfiguration`, and `ContentFetcher` (the content
//! records of a page by language and column, and the translation data of a language).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use indexmap::IndexMap;
use typo3_backend_utility::php::{get, get_int, get_string, int_explode};
use typo3_database::{Restriction, Restrictions};
use typo3_fluid_typo3::messaging::{FlashMessage, Severity};
use typo3_php::{Array, Key, Value};

use super::backend_layout::{BackendLayout, BackendLayoutCache};
use super::{Controller, PageViewMode};
use crate::Error;
use crate::event::ModifyDatabaseQueryForContentEvent;
use crate::page_context::{Language, PageContext};
use crate::php::{to_int, to_string};

/// `DrawingConfiguration`.
#[derive(Debug, Clone)]
pub(crate) struct DrawingConfiguration {
    pub selected_language_ids: Vec<i64>,
    pub allow_inconsistent_language_handling: bool,
    pub show_hidden: bool,
    /// `getActiveColumns()` with the keys `array_intersect()` keeps.
    pub active_columns: Array,
    pub hide_restricted_columns: bool,
    pub view_mode: PageViewMode,
}

impl DrawingConfiguration {
    /// `DrawingConfiguration::create()`.
    pub fn create(layout: &BackendLayout, page_ts_config: &Array, view_mode: PageViewMode) -> Self {
        let web_layout = match crate::php::path(page_ts_config, &["mod", "web_layout"]) {
            Some(Value::Array(config)) => config.clone(),
            _ => Array::new(),
        };
        let shared = match crate::php::path(page_ts_config, &["mod", "SHARED"]) {
            Some(Value::Array(config)) => config.clone(),
            _ => Array::new(),
        };
        let mut available = Array::new();
        let mut seen: Vec<String> = Vec::new();
        for (index, value) in layout.column_position_numbers().into_iter().enumerate() {
            let text = to_string(&value);
            if !seen.contains(&text) {
                seen.push(text);
                available.insert(Key::Int(index as i64), value);
            }
        }
        let mut allowed: Vec<String> = Vec::new();
        for value in int_explode(&get_string(&shared, "colPos_list"), true) {
            if !allowed.contains(&value.to_string()) {
                allowed.push(value.to_string());
            }
        }
        let active_columns = if allowed.is_empty() {
            available
        } else {
            available
                .iter()
                .filter(|(_, value)| allowed.contains(&to_string(value)))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect()
        };
        Self {
            selected_language_ids: vec![0],
            allow_inconsistent_language_handling: get(
                &web_layout,
                "allowInconsistentLanguageHandling",
            )
            .is_some_and(Value::to_bool),
            show_hidden: true,
            active_columns,
            hide_restricted_columns: get(&web_layout, "hideRestrictedCols")
                .is_some_and(Value::to_bool),
            view_mode,
        }
    }

    /// `isLanguageComparisonMode()`.
    pub fn is_language_comparison_mode(&self) -> bool {
        self.view_mode == PageViewMode::LanguageComparisonView
    }

    /// `getPrimaryLanguageId()`: the first selected language.
    pub fn primary_language_id(&self) -> i64 {
        self.selected_language_ids.first().copied().unwrap_or(0)
    }

    /// Whether `in_array($columnNumber, $activeColumns)` holds.
    pub fn is_active_column(&self, column: i64) -> bool {
        self.active_columns
            .values()
            .any(|value| to_int(value) == column && is_numeric_or_int(value))
    }

    pub fn to_fluid(&self) -> Value {
        Value::Array(
            [
                (
                    "languageComparisonMode",
                    Value::Bool(self.is_language_comparison_mode()),
                ),
                ("showHidden", Value::Bool(self.show_hidden)),
                ("activeColumns", Value::Array(self.active_columns.clone())),
            ]
            .into_iter()
            .collect(),
        )
    }
}

fn is_numeric_or_int(value: &Value) -> bool {
    match value {
        Value::Int(_) => true,
        Value::String(s) => typo3_php::php::is_numeric(s).is_some(),
        _ => true,
    }
}

/// Content records by language and colPos.
type RecordsByLanguage = IndexMap<i64, IndexMap<i64, Vec<Array>>>;

/// The request-scoped caches the contexts of one page layout share: `cache.runtime` of
/// `ContentFetcher` and `BackendLayoutView` and the `RecordIdentityMap`.
#[derive(Default)]
pub(crate) struct Runtime {
    /// `ContentFetcher_fetchedContentRecords`: language => colPos => records.
    fetched: RefCell<Option<RecordsByLanguage>>,
    /// `ContentFetcher_TranslationInfo_<language>`.
    translation_info: RefCell<HashMap<i64, Array>>,
    /// `RecordIdentityMap`: the records created by the record factory.
    pub identity_map: RefCell<Vec<(String, i64)>>,
    pub layouts: BackendLayoutCache,
}

impl Runtime {
    /// `RecordIdentityMap::hasIdentifier()`.
    pub fn has_identifier(&self, table: &str, uid: i64) -> bool {
        self.identity_map
            .borrow()
            .iter()
            .any(|(t, u)| t == table && *u == uid)
    }

    /// Adds a created record to the identity map.
    pub fn add_identifier(&self, table: &str, uid: i64) {
        if !self.has_identifier(table, uid) {
            self.identity_map
                .borrow_mut()
                .push((table.to_string(), uid));
        }
    }
}

/// `PageLayoutContext`.
#[derive(Clone)]
pub(crate) struct PageLayoutContext {
    pub page_context: Rc<PageContext>,
    pub backend_layout: Rc<BackendLayout>,
    pub drawing: DrawingConfiguration,
    /// `getSiteLanguages()`: the available languages including "all languages".
    pub site_languages: IndexMap<i64, Language>,
    pub site_language: Language,
    pub localized_page_record: Option<Array>,
    pub return_url: String,
    pub runtime: Rc<Runtime>,
}

impl PageLayoutContext {
    pub fn page_id(&self) -> i64 {
        self.page_context.page_id
    }

    /// `getPageRecord()`.
    pub fn page_record(&self) -> Array {
        self.page_context.page_record.clone().unwrap_or_default()
    }

    /// `cloneForLanguage()`.
    pub fn clone_for_language(
        &self,
        controller: &Controller<'_, '_, '_>,
        language: &Language,
    ) -> Result<Self, Error> {
        let mut copy = self.clone();
        copy.site_language = language.clone();
        if language.language_id > 0 {
            let translations =
                page_translations(controller, self.page_id(), &[language.language_id])?;
            if let Some(record) = translations.into_values().next() {
                copy.localized_page_record = (!record.is_empty()).then_some(record);
            }
        }
        Ok(copy)
    }

    /// `getSiteLanguage($languageId)`.
    pub fn site_language_by_id(&self, language_id: i64) -> Result<Language, Error> {
        if language_id == -1 {
            return self
                .site_languages
                .get(&-1)
                .cloned()
                .ok_or_else(|| Error::engine("Undefined array key -1"));
        }
        self.page_context.site.language(language_id).ok_or_else(|| {
            Error::exception(
                "InvalidArgumentException",
                1522960188,
                format!(
                    "Language {language_id} does not exist on site {}.",
                    self.page_context.site.identifier()
                ),
            )
        })
    }

    /// `getLanguagesToShow()`.
    pub fn languages_to_show(&self) -> Vec<Language> {
        let selected = &self.drawing.selected_language_ids;
        let default = self
            .page_context
            .site
            .language(0)
            .unwrap_or_else(|| self.site_language.clone());
        if selected.len() > 1 || (selected.len() == 1 && selected[0] > 0) {
            let mut languages = vec![default];
            for id in selected {
                if *id > 0
                    && let Some(language) = self.page_context.site.language(*id)
                {
                    languages.push(language);
                }
            }
            return languages;
        }
        vec![default]
    }

    /// `getLocalizedPageTitle()`.
    pub fn localized_page_title(&self) -> String {
        if let Some(record) = &self.localized_page_record
            && let Some(title) = get(record, "title")
        {
            return to_string(title);
        }
        get_string(&self.page_record(), "title")
    }

    /// `getAllowNewContent()`.
    pub fn allow_new_content(&self, controller: &Controller<'_, '_, '_>) -> Result<bool, Error> {
        Ok(self.drawing.allow_inconsistent_language_handling
            || self.language_mode_identifier(controller)? != "connected")
    }

    /// `getLanguageModeIdentifier()`.
    pub fn language_mode_identifier(
        &self,
        controller: &Controller<'_, '_, '_>,
    ) -> Result<String, Error> {
        let language = self.site_language.language_id;
        let records = flat_content_records(controller, self, language)?;
        let data = translation_data(controller, self, &records, language)?;
        Ok(get_string(&data, "mode"))
    }

    /// `getLanguageMode()`.
    pub fn language_mode(&self, controller: &Controller<'_, '_, '_>) -> Result<String, Error> {
        let layout = "LLL:EXT:backend/Resources/Private/Language/locallang_layout.xlf:";
        Ok(match self.language_mode_identifier(controller)?.as_str() {
            "mixed" => controller.shell.sl(&format!("{layout}languageModeMixed"))?,
            "connected" => controller
                .shell
                .sl(&format!("{layout}languageModeConnected"))?,
            "free" => controller.shell.sl(&format!("{layout}languageModeFree"))?,
            _ => String::new(),
        })
    }

    /// `getLanguageModeLabelClass()`.
    pub fn language_mode_label_class(
        &self,
        controller: &Controller<'_, '_, '_>,
    ) -> Result<String, Error> {
        let language = self.site_language.language_id;
        let records = flat_content_records(controller, self, language)?;
        let data = translation_data(controller, self, &records, language)?;
        Ok(if get_string(&data, "mode") == "mixed" {
            "danger"
        } else {
            "info"
        }
        .to_string())
    }

    /// `hasMultiLanguages()`.
    pub fn has_multi_languages(&self) -> bool {
        self.languages_to_show().len() > 1
    }

    /// The context as the templates read it.
    pub fn to_fluid(&self, controller: &Controller<'_, '_, '_>) -> Result<Value, Error> {
        let page_context: Array = [("pageRecord", Value::Array(self.page_record()))]
            .into_iter()
            .collect();
        let layout: Array = [
            (
                "identifier",
                Value::from(self.backend_layout.identifier.as_str()),
            ),
            (
                "identifierCleaned",
                Value::from(self.backend_layout.identifier_cleaned()),
            ),
            ("title", Value::from(self.backend_layout.title.as_str())),
        ]
        .into_iter()
        .collect();
        Ok(Value::Array(
            [
                ("pageId", Value::Int(self.page_id())),
                ("pageContext", Value::Array(page_context)),
                ("returnUrl", Value::from(self.return_url.as_str())),
                ("drawingConfiguration", self.drawing.to_fluid()),
                ("backendLayout", Value::Array(layout)),
                ("multiLanguages", Value::Bool(self.has_multi_languages())),
                ("siteLanguage", Value::Array(self.site_language.to_array())),
                (
                    "localizedPageTitle",
                    Value::from(self.localized_page_title()),
                ),
                ("languageMode", Value::from(self.language_mode(controller)?)),
                (
                    "languageModeLabelClass",
                    Value::from(self.language_mode_label_class(controller)?),
                ),
                (
                    "allowNewContent",
                    Value::Bool(self.allow_new_content(controller)?),
                ),
            ]
            .into_iter()
            .collect(),
        ))
    }
}

/// `LocalizationRepository::getPageTranslations($pageUid, $languages, $workspace)`.
pub(crate) fn page_translations(
    controller: &Controller<'_, '_, '_>,
    page_id: i64,
    languages: &[i64],
) -> Result<IndexMap<i64, Array>, Error> {
    if page_id == 0 {
        return Ok(IndexMap::new());
    }
    let scope = controller.shell.scope;
    let workspace = scope
        .user
        .borrow()
        .as_ref()
        .map_or(0, |user| user.workspace.max(0));
    let mut restrictions = Restrictions::default();
    restrictions.add(Restriction::Deleted);
    restrictions.add(Restriction::Workspace {
        workspace_id: workspace,
        include_all_versioned_records: false,
    });
    let mut query = scope.database.query_builder(restrictions);
    let parameter = query.create_named_parameter(page_id);
    let condition = query.expr().eq("l10n_parent", &parameter);
    query
        .select(&["*"])
        .from("pages", None)
        .and_where(condition);
    if !languages.is_empty() {
        let values: Vec<String> = languages.iter().map(i64::to_string).collect();
        let condition = query.expr().in_list("sys_language_uid", &values);
        query.and_where(condition);
    }
    let mut records = IndexMap::new();
    for row in query
        .fetch_all()
        .map_err(typo3_authentication::database::database_error)?
    {
        let row = typo3_authentication::row_to_array(&row);
        if get_int(&row, "t3ver_state") == 2 {
            continue;
        }
        records.insert(get_int(&row, "sys_language_uid"), row);
    }
    Ok(records)
}

/// `ContentFetcher::getQueryBuilder()` and `getResult()`: the content of the page.
fn fetch_records(controller: &Controller<'_, '_, '_>, page_id: i64) -> Result<Vec<Array>, Error> {
    let scope = controller.shell.scope;
    let workspace = scope
        .user
        .borrow()
        .as_ref()
        .map_or(0, |user| user.workspace.max(0));
    let mut restrictions = Restrictions::default();
    restrictions.add(Restriction::Deleted);
    restrictions.add(Restriction::Workspace {
        workspace_id: workspace,
        include_all_versioned_records: false,
    });
    let mut query = scope.database.query_builder(restrictions);
    let parameter = query.create_named_parameter(page_id);
    let condition = query.expr().eq("tt_content.pid", &parameter);
    query
        .select(&["*"])
        .from("tt_content", None)
        .and_where(condition);
    let utility = controller.shell.utility();
    let schema = utility.schema("tt_content").expect("tt_content schema");
    let sort_by = schema
        .sort_by_field()
        .or_else(|| schema.default_sorting())
        .unwrap_or_default();
    for (field, order) in parse_order_by(&sort_by) {
        query.order_by(&field, order);
    }
    let events = &scope.instance.events;
    let event = events.dispatch(|| ModifyDatabaseQueryForContentEvent {
        table: "tt_content".into(),
        page_id,
        conditions: Vec::new(),
    })?;
    for condition in event.into_iter().flat_map(|event| event.conditions) {
        query.and_where(condition);
    }
    let mut records = Vec::new();
    for row in query
        .fetch_all()
        .map_err(typo3_authentication::database::database_error)?
    {
        let row = typo3_authentication::row_to_array(&row);
        if get_int(&row, "t3ver_state") != 2 {
            records.push(row);
        }
    }
    Ok(records)
}

/// `QueryHelper::parseOrderBy()`.
fn parse_order_by(input: &str) -> Vec<(String, typo3_database::Order)> {
    let input = input.trim();
    let input = if input.len() >= 8 && input[..8].eq_ignore_ascii_case("ORDER BY") {
        input[8..].trim()
    } else {
        input
    };
    let mut out = Vec::new();
    for part in input.split(',') {
        let mut words = part.split_whitespace();
        let Some(field) = words.next() else { continue };
        let order = match words.next() {
            Some(direction) if direction.eq_ignore_ascii_case("DESC") => {
                typo3_database::Order::Desc
            }
            _ => typo3_database::Order::Asc,
        };
        out.push((field.to_string(), order));
    }
    out
}

/// `ContentFetcher::getContentRecordsPerColumn($context, null, $languageId)`: colPos => records.
pub(crate) fn content_records_per_column(
    controller: &Controller<'_, '_, '_>,
    context: &PageLayoutContext,
    language_id: i64,
) -> Result<IndexMap<i64, Vec<Array>>, Error> {
    let runtime = &context.runtime;
    if runtime
        .fetched
        .borrow()
        .as_ref()
        .is_none_or(IndexMap::is_empty)
    {
        let comparison = context.drawing.is_language_comparison_mode();
        let mut fetched: RecordsByLanguage = IndexMap::new();
        for record in fetch_records(controller, context.page_id())? {
            let mut language = get_int(&record, "sys_language_uid");
            let column = get_int(&record, "colPos");
            if language == -1 {
                language = if comparison { 0 } else { language_id };
            }
            fetched
                .entry(language)
                .or_default()
                .entry(column)
                .or_default()
                .push(record);
        }
        *runtime.fetched.borrow_mut() = Some(fetched);
    }
    Ok(runtime
        .fetched
        .borrow()
        .as_ref()
        .and_then(|fetched| fetched.get(&language_id).cloned())
        .unwrap_or_default())
}

/// `ContentFetcher::getContentRecordsPerColumn($context, $column, $languageId)`.
pub(crate) fn content_records_of_column(
    controller: &Controller<'_, '_, '_>,
    context: &PageLayoutContext,
    column: i64,
    language_id: i64,
) -> Result<Vec<Array>, Error> {
    Ok(
        content_records_per_column(controller, context, language_id)?
            .get(&column)
            .cloned()
            .unwrap_or_default(),
    )
}

/// `ContentFetcher::getFlatContentRecords()`.
pub(crate) fn flat_content_records(
    controller: &Controller<'_, '_, '_>,
    context: &PageLayoutContext,
    language_id: i64,
) -> Result<Vec<Array>, Error> {
    Ok(
        content_records_per_column(controller, context, language_id)?
            .into_values()
            .flatten()
            .collect(),
    )
}

/// `ContentFetcher::getUnusedRecords()`.
pub(crate) fn unused_records(
    controller: &Controller<'_, '_, '_>,
    context: &PageLayoutContext,
) -> Result<Vec<Array>, Error> {
    let language = context.drawing.primary_language_id();
    let mut unused = Vec::new();
    for records in content_records_per_column(controller, context, language)?.into_values() {
        for record in records {
            if !context
                .runtime
                .has_identifier("tt_content", get_int(&record, "uid"))
            {
                unused.push(record);
            }
        }
    }
    Ok(unused)
}

/// `ContentFetcher::getTranslationData()`.
pub(crate) fn translation_data(
    controller: &Controller<'_, '_, '_>,
    context: &PageLayoutContext,
    elements: &[Array],
    language: i64,
) -> Result<Array, Error> {
    if language == 0 {
        return Ok(Array::new());
    }
    if let Some(cached) = context.runtime.translation_info.borrow().get(&language)
        && !cached.is_empty()
    {
        return Ok(cached.clone());
    }
    let mut info = Array::new();
    let default_records = flat_content_records(controller, context, 0)?;
    // array_flip(array_column(array_filter(...), 'uid')): uid => position in the filtered list
    let mut untranslated: IndexMap<i64, usize> = IndexMap::new();
    for (position, record) in default_records
        .iter()
        .filter(|record| get(record, "sys_language_uid").map(to_int).unwrap_or(0) != -1)
        .enumerate()
    {
        untranslated.insert(get_int(record, "uid"), position);
    }
    for element in elements {
        if get_int(element, "sys_language_uid") == -1 {
            continue;
        }
        if get_int(element, "l18n_parent") == 0 {
            info.insert("hasStandAloneContent", true);
            info.insert("mode", "free");
        }
        if get_int(element, "l18n_parent") > 0 {
            info.insert("hasTranslations", true);
            info.insert("mode", "connected");
            untranslated.shift_remove(&get_int(element, "l18n_parent"));
        }
        if get_int(element, "l10n_source") > 0 {
            untranslated.shift_remove(&get_int(element, "l10n_source"));
        }
    }
    if info.get(&Key::from("hasTranslations")).is_none() {
        info.insert("hasTranslations", false);
    }
    let mut remaining = Vec::new();
    for (uid, position) in untranslated {
        let Some(record) = default_records.get(position) else {
            return Err(Error::engine(
                "Undefined array key in ContentFetcher::getTranslationData()",
            ));
        };
        if super::backend_layout::is_ctype_allowed_in_col_pos_by_page(
            controller.shell,
            &context.runtime.layouts,
            &get_string(record, "CType"),
            get_int(record, "colPos"),
            get_int(record, "pid"),
        )? {
            remaining.push(Value::Int(uid));
        }
    }
    info.insert(
        "untranslatedRecordUids",
        Value::Array(remaining.into_iter().collect()),
    );
    if info.get(&Key::from("hasStandAloneContent")).is_some()
        && info
            .get(&Key::from("hasTranslations"))
            .is_some_and(Value::to_bool)
    {
        info.insert("mode", "mixed");
        if !context.drawing.allow_inconsistent_language_handling {
            let shell = controller.shell;
            let layout = "LLL:EXT:backend/Resources/Private/Language/locallang_layout.xlf:";
            let title = context.site_language_by_id(language)?.title;
            shell.flash_messages.enqueue(
                "core.template.flashMessages",
                FlashMessage {
                    message: shell.sl(&format!("{layout}staleTranslationWarning"))?,
                    title: typo3_backend_utility::php::sprintf(
                        &shell.sl(&format!("{layout}staleTranslationWarningTitle"))?,
                        &[&title],
                    ),
                    severity: Severity::Warning,
                    store_in_session: false,
                },
            );
        }
    }
    context
        .runtime
        .translation_info
        .borrow_mut()
        .insert(language, info.clone());
    Ok(info)
}
