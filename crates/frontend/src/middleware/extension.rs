//! What the middlewares of extensions get of a frontend request.

use std::cell::OnceCell;
use std::rc::Rc;

use typo3_core::{Events, Tca};
use typo3_database::Connection;
use typo3_extbase::middleware::{FrontendMiddleware, MiddlewareHost, MiddlewareRequest, SiteLink};
use typo3_fluid_typo3::resource::FalProvider;
use typo3_page::{Record, RootlineUtility};
use typo3_page_renderer::PageTitleProviderManager;
use typo3_php::Array;
use typo3_routing::PageArguments;
use typo3_site::{Site, Sites};
use typo3_typoscript::{ArrayValue, TypoScriptArray};

use super::prepare;
use crate::Error;
use crate::bridge::{php_to_site_array, site_to_php_array};
use crate::extbase::{from_extbase_error, to_extbase_error};
use crate::http::Response;
use crate::page_information::{self, Failure};
use crate::pipeline::{FrontendRequest, Scope};
use crate::renderer::ContentObjectRenderer;
use crate::request_handler;
use crate::services::{PageDetails, RequestServices, Services};
use crate::typolink::LinkError;

/// `process()` of the middleware: `None` to go on with the next one.
pub(crate) fn process(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    process: &FrontendMiddleware,
) -> Result<Option<Response>, Error> {
    let host = Host {
        scope,
        request,
        seen: MiddlewareRequest {
            method: request.server.method.clone(),
            uri: request.server.uri.clone(),
            query_params: site_to_php_array(&request.server.query_params),
            site: request.site.map(|site| Rc::new(site.clone())),
        },
        services: OnceCell::new(),
    };
    let Some(answer) = process(&host).map_err(from_extbase_error)? else {
        return Ok(None);
    };
    let mut response = Response::new(answer.status);
    for (name, value) in answer.headers {
        response.headers.add(&name, vec![value]);
    }
    response.body = String::from_utf8(answer.body).map_err(|_| Error::NotUtf8)?;
    Ok(Some(response))
}

struct Host<'h, 'a> {
    scope: &'h Scope<'a>,
    request: &'h FrontendRequest<'a>,
    seen: MiddlewareRequest,
    services: OnceCell<Rc<Services>>,
}

impl Host<'_, '_> {
    /// The services without a page, for links and files.
    fn services(&self) -> &Rc<Services> {
        self.services.get_or_init(|| {
            let scope = self.scope;
            Rc::new(Services::new(
                scope.instance,
                RequestServices {
                    context: scope.context.borrow().clone(),
                    globals: scope.page_globals(),
                    conditions: scope.condition_environment(),
                    condition_variables: Array::new(),
                    page_renderer: scope.page_renderer.clone(),
                    page_titles: Rc::new(PageTitleProviderManager::new(false).into()),
                    site: self.seen.site.clone(),
                    language: self.request.language.clone(),
                    page_arguments: None,
                    page: PageDetails::default(),
                },
            ))
        })
    }

    fn root_line(&self, page: i64) -> Result<Option<Vec<Record>>, Error> {
        let scope = self.scope;
        let root_line = RootlineUtility::new(
            page,
            "",
            &scope.instance.connection,
            &scope.instance.tca,
            scope.context.borrow().clone(),
            scope.page_globals(),
        )
        .and_then(|utility| utility.get());
        match root_line {
            Ok(root_line) => Ok(Some(root_line)),
            // PageNotFoundException
            Err(error) if [1343464101, 1721913589].contains(&error.code) => Ok(None),
            Err(error) => Err(page_information::page_error(error)),
        }
    }

