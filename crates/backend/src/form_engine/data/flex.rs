//! `TcaFlexPrepare` and `TcaFlexProcess`: the data structure and the values of flex form fields,
//! each sheet and section container compiled with the providers of the `flexFormSegment` group.

use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use super::CompilerInput;
use crate::Error;
use crate::form_engine::render::override_field_conf;
use crate::form_engine::{FormData, FormEngine, array_of, filled, key_string, string_of};
use crate::php::to_string;

/// Whether an element of a data structure is a section with containers.
pub(super) fn is_section(element: &Array) -> bool {
    string_of(element, "type") == "array" && string_of(element, "section") == "1"
}

/// The names of the flex form fields of a record.
fn flex_fields(r: &FormData) -> Vec<String> {
    r.array(&["processedTca", "columns"])
        .iter()
        .filter(|(_, configuration)| {
            matches!(configuration, Value::Array(configuration)
                if string_of(&array_of(configuration, "config"), "type") == "flex")
        })
        .map(|(name, _)| key_string(name))
        .collect()
}

/// The sheets of a data structure with their elements.
fn sheets(data_structure: &Array) -> Vec<(String, Array)> {
    array_of(data_structure, "sheets")
        .iter()
        .filter_map(|(name, sheet)| match sheet {
            Value::Array(sheet) => sheet
                .array_at(&["ROOT", "el"])
                .map(|elements| (key_string(name), elements.clone())),
            _ => None,
        })
        .collect()
}

