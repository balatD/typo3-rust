//! `Index\FileIndexRepository`: the rows of `sys_file`.

use typo3_database::Row;
use typo3_php::{Array, Value};

use crate::file::File;
use crate::folder::Folder;
use crate::index::refindex;
use crate::storage::ResourceStorage;
use crate::values::{self, get, int_at, string_at};
use crate::{Error, Fal};

pub const FIELDS: [&str; 15] = [
    "uid",
    "pid",
    "missing",
    "type",
    "storage",
    "identifier",
    "identifier_hash",
    "extension",
    "mime_type",
    "name",
    "sha1",
    "size",
    "creation_date",
    "modification_date",
    "folder_hash",
];

fn fetch_one(fal: &Fal, conditions: &[(&str, Value)]) -> Result<Option<Array>, Error> {
    let mut query = fal.query();
    let mut parts = Vec::new();
    for (column, value) in conditions {
        let parameter = query.create_named_parameter(values::to_db(value));
        parts.push(query.expr().eq(column, &parameter));
    }
    let condition = query.expr().and(parts);
    query
        .select(&["*"])
        .from("sys_file", None)
        .and_where(condition);
    Ok(query.fetch_one()?.map(|row| fal.row(&row)))
}

/// `findOneByUid()`.
pub fn find_one_by_uid(fal: &Fal, uid: i64) -> Result<Option<Array>, Error> {
    fetch_one(fal, &[("uid", Value::Int(uid))])
}

/// `findOneByStorageUidAndIdentifierHash()`.
pub fn find_one_by_storage_uid_and_identifier_hash(
    fal: &Fal,
    storage: i64,
    hash: &str,
) -> Result<Option<Array>, Error> {
    fetch_one(
        fal,
        &[
            ("storage", Value::Int(storage)),
            ("identifier_hash", Value::from(hash)),
        ],
    )
}

/// `findOneByStorageAndIdentifier()`.
pub fn find_one_by_storage_and_identifier(
    fal: &Fal,
    storage: &ResourceStorage,
    identifier: &str,
) -> Result<Option<Array>, Error> {
    let hash = storage.hash_file_identifier(identifier)?;
    find_one_by_storage_uid_and_identifier_hash(fal, storage.uid(), &hash)
}

/// `findByContentHash()`.
pub fn find_by_content_hash(fal: &Fal, hash: &str) -> Result<Vec<Array>, Error> {
    if hash.len() != 40 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(Vec::new());
    }
    let mut query = fal.query();
    let parameter = query.create_named_parameter(hash);
    let condition = query.expr().eq("sha1", &parameter);
    query
        .select(&["*"])
        .from("sys_file", None)
        .and_where(condition);
    Ok(query.fetch_all()?.iter().map(|row| fal.row(row)).collect())
}

/// Rows keyed by identifier: a later row with the same identifier replaces an earlier one.
fn keyed_by_identifier(rows: Vec<Array>) -> Vec<(String, Array)> {
    let mut keyed: Vec<(String, Array)> = Vec::new();
    for row in rows {
        let identifier = string_at(&row, "identifier");
        match keyed
            .iter_mut()
            .find(|(existing, _)| *existing == identifier)
        {
            Some(existing) => existing.1 = row,
            None => keyed.push((identifier, row)),
        }
    }
    keyed
}

/// `findByFolder()`.
pub fn find_by_folder(fal: &Fal, folder: &Folder) -> Result<Vec<(String, Array)>, Error> {
    let mut query = fal.query();
    let hash = query.create_named_parameter(folder.hashed_identifier()?);
    let storage = query.create_named_parameter(folder.storage().uid());
    let expr = query.expr();
    let condition = expr.and(vec![
        expr.eq("folder_hash", &hash),
        expr.eq("storage", &storage),
    ]);
    query
        .select(&["*"])
        .from("sys_file", None)
        .and_where(condition);
    Ok(keyed_by_identifier(
        query.fetch_all()?.iter().map(|row| fal.row(row)).collect(),
    ))
}

