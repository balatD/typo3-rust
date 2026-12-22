//! The page context of the modules of the page tree: the `PageContextInitialization` middleware
//! with `PageContextFactory`, `PageContext`, `PageLanguageInformationService` (existing,
//! creatable and orphaned translations) and `SharedUserPreferences`, and the site of the
//! request (`SiteResolver`, `NullSite`).

use indexmap::IndexMap;
use typo3_authentication::Permission;
use typo3_backend_utility::php::{get, get_int, get_string, remove_dots_from_ts};
use typo3_database::{Restriction, Restrictions};
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::php::{to_int, to_string};
use crate::shell::Shell;

/// A language of the site of a page (`SiteLanguage` as the modules read it).
#[derive(Debug, Clone)]
pub(crate) struct Language {
    pub language_id: i64,
    pub title: String,
    pub flag_identifier: String,
}

impl Language {
    fn of(language: &typo3_site::SiteLanguage) -> Self {
        Self {
            language_id: language.language_id,
            title: language.title.clone(),
            flag_identifier: language.flag_identifier.clone(),
        }
    }

    /// The language as array for Fluid (`{siteLanguage.title}`, ...).
    pub fn to_array(&self) -> Array {
        [
            ("languageId", Value::Int(self.language_id)),
            ("title", Value::from(self.title.as_str())),
            ("flagIdentifier", Value::from(self.flag_identifier.as_str())),
        ]
        .into_iter()
        .collect()
    }
}

/// The `site` attribute of a backend request: a configured site or the `NullSite`.
#[derive(Debug, Clone)]
pub(crate) enum BackendSite {
    Site(Box<typo3_site::Site>),
    Null,
}

impl BackendSite {
    /// `getIdentifier()`.
    pub fn identifier(&self) -> String {
        match self {
            BackendSite::Site(site) => site.identifier.clone(),
            BackendSite::Null => "#NULL".into(),
        }
    }

    /// `getAllLanguages()` of a site, `getLanguages()` of the null site.
    pub fn all_languages(&self) -> Vec<Language> {
        match self {
            BackendSite::Site(site) => site.languages.values().map(Language::of).collect(),
            BackendSite::Null => vec![Language {
                language_id: 0,
                title: "Default".into(),
                flag_identifier: String::new(),
            }],
        }
    }

    /// `getLanguageById()`.
    pub fn language(&self, language_id: i64) -> Option<Language> {
        self.all_languages()
            .into_iter()
            .find(|language| language.language_id == language_id)
    }

    /// `getAvailableLanguages($user, $includeAllLanguagesFlag, $pageId)`.
    pub fn available_languages(
        &self,
        shell: &Shell<'_, '_>,
        include_all_languages: bool,
        page_id: i64,
    ) -> Result<IndexMap<i64, Language>, Error> {
        let mut languages = IndexMap::new();
        let check = |language: i64| {
            shell
                .scope
                .user
                .borrow()
                .as_ref()
                .is_some_and(|user| user.check_language_access(language))
        };
        if include_all_languages && check(-1) {
            languages.insert(
                -1,
                Language {
                    language_id: -1,
                    title: shell.sl("LLL:EXT:core/Resources/Private/Language/locallang_mod_web_list.xlf:multipleLanguages")?,
                    flag_identifier: "flags-multiple".into(),
                },
            );
        }
        match self {
            BackendSite::Site(site) => {
                // Site::getAvailableLanguages() iterates all languages, the disabled ones too
                for language in site.languages.values() {
                    if check(language.language_id) {
                        languages.insert(language.language_id, Language::of(language));
                    }
                }
            }
            BackendSite::Null => {
                let utility = shell.utility();
                let page_ts_config =
                    typo3_backend_utility::tsconfig::pages_ts_config(&utility, page_id)?;
                let shared = match crate::php::path(&page_ts_config, &["mod.", "SHARED."]) {
                    Some(Value::Array(shared)) => shared.clone(),
                    _ => Array::new(),
                };
                let disabled = typo3_backend_utility::php::int_explode(
                    &get_string(&shared, "disableLanguages"),
                    true,
                );
                if check(0) && !disabled.contains(&0) {
                    let mut title = shell.sl("LLL:EXT:core/Resources/Private/Language/locallang_mod_web_list.xlf:defaultLanguage")?;
                    if let Some(label) = shared.get(&Key::from("defaultLanguageLabel")) {
                        title = format!("{} ({title})", to_string(label));
                    }
                    let flag = shared
                        .get(&Key::from("defaultLanguageFlag"))
                        .map(|flag| format!("flags-{}", to_string(flag)))
                        .unwrap_or_default();
                    languages.insert(
                        0,
                        Language {
                            language_id: 0,
                            title,
                            flag_identifier: flag,
                        },
                    );
                }
            }
        }
        Ok(languages)
    }
}

