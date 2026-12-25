//! The parts of symfony/routing 7.4 TYPO3 relies on (MIT, (c) Fabien Potencier): `Route`
//! with TYPO3's aspect additions, `RouteCollection`, `RouteCompiler` / `CompiledRoute`,
//! `RequestContext` and `UrlGenerator::generate()`. The matchers live with their TYPO3
//! subclasses (`BestUrlMatcher` in the site matcher, `PageUriMatcher` in the page router).
//!
//! Left out because TYPO3 never sets them: `_locale` / `_canonical_route` handling,
//! route conditions, methods, priorities, aliases and host variables in generated URLs.

use std::cell::RefCell;
use std::rc::Rc;

use indexmap::IndexMap;
use typo3_page::Record;
use typo3_php::pcre;
use typo3_site::value::{Array, Key, Value};

use crate::aspect::{Aspect, MappableProcessor};
use crate::enhancer::Enhancer;
use crate::php::{
    array_diff_key, array_replace, http_build_query, loose_equals, rawurlencode, strtr,
};
use crate::{Environment, Error};

const SEPARATORS: &str = "/,;.:-_~+*=@|";
const VARIABLE_MAXIMUM_LENGTH: usize = 32;

/// A token of a compiled pattern.
#[derive(Debug, Clone)]
pub(crate) enum Token {
    Text(String),
    Variable {
        separator: String,
        regex: String,
        name: String,
        utf8: bool,
        important: bool,
    },
}

/// `CompiledRoute`.
#[derive(Debug)]
pub(crate) struct CompiledRoute {
    pub static_prefix: String,
    pub regex: String,
    /// In Symfony's order: reversed.
    pub tokens: Vec<Token>,
    pub path_variables: Vec<String>,
    pub host_regex: Option<String>,
    pub variables: Vec<String>,
}

/// The site and language a route of the site matcher stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SiteTarget {
    pub site: usize,
    pub language: Option<i64>,
}

/// The route options TYPO3 sets, typed.
#[derive(Clone, Default)]
pub(crate) struct RouteOptions {
    pub utf8: bool,
    pub fallback: bool,
    /// `_page`.
    pub page: Option<Record>,
    /// `_enhancer`.
    pub enhancer: Option<Rc<Enhancer>>,
    /// `_arguments`.
    pub arguments: Option<Array>,
    pub deflated_parameters: Option<Array>,
    /// `_decoratedRoutePath`.
    pub decorated_route_path: Option<String>,
    /// `_decoratedParameters`.
    pub decorated_parameters: Option<Array>,
    /// `_isDefault`.
    pub is_default: bool,
    /// `_static`.
    pub static_variables: Option<Array>,
    pub site: Option<SiteTarget>,
}

/// `TYPO3\CMS\Core\Routing\Route` on top of Symfony's `Route`.
#[derive(Clone)]
pub(crate) struct Route {
    path: String,
    host: String,
    schemes: Vec<String>,
    defaults: Array,
    requirements: IndexMap<String, String>,
    pub options: RouteOptions,
    aspects: IndexMap<String, Rc<Aspect>>,
    compiled: RefCell<Option<Rc<CompiledRoute>>>,
}

fn invalid_argument(message: String) -> Error {
    Error::new("InvalidArgumentException", 0, message)
}

fn logic(message: String) -> Error {
    Error::new("LogicException", 0, message)
}

fn preg_quote(value: &str) -> String {
    String::from_utf8_lossy(&pcre::preg_quote(value.as_bytes(), None)).into_owned()
}

fn matches(regex: &str, subject: &str) -> bool {
    matches!(
        pcre::preg_match(regex.as_bytes(), subject.as_bytes()),
        Ok(Some(_))
    )
}

/// `sanitizeRequirement()`.
fn sanitize_requirement(key: &str, regex: &str) -> Result<String, Error> {
    let mut regex = regex;
    if let Some(stripped) = regex.strip_prefix('^') {
        regex = stripped;
    } else if let Some(stripped) = regex.strip_prefix("\\A") {
        regex = stripped;
    }
    if let Some(stripped) = regex.strip_suffix('$') {
        regex = stripped;
    } else if regex.len() >= 2 && regex.find("\\z") == Some(regex.len() - 2) {
        regex = &regex[..regex.len() - 2];
    }
    if regex.is_empty() {
        return Err(invalid_argument(format!(
            "Routing requirement for \"{key}\" cannot be empty."
        )));
    }
    Ok(regex.to_string())
}

