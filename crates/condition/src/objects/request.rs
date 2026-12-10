//! `RequestWrapper` and the request attributes it exposes: `NormalizedParams`, `PageArguments`
//! and the frontend user.

use std::rc::Rc;

use typo3_php::{Array, Error, Key, Object, Value, Warnings, operators};
use typo3_routing::PageArguments;

use super::{site_array, to_site_value};
use crate::exception::throw;
use crate::php::{Call, find_method, strict_string};

/// What `RequestWrapper` reads of a PSR-7 server request.
#[derive(Clone)]
pub struct Request {
    pub query_params: Array,
    /// `getParsedBody()`: null, an array or an object.
    pub parsed_body: Value,
    /// `getHeaders()`: header name to list of values.
    pub headers: Array,
    pub cookie_params: Array,
    /// The "site" attribute, null where unset.
    pub site: Value,
    /// The "language" attribute, null where unset.
    pub language: Value,
    /// The "normalizedParams" attribute.
    pub normalized_params: Option<NormalizedParams>,
    /// The "routing" attribute where it is `PageArguments`.
    pub routing: Option<PageArguments>,
    /// The "frontend.user" attribute.
    pub frontend_user: Option<FrontendUser>,
}

impl Default for Request {
    /// `new ServerRequest()`.
    fn default() -> Self {
        Self {
            query_params: Array::new(),
            parsed_body: Value::Null,
            headers: Array::new(),
            cookie_params: Array::new(),
            site: Value::Null,
            language: Value::Null,
            normalized_params: None,
            routing: None,
            frontend_user: None,
        }
    }
}

/// `RequestWrapper`: the request methods conditions may call.
pub struct RequestWrapper {
    request: Request,
    normalized_params: Option<Rc<NormalizedParams>>,
    routing: Option<Rc<PageArgumentsObject>>,
    frontend_user: Option<Rc<FrontendUser>>,
}

impl RequestWrapper {
    pub const CLASS: &'static str = "TYPO3\\CMS\\Core\\ExpressionLanguage\\RequestWrapper";
    const METHODS: &'static [&'static str] = &[
        "getQueryParams",
        "getParsedBody",
        "getHeaders",
        "getCookieParams",
        "getSite",
        "getSiteLanguage",
        "getNormalizedParams",
        "getPageArguments",
        "getFrontendUser",
    ];

    /// `new RequestWrapper($request)`; `None` wraps an empty `ServerRequest`.
    pub fn new(request: Option<Request>) -> Self {
        let mut request = request.unwrap_or_default();
        Self {
            normalized_params: request.normalized_params.take().map(Rc::new),
            routing: request
                .routing
                .take()
                .map(|arguments| Rc::new(PageArgumentsObject::new(arguments))),
            frontend_user: request.frontend_user.take().map(Rc::new),
            request,
        }
    }
}

fn shared<T: Object + 'static>(object: &Option<Rc<T>>) -> Value {
    object
        .clone()
        .map_or(Value::Null, |object| Value::Object(object))
}

impl Object for RequestWrapper {
    fn class_name(&self) -> &str {
        Self::CLASS
    }

    fn has_method(&self, name: &str) -> bool {
        find_method(Self::METHODS, name).is_some()
    }

    fn call_method(&self, name: &str, arguments: Vec<Value>) -> Result<Value, Error> {
        let call = Call::new(Self::CLASS, Self::METHODS, name, arguments)?;
        let request = &self.request;
        Ok(match call.method {
            "getQueryParams" => Value::Array(request.query_params.clone()),
            "getParsedBody" => Value::Array(match &request.parsed_body {
                Value::Null => Array::new(),
                body => operators::to_array(body),
            }),
            "getHeaders" => Value::Array(request.headers.clone()),
            "getCookieParams" => Value::Array(request.cookie_params.clone()),
            "getSite" => request.site.clone(),
            "getSiteLanguage" => request.language.clone(),
            "getNormalizedParams" => shared(&self.normalized_params),
            "getPageArguments" => shared(&self.routing),
            _ => shared(&self.frontend_user),
        })
    }
}

