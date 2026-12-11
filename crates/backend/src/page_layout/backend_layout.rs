//! Backend layouts: `BackendLayout`, `BackendLayoutView` (the layout of a page by its
//! `backend_layout` and the `backend_layout_next_level` of its root line, the configuration of a
//! column, allowed content types) and the data providers `DefaultDataProvider` (the default
//! layout and `backend_layout` records) and `PageTsBackendLayoutDataProvider`
//! (`mod.web_layout.BackendLayouts`).

use std::rc::Rc;

use typo3_backend_utility::php::{get, get_int, get_string, trim_explode};
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::php::{to_int, to_string};
use crate::shell::Shell;

/// `DefaultDataProvider::DEFAULT_COLUMNS_LAYOUT`.
const DEFAULT_COLUMNS_LAYOUT: &str = "
\t\tbackend_layout {
\t\t\tcolCount = 1
\t\t\trowCount = 1
\t\t\trows {
\t\t\t\t1 {
\t\t\t\t\tcolumns {
\t\t\t\t\t\t1 {
\t\t\t\t\t\t\tname = LLL:EXT:frontend/Resources/Private/Language/locallang_ttc.xlf:colPos.I.1
\t\t\t\t\t\t\tcolPos = 0
\t\t\t\t\t\t\tidentifier = main
\t\t\t\t\t\t}
\t\t\t\t\t}
\t\t\t\t}
\t\t\t}
\t\t}
\t\t";

/// `BackendLayout`.
#[derive(Debug, Clone)]
pub(crate) struct BackendLayout {
    pub identifier: String,
    pub title: String,
    /// `getStructure()`.
    pub structure: Array,
}

impl BackendLayout {
    /// `BackendLayout::create()` with a TypoScript configuration.
    fn create(identifier: &str, title: &str, configuration: &str) -> Result<Self, Error> {
        if identifier.contains("__") {
            return Err(Error::exception(
                "UnexpectedValueException",
                1381597630,
                format!("Identifier \"{identifier}\" must not contain \"__\""),
            ));
        }
        Ok(Self {
            identifier: identifier.to_string(),
            title: title.to_string(),
            structure: parse_structure(configuration)?,
        })
    }

    /// `getIdentifierCleaned()`.
    pub fn identifier_cleaned(&self) -> String {
        self.identifier
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect::<String>()
            .to_lowercase()
    }

    /// `getUsedColumns()`: colPos => name.
    pub fn used_columns(&self) -> Array {
        match self.structure.get(&Key::from("usedColumns")) {
            Some(Value::Array(columns)) => columns.clone(),
            _ => Array::new(),
        }
    }

    /// `getColCount()`.
    pub fn col_count(&self) -> i64 {
        get_int(&self.structure, "colCount")
    }

    /// `getColumnPositionNumbers()`: the `colPos` values as configured.
    pub fn column_position_numbers(&self) -> Vec<Value> {
        match self.structure.get(&Key::from("__colPosList")) {
            Some(Value::Array(list)) => list.values().cloned().collect(),
            _ => Vec::new(),
        }
    }

    /// `__config.backend_layout..rows.` of the structure.
    pub fn rows(&self) -> Array {
        match crate::php::path(&self.structure, &["__config", "backend_layout.", "rows."]) {
            Some(Value::Array(rows)) => rows.clone(),
            _ => Array::new(),
        }
    }
}

/// `TypoScriptStringFactory::parseFromStringWithIncludes()` as array with dots.
fn parse_typoscript(source: &str) -> Result<Array, Error> {
    if source.lines().any(|line| {
        let line = line.trim_start();
        line.starts_with("@import")
            || line.starts_with("<INCLUDE_TYPOSCRIPT")
            || line.starts_with('[')
    }) {
        return Err(Error::unsupported(
            "includes and conditions in backend layouts",
        ));
    }
    let ast =
        typo3_typoscript::parse(source, &std::collections::HashMap::new()).map_err(|error| {
            Error::exception(
                "TYPO3\\CMS\\Core\\TypoScript\\Exception",
                error.code as i64,
                error.message,
            )
        })?;
    Ok(typo3_authentication::typoscript_array(&ast.to_array()))
}

