//! The field wizards and field information: `LocalizationStateSelector`, `OtherLanguageContent`,
//! `DefaultLanguageDifferences`, `SelectIcons`, `ShortcutValidation`, `RecordsOverview`,
//! `TableList`, `BackendLayoutFromParentPage` and `NoSelectableItemsAvailable`.

use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use super::super::{NodeResult, implode_attributes, module, nl2br};
use crate::Error;
use crate::form_engine::data::trim_explode;
use crate::form_engine::{FormData, FormEngine, string_of};
use crate::php::{htmlspecialchars, to_int, to_string};

impl FormEngine<'_, '_, '_> {
    /// `LocalizationStateSelector`.
    pub(in super::super) fn localization_state_selector(
        &self,
        data: &FormData,
    ) -> Result<NodeResult, Error> {
        let table = data.table();
        let field = data.string(&["fieldName"]);
        let field_id = crate::form_engine::unique_id("formengine-localization-state-selector-");
        let state_field = "l10n_state";
        let Some(state) = self.localization_state(data, &table, &field) else {
            return Ok(NodeResult::default());
        };
        if !data.isset(&["defaultLanguageRow"])
            || !data.filled(&[
                "processedTca",
                "columns",
                &field,
                "config",
                "behaviour",
                "allowLanguageSynchronization",
            ])
        {
            return Ok(NodeResult::default());
        }
        let parent_field = data.string(&["processedTca", "ctrl", "transOrigPointerField"]);
        let source_field = data.string(&["processedTca", "ctrl", "translationSource"]);
        let greater_than_zero = |keys: &[&str]| {
            data.at(keys).is_some_and(|value| {
                typo3_php::compare::compare(
                    value,
                    &Value::Int(0),
                    &mut typo3_php::Warnings(&mut Vec::new()),
                ) > 0
            })
        };
        let mut source_language_title = String::new();
        let mut value_in_parent_row = String::new();
        let mut value_in_source_row: Option<String> = None;
        if !parent_field.is_empty() && greater_than_zero(&["databaseRow", &parent_field]) {
            if !source_field.is_empty() && greater_than_zero(&["databaseRow", &source_field]) {
                let language_field = data.string(&["processedTca", "ctrl", "languageField"]);
                if !language_field.is_empty()
                    && data.isset(&["sourceLanguageRow", &language_field])
                    && greater_than_zero(&["sourceLanguageRow", &language_field])
                {
                    let language = data.string(&["sourceLanguageRow", &language_field]);
                    source_language_title =
                        data.string(&["systemLanguageRows", &language, "title"]);
                    let value = self.state_selector_field_value(
                        data,
                        &field,
                        data.at(&["sourceLanguageRow", &field]),
                    )?;
                    value_in_source_row = (!value.is_null()).then(|| to_string(&value));
                }
            }
            value_in_parent_row = to_string(&self.state_selector_field_value(
                data,
                &field,
                data.at(&["defaultLanguageRow", &field]),
            )?);
        }
        let element_name = format!(
            "data[{}][{}][{}][{}]",
            htmlspecialchars(&table),
            htmlspecialchars(&data.string(&["databaseRow", "uid"])),
            htmlspecialchars(state_field),
            htmlspecialchars(&field)
        );
        let checked = |expected: &str| {
            if state.as_deref() == Some(expected) {
                " checked=\"checked\""
            } else {
                ""
            }
        };
        let label = |key: &str| {
            self.sl(&format!(
                "LLL:EXT:core/Resources/Private/Language/locallang_wizards.xlf:localizationStateSelector.{key}"
            ))
        };
        let name = htmlspecialchars(&element_name);
        let mut html = vec![
            "<div class=\"t3js-l10n-state-container\">".to_string(),
            "<div class=\"form-label\">".into(),
            label("header")?,
            "</div>".into(),
            "<div class=\"form-check\">".into(),
            "<input".into(),
            format!(" id=\"{field_id}-custom\""),
            " type=\"radio\"".into(),
            format!(" name=\"{name}\""),
            " class=\"form-check-input t3js-l10n-state-custom\"".into(),
            " value=\"custom\"".into(),
            checked("custom").into(),
            " data-original-language-value=\"\"".into(),
            ">".into(),
            "<label".into(),
            format!(" for=\"{field_id}-custom\""),
            " class=\"form-check-label\"".into(),
            ">".into(),
            label("customValue")?,
            "</label>".into(),
            "</div>".into(),
            "<div class=\"form-check\">".into(),
            "<input".into(),
            format!(" id=\"{field_id}-parent\""),
            " type=\"radio\"".into(),
            format!(" name=\"{name}\""),
            " class=\"form-check-input\"".into(),
            " value=\"parent\"".into(),
            checked("parent").into(),
            format!(
                " data-original-language-value=\"{}\"",
                htmlspecialchars(&value_in_parent_row)
            ),
            ">".into(),
            "<label".into(),
            format!(" for=\"{field_id}-parent\""),
            " class=\"form-check-label\"".into(),
            ">".into(),
            label("defaultLanguageValue")?,
            "</label>".into(),
            "</div>".into(),
        ];
        if let Some(value_in_source_row) = value_in_source_row {
            html.extend([
                "<div class=\"form-check\">".to_string(),
                "<input".into(),
                format!(" id=\"{field_id}-source\""),
                " type=\"radio\"".into(),
                format!(" name=\"{name}\""),
                " class=\"form-check-input\"".into(),
                " value=\"source\"".into(),
                checked("source").into(),
                format!(
                    " data-original-language-value=\"{}\"",
                    htmlspecialchars(&value_in_source_row)
                ),
                ">".into(),
                "<label".into(),
                format!(" for=\"{field_id}-source\""),
                " class=\"form-check-label\"".into(),
                ">".into(),
                crate::form_engine::sprintf(
                    &label("sourceLanguageValue")?,
                    &[Value::from(htmlspecialchars(&source_language_title))],
                ),
                "</label>".into(),
                "</div>".into(),
            ]);
        }
        html.push("</div>".into());
        let mut result = NodeResult {
            html: html.join("\n"),
            ..Default::default()
        };
        let mut instruction =
            module("@typo3/backend/form-engine/field-wizard/localization-state-selector.js");
        instruction.instance(vec![Value::from(element_name)]);
        result.module(instruction);
        Ok(result)
    }

    /// `State::fromJSON($table, $databaseRow['l10n_state'])` reduced to the state of one field:
    /// `None` if the table has no synchronized fields, `Some(None)` for a field without state.
    fn localization_state(
        &self,
        data: &FormData,
        table: &str,
        field: &str,
    ) -> Option<Option<String>> {
        let schema = self.utility.schema(table)?;
        let field_names: Vec<&str> = schema
            .fields()
            .iter()
            .filter(|candidate| {
                candidate
                    .configuration
                    .at(&["behaviour", "allowLanguageSynchronization"])
                    .is_some_and(Value::to_bool)
            })
            .map(|candidate| candidate.name.as_str())
            .collect();
        if !schema.is_language_aware() || field_names.is_empty() {
            return None;
        }
        if !field_names.contains(&field) {
            return Some(None);
        }
        let states = match data.at(&["databaseRow", "l10n_state"]) {
            Some(Value::String(json)) => crate::shell::json_decode(&String::from_utf8_lossy(json)),
            _ => None,
        };
        let state = match &states {
            Some(Value::Array(states)) => match states.get(&Key::from(field)) {
                Some(Value::String(state))
                    if [&b"custom"[..], b"source", b"parent"].contains(&&state[..]) =>
                {
                    String::from_utf8_lossy(state).into_owned()
                }
                _ => "parent".into(),
            },
            _ => "parent".into(),
        };
        Some(Some(state))
    }

    /// `formatFieldValue()`: datetime values in ISO 8601 local time.
    fn state_selector_field_value(
        &self,
        data: &FormData,
        field: &str,
        value: Option<&Value>,
    ) -> Result<Value, Error> {
        let config = data.array(&["processedTca", "columns", field, "config"]);
        let value = value.cloned().unwrap_or(Value::Null);
        if value.is_null() || string_of(&config, "type") != "datetime" {
            return Ok(value);
        }
        let datetime =
            crate::form_engine::render::datetime::from_database(&value, &config, &self.timezone())?;
        Ok(Value::from(
            crate::form_engine::render::datetime::as_datetime(&datetime)
                .map(|datetime| datetime.format("Y-m-d\\TH:i:s"))
                .unwrap_or_default(),
        ))
    }

    /// `OtherLanguageContent`.
    pub(in super::super) fn other_language_content(
        &self,
        data: &FormData,
    ) -> Result<NodeResult, Error> {
        let field = data.string(&["fieldName"]);
        let config = data.array(&["processedTca", "columns", &field, "config"]);
        let kind = string_of(&config, "type");
        let display = data.string(&["parameterArray", "fieldConf", "l10n_display"]);
        let Some(Value::Array(default_row)) = data.at(&["defaultLanguageRow"]).cloned() else {
            return Ok(NodeResult::default());
        };
        if typo3_backend_utility::php::in_list(&display, "hideDiff")
            || typo3_backend_utility::php::in_list(&display, "defaultAsReadonly")
            || ["inline", "file", "flex"].contains(&kind.as_str())
            || (["select", "category", "group"].contains(&kind.as_str())
                && config.contains_key(&Key::from("MM"))
                && !config.get(&Key::from("MM")).is_some_and(Value::is_null))
        {
            return Ok(NodeResult::default());
        }
        let table = data.table();
        let value = typo3_backend_utility::processed_value::get_processed_value(
            &self.utility,
            &typo3_backend_utility::processed_value::Request {
                table: &table,
                column: &field,
                value: default_row
                    .get(&Key::from(field.as_str()))
                    .cloned()
                    .unwrap_or(Value::Null),
                fixed_lgd_chars: 0,
                default_passthrough: true,
                no_record_lookup: false,
                uid: default_row
                    .get(&Key::from("uid"))
                    .cloned()
                    .unwrap_or(Value::Null),
                pid: default_row.get(&Key::from("pid")).map(to_int).unwrap_or(0),
                full_row: Some(&default_row),
                column_configuration: None,
            },
        )?
        .map(|value| to_string(&value))
        .unwrap_or_default();
        let mut html = Vec::new();
        if !value.is_empty() {
            let icon = data
                .at(&["systemLanguageRows", "0", "flagIconIdentifier"])
                .filter(|v| v.to_bool())
                .map(to_string)
                .unwrap_or_else(|| "flags-multiple".into());
            html.push("<div class=\"t3-form-original-language\">".to_string());
            html.push(self.icon_html(&icon)?);
            html.push(nl2br(&htmlspecialchars(&value)));
            html.push("</div>".into());
        }
        if data.filled(&["additionalLanguageRows"]) {
            return Err(Error::unsupported("additional preview languages"));
        }
        Ok(NodeResult {
            html: html.join("\n"),
            ..Default::default()
        })
    }

    /// `DefaultLanguageDifferences`: changes of the default language are not ported.
    pub(in super::super) fn default_language_differences(
        &self,
        data: &FormData,
    ) -> Result<NodeResult, Error> {
        let table = data.table();
        let field = data.string(&["fieldName"]);
        let uid = data.string(&["databaseRow", "uid"]);
        let display = data.string(&["parameterArray", "fieldConf", "l10n_display"]);
        let kind = data.string(&["processedTca", "columns", &field, "config", "type"]);
        let Some(Value::Array(diff_row)) = data
            .at(&["defaultLanguageDiffRow", &format!("{table}:{uid}")])
            .cloned()
        else {
            return Ok(NodeResult::default());
        };
        if typo3_backend_utility::php::in_list(&display, "hideDiff")
            || typo3_backend_utility::php::in_list(&display, "defaultAsReadonly")
            || diff_row
                .get(&Key::from(field.as_str()))
                .is_none_or(Value::is_null)
            || ["inline", "file", "flex"].contains(&kind.as_str())
        {
            return Ok(NodeResult::default());
        }
        let old = diff_row
            .get(&Key::from(field.as_str()))
            .map(to_string)
            .unwrap_or_default();
        let current = data.string(&["defaultLanguageRow", &field]);
        if old != current {
            return Err(Error::unsupported(
                "the differences to the default language (DiffUtility)",
            ));
        }
        Ok(NodeResult::default())
    }

    /// `SelectIcons`.
    pub(in super::super) fn select_icons(&self, data: &FormData) -> Result<NodeResult, Error> {
        let items = data.array(&["parameterArray", "fieldConf", "config", "items"]);
        let field = data.string(&["fieldName"]);
        let current = data.at(&["databaseRow", &field, "0"]).cloned();
        let mut icons = Vec::new();
        let mut counter = 0;
        for item in items.values() {
            let Value::Array(item) = item else { continue };
            let value = item
                .get(&Key::from("value"))
                .cloned()
                .unwrap_or(Value::Null);
            if matches!(&value, Value::String(s) if s == b"--div--") {
                continue;
            }
            let label = string_of(item, "label");
            if let Some(icon) = item.get(&Key::from("icon")).filter(|v| v.to_bool()) {
                let icon = to_string(icon);
                let html = self.select_icon_html(&icon, &label)?;
                let active = matches!(&current, Some(Value::String(s)) if *s == to_string(&value).into_bytes());
                icons.push((label, active, html, counter));
            }
            counter += 1;
        }
        let mut html = Vec::new();
        if !icons.is_empty() {
            html.push("<div class=\"t3js-forms-select-single-icons form-wizard-icon-list\" aria-hidden=\"true\">".to_string());
            for (title, active, icon, index) in icons {
                html.push("<div class=\"form-wizard-icon-list-item\">".into());
                html.push(format!(
                    "<button type=\"button\" tabindex=\"-1\" class=\"{}\" title=\"{}\" data-select-index=\"{index}\">",
                    if active { " active" } else { "" },
                    htmlspecialchars_compat(&title)
                ));
                html.push(icon);
                html.push("</button>".into());
                html.push("</div>".into());
            }
            html.push("</div>".into());
        }
        Ok(NodeResult {
            html: html.join("\n"),
            ..Default::default()
        })
    }

    /// `ShortcutValidation`.
    pub(in super::super) fn shortcut_validation(
        &self,
        _data: &FormData,
    ) -> Result<NodeResult, Error> {
        let mut result = NodeResult::default();
        result.module(module(
            "@typo3/backend/form-engine/field-wizard/shortcut-validation.js",
        ));
        Ok(result)
    }

    /// `RecordsOverview`.
    pub(in super::super) fn records_overview(&self, data: &FormData) -> Result<NodeResult, Error> {
        let mut rows = Vec::new();
        for item in data.array(&["parameterArray", "itemFormElValue"]).values() {
            let Value::Array(item) = item else { continue };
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
            let table = string_of(item, "table");
            let row = item.array_at(&["row"]).cloned().unwrap_or_default();
            let uid = item.get(&Key::from("uid")).cloned().unwrap_or(Value::Null);
            let icon = self
                .shell
                .scope
                .backend
                .icon_factory
                .get_icon_for_record(&table, &row, typo3_fluid_typo3::icon::IconSize::Small)
                .and_then(|icon| icon.render(None))
                .map_err(crate::view::fluid_error)?;
            let linked_icon = typo3_backend_utility::record::wrap_click_menu_on_icon(
                &self.utility,
                &icon,
                &table,
                &uid,
                "",
                None,
            )?;
            let linked_title = typo3_backend_utility::record::wrap_click_menu_on_icon(
                &self.utility,
                &htmlspecialchars(&shortened),
                &table,
                &uid,
                "",
                None,
            )?;
            let path = typo3_backend_utility::record::get_record_path(
                &self.utility,
                row.get(&Key::from("pid")).map(to_int).unwrap_or(0),
                &self.utility.page_perms_clause(1),
                0,
            )?;
            rows.extend([
                "<tr>".to_string(),
                "<td class=\"col-icon\">".into(),
                linked_icon,
                "</td>".into(),
                "<td class=\"col-title\">".into(),
                linked_title,
                "<span class=\"text-variant\">".into(),
                format!(" [{}]", to_string(&uid)),
                format!(" {}", htmlspecialchars(&path)),
                "</span>".into(),
                "</td>".into(),
                "</tr>".into(),
            ]);
        }
        let mut html = Vec::new();
        if !rows.is_empty() {
            html.extend([
                "<div class=\"table-fit mt-1\">".to_string(),
                "<table class=\"table\">".into(),
                "<tbody>".into(),
                rows.join("\n"),
                "</tbody>".into(),
                "</table>".into(),
                "</div>".into(),
            ]);
        }
        Ok(NodeResult {
            html: html.join("\n"),
            ..Default::default()
        })
    }

    /// `TableList`.
    pub(in super::super) fn table_list(&self, data: &FormData) -> Result<NodeResult, Error> {
        let config = data.array(&["parameterArray", "fieldConf", "config"]);
        let item_name = data.string(&["parameterArray", "itemFormElName"]);
        let Some(Value::String(allowed)) =
            config.get(&Key::from("allowed")).filter(|v| v.to_bool())
        else {
            return Ok(NodeResult::default());
        };
        let mut tables = Vec::new();
        for table in trim_explode(",", &String::from_utf8_lossy(allowed), true) {
            if table == "*" {
                tables.push("<span>".to_string());
                tables.push(htmlspecialchars(&self.sl(
                    "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.allTables",
                )?));
                tables.push("</span>".into());
                continue;
            }
            let label = self.sl(&self
                .utility
                .schema(&table)
                .map(|schema| schema.title())
                .unwrap_or_default())?;
            let icon = self
                .shell
                .scope
                .backend
                .icon_factory
                .get_icon_for_record(
                    &table,
                    &Array::new(),
                    typo3_fluid_typo3::icon::IconSize::Small,
                )
                .and_then(|icon| icon.render(None))
                .map_err(crate::view::fluid_error)?;
            if config
                .at(&["fieldControl", "elementBrowser", "disabled"])
                .is_some_and(Value::to_bool)
            {
                tables.extend([
                    "<span class=\"tablelist-item-nolink\">".to_string(),
                    icon,
                    htmlspecialchars(&label),
                    "</span>".into(),
                ]);
            } else {
                let mut attributes = vec![
                    ("type".to_string(), "button".to_string()),
                    (
                        "class".into(),
                        "btn btn-default t3js-element-browser".into(),
                    ),
                    (
                        "data-mode".into(),
                        if table == "sys_file" { "file" } else { "db" }.into(),
                    ),
                    ("data-field-reference".into(), item_name.clone()),
                    ("data-use-events".into(), "true".into()),
                    ("data-allowed-types".into(), table.clone()),
                ];
                if let Some(Value::Array(points)) =
                    config.get(&Key::from("elementBrowserEntryPoints"))
                {
                    let point = points
                        .get(&Key::from(table.as_str()))
                        .or_else(|| points.get(&Key::from("_default")))
                        .map(to_string)
                        .unwrap_or_default();
                    if point.starts_with("###") && point.ends_with("###") {
                        return Err(Error::unsupported(
                            "markers of element browser entry points",
                        ));
                    }
                    if !point.is_empty() {
                        attributes.push(("data-entry-point".into(), point));
                    }
                }
                tables.extend([
                    format!("<button {}>", implode_attributes(&attributes)),
                    icon,
                    htmlspecialchars(&label),
                    "</button>".into(),
                ]);
            }
        }
        Ok(NodeResult {
            html: [
                "<div class=\"form-text\">".to_string(),
                tables.join("\n"),
                "</div>".into(),
            ]
            .join("\n"),
            ..Default::default()
        })
    }

    /// `AdminIsSystemMaintainer`.
    pub(in super::super) fn admin_is_system_maintainer(
        &self,
        data: &FormData,
    ) -> Result<NodeResult, Error> {
        if data.table() != "be_users" || data.string(&["fieldName"]) != "admin" {
            return Err(Error::exception(
                "RuntimeException",
                1537273550,
                "The adminIsSystemMaintainer field information can be used for admin field in be_users table only",
            ));
        }
        let uid = data.at(&["vanillaUid"]).map_or(0, to_int);
        let is_maintainer = match self.shell.scope.sys(&["systemMaintainers"]) {
            Some(Value::Array(maintainers)) => maintainers.values().any(|id| to_int(id) == uid),
            _ => false,
        };
        if data.command() == "new" || !is_maintainer {
            return Ok(NodeResult::default());
        }
        let is_admin = data.at(&["databaseRow", "admin"]).map_or(0, to_int) == 1;
        let label = self.sl(&format!(
            "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:formEngine.beUser.admin.information.{}",
            if is_admin {
                "userIsSystemMaintainer"
            } else {
                "userWillBecomeSystemMaintainer"
            }
        ))?;
        Ok(NodeResult {
            html: format!("<strong>{}</strong>", htmlspecialchars(&label)),
            ..Default::default()
        })
    }

    /// `BackendLayoutFromParentPage`.
    pub(in super::super) fn backend_layout_from_parent_page(
        &self,
        data: &FormData,
    ) -> Result<NodeResult, Error> {
        if data.table() != "pages" || data.string(&["fieldName"]) != "backend_layout" {
            return Err(Error::exception(
                "RuntimeException",
                1622109821,
                "The backendLayoutFromParentPage field information can only be used for the backend_layout field of the pages table.",
            ));
        }
        if data.filled(&["parameterArray", "itemFormElValue"]) {
            return Ok(NodeResult::default());
        }
        let mut information = String::new();
        if data.command() == "new" {
            for page in data.array(&["rootline"]).values() {
                let Value::Array(page) = page else { continue };
                if crate::form_engine::filled(page, "backend_layout_next_level")
                    && crate::form_engine::filled(page, "uid")
                {
                    let value = string_of(page, "backend_layout_next_level");
                    let mut label = None;
                    for item in data
                        .array(&["parameterArray", "fieldConf", "config", "items"])
                        .values()
                    {
                        if let Value::Array(item) = item
                            && matches!(item.get(&Key::from("value")), Some(Value::String(s)) if *s == value.clone().into_bytes())
                            && crate::form_engine::filled(item, "label")
                        {
                            label = Some(string_of(item, "label"));
                            break;
                        }
                    }
                    let label = match label {
                        Some(label) => label,
                        None => {
                            let no_matching = self.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.noMatchingValue")?;
                            format!(
                                "[ {} ]",
                                crate::form_engine::sprintf(
                                    &no_matching,
                                    &[Value::from(value.as_str())]
                                )
                            )
                        }
                    };
                    let template = self.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:formEngine.pages.backendLayout.information.inheritFromParentPage")?;
                    information = crate::form_engine::sprintf(&template, &[Value::from(label)]);
                    break;
                }
            }
        } else {
            let page = data
                .at(&["databaseRow", "uid"])
                .filter(|v| !v.is_null())
                .or_else(|| data.at(&["effectivePid"]))
                .map(to_int)
                .unwrap_or(0);
            let cache = crate::page_layout::backend_layout::BackendLayoutCache::default();
            let layout = crate::page_layout::backend_layout::backend_layout_for_page(
                self.shell, &cache, page,
            )?;
            let template = self.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:formEngine.pages.backendLayout.information.inheritedFromParentPage")?;
            information =
                crate::form_engine::sprintf(&template, &[Value::from(self.sl(&layout.title)?)]);
        }
        let mut result = NodeResult::default();
        if !information.is_empty() {
            result.html = format!(
                "<p class=\"text-variant\">{}</p>",
                htmlspecialchars(&information)
            );
        }
        Ok(result)
    }

    /// `NoSelectableItemsAvailable`.
    pub(in super::super) fn no_selectable_items_available(
        &self,
        _data: &FormData,
    ) -> Result<NodeResult, Error> {
        Err(Error::unsupported(
            "the field information noSelectableItemsAvailable",
        ))
    }
}

/// `htmlspecialchars($text, ENT_COMPAT, 'UTF-8', false)`.
fn htmlspecialchars_compat(text: &str) -> String {
    String::from_utf8_lossy(&typo3_php::string::htmlspecialchars(
        text.as_bytes(),
        2,
        b"UTF-8",
        false,
        &mut typo3_php::Warnings(&mut Vec::new()),
    ))
    .into_owned()
}
