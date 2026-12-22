//! File fields: `FilesControlContainer` with the file selectors (element browser, upload, media
//! by URL) and `FileReferenceContainer`, the panel of one file reference with its thumbnail,
//! controls and, when expanded, the fields of the reference.

use typo3_fluid_typo3::icon::IconSize;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};
use typo3_resource::imaging::CropVariantCollection;
use typo3_resource::processing::CONTEXT_IMAGE_CROP_SCALE_MASK;

use super::{
    NodeResult, field_change_func, implode_attributes, json, module, validation_data,
};
use crate::Error;
use crate::fal::fal_error;
use crate::form_engine::data::trim_explode;
use crate::form_engine::inline::{dom_object_id_prefix, form_prefix, structure_level};
use crate::form_engine::{FormData, FormEngine, key_string};
use crate::php::{htmlspecialchars, to_int, to_string};

const FILE_REFERENCE_TABLE: &str = "sys_file_reference";

/// `FileExtensionFilter` with its allowed and disallowed lists.
pub(super) struct FileExtensionFilter {
    pub allowed: Option<Vec<String>>,
    pub disallowed: Option<Vec<String>>,
}

impl FileExtensionFilter {
    pub fn list(value: Option<&Value>) -> Option<Vec<String>> {
        let list = match value {
            Some(Value::Array(items)) => items.values().map(to_string).collect(),
            Some(value) if !to_string(value).is_empty() => {
                trim_explode(",", &to_string(value), false)
            }
            _ => return None,
        };
        Some(list.into_iter().map(|e| e.to_lowercase()).collect())
    }

