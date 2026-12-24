//! Backend routing: the route table of the active packages (`Router`, `RouterConfigurator`),
//! matching (`Router::matchResult()`), URL generation (`UriBuilder`) and `RouteRedirect`.

mod table;

use indexmap::IndexMap;
use typo3_core::PackageManager;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::php::{key_string, rawurlencode, to_string};

/// A route as `Configuration/Backend/Routes.php` defines it (generated into `table.rs`).
pub(crate) struct RouteDefinition {
    pub identifier: &'static str,
    pub path: &'static str,
    pub methods: &'static [&'static str],
    pub access: Option<&'static str>,
    pub referrer: Option<&'static str>,
    pub target: &'static str,
    pub parameters: &'static [(&'static str, &'static str)],
    pub redirect: Option<Redirect>,
    pub sudo_mode: Option<&'static str>,
    pub inherit_access_from_module: Option<&'static str>,
    pub request_page_context: bool,
}

/// The `redirect` option: whether a route may be the target after login, with the allowed
/// parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Redirect {
    pub enable: bool,
    pub parameters: &'static [&'static str],
}

/// The routes of one package.
pub(crate) struct PackageRoutes {
    pub package: &'static str,
    pub routes: &'static [RouteDefinition],
    pub ajax_routes: &'static [RouteDefinition],
}

/// A route of a backend module, as the module registry adds it (instance input until the
/// module registry is ported).
#[derive(Debug, Clone)]
pub struct ModuleRoute {
    pub identifier: String,
    pub path: String,
    pub methods: Vec<String>,
    /// The identifier of the module.
    pub module: String,
    pub target: String,
    pub access: Option<String>,
    /// The `sudoMode` option.
    pub sudo_mode: Option<Array>,
    pub package_name: String,
    /// The controller alias and action of a route of an Extbase module.
    pub action: Option<(String, String)>,
}

/// A backend route with the options TYPO3 sets.
#[derive(Debug, Clone)]
pub struct Route {
    pub identifier: String,
    pub path: String,
    pub methods: Vec<String>,
    pub access: Option<String>,
    pub ajax: bool,
    pub target: String,
    pub referrer: Option<String>,
    /// Default URL parameters (`parameters`).
    pub parameters: Vec<(String, String)>,
    redirect: Option<Redirect>,
    pub module: Option<String>,
    pub sudo_mode: Option<Array>,
    pub inherit_access_from_module: Option<String>,
    pub request_page_context: bool,
    pub package_name: String,
    /// The controller alias and action of an Extbase module.
    pub action: Option<(String, String)>,
}

impl Route {
    fn from_definition(definition: &RouteDefinition, package: &str, ajax: bool) -> Self {
        Self {
            identifier: if ajax {
                format!("ajax_{}", definition.identifier)
            } else {
                definition.identifier.to_string()
            },
            path: if ajax {
                format!("/ajax{}", definition.path)
            } else {
                definition.path.to_string()
            },
            methods: definition
                .methods
                .iter()
                .map(|m| m.to_ascii_uppercase())
                .collect(),
            access: definition.access.map(str::to_string),
            ajax,
            target: definition.target.to_string(),
            referrer: definition.referrer.map(str::to_string),
            parameters: definition
                .parameters
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
            redirect: definition.redirect.clone(),
            module: None,
            // the lifetime of all routes of the core
            sudo_mode: definition.sudo_mode.map(|group| {
                [("group", group), ("lifetime", "medium")]
                    .into_iter()
                    .collect()
            }),
            inherit_access_from_module: definition.inherit_access_from_module.map(str::to_string),
            request_page_context: definition.request_page_context,
            package_name: package.to_string(),
            action: None,
        }
    }

    fn from_module_route(route: &ModuleRoute) -> Self {
        Self {
            identifier: route.identifier.clone(),
            path: route.path.clone(),
            methods: route
                .methods
                .iter()
                .map(|m| m.to_ascii_uppercase())
                .collect(),
            access: route.access.clone(),
            ajax: false,
            target: route.target.clone(),
            referrer: None,
            parameters: Vec::new(),
            redirect: None,
            module: Some(route.module.clone()),
            sudo_mode: route.sudo_mode.clone(),
            inherit_access_from_module: None,
            request_page_context: false,
            package_name: route.package_name.clone(),
            action: route.action.clone(),
        }
    }

    /// `access=public` routes need no token.
    pub fn is_public(&self) -> bool {
        self.access.as_deref() == Some("public")
    }

