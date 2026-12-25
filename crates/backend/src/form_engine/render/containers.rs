//! The containers of a record form: `FormWrapContainer`, `FullRecordContainer`,
//! `ListOfFieldsContainer`, `TabsContainer`, `NoTabsContainer`, `PaletteAndSingleContainer` and
//! `SingleFieldContainer`.

use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use super::NodeResult;
use crate::Error;
use crate::form_engine::data::trim_explode;
use crate::form_engine::{FormData, FormEngine, exception, key_string, string_of};
use crate::php::{htmlspecialchars, to_string};
use crate::view::{fluid_error, value_string};

/// `explodeSingleFieldShowItemConfiguration()`: field name, label and palette name.
/// A field of `showitem`: name, label and palette.
type ExplodedField = (String, Option<String>, Option<String>);

fn explode_field(field: &str) -> Result<ExplodedField, Error> {
    let parts = trim_explode(";", field, false);
    let filled = |index: usize| {
        parts
            .get(index)
            .filter(|p| !p.is_empty() && *p != "0")
            .cloned()
    };
    if filled(0).is_none() {
        return Err(Error::exception(
            "RuntimeException",
            1426448465,
            "Field must not be empty",
        ));
    }
    Ok((parts[0].clone(), filled(1), filled(2)))
}

/// `implode(';', $fieldArray)` of an exploded field.
fn implode_field(field: &(String, Option<String>, Option<String>)) -> String {
    format!(
        "{};{};{}",
        field.0,
        field.1.clone().unwrap_or_default(),
        field.2.clone().unwrap_or_default()
    )
}

