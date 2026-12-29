//! Extbase plugins in the frontend: the `EXTBASEPLUGIN` content object, the user function
//! `Bootstrap->run` and what Extbase needs of its host.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::time::Duration;

use typo3_authentication::rate_limiter;
use typo3_core::{PageCaches, Tca};
use typo3_database::Connection;
use typo3_extbase::mvc::{Bootstrap, PluginContent, Response as PluginResponse};
use typo3_extbase::property::file_upload::uploaded_files;
use typo3_extbase::reflection::RateLimit;
use typo3_extbase::{
    DataHandlerHooks, Extbase, Extension, HostServices, HttpRequest, PROPAGATE_RESPONSE,
    Propagation, Registry,
};
use typo3_fluid_typo3::RenderingContextFactory;
use typo3_fluid_typo3::messaging::{FlashMessageService, FlashMessageSession};
use typo3_fluid_typo3::resource::FalProvider;
use typo3_page::{Globals, Record, RootlineUtility};
use typo3_php::array::ArrayPath;
use typo3_php::datetime::TimeZone;
use typo3_php::{Array as PhpArray, Value as PhpValue};
use typo3_typoscript::{ArrayValue, TypoScriptArray};

use crate::bridge::{php_array, site_to_php_array, typoscript_to_php};
use crate::fluid::{FluidServices, from_php_value, to_fluid_error, to_php_value};
use crate::http::Response;
use crate::page_cache::CacheLifetimeCalculator;
use crate::pipeline::{FrontendRequest, Scope};
use crate::renderer::{ContentObjectRenderer, UserObjectType, conf_array, conf_value};
use crate::services::{Services, page_error};
use crate::{Error, Request, Value, error_controller};

/// The user function an uncached plugin runs with.
pub(crate) const BOOTSTRAP: &str = "TYPO3\\CMS\\Extbase\\Core\\Bootstrap->run";

/// The extensions of an instance and their registration.
pub struct ExtbaseSettings {
    pub registry: Rc<Registry>,
    /// `$GLOBALS['TYPO3_CONF_VARS']['EXTCONF']`; `extbase.extensions` holds the plugins.
    pub extension_configuration: PhpArray,
    /// The sections `MAIL` and `EXTENSIONS` of `$GLOBALS['TYPO3_CONF_VARS']`.
    pub other_configuration: PhpArray,
    /// The merged `Configuration/Extbase/Persistence/Classes.php` files of all packages.
    pub persistence_classes: PhpArray,
    /// The hooks of the DataHandler, as `SC_OPTIONS` registers them.
    pub data_handler_hooks: DataHandlerHooks,
    /// The middlewares of the stack `frontend` as identifier => class, from the outermost to the
    /// innermost; only those of extensions need the class.
    pub middlewares: Vec<(String, String)>,
    /// The user functions of the hook `generateMetaTags`, as `SC_OPTIONS` registers them.
    pub meta_tag_hooks: Vec<String>,
    /// Those of `render-preProcess` and `render-postProcess` of the page renderer.
    pub page_renderer_hooks: [Vec<String>; 2],
}

impl ExtbaseSettings {
    pub fn new(
        extensions: impl IntoIterator<Item = Extension>,
        extension_configuration: PhpArray,
        persistence_classes: PhpArray,
    ) -> Self {
        Self {
            registry: Registry::new(extensions),
            extension_configuration,
            other_configuration: PhpArray::new(),
            persistence_classes,
            data_handler_hooks: DataHandlerHooks::default(),
            middlewares: Vec::new(),
            meta_tag_hooks: Vec::new(),
            page_renderer_hooks: Default::default(),
        }
    }

    /// `$GLOBALS['TYPO3_CONF_VARS']` with the sections of the instance.
    pub fn configuration_variables(
        &self,
        system: &PhpArray,
        frontend: &PhpArray,
        backend: &PhpArray,
    ) -> PhpArray {
        let mut variables = self.other_configuration.clone();
        variables.insert("SYS", system.clone());
        variables.insert("FE", frontend.clone());
        variables.insert("BE", backend.clone());
        variables.insert("EXTCONF", self.extension_configuration.clone());
        variables
    }
}

impl Default for ExtbaseSettings {
    fn default() -> Self {
        Self::new([], PhpArray::new(), PhpArray::new())
    }
}

