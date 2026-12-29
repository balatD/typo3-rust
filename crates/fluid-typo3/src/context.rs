//! TYPO3's rendering context: the services and request the ViewHelpers read (the DI container
//! and request attributes upstream) and `RenderingContextFactory::create()`.

use std::cell::RefCell;
use std::rc::Rc;

use indexmap::IndexMap;
use typo3_core::{Environment, PackageManager, Tca};
use typo3_database::Connection;
use typo3_fluid::{RenderingContext, TemplatePaths, TemplateView, ViewHelperRegistry};
use typo3_localization::{Locale, Localization};
use typo3_page_renderer::{
    PageRenderer, PageTitleProviderManager, Request as ResourceRequest, SystemResources, UrlConfig,
};
use typo3_php::{Array, Key, Value};
use typo3_site::{Site, SiteLanguage};

use crate::icon::IconFactory;
use crate::messaging::FlashMessageService;
use crate::{Exception, Result};

/// `ApplicationType` of a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplicationType {
    Frontend,
    Backend,
}

/// The `normalizedParams` attribute, as far as the ViewHelpers read it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NormalizedParams {
    /// `getRequestUri()`, e.g. "/typo3/module/web/layout?id=1".
    pub request_uri: String,
    /// `getSiteUrl()`, e.g. "https://example.com/".
    pub site_url: String,
    /// `getSitePath()`, e.g. "/".
    pub site_path: String,
}

/// The `frontend.typoscript` attribute: setup and config arrays (with dotted keys), shared
/// because every view of a page request gets them.
#[derive(Debug, Clone, Default)]
pub struct FrontendTypoScript {
    pub setup: Rc<Array>,
    /// The constants, with dotted keys.
    pub settings: Rc<Array>,
    pub config: Rc<Array>,
}

/// The PSR-7 request of the rendering context (`ServerRequestInterface` attribute), which
/// also stands for `$GLOBALS['TYPO3_REQUEST']`. Extbase requests have an [`ExtbaseAttribute`].
#[derive(Debug, Clone)]
pub struct Request {
    pub application_type: ApplicationType,
    /// The request URI.
    pub uri: String,
    pub query_params: Array,
    pub parsed_body: Option<Array>,
    pub normalized_params: NormalizedParams,
    /// The `site` attribute.
    pub site: Option<Rc<Site>>,
    /// The `language` attribute.
    pub language: Option<SiteLanguage>,
    /// The page id of the `routing` attribute (`PageArguments`) of frontend requests.
    pub page_id: Option<i64>,
    /// The route arguments of the `routing` attribute (`PageArguments`); its query arguments
    /// are taken from `query_params`.
    pub page_arguments: Array,
    /// The `_identifier` of the backend `route` attribute.
    pub route: Option<String>,
    /// The identifier of the backend `module` attribute.
    pub module: Option<String>,
    pub typoscript: Option<FrontendTypoScript>,
}

impl Request {
    pub fn is_frontend(&self) -> bool {
        self.application_type == ApplicationType::Frontend
    }

    pub fn is_backend(&self) -> bool {
        self.application_type == ApplicationType::Backend
    }

    /// What the resource publisher reads of the request.
    pub fn resource_request(&self) -> ResourceRequest {
        ResourceRequest {
            site_path: self.normalized_params.site_path.clone(),
            site_url: self.normalized_params.site_url.clone(),
            typoscript: self.typoscript.as_ref().map(|typoscript| {
                let config = |name: &str| {
                    typoscript
                        .config
                        .get(&Key::from(name))
                        .map(crate::php::value_to_string)
                        .transpose()
                        .ok()
                        .flatten()
                        .unwrap_or_default()
                };
                UrlConfig {
                    abs_ref_prefix: config("absRefPrefix"),
                    force_absolute_urls: typoscript
                        .config
                        .get(&Key::from("forceAbsoluteUrls"))
                        .is_some_and(Value::to_bool),
                }
            }),
        }
    }