impl FormEngine<'_, '_, '_> {
    /// Renders a Fluid template of EXT:backend with variables.
    pub(crate) fn render_template(
        &self,
        template: &str,
        variables: Array,
    ) -> Result<String, Error> {
        let view = self.shell.view_keeping_icons()?;
        view.assign_multiple(&variables).map_err(fluid_error)?;
        Ok(value_string(
            &view.render(Some(template)).map_err(fluid_error)?,
        ))
    }

    /// [`Self::render_template()`] of a template with `f:image`/`f:uri.image` of a file passed
    /// as array (`uid`, `name`, `properties`).
    pub(crate) fn render_template_with_images(
        &self,
        template: &str,
        variables: Array,
    ) -> Result<String, Error> {
        let view = self.shell.view_keeping_icons()?;
        let images = crate::view_helpers::image::ImageRequests::default();
        images.register(view.rendering_context().view_helper_resolver().registry());
        view.assign_multiple(&variables).map_err(fluid_error)?;
        let rendered = value_string(&view.render(Some(template)).map_err(fluid_error)?);
        images.resolve(self.fal()?, &rendered)
    }

    /// `FormWrapContainer`.
    pub(super) fn form_wrap_container(&self, data: &FormData) -> Result<NodeResult, Error> {
        let mut options = data.clone();
        let render_type = if data.filled(&["fieldListToRender"]) {
            "listOfFieldsContainer"
        } else {
            "fullRecordContainer"
        };
        options.set(&["renderType"], render_type);
        let mut result = self.render(&options)?;
        let child_html = std::mem::take(&mut result.html);
        let mut variables = Array::new();
        let description_column = data.string(&["processedTca", "ctrl", "descriptionColumn"]);
        if data.filled(&["processedTca", "ctrl", "descriptionColumn"])
            && data.isset(&["databaseRow", &description_column])
        {
            variables.insert(
                "recordDescription",
                data.at(&["databaseRow", &description_column])
                    .cloned()
                    .unwrap_or(Value::Null),
            );
        }
        if data.filled(&["processedTca", "ctrl", "readOnly"]) {
            variables.insert("recordReadonly", true);
        }
        let information = self.container_expansion(data, "fieldInformation")?;
        let information_html = information.html.clone();
        result.merge(information, false);
        let wizard = self.container_expansion(data, "fieldWizard")?;
        let wizard_html = wizard.html.clone();
        result.merge(wizard, false);
        variables.insert("fieldInformationHtml", information_html);
        variables.insert("fieldWizardHtml", wizard_html);
        variables.insert("childHtml", child_html);
        variables.insert("isNewRecord", data.command() == "new");
        result.html = self.render_template("Form/FormWrapContainer", variables)?;
        Ok(result)
    }

    /// `AbstractContainer::renderFieldInformation()`/`renderFieldWizard()` of containers.
    fn container_expansion(&self, data: &FormData, kind: &str) -> Result<NodeResult, Error> {
        let render_type = data.string(&["renderType"]);
        let mut expansion = Array::new();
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

    /// `FullRecordContainer`.
    pub(super) fn full_record_container(&self, data: &FormData) -> Result<NodeResult, Error> {
        let record_type = data.string(&["recordTypeValue"]);
        let item_list = data.string(&["processedTca", "types", &record_type, "showitem"]);
        let mut fields = trim_explode(",", &item_list, true);
        if fields.is_empty() {
            return Err(Error::exception(
                exception::NO_FIELDS_TO_RENDER,
                1730106227,
                format!(
                    "No fields defined for record type \"{record_type}\" of table \"{}\"",
                    data.table()
                ),
            ));
        }
        if !fields[0].starts_with("--div--") {
            fields.insert(0, "--div--;core.form.tabs:general".into());
        }
        if trim_explode(";", &fields[0], false).len() <= 1 {
            fields[0] = "--div--;core.form.tabs:general".into();
        }
        let tab_count = fields.iter().filter(|f| f.starts_with("--div--")).count();
        let has_tabs = tab_count >= 2;
        if !has_tabs {
            fields.remove(0);
        }
        let mut options = data.clone();
        options.set(&["fieldsArray"], crate::form_engine::list(fields));
        options.set(
            &["renderType"],
            if has_tabs {
                "tabsContainer"
            } else {
                "noTabsContainer"
            },
        );
        self.render(&options)
    }

    /// `addSlugFieldsToColumnsOnly()`: the fields the slugs among `fields` are generated from,
    /// which a form of only these fields has as hidden ones.
    pub(crate) fn hidden_generator_fields(&self, table: &str, fields: &[String]) -> Vec<String> {
        let mut hidden: Vec<String> = Vec::new();
        for field in fields {
            let config = self
                .tca(table)
                .and_then(|tca| tca.array_at(&["columns", field, "config"]).cloned())
                .unwrap_or_default();
            let has_modifiers = config
                .array_at(&["generatorOptions", "postModifiers"])
                .is_some_and(|modifiers| !modifiers.is_empty());
            let is_slug = config.at(&["type"]).map(to_string).as_deref() == Some("slug");
            if !is_slug || has_modifiers {
                continue;
            }
            let groups = match config.at(&["generatorOptions", "fields"]) {
                Some(Value::Array(groups)) => groups.values().cloned().collect(),
                Some(group @ Value::String(_)) => vec![group.clone()],
                _ => Vec::new(),
            };
            for group in groups {
                let names = match &group {
                    Value::Array(names) => names.values().map(to_string).collect(),
                    names => trim_explode(",", &to_string(names), true),
                };
                for name in names {
                    if !hidden.contains(&name) && !fields.contains(&name) {
                        hidden.push(name);
                    }
                }
            }
        }
        hidden
    }

    /// `ListOfFieldsContainer`.
    pub(super) fn list_of_fields_container(&self, data: &FormData) -> Result<NodeResult, Error> {
        let mut options = data.clone();
        let mut fields = self.sanitize_field_list(data, &data.string(&["fieldListToRender"]))?;
        if data.filled(&["hiddenFieldListToRender"]) {
            let hidden: Vec<String> = self
                .sanitize_field_list(data, &data.string(&["hiddenFieldListToRender"]))?
                .into_iter()
                .filter(|field| !fields.contains(field))
                .collect();
            if !hidden.is_empty() {
                let list = hidden.join(",");
                let palette = format!(
                    "hiddenFieldsPalette{}",
                    typo3_datahandler::php::md5(list.as_bytes())
                );
                options.set(
                    &["processedTca", "palettes", &palette, "isHiddenPalette"],
                    true,
                );
                options.set(&["processedTca", "palettes", &palette, "showitem"], list);
                fields.push(format!("--palette--;;{palette}"));
            }
        }
        options.set(&["fieldsArray"], crate::form_engine::list(fields));
        options.set(&["renderType"], "paletteAndSingleContainer");
        self.render(&options)
    }

    fn sanitize_field_list(&self, data: &FormData, list: &str) -> Result<Vec<String>, Error> {
        let mut fields: Vec<String> = Vec::new();
        for field in trim_explode(",", list, true) {
            if !fields.contains(&field) {
                fields.push(field);
            }
        }
        let record_type = data.string(&["recordTypeValue"]);
        let showitem = trim_explode(
            ",",
            &data.string(&["processedTca", "types", &record_type, "showitem"]),
            true,
        );
        let mut allowed = Vec::new();
        for field in &fields {
            for item in &showitem {
                let exploded = explode_field(item)?;
                if &exploded.0 == field {
                    allowed.push(implode_field(&exploded));
                    break;
                }
                if exploded.0 == "--palette--"
                    && let Some(palette) = &exploded.2
                    && let Some(Value::String(palette_items)) =
                        data.at(&["processedTca", "palettes", palette, "showitem"])
                {
                    for palette_field in
                        trim_explode(",", &String::from_utf8_lossy(palette_items), true)
                    {
                        let palette_exploded = explode_field(&palette_field)?;
                        if &palette_exploded.0 == field {
                            allowed.push(implode_field(&palette_exploded));
                            break;
                        }
                    }
                }
            }
        }
        Ok(allowed)
    }

    /// `TabsContainer`.
    pub(super) fn tabs_container(&self, data: &FormData) -> Result<NodeResult, Error> {
        let fields: Vec<String> = data
            .array(&["fieldsArray"])
            .values()
            .map(to_string)
            .collect();
        let mut tabs: Vec<(String, Vec<ExplodedField>)> = Vec::new();
        for field in &fields {
            let exploded = explode_field(field)?;
            if exploded.0 == "--div--" {
                let Some(label) = exploded.1.clone() else {
                    return Err(Error::exception(
                        "RuntimeException",
                        1426454001,
                        format!(
                            "A --div-- has no label (--div--;fieldLabel) in showitem of {}",
                            fields.join(",")
                        ),
                    ));
                };
                tabs.push((self.sl(&label)?, Vec::new()));
            } else if let Some((_, elements)) = tabs.last_mut() {
                elements.push(exploded);
            }
        }
        let mut result = NodeResult::default();
        result.module(super::module("@typo3/backend/tab.js"));
        let dom_id = format!(
            "DTM-{}",
            typo3_datahandler::php::md5(
                format!("{}{}", data.table(), data.string(&["databaseRow", "uid"])).as_bytes()
            )
        );
        let mut items = Array::new();
        for (index, (label, elements)) in tabs.into_iter().enumerate() {
            let mut options = data.clone();
            let mut stack = data.array(&["tabAndInlineStack"]);
            stack.push(crate::form_engine::list([
                "tab".to_string(),
                format!("{dom_id}-{}", index + 1),
            ]));
            options.set(&["tabAndInlineStack"], stack);
            options.set(
                &["fieldsArray"],
                crate::form_engine::list(elements.iter().map(implode_field)),
            );
            options.set(&["renderType"], "paletteAndSingleContainer");
            let child = self.render(&options)?;
            if !child.html.is_empty() {
                let mut item = Array::new();
                item.insert("label", label);
                item.insert("content", child.html.as_str());
                items.push(item);
            }
            result.merge(child, false);
        }
        result.html = self.tab_menu(items, dom_id)?;
        Ok(result)
    }

    /// `NoTabsContainer`.
    pub(super) fn no_tabs_container(&self, data: &FormData) -> Result<NodeResult, Error> {
        let mut options = data.clone();
        options.set(&["renderType"], "paletteAndSingleContainer");
        self.render(&options)
    }

    /// `PaletteAndSingleContainer`.
    pub(super) fn palette_and_single_container(
        &self,
        data: &FormData,
    ) -> Result<NodeResult, Error> {
        enum Entry {
            Palette {
                name: String,
                legend: String,
                description: String,
                elements: Vec<Option<String>>,
            },
            Single(String),
        }
        let mut result = NodeResult::default();
        let mut structure: Vec<Entry> = Vec::new();
        for field in data.array(&["fieldsArray"]).values().map(to_string) {
            let (name, label, palette) = explode_field(&field)?;
            if name == "--palette--" {
                let palette = palette.unwrap_or_default();
                let elements = self.palette_content(data, &palette, &mut result)?;
                if !elements.is_empty() {
                    let mut legend = label.clone();
                    if legend.is_none()
                        && data.filled(&["processedTca", "palettes", &palette, "label"])
                    {
                        legend =
                            Some(data.string(&["processedTca", "palettes", &palette, "label"]));
                    }
                    let description =
                        data.string(&["processedTca", "palettes", &palette, "description"]);
                    structure.push(Entry::Palette {
                        legend: self.sl(&legend.unwrap_or_default())?,
                        description: self.sl(&description)?,
                        name: palette,
                        elements,
                    });
                }
            } else {
                if !matches!(
                    data.at(&["processedTca", "columns", &name]),
                    Some(Value::Array(_))
                ) {
                    continue;
                }
                let mut options = data.clone();
                options.set(&["fieldName"], name.as_str());
                options.set(&["renderType"], "singleFieldContainer");
                let mut child = self.render(&options)?;
                let html = std::mem::take(&mut child.html);
                if !html.is_empty() && html != "0" {
                    structure.push(Entry::Single(html));
                }
                result.merge(child, false);
            }
        }
        let mut content = Vec::new();
        for entry in structure {
            match entry {
                Entry::Palette {
                    name,
                    legend,
                    description,
                    elements,
                } => {
                    let hidden =
                        data.filled(&["processedTca", "palettes", &name, "isHiddenPalette"]);
                    let mut html = vec![format!(
                        "<fieldset class=\"form-section{}\">",
                        if hidden { " hide" } else { "" }
                    )];
                    if !legend.is_empty() && legend != "0" {
                        html.push(format!(
                            "<h3 class=\"form-section-headline\">{}</h3>",
                            htmlspecialchars(&legend)
                        ));
                    }
                    if !description.is_empty() && description != "0" {
                        html.push(format!(
                            "<p class=\"form-section-description\">{}</p>",
                            super::nl2br(&htmlspecialchars(&description))
                        ));
                    }
                    html.push(render_inner_palette_content(&elements));
                    html.push("</fieldset>".into());
                    content.push(html.join("\n"));
                }
                Entry::Single(field_html) => {
                    content.push(
                        [
                            "<fieldset class=\"form-section\">",
                            "<div class=\"form-group t3js-formengine-validation-marker t3js-formengine-palette-field\">",
                            &field_html,
                            "</div>",
                            "</fieldset>",
                        ]
                        .join("\n"),
                    );
                }
            }
        }
        result.html = content.join("\n");
        Ok(result)
    }

    /// `createPaletteContentArray()`: the HTML of the fields, `None` for line breaks; empty
    /// when no field rendered.
    fn palette_content(
        &self,
        data: &FormData,
        palette: &str,
        result: &mut NodeResult,
    ) -> Result<Vec<Option<String>>, Error> {
        if palette.is_empty() || !data.filled(&["processedTca", "palettes", palette, "showitem"]) {
            return Ok(Vec::new());
        }
        let mut elements = Vec::new();
        let mut found = false;
        for field in trim_explode(
            ",",
            &data.string(&["processedTca", "palettes", palette, "showitem"]),
            true,
        ) {
            let (name, _, _) = explode_field(&field)?;
            if name == "--linebreak--" {
                elements.push(None);
                continue;
            }
            if !matches!(
                data.at(&["processedTca", "columns", &name]),
                Some(Value::Array(_))
            ) {
                continue;
            }
            let mut options = data.clone();
            options.set(&["fieldName"], name.as_str());
            options.set(&["renderType"], "singleFieldContainer");
            let mut child = self.render(&options)?;
            let html = std::mem::take(&mut child.html);
            if !html.is_empty() && html != "0" {
                found = true;
                elements.push(Some(html));
            }
            result.merge(child, false);
        }
        Ok(if found { elements } else { Vec::new() })
    }

    /// `SingleFieldContainer`.
    pub(super) fn single_field_container(&self, data: &FormData) -> Result<NodeResult, Error> {
        let table = data.table();
        let field = data.string(&["fieldName"]);
        let row = data.array(&["databaseRow"]);
        let mut parameters = Array::new();
        let mut field_conf = data.array(&["processedTca", "columns", &field]);
        let mut is_overlay = false;
        let pointer = data.string(&["processedTca", "ctrl", "transOrigPointerField"]);
        if data.isset(&["processedTca", "ctrl", "transOrigPointerField"])
            && matches!(
                data.at(&["processedTca", "columns", &pointer]),
                Some(Value::Array(_))
            )
        {
            let parent = row
                .get(&Key::from(pointer.as_str()))
                .cloned()
                .unwrap_or(Value::Null);
            if typo3_backend_utility::php::can_be_interpreted_as_integer(&parent) {
                is_overlay = parent.to_bool();
            } else if let Value::Array(values) = &parent {
                is_overlay = values.values().next().is_some_and(Value::to_bool);
            } else {
                return Err(Error::exception(
                    "InvalidArgumentException",
                    1470742770,
                    format!(
                        "The given value \"{}\" for the original language field {pointer} of table {table} is invalid.",
                        to_string(&parent)
                    ),
                ));
            }
        }
        let excluded = field_conf
            .get(&Key::from("exclude"))
            .is_some_and(Value::to_bool);
        let not_excludable =
            self.user(|user| user.check("non_exclude_fields", &format!("{table}:{field}")));
        let l10n_display = string_of(&field_conf, "l10n_display");
        let excluded_from_translations =
            !typo3_backend_utility::php::in_list(&l10n_display, "defaultAsReadonly")
                && string_of(&field_conf, "l10n_mode") == "exclude";
        if (excluded && !not_excludable)
            || (is_overlay && excluded_from_translations)
            || inline_field_should_be_skipped(data)
        {
            return Ok(NodeResult::default());
        }
        let ts = match data.at(&[
            "pageTsConfig",
            "TCEFORM.",
            &format!("{table}."),
            &format!("{field}."),
        ]) {
            Some(Value::Array(ts)) => ts.clone(),
            _ => Array::new(),
        };
        if ts.get(&Key::from("disabled")).is_some_and(Value::to_bool) {
            return Ok(NodeResult::default());
        }
        let config = field_conf
            .get(&Key::from("config"))
            .cloned()
            .unwrap_or(Value::Null);
        field_conf.insert("config", override_field_conf(config, &ts));
        let element_name = format!("data[{table}][{}][{field}]", string_of(&row, "uid"));
        if field_conf
            .get(&Key::from("l10n_display"))
            .is_some_and(Value::to_bool)
            && typo3_backend_utility::php::in_list(&l10n_display, "defaultAsReadonly")
            && is_overlay
        {
            field_conf.set_at(&["config", "readOnly"], true);
        }
        parameters.insert("fieldTSConfig", ts);
        parameters.insert("itemFormElName", element_name.as_str());
        let base_name = match data.at(&["elementBaseName"]) {
            Some(base) if !base.is_null() => format!(
                "{}[{table}][{}][{field}]",
                to_string(base),
                string_of(&row, "uid")
            ),
            _ => String::new(),
        };
        parameters.insert(
            "itemFormElValue",
            row.get(&Key::from(field.as_str()))
                .cloned()
                .unwrap_or(Value::Null),
        );
        let type_setting = data.string(&["processedTca", "ctrl", "type"]);
        let type_field = match type_setting.find(':') {
            Some(position) => type_setting[..position].to_string(),
            None => type_setting.clone(),
        };
        let mut change = Array::new();
        let mut update = Array::new();
        update.insert("name", "typo3-backend-form-update-value");
        let mut update_data = Array::new();
        update_data.insert("tableName", table.as_str());
        update_data.insert("identifier", string_of(&row, "uid"));
        update_data.insert("fieldName", field.as_str());
        update_data.insert("elementName", element_name.as_str());
        update.insert("data", update_data);
        change.insert("TBE_EDITOR_fieldChanged", update);
        let request_update =
            (!type_setting.is_empty() && type_setting != "0" && field == type_field)
                || string_of(&field_conf, "onChange") == "reload";
        if request_update {
            change.insert("record_type_changed", self.reload_on_field_change()?);
        }
        parameters.insert("fieldChangeFunc", change);
        // fieldConf first, as upstream builds the array
        let mut ordered = Array::new();
        ordered.insert("fieldConf", field_conf.clone());
        for (key, value) in parameters.iter() {
            ordered.insert(key.clone(), value.clone());
        }
        let mut options = data.clone();
        options.set(&["parameterArray"], ordered);
        options.set(&["elementBaseName"], base_name);
        let render_type = field_conf
            .at(&["config", "renderType"])
            .filter(|v| v.to_bool())
            .or_else(|| field_conf.at(&["config", "type"]))
            .cloned()
            .unwrap_or(Value::Null);
        options.set(&["renderType"], render_type);
        self.render(&options)
    }
}

