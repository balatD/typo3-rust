//! `GroupElement` and `FolderElement`.

use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use super::super::{
    NodeResult, field_change_func, implode_attributes, module, on_field_change_attributes,
    validation_data,
};
use super::expansion;
use crate::Error;
use crate::form_engine::{FormData, FormEngine, string_of, unique_id};
use crate::php::{htmlspecialchars, to_int, to_string};

impl FormEngine<'_, '_, '_> {
    /// `GroupElement`, and `FolderElement`, which is the same without records and suggestions.
    pub(in super::super) fn group_element(&self, data: &FormData) -> Result<NodeResult, Error> {
        let table = data.table();
        let field = data.string(&["fieldName"]);
        let row = data.array(&["databaseRow"]);
        let config = data.array(&["parameterArray", "fieldConf", "config"]);
        let name = data.string(&["parameterArray", "itemFormElName"]);
        let record_type = data.at(&["recordTypeValue"]).cloned();
        let selected = data.array(&["parameterArray", "itemFormElValue"]);
        let max_items = config.get(&Key::from("maxitems")).map(to_int).unwrap_or(0);
        let mut size = config.get(&Key::from("size")).map(to_int).unwrap_or(5);
        let auto_size_max = config
            .get(&Key::from("autoSizeMax"))
            .map(to_int)
            .unwrap_or(0);
        if auto_size_max > 0 {
            size = size.max(1);
            size = (selected.len() as i64 + 1)
                .max(size)
                .min(auto_size_max.max(size));
        }
        let id = unique_id("tceforms-multiselect-");
        let is_folder = string_of(&config, "type") == "folder";
        let mut values = Vec::new();
        let mut options = Vec::new();
        for item in selected.values() {
            let Value::Array(item) = item else { continue };
            if is_folder {
                let folder = string_of(item, "folder");
                let escaped = htmlspecialchars(&folder);
                options.push(format!(
                    "<option value=\"{escaped}\" title=\"{escaped}\">{escaped}</option>"
                ));
                values.push(folder);
                continue;
            }
            let value = format!("{}_{}", string_of(item, "table"), string_of(item, "uid"));
            values.push(value.clone());
            let mut title = string_of(item, "title");
            if title.is_empty() || title == "0" {
                title = format!(
                    "[{}]",
                    self.sl(
                        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.no_title"
                    )?
                );
            }
            let shortened =
                typo3_backend_utility::record::crop_to_title_length(&self.utility, &title, 0);
            let label = if self.utility.shall_display_debug_information() {
                format!("{shortened} [{value}]").trim().to_string()
            } else {
                shortened.trim().to_string()
            };
            options.push(format!(
                "<option value=\"{}\" title=\"{}\">{}</option>",
                htmlspecialchars(&value),
                htmlspecialchars(&title),
                htmlspecialchars(&label)
            ));
        }
        let mut result = NodeResult::default();
        let information = self.element_information(data, Array::new(), &mut result)?;
        if config
            .get(&Key::from("readOnly"))
            .is_some_and(Value::to_bool)
        {
            result.html = [
                self.render_label(data, &id)?,
                "<div class=\"formengine-field-item t3js-formengine-field-item\">".into(),
                information,
                "<div class=\"form-wizards-wrap\">".into(),
                "<div class=\"form-wizards-item-element\">".into(),
                "<select".into(),
                format!(" size=\"{size}\""),
                " disabled=\"disabled\"".into(),
                format!(" id=\"{id}\""),
                " class=\"form-select\"".into(),
                if max_items != 1 && size != 1 {
                    " multiple=\"multiple\"".into()
                } else {
                    String::new()
                },
                ">".into(),
                options.join("\n"),
                "</select>".into(),
                "</div>".into(),
                "</div>".into(),
                "</div>".into(),
            ]
            .join("\n");
            return Ok(result);
        }
        let position = super::super::flex::FlexFormPosition::of(data);
        let mut minimum_characters = config
            .at(&["suggestOptions", "default", "minimumCharacters"])
            .map(to_int)
            .unwrap_or(0);
        if let Some(value) = data.at(&[
            "parameterArray",
            "fieldTSConfig",
            "suggest.",
            "default.",
            "minimumCharacters",
        ]) {
            minimum_characters = to_int(value);
        }
        if minimum_characters <= 0 {
            minimum_characters = 2;
        }
        let multiple = config
            .get(&Key::from("multiple"))
            .is_some_and(Value::to_bool);
        let show_move = !config
            .get(&Key::from("hideMoveIcons"))
            .is_some_and(Value::to_bool);
        let show_delete = !config
            .get(&Key::from("hideDeleteIcon"))
            .is_some_and(Value::to_bool);
        let mut selector = vec![
            ("id".to_string(), id.clone()),
            ("data-formengine-input-name".into(), htmlspecialchars(&name)),
            ("data-maxitems".into(), max_items.to_string()),
            ("size".into(), size.to_string()),
            ("class".into(), "form-select".into()),
        ];
        if max_items != 1 && size != 1 {
            selector.push(("multiple".into(), "multiple".into()));
        }
        let controls = if is_folder {
            expansion(&[("elementBrowser", &[], false)])
        } else {
            expansion(&[
                ("elementBrowser", &[], false),
                ("insertClipboard", &["elementBrowser"], false),
                ("editPopup", &["insertClipboard"], true),
                ("addRecord", &["editPopup"], true),
                ("listModule", &["addRecord"], true),
            ])
        };
        let control = self.element_control(data, controls, &mut result)?;
        let wizards = if is_folder {
            super::standard_wizards()
        } else {
            expansion(&[
                ("tableList", &[], false),
                ("recordsOverview", &["tableList"], false),
                ("localizationStateSelector", &["recordsOverview"], false),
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
                ("shortcutValidation", &["defaultLanguageDifferences"], false),
            ])
        };
        let wizard = self.element_wizard(data, wizards, &mut result)?;
        let mut html = vec![
            self.render_label(data, &id)?,
            "<div class=\"formengine-field-item t3js-formengine-field-item\">".into(),
            information,
            "<div class=\"form-wizards-wrap\">".into(),
        ];
        let hides_suggest = config
            .get(&Key::from("hideSuggest"))
            .is_some_and(Value::to_bool);
        if !is_folder && !hides_suggest {
            html.extend([
                "<div class=\"form-wizards-item-top\">".to_string(),
                "<div class=\"autocomplete t3-form-suggest-container\">".into(),
                "<input type=\"search\" autocomplete=\"off\" class=\"t3-form-suggest form-control\"".into(),
                format!(" placeholder=\"{}\"", self.sl("LLL:EXT:backend/Resources/Private/Language/locallang_alt_doc.xlf:search.find_record")?),
                format!(" data-fieldname=\"{}\"", htmlspecialchars(&field)),
                format!(" data-tablename=\"{}\"", htmlspecialchars(&table)),
                format!(" data-field=\"{}\"", htmlspecialchars(&name)),
                format!(" data-uid=\"{}\"", htmlspecialchars(&string_of(&row, "uid"))),
                format!(" data-pid=\"{}\"", htmlspecialchars(&data.at(&["parentPageRow", "uid"]).map(to_string).unwrap_or_else(|| "0".into()))),
                format!(" data-fieldtype=\"{}\"", htmlspecialchars(&string_of(&config, "type"))),
                format!(" data-minchars=\"{minimum_characters}\""),
                format!(" data-datastructureidentifier=\"{}\"", htmlspecialchars(&position.data_structure_identifier)),
                format!(" data-flexformsheetname=\"{}\"", htmlspecialchars(&position.sheet)),
                format!(" data-flexformfieldname=\"{}\"", htmlspecialchars(&position.field)),
                format!(" data-flexformcontainername=\"{}\"", htmlspecialchars(&position.container)),
                format!(" data-flexformcontainerfieldname=\"{}\"", htmlspecialchars(&position.container_field)),
            ]);
            if let Some(record_type) = record_type
                .filter(|v| !v.is_null() && !matches!(v, Value::String(s) if s.is_empty()))
            {
                html.push(format!(
                    " data-recordtypevalue=\"{}\"",
                    htmlspecialchars(&to_string(&record_type))
                ));
            }
            html.extend(["/>".to_string(), "</div>".into(), "</div>".into()]);
        }
        html.extend([
            "<div class=\"form-wizards-item-element\">".to_string(),
            format!(
                "<input type=\"hidden\" data-formengine-input-name=\"{}\" value=\"{}\" />",
                htmlspecialchars(&name),
                if multiple { "1" } else { "" }
            ),
            format!("<select {}>", implode_attributes(&selector)),
            options.join("\n"),
            "</select>".into(),
            "</div>".into(),
        ]);
        let labels = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:";
        let escaped_name = htmlspecialchars(&name);
        let button = |classes: &str,
                      label: &str,
                      icon: &str,
                      extra: Option<String>|
         -> Result<Vec<String>, Error> {
            let title = htmlspecialchars(&self.sl(&format!("{labels}{label}"))?);
            let mut lines = vec![
                "<button type=\"button\"".to_string(),
                format!(" class=\"btn btn-default t3js-btn-option {classes}\""),
                format!(" data-fieldname=\"{escaped_name}\""),
            ];
            if let Some(extra) = extra {
                lines.push(extra);
            }
            lines.extend([
                format!(" title=\"{title}\""),
                ">".into(),
                self.icon_html(icon)?,
                format!("<span class=\"visually-hidden\">{title}</span>"),
                "</button>".into(),
            ]);
            Ok(lines)
        };
        if (max_items > 1 && size > 1 && show_move) || show_delete {
            html.push(
                "<div class=\"form-wizards-item-aside form-wizards-item-aside--move\">".into(),
            );
            html.push("<div class=\"btn-group-vertical\">".into());
            if max_items > 1 && size >= 2 && show_move {
                html.extend(button(
                    "t3js-btn-moveoption-top",
                    "labels.move_to_top",
                    "actions-move-to-top",
                    None,
                )?);
            }
            if max_items > 1 && size > 1 && show_move {
                html.extend(button(
                    "t3js-btn-moveoption-up",
                    "labels.move_up",
                    "actions-move-up",
                    None,
                )?);
                html.extend(button(
                    "t3js-btn-moveoption-down",
                    "labels.move_down",
                    "actions-move-down",
                    None,
                )?);
            }
            if max_items > 1 && size >= 2 && show_move {
                html.extend(button(
                    "t3js-btn-moveoption-bottom",
                    "labels.move_to_bottom",
                    "actions-move-to-bottom",
                    None,
                )?);
            }
            if show_delete {
                html.extend(button(
                    "t3js-btn-removeoption t3js-revert-unique",
                    "labels.remove_selected",
                    "actions-selection-delete",
                    Some(format!(
                        " data-uid=\"{}\"",
                        htmlspecialchars(&string_of(&row, "uid"))
                    )),
                )?);
            }
            html.push("</div>".into());
            html.push("</div>".into());
        }
        if !control.is_empty() {
            html.extend([
                "<div class=\"form-wizards-item-aside form-wizards-item-aside--field-control\">"
                    .into(),
                "<div class=\"btn-group-vertical\">".into(),
                control,
                "</div>".into(),
                "</div>".into(),
            ]);
        }
        if !wizard.is_empty() && wizard != "0" {
            html.extend([
                "<div class=\"form-wizards-item-bottom\">".into(),
                wizard,
                "</div>".into(),
            ]);
        }
        html.push("</div>".into());
        let mut hidden = vec![
            ("type".to_string(), "hidden".to_string()),
            ("name".into(), name.clone()),
            (
                "data-formengine-validation-rules".into(),
                validation_data(&config, self.timezone_offset()),
            ),
            ("value".into(), values.join(",")),
        ];
        hidden.extend(on_field_change_attributes(
            "change",
            &field_change_func(data),
        ));
        html.push(format!("<input {}>", implode_attributes(&hidden)));
        html.push("</div>".into());
        if is_folder {
            result.module(module(
                "@typo3/backend/form-engine/element/folder-element.js",
            ));
            result.html = format!(
                "<typo3-formengine-element-folder class=\"formengine-field-item\" recordFieldId=\"{id}\">\n                {}\n            </typo3-formengine-element-folder>",
                html.join("\n")
            );
            return Ok(result);
        }
        let mut instruction = module("@typo3/backend/form-engine/element/group-element.js");
        instruction.instance(vec![Value::from(id.as_str())]);
        result.module(instruction);
        result.html = html.join("\n");
        Ok(result)
    }
}
