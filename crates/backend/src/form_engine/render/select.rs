//! The select elements: `SelectSingleElement`, `SelectMultipleSideBySideElement` and
//! `CategoryElement`; `SelectCheckBoxElement`, `SelectSingleBoxElement` and
//! `SelectTreeElement` are not ported.

use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value, Warnings};

use super::elements::{expansion, standard_wizards};
use super::{
    NodeResult, field_change_func, implode_attributes, json_attribute, module,
    on_field_change_attributes, on_field_change_items, validation_data,
};
use crate::Error;
use crate::form_engine::{FormData, FormEngine, string_of, unique_id};
use crate::php::{htmlspecialchars, to_int, to_string};

/// An option group of a select field: label, whether it is the default group, and its options.
type OptionGroup = (Option<String>, bool, Vec<(String, Array)>);

/// `htmlspecialchars($text, ENT_COMPAT, 'UTF-8', false)`.
fn htmlspecialchars_compat(text: &str) -> String {
    String::from_utf8_lossy(&typo3_php::string::htmlspecialchars(
        text.as_bytes(),
        2,
        b"UTF-8",
        false,
        &mut Warnings(&mut Vec::new()),
    ))
    .into_owned()
}

fn loose_equals(a: &Value, b: &Value) -> bool {
    typo3_php::compare::equals(a, b, &mut Warnings(&mut Vec::new()))
}

