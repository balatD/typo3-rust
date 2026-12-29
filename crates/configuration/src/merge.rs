//! Configuration files that the packages contribute to in their loading order, merged as TYPO3
//! merges each of them.

use typo3_core::Package;
use typo3_page_renderer::ordering::order_by_dependencies;
use typo3_php::Value as PhpValue;
use typo3_routing::PathPattern;

use crate::array::{merge, replace_recursive};
use crate::{Array, Error, Key, Value, load};

/// The arrays of a file in the packages that have it. Other values are ignored.
fn files<'p>(
    packages: &'p [Package],
    name: &str,
) -> impl Iterator<Item = Result<(&'p Package, Array), Error>> {
    packages
        .iter()
        .filter_map(move |package| match load(package, name) {
            Ok(Some(Value::Array(array))) => Some(Ok((package, array))),
            Ok(_) => None,
            Err(error) => Some(Err(error)),
        })
}

fn package_name(package: &Package) -> Value {
    package
        .composer_name
        .as_deref()
        .map_or(Value::Null, Value::from)
}

/// Adds the values to each definition.
fn with(definitions: Array, values: &[(&str, Value)]) -> Array {
    definitions
        .into_iter()
        .map(|(identifier, mut definition)| {
            if let Value::Array(definition) = &mut definition {
                for (key, value) in values {
                    definition.insert(*key, value.clone());
                }
            }
            (identifier, definition)
        })
        .collect()
}

/// The service `backend.modules`: the modules by identifier.
pub fn modules(packages: &[Package]) -> Result<Array, Error> {
    let mut modules = Array::new();
    for file in files(packages, "Configuration/Backend/Modules") {
        let (package, definitions) = file?;
        let definitions = with(
            definitions,
            &[
                ("packageName", package_name(package)),
                ("absolutePackagePath", Value::from(package.path.as_str())),
            ],
        );
        modules = merge(&modules, &definitions);
    }
    Ok(modules)
}

/// The routes of `Routes` and `AjaxRoutes` as the `Router` has them: identifier => path, methods,
/// defaults and options. Those of the modules come after them.
pub fn routes(packages: &[Package]) -> Result<Array, Error> {
    let mut routes = Array::new();
    // A package may override routes of another one, AJAX routes are not separate for this
    for package in packages {
        let package = std::slice::from_ref(package);
        for file in files(package, "Configuration/Backend/Routes") {
            let (package, definitions) = file?;
            let definitions = with(definitions, &[("packageName", package_name(package))]);
            routes = merge(&routes, &definitions);
        }
        for file in files(package, "Configuration/Backend/AjaxRoutes") {
            let (package, definitions) = file?;
            for (identifier, route) in definitions {
                let Value::Array(mut route) = route else {
                    continue;
                };
                route.insert(
                    "path",
                    Value::from(format!("/ajax{}", text(&route, "path"))),
                );
                route.insert("packageName", package_name(package));
                route.insert("ajax", Value::Bool(true));
                let identifier = format!("ajax_{}", identifier.to_php_string());
                routes.insert(identifier, Value::Array(route));
            }
        }
    }
    let mut result = Array::new();
    for (identifier, route) in routes {
        let Value::Array(route) = route else {
            continue;
        };
        let route = compile_route(&identifier, route)?;
        result.insert(identifier, Value::Array(route));
    }
    Ok(result)
}

fn text(array: &Array, key: &str) -> String {
    array.get(key).map(Value::to_php_string).unwrap_or_default()
}

/// `RouterConfigurator` and Symfony's `Route` for the definition of a route.
fn compile_route(identifier: &Key, mut route: Array) -> Result<Array, Error> {
    let failed = |message: &str| {
        Error::new(format!(
            "the backend route \"{}\": {message}",
            identifier.to_php_string()
        ))
    };
    let strings = |name: &str| match route.get(name) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(values)) => Ok(values
            .iter()
            .map(|(key, value)| (key.to_php_string(), value.to_php_string()))
            .collect()),
        Some(_) => Err(failed(&format!("\"{name}\" is not an array"))),
    };
    let pattern = PathPattern::new(
        text(&route, "path").trim_matches(PHP_WHITESPACE),
        Array::new(),
        &strings("requirements")?.into_iter().collect(),
        route.get("utf8").is_some_and(Value::truthy),
    )
    .map_err(|error| failed(&error.message))?;
    let aliases = strings("aliases")?;
    let aliases: Vec<_> = aliases.into_iter().map(|(_, alias)| alias.into()).collect();
    let methods = match route.get("methods") {
        Some(Value::Array(methods)) => methods
            .values()
            .map(|method| Value::from(method.to_php_string().to_ascii_uppercase()))
            .collect(),
        _ => Vec::new(),
    };
    for name in ["path", "methods", "aliases"] {
        route.remove(name);
    }
    let mut result: Array = [
        (Key::from("path"), Value::from(pattern.path())),
        (Key::from("methods"), Value::Array(Array::list(methods))),
        (
            Key::from("defaults"),
            Value::Array(pattern.defaults().clone()),
        ),
        (Key::from("options"), Value::Array(route)),
    ]
    .into_iter()
    .collect();
    if !pattern.requirements().is_empty() {
        let requirements = pattern.requirements().iter();
        let requirements =
            requirements.map(|(name, regex)| (Key::from(name.as_str()), Value::from(&**regex)));
        result.insert("requirements", Value::Array(requirements.collect()));
    }
    if !aliases.is_empty() {
        result.insert("aliases", Value::Array(Array::list(aliases)));
    }
    Ok(result)
}

