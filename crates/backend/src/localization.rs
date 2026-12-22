//! The localization wizard (`Wizard\LocalizationController`, `wizard_localization_*`): the record,
//! target and source languages, localization modes and handlers, the content of a page by
//! column, and `localize` with `ManualLocalizationHandler` (the only handler of the core) running
//! the DataHandler commands `localize` and `copyToLanguage`, with the parts of
//! `LocalizationRepository` it needs.

use typo3_backend_utility::php::{get_int, get_string};
use typo3_database::{Order, Restriction, Restrictions};
use typo3_fluid_typo3::icon::IconSize;
use typo3_frontend::Response;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::data_handler::{data_handler_error, with_data_handler};
use crate::page_layout::backend_layout::{
    BackendLayoutCache, backend_layout_for_page, is_ctype_allowed_in_col_pos_by_page,
};
use crate::php::{to_int, to_string};
use crate::shell::Shell;

/// `LocalizationMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Copy,
    Translate,
}

impl Mode {
    fn from_value(value: &str) -> Option<Self> {
        match value {
            "copy" => Some(Self::Copy),
            "localize" => Some(Self::Translate),
            _ => None,
        }
    }

    fn value(self) -> &'static str {
        match self {
            Self::Copy => "copy",
            Self::Translate => "localize",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Copy => "backend.layout:localize.wizard.button.copy",
            Self::Translate => "backend.layout:localize.wizard.button.translate",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::Copy => "backend.layout:localize.educate.copy",
            Self::Translate => "backend.layout:localize.educate.translate",
        }
    }

    fn icon_identifier(self) -> &'static str {
        match self {
            Self::Copy => "actions-edit-copy",
            Self::Translate => "actions-localize",
        }
    }

    fn data_handler_command(self) -> &'static str {
        match self {
            Self::Copy => "copyToLanguage",
            Self::Translate => "localize",
        }
    }
}

/// `new JsonResponse($data)`.
fn json(value: Value, status: u16) -> Response {
    crate::controller::json_response(
        &crate::shell::json(&value, crate::tree::JSON_RESPONSE_FLAGS),
        status,
    )
}

/// `new JsonResponse(null, $status)`.
fn empty(status: u16) -> Response {
    crate::controller::json_response("", status)
}

fn query_value(request: &BackendRequest, name: &str) -> Option<Value> {
    request
        .query
        .get(&Key::from(name))
        .filter(|value| !value.is_null())
        .cloned()
}

/// The `isset()` of all parameters.
fn all_set(request: &BackendRequest, names: &[&str]) -> bool {
    names
        .iter()
        .all(|name| query_value(request, name).is_some())
}

fn int_parameter(request: &BackendRequest, name: &str) -> i64 {
    query_value(request, name).map(|v| to_int(&v)).unwrap_or(0)
}

fn string_parameter(request: &BackendRequest, name: &str) -> String {
    query_value(request, name)
        .map(|v| to_string(&v))
        .unwrap_or_default()
}

/// `hasLocalizationAccess()`.
fn has_localization_access(shell: &Shell<'_, '_>, page: i64, table: &str) -> Result<bool, Error> {
    let utility = shell.utility();
    if page == 0 {
        let may_modify = shell
            .scope
            .user
            .borrow()
            .as_ref()
            .is_some_and(|user| user.check("tables_modify", table));
        if !may_modify {
            return Ok(false);
        }
        if utility.schema(table).is_some_and(|schema| {
            schema.is_language_aware() && schema.ignores_root_level_restriction()
        }) {
            return Ok(true);
        }
    }
    let clause = utility.page_perms_clause(1);
    Ok(typo3_backend_utility::record::read_page_access(&utility, page, &clause)?.is_some())
}

/// `BackendUtility::getRecord($table, $uid)`.
fn record(shell: &Shell<'_, '_>, table: &str, uid: i64) -> Result<Option<Array>, Error> {
    typo3_backend_utility::record::get_record(
        &shell.utility(),
        table,
        &Value::Int(uid),
        "*",
        "",
        true,
    )
}

/// The page of the record the wizard works on: the page itself or the record's `pid`;
/// `Err(response)` for unknown records.
fn page_of(
    shell: &Shell<'_, '_>,
    table: &str,
    uid: i64,
) -> Result<std::result::Result<i64, Response>, Error> {
    if table == "pages" {
        return Ok(Ok(uid));
    }
    Ok(match record(shell, table, uid)? {
        Some(row) => Ok(get_int(&row, "pid")),
        None => Err(empty(404)),
    })
}

