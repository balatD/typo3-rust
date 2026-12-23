//! `EventListener\ExtbaseHistoryTracker`: writes `sys_history` for persisted objects while the
//! feature `extbase.enableHistoryTracking` is on.

use std::rc::Rc;

use typo3_datahandler::php::{array_to_row, bool_at, get, json_encode, md5};
use typo3_php::{Array, Value};

use super::feature;
use crate::domain_object::DomainObject;
use crate::{Error, Extbase, Result};

/// `RecordHistoryStore::ACTION_*`.
#[derive(Clone, Copy)]
pub(super) enum Action {
    Add = 1,
    Modify = 2,
    Delete = 4,
}

pub(super) fn track(extbase: &Rc<Extbase>, object: &DomainObject, action: Action) -> Result<()> {
    if !feature(extbase, "extbase.enableHistoryTracking") {
        return Ok(());
    }
    let Some(uid) = object.uid() else {
        return Ok(());
    };
    let manager = extbase.persistence_manager();
    let table = &manager
        .data_map(extbase, object.schema().class_name())?
        .table_name;
    let Some(schema) = manager.schema_factory(extbase).get(table).cloned() else {
        return Ok(());
    };
    let configuration = get(schema.raw_configuration(), "extbase");
    if let Some(Value::Array(configuration)) = configuration
        && get(configuration, "enableHistoryTracking").is_some_and(|value| !value.is_null())
        && !bool_at(configuration, "enableHistoryTracking")
    {
        return Ok(());
    }

    let services = extbase.services();
    let (user_type, user) = match (services.frontend_user_id(), services.backend_user_id()) {
        (0, 0) => ("", None),
        (0, id) => ("BE", Some(id)),
        (id, _) => ("FE", Some(id)),
    };
    let class = Value::from(object.schema().class_name());
    let payload = match action {
        Action::Add => {
            let mut data = object_data(extbase, object, &object.get_properties())?;
            data.insert("_extbase_class", class);
            data.insert("_pid", object.pid());
            Some(data)
        }
        Action::Modify => {
            let old = object_data(extbase, object, &object.clean_properties())?;
            let new = object_data(extbase, object, &object.get_properties())?;
            Some(
                [
                    ("oldRecord", old.into()),
                    ("newRecord", new.into()),
                    ("_pid", object.pid().into()),
                    ("_extbase_class", class),
                ]
                .into_iter()
                .collect(),
            )
        }
        Action::Delete => None,
    };
    let mut row: Array = [
        ("actiontype", Value::Int(action as i64)),
        ("usertype", user_type.into()),
        ("userid", user.into()),
        ("originaluserid", Value::Null),
        ("tablename", table.as_str().into()),
        ("recuid", uid.into()),
        ("tstamp", services.exec_time().into()),
        ("workspace", 0.into()),
    ]
    .into_iter()
    .collect();
    if let Some(payload) = payload {
        row.insert("history_data", json_encode(&payload.into()));
    }
    let subject = md5(format!("{table}:{uid}").as_bytes());
    let scope = manager.correlation_scope();
    row.insert("correlation_id", format!("0400${scope}:{subject}"));
    services
        .connection()
        .insert_typed("sys_history", &array_to_row(&row))
        .map_err(|error| Error::new("Doctrine\\DBAL\\Exception", 0, error.message))?;
    Ok(())
}

/// `extractObjectData()`: the values by column.
fn object_data(extbase: &Rc<Extbase>, object: &DomainObject, properties: &Array) -> Result<Array> {
    let class = object.schema().class_name();
    let data_map = extbase.persistence_manager().data_map(extbase, class)?;
    let mut data = Array::new();
    for (name, value) in properties.iter() {
        let name = typo3_datahandler::php::key_string(name);
        let column = match data_map.column_map(&name) {
            _ if name == "uid" || name == "pid" => &name,
            Some(column) => &column.column_name,
            None => continue,
        };
        let value = match value {
            Value::Object(object) => match DomainObject::from_value(value) {
                Some(object) => object.uid().into(),
                None => object
                    .to_php_string()
                    .map_or_else(|| object.class_name().into(), Value::from),
            },
            Value::Array(_) => json_encode(value).into(),
            value => value.clone(),
        };
        data.insert(column.as_str(), value);
    }
    Ok(data)
}