/// The site of a page (`SiteMatcher::matchByPageId()` with the backend root line).
pub(crate) fn site_of_page(scope: &Scope<'_>, page_id: i64) -> Result<BackendSite, Error> {
    if page_id <= 0 {
        return Ok(BackendSite::Null);
    }
    let root_line: Vec<i64> =
        typo3_authentication::user::be_root_line(&scope.auth(), page_id, "", &[])?
            .iter()
            .map(|row| get_int(row, "uid"))
            .collect();
    Ok(match scope.instance.sites().by_page_id(page_id, &root_line) {
        Ok(site) => BackendSite::Site(Box::new(site.clone())),
        Err(_) => BackendSite::Null,
    })
}

/// `LanguageStatus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LanguageStatus {
    Existing,
    Creatable,
    Unavailable,
}

/// `LanguageItem`.
#[derive(Debug, Clone)]
pub(crate) struct LanguageItem {
    pub language: Language,
    pub status: LanguageStatus,
}

/// `PageLanguageInformation`.
#[derive(Debug, Clone)]
pub(crate) struct PageLanguageInformation {
    pub page_id: i64,
    pub available_languages: IndexMap<i64, Language>,
    pub existing_translations: IndexMap<i64, Array>,
    pub language_items: Vec<LanguageItem>,
}

impl PageLanguageInformation {
    /// `getTranslationRecord()`.
    pub fn translation_record(&self, language_id: i64) -> Option<&Array> {
        self.existing_translations.get(&language_id)
    }

    /// `getAllExistingLanguageIds()`.
    pub fn all_existing_language_ids(&self) -> Vec<i64> {
        let mut ids = vec![0];
        ids.extend(self.existing_translations.keys().copied());
        ids
    }
}

/// `PageContext`.
#[derive(Debug, Clone)]
pub(crate) struct PageContext {
    pub page_id: i64,
    /// The record of `readPageAccess()`, `None` without access.
    pub page_record: Option<Array>,
    pub site: BackendSite,
    /// The page TSconfig without dots.
    pub page_ts_config: Array,
    pub selected_language_ids: Vec<i64>,
    pub language_information: PageLanguageInformation,
    pub page_permissions: i64,
}

impl PageContext {
    /// `isAccessible()`.
    pub fn is_accessible(&self) -> bool {
        self.page_record.is_some()
            && self.page_permissions & Permission::PAGE_SHOW == Permission::PAGE_SHOW
    }

    /// `getPrimaryLanguageId()`.
    pub fn primary_language_id(&self) -> i64 {
        let non_default: Vec<i64> = self
            .selected_language_ids
            .iter()
            .copied()
            .filter(|id| *id > 0)
            .collect();
        if non_default.len() == 1 {
            non_default[0]
        } else {
            0
        }
    }

    /// `hasMultipleLanguagesSelected()`.
    pub fn has_multiple_languages_selected(&self) -> bool {
        self.selected_language_ids.len() > 1
    }

    /// `isDefaultLanguageSelected()`.
    pub fn is_default_language_selected(&self) -> bool {
        self.selected_language_ids.contains(&0)
    }

    /// `getPageTitle($languageId)`.
    pub fn page_title(&self, language_id: Option<i64>) -> String {
        let language_id = language_id.unwrap_or_else(|| self.primary_language_id());
        let default = self
            .page_record
            .as_ref()
            .map(|page| get_string(page, "title"))
            .unwrap_or_default();
        if language_id == 0 {
            return default;
        }
        self.language_information
            .translation_record(language_id)
            .and_then(|translation| get(translation, "title").map(to_string))
            .unwrap_or(default)
    }

