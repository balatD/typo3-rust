//! `IncludeTreeConditionMatcherVisitor`, and the evaluators `typo3-routing` (`limitToPages`) and
//! `typo3-site` (base variants) take.

use std::cell::RefCell;
use std::rc::Rc;

use typo3_page::Record;
use typo3_php::{Array, Error, Key, Value, pcre};
use typo3_site::site::ConditionError;
use typo3_site::{Site, SiteLanguage};

use crate::objects::{PlainObject, RequestWrapper, SiteLanguageObject, SiteObject, record};
use crate::php::{given, to_string};
use crate::{Environment, Exception, Resolver};

/// `IncludeTreeConditionMatcherVisitor` after `initializeExpressionMatcherWithVariables()`.
pub struct ConditionMatcher {
    resolver: Resolver,
    problems: RefCell<Vec<String>>,
}

fn std_class<const N: usize>(properties: [(&str, Value); N]) -> Value {
    Value::object(PlainObject::std_class(properties.into_iter().collect()))
}

/// `implode(',', $values)`.
fn implode(values: &Array) -> Result<Vec<u8>, Error> {
    let mut list = Vec::new();
    for (index, value) in values.values().enumerate() {
        if index > 0 {
            list.push(b',');
        }
        list.extend(to_string(value)?);
    }
    Ok(list)
}

/// `array_column($rows, $column)`.
fn array_column(rows: &Value, column: &str) -> Array {
    let Value::Array(rows) = rows else {
        return Array::new();
    };
    rows.values()
        .filter_map(|row| match row {
            Value::Array(row) => row.get(&Key::from(column)).cloned(),
            Value::Object(object) => object.property(column),
            _ => None,
        })
        .collect()
}

/// `$variables[$name] ?? null`.
fn isset(variables: &Array, name: &str) -> Option<Value> {
    variables
        .get(&Key::from(name))
        .filter(|value| !value.is_null())
        .cloned()
}

/// `PageLayoutResolver::getLayoutIdentifierForPage()`.
fn layout_identifier(page: &Value, root_line: &Array) -> Result<Value, Error> {
    const FUNCTION: &str = "TYPO3\\CMS\\Core\\Page\\PageLayoutResolver::getLayoutIdentifierForPage";
    let Value::Array(page) = page else {
        return Err(crate::php::type_error(FUNCTION, 1, "page", "array", page));
    };
    let is = |value: &Value, text: &[u8]| matches!(value, Value::String(s) if s == text);
    let mut selected = isset(page, "backend_layout").unwrap_or_else(|| Value::from(""));
    if is(&selected, b"-1") {
        return Ok(Value::from("none"));
    }
    if is(&selected, b"") || is(&selected, b"0") {
        for row in root_line.values().skip(1) {
            let next_level = match row {
                Value::Array(row) => isset(row, "backend_layout_next_level"),
                _ => None,
            };
            selected = Value::String(to_string(&next_level.unwrap_or_else(|| Value::from("")))?);
            if is(&selected, b"-1") {
                selected = Value::from("none");
                break;
            }
            if !is(&selected, b"") && !is(&selected, b"0") {
                break;
            }
        }
    }
    if is(&selected, b"0") || is(&selected, b"") {
        selected = Value::from("default");
    }
    match selected {
        Value::String(_) => Ok(selected),
        other => Err(Error::type_error(format!(
            "{FUNCTION}(): Return value must be of type string, {} returned",
            given(&other)
        ))),
    }
}

/// `array_reverse($array)`: integer keys are renumbered.
fn array_reverse(array: &Array) -> Array {
    let mut reversed = Array::new();
    for (key, value) in array.iter().collect::<Vec<_>>().into_iter().rev() {
        match key {
            Key::Int(_) => reversed.push(value.clone()),
            Key::String(_) => reversed.insert(key.clone(), value.clone()),
        }
    }
    reversed
}

