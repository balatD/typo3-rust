//! `f:link.*`, `f:uri.*` and `f:resource`.

use std::cell::RefCell;

use typo3_fluid::view_helper::ArgumentDefinitions;
use typo3_fluid::{Exception, Invocation, TagBased, ViewHelper};
use typo3_page_renderer::{Resource as SystemResource, UriGenerationOptions};
use typo3_php::{Array, Key, Object, Value};

use super::{arg, arg_default, arg_required, class, request, services, string};
use crate::Result;
use crate::context::{ROUTE_NOT_FOUND_EXCEPTION, Request, extbase_of};
use crate::php::{hsc, php_empty, url_scheme};

/// Implements the tag-based boilerplate for a ViewHelper with a `tag: TagBased` field.
macro_rules! tag_based {
    () => {
        fn validate_additional_arguments(
            &self,
            _node: &typo3_fluid::node::ViewHelperNode,
            _arguments: &[typo3_php::Key],
        ) -> Result<()> {
            Ok(())
        }

        fn handle_additional_arguments(
            &self,
            _this: &Invocation,
            arguments: typo3_php::Array,
        ) -> Result<()> {
            self.tag.handle_additional_arguments(arguments);
            Ok(())
        }

        fn initialize(&self, this: &Invocation) -> Result<()> {
            self.tag.initialize(this)
        }

        fn escape_output(&self) -> bool {
            false
        }
    };
}
pub(crate) use tag_based;

/// The external URI with the default scheme.
fn external_uri(this: &Invocation) -> Result<String> {
    let uri = string(&this.argument("uri"))?;
    let default_scheme = string(&this.argument("defaultScheme"))?;
    if url_scheme(&uri).is_none() && !default_scheme.is_empty() {
        return Ok(format!("{default_scheme}://{uri}"));
    }
    Ok(uri)
}

/// `f:link.external`.
pub struct LinkExternal {
    tag: TagBased,
}

impl Default for LinkExternal {
    fn default() -> Self {
        Self {
            tag: TagBased::new("a"),
        }
    }
}

impl ViewHelper for LinkExternal {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Link\\ExternalViewHelper");
    tag_based!();

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        TagBased::register_arguments(arguments)?;
        arg_required(
            arguments,
            "uri",
            "string",
            "The URI that will be put in the href attribute of the rendered link tag",
        )?;
        arg_default(
            arguments,
            "defaultScheme",
            "string",
            "Scheme the href attribute will be prefixed with if specified $uri does not contain a scheme already",
            "https",
        )
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let uri = external_uri(this)?;
        let content = string(&this.render_children()?)?;
        let mut tag = self.tag.tag();
        tag.add_attribute("href", &Value::from(uri), true)?;
        tag.set_content(Some(content.into_bytes()));
        tag.force_closing_tag(true);
        Ok(Value::String(tag.render()))
    }
}

/// `f:uri.external`.
#[derive(Default)]
pub struct UriExternal;

impl ViewHelper for UriExternal {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Uri\\ExternalViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg_required(arguments, "uri", "string", "target URI")?;
        arg_default(
            arguments,
            "defaultScheme",
            "string",
            "scheme the href attribute will be prefixed with if specified $uri does not contain a scheme already",
            "https",
        )
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        Ok(Value::from(external_uri(this)?))
    }
}

/// `rawurldecode()`.
fn rawurldecode(s: &str) -> Vec<u8> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && bytes.get(i + 1).is_some_and(u8::is_ascii_hexdigit)
            && bytes.get(i + 2).is_some_and(u8::is_ascii_hexdigit)
        {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("00");
            out.push(u8::from_str_radix(hex, 16).unwrap_or(0));
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    out
}

/// `EmailLinkHandler::asString()`.
fn email_link(this: &Invocation) -> Result<String> {
    let mut query = Vec::new();
    for name in ["subject", "cc", "bcc", "body"] {
        let value = this.argument(name);
        if !value.is_null() {
            let decoded = rawurldecode(crate::php::php_trim(&string(&value)?));
            query.push(format!(
                "{name}={}",
                String::from_utf8_lossy(&typo3_php::string::rawurlencode(&decoded))
            ));
        }
    }
    let mut result = format!(
        "mailto:{}",
        crate::php::php_trim(&string(&this.argument("email"))?)
    );
    if !query.is_empty() {
        result.push('?');
        result.push_str(&query.join("&"));
    }
    Ok(result)
}

