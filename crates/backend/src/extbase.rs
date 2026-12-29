//! Extbase modules in the backend: `Bootstrap::handleBackendRequest()` and what Extbase needs of
//! its host.

use std::cell::RefCell;
use std::rc::Rc;

use typo3_authentication::{BackendUser, GroupData, rate_limiter};
use typo3_core::{PageCaches, Tca};
use typo3_database::Connection;
use typo3_extbase::configuration::current_page_id;
use typo3_extbase::mvc::{
    BackendModule, Bootstrap, ModuleCommandKind, ModuleHost, ModuleView, RecordChanges,
    RichTextTarget, RouteContext, RouteHandler, attach_request, flash_message_queue,
};
use typo3_extbase::property::file_upload::uploaded_files;
use typo3_extbase::reflection::RateLimit;
use typo3_extbase::{Extbase, HostServices, HttpRequest, PROPAGATE_RESPONSE, Propagation};
use typo3_fluid_typo3::RenderingContextFactory;
use typo3_fluid_typo3::icon::IconSize;
use typo3_fluid_typo3::messaging::{FlashMessageService, FlashMessageSession};
use typo3_fluid_typo3::resource::FalProvider;
use typo3_frontend::{BackendConditions, PageCache, Response};
use typo3_page::{Context, DateTimeAspect, Globals, VisibilityAspect, WorkspaceAspect};
use typo3_php::datetime::TimeZone;
use typo3_php::{Array, Value};
use typo3_site::uri::Uri;
use typo3_site::{Site, SiteLanguage, Sites};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::form_engine::render::rich_text;
use crate::php::{can_be_interpreted_as_integer, path, to_int, to_string};
use crate::shell::Shell;
use crate::template::{
    Attributes, Breadcrumb, Button, GenericButton, InputButton, LinkButton, Menu, ModuleTemplate,
};

fn module_of(scope: &Scope<'_>, request: &BackendRequest) -> Option<BackendModule> {
    let module = scope.backend.modules.module(request.module.as_deref()?)?;
    let action = request.route.as_ref()?.route.action.clone();
    let (controller, action) = action.unzip();
    Some(BackendModule {
        extension_name: module.extension_name.clone(),
        identifier: module.identifier.clone(),
        controller_actions: module.controller_actions.clone(),
        controller,
        action,
    })
}

/// Whether an extension brings the controllers of the requested module.
pub(crate) fn is_registered(scope: &Scope<'_>, request: &BackendRequest) -> bool {
    let registry = &scope.instance.extbase().registry;
    module_of(scope, request).is_some_and(|module| {
        module
            .controller_actions
            .keys()
            .any(|class| registry.has_class(&to_string(&class.to_value())))
    })
}

/// The session data of the backend user as far as Extbase changes it; written once the module
/// has run, as the user belongs to the request.
#[derive(Default)]
struct SessionData {
    data: RefCell<Array>,
    changes: RefCell<Array>,
}

impl SessionData {
    fn save(&self, scope: &Scope<'_>) -> Result<(), Error> {
        for (key, value) in self.changes.borrow().iter() {
            let mut user = scope.user.borrow_mut();
            if let Some(user) = user.as_mut() {
                let key = to_string(&key.to_value());
                user.set_and_save_session_data(&scope.auth(), &key, value.clone())?;
            }
        }
        Ok(())
    }
}

impl FlashMessageSession for SessionData {
    fn session_data(&self, identifier: &str) -> Value {
        let data = self.data.borrow();
        data.get(&identifier.into()).cloned().unwrap_or(Value::Null)
    }

    fn save_session_data(&self, identifier: &str, messages: Value) -> typo3_fluid::Result<()> {
        self.data.borrow_mut().insert(identifier, messages.clone());
        self.changes.borrow_mut().insert(identifier, messages);
        Ok(())
    }
}