impl ConditionMatcher {
    /// `initializeExpressionMatcherWithVariables()`: the variables the caller provides ("request",
    /// "pageId", "page", "fullRootLine", "localRootLine", "site", "siteLanguage", ...) enriched
    /// with the context, the users, the workspace and "tree". "request" must be a
    /// [`RequestWrapper`] object if set. Fetching a missing full rootline
    /// (`BackendUtility::BEgetRootLine()`) is not ported.
    pub fn new(mut variables: Array, environment: &Environment) -> Result<Self, Exception> {
        let context = &environment.context;
        let mut enriched = Array::new();
        enriched.insert("context", Value::Object(context.clone()));

        let frontend_user = context.frontend_user();
        let user = std_class([
            ("isLoggedIn", Value::Bool(frontend_user.is_logged_in)),
            ("userId", Value::Int(frontend_user.id)),
            (
                "userGroupList",
                Value::String(implode(&frontend_user.group_ids)?),
            ),
            (
                "userGroupIds",
                Value::Array(frontend_user.group_ids.clone()),
            ),
        ]);
        enriched.insert("frontend", std_class([("user", user)]));
        let backend_user = context.backend_user();
        let user = std_class([
            ("isAdmin", Value::Bool(backend_user.is_admin)),
            ("isLoggedIn", Value::Bool(backend_user.is_logged_in)),
            ("userId", Value::Int(backend_user.id)),
            (
                "userGroupList",
                Value::String(implode(&backend_user.group_ids)?),
            ),
            ("userGroupIds", Value::Array(backend_user.group_ids.clone())),
        ]);
        enriched.insert("backend", std_class([("user", user)]));
        let workspace = context.workspace().id;
        enriched.insert(
            "workspace",
            std_class([
                ("workspaceId", Value::Int(workspace)),
                ("isLive", Value::Bool(workspace == 0)),
                ("isOffline", Value::Bool(workspace != 0)),
            ]),
        );

        let full_root_line = isset(&variables, "fullRootLine");
        let local_root_line = isset(&variables, "localRootLine")
            .or_else(|| full_root_line.clone())
            .unwrap_or(Value::Array(Array::new()));
        let level = match &local_root_line {
            Value::Array(rows) => rows.len() as i64 - 1,
            other => {
                return Err(
                    crate::php::type_error("count", 1, "value", "Countable|array", other).into(),
                );
            }
        };
        let parent_ids: Array = array_column(&local_root_line, "pid")
            .values()
            .skip(1)
            .cloned()
            .collect();
        let mut page_layout = Value::Null;
        if !matches!(&local_root_line, Value::Array(rows) if rows.is_empty()) {
            let bottom_up = match &full_root_line {
                Some(Value::Array(rows)) => array_reverse(rows),
                other => {
                    let other = other.clone().unwrap_or(Value::Null);
                    return Err(crate::php::type_error(
                        "array_reverse",
                        1,
                        "array",
                        "array",
                        &other,
                    )
                    .into());
                }
            };
            let page = variables
                .get(&Key::from("page"))
                .cloned()
                .unwrap_or(Value::Null);
            page_layout = layout_identifier(&page, &bottom_up)?;
        }
        let tree = std_class([
            ("level", Value::Int(level)),
            ("rootLine", local_root_line.clone()),
            (
                "fullRootLine",
                full_root_line.unwrap_or(Value::Array(Array::new())),
            ),
            (
                "rootLineIds",
                Value::Array(array_column(&local_root_line, "uid")),
            ),
            ("rootLineParentIds", Value::Array(parent_ids)),
            ("pagelayout", page_layout),
        ]);
        enriched.insert("tree", tree);

        if isset(&variables, "request").is_none() {
            variables.insert("request", Value::object(RequestWrapper::new(None)));
        }
        for name in ["pageId", "localRootLine", "fullRootLine"] {
            variables.remove(&Key::from(name));
        }
        for (key, value) in variables.iter() {
            enriched.insert(key.clone(), value.clone());
        }
        Ok(Self {
            resolver: Resolver::new("typoscript", enriched, environment),
            problems: RefCell::default(),
        })
    }

    /// What the original writes into its log: conditions that never match because of an error, such as an
    /// unknown function. In PHP extensions may provide functions and variables.
    pub fn take_problems(&self) -> Vec<String> {
        self.problems.take()
    }

    pub fn resolver(&self) -> &Resolver {
        &self.resolver
    }

    /// The verdict of `visitBeforeChildren()` before `[else]` negation: conditions with
    /// unsubstituted constants and syntax errors do not match, runtime exceptions become
    /// exception 1731486757, other errors pass.
    pub fn match_condition(&self, expression: &str) -> Result<bool, Exception> {
        let (verdict, report) = self.verdict(expression)?;
        // The original only writes a notice about constants, which its log leaves out
        if let Some(problem) = report.filter(|report| report.contains("] could not be parsed: ")) {
            let mut problems = self.problems.borrow_mut();
            if !problems.contains(&problem) {
                problems.push(problem);
            }
        }
        Ok(verdict)
    }