    /// The variables of the path pattern with whether they are optional.
    fn variables(&self) -> Vec<(String, bool)> {
        let mut variables = Vec::new();
        let mut rest = self.path.as_str();
        while let Some(start) = rest.find('{') {
            let Some(end) = rest[start..].find('}') else {
                break;
            };
            let name = &rest[start + 1..start + end];
            match name.strip_suffix('?') {
                Some(name) => variables.push((name.to_string(), true)),
                None => variables.push((name.to_string(), false)),
            }
            rest = &rest[start + end + 1..];
        }
        variables
    }

    /// Symfony's `UrlMatcher` for the simple patterns of backend routes: exact paths, `{name}`
    /// segments and an optional trailing `{name?}`.
    fn match_path(&self, path: &str) -> Option<IndexMap<String, String>> {
        let mut arguments = IndexMap::new();
        let pattern: Vec<&str> = self.path.split('/').collect();
        let segments: Vec<&str> = path.split('/').collect();
        let mut index = 0;
        for (position, part) in pattern.iter().enumerate() {
            if let Some(name) = part.strip_prefix('{').and_then(|p| p.strip_suffix('}')) {
                if let Some(name) = name.strip_suffix('?') {
                    if position == pattern.len() - 1 && segments.len() == index {
                        continue;
                    }
                    let segment = segments.get(index)?;
                    if segment.is_empty() {
                        return None;
                    }
                    arguments.insert(name.to_string(), segment.to_string());
                } else {
                    let segment = segments.get(index)?;
                    if segment.is_empty() {
                        return None;
                    }
                    arguments.insert(name.to_string(), segment.to_string());
                }
            } else if segments.get(index) != Some(part) {
                // An optional trailing variable may drop its separator.
                let optional_follows = pattern
                    .get(position + 1)
                    .is_some_and(|next| next.ends_with("?}"))
                    && position + 2 == pattern.len();
                if optional_follows && part.is_empty() && segments.len() == index {
                    return Some(arguments);
                }
                return None;
            }
            index += 1;
        }
        (index == segments.len()).then_some(arguments)
    }
}

/// `Router` with the routes of the active packages and their modules.
#[derive(Debug, Clone, Default)]
pub struct Router {
    routes: IndexMap<String, Route>,
}

/// `RouteResult`: the matched route and the values of its path variables.
#[derive(Debug, Clone)]
pub struct RouteResult {
    pub route: Route,
    pub arguments: IndexMap<String, String>,
}

/// Why `Router::matchResult()` failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MatchError {
    /// `ResourceNotFoundException`.
    NotFound,
    /// `MethodNotAllowedException` with the allowed methods.
    MethodNotAllowed(Vec<String>),
}

impl Router {
    /// `RouterConfigurator`: the routes of `Routes.php` and `AjaxRoutes.php` of the active
    /// packages in loading order, then the module routes.
    pub fn new(packages: &PackageManager, module_routes: &[ModuleRoute]) -> Self {
        let mut routes = IndexMap::new();
        for package in &packages.active {
            let Some(composer_name) = package.composer_name.as_deref() else {
                continue;
            };
            let Some(definitions) = table::PACKAGES.iter().find(|p| p.package == composer_name)
            else {
                continue;
            };
            for definition in definitions.routes {
                let route = Route::from_definition(definition, composer_name, false);
                routes.insert(route.identifier.clone(), route);
            }
            for definition in definitions.ajax_routes {
                let route = Route::from_definition(definition, composer_name, true);
                routes.insert(route.identifier.clone(), route);
            }
        }
        for module_route in module_routes {
            let route = Route::from_module_route(module_route);
            routes.insert(route.identifier.clone(), route);
        }
        Self { routes }
    }

    /// `getRoutes()` in registration order.
    pub fn routes(&self) -> impl Iterator<Item = &Route> {
        self.routes.values()
    }

    /// `getRoute()`.
    pub fn route(&self, identifier: &str) -> Option<&Route> {
        self.routes.get(identifier)
    }

    /// `match()`: the first route with exactly this path.
    pub fn match_path(&self, path: &str) -> Option<&Route> {
        self.routes.values().find(|route| route.path == path)
    }