impl FormEngine<'_, '_, '_> {
    /// Runs `f` with the TCA schemata and files as the DataHandler sees them.
    fn with_flex_form_tools<R>(
        &self,
        f: impl FnOnce(&typo3_datahandler::context::Ctx<'_>) -> Result<R, typo3_datahandler::Error>,
    ) -> Result<R, Error> {
        crate::data_handler::with_environment(self.shell, |environment, user| {
            f(&typo3_datahandler::context::Ctx::new(environment, user))
                .map_err(crate::data_handler::data_handler_error)
        })
    }

    /// `FlexFormTools::parseDataStructureByIdentifier()`.
    pub(crate) fn data_structure_by_identifier(
        &self,
        identifier: &str,
    ) -> Result<Option<Array>, Error> {
        self.with_flex_form_tools(|ctx| {
            typo3_datahandler::flexform::data_structure_by_identifier(ctx, identifier)
        })
    }

    /// `TcaFlexPrepare`.
    pub(super) fn tca_flex_prepare(&self, r: &mut FormData) -> Result<(), Error> {
        for field in flex_fields(r) {
            let mut config = r.array(&["processedTca", "columns", &field, "config"]);
            let mut data_structure = None;
            match config
                .get(&Key::from("dataStructureIdentifier"))
                .filter(|v| !v.is_null())
                .map(to_string)
            {
                None => {
                    let row = r.array(&["databaseRow"]);
                    let table = r.table();
                    let resolved = self.with_flex_form_tools(|ctx| {
                        use typo3_datahandler::flexform;
                        let Some(identifier) =
                            flexform::data_structure_identifier(ctx, &table, &field, &row)?
                        else {
                            return Ok(None);
                        };
                        Ok(flexform::data_structure_by_identifier(ctx, &identifier)?
                            .map(|data_structure| (identifier, data_structure)))
                    })?;
                    if let Some((identifier, resolved)) = resolved {
                        config.insert("dataStructureIdentifier", identifier);
                        data_structure = Some(resolved);
                    }
                }
                Some(identifier) => {
                    data_structure = match config.get(&Key::from("ds")) {
                        Some(Value::Array(given)) => Some(given.clone()),
                        _ => self.data_structure_by_identifier(&identifier)?,
                    };
                }
            }
            let mut data_structure = data_structure.unwrap_or_else(|| {
                let mut empty = Array::new();
                empty.set_at(&["sheets", "sDEF"], Array::new());
                empty
            });
            if !matches!(
                data_structure.get(&Key::from("meta")),
                Some(Value::Array(_))
            ) {
                data_structure.insert("meta", Array::new());
            }
            config.insert("ds", data_structure);
            r.set(&["processedTca", "columns", &field, "config"], config);

            let mut values = match r.at(&["databaseRow", &field]) {
                Some(Value::Array(values)) => values.clone(),
                Some(xml) if !to_string(xml).is_empty() => {
                    typo3_datahandler::flexform::xml2array(&to_string(xml)).unwrap_or_default()
                }
                _ => Array::new(),
            };
            for part in ["data", "meta"] {
                if values.get(&Key::from(part)).is_none_or(Value::is_null) {
                    values.insert(part, Array::new());
                }
            }
            r.set(&["databaseRow", &field], values);
        }
        Ok(())
    }

    /// `TcaFlexProcess`.
    pub(super) fn tca_flex_process(&self, r: &mut FormData) -> Result<(), Error> {
        for field in flex_fields(r) {
            let config = ["processedTca", "columns", &field, "config"];
            if !r.isset(&[&config[..], &["dataStructureIdentifier"]].concat()) {
                return Err(Error::exception(
                    "RuntimeException",
                    1480765571,
                    "Data structure identifier must be set, typically by executing TcaFlexPrepare data provider before",
                ));
            }
            let identifier = match crate::shell::json_decode(
                &r.string(&[&config[..], &["dataStructureIdentifier"]].concat()),
            ) {
                Some(Value::Array(identifier)) => identifier,
                _ => Array::new(),
            };
            let simple_identifier = simplified_identifier(&identifier);
            let mut data_structure = r.array(&[&config[..], &["ds"]].concat());
            let ts_config = r.array(&[
                "pageTsConfig",
                "TCEFORM.",
                &format!("{}.", r.table()),
                &format!("{field}."),
                &format!("{simple_identifier}."),
            ]);
            apply_ts_config_to_sheets(&mut data_structure, &ts_config);
            if !self.is_admin() {
                self.remove_exclude_fields(
                    &mut data_structure,
                    &format!("{}:{field};{simple_identifier};", r.table()),
                );
            }
            apply_ts_config_to_fields(&mut data_structure, &ts_config);
            r.set(&[&config[..], &["ds"]].concat(), data_structure);
            self.process_flex_segments(r, &field, &ts_config)?;
            if r.filled(&["flexSectionContainerPreparation"]) {
                self.prepare_new_section_container(r, &field)?;
            }
        }
        Ok(())
    }

    /// `removeExcludeFieldsFromDataStructure()`.
    fn remove_exclude_fields(&self, data_structure: &mut Array, prefix: &str) {
        let allowed: Vec<(String, String)> = self
            .user(|user| {
                user.group_data
                    .get("non_exclude_fields")
                    .unwrap_or_default()
                    .to_string()
            })
            .split(',')
            .filter(|field| field.contains(prefix))
            .map(|field| {
                let mut parts = field.trim().split(';').skip(2).map(str::to_string);
                (
                    parts.next().unwrap_or_default(),
                    parts.next().unwrap_or_default(),
                )
            })
            .collect();
        for (sheet, elements) in sheets(data_structure) {
            for (name, element) in elements.iter() {
                let name = key_string(name);
                if matches!(element, Value::Array(element) if filled(element, "exclude"))
                    && !allowed.contains(&(sheet.clone(), name.clone()))
                {
                    data_structure.unset_at(&["sheets", &sheet, "ROOT", "el", &name]);
                }
            }
        }
    }

    /// A `flexFormSegment` run for the elements of a sheet or container.
    fn compile_flex_segment(
        &self,
        r: &FormData,
        command: &str,
        columns: Array,
        row: Array,
        ts_config: Array,
        ctrl: Array,
    ) -> Result<FormData, Error> {
        let mut extra = Array::new();
        extra.insert("pageTsConfig", ts_config);
        extra.insert("databaseRow", row);
        extra.set_at(&["processedTca", "ctrl"], ctrl);
        extra.set_at(&["processedTca", "columns"], columns);
        extra.insert("flexParentDatabaseRow", r.array(&["databaseRow"]));
        for key in ["selectTreeCompileItems", "effectivePid"] {
            extra.insert(key, r.at(&[key]).cloned().unwrap_or(Value::Null));
        }
        self.compile_group(
            CompilerInput {
                table: r.table(),
                vanilla_uid: Value::Int(0),
                command: command.into(),
                return_url: None,
                default_values: None,
                override_values: None,
                extra,
            },
            "flexFormSegment",
        )
    }

    /// `modifyDataStructureAndDataValuesByFlexFormSegmentGroup()`.
    fn process_flex_segments(
        &self,
        r: &mut FormData,
        field: &str,
        field_ts_config: &Array,
    ) -> Result<(), Error> {
        let config = ["processedTca", "columns", field, "config", "ds", "sheets"];
        let data_structure = r.array(&["processedTca", "columns", field, "config", "ds"]);
        let values = r.array(&["databaseRow", field, "data"]);
        let uid = r
            .at(&["databaseRow", "uid"])
            .cloned()
            .unwrap_or(Value::Null);
        for (sheet, elements) in sheets(&data_structure) {
            let sheet_values = values
                .array_at(&[&sheet, "lDEF"])
                .cloned()
                .unwrap_or_default();
            let element_path = |name: &str| -> Vec<String> {
                config
                    .iter()
                    .copied()
                    .chain([sheet.as_str(), "ROOT", "el", name])
                    .map(str::to_string)
                    .collect()
            };
            let mut new_columns = Array::new();
            let mut edit_columns = Array::new();
            let mut row = Array::new();
            row.insert("uid", uid.clone());
            for (name, element) in elements.iter() {
                let name = key_string(name);
                let value = array_of(&sheet_values, &name);
                match element {
                    Value::Array(element) if is_section(element) => {
                        let children =
                            self.process_section(r, field, &sheet, &name, element, &value)?;
                        let mut path = element_path(&name);
                        path.push("children".into());
                        r.set(&as_path(&path), children);
                    }
                    _ => match value.get(&Key::from("vDEF")) {
                        Some(value) => {
                            edit_columns.insert(name.as_str(), element.clone());
                            row.insert(name.as_str(), value.clone());
                        }
                        None => new_columns.insert(name.as_str(), element.clone()),
                    },
                }
            }
            let mut ts_config = field_ts_config.clone();
            ts_config.set_at(
                &["TCEFORM.", &format!("{}.", r.table())],
                array_of(field_ts_config, &format!("{sheet}.")),
            );
            // inline and file fields hand the language of the record over to new children
            let mut ctrl = Array::new();
            let language_field = r.string(&["processedTca", "ctrl", "languageField"]);
            if !language_field.is_empty()
                && let Some(language) = r.at(&["databaseRow", &language_field])
                && !elements.contains_key(&Key::from(language_field.as_str()))
            {
                row.insert(language_field.as_str(), language.clone());
                ctrl.insert("languageField", language_field);
            }
            for (command, columns) in [("new", new_columns), ("edit", edit_columns)] {
                if columns.is_empty() {
                    continue;
                }
                let segment = self.compile_flex_segment(
                    r,
                    command,
                    columns.clone(),
                    row.clone(),
                    ts_config.clone(),
                    ctrl.clone(),
                )?;
                for (name, _) in columns.iter() {
                    let name = key_string(name);
                    if let Some(value) = segment.at(&["databaseRow", &name]) {
                        r.set(
                            &["databaseRow", field, "data", &sheet, "lDEF", &name, "vDEF"],
                            value.clone(),
                        );
                    }
                    r.set(
                        &as_path(&element_path(&name)),
                        segment
                            .at(&["processedTca", "columns", &name])
                            .cloned()
                            .unwrap_or(Value::Null),
                    );
                }
            }
        }
        Ok(())
    }

    /// The existing containers of a section: their values are processed, the result is a data
    /// structure per container.
    fn process_section(
        &self,
        r: &mut FormData,
        field: &str,
        sheet: &str,
        section: &str,
        element: &Array,
        value: &Array,
    ) -> Result<Array, Error> {
        let section_path = ["databaseRow", field, "data", sheet, "lDEF", section, "el"];
        let mut children = Array::new();
        let Some(Value::Array(containers)) = value.get(&Key::from("el")) else {
            r.set(&section_path, Array::new());
            return Ok(children);
        };
        for (identifier, container) in containers.iter() {
            let Value::Array(container) = container else {
                continue;
            };
            let identifier = key_string(identifier);
            for (container_name, container_values) in container.iter() {
                let container_name = key_string(container_name);
                let Some(structure) = element.array_at(&["el", &container_name]) else {
                    continue;
                };
                let columns = array_of(structure, "el");
                let mut row = Array::new();
                row.insert(
                    "uid",
                    r.at(&["databaseRow", "uid"])
                        .cloned()
                        .unwrap_or(Value::Null),
                );
                let mut new_columns = Array::new();
                for (name, column) in columns.iter() {
                    let name = key_string(name);
                    let value = match container_values {
                        Value::Array(values) => values.at(&["el", &name, "vDEF"]).cloned(),
                        _ => None,
                    };
                    match value {
                        Some(value) => row.insert(name, value),
                        None => new_columns.insert(name, column.clone()),
                    }
                }
                if !new_columns.is_empty() {
                    let segment = self.compile_flex_segment(
                        r,
                        "new",
                        new_columns.clone(),
                        row.clone(),
                        Array::new(),
                        Array::new(),
                    )?;
                    for (name, _) in new_columns.iter() {
                        let name = key_string(name);
                        row.insert(
                            name.as_str(),
                            segment
                                .at(&["databaseRow", &name])
                                .cloned()
                                .unwrap_or(Value::Null),
                        );
                    }
                }
                if columns.is_empty() {
                    continue;
                }
                let segment = self.compile_flex_segment(
                    r,
                    "edit",
                    columns.clone(),
                    row,
                    Array::new(),
                    Array::new(),
                )?;
                self.set_container_values(
                    r,
                    &section_path,
                    &identifier,
                    &container_name,
                    &columns,
                    &segment,
                );
                let mut structure = structure.clone();
                structure.insert("el", segment.array(&["processedTca", "columns"]));
                children.insert(identifier.as_str(), structure);
            }
        }
        Ok(children)
    }

    /// Takes the processed values of a container over into the record.
    fn set_container_values(
        &self,
        r: &mut FormData,
        section_path: &[&str],
        identifier: &str,
        container: &str,
        columns: &Array,
        segment: &FormData,
    ) {
        for (name, _) in columns.iter() {
            let name = key_string(name);
            let path = [section_path, &[identifier, container, "el", &name, "vDEF"]].concat();
            r.set(
                &path,
                segment
                    .at(&["databaseRow", &name])
                    .cloned()
                    .unwrap_or(Value::Null),
            );
        }
    }

    /// `prepareNewSectionContainer()`: the container the AJAX routes add.
    fn prepare_new_section_container(&self, r: &mut FormData, field: &str) -> Result<(), Error> {
        let preparation = |key: &str| r.string(&["flexSectionContainerPreparation", key]);
        let sheet = preparation("flexFormSheetName");
        let section = preparation("flexFormFieldName");
        let container = preparation("flexFormContainerName");
        let identifier = preparation("flexFormContainerIdentifier");
        let element = [
            "processedTca",
            "columns",
            field,
            "config",
            "ds",
            "sheets",
            &sheet,
            "ROOT",
            "el",
            &section,
        ];
        let mut structure = r.array(&[&element[..], &["el", &container]].concat());
        let columns = array_of(&structure, "el");
        if columns.is_empty() {
            return Ok(());
        }
        let mut row = Array::new();
        row.insert(
            "uid",
            r.at(&["databaseRow", "uid"])
                .cloned()
                .unwrap_or(Value::Null),
        );
        let segment =
            self.compile_flex_segment(r, "new", columns.clone(), row, Array::new(), Array::new())?;
        structure.insert("el", segment.array(&["processedTca", "columns"]));
        r.set(
            &[&element[..], &["children", &identifier]].concat(),
            structure,
        );
        self.set_container_values(
            r,
            &["databaseRow", field, "data", &sheet, "lDEF", &section, "el"],
            &identifier,
            &container,
            &columns,
            &segment,
        );
        Ok(())
    }
}