/// `NormalizedParams`: the values of its getters.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NormalizedParams {
    pub http_host: String,
    pub is_https: bool,
    pub request_host: String,
    pub request_host_only: String,
    pub request_port: i64,
    pub script_name: String,
    pub request_uri: String,
    pub request_url: String,
    pub request_script: String,
    pub request_dir: String,
    pub is_behind_reverse_proxy: bool,
    pub remote_address: String,
    pub script_filename: String,
    pub document_root: String,
    pub site_url: String,
    pub site_path: String,
    pub site_script: String,
    pub path_info: String,
    pub http_referer: String,
    pub http_user_agent: String,
    pub http_accept_encoding: String,
    pub http_accept_language: String,
    pub remote_host: String,
    pub query_string: String,
}

impl NormalizedParams {
    const CLASS: &'static str = "TYPO3\\CMS\\Core\\Http\\NormalizedParams";
    /// The getters, in the order PHP declares them.
    pub const GETTERS: &'static [&'static str] = &[
        "getHttpHost",
        "isHttps",
        "getRequestHost",
        "getRequestHostOnly",
        "getRequestPort",
        "getScriptName",
        "getRequestUri",
        "getRequestUrl",
        "getRequestScript",
        "getRequestDir",
        "isBehindReverseProxy",
        "getRemoteAddress",
        "getScriptFilename",
        "getDocumentRoot",
        "getSiteUrl",
        "getSitePath",
        "getSiteScript",
        "getPathInfo",
        "getHttpReferer",
        "getHttpUserAgent",
        "getHttpAcceptEncoding",
        "getHttpAcceptLanguage",
        "getRemoteHost",
        "getQueryString",
    ];

    /// The value of a getter of [`Self::GETTERS`].
    pub fn get(&self, getter: &str) -> Value {
        let string = |s: &String| Value::from(s.as_str());
        match getter {
            "getHttpHost" => string(&self.http_host),
            "isHttps" => Value::Bool(self.is_https),
            "getRequestHost" => string(&self.request_host),
            "getRequestHostOnly" => string(&self.request_host_only),
            "getRequestPort" => Value::Int(self.request_port),
            "getScriptName" => string(&self.script_name),
            "getRequestUri" => string(&self.request_uri),
            "getRequestUrl" => string(&self.request_url),
            "getRequestScript" => string(&self.request_script),
            "getRequestDir" => string(&self.request_dir),
            "isBehindReverseProxy" => Value::Bool(self.is_behind_reverse_proxy),
            "getRemoteAddress" => string(&self.remote_address),
            "getScriptFilename" => string(&self.script_filename),
            "getDocumentRoot" => string(&self.document_root),
            "getSiteUrl" => string(&self.site_url),
            "getSitePath" => string(&self.site_path),
            "getSiteScript" => string(&self.site_script),
            "getPathInfo" => string(&self.path_info),
            "getHttpReferer" => string(&self.http_referer),
            "getHttpUserAgent" => string(&self.http_user_agent),
            "getHttpAcceptEncoding" => string(&self.http_accept_encoding),
            "getHttpAcceptLanguage" => string(&self.http_accept_language),
            "getRemoteHost" => string(&self.remote_host),
            _ => string(&self.query_string),
        }
    }

    /// Sets the value of a getter of [`Self::GETTERS`]; other names are ignored.
    pub fn set(&mut self, getter: &str, value: &Value) {
        let text = || {
            String::from_utf8_lossy(&crate::php::to_string(value).unwrap_or_default()).into_owned()
        };
        match getter {
            "getHttpHost" => self.http_host = text(),
            "isHttps" => self.is_https = value.to_bool(),
            "getRequestHost" => self.request_host = text(),
            "getRequestHostOnly" => self.request_host_only = text(),
            "getRequestPort" => {
                self.request_port = operators::to_int(value, &mut Warnings(&mut Vec::new()))
            }
            "getScriptName" => self.script_name = text(),
            "getRequestUri" => self.request_uri = text(),
            "getRequestUrl" => self.request_url = text(),
            "getRequestScript" => self.request_script = text(),
            "getRequestDir" => self.request_dir = text(),
            "isBehindReverseProxy" => self.is_behind_reverse_proxy = value.to_bool(),
            "getRemoteAddress" => self.remote_address = text(),
            "getScriptFilename" => self.script_filename = text(),
            "getDocumentRoot" => self.document_root = text(),
            "getSiteUrl" => self.site_url = text(),
            "getSitePath" => self.site_path = text(),
            "getSiteScript" => self.site_script = text(),
            "getPathInfo" => self.path_info = text(),
            "getHttpReferer" => self.http_referer = text(),
            "getHttpUserAgent" => self.http_user_agent = text(),
            "getHttpAcceptEncoding" => self.http_accept_encoding = text(),
            "getHttpAcceptLanguage" => self.http_accept_language = text(),
            "getRemoteHost" => self.remote_host = text(),
            "getQueryString" => self.query_string = text(),
            _ => {}
        }
    }
}