/// `f:link.email`.
pub struct LinkEmail {
    tag: TagBased,
}

impl Default for LinkEmail {
    fn default() -> Self {
        Self {
            tag: TagBased::new("a"),
        }
    }
}

impl ViewHelper for LinkEmail {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Link\\EmailViewHelper");
    tag_based!();

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        TagBased::register_arguments(arguments)?;
        arg_required(
            arguments,
            "email",
            "string",
            "The email address to be turned into a link",
        )?;
        arg(
            arguments,
            "cc",
            "string",
            "The email address(es) for CC of the email link",
        )?;
        arg(
            arguments,
            "bcc",
            "string",
            "The email address(es) for BCC of the email link",
        )?;
        arg(
            arguments,
            "subject",
            "string",
            "A prefilled subject for the email link",
        )?;
        arg(
            arguments,
            "body",
            "string",
            "A prefilled body for the email link",
        )
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let email = string(&this.argument("email"))?;
        let href = email_link(this)?;
        let mut link_text = hsc(&email);
        let mut attributes = Vec::new();
        if let Some(request) = request(this).filter(|r| r.is_frontend()) {
            let services = services(this)?;
            let Some(factory) = services.link_factory.clone() else {
                return Err(crate::unsupported(
                    "typolink (f:link.email) without link factory",
                ));
            };
            let configuration: Array = [("parameter", Value::from(href.as_str()))]
                .into_iter()
                .collect();
            if let Some(result) = factory.create(&link_text, &configuration, &request)? {
                link_text = result.link_text;
                attributes = result.attributes;
            }
        }
        let children = this.render_children()?;
        if !children.is_null() {
            link_text = string(&children)?;
        }
        let mut tag = self.tag.tag();
        tag.set_content(Some(link_text.into_bytes()));
        tag.add_attribute("href", &Value::from(href), true)?;
        tag.force_closing_tag(true);
        for (name, value) in attributes {
            tag.add_attribute(&name, &Value::from(value), true)?;
        }
        Ok(Value::String(tag.render()))
    }
}

/// `renderBackendLinkWithCoreContext()` of `f:uri.page` and `f:link.page`.
fn backend_page_uri(this: &Invocation, request: &Request) -> Result<String> {
    let services = services(this)?;
    let page_uid = this.argument("pageUid");
    let section = match this.argument("section") {
        Value::Null => String::new(),
        other => string(&other)?,
    };
    let additional = typo3_php::operators::to_array(&this.argument("additionalParams"));
    let absolute = this.argument("absolute").to_bool();
    let add_query_string = this.argument("addQueryString");
    let excluded =
        typo3_php::operators::to_array(&this.argument("argumentsToBeExcludedFromQueryString"));
    let mut arguments = Array::new();
    if add_query_string.to_bool() && !matches!(&add_query_string, Value::String(s) if s == b"false")
    {
        arguments = request.query_params.clone();
        for excluded in excluded.values() {
            let parsed = typo3_routing::php::parse_str(&string(excluded)?);
            arguments = crate::php::array_diff_key_recursive(
                &arguments,
                &crate::link::site_array_to_php(&parsed),
            );
        }
    }
    let id = if page_uid.is_null() {
        request.query_params.get(&Key::from("id")).cloned()
    } else {
        Some(Value::Int(crate::php::to_int(&page_uid)))
    };
    if let Some(id) = id.filter(|id| !id.is_null()) {
        arguments.insert("id", id);
    }
    if arguments
        .get(&Key::from("route"))
        .is_none_or(Value::is_null)
        && let Some(route) = &request.route
    {
        arguments.insert("route", route.as_str());
    }
    let mut arguments = typo3_php::standard::array_replace_recursive(&arguments, &additional);
    let route = arguments.remove(&Key::from("route")).unwrap_or(Value::Null);
    arguments.remove(&Key::from("token"));
    let Some(builder) = services.backend_uri_builder.clone() else {
        return Err(crate::unsupported(
            "backend routes without BackendUriBuilder",
        ));
    };
    let route = if route.is_null() {
        String::new()
    } else {
        string(&route)?
    };
    let reference = if absolute { "url" } else { "absolute" };
    let mut uri = match builder.build_uri_from_route(&route, &arguments, reference) {
        Ok(uri) => uri,
        Err(error) if error.is_a(ROUTE_NOT_FOUND_EXCEPTION) => String::new(),
        Err(error) => return Err(error),
    };
    if !section.is_empty() {
        uri.push('#');
        uri.push_str(&section);
    }
    Ok(uri)
}

