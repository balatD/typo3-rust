//! `SaveToDatabaseFinisher`: only the form definition names tables and columns, values are bound.

use typo3_authentication::password_hashing::PasswordHashFactory;
use typo3_database::Row;
use typo3_extbase::{Error, Result};
use typo3_fluid_typo3::date::PhpDateTime;
use typo3_fluid_typo3::php::{value_to_bytes, value_to_string};
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use super::{Execution, Finisher, finisher_exception};
use crate::array::{isset, key_string};

pub(super) struct SaveToDatabase;

impl Finisher for SaveToDatabase {
    fn default_options(&self) -> Array {
        let mut options = Array::new();
        options.insert("table", Value::Null);
        options.insert("mode", "insert");
        for name in ["whereClause", "elements", "databaseColumnMappings"] {
            options.insert(name, Array::new());
        }
        options
    }

    fn execute(&self, finisher: &Execution) -> Result<Option<String>> {
        let options = finisher.options.borrow().clone();
        if isset(&options, "table").is_some() {
            save(finisher, 0)?;
            return Ok(None);
        }
        // A list writes several rows.
        for (key, own) in options.iter() {
            let (Key::Int(iteration), Value::Array(own)) = (key, own) else {
                return Err(Error::unsupported(format!(
                    "the option \"{}\" of SaveToDatabase without table",
                    key_string(key)
                )));
            };
            *finisher.options.borrow_mut() = own.clone();
            save(finisher, *iteration)?;
        }
        Ok(None)
    }
}

fn is_true(array: &Array, name: &str) -> bool {
    matches!(array.at(&[name]), Some(Value::Bool(true)))
}

/// `process()`.
fn save(finisher: &Execution, iteration: i64) -> Result<()> {
    let is_update = finisher.option("mode")?.as_str() == Some("update");
    if is_update && !finisher.option("whereClause")?.to_bool() {
        return Err(finisher_exception(
            1480469086,
            "An empty option \"whereClause\" is not allowed in update mode.",
        ));
    }
    let table = match finisher.option("table")? {
        Value::String(table) => String::from_utf8_lossy(&table).into_owned(),
        _ => String::new(),
    };
    let mut data = Array::new();
    if let Value::Array(mappings) = finisher.option("databaseColumnMappings")? {
        for (column, mapping) in mappings.iter() {
            let path = format!("databaseColumnMappings.{}.value", key_string(column));
            let value = finisher.option(&path)?;
            let skips_empty =
                matches!(mapping, Value::Array(mapping) if is_true(mapping, "skipIfValueIsEmpty"));
            if value.to_bool() || !skips_empty {
                data.insert(column.clone(), value);
            }
        }
    }
    if let Value::Array(elements) = finisher.option("elements")? {
        add_values(finisher, &elements, &mut data)?;
    }
    add_system_fields(finisher, &table, is_update, &mut data);
    if data.is_empty() {
        return Ok(());
    }
    let connection = finisher.extbase().services().connection();
    let failure = |error: typo3_database::Error| {
        if error.is_unsupported() {
            return Error::from(error);
        }
        let message = format!(
            "Failed to save data to database table: {table}. Error message:{}",
            error.message
        );
        finisher_exception(1754050114, message)
    };
    let data = row(&data)?;
    if is_update {
        let mut identifiers = Array::new();
        if let Value::Array(conditions) = finisher.option("whereClause")? {
            for column in conditions.keys() {
                let path = format!("whereClause.{}", key_string(column));
                identifiers.insert(column.clone(), finisher.option(&path)?);
            }
        }
        connection
            .update(&table, &data, &row(&identifiers)?)
            .map_err(failure)?;
        return Ok(());
    }
    connection.insert_typed(&table, &data).map_err(failure)?;
    // Tables without a generated uid have none.
    let uid = connection.last_insert_id().unwrap_or(0);
    let identifier = &finisher.identifier;
    let identifier = identifier.strip_suffix("Finisher").unwrap_or(identifier);
    let variables = &finisher.context.variables;
    variables.add(identifier, &format!("insertedUids.{iteration}"), uid.into())
}

