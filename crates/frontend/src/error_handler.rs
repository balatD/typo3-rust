//! The page error handlers of the core that lead to other pages: `PageContentErrorHandler` and
//! `RedirectLoginErrorHandler`.

use std::rc::Rc;

use typo3_page::Context;
use typo3_page_renderer::PageTitleProviderManager;
use typo3_php::{Array, Key, Value};
use typo3_resource::online_media::HttpAnswer;
use typo3_routing::{PageRouter, RouteTarget, SiteMatcher, UriType};
use typo3_site::uri::Uri;
use typo3_site::{Site, SiteLanguage};
use typo3_typoscript::{ArrayValue, TypoScriptArray};

use crate::application::Application;
use crate::error_controller::error_page;
use crate::http::{Response, ServerRequest};
use crate::pipeline::{FrontendRequest, PageInformation, Scope};
use crate::renderer::ContentObjectRenderer;
use crate::{Error, application, bridge, middleware, request_handler, routing};

const MAX_REDIRECTS: usize = 5;
const PREVIEW_PARAMETERS: [&str; 2] = ["ADMCMD_simTime", "ADMCMD_simUser"];
const REQUESTED_BY: (&str, &str) = ("Requested-By", "TYPO3 Error Handler");

/// `PageContentErrorHandler::handlePageError()`.
pub(crate) fn page_content(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    status: u16,
    source: &str,
) -> Result<Response, Error> {
    if matches!(source, "" | "0") {
        return Err(Error::exception(
            1522826413,
            "PageContentErrorHandler needs to have a proper link set.",
        ));
    }
    let details = resolve_link(scope, request, source)?;
    let detail = |name: &str| details.get(&Key::from(name)).map(bridge::php_string);
    let page_id = details
        .get(&Key::from("pageuid"))
        .map_or(0, bridge::php_int);
    let is_external = match detail("type").as_deref() {
        Some("page") => false,
        Some("url") => true,
        _ => {
            return Err(Error::exception(
                1522826609,
                "PageContentErrorHandler can only handle TYPO3 URLs of types \"page\" or \"url\"",
            ));
        }
    };
    let address = if is_external {
        detail("url").unwrap_or_default()
    } else {
        match page_address(scope, request, page_id)? {
            Ok(address) => address,
            Err(problem) => {
                scope.reports.borrow_mut().push(format!(
                    "Error handler could not resolve error page \"{source}\", error: {problem}"
                ));
                return not_accessible(scope, request, status);
            }
        }
    };
    if address == request.server.uri.to_string() {
        return not_accessible(scope, request, status);
    }
    if is_external {
        return external_page(scope, request, status, &address);
    }
    // Error pages that lead to each other never end in the original
    let step = (status, address.clone());
    if request.error_pages.contains(&step) {
        scope.reports.borrow_mut().push(format!(
            "The error page \"{address}\" leads to itself through other error pages"
        ));
        return not_accessible(scope, request, status);
    }
    let mut inner = request.clone();
    inner.error_pages.push(step);
    inner.original_uri = Some(request.server.uri.clone());
    inner.server.method = "GET".into();
    let preview = preview_parameters(&request.server.query_params);
    set_address(&mut inner.server, parse(&address)?, preview.clone());
    let response = application::sub_request(scope, inner.clone())?;
    let response = follow_redirects(scope, inner, response, request, &preview)?;
    if response.status >= 300 {
        report_status(scope, &address, response.status);
        return not_accessible(scope, request, status);
    }
    let mut answer = Response {
        status,
        headers: Default::default(),
        ..response.clone()
    };
    answer
        .headers
        .set("content-type", response.headers.get("content-type"));
    for name in [
        "Content-Security-Policy",
        "Content-Security-Policy-Report-Only",
        "Content-Encoding",
    ] {
        if response.headers.has(name) {
            answer.headers.set(name, response.headers.get(name));
        }
    }
    Ok(answer)
}