fn as_path(path: &[String]) -> Vec<&str> {
    path.iter().map(String::as_str).collect()
}

/// `getSimplifiedDataStructureIdentifier()`.
fn simplified_identifier(identifier: &Array) -> String {
    if string_of(identifier, "type") != "tca" {
        return "default".into();
    }
    let key = string_of(identifier, "dataStructureKey");
    let mut parts = key.split(',');
    let first = parts.next().unwrap_or_default();
    let is_filled = |part: &&str| !part.is_empty() && *part != "0";
    parts
        .next()
        .filter(is_filled)
        .or_else(|| Some(first).filter(is_filled))
        .unwrap_or("default")
        .to_string()
}

/// `modifyOuterDataStructure()`: disabled sheets, their titles and descriptions.
fn apply_ts_config_to_sheets(data_structure: &mut Array, ts_config: &Array) {
    for (name, sheet) in array_of(data_structure, "sheets").iter() {
        let name = key_string(name);
        let Some(Value::Array(sheet_ts_config)) =
            ts_config.get(&Key::from(format!("{name}.").as_str()))
        else {
            continue;
        };
        if filled(sheet_ts_config, "disabled") {
            data_structure.unset_at(&["sheets", &name]);
            continue;
        }
        if !matches!(sheet, Value::Array(sheet) if sheet.array_at(&["ROOT", "el"]).is_some()) {
            continue;
        }
        for key in ["sheetTitle", "sheetDescription", "sheetShortDescr"] {
            if let Some(value) = sheet_ts_config.get(&Key::from(key)).filter(|v| v.to_bool()) {
                data_structure.set_at(&["sheets", &name, "ROOT", key], value.clone());
            }
        }
    }
}

/// `mergeFieldDefinitionWithPageTsConfig()` and `removeDisabledFieldsFromDataStructure()`.
fn apply_ts_config_to_fields(data_structure: &mut Array, ts_config: &Array) {
    for (sheet, elements) in sheets(data_structure) {
        for (name, element) in elements.iter() {
            let name = key_string(name);
            let Some(field_ts_config) =
                ts_config.array_at(&[&format!("{sheet}."), &format!("{name}.")])
            else {
                continue;
            };
            let path = ["sheets", &sheet, "ROOT", "el", &name];
            if filled(field_ts_config, "disabled") {
                data_structure.unset_at(&path);
            } else if let Value::Array(element) = element
                && let Some(config) = element.get(&Key::from("config"))
            {
                data_structure.set_at(
                    &[&path[..], &["config"]].concat(),
                    override_field_conf(config.clone(), field_ts_config),
                );
            }
        }
    }
}
