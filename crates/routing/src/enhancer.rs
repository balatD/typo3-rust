//! `Routing\Enhancer`: `SimpleEnhancer`, `PluginEnhancer`, Extbase's `ExtbasePluginEnhancer`
//! and `PageTypeDecorator`, created by the `EnhancerFactory`.

use std::cell::Cell;
use std::rc::Rc;

use indexmap::IndexMap;
use typo3_page::Field;
use typo3_php::pcre;
use typo3_site::value::{Array, Key, Value};

use crate::Error;
use crate::aspect::Aspect;
use crate::page_arguments::PageArguments;
use crate::php::{
    array_diff_key, array_diff_key_recursive, array_replace, array_replace_recursive,
    intersect_names,
};
use crate::symfony::{Route, RouteCollection};
use crate::variable_processor::{VariableProcessor, php_empty, str_replace_pairs};

const ROUTE_PATH_DELIMITERS: [&str; 4] = [".", "-", "_", "/"];

thread_local! {
    static OBJECT_IDS: Cell<usize> = const { Cell::new(0) };
}

/// A stand-in for `spl_object_id()` in route names.
fn object_id() -> usize {
    OBJECT_IDS.with(|ids| {
        let id = ids.get() + 1;
        ids.set(id);
        id
    })
}

#[derive(Debug)]
enum Kind {
    Simple,
    Plugin,
    Extbase {
        routes: Array,
    },
    PageType {
        default: String,
        index: String,
        map: Array,
    },
}

/// A route enhancer with its configuration and aspects.
#[derive(Debug)]
pub(crate) struct Enhancer {
    kind: Kind,
    configuration: Array,
    namespace: String,
    aspects: IndexMap<String, Rc<Aspect>>,
    variable_processor: VariableProcessor,
}

fn type_error(message: &str) -> Error {
    Error::new("TypeError", 0, message)
}