    /// `matchResult()` for the backend route path (after the entry point).
    pub fn match_result(
        &self,
        backend_path: &str,
        method: &str,
    ) -> Result<RouteResult, MatchError> {
        let path = if backend_path.is_empty() || backend_path == "/" || backend_path == "/index.php"
        {
            "/login".to_string()
        } else {
            String::from_utf8_lossy(&typo3_routing::php::rawurldecode(backend_path.as_bytes()))
                .into_owned()
        };
        let path = if path.is_empty() {
            "/".to_string()
        } else {
            path
        };
        let method = if method == "HEAD" { "GET" } else { method };
        let mut allowed: Vec<String> = Vec::new();
        for route in self.routes.values() {
            let Some(arguments) = route.match_path(&path) else {
                continue;
            };
            if !route.methods.is_empty() && !route.methods.iter().any(|m| m == method) {
                allowed.extend(route.methods.iter().cloned());
                continue;
            }
            return Ok(RouteResult {
                route: route.clone(),
                arguments,
            });
        }
        if allowed.is_empty() {
            Err(MatchError::NotFound)
        } else {
            let mut unique = Vec::new();
            for method in allowed {
                if !unique.contains(&method) {
                    unique.push(method);
                }
            }
            Err(MatchError::MethodNotAllowed(unique))
        }
    }
}

/// Symfony's `RequestContext` as `RequestContextFactory::fromBackendRequest()` creates it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestContext {
    /// The backend path with trailing slash, e.g. "/typo3/".
    pub base_url: String,
    pub host: String,
    pub scheme: String,
    pub http_port: u16,
    pub https_port: u16,
}

/// The reference types of `UriBuilder`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReferenceType {
    AbsolutePath,
    AbsoluteUrl,
    Shareable,
}

/// `http_build_query($parameters, '', '&', PHP_QUERY_RFC3986)`.
pub(crate) fn http_build_query_rfc3986(parameters: &Array) -> String {
    let mut parts = Vec::new();
    build_query(&mut parts, parameters, None);
    parts.join("&")
}

fn build_query(parts: &mut Vec<String>, array: &Array, prefix: Option<&str>) {
    for (key, value) in array.iter() {
        let key = key_string(key);
        let name = match prefix {
            Some(prefix) => format!("{prefix}%5B{}%5D", rawurlencode(&key)),
            None => rawurlencode(&key),
        };
        match value {
            Value::Array(inner) => build_query(parts, inner, Some(&name)),
            Value::Null | Value::Object(_) => {}
            Value::Bool(b) => parts.push(format!("{name}={}", u8::from(*b))),
            other => parts.push(format!("{name}={}", rawurlencode(&to_string(other)))),
        }
    }
}

/// The URL generation of Symfony's `UrlGenerator` for backend routes.
pub(crate) fn generate_url(
    route: &Route,
    parameters: &Array,
    context: &RequestContext,
    reference_type: ReferenceType,
) -> Result<String, Error> {
    let variables = route.variables();
    let mut path = route.path.clone();
    for (name, optional) in &variables {
        let placeholder = if *optional {
            format!("{{{name}?}}")
        } else {
            format!("{{{name}}}")
        };
        match parameters.get(&Key::from(name.as_str())) {
            Some(value) if !value.is_null() => {
                path = path.replace(&placeholder, &to_string(value));
            }
            _ if *optional => {
                path = path
                    .replace(&format!("/{placeholder}"), "")
                    .replace(&placeholder, "");
            }
            _ => {
                return Err(Error::exception(
                    "Symfony\\Component\\Routing\\Exception\\MissingMandatoryParametersException",
                    0,
                    format!(
                        "Some mandatory parameters are missing (\"{name}\") to generate a URL for route \"{}\".",
                        route.identifier
                    ),
                ));
            }
        }
    }
    let base = context.base_url.trim_end_matches('/');
    let mut url = format!("{base}{}", encode_path(&path));
    let mut extra = Array::new();
    for (key, value) in parameters.iter() {
        if !variables.iter().any(|(name, _)| *name == key_string(key)) {
            extra.insert(key.clone(), value.clone());
        }
    }
    let query = http_build_query_rfc3986(&extra);
    if !query.is_empty() {
        let mut decoded = query;
        for (from, to) in [
            ("%2F", "/"),
            ("%3F", "?"),
            ("%40", "@"),
            ("%3A", ":"),
            ("%21", "!"),
            ("%3B", ";"),
            ("%2C", ","),
            ("%2A", "*"),
            ("%252F", "%2F"),
        ] {
            decoded = decoded.replace(from, to);
        }
        url = format!("{url}?{decoded}");
    }
    if reference_type != ReferenceType::AbsolutePath {
        let port = match context.scheme.as_str() {
            "http" if context.http_port != 80 => format!(":{}", context.http_port),
            "https" if context.https_port != 443 => format!(":{}", context.https_port),
            _ => String::new(),
        };
        url = format!("{}://{}{port}{url}", context.scheme, context.host);
    }
    Ok(url)
}

