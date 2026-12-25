//! Backend routing: the routes of the environment (`Router`), matching
//! (`Router::matchResult()`), URL generation (`UriBuilder`) and `RouteRedirect`.

use indexmap::IndexMap;
use typo3_php::{Array, Key, Value};
use typo3_routing::PathPattern;

use crate::Error;
use crate::module::ModuleRegistry;
use crate::php::{key_string, path, rawurlencode, to_string};

/// A backend route with the options TYPO3 sets.
#[derive(Clone)]
pub struct Route {
    pub identifier: String,
    /// The path with `{name}` for each placeholder.
    pub path: String,
    pattern: PathPattern,
    pub methods: Vec<String>,
    pub access: Option<String>,
    pub ajax: bool,
    pub target: String,
    pub referrer: Option<String>,
    /// Default URL parameters (`parameters`).
    pub parameters: Array,
    /// The `redirect` option: whether the route may be the target after login, with the
    /// allowed parameters.
    redirect: Option<Array>,
    /// The identifier of the module.
    pub module: Option<String>,
    pub sudo_mode: Option<Array>,
    pub inherit_access_from_module: Option<String>,
    pub request_page_context: bool,
    pub package_name: String,
    /// The controller alias and action of an Extbase module.
    pub action: Option<(String, String)>,
}

impl Route {
    /// A route of the environment: path, methods, defaults, requirements and options.
    fn new(identifier: &str, route: &Array) -> Result<Self, Error> {
        let get = |keys: &[&str]| path(route, keys).filter(|value| !value.is_null());
        let text = |name: &str| get(&["options", name]).map(to_string);
        let array = |name: &str| match get(&["options", name]) {
            Some(Value::Array(array)) => Some(array.clone()),
            _ => None,
        };
        let invalid = |message: &str| {
            Error::exception(
                "InvalidArgumentException",
                0,
                format!("The backend route \"{identifier}\": {message}"),
            )
        };
        // An option that restricts access must not get lost because of its type
        if let Some(name) = [
            "access",
            "referrer",
            "inheritAccessFromModule",
            "module",
            "target",
        ]
        .into_iter()
        .find(|name| get(&["options", name]).is_some_and(|value| value.as_str().is_none()))
        {
            return Err(invalid(&format!("\"{name}\" is not a string")));
        }
        let requirements = match get(&["requirements"]) {
            Some(Value::Array(requirements)) => requirements
                .iter()
                .map(|(name, regex)| (key_string(name), to_string(regex)))
                .collect(),
            _ => IndexMap::new(),
        };
        let defaults = match get(&["defaults"]) {
            Some(Value::Array(defaults)) => php_to_site(defaults),
            _ => Default::default(),
        };
        let utf8 = get(&["options", "utf8"]).is_some_and(Value::to_bool);
        let route_path = get(&["path"]).map(to_string).unwrap_or_default();
        let pattern = PathPattern::new(&route_path, defaults, &requirements, utf8)
            .map_err(|error| invalid(&error.message))?;
        Ok(Self {
            identifier: identifier.to_string(),
            path: pattern.path().to_string(),
            pattern,
            methods: match get(&["methods"]) {
                Some(Value::Array(methods)) => methods.values().map(to_string).collect(),
                _ => Vec::new(),
            },
            access: text("access"),
            ajax: get(&["options", "ajax"]).is_some_and(Value::to_bool),
            target: text("target").unwrap_or_default(),
            referrer: text("referrer"),
            parameters: array("parameters").unwrap_or_default(),
            redirect: array("redirect"),
            module: text("module"),
            sudo_mode: array("sudoMode"),
            inherit_access_from_module: text("inheritAccessFromModule"),
            request_page_context: get(&["options", "options", "requestPageContext"])
                .is_some_and(Value::to_bool),
            package_name: text("packageName").unwrap_or_default(),
            action: text("controller").zip(text("action")),
        })
    }

    /// `access=public` routes need no token.
    pub fn is_public(&self) -> bool {
        self.access.as_deref() == Some("public")
    }
}

/// `Router` with the routes of the active packages and their modules.
#[derive(Clone, Default)]
pub struct Router {
    routes: IndexMap<String, Route>,
    aliases: IndexMap<String, String>,
}

