//! What Extbase needs of the host it runs in.

use std::rc::Rc;
use std::time::Duration;

use typo3_authentication::{BackendUser, FrontendUser};
use typo3_core::Tca;
use typo3_database::Connection;
use typo3_fluid_typo3::RenderingContextFactory;
use typo3_fluid_typo3::context::Request;
use typo3_fluid_typo3::resource::FalProvider;
use typo3_page::{Context, Globals};
use typo3_php::datetime::TimeZone;
use typo3_php::{Array, Value};
use typo3_site::uri::Uri;
use typo3_site::{Site, SiteLanguage, Sites};

use crate::reflection::RateLimit;
use crate::{Error, Result};

/// What the request handling reads of the PSR-7 request besides [`Request`].
#[derive(Debug, Clone, Default)]
pub struct HttpRequest {
    /// "GET", "POST", ...
    pub method: String,
    /// `PageArguments::getArguments()` of a frontend request.
    pub page_arguments: Array,
    /// The getters of `NormalizedParams` by property name, e.g. `siteUrl`.
    pub normalized_params: Array,
    /// `getUploadedFiles()`, see [`uploaded_files`](crate::property::file_upload::uploaded_files).
    pub uploaded_files: Array,
    /// The address of the `originalRequest` attribute: the request an error page answers.
    pub original_uri: Option<String>,
}

/// A response that ends the request (`PropagateResponseException`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Propagation {
    /// The given response.
    Response {
        status: u16,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    },
    /// `ErrorController::pageNotFoundAction()` with this message.
    PageNotFound(String),
    /// `ErrorController::accessDeniedAction()` with this message.
    AccessDenied(String),
}

/// The class of the exception [`HostServices::propagate`] returns.
pub const PROPAGATE_RESPONSE: &str = "TYPO3\\CMS\\Core\\Http\\PropagateResponseException";

const PAGE_NOT_FOUND: &str = "TYPO3\\CMS\\Core\\Error\\Http\\PageNotFoundException";
const BAD_REQUEST: &str = "TYPO3\\CMS\\Core\\Error\\Http\\BadRequestException";

/// The status and title of a `StatusException` Extbase throws; the host answers it with an
/// error page.
pub fn status_of_exception(class: &str) -> Option<(u16, &'static str)> {
    match class {
        PAGE_NOT_FOUND => Some((404, "Page Not Found (404)")),
        BAD_REQUEST => Some((400, "Bad Request (400)")),
        _ => None,
    }
}

/// The class of [`status_of_exception`] for a status.
pub fn exception_of_status(status: u16) -> &'static str {
    match status {
        404 => PAGE_NOT_FOUND,
        400 => BAD_REQUEST,
        _ => "Exception",
    }
}

/// `Resolver::evaluate()`: an expression with variables that replace those of the resolver.
pub type ConditionResolver = Box<dyn Fn(&str, &Array) -> Result<Value>>;

fn unsupported<T>(what: &str) -> Result<T> {
    Err(Error::unsupported(format!("{what} in this host")))
}

/// The services and global state of one request, implemented by the frontend and the backend.
/// What belongs to a single plugin (its configuration and content object) is passed to
/// [`crate::mvc::Bootstrap::run`] instead.
pub trait HostServices {
    fn connection(&self) -> Rc<Connection>;

    fn tca(&self) -> Rc<Tca>;

    /// The aspects of `Context`.
    fn context(&self) -> Context;

    fn globals(&self) -> Globals;

    /// `$GLOBALS['TYPO3_CONF_VARS']`; `EXTCONF.extbase.extensions` holds the registered plugins.
    fn configuration_variables(&self) -> Array;

    /// The merged `Configuration/Extbase/Persistence/Classes.php` files of all packages.
    fn persistence_classes(&self) -> Array;

    /// The TypoScript setup with dotted keys: `frontend.typoscript` in the frontend, the setup of
    /// the page `BackendConfigurationManager` picks in the backend.
    fn typoscript_setup(&self) -> Result<Rc<Array>>;

    /// `$GLOBALS['TYPO3_REQUEST']`.
    fn request(&self) -> Request;

    /// `RenderingContextFactory`; its services hold the localization, the flash messages, the
    /// page renderer and the link builders.
    fn fluid(&self) -> Rc<RenderingContextFactory>;

    /// The uid of the `frontend.user` aspect, 0 when nobody is logged in.
    fn frontend_user_id(&self) -> i64 {
        self.fluid().services().frontend_user.id
    }

    /// The uid of the `backend.user` aspect, 0 when nobody is logged in.
    fn backend_user_id(&self) -> i64 {
        let fluid = self.fluid();
        fluid
            .services()
            .backend_user
            .as_ref()
            .map_or(0, |user| user.uid())
    }