    /// `DocType::createFromRequest()->isXmlCompliant()`.
    pub fn is_xml_compliant(&self) -> bool {
        let doctype = self
            .typoscript
            .as_ref()
            .and_then(|typoscript| typoscript.config.get(&Key::from("doctype")))
            .and_then(|value| crate::php::value_to_string(value).ok());
        match doctype {
            Some(doctype) if self.is_frontend() => {
                typo3_page_renderer::DocType::from_configuration_key(&doctype).is_xml_compliant()
            }
            _ => false,
        }
    }
}

/// The `frontend.user` aspect of the `Context`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FrontendUser {
    /// The uid, 0 when nobody is logged in.
    pub id: i64,
    /// `getGroupIds()`, including the pseudo groups -1 and -2 or 0.
    pub group_ids: Vec<i64>,
    pub group_names: Vec<String>,
}

impl FrontendUser {
    pub fn is_logged_in(&self) -> bool {
        self.id > 0
    }
}

/// `$GLOBALS['BE_USER']`: the record of the logged-in backend user and its groups.
#[derive(Debug, Clone, Default)]
pub struct BackendUser {
    /// `->user`, the `be_users` row.
    pub user: Array,
    /// `->userGroups`: the `be_groups` rows with at least uid and title.
    pub user_groups: Vec<Array>,
}

impl BackendUser {
    pub fn uid(&self) -> i64 {
        self.user
            .get(&Key::from("uid"))
            .map(crate::php::to_int)
            .unwrap_or_default()
    }

    /// `isAdmin()`.
    pub fn is_admin(&self) -> bool {
        self.uid() > 0
            && self
                .user
                .get(&Key::from("admin"))
                .is_some_and(|admin| crate::php::to_int(admin) & 1 == 1)
    }

    /// `->user['lang']`.
    pub fn lang(&self) -> String {
        self.user
            .get(&Key::from("lang"))
            .map(|lang| crate::php::value_to_string(lang).unwrap_or_default())
            .unwrap_or_default()
    }
}

/// The parts of `$GLOBALS['TYPO3_CONF_VARS']` and `Environment` the ViewHelpers read.
#[derive(Debug, Clone)]
pub struct Configuration {
    /// `SYS.ddmmyy`.
    pub ddmmyy: String,
    /// `SYS.sitename`.
    pub sitename: String,
    /// `SYS.features`.
    pub features: IndexMap<String, bool>,
    /// The ViewHelper namespaces: the `Configuration/Fluid/Namespaces.php` of the active
    /// packages merged with `SYS.fluid.namespaces` (see [`fluid_namespaces`]).
    pub namespaces: IndexMap<String, Vec<String>>,
    /// `Environment::isCli()`, which selects the plain text flash message renderer.
    pub is_cli: bool,
}

impl Default for Configuration {
    fn default() -> Self {
        Self {
            ddmmyy: "Y-m-d".into(),
            sitename: "TYPO3".into(),
            features: IndexMap::new(),
            namespaces: IndexMap::new(),
            is_cli: false,
        }
    }
}

/// The `Configuration/Fluid/Namespaces.php` files of the system extensions, by package key.
pub fn sysext_namespaces(package_key: &str) -> &'static [(&'static str, &'static [&'static str])] {
    match package_key {
        "fluid" => &[(
            "f",
            &[
                "TYPO3Fluid\\Fluid\\ViewHelpers",
                "TYPO3\\CMS\\Fluid\\ViewHelpers",
            ],
        )],
        "core" => &[("core", &["TYPO3\\CMS\\Core\\ViewHelpers"])],
        "form" => &[("formvh", &["TYPO3\\CMS\\Form\\ViewHelpers"])],
        "adminpanel" => &[("f", &["TYPO3\\CMS\\Adminpanel\\ViewHelpers\\Fluid"])],
        _ => &[],
    }
}

/// `ViewHelperResolverFactory::create()`'s namespaces: the `Namespaces.php` of the active
/// packages in loading order (`array_merge_recursive()`), then `SYS.fluid.namespaces`.
pub fn fluid_namespaces(
    packages: &PackageManager,
    configured: &IndexMap<String, Vec<String>>,
) -> IndexMap<String, Vec<String>> {
    let mut namespaces: IndexMap<String, Vec<String>> = IndexMap::new();
    for package in &packages.active {
        for (identifier, list) in sysext_namespaces(&package.key) {
            namespaces
                .entry((*identifier).to_string())
                .or_default()
                .extend(list.iter().map(|n| (*n).to_string()));
        }
    }
    for (identifier, list) in configured {
        namespaces
            .entry(identifier.clone())
            .or_default()
            .extend(list.iter().cloned());
    }
    namespaces
}