/// `rawurlencode()` with the characters Symfony keeps in paths decoded.
fn encode_path(value: &str) -> String {
    let mut encoded = rawurlencode(value);
    for (from, to) in [
        ("%2F", "/"),
        ("%40", "@"),
        ("%3A", ":"),
        ("%3B", ";"),
        ("%2C", ","),
        ("%3D", "="),
        ("%2B", "+"),
        ("%21", "!"),
        ("%2A", "*"),
        ("%7C", "|"),
        ("%252F", "%2F"),
    ] {
        encoded = encoded.replace(from, to);
    }
    encoded
}

/// `RouteRedirect`: a route to continue with after login.
#[derive(Debug, Clone)]
pub struct RouteRedirect {
    pub name: String,
    pub parameters: Array,
}

impl RouteRedirect {
    /// `RouteRedirect::create()`: parameters given as query string are parsed.
    pub fn create(name: &str, parameters: &Value) -> Result<Self, Error> {
        let parameters = match parameters {
            Value::String(query) => site_to_php(&typo3_routing::php::parse_str(
                &String::from_utf8_lossy(query),
            )),
            Value::Array(parameters) => parameters.clone(),
            _ => {
                return Err(Error::exception(
                    "LogicException",
                    1627907107,
                    "Params must be array or string",
                ));
            }
        };
        Ok(Self::new(name, parameters))
    }

    fn new(name: &str, mut parameters: Array) -> Self {
        for key in ["token", "route", "redirect", "redirectParams"] {
            parameters.remove(&Key::from(key));
        }
        Self {
            name: name.to_string(),
            parameters,
        }
    }

    /// `createFromRoute()`.
    pub fn from_route(route: &Route, parameters: Array) -> Self {
        Self::new(&route.identifier, parameters)
    }

    /// `createFromRequest()`: the `redirect` and `redirectParams` query parameters.
    pub fn from_query(query: &Array) -> Result<Option<Self>, Error> {
        let name = query.get(&Key::from("redirect"));
        let Some(name) = name.filter(|name| name.to_bool()) else {
            return Ok(None);
        };
        let parameters = query
            .get(&Key::from("redirectParams"))
            .cloned()
            .unwrap_or(Value::Array(Array::new()));
        Self::create(&to_string(name), &parameters).map(Some)
    }

    /// `getFormattedParameters()`.
    pub fn formatted_parameters(&self) -> String {
        http_build_query_rfc3986(&self.parameters)
            .trim_start_matches(['&', '?'])
            .to_string()
    }

    /// `resolve()`: `false` where upstream throws, so the caller links without redirect.
    pub fn resolve(&mut self, router: &Router) -> bool {
        let Some(route) = router.route(&self.name) else {
            return false;
        };
        if route.ajax {
            return false;
        }
        if route.module.is_some() {
            return true;
        }
        if !route.methods.is_empty() && !route.methods.iter().any(|m| m == "GET") {
            return false;
        }
        let Some(redirect) = route.redirect.as_ref().filter(|redirect| redirect.enable) else {
            return false;
        };
        let mut allowed = Array::new();
        for (key, value) in self.parameters.iter() {
            if redirect.parameters.contains(&key_string(key).as_str()) {
                allowed.insert(key.clone(), value.clone());
            }
        }
        self.parameters = allowed;
        true
    }
}

/// A query array of `parse_str()` (site value model) as PHP array.
pub(crate) fn site_to_php(array: &typo3_site::value::Array) -> Array {
    array
        .iter()
        .map(|(key, value)| {
            let key = match key {
                typo3_site::value::Key::Int(i) => Key::Int(*i),
                typo3_site::value::Key::String(s) => Key::from(s.as_str()),
            };
            (key, site_value_to_php(value))
        })
        .collect()
}

pub(crate) fn site_value_to_php(value: &typo3_site::value::Value) -> Value {
    use typo3_site::value::Value as SiteValue;
    match value {
        SiteValue::Null => Value::Null,
        SiteValue::Bool(b) => Value::Bool(*b),
        SiteValue::Int(i) => Value::Int(*i),
        SiteValue::Float(f) => Value::Float(*f),
        SiteValue::String(s) => Value::from(s.as_str()),
        SiteValue::Array(a) | SiteValue::Object(a) => Value::Array(site_to_php(a)),
    }
}