impl Route {
    pub fn new(
        path: &str,
        defaults: Array,
        requirements: &IndexMap<String, String>,
        options: RouteOptions,
        host: &str,
        schemes: Vec<String>,
    ) -> Result<Self, Error> {
        let mut route = Self {
            path: "/".to_string(),
            host: String::new(),
            schemes: Vec::new(),
            defaults: Array::new(),
            requirements: IndexMap::new(),
            options,
            aspects: IndexMap::new(),
            compiled: RefCell::new(None),
        };
        route.set_path(path)?;
        route.add_defaults(&defaults);
        route.add_requirements(requirements)?;
        route.host = route.extract_inline_defaults_and_requirements(host)?;
        route.schemes = schemes.iter().map(|scheme| scheme.to_lowercase()).collect();
        Ok(route)
    }

    fn reset(&self) {
        *self.compiled.borrow_mut() = None;
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    /// `setPath()`.
    pub fn set_path(&mut self, pattern: &str) -> Result<(), Error> {
        let pattern = self.extract_inline_defaults_and_requirements(pattern)?;
        self.path = format!("/{}", crate::php::trim(&pattern).trim_start_matches('/'));
        self.reset();
        Ok(())
    }

    pub fn schemes(&self) -> &[String] {
        &self.schemes
    }

    pub fn has_scheme(&self, scheme: &str) -> bool {
        self.schemes.contains(&scheme.to_lowercase())
    }

    pub fn defaults(&self) -> &Array {
        &self.defaults
    }

    pub fn set_defaults(&mut self, defaults: &Array) {
        self.defaults = Array::new();
        self.add_defaults(defaults);
    }

    fn add_defaults(&mut self, defaults: &Array) {
        for (key, value) in defaults.iter() {
            self.defaults.insert(key.clone(), value.clone());
        }
        self.reset();
    }

    pub fn has_default(&self, name: &str) -> bool {
        self.defaults.contains_key(name)
    }

    pub fn requirements(&self) -> &IndexMap<String, String> {
        &self.requirements
    }

    pub fn set_requirements(
        &mut self,
        requirements: &IndexMap<String, String>,
    ) -> Result<(), Error> {
        self.requirements = IndexMap::new();
        self.add_requirements(requirements)
    }

    fn add_requirements(&mut self, requirements: &IndexMap<String, String>) -> Result<(), Error> {
        for (key, regex) in requirements {
            let sanitized = sanitize_requirement(key, regex)?;
            self.requirements.insert(key.clone(), sanitized);
        }
        self.reset();
        Ok(())
    }

    pub fn aspects(&self) -> &IndexMap<String, Rc<Aspect>> {
        &self.aspects
    }

    /// `setAspects()`.
    pub fn set_aspects(&mut self, aspects: IndexMap<String, Rc<Aspect>>) {
        self.aspects = aspects;
        self.reset();
    }

    /// `filterAspects()`: aspects of the given variables (all if empty) passing `filter`.
    pub fn filter_aspects(
        &self,
        filter: impl Fn(&Aspect) -> bool,
        variable_names: &[String],
    ) -> IndexMap<String, Rc<Aspect>> {
        self.aspects
            .iter()
            .filter(|(name, _)| variable_names.is_empty() || variable_names.contains(name))
            .filter(|(_, aspect)| filter(aspect))
            .map(|(name, aspect)| (name.clone(), aspect.clone()))
            .collect()
    }

    /// `getArguments()`.
    pub fn arguments(&self) -> Array {
        self.options.arguments.clone().unwrap_or_default()
    }

    /// `extractInlineDefaultsAndRequirements()`.
    fn extract_inline_defaults_and_requirements(&mut self, pattern: &str) -> Result<String, Error> {
        if !pattern.contains(['?', '<', ':']) {
            return Ok(pattern.to_string());
        }
        let mut mapping = match self.defaults.get("_route_mapping") {
            Some(Value::Array(mapping)) => mapping.clone(),
            _ => Array::new(),
        };
        let found = pcre::preg_match_all(
            br"#\{(!?)([\w\x80-\xFF]++)(:([\w\x80-\xFF]++)(\.[\w\x80-\xFF]++)?)?(<.*?>)?(\?[^\}]*+)?\}#",
            pattern.as_bytes(),
        )
        .unwrap_or_default();
        let group = |captures: &pcre::Captures, index: usize| -> String {
            String::from_utf8_lossy(captures.get(index).unwrap_or_default()).into_owned()
        };
        let mut out = String::new();
        let mut last = 0;
        for captures in &found {
            let Some((start, end)) = captures.span(0) else {
                continue;
            };
            let name = group(captures, 2);
            let default = group(captures, 7);
            if !default.is_empty() {
                let value = if default == "?" {
                    Value::Null
                } else {
                    Value::String(default[1..].to_string())
                };
                self.defaults.insert(name.as_str(), value);
            }
            let requirement = group(captures, 6);
            if !requirement.is_empty() {
                let regex = requirement[1..requirement.len() - 1].to_string();
                let sanitized = sanitize_requirement(&name, &regex)?;
                self.requirements.insert(name.clone(), sanitized);
            }
            let class = group(captures, 4);
            if !class.is_empty() {
                let attribute = group(captures, 5);
                let value = if attribute.is_empty() {
                    Value::String(class)
                } else {
                    Value::Array(Array::list([
                        Value::String(class),
                        Value::String(attribute[1..].to_string()),
                    ]))
                };
                mapping.insert(name.as_str(), value);
            }
            out.push_str(&pattern[last..start]);
            out.push('{');
            out.push_str(&group(captures, 1));
            out.push_str(&name);
            out.push('}');
            last = end;
        }
        out.push_str(&pattern[last..]);
        if !mapping.is_empty() {
            self.defaults
                .insert("_route_mapping", Value::Array(mapping));
        }
        self.reset();
        Ok(out)
    }

    /// `compile()` with `RouteCompiler`.
    pub fn compile(&self) -> Result<Rc<CompiledRoute>, Error> {
        if let Some(compiled) = self.compiled.borrow().as_ref() {
            return Ok(compiled.clone());
        }
        let mut variables = Vec::new();
        let mut host_regex = None;
        if !self.host.is_empty() {
            let result = self.compile_pattern(&self.host, true)?;
            variables = result.variables;
            host_regex = Some(result.regex);
        }
        let result = self.compile_pattern(&self.path, false)?;
        if result.variables.iter().any(|name| name == "_fragment") {
            return Err(invalid_argument(format!(
                "Route pattern \"{}\" cannot contain \"_fragment\" as a path parameter.",
                self.path
            )));
        }
        for variable in &result.variables {
            if !variables.contains(variable) {
                variables.push(variable.clone());
            }
        }
        let compiled = Rc::new(CompiledRoute {
            static_prefix: result.static_prefix,
            regex: result.regex,
            tokens: result.tokens,
            path_variables: result.variables,
            host_regex,
            variables,
        });
        *self.compiled.borrow_mut() = Some(compiled.clone());
        Ok(compiled)
    }

    /// The part of `UrlMatcher::matchCollection()` about the path, which is decoded already.
    pub fn match_path(&self, pathinfo: &[u8]) -> Result<Option<pcre::Captures>, Error> {
        let end = pathinfo.iter().rposition(|byte| *byte != b'/');
        let trimmed = end.map_or(b"/".as_slice(), |end| &pathinfo[..=end]);
        let compiled = self.compile()?;
        let static_prefix = compiled.static_prefix.trim_end_matches('/');
        if !static_prefix.is_empty() && !trimmed.starts_with(static_prefix.as_bytes()) {
            return Ok(None);
        }
        let position = compiled.regex.rfind('$').expect("anchored");
        let has_trailing_slash = compiled.regex.as_bytes()[position - 1] == b'/';
        let start = position - usize::from(has_trailing_slash);
        let regex = format!(
            "{}/?${}",
            &compiled.regex[..start],
            &compiled.regex[position + 1..]
        );
        let Ok(Some(mut found)) = pcre::preg_match(regex.as_bytes(), pathinfo) else {
            return Ok(None);
        };
        let mut has_trailing_var =
            trimmed != pathinfo && matches(r"#\{[\w\x80-\xFF]+\}/?$#", &self.path);
        if has_trailing_var {
            let last = found.get(compiled.path_variables.len());
            let condition = has_trailing_slash
                || last.is_none_or(|last| last.last().is_some_and(|byte| *byte != b'/'));
            if condition
                && let Ok(Some(trimmed_match)) = pcre::preg_match(regex.as_bytes(), trimmed)
            {
                if has_trailing_slash {
                    found = trimmed_match;
                } else {
                    has_trailing_var = false;
                }
            }
        }
        let mismatch =
            pathinfo != b"/" && !has_trailing_var && has_trailing_slash == (trimmed == pathinfo);
        Ok((!mismatch).then_some(found))
    }

    /// `compile()->getPathVariables()`.
    pub fn path_variables(&self) -> Result<Vec<String>, Error> {
        Ok(self.compile()?.path_variables.clone())
    }

    fn compile_pattern(&self, pattern: &str, is_host: bool) -> Result<CompiledPattern, Error> {
        let mut tokens: Vec<Token> = Vec::new();
        let mut variables: Vec<String> = Vec::new();
        let mut position = 0;
        let default_separator = if is_host { "." } else { "/" };
        let needs_utf8 = self.options.utf8;
        if !needs_utf8 && !pattern.is_ascii() {
            return Err(logic(format!(
                "Cannot use UTF-8 route patterns without setting the \"utf8\" option for route \"{}\".",
                self.path
            )));
        }
        let found = pcre::preg_match_all(br"#\{(!)?([\w\x80-\xFF]+)\}#", pattern.as_bytes())
            .unwrap_or_default();
        for captures in &found {
            let (start, end) = captures.span(0).expect("whole match");
            let important = captures.span(1).is_some();
            let name = String::from_utf8_lossy(captures.get(2).unwrap_or_default()).into_owned();
            let preceding = &pattern[position..start];
            position = end;
            let preceding_char = if preceding.is_empty() {
                String::new()
            } else {
                match pcre::preg_match(b"/.$/u", preceding.as_bytes()) {
                    Ok(Some(found)) => {
                        String::from_utf8_lossy(found.get(0).unwrap_or_default()).into_owned()
                    }
                    _ => String::new(),
                }
            };
            let is_separator =
                !preceding_char.is_empty() && SEPARATORS.contains(preceding_char.as_str());
            if name.as_bytes()[0].is_ascii_digit() {
                return Err(Error::new(
                    "DomainException",
                    0,
                    format!(
                        "Variable name \"{name}\" cannot start with a digit in route pattern \"{pattern}\". Please use a different name."
                    ),
                ));
            }
            if variables.contains(&name) {
                return Err(logic(format!(
                    "Route pattern \"{pattern}\" cannot reference variable name \"{name}\" more than once."
                )));
            }
            if name.len() > VARIABLE_MAXIMUM_LENGTH {
                return Err(Error::new(
                    "DomainException",
                    0,
                    format!(
                        "Variable name \"{name}\" cannot be longer than {VARIABLE_MAXIMUM_LENGTH} characters in route pattern \"{pattern}\". Please use a shorter name."
                    ),
                ));
            }
            if is_separator && preceding != preceding_char {
                tokens.push(Token::Text(
                    preceding[..preceding.len() - preceding_char.len()].to_string(),
                ));
            } else if !is_separator && !preceding.is_empty() {
                tokens.push(Token::Text(preceding.to_string()));
            }
            let regex = match self.requirements.get(&name) {
                None => {
                    let following = &pattern[position..];
                    let next_separator = find_next_separator(following);
                    let mut regex = format!(
                        "[^{}{}]+",
                        preg_quote(default_separator),
                        if default_separator != next_separator && !next_separator.is_empty() {
                            preg_quote(&next_separator)
                        } else {
                            String::new()
                        }
                    );
                    if (!next_separator.is_empty() && !matches(r"#^\{[\w\x80-\xFF]+\}#", following))
                        || following.is_empty()
                    {
                        regex.push('+');
                    }
                    regex
                }
                Some(requirement) => {
                    if !needs_utf8
                        && matches(
                            r"/[\x80-\xFF]|(?<!\\\\)\\\\(?:\\\\\\\\)*+(?-i:X|[pP][\{CLMNPSZ]|x\{[A-Fa-f0-9]{3})/",
                            requirement,
                        )
                    {
                        return Err(logic(format!(
                            "Cannot use UTF-8 route requirements without setting the \"utf8\" option for variable \"{name}\" in pattern \"{pattern}\"."
                        )));
                    }
                    transform_capturing_groups_to_non_capturings(requirement)
                }
            };
            tokens.push(Token::Variable {
                separator: if is_separator {
                    preceding_char
                } else {
                    String::new()
                },
                regex,
                name: name.clone(),
                utf8: false,
                important,
            });
            variables.push(name);
        }
        if position < pattern.len() {
            tokens.push(Token::Text(pattern[position..].to_string()));
        }
        let mut first_optional = usize::MAX;
        if !is_host {
            for (index, token) in tokens.iter().enumerate().rev() {
                match token {
                    Token::Variable {
                        name, important, ..
                    } if !important && self.has_default(name) => first_optional = index,
                    _ => break,
                }
            }
        }
        let mut regex = String::new();
        for index in 0..tokens.len() {
            regex.push_str(&compute_regexp(&tokens, index, first_optional));
        }
        let mut regex = format!("{{^{regex}$}}sD{}", if is_host { "i" } else { "" });
        if needs_utf8 {
            regex.push('u');
            for token in &mut tokens {
                if let Token::Variable { utf8, .. } = token {
                    *utf8 = true;
                }
            }
        }
        let static_prefix = self.determine_static_prefix(&tokens);
        tokens.reverse();
        Ok(CompiledPattern {
            static_prefix,
            regex,
            tokens,
            variables,
        })
    }

    fn determine_static_prefix(&self, tokens: &[Token]) -> String {
        match tokens.first() {
            None => String::new(),
            Some(Token::Variable {
                separator, name, ..
            }) => {
                if self.has_default(name) || separator == "/" {
                    String::new()
                } else {
                    separator.clone()
                }
            }
            Some(Token::Text(text)) => {
                let mut prefix = text.clone();
                if let Some(Token::Variable {
                    separator, name, ..
                }) = tokens.get(1)
                    && separator != "/"
                    && !self.has_default(name)
                {
                    prefix.push_str(separator);
                }
                prefix
            }
        }
    }
}

struct CompiledPattern {
    static_prefix: String,
    regex: String,
    tokens: Vec<Token>,
    variables: Vec<String>,
}

fn find_next_separator(pattern: &str) -> String {
    if pattern.is_empty() {
        return String::new();
    }
    let stripped = pcre::preg_replace(br"#\{[\w\x80-\xFF]+\}#", b"", pattern.as_bytes(), -1)
        .unwrap_or_default();
    let stripped = String::from_utf8_lossy(&stripped).into_owned();
    let Some(first) = stripped.chars().next() else {
        return String::new();
    };
    if SEPARATORS.contains(first) {
        first.to_string()
    } else {
        String::new()
    }
}

fn compute_regexp(tokens: &[Token], index: usize, first_optional: usize) -> String {
    match &tokens[index] {
        Token::Text(text) => preg_quote(text),
        Token::Variable {
            separator,
            regex,
            name,
            ..
        } => {
            if index == 0 && first_optional == 0 {
                return format!("{}(?P<{name}>{regex})?", preg_quote(separator));
            }
            let mut out = format!("{}(?P<{name}>{regex})", preg_quote(separator));
            if index >= first_optional {
                out = format!("(?:{out}");
                if tokens.len() - 1 == index {
                    let count = tokens.len() - first_optional - usize::from(first_optional == 0);
                    out.push_str(&")?".repeat(count));
                }
            }
            out
        }
    }
}

/// `transformCapturingGroupsToNonCapturings()`.
fn transform_capturing_groups_to_non_capturings(regex: &str) -> String {
    let mut bytes = regex.as_bytes().to_vec();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i += 2;
            continue;
        }
        if bytes[i] != b'(' || i + 2 >= bytes.len() {
            i += 1;
            continue;
        }
        i += 1;
        if bytes[i] == b'*' || bytes[i] == b'?' {
            if let Some(length) = named_group_prefix(&bytes, i) {
                bytes.splice(i..i + length, b"?:".iter().copied());
            }
            i += 2;
            continue;
        }
        bytes.splice(i..i, b"?:".iter().copied());
        i += 2;
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// The length of `\G\?(?:P?<(?![=!])[^>]++>|'[^']++')` at `at`.
fn named_group_prefix(bytes: &[u8], at: usize) -> Option<usize> {
    if bytes.get(at) != Some(&b'?') {
        return None;
    }
    let mut i = at + 1;
    match bytes.get(i) {
        Some(b'\'') => {
            let length = bytes[i + 1..].iter().take_while(|b| **b != b'\'').count();
            (length > 0 && bytes.get(i + 1 + length) == Some(&b'\'')).then_some(length + 3)
        }
        Some(b'P' | b'<') => {
            if bytes[i] == b'P' {
                i += 1;
                if bytes.get(i) != Some(&b'<') {
                    return None;
                }
            }
            if matches!(bytes.get(i + 1), Some(b'=' | b'!')) {
                return None;
            }
            let length = bytes[i + 1..].iter().take_while(|b| **b != b'>').count();
            (length > 0 && bytes.get(i + 1 + length) == Some(&b'>')).then_some(i + 2 + length - at)
        }
        _ => None,
    }
}

/// `RouteCollection`: adding a name again moves the route to the end.
#[derive(Clone, Default)]
pub(crate) struct RouteCollection {
    routes: IndexMap<String, Route>,
}

impl RouteCollection {
    pub fn add(&mut self, name: String, route: Route) {
        self.routes.shift_remove(&name);
        self.routes.insert(name, route);
    }