/// The backend as host of Extbase, for one request.
struct Host {
    connection: Rc<Connection>,
    tca: Rc<Tca>,
    context: Context,
    globals: Globals,
    conf_vars: Array,
    persistence_classes: Array,
    typoscript: Rc<Array>,
    request: typo3_fluid_typo3::Request,
    http: HttpRequest,
    fluid: Rc<RenderingContextFactory>,
    /// `None` without user, whose permissions decide.
    files: Option<Rc<dyn FalProvider>>,
    page_show_clause: String,
    system: Array,
    rate_limits: Rc<RefCell<rate_limiter::Storage>>,
    page_cache: PageCache,
    remote_address: String,
    now: i64,
    propagated: Rc<RefCell<Option<Propagation>>>,
    sites: Rc<Sites>,
    user: Option<BackendUser>,
    conditions: BackendConditions,
    routing: typo3_routing::Configuration,
    /// Of the root, which rich text without a record uses; `None` outside of a module.
    root_ts_config: Option<Rc<Array>>,
}

pub(crate) fn to_extbase_error(error: Error) -> typo3_extbase::Error {
    match error {
        Error::Exception {
            class,
            code,
            message,
        }
        | Error::Status {
            class,
            code,
            message,
            ..
        } => typo3_extbase::Error::new(class, code, message),
        Error::Engine(message) => typo3_extbase::Error::new(typo3_php::Error::ERROR, 0, message),
        Error::Unsupported(what) => typo3_extbase::Error::unsupported(what),
    }
}

pub(crate) fn frontend_error(error: typo3_frontend::Error) -> Error {
    match error {
        typo3_frontend::Error::Exception { code, message } => {
            Error::exception("Exception", code as i64, message)
        }
        typo3_frontend::Error::Unsupported(what) => Error::unsupported(what),
        error => Error::engine(error.to_string()),
    }
}

pub(crate) fn from_extbase_error(error: typo3_extbase::Error) -> Error {
    match error {
        typo3_extbase::Error::Exception(exception) => {
            match typo3_extbase::status_of_exception(&exception.class) {
                Some((status, title)) => Error::Status {
                    class: exception.class.into_owned(),
                    status,
                    title: title.into(),
                    message: exception.message,
                    code: exception.code,
                },
                None => Error::exception(&exception.class, exception.code, exception.message),
            }
        }
        typo3_extbase::Error::Unsupported(what) => Error::unsupported(what),
    }
}

impl HostServices for Host {
    fn connection(&self) -> Rc<Connection> {
        self.connection.clone()
    }

    fn tca(&self) -> Rc<Tca> {
        self.tca.clone()
    }

    fn context(&self) -> Context {
        self.context.clone()
    }

    fn globals(&self) -> Globals {
        self.globals
    }

    fn configuration_variables(&self) -> Array {
        self.conf_vars.clone()
    }

    fn persistence_classes(&self) -> Array {
        self.persistence_classes.clone()
    }

    fn typoscript_setup(&self) -> typo3_extbase::Result<Rc<Array>> {
        Ok(self.typoscript.clone())
    }

    fn request(&self) -> typo3_fluid_typo3::Request {
        self.request.clone()
    }

    fn fluid(&self) -> Rc<RenderingContextFactory> {
        self.fluid.clone()
    }

    fn files(&self) -> typo3_extbase::Result<Rc<dyn FalProvider>> {
        let files = self.files.clone();
        files.ok_or_else(|| typo3_extbase::Error::unsupported("files without backend user"))
    }

    /// Only the pages of the frontend collect cache tags.
    fn add_cache_tag(&self, _: &str, _: Option<(&str, &Array)>) -> typo3_extbase::Result<()> {
        Ok(())
    }

    fn now(&self) -> i64 {
        self.now
    }

    fn timezone(&self) -> TimeZone {
        typo3_php::datetime::default_timezone()
    }

    fn condition_resolver(
        &self,
        context: &str,
        variables: Array,
    ) -> typo3_extbase::Result<typo3_extbase::ConditionResolver> {
        Ok(self.conditions.resolver(context, variables))
    }

    fn http(&self) -> typo3_extbase::Result<HttpRequest> {
        Ok(self.http.clone())
    }

    fn page_show_clause(&self) -> typo3_extbase::Result<String> {
        Ok(self.page_show_clause.clone())
    }

    fn consume_rate_limit(
        &self,
        id: &str,
        key: Option<&str>,
        limit: &RateLimit,
    ) -> typo3_extbase::Result<bool> {
        rate_limiter::RequestRateLimiter {
            id,
            limit: limit.limit,
            interval: &limit.interval,
            policy: &limit.policy,
            system: &self.system,
            key: key.unwrap_or(&self.remote_address),
            now: self.now as f64,
        }
        .consume(&mut self.rate_limits.borrow_mut())
        .map_err(to_extbase_error)
    }