/// `renderInnerPaletteContent()`.
fn render_inner_palette_content(elements: &[Option<String>]) -> String {
    let mut result = Vec::new();
    let mut group: Vec<&String> = Vec::new();
    for element in elements {
        match element {
            None => {
                if !group.is_empty() {
                    result.push(render_field_group(&group));
                    group.clear();
                }
            }
            Some(html) => group.push(html),
        }
    }
    if !group.is_empty() {
        result.push(render_field_group(&group));
    }
    result.join("\n")
}

/// `renderFieldGroup()`.
fn render_field_group(fields: &[&String]) -> String {
    let mut result = Vec::new();
    if fields.len() > 1 {
        result.push(format!(
            "<div class=\"form-grid\" style=\"--typo3-form-grid-columns: {}\">",
            fields.len()
        ));
    }
    for html in fields {
        result.push("<div class=\"form-group t3js-formengine-validation-marker t3js-formengine-palette-field\">".to_string());
        result.push((*html).clone());
        result.push("</div>".to_string());
    }
    if fields.len() > 1 {
        result.push("</div>".to_string());
    }
    result.join("\n")
}

/// `FormEngineUtility::overrideFieldConf()`.
pub(crate) fn override_field_conf(config: Value, ts_config: &Array) -> Value {
    let Value::Array(mut config) = config else {
        return config;
    };
    let ts = typo3_backend_utility::php::remove_dots_from_ts(ts_config);
    let kind = string_of(&config, "type");
    let allowed: &[&str] = match kind.as_str() {
        "input" => &["size", "max", "readOnly"],
        "number" | "email" | "link" | "password" | "datetime" | "color" => &["size", "readOnly"],
        "uuid" => &["size", "enableCopyToClipboard"],
        "text" => &["cols", "rows", "wrap", "max", "readOnly"],
        "json" => &["cols", "rows", "readOnly"],
        "check" => &["cols", "readOnly"],
        "select" => &[
            "size",
            "autoSizeMax",
            "maxitems",
            "minitems",
            "readOnly",
            "treeConfig",
            "fileFolderConfig",
        ],
        "category" => &["size", "maxitems", "minitems", "readOnly", "treeConfig"],
        "group" | "folder" => &[
            "size",
            "autoSizeMax",
            "maxitems",
            "minitems",
            "readOnly",
            "elementBrowserEntryPoints",
        ],
        "inline" => &[
            "appearance",
            "behaviour",
            "foreign_label",
            "foreign_selector",
            "foreign_unique",
            "maxitems",
            "minitems",
            "size",
            "autoSizeMax",
            "symmetric_label",
            "readOnly",
        ],
        "file" => &[
            "appearance",
            "behaviour",
            "maxitems",
            "minitems",
            "readOnly",
        ],
        "imageManipulation" => &["ratios", "cropVariants"],
        _ => return Value::Array(config),
    };
    if let Some(Value::Array(overrides)) = ts.get(&Key::from("config")) {
        let mut filtered = Array::new();
        for (key, value) in overrides.iter() {
            if allowed.contains(&key_string(key).as_str()) {
                filtered.insert(key.clone(), value.clone());
            }
        }
        if !filtered.is_empty() {
            typo3_page_renderer::util::merge_recursive_with_overrule(&mut config, &filtered);
        }
    }
    Value::Array(config)
}

