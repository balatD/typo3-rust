//! `TYPO3\CMS\Backend\Http\Application` with its middleware stack and `RequestHandler`, and
//! `TYPO3\CMS\Core\Http\Application`, the entry point of `index.php` that dispatches to the
//! backend or the frontend.

use std::cell::{Cell, RefCell};

use indexmap::IndexMap;
use typo3_frontend::{Instance, NormalizedParams, ProxyConfiguration, Response, ServerRequest};
use typo3_page_renderer::ConsumableNonce;
use typo3_php::{Array, Value};

use crate::Error;
use crate::authentication::BackendUser;
use crate::instance::Backend;
use crate::middleware;
use crate::php::{path, to_string};
use crate::routing::{RouteResult, site_to_php};
use crate::security::SecurityAspect;
use typo3_authentication::Database;

/// The values PHP takes from globals, the clock and random sources for one request.
#[derive(Debug, Clone)]
pub struct RequestGlobals {
    /// `$GLOBALS['EXEC_TIME']`.
    pub exec_time: i64,
    /// `time()` while the response is produced (session expiry, cookie and header dates).
    pub now: i64,
    pub request_id: RequestId,
    /// Whether `UserSessionManager::collectGarbage()` runs (PHP: `rand(0, 99) < 1`).
    pub collect_garbage: bool,
    /// The uploaded files of the request by form field (`getUploadedFiles()`).
    pub uploaded_files: Vec<(String, typo3_resource::UploadedFile)>,
}

impl RequestGlobals {
    /// Globals of a request starting now, with a random request id; the session garbage
    /// collection runs with PHP's probability of 1%.
    pub fn now() -> Self {
        let elapsed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        let time = elapsed.as_secs() as i64;
        let mut request_id = RequestId::random(time);
        request_id.microtime = elapsed.as_micros() as i64;
        Self {
            exec_time: time,
            now: time,
            request_id,
            collect_garbage: crate::php::random_bytes(1)[0].is_multiple_of(100),
            uploaded_files: Vec::new(),
        }
    }

    /// `$GLOBALS['SIM_ACCESS_TIME']`.
    pub fn access_time(&self) -> i64 {
        self.exec_time - self.exec_time % 60
    }
}

/// `TYPO3\CMS\Core\Core\RequestId`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestId {
    /// The first 13 hexadecimal characters, as error pages show them.
    pub short: String,
    /// `$requestId->microtime`.
    pub microtime: i64,
    /// The value of the CSP nonce.
    pub nonce: String,
}

impl RequestId {
    /// `new RequestId()`.
    pub fn random(time: i64) -> Self {
        let long = crate::php::random_hex(40);
        Self {
            short: long[..13].to_string(),
            microtime: time * 1_000_000,
            nonce: crate::php::base64url_encode(&crate::php::random_bytes(40)),
        }
    }
}

/// A server request with the attributes the backend middlewares add.
#[derive(Clone)]
pub struct BackendRequest {
    pub server: ServerRequest,
    pub normalized_params: NormalizedParams,
    /// `getQueryParams()` as PHP array.
    pub query: Array,
    /// `getParsedBody()` as PHP array.
    pub body: Option<Array>,
    /// The `route` and `routing` attributes.
    pub route: Option<RouteResult>,
    /// Whether the `nonce` attribute is set.
    pub has_nonce: bool,
    /// The `module` attribute (identifier) of module routes.
    pub module: Option<String>,
    /// The `moduleData` attribute.
    pub module_data: Option<Array>,
    /// The `pageContext` attribute.
    pub page_context: Option<std::rc::Rc<crate::page_context::PageContext>>,
}

/// The request-scoped state PHP keeps in globals and shared services: `$GLOBALS['BE_USER']`,
/// `$GLOBALS['LANG']`, the `Context` security aspect, the form protection runtime cache and
/// the consumable nonce of `RequestId`.
pub(crate) struct Scope<'a> {
    pub instance: &'a Instance,
    pub backend: &'a Backend,
    pub globals: RequestGlobals,
    pub database: Database<'a>,
    pub security: RefCell<SecurityAspect>,
    pub user: RefCell<Option<BackendUser>>,
    /// The locale of `$GLOBALS['LANG']`.
    pub language: RefCell<String>,
    /// Whether `$GLOBALS['TYPO3_REQUEST']` is set (by the request handler).
    pub typo3_request: Cell<bool>,
    pub form_protection_token: RefCell<Option<String>>,
    pub nonce: RefCell<ConsumableNonce>,
    /// Whether an error page added its policy mutation to the `PolicyRegistry`.
    pub error_page_policy: Cell<bool>,
    /// The origin the preview module adds to `frame-src` of its response.
    pub frame_source: RefCell<Option<String>>,
    /// The claim a `VerificationRequiredException` or `RequestGrantedException` carries.
    pub sudo_mode_claim: RefCell<Option<Array>>,
    /// `$_SERVER['REMOTE_ADDR']`.
    pub remote_address: String,
    /// `NormalizedParams::getRemoteAddress()` of the request.
    pub request_remote_address: String,
    /// A console command runs, without a request.
    pub is_command: bool,
}