    pub fn get(&self, name: &str) -> Option<&Route> {
        self.routes.get(name)
    }

    pub fn get_mut(&mut self, name: &str) -> Option<&mut Route> {
        self.routes.get_mut(name)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &Route)> {
        self.routes.iter()
    }

    pub fn routes_mut(&mut self) -> impl Iterator<Item = &mut Route> {
        self.routes.values_mut()
    }

    pub fn add_collection(&mut self, other: RouteCollection) {
        for (name, route) in other.routes {
            self.add(name, route);
        }
    }

    pub fn add_name_prefix(&mut self, prefix: &str) {
        self.routes = std::mem::take(&mut self.routes)
            .into_iter()
            .map(|(name, route)| (format!("{prefix}{name}"), route))
            .collect();
    }
}

/// `RequestContext`.
#[derive(Debug, Clone)]
pub(crate) struct RequestContext {
    pub base_url: String,
    pub host: String,
    pub scheme: String,
    pub http_port: i64,
    pub https_port: i64,
}

impl RequestContext {
    pub fn new(base_url: &str, host: &str, scheme: &str, http_port: i64, https_port: i64) -> Self {
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            host: host.to_lowercase(),
            scheme: scheme.to_lowercase(),
            http_port,
            https_port,
        }
    }
}

/// `UrlGeneratorInterface::ABSOLUTE_URL` / `ABSOLUTE_PATH`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReferenceType {
    AbsoluteUrl,
    AbsolutePath,
}