/// `BackendLayoutView::parseStructure()`.
fn parse_structure(configuration: &str) -> Result<Array, Error> {
    let config = parse_typoscript(configuration)?;
    let mut items = Array::new();
    let mut col_pos_list = Array::new();
    let mut used_columns = Array::new();
    let layout = match config.get(&Key::from("backend_layout.")) {
        Some(Value::Array(layout)) => layout.clone(),
        _ => Array::new(),
    };
    if let Some(Value::Array(rows)) = layout.get(&Key::from("rows."))
        && !rows.is_empty()
    {
        for row in typo3_php::sort::ksort(rows).values() {
            let Value::Array(row) = row else { continue };
            let Some(Value::Array(columns)) = row.get(&Key::from("columns.")) else {
                continue;
            };
            if columns.is_empty() {
                continue;
            }
            for column in columns.values() {
                let Value::Array(column) = column else {
                    continue;
                };
                let Some(col_pos) = column.get(&Key::from("colPos")) else {
                    continue;
                };
                let name = column
                    .get(&Key::from("name"))
                    .cloned()
                    .unwrap_or(Value::Null);
                items.push(Value::Array(
                    [
                        ("label", name.clone()),
                        ("value", col_pos.clone()),
                        ("icon", Value::Null),
                    ]
                    .into_iter()
                    .collect(),
                ));
                col_pos_list.push(col_pos.clone());
                used_columns.insert(Key::Int(to_int(col_pos)), name);
            }
        }
    }
    let mut structure = Array::new();
    structure.insert("config", configuration);
    structure.insert("__config", Value::Array(config));
    structure.insert("__items", Value::Array(items));
    structure.insert("__colPosList", Value::Array(col_pos_list));
    structure.insert("usedColumns", Value::Array(used_columns));
    structure.insert("colCount", get_int(&layout, "colCount"));
    structure.insert("rowCount", get_int(&layout, "rowCount"));
    Ok(structure)
}

/// The runtime caches of `BackendLayoutView`.
#[derive(Default)]
pub(crate) struct BackendLayoutCache {
    layouts: std::cell::RefCell<std::collections::HashMap<i64, Rc<BackendLayout>>>,
}

/// `BackendLayoutView::getBackendLayoutForPage()`.
pub(crate) fn backend_layout_for_page(
    shell: &Shell<'_, '_>,
    cache: &BackendLayoutCache,
    page_id: i64,
) -> Result<Rc<BackendLayout>, Error> {
    if let Some(layout) = cache.layouts.borrow().get(&page_id) {
        return Ok(layout.clone());
    }
    let identifier = selected_combined_identifier(shell, page_id)?
        .filter(|identifier| !identifier.is_empty() && identifier != "0")
        .unwrap_or_else(|| "default".to_string());
    let layout = match backend_layout(shell, &identifier, page_id)? {
        Some(layout) => layout,
        None => backend_layout(shell, "default", page_id)?.ok_or_else(|| {
            Error::exception(
                "RuntimeException",
                1768151069,
                "Fallback to default backend layout failed",
            )
        })?,
    };
    let layout = Rc::new(layout);
    cache.layouts.borrow_mut().insert(page_id, layout.clone());
    Ok(layout)
}

/// `getSelectedCombinedIdentifier()` with `PageLayoutResolver::getLayoutIdentifierForPage()`:
/// `None` for "none".
fn selected_combined_identifier(
    shell: &Shell<'_, '_>,
    page_id: i64,
) -> Result<Option<String>, Error> {
    let root_line =
        typo3_authentication::user::be_root_line(&shell.scope.auth(), page_id, "", &[])?;
    let Some(page) = root_line.first() else {
        return Ok(None);
    };
    let mut parents: Vec<&Array> = root_line.iter().collect();
    parents.pop();
    let mut selected = get(page, "backend_layout")
        .map(to_string)
        .unwrap_or_default();
    if selected == "-1" {
        return Ok(None);
    }
    if selected.is_empty() || selected == "0" {
        for parent in parents.iter().skip(1) {
            selected = get(parent, "backend_layout_next_level")
                .map(to_string)
                .unwrap_or_default();
            if selected == "-1" {
                selected = "none".into();
                break;
            }
            if !selected.is_empty() && selected != "0" {
                break;
            }
        }
    }
    if selected == "0" || selected.is_empty() {
        selected = "default".into();
    }
    Ok(match selected.as_str() {
        "none" => None,
        "default" => Some("0".into()),
        _ => Some(selected),
    })
}

