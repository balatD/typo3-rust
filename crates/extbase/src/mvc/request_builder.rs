//! `Mvc\Web\RequestBuilder` with `RequestBuilderDefaultValues`: which controller and action a
//! request calls. Only the actions registered for the plugin or module can be called.

use indexmap::IndexMap;
use typo3_php::array::ArrayPath;
use typo3_php::standard::array_replace_recursive;
use typo3_php::{Array, Key, Value, php};

use super::extension_service::plugin_namespace;
use super::{BackendModule, Request};
use crate::configuration::{ConfigurationType, array_at};
use crate::reflection::value_name;
use crate::{Error, Extbase, Result};

const EXCEPTION: &str = "TYPO3\\CMS\\Extbase\\Mvc\\Exception";
const CONFIGURE_PLUGIN: &str = "TYPO3\\CMS\\Extbase\\Utility\\ExtensionUtility::configurePlugin()";
pub(super) const PAGE_NOT_FOUND: &str = "TYPO3\\CMS\\Core\\Error\\Http\\PageNotFoundException";

/// `RequestBuilderDefaultValues`.
struct DefaultValues {
    extension_name: String,
    plugin_name: String,
    default_format: String,
    /// The controllers of the plugin by class name.
    controllers: IndexMap<String, Controller>,
}

struct Controller {
    alias: String,
    actions: Array,
}

fn non_empty_string(array: &Array, name: &str) -> Option<String> {
    match array.get(&name.into()) {
        Some(Value::String(value)) if !value.is_empty() => {
            Some(String::from_utf8_lossy(value).into_owned())
        }
        _ => None,
    }
}

impl DefaultValues {
    /// `fromConfiguration()`.
    fn new(configuration: &Array) -> Result<Self> {
        let error = |code, message: String| Err(Error::new(EXCEPTION, code, message));
        let Some(extension_name) = non_empty_string(configuration, "extensionName") else {
            return error(
                1289843275,
                "\"extensionName\" is not properly configured. Request can't be dispatched!".into(),
            );
        };
        let Some(plugin_name) = non_empty_string(configuration, "pluginName") else {
            return error(
                1289843277,
                "\"pluginName\" is not properly configured. Request can't be dispatched!".into(),
            );
        };
        let configured = array_at(configuration, &["controllerConfiguration"]);
        if configured.is_empty() {
            return error(
                1316104317,
                format!(
                    "The default controller for extension \"{extension_name}\" and plugin \"{plugin_name}\" can not be determined. Please check for {CONFIGURE_PLUGIN} in your ext_localconf.php."
                ),
            );
        }
        let mut controllers = IndexMap::new();
        for (key, controller) in configured.iter() {
            let (Key::String(key), Value::Array(controller)) = (key, controller) else {
                continue;
            };
            let actions = array_at(controller, &["actions"]);
            let class = non_empty_string(controller, "className");
            let alias = non_empty_string(controller, "alias");
            if let (Some(class), Some(alias)) = (class, alias)
                && !key.is_empty()
                && !actions.is_empty()
            {
                controllers.insert(class, Controller { alias, actions });
            }
        }
        if controllers.is_empty() {
            return Err(Error::new(
                "LogicException",
                1679051921,
                "Either $defaultControllerClassName or $defaultControllerAlias are unexpectedly null",
            ));
        }
        Ok(Self {
            extension_name,
            plugin_name,
            default_format: non_empty_string(configuration, "format")
                .unwrap_or_else(|| "html".into()),
            controllers,
        })
    }

    /// The first controller.
    fn default_class(&self) -> &str {
        self.controllers.keys().next().map_or("", String::as_str)
    }
}

/// `build()`; the module for a backend request.
pub(super) fn build(extbase: &Extbase, module: Option<&BackendModule>) -> Result<Request> {
    let mut framework = extbase.configuration_manager().get_configuration(
        ConfigurationType::Framework,
        None,
        None,
    )?;
    let mut fallback = Array::new();
    if let Some(module) = module {
        framework = array_replace_recursive(
            &framework,
            &[("controllerConfiguration", module.controller_actions.clone())]
                .into_iter()
                .collect(),
        );
        if let Some(action) = &module.action {
            fallback.insert("controller", module.controller.clone());
            fallback.insert("action", action.as_str());
        }
    }
    let defaults = DefaultValues::new(&framework)?;
    let namespace = plugin_namespace(
        extbase,
        Some(&defaults.extension_name),
        Some(&defaults.plugin_name),
    )?;
    let (parameters, uploaded_files) = parameters(extbase, module, &namespace, fallback)?;

    let class = resolve_controller(&defaults, &framework, &parameters)?;
    let action_name = resolve_action(&defaults, &framework, &class, &parameters)?;
    let mut request = Request {
        plugin_name: defaults.plugin_name.clone(),
        extension_name: defaults.extension_name.clone(),
        controller_aliases: defaults
            .controllers
            .iter()
            .map(|(class, controller)| (controller.alias.clone(), class.clone()))
            .collect(),
        action_name,
        uploaded_files,
        format: match non_empty_string(&parameters, "format") {
            Some(format) => format.chars().filter(char::is_ascii_alphanumeric).collect(),
            None => defaults.default_format.clone(),
        },
        ..Request::default()
    };
    if let Some(controller) = defaults.controllers.get(&class) {
        request.set_controller_name(&controller.alias);
    }
    for (name, value) in parameters.iter() {
        request.set_argument(name, value.clone())?;
    }
    Ok(request)
}