    /// `getModuleTsConfig($module)`.
    pub fn module_ts_config(&self, module: &str) -> Array {
        match self.page_ts_config.get(&Key::from("mod")) {
            Some(Value::Array(modules)) => match modules.get(&Key::from_bytes(module.as_bytes())) {
                Some(Value::Array(config)) => config.clone(),
                _ => Array::new(),
            },
            _ => Array::new(),
        }
    }
}

/// `PageLanguageInformationService::getLanguageInformationForPage()`.
pub(crate) fn language_information(
    shell: &Shell<'_, '_>,
    page_id: i64,
    site: &BackendSite,
) -> Result<PageLanguageInformation, Error> {
    let all_languages = site.all_languages();
    let mut disabled = Vec::new();
    if matches!(site, BackendSite::Null) {
        let utility = shell.utility();
        let page_ts_config = typo3_backend_utility::tsconfig::pages_ts_config(&utility, page_id)?;
        if let Some(Value::Array(shared)) = crate::php::path(&page_ts_config, &["mod.", "SHARED."])
        {
            disabled = typo3_backend_utility::php::int_explode(
                &get_string(shared, "disableLanguages"),
                true,
            );
        }
    }
    let existing = existing_translations(shell, page_id)?;
    let can_create = can_user_create_page_translations(shell, page_id)?;
    let mut available = IndexMap::new();
    let mut statuses = IndexMap::new();
    for language in all_languages {
        let id = language.language_id;
        if disabled.contains(&id) {
            continue;
        }
        let access = shell
            .scope
            .user
            .borrow()
            .as_ref()
            .is_some_and(|user| user.check_language_access(id));
        if !access {
            statuses.insert(id, LanguageStatus::Unavailable);
            available.insert(id, language);
            continue;
        }
        available.insert(id, language);
        if id == 0 || existing.contains_key(&id) {
            statuses.insert(id, LanguageStatus::Existing);
        } else if can_create {
            statuses.insert(id, LanguageStatus::Creatable);
        } else {
            statuses.insert(id, LanguageStatus::Unavailable);
        }
    }
    let existing: IndexMap<i64, Array> = existing
        .into_iter()
        .filter(|(id, _)| available.contains_key(id))
        .collect();
    let language_items = available
        .values()
        .map(|language| LanguageItem {
            language: language.clone(),
            status: statuses
                .get(&language.language_id)
                .copied()
                .unwrap_or(LanguageStatus::Unavailable),
        })
        .collect();
    Ok(PageLanguageInformation {
        page_id,
        available_languages: available,
        existing_translations: existing,
        language_items,
    })
}

/// `fetchExistingTranslations()`: the page translations by language.
fn existing_translations(
    shell: &Shell<'_, '_>,
    page_id: i64,
) -> Result<IndexMap<i64, Array>, Error> {
    let scope = shell.scope;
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
    let parent = query.expr().eq("l10n_parent", &parameter);
    let language = query.expr().neq("sys_language_uid", 0);
    query
        .select(&["*"])
        .from("pages", None)
        .and_where(parent)
        .and_where(language);
    let mut translations = IndexMap::new();
    for row in query
        .fetch_all()
        .map_err(typo3_authentication::database::database_error)?
    {
        let row = typo3_authentication::row_to_array(&row);
        if get_int(&row, "t3ver_state") == 2 {
            continue;
        }
        translations.insert(get_int(&row, "sys_language_uid"), row);
    }
    Ok(translations)
}

/// `canUserCreatePageTranslations()`.
fn can_user_create_page_translations(shell: &Shell<'_, '_>, page_id: i64) -> Result<bool, Error> {
    let scope = shell.scope;
    let may_modify = scope
        .user
        .borrow()
        .as_ref()
        .is_some_and(|user| user.check("tables_modify", "pages"));
    if !may_modify {
        return Ok(false);
    }
    let utility = shell.utility();
    let clause = utility.page_perms_clause(Permission::PAGE_SHOW);
    let Some(page) = typo3_backend_utility::record::read_page_access(&utility, page_id, &clause)?
    else {
        return Ok(false);
    };
    let user = scope.user.borrow();
    let user = user.as_ref().expect("backend user");
    user.does_user_have_access(&scope.auth(), &page, Permission::PAGE_EDIT)
}