/// The frontend as host of Extbase, for one request.
struct Host {
    /// The services hold the Extbase of the request.
    services: Weak<Services>,
    fluid: Rc<FluidServices>,
    fal: Option<Rc<crate::fal::FrontendFal>>,
    request: HttpRequest,
    remote_address: String,
    now: i64,
    conf_vars: PhpArray,
}

impl Host {
    fn services(&self) -> Rc<Services> {
        self.services
            .upgrade()
            .expect("Extbase ends with the services of its request")
    }
}

pub(crate) fn to_extbase_error(error: Error) -> typo3_extbase::Error {
    to_fluid_error(error).into()
}

pub(crate) fn from_extbase_error(error: typo3_extbase::Error) -> Error {
    crate::fluid::fluid_error(error.into())
}

impl HostServices for Host {
    fn connection(&self) -> Rc<Connection> {
        self.services().connection.clone()
    }

    fn tca(&self) -> Rc<Tca> {
        self.services().tca.clone()
    }

    fn context(&self) -> typo3_page::Context {
        self.services().context.clone()
    }

    fn globals(&self) -> Globals {
        self.services().globals
    }

    fn configuration_variables(&self) -> PhpArray {
        self.conf_vars.clone()
    }

    fn persistence_classes(&self) -> PhpArray {
        self.services().extbase_settings.persistence_classes.clone()
    }

    fn typoscript_setup(&self) -> typo3_extbase::Result<Rc<PhpArray>> {
        let typoscript = self.fluid.view_request().typoscript;
        Ok(typoscript.unwrap_or_default().setup)
    }

    fn request(&self) -> typo3_fluid_typo3::Request {
        self.fluid.view_request()
    }

    fn fluid(&self) -> Rc<RenderingContextFactory> {
        self.fluid.factory.clone()
    }

    fn add_cache_tag(
        &self,
        tag: &str,
        record: Option<(&str, &PhpArray)>,
    ) -> typo3_extbase::Result<()> {
        let services = self.services();
        let add = |request: &mut Request| {
            let mut collector = request.cache_collector.borrow_mut();
            let lifetime = match record {
                None => i64::MAX,
                Some((table, row)) => CacheLifetimeCalculator::new(
                    &services.connection,
                    &services.tca,
                    services.globals.sim_access_time,
                    &collector,
                )
                .lifetime_for_row(
                    table,
                    |field| {
                        let value = row.get(&field.into()).filter(|value| !value.is_null());
                        value.map(typo3_fluid_typo3::php::to_int)
                    },
                    0,
                )?,
            };
            collector.add_tag(tag, lifetime);
            Ok(())
        };
        self.fluid
            .with_current_request(add)
            .map_err(to_extbase_error)
    }

    fn files(&self) -> typo3_extbase::Result<Rc<dyn FalProvider>> {
        match &self.fal {
            Some(fal) => Ok(self.fluid.files(fal.clone())),
            None => Err(typo3_extbase::Error::unsupported("FAL of this instance")),
        }
    }

    fn now(&self) -> i64 {
        self.now
    }

    fn timezone(&self) -> TimeZone {
        typo3_php::datetime::default_timezone()
    }

    fn http(&self) -> typo3_extbase::Result<HttpRequest> {
        Ok(self.request.clone())
    }

    fn flex_form(&self, xml: &str) -> typo3_extbase::Result<PhpArray> {
        crate::flexform::convert_flex_form_content_to_array(xml)
            .map(|array| php_array(&array))
            .map_err(to_extbase_error)
    }

    fn std_wrap_value(
        &self,
        value: &PhpValue,
        configuration: &PhpArray,
    ) -> typo3_extbase::Result<PhpValue> {
        let configuration = crate::fluid::typoscript_from_php(configuration);
        self.fluid
            .with_current_request(|request| {
                let page = request.page.page_record.clone();
                let mut renderer = ContentObjectRenderer::new(request);
                renderer.start(page, "pages");
                renderer.std_wrap_value_of(
                    &from_php_value(value),
                    Some(&configuration),
                    Value::from(""),
                )
            })
            .map(|value| to_php_value(&value))
            .map_err(to_extbase_error)
    }

    fn condition_resolver(
        &self,
        context: &str,
        variables: PhpArray,
    ) -> typo3_extbase::Result<typo3_extbase::ConditionResolver> {
        let services = self.services();
        let of_request = &services.condition_variables;
        let conditions = &services.conditions;
        Ok(crate::conditions::resolver(
            context, variables, of_request, conditions,
        ))
    }