    /// `bootFrontendController()` of EXT:redirects and the link builder of the type.
    fn build_link(&self, link: &SiteLink) -> Result<Option<String>, Error> {
        let scope = self.scope;
        let sites = scope.instance.sites();
        let site = sites.sites.get(&link.site.identifier);
        let site = site.ok_or_else(|| Error::unsupported("links of an unknown site"))?;
        let mut request = self.request.clone();
        // Parameters of the request come first, as `array_merge()` does it
        let query_params = link.query_params;
        let of_request = &request.server.query_params;
        request.server.query_params =
            typo3_site::value::array_merge(&php_to_site_array(query_params), of_request);
        request.site = Some(site);
        let none = typo3_site::Array::new();
        let arguments = PageArguments::new(site.root_page_id, "0".into(), &none, &none, &none);
        request.page_arguments = Some(arguments);
        let information = match page_information::create(scope, &request) {
            Ok(information) => Rc::new(information),
            Err(Failure::Error(error)) => return Err(error),
            // The original does not catch PageInformationCreationFailedException, which has no message
            Err(Failure::Response(_, code)) => return Err(Error::exception(code, "")),
        };
        request.page_information = Some(information.clone());
        let typoscript = prepare::typoscript(scope, &request, &information, "0")?;
        let titles = Rc::new(PageTitleProviderManager::new(false).into());
        let mut rendering = request_handler::content_object_request(
            scope,
            &request,
            &typoscript,
            &information,
            titles,
        );
        let mut configuration = TypoScriptArray::new();
        let mut set = |name: &str, value: ArrayValue| configuration.insert(name.into(), value);
        set("parameter", ArrayValue::Value(link.parameter.into()));
        set("forceAbsoluteUrl", ArrayValue::Value("1".into()));
        set("linkAccessRestrictedPages", ArrayValue::Value("1".into()));
        if let Some(scheme) = link.scheme {
            let scheme = [("scheme".to_string(), ArrayValue::Value(scheme.into()))];
            let scheme = scheme.into_iter().collect();
            set("forceAbsoluteUrl.", ArrayValue::Array(scheme));
        }
        let query = typo3_php::url::http_build_query(query_params, true);
        if !query.is_empty() {
            let query = format!("&{}", String::from_utf8_lossy(&query));
            set("additionalParams", ArrayValue::Value(query));
        }
        let page = rendering.page.page_record.clone();
        let mut renderer = ContentObjectRenderer::new(&mut rendering);
        renderer.start(page, "pages");
        let result = renderer.build_link_result("", link.details.clone(), "", &configuration, None);
        // `cleanupContext()`: the next middlewares find out the language of the request themselves
        scope.context.borrow_mut().language = Default::default();
        match result {
            Ok(result) => Ok(Some(result.url)),
            Err(LinkError::Unable { .. }) => Ok(None),
            Err(LinkError::Error(error)) => Err(error),
        }
    }
}

impl MiddlewareHost for Host<'_, '_> {
    fn request(&self) -> &MiddlewareRequest {
        &self.seen
    }

    fn connection(&self) -> Rc<Connection> {
        self.scope.instance.connection.clone()
    }

    fn tca(&self) -> Rc<Tca> {
        self.scope.instance.shared_tca.clone()
    }

    fn events(&self) -> Events {
        self.scope.instance.events.clone()
    }

    fn sites(&self) -> Rc<Sites> {
        self.scope.instance.sites().clone()
    }

    fn access_time(&self) -> i64 {
        self.scope.globals.sim_access_time
    }

    fn exec_time(&self) -> i64 {
        self.scope.globals.exec_time
    }

    fn link_service(&self) -> typo3_html::link_service::LinkService {
        self.services().link_service()
    }

    fn files(&self) -> typo3_extbase::Result<Rc<dyn FalProvider>> {
        let request = crate::Request {
            exec_time: self.scope.globals.exec_time,
            now: self.scope.globals.now,
            normalized_params: self.request.normalized_params.clone().unwrap_or_default(),
            ..crate::Request::default()
        };
        let fal = self.services().fal(&request).map_err(to_extbase_error)?;
        Ok(fal)
    }

    fn site_of_page(&self, page: i64) -> typo3_extbase::Result<Option<Rc<Site>>> {
        let root_line = match page {
            0 => None,
            page => self.root_line(page).map_err(to_extbase_error)?,
        };
        let uids: Vec<i64> = root_line
            .iter()
            .flatten()
            .map(|page| page.get("uid").map_or(0, typo3_page::Field::as_int))
            .collect();
        let site = self.scope.instance.sites().by_page_id(page, &uids);
        Ok(site.ok().map(|site| Rc::new(site.clone())))
    }

    fn page_ts_config(&self, site: &Site) -> typo3_extbase::Result<Option<Array>> {
        let root_line = self
            .root_line(site.root_page_id)
            .map_err(to_extbase_error)?;
        let Some(root_line) = root_line else {
            return Ok(None);
        };
        self.services()
            .page_ts_config_with_site(&root_line, Some(site))
            .map(|configuration| Some(crate::bridge::typoscript_to_php(&configuration)))
            .map_err(to_extbase_error)
    }

    fn site_link(&self, link: &SiteLink) -> typo3_extbase::Result<Option<String>> {
        self.build_link(link).map_err(to_extbase_error)
    }

    fn cached(&self, identifier: &str) -> Option<Array> {
        self.scope.instance.page_cache.data(identifier)
    }

    fn cache(&self, identifier: &str, data: Array) {
        self.scope.instance.page_cache.set_data(identifier, data);
    }

    fn report(&self, message: String) {
        self.scope.reports.borrow_mut().push(message);
    }
}
