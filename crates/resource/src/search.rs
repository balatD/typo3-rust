//! `Search\FileSearchDemand`, `FileSearchQuery` with its restrictions and the search results
//! (`FileSearchResult`, `DriverFilteredSearchResult`).

use std::rc::Rc;

use crate::file::File;
use crate::filter::{FilterResult, NameFilter};
use crate::folder::{FilterMode, Folder};
use crate::index::file_index_repository::escape_like_wildcards;
use crate::storage::ResourceStorage;
use crate::values::int_at;
use crate::{Error, Fal, class, factory};

/// `FileSearchDemand`.
#[derive(Debug, Clone, Default)]
pub struct FileSearchDemand {
    pub search_term: Option<String>,
    pub folder: Option<Folder>,
    pub first_result: Option<i64>,
    pub max_results: Option<i64>,
    /// Table → fields.
    pub search_fields: Option<Vec<(String, Vec<String>)>>,
    /// Table, field, direction.
    pub orderings: Option<Vec<(String, String, String)>>,
    pub recursive: bool,
}

impl FileSearchDemand {
    pub fn create() -> Self {
        Self::default()
    }

    pub fn for_search_term(term: &str) -> Self {
        Self {
            search_term: Some(term.to_string()),
            ..Self::default()
        }
    }

    pub fn with_folder(&self, folder: Folder) -> Self {
        Self {
            folder: Some(folder),
            ..self.clone()
        }
    }

    pub fn with_recursive(&self) -> Self {
        Self {
            recursive: true,
            ..self.clone()
        }
    }

    pub fn with_start_result(&self, first: i64) -> Self {
        Self {
            first_result: Some(first),
            ..self.clone()
        }
    }

    pub fn with_max_results(&self, max: i64) -> Self {
        Self {
            max_results: Some(max),
            ..self.clone()
        }
    }

    pub fn add_search_field(&self, table: &str, field: &str) -> Self {
        let mut demand = self.clone();
        let fields = demand.search_fields.get_or_insert_with(Vec::new);
        match fields.iter_mut().find(|(existing, _)| existing == table) {
            Some((_, list)) => list.push(field.to_string()),
            None => fields.push((table.to_string(), vec![field.to_string()])),
        }
        demand
    }

    pub fn add_ordering(&self, table: &str, field: &str, direction: &str) -> Self {
        let mut demand = self.clone();
        demand.orderings.get_or_insert_with(Vec::new).push((
            table.to_string(),
            field.to_string(),
            direction.to_string(),
        ));
        demand
    }
}

/// `FieldTypeInterface::isSearchable()` of a TCA column.
fn is_searchable(config: &serde_json::Value) -> bool {
    let searchable = || {
        config
            .get("searchable")
            .is_none_or(typo3_core::tca::php_bool)
    };
    match config
        .get("type")
        .and_then(|t| t.as_str())
        .unwrap_or_default()
    {
        "input" | "email" | "color" | "flex" | "json" | "link" | "slug" | "text" | "uuid" => {
            searchable()
        }
        "datetime" => {
            config
                .get("dbType")
                .and_then(|t| t.as_str())
                .is_none_or(str::is_empty)
                && searchable()
        }
        "number" => config.get("format").and_then(|f| f.as_str()) == Some("integer"),
        _ => false,
    }
}

/// `SearchableSchemaFieldsCollector::getFields()`.
fn searchable_fields(fal: &Fal, table: &str, only: &[String]) -> Vec<String> {
    let Some(columns) = fal.tca.columns(table) else {
        return Vec::new();
    };
    columns
        .iter()
        .filter(|(name, column)| {
            (only.is_empty() || only.contains(name))
                && column.get("config").is_some_and(is_searchable)
        })
        .map(|(name, _)| name.clone())
        .collect()
}

