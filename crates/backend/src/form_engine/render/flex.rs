//! The containers of flex form fields: `FlexFormEntryContainer`, `FlexFormTabsContainer`,
//! `FlexFormNoTabsContainer`, `FlexFormElementContainer`, `FlexFormSectionContainer` and
//! `FlexFormContainerContainer`.

use typo3_fluid_typo3::icon::IconSize;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use super::{NodeResult, implode_attributes, module};
use crate::Error;
use crate::form_engine::{FormData, FormEngine, array_of, filled, key_string, string_of};
use crate::php::{htmlspecialchars, to_string};

fn md5(value: &str) -> String {
    typo3_datahandler::php::md5(value.as_bytes())
}

/// Where an element of a flex form is, for the elements that request data of their own; empty
/// for other fields.
#[derive(Default)]
pub(crate) struct FlexFormPosition {
    pub data_structure_identifier: String,
    pub sheet: String,
    pub field: String,
    pub container: String,
    pub container_field: String,
    pub container_identifier: String,
    pub is_new_container: bool,
}

impl FlexFormPosition {
    pub fn of(data: &FormData) -> Self {
        let field = data.string(&["fieldName"]);
        let config = ["processedTca", "columns", &field, "config"];
        if data.string(&[&config[..], &["type"]].concat()) != "flex" {
            return Self::default();
        }
        Self {
            data_structure_identifier: data
                .string(&[&config[..], &["dataStructureIdentifier"]].concat()),
            sheet: data.string(&["flexFormSheetName"]),
            field: data.string(&["flexFormFieldName"]),
            container: data.string(&["flexFormContainerName"]),
            container_field: data.string(&["flexFormContainerFieldName"]),
            container_identifier: data.string(&["flexFormContainerIdentifier"]),
            is_new_container: data.filled(&["flexSectionContainerPreparation"]),
        }
    }

    /// Whether the element is one of a section container.
    pub fn in_container(&self) -> bool {
        !self.container_field.is_empty() && self.container_field != "0"
    }

    /// `flexSectionContainerPreparation`: the container to add to the record.
    pub fn container_preparation(&self) -> Array {
        let mut preparation = Array::new();
        preparation.insert("flexFormSheetName", self.sheet.as_str());
        preparation.insert("flexFormFieldName", self.field.as_str());
        preparation.insert("flexFormContainerName", self.container.as_str());
        preparation.insert(
            "flexFormContainerIdentifier",
            self.container_identifier.as_str(),
        );
        preparation
    }
}