/// `TYPO3\CMS\Backend\Routing\UriBuilder::buildUriFromRoute()`, provided by the backend.
pub trait BackendUriBuilder {
    /// `reference_type` is `UriBuilder::ABSOLUTE_PATH` ("absolute") or `ABSOLUTE_URL` ("url");
    /// unknown routes fail with a `RouteNotFoundException`.
    fn build_uri_from_route(
        &self,
        name: &str,
        parameters: &Array,
        reference_type: &str,
    ) -> Result<String>;
}

/// The class of the exception unknown backend routes throw.
pub const ROUTE_NOT_FOUND_EXCEPTION: &str =
    "TYPO3\\CMS\\Backend\\Routing\\Exception\\RouteNotFoundException";

/// A typolink result (`LinkResultInterface`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LinkResult {
    pub url: String,
    pub link_text: String,
    /// `getAttributes()`: href, target, title, class and the other attributes, in order.
    pub attributes: Vec<(String, String)>,
}

/// Frontend typolink (`LinkFactory` and `ContentObjectRenderer::typoLink()`/`createUrl()`),
/// provided by the frontend; [`crate::link::RoutingLinkFactory`] covers page links.
pub trait LinkFactory {
    /// `LinkFactory::create()`; `Ok(None)` stands for an `UnableToLinkException`.
    fn create(
        &self,
        link_text: &str,
        configuration: &Array,
        request: &Request,
    ) -> Result<Option<LinkResult>>;

    /// `ContentObjectRenderer::typoLink()`.
    fn typo_link(
        &self,
        content: &str,
        configuration: &Array,
        request: Option<&Request>,
    ) -> Result<String>;

    /// `ContentObjectRenderer::createUrl()`.
    fn create_url(&self, configuration: &Array, request: Option<&Request>) -> Result<String>;
}

/// The `ContentObjectRenderer` calls of `f:cObject` and `f:format.html`, provided by the
/// frontend. `data`, `table` and `current` are what `start()` and `setCurrentVal()` get.
pub trait ContentObjectRenderer {
    /// `cObjGetSingle($name, $conf, $key)`.
    #[allow(clippy::too_many_arguments)]
    fn c_obj_get_single(
        &self,
        request: &Request,
        data: &Array,
        table: &str,
        current: Option<&Value>,
        name: &str,
        conf: &Array,
        key: &str,
    ) -> Result<String>;

    /// `parseFunc($value, null, $reference)`.
    fn parse_func(
        &self,
        request: Option<&Request>,
        data: &Array,
        table: &str,
        current: Option<&Value>,
        value: &str,
        reference: &str,
    ) -> Result<String>;

    /// `f:render.record`: `cObjGetSingle()` of the TypoScript object named like the table,
    /// with the record's data (`getRawRecord()->toArray(true)`).
    fn render_record(&self, request: &Request, table: &str, data: &Array) -> Result<String>;

    /// `ce:link.clickEnlarge`: `imageLinkWrap($content, $image, $configuration)` on a renderer
    /// started with the page record (or `data` of the template), the image as current file;
    /// `configuration` is the TypoScript array.
    fn image_link_wrap(
        &self,
        request: &Request,
        data: Option<&Array>,
        content: &str,
        image: &Value,
        configuration: &Array,
    ) -> Result<String> {
        let _ = (request, data, content, image, configuration);
        Err(crate::unsupported(
            "imageLinkWrap() of the content object renderer",
        ))
    }
}