/// The typolink configuration of `renderFrontendLinkWithCoreContext()`.
fn frontend_page_configuration(this: &Invocation) -> Result<Array> {
    let mut configuration = Array::new();
    let page_uid = this.argument("pageUid");
    let mut parameter = if page_uid.is_null() {
        "current".to_string()
    } else {
        crate::php::to_int(&page_uid).to_string()
    };
    let page_type = crate::php::to_int(&this.argument("pageType"));
    if page_type != 0 {
        parameter = format!("{parameter},{page_type}");
    }
    if page_uid.is_null() && page_type == 0 {
        configuration.insert("parameter", "current");
    } else if page_type == 0 {
        configuration.insert("parameter", Value::Int(crate::php::to_int(&page_uid)));
    } else {
        configuration.insert("parameter", parameter.as_str());
    }
    if this.argument("noCache").to_bool() {
        configuration.insert("no_cache", 1);
    }
    let language = this.argument("language");
    if !language.is_null() {
        configuration.insert("language", string(&language)?.as_str());
    }
    let section = this.argument("section");
    if !section.is_null() && string(&section)?.as_str() != "" && string(&section)? != "0" {
        configuration.insert("section", string(&section)?.as_str());
    }
    if this.argument("linkAccessRestrictedPages").to_bool() {
        configuration.insert("linkAccessRestrictedPages", 1);
    }
    let additional = typo3_php::operators::to_array(&this.argument("additionalParams"));
    if !additional.is_empty() {
        configuration.insert("queryParameters", Value::Array(additional));
    }
    if this.argument("absolute").to_bool() {
        configuration.insert("forceAbsoluteUrl", true);
    }
    let add_query_string = this.argument("addQueryString");
    if add_query_string.to_bool() && !matches!(&add_query_string, Value::String(s) if s == b"false")
    {
        configuration.insert("addQueryString", add_query_string);
        let excluded =
            typo3_php::operators::to_array(&this.argument("argumentsToBeExcludedFromQueryString"));
        if !excluded.is_empty() {
            let list = excluded
                .values()
                .map(string)
                .collect::<Result<Vec<_>>>()?
                .join(",");
            let options: Array = [("exclude", Value::from(list))].into_iter().collect();
            configuration.insert("addQueryString.", Value::Array(options));
        }
    }
    Ok(configuration)
}