fn report_status(scope: &Scope<'_>, address: &str, status: u16) {
    scope.reports.borrow_mut().push(format!(
        "Error handler could not fetch error page \"{address}\", status code: {status}"
    ));
}

fn parse(uri: &str) -> Result<Uri, Error> {
    Uri::parse(uri).map_err(|error| Error::exception(error.code as u64, error.message))
}

/// `LinkService::resolve()`.
pub(crate) fn resolve_link(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    link: &str,
) -> Result<Array, Error> {
    let rendering = content_object_request(scope, request);
    let services = rendering.services.expect("a request has services");
    services
        .link_service()
        .resolve(link.as_bytes())
        .map_err(crate::typolink::html_error)
}

/// The request of a content object renderer outside of the `RequestHandler`, which sets
/// `$GLOBALS['TYPO3_REQUEST']`; also before the page and its TypoScript are known.
pub(crate) fn content_object_request(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
) -> crate::Request {
    let none = Rc::new(PageInformation::default());
    let information = request.page_information.as_ref().unwrap_or(&none);
    let titles = Rc::new(PageTitleProviderManager::new(false).into());
    let typoscript = request.typoscript.as_deref();
    crate::Request {
        global_request: false,
        ..request_handler::content_object_request(scope, request, typoscript, information, titles)
    }
}

/// `resolveUrl()` of a page; the inner error is that of an exception the handler catches.
fn page_address(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    page_id: i64,
) -> Result<Result<String, String>, Error> {
    let mut context: Context = scope.context.borrow().clone();
    context.visibility = Default::default();
    context.visibility.include_hidden_pages = true;
    context.visibility.include_scheduled_records = true;
    let uri = routing::with_environment(scope, |environment| {
        let site = match environment.find_site_by_page_id(page_id, "") {
            Ok(Ok(site)) => site,
            Ok(Err(error)) => return Ok(Err(error.message)),
            Err(error) => return Err(routing::error(error)),
        };
        let language = language_of(site, request.language.as_ref())?;
        let uri = PageRouter::new(environment, site, context).and_then(|router| {
            router.generate_uri(
                &RouteTarget::PageId(page_id),
                &typo3_site::Array::new(),
                Some(language),
                "",
                UriType::AbsoluteUrl,
            )
        });
        match uri {
            Ok(uri) => Ok(Ok(uri)),
            Err(error) if error.class.ends_with("\\InvalidRouteArgumentsException") => {
                Ok(Err(error.message))
            }
            Err(error) => Err(routing::error(error)),
        }
    })?;
    Ok(uri.map(|uri| with_missing_parts(uri, &request.server.uri).to_string()))
}

/// The language of the request in the site of the error page, if both have it enabled.
fn language_of<'s>(
    site: &'s Site,
    current: Option<&SiteLanguage>,
) -> Result<&'s SiteLanguage, Error> {
    current
        .filter(|language| language.enabled)
        .and_then(|language| site.language_by_id(language.language_id).ok())
        .or_else(|| site.default_language())
        .filter(|language| language.enabled)
        .or_else(|| site.enabled_languages().next())
        .ok_or_else(|| {
            Error::exception(
                1674487171,
                format!(
                    "Site {} does not define any enabled language.",
                    site.identifier
                ),
            )
        })
}

/// What the base of a site leaves out comes from the current address.
fn with_missing_parts(mut uri: Uri, current: &Uri) -> Uri {
    let is_empty = |part: &str| matches!(part, "" | "0");
    if is_empty(&uri.scheme) {
        uri.scheme = current.scheme.clone();
    }
    if is_empty(&uri.user_info) {
        uri.user_info = current.user_info.clone();
    }
    if is_empty(&uri.host) {
        uri.host = current.host.clone();
    }
    if uri.port().is_none() {
        uri.port = current.port();
    }
    uri
}

fn preview_parameters(query: &typo3_site::Array) -> typo3_site::Array {
    let mut parameters = typo3_site::Array::new();
    for (key, value) in query.iter() {
        if PREVIEW_PARAMETERS.contains(&key.to_php_string().as_str()) {
            parameters.insert(key.clone(), value.clone());
        }
    }
    parameters
}