    fn page_content_object(
        &self,
        name: &str,
        configuration: &PhpArray,
        _key: &str,
    ) -> typo3_extbase::Result<String> {
        let configuration = crate::fluid::typoscript_from_php(configuration);
        self.fluid
            .with_current_request(|request| {
                let page = request.page.page_record.clone();
                let mut renderer = ContentObjectRenderer::new(request);
                renderer.start(page, "pages");
                renderer.cobj_get_single(name, &configuration)
            })
            .map_err(to_extbase_error)
    }

    fn consume_rate_limit(
        &self,
        id: &str,
        key: Option<&str>,
        limit: &RateLimit,
    ) -> typo3_extbase::Result<bool> {
        let services = self.services();
        let limiter = rate_limiter::RequestRateLimiter {
            id,
            limit: limit.limit,
            interval: &limit.interval,
            policy: &limit.policy,
            system: &services.system,
            key: key.unwrap_or(&self.remote_address),
            now: self.now as f64,
        };
        limiter
            .consume(&mut services.rate_limits.borrow_mut())
            .map_err(|error| to_extbase_error(crate::middleware::authentication_error(error)))
    }

    fn frontend_user(&self) -> typo3_extbase::Result<typo3_authentication::FrontendUser> {
        self.fluid
            .with_current_request(|request| {
                let user = request.frontend_user.as_ref();
                user.map(|user| user.borrow().clone())
                    .ok_or_else(|| Error::unsupported("a page without the frontend user"))
            })
            .map_err(to_extbase_error)
    }

    fn sites(&self) -> typo3_extbase::Result<Rc<typo3_site::Sites>> {
        Ok(self.services().sites.clone())
    }

    fn delay_response(&self, delay: Duration) {
        let delay = u32::try_from(delay.as_millis()).unwrap_or(u32::MAX);
        let services = self.services();
        services
            .delay
            .set(services.delay.get().saturating_add(delay));
    }

    fn request_token(&self, scope: &str, parameters: PhpArray) -> typo3_extbase::Result<String> {
        self.fluid
            .with_current_request(|request| {
                request
                    .request_token(scope, parameters)
                    .ok_or_else(|| Error::unsupported("request tokens outside of a request"))
            })
            .map_err(to_extbase_error)
    }

    fn propagate(&self, response: Propagation, code: i64) -> typo3_extbase::Error {
        *self.services().propagated.borrow_mut() = Some(response);
        typo3_extbase::Error::new(PROPAGATE_RESPONSE, code, "")
    }

    fn page_ts_config(&self, page: i64) -> typo3_extbase::Result<PhpArray> {
        let services = self.services();
        if page == 0 {
            return services
                .page_ts_config_of(&[])
                .map(|configuration| typoscript_to_php(&configuration))
                .map_err(to_extbase_error);
        }
        let root_line: Vec<Record> = RootlineUtility::new(
            page,
            "",
            &services.connection,
            &services.tca,
            services.context.clone(),
            services.globals,
        )
        .and_then(|utility| utility.get())
        .map_err(|error| to_extbase_error(page_error(error)))?;
        services
            .page_ts_config_of(&root_line)
            .map(|configuration| typoscript_to_php(&configuration))
            .map_err(to_extbase_error)
    }

    fn flush_page_cache(&self, tags: Option<&[String]>) -> typo3_extbase::Result<()> {
        match tags {
            Some(tags) => self.services().page_cache.flush_by_tags(tags),
            None => self.services().page_cache.flush(),
        }
        Ok(())
    }

    fn page_cache_data(&self, identifier: &str) -> typo3_extbase::Result<Option<PhpArray>> {
        Ok(self.services().page_cache.data(identifier))
    }

    fn set_page_cache_data(&self, identifier: &str, data: PhpArray) -> typo3_extbase::Result<()> {
        self.services().page_cache.set_data(identifier, data);
        Ok(())
    }
}