fn page_arguments(arguments: &mut ArgumentDefinitions, link: bool) -> Result<()> {
    if link {
        TagBased::register_arguments(arguments)?;
        arg(
            arguments,
            "pageUid",
            "int",
            "Target page. See TypoLink destination",
        )?;
        arg(
            arguments,
            "pageType",
            "int",
            "Type of the target page. See typolink.parameter",
        )?;
        arg(
            arguments,
            "noCache",
            "bool",
            "Set this to disable caching for the target page. You should not need this.",
        )?;
        arg(
            arguments,
            "language",
            "string",
            "link to a specific language - defaults to the current language, use a language ID or \"current\" to enforce a specific language",
        )?;
        arg(
            arguments,
            "section",
            "string",
            "The anchor to be added to the URI",
        )?;
        arg(
            arguments,
            "linkAccessRestrictedPages",
            "bool",
            "If set, links pointing to access restricted pages will still link to the page even though the page cannot be accessed.",
        )?;
        arg(
            arguments,
            "additionalParams",
            "array",
            "Additional query parameters that won't be prefixed like $arguments (overrule $arguments)",
        )?;
        arg(
            arguments,
            "absolute",
            "bool",
            "If set, the URI of the rendered link is absolute",
        )?;
        arg_default(
            arguments,
            "addQueryString",
            "string",
            "If set, the current query parameters will be kept in the URL. If set to \"untrusted\", then ALL query parameters will be added. Be aware, that this might lead to problems when the generated link is cached.",
            false,
        )?;
        arg(
            arguments,
            "argumentsToBeExcludedFromQueryString",
            "array",
            "Arguments to be removed from the URI. Only active if $addQueryString = true",
        )
    } else {
        arg(arguments, "pageUid", "int", "target PID")?;
        arg_default(
            arguments,
            "additionalParams",
            "array",
            "query parameters to be attached to the resulting URI",
            Array::new(),
        )?;
        arg_default(
            arguments,
            "pageType",
            "int",
            "type of the target page. See typolink.parameter",
            0,
        )?;
        arg_default(
            arguments,
            "noCache",
            "bool",
            "set this to disable caching for the target page. You should not need this.",
            false,
        )?;
        arg(
            arguments,
            "language",
            "string",
            "link to a specific language - defaults to the current language, use a language ID or \"current\" to enforce a specific language",
        )?;
        arg_default(
            arguments,
            "section",
            "string",
            "the anchor to be added to the URI",
            "",
        )?;
        arg_default(
            arguments,
            "linkAccessRestrictedPages",
            "bool",
            "If set, links pointing to access restricted pages will still link to the page even though the page cannot be accessed.",
            false,
        )?;
        arg_default(
            arguments,
            "absolute",
            "bool",
            "If set, the URI of the rendered link is absolute",
            false,
        )?;
        arg_default(
            arguments,
            "addQueryString",
            "string",
            "If set, the current query parameters will be kept in the URL. If set to \"untrusted\", then ALL query parameters will be added. Be aware, that this might lead to problems when the generated link is cached.",
            false,
        )?;
        arg_default(
            arguments,
            "argumentsToBeExcludedFromQueryString",
            "array",
            "arguments to be removed from the URI. Only active if $addQueryString = TRUE",
            Array::new(),
        )
    }
}

/// `f:uri.page`.
#[derive(Default)]
pub struct UriPage;

impl ViewHelper for UriPage {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Uri\\PageViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        page_arguments(arguments, false)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let Some(request) = request(this) else {
            return Err(super::runtime(
                "The rendering context of ViewHelper f:uri.page is missing a valid request object.",
                1639820200,
            ));
        };
        if request.is_frontend() {
            let services = services(this)?;
            let configuration = frontend_page_configuration(this)?;
            let Some(factory) = services.link_factory.clone() else {
                return Err(crate::unsupported(
                    "typolink (f:uri.page) without link factory",
                ));
            };
            let children = string(&this.render_children()?)?;
            return Ok(Value::from(
                match factory.create(&children, &configuration, &request)? {
                    Some(result) => result.url,
                    None => string(&this.render_children()?)?,
                },
            ));
        }
        Ok(Value::from(backend_page_uri(this, &request)?))
    }
}

/// `f:link.page`.
pub struct LinkPage {
    tag: TagBased,
}

impl Default for LinkPage {
    fn default() -> Self {
        Self {
            tag: TagBased::new("a"),
        }
    }
}

impl ViewHelper for LinkPage {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Link\\PageViewHelper");
    tag_based!();

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        page_arguments(arguments, true)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let Some(request) = request(this) else {
            return Err(super::runtime(
                "The rendering context of ViewHelper f:link.page is missing a valid request object.",
                1639819269,
            ));
        };
        if request.is_frontend() {
            let services = services(this)?;
            let configuration = frontend_page_configuration(this)?;
            let Some(factory) = services.link_factory.clone() else {
                return Err(crate::unsupported(
                    "typolink (f:link.page) without link factory",
                ));
            };
            let children = string(&this.render_children()?)?;
            return match factory.create(&children, &configuration, &request)? {
                Some(result) => {
                    let content = string(&this.render_children()?)?;
                    let mut tag = self.tag.tag();
                    for (name, value) in result.attributes {
                        if name != "target" {
                            tag.add_attribute(&name, &Value::from(value), true)?;
                        }
                    }
                    tag.set_content(Some(content.into_bytes()));
                    tag.force_closing_tag(true);
                    Ok(Value::String(tag.render()))
                }
                None => Ok(Value::from(string(&this.render_children()?)?)),
            };
        }
        let uri = backend_page_uri(this, &request)?;
        if uri.is_empty() {
            return Ok(Value::from(string(&this.render_children()?)?));
        }
        let content = string(&this.render_children()?)?;
        let mut tag = self.tag.tag();
        tag.add_attribute("href", &Value::from(uri), true)?;
        tag.set_content(Some(content.into_bytes()));
        tag.force_closing_tag(true);
        Ok(Value::String(tag.render()))
    }
}