    fn backend_user(&self) -> typo3_extbase::Result<BackendUser> {
        let user = self.user.clone();
        user.ok_or_else(|| typo3_extbase::Error::unsupported("modules without backend user"))
    }

    fn page_ts_config(&self, page: i64) -> typo3_extbase::Result<Array> {
        let configuration = self.root_ts_config.as_ref().filter(|_| page == 0);
        let configuration = configuration.map(|configuration| (**configuration).clone());
        configuration.ok_or_else(|| typo3_extbase::Error::unsupported("page TSconfig"))
    }

    fn sites(&self) -> typo3_extbase::Result<Rc<Sites>> {
        Ok(self.sites.clone())
    }

    fn page_uri(
        &self,
        site: &Site,
        page: i64,
        language: &SiteLanguage,
    ) -> typo3_extbase::Result<Uri> {
        let evaluator = typo3_condition::routing_evaluator(self.conditions.environment());
        let environment = typo3_routing::Environment {
            connection: &self.connection,
            tca: &self.tca,
            sites: &self.sites,
            context: &self.context,
            globals: self.globals,
            configuration: &self.routing,
            limit_to_pages: Some(&evaluator),
        };
        let router = typo3_routing::PageRouter::new(environment, site, self.context.clone())?;
        let mut parameters = typo3_site::Array::new();
        parameters.insert("type", typo3_site::Value::Int(0));
        Ok(router.generate_uri(
            &typo3_routing::RouteTarget::PageId(page),
            &parameters,
            Some(language),
            "",
            typo3_routing::UriType::AbsoluteUrl,
        )?)
    }

    fn propagate(&self, response: Propagation, code: i64) -> typo3_extbase::Error {
        *self.propagated.borrow_mut() = Some(response);
        typo3_extbase::Error::new(PROPAGATE_RESPONSE, code, "")
    }

    fn flush_page_cache(&self, tags: Option<&[String]>) -> typo3_extbase::Result<()> {
        match tags {
            Some(tags) => self.page_cache.flush_by_tags(tags),
            None => self.page_cache.flush(),
        }
        Ok(())
    }

    fn page_cache_data(&self, identifier: &str) -> typo3_extbase::Result<Option<Array>> {
        Ok(self.page_cache.data(identifier))
    }

    fn set_page_cache_data(&self, identifier: &str, data: Array) -> typo3_extbase::Result<()> {
        self.page_cache.set_data(identifier, data);
        Ok(())
    }
}

/// The `Context` of a backend request.
pub(crate) fn context(scope: &Scope<'_>) -> Context {
    let user = scope.user.borrow();
    Context {
        date: DateTimeAspect {
            timestamp: scope.globals.exec_time,
        },
        visibility: VisibilityAspect {
            include_hidden_pages: true,
            include_hidden_content: true,
            include_scheduled_records: true,
            ..VisibilityAspect::default()
        },
        workspace: WorkspaceAspect {
            id: user.as_ref().map_or(0, |user| user.workspace),
        },
        events: scope.instance.events.clone(),
        ..Context::default()
    }
}

/// `Bootstrap::handleBackendRequest()`.
pub(crate) fn handle_request(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let module = module_of(scope, request)
        .ok_or_else(|| Error::unsupported("an Extbase route without module"))?;
    run(scope, request, |extbase, host| {
        Bootstrap::handle_backend_request(extbase, &module, host)
    })
}

/// The target of a route that an extension brings.
pub(crate) fn handle_route(
    scope: &Scope<'_>,
    request: &BackendRequest,
    handler: &RouteHandler,
) -> Result<Response, Error> {
    run(scope, request, |extbase, host| {
        let headers = request.server.headers.all().iter();
        let context = RouteContext {
            extbase,
            host,
            request: extbase.services().request(),
            headers: headers
                .map(|(name, values)| (name.clone(), values.join(", ")))
                .collect(),
            arguments: request
                .route
                .as_ref()
                .map(|result| result.arguments.clone())
                .unwrap_or_default(),
        };
        Bootstrap::handle_backend_route(handler, &context)
    })
}

