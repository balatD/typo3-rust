//! The field controls: `ElementBrowser`, `InsertClipboard`, `LinkPopup`, `EditPopup`,
//! `AddRecord`, `ListModule`, `ResetSelection` and `PasswordGenerator`.

use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use super::super::{Attributes, ControlResult, NodeResult, json, module, on_field_change_items};
use crate::Error;
use crate::form_engine::data::trim_explode;
use crate::form_engine::{FormData, FormEngine, string_of, unique_id};
use crate::php::to_string;

impl FormEngine<'_, '_, '_> {
    /// `ElementBrowser`.
    pub(in super::super) fn element_browser_control(
        &self,
        data: &FormData,
    ) -> Result<Option<ControlResult>, Error> {
        let table = data.table();
        let field = data.string(&["fieldName"]);
        let options = data.array(&["renderData", "fieldControlOptions"]);
        let config = data.array(&["parameterArray", "fieldConf", "config"]);
        let element_name = data.string(&["parameterArray", "itemFormElName"]);
        let kind = string_of(&config, "type");
        let mut allowed = trim_explode(",", &string_of(&config, "allowed"), true).join(",");
        if config
            .get(&Key::from("readOnly"))
            .is_some_and(Value::to_bool)
        {
            return Ok(None);
        }
        let title = match options.get(&Key::from("title")).filter(|v| v.to_bool()) {
            Some(title) => to_string(title),
            None => match kind.as_str() {
                "group" => "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.browse_db".into(),
                "folder" => "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.browse_folder".into(),
                _ => "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.browse_elements".into(),
            },
        };
        let mut object_prefix = String::new();
        if data.filled(&["isInlineChild"])
            && data.filled(&["inlineParentUid"])
            && data
                .at(&["inlineParentConfig", "foreign_table"])
                .is_some_and(
                    |value| matches!(value, Value::String(s) if s.as_slice() == table.as_bytes()),
                )
            && data
                .at(&["inlineParentConfig", "foreign_unique"])
                .is_some_and(
                    |value| matches!(value, Value::String(s) if s.as_slice() == field.as_bytes()),
                )
        {
            object_prefix = format!(
                "{}-{table}",
                crate::form_engine::inline::dom_object_id_prefix(
                    &data.array(&["inlineStructure"]),
                    &data.string(&["inlineFirstPid"])
                )
            );
        }
        let mode = if kind == "group" {
            if data.string(&["inlineParentConfig", "type"]) == "file"
                || string_of(&config, "allowed") == "sys_file"
            {
                allowed = trim_explode(",", &data.string(&["inlineParentConfig", "allowed"]), true)
                    .join(",");
                "file"
            } else {
                "db"
            }
        } else {
            "folder"
        };
        let mut attributes = Attributes::default();
        attributes.set("class", "t3js-element-browser");
        attributes.set("data-mode", mode);
        attributes.set("data-field-reference", element_name.as_str());
        attributes.set("data-allowed-types", allowed);
        attributes.set("data-irre-object-id", object_prefix);
        attributes.set("data-use-events", "true");
        if let Some(entry_point) =
            self.element_browser_entry_point(data, &table, &field, &config)?
        {
            attributes.set("data-entry-point", entry_point);
        }
        Ok(Some(ControlResult {
            icon_identifier: "actions-insert-record".into(),
            title,
            link_attributes: attributes,
            result: NodeResult::default(),
        }))
    }

    /// `ElementBrowser::addEntryPoint()`.
    fn element_browser_entry_point(
        &self,
        data: &FormData,
        _table: &str,
        _field: &str,
        config: &Array,
    ) -> Result<Option<String>, Error> {
        let Some(Value::Array(entry_points)) = config.get(&Key::from("elementBrowserEntryPoints"))
        else {
            return Ok(None);
        };
        let mut entry_point = entry_points
            .get(&Key::from("_default"))
            .map(to_string)
            .unwrap_or_default();
        if entry_point.is_empty() {
            if string_of(config, "type") == "folder" {
                return Ok(None);
            }
            let allowed = trim_explode(",", &string_of(config, "allowed"), true);
            if allowed.len() == 1
                && let Some(point) = entry_points
                    .get(&Key::from(allowed[0].as_str()))
                    .filter(|v| !v.is_null())
            {
                entry_point = to_string(point);
            }
            if entry_point.is_empty() {
                return Ok(None);
            }
        }
        if entry_point.starts_with("###") && entry_point.ends_with("###") {
            if entry_point == "###CURRENT_PID###" {
                entry_point = data.string(&["effectivePid"]);
            } else if entry_point == "###SITEROOT###"
                && matches!(
                    data.site.as_ref(),
                    crate::page_context::BackendSite::Site(_)
                )
            {
                if let crate::page_context::BackendSite::Site(site) = data.site.as_ref() {
                    entry_point = site.root_page_id.to_string();
                }
            } else {
                return Err(Error::unsupported(
                    "TSconfig markers of element browser entry points",
                ));
            }
        }
        Ok((!entry_point.is_empty()).then_some(entry_point))
    }

    /// `InsertClipboard`.
    pub(in super::super) fn insert_clipboard_control(
        &self,
        data: &FormData,
    ) -> Result<Option<ControlResult>, Error> {
        let config = data.array(&["parameterArray", "fieldConf", "config"]);
        let elements = config
            .array_at(&["clipboardElements"])
            .cloned()
            .unwrap_or_default();
        if config
            .get(&Key::from("readOnly"))
            .is_some_and(Value::to_bool)
            || elements.is_empty()
        {
            return Ok(None);
        }
        let label = self.sl(
            "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.clipInsert_db",
        )?;
        let title = crate::form_engine::sprintf(&label, &[Value::Int(elements.len() as i64)]);
        let mut items = Array::new();
        for element in elements.values() {
            let Value::Array(element) = element else {
                continue;
            };
            let mut item = Array::new();
            item.insert(
                "title",
                element
                    .get(&Key::from("title"))
                    .cloned()
                    .unwrap_or(Value::Null),
            );
            item.insert(
                "value",
                element
                    .get(&Key::from("value"))
                    .cloned()
                    .unwrap_or(Value::Null),
            );
            items.push(item);
        }
        let id = unique_id("t3js-formengine-fieldcontrol-");
        let mut attributes = Attributes::default();
        attributes.set("id", id.as_str());
        attributes.set(
            "data-element",
            data.string(&["parameterArray", "itemFormElName"]),
        );
        attributes.set("data-clipboard-items", json(&Value::Array(items)));
        let mut result = NodeResult::default();
        let mut instruction =
            module("@typo3/backend/form-engine/field-control/insert-clipboard.js");
        instruction.instance(vec![Value::from(format!("#{id}"))]);
        result.module(instruction);
        Ok(Some(ControlResult {
            icon_identifier: "actions-document-paste-into".into(),
            title,
            link_attributes: attributes,
            result,
        }))
    }

    /// `LinkPopup`.
    pub(in super::super) fn link_popup_control(
        &self,
        data: &FormData,
    ) -> Result<Option<ControlResult>, Error> {
        let options = data.array(&["renderData", "fieldControlOptions"]);
        let title = options
            .get(&Key::from("title"))
            .filter(|v| !v.is_null())
            .map(to_string)
            .unwrap_or_else(|| {
                "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.link".into()
            });
        let item_name = data.string(&["parameterArray", "itemFormElName"]);
        let mut arguments = Array::new();
        for (array_key, plain_key, argument) in [
            (
                "allowedTypes",
                "blindLinkOptions",
                ["allowedTypes", "blindLinkOptions"],
            ),
            (
                "allowedOptions",
                "blindLinkFields",
                ["allowedOptions", "blindLinkFields"],
            ),
            (
                "allowedFileExtensions",
                "allowedExtensions",
                ["allowedFileExtensions", "allowedExtensions"],
            ),
        ] {
            match options.get(&Key::from(array_key)) {
                Some(Value::Array(values)) => {
                    arguments.insert(
                        argument[0],
                        values.values().map(to_string).collect::<Vec<_>>().join(","),
                    );
                }
                _ => {
                    if let Some(value) = options.get(&Key::from(plain_key)).filter(|v| !v.is_null())
                    {
                        arguments.insert(argument[1], value.clone());
                    }
                }
            }
        }
        let mut parameters = Array::new();
        parameters.insert("params", arguments);
        parameters.insert("table", data.table());
        parameters.insert(
            "uid",
            data.at(&["databaseRow", "uid"])
                .cloned()
                .unwrap_or(Value::Null),
        );
        parameters.insert(
            "pid",
            data.at(&["databaseRow", "pid"])
                .cloned()
                .unwrap_or(Value::Null),
        );
        parameters.insert("field", data.string(&["fieldName"]));
        parameters.insert("formName", "editform");
        parameters.insert("itemName", item_name.as_str());
        parameters.insert(
            "hmac",
            self.shell.scope.backend.hash.hmac(
                &format!("editform{item_name}"),
                "wizard_js",
                typo3_authentication::security::HashAlgo::Sha1,
            ),
        );
        self.forward_on_field_change(data, &mut parameters);
        let mut wrapper = Array::new();
        wrapper.insert("P", parameters);
        let url = self.uri("wizard_link", &wrapper)?;
        let id = unique_id("t3js-formengine-fieldcontrol-");
        let label = self.sl(
            "LLL:EXT:backend/Resources/Private/Language/locallang_browse_links.xlf:openLinkWizard",
        )?;
        let mut attributes = Attributes::default();
        attributes.set("id", id.as_str());
        attributes.set("href", url);
        attributes.set("data-item-name", item_name.as_str());
        attributes.set("aria-label", label);
        let mut result = NodeResult::default();
        let mut instruction = module("@typo3/backend/form-engine/field-control/link-popup.js");
        instruction.instance(vec![Value::from(format!("#{id}"))]);
        result.module(instruction);
        Ok(Some(ControlResult {
            icon_identifier: "actions-wizard-link".into(),
            title,
            link_attributes: attributes,
            result,
        }))
    }

    /// `EditPopup`.
    pub(in super::super) fn edit_popup_control(
        &self,
        data: &FormData,
    ) -> Result<Option<ControlResult>, Error> {
        let options = data.array(&["renderData", "fieldControlOptions"]);
        let option = |name: &str, default: &str| {
            options
                .get(&Key::from(name))
                .filter(|v| !v.is_null())
                .map_or_else(|| default.to_string(), to_string)
        };
        let item_name = data.string(&["parameterArray", "itemFormElName"]);
        let identifier = data.string(&["flexFormDataStructureIdentifier"]);
        let mut path = String::new();
        if data.filled(&["flexFormDataStructureIdentifier"]) {
            path = format!(
                "sheets/{}/ROOT/el/{}",
                data.string(&["flexFormSheetName"]),
                data.string(&["flexFormFieldName"])
            );
            if data.filled(&["flexFormContainerName"]) {
                path.push_str(&format!(
                    "/el/{}/el/{}",
                    data.string(&["flexFormContainerName"]),
                    data.string(&["flexFormContainerFieldName"])
                ));
            }
            path.push_str("/config");
        }
        let mut parameters = Array::new();
        parameters.insert("table", data.table());
        parameters.insert("field", data.string(&["fieldName"]));
        parameters.insert("formName", "editform");
        parameters.insert("flexFormDataStructureIdentifier", identifier);
        parameters.insert("flexFormDataStructurePath", path);
        parameters.insert(
            "hmac",
            self.shell.scope.backend.hash.hmac(
                &format!("editform{item_name}"),
                "wizard_js",
                typo3_authentication::security::HashAlgo::Sha1,
            ),
        );
        self.forward_on_field_change(data, &mut parameters);
        let mut wrapper = Array::new();
        wrapper.insert("P", parameters);
        let mut attributes = Attributes::default();
        attributes.set("href", self.uri("wizard_edit", &wrapper)?);
        attributes.set("data-element", item_name);
        attributes.set(
            "data-window-parameters",
            option(
                "windowOpenParameters",
                "height=800,width=900,status=0,menubar=0,scrollbars=1",
            ),
        );
        Ok(Some(control(
            "actions-open",
            option(
                "title",
                "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.edit",
            ),
            "edit-popup",
            attributes,
        )))
    }

    /// `OnFieldChangeTrait::forwardOnFieldChangeQueryParams()`.
    fn forward_on_field_change(&self, data: &FormData, parameters: &mut Array) {
        let changes = on_field_change_items(&super::super::field_change_func(data));
        let serialized = typo3_php::serialize::serialize(&Value::Array(changes.clone()));
        parameters.insert("fieldChangeFunc", changes);
        parameters.insert(
            "fieldChangeFuncHash",
            self.shell.scope.backend.hash.hmac(
                &String::from_utf8_lossy(&serialized),
                "backend-link-browser",
                typo3_authentication::security::HashAlgo::Sha1,
            ),
        );
    }

    /// `AddRecord`.
    pub(in super::super) fn add_record_control(
        &self,
        data: &FormData,
    ) -> Result<Option<ControlResult>, Error> {
        let options = data.array(&["renderData", "fieldControlOptions"]);
        let config = data.array(&["parameterArray", "fieldConf", "config"]);
        let item_name = data.string(&["parameterArray", "itemFormElName"]);
        let title = options
            .get(&Key::from("title"))
            .filter(|v| !v.is_null())
            .map(to_string)
            .unwrap_or_else(|| {
                "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.createNew".into()
            });
        let set_value = options
            .get(&Key::from("setValue"))
            .filter(|v| !v.is_null())
            .map(to_string)
            .unwrap_or_else(|| "append".into());
        let Some(table) = related_table(&options, &config) else {
            return Ok(None);
        };
        let own_table = data.table();
        let uid = data.string(&["databaseRow", "uid"]);
        let field = data.string(&["fieldName"]);
        let prefix = format!("data[{own_table}][{uid}][{field}]");
        let flex_form_path = match item_name.strip_prefix(&prefix) {
            Some(rest) if rest.len() >= 2 => rest[1..rest.len() - 1].replace("][", "/"),
            Some(_) => String::new(),
            None => String::new(),
        };
        // resolvePid()
        let pid = match options.get(&Key::from("pid")).filter(|v| !v.is_null()) {
            Some(pid) => {
                let pid = to_string(pid);
                if pid == "###SITEROOT###" {
                    match data.site.as_ref() {
                        crate::page_context::BackendSite::Site(site) => {
                            site.root_page_id.to_string()
                        }
                        _ => pid,
                    }
                } else {
                    pid
                }
            }
            None if self
                .utility
                .schema(&table)
                .is_some_and(|schema| schema.root_level() == 1) =>
            {
                "0".into()
            }
            None => data.string(&["effectivePid"]),
        };
        if pid.starts_with("###") {
            return Err(Error::unsupported("TSconfig markers as pid of addRecord"));
        }
        let mut params = Array::new();
        params.insert("table", table.as_str());
        params.insert("pid", pid.as_str());
        params.insert("setValue", set_value.as_str());
        let mut p = Array::new();
        p.insert("params", params);
        p.insert("table", own_table.as_str());
        p.insert("field", field.as_str());
        p.insert(
            "uid",
            data.at(&["databaseRow", "uid"])
                .cloned()
                .unwrap_or(Value::Null),
        );
        p.insert("flexFormPath", flex_form_path.as_str());
        p.insert(
            "returnUrl",
            data.at(&["returnUrl"]).cloned().unwrap_or(Value::Null),
        );
        let mut parameters = Array::new();
        parameters.insert("P", p);
        let id = crate::form_engine::unique_id("t3js-formengine-fieldcontrol-");
        let mut attributes = Attributes::default();
        attributes.set("id", id.as_str());
        attributes.set("href", self.uri("wizard_add", &parameters)?);
        let mut result = NodeResult::default();
        let mut instruction = module("@typo3/backend/form-engine/field-control/add-record.js");
        instruction.instance(vec![Value::from(format!("#{id}"))]);
        result.module(instruction);
        Ok(Some(ControlResult {
            icon_identifier: "actions-plus".into(),
            title,
            link_attributes: attributes,
            result,
        }))
    }

    /// `ListModule`.
    pub(in super::super) fn list_module_control(
        &self,
        data: &FormData,
    ) -> Result<Option<ControlResult>, Error> {
        let options = data.array(&["renderData", "fieldControlOptions"]);
        let config = data.array(&["parameterArray", "fieldConf", "config"]);
        let Some(table) = related_table(&options, &config) else {
            return Ok(None);
        };
        let pid = match options.get(&Key::from("pid")).filter(|v| !v.is_null()) {
            Some(pid) => pid.clone(),
            None if self
                .utility
                .schema(&table)
                .is_some_and(|schema| matches!(schema.ctrl("rootLevel"), Some(Value::Int(1)))) =>
            {
                Value::Int(0)
            }
            None => Value::Int(data.int(&["effectivePid"])),
        };
        let mut params = Array::new();
        params.insert("table", table);
        params.insert("pid", pid);
        let mut p = Array::new();
        p.insert("params", params);
        p.insert("table", data.table());
        p.insert("field", data.string(&["fieldName"]));
        for (name, keys) in [
            ("uid", &["databaseRow", "uid"][..]),
            ("returnUrl", &["returnUrl"]),
        ] {
            p.insert(name, data.at(keys).cloned().unwrap_or(Value::Null));
        }
        let mut parameters = Array::new();
        parameters.insert("P", p);
        let mut attributes = Attributes::default();
        attributes.set("href", self.uri("wizard_list", &parameters)?);
        Ok(Some(control(
            "actions-list-alternative",
            options
                .get(&Key::from("title"))
                .filter(|v| !v.is_null())
                .map_or_else(
                    || {
                        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.list"
                            .into()
                    },
                    to_string,
                ),
            "list-module",
            attributes,
        )))
    }

    /// `ResetSelection`.
    pub(in super::super) fn reset_selection_control(
        &self,
        data: &FormData,
    ) -> Result<Option<ControlResult>, Error> {
        let config = data.array(&["parameterArray", "fieldConf", "config"]);
        let items = crate::form_engine::array_of(&config, "items");
        if crate::form_engine::filled(&config, "readOnly") || items.is_empty() {
            return Ok(None);
        }
        let selected: Vec<String> = data
            .array(&["parameterArray", "itemFormElValue"])
            .values()
            .map(to_string)
            .collect();
        let indices: Array = items
            .iter()
            .filter(|(_, item)| {
                matches!(item, Value::Array(item) if selected.contains(&string_of(item, "value")))
            })
            .map(|(index, _)| index.to_value())
            .collect();
        let mut attributes = Attributes::default();
        attributes.set(
            "data-item-name",
            data.string(&["parameterArray", "itemFormElName"]),
        );
        attributes.set("data-selected-indices", json(&Value::Array(indices)));
        Ok(Some(control(
            "actions-edit-undo",
            "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.revertSelection"
                .into(),
            "reset-selection",
            attributes,
        )))
    }

    /// `PasswordGenerator`.
    pub(in super::super) fn password_generator_control(
        &self,
        data: &FormData,
    ) -> Result<Option<ControlResult>, Error> {
        let options = data.array(&["renderData", "fieldControlOptions"]);
        let policy = match options.get(&Key::from("passwordPolicy")) {
            Some(Value::String(policy)) if !policy.is_empty() => {
                String::from_utf8_lossy(policy).into_owned()
            }
            _ => return Ok(None),
        };
        let generator = self.sys(&["passwordPolicies", &policy, "generator", "className"]);
        if !matches!(generator, Some(Value::String(class)) if !class.is_empty()) {
            return Ok(None);
        }
        let id = unique_id("t3js-formengine-fieldcontrol-");
        let mut attributes = Attributes::default();
        attributes.set("id", id.as_str());
        attributes.set(
            "data-item-name",
            data.string(&["parameterArray", "itemFormElName"]),
        );
        if options
            .get(&Key::from("allowEdit"))
            .is_none_or(|v| v.is_null() || v.to_bool())
        {
            attributes.set("data-allow-edit", "1");
        }
        if let Some(Value::Array(rules)) = options.get(&Key::from("passwordRules"))
            && !rules.is_empty()
        {
            attributes.set("data-password-rules", json(&Value::Array(rules.clone())));
        }
        attributes.set("data-password-policy", policy);
        let mut result = NodeResult::default();
        let mut instruction =
            module("@typo3/backend/form-engine/field-control/password-generator.js");
        instruction.instance(vec![Value::from(id)]);
        result.module(instruction);
        Ok(Some(ControlResult {
            icon_identifier: "actions-dice".into(),
            title: options
                .get(&Key::from("title"))
                .filter(|v| !v.is_null())
                .map_or_else(
                    || {
                        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.generatePassword"
                            .into()
                    },
                    to_string,
                ),
            link_attributes: attributes,
            result,
        }))
    }
}

