//! The request as it travels through the middlewares: the server request with its
//! attributes, and the request-scoped services PHP shares through the container.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use typo3_authentication::FrontendUser;
use typo3_page::{Globals, PageRepository};
use typo3_page_renderer::PageRenderer;
use typo3_routing::PageArguments;
use typo3_site::uri::Uri;
use typo3_site::{Site, SiteLanguage};
use typo3_typoscript::FrontendTypoScript;

use crate::NormalizedParams;
use crate::application::RequestGlobals;
pub(crate) use crate::event::PageInformation;
use crate::http::ServerRequest;
use crate::instance::Instance;
use crate::page_cache::{CacheDataCollector, CacheInstruction, CachedPage};

/// The `routing` attribute before `PageResolver`: `SiteRouteResult`.
#[derive(Debug, Clone)]
pub(crate) struct SiteRoute {
    pub uri: Uri,
    pub language: Option<SiteLanguage>,
    pub tail: String,
}

/// A server request with the attributes the middlewares add.
#[derive(Clone)]
pub(crate) struct FrontendRequest<'a> {
    pub server: ServerRequest,
    pub normalized_params: Option<NormalizedParams>,
    /// The `site` attribute; `None` for `NullSite` (and before `SiteResolver`).
    pub site: Option<&'a Site>,
    pub language: Option<SiteLanguage>,
    pub site_route: Option<SiteRoute>,
    /// The `routing` attribute once `PageResolver` replaced the site route.
    pub page_arguments: Option<PageArguments>,
    pub page_information: Option<Rc<PageInformation>>,
    pub typoscript: Option<Rc<FrontendTypoScript>>,
    /// The page cache identifier, and the page if it was in the cache.
    pub page_cache_identifier: String,
    pub cached_page: Option<Rc<CachedPage>>,
    /// The address of the `originalRequest` attribute, which the request of an error page has.
    pub original_uri: Option<Uri>,
    /// The error pages this request is part of: status and address.
    pub error_pages: Vec<(u16, String)>,
}

impl<'a> FrontendRequest<'a> {
    pub fn new(server: ServerRequest) -> Self {
        Self {
            server,
            normalized_params: None,
            site: None,
            language: None,
            site_route: None,
            page_arguments: None,
            page_information: None,
            typoscript: None,
            page_cache_identifier: String::new(),
            cached_page: None,
            original_uri: None,
            error_pages: Vec::new(),
        }
    }

    /// `$request->getAttribute('language') ?? $site->getDefaultLanguage()`.
    pub fn language_or_default(&self) -> Option<SiteLanguage> {
        self.language
            .clone()
            .or_else(|| self.site.and_then(|site| site.default_language().cloned()))
    }
}

/// The per-request services and mutable state PHP keeps in shared objects: the `Context`
/// singleton, `CacheInstruction`, the cache data collector, `PageRenderer` and `RequestId`.
pub(crate) struct Scope<'a> {
    pub instance: &'a Instance,
    pub globals: RequestGlobals,
    pub context: RefCell<typo3_page::Context>,
    pub cache_instruction: CacheInstruction,
    pub cache_collector: Rc<RefCell<CacheDataCollector>>,
    /// The deferred page cache entry with its identifier.
    pub cache_entry: RefCell<Option<(String, CachedPage)>>,
    /// The response of [`Error::Propagate`].
    pub propagated: RefCell<Option<crate::Response>>,
    pub page_renderer: Rc<RefCell<PageRenderer>>,
    /// `$GLOBALS['BE_USER']` when a backend user previews the frontend.
    pub backend_user: RefCell<Option<typo3_authentication::BackendUser>>,
    /// The `frontend.user` attribute once the authentication middleware has set it.
    pub frontend_user: RefCell<Option<Rc<RefCell<FrontendUser>>>>,
    /// The `security` aspect and form protection state the authentication context needs.
    pub security: Rc<RefCell<typo3_authentication::security::SecurityAspect>>,
    pub form_protection_token: RefCell<Option<String>>,
    /// The `frontend.preview` aspect: a backend user sees a hidden page.
    pub preview: Cell<bool>,
    /// `csp.policyBag` of a request whose response gets a Content Security Policy.
    pub policy_bag: RefCell<Option<crate::middleware::csp::PolicyBag>>,
    /// What middlewares of extensions report to the administrator.
    pub reports: RefCell<Vec<String>>,
    /// An error page takes the place of a page that would be cached as a whole.
    pub replaces_cacheable_page: Cell<bool>,
    /// `config.debug` of a page of this request, which the time tracker keeps.
    pub is_debug: Rc<Cell<bool>>,
    /// The mutations of the `PolicyRegistry`.
    pub policy_mutations: Rc<RefCell<Vec<typo3_csp::Mutation>>>,
}

impl<'a> Scope<'a> {
    /// The authentication context of the request.
    pub fn auth(&self, remote_address: &'a str) -> typo3_authentication::Context<'_> {
        let instance = self.instance;
        typo3_authentication::Context {
            database: typo3_authentication::Database {
                connection: &instance.connection,
                tca: &instance.tca,
            },
            backend: &instance.backend,
            system: &instance.system,
            frontend: &instance.frontend,
            hash: &instance.hash,
            environment: &instance.environment,
            packages: &instance.packages,
            tca: &instance.tca,
            application_context: &instance.application_context,
            env: &instance.env,
            exec_time: self.globals.exec_time,
            now: self.globals.now,
            remote_address,
            log_ip: String::new(),
            security: &self.security,
            form_protection_token: &self.form_protection_token,
            events: &instance.events,
        }
    }

    /// Whether the `backend.user` aspect has a logged-in user.
    pub fn is_backend_user_logged_in(&self) -> bool {
        self.backend_user
            .borrow()
            .as_ref()
            .is_some_and(typo3_authentication::BackendUser::is_logged_in)
    }

    /// The conditions environment with the current context and users.
    pub fn condition_environment(&self) -> typo3_condition::Environment {
        let frontend_user = self.frontend_user.borrow().clone();
        let mut context = self.context.borrow().clone();
        // `DefaultProvider` is a shared service from before a preview changes the time
        context.date.timestamp = self.globals.exec_time;
        crate::conditions::request_environment(
            self.instance,
            &context,
            self.backend_user.borrow().as_ref(),
            frontend_user.as_ref().map(|user| user.borrow()).as_deref(),
        )
    }

    /// `$GLOBALS['SIM_ACCESS_TIME']`, which a preview changes.
    pub fn access_time(&self) -> i64 {
        self.context.borrow().date.access_time()
    }

    /// The `$GLOBALS` values `PageRepository` and `RootlineUtility` read.
    pub fn page_globals(&self) -> Globals {
        Globals {
            sim_exec_time: self.context.borrow().date.timestamp,
            sim_access_time: self.access_time(),
            enable_mount_pids: self.instance.fe_flag("enable_mount_pids"),
            hide_pages_if_not_translated_by_default: self
                .instance
                .fe_flag("hidePagesIfNotTranslatedByDefault"),
        }
    }

    /// `GeneralUtility::makeInstance(PageRepository::class)` with the current context.
    pub fn page_repository(&self) -> PageRepository<'a> {
        PageRepository::new(
            &self.instance.connection,
            &self.instance.tca,
            self.context.borrow().clone(),
            self.page_globals(),
        )
    }
}