/// `withUri()`, which also sets the host, and `withQueryParams()`.
fn set_address(server: &mut ServerRequest, uri: Uri, query_params: typo3_site::Array) {
    if !matches!(uri.host.as_str(), "" | "0") {
        let port = uri.port().map_or(String::new(), |port| format!(":{port}"));
        let host = format!("{}{port}", uri.host);
        server.headers.set("Host", vec![host]);
    }
    server.uri = uri;
    server.query_params = query_params;
}

/// `followRedirects()`: within the sites of the instance.
fn follow_redirects(
    scope: &Scope<'_>,
    mut inner: FrontendRequest<'_>,
    mut response: Response,
    request: &FrontendRequest<'_>,
    preview: &typo3_site::Array,
) -> Result<Response, Error> {
    let mut requested = vec![request.server.uri.to_string(), inner.server.uri.to_string()];
    for _ in 0..MAX_REDIRECTS {
        if !(300..400).contains(&response.status) || !response.headers.has("Location") {
            break;
        }
        let location = parse(&response.headers.line("Location"))?;
        let uri = resolve_uri(&inner.server.uri, location);
        let address = uri.to_string();
        if requested.contains(&address) {
            break;
        }
        inner.server.uri = uri.clone();
        if !leads_to_site(scope, &inner)? {
            break;
        }
        requested.push(address);
        let query = typo3_routing::php::parse_str(&uri.query);
        let mut query_params = preview.clone();
        for (key, value) in query.iter() {
            if !query_params.contains_key(key.clone()) {
                query_params.insert(key.clone(), value.clone());
            }
        }
        set_address(&mut inner.server, uri, query_params);
        response = application::sub_request(scope, inner.clone())?;
    }
    Ok(response)
}

fn leads_to_site(scope: &Scope<'_>, request: &FrontendRequest<'_>) -> Result<bool, Error> {
    let request = routing::request(request);
    routing::with_environment(scope, |environment| {
        SiteMatcher::new(environment)
            .match_request(&request)
            .map(|result| result.site.is_some())
            .map_err(routing::error)
    })
}

/// `UriResolver::resolve()` of Guzzle (RFC 3986, section 5.2).
fn resolve_uri(base: &Uri, mut relative: Uri) -> Uri {
    if relative == Uri::default() {
        return base.clone();
    }
    if !relative.scheme.is_empty() {
        relative.path = without_dot_segments(&relative.path);
        return relative;
    }
    relative.scheme = base.scheme.clone();
    if relative.host.is_empty() {
        relative.host = base.host.clone();
        relative.port = base.port;
        relative.user_info = base.user_info.clone();
        if relative.path.is_empty() {
            relative.path = base.path.clone();
            if relative.query.is_empty() {
                relative.query = base.query.clone();
            }
        } else if !relative.path.starts_with('/') {
            let directory = base.path.rfind('/').map_or("/", |end| &base.path[..=end]);
            relative.path = format!("{directory}{}", relative.path);
        }
    }
    relative.path = without_dot_segments(&relative.path);
    relative
}

/// `UriResolver::removeDotSegments()`.
fn without_dot_segments(path: &str) -> String {
    if matches!(path, "" | "/") {
        return path.to_string();
    }
    let mut results: Vec<&str> = Vec::new();
    let mut last = "";
    for segment in path.split('/') {
        match segment {
            ".." => {
                results.pop();
            }
            "." => {}
            _ => results.push(segment),
        }
        last = segment;
    }
    let mut out = results.join("/");
    if path.starts_with('/') && !out.starts_with('/') {
        out.insert(0, '/');
    } else if !out.is_empty() && matches!(last, "." | "..") {
        out.push('/');
    }
    out
}

