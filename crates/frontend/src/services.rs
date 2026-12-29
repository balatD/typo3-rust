//! The services of the instance and the request that content rendering needs besides the
//! plain values of [`crate::Request`]: database, TCA, sites and routing, the `Context`, the
//! page renderer and Fluid. Upstream they come from the DI container and request attributes.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

use typo3_core::{Environment, PackageManager, Tca};
use typo3_database::Connection;
use typo3_page::{Context, Globals, LanguageAspect, PageRepository};
use typo3_page_renderer::{PageRenderer, PageTitleProviderManager, SystemResources};
use typo3_routing::PageArguments;
use typo3_site::{Site, SiteLanguage, Sites};

use crate::Error;

/// The `frontend.page.information` attribute beyond what [`crate::PageInformation`] carries.
#[derive(Debug, Clone, Default)]
pub struct PageDetails {
    /// `getMountPoint()`, the `MP` parameter of the page.
    pub mount_point: String,
    /// `getRootLine()` as records, from the page up to the tree root.
    pub root_line: Vec<typo3_page::Record>,
    pub page_record: typo3_page::Record,
}

/// What content objects, typolink, data processors and Fluid views read from the instance and
/// the request.
pub struct Services {
    pub environment: Environment,
    pub packages: PackageManager,
    pub connection: Rc<Connection>,
    pub tca: Rc<Tca>,
    pub sites: Rc<Sites>,
    pub set_registry: Rc<typo3_site::SetRegistry>,
    pub routing: typo3_routing::Configuration,
    /// The `Context` singleton as the request handler sees it.
    pub context: Context,
    pub globals: Globals,
    /// `$GLOBALS['TYPO3_CONF_VARS']['FE']`.
    pub frontend: typo3_php::Array,
    /// `$GLOBALS['TYPO3_CONF_VARS']['SYS']`.
    pub system: typo3_php::Array,
    /// `$GLOBALS['TYPO3_CONF_VARS']['BE']`.
    pub(crate) backend: typo3_php::Array,
    pub(crate) application_context: String,
    pub(crate) hash: typo3_authentication::security::HashService,
    pub(crate) page_cache: crate::PageCache,
    pub(crate) rate_limits: Rc<RefCell<typo3_authentication::rate_limiter::Storage>>,
    pub(crate) extbase_settings: Rc<crate::extbase::ExtbaseSettings>,
    /// The Extbase of the request, created on first use.
    pub(crate) extbase: OnceCell<Rc<typo3_extbase::Extbase>>,
    /// The response of [`Error::Propagate`].
    pub(crate) propagated: RefCell<Option<typo3_extbase::Propagation>>,
    /// `Response::delay`.
    pub(crate) delay: Cell<u32>,
    /// `Response::problems`.
    pub(crate) problems: RefCell<Vec<String>>,
    /// The content elements that are left out; `None` when they are not.
    pub(crate) left_out: Option<crate::left_out::LeftOut>,
    /// The mutations of the `PolicyRegistry`.
    pub(crate) policy_mutations: Rc<RefCell<Vec<typo3_csp::Mutation>>>,
    /// The link leads to the page of `typolinkLinkAccessRestrictedPages` now.
    pub(crate) links_to_login: Cell<bool>,
    /// Links do not keep the mount point of the current page.
    pub(crate) ignores_mount_point: Cell<bool>,
    /// The request as events have it; `None` outside of the request pipeline.
    pub server_request: Option<crate::ServerRequest>,
    /// The address of the request an error page answers (`originalRequest`).
    pub(crate) original_uri: Option<String>,
    pub resources: Rc<SystemResources>,
    pub page_renderer: Rc<RefCell<PageRenderer>>,
    pub page_titles: Rc<RefCell<PageTitleProviderManager>>,
    /// The `site` attribute.
    pub site: Option<Rc<Site>>,
    /// The `language` attribute.
    pub language: Option<SiteLanguage>,
    /// The `routing` attribute.
    pub page_arguments: Option<PageArguments>,
    pub page: PageDetails,
    /// The conditions environment of `limitToPages` in route enhancers.
    pub conditions: typo3_condition::Environment,
    /// "request", "site" and "siteLanguage" of conditions.
    pub(crate) condition_variables: typo3_php::Array,
    /// FAL settings of the instance; `None` without FAL.
    pub fal_settings: Option<Rc<crate::fal::FalSettings>>,
    /// The FAL of the request, created on first use.
    pub(crate) fal: OnceCell<Rc<crate::fal::FrontendFal>>,
    /// `$GLOBALS['TYPO3_CONF_VARS']['BE']['lockRootPath']`, for the HTML sanitizer.
    pub(crate) lock_root_paths: Vec<String>,
    /// The runtime cache of menus (`isSubMenu()` decisions).
    pub(crate) menu_cache: RefCell<std::collections::HashMap<String, bool>>,
    /// The page TSconfig of the current page, created on first use.
    pub(crate) page_ts_config: OnceCell<Rc<typo3_typoscript::TypoScriptArray>>,
    /// The TCA schemata of records created during the request.
    pub(crate) schemata: crate::record::Schemata,
    /// What the Fluid views of all requests share; `None` renders without Fluid.
    pub(crate) fluid_instance: Option<Rc<crate::fluid::FluidInstance>>,
    /// The Fluid services, created on first use.
    pub(crate) fluid: OnceCell<Rc<crate::fluid::FluidServices>>,
}

