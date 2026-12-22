//! `FormFlexAjaxController` of `typo3/cms-backend` (AJAX route `record_flex_container_add`): a
//! new container of a flex form section.

use typo3_frontend::Response;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::form_engine::data::CompilerInput;
use crate::form_engine::render::FlexFormPosition;
use crate::form_engine::{FormEngine, string_of, unique_id};
use crate::php::to_int;
use crate::shell::Shell;

/// `FormFlexAjaxController::containerAdd()`.
pub(crate) fn container_add(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let engine = FormEngine::new(&shell);
    let body = request.body.clone().unwrap_or_default();
    let table = string_of(&body, "tableName");
    let field = string_of(&body, "fieldName");
    let command = string_of(&body, "command");
    let position = FlexFormPosition {
        sheet: string_of(&body, "flexFormSheetName"),
        field: string_of(&body, "flexFormFieldName"),
        container: string_of(&body, "flexFormContainerName"),
        container_identifier: unique_id(""),
        ..Default::default()
    };
    let mut extra = Array::new();
    extra.insert(
        "recordTypeValue",
        body.get(&Key::from("recordTypeValue"))
            .cloned()
            .unwrap_or(Value::Null),
    );
    extra.insert(
        "flexSectionContainerPreparation",
        position.container_preparation(),
    );
    if command == "new" {
        extra.set_at(&["databaseRow", "uid"], string_of(&body, "databaseRowUid"));
    }
    let mut data = engine.compile(CompilerInput {
        table: table.clone(),
        vanilla_uid: Value::Int(body.get(&Key::from("vanillaUid")).map(to_int).unwrap_or(0)),
        command,
        return_url: None,
        default_values: None,
        override_values: None,
        extra,
    })?;
    let config = data.array(&["processedTca", "columns", &field, "config"]);
    let identifier = position.container_identifier.as_str();
    data.set(
        &["flexFormDataStructureArray"],
        config
            .at(&[
                "ds",
                "sheets",
                &position.sheet,
                "ROOT",
                "el",
                &position.field,
                "children",
                identifier,
            ])
            .cloned()
            .unwrap_or(Value::Null),
    );
    data.set(
        &["flexFormDataStructureIdentifier"],
        string_of(&config, "dataStructureIdentifier"),
    );
    data.set(&["fieldName"], field.as_str());
    data.set(&["flexFormFieldName"], position.field.as_str());
    data.set(&["flexFormSheetName"], position.sheet.as_str());
    data.set(&["flexFormContainerName"], position.container.as_str());
    data.set(&["flexFormContainerIdentifier"], identifier);
    data.set(
        &["flexFormFormPrefix"],
        format!("[data][{}][lDEF][{}][el]", position.sheet, position.field),
    );
    let row = data.array(&[
        "databaseRow",
        &field,
        "data",
        &position.sheet,
        "lDEF",
        &position.field,
        "el",
        identifier,
        &position.container,
        "el",
    ]);
    data.set(&["flexFormRowData"], row);
    let uid = data.string(&["databaseRow", "uid"]);
    let element_name = format!("data[{table}][{uid}][{field}]");
    data.set(&["parameterArray", "itemFormElName"], element_name.as_str());
    let mut change = Array::new();
    change.insert("name", "typo3-backend-form-update-value");
    for (name, value) in [
        ("tableName", table),
        ("identifier", uid),
        ("fieldName", field),
        ("elementName", element_name),
    ] {
        change.set_at(&["data", name], value);
    }
    data.set(
        &[
            "parameterArray",
            "fieldChangeFunc",
            "TBE_EDITOR_fieldChanged",
        ],
        change,
    );
    data.set(&["renderType"], "flexFormContainerContainer");
    let rendered = engine.render(&data)?;
    let mut json = Array::new();
    json.insert("html", rendered.html.as_str());
    let mut items = Vec::new();
    crate::form_inline_ajax::add_assets(&engine, &mut json, &mut items, &rendered)?;
    json.insert("scriptItems", items.into_iter().collect::<Array>());
    Ok(crate::tree::json_response(&Value::Array(json)))
}