    pub fn is_allowed(&self, extension: &str) -> bool {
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

/// `$array[$key] ?? $default` of a value that may be missing.
fn value_at(array: &Array, keys: &[&str]) -> Value {
    array.at(keys).cloned().unwrap_or(Value::Null)
}

impl FormEngine<'_, '_, '_> {
    /// `AbstractContainer::renderFieldInformation()`/`renderFieldWizard()` with the defaults of
    /// the container and the configuration of `ctrl.container` of the TCA.
    fn container_expansion_with_defaults(
        &self,
        data: &FormData,
        kind: &str,
        defaults: Array,
    ) -> Result<NodeResult, Error> {
        let render_type = data.string(&["renderType"]);
        let mut expansion = defaults;
        if let Some(Value::Array(from_tca)) =
            data.at(&["processedTca", "ctrl", "container", &render_type, kind])
        {
            typo3_page_renderer::util::merge_recursive_with_overrule(&mut expansion, from_tca);
        }
        let mut options = data.clone();
        options.set(&["renderType"], kind);
        options.set(&["renderData", kind], expansion);
        self.render(&options)
    }

    /// `FilesControlContainer`.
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
        let schema = self.utility.schema(&table);
        let mut language = 0;
        if let Some(language_field) = schema.as_ref().and_then(|s| s.language_field()) {
            language = match row.get(&Key::from(language_field.as_str())) {
                Some(Value::Array(values)) if values.get(&Key::Int(0)).is_some() => {
                    values.get(&Key::Int(0)).map(to_int).unwrap_or(0)
                }
                Some(value) => to_int(value),
                None => 0,
            };
        }
        let mut new_item = Array::new();
        new_item.insert("table", table.as_str());
        new_item.insert("uid", value_at(&row, &["uid"]));
        new_item.insert("field", field.as_str());
        new_item.insert("config", config.clone());
        let item_name = data.string(&["parameterArray", "itemFormElName"]);
        if item_name.contains("[data]") {
            return Err(Error::unsupported("file fields in flex forms"));
        }
        let mut structure = data.array(&["inlineStructure"]);
        if structure.array_at(&["stable"]).is_some_and(|s| !s.is_empty()) {
            return Err(Error::unsupported("file fields of inline children"));
        }
        let mut stable = structure.array_at(&["stable"]).cloned().unwrap_or_default();
        stable.push(new_item);
        structure.insert("stable", stable);
        config.insert("originalReturnUrl", value_at(&data.data, &["returnUrl"]));
        let form_field_name = form_prefix(&structure);
        let first_pid = data.string(&["inlineFirstPid"]);
        let identifier = dom_object_id_prefix(&structure, &first_pid);
        let children: Vec<Array> = data
            .array(&["parameterArray", "fieldConf", "children"])
            .values()
            .filter_map(|child| match child {
                Value::Array(child) => Some(child.clone()),
                _ => None,
            })
            .collect();
        // `$a["first"] = $a["last"] = false` assigns "last" first
        config.set_at(&["inline", "last"], false);
        config.set_at(&["inline", "first"], false);
        if let Some(first) = children.first()
            && let Some(uid) = first.at(&["databaseRow", "uid"]).filter(|v| !v.is_null())
        {
            config.set_at(&["inline", "first"], uid.clone());
        }
        if let Some(last) = children.last()
            && let Some(uid) = last.at(&["databaseRow", "uid"]).filter(|v| !v.is_null())
        {
            config.set_at(&["inline", "last"], uid.clone());
        }
        let top = structure_level(&structure, 0).unwrap_or_default();
        let mut inline_data = data.array(&["inlineData"]);
        let mut table_config = Array::new();
        table_config.insert("table", FILE_REFERENCE_TABLE);
        inline_data.set_at(&["config", &identifier], table_config);
        let config_json = json(&Value::Array(config.clone()));
        let mut reference_config = Array::new();
        reference_config.insert("min", value_at(&config, &["minitems"]));
        reference_config.insert("max", value_at(&config, &["maxitems"]));
        reference_config.insert(
            "sortable",
            config
                .at(&["appearance", "useSortable"])
                .cloned()
                .unwrap_or(Value::Bool(false)),
        );
        let mut top_config = Array::new();
        top_config.insert("table", value_at(&top, &["table"]));
        top_config.insert("uid", value_at(&top, &["uid"]));
        reference_config.insert("top", top_config);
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
            &["config", &format!("{identifier}-{FILE_REFERENCE_TABLE}")],
            reference_config,
        );
        inline_data.set_at(
            &["nested", &identifier],
            data.at(&["tabAndInlineStack"])
                .cloned()
                .unwrap_or_else(|| Value::Array(Array::new())),
        );
        let mut result = NodeResult {
            inline_data: inline_data.clone(),
            ..Default::default()
        };
        let mut default_uid = Value::Int(0);
        if let Some(pointer) = schema
            .as_ref()
            .and_then(|s| s.language_field().and(s.translation_origin_pointer_field()))
        {
            default_uid = value_at(&row, &[&pointer]);
        }
        let default_uid = match &default_uid {
            Value::Array(values) => values.get(&Key::Int(0)).cloned().unwrap_or(default_uid.clone()),
            _ => default_uid.clone(),
        };
        let is_localized_parent = language > 0
            && to_int(&default_uid) > 0
            && typo3_backend_utility::php::can_be_interpreted_as_integer(&value_at(
                &row,
                &["uid"],
            ));
        let mut full_localized = 0;
        let mut not_yet_localized = 0;
        for child in &children {
            let placeholder = child
                .get(&Key::from(
                    "isInlineDefaultLanguageRecordInLocalizedParentContext",
                ))
                .is_some_and(Value::to_bool);
            if !placeholder {
                full_localized += 1;
            }
            if is_localized_parent && placeholder {
                not_yet_localized += 1;
            }
        }
        if read_only || full_localized >= config.get(&Key::from("maxitems")).map(to_int).unwrap_or(0) {
            config.set_at(&["inline", "showNewFileReferenceButton"], false);
            config.set_at(&["inline", "showCreateNewRelationButton"], false);
            config.set_at(&["inline", "showOnlineMediaAddButtonStyle"], false);
        }
        let information = self.container_expansion_with_defaults(data, "fieldInformation", Array::new())?;
        let information_html = information.html.clone();
        result.merge(information, false);
        let wizard = self.container_expansion_with_defaults(
            data,
            "fieldWizard",
            super::elements::expansion(&[("localizationStateSelector", &[], false)]),
        )?;
        let wizard_html = wizard.html.clone();
        result.merge(wizard, false);
        let mut sortable_uids = Vec::new();
        let mut references_html = Vec::new();
        for child in children {
            let mut options = FormData {
                data: child,
                site: data.site.clone(),
            };
            options.set(&["inlineParentUid"], value_at(&row, &["uid"]));
            options.set(&["inlineFirstPid"], value_at(&data.data, &["inlineFirstPid"]));
            options.set(&["inlineParentConfig"], config.clone());
            options.set(&["inlineData"], inline_data.clone());
            options.set(&["inlineStructure"], structure.clone());
            options.set(
                &["inlineExpandCollapseStateArray"],
                value_at(&data.data, &["inlineExpandCollapseStateArray"]),
            );
            options.set(&["renderType"], "fileReferenceContainer");
            let reference = self.render(&options)?;
            references_html.push(reference.html.clone());
            result.merge(reference, false);
            if !options.filled(&["isInlineDefaultLanguageRecordInLocalizedParentContext"])
                && options.isset(&["databaseRow", "uid"])
            {
                sortable_uids.push(options.string(&["databaseRow", "uid"]));
            }
        }
        let mut web_component = vec![
            ("id".to_string(), identifier.clone()),
            ("data-type".into(), "file".into()),
            (
                "data-object-group".into(),
                format!("{identifier}-{FILE_REFERENCE_TABLE}"),
            ),
            ("data-form-field".into(), form_field_name.clone()),
            (
                "data-expand-single".into(),
                bool_string(config.at(&["appearance", "expandSingle"]).is_some_and(Value::to_bool)),
            ),
            (
                "data-sortable".into(),
                bool_string(config.at(&["appearance", "useSortable"]).is_some_and(Value::to_bool)),
            ),
            (
                "data-min".into(),
                config.get(&Key::from("minitems")).map(to_int).unwrap_or(0).to_string(),
            ),
            (
                "data-max".into(),
                config.get(&Key::from("maxitems")).map(to_int).unwrap_or(0).to_string(),
            ),
        ];
        let change_items: Array = field_change_func(data)
            .iter()
            .filter(|(key, _)| key_string(key) != "TBE_EDITOR_fieldChanged")
            .map(|(_, value)| value.clone())
            .collect();
        if !change_items.is_empty() {
            web_component.push((
                "data-formengine-on-field-change".into(),
                super::json_attribute(&Value::Array(change_items)),
            ));
        }
        let mut variables = Array::new();
        variables.insert("formFieldIdentifier", identifier.as_str());
        variables.insert("formFieldName", form_field_name.as_str());
        variables.insert("webComponentAttributes", implode_attributes(&web_component));
        variables.insert("fieldInformation", information_html);
        variables.insert("fieldWizard", wizard_html);
        let mut references = Array::new();
        references.insert("id", format!("{identifier}_records"));
        references.insert(
            "title",
            self.sl(data
                .string(&["parameterArray", "fieldConf", "label"])
                .trim())?,
        );
        references.insert("records", references_html.join("\n"));
        variables.insert("fileReferences", references);
        variables.insert("sortableRecordUids", sortable_uids.join(","));
        let mut validation = Array::new();
        validation.insert("type", "inline");
        validation.insert("minitems", value_at(&config, &["minitems"]));
        validation.insert("maxitems", value_at(&config, &["maxitems"]));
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
            if not_yet_localized > 0 {
                variables.insert(
                    "showAllLocalizationLink",
                    config
                        .at(&["appearance", "showAllLocalizationLink"])
                        .is_some_and(Value::to_bool),
                );
                variables.insert(
                    "showSynchronizationLink",
                    config
                        .at(&["appearance", "showSynchronizationLink"])
                        .is_some_and(Value::to_bool),
                );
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

    /// `FileInfoElement`: the file of a `sys_file` or `sys_file_metadata` record.
    pub(in super::super) fn file_info_element(&self, data: &FormData) -> Result<NodeResult, Error> {
        let file_uid = match data.table().as_str() {
            "sys_file" => data.int(&["databaseRow", "uid"]),
            "sys_file_metadata" => match data.at(&["databaseRow", "file"]) {
                Some(Value::Array(values)) => values.get(&Key::Int(0)).map(to_int).unwrap_or(0),
                _ => 0,
            },
            _ => 0,
        };
        let mut result = NodeResult::default();
        if file_uid <= 0 {
            result.html = format!(
                "<h2>{}</h2>",
                htmlspecialchars(&self.sl(
                    "LLL:EXT:core/Resources/Private/Language/locallang_misc.xlf:fileMetaErrorInvalidRecord"
                )?)
            );
            return Ok(result);
        }
        let fal = self.fal()?;
        let file = typo3_resource::factory::get_file_object(&fal.fal, file_uid, None)
            .map_err(fal_error)?;
        let mut content = String::new();
        if file.is_missing(&fal.fal).map_err(fal_error)? {
            content.push_str(&format!(
                "<span class=\"badge badge-danger badge-space-end\">{}</span>",
                htmlspecialchars(&self.sl(
                    "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:warning.file_missing"
                )?)
            ));
        }
        if file.is_image(&fal.fal).map_err(fal_error)? || file.is_media_file(&fal.fal).map_err(fal_error)? {
            let mut configuration = Array::new();
            configuration.insert("width", "150m");
            configuration.insert("height", "150m");
            let processed = file
                .process(&fal.fal, CONTEXT_IMAGE_CROP_SCALE_MASK, &configuration)
                .map_err(fal_error)?;
            let preview = processed.public_url(&fal.fal).map_err(fal_error)?.unwrap_or_default();
            if !preview.is_empty() && preview != "0" {
                content.push_str(&format!(
                    "<img src=\"{}\" width=\"{}\" height=\"{}\" alt=\"\" class=\"t3-tceforms-sysfile-imagepreview\" />",
                    htmlspecialchars(&preview),
                    to_string(&processed.property(&fal.fal, "width").map_err(fal_error)?),
                    to_string(&processed.property(&fal.fal, "height").map_err(fal_error)?)
                ));
            }
        }
        content.push_str(&format!("<strong>{}</strong>", htmlspecialchars(&file.name())));
        content.push_str(&format!(
            " ({}bytes)<br />",
            htmlspecialchars(&crate::file_list::format_size(
                file.size(&fal.fal).map_err(fal_error)?,
                ""
            ))
        ));
        let file_type = typo3_backend_utility::processed_value::get_processed_value(
            &self.utility,
            &typo3_backend_utility::processed_value::Request {
                table: "sys_file",
                column: "type",
                value: Value::from(file.file_type_value(&fal.fal).map_err(fal_error)?.to_string()),
                ..Default::default()
            },
        )?
        .map(|value| to_string(&value))
        .unwrap_or_default();
        content.push_str(&format!(
            "{file_type} ({})<br />",
            file.mime_type(&fal.fal).map_err(fal_error)?
        ));
        content.push_str(&format!(
            "{}: ",
            htmlspecialchars(&self.sl(
                "LLL:EXT:core/Resources/Private/Language/locallang_misc.xlf:fileMetaDataLocation"
            )?)
        ));
        content.push_str(&format!(
            "<a href=\"{}\" target=\"_blank\" title=\"{}\">{} - {}</a><br />",
            htmlspecialchars(&file.public_url(&fal.fal).map_err(fal_error)?.unwrap_or_default()),
            self.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.view")?,
            htmlspecialchars(&file.storage().name()),
            htmlspecialchars(&file.identifier())
        ));
        content.push_str("<br />");
        result.html = format!("<div class=\"text-break\">{content}</div>");
        Ok(result)
    }

    /// `FileReferenceContainer`.
    pub(in super::super) fn file_reference_container(
        &self,
        data: &FormData,
    ) -> Result<NodeResult, Error> {
        let structure = data.array(&["inlineStructure"]);
        let first_pid = data.string(&["inlineFirstPid"]);
        let prefix = form_prefix(&structure);
        let dom_object_id = dom_object_id_prefix(&structure, &first_pid);
        let mut reference_data = data.array(&["inlineData"]);
        reference_data.set_at(&["map", &prefix], dom_object_id.as_str());
        let mut result = NodeResult {
            inline_data: reference_data.clone(),
            ..Default::default()
        };
        let mut html = String::new();
        let mut classes: Vec<&str> = Vec::new();
        let record = data.array(&["databaseRow"]);
        let uid = record
            .get(&Key::from("uid"))
            .map(to_string)
            .unwrap_or_else(|| "0".into());
        let append = format!("[{FILE_REFERENCE_TABLE}][{uid}]");
        let object_id = format!("{dom_object_id}-{FILE_REFERENCE_TABLE}-{uid}");
        let is_new = data.command() == "new";
        let hidden_field = data.string(&["processedTca", "ctrl", "enablecolumns", "disabled"]);
        let expanded = data.filled(&["isInlineChildExpanded"]);
        let placeholder = data.filled(&["isInlineDefaultLanguageRecordInLocalizedParentContext"]);
        if !placeholder {
            if is_new || expanded {
                let mut options = data.clone();
                let mut stack = data.array(&["tabAndInlineStack"]);
                stack.push(crate::form_engine::list([
                    "inline".to_string(),
                    format!(
                        "{}-{}-{}",
                        dom_object_id_prefix(&structure, &first_pid),
                        data.table(),
                        data.string(&["databaseRow", "uid"])
                    ),
                ]));
                options.set(&["tabAndInlineStack"], stack);
                options.set(&["inlineData"], reference_data.clone());
                options.set(&["renderType"], "fullRecordContainer");
                let fields = self.render(&options)?;
                html = fields.html.clone();
                result.merge(fields, false);
            } else {
                classes.push("t3js-not-loaded");
            }
            if is_new {
                html.push_str(&format!(
                    "<input type=\"hidden\" name=\"data{}[pid]\" value=\"{}\"/>",
                    htmlspecialchars(&append),
                    htmlspecialchars(&record.get(&Key::from("pid")).map(to_string).unwrap_or_default())
                ));
                let uc_field = format!(
                    "uc[inlineView][{}][{}]{}",
                    data.string(&["inlineTopMostParentTableName"]),
                    data.string(&["inlineTopMostParentUid"]),
                    htmlspecialchars(&append)
                );
                html.push_str(&format!(
                    "<input type=\"hidden\" name=\"{}\" value=\"{}\" />",
                    htmlspecialchars(&uc_field),
                    i64::from(expanded)
                ));
            } else {
                html.push_str(&format!(
                    "<input type=\"hidden\" name=\"cmd{}[delete]\" value=\"1\" disabled=\"disabled\" />",
                    htmlspecialchars(&append)
                ));
                let columns_to_process: Vec<String> = data
                    .array(&["columnsToProcess"])
                    .values()
                    .map(to_string)
                    .collect();
                if !hidden_field.is_empty()
                    && (!expanded || !columns_to_process.contains(&hidden_field))
                {
                    let is_hidden = record
                        .get(&Key::from(hidden_field.as_str()))
                        .is_some_and(Value::to_bool);
                    html.push_str(&format!(
                        "<input type=\"checkbox\" class=\"d-none\" data-formengine-input-name=\"data{}[{}]\" value=\"1\"{} />",
                        htmlspecialchars(&append),
                        htmlspecialchars(&hidden_field),
                        if is_hidden { " checked=\"checked\"" } else { "" }
                    ));
                    html.push_str(&format!(
                        "<input type=\"input\" class=\"d-none\" name=\"data{}[{}]\" value=\"{}\" />",
                        htmlspecialchars(&append),
                        htmlspecialchars(&hidden_field),
                        i64::from(is_hidden)
                    ));
                }
            }
        }
        if data.filled(&["inlineParentConfig", "renderFieldsOnly"]) {
            result.html = html;
            return Ok(result);
        }
        if placeholder {
            classes.push("panel-placeholder");
        }
        if !hidden_field.is_empty()
            && record
                .get(&Key::from(hidden_field.as_str()))
                .is_some_and(Value::to_bool)
        {
            classes.push("panel-hidden");
        }
        if is_new {
            classes.push("inlineIsNewRecord");
        }
        let hashed = format!(
            "hash-{}",
            typo3_datahandler::php::md5(object_id.as_bytes())
        );
        let attributes = vec![
            ("id".to_string(), format!("{object_id}_div")),
            (
                "class".into(),
                format!("form-irre-object panel panel-default {}", classes.join(" ").trim()),
            ),
            (
                "data-object-uid".into(),
                record.get(&Key::from("uid")).map(to_string).unwrap_or_else(|| "0".into()),
            ),
            ("data-object-id".into(), object_id.clone()),
            ("data-object-id-hash".into(), hashed),
            (
                "data-object-parent-group".into(),
                format!("{dom_object_id}-{FILE_REFERENCE_TABLE}"),
            ),
            ("data-field-name".into(), append.clone()),
            (
                "data-topmost-parent-table".into(),
                data.string(&["inlineTopMostParentTableName"]),
            ),
            (
                "data-topmost-parent-uid".into(),
                data.string(&["inlineTopMostParentUid"]),
            ),
            (
                "data-placeholder-record".into(),
                if placeholder { "1" } else { "0" }.into(),
            ),
        ];
        let aria_controls = htmlspecialchars(&format!("{object_id}_fields"));
        result.html = format!(
            "\n            <div {}>\n                <div class=\"panel-heading\">\n                    <div class=\"panel-heading-row\">\n                        {}\n                    </div>\n                </div>\n                <div class=\"panel-collapse collapse{}\" id=\"{aria_controls}\">{html}</div>\n            </div>",
            implode_attributes(&attributes),
            self.file_header(data, &dom_object_id, expanded, &aria_controls)?,
            if expanded { " show" } else { "" },
        );
        Ok(result)
    }

    /// `FileReferenceContainer::renderFileHeader()`.
    fn file_header(
        &self,
        data: &FormData,
        dom_object_id: &str,
        expanded: bool,
        aria_controls: &str,
    ) -> Result<String, Error> {
        let row = data.array(&["databaseRow"]);
        let mut title = self.file_reference_title(data);
        if title.is_empty() {
            title = format!(
                "<em>[{}]</em>",
                htmlspecialchars(&self.sl(
                    "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.no_title"
                )?)
            );
        }
        let object_id = htmlspecialchars(&format!(
            "{dom_object_id}-{FILE_REFERENCE_TABLE}-{}",
            row.get(&Key::from("uid")).map(to_string).unwrap_or_else(|| "0".into())
        ));
        let mut image = String::new();
        let mut badge = String::new();
        let mut missing = false;
        let mut file = None;
        let fal = self.fal()?;
        if fal.fal.configuration.graphics.thumbnails {
            let file_uid = row.at(&["uid_local", "0", "uid"]).cloned();
            if let Some(file_uid) = file_uid.filter(Value::to_bool) {
                let object = typo3_resource::factory::get_file_object(
                    &fal.fal,
                    to_int(&file_uid),
                    None,
                )
                .map_err(fal_error)?;
                if object.is_missing(&fal.fal).map_err(fal_error)? {
                    missing = true;
                    title = htmlspecialchars(&object.name());
                    image = format!(
                        "\n                            <div class=\"panel-icon\" id=\"{object_id}_iconcontainer\">\n                                {}\n                            </div>",
                        self.icon_html("default-not-found")?
                    );
                    badge = format!(
                        "\n                            <div class=\"panel-badge\">\n                                <span class=\"badge badge-danger\">{}\n                                </span>\n                            </div>",
                        htmlspecialchars(&self.sl(
                            "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:warning.file_missing"
                        )?)
                    );
                } else if object.is_image(&fal.fal).map_err(fal_error)?
                    || object.is_media_file(&fal.fal).map_err(fal_error)?
                {
                    let mut setup = match data.at(&["inlineParentConfig", "appearance", "headerThumbnail"]) {
                        Some(Value::Array(setup)) => setup.clone(),
                        _ => Array::new(),
                    };
                    let crop = CropVariantCollection::create(
                        &row.get(&Key::from("crop")).map(to_string).unwrap_or_default(),
                        &Array::new(),
                    )
                    .crop_area("default");
                    if !crop.is_empty() {
                        setup.insert(
                            "crop",
                            crop.make_absolute_based_on_file(&fal.fal, &object)
                                .map_err(fal_error)?
                                .to_value(),
                        );
                    }
                    let mut configuration = Array::new();
                    configuration.insert("maxWidth", 60);
                    configuration.insert("maxHeight", 45);
                    for (key, value) in setup.iter() {
                        configuration.insert(key.clone(), value.clone());
                    }
                    let processed = object
                        .process(&fal.fal, CONTEXT_IMAGE_CROP_SCALE_MASK, &configuration)
                        .map_err(fal_error)?;
                    let width = processed.property(&fal.fal, "width").map_err(fal_error)?;
                    if width.to_bool() {
                        let url = processed
                            .public_url(&fal.fal)
                            .map_err(fal_error)?
                            .unwrap_or_default();
                        image = format!(
                            "\n                                <div class=\"panel-thumbnail\" id=\"{object_id}_thumbnailcontainer\">\n                                    <img src=\"{}\" width=\"{}\" height=\"{}\" alt=\"\" loading=\"lazy\">\n                                </div>",
                            htmlspecialchars(&url),
                            to_string(&width),
                            to_string(&processed.property(&fal.fal, "height").map_err(fal_error)?)
                        );
                    }
                }
                file = Some(object);
            }
        }
        if image.is_empty() && !missing {
            let icon = self
                .shell
                .scope
                .backend
                .icon_factory
                .get_icon_for_record(FILE_REFERENCE_TABLE, &row, IconSize::Small)
                .and_then(|icon| icon.render(None))
                .map_err(crate::view::fluid_error)?;
            image = format!(
                "\n                <div class=\"panel-icon\" id=\"{object_id}_iconcontainer\">\n                    {icon}\n                </div>"
            );
        }
        Ok(format!(
            "\n            <button class=\"panel-button{}\" type=\"button\"\n                    data-bs-toggle=\"collapse\" data-bs-target=\"[id=&quot;{aria_controls}&quot;]\"\n                    aria-expanded=\"{}\" aria-controls=\"{aria_controls}\">\n                <span class=\"caret\"></span>\n                {image}\n                <div class=\"panel-title\"><span id=\"{object_id}_label\">{title}</span></div>\n                {badge}\n            </button>\n            <div class=\"panel-actions t3js-formengine-irre-control\">\n                {}\n            </div>",
            if expanded { "" } else { " collapsed" },
            if expanded { "true" } else { "false" },
            self.file_reference_controls(data, file.as_ref())?,
        ))
    }

    /// `FileReferenceContainer::getRecordTitle()`.
    fn file_reference_title(&self, data: &FormData) -> String {
        let row = data.array(&["databaseRow"]);
        let Some(Value::Array(file)) = row.at(&["uid_local", "0", "row"]) else {
            let title = data.string(&["recordTitle"]);
            if !title.is_empty() && title != "0" {
                return title;
            }
            return row.get(&Key::from("uid")).map(to_string).unwrap_or_default();
        };
        let name = match row.get(&Key::from("name")).filter(|v| !v.is_null()) {
            Some(name) => htmlspecialchars(&to_string(name)),
            None => file
                .get(&Key::from("name"))
                .filter(|v| !v.is_null())
                .map(|name| htmlspecialchars(&to_string(name)))
                .unwrap_or_default(),
        };
        let mut title = format!("<span>{name}</span>");
        if self.utility.shall_display_debug_information() {
            title.push_str(&format!(
                " <span class=\"panel-meta\"><code>[{FILE_REFERENCE_TABLE}]</code></span>"
            ));
        }
        title
    }

    /// `FileReferenceContainer::renderFileReferenceHeaderControl()`.
    fn file_reference_controls(
        &self,
        data: &FormData,
        file: Option<&std::rc::Rc<typo3_resource::File>>,
    ) -> Result<String, Error> {
        let row = data.array(&["databaseRow"]);
        let uid = row.get(&Key::from("uid")).cloned().unwrap_or(Value::Int(0));
        let parent_config = data.array(&["inlineParentConfig"]);
        let is_new = to_string(&uid).starts_with("NEW");
        let schema = self
            .utility
            .schema(FILE_REFERENCE_TABLE)
            .ok_or_else(|| Error::unsupported("sys_file_reference without TCA"))?;
        let parent_page = data.int(&["parentPageRow", "uid"]);
        let auth = self.shell.scope.auth();
        let page = typo3_backend_utility::record::read_page_access(
            &self.utility,
            parent_page,
            &self.utility.page_perms_clause(1),
        )?
        .unwrap_or_default();
        let permissions = self.user(|user| user.calc_perms(&auth, &page))?;
        let enabled = |control: &str| {
            parent_config
                .at(&["appearance", "enabledControls", control])
                .is_some_and(Value::to_bool)
        };
        let label = |key: &str| self.sl(key);
        let placeholder = data.filled(&["isInlineDefaultLanguageRecordInLocalizedParentContext"]);
        let mut controls: Vec<(&str, String)> = Vec::new();
        if placeholder {
            let icon = self.icon("actions-edit-localize-status-low", IconSize::Small)?;
            icon.set_title(Some(&label(
                "LLL:EXT:core/Resources/Private/Language/locallang_misc.xlf:localize.isLocalizable",
            )?));
            controls.push(("localize", icon.render(None).map_err(crate::view::fluid_error)?));
        }
        if enabled("info") {
            let html = if is_new {
                format!(
                    "\n                    <span class=\"btn btn-default disabled\">\n                        {}\n                    </span>",
                    self.icon_html("empty-empty")?
                )
            } else {
                format!(
                    "\n                    <button type=\"button\" class=\"btn btn-default\" data-action=\"infowindow\" data-info-table=\"_FILE\" data-info-uid=\"{}\" title=\"{}\">\n                        {}\n                    </button>",
                    data.int(&["databaseRow", "uid_local", "0", "uid"]),
                    htmlspecialchars(&label(
                        "LLL:EXT:core/Resources/Private/Language/locallang_mod_web_list.xlf:showInfo"
                    )?),
                    self.icon_html("actions-document-info")?
                )
            };
            controls.push(("info", html));
        }
        if !parent_config
            .get(&Key::from("readOnly"))
            .is_some_and(Value::to_bool)
            && !schema.is_read_only()
            && !placeholder
        {
            if enabled("sort") {
                for (direction, icon, edge, label_key) in [
                    ("up", "actions-move-up", "first", "moveUp"),
                    ("down", "actions-move-down", "last", "moveDown"),
                ] {
                    let at_edge = parent_config
                        .at(&["inline", edge])
                        .map(to_int)
                        .unwrap_or(0)
                        == to_int(&uid);
                    controls.push((
                        if direction == "up" { "sort.up" } else { "sort.down" },
                        format!(
                            "\n                    <button type=\"button\" class=\"btn btn-default{}\" data-action=\"sort\" data-direction=\"{direction}\" title=\"{}\">\n                        {}\n                    </button>",
                            if at_edge { " disabled" } else { "" },
                            htmlspecialchars(&label(&format!(
                                "LLL:EXT:core/Resources/Private/Language/locallang_mod_web_list.xlf:{label_key}"
                            ))?),
                            self.icon_html(if at_edge { "empty-empty" } else { icon })?
                        ),
                    ));
                }
            }
            let metadata_language_field = self
                .utility
                .schema("sys_file_metadata")
                .map(|schema| schema.ctrl_string("languageField"))
                .unwrap_or_default();
            if !is_new
                && !metadata_language_field.is_empty()
                && self.user(|user| user.check("tables_modify", "sys_file_metadata"))
                && let Some(file) = file
                && file
                    .check_action_permission(&self.fal()?.fal, "editMeta")
                    .map_err(fal_error)?
                && enabled("edit")
            {
                let language = match row.get(&Key::from(metadata_language_field.as_str())) {
                    Some(Value::Array(values)) => {
                        values.get(&Key::Int(0)).map(to_int).unwrap_or(0)
                    }
                    Some(value) => to_int(value),
                    None => 0,
                };
                let mut query = self.fal()?.fal.query_default_with(&[]);
                let file_parameter =
                    query.create_named_parameter(data.int(&["databaseRow", "uid_local", "0", "uid"]));
                let language_parameter = query.create_named_parameter(language);
                let condition = query.expr().and(vec![
                    query.expr().eq("file", &file_parameter),
                    query
                        .expr()
                        .eq(&metadata_language_field, &language_parameter),
                ]);
                query
                    .select(&["uid"])
                    .from("sys_file_metadata", None)
                    .and_where(condition)
                    .set_max_results(1);
                let metadata = query
                    .fetch_one()
                    .map_err(typo3_backend_utility::database_error)?;
                if let Some(metadata) = metadata.as_ref() {
                    let metadata_uid = metadata
                        .get("uid")
                        .map(typo3_database::Value::as_int)
                        .unwrap_or(0);
                    let mut parameters = Array::new();
                    parameters.insert(format!("edit[sys_file_metadata][{metadata_uid}]"), "edit");
                    parameters.insert(
                        "module",
                        self.shell
                            .request
                            .query
                            .get(&Key::from("module"))
                            .map(to_string)
                            .unwrap_or_default(),
                    );
                    parameters.insert("returnUrl", value_at(&data.data, &["returnUrl"]));
                    let url = self.uri("record_edit", &parameters)?;
                    controls.push((
                        "edit",
                        format!(
                            "\n                        <a class=\"btn btn-default\" href=\"{}\" title=\"{}\">\n                            {}\n                        </a>",
                            htmlspecialchars(&url),
                            htmlspecialchars(&label(
                                "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.editMetadata"
                            )?),
                            self.icon_html("actions-open")?
                        ),
                    ));
                }
            }
            if enabled("delete")
                && (permissions & 16 == 16
                    || (parent_page == 0
                        && self.user(|user| user.check("tables_modify", FILE_REFERENCE_TABLE))
                        && schema.ignores_root_level_restriction()))
            {
                let mut info = match row.at(&["uid_local", "0", "title"]).filter(|v| !v.is_null()) {
                    Some(title) => to_string(title),
                    None => data.string(&["recordTitle"]),
                };
                if self.utility.shall_display_debug_information() {
                    info.push_str(&format!(
                        " [{}:{}]",
                        data.table(),
                        data.string(&["vanillaUid"])
                    ));
                }
                controls.push((
                    "delete",
                    format!(
                        "\n                    <button type=\"button\" class=\"btn btn-default t3js-editform-delete-inline-record\" data-record-info=\"{}\" title=\"{}\">\n                        {}\n                    </button>",
                        htmlspecialchars(info.trim()),
                        htmlspecialchars(&label(
                            "LLL:EXT:core/Resources/Private/Language/locallang_mod_web_list.xlf:delete"
                        )?),
                        self.icon_html("actions-edit-delete")?
                    ),
                ));
            }
            let hidden_field = schema.disabled_field().unwrap_or_default();
            if !hidden_field.is_empty()
                && let Some(field) = schema.field(&hidden_field)
                && enabled("hide")
                && (!typo3_backend_utility::php::get(&field.configuration, "exclude")
                    .is_some_and(Value::to_bool)
                    || self.user(|user| {
                        user.check(
                            "non_exclude_fields",
                            &format!("{FILE_REFERENCE_TABLE}:{hidden_field}"),
                        )
                    }))
            {
                let (icon, key) = if row
                    .get(&Key::from(hidden_field.as_str()))
                    .is_some_and(Value::to_bool)
                {
                    ("actions-edit-unhide", "unHide")
                } else {
                    ("actions-edit-hide", "hide")
                };
                controls.push((
                    "hide",
                    format!(
                        "\n                        <button type=\"button\" class=\"btn btn-default t3js-toggle-visibility-button\" data-hidden-field=\"{}\" title=\"{}\">\n                            {}\n                        </button>",
                        htmlspecialchars(&hidden_field),
                        htmlspecialchars(&label(&format!(
                            "LLL:EXT:core/Resources/Private/Language/locallang_mod_web_list.xlf:{key}"
                        ))?),
                        self.icon_html(icon)?
                    ),
                ));
            }
            if parent_config
                .at(&["appearance", "useSortable"])
                .is_some_and(Value::to_bool)
                && enabled("dragdrop")
            {
                controls.push((
                    "dragdrop",
                    format!(
                        "\n                    <span class=\"btn btn-default sortableHandle\" role=\"button\" tabindex=\"0\" aria-keyshortcuts=\"Alt+ArrowUp Alt+ArrowDown Alt+Shift+ArrowUp Alt+Shift+ArrowDown\" data-id=\"{}\" title=\"{}\">\n                        {}\n                    </span>",
                        to_int(&uid),
                        htmlspecialchars(&label(
                            "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.move"
                        )?),
                        self.icon_html("actions-move-move")?
                    ),
                ));
            }
        } else if placeholder
            && typo3_backend_utility::php::can_be_interpreted_as_integer(&value_at(
                &data.data,
                &["inlineParentUid"],
            ))
            && enabled("localize")
        {
            controls.retain(|(name, _)| *name != "localize");
            controls.push((
                "localize",
                format!(
                    "\n                <button type=\"button\" class=\"btn btn-default t3js-synchronizelocalize-button\" data-type=\"{}\" title=\"{}\">\n                    {}\n                </button>",
                    htmlspecialchars(&to_string(&uid)),
                    htmlspecialchars(&label(
                        "LLL:EXT:core/Resources/Private/Language/locallang_misc.xlf:localize"
                    )?),
                    self.icon_html("actions-document-localize")?
                ),
            ));
        }
        if let Some(message) = typo3_backend_utility::record::is_record_locked(
            &self.utility,
            FILE_REFERENCE_TABLE,
            to_int(&uid),
        )? {
            let icon = self
                .shell
                .scope
                .backend
                .icon_factory
                .get_icon("status-user-backend", IconSize::Small, Some("overlay-edit"), None)
                .and_then(|icon| icon.render(None))
                .map_err(crate::view::fluid_error)?;
            controls.push((
                "locked",
                format!(
                    "\n\t\t\t\t<button type=\"button\" class=\"btn btn-default\" title=\"{}\">\n\t\t\t\t\t{icon}\n\t\t\t\t</button>",
                    htmlspecialchars(&message)
                ),
            ));
        }
        let take = |controls: &mut Vec<(&str, String)>, name: &str| -> String {
            match controls.iter().position(|(control, _)| *control == name) {
                Some(index) => controls.remove(index).1,
                None => String::new(),
            }
        };
        let has = |controls: &[(&str, String)], name: &str| {
            controls
                .iter()
                .any(|(control, html)| *control == name && !html.is_empty() && html != "0")
        };
        let mut out = String::new();
        if has(&controls, "edit") || has(&controls, "hide") || has(&controls, "delete") {
            let edit = take(&mut controls, "edit");
            let hide = take(&mut controls, "hide");
            let delete = take(&mut controls, "delete");
            out.push_str(&format!(
                "\n                <div class=\"btn-group btn-group-sm\" role=\"group\">\n                    {edit}{hide}{delete}\n                </div>"
            ));
        }
        if ["info", "new", "sort.up", "sort.down", "dragdrop"]
            .iter()
            .any(|name| has(&controls, name))
        {
            let info = take(&mut controls, "info");
            let new = take(&mut controls, "new");
            let up = take(&mut controls, "sort.up");
            let down = take(&mut controls, "sort.down");
            let dragdrop = take(&mut controls, "dragdrop");
            out.push_str(&format!(
                "\n                <div class=\"btn-group btn-group-sm\" role=\"group\">\n                    {info}{new}{up}{down}{dragdrop}\n                </div>"
            ));
        }
        if has(&controls, "localize") {
            let localize = take(&mut controls, "localize");
            out.push_str(&format!(
                "<div class=\"btn-group btn-group-sm\" role=\"group\">{localize}</div>"
            ));
        }
        let remaining: String = controls.iter().map(|(_, html)| html.as_str()).collect();
        if !controls.is_empty() && !remaining.trim().is_empty() {
            out.push_str(&format!(
                "<div class=\"btn-group btn-group-sm\" role=\"group\">{}</div>",
                remaining.trim()
            ));
        }
        Ok(out)
    }
}

fn bool_string(value: bool) -> String {
    if value { "true" } else { "false" }.to_string()
}

impl FormEngine<'_, '_, '_> {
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

    /// `DefaultUploadFolderResolver::resolve()` as combined identifier when the user may add
    /// files to its storage.
    fn default_upload_folder(&self, pid: i64) -> Result<Option<String>, Error> {
        let fal = self.fal()?;
        let user_folder = self
            .shell
            .ts_config()?
            .at(&["options.", "defaultUploadFolder"])
            .map(to_string)
            .unwrap_or_default();
        let page_folder = typo3_backend_utility::tsconfig::pages_ts_config(&self.utility, pid)?
            .at(&["options.", "defaultUploadFolder"])
            .map(to_string);
        let storages = fal.file_storages()?;
        let folder = typo3_resource::default_upload_folder::resolve(
            &fal.fal,
            &user_folder,
            page_folder.as_deref(),
            &storages,
            None,
        )
        .map_err(fal_error)?;
        Ok(folder
            .filter(|folder| folder.storage().check_user_action_permission("add", "File"))
            .map(|folder| folder.combined_identifier()))
    }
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