/// `TypoLinkCodecService::decode()` and `encode()` around `TypolinkParameter`: the typolink
/// VHs merge target, class, title and additionalParams into the parameter.
fn merged_typolink(this: &Invocation, with_attributes: bool) -> Result<String> {
    let parameter = this.argument("parameter");
    if matches!(parameter, Value::Object(_)) {
        return Err(crate::unsupported("TypolinkParameter objects"));
    }
    let parameter = match &parameter {
        Value::Null | Value::Array(_) => String::new(),
        other => string(other)?,
    };
    let mut parts = crate::link::decode_typolink(&parameter);
    if parts.is_empty() {
        return Ok(String::new());
    }
    if with_attributes {
        let target = string(&this.argument("target"))?;
        if !php_empty(&target) {
            parts.insert("target".into(), target);
        }
        let class = string(&this.argument("class"))?;
        if !php_empty(&class) {
            let mut classes: Vec<String> = Vec::new();
            let existing =
                crate::php::php_trim(parts.get("class").map(String::as_str).unwrap_or_default())
                    .to_string();
            for name in format!("{existing} {}", crate::php::php_trim(&class)).split(' ') {
                if !php_empty(name) && !classes.iter().any(|c| c == name) {
                    classes.push(name.to_string());
                }
            }
            parts.insert("class".into(), classes.join(" "));
        }
        let title = string(&this.argument("title"))?;
        if !php_empty(&title) {
            parts.insert("title".into(), title);
        }
    }
    let additional = string(&this.argument("additionalParams"))?;
    if !php_empty(&additional) {
        let entry = parts.entry("additionalParams".into()).or_default();
        entry.push_str(&additional);
    }
    Ok(crate::link::encode_typolink(&parts))
}

/// `TypolinkParameter::createFromTypolinkParts($parts)->toArray()`: the five known parts first.
fn typolink_parameter_parts(
    mut parts: indexmap::IndexMap<String, String>,
) -> indexmap::IndexMap<String, String> {
    let mut result = indexmap::IndexMap::new();
    for name in ["url", "target", "class", "title", "additionalParams"] {
        result.insert(
            name.to_string(),
            parts.shift_remove(name).unwrap_or_default(),
        );
    }
    for (name, value) in parts {
        result.insert(name, value);
    }
    result
}

fn typolink_instructions(this: &Invocation, typolink: &str) -> Result<Array> {
    let mut instructions: Array = [
        ("parameter", Value::from(typolink)),
        ("forceAbsoluteUrl", this.argument("absolute")),
    ]
    .into_iter()
    .collect();
    let language = this.argument("language");
    if !language.is_null() {
        instructions.insert("language", string(&language)?.as_str());
    }
    let add_query_string = this.argument("addQueryString");
    if add_query_string.to_bool() && !matches!(&add_query_string, Value::String(s) if s == b"false")
    {
        instructions.insert("addQueryString", add_query_string);
        let options: Array = [("exclude", this.argument("addQueryStringExclude"))]
            .into_iter()
            .collect();
        instructions.insert("addQueryString.", Value::Array(options));
    }
    Ok(instructions)
}