/// Runs code of an extension with Extbase and answers with its response.
fn run(
    scope: &Scope<'_>,
    request: &BackendRequest,
    code: impl FnOnce(
        &Rc<Extbase>,
        &dyn ModuleHost,
    ) -> typo3_extbase::Result<typo3_extbase::mvc::Response>,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let session = Rc::new(SessionData::default());
    let propagated = Rc::new(RefCell::new(None));
    let is_logged_in = |user: &BackendUser| user.is_logged_in();
    let root_ts_config = match scope.user.borrow().as_ref().is_some_and(is_logged_in) {
        true => Some(typo3_backend_utility::tsconfig::pages_ts_config(
            &shell.utility(),
            0,
        )?),
        false => None,
    };
    let has_user = root_ts_config.is_some();
    let extbase = create(&shell, session.clone(), propagated.clone(), root_ts_config)?;
    if has_user {
        let links = crate::view_helpers::transform::links(&shell)?;
        links.register(extbase.services().fluid().registry());
    }
    let result = code(&extbase, &Module::new(&shell));
    let result = match extbase.take_reported_error() {
        Some(error) => Err(error),
        None => result,
    };
    session.save(scope)?;
    match result {
        Ok(response) => {
            let mut html = Response::new(response.status);
            for (name, value) in response.headers {
                html.headers.add(&name, vec![value]);
            }
            html.body = body(response.body)?;
            Ok(html)
        }
        Err(typo3_extbase::Error::Exception(exception))
            if exception.class == PROPAGATE_RESPONSE =>
        {
            propagated_response(scope, request, propagated.borrow_mut().take())
        }
        Err(error) => Err(from_extbase_error(error)),
    }
}

/// Dispatches an event of the core to the listeners of the extensions, outside of a module: the event
/// after them, `None` without any.
pub(crate) fn dispatch<E: typo3_extbase::event::Event>(
    shell: &Shell<'_, '_>,
    event: impl FnOnce() -> E,
) -> Result<Option<E>, Error> {
    let registry = &shell.scope.instance.extbase().registry;
    if !registry.has_event_listeners(E::CLASS) {
        return Ok(None);
    }
    with_extbase(shell, |extbase| extbase.dispatch(event))
}

/// Extbase for the hooks of the DataHandler, which write to the session through their host.
pub(crate) fn for_hooks(shell: &Shell<'_, '_>) -> Result<Rc<Extbase>, Error> {
    create(shell, Rc::default(), Rc::default(), None)
}

/// Runs code of an extension with Extbase outside of a module.
pub(crate) fn with_extbase<T>(
    shell: &Shell<'_, '_>,
    code: impl FnOnce(&Rc<Extbase>) -> typo3_extbase::Result<T>,
) -> Result<T, Error> {
    let session = Rc::new(SessionData::default());
    let extbase = create(shell, session.clone(), Rc::default(), None)?;
    let result = code(&extbase);
    let result = match extbase.take_reported_error() {
        Some(error) => Err(error),
        None => result,
    };
    session.save(shell.scope)?;
    result.map_err(from_extbase_error)
}

/// [`with_extbase`] with the services of the backend.
pub(crate) fn with_module_host<T>(
    shell: &Shell<'_, '_>,
    code: impl FnOnce(&Rc<Extbase>, &dyn ModuleHost) -> typo3_extbase::Result<T>,
) -> Result<T, Error> {
    with_extbase(shell, |extbase| code(extbase, &Module::new(shell)))
}

