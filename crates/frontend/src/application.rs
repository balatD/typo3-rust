//! `TYPO3\CMS\Frontend\Http\Application` with the frontend middleware stack.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use typo3_extbase::middleware::FrontendMiddleware;
use typo3_page::{Context, DateTimeAspect, UserAspect};
use typo3_page_renderer::{MetaTagManagerRegistry, PageRenderer};

use crate::Error;
use crate::event::listener_error;
use crate::http::{Response, ServerRequest};
use crate::instance::Instance;
use crate::middleware;
use crate::pipeline::{FrontendRequest, Scope};
use crate::request_handler;

/// The values PHP takes from globals and random sources for one request.
#[derive(Debug, Clone)]
pub struct RequestGlobals {
    /// `$GLOBALS['EXEC_TIME']`, also `SIM_EXEC_TIME`.
    pub exec_time: i64,
    /// `$GLOBALS['SIM_ACCESS_TIME']`: the time rounded down to the minute.
    pub sim_access_time: i64,
    /// `time()` while the response is produced.
    pub now: i64,
    /// `microtime(true)`, for the login rate limit.
    pub microtime: f64,
    /// Whether `UserSessionManager::collectGarbage()` runs (PHP: `rand(0, 99) < 1`).
    pub collect_garbage: bool,
    pub request_id: RequestId,
}

impl RequestGlobals {
    /// Globals for a request at `time` with the given request id.
    pub fn at(time: i64, request_id: RequestId) -> Self {
        Self {
            exec_time: time,
            sim_access_time: time - time % 60,
            now: time,
            microtime: time as f64,
            collect_garbage: false,
            request_id,
        }
    }
}

/// `TYPO3\CMS\Core\Core\RequestId`: the short id error pages show and the CSP nonce value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestId {
    /// `(string)$requestId`, 13 hexadecimal characters.
    pub short: String,
    /// The value of `$requestId->nonce`.
    pub nonce: String,
}

/// A frontend middleware: its identifier in `RequestMiddlewares.php` and its `process()`.
pub(crate) struct Middleware {
    pub identifier: &'static str,
    /// The package registering it, if not a core one that is always active.
    pub package: Option<&'static str>,
    pub process:
        for<'a, 'n> fn(&Scope<'a>, FrontendRequest<'a>, Next<'n, 'a>) -> Result<Response, Error>,
}

/// A middleware of the core, or one of an extension with its identifier.
enum Step {
    Core(&'static Middleware),
    Extension(String, FrontendMiddleware),
}

/// The handler a middleware passes the request on to.
pub(crate) type Next<'n, 'a> = &'n dyn Fn(FrontendRequest<'a>) -> Result<Response, Error>;

/// The frontend application of a booted instance.
pub struct Application<'i> {
    instance: &'i Instance,
}

impl<'i> Application<'i> {
    pub fn new(instance: &'i Instance) -> Self {
        Self { instance }
    }

    /// The identifiers of the middleware stack from the outermost to the innermost.
    pub fn middlewares(&self) -> Vec<String> {
        let identifier = |step: Step| match step {
            Step::Core(middleware) => middleware.identifier.to_string(),
            Step::Extension(identifier, _) => identifier,
        };
        self.stack().into_iter().map(identifier).collect()
    }

    /// The middlewares of the active packages. Those of extensions come right before the one of the
    /// core that follows them; nothing an extension registers moves or disables those of the core.
    fn stack(&self) -> Vec<Step> {
        let core = middleware::STACK.iter().filter(|middleware| {
            middleware
                .package
                .is_none_or(|package| self.instance.packages.is_active(package))
        });
        let mut stack: Vec<Step> = core.map(Step::Core).collect();
        let settings = self.instance.extbase();
        let mut after = 0;
        for (identifier, class) in &settings.middlewares {
            let is_core = |step: &Step| match step {
                Step::Core(middleware) => middleware.identifier == identifier,
                Step::Extension(..) => false,
            };
            if let Some(position) = stack.iter().position(is_core) {
                after = after.max(position + 1);
            } else if let Some(process) = settings.registry.frontend_middleware(class) {
                stack.insert(after, Step::Extension(identifier.clone(), process));
                after += 1;
            }
        }
        stack
    }