/// `getRecord()`.
pub(crate) fn get_record(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    if !all_set(request, &["recordType", "recordUid"]) {
        return Ok(empty(400));
    }
    let table = string_parameter(request, "recordType");
    let uid = int_parameter(request, "recordUid");
    let Some(row) = record(&shell, &table, uid)? else {
        return Ok(empty(404));
    };
    let page = if table == "pages" {
        uid
    } else {
        get_int(&row, "pid")
    };
    if !has_localization_access(&shell, page, &table)? {
        return Ok(empty(403));
    }
    let utility = shell.utility();
    let schema = utility
        .schema(&table)
        .ok_or_else(|| Error::unsupported("records of tables without TCA"))?;
    let title =
        typo3_backend_utility::record::get_record_title(&utility, &table, &row, false, true)?;
    let icon = scope
        .backend
        .icon_factory
        .get_icon_for_record(&table, &row, IconSize::Small)
        .map_err(crate::view::fluid_error)?;
    let info: Array = [
        (
            "uid",
            row.get(&Key::from("uid")).cloned().unwrap_or(Value::Null),
        ),
        (
            "title",
            Value::from(typo3_backend_utility::record::crop_to_title_length(
                &utility, &title, 0,
            )),
        ),
        ("icon", Value::from(icon.identifier())),
        ("type", Value::from(table.as_str())),
        ("typeName", Value::from(shell.sl(&schema.title())?)),
    ]
    .into_iter()
    .collect();
    Ok(json(Value::Array(info), 200))
}

/// `TranslationConfigurationProvider::getSystemLanguages()` as upstream's arrays.
fn system_languages(shell: &Shell<'_, '_>, page: i64) -> Result<Vec<(i64, Value)>, Error> {
    Ok(
        crate::record_list::translation::system_languages(shell, page)?
            .into_iter()
            .map(|(uid, language)| {
                (
                    uid,
                    Value::Array(
                        [
                            ("uid", Value::Int(uid)),
                            ("title", Value::from(language.title)),
                            ("flagIcon", Value::from(language.flag_icon)),
                        ]
                        .into_iter()
                        .collect(),
                    ),
                )
            })
            .collect(),
    )
}

/// `getTargets()`.
pub(crate) fn get_targets(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    if !all_set(request, &["recordType", "recordUid"]) {
        return Ok(empty(400));
    }
    let table = string_parameter(request, "recordType");
    let uid = int_parameter(request, "recordUid");
    let page = match page_of(&shell, &table, uid)? {
        Ok(page) => page,
        Err(response) => return Ok(response),
    };
    if !has_localization_access(&shell, page, &table)? {
        return Ok(empty(403));
    }
    let languages: Array = system_languages(&shell, page)?
        .into_iter()
        .filter(|(uid, _)| *uid != -1 && *uid != 0)
        .map(|(_, language)| language)
        .collect();
    Ok(json(Value::Array(languages), 200))
}

/// `getSources()`.
pub(crate) fn get_sources(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    if !all_set(request, &["recordType", "recordUid", "targetLanguage"]) {
        return Ok(empty(400));
    }
    let table = string_parameter(request, "recordType");
    let uid = int_parameter(request, "recordUid");
    let target = int_parameter(request, "targetLanguage");
    let page = match page_of(&shell, &table, uid)? {
        Ok(page) => page,
        Err(response) => return Ok(response),
    };
    if !has_localization_access(&shell, page, &table)? {
        return Ok(empty(403));
    }
    let languages = system_languages(&shell, page)?;
    let mut available: Vec<(i64, Value)> = Vec::new();
    if let Some(row) = record(&shell, &table, uid)? {
        let mut existing = vec![0];
        for (language, _) in &languages {
            if *language > 0
                && record_translation(&shell, &table, Some(&row), uid, *language)?.is_some()
            {
                existing.push(*language);
            }
        }
        for language in existing {
            if language != target
                && let Some((_, value)) = languages.iter().find(|(uid, _)| *uid == language)
            {
                available.push((language, value.clone()));
            }
        }
        if table == "pages" {
            available = filter_source_languages_for_page(&shell, uid, target, available)?;
        }
    }
    let available: Array = available
        .into_iter()
        .filter(|(uid, _)| *uid != -1)
        .map(|(_, value)| value)
        .collect();
    Ok(json(Value::Array(available), 200))
}

/// `filterSourceLanguagesForPage()`.
fn filter_source_languages_for_page(
    shell: &Shell<'_, '_>,
    page: i64,
    target: i64,
    available: Vec<(i64, Value)>,
) -> Result<Vec<(i64, Value)>, Error> {
    if page_translations(shell, page, &[target])?.is_empty() {
        return Ok(available);
    }
    let used = used_source_languages(shell, page, target)?;
    if used.is_empty() {
        return Ok(available);
    }
    Ok(available
        .into_iter()
        .filter(|(uid, _)| used.contains(uid))
        .collect())
}