/// `findByFolders()`.
pub fn find_by_folders(
    fal: &Fal,
    folders: &[Folder],
    include_missing: bool,
    file_name: Option<&str>,
) -> Result<Vec<(String, Array)>, Error> {
    let mut storages: Vec<i64> = Vec::new();
    let mut hashes: Vec<String> = Vec::new();
    for folder in folders {
        let uid = folder.storage().uid();
        if !storages.contains(&uid) {
            storages.push(uid);
        }
        let hash = folder.hashed_identifier()?;
        if !hashes.contains(&hash) {
            hashes.push(hash);
        }
    }
    let mut query = fal.query();
    let hash_parameters = query.create_named_parameter_array(hashes.iter().map(String::as_str));
    let storage_parameters = query.create_named_parameter_array(storages.iter().copied());
    let expr = query.expr();
    let mut conditions = vec![
        expr.in_list("folder_hash", &hash_parameters),
        expr.in_list("storage", &storage_parameters),
    ];
    if let Some(file_name) = file_name {
        for part in typo3_php::standard::str_getcsv(file_name.as_bytes(), b' ', b'"', Some(b'\\')) {
            let part = String::from_utf8_lossy(&part)
                .trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
                .to_string();
            if !part.is_empty() {
                let parameter =
                    query.create_named_parameter(format!("%{}%", escape_like_wildcards(&part)));
                conditions.push(query.expr().like("name", &parameter));
            }
        }
    }
    if !include_missing {
        let parameter = query.create_named_parameter(0);
        conditions.push(query.expr().eq("missing", &parameter));
    }
    let condition = query.expr().and(conditions);
    query
        .select(&["*"])
        .from("sys_file", None)
        .and_where(condition);
    Ok(keyed_by_identifier(
        query.fetch_all()?.iter().map(|row| fal.row(row)).collect(),
    ))
}

/// `QueryBuilder::escapeLikeWildcards()`: `addcslashes($value, '_%')`.
pub fn escape_like_wildcards(value: &str) -> String {
    value.replace('%', "\\%").replace('_', "\\_")
}

/// `add()`.
pub fn add(fal: &Fal, file: &File) -> Result<(), Error> {
    if has_index_record(fal, file)? {
        update(fal, file)?;
        if file.raw_property("uid").is_none_or(|uid| uid.is_null())
            && let Some(row) =
                find_one_by_storage_and_identifier(fal, &file.storage(), &file.identifier())?
        {
            file.update_properties(fal, &row)?;
        }
    } else {
        let uid = insert_record(fal, &file.properties(fal)?)?;
        file.update_properties(fal, &values::array([("uid", Value::Int(uid))]))?;
    }
    Ok(())
}

/// `addRaw()`.
pub fn add_raw(fal: &Fal, data: &Array) -> Result<Array, Error> {
    let uid = insert_record(fal, data)?;
    let mut data = data.clone();
    data.insert("uid", uid);
    Ok(data)
}

fn insert_record(fal: &Fal, data: &Array) -> Result<i64, Error> {
    let mut row = values::only(data, &FIELDS);
    row.insert("tstamp", fal.now());
    fal.connection
        .insert_typed("sys_file", &values::array_to_row(&row))?;
    let uid = fal.connection.last_insert_id()?;
    refindex::update_ref_index_table(fal, "sys_file", uid)?;
    Ok(uid)
}

/// `hasIndexRecord()`.
pub fn has_index_record(fal: &Fal, file: &File) -> Result<bool, Error> {
    let mut query = fal.query();
    let condition = if file
        .raw_property("uid")
        .is_some_and(|uid| values::int(&uid) > 0)
    {
        let parameter = query.create_named_parameter(file.uid());
        query.expr().eq("uid", &parameter)
    } else {
        let storage = query.create_named_parameter(file.storage().uid());
        let identifier = query.create_named_parameter(
            file.raw_property("identifier")
                .map(|v| values::string(&v))
                .unwrap_or_default(),
        );
        let expr = query.expr();
        expr.and(vec![
            expr.eq("storage", &storage),
            expr.eq("identifier", &identifier),
        ])
    };
    query
        .count("uid")
        .from("sys_file", None)
        .and_where(condition);
    Ok(query
        .fetch_one_value()?
        .is_some_and(|count| count.as_int() > 0))
}