impl FormEngine<'_, '_, '_> {
    /// `FlexFormEntryContainer`.
    pub(super) fn flex_form_entry_container(&self, data: &FormData) -> Result<NodeResult, Error> {
        let config = data.array(&["parameterArray", "fieldConf", "config"]);
        let data_structure = array_of(&config, "ds");
        let mut options = data.clone();
        options.set(
            &["flexFormDataStructureIdentifier"],
            string_of(&config, "dataStructureIdentifier"),
        );
        options.set(
            &["renderType"],
            if array_of(&data_structure, "sheets").len() > 1 {
                "flexFormTabsContainer"
            } else {
                "flexFormNoTabsContainer"
            },
        );
        options.set(&["flexFormDataStructureArray"], data_structure);
        options.set(
            &["flexFormRowData"],
            data.at(&["parameterArray", "itemFormElValue"])
                .cloned()
                .unwrap_or(Value::Null),
        );
        let mut result = self.render(&options)?;
        result.html = self.wrap_container_with_fieldset_and_legend(
            data,
            &format!("<div class=\"panel\">{}</div>", result.html),
        )?;
        Ok(result)
    }

    /// The options of the elements of a sheet.
    fn sheet_options(data: &FormData, sheet: &str, elements: Array) -> FormData {
        let mut options = data.clone();
        options.set(&["flexFormDataStructureArray"], elements);
        options.set(
            &["flexFormRowData"],
            data.array(&["flexFormRowData", "data", sheet, "lDEF"]),
        );
        options.set(&["flexFormSheetName"], sheet);
        options.set(&["flexFormFormPrefix"], format!("[data][{sheet}][lDEF]"));
        options.set(&["renderType"], "flexFormElementContainer");
        options
    }

    /// `FlexFormNoTabsContainer`.
    pub(super) fn flex_form_no_tabs_container(&self, data: &FormData) -> Result<NodeResult, Error> {
        let sheets = data.array(&["flexFormDataStructureArray", "sheets"]);
        let sheet = sheets.keys().last().map(key_string).unwrap_or_default();
        let Some(elements) = sheets.array_at(&[&sheet, "ROOT", "el"]) else {
            return Ok(NodeResult {
                html:
                    "Data Structure ERROR: No ['ROOT']['el'] element found in flex form definition."
                        .into(),
                ..Default::default()
            });
        };
        let mut result = NodeResult::default();
        let information =
            self.container_expansion_with_defaults(data, "fieldInformation", Array::new())?;
        result.html = information.html.clone();
        result.merge(information, false);
        let child = self.render(&Self::sheet_options(data, &sheet, elements.clone()))?;
        result.merge(child, true);
        Ok(result)
    }

    /// `FlexFormTabsContainer`.
    pub(super) fn flex_form_tabs_container(&self, data: &FormData) -> Result<NodeResult, Error> {
        let mut result = NodeResult::default();
        result.module(module("@typo3/backend/tab.js"));
        let dom_id = format!(
            "DTM-{}",
            md5(&data.string(&["parameterArray", "itemFormElName"]))
        );
        let mut items = Array::new();
        let mut tab_counter = 0;
        for (name, sheet) in data.array(&["flexFormDataStructureArray", "sheets"]).iter() {
            let name = key_string(name);
            let root = match sheet {
                Value::Array(sheet) => array_of(sheet, "ROOT"),
                _ => Array::new(),
            };
            let Some(Value::Array(elements)) = root.get(&Key::from("el")) else {
                continue;
            };
            tab_counter += 1;
            let mut options = Self::sheet_options(data, &name, elements.clone());
            let mut stack = data.array(&["tabAndInlineStack"]);
            stack.push(crate::form_engine::list([
                "tab".to_string(),
                format!("{dom_id}-{tab_counter}"),
            ]));
            options.set(&["tabAndInlineStack"], stack);
            let child = self.render(&options)?;
            if !child.html.is_empty() {
                let label = |key: &str, default: &str| -> Result<String, Error> {
                    let label = string_of(&root, key).trim().to_string();
                    if label.is_empty() || label == "0" {
                        return Ok(default.to_string());
                    }
                    self.sl(&label)
                };
                let mut item = Array::new();
                item.insert("label", label("sheetTitle", &name)?);
                item.insert("content", child.html.as_str());
                item.insert("description", label("sheetDescription", "")?);
                item.insert("linkTitle", label("sheetShortDescr", "")?);
                items.push(item);
            }
            result.merge(child, false);
        }
        let information =
            self.container_expansion_with_defaults(data, "fieldInformation", Array::new())?;
        let information_html = information.html.clone();
        result.merge(information, false);
        result.html = format!("{information_html}{}", self.tab_menu(items, dom_id)?);
        Ok(result)
    }

    /// `FlexFormElementContainer`.
    pub(super) fn flex_form_element_container(&self, data: &FormData) -> Result<NodeResult, Error> {
        let row = data.array(&["flexFormRowData"]);
        let prefix = data.string(&["flexFormFormPrefix"]);
        let parameters = data.array(&["parameterArray"]);
        let mut result = NodeResult::default();
        for (name, element) in data.array(&["flexFormDataStructureArray"]).iter() {
            let Value::Array(element) = element else {
                continue;
            };
            let name = key_string(name);
            let element_row = array_of(&row, &name);
            if string_of(element, "type") == "array" {
                if !filled(element, "section") {
                    result.html = format!("\nSection expected at {name} but not found");
                    continue;
                }
                let mut options = data.clone();
                options.set(&["flexFormDataStructureArray"], element.clone());
                options.set(&["flexFormRowData"], array_of(&element_row, "el"));
                options.set(&["flexFormFieldName"], name.as_str());
                options.set(&["renderType"], "flexFormSectionContainer");
                let section = self.render(&options)?;
                result.merge(section, true);
                continue;
            }
            let config = array_of(element, "config");
            if config.is_empty() {
                continue;
            }
            let on_change = string_of(element, "onChange");
            let mut field_conf = Array::new();
            field_conf.insert("label", self.sl(string_of(element, "label").trim())?);
            field_conf.insert("config", config.clone());
            field_conf.insert("children", array_of(element, "children"));
            field_conf.insert("onChange", on_change.as_str());
            if filled(element, "description") {
                field_conf.insert("description", string_of(element, "description"));
            }
            let mut change = array_of(&parameters, "fieldChangeFunc");
            if on_change == "reload" {
                change.insert("alert", self.reload_on_field_change()?);
            }
            let element_name = format!(
                "{}{prefix}[{name}][vDEF]",
                string_of(&parameters, "itemFormElName")
            );
            if change.contains_key(&Key::from("TBE_EDITOR_fieldChanged")) {
                change.set_at(
                    &["TBE_EDITOR_fieldChanged", "data", "elementName"],
                    element_name.as_str(),
                );
            }
            let mut element_parameters = Array::new();
            element_parameters.insert("fieldConf", field_conf);
            element_parameters.insert("fieldChangeFunc", change);
            element_parameters.insert("label", string_of(&parameters, "label"));
            element_parameters.insert("itemFormElName", element_name);
            element_parameters.insert(
                "itemFormElValue",
                match element_row.get(&Key::from("vDEF")) {
                    Some(value) => value.clone(),
                    None => config
                        .get(&Key::from("default"))
                        .filter(|v| !v.is_null())
                        .cloned()
                        .unwrap_or_else(|| Value::from("")),
                },
            );
            let mut options = data.clone();
            options.set(
                &[if data.filled(&["flexFormFieldName"]) {
                    "flexFormContainerFieldName"
                } else {
                    "flexFormFieldName"
                }],
                name.as_str(),
            );
            options.set(&["parameterArray"], element_parameters);
            options.set(
                &["elementBaseName"],
                format!(
                    "{}{prefix}[{name}][vDEF]",
                    data.string(&["elementBaseName"])
                ),
            );
            options.set(
                &["renderType"],
                if filled(&config, "renderType") {
                    string_of(&config, "renderType")
                } else {
                    string_of(&config, "type")
                },
            );
            let child = self.render(&options)?;
            if !child.html.is_empty() && child.html != "0" {
                result.html.push_str(
                    &[
                        &format!(
                            "<div class=\"form-section\" data-id=\"{}\">",
                            htmlspecialchars(&name)
                        ),
                        "<div class=\"form-group t3js-formengine-palette-field t3js-formengine-validation-marker\">",
                        "<div class=\"formengine-field-item t3js-formengine-field-item\">",
                        &child.html,
                        "</div>",
                        "</div>",
                        "</div>",
                    ]
                    .join("\n"),
                );
                result.merge(child, false);
            }
        }
        Ok(result)
    }

    /// The ids of a section container start with this, followed by its sheet and field.
    fn section_id(data: &FormData, prefix: &str) -> String {
        format!(
            "{prefix}-{}-{}-{}-{}",
            data.string(&["flexFormSheetName"]),
            data.string(&["fieldName"]),
            md5(&data.string(&["flexFormFieldName"])),
            md5(&data.string(&["elementBaseName"]))
        )
    }

    /// `FlexFormSectionContainer`.
    pub(super) fn flex_form_section_container(&self, data: &FormData) -> Result<NodeResult, Error> {
        let data_structure = data.array(&["flexFormDataStructureArray"]);
        let row = data.array(&["flexFormRowData"]);
        let sheet = data.string(&["flexFormSheetName"]);
        let field = data.string(&["flexFormFieldName"]);
        let default_language = self.user(|user| user.check_language_access(0));
        let mut result = NodeResult::default();
        for (identifier, container) in array_of(&data_structure, "children").iter() {
            let identifier = key_string(identifier);
            let containers = array_of(&row, &identifier);
            let container_type = containers.keys().next().map(key_string).unwrap_or_default();
            let mut options = data.clone();
            options.set(
                &["flexFormRowData"],
                array_of(&array_of(&containers, &container_type), "el"),
            );
            options.set(&["flexFormDataStructureArray"], container.clone());
            options.set(
                &["flexFormFormPrefix"],
                format!("{}[{field}][el]", data.string(&["flexFormFormPrefix"])),
            );
            options.set(&["flexFormContainerName"], container_type);
            options.set(&["flexFormContainerIdentifier"], identifier);
            options.set(&["renderType"], "flexFormContainerContainer");
            let child = self.render(&options)?;
            result.merge(child, true);
        }
        let container_id = Self::section_id(data, "flexform-section-container");
        let hashed_id = format!(
            "section-{}",
            md5(&Self::section_id(data, "flexform-section"))
        );
        let title = |structure: &Array| -> Result<String, Error> {
            let title = string_of(structure, "title").trim().to_string();
            if title.is_empty() || title == "0" {
                return Ok(String::new());
            }
            self.sl(&title)
        };
        let mut templates = String::new();
        for (name, definition) in array_of(&data_structure, "el").iter() {
            let definition = match definition {
                Value::Array(definition) => definition.clone(),
                _ => Array::new(),
            };
            let attribute =
                |name: &str, value: String| format!("data-{name}=\"{}\"", htmlspecialchars(&value));
            templates.push_str(
                &[
                    "<a".to_string(),
                    "href=\"#\"".into(),
                    "class=\"btn btn-default t3js-flex-container-add\"".into(),
                    attribute("vanillauid", data.int(&["vanillaUid"]).to_string()),
                    attribute("databaserowuid", data.string(&["databaseRow", "uid"])),
                    attribute("command", data.command()),
                    attribute("tablename", data.table()),
                    attribute("fieldname", data.string(&["fieldName"])),
                    attribute("recordtypevalue", data.string(&["recordTypeValue"])),
                    attribute("flexformsheetname", sheet.clone()),
                    attribute("flexformfieldname", field.clone()),
                    attribute("flexformcontainername", key_string(name)),
                    attribute("target", format!("#{hashed_id}")),
                    ">".into(),
                    self.icon_html("actions-document-new")?,
                    htmlspecialchars(&typo3_backend_utility::php::fixed_lgd_cs(
                        &title(&definition)?,
                        30,
                    )),
                    "</a>".into(),
                ]
                .join("\n"),
            );
        }
        let create_elements = if default_language {
            [
                "<div class=\"t3-form-field-add-flexsection\">",
                "<div class=\"btn-group\">",
                &templates,
                "</div>",
                "</div>",
            ]
            .join("\n")
        } else {
            String::new()
        };
        let toggle_all =
            htmlspecialchars(&self.sl(
                "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.toggleall",
            )?);
        result.html = [
            "<div class=\"form-section\">".to_string(),
            format!(
                "<div class=\"t3-form-field-container t3-form-flex\" id=\"{}\" data-section=\"#{hashed_id}\">",
                htmlspecialchars(&container_id)
            ),
            "<fieldset>".into(),
            "<legend class=\"form-label t3js-formengine-label\">".into(),
            htmlspecialchars(&title(&data_structure)?),
            "</legend>".into(),
            "<div class=\"form-group\">".into(),
            format!(
                "<button class=\"btn btn-default t3-form-flexsection-toggle\" type=\"button\" title=\"{toggle_all}\">"
            ),
            format!("{}{toggle_all}", self.icon_html("actions-move-right")?),
            "</button>".into(),
            "</div>".into(),
            "<div".into(),
            format!("id=\"{hashed_id}\""),
            "class=\"panel-group panel-hover t3-form-field-container-flexsection t3-flex-container\""
                .into(),
            format!(
                "data-t3-flex-allow-restructure=\"{}\"",
                i64::from(default_language)
            ),
            ">".into(),
            std::mem::take(&mut result.html),
            "</div>".into(),
            create_elements,
            "</fieldset>".into(),
            "</div>".into(),
            "</div>".into(),
        ]
        .join("\n");
        let mut instruction =
            module("@typo3/backend/form-engine/container/flex-form-section-container.js");
        instruction.instance(vec![Value::from(container_id)]);
        result.module(instruction);
        Ok(result)
    }

    /// `FlexFormContainerContainer`.
    pub(super) fn flex_form_container_container(
        &self,
        data: &FormData,
    ) -> Result<NodeResult, Error> {
        let prefix = data.string(&["flexFormFormPrefix"]);
        let identifier = data.string(&["flexFormContainerIdentifier"]);
        let action_field = format!(
            "data[{}][{}][{}]{prefix}[{identifier}][_ACTION]",
            data.table(),
            data.string(&["databaseRow", "uid"]),
            data.string(&["fieldName"])
        );
        let mut actions = Vec::new();
        if self.user(|user| user.check_language_access(0)) {
            for (classes, icon, label) in [
                (
                    "t3js-delete",
                    "actions-edit-delete",
                    "LLL:EXT:core/Resources/Private/Language/locallang_common.xlf:delete",
                ),
                (
                    "t3js-sortable-handle sortableHandle",
                    "actions-move-move",
                    "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:sortable.dragmove",
                ),
            ] {
                let icon = self.icon(icon, IconSize::Small)?;
                icon.set_title(Some(&self.sl(label)?));
                actions.push(format!(
                    "<button type=\"button\" class=\"btn btn-default {classes}\">{}</button>",
                    icon.render(None).map_err(crate::view::fluid_error)?
                ));
            }
        }
        let mut options = data.clone();
        options.set(
            &["flexFormFormPrefix"],
            format!(
                "{prefix}[{identifier}][{}][el]",
                data.string(&["flexFormContainerName"])
            ),
        );
        options.set(
            &["flexFormDataStructureArray"],
            data.array(&["flexFormDataStructureArray", "el"]),
        );
        options.set(&["renderType"], "flexFormElementContainer");
        let content = self.render(&options)?;
        let title = data.string(&["flexFormDataStructureArray", "title"]);
        let title = match title.trim() {
            "" | "0" => String::new(),
            title => self.sl(title)?,
        };
        let parent = Self::section_id(data, "flexform-section-container");
        let dom_id = format!("{parent}-{identifier}");
        let attributes = |list: &[(&str, &str)]| {
            implode_attributes(
                &list
                    .iter()
                    .map(|(name, value)| (name.to_string(), value.to_string()))
                    .collect::<Vec<_>>(),
            )
        };
        let mut result = NodeResult {
            html: [
                format!(
                    "<div {}>",
                    attributes(&[
                        ("class", "panel panel-default t3js-flex-section"),
                        ("data-parent", &parent),
                        ("data-flexform-container-id", &identifier),
                    ])
                ),
                "<div class=\"panel-heading\">".into(),
                "<div class=\"panel-heading-row\">".into(),
                format!(
                    "<button {}>",
                    attributes(&[
                        ("class", "panel-button collapsed"),
                        ("type", "button"),
                        ("data-bs-toggle", "collapse"),
                        ("data-bs-target", &format!("#{dom_id}")),
                        ("aria-controls", &dom_id),
                        ("aria-expanded", "false"),
                    ])
                ),
                "<span class=\"caret\"></span>".into(),
                "<div class=\"panel-title\">".into(),
                "<output class=\"content-preview\"></output>".into(),
                format!(
                    "<span class=\"panel-meta\">{}</span>",
                    htmlspecialchars(&title)
                ),
                "</div>".into(),
                "</button>".into(),
                "<div class=\"panel-actions t3js-formengine-irre-control\">".into(),
                "<div class=\"btn-group btn-group-sm\">".into(),
                actions.join("\n"),
                "</div>".into(),
                "</div>".into(),
                "</div>".into(),
                "</div>".into(),
                format!(
                    "<div id=\"{}\" class=\"panel-collapse collapse t3js-flex-section-content\">",
                    htmlspecialchars(&dom_id)
                ),
                content.html.clone(),
                "</div>".into(),
                format!(
                    "<input class=\"t3js-flex-control-action\" type=\"hidden\" name=\"{}\" value=\"\" />",
                    htmlspecialchars(&action_field)
                ),
                "</div>".into(),
            ]
            .join("\n"),
            ..Default::default()
        };
        result.merge(content, false);
        Ok(result)
    }

    /// `ReloadOnFieldChange` with the confirmation setting of the user.
    pub(super) fn reload_on_field_change(&self) -> Result<Array, Error> {
        let confirmation = {
            let ctx = self.shell.scope.auth();
            let mut user = self.shell.scope.user.borrow_mut();
            user.as_mut()
                .expect("backend user")
                .js_confirmation(&ctx, 1)?
        };
        let mut reload = Array::new();
        reload.insert("name", "typo3-backend-form-reload");
        reload.set_at(&["data", "confirmation"], confirmation);
        Ok(reload)
    }

    /// `AbstractContainer::renderTabMenu()`.
    pub(super) fn tab_menu(&self, items: Array, dom_id: String) -> Result<String, Error> {
        let mut variables = Array::new();
        variables.insert("id", dom_id);
        variables.insert("items", items);
        variables.insert("defaultTabIndex", 1);
        variables.insert("wrapContent", false);
        variables.insert("storeLastActiveTab", true);
        self.render_template("Form/Tabs", variables)
    }
}

/// `(string)` of a flag in a data attribute.
pub(super) fn flag(value: bool) -> &'static str {
    if value { "1" } else { "" }
}

/// `implode(',', $itemFormElValue)`.
pub(super) fn implode_item_values(data: &FormData) -> String {
    match data.at(&["parameterArray", "itemFormElValue"]) {
        Some(Value::Array(values)) => values.values().map(to_string).collect::<Vec<_>>().join(","),
        _ => String::new(),
    }
}