/// `RouteResult`: the matched route and the values of its path variables.
#[derive(Clone)]
pub struct RouteResult {
    pub route: Route,
    pub arguments: Array,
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
    /// `RouterConfigurator`: the routes of the environment, those of the modules last.
    pub fn new(definitions: &Array, modules: &ModuleRegistry) -> Result<Self, Error> {
        let mut router = Self::default();
        for (identifier, definition) in definitions.iter() {
            let identifier = key_string(identifier);
            let Value::Array(definition) = definition else {
                continue;
            };
            let route = Route::new(&identifier, definition)?;
            let mut aliases: Vec<String> = match path(definition, &["aliases"]) {
                Some(Value::Array(aliases)) => aliases.values().map(to_string).collect(),
                _ => Vec::new(),
            };
            if route.module.as_ref() == Some(&identifier) {
                let module = modules.module(&identifier);
                aliases.extend(module.into_iter().flat_map(|module| module.aliases.clone()));
            }
            if aliases.contains(&identifier) {
                return Err(Error::exception(
                    "Symfony\\Component\\Routing\\Exception\\InvalidArgumentException",
                    0,
                    format!("Route alias \"{identifier}\" can not reference itself."),
                ));
            }
            router.aliases.shift_remove(&identifier);
            router.routes.insert(identifier.clone(), route);
            for alias in aliases {
                router.routes.shift_remove(&alias);
                router.aliases.insert(alias, identifier.clone());
            }
        }
        Ok(router)
    }

    /// `getRoutes()` in registration order, without aliases.
    pub fn routes(&self) -> impl Iterator<Item = &Route> {
        self.routes.values()
    }

    /// `getRoute()`, also by an alias.
    pub fn route(&self, identifier: &str) -> Option<&Route> {
        let mut identifier = identifier;
        // An alias of an alias; no more steps than aliases, as they may refer to each other
        for _ in 0..=self.aliases.len() {
            match self.aliases.get(identifier) {
                Some(target) => identifier = target,
                None => return self.routes.get(identifier),
            }
        }
        None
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
            b"/login".to_vec()
        } else {
            typo3_routing::php::rawurldecode(backend_path.as_bytes())
        };
        let method = if method == "HEAD" { "GET" } else { method };
        let mut allowed: Vec<String> = Vec::new();
        for route in self.routes.values() {
            // The pattern compiled when the router was built
            let Ok(Some(arguments)) = route.pattern.match_path(&path) else {
                continue;
            };
            if !route.methods.is_empty() && !route.methods.iter().any(|m| m == method) {
                for method in &route.methods {
                    if !allowed.contains(method) {
                        allowed.push(method.clone());
                    }
                }
                continue;
            }
            return Ok(RouteResult {
                route: route.clone(),
                arguments: site_to_php(&arguments),
            });
        }
        if allowed.is_empty() {
            Err(MatchError::NotFound)
        } else {
            Err(MatchError::MethodNotAllowed(allowed))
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
    name: &str,
    parameters: &Array,
    context: &RequestContext,
    reference_type: ReferenceType,
) -> Result<String, Error> {
    let failed =
        |error: typo3_routing::Error| Error::exception(error.class, error.code, error.message);
    let variables = route.pattern.variables().map_err(failed)?;
    let (values, extra): (Vec<_>, Vec<_>) = parameters
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .partition(|(key, _)| variables.contains(&key_string(key)));
    let values = php_to_site(&values.into_iter().collect());
    let path = route.pattern.generate(name, &values).map_err(failed)?;
    let base = context.base_url.trim_end_matches('/');
    let mut url = format!("{base}{path}");
    let extra: Array = extra.into_iter().collect();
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
        let setting = |name: &str| route.redirect.as_ref().and_then(|r| path(r, &[name]));
        if !matches!(setting("enable"), Some(Value::Bool(true))) {
            return false;
        }
        self.parameters = match setting("parameters") {
            Some(Value::Array(allowed)) => intersect_recursive(&self.parameters, allowed),
            Some(allowed) if allowed.to_bool() => {
                intersect_recursive(&self.parameters, &[allowed.clone()].into_iter().collect())
            }
            _ => Array::new(),
        };
        true
    }
}

/// `ArrayUtility::intersectRecursive()`.
fn intersect_recursive(source: &Array, mask: &Array) -> Array {
    let mut intersection = Array::new();
    for (key, value) in source.iter() {
        match (value, mask.get(key)) {
            (_, None) => {}
            (Value::Array(value), Some(Value::Array(mask))) => {
                let value = intersect_recursive(value, mask);
                if !value.is_empty() {
                    intersection.insert(key.clone(), value);
                }
            }
            _ => {
                intersection.insert(key.clone(), value.clone());
            }
        }
    }
    intersection
}

/// Values of a path for the router; what is no scalar is its string.
fn php_to_site(array: &Array) -> typo3_site::value::Array {
    use typo3_site::value::Value as SiteValue;
    array
        .iter()
        .map(|(key, value)| {
            let value = match value {
                Value::Null => SiteValue::Null,
                value => SiteValue::from(to_string(value)),
            };
            (key_string(key).into(), value)
        })
        .collect()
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