impl Object for NormalizedParams {
    fn class_name(&self) -> &str {
        Self::CLASS
    }

    fn has_method(&self, name: &str) -> bool {
        find_method(Self::GETTERS, name).is_some()
    }

    fn call_method(&self, name: &str, arguments: Vec<Value>) -> Result<Value, Error> {
        let call = Call::new(Self::CLASS, Self::GETTERS, name, arguments)?;
        Ok(self.get(call.method))
    }
}

/// `PageArguments`.
pub struct PageArgumentsObject {
    arguments: PageArguments,
}

impl PageArgumentsObject {
    const CLASS: &'static str = "TYPO3\\CMS\\Core\\Routing\\PageArguments";
    const METHODS: &'static [&'static str] = &[
        "areDirty",
        "getRouteArguments",
        "getPageId",
        "getPageType",
        "get",
        "getArguments",
        "getStaticArguments",
        "getDynamicArguments",
        "getQueryArguments",
        "offsetExists",
        "offsetGet",
        "offsetSet",
        "offsetUnset",
    ];

    pub fn new(arguments: PageArguments) -> Self {
        Self { arguments }
    }

    fn argument(&self, key: &Value) -> Option<Value> {
        let key = match key {
            Value::Int(i) => Key::Int(*i),
            Value::Bool(b) => Key::Int(i64::from(*b)),
            Value::Null => Key::String(Vec::new()),
            other => Key::from_bytes(&crate::php::to_string(other).ok()?),
        };
        let arguments = site_array(self.arguments.arguments());
        arguments
            .get(&key)
            .filter(|value| !value.is_null())
            .cloned()
    }
}

impl Object for PageArgumentsObject {
    fn class_name(&self) -> &str {
        Self::CLASS
    }

    fn has_method(&self, name: &str) -> bool {
        find_method(Self::METHODS, name).is_some()
    }