fn typolink_arguments(arguments: &mut ArgumentDefinitions, link: bool) -> Result<()> {
    arg_required(
        arguments,
        "parameter",
        "mixed",
        "stdWrap.typolink style parameter string",
    )?;
    if link {
        arg_default(
            arguments,
            "target",
            "string",
            "Define where to display the linked URL",
            "",
        )?;
        arg_default(
            arguments,
            "class",
            "string",
            "Define classes for the link element",
            "",
        )?;
        arg_default(
            arguments,
            "title",
            "string",
            "Define the title for the link element",
            "",
        )?;
        arg(
            arguments,
            "language",
            "string",
            "link to a specific language - defaults to the current language, use a language ID or \"current\" to enforce a specific language",
        )?;
        arg_default(
            arguments,
            "additionalParams",
            "string",
            "Additional query parameters to be attached to the resulting URL",
            "",
        )?;
        arg_default(
            arguments,
            "additionalAttributes",
            "array",
            "Additional tag attributes to be added directly to the resulting HTML tag",
            Array::new(),
        )?;
    } else {
        arg_default(
            arguments,
            "additionalParams",
            "string",
            "stdWrap.typolink additionalParams",
            "",
        )?;
        arg(
            arguments,
            "language",
            "string",
            "link to a specific language - defaults to the current language, use a language ID or \"current\" to enforce a specific language",
        )?;
    }
    arg_default(
        arguments,
        "addQueryString",
        "string",
        "If set, the current query parameters will be kept in the URL. If set to \"untrusted\", then ALL query parameters will be added. Be aware, that this might lead to problems when the generated link is cached.",
        false,
    )?;
    arg_default(
        arguments,
        "addQueryStringExclude",
        "string",
        "Define parameters to be excluded from the query string (only active if addQueryString is set)",
        "",
    )?;
    arg_default(
        arguments,
        "absolute",
        "bool",
        "Ensure the resulting URL is an absolute URL",
        false,
    )?;
    if link {
        arg(
            arguments,
            "partsAs",
            "string",
            "Variable name containing typoLink parts (if any), defaults to \"typoLinkParts\"",
        )?;
        arg(
            arguments,
            "parts-as",
            "string",
            "Only kept for backwards compatibility, use \"partsAs\" instead",
        )?;
        arg_default(
            arguments,
            "textWrap",
            "string",
            "Wrap the link using the typoscript \"wrap\" data type",
            "",
        )?;
    }
    Ok(())
}

/// `f:link.typolink`.
#[derive(Default)]
pub struct LinkTypolink;

impl ViewHelper for LinkTypolink {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Link\\TypolinkViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        typolink_arguments(arguments, true)
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let parameter = this.argument("parameter");
        if matches!(parameter, Value::Object(_)) {
            return Err(crate::unsupported("TypolinkParameter objects"));
        }
        let decoded = match &parameter {
            Value::Null | Value::Array(_) => indexmap::IndexMap::new(),
            other => crate::link::decode_typolink(&string(other)?),
        };
        let mut parts = typolink_parameter_parts(decoded);
        let target = string(&this.argument("target"))?;
        if !php_empty(&target) {
            parts.insert("target".into(), target);
        }
        let class = string(&this.argument("class"))?;
        if !php_empty(&class) {
            let existing =
                crate::php::php_trim(parts.get("class").map(String::as_str).unwrap_or_default())
                    .to_string();
            let mut classes: Vec<String> = Vec::new();
            for name in format!("{existing} {}", crate::php::php_trim(&class)).split(' ') {
                if !php_empty(name) && !classes.iter().any(|c| c == name) {
                    classes.push(name.to_string());
                }
            }
            parts.insert("class".into(), classes.join(" "));
        }
        let title = string(&this.argument("title"))?;
        if !php_empty(&title) {
            parts.insert("title".into(), title);
        }
        let additional = string(&this.argument("additionalParams"))?;
        if !php_empty(&additional) {
            parts
                .entry("additionalParams".into())
                .or_default()
                .push_str(&additional);
        }
        let parts = typolink_parameter_parts(parts);
        let mut parts_as = this.argument("partsAs");
        if parts_as.is_null() {
            parts_as = this.argument("parts-as");
        }
        let parts_as = if parts_as.is_null() {
            "typoLinkParts".to_string()
        } else {
            string(&parts_as)?
        };
        let exposed: Array = parts
            .iter()
            .map(|(key, value)| (Key::from(key.as_str()), Value::from(value.as_str())))
            .collect();
        let context = this.rendering_context();
        let global = context.variable_provider();
        context.set_variable_provider(std::rc::Rc::new(typo3_fluid::ScopedVariableProvider::new(
            global.clone(),
            typo3_fluid::StandardVariableProvider::from_array(
                [(Key::from(parts_as.as_str()), Value::Array(exposed))]
                    .into_iter()
                    .collect(),
            ),
        )));
        let content = this.render_children();
        context.set_variable_provider(global);
        let mut content = string(&content?)?;
        let typolink = crate::link::encode_typolink(&parts);
        if !typolink.is_empty() {
            let mut attributes = Vec::new();
            if let Value::Array(additional) = this.argument("additionalAttributes") {
                for (name, value) in additional.iter() {
                    let name = match name {
                        Key::Int(i) => i.to_string(),
                        Key::String(s) => String::from_utf8_lossy(s).into_owned(),
                    };
                    attributes.push(format!("{name}=\"{}\"", hsc(&string(value)?)));
                }
            }
            let mut instructions: Array = [
                ("parameter", Value::from(typolink.as_str())),
                ("ATagParams", Value::from(attributes.join(" "))),
                ("forceAbsoluteUrl", this.argument("absolute")),
            ]
            .into_iter()
            .collect();
            let language = this.argument("language");
            if !language.is_null() {
                instructions.insert("language", string(&language)?.as_str());
            }
            let add_query_string = this.argument("addQueryString");
            if add_query_string.to_bool()
                && !matches!(&add_query_string, Value::String(s) if s == b"false")
            {
                instructions.insert("addQueryString", add_query_string);
                let options: Array = [("exclude", this.argument("addQueryStringExclude"))]
                    .into_iter()
                    .collect();
                instructions.insert("addQueryString.", Value::Array(options));
            }
            let text_wrap = this.argument("textWrap");
            if !text_wrap.is_null() && !string(&text_wrap)?.is_empty() {
                instructions.insert("ATagBeforeWrap", true);
                instructions.insert("wrap", text_wrap);
            }
            let services = services(this)?;
            let Some(factory) = services.link_factory.clone() else {
                return Err(crate::unsupported(
                    "typolink (f:link.typolink) without link factory",
                ));
            };
            let request = request(this);
            content = factory.typo_link(&content, &instructions, request.as_deref())?;
        }
        Ok(Value::from(content))
    }
}

