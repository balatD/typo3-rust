//! The frontend middlewares of extensions (`Configuration/RequestMiddlewares.yaml`): code that answers
//! a request before a page is looked for, or lets it pass.

use std::rc::Rc;

use typo3_core::{Events, Tca};
use typo3_database::Connection;
use typo3_fluid_typo3::resource::FalProvider;
use typo3_html::link_service::LinkService;
use typo3_php::Array;
use typo3_site::uri::Uri;
use typo3_site::{Site, Sites};

use crate::Result;
use crate::mvc::Response;

/// `process()`: the response, or `None` for `$handler->handle($request)`.
pub type FrontendMiddleware = Rc<dyn Fn(&dyn MiddlewareHost) -> Result<Option<Response>>>;

/// The request a middleware sees.
#[derive(Debug, Clone)]
pub struct MiddlewareRequest {
    /// "GET", "POST", ...
    pub method: String,
    pub uri: Uri,
    pub query_params: Array,
    /// The site, `None` for a host or path that belongs to none.
    pub site: Option<Rc<Site>>,
}

/// A link that needs the TypoScript of a site.
pub struct SiteLink<'l> {
    pub site: &'l Site,
    /// The result of [`LinkService::resolve`].
    pub details: &'l Array,
    /// `parameter` of typolink.
    pub parameter: &'l str,
    /// Merged with the parameters of the request.
    pub query_params: &'l Array,
    /// `forceAbsoluteUrl.scheme`.
    pub scheme: Option<&'l str>,
}

/// The request with the services that exist before a page is found.
pub trait MiddlewareHost {
    fn request(&self) -> &MiddlewareRequest;

    fn connection(&self) -> Rc<Connection>;

    fn tca(&self) -> Rc<Tca>;

    /// Dispatches the events of the extension to [`listen_to_core`](crate::Extension::listen_to_core).
    fn events(&self) -> Events;

    fn sites(&self) -> Rc<Sites>;

    /// `$GLOBALS['SIM_ACCESS_TIME']`: the time, rounded down to the minute.
    fn access_time(&self) -> i64;

    /// `$GLOBALS['EXEC_TIME']`.
    fn exec_time(&self) -> i64;

    fn link_service(&self) -> LinkService;

    fn files(&self) -> Result<Rc<dyn FalProvider>>;

    /// `SiteFinder::getSiteByPageId()`: `None` for `SiteNotFoundException`.
    fn site_of_page(&self, page: i64) -> Result<Option<Rc<Site>>>;

    /// The page TSconfig of the root page of a site, `None` without such a page.
    fn page_ts_config(&self, site: &Site) -> Result<Option<Array>>;

    /// The absolute address of a page or record as `typolinkBuilder` creates it for the root page of
    /// the site, also when the visitor may not see the page; `None` for `UnableToLinkException`.
    fn site_link(&self, link: &SiteLink) -> Result<Option<String>>;

    /// `get()` of the cache "pages" for an own entry of an extension.
    fn cached(&self, identifier: &str) -> Option<Array>;

    /// `set()` of the cache "pages" for an own entry of an extension, which has no tags.
    fn cache(&self, identifier: &str, data: Array);

    /// A message for the administrator, about the configuration and without values of the visitor.
    fn report(&self, message: String);
}
