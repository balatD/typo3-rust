//! `GroupElement`, `FolderElement` and the `FilesControlContainer` of file fields without file
//! references, with the default upload folder of `DefaultUploadFolderResolver` for users who
//! see all storages or none.

use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use super::super::{
    NodeResult, field_change_func, implode_attributes, json, module, on_field_change_attributes,
    validation_data,
};
use super::expansion;
use crate::Error;
use crate::form_engine::data::trim_explode;
use crate::form_engine::{FormData, FormEngine, string_of, unique_id};
use crate::php::{htmlspecialchars, to_int, to_string};

/// `FileExtensionFilter` with its allowed and disallowed lists.
struct FileExtensionFilter {
    allowed: Option<Vec<String>>,
    disallowed: Option<Vec<String>>,
}

impl FileExtensionFilter {
    fn list(value: Option<&Value>) -> Option<Vec<String>> {
        let list = match value {
            Some(Value::Array(items)) => items.values().map(to_string).collect(),
            Some(value) if !to_string(value).is_empty() => {
                trim_explode(",", &to_string(value), false)
            }
            _ => return None,
        };
        Some(list.into_iter().map(|e| e.to_lowercase()).collect())
    }

    fn is_allowed(&self, extension: &str) -> bool {
        let extension = extension.to_lowercase();
        let mut result = true;
        if let Some(allowed) = self.allowed.as_ref().filter(|a| !a.is_empty())
            && !allowed.contains(&extension)
        {
            result = false;
        }
        if let Some(disallowed) = self.disallowed.as_ref().filter(|d| !d.is_empty())
            && disallowed.contains(&extension)
        {
            result = false;
        }
        result
    }
}