/// Deleted and workspace restrictions of the user's workspace.
fn restrictions(shell: &Shell<'_, '_>) -> Restrictions {
    crate::record_list::translation::live_restrictions(shell)
}

/// `getUsedSourceLanguagesForPage()`.
fn used_source_languages(shell: &Shell<'_, '_>, page: i64, target: i64) -> Result<Vec<i64>, Error> {
    let utility = shell.utility();
    let Some(schema) = utility.schema("tt_content") else {
        return Ok(Vec::new());
    };
    let (Some(language_field), Some(source_field)) =
        (schema.language_field(), schema.translation_source_field())
    else {
        return Ok(Vec::new());
    };
    let mut query = shell.scope.database.query_builder(restrictions(shell));
    let pid = query.create_named_parameter(page);
    let language = query.create_named_parameter(target);
    let zero = query.create_named_parameter(0);
    let conditions = [
        query.expr().eq("pid", &pid),
        query.expr().eq(&language_field, &language),
        query.expr().gt(&source_field, &zero),
    ];
    query
        .select(&[source_field.as_str()])
        .from("tt_content", None);
    for condition in conditions {
        query.and_where(condition);
    }
    let mut sources: Vec<i64> = Vec::new();
    for row in query
        .fetch_all()
        .map_err(typo3_backend_utility::database_error)?
    {
        let row = typo3_authentication::row_to_array(&row);
        let source = get_int(&row, &source_field);
        if !sources.contains(&source) {
            sources.push(source);
        }
    }
    if sources.is_empty() {
        return Ok(Vec::new());
    }
    let mut restrictions = Restrictions::default();
    restrictions.add(Restriction::Deleted);
    let mut query = shell.scope.database.query_builder(restrictions);
    let placeholders = query.create_named_parameter_array(sources);
    let condition = query.expr().in_list("uid", &placeholders);
    query
        .select(&[language_field.as_str()])
        .from("tt_content", None)
        .and_where(condition);
    let mut used = Vec::new();
    for row in query
        .fetch_all()
        .map_err(typo3_backend_utility::database_error)?
    {
        let language = get_int(&typo3_authentication::row_to_array(&row), &language_field);
        if !used.contains(&language) {
            used.push(language);
        }
    }
    Ok(used)
}

/// `LocalizationRepository::getRecordTranslation()`: the translation of a record (with `pid`
/// filter when the record is given) in a language.
fn record_translation(
    shell: &Shell<'_, '_>,
    table: &str,
    row: Option<&Array>,
    uid: i64,
    language: i64,
) -> Result<Option<Array>, Error> {
    let utility = shell.utility();
    let Some(schema) = utility.schema(table) else {
        return Ok(None);
    };
    let (Some(language_field), Some(pointer_field)) = (
        schema.language_field(),
        schema.translation_origin_pointer_field(),
    ) else {
        return Ok(None);
    };
    if uid == 0 {
        return Ok(None);
    }
    let mut query = shell.scope.database.query_builder(restrictions(shell));
    let parent = translation_parent_constraint(
        &mut query,
        &pointer_field,
        schema.translation_source_field().as_deref(),
        uid,
    );
    let language_parameter = query.create_named_parameter(language);
    let language_condition = query.expr().eq(&language_field, &language_parameter);
    query
        .select_literal(vec!["*".into()])
        .from(table, None)
        .and_where(parent)
        .and_where(language_condition)
        .set_max_results(1);
    if let Some(row) = row
        && let Some(pid) = row.get(&Key::from("pid")).filter(|pid| !pid.is_null())
    {
        let pid = query.create_named_parameter(to_int(pid));
        let condition = query.expr().eq("pid", &pid);
        query.and_where(condition);
    }
    let found = query
        .fetch_one()
        .map_err(typo3_backend_utility::database_error)?
        .map(|row| typo3_authentication::row_to_array(&row));
    Ok(found.filter(|row| get_int(row, "t3ver_state") != 2))
}

/// `createTranslationParentConstraint()`.
fn translation_parent_constraint(
    query: &mut typo3_database::QueryBuilder<'_>,
    pointer_field: &str,
    source_field: Option<&str>,
    uid: i64,
) -> String {
    let uid_parameter = query.create_named_parameter(uid);
    let pointer = query.expr().eq(pointer_field, &uid_parameter);
    let Some(source_field) = source_field else {
        return pointer;
    };
    let zero = query.create_named_parameter(0);
    let expression = query.expr();
    expression.or(vec![
        expression.eq(source_field, &uid_parameter),
        expression.and(vec![expression.eq(source_field, &zero), pointer]),
    ])
}

