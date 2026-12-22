//! `Service\ExtensionService`: namespaces, target pages and default actions of plugins.

use typo3_database::{QueryBuilder, Restrictions, Visibility};
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

use crate::configuration::{ConfigurationType, array_at, text};
use crate::{Error, Extbase, Result};

/// `ExtensionUtility::resolveControllerAliasFromControllerClassName()`: the name behind the
/// last namespace part ending with "Controller".
pub fn controller_alias(class: &str) -> &str {
    let Some(name) = class.strip_suffix("Controller") else {
        return "";
    };
    match name.rfind("Controller\\") {
        Some(position) => &name[position + "Controller\\".len()..],
        None => name.rsplit('\\').next().unwrap_or_default(),
    }
}

fn framework(extbase: &Extbase, extension: Option<&str>, plugin: Option<&str>) -> Result<Array> {
    extbase.configuration_manager().get_configuration(
        ConfigurationType::Framework,
        extension,
        plugin,
    )
}

fn exception(code: i64, message: String) -> Error {
    Error::new("TYPO3\\CMS\\Extbase\\Exception", code, message)
}

fn signature(extension: Option<&str>, plugin: Option<&str>) -> String {
    format!(
        "{}_{}",
        extension.unwrap_or_default(),
        plugin.unwrap_or_default()
    )
    .to_ascii_lowercase()
}

/// The controllers of a registered plugin.
fn registered_controllers(extbase: &Extbase, extension: &str, plugin: &str) -> Array {
    array_at(
        &extbase.services().configuration_variables(),
        &[
            "EXTCONF",
            "extbase",
            "extensions",
            extension,
            "plugins",
            plugin,
            "controllers",
        ],
    )
}

/// `array_column($controllers, 'actions', 'alias')`.
fn actions_by_alias(controllers: &Array) -> Vec<(String, Array)> {
    let mut actions: Vec<(String, Array)> = Vec::new();
    for controller in controllers.values() {
        let Value::Array(controller) = controller else {
            continue;
        };
        let alias = text(controller.at(&["alias"]));
        let list = array_at(controller, &["actions"]);
        match actions.iter_mut().find(|(known, _)| *known == alias) {
            Some(known) => known.1 = list,
            None => actions.push((alias, list)),
        }
    }
    actions
}

fn has_action(actions: &Array, action: Option<&str>) -> bool {
    action.is_some() && actions.values().any(|a| a.as_str() == action)
}

/// `getPluginNamespace()`.
pub fn plugin_namespace(
    extbase: &Extbase,
    extension: Option<&str>,
    plugin: Option<&str>,
) -> Result<String> {
    let configured = text(framework(extbase, extension, plugin)?.at(&["view", "pluginNamespace"]));
    if typo3_fluid_typo3::php::php_empty(&configured) {
        return Ok(format!("tx_{}", signature(extension, plugin)));
    }
    Ok(configured)
}

/// `getPluginNameByAction()`: the plugin that handles an action, the current one if it does.
pub fn plugin_name_by_action(
    extbase: &Extbase,
    extension: &str,
    controller: &str,
    action: Option<&str>,
) -> Result<Option<String>> {
    if action.is_some() {
        let current = framework(extbase, None, None)?;
        if let Some(Value::String(plugin)) = current.at(&["pluginName"])
            && !extension.is_empty()
            && current.at(&["extensionName"]).and_then(Value::as_str) == Some(extension)
            && actions_by_alias(&array_at(&current, &["controllerConfiguration"]))
                .iter()
                .any(|(alias, actions)| alias == controller && has_action(actions, action))
        {
            return Ok(Some(String::from_utf8_lossy(plugin).into_owned()));
        }
    }
    let plugins = array_at(
        &extbase.services().configuration_variables(),
        &["EXTCONF", "extbase", "extensions", extension, "plugins"],
    );
    let mut names = Vec::new();
    for (name, plugin) in plugins.iter() {
        let Value::Array(plugin) = plugin else {
            continue;
        };
        for (alias, actions) in actions_by_alias(&array_at(plugin, &["controllers"])) {
            if alias.eq_ignore_ascii_case(controller) && has_action(&actions, action) {
                names.push(text(Some(&name.to_value())));
            }
        }
    }
    if names.len() > 1 {
        return Err(exception(
            1280825466,
            format!(
                "There is more than one plugin that can handle this request (Extension: \"{extension}\", Controller: \"{controller}\", action: \"{}\"). Please specify \"pluginName\" argument",
                action.unwrap_or_default()
            ),
        ));
    }
    Ok(names.pop())
}

