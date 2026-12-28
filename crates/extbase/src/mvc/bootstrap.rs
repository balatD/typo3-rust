//! `Core\Bootstrap`: the entry points of plugins and backend modules.

use std::rc::Rc;

use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

use super::cache_service::PageTsConfig;
use super::request_builder::build;
use super::{Dispatcher, ModuleHost, Request, Response, RouteContext, RouteHandler};
use crate::configuration::{ConfigurationType, array_at, text};
use crate::{Error, Extbase, Result};

/// The content object a plugin runs in.
#[derive(Debug, Clone, Default)]
pub struct PluginContent {
    /// The data of the content object renderer, usually a `tt_content` row.
    pub data: Array,
    pub table: String,
    /// Whether it is a cached `USER` object, which may turn into a `USER_INT`.
    pub cached: bool,
}

/// What a plugin answers.
pub struct PluginOutcome {
    /// `None` when the action did not run because it is not cacheable. The host applies status
    /// and headers.
    pub response: Option<Response>,
    /// `convertToUserIntObject()`: the host replaces the output by an uncached object, which
    /// runs the plugin (again).
    pub convert_to_user_int: bool,
}

/// The `module` and `route` attributes of a backend request.
#[derive(Debug, Clone, Default)]
pub struct BackendModule {
    pub extension_name: String,
    pub identifier: String,
    /// `getControllerActions()`: `className`, `alias` and `actions` by controller class.
    pub controller_actions: Array,
    /// The controller and action of the route.
    pub controller: Option<String>,
    pub action: Option<String>,
}

pub struct Bootstrap;

/// `initialize()`.
fn initialize(extbase: &Extbase, configuration: &Array, record: Option<&Array>) -> Result<()> {
    for (name, code) in [("extensionName", 1290623020), ("pluginName", 1290623027)] {
        if text(configuration.at(&[name])).is_empty() {
            return Err(Error::new(
                "RuntimeException",
                code,
                format!("Invalid configuration: \"{name}\" is not set"),
            ));
        }
    }
    extbase
        .configuration_manager()
        .set_configuration(configuration, record)
}

fn framework(extbase: &Extbase) -> Result<Array> {
    extbase
        .configuration_manager()
        .get_configuration(ConfigurationType::Framework, None, None)
}

/// `isExtbaseRequestCacheable()`.
fn is_cacheable(extbase: &Extbase, request: &Request) -> Result<bool> {
    let actions = array_at(
        &framework(extbase)?,
        &[
            "controllerConfiguration",
            &request.controller_class,
            "nonCacheableActions",
        ],
    );
    Ok(!actions
        .values()
        .any(|action| action.as_str() == Some(&request.action_name)))
}

/// `clearCacheOnError()`.
fn clear_cache_on_error(extbase: &Extbase) -> Result<()> {
    let framework = framework(extbase)?;
    let automatic = framework.at(&["persistence", "enableAutomaticCacheClearing"]);
    if automatic.and_then(Value::as_str) != Some("1") {
        return Ok(());
    }
    match extbase.services().request().page_id {
        Some(page) => extbase
            .services()
            .flush_page_cache(Some(&[format!("pageId_{page}")])),
        None => Ok(()),
    }
}

/// `resetSingletons()` and the page cache of the changed records.
fn finish(extbase: &Extbase, page_ts_config: &PageTsConfig<'_>) -> Result<()> {
    let manager = extbase.persistence_manager();
    manager.persist_all()?;
    for (table, uid) in manager.take_changed_records() {
        extbase.cache_service().clear_cache_for_record(&table, uid);
    }
    extbase.cache_service().flush(extbase, page_ts_config)
}

impl Bootstrap {
    /// `run()` for the frontend.
    pub fn run(
        extbase: &Rc<Extbase>,
        configuration: &Array,
        content: &PluginContent,
    ) -> Result<PluginOutcome> {
        initialize(extbase, configuration, Some(&content.data))?;
        extbase.configuration_manager().set_plugin_content(content);
        let request = build(extbase, None)?;
        if content.cached && !is_cacheable(extbase, &request)? {
            return Ok(PluginOutcome {
                response: None,
                convert_to_user_int: true,
            });
        }
        let response = Dispatcher::dispatch(extbase, request, None)?;
        if response.status == 400 {
            clear_cache_on_error(extbase)?;
        }
        finish(extbase, &|page| extbase.services().page_ts_config(page))?;
        Ok(PluginOutcome {
            convert_to_user_int: content.cached && response.status >= 300,
            response: Some(response),
        })
    }

    /// `FluidTemplateContentObject::buildExtbaseRequestIfNeeded()`: the request of a plugin for a
    /// template that no controller renders.
    pub fn template_request(
        extbase: &Extbase,
        [plugin, extension, controller, action]: [&str; 4],
        content: &PluginContent,
    ) -> Result<Rc<Request>> {
        let variables = extbase.services().configuration_variables();
        let plugins = ["EXTCONF", "extbase", "extensions", extension, "plugins"];
        let controllers = variables
            .array_at(&plugins)
            .and_then(|plugins| plugins.array_at(&[plugin, "controllers"]))
            .ok_or_else(|| {
                Error::unsupported(format!(
                    "a template with the plugin {plugin} of {extension}, which is not registered"
                ))
            })?;
        let configuration = [("extensionName", extension), ("pluginName", plugin)];
        let configuration = configuration.into_iter().collect();
        let manager = extbase.configuration_manager();
        manager.set_configuration(&configuration, Some(&content.data))?;
        manager.set_plugin_content(content);
        let mut request = build(extbase, None)?;
        let is_configured = |controllers: &Array| {
            controllers.values().any(|configured| {
                let Value::Array(configured) = configured else {
                    return false;
                };
                let has_alias = text(configured.at(&["alias"])) == controller;
                let actions = array_at(configured, &["actions"]);
                has_alias && actions.values().any(|known| known.as_str() == Some(action))
            })
        };
        // The configured action, unless the address names one.
        if request.argument("controller").is_none()
            && request.argument("action").is_none()
            && is_configured(controllers)
        {
            request.set_controller_name(controller);
            action.clone_into(&mut request.action_name);
        }
        Ok(Rc::new(request))
    }

    /// `handleBackendRequest()` for a backend module.
    pub fn handle_backend_request(
        extbase: &Rc<Extbase>,
        module: &BackendModule,
        host: &dyn ModuleHost,
    ) -> Result<Response> {
        let configuration: Array = [
            ("extensionName", module.extension_name.as_str()),
            ("pluginName", module.identifier.as_str()),
        ]
        .into_iter()
        .collect();
        initialize(extbase, &configuration, None)?;
        let request = build(extbase, Some(module))?;
        let response = Dispatcher::dispatch(extbase, request, Some(host))?;
        finish_backend(extbase, host, response)
    }

    /// The target of a backend route.
    pub fn handle_backend_route(
        handler: &RouteHandler,
        context: &RouteContext,
    ) -> Result<Response> {
        let response = handler(context)?;
        finish_backend(context.extbase, context.host, response)
    }
}

/// Renders the module view and writes what has changed.
fn finish_backend(
    extbase: &Rc<Extbase>,
    host: &dyn ModuleHost,
    mut response: Response,
) -> Result<Response> {
    if let Some(view) = response.module.take() {
        response.body = host.render(extbase, &view)?;
        if let Some(error) = extbase.take_reported_error() {
            return Err(error);
        }
    }
    finish(extbase, &|page| host.page_ts_config(page))?;
    Ok(response)
}