/// What a request adds to the services of the instance.
pub struct RequestServices {
    pub context: Context,
    pub globals: Globals,
    pub conditions: typo3_condition::Environment,
    pub condition_variables: typo3_php::Array,
    pub page_renderer: Rc<RefCell<PageRenderer>>,
    pub page_titles: Rc<RefCell<PageTitleProviderManager>>,
    pub site: Option<Rc<Site>>,
    pub language: Option<SiteLanguage>,
    pub page_arguments: Option<PageArguments>,
    pub page: PageDetails,
}

impl Services {
    /// The services of a request on an instance.
    pub fn new(instance: &crate::Instance, request: RequestServices) -> Self {
        Services {
            environment: instance.environment.clone(),
            packages: instance.packages.clone(),
            connection: instance.connection.clone(),
            tca: instance.shared_tca.clone(),
            sites: instance.sites().clone(),
            set_registry: instance.set_registry.clone(),
            routing: instance.routing.clone(),
            conditions: request.conditions,
            condition_variables: request.condition_variables,
            context: request.context,
            globals: request.globals,
            frontend: instance.frontend.clone(),
            system: instance.system.clone(),
            backend: instance.backend.clone(),
            application_context: instance.application_context.clone(),
            hash: instance.hash.clone(),
            page_cache: instance.page_cache.clone(),
            rate_limits: instance.rate_limits.clone(),
            extbase_settings: instance.extbase(),
            extbase: OnceCell::new(),
            propagated: RefCell::new(None),
            delay: Cell::default(),
            problems: RefCell::default(),
            left_out: instance.skips_unsupported_content.then(Default::default),
            policy_mutations: Rc::default(),
            links_to_login: Cell::default(),
            ignores_mount_point: Cell::default(),
            server_request: None,
            original_uri: None,
            resources: instance.resources.clone(),
            page_renderer: request.page_renderer,
            page_titles: request.page_titles,
            site: request.site,
            language: request.language,
            page_arguments: request.page_arguments,
            page: request.page,
            fal_settings: instance.fal_settings(),
            fal: OnceCell::new(),
            lock_root_paths: crate::fal::lock_root_paths(&instance.backend),
            menu_cache: RefCell::new(std::collections::HashMap::new()),
            page_ts_config: OnceCell::new(),
            schemata: crate::record::Schemata::default(),
            fluid_instance: instance.fluid().ok(),
            fluid: OnceCell::new(),
        }
    }