    fn call_method(&self, name: &str, arguments: Vec<Value>) -> Result<Value, Error> {
        let call = Call::new(Self::CLASS, Self::METHODS, name, arguments)?;
        let page_arguments = &self.arguments;
        Ok(match call.method {
            "areDirty" => Value::Bool(page_arguments.are_dirty()),
            "getRouteArguments" => Value::Array(site_array(page_arguments.route_arguments())),
            "getPageId" => Value::Int(page_arguments.page_id()),
            "getPageType" => Value::from(page_arguments.page_type()),
            "get" => {
                call.expect(1, false)?;
                let name = call.string(0, "name")?;
                self.argument(&Value::String(name)).unwrap_or(Value::Null)
            }
            "getArguments" => Value::Array(site_array(page_arguments.arguments())),
            "getStaticArguments" => Value::Array(site_array(page_arguments.static_arguments())),
            "getDynamicArguments" => Value::Array(site_array(page_arguments.dynamic_arguments())),
            "getQueryArguments" => Value::Array(site_array(page_arguments.query_arguments())),
            "offsetExists" => {
                call.expect(1, false)?;
                Value::Bool(self.offset_exists(call.arg(0).expect("checked")))
            }
            "offsetGet" => {
                call.expect(1, false)?;
                self.offset_get(call.arg(0).expect("checked"))?
            }
            method => {
                call.expect(if method == "offsetSet" { 2 } else { 1 }, false)?;
                let code = if method == "offsetSet" {
                    1538152266
                } else {
                    1538152269
                };
                return Err(throw(
                    "InvalidArgumentException",
                    code,
                    "PageArguments cannot be modified.",
                ));
            }
        })
    }

    fn is_array_access(&self) -> bool {
        true
    }

    fn offset_exists(&self, offset: &Value) -> bool {
        matches!(offset, Value::String(s) if s == b"pageId" || s == b"pageType")
            || self.argument(offset).is_some()
    }

    fn offset_get(&self, offset: &Value) -> Result<Value, Error> {
        Ok(match offset {
            Value::String(s) if s == b"pageId" => Value::Int(self.arguments.page_id()),
            Value::String(s) if s == b"pageType" => Value::from(self.arguments.page_type()),
            other => self.argument(other).unwrap_or(Value::Null),
        })
    }
}

/// `FrontendUserAuthentication`, as far as conditions read it: the `user` record and the
/// session data.
#[derive(Clone)]
pub struct FrontendUser {
    /// The public `user` property: the user record or null.
    pub user: Value,
    /// The data of the user session; `None` without a session.
    pub session: Option<Array>,
}

impl FrontendUser {
    const CLASS: &'static str = "TYPO3\\CMS\\Frontend\\Authentication\\FrontendUserAuthentication";
    const METHODS: &'static [&'static str] = &["getSessionData"];

    /// `getSessionData($key)`.
    pub fn session_data(&self, key: &Value) -> Result<Value, Error> {
        let Some(session) = &self.session else {
            return Ok(Value::from(""));
        };
        let key = strict_string(key, "TYPO3\\CMS\\Core\\Session\\UserSession::get", 1, "key")?;
        Ok(session
            .get(&Key::from_bytes(&key))
            .cloned()
            .unwrap_or(Value::Null))
    }
}

impl Object for FrontendUser {
    fn class_name(&self) -> &str {
        Self::CLASS
    }

    fn property(&self, name: &str) -> Option<Value> {
        (name == "user").then(|| self.user.clone())
    }

    fn has_method(&self, name: &str) -> bool {
        find_method(Self::METHODS, name).is_some()
    }

    fn call_method(&self, name: &str, arguments: Vec<Value>) -> Result<Value, Error> {
        let call = Call::new(Self::CLASS, Self::METHODS, name, arguments)?;
        call.expect(1, false)?;
        self.session_data(call.arg(0).expect("checked"))
    }
}

/// PageArguments from PHP arrays: `new PageArguments($pageId, $pageType, $routeArguments,
/// $staticArguments, $remainingArguments)`.
pub fn page_arguments(
    page_id: i64,
    page_type: &str,
    route_arguments: &Array,
    static_arguments: &Array,
    remaining_arguments: &Array,
) -> PageArguments {
    let convert = |array: &Array| match to_site_value(&Value::Array(array.clone())) {
        typo3_site::Value::Array(array) => array,
        _ => unreachable!("arrays convert to arrays"),
    };
    PageArguments::new(
        page_id,
        page_type.to_string(),
        &convert(route_arguments),
        &convert(static_arguments),
        &convert(remaining_arguments),
    )
}
