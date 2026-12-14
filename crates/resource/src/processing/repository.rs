//! `ProcessedFileRepository`.

use std::rc::Rc;

use typo3_php::{Array, Value};

use super::ProcessedFile;
use crate::file::File;
use crate::storage::ResourceStorage;
use crate::values::{int_at, string_at};
use crate::{Error, Fal, class, factory};

fn create_domain_object(fal: &Fal, row: Array) -> Result<Rc<ProcessedFile>, Error> {
    let original = factory::get_file_object(fal, int_at(&row, "original"), None)?;
    let task_type = string_at(&row, "task_type");
    let serialized = string_at(&row, "configuration");
    let configuration = match typo3_php::serialize::unserialize(serialized.as_bytes()) {
        Some(Value::Array(array)) => array,
        Some(Value::Bool(false)) | None => {
            return Err(Error::exception(
                "TypeError",
                0,
                "TYPO3\\CMS\\Core\\Resource\\ProcessedFile::__construct(): Argument #3 ($processingConfiguration) must be of type array, bool given",
            ));
        }
        Some(_) => return Err(Error::unsupported("processing configurations that are no arrays")),
    };
    ProcessedFile::new(fal, &original, &task_type, configuration, Some(row))
}

/// `findByUid()`.
pub fn find_by_uid(fal: &Fal, uid: i64) -> Result<Rc<ProcessedFile>, Error> {
    let mut query = fal.query();
    let parameter = query.create_named_parameter(uid);
    let condition = query.expr().eq("uid", &parameter);
    query.select(&["*"]).from("sys_file_processedfile", None).and_where(condition);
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
pub fn find_by_storage_and_identifier(fal: &Fal, storage: &Rc<ResourceStorage>, identifier: &str) -> Result<Option<Rc<ProcessedFile>>, Error> {
    if !storage.has_file(fal, identifier)? {
        return Ok(None);
    }
    let mut query = fal.query();
    let storage_parameter = query.create_named_parameter(storage.uid());
    let identifier_parameter = query.create_named_parameter(identifier);
    let expr = query.expr();
    let condition = expr.and(vec![expr.eq("storage", &storage_parameter), expr.eq("identifier", &identifier_parameter)]);
    query.select(&["*"]).from("sys_file_processedfile", None).and_where(condition);
    match query.fetch_one()? {
        Some(row) => Ok(Some(create_domain_object(fal, fal.row(&row))?)),
        None => Ok(None),
    }
}

/// `getAllByOriginal()`.
pub fn all_by_original(fal: &Fal, file: &File, task_type: Option<&str>) -> Result<Vec<Array>, Error> {
    let mut query = fal.query();
    let original = query.create_named_parameter(file.uid());
    let mut conditions = vec![query.expr().eq("original", &original)];
    if let Some(task_type) = task_type {
        let parameter = query.create_named_parameter(task_type);
        conditions.push(query.expr().eq("task_type", &parameter));
    }
    let condition = query.expr().and(conditions);
    query.select(&["*"]).from("sys_file_processedfile", None).and_where(condition);
    Ok(query.fetch_all()?.iter().map(|row| fal.row(row)).collect())
}

/// `findAllByOriginalFile()`.
pub fn find_all_by_original_file(fal: &Fal, file: &Rc<File>) -> Result<Vec<Rc<ProcessedFile>>, Error> {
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
    Ok(())
}

/// `countByStorage()`.
pub fn count_by_storage(fal: &Fal, storage: &ResourceStorage) -> Result<i64, Error> {
    let mut query = fal.query();
    let parameter = query.create_named_parameter(storage.uid());
    let condition = query.expr().eq("storage", &parameter);
    query.count("uid").from("sys_file_processedfile", None).and_where(condition);
    Ok(query.fetch_one_value()?.map_or(0, |count| count.as_int()))
}