/// `LocalizationRepository::getPageTranslations()`: the translations by language.
fn page_translations(
    shell: &Shell<'_, '_>,
    page: i64,
    languages: &[i64],
) -> Result<Vec<(i64, Array)>, Error> {
    if page == 0 {
        return Ok(Vec::new());
    }
    let utility = shell.utility();
    let Some(schema) = utility.schema("pages") else {
        return Ok(Vec::new());
    };
    let (Some(language_field), Some(pointer_field)) = (
        schema.language_field(),
        schema.translation_origin_pointer_field(),
    ) else {
        return Ok(Vec::new());
    };
    let mut query = shell.scope.database.query_builder(restrictions(shell));
    let parameter = query.create_named_parameter(page);
    let condition = query.expr().eq(&pointer_field, &parameter);
    query
        .select_literal(vec!["*".into()])
        .from("pages", None)
        .and_where(condition);
    if !languages.is_empty() {
        let placeholders = query.create_named_parameter_array(languages.to_vec());
        let condition = query.expr().in_list(&language_field, &placeholders);
        query.and_where(condition);
    }
    let mut out: Vec<(i64, Array)> = Vec::new();
    for row in query
        .fetch_all()
        .map_err(typo3_backend_utility::database_error)?
    {
        let row = typo3_authentication::row_to_array(&row);
        if get_int(&row, "t3ver_state") != 2 {
            let language = get_int(&row, &language_field);
            match out.iter_mut().find(|(existing, _)| *existing == language) {
                Some(entry) => entry.1 = row,
                None => out.push((language, row)),
            }
        }
    }
    Ok(out)
}

/// `detectExistingLocalizationMode()`.
fn existing_mode(shell: &Shell<'_, '_>, page: i64, target: i64) -> Result<Option<Mode>, Error> {
    let utility = shell.utility();
    let Some(schema) = utility.schema("tt_content") else {
        return Ok(None);
    };
    let (Some(language_field), Some(pointer_field)) = (
        schema.language_field(),
        schema.translation_origin_pointer_field(),
    ) else {
        return Ok(None);
    };
    let mut query = shell.scope.database.query_builder(restrictions(shell));
    let pid = query.create_named_parameter(page);
    let language = query.create_named_parameter(target);
    let conditions = [
        query.expr().eq("pid", &pid),
        query.expr().eq(&language_field, &language),
    ];
    query
        .select(&[pointer_field.as_str()])
        .from("tt_content", None);
    for condition in conditions {
        query.and_where(condition);
    }
    let rows = query
        .fetch_all()
        .map_err(typo3_backend_utility::database_error)?;
    if rows.is_empty() {
        return Ok(None);
    }
    let connected = rows
        .iter()
        .any(|row| get_int(&typo3_authentication::row_to_array(row), &pointer_field) > 0);
    Ok(Some(if connected {
        Mode::Translate
    } else {
        Mode::Copy
    }))
}

/// `getModes()`.
pub(crate) fn get_modes(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    if !all_set(request, &["recordType", "recordUid", "targetLanguage"]) {
        return Ok(empty(400));
    }
    let table = string_parameter(request, "recordType");
    let uid = int_parameter(request, "recordUid");
    let target = int_parameter(request, "targetLanguage");
    let page = match page_of(&shell, &table, uid)? {
        Ok(page) => page,
        Err(response) => return Ok(response),
    };
    if !has_localization_access(&shell, page, &table)? {
        return Ok(empty(403));
    }
    let utility = shell.utility();
    let page_ts_config = typo3_backend_utility::tsconfig::pages_ts_config(&utility, page)?;
    let schema = utility
        .schema(&table)
        .ok_or_else(|| Error::unsupported("records of tables without TCA"))?;
    if !schema.is_language_aware() {
        return Ok(empty(400));
    }
    let option = |name: &str| {
        crate::php::path(
            &page_ts_config,
            &["mod.", "web_layout.", "localization.", name],
        )
        .is_none_or(Value::to_bool)
    };
    let mut modes: Vec<Mode> = [Mode::Copy, Mode::Translate]
        .into_iter()
        .filter(|mode| match mode {
            Mode::Copy => option("enableCopy") && schema.translation_source_field().is_some(),
            Mode::Translate => option("enableTranslate"),
        })
        .collect();
    if (table == "pages" || table == "tt_content")
        && let Some(existing) = existing_mode(&shell, page, target)?
    {
        modes.retain(|mode| *mode == existing);
    }
    // by priority: translate before copy
    modes.sort_by_key(|mode| match mode {
        Mode::Translate => 0,
        Mode::Copy => 1,
    });
    let mut list = Array::new();
    for mode in modes {
        list.push(Value::Array(
            [
                ("key", Value::from(mode.value())),
                ("label", Value::from(shell.sl(mode.label())?)),
                ("description", Value::from(shell.sl(mode.description())?)),
                ("iconIdentifier", Value::from(mode.icon_identifier())),
            ]
            .into_iter()
            .collect(),
        ));
    }
    Ok(json(Value::Array(list), 200))
}