/// `sendExternalRequest()`.
fn external_page(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    status: u16,
    address: &str,
) -> Result<Response, Error> {
    let requested_by = request.server.headers.get(REQUESTED_BY.0);
    if requested_by.iter().any(|value| value == REQUESTED_BY.1) {
        return not_accessible(scope, request, status);
    }
    let headers = [("Content-Type", "text/html"), REQUESTED_BY];
    let answer = match fetch(scope, address, &headers)? {
        Ok(answer) => answer,
        Err(problem) => {
            scope.reports.borrow_mut().push(format!(
                "Error handler could not fetch error page \"{address}\", error: {problem}"
            ));
            return not_accessible(scope, request, status);
        }
    };
    if answer.status >= 300 {
        report_status(scope, address, answer.status);
        return not_accessible(scope, request, status);
    }
    let mut response = Response::new(status);
    response.headers.set("Content-Type", answer.content_type);
    match String::from_utf8(answer.body) {
        Ok(body) => response.body = body,
        Err(error) => response.binary_body = Some(error.into_bytes()),
    }
    Ok(response)
}

/// The answer to a request for an address, or why there is none. This server answers
/// one request at a time and would wait for itself, so it answers requests to its own sites right away:
/// as those of somebody without cookies, whose address no list of trusted ones has.
pub(crate) fn fetch(
    scope: &Scope<'_>,
    address: &str,
    headers: &[(&str, &str)],
) -> Result<Result<HttpAnswer, String>, Error> {
    let mut uri = parse(address)?;
    for _ in 0..=MAX_REDIRECTS {
        if !is_own_address(scope, &uri) {
            let settings = scope.instance.fal_settings();
            let client = settings.and_then(|settings| settings.http_client.clone());
            let client = client.ok_or_else(|| Error::unsupported("requests to other servers"))?;
            return Ok(client.request(&uri.to_string(), headers));
        }
        let mut own = ServerRequest::get(&uri.to_string())?;
        for (name, value) in headers {
            own.headers.set(name, vec![value.to_string()]);
        }
        own.server_params
            .insert("REMOTE_ADDR".into(), "0.0.0.0".into());
        if let Some(port) = uri.port() {
            let host = format!("{}:{port}", uri.host);
            own.server_params.insert("HTTP_HOST".into(), host);
        }
        let response = match Application::new(scope.instance).handle(own, scope.globals.clone()) {
            Ok(response) => response,
            Err(Error::Unsupported(what)) => return Err(Error::Unsupported(what)),
            Err(error) => return Ok(Err(error.to_string())),
        };
        if !(300..400).contains(&response.status) || !response.headers.has("Location") {
            return Ok(Ok(HttpAnswer {
                status: response.status,
                content_type: response.headers.get("Content-Type"),
                body: match &response.file {
                    Some(file) => std::fs::read(file).unwrap_or_default(),
                    None => response
                        .binary_body
                        .unwrap_or_else(|| response.body.into_bytes()),
                },
            }));
        }
        uri = resolve_uri(&uri, parse(&response.headers.line("Location"))?);
    }
    Ok(Err(format!("more than {MAX_REDIRECTS} redirects")))
}

