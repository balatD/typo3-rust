//! `TranslationConfigurationProvider` (`getSystemLanguages()`, `translationInfo()`) and
//! `LocalizationRepository::getRecordTranslations()`.

use indexmap::IndexMap;
use typo3_backend_utility::php::{get, get_int};
use typo3_backend_utility::schema::TcaSchema;
use typo3_database::{Restriction, Restrictions};
use typo3_php::Array;

use crate::Error;
use crate::page_context::{BackendSite, Language};
use crate::shell::Shell;

/// A system language: its title and flag icon.
#[derive(Debug, Clone)]
pub(crate) struct SystemLanguage {
    pub title: String,
    pub flag_icon: String,
}

/// `getSystemLanguages($pageId)`, ordered by language id.
pub(crate) fn system_languages(
    shell: &Shell<'_, '_>,
    page_id: i64,
) -> Result<IndexMap<i64, SystemLanguage>, Error> {
    let mut all: IndexMap<i64, (Vec<String>, Vec<String>)> = IndexMap::new();
    let mut add = |languages: Vec<Language>| {
        for language in languages {
            let entry = all.entry(language.language_id).or_default();
            if !entry.0.contains(&language.title) {
                entry.0.push(language.title.clone());
            }
            if !entry.1.contains(&language.flag_identifier) {
                entry.1.push(language.flag_identifier.clone());
            }
        }
    };
    let show_id = page_id == 0;
    if page_id == 0 {
        for site in shell.scope.instance.sites().sites.values() {
            let site = BackendSite::Site(Box::new(site.clone()));
            add(site
                .available_languages(shell, false, 0)?
                .into_values()
                .collect());
        }
    } else {
        let site = crate::page_context::site_of_page(shell.scope, page_id)?;
        let mut languages = site.available_languages(shell, true, page_id)?;
        if !languages.contains_key(&0) {
            let default = match &site {
                BackendSite::Site(site) => site.default_language().map(|language| Language {
                    language_id: language.language_id,
                    title: language.title.clone(),
                    flag_identifier: language.flag_identifier.clone(),
                }),
                BackendSite::Null => site.all_languages().into_iter().next(),
            };
            if let Some(default) = default {
                languages.insert(0, default);
            }
        }
        add(languages.into_values().collect());
    }
    let mut out: Vec<(i64, SystemLanguage)> = Vec::new();
    for (uid, (titles, flags)) in all {
        let mut title = titles.join(", ");
        if uid == 0 && titles.len() > 1 {
            title = shell
                .language()
                .translate("LGL.defaultLanguage", "core.general", &Array::new(), None)
                .map_err(crate::controller::localization_error)?
                .unwrap_or_default();
        }
        if show_id {
            title.push_str(&format!(" [{uid}]"));
        }
        let mut flag_icon = flags.first().cloned().unwrap_or_default();
        if titles.len() > 1 || flags.len() > 1 {
            flag_icon = "flags-multiple".into();
        }
        out.push((uid, SystemLanguage { title, flag_icon }));
    }
    out.sort_by_key(|(uid, _)| *uid);
    Ok(out.into_iter().collect())
}

/// `translationInfo($table, $uid, 0, $row, '*')`: the translations of a record by language,
/// `None` where upstream returns an error message.
pub(crate) fn translation_info(
    shell: &Shell<'_, '_>,
    schema: &TcaSchema,
    uid: i64,
    row: &Array,
) -> Result<Option<IndexMap<i64, Array>>, Error> {
    if uid == 0 || !schema.is_language_aware() {
        return Ok(None);
    }
    let language_field = schema.language_field().unwrap_or_default();
    let pointer_field = schema
        .translation_origin_pointer_field()
        .unwrap_or_default();
    if get_int(row, &language_field) > 0 {
        return Ok(None);
    }
    if get_int(row, &pointer_field) != 0 {
        return Ok(None);
    }
    let mut query = shell.scope.database.query_builder(live_restrictions(shell));
    let parameter = query.create_named_parameter(uid);
    let condition = query.expr().eq(&pointer_field, &parameter);
    let pid = query.create_named_parameter(get_int(row, "pid"));
    let pid_condition = query.expr().eq("pid", &pid);
    let zero = query.create_named_parameter(0);
    let language_condition = query.expr().gt(&language_field, &zero);
    query
        .select_literal(vec!["*".into()])
        .from(schema.table(), None)
        .and_where(condition)
        .and_where(pid_condition)
        .and_where(language_condition)
        .order_by(&language_field, typo3_database::Order::Asc)
        .order_by("uid", typo3_database::Order::Asc);
    let mut translations = IndexMap::new();
    for record in query
        .fetch_all()
        .map_err(typo3_authentication::database::database_error)?
    {
        let record = typo3_authentication::row_to_array(&record);
        let language = get_int(&record, &language_field);
        translations.entry(language).or_insert(record);
    }
    Ok(Some(translations))
}

/// Deleted and workspace restrictions of the user's (live) workspace.
pub(crate) fn live_restrictions(shell: &Shell<'_, '_>) -> Restrictions {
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
    restrictions
}

/// `LocalizationRepository::getRecordTranslations($table, $record)`: the number of translations.
pub(crate) fn record_translation_count(
    shell: &Shell<'_, '_>,
    schema: &TcaSchema,
    row: &Array,
) -> Result<usize, Error> {
    if !schema.is_language_aware() {
        return Ok(0);
    }
    let uid = get_int(row, "uid");
    if uid == 0 {
        return Ok(0);
    }
    let language_field = schema.language_field().unwrap_or_default();
    let pointer_field = schema
        .translation_origin_pointer_field()
        .unwrap_or_default();
    let mut restrictions = Restrictions::default();
    restrictions.add(Restriction::Deleted);
    restrictions.add(Restriction::Workspace {
        workspace_id: 0,
        include_all_versioned_records: false,
    });
    let mut query = shell.scope.database.query_builder(restrictions);
    let parameter = query.create_named_parameter(uid);
    let pointer = query.expr().eq(&pointer_field, &parameter);
    let constraint = match schema.translation_source_field() {
        Some(source) => {
            let expression = query.expr();
            let zero = query.create_named_parameter(0);
            expression.or(vec![
                expression.eq(&source, &parameter),
                expression.and(vec![expression.eq(&source, &zero), pointer]),
            ])
        }
        None => pointer,
    };
    let zero = query.create_named_parameter(0);
    let language = query.expr().gt(&language_field, &zero);
    query
        .select_literal(vec!["*".into()])
        .from(schema.table(), None)
        .and_where(constraint)
        .and_where(language);
    if get(row, "pid").is_some() {
        let pid = query.create_named_parameter(get_int(row, "pid"));
        let condition = query.expr().eq("pid", &pid);
        query.and_where(condition);
    }
    let mut languages: Vec<i64> = Vec::new();
    for record in query
        .fetch_all()
        .map_err(typo3_authentication::database::database_error)?
    {
        let record = typo3_authentication::row_to_array(&record);
        if get_int(&record, "t3ver_state") == 2 {
            continue;
        }
        let language = get_int(&record, &language_field);
        if !languages.contains(&language) {
            languages.push(language);
        }
    }
    Ok(languages.len())
}