/// Why a route could not generate a URL.
pub(crate) enum GenerateError {
    /// `MissingMandatoryParametersException` or `InvalidParameterException`: try the next.
    NoMatch,
    Error(Error),
}

impl From<Error> for GenerateError {
    fn from(error: Error) -> Self {
        GenerateError::Error(error)
    }
}

const DECODED_CHARS: [(&str, &str); 11] = [
    ("%2F", "/"),
    ("%252F", "%2F"),
    ("%40", "@"),
    ("%3A", ":"),
    ("%3B", ";"),
    ("%2C", ","),
    ("%3D", "="),
    ("%2B", "+"),
    ("%21", "!"),
    ("%2A", "*"),
    ("%7C", "|"),
];

const QUERY_FRAGMENT_DECODED: [(&str, &str); 9] = [
    ("%2F", "/"),
    ("%252F", "%2F"),
    ("%3F", "?"),
    ("%40", "@"),
    ("%3A", ":"),
    ("%21", "!"),
    ("%3B", ";"),
    ("%2C", ","),
    ("%2A", "*"),
];

/// Why a value cannot be part of a path (`InvalidParameterException`).
pub(crate) enum InvalidParameter {
    Requirement {
        name: String,
        expected: String,
        given: String,
    },
    DotSegment {
        name: String,
        given: String,
    },
}

