//! The select elements: `SelectSingleElement`, `SelectMultipleSideBySideElement`,
//! `SelectCheckBoxElement`, `SelectTreeElement`, `TablePermissionElement` and `CategoryElement`;
//! `SelectSingleBoxElement` is not ported.

use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value, Warnings};

use super::elements::{expansion, standard_wizards};
use super::flex::{FlexFormPosition, flag, implode_item_values};
use super::{
    NodeResult, field_change_func, implode_attributes, json_attribute, module,
    on_field_change_attributes, on_field_change_items, validation_data,
};
use crate::Error;
use crate::form_engine::{FormData, FormEngine, string_of, unique_id};
use crate::php::{htmlspecialchars, to_int, to_string};

const LABELS: &str = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:";

/// An option group of a select field: label, whether it is the default group, and its options.
type OptionGroup = (Option<String>, bool, Vec<(String, Array)>);

/// `htmlspecialchars($text, ENT_COMPAT, 'UTF-8', false)`.
pub(super) fn htmlspecialchars_compat(text: &str) -> String {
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
    /// `FormEngineUtility::getIconHtml($icon, $title, $title)`.
    pub(super) fn select_icon_html(&self, icon: &str, title: &str) -> Result<String, Error> {
        let resources = &self.shell.scope.backend.resources;
        if let Ok(resource) = resources.create_public_resource(icon) {
            let request = crate::page::resource_request(self.shell.request);
            let uri = resources
                .generate_uri(&resource, Some(&request), &Default::default())
                .map_err(crate::page::page_renderer_error)?;
            let title_attribute = match title {
                "" | "0" => String::new(),
                title => format!("title=\"{}\"", htmlspecialchars(title)),
            };
            return Ok(format!(
                "<img loading=\"lazy\"  src=\"{}\" alt=\"{}\" {title_attribute} />",
                htmlspecialchars(&uri),
                htmlspecialchars(title),
            ));
        }
        let icon = self.icon(icon, typo3_fluid_typo3::icon::IconSize::Small)?;
        icon.set_title(Some(title));
        icon.render(Some("inline"))
            .map_err(crate::view::fluid_error)
    }

    pub(super) fn debug_label(&self, label: &str, value: &Value) -> String {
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
                if let Some(Value::Array(used)) = data.at(&[
                    "inlineData",
                    "unique",
                    &format!("{object_name}-{table}"),
                    "used",
                ]) {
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

    /// `SelectMultipleSideBySideElement::renderReadOnly()`.
    fn read_only_side_by_side(
        &self,
        data: &FormData,
        name: &str,
        possible: &Array,
        selected: &[Value],
        size: i64,
    ) -> Result<NodeResult, Error> {
        let mut values = Vec::new();
        let mut options = Vec::new();
        for value in selected {
            let item = possible.values().find_map(|item| match item {
                Value::Array(item) => {
                    let candidate = item.get(&Key::from("value")).unwrap_or(&Value::Null);
                    loose_equals(candidate, value).then_some(item)
                }
                _ => None,
            });
            if let Some(item) = item {
                let title = htmlspecialchars(&string_of(item, "label"));
                let value = to_string(value);
                options.push(format!(
                    "<option value=\"{}\" title=\"{title}\">{title}</option>",
                    htmlspecialchars(&value)
                ));
                values.push(value);
            }
        }
        let mut result = NodeResult::default();
        let information = self.element_information(data, Array::new(), &mut result)?;
        let id = unique_id("tceforms-multiselect-");
        let name = htmlspecialchars(name);
        result.html = [
            self.render_label(data, &id)?,
            "<div class=\"formengine-field-item t3js-formengine-field-item\">".into(),
            information,
            "<div class=\"form-wizards-wrap\">".into(),
            "<div class=\"form-wizards-item-element\">".into(),
            "<label>".into(),
            htmlspecialchars(&self.sl(
                "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.selected",
            )?),
            "</label>".into(),
            "<div class=\"form-wizards-wrap\">".into(),
            "<div class=\"form-wizards-item-element\">".into(),
            "<select".into(),
            format!(" id=\"{id}\""),
            format!(" size=\"{size}\""),
            " class=\"form-select\"".into(),
            if size == 1 {
                ""
            } else {
                " multiple=\"multiple\""
            }
            .into(),
            format!(" data-formengine-input-name=\"{name}\""),
            " disabled=\"disabled\">".into(),
            "/>".into(),
            options.join("\n"),
            "</select>".into(),
            "</div>".into(),
            "</div>".into(),
            format!(
                "<input type=\"hidden\" name=\"{name}\" value=\"{}\" />",
                htmlspecialchars(&values.join(","))
            ),
            "</div>".into(),
            "</div>".into(),
            "</div>".into(),
        ]
        .join("\n");
        Ok(result)
    }

    /// `SelectMultipleSideBySideElement`.
    pub(super) fn select_multiple_side_by_side_element(
        &self,
        data: &FormData,
    ) -> Result<NodeResult, Error> {
        let config = data.array(&["parameterArray", "fieldConf", "config"]);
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
        if config
            .get(&Key::from("readOnly"))
            .is_some_and(Value::to_bool)
        {
            return self.read_only_side_by_side(data, &name, &possible, &selected, size);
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
        let mut filter_options = Vec::new();
        let filter_items = crate::form_engine::array_of(&config, "multiSelectFilterItems");
        if filter_items.len() > 1 {
            for item in filter_items.values() {
                let text = |index: i64| match item {
                    Value::Array(item) => item
                        .get(&Key::Int(index))
                        .map(to_string)
                        .unwrap_or_default(),
                    _ => String::new(),
                };
                let value = self.sl(&text(0))?;
                let label = match text(1) {
                    label if label.trim().is_empty() => value.clone(),
                    label => self.sl(&label)?,
                };
                filter_options.push(format!(
                    "<option value=\"{}\">{}</option>",
                    htmlspecialchars(&value),
                    htmlspecialchars(&label)
                ));
            }
        }
        let filter_id = unique_id("tceforms-multiselect-filter-");
        let available_id = unique_id("tceforms-multiselect-");
        let filter_label = htmlspecialchars(&self.translate("labels.filter_items", "core.core")?);
        let mut filter = format!(
            "<input type=\"search\" id=\"{filter_id}\" placeholder=\"{filter_label}\" aria-label=\"{filter_label}\" autocomplete=\"off\" class=\"t3js-formengine-multiselect-filter-textfield form-control\" value=\"\">"
        );
        if !filter_options.is_empty() {
            filter = [
                "<div class=\"t3js-formengine-multiselect-filter-container form-multigroup-wrap\">",
                "<div class=\"form-multigroup-item\">",
                "<select class=\"form-select t3js-formengine-multiselect-filter-dropdown\">",
                &filter_options.join("\n"),
                "</select>",
                "</div>",
                "<div class=\"form-multigroup-item\">",
                &filter,
                "</div>",
                "</div>",
            ]
            .join("\n");
        }
        let filter_html = format!("<div class=\"form-wizards-item-filter\">\n{filter}\n</div>");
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
    pub(super) fn select_check_box_element(&self, data: &FormData) -> Result<NodeResult, Error> {
        let config = data.array(&["parameterArray", "fieldConf", "config"]);
        let read_only = crate::form_engine::filled(&config, "readOnly");
        let expand_all = config
            .at(&["appearance", "expandAll"])
            .is_some_and(Value::to_bool);
        let items = crate::form_engine::array_of(&config, "items");
        let mut result = NodeResult::default();
        if items.is_empty() {
            return Ok(result);
        }
        let name = data.string(&["parameterArray", "itemFormElName"]);
        let mut selected: Vec<String> = data
            .array(&["parameterArray", "itemFormElValue"])
            .values()
            .map(to_string)
            .collect();
        let id = unique_id("formengine-select-checkbox-");
        /// Icon and title of the header, the rows of the items.
        #[derive(Default)]
        struct Group {
            header: Option<(String, String)>,
            rows: Vec<String>,
        }
        let mut groups: Vec<(usize, Group)> = Vec::new();
        let mut current = 0;
        let mut counter = 0;
        for item in items.values() {
            let Value::Array(item) = item else { continue };
            let value = string_of(item, "value");
            let label = string_of(item, "label");
            let icon = string_of(item, "icon");
            if value == "--div--" {
                let icon = if icon.is_empty() || icon == "empty-empty" {
                    String::new()
                } else {
                    self.select_icon_html(&icon, "")?
                };
                current += 1;
                groups.push((
                    current,
                    Group {
                        header: Some((icon, label)),
                        rows: Vec::new(),
                    },
                ));
                continue;
            }
            let help = match item.get(&Key::from("description")).filter(|v| v.to_bool()) {
                Some(Value::Array(help)) => self.wrap_in_help(help)?,
                Some(description) => {
                    let mut help = Array::new();
                    help.insert("description", to_string(description));
                    self.wrap_in_help(&help)?
                }
                None => String::new(),
            };
            let checked = selected.iter().position(|selected| *selected == value);
            if let Some(index) = checked {
                selected.remove(index);
            }
            let item_id = format!("{id}-item-{counter}");
            let mut attributes = Array::new();
            attributes.insert("type", "checkbox");
            attributes.insert(
                "class",
                "form-check-input t3js-multi-record-selection-check",
            );
            attributes.insert("id", item_id.as_str());
            attributes.insert("name", format!("{name}[{counter}]"));
            attributes.insert("value", value);
            if checked.is_some() {
                attributes.insert("checked", "checked");
            }
            if read_only {
                attributes.insert("disabled", "disabled");
            } else {
                for (name, value) in on_field_change_attributes("click", &field_change_func(data)) {
                    attributes.insert(name, value);
                }
            }
            let icon = if icon.is_empty() || icon == "0" {
                "empty-empty".to_string()
            } else {
                icon
            };
            if groups.is_empty() {
                groups.push((current, Group::default()));
            }
            let group = &mut groups.last_mut().expect("a group").1;
            group.rows.extend([
                "<tr data-multi-record-selection-element=\"true\">".to_string(),
                "<td class=\"col-checkbox\">".into(),
                "<span class=\"form-check form-check-type-toggle\">".into(),
                format!(
                    "<input {}>",
                    typo3_page_renderer::util::implode_attributes(&attributes, true, true)
                ),
                "</span>".into(),
                "</td>".into(),
                "<td class=\"col-title\">".into(),
                format!("<label class=\"label-block nowrap-disabled\" for=\"{item_id}\">"),
                format!(
                    "<span class=\"inline-icon\">{}</span>",
                    self.select_icon_html(&icon, "")?
                ),
                htmlspecialchars_compat(&self.debug_label(
                    &label,
                    item.get(&Key::from("value")).unwrap_or(&Value::Null),
                )),
                "</label>".into(),
                "</td>".into(),
                format!("<td class=\"text-end\">{help}</td>"),
                "</tr>".into(),
            ]);
            counter += 1;
        }
        let information = self.element_information(data, Array::new(), &mut result)?;
        let wizard = self.element_wizard(data, standard_wizards(), &mut result)?;
        let mut html = vec![
            format!(
                "<div class=\"formengine-field-item t3js-formengine-field-item\" data-formengine-validation-rules=\"{}\">",
                htmlspecialchars(&validation_data(&config, self.timezone_offset()))
            ),
            information,
            "<div class=\"form-wizards-wrap\">".into(),
            "<div class=\"form-wizards-item-element\">".into(),
        ];
        if !read_only {
            html.push(format!(
                "<input type=\"hidden\" class=\"select-checkbox\" name=\"{}\" value=\"\">",
                htmlspecialchars(&name)
            ));
        }
        for (index, group) in groups {
            let group_id = format!("{id}-group-{index}");
            let collapse_id = format!("{group_id}-collapse");
            html.push(format!(
                "<div id=\"{group_id}\" class=\"panel panel-default\" data-multi-record-selection-identifier=\"{group_id}\">"
            ));
            if let Some((icon, title)) = &group.header {
                html.extend([
                    "<div class=\"panel-heading\" role=\"tab\">".to_string(),
                    "<div class=\"panel-heading-row\">".into(),
                    format!(
                        "<button type=\"button\" class=\"panel-button{}\" aria-expanded=\"{expand_all}\"",
                        if expand_all { "" } else { " collapsed" }
                    ),
                    format!(
                        " aria-controls=\"{collapse_id}\" data-bs-target=\"#{collapse_id}\" data-bs-toggle=\"collapse\">"
                    ),
                    "<div class=\"panel-icon\">".into(),
                    icon.clone(),
                    "</div>".into(),
                    "<div class=\"panel-title\">".into(),
                    htmlspecialchars(title),
                    "</div>".into(),
                    "<span class=\"caret\"></span>".into(),
                    "</button>".into(),
                    "</div>".into(),
                    "</div>".into(),
                ]);
            }
            if !group.rows.is_empty() {
                if group.header.is_some() {
                    html.push(format!(
                        "<div id=\"{collapse_id}\" class=\"panel-collapse collapse {}\" role=\"tabpanel\">",
                        if expand_all { "show" } else { "" }
                    ));
                }
                html.push("<div class=\"table-fit\">".into());
                html.push("<table class=\"table table-hover\">".into());
                if !read_only {
                    html.extend([
                        "<thead>".to_string(),
                        "<tr>".into(),
                        format!(
                            "<th class=\"col-checkbox\">{}</th>",
                            self.record_selection_check_actions()?
                        ),
                        format!(
                            "<th class=\"col-title\" colspan=\"2\">{}</th>",
                            htmlspecialchars(&self.sl(&format!("{LABELS}labels.th.name"))?)
                        ),
                        "</tr>".into(),
                        "</thead>".into(),
                    ]);
                    result.module(module("@typo3/backend/multi-record-selection.js"));
                }
                html.push(format!("<tbody>{}</tbody>", group.rows.join("\n")));
                html.push("</table>".into());
                html.push("</div>".into());
                if group.header.is_some() {
                    html.push("</div>".into());
                }
            }
            html.push("</div>".into());
        }
        html.push("</div>".into());
        if !read_only && !wizard.is_empty() && wizard != "0" {
            html.push("<div class=\"form-wizards-item-bottom\">".into());
            html.push(wizard);
            html.push("</div>".into());
        }
        html.push("</div>".into());
        html.push("</div>".into());
        result.html = self.wrap_with_fieldset_and_legend(data, &html.join("\n"))?;
        Ok(result)
    }

    /// `SelectCheckBoxElement::wrapInHelp()`.
    fn wrap_in_help(&self, help: &Array) -> Result<String, Error> {
        if help.is_empty() {
            return Ok(String::new());
        }
        let mut html =
            "<button type=\"button\" class=\"help-link btn btn-link\" data-bs-content=\"<p></p>\""
                .to_string();
        let mut accessible = Vec::new();
        for name in ["title", "description"] {
            if let Some(text) = help.get(&Key::from(name)).filter(|v| !v.is_null()) {
                let text = htmlspecialchars(&to_string(text));
                html.push_str(&format!(" data-{name}=\"{text}\""));
                accessible.push(text);
            }
        }
        Ok(format!(
            "{html}><abbr class=\"help-teaser help-teaser-icon\">{}</abbr><span class=\"visually-hidden\">{}</span></button>",
            self.icon_html("actions-system-help-open")?,
            accessible.join(": ")
        ))
    }

    /// `SelectCheckBoxElement::getRecordSelectionCheckActions()`.
    fn record_selection_check_actions(&self) -> Result<String, Error> {
        let label = |name: &str| -> Result<String, Error> {
            Ok(htmlspecialchars(&self.sl(&format!("{LABELS}{name}"))?))
        };
        let mut items = String::new();
        for (action, icon, name, disabled) in [
            (
                "check-all",
                "actions-selection-elements-all",
                "labels.checkAll",
                " disabled",
            ),
            (
                "check-none",
                "actions-selection-elements-none",
                "labels.uncheckAll",
                " disabled",
            ),
            (
                "toggle",
                "actions-selection-elements-invert",
                "labels.toggleSelection",
                "",
            ),
        ] {
            let title = label(name)?;
            items.push_str(&format!(
                "\n                    <li>\n                        <button type=\"button\" class=\"dropdown-item\"{disabled} data-multi-record-selection-check-action=\"{action}\" title=\"{title}\">\n                            <span class=\"dropdown-item-columns\">\n                                <span class=\"dropdown-item-column dropdown-item-column-icon\" aria-hidden=\"true\">\n                                    {}\n                                </span>\n                                <span class=\"dropdown-item-column dropdown-item-column-title\">\n                                    {title}\n                                </span>\n                            </span>\n                        </button>\n                    </li>",
                self.icon_html(icon)?
            ));
        }
        Ok(format!(
            "\n            <div class=\"dropdown\">\n                <button type=\"button\" class=\"dropdown-toggle dropdown-toggle-link t3js-multi-record-selection-check-actions-toggle\" data-bs-toggle=\"dropdown\" data-bs-boundary=\"window\" aria-expanded=\"false\" aria-label=\"{}\">\n                    {}\n                </button>\n                <ul class=\"dropdown-menu t3js-multi-record-selection-check-actions\">{items}\n                </ul>\n            </div>",
            label("labels.openSelectionOptions")?,
            self.icon_html("actions-selection")?
        ))
    }

    /// `SelectSingleBoxElement`.
    pub(super) fn select_single_box_element(&self, _data: &FormData) -> Result<NodeResult, Error> {
        Err(Error::unsupported(
            "select fields with the render type selectSingleBox",
        ))
    }

    /// `SelectTreeElement`.
    pub(super) fn select_tree_element(&self, data: &FormData) -> Result<NodeResult, Error> {
        let name = data.string(&["parameterArray", "itemFormElName"]);
        let id = typo3_datahandler::php::md5(name.as_bytes());
        let config = data.array(&["parameterArray", "fieldConf", "config"]);
        let read_only = crate::form_engine::filled(&config, "readOnly");
        let appearance = |key: &str| {
            config
                .at(&["treeConfig", "appearance", key])
                .is_some_and(Value::to_bool)
        };
        let size = config.get(&Key::from("size")).map(to_int).unwrap_or(0);
        let height = if size > 0 { size.max(5) } else { 15 } * 20;
        let tree_wrapper = format!("tree_{id}");
        let field_id = format!("tree_record_{id}");
        let position = FlexFormPosition::of(data);
        let mut result = NodeResult::default();
        let information = self.element_information(data, Array::new(), &mut result)?;
        let wizard = self.element_wizard(data, standard_wizards(), &mut result)?;
        let exclusive_keys = if crate::form_engine::filled(&config, "exclusiveKeys") {
            string_of(&config, "exclusiveKeys")
        } else {
            String::new()
        };
        let values = |key: &str| json_attribute(&data.at(&[key]).cloned().unwrap_or(Value::Null));
        let mut html = vec![
            "<div class=\"formengine-field-item t3js-formengine-field-item\">".to_string(),
            information,
            "<div class=\"form-control-wrap\">".into(),
            "<div class=\"form-wizards-wrap\">".into(),
            "<div class=\"form-wizards-item-element\">".into(),
            "<div class=\"typo3-tceforms-tree\">".into(),
            format!("<input class=\"treeRecord\" type=\"hidden\" id=\"{field_id}\""),
        ];
        for (attribute, value) in [
            (
                "data-formengine-validation-rules",
                validation_data(&config, self.timezone_offset()),
            ),
            ("data-relatedfieldname", name.clone()),
            ("data-tablename", data.table()),
            ("data-fieldname", data.string(&["fieldName"])),
            ("data-uid", data.int(&["vanillaUid"]).to_string()),
            ("data-recordtypevalue", data.string(&["recordTypeValue"])),
            (
                "data-datastructureidentifier",
                position.data_structure_identifier,
            ),
            ("data-flexformsheetname", position.sheet),
            ("data-flexformfieldname", position.field),
            ("data-flexformcontainername", position.container),
            (
                "data-flexformcontaineridentifier",
                position.container_identifier,
            ),
            ("data-flexformcontainerfieldname", position.container_field),
            (
                "data-flexformsectioncontainerisnew",
                flag(position.is_new_container).into(),
            ),
            ("data-command", data.command()),
            ("data-read-only", i64::from(read_only).to_string()),
            ("data-tree-exclusive-keys", format!("{exclusive_keys},")),
            (
                "data-tree-expand-up-to-level",
                if appearance("expandAll") { "999" } else { "1" }.into(),
            ),
            (
                "data-tree-show-toolbar",
                flag(appearance("showHeader")).into(),
            ),
            ("name", name.clone()),
            ("id", format!("treeinput{id}")),
            ("value", implode_item_values(data)),
            ("data-overridevalues", values("overrideValues")),
            ("data-defaultvalues", values("defaultValues")),
        ] {
            html.push(format!(" {attribute}=\"{}\"", htmlspecialchars(&value)));
        }
        html.extend([
            "/>".to_string(),
            "</div>".into(),
            format!(
                "<div id=\"{tree_wrapper}\" class=\"tree-element\" style=\"height: {height}px;\"></div>"
            ),
            "</div>".into(),
        ]);
        if !read_only && !wizard.is_empty() && wizard != "0" {
            html.push("<div class=\"form-wizards-item-bottom\">".into());
            html.push(wizard);
            html.push("</div>".into());
        }
        html.extend(["</div>".to_string(), "</div>".into(), "</div>".into()]);
        result.html = self.wrap_with_fieldset_and_legend(data, &html.join("\n"))?;
        let changes = field_change_func(data);
        let change_items: Array = ["TBE_EDITOR_fieldChanged", "alert"]
            .into_iter()
            .filter_map(|key| changes.get(&Key::from(key)))
            .filter(|change| change.to_bool())
            .cloned()
            .collect();
        let mut instruction = typo3_page_renderer::JavaScriptModuleInstruction::create(
            "@typo3/backend/form-engine/element/select-tree-element.js",
            Some("SelectTreeElement"),
        );
        instruction.instance(vec![
            Value::from(tree_wrapper),
            Value::from(field_id),
            Value::Null,
            Value::Array(change_items),
        ]);
        result.module(instruction);
        Ok(result)
    }

    /// `TablePermissionElement`: none, select or modify for each table of a backend user group.
    pub(super) fn table_permission_element(&self, data: &FormData) -> Result<NodeResult, Error> {
        const TCA: &str = "LLL:EXT:core/Resources/Private/Language/locallang_tca.xlf:";
        const PERMISSIONS: [&str; 3] = ["none", "select", "modify"];
        let config = data.array(&["parameterArray", "fieldConf", "config"]);
        let read_only = crate::form_engine::filled(&config, "readOnly");
        let tables = crate::form_engine::array_of(&config, "items");
        let mut result = NodeResult::default();
        if tables.is_empty() {
            return Ok(result);
        }
        let name = data.string(&["parameterArray", "itemFormElName"]);
        let field = data.string(&["fieldName"]);
        let select_field = string_of(&config, "selectFieldName");
        let allowed = |permission: &str| -> Vec<String> {
            data.array(&["parameterArray", "itemFormElValue", permission])
                .values()
                .map(to_string)
                .collect()
        };
        let (modify, select) = (allowed("modify"), allowed("select"));
        let id = unique_id("formengine-table-permission-");
        let mut rows = Vec::new();
        for table in tables.values() {
            let Value::Array(table) = table else { continue };
            let value = string_of(table, "value");
            let current = if modify.contains(&value) {
                "modify"
            } else if select.contains(&value) {
                "select"
            } else {
                "none"
            };
            let label_id = format!("{id}-{value}-label");
            rows.push(format!(
                "<tr role=\"radiogroup\" aria-labelledby=\"{label_id}\">"
            ));
            for permission in PERMISSIONS {
                let input_id = format!("{id}[{value}][{permission}]");
                let mut attributes = Array::new();
                attributes.insert("type", "radio");
                attributes.insert(
                    "class",
                    "form-check-input t3js-table-permissions-item t3js-multi-record-selection-check",
                );
                attributes.insert("value", permission);
                attributes.insert("name", format!("{id}[{value}]"));
                attributes.insert("id", input_id.as_str());
                attributes.insert("data-table", value.as_str());
                if permission == current {
                    attributes.insert("checked", "checked");
                }
                if read_only {
                    attributes.insert("disabled", "disabled");
                }
                let label = self.sl(&format!(
                    "{TCA}be_groups.tables_modify.permissions.{permission}"
                ))?;
                rows.extend([
                    "<td class=\"col-radiogroup\">".to_string(),
                    format!(
                        "<div class=\"form-check form-check-inline\" data-multi-record-selection-identifier=\"{id}-{permission}\" data-multi-record-selection-element=\"true\">"
                    ),
                    format!(
                        "<input {}>",
                        typo3_page_renderer::util::implode_attributes(&attributes, true, true)
                    ),
                    format!(
                        "<label class=\"form-check-label\" for=\"{input_id}\">{}</label>",
                        htmlspecialchars(&label)
                    ),
                    "</div>".into(),
                    "</td>".into(),
                ]);
            }
            let icon = match string_of(table, "icon") {
                icon if icon.is_empty() || icon == "0" => "empty-empty".to_string(),
                icon => icon,
            };
            let title = self.sl(&string_of(table, "label"))?;
            rows.extend([
                "<td class=\"col-title col-border-left\">".to_string(),
                format!("<label class=\"label-block nowrap-disabled\" id=\"{label_id}\">"),
                format!("<span>{}</span>", self.select_icon_html(&icon, "")?),
                htmlspecialchars(&self.debug_label(&title, &Value::from(value))),
                "</label>".into(),
                "</td>".into(),
                "</tr>".into(),
            ]);
        }
        let modify_name = htmlspecialchars(&name);
        let select_name = htmlspecialchars(&name.replace(&field, &select_field));
        let information = self.element_information(data, Array::new(), &mut result)?;
        let mut html = vec![
            format!(
                "<typo3-formengine-element-tablepermission modifyStateFieldName=\"{modify_name}\" selectStateFieldName=\"{select_name}\">"
            ),
            format!(
                "<div class=\"formengine-field-item t3js-formengine-field-item\" data-formengine-validation-rules=\"{}\">",
                htmlspecialchars(&validation_data(&config, self.timezone_offset()))
            ),
            information,
        ];
        if !read_only {
            for (name, tables) in [(&modify_name, &modify), (&select_name, &select)] {
                html.push(format!(
                    "<input type=\"hidden\" name=\"{name}\" value=\"{}\">",
                    tables.join(",")
                ));
            }
        }
        html.extend([
            format!("<div id=\"{id}\">"),
            "<div class=\"table-fit\">".into(),
            "<table class=\"table table-hover\">".into(),
            "<thead>".into(),
            "<tr>".into(),
        ]);
        for permission in PERMISSIONS {
            html.push(format!(
                "<th data-multi-record-selection-identifier=\"{id}-{permission}\">"
            ));
            html.push(self.table_permission_check_actions(permission == "none", read_only)?);
            html.push("</th>".into());
        }
        html.extend([
            format!(
                "<th class=\"col-title col-border-left\">{}</th>",
                htmlspecialchars(&self.sl(&format!("{LABELS}labels.th.name"))?)
            ),
            "</tr>".into(),
            "</thead>".into(),
            format!("<tbody>{}</tbody>", rows.join("\n")),
            "</table>".into(),
            "</div>".into(),
            "</div>".into(),
            "</div>".into(),
            "</typo3-formengine-element-tablepermission>".into(),
        ]);
        if !read_only {
            result.module(module(
                "@typo3/backend/form-engine/element/table-permission-element.js",
            ));
            result.module(module("@typo3/backend/multi-record-selection.js"));
        }
        let mut legend = htmlspecialchars(&self.sl(&format!("{TCA}be_groups.tables_modify"))?);
        if self.utility.shall_display_debug_information() {
            legend.push_str(&format!(" <code>[{select_field}, {field}]</code>"));
        }
        result.html = [
            "<fieldset>",
            &format!("<legend class=\"form-label t3js-formengine-label\">{legend}</legend>"),
            &html.join("\n"),
            "</fieldset>",
        ]
        .join("\n");
        Ok(result)
    }

    /// `TablePermissionElement::getRecordSelectionCheckActions()`.
    fn table_permission_check_actions(
        &self,
        only_all: bool,
        read_only: bool,
    ) -> Result<String, Error> {
        let mut items = Vec::new();
        for (action, icon, name, disabled) in [
            (
                "check-all",
                "actions-selection-elements-all",
                "labels.checkAll",
                " disabled",
            ),
            (
                "check-none",
                "actions-selection-elements-none",
                "labels.uncheckAll",
                " disabled",
            ),
            (
                "toggle",
                "actions-selection-elements-invert",
                "labels.toggleSelection",
                "",
            ),
        ] {
            let title = self.sl(&format!("{LABELS}{name}"))?;
            items.push(format!(
                "\n                <li>\n                    <button type=\"button\" class=\"dropdown-item\"{disabled} data-multi-record-selection-check-action=\"{action}\" title=\"{title}\">\n                        <span class=\"dropdown-item-columns\">\n                            <span class=\"dropdown-item-column dropdown-item-column-icon\" aria-hidden=\"true\">\n                                {}\n                            </span>\n                            <span class=\"dropdown-item-column dropdown-item-column-title\">\n                                {title}\n                            </span>\n                        </span>\n                    </button>\n                </li>",
                self.icon_html(icon)?
            ));
            if only_all {
                break;
            }
        }
        Ok(format!(
            "\n            <div class=\"dropdown\">\n                <button type=\"button\" class=\"dropdown-toggle dropdown-toggle-link t3js-multi-record-selection-check-actions-toggle\" data-bs-toggle=\"dropdown\" data-bs-boundary=\"window\" aria-expanded=\"false\" {}>\n                    <core:icon identifier=\"actions-selection\" size=\"small\" />\n                    {}\n                </button>\n                <ul class=\"dropdown-menu t3js-multi-record-selection-check-actions\">\n                    {}\n                </ul>\n            </div>",
            if read_only {
                " disabled=\"disabled\""
            } else {
                ""
            },
            self.icon_html("actions-selection")?,
            items.join("\n")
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
        let position = FlexFormPosition::of(data);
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
        let mut attributes = Array::new();
        attributes.insert("id", field_id.as_str());
        attributes.insert("type", "hidden");
        attributes.insert("class", "treeRecord");
        attributes.insert("name", name.as_str());
        attributes.insert("value", implode_item_values(data));
        attributes.insert("data-uid", data.int(&["vanillaUid"]).to_string());
        attributes.insert("data-command", data.command());
        attributes.insert("data-fieldname", field.as_str());
        attributes.insert("data-tablename", table.as_str());
        attributes.insert("data-read-only", flag(read_only));
        attributes.insert("data-tree-show-toolbar", flag(show_header));
        attributes.insert("data-recordtypevalue", data.string(&["recordTypeValue"]));
        attributes.insert("data-relatedfieldname", name.as_str());
        attributes.insert("data-flexformsheetname", position.sheet);
        attributes.insert("data-flexformfieldname", position.field);
        attributes.insert(
            "data-tree-exclusive-keys",
            config
                .get(&Key::from("exclusiveKeys"))
                .map(to_string)
                .unwrap_or_default(),
        );
        attributes.insert("data-flexformcontainername", position.container);
        attributes.insert(
            "data-datastructureidentifier",
            position.data_structure_identifier,
        );
        attributes.insert(
            "data-tree-expand-up-to-level",
            if expanded { "999" } else { "1" },
        );
        attributes.insert("data-flexformcontainerfieldname", position.container_field);
        attributes.insert(
            "data-flexformcontaineridentifier",
            position.container_identifier,
        );
        attributes.insert(
            "data-formengine-validation-rules",
            validation_data(&config, self.timezone_offset()),
        );
        attributes.insert(
            "data-flexformsectioncontainerisnew",
            flag(position.is_new_container),
        );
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