/// `SingleFieldContainer::inlineFieldShouldBeSkipped()`: fields of inline children the parent
/// relation sets (the foreign field, its sorting, the selector of combinations).
fn inline_field_should_be_skipped(data: &FormData) -> bool {
    let structure = data.array(&["inlineStructure"]);
    if structure
        .array_at(&["stable"])
        .is_none_or(|stable| stable.is_empty())
    {
        return false;
    }
    let table = data.table();
    let field = data.string(&["fieldName"]);
    let config = data.array(&["processedTca", "columns", &field, "config"]);
    let config_value = |key: &str| {
        config
            .get(&Key::from(key))
            .cloned()
            .unwrap_or_else(|| Value::from(""))
    };
    let pair = |key: &str, value: Value| -> (Key, Value) { (Key::from(key), value) };
    let array = |entries: Vec<(Key, Value)>| Value::Array(entries.into_iter().collect());
    let mut or = vec![
        pair(
            "%AND",
            array(vec![
                pair(
                    "appearance",
                    array(vec![pair("useCombination", Value::Bool(true))]),
                ),
                pair("foreign_selector", Value::from(field.as_str())),
            ]),
        ),
        pair("MM", config_value("MM")),
    ];
    if data.filled(&["isOnSymmetricSide"]) {
        or.push(pair("symmetric_field", Value::from(field.as_str())));
        or.push(pair("symmetric_sortby", Value::from(field.as_str())));
    } else {
        or.push(pair("foreign_field", Value::from(field.as_str())));
        or.push(pair("foreign_sortby", Value::from(field.as_str())));
    }
    let configs: Array = [
        array(vec![pair(
            "%AND",
            array(vec![
                pair("foreign_table", Value::from(table.as_str())),
                pair("%OR", array(or)),
            ]),
        )]),
        array(vec![pair(
            "%AND",
            array(vec![
                pair("foreign_table", config_value("foreign_table")),
                pair("foreign_selector", config_value("foreign_field")),
            ]),
        )]),
    ]
    .into_iter()
    .collect();
    let search: Array = [(
        Key::from("%OR"),
        array(vec![pair("config", Value::Array(configs))]),
    )]
    .into_iter()
    .collect();
    let parent = crate::form_engine::inline::structure_level(&structure, -1).unwrap_or_default();
    array_compare_complex(&parent, &search, "")
}