impl FormEngine<'_, '_, '_> {
    /// `FormEngineUtility::getIconHtml($icon, $alt, $title)` of icon identifiers.
    fn select_icon_html(&self, icon: &str, title: &str) -> Result<String, Error> {
        if icon.starts_with("EXT:") || icon.starts_with("PKG:") || icon.contains('/') {
            return Err(Error::unsupported("image files as icons of select items"));
        }
        let icon = self.icon(icon, typo3_fluid_typo3::icon::IconSize::Small)?;
        icon.set_title(Some(title));
        icon.render(Some("inline"))
            .map_err(crate::view::fluid_error)
    }

    fn debug_label(&self, label: &str, value: &Value) -> String {
        let value = to_string(value);
        if !value.is_empty() && self.utility.shall_display_debug_information() {
            return format!("{label} [{value}]").trim().to_string();
        }
        label.trim().to_string()
    }

    /// `SelectSingleElement`.
    pub(super) fn select_single_element(&self, data: &FormData) -> Result<NodeResult, Error> {
        let table = data.table();
        let field = data.string(&["fieldName"]);
        let mut class_list = vec!["form-select", "form-control-adapt"];
        let mut unique_ids: Vec<i64> = Vec::new();
        if data.filled(&["isInlineChild"]) && data.filled(&["inlineParentUid"]) {
            let parent_is = |key: &str, expected: &str| {
                data.at(&["inlineParentConfig", key])
                    .is_some_and(|value| matches!(value, Value::String(s) if s.as_slice() == expected.as_bytes()))
            };
            if parent_is("foreign_table", &table) && parent_is("foreign_unique", &field) {
                class_list.push("t3js-inline-unique");
                let object_name = crate::form_engine::inline::dom_object_id_prefix(
                    &data.array(&["inlineStructure"]),
                    &data.string(&["inlineFirstPid"]),
                );
                if let Some(Value::Array(used)) =
                    data.at(&["inlineData", "unique", &format!("{object_name}-{table}"), "used"])
                {
                    unique_ids.extend(used.values().map(to_int));
                }
            }
            if parent_is("foreign_table", &table)
                && (parent_is("foreign_field", &field) || parent_is("symmetric_field", &field))
            {
                unique_ids.push(data.int(&["inlineParentUid"]));
            }
        }
        let config = data.array(&["parameterArray", "fieldConf", "config"]);
        let items = config.array_at(&["items"]).cloned().unwrap_or_default();
        let id = unique_id("tceforms-select-");
        let size = config.get(&Key::from("size")).map(to_int).unwrap_or(0);
        let disabled = config
            .get(&Key::from("readOnly"))
            .is_some_and(Value::to_bool);
        let mut selected_value = String::new();
        match data.at(&["parameterArray", "itemFormElValue"]) {
            Some(Value::Array(values)) if !values.is_empty() => {
                selected_value = values.get(&Key::Int(0)).map(to_string).unwrap_or_default();
            }
            Some(value) if value.to_bool() => selected_value = to_string(value),
            _ => {}
        }
        struct Item {
            title: String,
            value: String,
            icon: String,
            selected: bool,
        }
        let mut groups: Vec<(Option<String>, Vec<Item>)> = vec![(None, Vec::new())];
        let mut counter = 0;
        let mut selected_index: Option<(usize, usize)> = None;
        for item in items.values() {
            let Value::Array(item) = item else { continue };
            let raw_value = item
                .get(&Key::from("value"))
                .cloned()
                .unwrap_or(Value::Null);
            let value = to_string(&raw_value);
            let selected = selected_value == value;
            let label = string_of(item, "label");
            if matches!(&raw_value, Value::String(s) if s == b"--div--") {
                if counter != 0 {
                    groups.push((None, Vec::new()));
                }
                groups.last_mut().unwrap().0 = Some(label);
            } else if selected || !unique_ids.contains(&to_int(&raw_value)) {
                let icon = match item.get(&Key::from("icon")) {
                    Some(icon) if icon.to_bool() => {
                        self.select_icon_html(&to_string(icon), &label)?
                    }
                    _ => String::new(),
                };
                let group = groups.len() - 1;
                if selected {
                    selected_index = Some((group, groups[group].1.len()));
                }
                groups[group].1.push(Item {
                    title: self.debug_label(&label, &raw_value),
                    value,
                    icon,
                    selected,
                });
                counter += 1;
            }
        }
        let mut options = String::new();
        let mut has_icons = false;
        for (header, items) in &groups {
            if items.is_empty() {
                continue;
            }
            if let Some(header) = header {
                options.push_str(&format!(
                    "<optgroup label=\"{}\">",
                    htmlspecialchars_compat(header)
                ));
            }
            for item in items {
                options.push_str(&format!(
                    "<option value=\"{}\" data-icon=\"{}\"{}>{}</option>",
                    htmlspecialchars(&item.value),
                    htmlspecialchars(&item.icon),
                    if item.selected {
                        " selected=\"selected\""
                    } else {
                        ""
                    },
                    htmlspecialchars_compat(&item.title)
                ));
                if !item.icon.is_empty() {
                    has_icons = true;
                }
            }
            if header.is_some() {
                options.push_str("</optgroup>");
            }
        }
        let selected_icon = match selected_index {
            Some((group, index)) => Some(groups[group].1[index].icon.clone()),
            None if has_icons => groups
                .first()
                .and_then(|(_, items)| items.first())
                .map(|item| item.icon.clone()),
            None => None,
        };
        let name = data.string(&["parameterArray", "itemFormElName"]);
        let mut attributes = vec![
            ("id".to_string(), id.clone()),
            ("name".into(), name.clone()),
            ("data-formengine-input-name".into(), name.clone()),
            (
                "data-formengine-validation-rules".into(),
                validation_data(&config, self.timezone_offset()),
            ),
            ("class".into(), class_list.join(" ")),
        ];
        if size != 0 {
            attributes.push(("size".into(), size.to_string()));
        }
        if disabled {
            attributes.push(("disabled".into(), "disabled".into()));
        }
        let mut result = NodeResult::default();
        let information = self.element_information(data, Array::new(), &mut result)?;
        let control = self.element_control(data, Array::new(), &mut result)?;
        let wizards = expansion(&[
            ("selectIcons", &[], true),
            ("localizationStateSelector", &["selectIcons"], false),
            (
                "otherLanguageContent",
                &["localizationStateSelector"],
                false,
            ),
            (
                "defaultLanguageDifferences",
                &["otherLanguageContent"],
                false,
            ),
        ]);
        let wizard = self.element_wizard(data, wizards, &mut result)?;
        let mut html = vec![
            self.render_label(data, &id)?,
            "<div class=\"formengine-field-item t3js-formengine-field-item\">".into(),
            information,
            "<div class=\"form-control-wrap\">".into(),
            "<div class=\"form-wizards-wrap\">".into(),
            "<div class=\"form-wizards-item-element\">".into(),
        ];
        if has_icons {
            html.push("<div class=\"input-group\">".into());
            html.push("<span class=\"input-group-text input-group-icon\">".into());
            if let Some(icon) = &selected_icon {
                html.push(icon.clone());
            }
            html.push("</span>".into());
        }
        html.push(format!("<select {}>", implode_attributes(&attributes)));
        html.push(options);
        html.push("</select>".into());
        if has_icons {
            html.push("</div>".into());
        }
        html.push("</div>".into());
        if !disabled && !control.is_empty() && control != "0" {
            html.extend([
                "<div class=\"form-wizards-item-aside form-wizards-item-aside--field-control\">"
                    .into(),
                "<div class=\"btn-group\">".into(),
                control,
                "</div>".into(),
                "</div>".into(),
            ]);
        }
        if !disabled && !wizard.is_empty() && wizard != "0" {
            html.extend([
                "<div class=\"form-wizards-item-bottom\">".into(),
                wizard,
                "</div>".into(),
            ]);
        }
        html.extend(["</div>".to_string(), "</div>".into(), "</div>".into()]);
        let mut on_change = Array::new();
        on_change.insert("onChange", on_field_change_items(&field_change_func(data)));
        let mut instruction = module("@typo3/backend/form-engine/element/select-single-element.js");
        instruction.invoke(
            Some("initializeOnReady"),
            vec![Value::from(format!("#{id}")), Value::Array(on_change)],
        );
        result.module(instruction);
        result.html = html.join("\n");
        Ok(result)
    }

    /// `SelectMultipleSideBySideElement`.
    pub(super) fn select_multiple_side_by_side_element(
        &self,
        data: &FormData,
    ) -> Result<NodeResult, Error> {
        let config = data.array(&["parameterArray", "fieldConf", "config"]);
        if config
            .get(&Key::from("readOnly"))
            .is_some_and(Value::to_bool)
        {
            return Err(Error::unsupported("read only side by side select fields"));
        }
        let name = data.string(&["parameterArray", "itemFormElName"]);
        let possible = config.array_at(&["items"]).cloned().unwrap_or_default();
        let selected: Vec<Value> = match data.at(&["parameterArray", "itemFormElValue"]) {
            Some(Value::Array(values)) => values.values().cloned().collect(),
            Some(value) if value.to_bool() => {
                return Err(Error::unsupported(format!(
                    "the select value {}",
                    to_string(value)
                )));
            }
            _ => Vec::new(),
        };
        let max_items = config.get(&Key::from("maxitems")).map(to_int).unwrap_or(0);
        let mut size = config.get(&Key::from("size")).map(to_int).unwrap_or(2);
        let auto_size_max = config
            .get(&Key::from("autoSizeMax"))
            .map(to_int)
            .unwrap_or(0);
        if auto_size_max > 0 {
            size = size.max(1);
            size = (selected.len() as i64 + 1).clamp(size, auto_size_max.max(size));
        }
        let multiple = config
            .get(&Key::from("multiple"))
            .is_some_and(Value::to_bool);
        let mut selected_values = Vec::new();
        let mut selected_html = Vec::new();
        for value in &selected {
            for item in possible.values() {
                let Value::Array(item) = item else { continue };
                if loose_equals(item.get(&Key::from("value")).unwrap_or(&Value::Null), value) {
                    let title = string_of(item, "label");
                    selected_values.push(to_string(value));
                    selected_html.push(format!(
                        "<option value=\"{}\" title=\"{}\">{}</option>",
                        htmlspecialchars(&to_string(value)),
                        htmlspecialchars(&title),
                        htmlspecialchars(&self.debug_label(&title, value))
                    ));
                    break;
                }
            }
        }
        let selected_strings: Vec<String> = selected.iter().map(to_string).collect();
        let mut groups: Vec<OptionGroup> = vec![(None, true, Vec::new())];
        let mut counter = 0;
        for item in possible.values() {
            let Value::Array(item) = item else { continue };
            let value = item
                .get(&Key::from("value"))
                .cloned()
                .unwrap_or(Value::Null);
            let label = string_of(item, "label");
            let disable =
                !multiple && selected_strings.contains(&to_string(&value)) && !value.is_null();
            if matches!(&value, Value::String(s) if s == b"--div--") {
                if counter != 0 {
                    groups.push((None, true, Vec::new()));
                }
                let group = groups.last_mut().unwrap();
                group.0 = Some(label);
            } else {
                let mut attributes = Array::new();
                attributes.insert("title", label.as_str());
                attributes.insert("value", value.clone());
                if disable {
                    attributes.insert("disabled", "disabled");
                    attributes.insert("class", "hidden");
                }
                let group = groups.last_mut().unwrap();
                group.2.push((self.debug_label(&label, &value), attributes));
                if !disable && group.0.is_some() {
                    group.1 = false;
                }
                counter += 1;
            }
        }
        let mut selectable_html = Vec::new();
        for (header, header_disabled, items) in &groups {
            if items.is_empty() {
                continue;
            }
            if let Some(header) = header {
                selectable_html.push(format!(
                    "<optgroup label=\"{}\"{}>",
                    htmlspecialchars(header),
                    if *header_disabled {
                        "class=\"hidden\" disabled=\"disabled\""
                    } else {
                        ""
                    }
                ));
            }
            for (label, attributes) in items {
                selectable_html.push(format!(
                    "\n                    <option {}>\n                        {}\n                    </option>",
                    typo3_page_renderer::util::implode_attributes(attributes, true, true),
                    htmlspecialchars(label)
                ));
            }
            if header.is_some() {
                selectable_html.push("</optgroup>".into());
            }
        }
        if config
            .get(&Key::from("multiSelectFilterItems"))
            .is_some_and(|v| matches!(v, Value::Array(a) if a.len() > 1))
        {
            return Err(Error::unsupported("multiSelectFilterItems"));
        }
        let filter_id = unique_id("tceforms-multiselect-filter-");
        let available_id = unique_id("tceforms-multiselect-");
        let filter_label = htmlspecialchars(&self.translate("labels.filter_items", "core.core")?);
        let filter_html = [
            "<div class=\"form-wizards-item-filter\">".to_string(),
            format!("<input type=\"search\" id=\"{filter_id}\" placeholder=\"{filter_label}\" aria-label=\"{filter_label}\" autocomplete=\"off\" class=\"t3js-formengine-multiselect-filter-textfield form-control\" value=\"\">"),
            "</div>".into(),
        ]
        .join("\n");
        let multiple_attribute = if max_items != 1 && size != 1 {
            " multiple=\"multiple\""
        } else {
            ""
        };
        let mut result = NodeResult::default();
        let information = self.element_information(data, Array::new(), &mut result)?;
        // renderFieldControl() with the edit popup apart
        let mut controls = expansion(&[
            ("editPopup", &[], true),
            ("addRecord", &[], true),
            ("listModule", &["addRecord"], true),
        ]);
        if let Some(Value::Array(from_tca)) =
            data.at(&["parameterArray", "fieldConf", "config", "fieldControl"])
        {
            typo3_page_renderer::util::merge_recursive_with_overrule(&mut controls, from_tca);
        }
        let mut alternative = NodeResult::default();
        if let Some(edit_popup) = controls.remove(&Key::from("editPopup")) {
            let mut options = data.clone();
            options.set(&["renderType"], "fieldControl");
            let mut only = Array::new();
            only.insert("editPopup", edit_popup);
            options.set(&["renderData", "fieldControl"], only);
            alternative = self.render(&options)?;
        }
        let mut options = data.clone();
        options.set(&["renderType"], "fieldControl");
        options.set(&["renderData", "fieldControl"], controls);
        let control = self.render(&options)?;
        let control_html = control.html.clone();
        result.merge(control, false);
        let alternative_html = alternative.html.clone();
        result.merge(alternative, false);
        let wizard = self.element_wizard(data, standard_wizards(), &mut result)?;
        let selected_id = unique_id("tceforms-multiselect-");
        let escaped_name = htmlspecialchars(&name);
        let button = |classes: &str, title_label: &str, icon: &str| -> Result<Vec<String>, Error> {
            let title = htmlspecialchars(&self.sl(title_label)?);
            Ok(vec![
                "<button type=\"button\"".to_string(),
                format!(" class=\"btn btn-default t3js-btn-option {classes}\""),
                format!(" data-fieldname=\"{escaped_name}\""),
                format!(" title=\"{title}\""),
                ">".into(),
                self.icon_html(icon)?,
                format!("<span class=\"visually-hidden\">{title}</span>"),
                "</button>".into(),
            ])
        };
        let labels = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:";
        let mut html = vec![
            self.render_label(data, &selected_id)?,
            "<div class=\"formengine-field-item t3js-formengine-field-item\">".into(),
            information,
            "<div class=\"form-wizards-wrap\">".into(),
            "<div class=\"form-wizards-item-element\">".into(),
            format!(
                "<input type=\"hidden\" data-formengine-input-name=\"{escaped_name}\" value=\"{}\" />",
                i64::from(multiple)
            ),
            "<div class=\"form-multigroup-wrap t3js-formengine-field-group\">".into(),
            "<div class=\"form-multigroup-item\">".into(),
            "<label>".into(),
            htmlspecialchars(&self.sl(&format!("{labels}labels.selected"))?),
            "</label>".into(),
            "<div class=\"form-wizards-wrap\">".into(),
            "<div class=\"form-wizards-item-element\">".into(),
            "<select".into(),
            format!(" id=\"{selected_id}\""),
            format!(" size=\"{size}\""),
            " class=\"form-select\"".into(),
            multiple_attribute.into(),
            format!(" data-formengine-input-name=\"{escaped_name}\""),
            ">".into(),
            selected_html.join("\n"),
            "</select>".into(),
            "</div>".into(),
            "<div class=\"form-wizards-item-aside form-wizards-item-aside--move\">".into(),
            "<div class=\"btn-group-vertical\">".into(),
        ];
        if max_items > 1 && size >= 2 {
            html.extend(button(
                "t3js-btn-moveoption-top",
                &format!("{labels}labels.move_to_top"),
                "actions-move-to-top",
            )?);
        }
        if max_items > 1 {
            html.extend(button(
                "t3js-btn-moveoption-up",
                &format!("{labels}labels.move_up"),
                "actions-move-up",
            )?);
            html.extend(button(
                "t3js-btn-moveoption-down",
                &format!("{labels}labels.move_down"),
                "actions-move-down",
            )?);
        }
        if max_items > 1 && size >= 2 {
            html.extend(button(
                "t3js-btn-moveoption-bottom",
                &format!("{labels}labels.move_to_bottom"),
                "actions-move-to-bottom",
            )?);
        }
        html.push(alternative_html);
        html.extend(button(
            "t3js-btn-removeoption",
            &format!("{labels}labels.remove_selected"),
            "actions-selection-delete",
        )?);
        html.extend([
            "</div>".to_string(),
            "</div>".into(),
            "</div>".into(),
            "</div>".into(),
            "<div class=\"form-multigroup-item\">".into(),
            format!("<label for=\"{available_id}\">"),
            htmlspecialchars(&self.sl(&format!("{labels}labels.items"))?),
            "</label>".into(),
            "<div class=\"form-wizards-wrap\">".into(),
            filter_html,
            "<div class=\"form-wizards-item-element\">".into(),
        ]);
        let mut select_attributes = vec![
            ("size".to_string(), size.to_string()),
            ("id".into(), available_id.clone()),
            (
                "class".into(),
                "form-select t3js-formengine-select-itemstoselect".into(),
            ),
            ("data-relatedfieldname".into(), name.clone()),
            (
                "data-exclusivevalues".into(),
                config
                    .get(&Key::from("exclusiveKeys"))
                    .map(to_string)
                    .unwrap_or_default(),
            ),
            (
                "data-formengine-validation-rules".into(),
                validation_data(&config, self.timezone_offset()),
            ),
        ];
        select_attributes.extend(on_field_change_attributes(
            "change",
            &field_change_func(data),
        ));
        html.push(format!(
            "<select {}>",
            implode_attributes(&select_attributes)
        ));
        html.push(selectable_html.join("\n"));
        html.push("</select>".into());
        html.push("</div>".into());
        if !control_html.is_empty() && control_html != "0" {
            html.extend([
                "<div class=\"form-wizards-item-aside form-wizards-item-aside--field-control\">"
                    .into(),
                "<div class=\"btn-group-vertical\">".into(),
                control_html,
                "</div>".into(),
                "</div>".into(),
            ]);
        }
        html.extend([
            "</div>".to_string(),
            "</div>".into(),
            "</div>".into(),
            format!(
                "<input type=\"hidden\" name=\"{escaped_name}\" value=\"{}\" />",
                htmlspecialchars(&selected_values.join(","))
            ),
            "</div>".into(),
        ]);
        if !wizard.is_empty() && wizard != "0" {
            html.extend([
                "<div class=\"form-wizards-item-bottom\">".into(),
                wizard,
                "</div>".into(),
            ]);
        }
        html.extend(["</div>".to_string(), "</div>".into()]);
        let mut instruction =
            module("@typo3/backend/form-engine/element/select-multiple-side-by-side-element.js");
        instruction.instance(vec![
            Value::from(selected_id.as_str()),
            Value::from(available_id.as_str()),
        ]);
        result.module(instruction);
        result.html = html.join("\n");
        Ok(result)
    }

    /// `SelectCheckBoxElement`.
    pub(super) fn select_check_box_element(&self, _data: &FormData) -> Result<NodeResult, Error> {
        Err(Error::unsupported(
            "select fields with the render type selectCheckBox",
        ))
    }

    /// `SelectSingleBoxElement`.
    pub(super) fn select_single_box_element(&self, _data: &FormData) -> Result<NodeResult, Error> {
        Err(Error::unsupported(
            "select fields with the render type selectSingleBox",
        ))
    }

    /// `SelectTreeElement`.
    pub(super) fn select_tree_element(&self, _data: &FormData) -> Result<NodeResult, Error> {
        Err(Error::unsupported(
            "select fields with the render type selectTree",
        ))
    }

    /// `CategoryElement`.
    pub(super) fn category_element(&self, data: &FormData) -> Result<NodeResult, Error> {
        let field = data.string(&["fieldName"]);
        let table = data.table();
        let name = data.string(&["parameterArray", "itemFormElName"]);
        let id = typo3_datahandler::php::md5(name.as_bytes());
        let config = data.array(&["parameterArray", "fieldConf", "config"]);
        let read_only = config
            .get(&Key::from("readOnly"))
            .is_some_and(Value::to_bool);
        let expanded = config
            .at(&["treeConfig", "appearance", "expandAll"])
            .is_some_and(Value::to_bool);
        let show_header = config
            .at(&["treeConfig", "appearance", "showHeader"])
            .is_some_and(Value::to_bool);
        let size = config.get(&Key::from("size")).map(to_int).unwrap_or(0);
        let height = if size > 0 { size.max(5) } else { 15 };
        let tree_wrapper = format!("tree_{id}");
        let field_id = format!("tree_record_{id}");
        if data.string(&["processedTca", "columns", &field, "config", "type"]) == "flex" {
            return Err(Error::unsupported("category fields in flex forms"));
        }
        let mut result = NodeResult::default();
        let information = self.element_information(data, Array::new(), &mut result)?;
        let mut wizard = self.element_wizard(
            data,
            expansion(&[("localizationStateSelector", &[], false)]),
            &mut result,
        )?;
        if !read_only && !wizard.is_empty() && wizard != "0" {
            wizard = format!("<div class=\"form-wizards-item-bottom\">{wizard}</div>");
        }
        let value = match data.at(&["parameterArray", "itemFormElValue"]) {
            Some(Value::Array(values)) => {
                values.values().map(to_string).collect::<Vec<_>>().join(",")
            }
            _ => String::new(),
        };
        let bool_string = |value: bool| {
            if value {
                "1".to_string()
            } else {
                String::new()
            }
        };
        let mut attributes = Array::new();
        attributes.insert("id", field_id.as_str());
        attributes.insert("type", "hidden");
        attributes.insert("class", "treeRecord");
        attributes.insert("name", name.as_str());
        attributes.insert("value", value);
        attributes.insert("data-uid", data.int(&["vanillaUid"]).to_string());
        attributes.insert("data-command", data.command());
        attributes.insert("data-fieldname", field.as_str());
        attributes.insert("data-tablename", table.as_str());
        attributes.insert("data-read-only", bool_string(read_only));
        attributes.insert("data-tree-show-toolbar", bool_string(show_header));
        attributes.insert("data-recordtypevalue", data.string(&["recordTypeValue"]));
        attributes.insert("data-relatedfieldname", name.as_str());
        attributes.insert("data-flexformsheetname", "");
        attributes.insert("data-flexformfieldname", "");
        attributes.insert(
            "data-tree-exclusive-keys",
            config
                .get(&Key::from("exclusiveKeys"))
                .map(to_string)
                .unwrap_or_default(),
        );
        attributes.insert("data-flexformcontainername", "");
        attributes.insert("data-datastructureidentifier", "");
        attributes.insert(
            "data-tree-expand-up-to-level",
            if expanded { "999" } else { "1" },
        );
        attributes.insert("data-flexformcontainerfieldname", "");
        attributes.insert("data-flexformcontaineridentifier", "");
        attributes.insert(
            "data-formengine-validation-rules",
            validation_data(&config, self.timezone_offset()),
        );
        attributes.insert("data-flexformsectioncontainerisnew", "");
        attributes.insert(
            "data-overridevalues",
            json_attribute(&data.at(&["overrideValues"]).cloned().unwrap_or(Value::Null)),
        );
        attributes.insert(
            "data-defaultvalues",
            json_attribute(&data.at(&["defaultValues"]).cloned().unwrap_or(Value::Null)),
        );
        let wrapper_attributes = implode_attributes(&[
            (
                "class".into(),
                "formengine-field-item t3js-formengine-field-item".into(),
            ),
            ("recordFieldId".into(), field_id.clone()),
            ("treeWrapperId".into(), tree_wrapper.clone()),
        ]);
        let inner = format!(
            "<typo3-formengine-element-category {wrapper_attributes}>\n                {information}\n                <div class=\"form-control-wrap\">\n                    <div class=\"form-wizards-wrap\">\n                        <div class=\"form-wizards-item-element\">\n                            <div class=\"typo3-tceforms-tree\">\n                                <input {}/>\n                            </div>\n                            <div id=\"{}\" class=\"tree-element\" style=\"height: {}px;\"></div>\n                        </div>\n                        {wizard}\n                    </div>\n                </div>\n            </typo3-formengine-element-category>",
            typo3_page_renderer::util::implode_attributes(&attributes, true, true),
            htmlspecialchars(&tree_wrapper),
            height * 20
        );
        result.html = self.wrap_with_fieldset_and_legend(data, &inner)?;
        result.module(module(
            "@typo3/backend/form-engine/element/category-element.js",
        ));
        Ok(result)
    }

    /// `LanguageService::translate($key, $domain)`.
    pub(crate) fn translate(&self, key: &str, domain: &str) -> Result<String, Error> {
        self.utility
            .language
            .translate(key, domain, &Array::new(), None)
            .map(|label| label.unwrap_or_default())
            .map_err(typo3_backend_utility::localization_error)
    }
}
