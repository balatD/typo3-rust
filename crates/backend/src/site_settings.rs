//! `SiteSettingsController` of `typo3/cms-backend`: the editor of the settings of a site, saving
//! them to its `settings.yaml` and their YAML for the clipboard, with `SiteSettingsService`.

use indexmap::IndexMap;
use typo3_fluid_typo3::icon::IconSize;
use typo3_fluid_typo3::messaging::Severity;
use typo3_frontend::Response;
use typo3_php::{Array, Key, Object, Value};
use typo3_site::settings::{
    Category, SettingDefinition, SettingsDiff, SettingsType, settings_from_form_data,
};
use typo3_site::value::identical;
use typo3_site::{Site, SiteSettings};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::form_engine::{list, sprintf, string_of};
use crate::php::to_string;
use crate::routing::{site_to_php, site_value_to_php};
use crate::shell::Shell;
use crate::simple_data_handler::sanitize_local_url;
use crate::site_configuration::{
    CORE, MODULE, link_button, page_record, save_button, set_breadcrumb, site_uri, view_mode_items,
};
use crate::site_configuration_save::{enqueue, site_array, write_log};
use crate::site_writer::{site_error, write_failure, write_settings};
use crate::template::{Button, DropDownButton, InputButton, ModuleTemplate};

const LABELS: &str = "LLL:EXT:backend/Resources/Private/Language/locallang_sitesettings.xlf:";
const EDITOR_LABELS: &str =
    "LLL:EXT:backend/Resources/Private/Language/locallang_settingseditor.xlf:settingseditor.";
const TOKEN_ACTION: &str = "saveSettings";

/// A `stdClass`, an object in JSON even when it is empty.
struct StdClass(Array);

impl Object for StdClass {
    fn class_name(&self) -> &str {
        "stdClass"
    }

    fn property(&self, name: &str) -> Option<Value> {
        self.0.get(&Key::from(name)).cloned()
    }

    fn properties(&self) -> Array {
        self.0.clone()
    }
}

fn std_class(properties: Array) -> Value {
    Value::Object(std::rc::Rc::new(StdClass(properties)))
}

/// `SiteSettingsFactory::createSettings()`; without the site the settings of its sets.
fn create_settings(
    shell: &Shell<'_, '_>,
    site: &Site,
    with_local: bool,
) -> Result<SiteSettings, Error> {
    let scope = shell.scope;
    let inline = site
        .raw_configuration
        .get("settings")
        .and_then(typo3_site::Value::as_array)
        .cloned()
        .unwrap_or_default();
    scope
        .instance
        .with_site_configuration(scope.globals.exec_time, |configuration, _| {
            let identifier = with_local.then_some(site.identifier.as_str());
            configuration.create_settings(&site.sets, identifier, &inline)
        })
        .map_err(site_error)
}

/// `SiteSettingsService::getLocalSettings()`: the settings that differ from those of the sets.
pub(crate) fn local_settings(shell: &Shell<'_, '_>, site: &Site) -> Result<Array, Error> {
    let settings = create_settings(shell, site, true)?;
    let defaults = create_settings(shell, site, false)?;
    let local = settings
        .map()
        .iter()
        .filter(|(key, value)| {
            let default = defaults.get(&key.to_php_string());
            !default.is_some_and(|default| identical(default, value))
        })
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    Ok(site_to_php(&local))
}

/// The categories of the sets of a site with the definitions and values of their settings;
/// `rendered` adds the values as text.
pub(crate) fn categories(
    shell: &Shell<'_, '_>,
    site: &Site,
    rendered: bool,
) -> Result<Array, Error> {
    let settings = create_settings(shell, site, true)?;
    let defaults = create_settings(shell, site, false)?;
    let categories = shell
        .scope
        .instance
        .set_registry
        .categories(&site.sets)
        .map_err(site_error)?;
    let editor = Editor {
        shell,
        settings,
        defaults,
        rendered,
    };
    editor.categories(&categories)
}

struct Editor<'h, 's, 'a> {
    shell: &'h Shell<'s, 'a>,
    settings: SiteSettings,
    defaults: SiteSettings,
    rendered: bool,
}