/// `SingleFieldContainer::arrayCompareComplex()`.
fn array_compare_complex(subject: &Array, search: &Array, kind: &str) -> bool {
    let mut matches = 0;
    let mut entries = 0;
    if !search.is_empty() {
        let (kind, search) = if kind.is_empty() {
            let (key, value) = search.iter().next().expect("non-empty search");
            let value = match value {
                Value::Array(value) => value.clone(),
                _ => Array::new(),
            };
            (key_string(key).to_uppercase(), value)
        } else {
            (kind.to_uppercase(), search.clone())
        };
        let associative = !search.is_empty()
            && search
                .keys()
                .enumerate()
                .any(|(index, key)| *key != Key::Int(index as i64));
        for (key, value) in search.iter() {
            entries += 1;
            let is_key =
                |name: &str| matches!(key, Key::String(s) if s.as_slice() == name.as_bytes());
            let matched = if is_key("%OR") {
                matches!(value, Value::Array(value) if array_compare_complex(subject, value, "%OR"))
            } else if is_key("%AND") {
                matches!(value, Value::Array(value) if array_compare_complex(subject, value, "%AND"))
            } else if let Value::Array(value) = value {
                if associative {
                    let nested = match subject.get(key) {
                        Some(Value::Array(nested)) => nested.clone(),
                        _ => Array::new(),
                    };
                    array_compare_complex(&nested, value, &kind)
                } else {
                    array_compare_complex(subject, value, &kind)
                }
            } else {
                match subject.get(key).filter(|v| !v.is_null()) {
                    Some(actual) if !value.is_null() => match value {
                        Value::Bool(expected) => actual.to_bool() == *expected,
                        _ if is_numeric_value(actual) && is_numeric_value(value) => {
                            typo3_php::compare::equals(
                                actual,
                                value,
                                &mut typo3_php::Warnings(&mut Vec::new()),
                            )
                        }
                        _ => typo3_php::compare::identical(actual, value),
                    },
                    _ => false,
                }
            };
            if matched {
                matches += 1;
            }
            if kind == "%OR" && matches > 0 {
                return true;
            }
            if kind == "%AND" && matches == 0 {
                return false;
            }
        }
    }
    entries == matches
}

/// `is_numeric()`.
fn is_numeric_value(value: &Value) -> bool {
    match value {
        Value::Int(_) | Value::Float(_) => true,
        Value::String(text) => typo3_php::php::is_numeric(text).is_some(),
        _ => false,
    }
}