/// `DataProviderCollection::getBackendLayout()`.
fn backend_layout(
    shell: &Shell<'_, '_>,
    combined: &str,
    page_id: i64,
) -> Result<Option<BackendLayout>, Error> {
    let (provider, identifier) = match combined.split_once("__") {
        Some((provider, identifier)) => (provider, identifier),
        None => ("default", combined),
    };
    match provider {
        "default" => default_backend_layout(shell, identifier),
        "pagets" => page_ts_backend_layout(shell, identifier, page_id),
        _ => Ok(None),
    }
}

/// `DefaultDataProvider::getBackendLayout()`.
fn default_backend_layout(
    shell: &Shell<'_, '_>,
    identifier: &str,
) -> Result<Option<BackendLayout>, Error> {
    if identifier == "default" {
        return Ok(Some(BackendLayout::create(
            "default",
            "LLL:EXT:frontend/Resources/Private/Language/locallang_tca.xlf:pages.backend_layout.default",
            DEFAULT_COLUMNS_LAYOUT,
        )?));
    }
    let utility = shell.utility();
    let uid = to_int(&Value::from(identifier));
    let Some(data) =
        typo3_backend_utility::record::get_record_wsol(&utility, "backend_layout", uid, "*")?
    else {
        return Ok(None);
    };
    let references = shell
        .scope
        .instance
        .connection
        .fetch_all(
            "SELECT COUNT(*) AS \"count\" FROM \"sys_file_reference\" WHERE \"tablenames\" = 'backend_layout' AND \"fieldname\" = 'icon' AND \"uid_foreign\" = :uid AND \"deleted\" = 0",
            &[(":uid".into(), typo3_database::Value::Int(get_int(&data, "uid")))],
        )
        .map_err(typo3_authentication::database::database_error)?
        .first()
        .and_then(|row| row.get("count"))
        .map(typo3_database::Value::as_int)
        .unwrap_or(0);
    if references > 0 {
        return Err(Error::unsupported("icons of backend layouts"));
    }
    Ok(Some(BackendLayout::create(
        &get_string(&data, "uid"),
        &get_string(&data, "title"),
        &get_string(&data, "config"),
    )?))
}

/// `PageTsBackendLayoutDataProvider::getBackendLayout()`.
fn page_ts_backend_layout(
    shell: &Shell<'_, '_>,
    identifier: &str,
    page_id: i64,
) -> Result<Option<BackendLayout>, Error> {
    let utility = shell.utility();
    let ts_config = typo3_backend_utility::tsconfig::pages_ts_config(&utility, page_id)?;
    let Some(Value::Array(layouts)) =
        crate::php::path(&ts_config, &["mod.", "web_layout.", "BackendLayouts."])
    else {
        return Ok(None);
    };
    let mut found: Option<BackendLayout> = None;
    for (key, data) in layouts.iter() {
        let Value::Array(data) = data else {
            continue;
        };
        let key = match key {
            Key::String(s) => String::from_utf8_lossy(s).into_owned(),
            Key::Int(i) => i.to_string(),
        };
        let Some(Value::Array(config)) = crate::php::path(data, &["config."]) else {
            continue;
        };
        if !matches!(
            config.get(&Key::from("backend_layout.")),
            Some(Value::Array(_))
        ) {
            continue;
        }
        let uid = key[..key.len().saturating_sub(1)].to_string();
        if uid != identifier {
            continue;
        }
        let title = data
            .get(&Key::from("title"))
            .map(to_string)
            .unwrap_or_else(|| uid.clone());
        let mut source = String::new();
        for (path, value) in flatten(config, "") {
            source.push_str(&format!("{path} = {value}\r\n"));
        }
        found = Some(BackendLayout::create(&uid, &title, &source)?);
    }
    Ok(found)
}

/// `ArrayUtility::flatten()` without dots.
fn flatten(array: &Array, prefix: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (key, value) in array.iter() {
        let key = match key {
            Key::String(s) => String::from_utf8_lossy(s).trim_end_matches('.').to_string(),
            Key::Int(i) => i.to_string(),
        };
        match value {
            Value::Array(inner) => out.extend(flatten(inner, &format!("{prefix}{key}."))),
            other => out.push((format!("{prefix}{key}"), to_string(other))),
        }
    }
    out
}