impl CompiledRoute {
    /// The encoded path of `UrlGenerator::doGenerate()`.
    pub fn path(&self, defaults: &Array, merged: &Array) -> Result<String, InvalidParameter> {
        let mut url = String::new();
        let mut optional = true;
        for token in &self.tokens {
            match token {
                Token::Variable {
                    separator,
                    regex,
                    name,
                    utf8,
                    important,
                } => {
                    let value = merged.get(name.as_str()).unwrap_or(&Value::Null);
                    let differs = match defaults.get(name.as_str()) {
                        None => true,
                        Some(default) => {
                            !value.is_null() && value.to_php_string() != default.to_php_string()
                        }
                    };
                    if !optional || *important || differs {
                        let string = value.to_php_string();
                        if !requirement_matches(regex, &string, *utf8) {
                            return Err(InvalidParameter::Requirement {
                                name: name.clone(),
                                expected: regex.clone(),
                                given: string,
                            });
                        }
                        if string.contains(['.', '/']) {
                            let first_segment = url.split('/').next().unwrap_or_default();
                            let candidate = format!("{separator}{string}{first_segment}");
                            if matches(r"#(?:^|/)\.\.?(?:/|$)#D", &candidate) {
                                return Err(InvalidParameter::DotSegment {
                                    name: name.clone(),
                                    given: string,
                                });
                            }
                        }
                        url = format!("{separator}{string}{url}");
                        optional = false;
                    }
                }
                Token::Text(text) => {
                    url = format!("{text}{url}");
                    optional = false;
                }
            }
        }
        if url.is_empty() {
            url = "/".to_string();
        }
        let url = strtr(&rawurlencode(url.as_bytes()), &DECODED_CHARS);
        if !url.contains("/.") {
            return Ok(url);
        }
        let segments = url.split('/').map(|segment| match segment {
            "." => "%2E",
            ".." => "%2E%2E",
            segment => segment,
        });
        Ok(segments.collect::<Vec<_>>().join("/"))
    }
}