/// The services of the instance and the current request that TYPO3's ViewHelpers use; upstream
/// they are injected from the DI container or read from globals.
pub struct Services {
    pub environment: Environment,
    pub packages: PackageManager,
    pub configuration: Configuration,
    pub tca: Rc<Tca>,
    pub localization: Rc<Localization>,
    pub resources: Rc<SystemResources>,
    pub icon_factory: Rc<IconFactory>,
    /// The page renderer with asset collector, meta tags, CSP hashes and nonce.
    pub page_renderer: Rc<RefCell<PageRenderer>>,
    /// The page title providers (`RecordTitleProvider` for `f:page.title`).
    pub page_titles: Rc<RefCell<PageTitleProviderManager>>,
    pub flash_messages: Rc<FlashMessageService>,
    /// The `date` aspect's timestamp (`$GLOBALS['EXEC_TIME']`).
    pub exec_time: i64,
    /// The time zone of `date_default_timezone_get()`, e.g. "UTC".
    pub timezone: String,
    pub frontend_user: FrontendUser,
    /// `$GLOBALS['BE_USER']`.
    pub backend_user: Option<BackendUser>,
    pub backend_uri_builder: Option<Rc<dyn BackendUriBuilder>>,
    pub link_factory: Option<Rc<dyn LinkFactory>>,
    pub content_object_renderer: Option<Rc<dyn ContentObjectRenderer>>,
    /// The database, for `be:avatar`.
    pub connection: Option<Rc<Connection>>,
}

impl Services {
    /// The services of a rendering context created by [`RenderingContextFactory`].
    pub fn of(context: &RenderingContext) -> Result<Rc<Services>> {
        context.attribute::<Services>().ok_or_else(|| {
            Exception::new(
                "RuntimeException",
                "The rendering context has no TYPO3 services; create it with RenderingContextFactory",
                0,
            )
        })
    }

    /// `Locales::createLocaleFromRequest()`.
    pub fn locale_from_request(&self, request: Option<&Request>) -> Locale {
        if let Some(request) = request.filter(|r| r.is_frontend()) {
            let language = request
                .language
                .as_ref()
                .map(SiteLanguage::typo3_language)
                .or_else(|| {
                    request
                        .site
                        .as_ref()
                        .and_then(|site| site.default_language())
                        .map(SiteLanguage::typo3_language)
                });
            if let Some(language) = language {
                return self.localization.locales.create_locale(&language, None);
            }
        }
        self.locale_from_user_preferences()
    }

    /// `LanguageServiceFactory::createFromUserPreferences($GLOBALS['BE_USER'])->getLocale()`.
    pub fn locale_from_user_preferences(&self) -> Locale {
        let lang = self.backend_user.as_ref().map(BackendUser::lang);
        self.localization
            .locales
            .create_locale_from_user_preferences(
                lang.as_deref().filter(|l| !crate::php::php_empty(l)),
            )
    }

    /// `$GLOBALS['LANG']` of a backend request: the language service of the backend user.
    pub fn backend_language_service(&self) -> typo3_localization::LanguageService<'_> {
        let locale = self.locale_from_user_preferences();
        self.localization
            .create_language_service(typo3_localization::LocaleArgument::Locale(&locale))
    }

    /// `Features::isFeatureEnabled()`.
    pub fn is_feature_enabled(&self, name: &str) -> bool {
        self.configuration
            .features
            .get(name)
            .copied()
            .unwrap_or(false)
    }
}

/// Template, layout and partial root paths as `RenderingContextFactory::create()` takes them;
/// keys sort the paths (`ArrayUtility::sortArrayWithIntegerKeys()`), "EXT:" paths resolve.
#[derive(Debug, Clone, Default)]
pub struct TemplatePathsArray {
    pub template_root_paths: Vec<(i64, String)>,
    pub layout_root_paths: Vec<(i64, String)>,
    pub partial_root_paths: Vec<(i64, String)>,
}

/// `RenderingContextFactory`: rendering contexts with TYPO3's ViewHelpers and namespaces.
pub struct RenderingContextFactory {
    services: Rc<Services>,
    registry: Rc<ViewHelperRegistry>,
}

impl RenderingContextFactory {
    pub fn new(services: Rc<Services>) -> Self {
        Self {
            services,
            registry: crate::view_helpers::registry(),
        }
    }

    pub fn services(&self) -> &Rc<Services> {
        &self.services
    }

