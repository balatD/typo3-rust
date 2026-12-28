//! The expression functions: `DefaultFunctionsProvider`, `Typo3ConditionFunctionsProvider` and
//! the form extension's `FormConditionFunctionsProvider`.

use std::sync::Arc;

use typo3_expression_language::ExpressionFunction;
use typo3_php::{Array, Error, Key, Value};

use crate::exception::throw;
use crate::objects::RequestWrapper;
use crate::php::{call, property, strict_string, to_string, too_few_arguments, type_error};
use crate::utility::{
    cmp_ip, convert_version_number_to_integer, get_value_by_path, search_string_wildcard,
};

/// A class implementing `ExpressionFunctionProviderInterface`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FunctionProvider {
    Default,
    Typo3Condition,
    FormCondition,
}

const DEFAULT_CLOSURE: &str = "TYPO3\\CMS\\Core\\ExpressionLanguage\\FunctionsProvider\\DefaultFunctionsProvider::TYPO3\\CMS\\Core\\ExpressionLanguage\\FunctionsProvider\\{closure}";
const TYPO3_CLOSURE: &str = "TYPO3\\CMS\\Core\\ExpressionLanguage\\FunctionsProvider\\Typo3ConditionFunctionsProvider::TYPO3\\CMS\\Core\\ExpressionLanguage\\FunctionsProvider\\{closure}";
const FORM_CLOSURE: &str = "TYPO3\\CMS\\Form\\Domain\\Condition\\Functions\\FormConditionFunctionsProvider::TYPO3\\CMS\\Form\\Domain\\Condition\\Functions\\{closure}";
const SITE_INTERFACE: &str = "TYPO3\\CMS\\Core\\Site\\Entity\\SiteInterface";
const SITE_LANGUAGE: &str = "TYPO3\\CMS\\Core\\Site\\Entity\\SiteLanguage";
const TYPO3_PROVIDER: &str =
    "TYPO3\\CMS\\Core\\ExpressionLanguage\\FunctionsProvider\\Typo3ConditionFunctionsProvider";

/// The arity check of a provider closure; the variables count as the first argument.
fn expect(
    closure: &str,
    arguments: &[Value],
    required: usize,
    has_optional: bool,
) -> Result<(), Error> {
    if arguments.len() < required {
        return Err(too_few_arguments(
            closure,
            arguments.len() + 1,
            required + 1,
            !has_optional,
        ));
    }
    Ok(())
}

/// `$arguments[$name]`, null (with a warning) where it is not set.
fn variable(variables: &Array, name: &str) -> Value {
    variables
        .get(&Key::from(name))
        .cloned()
        .unwrap_or(Value::Null)
}

/// The environment variables, shareable with the function evaluators.
pub(crate) type Env = Arc<Vec<(Key, Vec<u8>)>>;

/// The functions of a provider; `env` is what `getenv()` reports.
pub(crate) fn functions(provider: FunctionProvider, env: &Env) -> Vec<ExpressionFunction> {
    match provider {
        FunctionProvider::Default => default_functions(env.clone()),
        FunctionProvider::Typo3Condition => typo3_condition_functions(),
        FunctionProvider::FormCondition => form_condition_functions(),
    }
}