/// Extbase for the request of the shell.
fn create(
    shell: &Shell<'_, '_>,
    session: Rc<SessionData>,
    propagated: Rc<RefCell<Option<Propagation>>>,
    root_ts_config: Option<Rc<Array>>,
) -> Result<Rc<Extbase>, Error> {
    let (scope, request) = (shell.scope, shell.request);
    let instance = scope.instance;
    let settings = instance.extbase();
    let queue_messages = Rc::new(FlashMessageService::with_session(session.clone()));
    let services = crate::view::view_services(shell, shell.renderer.clone(), queue_messages);
    let view_request = crate::view::fluid_request(request);
    let flag = |name: &str| path(&instance.frontend, &[name]).is_some_and(Value::to_bool);
    let globals = Globals {
        sim_exec_time: scope.globals.exec_time,
        sim_access_time: scope.globals.access_time(),
        enable_mount_pids: flag("enable_mount_pids"),
        hide_pages_if_not_translated_by_default: flag("hidePagesIfNotTranslatedByDefault"),
    };
    let context = context(scope);
    let (typoscript, page_show_clause) = {
        let user = scope.user.borrow();
        if let Some(user) = user.as_ref() {
            *session.data.borrow_mut() = user.session.data().clone();
        }
        let typoscript = typo3_frontend::backend_typoscript_setup(
            instance,
            &request.server,
            &request.normalized_params,
            &context,
            globals,
            user.as_ref(),
            current_page_id(&view_request),
        )
        .map_err(frontend_error)?;
        let clause = user
            .as_ref()
            .map(|user| user.page_perms_clause(typo3_authentication::Permission::PAGE_SHOW));
        (typoscript, clause.unwrap_or_else(|| "1=0".into()))
    };
    let conditions = BackendConditions::new(
        instance,
        &request.server,
        &request.normalized_params,
        view_request.site.as_deref(),
        &context,
        scope.user.borrow().as_ref(),
    );
    let host = Host {
        conditions,
        routing: instance.routing.clone(),
        root_ts_config,
        connection: instance.connection.clone(),
        tca: scope.backend.tca.clone(),
        context,
        globals,
        conf_vars: settings.configuration_variables(
            &instance.system,
            &instance.frontend,
            &instance.backend,
        ),
        persistence_classes: settings.persistence_classes.clone(),
        typoscript,
        request: view_request,
        http: HttpRequest {
            method: request.server.method.clone(),
            page_arguments: Array::new(),
            normalized_params: request.normalized_params.to_php_array(),
            uploaded_files: uploaded_files(&scope.globals.uploaded_files),
            original_uri: None,
        },
        fluid: Rc::new(crate::view::view_factory(shell, services)),
        files: match scope.user.borrow().as_ref() {
            Some(user) if user.is_logged_in() => Some(crate::fal::view_files(shell)?),
            _ if scope.is_command => Some(crate::fal::view_files_without_user(shell)),
            _ => None,
        },
        page_show_clause,
        system: instance.system.clone(),
        rate_limits: instance.rate_limits.clone(),
        page_cache: instance.page_cache.clone(),
        remote_address: request.normalized_params.remote_address.clone(),
        now: scope.globals.now,
        propagated,
        sites: instance.sites().clone(),
        user: scope
            .user
            .borrow()
            .clone()
            .filter(BackendUser::is_logged_in),
    };
    Ok(Extbase::new(settings.registry.clone(), Rc::new(host)))
}

/// Whether the site of the page (`SiteResolver`) handles errors of this status.
fn has_error_handler(
    scope: &Scope<'_>,
    request: &BackendRequest,
    status: u16,
) -> Result<bool, Error> {
    let id = path(&request.query, &["id"])
        .or_else(|| path(request.body.as_ref()?, &["id"]))
        .filter(|id| can_be_interpreted_as_integer(&to_string(id)))
        .map_or(0, to_int);
    if id <= 0 {
        return Ok(false);
    }
    let root_line = typo3_authentication::user::be_root_line(&scope.auth(), id, "", &[])?;
    let root_line: Vec<i64> = root_line
        .iter()
        .filter_map(|page| page.get(&"uid".into()).map(to_int))
        .collect();
    Ok(scope
        .instance
        .sites()
        .by_page_id(id, &root_line)
        .is_ok_and(|site| {
            site.error_handlers.contains_key(&i64::from(status))
                || site.error_handlers.contains_key(&0)
        }))
}

fn body(body: Vec<u8>) -> Result<String, Error> {
    String::from_utf8(body).map_err(|_| Error::unsupported("module responses that are not UTF-8"))
}