/// `BackendLayoutView::getColPosConfigurationForPage()`.
pub(crate) fn col_pos_configuration(layout: &BackendLayout, col_pos: i64) -> Array {
    let listed = layout
        .column_position_numbers()
        .iter()
        .any(|value| to_int(value) == col_pos);
    if !listed {
        return Array::new();
    }
    for row in layout.rows().values() {
        let Value::Array(row) = row else { continue };
        let Some(Value::Array(columns)) = row.get(&Key::from("columns.")) else {
            continue;
        };
        for column in columns.values() {
            let Value::Array(column) = column else {
                continue;
            };
            let Some(value) = column.get(&Key::from("colPos")) else {
                continue;
            };
            if to_string(value).is_empty() || to_int(value) != col_pos {
                continue;
            }
            let mut configuration = column.clone();
            for (old, new) in [
                ("allowed.", "allowedContentTypes"),
                ("disallowed.", "disallowedContentTypes"),
            ] {
                if let Some(Value::Array(legacy)) = configuration.get(&Key::from(old)).cloned()
                    && legacy.get(&Key::from("CType")).is_some_and(Value::to_bool)
                    && configuration.get(&Key::from(new)).is_none()
                {
                    configuration.insert(
                        new,
                        legacy
                            .get(&Key::from("CType"))
                            .cloned()
                            .unwrap_or(Value::Null),
                    );
                }
            }
            return configuration;
        }
    }
    Array::new()
}

/// `BackendLayoutView::isCTypeAllowedInColPosByPage()`.
pub(crate) fn is_ctype_allowed_in_col_pos_by_page(
    shell: &Shell<'_, '_>,
    cache: &BackendLayoutCache,
    ctype: &str,
    col_pos: i64,
    page_id: i64,
) -> Result<bool, Error> {
    let layout = backend_layout_for_page(shell, cache, page_id)?;
    let configuration = col_pos_configuration(&layout, col_pos);
    if let Some(disallowed) =
        get(&configuration, "disallowedContentTypes").filter(|value| value.to_bool())
        && trim_explode(",", &to_string(disallowed), false)
            .iter()
            .any(|value| value == ctype)
    {
        return Ok(false);
    }
    if let Some(allowed) =
        get(&configuration, "allowedContentTypes").filter(|value| value.to_bool())
        && !trim_explode(",", &to_string(allowed), false)
            .iter()
            .any(|value| value == ctype)
    {
        return Ok(false);
    }
    Ok(true)
}