/// The table of the `table` option, the last allowed table of group fields or the foreign table of
/// select fields.
fn related_table(options: &Array, config: &Array) -> Option<String> {
    let table = if let Some(table) = options.get(&Key::from("table")).filter(|v| !v.is_null()) {
        to_string(table)
    } else {
        match string_of(config, "type").as_str() {
            "group" => trim_explode(",", &string_of(config, "allowed"), true)
                .pop()
                .unwrap_or_default(),
            "select" => string_of(config, "foreign_table"),
            _ => String::new(),
        }
    };
    (!table.is_empty() && table != "0").then_some(table)
}

/// A control with the JavaScript module of its name for its link, whose id comes first.
fn control(
    icon_identifier: &str,
    title: String,
    module_name: &str,
    attributes: Attributes,
) -> ControlResult {
    let id = unique_id("t3js-formengine-fieldcontrol-");
    let mut link_attributes = Attributes::default();
    link_attributes.set("id", id.as_str());
    link_attributes.0.extend(attributes.0);
    let mut result = NodeResult::default();
    let mut instruction = module(&format!(
        "@typo3/backend/form-engine/field-control/{module_name}.js"
    ));
    instruction.instance(vec![Value::from(format!("#{id}"))]);
    result.module(instruction);
    ControlResult {
        icon_identifier: icon_identifier.into(),
        title,
        link_attributes,
        result,
    }
}