/// `PageLanguageInformationService::getOrphanedLanguageIds()`.
pub(crate) fn orphaned_language_ids(
    shell: &Shell<'_, '_>,
    information: &PageLanguageInformation,
) -> Result<Vec<i64>, Error> {
    let page_id = information.page_id;
    if page_id == 0 {
        return Ok(Vec::new());
    }
    let selectable = information.all_existing_language_ids();
    let mut record_languages: Vec<i64> = existing_translations(shell, page_id)?
        .keys()
        .copied()
        .collect();
    for id in record_language_ids(shell, page_id, &selectable)? {
        if !record_languages.contains(&id) {
            record_languages.push(id);
        }
    }
    let user = shell.scope.user.borrow();
    let user = user.as_ref().expect("backend user");
    let mut orphaned: Vec<i64> = record_languages
        .into_iter()
        .filter(|id| !selectable.contains(id) && user.check_language_access(*id))
        .collect();
    orphaned.sort();
    Ok(orphaned)
}

/// `getOrphanedLanguageMessage()`.
pub(crate) fn orphaned_language_message(
    shell: &Shell<'_, '_>,
    information: &PageLanguageInformation,
    orphaned: &[i64],
) -> Result<String, Error> {
    let mut titles = Vec::new();
    let mut unconfigured = false;
    for id in orphaned {
        match information.available_languages.get(id) {
            Some(language) => titles.push(language.title.clone()),
            None => unconfigured = true,
        }
    }
    let mut sentences = Vec::new();
    if !titles.is_empty() {
        sentences.push(typo3_backend_utility::php::sprintf(
            &shell.sl("backend.layout:orphanedLanguageWarning.untranslated")?,
            &[&titles.join(", ")],
        ));
    }
    if unconfigured {
        sentences.push(shell.sl("backend.layout:orphanedLanguageWarning.notConfigured")?);
    }
    Ok(sentences.join(" "))
}

/// `fetchRecordLanguageIds()`.
fn record_language_ids(
    shell: &Shell<'_, '_>,
    page_id: i64,
    selectable: &[i64],
) -> Result<Vec<i64>, Error> {
    let utility = shell.utility();
    let page_ts_config = typo3_backend_utility::tsconfig::pages_ts_config(&utility, page_id)?;
    let list_config = match crate::php::path(&page_ts_config, &["mod.", "web_list."]) {
        Some(Value::Array(config)) => config.clone(),
        _ => Array::new(),
    };
    let hidden_tables = typo3_backend_utility::php::trim_explode(
        ",",
        &get_string(&list_config, "hideTables"),
        true,
    );
    let hide_translations = get_string(&list_config, "hideTranslations");
    let mut language_ids: IndexMap<i64, i64> = IndexMap::new();
    for schema in utility.schemas() {
        let table = schema.name().to_string();
        let may_select = shell
            .scope
            .user
            .borrow()
            .as_ref()
            .is_some_and(|user| user.check("tables_select", &table));
        if table == "pages"
            || !schema.is_language_aware()
            || !schema.can_exist_on_pages()
            || !may_select
        {
            continue;
        }
        let hide = schema.is_hidden_in_ui()
            || hidden_tables
                .iter()
                .any(|hidden| *hidden == table || hidden == "*");
        let configured =
            crate::php::path(&list_config, &["table.", &format!("{table}."), "hideTable"]);
        if configured.map_or(hide, Value::to_bool) {
            continue;
        }
        let language_field = schema.language_field().unwrap_or_default();
        let parent_field = schema
            .translation_origin_pointer_field()
            .unwrap_or_default();
        let mut query = listed_records_query(shell, &table, page_id);
        let condition = query.expr().gt(&language_field, 0);
        query.and_where(condition);
        if !selectable.is_empty() {
            let values: Vec<String> = selectable.iter().map(i64::to_string).collect();
            let condition = query.expr().not_in_list(&language_field, &values);
            query.and_where(condition);
        }
        if hide_translations == "*"
            || typo3_backend_utility::php::in_list(&hide_translations, &table)
        {
            let condition = query.expr().eq(&parent_field, 0);
            query.and_where(condition);
        }
        let mut parents: IndexMap<i64, Vec<i64>> = IndexMap::new();
        for row in query
            .fetch_all()
            .map_err(typo3_authentication::database::database_error)?
        {
            let language = row
                .get(&language_field)
                .map(typo3_database::Value::as_int)
                .unwrap_or(0);
            let parent = row
                .get(&parent_field)
                .map(typo3_database::Value::as_int)
                .unwrap_or(0);
            if parent == 0 {
                language_ids.insert(language, language);
            } else {
                parents.entry(language).or_default().push(parent);
            }
        }
        parents.retain(|language, _| !language_ids.contains_key(language));
        if parents.is_empty() {
            continue;
        }
        let mut uids: Vec<String> = Vec::new();
        for parent in parents.values().flatten() {
            if !uids.contains(&parent.to_string()) {
                uids.push(parent.to_string());
            }
        }
        let mut query = listed_records_query(shell, &table, page_id);
        let condition = query.expr().in_list("uid", &uids);
        query.and_where(condition);
        let condition = query.expr().eq(&language_field, 0);
        query.and_where(condition);
        let condition = query.expr().eq(&parent_field, 0);
        query.and_where(condition);
        let listed: Vec<i64> = query
            .fetch_all()
            .map_err(typo3_authentication::database::database_error)?
            .iter()
            .map(|row| {
                row.get("uid")
                    .map(typo3_database::Value::as_int)
                    .unwrap_or(0)
            })
            .collect();
        for (language, parent_ids) in parents {
            if parent_ids.iter().any(|id| listed.contains(id)) {
                language_ids.insert(language, language);
            }
        }
    }
    Ok(language_ids.into_values().collect())
}