/// `getTargetPidByPlugin()`: the page of `view.defaultPid`; "auto" looks for the plugin's
/// content element.
pub fn target_pid_by_plugin(
    extbase: &Extbase,
    extension: &str,
    plugin: &str,
) -> Result<Option<i64>> {
    let configuration = framework(extbase, Some(extension), Some(plugin))?;
    let Some(pid) = configuration
        .at(&["view", "defaultPid"])
        .filter(|pid| pid.to_bool())
    else {
        return Ok(None);
    };
    if pid.as_str() != Some("auto") {
        return Ok(Some(typo3_fluid_typo3::php::to_int(pid)));
    }
    let signature = signature(Some(extension), Some(plugin));
    let services = extbase.services();
    let (connection, tca, context) = (services.connection(), services.tca(), services.context());
    let restrictions = Restrictions::frontend_container(
        services.globals().sim_access_time,
        context.workspace.id,
        context.frontend_user.group_ids.clone(),
        Visibility {
            include_hidden_pages: context.visibility.include_hidden_pages,
            include_hidden_content: context.visibility.include_hidden_content,
            include_scheduled_records: context.visibility.include_scheduled_records,
        },
    );
    let mut query = QueryBuilder::new(&connection, &tca, restrictions);
    let content_type = query.create_named_parameter(signature.as_str());
    let language = query.create_named_parameter(context.language.id);
    let (content_type, language) = (
        query.expr().eq("CType", &content_type),
        query.expr().eq("sys_language_uid", &language),
    );
    query
        .select(&["pid"])
        .from("tt_content", None)
        .and_where(content_type)
        .and_where(language)
        .set_max_results(2);
    let pages = query
        .fetch_all()
        .map_err(|error| Error::new("Doctrine\\DBAL\\Exception", 0, error.message))?;
    if pages.len() > 1 {
        return Err(exception(
            1280773643,
            format!(
                "There is more than one \"{signature}\" plugin in the current page tree. Please remove one plugin or set the TypoScript configuration \"plugin.tx_{signature}.view.defaultPid\" to a fixed page id"
            ),
        ));
    }
    Ok(pages.first().and_then(|page| match page.get("pid") {
        Some(typo3_database::Value::Int(pid)) => Some(*pid),
        _ => None,
    }))
}

/// `getDefaultControllerNameByPlugin()`.
pub fn default_controller_name(extbase: &Extbase, extension: &str, plugin: &str) -> Option<String> {
    let controllers = registered_controllers(extbase, extension, plugin);
    let first = controllers
        .values()
        .find_map(|controller| match controller {
            Value::Array(controller) => controller.at(&["alias"]).cloned(),
            _ => None,
        });
    Some(text(first.as_ref())).filter(|name| !name.is_empty())
}

/// `getDefaultActionNameByPluginAndController()`.
pub fn default_action_name(
    extbase: &Extbase,
    extension: &str,
    plugin: &str,
    controller: &str,
) -> Option<String> {
    actions_by_alias(&registered_controllers(extbase, extension, plugin))
        .into_iter()
        .find(|(alias, _)| alias == controller)
        .map(|(_, actions)| text(actions.get(&0.into())))
        .filter(|name| !name.is_empty())
}

/// `getTargetPageTypeByFormat()`.
pub fn target_page_type(extbase: &Extbase, extension: &str, format: &str) -> Result<i64> {
    Ok(framework(extbase, Some(extension), None)?
        .at(&["view", "formatToPageTypeMapping", format])
        .map_or(0, typo3_fluid_typo3::php::to_int))
}