impl<'a> Scope<'a> {
    pub(crate) fn new(
        instance: &'a Instance,
        backend: &'a Backend,
        globals: RequestGlobals,
        remote_address: String,
        request_remote_address: String,
    ) -> Self {
        typo3_php::datetime::set_default_timezone(instance.timezone);
        // the runtime cache of the icon factory and the clock belong to the request
        backend.icon_factory.flush_cache();
        backend.icon_factory.set_exec_time(globals.exec_time);
        Self {
            instance,
            backend,
            database: Database {
                connection: &instance.connection,
                tca: &instance.tca,
            },
            security: RefCell::new(SecurityAspect::default()),
            user: RefCell::new(None),
            language: RefCell::new("en".into()),
            typo3_request: Cell::new(false),
            form_protection_token: RefCell::new(None),
            nonce: RefCell::new(ConsumableNonce::new(globals.request_id.nonce.clone())),
            error_page_policy: Cell::new(false),
            is_command: false,
            frame_source: RefCell::new(None),
            sudo_mode_claim: RefCell::new(None),
            remote_address,
            request_remote_address,
            globals,
        }
    }

    pub(crate) fn session_manager(&self) -> crate::session::UserSessionManager<'_> {
        self.auth().session_manager()
    }

    /// The IP `sys_log` records: from `$GLOBALS['TYPO3_REQUEST']`, empty before it is set.
    pub(crate) fn log_ip(&self) -> String {
        if self.typo3_request.get() {
            self.request_remote_address.clone()
        } else {
            String::new()
        }
    }

    /// `$GLOBALS['TYPO3_CONF_VARS']['SYS'][...]`.
    pub(crate) fn sys(&self, keys: &[&str]) -> Option<&Value> {
        path(&self.instance.system, keys)
    }

    pub(crate) fn sys_string(&self, keys: &[&str]) -> String {
        self.sys(keys).map(to_string).unwrap_or_default()
    }

    /// `Features::isFeatureEnabled()`.
    pub(crate) fn feature(&self, name: &str) -> bool {
        self.sys(&["features", name]).is_some_and(Value::to_bool)
    }
}

/// The backend application of a booted instance.
pub struct Application<'i> {
    instance: &'i Instance,
    backend: &'i Backend,
}

impl<'i> Application<'i> {
    pub fn new(instance: &'i Instance, backend: &'i Backend) -> Self {
        Self { instance, backend }
    }

    /// The identifiers of the middleware stack from the outermost to the innermost.
    pub fn middlewares(&self) -> Vec<&'static str> {
        middleware::STACK
            .iter()
            .map(|middleware| middleware.identifier)
            .collect()
    }

    /// `handle()`: runs the request through the middlewares and the request handler. Client
    /// errors (`StatusException`) come back as [`Error::Status`].
    pub fn handle(
        &self,
        request: ServerRequest,
        globals: RequestGlobals,
    ) -> Result<Response, Error> {
        self.handle_as_sub_request(request, globals, &RefCell::new(None))
    }

    /// `handle()` that leaves its user in `global_user`, like `$GLOBALS['BE_USER']`.
    pub(crate) fn handle_as_sub_request(
        &self,
        request: ServerRequest,
        globals: RequestGlobals,
        global_user: &RefCell<Option<BackendUser>>,
    ) -> Result<Response, Error> {
        let remote_address = request
            .server_params
            .get("REMOTE_ADDR")
            .cloned()
            .unwrap_or_default();
        let normalized_params = normalized_params(self.instance, &request);
        let scope = Scope::new(
            self.instance,
            self.backend,
            globals,
            remote_address,
            normalized_params.remote_address.clone(),
        );
        let request = BackendRequest {
            query: site_to_php(&request.query_params),
            body: request.parsed_body.as_ref().map(site_to_php),
            server: request,
            normalized_params,
            route: None,
            has_nonce: false,
            module: None,
            module_data: None,
            page_context: None,
        };
        let mut response = middleware::dispatch(&scope, request);
        if let (Ok(response), Some(user)) = (&mut response, &*scope.user.borrow()) {
            response.problems.extend_from_slice(user.ts_config_reports());
        }
        *global_user.borrow_mut() = scope.user.take();
        // A listener failed where its error could not be returned
        match self.instance.events.take_failure() {
            Some(error) => Err(error.into()),
            None => response,
        }
    }
}