fn default_functions(env: Env) -> Vec<ExpressionFunction> {
    vec![
        ExpressionFunction::new("ip", |variables, arguments| {
            expect(DEFAULT_CLOSURE, &arguments, 1, false)?;
            let mut list = arguments[0].clone();
            if matches!(&list, Value::String(s) if s == b"devIP") {
                list = property(&variable(variables, "typo3"), "devIpMask");
            }
            let request = variable(variables, "request");
            if !matches!(&request, Value::Object(o) if o.instance_of(RequestWrapper::CLASS)) {
                let list = String::from_utf8_lossy(&to_string(&list)?).into_owned();
                return Err(throw(
                    "RuntimeException",
                    1686745105,
                    format!(
                        "Using expression language function \"ip({list})\" in a context without request."
                    ),
                ));
            }
            let normalized_params = call(&request, "getNormalizedParams", Vec::new())?;
            if normalized_params.is_null() {
                return Ok(Value::Bool(false));
            }
            let remote_address = call(&normalized_params, "getRemoteAddress", Vec::new())?;
            let function = "TYPO3\\CMS\\Core\\Utility\\GeneralUtility::cmpIP";
            let remote_address = strict_string(&remote_address, function, 1, "baseIP")?;
            let list = strict_string(&list, function, 2, "list")?;
            Ok(Value::Bool(cmp_ip(&remote_address, &list)))
        }),
        ExpressionFunction::new("compatVersion", |variables, arguments| {
            expect(DEFAULT_CLOSURE, &arguments, 1, false)?;
            let branch = strict_string(
                &property(&variable(variables, "typo3"), "branch"),
                "TYPO3\\CMS\\Core\\Utility\\VersionNumberUtility::convertVersionNumberToInteger",
                1,
                "versionNumber",
            )?;
            let version = to_string(&arguments[0])?;
            Ok(Value::Bool(
                convert_version_number_to_integer(&branch)
                    >= convert_version_number_to_integer(&version),
            ))
        }),
        ExpressionFunction::new("like", |_, arguments| {
            expect(DEFAULT_CLOSURE, &arguments, 2, false)?;
            let haystack = to_string(&arguments[0])?;
            let needle = to_string(&arguments[1])?;
            Ok(Value::Bool(search_string_wildcard(&haystack, &needle)))
        }),
        ExpressionFunction::new("getenv", move |_, arguments| getenv(&env, &arguments)),
        ExpressionFunction::new("date", |variables, arguments| {
            expect(DEFAULT_CLOSURE, &arguments, 1, false)?;
            let date_time = call(&variable(variables, "date"), "getDateTime", Vec::new())?;
            let format = strict_string(&arguments[0], "DateTimeImmutable::format", 1, "format")?;
            call(&date_time, "format", vec![Value::String(format)])
        }),
        ExpressionFunction::new("feature", |variables, arguments| {
            expect(DEFAULT_CLOSURE, &arguments, 1, false)?;
            let features = variable(variables, "features");
            if !matches!(features, Value::Object(_)) {
                return call(&features, "isFeatureEnabled", Vec::new());
            }
            let name = strict_string(
                &arguments[0],
                "TYPO3\\CMS\\Core\\Configuration\\Features::isFeatureEnabled",
                1,
                "featureName",
            )?;
            call(&features, "isFeatureEnabled", vec![Value::String(name)])
        }),
        ExpressionFunction::new("traverse", |_, arguments| {
            expect(DEFAULT_CLOSURE, &arguments, 2, false)?;
            Ok(match (&arguments[0], &arguments[1]) {
                (Value::Array(array), Value::String(path)) if !path.is_empty() => {
                    get_value_by_path(array, path).unwrap_or_else(|| Value::from(""))
                }
                _ => Value::from(""),
            })
        }),
    ]
}

/// `getenv(?string $name = null, bool $local_only = false)` in coercive mode.
fn getenv(env: &[(Key, Vec<u8>)], arguments: &[Value]) -> Result<Value, Error> {
    if arguments.len() > 2 {
        return Err(Error::new(
            Error::ARGUMENT_COUNT_ERROR,
            format!(
                "getenv() expects at most 2 arguments, {} given",
                arguments.len()
            ),
        ));
    }
    let name = match arguments.first() {
        None | Some(Value::Null) => None,
        Some(value @ Value::Array(_)) => {
            return Err(type_error("getenv", 1, "name", "?string", value));
        }
        Some(Value::Object(object)) => match object.to_php_string() {
            Some(name) => Some(name),
            None => return Err(type_error("getenv", 1, "name", "?string", &arguments[0])),
        },
        Some(value) => Some(to_string(value)?),
    };
    if let Some(value @ (Value::Array(_) | Value::Object(_))) = arguments.get(1) {
        return Err(type_error("getenv", 2, "local_only", "bool", value));
    }
    Ok(match name {
        None => Value::Array(
            env.iter()
                .map(|(key, value)| (key.clone(), Value::String(value.clone())))
                .collect(),
        ),
        Some(name) => {
            let name = Key::from_bytes(&name);
            env.iter()
                .find(|(key, _)| *key == name)
                .map_or(Value::Bool(false), |(_, value)| {
                    Value::String(value.clone())
                })
        }
    })
}

