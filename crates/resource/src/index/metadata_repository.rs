//! `Index\MetaDataRepository` with the `MetaDataEventListener` (width and height of
//! translations) and `FileMetadataOverlayAspect` (frontend overlays).

use typo3_database::{Order, Restriction, Row};
use typo3_php::{Array, Value};

use crate::file::{File, FileType};
use crate::values::{self, get, int_at};
use crate::{Error, Fal, class};

/// `findByFile()`: the metadata, with the image dimensions of records created in this request.
pub fn find_by_file(fal: &Fal, file: &std::rc::Rc<File>) -> Result<Array, Error> {
    let record = find_by_file_uid(fal, file.uid())?;
    if values::truthy_at(&record, "crdate") && int_at(&record, "crdate") == fal.exec_time() {
        if file.file_type(fal)? == FileType::Image && file.storage().driver_type() == "Local" {
            let path = file.for_local_processing(fal, false)?;
            let (width, height) = crate::image_info::dimensions(fal, &path)?;
            let update_data =
                values::array([("width", Value::Int(width)), ("height", Value::Int(height))]);
            update(fal, file.uid(), &update_data, Some(record))?;
        }
        return find_by_file_uid(fal, file.uid());
    }
    Ok(record)
}

fn default_language_query(fal: &Fal, uid: i64, workspace: i64) -> Result<Option<Array>, Error> {
    let mut query = fal.query_default_with(&[
        Restriction::RootLevel {
            table_names: Vec::new(),
        },
        Restriction::Workspace {
            workspace_id: workspace,
            include_all_versioned_records: false,
        },
    ]);
    let file = query.create_named_parameter(uid);
    let languages = query.create_named_parameter_array([0i64, -1]);
    let expr = query.expr();
    let condition = expr.and(vec![
        expr.eq("file", &file),
        expr.in_list("sys_language_uid", &languages),
    ]);
    query
        .select(&["*"])
        .from("sys_file_metadata", None)
        .and_where(condition)
        .order_by("uid", Order::Asc)
        .set_max_results(1);
    Ok(query.fetch_one()?.map(|row| fal.row(&row)))
}

/// `findByFileUid()`.
pub fn find_by_file_uid(fal: &Fal, uid: i64) -> Result<Array, Error> {
    if uid <= 0 {
        return Err(Error::exception(
            class::INVALID_UID,
            1381590731,
            format!("Metadata can only be retrieved for indexed files. UID: \"{uid}\""),
        ));
    }
    let workspace = fal.aspects.borrow().workspace;
    let Some(record) = default_language_query(fal, uid, workspace)? else {
        return Ok(Array::new());
    };
    enrich(fal, record)
}

/// `EnrichFileMetaDataEvent` with `FileMetadataOverlayAspect` in frontend requests.
fn enrich(fal: &Fal, record: Array) -> Result<Array, Error> {
    let eid = fal.request.as_ref().is_some_and(|request| request.eid);
    if !fal.is_frontend_request() || eid {
        return Ok(record);
    }
    match &fal.metadata_overlay {
        Some(overlay) => Ok(overlay(&record)?.unwrap_or(record)),
        None => Err(Error::unsupported(
            "the language and workspace overlay of file metadata in the frontend",
        )),
    }
}

/// The columns of `sys_file_metadata` with the length of `VARCHAR` columns.
fn table_columns(fal: &Fal) -> Result<Vec<(String, Option<usize>)>, Error> {
    let rows = fal
        .connection
        .fetch_all("PRAGMA table_info(\"sys_file_metadata\")", &[])?;
    Ok(rows
        .iter()
        .map(|row| {
            let name = row.get("name").map(|v| v.as_string()).unwrap_or_default();
            let declared = row
                .get("type")
                .map(|v| v.as_string())
                .unwrap_or_default()
                .to_ascii_uppercase();
            let length = declared
                .strip_prefix("VARCHAR(")
                .or_else(|| declared.strip_prefix("CHAR("))
                .and_then(|rest| rest.strip_suffix(')'))
                .and_then(|length| length.parse().ok());
            (name, length)
        })
        .collect())
}

/// `filterAndCropToTableColumns()`.
fn filter_and_crop(fal: &Fal, data: &Array) -> Result<Array, Error> {
    let columns = table_columns(fal)?;
    let mut row = Array::new();
    for (name, value) in data.iter() {
        let name_string = values::key_string(name);
        let Some((_, length)) = columns.iter().find(|(column, _)| *column == name_string) else {
            continue;
        };
        let value = match (value, length) {
            (Value::String(bytes), Some(length)) => {
                Value::String(typo3_php::string::mb_substr(bytes, 0, Some(*length)))
            }
            _ => value.clone(),
        };
        row.insert(name.clone(), value);
    }
    Ok(row)
}