/// The response a controller ended the request with (`ResponsePropagation`).
fn propagated_response(
    scope: &Scope<'_>,
    request: &BackendRequest,
    response: Option<Propagation>,
) -> Result<Response, Error> {
    let error_page = |status, title: &str, text: &str, message: String| {
        if has_error_handler(scope, request, status)? {
            return Err(Error::unsupported(
                "the page error handlers of a site in backend modules",
            ));
        }
        if request
            .server
            .header_line("Accept")
            .contains("application/json")
        {
            return Err(Error::unsupported("error responses of modules as JSON"));
        }
        let content = crate::view::error_page(
            scope.instance,
            scope.backend,
            &scope.globals.request_id,
            scope.globals.exec_time,
            title,
            &format!("{text} Reason: {message}"),
            0,
            status,
        )?;
        // the styles of the error page
        scope.nonce.borrow_mut().consume();
        scope.error_page_policy.set(true);
        Ok(Response::html(&content, status, &[]))
    };
    match response {
        Some(Propagation::Response {
            status,
            headers,
            body: content,
        }) => {
            let mut response = Response::new(status);
            for (name, value) in headers {
                response.headers.add(&name, vec![value]);
            }
            response.body = body(content)?;
            Ok(response)
        }
        Some(Propagation::PageNotFound(message)) => error_page(
            404,
            "Page Not Found",
            "The page did not exist or was inaccessible.",
            message,
        ),
        Some(Propagation::AccessDenied(message)) => error_page(
            403,
            "Access Denied",
            "You do not have the necessary permissions to access this resource.",
            message,
        ),
        None => Err(Error::unsupported("a propagated response without content")),
    }
}

/// The running module.
struct Module<'m, 's, 'a> {
    shell: &'m Shell<'s, 'a>,
    data: RefCell<Array>,
}

impl<'m, 's, 'a> Module<'m, 's, 'a> {
    fn new(shell: &'m Shell<'s, 'a>) -> Self {
        let data = shell.request.module_data.clone().unwrap_or_default();
        Self {
            shell,
            data: RefCell::new(data),
        }
    }
}

impl ModuleHost for Module<'_, '_, '_> {
    fn render(&self, extbase: &Rc<Extbase>, view: &ModuleView) -> typo3_extbase::Result<Vec<u8>> {
        render_module(self.shell, extbase, view)
    }

    fn page_ts_config(&self, page: i64) -> typo3_extbase::Result<Array> {
        typo3_backend_utility::tsconfig::pages_ts_config(&self.shell.utility(), page)
            .map(|ts_config| (*ts_config).clone())
            .map_err(to_extbase_error)
    }

    fn initiate_password_reset(
        &self,
        email: &str,
        backend_url: Option<&str>,
    ) -> typo3_extbase::Result<()> {
        let scope = self.shell.scope;
        let result = match backend_url {
            None => crate::password_reset::initiate(scope, self.shell.request, email),
            Some(url) => crate::command::request_to(scope.instance, url)
                .and_then(|request| crate::password_reset::initiate(scope, &request, email)),
        };
        result.map_err(to_extbase_error)
    }

    fn utility(&self) -> typo3_backend_utility::Context<'_> {
        self.shell.utility()
    }

    fn set_update_signal(&self, signal: &str) -> typo3_extbase::Result<()> {
        crate::data_handler::set_update_signal(self.shell, signal, Value::from(""))
            .map_err(to_extbase_error)
    }

    fn uri(&self, route: &str, parameters: &Array) -> typo3_extbase::Result<String> {
        self.shell.uri(route, parameters).map_err(to_extbase_error)
    }

    fn local_url(&self, url: &str) -> String {
        let environment = &self.shell.scope.instance.environment;
        crate::simple_data_handler::sanitize_local_url(url, self.shell.request, environment)
    }

    fn change_records_with(
        &self,
        data_map: Array,
        command_map: Array,
        enable_logging: bool,
    ) -> typo3_extbase::Result<RecordChanges> {
        let mut ids: Vec<String> = Vec::new();
        for records in data_map.values() {
            if let Value::Array(records) = records {
                ids.extend(records.keys().map(|id| to_string(&id.to_value())));
            }
        }
        crate::data_handler::with_data_handler(self.shell, |data_handler| {
            data_handler.state.enable_logging = enable_logging;
            let has_data = !data_map.is_empty();
            let result = data_handler.start(data_map, command_map).and_then(|()| {
                if has_data {
                    data_handler.process_datamap()
                } else {
                    data_handler.process_cmdmap()
                }
            });
            result.map_err(crate::data_handler::data_handler_error)?;
            let new_id = |id: String| Some((data_handler.substituted_id(&id)?, id));
            let new_ids = ids.into_iter().filter_map(new_id);
            Ok(RecordChanges {
                new_ids: new_ids.map(|(uid, id)| (id, uid)).collect(),
                errors: data_handler.error_log().to_vec(),
            })
        })
        .map_err(to_extbase_error)
    }

    fn roll_back_history(&self, entry: i64, permissions: &GroupData) -> typo3_extbase::Result<()> {
        let replace = |permissions: GroupData| {
            let mut user = self.shell.scope.user.borrow_mut();
            user.as_mut()
                .map(|user| std::mem::replace(&mut user.group_data, permissions))
        };
        let own = replace(permissions.clone());
        let result = crate::record_history::roll_back_to(self.shell, entry);
        if let Some(own) = own {
            replace(own);
        }
        result.map_err(to_extbase_error)
    }

    fn record_icon(&self, table: &str, record: &Array) -> typo3_extbase::Result<String> {
        let factory = &self.shell.scope.backend.icon_factory;
        let icon = factory.get_icon_for_record(table, record, IconSize::Small);
        Ok(icon.and_then(|icon| icon.render(None))?)
    }

    fn rich_text_configuration(&self, preset: &str) -> typo3_extbase::Result<Array> {
        rich_text::preset_configuration(self.shell, preset).map_err(to_extbase_error)
    }

    fn rich_text_editor_options(&self, preset: &str) -> typo3_extbase::Result<Array> {
        rich_text::preset_editor_options(self.shell, preset).map_err(to_extbase_error)
    }

    fn content_element_preview(
        &self,
        uid: i64,
        request_uri: Option<String>,
    ) -> typo3_extbase::Result<String> {
        let mut request = self.shell.request.clone();
        if let Some(uri) = request_uri {
            request.normalized_params.request_uri = uri;
        }
        let shell = Shell::new(self.shell.scope, &request).map_err(to_extbase_error)?;
        crate::page_layout::content_element_preview(&shell, uid).map_err(to_extbase_error)
    }

    fn transform_rich_text(
        &self,
        html: &str,
        processing: &Array,
        target: RichTextTarget,
    ) -> typo3_extbase::Result<String> {
        let environment = crate::data_handler::rte_environment(self.shell);
        let mut parser = typo3_html::RteHtmlParser::new(environment.map_err(to_extbase_error)?);
        let html = match target {
            RichTextTarget::Persistence => {
                parser.transform_text_for_persistence(html.as_bytes(), processing)
            }
            RichTextTarget::Editor => {
                parser.transform_text_for_rich_text_editor(html.as_bytes(), processing)
            }
        };
        let html = html.map_err(rich_text::html_error);
        Ok(String::from_utf8_lossy(&html.map_err(to_extbase_error)?).into_owned())
    }

    fn module_data(&self) -> &RefCell<Array> {
        &self.data
    }

    fn module(&self, identifier: &str) -> Option<Value> {
        let registry = &self.shell.scope.backend.modules;
        let module = registry.module(identifier)?;
        let module: Array = [
            ("identifier", Value::from(module.identifier.as_str())),
            ("title", module.title.as_str().into()),
            (
                "iconIdentifier",
                registry.icon_identifier(&module.identifier).into(),
            ),
        ]
        .into_iter()
        .collect();
        Some(module.into())
    }
}

