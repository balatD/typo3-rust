//! Configuration files that the packages contribute to in their loading order, merged as TYPO3
//! merges each of them.

use typo3_core::Package;
use typo3_page_renderer::ordering::order_by_dependencies;
use typo3_php::Value as PhpValue;
use typo3_site::value::array_merge;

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

/// `array_replace_recursive()`.
fn replace_recursive(array: &mut Array, replacement: Array) {
    for (key, value) in replacement {
        match (array.get_mut(key.clone()), value) {
            (Some(Value::Array(array)), Value::Array(value)) => replace_recursive(array, value),
            (_, value) => array.insert(key, value),
        }
    }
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
        modules = array_merge(&modules, &definitions);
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
            routes = array_merge(&routes, &definitions);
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
    let unsupported = |what: &str| {
        Error::new(format!(
            "unsupported: {what} of the backend route \"{}\"",
            identifier.to_php_string()
        ))
    };
    if route.isset("requirements") {
        return Err(unsupported("the option \"requirements\""));
    }
    if route.isset("aliases") {
        return Err(unsupported("the option \"aliases\""));
    }
    let path = text(&route, "path");
    let mut rest = path.trim_matches(PHP_WHITESPACE).trim_start_matches('/');
    let mut path = String::from("/");
    let mut defaults = Array::new();
    // "{name?default}" is a default value
    while let Some((before, after)) = rest.split_once('{') {
        let Some((placeholder, after)) = after.split_once('}') else {
            break;
        };
        if placeholder.contains(['<', ':', '!']) {
            return Err(unsupported(&format!("the placeholder {{{placeholder}}}")));
        }
        let name = match placeholder.split_once('?') {
            Some((name, default)) => {
                let default = Some(default).filter(|default| !default.is_empty());
                defaults.insert(name, default.map_or(Value::Null, Value::from));
                name
            }
            None => placeholder,
        };
        path.push_str(&format!("{before}{{{name}}}"));
        rest = after;
    }
    path.push_str(rest);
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
    Ok([
        (Key::from("path"), Value::from(path)),
        (Key::from("methods"), Value::Array(Array::list(methods))),
        (Key::from("defaults"), Value::Array(defaults)),
        (Key::from("options"), Value::Array(route)),
    ]
    .into_iter()
    .collect())
}

/// What `trim()` removes.
const PHP_WHITESPACE: [char; 6] = [' ', '\t', '\n', '\r', '\0', '\x0B'];

/// `MiddlewareStackResolver`: the middlewares of each stack as identifier => class. The last one
/// is executed first.
pub fn middlewares(packages: &[Package]) -> Result<Array, Error> {
    let mut configuration = Array::new();
    for file in files(packages, "Configuration/RequestMiddlewares") {
        replace_recursive(&mut configuration, file?.1);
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
            merged = array_merge(&merged, &file?.1);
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