impl Services {
    /// The Extbase of the request, created on first use.
    fn extbase(self: &Rc<Self>, request: &Request) -> Result<Rc<Extbase>, Error> {
        if let Some(extbase) = self.extbase.get() {
            return Ok(extbase.clone());
        }
        let fal = match self.fal_settings {
            Some(_) => Some(self.fal(request)?),
            None => None,
        };
        let settings = &self.extbase_settings;
        let host = Host {
            services: Rc::downgrade(self),
            fluid: self.fluid(request)?,
            fal,
            request: HttpRequest {
                method: request.method.clone(),
                page_arguments: self
                    .page_arguments
                    .as_ref()
                    .map(|arguments| site_to_php_array(arguments.arguments()))
                    .unwrap_or_default(),
                normalized_params: request.normalized_params.to_php_array(),
                uploaded_files: uploaded_files(&request.uploaded_files),
                original_uri: self.original_uri.clone(),
            },
            remote_address: request.normalized_params.remote_address.clone(),
            now: request.now,
            conf_vars: settings.configuration_variables(
                &self.system,
                &self.frontend,
                &self.backend,
            ),
        };
        let extbase = Extbase::new(settings.registry.clone(), Rc::new(host));
        let _ = self.extbase.set(extbase.clone());
        Ok(extbase)
    }
}

impl ContentObjectRenderer<'_> {
    /// `ExtbasePluginContentObject::render()`.
    pub(crate) fn render_extbase_plugin(
        &mut self,
        conf: &TypoScriptArray,
    ) -> Result<String, Error> {
        if self.user_object_type.is_none() {
            self.user_object_type = Some(UserObjectType::User);
        }
        let mut content = self.run_extbase(conf)?;
        if self.do_convert_to_user_int_object {
            self.do_convert_to_user_int_object = false;
            let mut conf = conf.clone();
            conf.insert("userFunc".into(), ArrayValue::Value(BOOTSTRAP.into()));
            self.user_object_type = Some(UserObjectType::UserInt);
            content = self.not_cached(&conf, "FUNC");
        } else if let Some(properties) = conf_array(conf, "stdWrap.") {
            content = self
                .std_wrap_internal(content, Some(properties))?
                .unwrap_or_default();
        }
        self.user_object_type = None;
        Ok(content)
    }

    /// `Bootstrap::run()`; an action that may not be cached marks the content object.
    pub(crate) fn run_extbase(&mut self, conf: &TypoScriptArray) -> Result<String, Error> {
        let services = self.services()?;
        if services.extbase_settings.extension_configuration.is_empty() {
            return Err(Error::unsupported("Extbase plugins without extensions"));
        }
        let fluid = services.fluid(self.request)?;
        let extbase = services.extbase(self.request)?;
        let configuration = typoscript_to_php(conf);
        let plugin = PluginContent {
            data: php_array(&self.data),
            table: self.table.clone(),
            cached: self.user_object_type == Some(UserObjectType::User),
        };
        let outcome = self.with_view(&fluid, || {
            let outcome = Bootstrap::run(&extbase, &configuration, &plugin);
            match extbase.take_reported_error() {
                Some(error) => Err(from_extbase_error(error)),
                None => outcome.map_err(from_extbase_error),
            }
        })?;
        if outcome.convert_to_user_int {
            // The element is left out as a whole, not only its uncached part later
            if services.left_out.is_some()
                && let Some(controller) = first_controller(&services.extbase_settings, conf)
            {
                let found = services.extbase_settings.registry.controller(&controller);
                found.map_err(from_extbase_error)?;
            }
            self.convert_to_user_int_object();
        }
        match outcome.response {
            Some(response) => self.apply_plugin_response(response),
            None => Ok(String::new()),
        }
    }

    /// Gives a template that no controller renders the Extbase request of a plugin.
    pub(crate) fn attach_extbase(
        &mut self,
        context: &typo3_fluid::RenderingContext,
        plugin: [&str; 4],
    ) -> Result<(), Error> {
        let services = self.services()?;
        let extbase = services.extbase(self.request)?;
        let content = PluginContent {
            data: php_array(&self.data),
            table: self.table.clone(),
            cached: self.user_object_type == Some(UserObjectType::User),
        };
        Bootstrap::template_request(&extbase, plugin, &content)
            .and_then(|request| typo3_extbase::mvc::attach_request(&extbase, &request, context))
            .map_err(from_extbase_error)
    }

    /// Hands content type, status and headers over to the response of the page.
    fn apply_plugin_response(&mut self, response: PluginResponse) -> Result<String, Error> {
        let page_parts = &mut self.request.page_parts;
        let mut headers = crate::Headers::default();
        for (name, value) in &response.headers {
            headers.add(name, vec![value.clone()]);
        }
        if headers.has("Content-Type") {
            page_parts.http_content_type = Some(headers.line("Content-Type"));
            headers.remove("Content-Type");
        }
        page_parts.response_headers.extend(headers.all().clone());
        if response.status >= 300 {
            page_parts.response_status = Some(response.status);
        }
        String::from_utf8(response.body).map_err(|_| Error::NotUtf8)
    }
}