impl Editor<'_, '_, '_> {
    fn description(&self, description: Option<&str>) -> Result<Value, Error> {
        description.map_or(Ok(Value::Null), |text| Ok(self.shell.sl(text)?.into()))
    }

    fn categories(&self, categories: &[Category<'_>]) -> Result<Array, Error> {
        categories
            .iter()
            .map(|category| {
                let settings = category
                    .settings
                    .iter()
                    .map(|definition| self.setting(definition))
                    .collect::<Result<Vec<_>, _>>()?;
                let mut entry = Array::new();
                entry.insert("key", category.key.as_str());
                entry.insert("label", self.shell.sl(&category.label)?);
                entry.insert(
                    "description",
                    self.description(category.description.as_deref())?,
                );
                entry.insert(
                    "icon",
                    category.icon.as_deref().map_or(Value::Null, Value::from),
                );
                entry.insert("settings", list(settings));
                entry.insert("categories", self.categories(&category.categories)?);
                Ok(Value::Array(entry))
            })
            .collect()
    }

    /// `EditableSetting`.
    fn setting(&self, definition: &SettingDefinition) -> Result<Array, Error> {
        let value = |settings: &SiteSettings| {
            settings
                .get(&definition.key)
                .map_or(Value::Null, site_value_to_php)
        };
        let settings_type = SettingsType::get(&definition.r#type)
            .ok_or_else(|| Error::unsupported(format!("the setting type {}", definition.r#type)))?;
        let current = value(&self.settings);
        let rendered = match &current {
            Value::Array(values) => values
                .values()
                .map(to_string)
                .collect::<Vec<_>>()
                .join(", "),
            value => to_string(value),
        };
        let mut entry = Array::new();
        entry.insert("definition", self.definition(definition)?);
        entry.insert("value", current);
        entry.insert("systemDefault", value(&self.defaults));
        entry.insert("typeImplementation", settings_type.java_script_module());
        if self.rendered {
            entry.insert("renderedValue", rendered);
        }
        Ok(entry)
    }

    /// `SettingDefinition` with the labels in the language of the user.
    fn definition(&self, definition: &SettingDefinition) -> Result<Array, Error> {
        let enumeration = definition
            .r#enum
            .iter()
            .map(|(key, label)| {
                Ok((
                    Key::from(key.to_php_string().as_str()),
                    Value::from(self.shell.sl(&label.to_php_string())?),
                ))
            })
            .collect::<Result<Array, Error>>()?;
        let mut entry = Array::new();
        entry.insert("key", definition.key.as_str());
        entry.insert("type", definition.r#type.as_str());
        entry.insert("default", site_value_to_php(&definition.default));
        entry.insert("label", self.shell.sl(&definition.label)?);
        entry.insert(
            "description",
            self.description(definition.description.as_deref())?,
        );
        entry.insert("readonly", definition.readonly);
        entry.insert("enum", std_class(enumeration));
        entry.insert(
            "category",
            definition
                .category
                .as_deref()
                .map_or(Value::Null, Value::from),
        );
        entry.insert("tags", site_to_php(&definition.tags));
        entry.insert("options", std_class(site_to_php(&definition.options)));
        Ok(entry)
    }
}

/// The site of the `site` parameter.
fn requested_site<'i>(
    scope: &Scope<'i>,
    request: &BackendRequest,
    code: i64,
) -> Result<&'i Site, Error> {
    let identifier = request
        .query
        .get(&Key::from("site"))
        .filter(|site| !site.is_null())
        .ok_or_else(|| {
            Error::exception(
                "RuntimeException",
                code,
                "Site identifier to edit must be set",
            )
        })?;
    scope
        .instance
        .sites()
        .by_identifier(&to_string(identifier))
        .map_err(site_error)
}

/// A local return URL, `None` without one.
fn local_url(shell: &Shell<'_, '_>, parameters: &Array) -> Option<String> {
    let url = sanitize_local_url(
        &string_of(parameters, "returnUrl"),
        shell.request,
        &shell.scope.instance.environment,
    );
    (!url.is_empty() && url != "0").then_some(url)
}

/// `editAction()`.
pub(crate) fn edit_action(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let mode = match crate::modules::module_data_of(request).get(&Key::from("settingsMode")) {
        Some(mode) if to_string(mode) == "advanced" => "advanced",
        _ => "basic",
    };
    let site = requested_site(scope, request, 1713394528)?;
    let identifier = site.identifier.as_str();
    let return_url = local_url(&shell, &request.query);
    let mut view = ModuleTemplate::new(&shell, MODULE)?;
    let categories = categories(&shell, site, false)?;
    let page = page_record(&shell, site.root_page_id)?;
    let step = crate::modules::node(
        "site-settings-step",
        &shell.sl("backend.modules.site_settings:title")?,
        "actions-cog",
        None,
        None,
        false,
    );
    set_breadcrumb(&mut view, page.as_ref(), Some(identifier), Some(step))?;
    let close_url = match &return_url {
        Some(url) => url.clone(),
        None => shell.uri(MODULE, &Array::new())?,
    };
    let close = link_button(
        &view,
        &format!("{CORE}labels.close"),
        "actions-close",
        close_url,
    )?;
    view.doc_header.add_button(Button::Link(close), "left", 1);
    let save = InputButton {
        name: "CMD".into(),
        value: "save".into(),
        disabled: categories.is_empty(),
        ..save_button(&view, "sitesettings_form")?
    };
    view.doc_header.add_button(Button::Input(save), "left", 2);
    let mode_uri = |mode: &str| {
        let parameters: Array = [("site", identifier), ("settingsMode", mode)]
            .into_iter()
            .collect();
        shell.uri("site_configuration.editSettings", &parameters)
    };
    let items = view_mode_items(
        &view,
        [
            (
                &format!("{EDITOR_LABELS}mode.basic"),
                "actions-window",
                mode_uri("basic")?,
                mode == "basic",
            ),
            (
                &format!("{EDITOR_LABELS}mode.advanced"),
                "actions-window-cog",
                mode_uri("advanced")?,
                mode == "advanced",
            ),
        ],
    )?;
    let button = DropDownButton {
        label: shell.sl(&format!("{CORE}labels.view"))?,
        show_label_text: true,
        items,
        ..Default::default()
    };
    view.doc_header
        .add_button(Button::DropDown(button), "right", 2);
    let settings_uri = site_uri(&shell, "editSettings", identifier, None)?;
    let configuration = link_button(
        &view,
        &format!("{LABELS}edit.editSiteConfiguration"),
        "actions-open",
        site_uri(&shell, "edit", identifier, Some(&settings_uri))?,
    )?;
    view.doc_header
        .add_button(Button::Link(configuration), "left", 3);
    if !categories.is_empty() && mode == "advanced" {
        let export = InputButton {
            name: "CMD".into(),
            value: "export".into(),
            title: shell.sl(&format!("{LABELS}edit.yamlExport"))?,
            form: "sitesettings_form".into(),
            show_label_text: true,
            ..Default::default()
        }
        .with_icon(view.icon("actions-database-export", IconSize::Small)?);
        view.doc_header
            .add_button(Button::Input(export), "right", 1);
    }
    let arguments: Array = [("site", identifier)].into_iter().collect();
    view.set_shortcut_context(
        "site_configuration.editSettings",
        &sprintf(
            &shell.sl(&format!("{LABELS}labels.edit"))?,
            &[Value::from(identifier)],
        ),
        &arguments,
    )?;
    view.layout = "normal";
    view.shared_icons = true;
    let form_token = typo3_authentication::form_protection::generate_token(
        &scope.auth(),
        scope.user.borrow_mut().as_mut(),
        MODULE,
        TOKEN_ACTION,
    )?;
    let mut mode_variables = Array::new();
    mode_variables.insert("value", mode);
    let variables: Array = [
        (
            "site",
            Value::Array(crate::form_engine::data::site::site_variables(site)),
        ),
        ("siteTitle", Value::from(site_title(site, page.as_ref()))),
        ("rootPageId", Value::Int(site.root_page_id)),
        (
            "actionUrl",
            Value::from(site_uri(
                &shell,
                "saveSettings",
                identifier,
                return_url.as_deref(),
            )?),
        ),
        ("returnUrl", return_url.map_or(Value::Null, Value::from)),
        (
            "dumpUrl",
            Value::from(site_uri(&shell, "dumpSettings", identifier, None)?),
        ),
        ("categories", Value::Array(categories)),
        ("mode", Value::Array(mode_variables)),
        ("formToken", Value::from(form_token)),
    ]
    .into_iter()
    .collect();
    view.render_response(Some("SiteSettings/Edit"), None, variables)
}

/// `getSiteTitle()`.
fn site_title(site: &Site, page: Option<&Array>) -> String {
    let title = site
        .configuration
        .get("websiteTitle")
        .map(typo3_site::Value::to_php_string)
        .unwrap_or_default();
    if !title.is_empty() {
        return title;
    }
    page.map(|page| string_of(page, "title"))
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| "(unknown)".to_string())
}

/// `computeSettingsDiff()` of the settings of the request.
fn settings_diff(
    shell: &Shell<'_, '_>,
    site: &Site,
    body: &Array,
    minify: bool,
) -> Result<SettingsDiff, Error> {
    let scope = shell.scope;
    let mut definitions: IndexMap<typo3_site::Key, &SettingDefinition> = IndexMap::new();
    for set in scope.instance.set_registry.get_sets(&site.sets) {
        for definition in &set.settings_definitions {
            definitions.insert(definition.key.as_str().into(), definition);
        }
    }
    let sent = crate::form_engine::array_of(body, "settings");
    let target = settings_from_form_data(&site_array(&sent), &definitions).map_err(site_error)?;
    let defaults = minify
        .then(|| create_settings(shell, site, false))
        .transpose()?;
    let local = scope
        .instance
        .with_site_configuration(scope.globals.exec_time, |configuration, _| {
            configuration.local_settings(&site.identifier)
        })
        .map_err(site_error)?
        .or_else(|| {
            site.raw_configuration
                .get("settings")
                .and_then(typo3_site::Value::as_array)
                .cloned()
        })
        .unwrap_or_default();
    Ok(SettingsDiff::create(&local, &target, defaults.as_ref()))
}

/// `saveAction()`.
pub(crate) fn save_action(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let site = requested_site(scope, request, 1713394529)?;
    let identifier = site.identifier.as_str();
    let body = request.body.clone().unwrap_or_default();
    let token = string_of(&body, "formToken");
    if !crate::authentication::validate_token(scope, request, &token, MODULE, TOKEN_ACTION)? {
        let uri = site_uri(&shell, "editSettings", identifier, None)?;
        return Ok(Response::new(400).with_header("Location", &uri));
    }
    let return_url = local_url(&shell, &body);
    let overview_url = shell.uri(MODULE, &Array::new())?;
    let close_url = return_url.clone().unwrap_or(overview_url);
    let command = string_of(&body, "CMD");
    if !["save", "saveclose"].contains(&command.as_str()) {
        return Ok(Response::redirect(&close_url, 302, &[]));
    }
    let edit_url = site_uri(&shell, "editSettings", identifier, return_url.as_deref())?;
    let diff = settings_diff(&shell, site, &body, true)?;
    if let Some(message) = write_failure(write_settings(&shell, identifier, &diff.settings))? {
        write_log(
            &shell,
            1,
            2,
            "Failed to write site settings for '%s': %s",
            &[identifier, &message],
        )?;
        let label = shell.sl(&format!("{LABELS}save.error.writeSettings"))?;
        enqueue(
            &shell,
            sprintf(&label, &[Value::from(identifier)]),
            String::new(),
            Severity::Error,
        )?;
        return Ok(Response::redirect(&edit_url, 302, &[]));
    }
    if !diff.changes.is_empty() || !diff.deletions.is_empty() {
        write_log(
            &shell,
            1,
            0,
            "Site settings changed for '%s': %s",
            &[identifier, &diff.to_json()],
        )?;
        let message = shell.sl(&format!("{LABELS}save.message.updated"))?;
        enqueue(&shell, message, String::new(), Severity::Ok)?;
    }
    let url = if command == "saveclose" {
        close_url
    } else {
        edit_url
    };
    Ok(Response::redirect(&url, 302, &[]))
}

/// `dumpAction()`: the settings as YAML, all that differ from the defaults or a single one.
pub(crate) fn dump_action(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let site = requested_site(scope, request, 1724772561)?;
    let body = request.body.clone().unwrap_or_default();
    let single = string_of(&body, "specificSetting");
    let mut settings = settings_diff(&shell, site, &body, single.is_empty())?.settings;
    if !single.is_empty()
        && let Some(value) = settings
            .get(single.as_str())
            .filter(|value| !value.is_null())
            .cloned()
    {
        settings = [(single.as_str().into(), value)].into_iter().collect();
    }
    let yaml = typo3_site::yaml_dump::dump(&typo3_site::Value::Array(settings), true);
    let json: Array = [("yaml", yaml)].into_iter().collect();
    Ok(crate::tree::json_response(&Value::Array(json)))
}