/// The condition of `FolderRestriction` (storage and folder hashes or identifier prefix).
fn folder_condition(
    fal: &Fal,
    folder: &Folder,
    recursive: bool,
    quote: &dyn Fn(&str) -> String,
) -> Result<String, Error> {
    let storage = folder.storage();
    let mut parts = vec![format!("sys_file.storage = {}", storage.uid())];
    let hashes = |folders: &[String]| {
        format!(
            "sys_file.folder_hash IN ({})",
            folders
                .iter()
                .map(|h| quote(h))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    if !recursive {
        parts.push(hashes(&[folder.hashed_identifier()?]));
    } else if folder.identifier() != storage.root_level_folder(false).identifier() {
        if storage.has_hierarchical_identifiers() {
            let pattern = quote(&format!("{}%", escape_like_wildcards(folder.identifier())));
            parts.push(fal.connection.expr().like("sys_file.identifier", pattern));
        } else {
            let mut list = vec![folder.hashed_identifier()?];
            for subfolder in folder
                .subfolders(fal, 0, 0, FilterMode::NoFilters, true)?
                .values()
            {
                list.push(subfolder.hashed_identifier()?);
            }
            parts.push(hashes(&list));
        }
    }
    Ok(format!("({})", parts.join(" AND ")))
}

/// `FileSearchResult` of a demand: the files of `FileSearchQuery::createForSearchDemand()`.
pub fn query_files(fal: &Fal, demand: &FileSearchDemand) -> Result<Vec<Rc<File>>, Error> {
    query_rows(fal, demand)?
        .into_iter()
        .map(|row| factory::get_file_object(fal, int_at(&row, "uid"), Some(row)))
        .collect()
}

/// The rows of `FileSearchQuery::createForSearchDemand()`.
pub fn query_rows(fal: &Fal, demand: &FileSearchDemand) -> Result<Vec<typo3_php::Array>, Error> {
    let (sql, parameters) = build_query(fal, demand, false, true)?;
    Ok(fal
        .connection
        .fetch_all(&sql, &parameters)?
        .iter()
        .map(|row| fal.row(row))
        .collect())
}

/// `FileSearchQuery::createCountForSearchDemand()`: without file mount restriction.
pub fn count_files(fal: &Fal, demand: &FileSearchDemand) -> Result<i64, Error> {
    count(fal, demand, false)
}

/// `createCountForSearchDemand()` with `FolderMountsRestriction`.
pub fn count_accessible_files(fal: &Fal, demand: &FileSearchDemand) -> Result<i64, Error> {
    count(fal, demand, true)
}

fn count(fal: &Fal, demand: &FileSearchDemand, restrict_to_mounts: bool) -> Result<i64, Error> {
    let (sql, parameters) = build_query(fal, demand, true, restrict_to_mounts)?;
    Ok(fal
        .connection
        .fetch_all(&sql, &parameters)?
        .first()
        .and_then(|row| row.values().next())
        .map_or(0, |value| value.as_int()))
}

fn build_query(
    fal: &Fal,
    demand: &FileSearchDemand,
    count: bool,
    restrict_to_mounts: bool,
) -> Result<(String, Vec<(String, typo3_database::Value)>), Error> {
    let connection = fal.connection;
    let quote = |value: &str| connection.quote(value);
    let mut parameters: Vec<(String, typo3_database::Value)> = Vec::new();
    let mut conditions = vec!["(sys_file.missing = :consistency)".to_string()];
    parameters.push((":consistency".into(), 0.into()));
    let term = demand.search_term.clone().unwrap_or_default();
    let mut per_table = Vec::new();
    for (alias, table) in [
        ("sys_file", "sys_file"),
        ("sys_file_metadata", "sys_file_metadata"),
    ] {
        let only = demand
            .search_fields
            .as_ref()
            .and_then(|fields| fields.iter().find(|(t, _)| t == table))
            .map(|(_, fields)| fields.clone())
            .unwrap_or_default();
        let fields = searchable_fields(fal, table, &only);
        if fields.is_empty() {
            continue;
        }
        let mut part_conditions = Vec::new();
        for part in typo3_php::standard::str_getcsv(term.as_bytes(), b' ', b'"', Some(b'\\')) {
            let part = String::from_utf8_lossy(&part)
                .trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
                .to_string();
            if part.is_empty() {
                continue;
            }
            let name = format!(":search{}", parameters.len());
            let like = format!("%{}%", escape_like_wildcards(&part));
            parameters.push((
                name.clone(),
                String::from_utf8_lossy(&typo3_php::string::mb_strtolower(like.as_bytes()))
                    .into_owned()
                    .into(),
            ));
            let ors: Vec<String> = fields
                .iter()
                .map(|field| {
                    let field = connection.quote_identifier(&format!("{alias}.{field}"));
                    format!(
                        "LOWER({}) LIKE {name}",
                        connection.expr().cast_text(&field, "")
                    )
                })
                .collect();
            part_conditions.push(format!("({})", ors.join(" OR ")));
        }
        if !part_conditions.is_empty() {
            per_table.push(format!("({})", part_conditions.join(" AND ")));
        }
    }
    if !per_table.is_empty() {
        conditions.push(format!("({})", per_table.join(" OR ")));
    }
    match &demand.folder {
        Some(folder) => conditions.push(folder_condition(fal, folder, demand.recursive, &quote)?),
        None if !restrict_to_mounts => {}
        None => {
            let user = fal.user.as_ref().ok_or_else(|| {
                Error::unsupported("searching files without folder and backend user")
            })?;
            if !user.admin {
                let mut mounts = Vec::new();
                for row in &user.file_mounts {
                    let identifier = crate::values::string_at(row, "identifier");
                    mounts.push(factory::get_folder_object_from_combined_identifier(
                        fal,
                        &identifier,
                    )?);
                }
                if mounts.is_empty() {
                    conditions.push("(1=0)".into());
                } else {
                    let ors: Vec<String> = mounts
                        .iter()
                        .map(|mount| folder_condition(fal, mount, true, &quote))
                        .collect::<Result<_, _>>()?;
                    conditions.push(format!("({})", ors.join(" OR ")));
                }
            }
        }
    }
    if count {
        let sql = format!(
            "SELECT COUNT(DISTINCT sys_file.uid) FROM sys_file INNER JOIN sys_file_metadata sys_file_metadata ON sys_file_metadata.file = sys_file.uid WHERE {}",
            conditions.join(" AND ")
        );
        return Ok((sql, parameters));
    }
    let mut orderings = demand.orderings.clone();
    if orderings.is_none() {
        let default = fal
            .tca
            .ctrl("sys_file")
            .and_then(|ctrl| ctrl.get("sortby").or_else(|| ctrl.get("default_sortby")))
            .and_then(|value| value.as_str())
            .unwrap_or_default()
            .to_string();
        for part in default
            .split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty())
        {
            let mut words = part.split_whitespace();
            let field = words.next().unwrap_or_default().to_string();
            let direction = words
                .next()
                .map_or("ASC".to_string(), |d| d.to_ascii_uppercase());
            orderings
                .get_or_insert_with(Vec::new)
                .push(("sys_file".into(), field, direction));
        }
    }
    let mut order = Vec::new();
    for (table, field, direction) in orderings.unwrap_or_default() {
        let has_field = fal
            .tca
            .columns(&table)
            .is_some_and(|columns| columns.contains_key(&field));
        if !has_field || !["ASC", "DESC"].contains(&direction.as_str()) {
            return Err(Error::exception(
                class::RUNTIME,
                1555850106,
                format!(
                    "Invalid file search ordering given table: \"{table}\", field: \"{field}\", direction: \"{direction}\"."
                ),
            ));
        }
        let field = connection.quote_identifier(&format!("{table}.{field}"));
        order.push(format!("{field} {direction}"));
    }
    let mut sql = format!(
        "SELECT DISTINCT sys_file.identifier, sys_file.* FROM sys_file INNER JOIN sys_file_metadata sys_file_metadata ON sys_file_metadata.file = sys_file.uid WHERE {}",
        conditions.join(" AND ")
    );
    if !order.is_empty() {
        sql.push_str(&format!(" ORDER BY {}", order.join(", ")));
    }
    if let Some(max) = demand.max_results {
        sql.push_str(&format!(" LIMIT {max}"));
        if let Some(first) = demand.first_result {
            sql.push_str(&format!(" OFFSET {first}"));
        }
    } else if let Some(first) = demand.first_result {
        sql.push_str(&format!(" LIMIT -1 OFFSET {first}"));
    }
    Ok((sql, parameters))
}

/// `ResourceStorage::searchFiles()`: the files of the demand in the folder (the root level
/// folder by default) that pass the filters of the storage.
pub fn search_files(
    fal: &Fal,
    storage: &Rc<ResourceStorage>,
    demand: &FileSearchDemand,
    folder: Option<&Folder>,
    use_filters: bool,
) -> Result<Vec<Rc<File>>, Error> {
    let folder = match folder {
        Some(folder) => folder.clone(),
        None => storage.root_level_folder(true),
    };
    if !folder.check_action_permission(fal, "read")? {
        return Ok(Vec::new());
    }
    let files = query_files(fal, &demand.with_folder(folder))?;
    let filters = if use_filters {
        storage.file_and_folder_name_filters()
    } else {
        Vec::new()
    };
    apply_filters(fal, storage, files, &filters)
}

/// `DriverFilteredSearchResult::applyFilters()`.
fn apply_filters(
    fal: &Fal,
    storage: &ResourceStorage,
    files: Vec<Rc<File>>,
    filters: &[NameFilter],
) -> Result<Vec<Rc<File>>, Error> {
    let driver = storage.driver();
    let mut filtered = Vec::new();
    for file in files {
        let identifier = file.identifier();
        let name = typo3_php::standard::basename(&identifier).to_string();
        let parent = typo3_php::standard::dirname(&identifier).to_string();
        let mut matches = true;
        for filter in filters {
            match filter.apply(fal, &name, &identifier, &parent, driver.as_ref())? {
                FilterResult::Exclude => matches = false,
                FilterResult::False => {
                    return Err(Error::exception(
                        class::RUNTIME,
                        1543617278,
                        format!(
                            "Could not apply file/folder name filter {}",
                            filter.callable_name()
                        ),
                    ));
                }
                FilterResult::Keep => {}
            }
        }
        if matches {
            filtered.push(file);
        }
    }
    Ok(filtered)
}