    /// `AddCacheTagEvent`, dispatched for the queried tables and records while the feature
    /// `frontend.cache.autoTagging` is on. A record tag comes with its table and row, whose
    /// `CacheLifetimeCalculator::calculateLifetimeForRow()` limits its lifetime.
    fn add_cache_tag(&self, tag: &str, record: Option<(&str, &Array)>) -> Result<()> {
        let _ = (tag, record);
        Err(Error::unsupported("frontend.cache.autoTagging in Extbase"))
    }

    fn files(&self) -> Result<Rc<dyn FalProvider>>;

    /// `time()`.
    fn now(&self) -> i64;

    /// `$GLOBALS['EXEC_TIME']`: the time of written records.
    fn exec_time(&self) -> i64 {
        self.fluid().services().exec_time
    }

    /// `date_default_timezone_get()`.
    fn timezone(&self) -> TimeZone;

    fn http(&self) -> Result<HttpRequest> {
        unsupported("the HTTP request")
    }

    /// `FlexFormTools::convertFlexFormContentToArray()`.
    fn flex_form(&self, xml: &str) -> Result<Array> {
        let _ = xml;
        unsupported("flex forms")
    }

    /// `ContentObjectRenderer::stdWrapValue()` on the page record: a value with the TypoScript
    /// of its `stdWrap` properties.
    fn std_wrap_value(&self, value: &Value, configuration: &Array) -> Result<Value> {
        let _ = (value, configuration);
        unsupported("stdWrap")
    }

    /// `ContentObjectRenderer::cObjGetSingle()` on the page record; `key` is the name in the
    /// TypoScript.
    fn page_content_object(&self, name: &str, configuration: &Array, key: &str) -> Result<String> {
        let _ = (name, configuration, key);
        unsupported("content objects")
    }

    /// `new Resolver($context, $variables)` of the expression language, with the request, the site
    /// and its language as further variables.
    fn condition_resolver(&self, context: &str, variables: Array) -> Result<ConditionResolver> {
        let _ = (context, variables);
        unsupported("conditions")
    }

    /// `BackendUserAuthentication::getPagePermsClause(Permission::PAGE_SHOW)`.
    fn page_show_clause(&self) -> Result<String> {
        unsupported("page permissions")
    }

    /// `RateLimiterFactory::createLimiter()` with `consume()`: whether something may happen once
    /// more for the key, by default the address of the client.
    fn consume_rate_limit(&self, id: &str, key: Option<&str>, limit: &RateLimit) -> Result<bool> {
        let _ = (id, key, limit);
        unsupported("rate limits")
    }

    /// The `frontend.user` attribute with the record, groups and session of the user.
    fn frontend_user(&self) -> Result<FrontendUser> {
        unsupported("the frontend user")
    }

    /// `$GLOBALS['BE_USER']` as it is now; changes to the copy are lost.
    fn backend_user(&self) -> Result<BackendUser> {
        unsupported("the backend user")
    }

    /// `SiteFinder::getAllSites()`.
    fn sites(&self) -> Result<Rc<Sites>> {
        unsupported("the sites")
    }

    /// `$site->getRouter()->generateUri()`: the absolute address of a page in a language, also of a
    /// hidden page in the backend.
    fn page_uri(&self, site: &Site, page: i64, language: &SiteLanguage) -> Result<Uri> {
        let _ = (site, page, language);
        unsupported("addresses of pages")
    }

    /// `usleep()` before the response. The client waits, other requests should not.
    fn delay_response(&self, delay: Duration) {
        std::thread::sleep(delay);
    }

    /// A request token of the scope, signed with a nonce of the client.
    fn request_token(&self, scope: &str, parameters: Array) -> Result<String> {
        let _ = (scope, parameters);
        unsupported("request tokens")
    }

    /// Keeps the response for the end of the request; the exception to return.
    fn propagate(&self, response: Propagation, code: i64) -> Error {
        let _ = (response, code);
        Error::unsupported("responses that end the request in this host")
    }

    /// `BackendUtility::getPagesTSconfig()` for plugins; modules ask their
    /// [`ModuleHost`](crate::mvc::ModuleHost).
    fn page_ts_config(&self, page: i64) -> Result<Array> {
        let _ = page;
        unsupported("page TSconfig")
    }

    /// `CacheManager::flushCachesInGroupByTags('pages', $tags)`, all pages without tags.
    fn flush_page_cache(&self, tags: Option<&[String]>) -> Result<()> {
        let _ = tags;
        unsupported("the page cache")
    }

    /// `get()` of the cache "pages" for an own entry of an extension.
    fn page_cache_data(&self, identifier: &str) -> Result<Option<Array>> {
        let _ = identifier;
        unsupported("the page cache")
    }

    /// `set()` of the cache "pages" for an own entry of an extension, which has no tags.
    fn set_page_cache_data(&self, identifier: &str, data: Array) -> Result<()> {
        let _ = (identifier, data);
        unsupported("the page cache")
    }
}