    /// `handle()`: initializes the context (`initializeContext()`) and runs the request
    /// through the middlewares and the `RequestHandler`.
    pub fn handle(
        &self,
        request: ServerRequest,
        globals: RequestGlobals,
    ) -> Result<Response, Error> {
        typo3_php::datetime::set_default_timezone(self.instance.timezone);
        let scope = Scope::new(self.instance, globals)?;
        let mut response = dispatch(&scope, &self.stack(), FrontendRequest::new(request));
        if let Ok(response) = &mut response {
            response.problems.extend(scope.reports.take());
            if let Some(user) = &*scope.backend_user.borrow() {
                response.problems.extend_from_slice(user.ts_config_reports());
            }
        }
        // A listener failed where its error could not be returned
        match self.instance.events.take_failure() {
            Some(error) => Err(listener_error(error)),
            None => response,
        }
    }
}

impl<'a> Scope<'a> {
    fn new(instance: &'a Instance, globals: RequestGlobals) -> Result<Self, Error> {
        let page_renderer = PageRenderer::new(
            instance.resources.clone(),
            Rc::new(Vec::new()),
            MetaTagManagerRegistry::with_default_managers(instance.packages.is_active("seo")),
        )
        .map_err(crate::page_renderer_error)?;
        Ok(Scope {
            instance,
            context: RefCell::new(initial_context(instance, &globals)),
            globals,
            cache_instruction: Default::default(),
            cache_collector: Default::default(),
            cache_entry: RefCell::new(None),
            propagated: RefCell::new(None),
            page_renderer: Rc::new(RefCell::new(page_renderer)),
            backend_user: RefCell::new(None),
            frontend_user: RefCell::new(None),
            security: Default::default(),
            form_protection_token: RefCell::new(None),
            preview: Cell::new(false),
            policy_bag: RefCell::new(None),
            reports: RefCell::default(),
            replaces_cacheable_page: Cell::new(false),
            is_debug: Default::default(),
            policy_mutations: Default::default(),
        })
    }
}

/// `Application::handle()` for the request of an error page, which the original runs with the services
/// of the request it answers: a new `Context` apart from the aspects `initializeContext()` leaves, and
/// the page renderer after `reset()`.
pub(crate) fn sub_request<'a>(
    scope: &Scope<'a>,
    request: FrontendRequest<'a>,
) -> Result<Response, Error> {
    scope.page_renderer.borrow_mut().reset();
    let context = Context {
        language: scope.context.borrow().language.clone(),
        ..initial_context(scope.instance, &scope.globals)
    };
    let inner = Scope {
        context: RefCell::new(context),
        cache_instruction: scope.cache_instruction.clone(),
        page_renderer: scope.page_renderer.clone(),
        security: scope.security.clone(),
        preview: scope.preview.clone(),
        policy_mutations: scope.policy_mutations.clone(),
        is_debug: scope.is_debug.clone(),
        ..Scope::new(scope.instance, scope.globals.clone())?
    };
    let stack = Application::new(scope.instance).stack();
    let mut response = dispatch(&inner, &stack, request)?;
    let mut reports = scope.reports.borrow_mut();
    reports.append(&mut response.problems);
    reports.extend(inner.reports.take());
    Ok(response)
}

/// `initializeContext()`.
fn initial_context(instance: &Instance, globals: &RequestGlobals) -> Context {
    Context {
        date: DateTimeAspect {
            timestamp: globals.exec_time,
        },
        frontend_user: UserAspect {
            group_ids: vec![0, -1],
        },
        events: instance.events.clone(),
        ..Context::default()
    }
}

fn dispatch<'a>(
    scope: &Scope<'a>,
    stack: &[Step],
    request: FrontendRequest<'a>,
) -> Result<Response, Error> {
    match stack.split_first() {
        Some((Step::Core(middleware), inner)) => {
            let next = |request: FrontendRequest<'a>| dispatch(scope, inner, request);
            (middleware.process)(scope, request, &next)
        }
        Some((Step::Extension(_, process), inner)) => {
            match middleware::extension::process(scope, &request, process)? {
                Some(response) => Ok(response),
                None => dispatch(scope, inner, request),
            }
        }
        None => request_handler::handle(scope, request),
    }
}