/// `prepareData()`: the values of the elements that are mapped on a column.
fn add_values(finisher: &Execution, elements: &Array, data: &mut Array) -> Result<()> {
    let runtime = finisher.runtime();
    for (identifier, value) in runtime.state().form_values.iter() {
        let identifier = key_string(identifier);
        let Some(configuration) = elements.array_at(&[&identifier]) else {
            continue;
        };
        let is_empty = value.is_null() || value.as_str() == Some("");
        if is_empty && is_true(configuration, "skipIfValueIsEmpty") {
            continue;
        }
        let Some(column) = isset(configuration, "mapOnDatabaseColumn") else {
            continue;
        };
        if runtime.form().element(&identifier).is_none() {
            continue;
        }
        let value = column_value(finisher, configuration, value)?;
        data.insert(value_to_string(column)?.as_str(), value);
    }
    Ok(())
}

fn column_value(finisher: &Execution, configuration: &Array, value: &Value) -> Result<Value> {
    if let Value::Array(values) = value {
        let texts = values.values().map(|value| match value {
            // As PHP converts it.
            Value::Array(_) => Ok(b"Array".to_vec()),
            value => value_to_bytes(value),
        });
        let texts = texts.collect::<std::result::Result<Vec<_>, _>>()?;
        return Ok(Value::String(texts.join(&b',')));
    }
    if let Value::Object(object) = value {
        let date = object
            .as_any()
            .and_then(|object| object.downcast_ref::<PhpDateTime>());
        let Some(date) = date else {
            return crate::upload::database_value(configuration, value);
        };
        let format = match isset(configuration, "dateFormat") {
            Some(format) => value_to_bytes(format)?,
            None => b"U".to_vec(),
        };
        return Ok(date.get().format(&format).into());
    }
    if value.to_bool() && is_true(configuration, "hashed") {
        let variables = finisher.extbase().services().configuration_variables();
        let password = value_to_string(value)?;
        let algorithms = variables.at(&["SYS", "availablePasswordHashAlgorithms"]);
        let factory = PasswordHashFactory {
            available: algorithms.unwrap_or(&Value::Null),
            frontend: variables.at(&["FE", "passwordHashing"]),
            backend: variables.at(&["BE", "passwordHashing"]),
        };
        let hashed = factory
            .default_hash_instance("FE")?
            .hashed_password(password.as_bytes())?;
        return Ok(hashed.map_or(Value::Null, Value::from));
    }
    Ok(value.clone())
}

/// `addSystemFieldsToDatabaseData()`.
fn add_system_fields(finisher: &Execution, table: &str, is_update: bool, data: &mut Array) {
    let services = finisher.extbase().services();
    let tca = services.tca();
    let Some(ctrl) = tca.ctrl(table) else {
        return;
    };
    let names = if is_update {
        &["tstamp"][..]
    } else {
        &["crdate", "tstamp"]
    };
    for name in names {
        let column = ctrl.get(*name).and_then(serde_json::Value::as_str);
        if let Some(column) = column.filter(|column| !column.is_empty())
            && isset(data, column).is_none()
        {
            data.insert(column, services.exec_time());
        }
    }
}

/// The values as the driver takes them.
fn row(data: &Array) -> Result<Row> {
    let entries = data.iter().map(|(column, value)| {
        let value = match value {
            Value::Null => typo3_database::Value::Null,
            Value::Int(value) => (*value).into(),
            Value::Float(value) => (*value).into(),
            Value::Bool(value) => (*value).into(),
            Value::String(text) => match String::from_utf8(text.clone()) {
                Ok(text) => text.into(),
                Err(error) => typo3_database::Value::Blob(error.into_bytes()),
            },
            value => {
                return Err(Error::unsupported(format!(
                    "a value of the type {} for a column",
                    crate::validation::gettype(value)
                )));
            }
        };
        Ok((key_string(column), value))
    });
    entries.collect()
}