/// The document header of the view of a controller.
fn doc_header(template: &mut ModuleTemplate<'_, '_, '_>, view: &ModuleView) -> Result<(), Error> {
    if view.shows_module_menu {
        template.add_module_menu(&Array::new())?;
    }
    for button in &view.buttons {
        let link = LinkButton {
            href: button.href.clone(),
            title: button.title.clone(),
            icon: Some(template.icon(&button.icon, IconSize::Small)?),
            show_label_text: true,
            ..Default::default()
        };
        template
            .doc_header
            .add_button(Button::Link(link), "left", button.group);
    }
    for command in &view.commands {
        let mut attributes = Attributes::new();
        for (name, value) in &command.attributes {
            attributes.set(name, value.clone());
        }
        let icon = Some(template.icon(&command.icon, IconSize::Small)?);
        let (classes, show_label_text) = (command.classes.clone(), command.shows_label);
        let mut position = "left";
        let button = match &command.kind {
            ModuleCommandKind::Element { tag, is_right } => {
                if *is_right {
                    position = "right";
                }
                Button::Generic(GenericButton {
                    tag: tag.clone(),
                    label: command.label.clone(),
                    icon,
                    classes,
                    attributes,
                    show_label_text,
                    ..Default::default()
                })
            }
            ModuleCommandKind::Button => Button::Generic(GenericButton {
                label: command.label.clone(),
                icon,
                classes,
                attributes,
                show_label_text,
                ..Default::default()
            }),
            ModuleCommandKind::Input { name, value } => Button::Input(InputButton {
                name: name.clone(),
                value: value.clone(),
                title: command.label.clone(),
                icon,
                classes,
                attributes,
                show_label_text,
                ..Default::default()
            }),
            ModuleCommandKind::Link { href } => Button::Link(LinkButton {
                href: href.clone(),
                title: command.label.clone(),
                icon,
                classes,
                attributes,
                show_label_text,
                ..Default::default()
            }),
        };
        template
            .doc_header
            .add_button(button, position, command.group);
    }
    template.doc_header.menu = view.menu.as_ref().map(|menu| Menu {
        label: menu.label.clone(),
        items: menu.items.clone(),
    });
    if let Some(shortcut) = &view.shortcut {
        template.set_shortcut_context(
            &shortcut.route,
            &shortcut.display_name,
            &shortcut.arguments,
        )?;
    }
    Ok(())
}

