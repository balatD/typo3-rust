//! `ProcessedFileRepository`.

use std::rc::Rc;

use typo3_php::{Array, Value};

use super::task::Task;
use super::{ProcessedFile, serialize_configuration, unserialize_configuration};
use crate::file::File;
use crate::storage::ResourceStorage;
use crate::values::{self, int_at, string_at};
use crate::{Error, Fal, class, factory};

fn create_domain_object(fal: &Fal, row: Array) -> Result<Rc<ProcessedFile>, Error> {
    let original = factory::get_file_object(fal, int_at(&row, "original"), None)?;
    let task_type = string_at(&row, "task_type");
    let serialized = string_at(&row, "configuration");
    let configuration = match unserialize_configuration(serialized.as_bytes())? {
        Some(Value::Array(array)) => array,
        other => {
            let given = other
                .as_ref()
                .map_or_else(|| "bool".to_string(), typo3_php::php::type_name);
            return Err(Error::exception(
                "TypeError",
                0,
                format!(
                    "TYPO3\\CMS\\Core\\Resource\\ProcessedFile::__construct(): Argument #3 ($processingConfiguration) must be of type array, {given} given"
                ),
            ));
        }
    };
    ProcessedFile::new(fal, &original, &task_type, configuration, Some(row))
}

/// `findByUid()`.
pub fn find_by_uid(fal: &Fal, uid: i64) -> Result<Rc<ProcessedFile>, Error> {
    let mut query = fal.query();
    let parameter = query.create_named_parameter(uid);
    let condition = query.expr().eq("uid", &parameter);
    query
        .select(&["*"])
        .from("sys_file_processedfile", None)
        .and_where(condition);
    let row = query.fetch_one()?.map(|row| fal.row(&row)).ok_or_else(|| {
        Error::exception(
            class::RUNTIME,
            1695122090,
            format!("Could not find row with UID \"{uid}\" in table \"sys_file_processedfile\""),
        )
    })?;
    create_domain_object(fal, row)
}

/// `findByStorageAndIdentifier()`.
pub fn find_by_storage_and_identifier(
    fal: &Fal,
    storage: &Rc<ResourceStorage>,
    identifier: &str,
) -> Result<Option<Rc<ProcessedFile>>, Error> {
    if !storage.has_file(fal, identifier)? {
        return Ok(None);
    }
    let mut query = fal.query();
    let storage_parameter = query.create_named_parameter(storage.uid());
    let identifier_parameter = query.create_named_parameter(identifier);
    let expr = query.expr();
    let condition = expr.and(vec![
        expr.eq("storage", &storage_parameter),
        expr.eq("identifier", &identifier_parameter),
    ]);
    query
        .select(&["*"])
        .from("sys_file_processedfile", None)
        .and_where(condition);
    match query.fetch_one()? {
        Some(row) => Ok(Some(create_domain_object(fal, fal.row(&row))?)),
        None => Ok(None),
    }
}

/// `getAllByOriginal()`: the rows of a file (and task type), from the `runtime` cache.
pub fn all_by_original(
    fal: &Fal,
    file: &File,
    task_type: Option<&str>,
) -> Result<Vec<Array>, Error> {
    let mut identifier = format!("processed-file-repository-original-{}", file.uid());
    if let Some(task_type) = task_type {
        identifier.push_str(&format!(
            "-tasktype-{}",
            crate::imaging::md5_hex(task_type.as_bytes())
        ));
    }
    if let Some((rows, _)) = fal.state.borrow().processed_file_rows.get(&identifier) {
        return Ok(rows.clone());
    }
    let rows = query_all_by_original(fal, file, task_type)?;
    let tags = vec!["processed-files".to_string(), original_tag(file.uid())];
    fal.state
        .borrow_mut()
        .processed_file_rows
        .insert(identifier, (rows.clone(), tags));
    Ok(rows)
}

fn original_tag(uid: i64) -> String {
    format!("processed-file-original-{uid}")
}

/// `flushRuntimeCacheOfOriginal()`.
fn flush_runtime_cache_of_original(fal: &Fal, processed_file: &ProcessedFile) {
    let tag = original_tag(processed_file.original_file().uid());
    fal.state
        .borrow_mut()
        .processed_file_rows
        .retain(|_, (_, tags)| !tags.contains(&tag));
}

fn query_all_by_original(
    fal: &Fal,
    file: &File,
    task_type: Option<&str>,
) -> Result<Vec<Array>, Error> {
    let mut query = fal.query();
    let original = query.create_named_parameter(file.uid());
    let mut conditions = vec![query.expr().eq("original", &original)];
    if let Some(task_type) = task_type {
        let parameter = query.create_named_parameter(task_type);
        conditions.push(query.expr().eq("task_type", &parameter));
    }
    let condition = query.expr().and(conditions);
    query
        .select(&["*"])
        .from("sys_file_processedfile", None)
        .and_where(condition);
    Ok(query.fetch_all()?.iter().map(|row| fal.row(row)).collect())
}

