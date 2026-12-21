//! `FilesProcessor` with `FileCollector`: the configuration is evaluated here, the files come
//! from the host's FAL ([`crate::resources::FileResources`]). Records without file references
//! get the empty list upstream returns; everything else needs FAL.

use typo3_database::QueryBuilder;
use typo3_php::{Array as PhpArray, Value as PhpValue};
use typo3_typoscript::TypoScriptArray;

use crate::data_processing::{applies, wrapped};
use crate::renderer::{ContentObjectRenderer, conf_array, conf_truthy};
use crate::services::{Services, database_error};
use crate::{Error, Value};

/// `FileRepository::findByRelation()` in the frontend: the uids of the file references.
pub(crate) fn reference_uids(
    services: &Services,
    table: &str,
    field: &str,
    uid: i64,
) -> Result<Vec<i64>, Error> {
    if !services.tca.has("sys_file_reference") {
        return Ok(Vec::new());
    }
    let pages = services.page_repository();
    let mut query = QueryBuilder::new(
        &services.connection,
        &services.tca,
        pages.frontend_restrictions(),
    );
    let uid_parameter = query.create_named_parameter(uid);
    let table_parameter = query.create_named_parameter(table);
    let field_parameter = query.create_named_parameter(field);
    let expression = query.expr();
    let conditions = vec![
        expression.eq("uid_foreign", uid_parameter),
        expression.eq("tablenames", table_parameter),
        expression.eq("fieldname", field_parameter),
    ];
    query
        .select(&["uid", "t3ver_state"])
        .from("sys_file_reference", None);
    for condition in conditions {
        query.and_where(condition);
    }
    query.order_by("sorting_foreign", typo3_database::Order::Asc);
    Ok(query
        .fetch_all()
        .map_err(database_error)?
        .into_iter()
        .filter(|row| row.get("t3ver_state").map_or(0, |v| v.as_int()) != 4)
        .map(|row| row.get("uid").map_or(0, |v| v.as_int()))
        .collect())
}

/// `FileCollector::getFileReferences()`: the references of the record, those of its
/// translation for translated records.
pub(crate) fn file_references(
    services: &Services,
    table: &str,
    field: &str,
    record: &crate::Array,
) -> Result<Vec<PhpValue>, Error> {
    let uid = record.get("uid").map_or(0, Value::to_int);
    let mut id = uid;
    let mut references = reference_uids(services, table, field, uid)?;
    let localized = match record.get("_computed") {
        Some(Value::Array(computed)) => computed
            .get("localizedUid")
            .filter(|v| !v.is_null())
            .cloned(),
        _ => None,
    }
    .or_else(|| {
        record
            .get("_LOCALIZED_UID")
            .filter(|v| !v.is_null())
            .cloned()
    });
    if let Some(localized) = localized
        && services.tca.is_language_aware(table)
    {
        id = localized.to_int();
        references = reference_uids(services, table, field, id)?;
    }
    if references.is_empty() {
        return Ok(Vec::new());
    }
    services.files.file_references(table, field, id)
}

/// `GeneralUtility::intExplode(',', $list, true)`.
fn int_list(list: &str) -> Vec<i64> {
    list.split(',')
        .filter(|item| !typo3_core::php::trim(item).is_empty())
        .map(crate::php::string_to_int)
        .collect()
}

/// `FilesProcessor::process()`.
pub(crate) fn files_processor(
    renderer: &mut ContentObjectRenderer<'_>,
    configuration: &TypoScriptArray,
    mut data: PhpArray,
) -> Result<PhpArray, Error> {
    if !applies(renderer, configuration)? {
        return Ok(data);
    }
    let services = renderer.services()?;
    let mut files: Vec<PhpValue> = Vec::new();
    if conf_truthy(configuration, "references") || conf_truthy(configuration, "references.") {
        let list = wrapped(renderer, "references", configuration, Value::from(""))?.to_php_string();
        let uids = int_list(&list);
        if !uids.is_empty() {
            return Err(Error::unsupported("file references by uid (FAL)"));
        }
        if let Some(references) = conf_array(configuration, "references.").filter(|r| !r.is_empty())
        {
            let references = references.clone();
            let field = wrapped(renderer, "fieldName", &references, Value::from(""))?;
            if field.truthy() {
                let table = wrapped(
                    renderer,
                    "table",
                    &references,
                    Value::from(renderer.current_table()),
                )?;
                if table.truthy() {
                    let record = renderer.data.clone();
                    files.extend(file_references(
                        &services,
                        &table.to_php_string(),
                        &field.to_php_string(),
                        &record,
                    )?);
                }
            }
        }
    }
    let file_uids = wrapped(renderer, "files", configuration, Value::from(""))?;
    if file_uids.truthy() {
        let uids = int_list(&file_uids.to_php_string());
        files.extend(services.files.files(&uids)?);
    }
    let collections = wrapped(renderer, "collections", configuration, Value::from(""))?;
    if collections.truthy() {
        let uids = int_list(&collections.to_php_string());
        files.extend(services.files.collections(&uids)?);
    }
    let folders = wrapped(renderer, "folders", configuration, Value::from(""))?;
    if folders.truthy() {
        let identifiers: Vec<String> =
            typo3_core::php::trim_explode(",", &folders.to_php_string(), true)
                .into_iter()
                .map(str::to_string)
                .collect();
        let folders_conf = conf_array(configuration, "folders.")
            .cloned()
            .unwrap_or_default();
        let recursive = wrapped(renderer, "recursive", &folders_conf, Value::Bool(false))?.truthy();
        files.extend(services.files.folders(&identifiers, recursive)?);
    }
    let sorting = wrapped(renderer, "sorting", configuration, Value::from(""))?;
    if sorting.truthy() && !files.is_empty() {
        return Err(Error::unsupported(
            "sorting files of the files data processor (FAL)",
        ));
    }
    let name = wrapped(renderer, "as", configuration, Value::from("files"))?.to_php_string();
    data.insert(name.as_str(), PhpValue::Array(files.into_iter().collect()));
    Ok(data)
}