/// Whether TYPO3 answers the address on this server: it is below the configured base of a site or language,
/// and there is no public file. What the visitor claims as host does not count.
fn is_own_address(scope: &Scope<'_>, uri: &Uri) -> bool {
    let environment = &scope.instance.environment;
    let path = typo3_php::url::rawurldecode(uri.path.as_bytes());
    let path = String::from_utf8_lossy(&path);
    if path.contains("/../") || environment.is_file(&format!("{}{path}", environment.public_path)) {
        return false;
    }
    let is_below = |base: &Uri| {
        let directory = base.path.trim_end_matches('/');
        !base.host.is_empty()
            && base.host.eq_ignore_ascii_case(&uri.host)
            && (base.scheme.is_empty() || base.scheme == uri.scheme)
            && base.port() == uri.port()
            && uri
                .path
                .strip_prefix(directory)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    scope.instance.sites().sites.values().any(|site| {
        let languages = site.enabled_languages();
        is_below(&site.base)
            || languages
                .into_iter()
                .any(|language| is_below(&language.base))
    })
}

/// `createErrorPageNotAccessibleResponse()`.
fn not_accessible(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    status: u16,
) -> Result<Response, Error> {
    let title = match status {
        403 => "Forbidden",
        404 => "Not Found",
        500 => "Internal Server Error",
        _ => "Service Unavailable",
    };
    let message =
        "The error page could not be resolved, as the error page itself is not accessible";
    let content = error_page(scope, title, message, 0, status)?;
    middleware::csp::apply_to_response(scope, request, Response::html(&content, status, &[]))
}

/// `RedirectLoginErrorHandler::handlePageError()`.
pub(crate) fn redirect_to_login(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    status: u16,
    configuration: &typo3_site::Array,
    message: &str,
    reasons: &Array,
) -> Result<Response, Error> {
    let setting = |name: &str| {
        configuration
            .get(name)
            .filter(|value| !value.is_null())
            .map(typo3_site::Value::to_php_string)
    };
    let target = setting("loginRedirectTarget").unwrap_or_default();
    let details = resolve_link(scope, request, &target)?;
    let page_id = details.get(&Key::from("pageuid")).map(bridge::php_int);
    if page_id.unwrap_or_default() == 0 {
        return Err(Error::exception(
            1700813537,
            "No loginRedirectTarget configured for LoginRedirect errorhandler",
        ));
    }
    if status != 403 {
        return Err(Error::exception(
            1700813545,
            format!("Invalid HTTP statuscode {status} for LoginRedirect errorhandler"),
        ));
    }
    let is_simulated = scope.is_backend_user_logged_in()
        && scope.context.borrow().frontend_user.group_ids.get(1) == Some(&-2);
    let Some(code) = reasons.get(&Key::from("code")).and_then(Value::as_str) else {
        return denied(scope, status, message);
    };
    if !matches!(code, "access.page" | "access.subsection") && !is_simulated {
        return denied(scope, status, message);
    }
    let user = scope.frontend_user.borrow();
    let is_logged_in = user
        .as_ref()
        .is_some_and(|user| user.borrow().is_logged_in());
    if is_logged_in || is_simulated {
        return denied(
            scope,
            status,
            "The requested page was not accessible with the provided credentials",
        );
    }
    drop(user);
    let parameter = setting("loginRedirectParameter").unwrap_or_else(|| "return_url".into());
    let address = request.server.uri.to_string();
    let query: typo3_site::Array = [(
        typo3_site::Key::from(parameter.as_str()),
        typo3_site::Value::String(address),
    )]
    .into_iter()
    .collect();
    let mut link: TypoScriptArray = [("parameter".to_string(), ArrayValue::Value(target))]
        .into_iter()
        .collect();
    let mut rendering = content_object_request(scope, request);
    let mut renderer = ContentObjectRenderer::new(&mut rendering);
    renderer.link_query_parameters = Some(query.clone());
    let mut url = renderer.create_url(&link)?;
    if url.is_empty() {
        link.insert("language".into(), ArrayValue::Value("0".into()));
        renderer.link_query_parameters = Some(query);
        url = renderer.create_url(&link)?;
    }
    if url.is_empty() {
        return Err(Error::exception(
            1777887153,
            "Unable to create login URL for LoginRedirect errorhandler",
        ));
    }
    Ok(Response::redirect(&url, 302, &[]))
}

/// `getGenericAccessDeniedResponse()`.
fn denied(scope: &Scope<'_>, status: u16, reason: &str) -> Result<Response, Error> {
    let mut message = "The page did not exist or was inaccessible.".to_string();
    if !matches!(reason, "" | "0") {
        message.push_str(&format!(" Reason: {reason}"));
    }
    let content = error_page(scope, "Page Not Found", &message, 0, status)?;
    Ok(Response::html(&content, status, &[]))
}