/// `findAllByOriginalFile()`.
pub fn find_all_by_original_file(
    fal: &Fal,
    file: &Rc<File>,
) -> Result<Vec<Rc<ProcessedFile>>, Error> {
    all_by_original(fal, file, None)?
        .into_iter()
        .map(|row| create_domain_object(fal, row))
        .collect()
}

/// `remove()`.
pub fn remove(fal: &Fal, file: &ProcessedFile) -> Result<(), Error> {
    if !file.is_persisted() {
        return Ok(());
    }
    let mut query = fal.query();
    let parameter = query.create_named_parameter(file.uid());
    let condition = query.expr().eq("uid", &parameter);
    query.delete("sys_file_processedfile").and_where(condition);
    query.execute_statement()?;
    flush_runtime_cache_of_original(fal, file);
    Ok(())
}

/// `findOneByOriginalFileAndTaskTypeAndConfiguration()`: the persisted processed file with the
/// sanitized configuration, or a new one.
pub fn find_one_by_original_file_and_task_type_and_configuration(
    fal: &Fal,
    file: &Rc<File>,
    task_type: &str,
    configuration: &Array,
) -> Result<Rc<ProcessedFile>, Error> {
    let temporary = ProcessedFile::new(fal, file, task_type, configuration.clone(), None)?;
    let task = Task::for_type(fal, task_type, &temporary, configuration.clone())?;
    task.sanitize_configuration()?;
    let configuration = task.configuration();
    let sha1 = crate::driver::local::sha1_hex(&serialize_configuration(fal, &configuration)?);
    for row in all_by_original(fal, file, Some(task_type))? {
        if values::get(&row, "configurationsha1")
            .is_some_and(|value| matches!(value, Value::String(text) if *text == sha1.as_bytes()))
        {
            return create_domain_object(fal, row);
        }
    }
    ProcessedFile::new(fal, file, task_type, configuration, None)
}

/// `cleanUnavailableColumns()`.
fn clean_unavailable_columns(fal: &Fal, fields: &Array) -> Result<Array, Error> {
    let columns = fal
        .connection
        .table_column_names("sys_file_processedfile")?;
    Ok(fields
        .iter()
        .filter(|(key, _)| columns.contains(&values::key_string(key)))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect())
}

/// `add()`: inserts a new processed file (or updates a persisted one).
pub fn add(fal: &Fal, processed_file: &Rc<ProcessedFile>, task: &Task) -> Result<(), Error> {
    if processed_file.is_persisted() {
        return update(fal, processed_file, task);
    }
    let timestamp = fal.exec_time();
    let mut fields = processed_file.to_array(fal)?;
    fields.insert("crdate", timestamp);
    fields.insert("tstamp", timestamp);
    fields.insert("checksum", task.configuration_checksum(fal)?);
    let fields = clean_unavailable_columns(fal, &fields)?;
    fal.connection
        .insert_typed("sys_file_processedfile", &values::array_to_row(&fields))?;
    let uid = fal.connection.last_insert_id()?;
    processed_file
        .update_properties(fal, &values::array([("uid", Value::from(uid.to_string()))]))?;
    flush_runtime_cache_of_original(fal, processed_file);
    Ok(())
}

/// `update()`: writes a persisted processed file.
pub fn update(fal: &Fal, processed_file: &Rc<ProcessedFile>, task: &Task) -> Result<(), Error> {
    if !processed_file.is_persisted() {
        return Ok(());
    }
    let uid = processed_file.uid();
    let mut fields = processed_file.to_array(fal)?;
    fields.insert("checksum", task.configuration_checksum(fal)?);
    let mut fields = clean_unavailable_columns(fal, &fields)?;
    fields.remove(&values::key("uid"));
    fields.insert("tstamp", fal.exec_time());
    let mut identifiers = typo3_database::Row::new();
    identifiers.insert("uid".into(), uid.into());
    fal.connection.update(
        "sys_file_processedfile",
        &values::array_to_row(&fields),
        &identifiers,
    )?;
    flush_runtime_cache_of_original(fal, processed_file);
    Ok(())
}

/// `countByStorage()`.
pub fn count_by_storage(fal: &Fal, storage: &ResourceStorage) -> Result<i64, Error> {
    let mut query = fal.query();
    let parameter = query.create_named_parameter(storage.uid());
    let condition = query.expr().eq("storage", &parameter);
    query
        .count("uid")
        .from("sys_file_processedfile", None)
        .and_where(condition);
    Ok(query.fetch_one_value()?.map_or(0, |count| count.as_int()))
}