/// `getHandlers()`: the manual handler, which is always available.
pub(crate) fn get_handlers(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    if !all_set(
        request,
        &[
            "recordType",
            "recordUid",
            "sourceLanguage",
            "targetLanguage",
            "mode",
        ],
    ) {
        return Ok(empty(400));
    }
    if Mode::from_value(&string_parameter(request, "mode")).is_none() {
        let error: Array = [("error", Value::from("Invalid localization mode"))]
            .into_iter()
            .collect();
        return Ok(json(Value::Array(error), 400));
    }
    let table = string_parameter(request, "recordType");
    let uid = int_parameter(request, "recordUid");
    let page = match page_of(&shell, &table, uid)? {
        Ok(page) => page,
        Err(response) => return Ok(response),
    };
    if !has_localization_access(&shell, page, &table)? {
        return Ok(empty(403));
    }
    let handler: Array = [
        ("identifier", Value::from("manual")),
        (
            "label",
            Value::from(shell.sl("backend.wizards.localization:handler.manual.label")?),
        ),
        (
            "description",
            Value::from(shell.sl("backend.wizards.localization:handler.manual.description")?),
        ),
        ("iconIdentifier", Value::from("actions-translate")),
    ]
    .into_iter()
    .collect();
    Ok(json(
        Value::Array([Value::Array(handler)].into_iter().collect()),
        200,
    ))
}

/// `getContent()`: the records of the source language not yet translated, by column of the
/// backend layout.
pub(crate) fn get_content(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    if !all_set(request, &["pageUid", "targetLanguage", "sourceLanguage"]) {
        return Ok(empty(400));
    }
    let page = int_parameter(request, "pageUid");
    let target = int_parameter(request, "targetLanguage");
    let source = int_parameter(request, "sourceLanguage");
    let utility = shell.utility();
    let clause = utility.page_perms_clause(1);
    if typo3_backend_utility::record::read_page_access(&utility, page, &clause)?.is_none() {
        return Ok(empty(403));
    }
    let cache = BackendLayoutCache::default();
    let mut records: Vec<(i64, Vec<Value>)> = Vec::new();
    for row in records_to_copy(&shell, page, target, source)? {
        if get_int(&row, "t3ver_state") == 2 {
            continue;
        }
        let col_pos = get_int(&row, "colPos");
        if !is_ctype_allowed_in_col_pos_by_page(
            &shell,
            &cache,
            &get_string(&row, "CType"),
            col_pos,
            page,
        )? {
            continue;
        }
        let title = typo3_backend_utility::record::get_record_title(
            &utility,
            "tt_content",
            &row,
            false,
            true,
        )?;
        let icon = scope
            .backend
            .icon_factory
            .get_icon_for_record("tt_content", &row, IconSize::Small)
            .map_err(crate::view::fluid_error)?;
        let entry = Value::Array(
            [
                ("icon", Value::from(icon.identifier())),
                (
                    "title",
                    Value::from(typo3_backend_utility::record::crop_to_title_length(
                        &utility, &title, 0,
                    )),
                ),
                (
                    "uid",
                    row.get(&Key::from("uid")).cloned().unwrap_or(Value::Null),
                ),
            ]
            .into_iter()
            .collect(),
        );
        match records
            .iter_mut()
            .find(|(existing, _)| *existing == col_pos)
        {
            Some((_, list)) => list.push(entry),
            None => records.push((col_pos, vec![entry])),
        }
    }
    let layout = backend_layout_for_page(&shell, &cache, page)?;
    let mut columns: Vec<(i64, String)> = Vec::new();
    for (col_pos, label) in layout.used_columns().iter() {
        columns.push((to_int(&key_value(col_pos)), shell.sl(&to_string(label))?));
    }
    let element_count: usize = records.iter().map(|(_, list)| list.len()).sum();
    let mut rows: Vec<(Key, Value)> = layout
        .rows()
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    rows.sort_by(|(a, _), (b, _)| typo3_php::sort::compare_keys(a, b).cmp(&0));
    let mut layout_rows = Array::new();
    for (_, row) in rows {
        let mut layout_columns = Array::new();
        if let Value::Array(row) = &row
            && let Some(Value::Array(row_columns)) = row.get(&Key::from("columns."))
        {
            for column in row_columns.values() {
                let Value::Array(column) = column else {
                    continue;
                };
                let Some(col_pos) = column.get(&Key::from("colPos")) else {
                    continue;
                };
                let col_pos = to_int(col_pos);
                let label = columns
                    .iter()
                    .find(|(position, _)| *position == col_pos)
                    .map(|(_, label)| Value::from(label.as_str()))
                    .or_else(|| column.get(&Key::from("name")).cloned())
                    .unwrap_or(Value::Null);
                let column_records = records
                    .iter()
                    .find(|(position, _)| *position == col_pos)
                    .map(|(_, list)| list.iter().cloned().collect())
                    .unwrap_or_default();
                let span = |name: &str| column.get(&Key::from(name)).map(to_int).unwrap_or(1);
                layout_columns.push(Value::Array(
                    [
                        ("position", Value::Int(col_pos)),
                        ("label", label),
                        ("records", Value::Array(column_records)),
                        ("colspan", Value::Int(span("colspan"))),
                        ("rowspan", Value::Int(span("rowspan"))),
                        (
                            "identifier",
                            column
                                .get(&Key::from("identifier"))
                                .cloned()
                                .unwrap_or(Value::Null),
                        ),
                    ]
                    .into_iter()
                    .collect(),
                ));
            }
        }
        layout_rows.push(Value::Array(
            [("columns", Value::Array(layout_columns))]
                .into_iter()
                .collect(),
        ));
    }
    let structure: Array = [
        ("type", Value::from("layout")),
        ("title", Value::from(layout.title.as_str())),
        ("identifier", Value::from(layout.identifier.as_str())),
        ("colCount", Value::Int(layout.col_count())),
        (
            "rowCount",
            Value::Int(get_int(&layout.structure, "rowCount")),
        ),
        ("elementCount", Value::Int(element_count as i64)),
        ("rows", Value::Array(layout_rows)),
    ]
    .into_iter()
    .collect();
    Ok(json(
        Value::Array([("layout", Value::Array(structure))].into_iter().collect()),
        200,
    ))
}