/// `update()`: writes the updated properties among the index fields.
pub fn update(fal: &Fal, file: &File) -> Result<(), Error> {
    let updated = file.updated_properties();
    let mut row = Array::new();
    for field in FIELDS {
        if updated.iter().any(|name| name == field) {
            row.insert(field, file.property(fal, field)?);
        }
    }
    if row.is_empty() {
        return Ok(());
    }
    let mut identifiers = Row::new();
    if file
        .raw_property("uid")
        .is_some_and(|uid| values::int(&uid) > 0)
    {
        identifiers.insert("uid".into(), file.uid().into());
    } else {
        identifiers.insert("storage".into(), file.storage().uid().into());
        identifiers.insert(
            "identifier".into(),
            values::to_db(&file.raw_property("identifier").unwrap_or(Value::Null)),
        );
    }
    row.insert("tstamp", fal.now());
    fal.connection
        .update("sys_file", &values::array_to_row(&row), &identifiers)?;
    refindex::update_ref_index_table(fal, "sys_file", file.uid())?;
    Ok(())
}

/// `findInStorageWithIndexOutstanding()`.
pub fn find_in_storage_with_index_outstanding(
    fal: &Fal,
    storage: &ResourceStorage,
    limit: i64,
) -> Result<Vec<Array>, Error> {
    let mut query = fal.query();
    if limit > 0 {
        query.set_max_results(limit as u64);
    }
    let storage_parameter = query.create_named_parameter(storage.uid());
    let missing = query.create_named_parameter(0);
    let expr = query.expr();
    let condition = expr.and(vec![
        format!(
            "{} > {}",
            query.quote_identifier("tstamp"),
            query.quote_identifier("last_indexed")
        ),
        expr.eq("storage", &storage_parameter),
        expr.eq("missing", &missing),
    ]);
    query
        .select(&["*"])
        .from("sys_file", None)
        .and_where(condition)
        .order_by("tstamp", typo3_database::Order::Asc);
    Ok(query.fetch_all()?.iter().map(|row| fal.row(row)).collect())
}

/// `iterateUidsAndIdentifiersInStorage()`.
pub fn uids_and_identifiers_in_storage(
    fal: &Fal,
    storage: &ResourceStorage,
) -> Result<Vec<(i64, String)>, Error> {
    let mut query = fal.query();
    let parameter = query.create_named_parameter(storage.uid());
    let condition = query.expr().eq("storage", &parameter);
    query
        .select(&["uid", "identifier"])
        .from("sys_file", None)
        .and_where(condition);
    Ok(query
        .fetch_all()?
        .iter()
        .map(|row| {
            let row = fal.row(row);
            (int_at(&row, "uid"), string_at(&row, "identifier"))
        })
        .collect())
}

fn update_by_uid(fal: &Fal, uid: i64, column: &str, value: i64) -> Result<(), Error> {
    let mut data = Row::new();
    data.insert(column.into(), value.into());
    let mut identifiers = Row::new();
    identifiers.insert("uid".into(), uid.into());
    fal.connection.update("sys_file", &data, &identifiers)?;
    Ok(())
}

/// `updateIndexingTime()`.
pub fn update_indexing_time(fal: &Fal, uid: i64) -> Result<(), Error> {
    update_by_uid(fal, uid, "last_indexed", fal.now())
}

/// `markFileAsMissing()`.
pub fn mark_file_as_missing(fal: &Fal, uid: i64) -> Result<(), Error> {
    update_by_uid(fal, uid, "missing", 1)
}

/// `remove()`.
pub fn remove(fal: &Fal, uid: i64) -> Result<(), Error> {
    let mut identifiers = Row::new();
    identifiers.insert("uid".into(), uid.into());
    fal.connection.delete("sys_file", &identifiers)?;
    refindex::update_ref_index_table(fal, "sys_file", uid)
}

/// The value of a property for comparisons.
pub fn property_value(row: &Array, name: &str) -> Value {
    get(row, name).cloned().unwrap_or(Value::Null)
}