/// `NormalizedParams::createFromRequest()`.
pub(crate) fn normalized_params(instance: &Instance, request: &ServerRequest) -> NormalizedParams {
    let sys = |name: &str| {
        path(&instance.system, &[name])
            .map(to_string)
            .unwrap_or_default()
    };
    let configuration = ProxyConfiguration {
        reverse_proxy_ip: sys("reverseProxyIP"),
        reverse_proxy_header_multi_value: sys("reverseProxyHeaderMultiValue"),
        reverse_proxy_ssl: sys("reverseProxySSL"),
        reverse_proxy_prefix: sys("reverseProxyPrefix"),
        reverse_proxy_prefix_ssl: sys("reverseProxyPrefixSSL"),
    };
    NormalizedParams::from_server_params(
        &request.server_params,
        &configuration,
        &format!("{}/index.php", instance.environment.public_path),
        &instance.environment.public_path,
    )
}

/// `BackendEntryPointResolver::getBackendRoutePath()` for the configured entry point.
pub fn backend_route_path(
    instance: &Instance,
    backend: &Backend,
    request: &ServerRequest,
) -> Option<String> {
    let entry_point = entry_point(instance, backend, request);
    let uri_path = &request.uri.path;
    let entry_point = if entry_point.contains("//") {
        let parts = typo3_site::uri::parse_url(&entry_point)?;
        if parts.host.as_deref() != Some(request.uri.host.as_str()) {
            return None;
        }
        let path = parts.path.unwrap_or_default();
        format!("/{}", path.trim_matches('/'))
            .trim_end_matches('/')
            .to_string()
    } else {
        entry_point
    };
    if *uri_path == entry_point {
        return Some(String::new());
    }
    uri_path
        .strip_prefix(&format!("{entry_point}/"))
        .map(|rest| format!("/{rest}"))
}

/// `BackendEntryPointResolver::getEntryPointConfiguration()`.
pub(crate) fn entry_point_configuration(backend: &Backend) -> String {
    let configured = backend
        .be(&["entryPoint"])
        .map(to_string)
        .unwrap_or_else(|| "/typo3".into());
    let collapse = |value: &str| {
        let mut out = String::new();
        for c in value.chars() {
            if !(c == '/' && out.ends_with('/')) {
                out.push(c);
            }
        }
        out
    };
    if configured.starts_with("https://")
        || configured.starts_with("http://")
        || configured.starts_with("//")
    {
        return configured.trim_end_matches('/').to_string();
    }
    collapse(configured.trim_matches('/'))
}

/// `BackendEntryPointResolver::getEntryPoint()`: the site path plus the entry point.
fn entry_point(instance: &Instance, backend: &Backend, request: &ServerRequest) -> String {
    let configuration = entry_point_configuration(backend);
    if configuration.contains("//") {
        return configuration;
    }
    format!(
        "{}{configuration}",
        normalized_params(instance, request).site_path
    )
}

/// `BackendEntryPointResolver::getPathFromRequest()`.
pub(crate) fn backend_path_from_request(scope: &Scope<'_>, request: &BackendRequest) -> String {
    let configuration = entry_point_configuration(scope.backend);
    let entry_point = if configuration.contains("//") {
        let path = typo3_site::uri::parse_url(&configuration)
            .and_then(|parts| parts.path)
            .unwrap_or_default();
        format!("/{}", path.trim_matches('/'))
            .trim_end_matches('/')
            .to_string()
    } else {
        format!("{}{configuration}", request.normalized_params.site_path)
    };
    format!("{entry_point}/")
}