fn key_value(key: &Key) -> Value {
    match key {
        Key::Int(i) => Value::Int(*i),
        Key::String(s) => Value::String(s.clone()),
    }
}

/// `LocalizationRepository::getRecordsToCopyDatabaseResult()`.
fn records_to_copy(
    shell: &Shell<'_, '_>,
    page: i64,
    target: i64,
    source: i64,
) -> Result<Vec<Array>, Error> {
    let mut query = shell.scope.database.query_builder(restrictions(shell));
    let language = query.create_named_parameter(target);
    let pid = query.create_named_parameter(page);
    let conditions = [
        query.expr().eq("sys_language_uid", &language),
        query.expr().eq("pid", &pid),
    ];
    query.select(&["l10n_source"]).from("tt_content", None);
    for condition in conditions {
        query.and_where(condition);
    }
    let mut original_uids: Vec<i64> = Vec::new();
    // `while ($origUid = $statement->fetchOne())` stops at the first empty value
    for row in query
        .fetch_all()
        .map_err(typo3_backend_utility::database_error)?
    {
        let value = typo3_authentication::row_to_array(&row)
            .get(&Key::from("l10n_source"))
            .cloned()
            .unwrap_or(Value::Null);
        if !value.to_bool() {
            break;
        }
        original_uids.push(to_int(&value));
    }
    let mut query = shell.scope.database.query_builder(restrictions(shell));
    let language = query.create_named_parameter(source);
    let pid = query.create_named_parameter(page);
    let conditions = [
        query.expr().eq("sys_language_uid", &language),
        query.expr().eq("pid", &pid),
    ];
    query
        .select_literal(vec!["*".into()])
        .from("tt_content", None);
    for condition in conditions {
        query.and_where(condition);
    }
    query.order_by("sorting", Order::Asc);
    if !original_uids.is_empty() {
        let placeholders = query.create_named_parameter_array(original_uids);
        let condition = query.expr().not_in_list("uid", &placeholders);
        query.and_where(condition);
    }
    Ok(query
        .fetch_all()
        .map_err(typo3_backend_utility::database_error)?
        .iter()
        .map(typo3_authentication::row_to_array)
        .collect())
}