/// The class of the default controller of a plugin.
fn first_controller(settings: &ExtbaseSettings, conf: &TypoScriptArray) -> Option<String> {
    let name = |key: &str| conf_value(conf, key).to_php_string();
    let plugins = ["extbase", "extensions", &name("extensionName"), "plugins"];
    let plugins = settings.extension_configuration.array_at(&plugins)?;
    let controllers = plugins.array_at(&[&name("pluginName"), "controllers"])?;
    controllers.keys().next().map(crate::instance::key_string)
}

/// The response a plugin ended the request with.
pub(crate) fn propagated_response(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    services: &Services,
) -> Result<Response, Error> {
    match services.propagated.borrow_mut().take() {
        Some(Propagation::Response {
            status,
            headers,
            body,
        }) => {
            let mut response = Response::new(status);
            for (name, value) in headers {
                response.headers.add(&name, vec![value]);
            }
            response.body = String::from_utf8(body).map_err(|_| Error::NotUtf8)?;
            Ok(response)
        }
        Some(Propagation::PageNotFound(message)) => {
            error_controller::page_not_found(scope, request, &message, PhpArray::new())
        }
        Some(Propagation::AccessDenied(message)) => error_controller::access_denied(
            scope,
            request,
            &message,
            error_controller::reasons("access"),
        ),
        None => Err(Error::unsupported("a propagated response without content")),
    }
}

/// The session of the frontend user, where flash messages wait for the next request.
struct UserSession {
    environment: typo3_core::Environment,
    packages: typo3_core::PackageManager,
    connection: Rc<Connection>,
    tca: Rc<Tca>,
    backend: PhpArray,
    system: PhpArray,
    frontend: PhpArray,
    hash: typo3_authentication::security::HashService,
    application_context: String,
    exec_time: i64,
    now: i64,
    remote_address: String,
    security: Rc<RefCell<typo3_authentication::security::SecurityAspect>>,
    user: Rc<RefCell<typo3_authentication::FrontendUser>>,
}

impl FlashMessageSession for UserSession {
    fn session_data(&self, identifier: &str) -> PhpValue {
        let user = self.user.borrow();
        user.key("ses", identifier)
            .cloned()
            .unwrap_or(PhpValue::Null)
    }

    fn save_session_data(&self, identifier: &str, messages: PhpValue) -> typo3_fluid::Result<()> {
        let context = typo3_authentication::Context {
            database: typo3_authentication::Database {
                connection: &self.connection,
                tca: &self.tca,
            },
            backend: &self.backend,
            system: &self.system,
            frontend: &self.frontend,
            hash: &self.hash,
            environment: &self.environment,
            packages: &self.packages,
            tca: &self.tca,
            application_context: &self.application_context,
            env: &Default::default(),
            exec_time: self.exec_time,
            now: self.now,
            remote_address: &self.remote_address,
            log_ip: String::new(),
            security: &self.security,
            form_protection_token: &RefCell::default(),
            events: &Default::default(),
        };
        let mut user = self.user.borrow_mut();
        user.set_key("ses", identifier, messages);
        user.store_session_data(&context)
            .map_err(|error| to_fluid_error(crate::middleware::authentication_error(error)))
    }
}

/// The flash message service of a page request.
pub(crate) fn flash_messages(services: &Services, request: &Request) -> FlashMessageService {
    let (Some(user), Some(security)) = (&request.frontend_user, &request.security) else {
        return FlashMessageService::new();
    };
    FlashMessageService::with_session(Rc::new(UserSession {
        environment: services.environment.clone(),
        packages: services.packages.clone(),
        connection: services.connection.clone(),
        tca: services.tca.clone(),
        backend: services.backend.clone(),
        system: services.system.clone(),
        frontend: services.frontend.clone(),
        hash: services.hash.clone(),
        application_context: services.application_context.clone(),
        exec_time: request.exec_time,
        now: request.now,
        remote_address: request.normalized_params.remote_address.clone(),
        security: security.clone(),
        user: user.clone(),
    }))
}