fn listed_records_query<'q>(
    shell: &Shell<'q, '_>,
    table: &str,
    page_id: i64,
) -> typo3_database::QueryBuilder<'q> {
    let workspace = shell
        .scope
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
    let mut query = shell.scope.database.query_builder(restrictions);
    let parameter = query.create_named_parameter(page_id);
    let condition = query.expr().eq("pid", &parameter);
    query
        .select_literal(vec!["*".into()])
        .from(table, None)
        .and_where(condition);
    query
}

/// `SharedUserPreferences::resolveLanguages()`.
fn resolve_languages(
    shell: &Shell<'_, '_>,
    request_languages: Option<&Value>,
    page_id: i64,
    module_data_languages: Option<&Value>,
) -> Vec<i64> {
    let unique = |values: &Array| {
        let mut ids: Vec<i64> = Vec::new();
        for value in values.values() {
            let id = to_int(value);
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        ids
    };
    if let Some(Value::Array(languages)) = request_languages
        && !languages.is_empty()
    {
        return unique(languages);
    }
    let uc = shell.uc();
    if let Some(Value::Array(page_languages)) = crate::php::path(&uc, &["pageLanguages"])
        && let Some(Value::Array(languages)) = page_languages.get(&Key::Int(page_id))
    {
        return languages.values().map(to_int).collect();
    }
    if let Some(Value::Array(languages)) = module_data_languages
        && !languages.is_empty()
    {
        return unique(languages);
    }
    vec![0]
}

/// `SharedUserPreferences::setPageLanguages()`.
fn set_page_languages(shell: &Shell<'_, '_>, page_id: i64, languages: &[i64]) -> Result<(), Error> {
    let scope = shell.scope;
    let mut user = scope.user.borrow_mut();
    let user = user.as_mut().expect("backend user");
    let mut page_languages = match user.uc.get(&Key::from("pageLanguages")) {
        Some(Value::Array(languages)) => languages.clone(),
        _ => Array::new(),
    };
    page_languages.insert(
        Key::Int(page_id),
        Value::Array(languages.iter().map(|id| Value::Int(*id)).collect()),
    );
    user.uc
        .insert("pageLanguages", Value::Array(page_languages));
    user.write_uc(&scope.auth())
}

/// The page id of a request (`PageContextInitialization::determinePageId()`): `id`, or the page
/// of the first record of an `edit` or `cmd` statement.
pub(crate) fn request_page_id(
    shell: &Shell<'_, '_>,
    request: &BackendRequest,
) -> Result<i64, Error> {
    let parameter = |name: &str| {
        request
            .body
            .as_ref()
            .and_then(|body| body.get(&Key::from(name)).cloned())
            .filter(|value| !value.is_null())
            .or_else(|| request.query.get(&Key::from(name)).cloned())
            .filter(|value| !value.is_null())
    };
    if let Some(id) = parameter("id") {
        return Ok(to_int(&id));
    }
    let first = |statement: &Array| -> Result<(String, Value), Error> {
        let Some((key, value)) = statement.iter().next() else {
            return Ok((String::new(), Value::Null));
        };
        Ok((crate::php::key_string(key), value.clone()))
    };
    if let Some(Value::Array(statement)) = parameter("edit") {
        let (table, uid_and_action) = first(&statement)?;
        let Value::Array(uid_and_action) = uid_and_action else {
            return Err(Error::unsupported(
                "edit statements that are not arrays (TypeError)",
            ));
        };
        let (uid, action) = first(&uid_and_action)?;
        let uid = to_int(&Value::from(uid.as_str()));
        if matches!(&action, Value::String(s) if s == b"edit") {
            return page_id_by_record(shell, &table, uid, false);
        }
        if matches!(&action, Value::String(s) if s == b"new") {
            return page_id_by_record(shell, &table, uid, true);
        }
    }
    if let Some(Value::Array(statement)) = parameter("cmd") {
        let (table, uid_action_and_target) = first(&statement)?;
        let Value::Array(uid_action_and_target) = uid_action_and_target else {
            return Err(Error::unsupported(
                "cmd statements that are not arrays (TypeError)",
            ));
        };
        let (uid, action_and_target) = first(&uid_action_and_target)?;
        let uid = to_int(&Value::from(uid.as_str()));
        let Value::Array(action_and_target) = action_and_target else {
            return Err(Error::unsupported(
                "cmd statements that are not arrays (TypeError)",
            ));
        };
        let (action, target) = first(&action_and_target)?;
        if action == "delete" {
            return page_id_by_record(shell, &table, uid, false);
        }
        if action == "copy" || action == "move" {
            let target = match &target {
                Value::Array(target) => target
                    .get(&Key::from("target"))
                    .filter(|value| !value.is_null())
                    .cloned()
                    .unwrap_or_else(|| Value::Array(target.clone())),
                other => other.clone(),
            };
            let target = match target {
                Value::Array(array) => i64::from(!array.is_empty()),
                other => to_int(&other),
            };
            return page_id_by_record(shell, &table, target, true);
        }
    }
    Ok(0)
}

/// `PageContextInitialization::getPageIdByRecord()`: `getRecordWSOL()` without the delete
/// clause, in the live workspace.
fn page_id_by_record(
    shell: &Shell<'_, '_>,
    table: &str,
    id: i64,
    ignore_table: bool,
) -> Result<i64, Error> {
    if table.is_empty() || id == 0 {
        return Ok(0);
    }
    if (ignore_table || table == "pages") && id >= 0 {
        return Ok(id);
    }
    if shell
        .scope
        .user
        .borrow()
        .as_ref()
        .is_some_and(|user| user.workspace > 0)
    {
        return Err(Error::unsupported(
            "the page context of records in a workspace",
        ));
    }
    Ok(typo3_backend_utility::record::get_record(
        &shell.utility(),
        table,
        &Value::Int(id.abs()),
        "*",
        "",
        false,
    )?
    .and_then(|record| get(&record, "pid").map(to_int))
    .unwrap_or(0))
}

/// `PageContextFactory::createFromRequest()`; the module data of the request gets the selected
/// languages.
pub(crate) fn create_from_request(
    shell: &Shell<'_, '_>,
    page_id: i64,
    module_data: Option<&mut Array>,
) -> Result<PageContext, Error> {
    let scope = shell.scope;
    let site = site_of_page(scope, page_id)?;
    let utility = shell.utility();
    let clause = utility.page_perms_clause(Permission::PAGE_SHOW);
    let page_record = typo3_backend_utility::record::read_page_access(&utility, page_id, &clause)?;
    let permissions = |record: &Array| -> Result<i64, Error> {
        let user = scope.user.borrow();
        user.as_ref()
            .expect("backend user")
            .calc_perms(&scope.auth(), record)
    };
    if page_id == 0 || page_record.is_none() {
        let page_ts_config = remove_dots_from_ts(
            &*typo3_backend_utility::tsconfig::pages_ts_config(&utility, 0)?,
        );
        let base: Array = [("uid", 0)].into_iter().collect();
        let page_permissions = permissions(
            page_record
                .as_ref()
                .filter(|record| !record.is_empty())
                .unwrap_or(&base),
        )?;
        return Ok(PageContext {
            page_id,
            page_record,
            site: site.clone(),
            page_ts_config,
            selected_language_ids: vec![0],
            language_information: language_information(shell, 0, &site)?,
            page_permissions,
        });
    }
    let page_record = page_record.expect("page record");
    let information = language_information(shell, page_id, &site)?;
    let request_languages = shell
        .request
        .query
        .get(&Key::from("languages"))
        .cloned()
        .or_else(|| {
            shell
                .request
                .body
                .as_ref()
                .and_then(|body| body.get(&Key::from("languages")).cloned())
        })
        .filter(|languages| !languages.is_null());
    let module_data_languages = match &module_data {
        Some(data) => match data.get(&Key::from("languages")) {
            Some(languages) if !languages.is_null() => Some(languages.clone()),
            _ => data
                .get(&Key::from("language"))
                .filter(|language| !language.is_null())
                .map(|language| Value::Array([Value::Int(to_int(language))].into_iter().collect())),
        },
        None => None,
    };
    let resolved = resolve_languages(
        shell,
        request_languages.as_ref(),
        page_id,
        module_data_languages.as_ref(),
    );
    let existing = information.all_existing_language_ids();
    let mut valid: Vec<i64> = resolved
        .into_iter()
        .filter(|id| existing.contains(id))
        .collect();
    if valid.is_empty() {
        valid = vec![0];
    }
    if request_languages.is_some() {
        set_page_languages(shell, page_id, &valid)?;
    }
    if let Some(data) = module_data {
        data.insert(
            "languages",
            Value::Array(valid.iter().map(|id| Value::Int(*id)).collect()),
        );
    }
    let page_ts_config = remove_dots_from_ts(&*typo3_backend_utility::tsconfig::pages_ts_config(
        &utility, page_id,
    )?);
    let page_permissions = permissions(&page_record)?;
    Ok(PageContext {
        page_id,
        page_record: Some(page_record),
        site,
        page_ts_config,
        selected_language_ids: valid,
        language_information: information,
        page_permissions,
    })
}

/// `PageContextFactory::createWithLanguages()`.
pub(crate) fn create_with_languages(
    shell: &Shell<'_, '_>,
    page_id: i64,
    languages: &[i64],
) -> Result<PageContext, Error> {
    let mut context = create_from_request_without_languages(shell, page_id)?;
    context.selected_language_ids = languages.to_vec();
    Ok(context)
}

fn create_from_request_without_languages(
    shell: &Shell<'_, '_>,
    page_id: i64,
) -> Result<PageContext, Error> {
    let scope = shell.scope;
    let site = site_of_page(scope, page_id)?;
    let utility = shell.utility();
    let clause = utility.page_perms_clause(Permission::PAGE_SHOW);
    let page_record = typo3_backend_utility::record::read_page_access(&utility, page_id, &clause)?;
    let calc = |record: &Array| -> Result<i64, Error> {
        let user = scope.user.borrow();
        user.as_ref()
            .expect("backend user")
            .calc_perms(&scope.auth(), record)
    };
    if page_id == 0 || page_record.is_none() {
        let base: Array = [("uid", 0)].into_iter().collect();
        let page_permissions = calc(
            page_record
                .as_ref()
                .filter(|record| !record.is_empty())
                .unwrap_or(&base),
        )?;
        return Ok(PageContext {
            page_id,
            page_record,
            site: site.clone(),
            page_ts_config: remove_dots_from_ts(
                &*typo3_backend_utility::tsconfig::pages_ts_config(&utility, 0)?,
            ),
            selected_language_ids: vec![0],
            language_information: language_information(shell, 0, &site)?,
            page_permissions,
        });
    }
    let page_record = page_record.expect("page record");
    let page_permissions = calc(&page_record)?;
    Ok(PageContext {
        page_id,
        page_ts_config: remove_dots_from_ts(&*typo3_backend_utility::tsconfig::pages_ts_config(
            &utility, page_id,
        )?),
        selected_language_ids: vec![0],
        language_information: language_information(shell, page_id, &site)?,
        page_record: Some(page_record),
        site,
        page_permissions,
    })
}