/// `f:uri.typolink`.
#[derive(Default)]
pub struct UriTypolink;

impl ViewHelper for UriTypolink {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Uri\\TypolinkViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        typolink_arguments(arguments, false)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let typolink = merged_typolink(this, false)?;
        if typolink.is_empty() {
            return Ok(Value::from(""));
        }
        let instructions = typolink_instructions(this, &typolink)?;
        if request(this).is_none() {
            return Err(Exception::new(
                "TYPO3\\CMS\\Frontend\\ContentObject\\Exception\\ContentRenderingException",
                "PSR-7 request is missing in ContentObjectRenderer. Call setRequest() after object instantiation.",
                1607172972,
            ));
        }
        let services = services(this)?;
        let Some(factory) = services.link_factory.clone() else {
            return Err(crate::unsupported(
                "typolink (f:uri.typolink) without link factory",
            ));
        };
        let request = request(this);
        Ok(Value::from(
            factory.create_url(&instructions, request.as_deref())?,
        ))
    }
}

/// A system resource as template value (`StaticResourceInterface`), identified by its string.
#[derive(Debug)]
pub struct ResourceValue {
    identifier: String,
    class: &'static str,
    public: bool,
}

impl ResourceValue {
    pub fn new(resource: &SystemResource) -> Self {
        Self {
            identifier: resource.to_string(),
            class: match resource.class_name() {
                "UriResource" => "TYPO3\\CMS\\Core\\SystemResource\\Type\\UriResource",
                "PublicPackageFile" => "TYPO3\\CMS\\Core\\SystemResource\\Type\\PublicPackageFile",
                "PackageResource" => "TYPO3\\CMS\\Core\\SystemResource\\Type\\PackageResource",
                _ => "TYPO3\\CMS\\Core\\Resource\\File",
            },
            public: resource.is_public(),
        }
    }
}

impl Object for ResourceValue {
    fn class_name(&self) -> &str {
        self.class
    }

    fn instance_of(&self, class: &str) -> bool {
        let class = class.trim_start_matches('\\');
        class.eq_ignore_ascii_case(self.class)
            || class.eq_ignore_ascii_case(
                "TYPO3\\CMS\\Core\\SystemResource\\Type\\StaticResourceInterface",
            )
            || (self.public
                && class.eq_ignore_ascii_case(
                    "TYPO3\\CMS\\Core\\SystemResource\\Type\\PublicResourceInterface",
                ))
    }

    fn to_php_string(&self) -> Option<Vec<u8>> {
        Some(self.identifier.clone().into_bytes())
    }
}

/// `f:resource`.
#[derive(Default)]
pub struct Resource;