/// `$methodName = 'get' . ucfirst(trim($str))`.
fn getter_name(argument: &Value) -> Result<String, Error> {
    let name = strict_string(argument, "trim", 1, "string")?;
    let mut name = typo3_php::string::trim(&name).to_vec();
    if let Some(first) = name.first_mut() {
        first.make_ascii_uppercase();
    }
    Ok(format!("get{}", String::from_utf8_lossy(&name)))
}

/// The `site()` and `siteLanguage()` closures: a getter of the object in `variable`.
fn getter_function(
    variable_name: &'static str,
    class: &'static str,
) -> impl Fn(&Array, Vec<Value>) -> Result<Value, Error> + Send + Sync + 'static {
    move |variables, arguments| {
        expect(TYPO3_CLOSURE, &arguments, 1, false)?;
        let Value::Object(object) = variable(variables, variable_name) else {
            return Ok(Value::Null);
        };
        if !object.instance_of(class) {
            return Ok(Value::Null);
        }
        let method = getter_name(&arguments[0])?;
        if crate::objects::protected_method(object.class_name(), &method) {
            return Err(Error::new(
                Error::ERROR,
                format!(
                    "Call to protected method {}::getLanguageService() from scope {TYPO3_PROVIDER}",
                    object.class_name()
                ),
            ));
        }
        if object.has_method(&method) {
            return object.call_method(&method, Vec::new());
        }
        Ok(Value::Null)
    }
}

fn typo3_condition_functions() -> Vec<ExpressionFunction> {
    vec![
        ExpressionFunction::new("session", |variables, arguments| {
            expect(TYPO3_CLOSURE, &arguments, 1, false)?;
            let path = strict_string(&arguments[0], "explode", 2, "string")?;
            let mut parts = path.split(|&c| c == b'|');
            let key = parts.next().unwrap_or_default().to_vec();
            let frontend_user = call(
                &variable(variables, "request"),
                "getFrontendUser",
                Vec::new(),
            )?;
            if !frontend_user.to_bool() {
                return Ok(Value::Null);
            }
            let mut value = call(&frontend_user, "getSessionData", vec![Value::String(key)])?;
            for part in parts {
                value = match &value {
                    Value::Object(object) => object
                        .property(&String::from_utf8_lossy(part))
                        .unwrap_or(Value::Null),
                    Value::Array(array) => array
                        .get(&Key::from_bytes(part))
                        .cloned()
                        .unwrap_or(Value::Null),
                    _ => break,
                };
            }
            Ok(value)
        }),
        ExpressionFunction::new("site", getter_function("site", SITE_INTERFACE)),
        ExpressionFunction::new(
            "siteLanguage",
            getter_function("siteLanguage", SITE_LANGUAGE),
        ),
        ExpressionFunction::new("locale", |variables, _| {
            let language = variable(variables, "siteLanguage");
            match &language {
                Value::Object(object) if object.instance_of(SITE_LANGUAGE) => {
                    call(&language, "getLocale", Vec::new())
                }
                _ => Ok(Value::Null),
            }
        }),
    ]
}

/// `ObjectAccess::getPropertyPath()`, which Extbase has and this crate does not know: the
/// definitions of forms answer it as a method.
pub const FORM_PROPERTY: &str = "ObjectAccess::getPropertyPath";

fn form_condition_functions() -> Vec<ExpressionFunction> {
    vec![
        ExpressionFunction::new("getFormValue", |variables, arguments| {
            expect(FORM_CLOSURE, &arguments, 1, true)?;
            let default = arguments.get(1).cloned().unwrap_or(Value::Null);
            let Value::Array(values) = variable(variables, "formValues") else {
                return Ok(default);
            };
            let key = typo3_php::php::array_key(
                &arguments[0],
                &mut typo3_php::Warnings(&mut Vec::new()),
            )?;
            Ok(values
                .get(&key)
                .filter(|value| !value.is_null())
                .cloned()
                .unwrap_or(default))
        }),
        ExpressionFunction::new("getRootFormProperty", |variables, arguments| {
            expect(FORM_CLOSURE, &arguments, 1, false)?;
            let form = call(
                &variable(variables, "formRuntime"),
                "getFormDefinition",
                Vec::new(),
            )?;
            match &form {
                Value::Object(form) => form.call_method(FORM_PROPERTY, vec![arguments[0].clone()]),
                _ => Ok(Value::Null),
            }
        }),
    ]
}