/// `BackendEntryPointResolver::getUriFromRequest()`.
pub(crate) fn backend_uri_from_request(
    scope: &Scope<'_>,
    request: &BackendRequest,
    additional_path: &str,
) -> String {
    let configuration = entry_point_configuration(scope.backend);
    let additional = additional_path.trim_start_matches('/');
    if configuration.starts_with("https://") || configuration.starts_with("http://") {
        return format!("{configuration}/{additional}");
    }
    if configuration.starts_with("//") {
        let scheme = if request.normalized_params.is_https {
            "https:"
        } else {
            "http:"
        };
        return format!("{scheme}{configuration}/{additional}");
    }
    format!(
        "{}{configuration}/{additional}",
        request.normalized_params.site_url
    )
}

/// `TYPO3\CMS\Core\Http\Application`: the core middlewares, then the backend for backend
/// routes and the frontend otherwise. Client errors render as the production error page.
pub struct CoreApplication<'i> {
    instance: &'i Instance,
    backend: &'i Backend,
}

impl<'i> CoreApplication<'i> {
    pub fn new(instance: &'i Instance, backend: &'i Backend) -> Self {
        Self { instance, backend }
    }

    /// The core middlewares from the outermost to the innermost.
    pub fn middlewares(&self) -> Vec<&'static str> {
        vec![
            "typo3/cms-core/verify-host-header",
            "typo3/cms-core/normalized-params-attribute",
            "typo3/cms-core/response-propagation",
        ]
    }

    /// Whether the request goes to the backend application.
    pub fn is_backend_request(&self, request: &ServerRequest) -> bool {
        backend_route_path(self.instance, self.backend, request).is_some()
    }

    /// Handles a request like `index.php`; `frontend` runs frontend requests.
    pub fn handle(
        &self,
        request: ServerRequest,
        globals: RequestGlobals,
        frontend: impl FnOnce(ServerRequest) -> Result<Response, Error>,
    ) -> Result<Response, Error> {
        let host = request
            .server_params
            .get("HTTP_HOST")
            .cloned()
            .unwrap_or_default();
        if !self.is_allowed_host(&host, &request.server_params) {
            return Err(Error::exception(
                "UnexpectedValueException",
                1396795884,
                format!(
                    "The current host header value does not match the configured trusted hosts pattern! Check the pattern defined in $GLOBALS['TYPO3_CONF_VARS']['SYS']['trustedHostsPattern'] and adapt it, if you want to allow the current host header '{host}' for your installation."
                ),
            ));
        }
        if !self.is_backend_request(&request) {
            return frontend(request);
        }
        let request_id = globals.request_id.clone();
        let exec_time = globals.exec_time;
        match Application::new(self.instance, self.backend).handle(request, globals) {
            Err(Error::Status {
                status,
                title,
                message,
                code,
                ..
            }) => {
                let body = crate::controller::error_page(
                    self.instance,
                    self.backend,
                    &request_id,
                    exec_time,
                    &title,
                    &message,
                    code,
                    status,
                )?;
                let mut response = Response::new(status);
                response
                    .headers
                    .set("Content-Type", vec!["text/html; charset=UTF-8".into()]);
                response.body = body;
                Ok(response)
            }
            other => other,
        }
    }

    /// `VerifyHostHeader::isAllowedHostHeaderValue()`.
    fn is_allowed_host(&self, host: &str, server: &IndexMap<String, String>) -> bool {
        let pattern = path(&self.instance.system, &["trustedHostsPattern"])
            .map(to_string)
            .unwrap_or_default();
        if pattern.is_empty() {
            return false;
        }
        if pattern == ".*" {
            return true;
        }
        if pattern == "SERVER_NAME" {
            let host = host.to_ascii_lowercase();
            let https = server
                .get("SSL_SESSION_ID")
                .is_some_and(|id| !id.is_empty())
                || server
                    .get("HTTPS")
                    .is_some_and(|https| !https.is_empty() && !https.eq_ignore_ascii_case("off"));
            let (host, port) = match typo3_site::uri::parse_url(&format!("http://{host}")) {
                Some(parts) if parts.port.is_some() => (
                    parts.host.unwrap_or_default(),
                    parts.port.unwrap_or(0).to_string(),
                ),
                _ => (host, if https { "443".into() } else { "80".into() }),
            };
            return server
                .get("SERVER_NAME")
                .is_some_and(|name| host == name.to_ascii_lowercase())
                && server
                    .get("SERVER_PORT")
                    .is_some_and(|server_port| *server_port == port);
        }
        typo3_php::pcre::preg_match(format!("/^{pattern}$/i").as_bytes(), host.as_bytes())
            .is_ok_and(|m| m.is_some())
    }
}