/// The parameters of the plugin: those of the URL, replaced by those of the body and the
/// uploaded files, which come separately as well.
fn parameters(
    extbase: &Extbase,
    module: Option<&BackendModule>,
    namespace: &str,
    fallback: Array,
) -> Result<(Array, Array)> {
    let services = extbase.services();
    let (view_request, http) = (services.request(), services.http()?);
    let part = |all: &Array| match module {
        Some(_) => all.clone(),
        None => array_at(all, &[namespace]),
    };
    let mut parameters = part(if view_request.is_frontend() {
        &http.page_arguments
    } else {
        &view_request.query_params
    });
    if !fallback.is_empty() {
        parameters = array_replace_recursive(&fallback, &parameters);
    }
    if http.method == "POST" {
        let body = view_request.parsed_body.as_ref().map(part);
        parameters = array_replace_recursive(&parameters, &body.unwrap_or_default());
    }
    let files = match module {
        Some(_) => http.uploaded_files,
        None => match http.uploaded_files.get(&namespace.into()) {
            Some(Value::Array(files)) => files.clone(),
            None => Array::new(),
            Some(_) => {
                return Err(Error::new(
                    format!("{EXCEPTION}\\InvalidArgumentNameException"),
                    1722542546,
                    "Using only the plugin namespace as argument name is not allowed for uploaded files. Please use plugin_namespace[argument_name] instead.",
                ));
            }
        },
    };
    Ok((array_replace_recursive(&parameters, &files), files))
}

fn mvc_option(framework: &Array, name: &str) -> bool {
    framework.at(&["mvc", name]).is_some_and(Value::to_bool)
}

fn page_not_found<T>(code: i64) -> Result<T> {
    Err(Error::new(
        PAGE_NOT_FOUND,
        code,
        "The requested resource was not found",
    ))
}

/// A parameter that is set and not an empty string.
fn parameter<'a>(parameters: &'a Array, name: &str) -> Option<&'a Value> {
    parameters
        .get(&name.into())
        .filter(|value| !value.is_null() && value.as_str() != Some(""))
}

fn string(value: &Value) -> String {
    match value {
        Value::Array(_) => "Array".into(),
        value => crate::configuration::text(Some(value)),
    }
}

/// `resolveControllerClassName()`.
fn resolve_controller(
    defaults: &DefaultValues,
    framework: &Array,
    parameters: &Array,
) -> Result<String> {
    let default = || Ok(defaults.default_class().to_owned());
    let Some(requested) = parameter(parameters, "controller") else {
        return default();
    };
    let Value::String(_) = requested else {
        return Err(Error::new(
            typo3_php::Error::TYPE_ERROR,
            0,
            format!(
                "TYPO3\\CMS\\Extbase\\Mvc\\Web\\RequestBuilderDefaultValues::getControllerClassNameForAlias(): Argument #1 ($controllerAlias) must be of type string, {} given",
                value_name(requested)
            ),
        ));
    };
    let alias = string(requested);
    // A later controller with the same alias replaces an earlier one.
    let found = defaults
        .controllers
        .iter()
        .rfind(|(_, controller)| controller.alias == alias);
    if let Some((class, _)) = found {
        return Ok(class
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '\\')
            .collect());
    }
    if mvc_option(
        framework,
        "throwPageNotFoundExceptionIfActionCantBeResolved",
    ) {
        return page_not_found(1313857897);
    }
    if mvc_option(framework, "callDefaultActionIfActionCantBeResolved") {
        return default();
    }
    Err(Error::new(
        format!("{EXCEPTION}\\InvalidControllerNameException"),
        1313855173,
        format!(
            "The controller \"{alias}\" is not allowed by plugin \"{}\". Please check for {CONFIGURE_PLUGIN} in your ext_localconf.php.",
            defaults.plugin_name
        ),
    ))
}

/// `resolveActionName()`.
fn resolve_action(
    defaults: &DefaultValues,
    framework: &Array,
    class: &str,
    parameters: &Array,
) -> Result<String> {
    let actions = defaults.controllers.get(class).map(|c| &c.actions);
    let default = |code| {
        let action = actions
            .and_then(|actions| actions.get(&Key::Int(0)))
            .filter(|action| !action.is_null())
            .map(string);
        match action {
            Some(action) if action.is_empty() => Err(Error::new(
                EXCEPTION,
                code,
                format!(
                    "The default action can not be determined for controller \"{class}\". Please check {CONFIGURE_PLUGIN} in your ext_localconf.php."
                ),
            )),
            Some(action) => Ok(action),
            None => Err(Error::new(
                typo3_php::Error::TYPE_ERROR,
                0,
                "TYPO3\\CMS\\Extbase\\Mvc\\Web\\RequestBuilder::resolveActionName(): Return value must be of type string, null returned",
            )),
        }
    };
    let Some(requested) = parameter(parameters, "action") else {
        return default(1295479651);
    };
    let mut warnings = Vec::new();
    let is_allowed = actions.is_some_and(|actions| {
        actions.values().any(|action| {
            typo3_php::compare::equals(requested, action, &mut typo3_php::Warnings(&mut warnings))
        })
    });
    if is_allowed {
        let name = php::to_string(requested, &mut typo3_php::Warnings(&mut warnings))?;
        return Ok(name
            .into_iter()
            .filter(u8::is_ascii_alphanumeric)
            .map(char::from)
            .collect());
    }
    if mvc_option(
        framework,
        "throwPageNotFoundExceptionIfActionCantBeResolved",
    ) {
        return page_not_found(1313857898);
    }
    if mvc_option(framework, "callDefaultActionIfActionCantBeResolved") {
        return default(1679048627);
    }
    Err(Error::new(
        format!("{EXCEPTION}\\InvalidActionNameException"),
        1313855175,
        format!(
            "The action \"{}\" (controller \"{class}\") is not allowed by this plugin / module. Please check {CONFIGURE_PLUGIN} in your ext_localconf.php / array key \"controllerActions\" defined in your Configuration/Backend/Modules.php.",
            string(requested)
        ),
    ))
}