    /// The services of content rendered outside of the request pipeline (tests): a new page
    /// renderer, the given context, no site and no page.
    pub fn standalone(instance: &crate::Instance, context: Context) -> Result<Self, Error> {
        let page_renderer = PageRenderer::new(
            instance.resources.clone(),
            Rc::new(Vec::new()),
            typo3_page_renderer::MetaTagManagerRegistry::with_default_managers(
                instance.packages.is_active("seo"),
            ),
        )
        .map_err(crate::page_renderer_error)?;
        let globals = Globals {
            sim_exec_time: context.date.timestamp,
            sim_access_time: context.date.access_time(),
            enable_mount_pids: instance.fe_flag("enable_mount_pids"),
            hide_pages_if_not_translated_by_default: instance
                .fe_flag("hidePagesIfNotTranslatedByDefault"),
        };
        Ok(Self::new(
            instance,
            RequestServices {
                conditions: crate::conditions::request_environment(instance, &context, None, None),
                condition_variables: typo3_php::Array::new(),
                context,
                globals,
                page_renderer: Rc::new(RefCell::new(page_renderer)),
                page_titles: Rc::new(RefCell::new(PageTitleProviderManager::new(false))),
                site: None,
                language: None,
                page_arguments: None,
                page: PageDetails::default(),
            },
        ))
    }

    /// `GeneralUtility::makeInstance(PageRepository::class)` with the request's context.
    pub fn page_repository(&self) -> PageRepository<'_> {
        PageRepository::new(
            &self.connection,
            &self.tca,
            self.context.clone(),
            self.globals,
        )
    }

    /// A page repository with another language aspect (`PageLinkBuilder` and menus).
    pub fn page_repository_for_language(&self, language: LanguageAspect) -> PageRepository<'_> {
        let mut context = self.context.clone();
        context.language = language;
        PageRepository::new(&self.connection, &self.tca, context, self.globals)
    }

    /// A page repository with another context.
    pub fn page_repository_with(&self, context: Context) -> PageRepository<'_> {
        PageRepository::new(&self.connection, &self.tca, context, self.globals)
    }

    /// Runs `f` with the routing environment: sites, database, configuration, the context and
    /// `limitToPages` decided by `typo3-condition`.
    pub fn with_routing<R>(&self, f: impl FnOnce(typo3_routing::Environment<'_>) -> R) -> R {
        let evaluator = typo3_condition::routing_evaluator(&self.conditions);
        f(typo3_routing::Environment {
            connection: &self.connection,
            tca: &self.tca,
            sites: &self.sites,
            context: &self.context,
            globals: self.globals,
            configuration: &self.routing,
            limit_to_pages: Some(&evaluator),
        })
    }

    /// The language of the request, falling back to the site's default language.
    pub fn language_or_default(&self) -> Option<SiteLanguage> {
        self.language.clone().or_else(|| {
            self.site
                .as_ref()
                .and_then(|s| s.default_language().cloned())
        })
    }

    /// `$GLOBALS['TYPO3_CONF_VARS']['FE'][...]`.
    pub(crate) fn fe(&self, path: &[&str]) -> Option<&typo3_php::Value> {
        crate::bridge::php_path(&self.frontend, path)
    }

    /// `date_default_timezone_get()` by its name.
    pub(crate) fn time_zone(&self) -> String {
        typo3_php::datetime::default_timezone().name()
    }

    /// `$GLOBALS['TYPO3_CONF_VARS']['SYS'][...]`.
    pub(crate) fn sys(&self, path: &[&str]) -> Option<&typo3_php::Value> {
        crate::bridge::php_path(&self.system, path)
    }
}

pub(crate) fn database_error(error: typo3_database::Error) -> Error {
    Error::exception(error.code, error.message)
}

pub(crate) fn page_error(error: typo3_page::Error) -> Error {
    crate::page_information::page_error(error)
}