impl FormEngine<'_, '_, '_> {
    /// `GroupElement`.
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
        let mut values = Vec::new();
        let mut options = Vec::new();
        for item in selected.values() {
            let Value::Array(item) = item else { continue };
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
        if data.string(&["processedTca", "columns", &field, "config", "type"]) == "flex" {
            return Err(Error::unsupported("group fields in flex forms"));
        }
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
        let controls = expansion(&[
            ("elementBrowser", &[], false),
            ("insertClipboard", &["elementBrowser"], false),
            ("editPopup", &["insertClipboard"], true),
            ("addRecord", &["editPopup"], true),
            ("listModule", &["addRecord"], true),
        ]);
        let control = self.element_control(data, controls, &mut result)?;
        let wizards = expansion(&[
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
        ]);
        let wizard = self.element_wizard(data, wizards, &mut result)?;
        let mut html = vec![
            self.render_label(data, &id)?,
            "<div class=\"formengine-field-item t3js-formengine-field-item\">".into(),
            information,
            "<div class=\"form-wizards-wrap\">".into(),
        ];
        if !matches!(config.get(&Key::from("hideSuggest")), Some(value) if value.to_bool()) {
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
                " data-datastructureidentifier=\"\"".into(),
                " data-flexformsheetname=\"\"".into(),
                " data-flexformfieldname=\"\"".into(),
                " data-flexformcontainername=\"\"".into(),
                " data-flexformcontainerfieldname=\"\"".into(),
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
        let mut instruction = module("@typo3/backend/form-engine/element/group-element.js");
        instruction.instance(vec![Value::from(id.as_str())]);
        result.module(instruction);
        result.html = html.join("\n");
        Ok(result)
    }

    /// `FolderElement`.
    pub(in super::super) fn folder_element(&self, _data: &FormData) -> Result<NodeResult, Error> {
        Err(Error::unsupported("folder fields (FAL)"))
    }

    /// `FilesControlContainer` of a file field without file references.
    pub(in super::super) fn files_control_container(
        &self,
        data: &FormData,
    ) -> Result<NodeResult, Error> {
        let table = data.table();
        let row = data.array(&["databaseRow"]);
        let field = data.string(&["fieldName"]);
        let mut config = data.array(&["parameterArray", "fieldConf", "config"]);
        let read_only = config
            .get(&Key::from("readOnly"))
            .is_some_and(Value::to_bool);
        let children = data.array(&["parameterArray", "fieldConf", "children"]);
        if !children.is_empty() {
            return Err(Error::unsupported("file references (FAL)"));
        }
        if data.filled(&["inlineStructure", "stable"]) {
            return Err(Error::unsupported("file fields of inline children"));
        }
        let first_pid = data.string(&["inlineFirstPid"]);
        let uid = string_of(&row, "uid");
        let form_field_name = format!("data[{table}][{uid}][{field}]");
        let identifier = format!("data-{first_pid}-{table}-{uid}-{field}");
        config.insert(
            "originalReturnUrl",
            data.at(&["returnUrl"]).cloned().unwrap_or(Value::Null),
        );
        // `$a["first"] = $a["last"] = false` assigns "last" first
        config.set_at(&["inline", "last"], false);
        config.set_at(&["inline", "first"], false);
        let mut inline_data = data.array(&["inlineData"]);
        let mut table_config = Array::new();
        table_config.insert("table", "sys_file_reference");
        inline_data.set_at(&["config", &identifier], table_config);
        let config_json = json(&Value::Array(config.clone()));
        let mut reference_config = Array::new();
        reference_config.insert(
            "min",
            config
                .get(&Key::from("minitems"))
                .cloned()
                .unwrap_or(Value::Null),
        );
        reference_config.insert(
            "max",
            config
                .get(&Key::from("maxitems"))
                .cloned()
                .unwrap_or(Value::Null),
        );
        reference_config.insert(
            "sortable",
            config
                .at(&["appearance", "useSortable"])
                .cloned()
                .unwrap_or(Value::Bool(false)),
        );
        let mut top = Array::new();
        top.insert("table", table.as_str());
        top.insert(
            "uid",
            row.get(&Key::from("uid")).cloned().unwrap_or(Value::Null),
        );
        reference_config.insert("top", top);
        let mut context = Array::new();
        context.insert("config", config_json.as_str());
        context.insert(
            "hmac",
            self.shell.scope.backend.hash.hmac(
                &config_json,
                "FilesContext",
                typo3_authentication::security::HashAlgo::Sha1,
            ),
        );
        reference_config.insert("context", context);
        inline_data.set_at(
            &["config", &format!("{identifier}-sys_file_reference")],
            reference_config,
        );
        inline_data.set_at(
            &["nested", &identifier],
            data.at(&["tabAndInlineStack"])
                .cloned()
                .unwrap_or_else(|| Value::Array(Array::new())),
        );
        let mut result = NodeResult {
            inline_data,
            ..Default::default()
        };
        if read_only || config.get(&Key::from("maxitems")).map(to_int).unwrap_or(0) <= 0 {
            config.set_at(&["inline", "showNewFileReferenceButton"], false);
            config.set_at(&["inline", "showCreateNewRelationButton"], false);
            config.set_at(&["inline", "showOnlineMediaAddButtonStyle"], false);
        }
        let information = self.element_information_container(data, &mut result)?;
        let wizard = self.element_wizard(
            data,
            expansion(&[("localizationStateSelector", &[], false)]),
            &mut result,
        )?;
        let mut web_component = vec![
            ("id".to_string(), identifier.clone()),
            ("data-type".into(), "file".into()),
            (
                "data-object-group".into(),
                format!("{identifier}-sys_file_reference"),
            ),
            ("data-form-field".into(), form_field_name.clone()),
            (
                "data-expand-single".into(),
                if config
                    .at(&["appearance", "expandSingle"])
                    .is_some_and(Value::to_bool)
                {
                    "true"
                } else {
                    "false"
                }
                .into(),
            ),
            (
                "data-sortable".into(),
                if config
                    .at(&["appearance", "useSortable"])
                    .is_some_and(Value::to_bool)
                {
                    "true"
                } else {
                    "false"
                }
                .into(),
            ),
            (
                "data-min".into(),
                config
                    .get(&Key::from("minitems"))
                    .map(to_int)
                    .unwrap_or(0)
                    .to_string(),
            ),
            (
                "data-max".into(),
                config
                    .get(&Key::from("maxitems"))
                    .map(to_int)
                    .unwrap_or(0)
                    .to_string(),
            ),
        ];
        let change_items: Array = field_change_func(data)
            .iter()
            .filter(|(key, _)| crate::form_engine::key_string(key) != "TBE_EDITOR_fieldChanged")
            .map(|(_, value)| value.clone())
            .collect();
        if !change_items.is_empty() {
            web_component.push((
                "data-formengine-on-field-change".into(),
                super::super::json_attribute(&Value::Array(change_items)),
            ));
        }
        let mut variables = Array::new();
        variables.insert("formFieldIdentifier", identifier.as_str());
        variables.insert("formFieldName", form_field_name.as_str());
        variables.insert("webComponentAttributes", implode_attributes(&web_component));
        variables.insert("fieldInformation", information);
        variables.insert("fieldWizard", wizard);
        let mut references = Array::new();
        references.insert("id", format!("{identifier}_records"));
        references.insert(
            "title",
            self.sl(data
                .string(&["parameterArray", "fieldConf", "label"])
                .trim())?,
        );
        references.insert("records", "");
        variables.insert("fileReferences", references);
        variables.insert("sortableRecordUids", "");
        let mut validation = Array::new();
        validation.insert("type", "inline");
        validation.insert(
            "minitems",
            config
                .get(&Key::from("minitems"))
                .cloned()
                .unwrap_or(Value::Null),
        );
        validation.insert(
            "maxitems",
            config
                .get(&Key::from("maxitems"))
                .cloned()
                .unwrap_or(Value::Null),
        );
        variables.insert("validationRules", validation_data(&validation, 0));
        let mut extra_modules = Vec::new();
        if !read_only
            && config
                .at(&["appearance", "showFileSelectors"])
                .is_none_or(|v| !matches!(v, Value::Bool(false)))
        {
            let filter = FileExtensionFilter {
                allowed: FileExtensionFilter::list(config.get(&Key::from("allowed"))),
                disallowed: FileExtensionFilter::list(config.get(&Key::from("disallowed"))),
            };
            let selectors =
                self.file_selectors(data, &identifier, &config, &filter, &mut extra_modules)?;
            variables.insert("fileSelectors", crate::form_engine::list(selectors));
            match (&filter.allowed, &filter.disallowed) {
                (allowed, None) => {
                    let allowed = allowed.clone().unwrap_or_else(|| vec!["*".into()]);
                    if allowed != ["*"] {
                        variables
                            .insert("allowedFileExtensions", crate::form_engine::list(allowed));
                    }
                }
                (None, Some(disallowed)) => {
                    variables.insert(
                        "disallowedFileExtensions",
                        crate::form_engine::list(disallowed.clone()),
                    );
                }
                (Some(allowed), Some(disallowed)) => {
                    let filtered: Array = allowed
                        .iter()
                        .enumerate()
                        .filter(|(_, e)| !disallowed.contains(e))
                        .map(|(i, e)| (i as i64, Value::from(e.as_str())))
                        .collect();
                    variables.insert("allowedFileExtensions", filtered);
                }
            }
        }
        let rendered = self.render_template("Form/FilesControlContainer", variables)?;
        result.java_script_modules.extend(extra_modules);
        result.module(module(
            "@typo3/backend/form-engine/container/inline-control-container.js",
        ));
        result.html = self.wrap_container_with_fieldset_and_legend(data, &rendered)?;
        Ok(result)
    }

    /// The field information of the files container (`AbstractContainer` with the container
    /// configuration of the record).
    fn element_information_container(
        &self,
        data: &FormData,
        result: &mut NodeResult,
    ) -> Result<String, Error> {
        let render_type = data.string(&["renderType"]);
        let mut information = Array::new();
        if let Some(Value::Array(from_tca)) = data.at(&[
            "processedTca",
            "ctrl",
            "container",
            &render_type,
            "fieldInformation",
        ]) {
            typo3_page_renderer::util::merge_recursive_with_overrule(&mut information, from_tca);
        }
        let mut options = data.clone();
        options.set(&["renderType"], "fieldInformation");
        options.set(&["renderData", "fieldInformation"], information);
        let rendered = self.render(&options)?;
        let html = rendered.html.clone();
        result.merge(rendered, false);
        Ok(html)
    }

    /// `FilesControlContainer::getFileSelectors()`.
    fn file_selectors(
        &self,
        data: &FormData,
        identifier: &str,
        config: &Array,
        filter: &FileExtensionFilter,
        modules: &mut Vec<typo3_page_renderer::JavaScriptModuleInstruction>,
    ) -> Result<Vec<String>, Error> {
        let object_prefix = format!("{identifier}-sys_file_reference");
        let mut controls = Vec::new();
        let hidden = |key: &str| {
            if config
                .at(&["inline", key])
                .is_some_and(|v| !v.is_null() && !v.to_bool())
            {
                "hidden".to_string()
            } else {
                String::new()
            }
        };
        if config
            .at(&["appearance", "elementBrowserEnabled"])
            .is_none_or(|v| v.is_null() || v.to_bool())
        {
            let text = match config.at(&["appearance", "createNewRelationLinkTitle"]).filter(|v| v.to_bool()) {
                Some(title) => to_string(title),
                None => "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.createNewRelation".into(),
            };
            let text = self.sl(&text)?;
            let attributes = vec![
                ("type".to_string(), "button".to_string()),
                (
                    "class".into(),
                    "btn btn-default t3js-element-browser".into(),
                ),
                ("hidden".into(), hidden("showCreateNewRelationButton")),
                ("title".into(), text.clone()),
                ("data-mode".into(), "file".into()),
                (
                    "data-allowed-types".into(),
                    filter.allowed.clone().unwrap_or_default().join(","),
                ),
                (
                    "data-disallowed-types".into(),
                    filter.disallowed.clone().unwrap_or_default().join(","),
                ),
                ("data-irre-object-id".into(), object_prefix.clone()),
            ];
            controls.push(format!(
                "\n                <button {}>\n                    {}\n                    {}\n                </button>",
                implode_attributes(&attributes),
                self.icon_html("actions-insert-record")?,
                htmlspecialchars(&text)
            ));
        }
        let mut online_media = Vec::new();
        if let Some(Value::Array(helpers)) = self.sys(&["fal", "onlineMediaHelpers"]) {
            for extension in helpers.keys() {
                let extension = crate::form_engine::key_string(extension);
                if filter.is_allowed(&extension) {
                    online_media.push(extension);
                }
            }
        }
        let show_upload = config
            .at(&["appearance", "fileUploadAllowed"])
            .is_none_or(|v| v.is_null() || v.to_bool());
        let show_by_url = config
            .at(&["appearance", "fileByUrlAllowed"])
            .is_none_or(|v| v.is_null() || v.to_bool())
            && !online_media.is_empty();
        let upload_in_top = self.user(|user| {
            typo3_backend_utility::php::get(&user.uc, "edit_docModuleUpload")
                .is_none_or(|v| v.is_null() || v.to_bool())
        });
        if (show_upload || show_by_url) && upload_in_top {
            let pid = if data.table() == "pages" {
                data.int(&["vanillaUid"])
            } else {
                data.int(&["parentPageRow", "uid"])
            };
            if let Some(folder) = self.default_upload_folder(pid)? {
                if show_upload {
                    let text = match config.at(&["appearance", "uploadFilesLinkTitle"]).filter(|v| v.to_bool()) {
                        Some(title) => to_string(title),
                        None => "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:file_upload.select-and-submit".into(),
                    };
                    let text = self.sl(&text)?;
                    let attributes = vec![
                        ("type".to_string(), "button".to_string()),
                        ("class".into(), "btn btn-default t3js-drag-uploader".into()),
                        ("title".into(), text.clone()),
                        ("hidden".into(), hidden("showCreateNewRelationButton")),
                        (
                            "data-dropzone-target".into(),
                            format!("#{}", escape_css_selector(identifier)),
                        ),
                        ("data-insert-dropzone-before".into(), "1".into()),
                        ("data-file-irre-object".into(), object_prefix.clone()),
                        (
                            "data-file-allowed".into(),
                            filter.allowed.clone().unwrap_or_default().join(","),
                        ),
                        (
                            "data-file-disallowed".into(),
                            filter.disallowed.clone().unwrap_or_default().join(","),
                        ),
                        ("data-target-folder".into(), folder.clone()),
                        (
                            "data-max-file-size".into(),
                            (self.max_upload_file_size() * 1024).to_string(),
                        ),
                    ];
                    controls.push(format!(
                        "\n                        <button {}>\n                            {}\n                            {}\n                        </button>",
                        implode_attributes(&attributes),
                        self.icon_html("actions-upload")?,
                        htmlspecialchars(&text)
                    ));
                    modules.push(module("@typo3/backend/drag-uploader.js"));
                }
                if show_by_url {
                    let text = match config.at(&["appearance", "addMediaLinkTitle"]).filter(|v| v.to_bool()) {
                        Some(title) => to_string(title),
                        None => "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:online_media.new_media.button".into(),
                    };
                    let text = self.sl(&text)?;
                    let placeholder = self.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:online_media.new_media.placeholder")?;
                    let attributes = vec![
                        ("type".to_string(), "button".to_string()),
                        ("class".into(), "btn btn-default t3js-online-media-add-btn".into()),
                        ("title".into(), text.clone()),
                        ("hidden".into(), hidden("showOnlineMediaAddButtonStyle")),
                        ("data-target-folder".into(), folder.clone()),
                        ("data-file-irre-object".into(), object_prefix.clone()),
                        ("data-online-media-allowed".into(), online_media.join(",")),
                        ("data-btn-submit".into(), placeholder.clone()),
                        ("data-placeholder".into(), placeholder),
                        ("data-online-media-allowed-help-text".into(), self.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.allowEmbedSources")?),
                    ];
                    controls.push(format!(
                        "\n                        <button {}>\n                            {}\n                            {}\n                        </button>",
                        implode_attributes(&attributes),
                        self.icon_html("actions-online-media-add")?,
                        htmlspecialchars(&text)
                    ));
                    modules.push(module("@typo3/backend/online-media.js"));
                }
            }
        }
        Ok(controls)
    }

    /// `GeneralUtility::getMaxUploadFileSize()` in KB: the recorded limit of PHP, or the
    /// `maxFileSize` of the backend configuration.
    fn max_upload_file_size(&self) -> i64 {
        let backend = &self.shell.scope.backend.configuration;
        if backend.max_upload_file_size > 0 {
            return backend.max_upload_file_size;
        }
        typo3_backend_utility::php::get(&backend.backend, "maxFileSize")
            .map(to_int)
            .unwrap_or(0)
    }

    /// `DefaultUploadFolderResolver::resolve()` as combined identifier, for administrators and
    /// users without file mounts.
    fn default_upload_folder(&self, pid: i64) -> Result<Option<String>, Error> {
        let user_ts = self.shell.ts_config()?;
        if user_ts
            .at(&["options.", "defaultUploadFolder"])
            .is_some_and(Value::to_bool)
        {
            return Err(Error::unsupported("options.defaultUploadFolder (FAL)"));
        }
        let page_ts = typo3_backend_utility::tsconfig::pages_ts_config(&self.utility, pid)?;
        if page_ts
            .at(&["options.", "defaultUploadFolder"])
            .is_some_and(Value::to_bool)
        {
            return Err(Error::unsupported("options.defaultUploadFolder (FAL)"));
        }
        let storages = self.file_storages()?;
        let candidates: Vec<&Array> = storages
            .iter()
            .filter(|storage| crate::form_engine::filled(storage, "is_default"))
            .chain(storages.iter())
            .collect();
        for storage in candidates {
            if !crate::form_engine::filled(storage, "is_writable")
                || !crate::form_engine::filled(storage, "is_online")
            {
                continue;
            }
            if string_of(storage, "driver") != "Local" {
                return Err(Error::unsupported(
                    "file storages of other drivers than Local",
                ));
            }
            let Some(base) = local_base_path(&string_of(storage, "configuration")) else {
                return Err(Error::unsupported("file storages with absolute paths"));
            };
            let public = &self.shell.scope.instance.environment.public_path;
            let directory = self
                .shell
                .scope
                .instance
                .environment
                .real_path(&format!("{public}/{base}user_upload"));
            if !std::path::Path::new(&directory).is_dir() {
                std::fs::create_dir_all(&directory).map_err(|e| Error::engine(e.to_string()))?;
            }
            return Ok(Some(format!("{}:/user_upload/", string_of(storage, "uid"))));
        }
        Ok(None)
    }

    /// `BackendUserAuthentication::getFileStorages()`: all storages for administrators, none for
    /// users without file mounts.
    fn file_storages(&self) -> Result<Vec<Array>, Error> {
        let is_admin = self.is_admin();
        if !is_admin {
            let mounts = self.user(|user| {
                user.group_data
                    .get("file_mountpoints")
                    .unwrap_or_default()
                    .to_string()
            });
            if !mounts.trim().is_empty() {
                return Err(Error::unsupported("file mounts of users (FAL)"));
            }
            return Ok(Vec::new());
        }
        let rows = self
            .shell
            .scope
            .instance
            .connection
            .fetch_all(
                "SELECT * FROM \"sys_file_storage\" WHERE \"deleted\" = 0 ORDER BY \"name\"",
                &[],
            )
            .map_err(typo3_backend_utility::database_error)?;
        if rows.is_empty() {
            return Err(Error::unsupported(
                "creating the default file storage (FAL)",
            ));
        }
        Ok(rows
            .iter()
            .map(typo3_authentication::row_to_array)
            .collect())
    }
}

/// The relative base path of the configuration of a Local storage, `None` for absolute paths.
fn local_base_path(configuration: &str) -> Option<String> {
    let value = |name: &str| -> Option<String> {
        let start = configuration.find(&format!("<field index=\"{name}\">"))?;
        let rest = &configuration[start..];
        let value_start = rest.find("<value index=\"vDEF\">")? + "<value index=\"vDEF\">".len();
        let value_end = rest[value_start..].find("</value>")?;
        Some(rest[value_start..value_start + value_end].to_string())
    };
    if value("pathType").as_deref() != Some("relative") {
        return None;
    }
    let base = value("basePath")?;
    Some(format!("{}/", base.trim_end_matches('/')))
}

/// `StringUtility::escapeCssSelector()`.
fn escape_css_selector(selector: &str) -> String {
    let mut out = String::new();
    for c in selector.chars() {
        if "!\"#$%&'()*+,./:;<=>?@[\\]^`{|}~".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}
