//! `FormSelectTreeAjaxController` of `typo3/cms-backend` (AJAX route `record_tree_data`): the
//! items of a select or category tree of an edit form.

use typo3_frontend::Response;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::form_engine::FormEngine;
use crate::form_engine::data::CompilerInput;
use crate::form_engine::render::FlexFormPosition;
use crate::php::{to_int, to_string};
use crate::shell::Shell;

/// Reduces the data structure of a flex form field to the element the tree belongs to.
fn reduce_data_structure(
    engine: &FormEngine<'_, '_, '_>,
    processed_tca: &mut Array,
    field: &str,
    position: &FlexFormPosition,
) -> Result<(), Error> {
    let identifier = position.data_structure_identifier.as_str();
    let mut data_structure = engine
        .data_structure_by_identifier(identifier)?
        .ok_or_else(|| {
            Error::unsupported(format!("the data structure identifier {identifier:?}"))
        })?;
    let element = ["sheets", &position.sheet, "ROOT", "el", &position.field];
    let container_field = ["el", &position.container, "el", &position.container_field];
    let mut reduced = Array::new();
    reduced.set_at(&["sheets", &position.sheet, "ROOT", "type"], "array");
    if !position.in_container() {
        if let Some(found) = data_structure.at(&element) {
            reduced.set_at(&element, found.clone());
            data_structure = reduced;
        }
    } else if let Some(found) = data_structure.at(&[&element[..], &container_field].concat()) {
        reduced.set_at(&[&element[..], &["section"]].concat(), 1);
        reduced.set_at(&[&element[..], &["type"]].concat(), "array");
        reduced.set_at(
            &[&element[..], &["el", &position.container, "type"]].concat(),
            "array",
        );
        reduced.set_at(&[&element[..], &container_field].concat(), found.clone());
        data_structure = reduced;
    }
    let config = ["columns", field, "config"];
    processed_tca.set_at(&[&config[..], &["ds"]].concat(), data_structure);
    processed_tca.set_at(
        &[&config[..], &["dataStructureIdentifier"]].concat(),
        identifier,
    );
    Ok(())
}

/// `FormSelectTreeAjaxController::fetchDataAction()`.
pub(crate) fn fetch_data_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let query = |name: &str| request.query.get(&Key::from(name)).cloned();
    let text = |name: &str| {
        query(name)
            .map(|value| to_string(&value))
            .unwrap_or_default()
    };
    let table = text("tableName");
    let field = text("fieldName");
    let engine = FormEngine::new(&shell);
    let Some(mut processed_tca) = engine.tca(&table) else {
        return Err(Error::exception(
            "RuntimeException",
            1479386729,
            format!("TCA for table {table} not found"),
        ));
    };
    let Some(Value::Array(column)) = processed_tca.at(&["columns", &field]).cloned() else {
        return Err(Error::exception(
            "RuntimeException",
            1479386990,
            format!("TCA for table {table} and field {field} not found"),
        ));
    };
    let record_type_value = query("recordTypeValue").unwrap_or(Value::Null);
    processed_tca.set_at(
        &["types", &to_string(&record_type_value), "showitem"],
        field.as_str(),
    );
    let mut columns = Array::new();
    columns.insert(field.as_str(), Value::Array(column.clone()));
    processed_tca.insert("columns", columns);
    let position = FlexFormPosition {
        data_structure_identifier: text("dataStructureIdentifier"),
        sheet: text("flexFormSheetName"),
        field: text("flexFormFieldName"),
        container: text("flexFormContainerName"),
        container_field: text("flexFormContainerFieldName"),
        container_identifier: text("flexFormContainerIdentifier"),
        is_new_container: query("flexFormSectionContainerIsNew").is_some_and(|v| v.to_bool()),
    };
    let is_flex = column.at(&["config", "type"]).map(to_string).as_deref() == Some("flex");
    if is_flex {
        reduce_data_structure(&engine, &mut processed_tca, &field, &position)?;
    }
    let mut extra = Array::new();
    extra.insert("processedTca", processed_tca);
    extra.insert("recordTypeValue", record_type_value);
    extra.insert("selectTreeCompileItems", true);
    extra.insert(
        "flexSectionContainerPreparation",
        if is_flex && position.in_container() && position.is_new_container {
            position.container_preparation()
        } else {
            Array::new()
        },
    );
    let decode = |name: &str| -> Result<Option<Array>, Error> {
        let json = text(name);
        if !Value::from(json.as_str()).to_bool() {
            return Ok(None);
        }
        match crate::shell::json_decode(&json) {
            Some(Value::Array(values)) => Ok(Some(values)),
            _ => Err(Error::unsupported(format!(
                "{name} that are not a JSON array"
            ))),
        }
    };
    let form_data = engine.compile_group(
        CompilerInput {
            table: table.clone(),
            vanilla_uid: Value::Int(to_int(&query("uid").unwrap_or(Value::Null))),
            command: text("command"),
            return_url: None,
            default_values: decode("defaultValues")?,
            override_values: decode("overrideValues")?,
            extra,
        },
        "tcaSelectTreeAjaxFieldData",
    )?;
    let config = ["processedTca", "columns", &field, "config"];
    let items = if is_flex {
        let element = [
            &config[..],
            &[
                "ds",
                "sheets",
                &position.sheet,
                "ROOT",
                "el",
                &position.field,
            ],
        ]
        .concat();
        let element_path: &[&str] = if position.in_container() {
            &[
                "children",
                &position.container_identifier,
                "el",
                &position.container_field,
                "config",
                "items",
            ]
        } else {
            &["config", "items"]
        };
        form_data.array(&[&element[..], element_path].concat())
    } else {
        form_data.array(&[&config[..], &["items"]].concat())
    };
    let mut data = Array::new();
    for item in items.values() {
        let item = match item {
            Value::Array(item) => item.clone(),
            _ => Array::new(),
        };
        let get = |name: &str| item.get(&Key::from(name)).filter(|v| !v.is_null());
        let string = |name: &str| Value::from(get(name).map(to_string).unwrap_or_default());
        let array = |name: &str| match get(name) {
            Some(Value::Array(values)) => Value::Array(values.clone()),
            Some(value) => {
                let mut values = Array::new();
                values.push(value.clone());
                Value::Array(values)
            }
            None => Value::Array(Array::new()),
        };
        let flag = |name: &str| Value::Bool(get(name).is_some_and(Value::to_bool));
        data.push(Value::Array(
            [
                ("type", Value::from("SelectTreeItem")),
                ("identifier", string("identifier")),
                ("parentIdentifier", string("parentIdentifier")),
                ("recordType", string("recordType")),
                ("name", string("name")),
                ("prefix", string("prefix")),
                ("suffix", string("suffix")),
                ("tooltip", string("tooltip")),
                ("depth", Value::Int(get("depth").map(to_int).unwrap_or(0))),
                ("hasChildren", flag("hasChildren")),
                ("loaded", Value::Bool(true)),
                ("icon", string("icon")),
                ("overlayIcon", string("overlayIcon")),
                ("note", Value::from("")),
                ("statusInformation", array("statusInformation")),
                ("labels", array("labels")),
                ("editable", Value::Bool(false)),
                ("deletable", Value::Bool(false)),
                ("checked", flag("checked")),
                ("selectable", flag("selectable")),
            ]
            .into_iter()
            .collect(),
        ));
    }
    Ok(crate::tree::json_response(&Value::Array(data)))
}