/// What `trim()` removes.
const PHP_WHITESPACE: [char; 6] = [' ', '\t', '\n', '\r', '\0', '\x0B'];

/// `MiddlewareStackResolver`: the middlewares of each stack as identifier => class. The last one
/// is executed first.
pub fn middlewares(packages: &[Package]) -> Result<Array, Error> {
    let mut configuration = Array::new();
    for file in files(packages, "Configuration/RequestMiddlewares") {
        replace_recursive(&mut configuration, &file?.1);
    }
    let mut stacks = Array::new();
    for (stack, middlewares) in configuration {
        let Value::Array(middlewares) = middlewares else {
            continue;
        };
        let items = middlewares
            .iter()
            .map(|(identifier, middleware)| {
                (
                    typo3_php::Key::from(identifier.to_php_string()),
                    dependencies(middleware),
                )
            })
            .collect();
        let order = order_by_dependencies(&items).map_err(|error| {
            let stack = stack.to_php_string();
            Error::new(format!("middlewares of \"{stack}\": {}", error.message))
        })?;
        let mut result = Array::new();
        for identifier in order.iter().rev() {
            let identifier = typo3_page_renderer::util::to_string(&identifier.to_value());
            let middleware = middlewares.get(identifier.as_str());
            let get = |name: &str| middleware.and_then(|middleware| middleware.get(name));
            if get("disabled") != Some(&Value::Bool(true)) {
                result.insert(identifier, get("target").cloned().unwrap_or(Value::Null));
            }
        }
        stacks.insert(stack, Value::Array(result));
    }
    Ok(stacks)
}

/// The "before" and "after" lists of a middleware.
fn dependencies(middleware: &Value) -> PhpValue {
    let relation = |name: &str| match middleware.get(name) {
        Some(Value::Array(list)) => list
            .values()
            .map(|identifier| PhpValue::from(identifier.to_php_string()))
            .collect(),
        _ => typo3_php::Array::new(),
    };
    PhpValue::Array(
        ["before", "after"]
            .into_iter()
            .map(|name| (name, relation(name)))
            .collect(),
    )
}

/// `CodeEditor::buildConfiguration()`: the modes and addons of the code editor.
pub fn code_editor(packages: &[Package]) -> Result<Array, Error> {
    let mut configuration = Array::new();
    for (key, name) in [("modes", "Modes"), ("addons", "Addons")] {
        let mut merged = Array::new();
        for file in files(packages, &format!("Configuration/Backend/T3editor/{name}")) {
            merged = merge(&merged, &file?.1);
        }
        configuration.insert(key, Value::Array(merged));
    }
    Ok(configuration)
}

/// The table and field mapping of the Extbase models, merged by `ClassesConfigurationFactory`.
pub fn persistence_classes(packages: &[Package]) -> Result<Array, Error> {
    let mut classes = Array::new();
    for file in files(packages, "Configuration/Extbase/Persistence/Classes") {
        merge_non_empty(&mut classes, file?.1);
    }
    Ok(classes)
}

/// `Configuration/Fluid/Namespaces` of the packages, followed by the `configured` ones of
/// `SYS.fluid.namespaces`.
pub fn fluid_namespaces(packages: &[Package], configured: Array) -> Result<Array, Error> {
    let mut lists: Vec<Array> = files(packages, "Configuration/Fluid/Namespaces")
        .map(|file| file.map(|(_, namespaces)| namespaces))
        .collect::<Result<_, _>>()?;
    lists.push(configured);
    let mut merged = Array::new();
    for (name, namespaces) in lists.into_iter().flatten() {
        let mut list = match merged.get(name.clone()) {
            Some(Value::Array(list)) => list.clone(),
            _ => Array::new(),
        };
        match namespaces {
            Value::Array(namespaces) => {
                namespaces
                    .values()
                    .for_each(|namespace| list.push(namespace.clone()));
            }
            namespace => list.push(namespace),
        }
        merged.insert(name, Value::Array(list));
    }
    Ok(merged)
}

/// `ArrayUtility::mergeRecursiveWithOverrule($original, $overrule, true, false)`: empty values do
/// not replace anything.
fn merge_non_empty(original: &mut Array, overrule: Array) {
    for (key, value) in overrule {
        if value.as_str() == Some("__UNSET") {
            original.remove(key);
            continue;
        }
        match (original.get_mut(key.clone()), value) {
            (Some(Value::Array(original)), Value::Array(value)) => merge_non_empty(original, value),
            (Some(Value::Array(_)), _) => {}
            (_, value) if value.truthy() => original.insert(key, value),
            _ => {}
        }
    }
}

/// The mutations of the Content-Security-Policy by package key and scope, in the format of the
/// `csp.yaml` of a site.
pub fn content_security_policies(packages: &[Package]) -> Result<Array, Error> {
    files(packages, "Configuration/ContentSecurityPolicies")
        .map(|file| {
            file.map(|(package, scopes)| (Key::from(package.key.as_str()), Value::Array(scopes)))
        })
        .collect()
}