impl ViewHelper for Resource {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\ResourceViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg(
            arguments,
            "identifier",
            "string",
            "The resource identifier given as argument or child",
        )
    }

    fn content_argument_name(&self) -> Option<&str> {
        Some("identifier")
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let services = services(this)?;
        let identifier = string(&this.render_children()?)?;
        let resource = services
            .resources
            .create_resource(&identifier)
            .map_err(crate::resource_error)?;
        Ok(Value::object(ResourceValue::new(&resource)))
    }
}

/// `PathUtility::hasProtocolAndScheme()`.
fn has_protocol_and_scheme(path: &str) -> bool {
    path.starts_with("//") || path.find("://").is_some_and(|position| position > 0)
}

/// `f:uri.resource`.
#[derive(Default)]
pub struct UriResource {
    _state: RefCell<()>,
}

impl ViewHelper for UriResource {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Uri\\ResourceViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg(
            arguments,
            "resource",
            "object",
            "The resource object given as argument or child",
        )?;
        arg(
            arguments,
            "path",
            "string",
            "The path and filename of the resource (relative to Public resource directory of the extension).",
        )?;
        arg(
            arguments,
            "extensionName",
            "string",
            "Target extension name. If not set, the current extension name will be used",
        )?;
        arg_default(
            arguments,
            "absolute",
            "bool",
            "If set, an absolute URI is rendered",
            false,
        )?;
        arg_default(
            arguments,
            "useCacheBusting",
            "bool",
            "If set, the URI is rendered with a cache buster",
            true,
        )
    }

    fn content_argument_name(&self) -> Option<&str> {
        Some("resource")
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let services = services(this)?;
        let resource = this.render_children()?;
        let identifier = match &resource {
            Value::Object(object)
                if object.instance_of(
                    "TYPO3\\CMS\\Core\\SystemResource\\Type\\PublicResourceInterface",
                ) =>
            {
                String::from_utf8_lossy(&object.to_php_string().unwrap_or_default()).into_owned()
            }
            _ => {
                let path = this.argument("path");
                if path.is_null() {
                    return Err(Exception::new(
                        typo3_fluid::error::MISSING_ARGUMENT_EXCEPTION,
                        "ViewHelper f:uri.resource needs either \"resource\", or \"path\" argument to be set",
                        1759231234,
                    ));
                }
                let path = string(&path)?;
                let kind = path.split(':').next().unwrap_or_default();
                if has_protocol_and_scheme(&path) || matches!(kind, "EXT" | "PKG" | "FAL" | "URI") {
                    path
                } else {
                    let mut extension = this.argument("extensionName");
                    if let Some(extbase) = extbase_of(&this.rendering_context())
                        && extension.is_null()
                    {
                        extension = Value::from(extbase.extension_name.as_str());
                    }
                    if extension.is_null() {
                        return Err(super::runtime(
                            format!(
                                "ViewHelper f:uri.resource needs an Extbase Request object to resolve extension name for given path \"{path}\". If not in Extbase context, either set argument \"extensionName\", or (better) use the standard EXT: syntax for path attribute like 'path=\"EXT:indexed_search/Resources/Public/Icons/Extension.svg\"'."
                            ),
                            1639672666,
                        ));
                    }
                    let key =
                        crate::php::camel_case_to_lower_case_underscored(&string(&extension)?);
                    format!(
                        "EXT:{key}/Resources/Public/{}",
                        path.trim_start_matches('/')
                    )
                }
            }
        };
        let resource = services
            .resources
            .create_public_resource(&identifier)
            .map_err(crate::resource_error)?;
        let request = request(this);
        let absolute = this.argument("absolute").to_bool();
        if absolute && request.is_none() {
            return Err(super::runtime(
                "ViewHelper f:uri.resource needs a Request object to generate absolute URLs,",
                1758574774,
            ));
        }
        let uri = services
            .resources
            .generate_uri(
                &resource,
                request.as_ref().map(|r| r.resource_request()).as_ref(),
                &UriGenerationOptions {
                    uri_prefix: None,
                    absolute_uri: absolute,
                    cache_busting: this.argument("useCacheBusting").to_bool(),
                },
            )
            .map_err(crate::resource_error)?;
        Ok(Value::from(uri))
    }
}