/// `ModuleTemplate::renderResponse()` for the view of a controller.
fn render_module(
    shell: &Shell<'_, '_>,
    extbase: &Rc<Extbase>,
    view: &ModuleView,
) -> typo3_extbase::Result<Vec<u8>> {
    let route = shell.request.route.as_ref();
    let name = match &shell.request.module {
        Some(module) => module,
        None => route.map_or("", |result| &result.route.identifier),
    };
    let mut template = ModuleTemplate::new(shell, name).map_err(to_extbase_error)?;
    template.set_title(&view.title, &view.title_context);
    if view.has_content_links {
        let links = crate::view_helpers::transform::links(shell).map_err(to_extbase_error)?;
        shell.content_links.replace(Some(links.0));
    }
    if view.normal_layout {
        template.layout = "normal";
    }
    for name in &view.java_script_modules {
        let mut renderer = shell.renderer.borrow_mut();
        renderer
            .load_java_script_module(name)
            .map_err(|error| to_extbase_error(crate::page::page_renderer_error(error)))?;
    }
    template.module_class.clone_from(&view.module_class);
    if let Some([identifier, label, icon]) = &view.breadcrumb_suffix {
        let nodes = crate::modules::breadcrumb(shell, name, None);
        let mut nodes = nodes.map_err(to_extbase_error)?;
        nodes.push(crate::modules::node(
            identifier, label, icon, None, None, false,
        ));
        template.doc_header.breadcrumb = Breadcrumb::Nodes(nodes);
    }
    for file in &view.css_files {
        let mut renderer = shell.renderer.borrow_mut();
        renderer
            .add_css_file(file.as_str(), Default::default())
            .map_err(|error| to_extbase_error(crate::page::page_renderer_error(error)))?;
    }
    if !view.inline_settings.is_empty() {
        let mut renderer = shell.renderer.borrow_mut();
        renderer
            .add_inline_setting_array(None, &view.inline_settings)
            .map_err(|error| to_extbase_error(crate::page::page_renderer_error(error)))?;
    }
    for instruction in &view.java_script_instructions {
        let mut renderer = shell.renderer.borrow_mut();
        renderer
            .add_java_script_module_instruction(instruction.clone())
            .map_err(|error| to_extbase_error(crate::page::page_renderer_error(error)))?;
    }
    doc_header(&mut template, view).map_err(to_extbase_error)?;
    for message in &view.flash_messages {
        shell
            .flash_messages
            .enqueue(crate::data_handler::FLASH_MESSAGES, message.clone());
    }
    if let Some(request) = view.request().filter(|_| view.shows_flash_messages) {
        let queue = flash_message_queue(extbase, request)?;
        let fluid = extbase.services().fluid();
        let messages = &fluid.services().flash_messages;
        for message in messages.get_all_messages_and_flush(&queue)? {
            shell.flash_messages.enqueue(&queue, message);
        }
        template.flash_message_queue = queue;
    }
    if let Some(request) = view.request().cloned() {
        let extbase = extbase.clone();
        template.prepare_context = Some(Box::new(move |context| {
            attach_request(&extbase, &request, context).map_err(from_extbase_error)
        }));
    }
    let response = template
        .render_response(Some(&view.template), None, view.variables.clone())
        .map_err(to_extbase_error)?;
    Ok(response.body.into_bytes())
}
