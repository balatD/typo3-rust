//! The services of the instance and the request that content rendering needs besides the
//! plain values of [`crate::Request`]: database, TCA, sites and routing, the `Context`, the
//! page renderer and Fluid. Upstream they come from the DI container and request attributes.

use std::cell::{OnceCell, RefCell};
use std::rc::Rc;

use typo3_core::{Environment, PackageManager, Tca};
use typo3_database::Connection;
use typo3_page::{Context, Globals, LanguageAspect, PageRepository};
use typo3_page_renderer::{PageRenderer, PageTitleProviderManager, SystemResources};
use typo3_routing::PageArguments;
use typo3_site::{Site, SiteLanguage, Sites};

use crate::Error;
use crate::resources::FileResources;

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
    pub routing: typo3_routing::Configuration,
    /// The `Context` singleton as the request handler sees it.
    pub context: Context,
    pub globals: Globals,
    /// `$GLOBALS['TYPO3_CONF_VARS']['FE']`.
    pub frontend: typo3_php::Array,
    /// `$GLOBALS['TYPO3_CONF_VARS']['SYS']`.
    pub system: typo3_php::Array,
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
    /// FAL as far as the frontend uses it; the host plugs in an implementation.
    pub files: Rc<dyn FileResources>,
    /// `$GLOBALS['TYPO3_CONF_VARS']['BE']['lockRootPath']`, for the HTML sanitizer.
    pub(crate) lock_root_paths: Vec<String>,
    /// The runtime cache of menus (`isSubMenu()` decisions).
    pub(crate) menu_cache: RefCell<std::collections::HashMap<String, bool>>,
    /// The TCA schemata of records created during the request.
    pub(crate) schemata: crate::record::Schemata,
    /// What the Fluid views of all requests share; `None` renders without Fluid.
    pub(crate) fluid_instance: Option<Rc<crate::fluid::FluidInstance>>,
    /// The Fluid services, created on first use.
    pub(crate) fluid: OnceCell<Rc<crate::fluid::FluidServices>>,
}

impl Services {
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
