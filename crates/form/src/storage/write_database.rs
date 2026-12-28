//! Writing form definitions to the database, with the DataHandler.

use std::rc::Rc;

use typo3_extbase::mvc::RecordChanges;
use typo3_extbase::{Error, Result};
use typo3_fluid_typo3::php::to_int;
use typo3_php::{Array, Value};

use super::{DatabaseStorage, StorageAdapter, TABLE, persistence_error, protect};
use crate::data::FormData;
use crate::security::{Command, FormDefinitionPersistenceGuard};

/// Changes a record the guard knows about.
fn change(
    storage: &DatabaseStorage<'_>,
    command: Command,
    fields: Option<Array>,
) -> Result<RecordChanges> {
    let registry = storage.forms.extbase.registry();
    let guard = registry.provided::<Rc<FormDefinitionPersistenceGuard>>();
    let guard = guard.into_iter().next();
    let guard = guard.ok_or_else(|| Error::unsupported("forms without the extension \"form\""))?;
    let id: Value = match &command {
        Command::Create(id) => id.as_str().into(),
        Command::Update(uid) | Command::Delete(uid) => (*uid).into(),
    };
    let permit = guard.allow(command, fields.as_ref());
    let _permit = permit.map_err(|error| Error::new("JsonException", 5, error.to_string()))?;
    let id = typo3_fluid_typo3::php::value_to_string(&id)?;
    let map = |value: Array| -> Array {
        let records: Array = [(id, value)].into_iter().collect();
        [(TABLE, records)].into_iter().collect()
    };
    let host = storage.forms.host()?;
    match fields {
        Some(fields) => host.change_records(map(fields), Array::new()),
        None => host.change_records(Array::new(), map([("delete", 1)].into_iter().collect())),
    }
}

fn fields(data: &FormData) -> Result<Array> {
    let configuration = Value::Array(protect(&data.to_array()));
    let json = typo3_php::format::json_encode(&configuration, 0).ok_or_else(|| {
        let message = "Malformed UTF-8 characters, possibly incorrectly encoded";
        Error::new("JsonException", 5, message)
    })?;
    let fields: [(&str, Value); 3] = [
        ("label", data.name.as_str().into()),
        ("identifier", data.identifier.as_str().into()),
        ("configuration", Value::String(json.into())),
    ];
    Ok(fields.into_iter().collect())
}

/// The uid of a record the user may change.
fn writable(storage: &DatabaseStorage<'_>, identifier: &str, code: i64) -> Result<i64> {
    let uid = storage.uid(identifier)?;
    let record = storage.find_by_uid(uid)?.ok_or_else(|| {
        let message = format!("The form with uid \"{uid}\" could not be found.");
        persistence_error(code, message)
    })?;
    let permissions = storage.permissions();
    permissions.assert_write_access_for_record(uid, &record)?;
    Ok(uid)
}

pub(super) fn write(
    storage: &DatabaseStorage<'_>,
    identifier: &str,
    data: &FormData,
    _: Option<i64>,
) -> Result<String> {
    if storage.exists(identifier)? {
        let uid = writable(storage, identifier, 1767199425)?;
        let changes = match uid {
            0 => None,
            uid => Some(change(storage, Command::Update(uid), Some(fields(data)?))?),
        };
        return match changes {
            Some(changes) if changes.errors.is_empty() => Ok(identifier.to_owned()),
            _ => Err(persistence_error(
                1767199426,
                format!("Failed to update form definition with uid \"{uid}\"."),
            )),
        };
    }
    if !storage.permissions().has_write_permission(0)? {
        return Err(persistence_error(
            1767199435,
            "Access denied: You do not have permission to create a form.",
        ));
    }
    let mut record: Array = [("pid", 0)].into_iter().collect();
    for (name, value) in fields(data)?.iter() {
        record.insert(name.clone(), value.clone());
    }
    let changes = change(storage, Command::Create(identifier.into()), Some(record))?;
    let uid = changes.new_ids.get(&identifier.into()).map_or(0, to_int);
    if changes.errors.is_empty() && uid != 0 {
        return Ok(uid.to_string());
    }
    Err(persistence_error(
        1767199424,
        "Failed to create form definition in database.",
    ))
}

pub(super) fn delete(storage: &DatabaseStorage<'_>, identifier: &str) -> Result<()> {
    let uid = writable(storage, identifier, 1767199431)?;
    if change(storage, Command::Delete(uid), None)?
        .errors
        .is_empty()
    {
        return Ok(());
    }
    Err(persistence_error(
        1767199427,
        format!("Failed to delete form definition with uid \"{uid}\"."),
    ))
}