/// A `LocalizationResult` as JSON: success with a finisher, or the errors.
fn result(
    shell: &Shell<'_, '_>,
    finisher: Result<(&str, Array), Vec<String>>,
) -> Result<Value, Error> {
    let mut data: Array = Array::new();
    match finisher {
        Ok((identifier, finisher_data)) => {
            data.insert("success", true);
            let prefix = "backend.wizards.localization:localization_wizard.finisher.";
            let labels: Array = [
                (
                    "successTitle",
                    Value::from(shell.sl(&format!("{prefix}{identifier}.success.title"))?),
                ),
                (
                    "successDescription",
                    Value::from(shell.sl(&format!("{prefix}{identifier}.success.description"))?),
                ),
            ]
            .into_iter()
            .collect();
            data.insert(
                "finisher",
                Value::Array(
                    [
                        ("identifier", Value::from(identifier)),
                        (
                            "module",
                            Value::from(format!(
                                "@typo3/backend/wizard/finisher/{identifier}-finisher.js"
                            )),
                        ),
                        ("data", Value::Array(finisher_data)),
                        ("labels", Value::Array(labels)),
                    ]
                    .into_iter()
                    .collect(),
                ),
            );
        }
        Err(errors) => {
            data.insert("success", false);
            if !errors.is_empty() {
                data.insert(
                    "errors",
                    Value::Array(errors.into_iter().map(Value::from).collect()),
                );
            }
        }
    }
    Ok(Value::Array(data))
}

/// The redirect finisher of a URL.
fn redirect(url: String) -> (&'static str, Array) {
    (
        "redirect",
        [("url", Value::from(url))].into_iter().collect(),
    )
}

/// `localize()`.
pub(crate) fn localize(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let body = request.body.clone().unwrap_or_default();
    let field = |name: &str| body.get(&Key::from(name)).filter(|v| !v.is_null()).cloned();
    let data = match field("data") {
        Some(Value::Array(data)) => data,
        _ => Array::new(),
    };
    let data_field = |name: &str| data.get(&Key::from(name)).filter(|v| !v.is_null()).cloned();
    let (Some(table), Some(uid), Some(source), Some(target), Some(mode)) = (
        field("recordType"),
        field("recordUid"),
        data_field("sourceLanguage"),
        data_field("targetLanguage"),
        data_field("localizationMode"),
    ) else {
        return Ok(empty(400));
    };
    let table = to_string(&table);
    let uid = to_int(&uid);
    let _source = to_int(&source);
    let target = to_int(&target);
    let mode_identifier = to_string(&mode);
    let page = match page_of(&shell, &table, uid)? {
        Ok(page) => page,
        Err(response) => return Ok(response),
    };
    if !has_localization_access(&shell, page, &table)? {
        return Ok(empty(403));
    }
    let mut additional = data.clone();
    for key in [
        "sourceLanguage",
        "targetLanguage",
        "localizationMode",
        "localizationHandler",
    ] {
        additional.remove(&Key::from(key));
    }
    let Some(mode) = Mode::from_value(&mode_identifier) else {
        let mut response = Response::new(400);
        response.headers.set(
            "Content-Type",
            vec!["application/json; charset=utf-8".into()],
        );
        response.body = format!("Invalid localization mode \"{mode_identifier}\" called.");
        return Ok(response);
    };
    let return_url = crate::simple_data_handler::sanitize_local_url(
        &field("returnUrl")
            .map(|v| to_string(&v))
            .unwrap_or_default(),
        request,
        &scope.instance.environment,
    );
    let return_url = (!return_url.is_empty()).then_some(return_url);
    let outcome = if table == "pages" {
        localize_page(&shell, mode, uid, target, &additional)
    } else {
        localize_record(&shell, mode, &table, uid, target, return_url)
    };
    let outcome = match outcome {
        Ok(outcome) => outcome,
        Err(Error::Exception { message, .. }) => Err(vec![message]),
        Err(error) => return Err(error),
    };
    Ok(json(result(&shell, outcome)?, 200))
}