/// `createMetaDataRecord()`: the record with the uid as string, like `lastInsertId()`.
pub fn create_metadata_record(
    fal: &Fal,
    file_uid: i64,
    additional: &Array,
) -> Result<Array, Error> {
    let empty = values::array([
        ("file", Value::Int(file_uid)),
        ("pid", Value::Int(0)),
        ("crdate", Value::Int(fal.exec_time())),
        ("tstamp", Value::Int(fal.exec_time())),
        ("l10n_diffsource", Value::from("")),
    ]);
    let record = typo3_php::array::array_merge(&[&empty, &filter_and_crop(fal, additional)?]);
    fal.connection
        .insert_typed("sys_file_metadata", &values::array_to_row(&record))?;
    let mut record = record;
    let uid = fal.connection.last_insert_id();
    record.insert("uid", uid.to_string());
    crate::events::flush_metadata(fal, file_uid, Some(uid));
    Ok(record)
}

/// `copyTranslations()`.
pub fn copy_translations(fal: &Fal, source_uid: i64, target_uid: i64) -> Result<(), Error> {
    let workspace = fal.aspects.borrow().workspace;
    let (Some(source), Some(target)) = (
        default_language_query(fal, source_uid, workspace)?,
        default_language_query(fal, target_uid, workspace)?,
    ) else {
        return Ok(());
    };
    let source_default = int_at(&source, "uid");
    let target_default = int_at(&target, "uid");
    let mut query = fal.query_default_with(&[
        Restriction::RootLevel {
            table_names: Vec::new(),
        },
        Restriction::Workspace {
            workspace_id: 0,
            include_all_versioned_records: false,
        },
    ]);
    let parents = query.create_named_parameter_array([source_default, target_default]);
    let condition = query.expr().in_list("l10n_parent", &parents);
    query
        .select(&["*"])
        .from("sys_file_metadata", None)
        .and_where(condition)
        .order_by("uid", Order::Asc);
    let translations: Vec<Array> = query.fetch_all()?.iter().map(|row| fal.row(row)).collect();
    let existing: Vec<i64> = translations
        .iter()
        .filter(|translation| int_at(translation, "l10n_parent") == target_default)
        .map(|translation| int_at(translation, "sys_language_uid"))
        .collect();
    for translation in translations {
        if int_at(&translation, "l10n_parent") != source_default
            || existing.contains(&int_at(&translation, "sys_language_uid"))
        {
            continue;
        }
        let mut translation = values::without(&translation, &["uid", "file", "crdate", "tstamp"]);
        translation.insert("l10n_parent", target_default);
        create_metadata_record(fal, target_uid, &translation)?;
    }
    Ok(())
}

/// `update()`: writes the fields that differ from the record in the database.
pub fn update(
    fal: &Fal,
    file_uid: i64,
    data: &Array,
    from_database: Option<Array>,
) -> Result<Array, Error> {
    let from_database = match from_database {
        Some(record) => record,
        None => find_by_file_uid(fal, file_uid)?,
    };
    let mut row = filter_and_crop(fal, data)?;
    if row.is_empty() {
        return Ok(from_database);
    }
    row.remove(&values::key("uid"));
    let changed: Array = row
        .iter()
        .filter(|(name, value)| {
            from_database
                .get(name)
                .is_none_or(|existing| values::string(existing) != values::string(value))
        })
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    if changed.is_empty() {
        return Ok(from_database);
    }
    let mut changed = changed;
    changed.insert("tstamp", fal.now());
    let mut identifiers = Row::new();
    identifiers.insert("uid".into(), int_at(&from_database, "uid").into());
    fal.connection.update(
        "sys_file_metadata",
        &values::array_to_row(&changed),
        &identifiers,
    )?;
    let record = typo3_php::array::array_merge(&[&from_database, &changed]);
    after_updated(fal, file_uid, int_at(&from_database, "uid"), &record)?;
    crate::events::flush_metadata(fal, file_uid, Some(int_at(&from_database, "uid")));
    Ok(record)
}

/// `MetaDataEventListener::afterFileMetaDataUpdated()`.
fn after_updated(fal: &Fal, file_uid: i64, metadata_uid: i64, record: &Array) -> Result<(), Error> {
    let width = get(record, "width").map_or(0, values::int);
    let height = get(record, "height").map_or(0, values::int);
    if width <= 0 || height <= 0 {
        return Ok(());
    }
    let mut data = Row::new();
    data.insert("width".into(), width.into());
    data.insert("height".into(), height.into());
    let mut identifiers = Row::new();
    identifiers.insert("file".into(), file_uid.into());
    identifiers.insert("l10n_parent".into(), metadata_uid.into());
    fal.connection
        .update("sys_file_metadata", &data, &identifiers)?;
    Ok(())
}

/// `removeByFileUid()`.
pub fn remove_by_file_uid(fal: &Fal, file_uid: i64) -> Result<(), Error> {
    let mut identifiers = Row::new();
    identifiers.insert("file".into(), file_uid.into());
    fal.connection.delete("sys_file_metadata", &identifiers)?;
    crate::events::flush_metadata(fal, file_uid, None);
    Ok(())
}