/// The items `BackendLayoutView::addBackendLayoutItems()` adds for a page: label, combined
/// identifier and icon of the layouts of the data providers (`default`, then `pagets`).
pub(crate) fn backend_layout_items(
    shell: &Shell<'_, '_>,
    page_id: i64,
    field: &str,
) -> Result<Vec<(String, String, String)>, Error> {
    let utility = shell.utility();
    let ts_config = typo3_backend_utility::tsconfig::pages_ts_config(&utility, page_id)?;
    let excluded = match crate::php::path(&ts_config, &["options.", "backendLayout.", "exclude"]) {
        Some(value) => trim_explode(",", &to_string(value), true),
        None => Vec::new(),
    };
    let mut items = Vec::new();
    // DefaultDataProvider::getLayoutData()
    let storage_pid = crate::php::path(&ts_config, &["TCEFORM.", "pages.", "_STORAGE_PID"])
        .filter(|value| value.to_bool())
        .map(to_int)
        .unwrap_or(0);
    let ts_config_id = |name: &str| {
        crate::php::path(
            &ts_config,
            &["TCEFORM.", "pages.", name, "PAGE_TSCONFIG_ID"],
        )
        .filter(|value| value.to_bool())
        .map(to_int)
        .unwrap_or(0)
    };
    let field_ts_config_id = match field {
        "backend_layout" => ts_config_id("backend_layout."),
        "backend_layout_next_level" => ts_config_id("backend_layout_next_level."),
        _ => 0,
    };
    let mut restrictions =
        typo3_database::Restrictions::default_container(shell.scope.globals.access_time());
    restrictions.add(typo3_database::Restriction::Workspace {
        workspace_id: 0,
        include_all_versioned_records: false,
    });
    let mut query = shell.scope.database.query_builder(restrictions);
    let id = query.create_named_parameter(field_ts_config_id);
    let zero = query.create_named_parameter(0);
    let storage = query.create_named_parameter(storage_pid);
    let zero2 = query.create_named_parameter(0);
    let id2 = query.create_named_parameter(field_ts_config_id);
    let storage2 = query.create_named_parameter(storage_pid);
    let id3 = query.create_named_parameter(field_ts_config_id);
    let zero3 = query.create_named_parameter(0);
    let page = query.create_named_parameter(page_id);
    let expression = query.expr();
    let pid = query.quote_identifier("backend_layout.pid");
    let condition = expression.or(vec![
        expression.and(vec![
            format!("{id} = {zero}"),
            format!("{storage} = {zero2}"),
        ]),
        expression.or(vec![
            format!("{pid} = {id2}"),
            format!("{pid} = {storage2}"),
        ]),
        expression.and(vec![format!("{id3} = {zero3}"), format!("{pid} = {page}")]),
    ]);
    query
        .select(&["*"])
        .from("backend_layout", None)
        .and_where(condition);
    if let Some(sorting) = utility
        .schema("backend_layout")
        .and_then(|schema| schema.sort_by_field())
    {
        query.order_by(&sorting, typo3_database::Order::Asc);
    }
    let mut records: indexmap::IndexMap<String, Array> = indexmap::IndexMap::new();
    for row in query
        .fetch_all()
        .map_err(typo3_authentication::database::database_error)?
    {
        let record = typo3_authentication::row_to_array(&row);
        let key = match get(&record, "t3ver_oid").filter(|value| value.to_bool()) {
            Some(oid) => to_string(oid),
            None => get_string(&record, "uid"),
        };
        records.insert(key, record);
    }
    for record in records.values() {
        let references = shell
            .scope
            .instance
            .connection
            .fetch_all(
                "SELECT COUNT(*) AS \"count\" FROM \"sys_file_reference\" WHERE \"tablenames\" = 'backend_layout' AND \"fieldname\" = 'icon' AND \"uid_foreign\" = :uid AND \"deleted\" = 0",
                &[(":uid".into(), typo3_database::Value::Int(get_int(record, "uid")))],
            )
            .map_err(typo3_authentication::database::database_error)?
            .first()
            .and_then(|row| row.get("count"))
            .map(typo3_database::Value::as_int)
            .unwrap_or(0);
        if references > 0 {
            return Err(Error::unsupported("icons of backend layouts"));
        }
        let identifier = get_string(record, "uid");
        check_identifier(&identifier)?;
        if !excluded.contains(&identifier) {
            items.push((get_string(record, "title"), identifier, String::new()));
        }
    }
    // PageTsBackendLayoutDataProvider::addBackendLayouts()
    if let Some(Value::Array(layouts)) =
        crate::php::path(&ts_config, &["mod.", "web_layout.", "BackendLayouts."])
        && !layouts.is_empty()
    {
        let mut generated: indexmap::IndexMap<String, (String, String)> = indexmap::IndexMap::new();
        for (key, data) in layouts.iter() {
            let Value::Array(data) = data else { continue };
            let Some(Value::Array(config)) = crate::php::path(data, &["config."]) else {
                continue;
            };
            if !matches!(
                config.get(&Key::from("backend_layout.")),
                Some(Value::Array(_))
            ) {
                continue;
            }
            let key = match key {
                Key::String(s) => String::from_utf8_lossy(s).into_owned(),
                Key::Int(i) => i.to_string(),
            };
            let uid = key[..key.len().saturating_sub(1)].to_string();
            let title = data
                .get(&Key::from("title"))
                .map(to_string)
                .unwrap_or_else(|| uid.clone());
            let icon = data
                .get(&Key::from("icon"))
                .map(to_string)
                .unwrap_or_default();
            let mut source = String::new();
            for (path, value) in flatten(config, "") {
                source.push_str(&format!("{path} = {value}\r\n"));
            }
            check_identifier(&uid)?;
            generated.insert(uid, (title, icon));
        }
        for (uid, (title, icon)) in generated {
            let identifier = format!("pagets__{uid}");
            if !excluded.contains(&identifier) {
                items.push((title, identifier, icon));
            }
        }
    }
    Ok(items)
}

/// `getColPosConfigurationForPage()` with the backend layout of the page, as the content
/// element restriction hook of the DataHandler reads it.
pub(crate) fn column_configuration_of_page(
    shell: &Shell<'_, '_>,
    page_id: i64,
    col_pos: i64,
) -> Result<Option<Array>, Error> {
    let layout = backend_layout_for_page(shell, &BackendLayoutCache::default(), page_id)?;
    Ok(Some(col_pos_configuration(&layout, col_pos)))
}

/// The identifier check of `BackendLayout::setIdentifier()`.
fn check_identifier(identifier: &str) -> Result<(), Error> {
    if identifier.contains("__") {
        return Err(Error::exception(
            "UnexpectedValueException",
            1381597630,
            format!("Identifier \"{identifier}\" must not contain \"__\""),
        ));
    }
    Ok(())
}
