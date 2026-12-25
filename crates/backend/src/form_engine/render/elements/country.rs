//! `SelectCountryElement`.

use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use super::expansion;
use crate::Error;
use crate::form_engine::render::select::htmlspecialchars_compat;
use crate::form_engine::render::{
    NodeResult, field_change_func, implode_attributes, module, on_field_change_items,
    validation_data,
};
use crate::form_engine::{FormData, FormEngine, string_of, unique_id};
use crate::php::{htmlspecialchars, to_int, to_string};

struct Item {
    title: String,
    value: String,
    icon: String,
    is_selected: bool,
}

impl FormEngine<'_, '_, '_> {
    pub(in crate::form_engine::render) fn select_country_element(
        &self,
        data: &FormData,
    ) -> Result<NodeResult, Error> {
        let config = data.array(&["parameterArray", "fieldConf", "config"]);
        let id = unique_id("tceforms-select-");
        let is_disabled = config
            .get(&Key::from("readOnly"))
            .is_some_and(Value::to_bool);
        let selected_value = data
            .at(&["parameterArray", "itemFormElValue"])
            .filter(|value| value.to_bool())
            .map(to_string)
            .unwrap_or_default();
        let mut selected_icon = String::new();
        let mut groups: Vec<(Option<String>, Vec<Item>)> = vec![(None, Vec::new())];
        let items = config.array_at(&["items"]).cloned().unwrap_or_default();
        for item in items.values() {
            let Value::Array(item) = item else { continue };
            let value = item
                .get(&Key::from("value"))
                .cloned()
                .unwrap_or(Value::Null);
            let label = string_of(item, "label");
            if to_string(&value) == "--div--" {
                if groups.iter().any(|(_, items)| !items.is_empty()) {
                    groups.push((None, Vec::new()));
                }
                if let Some((header, _)) = groups.last_mut() {
                    *header = Some(label);
                }
                continue;
            }
            let icon = match string_of(item, "icon").as_str() {
                "" | "0" => String::new(),
                icon => self.select_icon_html(icon, &label)?,
            };
            let is_selected = selected_value == to_string(&value);
            if is_selected {
                selected_icon = icon.clone();
            }
            if let Some((_, items)) = groups.last_mut() {
                items.push(Item {
                    title: self.debug_label(&label, &value),
                    value: to_string(&value),
                    icon,
                    is_selected,
                });
            }
        }
        if selected_icon.is_empty()
            && let Some(first) = groups[0].1.first()
        {
            selected_icon = first.icon.clone();
        }
        let mut options = String::new();
        for (header, items) in groups.iter().filter(|(_, items)| !items.is_empty()) {
            if let Some(header) = header {
                let header = htmlspecialchars_compat(header);
                options += &format!("<optgroup label=\"{header}\">");
            }
            for item in items {
                options += &format!(
                    "<option value=\"{}\" data-icon=\"{}\"{}>{}</option>",
                    htmlspecialchars(&item.value),
                    htmlspecialchars(&item.icon),
                    match item.is_selected {
                        true => " selected=\"selected\"",
                        false => "",
                    },
                    htmlspecialchars_compat(&item.title)
                );
            }
            if header.is_some() {
                options += "</optgroup>";
            }
        }
        // the last option decides, as in the original
        let last = groups.iter().rev().find_map(|(_, items)| items.last());
        let has_icons = last.is_some_and(|item| !item.icon.is_empty());

        let name = data.string(&["parameterArray", "itemFormElName"]);
        let mut attributes = vec![
            ("id".to_string(), id.clone()),
            ("name".into(), name),
            (
                "data-formengine-validation-rules".into(),
                validation_data(&config, self.timezone_offset()),
            ),
            ("class".into(), "form-select form-control-adapt".into()),
        ];
        let size = config.get(&Key::from("size")).map_or(0, to_int);
        if size != 0 {
            attributes.push(("size".into(), size.to_string()));
        }
        if is_disabled {
            attributes.push(("disabled".into(), "disabled".into()));
        }
        let mut result = NodeResult::default();
        let information = self.element_information(data, Array::new(), &mut result)?;
        let control = self.element_control(data, Array::new(), &mut result)?;
        let state = "localizationStateSelector";
        let content = "otherLanguageContent";
        let wizards = expansion(&[
            ("selectIcons", &[], true),
            (state, &["selectIcons"], false),
            (content, &[state], false),
            ("defaultLanguageDifferences", &[content], false),
        ]);
        let wizard = self.element_wizard(data, wizards, &mut result)?;
        let mut html = vec![
            self.render_label(data, &id)?,
            "<div class=\"formengine-field-item t3js-formengine-field-item\">".into(),
            information,
            "<div class=\"form-control-wrap\">".into(),
            "<div class=\"form-wizards-wrap\">".into(),
            "<div class=\"form-wizards-element\">".into(),
        ];
        if has_icons {
            html.extend([
                "<div class=\"input-group\">".into(),
                "<span class=\"input-group-text input-group-icon\">".into(),
                selected_icon,
                "</span>".into(),
            ]);
        }
        html.push(format!("<select {}>", implode_attributes(&attributes)));
        html.push(options);
        html.push("</select>".into());
        if has_icons {
            html.push("</div>".into());
        }
        html.push("</div>".into());
        if !is_disabled && !control.is_empty() {
            html.extend([
                "<div class=\"form-wizards-items-aside form-wizards-items-aside--field-control\">"
                    .into(),
                "<div class=\"btn-group\">".into(),
                control,
                "</div>".into(),
                "</div>".into(),
            ]);
        }
        if !is_disabled && !wizard.is_empty() {
            html.extend([
                "<div class=\"form-wizards-items-bottom\">".into(),
                wizard,
                "</div>".into(),
            ]);
        }
        html.extend(["</div>".to_string(), "</div>".into(), "</div>".into()]);
        let mut on_change = Array::new();
        on_change.insert("onChange", on_field_change_items(&field_change_func(data)));
        let mut instruction =
            module("@typo3/backend/form-engine/element/select-country-element.js");
        instruction.invoke(
            Some("initializeOnReady"),
            vec![Value::from(format!("#{id}")), Value::Array(on_change)],
        );
        result.module(instruction);
        result.html = html.join("\n");
        Ok(result)
    }
}