fn array_value(array: &Array, name: &str) -> Array {
    array
        .get(name)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// Requirements as the `string` arguments Symfony takes.
fn requirement_map(requirements: &Array) -> IndexMap<String, String> {
    requirements
        .iter()
        .map(|(key, value)| (key.to_php_string(), value.to_php_string()))
        .collect()
}

/// `(int)` page id of `buildResult()`: workspace and language parent first.
fn result_page_id(page: &typo3_page::Record) -> i64 {
    let int = |name: &str| page.get(name).map_or(0, Field::as_int);
    let page_id =
        if page.get("t3ver_oid").is_some_and(|v| *v != Field::Null) && int("t3ver_oid") > 0 {
            int("t3ver_oid")
        } else {
            int("uid")
        };
    if int("l10n_parent") > 0 {
        int("l10n_parent")
    } else {
        page_id
    }
}

/// `$page['MPvar'] ?? ''` when truthy.
pub(crate) fn mount_point_variable(page: &typo3_page::Record) -> Option<Value> {
    page.get("MPvar")
        .filter(|value| value.is_truthy())
        .map(|value| Value::String(value.as_string()))
}

impl Enhancer {
    /// `EnhancerFactory::create()`.
    pub fn create(configuration: &Array) -> Result<Self, Error> {
        let kind_name = configuration
            .get("type")
            .map(Value::to_php_string)
            .unwrap_or_default();
        if php_empty(&kind_name) {
            return Err(Error::new(
                "InvalidArgumentException",
                1537298284,
                "Enhancer type cannot be empty",
            ));
        }
        let mut configuration = configuration.clone();
        configuration.remove("type");
        let namespace = configuration
            .get("namespace")
            .map(Value::to_php_string)
            .unwrap_or_default();
        let (kind, namespace) = match kind_name.as_str() {
            "Simple" => (Kind::Simple, String::new()),
            "Plugin" => (Kind::Plugin, namespace),
            "Extbase" => {
                let mut namespace = namespace;
                if namespace.is_empty()
                    && configuration.isset("extension")
                    && configuration.isset("plugin")
                {
                    let extension = configuration
                        .get("extension")
                        .map(Value::to_php_string)
                        .unwrap_or_default()
                        .replace(['_', ' '], "");
                    let plugin = configuration
                        .get("plugin")
                        .map(Value::to_php_string)
                        .unwrap_or_default();
                    namespace = format!(
                        "tx_{}",
                        format!("{extension}_{plugin}").to_ascii_lowercase()
                    );
                }
                (
                    Kind::Extbase {
                        routes: array_value(&configuration, "routes"),
                    },
                    namespace,
                )
            }
            "PageType" => {
                let default = match configuration.get("default") {
                    None | Some(Value::Null) => String::new(),
                    Some(Value::String(default)) => default.clone(),
                    Some(_) => {
                        return Err(Error::new(
                            "InvalidArgumentException",
                            1538327508,
                            "default must be string",
                        ));
                    }
                };
                let index = match configuration.get("index") {
                    None | Some(Value::Null) => "index".to_string(),
                    Some(Value::String(index)) => index.clone(),
                    Some(_) => {
                        return Err(Error::new(
                            "InvalidArgumentException",
                            1538327509,
                            "index must be string",
                        ));
                    }
                };
                let map = match configuration.get("map") {
                    Some(Value::Array(map)) => map
                        .iter()
                        .map(|(key, value)| (key.clone(), Value::String(value.to_php_string())))
                        .collect(),
                    _ => {
                        return Err(Error::new(
                            "InvalidArgumentException",
                            1538327510,
                            "map must be array",
                        ));
                    }
                };
                (
                    Kind::PageType {
                        default,
                        index,
                        map,
                    },
                    String::new(),
                )
            }
            _ => {
                return Err(Error::new(
                    "OutOfRangeException",
                    1537277222,
                    format!("No enhancer found for {kind_name}"),
                ));
            }
        };
        Ok(Self {
            kind,
            configuration,
            namespace,
            aspects: IndexMap::new(),
            variable_processor: VariableProcessor::default(),
        })
    }

    pub fn set_aspects(&mut self, aspects: IndexMap<String, Rc<Aspect>>) {
        self.aspects = aspects;
    }

    /// `DecoratingEnhancerInterface`.
    pub fn is_decorating(&self) -> bool {
        matches!(self.kind, Kind::PageType { .. })
    }

    /// `RoutingEnhancerInterface`, also `InflatableEnhancerInterface` and `ResultingInterface`.
    pub fn is_routing(&self) -> bool {
        !self.is_decorating()
    }

    fn namespace(&self) -> Option<&str> {
        match self.kind {
            Kind::Plugin | Kind::Extbase { .. } => Some(&self.namespace),
            _ => None,
        }
    }

    /// `modifyRoutePath()`.
    fn modify_route_path(&self, route_path: &str) -> String {
        let mut pairs = Vec::new();
        for (name, aspect) in &self.aspects {
            if !aspect.is_modifiable() {
                continue;
            }
            if let Some(value) = aspect.modify() {
                pairs.push((format!("{{{name}}}"), value.clone()));
                pairs.push((format!("{{!{name}}}"), value));
            }
        }
        str_replace_pairs(&pairs, route_path)
    }

    fn route_path(configuration: &Array) -> Result<String, Error> {
        match configuration.get("routePath") {
            Some(Value::String(path)) => Ok(path.clone()),
            Some(value) if value.is_scalar() => Err(type_error("routePath must be of type string")),
            _ => Err(type_error(
                "TYPO3\\CMS\\Core\\Routing\\Enhancer\\AbstractEnhancer::modifyRoutePath(): Argument #1 ($routePath) must be of type string, null given",
            )),
        }
    }

    /// `getVariant()` of the routing enhancers.
    fn variant(
        self: &Rc<Self>,
        default_route: &Route,
        configuration: &Array,
    ) -> Result<Route, Error> {
        let arguments = array_value(configuration, "_arguments");
        let namespace = self.namespace();
        let processor = &self.variable_processor;
        let route_path = self.modify_route_path(&Self::route_path(configuration)?);
        let route_path = processor.deflate_route_path(&route_path, namespace, &arguments);
        let path = format!(
            "{}/{}",
            default_route.path().trim_end_matches('/'),
            route_path.trim_start_matches('/')
        );
        let mut variant = default_route.clone();
        if let Kind::Extbase { .. } = self.kind {
            variant.options.utf8 = true;
            variant.set_defaults(&Array::new());
            variant.set_requirements(&IndexMap::new())?;
        }
        variant.set_path(&path)?;
        variant.options.enhancer = Some(self.clone());
        variant.options.arguments = Some(arguments.clone());
        let defaults = processor.deflate_keys(
            &array_value(&self.configuration, "defaults"),
            namespace,
            &arguments,
            true,
        );
        let mut defaults = intersect_names(&defaults, &variant.path_variables()?);
        if let Kind::Extbase { .. } = self.kind
            && let Some(controller) = configuration.get("_controller")
        {
            defaults.insert("_controller", controller.clone());
        }
        variant.set_defaults(&defaults);
        self.apply_route_aspects(&mut variant, namespace);
        self.apply_requirements(
            &mut variant,
            &array_value(&self.configuration, "requirements"),
            namespace,
        )?;
        self.apply_static_variables(
            &mut variant,
            &array_value(&self.configuration, "static"),
            namespace,
        )?;
        Ok(variant)
    }

    fn apply_route_aspects(&self, route: &mut Route, namespace: Option<&str>) {
        if self.aspects.is_empty() {
            return;
        }
        let names = self.variable_processor.deflate_names(
            self.aspects.keys().cloned().collect(),
            namespace,
            &route.arguments(),
        );
        let mut aspects = IndexMap::new();
        for (name, aspect) in names.into_iter().zip(self.aspects.values()) {
            aspects.insert(name, aspect.clone());
        }
        route.set_aspects(aspects);
    }

    fn apply_requirements(
        &self,
        route: &mut Route,
        requirements: &Array,
        namespace: Option<&str>,
    ) -> Result<(), Error> {
        let requirements =
            self.variable_processor
                .deflate_keys(requirements, namespace, &route.arguments(), true);
        let mut requirements = intersect_names(&requirements, &route.path_variables()?);
        for name in route.aspects().keys() {
            if !requirements.isset(name.as_str()) {
                requirements.insert(name.as_str(), Value::from(".+"));
            }
        }
        route.set_requirements(&requirement_map(&requirements))
    }

    fn apply_static_variables(
        &self,
        route: &mut Route,
        variables: &Array,
        namespace: Option<&str>,
    ) -> Result<(), Error> {
        let variables: Array = variables
            .iter()
            .filter(|(_, definition)| **definition == Value::Bool(true))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let variables =
            self.variable_processor
                .deflate_keys(&variables, namespace, &route.arguments(), true);
        let variables = intersect_names(&variables, &route.path_variables()?);
        let variables: Array = variables
            .iter()
            .filter(|(key, _)| !route.aspects().contains_key(&key.to_php_string()))
            .filter(|(key, _)| route.requirements().contains_key(&key.to_php_string()))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        route.options.static_variables = Some(variables);
        Ok(())
    }

    /// `enhanceForMatching()`.
    pub fn enhance_for_matching(
        self: &Rc<Self>,
        collection: &mut RouteCollection,
    ) -> Result<(), Error> {
        let default_route = collection.get("default").expect("default route").clone();
        match &self.kind {
            Kind::Simple => {
                let variant = self.variant(&default_route, &self.configuration)?;
                collection.add(format!("enhancer_{}", object_id()), variant);
            }
            Kind::Plugin => {
                let variant = self.variant(&default_route, &self.configuration)?;
                collection.add(
                    format!("enhancer_{}_{}", self.namespace, object_id()),
                    variant,
                );
            }
            Kind::Extbase { routes } => {
                for (index, configuration) in routes.values().enumerate() {
                    let configuration = configuration.as_array().cloned().unwrap_or_default();
                    let route = self.variant(&default_route, &configuration)?;
                    collection.add(format!("{}_{index}", self.namespace), route);
                }
            }
            Kind::PageType { .. } => {}
        }
        Ok(())
    }

    /// `enhanceForGeneration()`.
    pub fn enhance_for_generation(
        self: &Rc<Self>,
        collection: &mut RouteCollection,
        parameters: &Array,
    ) -> Result<(), Error> {
        let default_route = collection.get("default").expect("default route").clone();
        let processor = &self.variable_processor;
        match &self.kind {
            Kind::Simple | Kind::Plugin => {
                if matches!(self.kind, Kind::Plugin)
                    && !matches!(
                        parameters.get(self.namespace.as_str()),
                        Some(Value::Array(_))
                    )
                {
                    return Ok(());
                }
                let variant = self.variant(&default_route, &self.configuration)?;
                let variables = variant.path_variables()?;
                let deflated = match self.kind {
                    Kind::Simple => processor.deflate_parameters(parameters, &variant.arguments()),
                    _ => processor.deflate_namespace_parameters(
                        parameters,
                        &self.namespace,
                        &variant.arguments(),
                    ),
                };
                let merged = array_replace(variant.defaults(), &deflated);
                if variables.is_empty()
                    || variables
                        .iter()
                        .any(|name| !merged.contains_key(name.as_str()))
                {
                    return Ok(());
                }
                let mut variant = variant;
                variant.options.deflated_parameters = Some(deflated);
                let name = match self.kind {
                    Kind::Simple => format!("enhancer_{}", object_id()),
                    _ => format!("enhancer_{}_{}", self.namespace, object_id()),
                };
                collection.add(name, variant);
            }
            Kind::Extbase { routes } => {
                let Some(Value::Array(namespaced)) = parameters.get(self.namespace.as_str()) else {
                    return Ok(());
                };
                let mut original = parameters.clone();
                let mut namespaced = namespaced.clone();
                let default_controller = self
                    .configuration
                    .get("defaultController")
                    .filter(|value| value.truthy());
                if !has_controller_action_values(&namespaced)
                    && let Some(default_controller) = default_controller
                {
                    let Value::String(default_controller) = default_controller else {
                        return Err(type_error("defaultController must be of type string"));
                    };
                    apply_controller_action_values(default_controller, &mut namespaced, true);
                    original.insert(self.namespace.as_str(), Value::Array(namespaced.clone()));
                }
                let mut index = 0;
                for configuration in routes.values() {
                    let configuration = configuration.as_array().cloned().unwrap_or_default();
                    let variant = self.variant(&default_route, &configuration)?;
                    if !self.verify_required_parameters(&variant, &namespaced) {
                        continue;
                    }
                    let mut parameters = original.clone();
                    if let Some(Value::Array(namespaced)) =
                        parameters.get_mut(self.namespace.as_str())
                    {
                        namespaced.remove("action");
                        namespaced.remove("controller");
                    }
                    let variables = variant.path_variables()?;
                    let deflated = processor.deflate_namespace_parameters(
                        &parameters,
                        &self.namespace,
                        &variant.arguments(),
                    );
                    let merged = array_replace(variant.defaults(), &deflated);
                    if variables
                        .iter()
                        .any(|name| !merged.contains_key(name.as_str()))
                    {
                        continue;
                    }
                    let mut variant = variant;
                    variant.options.deflated_parameters = Some(deflated);
                    collection.add(format!("{}_{index}", self.namespace), variant);
                    index += 1;
                }
            }
            Kind::PageType { .. } => {}
        }
        Ok(())
    }

    fn verify_required_parameters(&self, route: &Route, namespaced: &Array) -> bool {
        if !route.has_default("_controller") {
            return false;
        }
        let controller = route
            .defaults()
            .get("_controller")
            .map(Value::to_php_string)
            .unwrap_or_default();
        let mut parts = controller.split("::");
        let controller_name = parts.next().unwrap_or_default();
        let action_name = parts.next();
        let matches = |name: &str, expected: Option<&str>| matches!((namespaced.get(name), expected), (Some(Value::String(given)), Some(expected)) if given == expected);
        matches("controller", Some(controller_name)) && matches("action", action_name)
    }

    /// `inflateParameters()`.
    pub fn inflate_parameters(
        &self,
        parameters: &Array,
        internals: &Array,
    ) -> Result<Array, Error> {
        let processor = &self.variable_processor;
        match &self.kind {
            Kind::Simple => processor.inflate_parameters(parameters, internals),
            Kind::Plugin => {
                processor.inflate_namespace_parameters(parameters, &self.namespace, &Array::new())
            }
            Kind::Extbase { .. } => {
                let mut parameters = processor.inflate_namespace_parameters(
                    parameters,
                    &self.namespace,
                    &Array::new(),
                )?;
                if !parameters.isset(self.namespace.as_str()) {
                    parameters.insert(self.namespace.as_str(), Value::Array(Array::new()));
                }
                let Some(controller) = internals.get("_controller").filter(|value| value.truthy())
                else {
                    return Ok(parameters);
                };
                let controller = controller.to_php_string();
                if let Some(Value::Array(namespaced)) = parameters.get_mut(self.namespace.as_str())
                {
                    apply_controller_action_values(&controller, namespaced, false);
                }
                Ok(parameters)
            }
            Kind::PageType { .. } => Ok(parameters.clone()),
        }
    }

    /// `buildResult()` of `SimpleEnhancer` and `PluginEnhancer`.
    pub fn build_result(
        &self,
        route: &Route,
        results: &Array,
        remaining: &Array,
    ) -> Result<PageArguments, Error> {
        let variables = route.path_variables()?;
        let parameters = intersect_names(results, &variables);
        let internals = array_diff_key(results, &parameters);
        let matched: Vec<String> = parameters.keys().map(Key::to_php_string).collect();
        let static_mappers = route.filter_aspects(Aspect::is_static_mappable, &matched);
        let static_variables = route.options.static_variables.clone().unwrap_or_default();
        let dynamic_candidates: Array = parameters
            .iter()
            .filter(|(key, _)| !static_mappers.contains_key(&key.to_php_string()))
            .filter(|(key, _)| !static_variables.contains_key((*key).clone()))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let mut route_arguments = self.inflate_parameters(&parameters, &internals)?;
        let dynamic_arguments = match self.kind {
            Kind::Simple => self.inflate_parameters(&dynamic_candidates, &Array::new())?,
            _ => self.variable_processor.inflate_namespace_parameters(
                &dynamic_candidates,
                &self.namespace,
                &Array::new(),
            )?,
        };
        let static_arguments = array_diff_key_recursive(&route_arguments, &dynamic_arguments);
        let page = route.options.page.clone().unwrap_or_default();
        let page_id = result_page_id(&page);
        if let Some(mount_point) = mount_point_variable(&page) {
            route_arguments.insert("MP", mount_point);
        }
        let mut remaining = remaining.clone();
        let page_type = resolve_type(route, &mut remaining, false);
        Ok(PageArguments::new(
            page_id,
            page_type,
            &route_arguments,
            &static_arguments,
            &remaining,
        ))
    }

    /// `getRoutePathRedecorationPattern()`.
    pub fn redecoration_pattern(&self) -> String {
        self.page_type_pattern(false)
    }

    fn page_type_pattern(&self, use_names: bool) -> String {
        let Kind::PageType {
            default,
            index,
            map,
        } = &self.kind
        else {
            return String::new();
        };
        let mut items: Vec<String> = map.keys().map(Key::to_php_string).collect();
        let default_is_key = map
            .keys()
            .any(|key| matches!(key, Key::String(key) if key == default));
        if !default.is_empty() && !default_is_key {
            items.push(default.clone());
        }
        let needs_slash =
            |value: &String| !ROUTE_PATH_DELIMITERS.contains(&value.get(..1).unwrap_or_default());
        let slashed: Vec<String> = items
            .iter()
            .filter(|item| needs_slash(item))
            .cloned()
            .collect();
        let regular: Vec<String> = items
            .iter()
            .filter(|item| !slashed.contains(item))
            .cloned()
            .collect();
        let quote = |value: &String| {
            String::from_utf8_lossy(&pcre::preg_quote(value.as_bytes(), Some(b'#'))).into_owned()
        };
        let slashed: Vec<String> = slashed.iter().map(quote).collect();
        let regular: Vec<String> = regular.iter().map(quote).collect();
        let name = |name: &str| {
            if use_names {
                format!("?P<{name}>")
            } else {
                String::new()
            }
        };
        let mut patterns = Vec::new();
        if !slashed.is_empty() {
            patterns.push(format!(
                "(?:^|/)({}{})",
                name("slashedItems"),
                slashed.join("|")
            ));
        }
        if !regular.is_empty() && !php_empty(index) {
            patterns.push(format!(
                "^{}({}(?:{}))",
                quote(index),
                name("indexItems"),
                regular.join("|")
            ));
        }
        if !regular.is_empty() {
            patterns.push(format!("({}{})", name("regularItems"), regular.join("|")));
        }
        format!("(?:{})$", patterns.join("|"))
    }

    /// `decorateForMatching()`.
    pub fn decorate_for_matching(
        &self,
        collection: &mut RouteCollection,
        route_path: &str,
    ) -> Result<(), Error> {
        let Kind::PageType { default, map, .. } = &self.kind else {
            return Ok(());
        };
        let mut decorated_path = None;
        let mut decorated_parameters = None;
        let pattern = format!("#(?P<decoration>(?:{}))#", self.page_type_pattern(true));
        if let Ok(Some(found)) = pcre::preg_match(pattern.as_bytes(), route_path.as_bytes()) {
            let group = |name: &str| -> Option<String> {
                let index = found
                    .names()
                    .iter()
                    .position(|n| n.as_deref() == Some(name.as_bytes()))?;
                found
                    .span(index)
                    .map(|(start, end)| route_path[start..end].to_string())
            };
            let Some(value) = group("decoration") else {
                return Err(Error::new(
                    "UnexpectedValueException",
                    1538335671,
                    "Unexpected null value at end of URL",
                ));
            };
            let parameter = group("indexItems")
                .or_else(|| group("slashedItems"))
                .or_else(|| group("regularItems"))
                .unwrap_or_default();
            let quoted = String::from_utf8_lossy(&pcre::preg_quote(value.as_bytes(), Some(b'#')))
                .into_owned();
            let replaced = pcre::preg_replace(
                format!("#{quoted}$#").as_bytes(),
                b"",
                route_path.as_bytes(),
                -1,
            )
            .map(crate::php::lossy)
            .unwrap_or_default();
            decorated_path = Some(replaced);
            if let Some(mapped) = map
                .get(Key::from(parameter.as_str()))
                .filter(|v| !v.is_null())
            {
                decorated_parameters =
                    Some(Array::from_iter([(Key::from("type"), mapped.clone())]));
            } else if *default == value {
                decorated_parameters = Some(Array::from_iter([(Key::from("type"), Value::Int(0))]));
            }
        }
        for route in collection.routes_mut() {
            if let Some(path) = &decorated_path {
                route.options.decorated_route_path = Some(format!("/{}", path.trim_matches('/')));
            }
            if let Some(parameters) = &decorated_parameters {
                route.options.decorated_parameters = Some(parameters.clone());
            }
        }
        Ok(())
    }

    /// `decorateForGeneration()`.
    pub fn decorate_for_generation(
        &self,
        collection: &mut RouteCollection,
        parameters: &Array,
    ) -> Result<(), Error> {
        let Kind::PageType {
            default,
            index,
            map,
        } = &self.kind
        else {
            return Ok(());
        };
        let page_type = parameters
            .get("type")
            .filter(|value| !value.is_null())
            .map(Value::to_php_string);
        let found = page_type
            .as_ref()
            .and_then(|page_type| {
                map.iter()
                    .find(|(_, mapped)| mapped.as_str() == Some(page_type))
            })
            .map(|(key, _)| key.clone());
        let value = found.unwrap_or_else(|| Key::String(default.clone()));
        let value_is = |string: &str| matches!(&value, Key::String(value) if value == string);
        if page_type
            .as_deref()
            .is_some_and(|page_type| !php_empty(page_type))
            && (value_is("") || value_is(default))
        {
            return Ok(());
        }
        let first = match &value {
            Key::String(value) => value.get(..1).map(str::to_string),
            Key::Int(_) => None,
        };
        let starts_with_delimiter = first
            .as_deref()
            .is_some_and(|first| ROUTE_PATH_DELIMITERS.contains(&first));
        let consider_index = !value_is("") && starts_with_delimiter;
        let mut suffix = value.to_php_string();
        if !value_is("") && !starts_with_delimiter {
            suffix = format!("/{suffix}");
        }
        for route in collection.routes_mut() {
            let mut path = route.path().trim_end_matches('/').to_string();
            if consider_index && path.is_empty() {
                path = index.clone();
            }
            route.set_path(&format!("{path}{suffix}"))?;
            let mut deflated = route
                .options
                .deflated_parameters
                .clone()
                .unwrap_or_else(|| parameters.clone());
            if deflated.isset("type") {
                deflated.remove("type");
                route.options.deflated_parameters = Some(deflated);
            }
        }
        Ok(())
    }
}

fn has_controller_action_values(target: &Array) -> bool {
    target.get("controller").is_some_and(Value::truthy)
        && target.get("action").is_some_and(Value::truthy)
}

/// `applyControllerActionValues()`.
fn apply_controller_action_values(value: &str, target: &mut Array, try_update: bool) {
    let Some((controller, action)) = value.split_once("::") else {
        return;
    };
    let action_empty = !target.get("action").is_some_and(Value::truthy);
    let controller_empty = !target.get("controller").is_some_and(Value::truthy);
    if try_update
        && action_empty
        && target.get("controller").filter(|v| !v.is_null()) == Some(&Value::from(controller))
    {
        target.insert("action", Value::from(action));
    } else if try_update && controller_empty && !action_empty {
        target.insert("controller", Value::from(controller));
    } else {
        target.insert("controller", Value::from(controller));
        target.insert("action", Value::from(action));
    }
}

/// `resolveType()` of the enhancers (`scalar_only` false) and of `PageRouter` (true).
pub(crate) fn resolve_type(route: &Route, remaining: &mut Array, scalar_only: bool) -> String {
    let mut page_type = remaining
        .get("type")
        .filter(|v| !v.is_null())
        .cloned()
        .unwrap_or(Value::Int(0));
    if let Some(decorated) = &route.options.decorated_parameters
        && decorated.isset("type")
    {
        let mut decorated = decorated.clone();
        page_type = decorated.remove("type").unwrap_or(Value::Int(0));
        *remaining = array_replace_recursive(remaining, &decorated);
    }
    if scalar_only && !page_type.is_scalar() {
        return "0".to_string();
    }
    page_type.to_php_string()
}