    /// The ViewHelpers of the rendering contexts, to add those of extensions.
    pub fn registry(&self) -> &ViewHelperRegistry {
        &self.registry
    }

    /// `create($templatePathsArray, $request)`.
    pub fn create(&self, paths: &TemplatePathsArray, request: Option<Request>) -> RenderingContext {
        let context = RenderingContext::new(self.registry.clone());
        context.set_controller_name("Default");
        context.set_controller_action(Some("Default"));
        let resolver = context.view_helper_resolver();
        let mut namespaces = IndexMap::new();
        for (identifier, list) in &self.services.configuration.namespaces {
            namespaces.insert(
                identifier.clone(),
                Some(list.iter().map(|n| Some(n.clone())).collect()),
            );
        }
        resolver.set_namespaces(namespaces);
        let template_paths = TemplatePaths::new();
        let resolve = |paths: &[(i64, String)]| -> Vec<String> {
            let mut sorted = paths.to_vec();
            sorted.sort_by_key(|(key, _)| *key);
            sorted
                .into_iter()
                .map(|(_, path)| self.real_path(&path))
                .collect()
        };
        let set = |paths: &[(i64, String)], setter: &dyn Fn(&[&str])| {
            if !paths.is_empty() {
                let resolved = resolve(paths);
                let refs: Vec<&str> = resolved.iter().map(String::as_str).collect();
                setter(&refs);
            }
        };
        set(&paths.template_root_paths, &|p| {
            template_paths.set_template_root_paths(p)
        });
        set(&paths.layout_root_paths, &|p| {
            template_paths.set_layout_root_paths(p)
        });
        set(&paths.partial_root_paths, &|p| {
            template_paths.set_partial_root_paths(p)
        });
        context.set_template_paths(Rc::new(template_paths));
        context.set_attribute(self.services.clone());
        if let Some(request) = request {
            self.services
                .icon_factory
                .set_request(Some(request.resource_request()));
            context.set_attribute(Rc::new(request));
        }
        context
    }

    /// An "EXT:" or instance path as file system path (`ensureAbsolutePath()`).
    pub fn real_path(&self, path: &str) -> String {
        let absolute = if typo3_core::path::is_absolute_path(path) {
            path.to_string()
        } else {
            typo3_core::path::get_file_abs_file_name(
                &self.services.environment,
                &self.services.packages,
                path,
            )
        };
        if absolute.is_empty() {
            return absolute;
        }
        let real = self.services.environment.real_path(&absolute);
        let mut real = real.to_string_lossy().into_owned();
        if absolute.ends_with('/') && !real.ends_with('/') {
            real.push('/');
        }
        real
    }
}

/// Attribute of a rendering context whose request is an Extbase one: what the ViewHelpers here
/// read of it. The Extbase crate sets it and registers the ViewHelpers that need more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtbaseAttribute {
    /// `getControllerExtensionName()`, e.g. "BlogExample".
    pub extension_name: String,
    pub plugin_name: String,
    /// The flash message queue of the plugin.
    pub flash_message_queue: String,
}

/// The [`ExtbaseAttribute`] of a rendering context with an Extbase request.
pub fn extbase_of(context: &RenderingContext) -> Option<Rc<ExtbaseAttribute>> {
    context.attribute::<ExtbaseAttribute>()
}

/// `ViewFactoryInterface::create()` with the request of a rendering context, for a ViewHelper that renders
/// a template of its own.
pub fn view_of(context: &RenderingContext, paths: &TemplatePathsArray) -> Result<TemplateView> {
    let factory = RenderingContextFactory {
        services: Services::of(context)?,
        registry: context.view_helper_resolver().registry().clone(),
    };
    let request = request_of(context).map(|request| (*request).clone());
    let view = factory.create(paths, request);
    if let Some(files) = context.attribute::<crate::resource::Files>() {
        view.set_attribute(files);
    }
    if let Some(extbase) = extbase_of(context) {
        view.set_attribute(extbase);
    }
    Ok(TemplateView::new(Some(view)))
}

/// The request attribute of a rendering context.
pub fn request_of(context: &RenderingContext) -> Option<Rc<Request>> {
    context.attribute::<Request>()
}