type Outcome = std::result::Result<(&'static str, Array), Vec<String>>;

/// Runs a command map; the error log of the DataHandler and its merged copy mapping.
fn run_commands(shell: &Shell<'_, '_>, cmd: Array) -> Result<(Vec<String>, Array), Error> {
    with_data_handler(shell, |data_handler| {
        data_handler
            .start(Array::new(), cmd)
            .map_err(data_handler_error)?;
        data_handler.process_cmdmap().map_err(data_handler_error)?;
        Ok((
            data_handler.error_log().to_vec(),
            data_handler.state.copy_mapping_array_merged.clone(),
        ))
    })
}

/// `ManualLocalizationHandler::processPageLocalization()`.
fn localize_page(
    shell: &Shell<'_, '_>,
    mode: Mode,
    page: i64,
    target: i64,
    additional: &Array,
) -> Result<Outcome, Error> {
    let selected = match additional.get(&Key::from("selectedRecordUids")) {
        Some(Value::Array(selected)) => selected.values().cloned().collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    let mut cmd = Array::new();
    if page_translations(shell, page, &[target])?.is_empty() {
        let mut command = Array::new();
        command.insert("localize", target);
        let mut records = Array::new();
        records.insert(Key::Int(page), Value::Array(command));
        cmd.insert("pages", Value::Array(records));
    }
    if !selected.is_empty() {
        let mut records = Array::new();
        for uid in selected {
            let mut command = Array::new();
            command.insert(mode.data_handler_command(), target);
            records.insert(Key::Int(to_int(&uid)), Value::Array(command));
        }
        cmd.insert("tt_content", Value::Array(records));
    }
    if cmd.is_empty() {
        return Ok(Ok(("noop", Array::new())));
    }
    let (errors, _) = run_commands(shell, cmd)?;
    if !errors.is_empty() {
        return Ok(Err(errors));
    }
    let parameters: Array = [
        ("id", Value::Int(page)),
        (
            "languages",
            Value::Array([Value::Int(target)].into_iter().collect()),
        ),
    ]
    .into_iter()
    .collect();
    Ok(Ok(redirect(shell.uri("web_layout", &parameters)?)))
}

/// `ManualLocalizationHandler::processSingleRecordLocalization()`.
fn localize_record(
    shell: &Shell<'_, '_>,
    mode: Mode,
    table: &str,
    uid: i64,
    target: i64,
    return_url: Option<String>,
) -> Result<Outcome, Error> {
    if record(shell, table, uid)?.is_none() {
        return Ok(Err(vec![typo3_backend_utility::php::sprintf(
            &shell.sl("backend.wizards.localization:error.recordNotFound")?,
            &[&uid.to_string(), table],
        )]));
    }
    if record_translation(shell, table, None, uid, target)?.is_some() {
        return Ok(Ok(("noop", Array::new())));
    }
    let mut command = Array::new();
    command.insert(mode.data_handler_command(), target);
    let mut records = Array::new();
    records.insert(Key::Int(uid), Value::Array(command));
    let cmd: Array = [(table, Value::Array(records))].into_iter().collect();
    let (errors, mapping) = run_commands(shell, cmd)?;
    if !errors.is_empty() {
        return Ok(Err(errors));
    }
    let mut new_uid = crate::php::path(&mapping, &[table, &uid.to_string()]).map(to_int);
    if new_uid.is_none() {
        new_uid =
            record_translation(shell, table, None, uid, target)?.map(|row| get_int(&row, "uid"));
    }
    let url = match new_uid {
        Some(new_uid) => redirect_url(shell, table, new_uid, target, return_url)?,
        None => None,
    };
    Ok(Ok(match url {
        Some(url) => redirect(url),
        None => ("reload", Array::new()),
    }))
}

/// `generateRedirectUrl()` of a record: FormEngine for the translation.
fn redirect_url(
    shell: &Shell<'_, '_>,
    table: &str,
    uid: i64,
    target: i64,
    return_url: Option<String>,
) -> Result<Option<String>, Error> {
    let Some(row) = record(shell, table, uid)? else {
        return Ok(None);
    };
    let Some(pid) = row.get(&Key::from("pid")).filter(|pid| !pid.is_null()) else {
        return Ok(None);
    };
    let mut return_url = return_url;
    if return_url.is_none() && table == "sys_file_metadata" {
        // a missing or inaccessible file falls back to the default return URL
        let fal = crate::fal::fal(shell)?;
        let file = row.get(&Key::from("file")).map_or(0, to_int);
        if let Ok(file) = typo3_resource::factory::get_file_object(&fal.fal, file, None)
            && let Ok(parent) = file.parent_folder(&fal.fal)
        {
            return_url = Some(shell.uri(
                "media_management",
                &[("id", Value::from(parent.combined_identifier()))]
                    .into_iter()
                    .collect(),
            )?);
        }
    }
    let return_url = match return_url {
        Some(url) => url,
        None => {
            let parameters: Array = [
                ("id", pid.clone()),
                (
                    "languages",
                    Value::Array([Value::Int(target)].into_iter().collect()),
                ),
            ]
            .into_iter()
            .collect();
            shell.uri("web_layout", &parameters)?
        }
    };
    let mut records = Array::new();
    records.insert(Key::Int(uid), Value::from("edit"));
    let edit: Array = [(table, Value::Array(records))].into_iter().collect();
    let parameters: Array = [
        ("edit", Value::Array(edit)),
        ("returnUrl", Value::from(return_url)),
    ]
    .into_iter()
    .collect();
    Ok(Some(shell.uri("record_edit", &parameters)?))
}