fn requirement_matches(regex: &str, value: &str, utf8: bool) -> bool {
    let stripped = pcre::preg_replace(
        br"/\(\?(?:=|<=|!|<!)((?:[^()\\\\]+|\\\\.|\((?1)\))*)\)/",
        b"",
        regex.as_bytes(),
        -1,
    )
    .unwrap_or_else(|_| regex.as_bytes().to_vec());
    let mut pattern = b"#^(?:".to_vec();
    pattern.extend_from_slice(&stripped);
    pattern.extend_from_slice(b")$#i");
    if utf8 {
        pattern.push(b'u');
    }
    matches!(pcre::preg_match(&pattern, value.as_bytes()), Ok(Some(_)))
}

/// `UrlGenerator::generate()` with TYPO3's `doGenerate()`: the URL and the applied
/// defaults (`_appliedDefaults`).
pub(crate) fn generate(
    environment: &Environment,
    routes: &RouteCollection,
    context: &RequestContext,
    name: &str,
    parameters: &Array,
    reference_type: ReferenceType,
) -> Result<(String, Array), GenerateError> {
    let Some(route) = routes.get(name) else {
        return Err(Error::new(
            "Symfony\\Component\\Routing\\Exception\\RouteNotFoundException",
            0,
            format!("Unable to generate a URL for the named route \"{name}\" as such route does not exist."),
        )
        .into());
    };
    let compiled = route.compile()?;
    let mut defaults = route.defaults().clone();
    let relevant = crate::php::intersect_names(&defaults, &compiled.path_variables);
    let applied_defaults = array_diff_key(&relevant, parameters);
    MappableProcessor::generate(environment, route, &mut defaults)?;

    let mut parameters = parameters.clone();
    let mut query_parameters = Array::new();
    if let Some(Value::Array(query)) = parameters.get("_query") {
        query_parameters = query.clone();
        parameters.remove("_query");
    }
    let merged = array_replace(&defaults, &parameters);
    if compiled
        .variables
        .iter()
        .any(|variable| !merged.contains_key(variable.as_str()))
    {
        return Err(GenerateError::NoMatch);
    }
    let mut url = compiled
        .path(&defaults, &merged)
        .map_err(|_| GenerateError::NoMatch)?;
    let mut reference_type = reference_type;
    let mut scheme = context.scheme.clone();
    let required = route.schemes();
    if !required.is_empty() && !required.contains(&scheme) {
        reference_type = ReferenceType::AbsoluteUrl;
        scheme = required[0].clone();
    }
    let mut scheme_authority = String::new();
    let host = &context.host;
    if reference_type == ReferenceType::AbsoluteUrl
        && (!host.is_empty() || (!scheme.is_empty() && scheme != "http" && scheme != "https"))
    {
        let mut port = String::new();
        if scheme == "http" && context.http_port != 80 {
            port = format!(":{}", context.http_port);
        } else if scheme == "https" && context.https_port != 443 {
            port = format!(":{}", context.https_port);
        }
        scheme_authority = if scheme.is_empty() {
            "//".to_string()
        } else {
            format!("{scheme}://")
        };
        scheme_authority.push_str(host);
        scheme_authority.push_str(&port);
    }
    url = format!("{scheme_authority}{}{url}", context.base_url);
    if scheme_authority.is_empty() && url.starts_with("//") {
        url = format!("/%2F{}", &url[2..]);
    }
    let mut extra: Array = parameters
        .iter()
        .filter(|(key, _)| {
            !compiled
                .variables
                .iter()
                .any(|v| Key::from(v.as_str()) == **key)
        })
        .filter(|(key, value)| {
            defaults
                .get((*key).clone())
                .is_none_or(|default| !loose_equals(value, default))
        })
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    extra = array_replace(&extra, &query_parameters);
    let mut fragment = defaults
        .get("_fragment")
        .map(Value::to_php_string)
        .unwrap_or_default();
    if let Some(value) = extra.get("_fragment").filter(|value| !value.is_null()) {
        fragment = value.to_php_string();
        extra.remove("_fragment");
    }
    if !extra.is_empty() {
        let query = http_build_query(&extra);
        if !query.is_empty() && query != "0" {
            url.push('?');
            url.push_str(&strtr(&query, &QUERY_FRAGMENT_DECODED));
        }
    }
    if !fragment.is_empty() {
        url.push('#');
        url.push_str(&strtr(
            &rawurlencode(fragment.as_bytes()),
            &QUERY_FRAGMENT_DECODED,
        ));
    }
    Ok((url, applied_defaults))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn route(path: &str, defaults: &[(&str, &str)], requirements: &[(&str, &str)]) -> Route {
        Route::new(
            path,
            defaults
                .iter()
                .map(|(key, value)| (Key::from(*key), Value::from(*value)))
                .collect(),
            &requirements
                .iter()
                .map(|(key, value)| (key.to_string(), value.to_string()))
                .collect(),
            RouteOptions {
                utf8: true,
                ..RouteOptions::default()
            },
            "",
            Vec::new(),
        )
        .unwrap()
    }

    #[test]
    fn compiles_like_symfony() {
        let compiled = route("/{tail}", &[("tail", "")], &[("tail", ".*")])
            .compile()
            .unwrap();
        assert_eq!(compiled.regex, "{^/(?P<tail>.*)?$}sDu");
        let compiled = route("/en{tail}", &[("tail", "")], &[("tail", "(?:/.*)?")])
            .compile()
            .unwrap();
        assert_eq!(compiled.regex, "{^/en(?:(?P<tail>(?:/.*)?))?$}sDu");
        assert_eq!(compiled.static_prefix, "/en");
        let compiled = route("/welcome/{a}/{b}.{c}", &[("c", "html")], &[])
            .compile()
            .unwrap();
        assert_eq!(
            compiled.regex,
            "{^/welcome/(?P<a>[^/]++)/(?P<b>[^/\\.]++)(?:\\.(?P<c>[^/]++))?$}sDu"
        );
        assert_eq!(
            transform_capturing_groups_to_non_capturings("(a)(?P<x>b)(?:c)\\(d"),
            "(?:a)(?:b)(?:c)\\(d"
        );
    }
}