    /// [`Self::match_condition()`] with what the original logs when a condition does not match
    /// because nobody can read it.
    pub fn verdict(&self, expression: &str) -> Result<(bool, Option<String>), Exception> {
        if matches!(
            pcre::preg_match(br"/{\$(.[^}]*)}/", expression.as_bytes()),
            Ok(Some(_))
        ) {
            let report = format!(
                "TypoScript condition [{expression}] contains a constant that could not be substituted and is considered not matching."
            );
            return Ok((false, Some(report)));
        }
        match self.resolver.evaluate(expression) {
            Ok(value) => Ok((value.to_bool(), None)),
            Err(error) if error.is_syntax_error() => {
                let report = format!(
                    "TypoScript condition [{expression}] could not be parsed: {}",
                    error.message
                );
                Ok((false, Some(report)))
            }
            Err(error) if error.is_runtime_exception() => Err(Exception::new(
                "RuntimeException",
                1731486757,
                format!(
                    "TypoScript condition [{expression}] could not be evaluated: {}",
                    error.message
                ),
            )),
            Err(error) => Err(error),
        }
    }

    /// [`Self::match_condition()`] as `typo3-typoscript` condition evaluator, e.g. for
    /// `FrontendTypoScriptFactory::create()`.
    pub fn evaluator(&self) -> impl FnMut(&str) -> Result<bool, typo3_typoscript::Error> + '_ {
        |expression| {
            self.match_condition(expression)
                .map_err(|error| typo3_typoscript::Error {
                    code: u64::try_from(error.code).unwrap_or(0),
                    message: "TypoScript condition could not be evaluated",
                })
        }
    }
}

/// Exception classes as `&'static str` for the error types of `typo3-site` and `typo3-routing`.
fn static_class(class: &str) -> &'static str {
    const CLASSES: &[&str] = &[
        "RuntimeException",
        "InvalidArgumentException",
        "Error",
        "TypeError",
        "ValueError",
        "ArgumentCountError",
        "ArithmeticError",
        "DivisionByZeroError",
        "Symfony\\Component\\ExpressionLanguage\\SyntaxError",
        "TYPO3\\CMS\\Core\\Context\\Exception\\AspectNotFoundException",
        "TYPO3\\CMS\\Core\\Context\\Exception\\AspectPropertyNotFoundException",
        "TYPO3\\CMS\\Core\\Error\\PageErrorHandler\\PageErrorHandlerNotConfiguredException",
        "TYPO3\\CMS\\Rust\\NotPortedException",
    ];
    CLASSES
        .iter()
        .find(|known| **known == class)
        .copied()
        .unwrap_or("Exception")
}

/// Evaluates site base variant conditions with `new Resolver('site', [])`, as
/// `typo3_site::Site::new()` and `SiteConfiguration::resolve()` take it.
pub fn site_evaluator(
    environment: &Environment,
) -> impl FnMut(&str) -> Result<bool, ConditionError> + '_ {
    let resolver = Resolver::new("site", Array::new(), environment);
    move |condition| match resolver.evaluate(condition) {
        Ok(value) => Ok(value.to_bool()),
        Err(error) if error.is_syntax_error() => Err(ConditionError::Syntax),
        Err(error) => Err(ConditionError::Other(typo3_site::Error::new(
            static_class(&error.class),
            error.code,
            error.message,
        ))),
    }
}

/// Evaluates `limitToPages` expressions with `new Resolver('routing', [page, site,
/// siteLanguage])`, as `typo3_routing::Environment::limit_to_pages` takes it.
pub fn routing_evaluator(
    environment: &Environment,
) -> impl Fn(&str, &Record, &Site, &SiteLanguage) -> Result<bool, typo3_routing::Error> + '_ {
    move |expression, page, site, language| {
        let site = SiteObject::new(site.clone());
        let language = site
            .language(language.language_id)
            .filter(|object| object.language() == language)
            .unwrap_or_else(|| Rc::new(SiteLanguageObject::new(language.clone())));
        let variables: Array = [
            ("page", Value::Array(record(page))),
            ("site", Value::object(site)),
            ("siteLanguage", Value::Object(language)),
        ]
        .into_iter()
        .collect();
        Resolver::new("routing", variables, environment)
            .evaluate(expression)
            .map(|value| value.to_bool())
            .map_err(|error| {
                typo3_routing::Error::new(static_class(&error.class), error.code, error.message)
            })
    }
}
