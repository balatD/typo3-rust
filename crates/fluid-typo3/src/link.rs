//! Typolink parameter coding (`TypoLinkCodecService`) and [`RoutingLinkFactory`], the page link
//! part of typolink (`PageLinkBuilder`) on top of `typo3-routing`.

use std::rc::Rc;

use indexmap::IndexMap;
use typo3_core::Tca;
use typo3_database::Connection;
use typo3_page::{Context, Field, Globals, LanguageAspect, PageRepository, Record};
use typo3_php::{Array, Key, Object, Value};
use typo3_routing::{PageRouter, RouteTarget, UriType};
use typo3_site::{Site, SiteLanguage, Sites};

use crate::context::{LinkFactory, LinkResult, Request};
use crate::php::{php_empty, php_trim, value_to_string};
use crate::{Exception, Result};

/// `TypolinkParameter`: the parts of a decoded typolink.
#[derive(Debug, Clone)]
pub struct TypolinkParameter {
    parts: IndexMap<String, String>,
}

const TYPOLINK_PARTS: [&str; 5] = ["url", "target", "class", "title", "additionalParams"];

impl TypolinkParameter {
    /// `createFromTypolinkParts()`.
    pub fn new(mut parts: IndexMap<String, String>) -> Self {
        let mut ordered: IndexMap<String, String> = TYPOLINK_PARTS
            .iter()
            .map(|name| {
                let part = parts.shift_remove(*name).unwrap_or_default();
                ((*name).to_string(), part)
            })
            .collect();
        ordered.extend(parts);
        Self { parts: ordered }
    }

    /// `toArray()`.
    pub fn parts(&self) -> &IndexMap<String, String> {
        &self.parts
    }
}

impl Object for TypolinkParameter {
    fn class_name(&self) -> &str {
        "TYPO3\\CMS\\Core\\LinkHandling\\TypolinkParameter"
    }

    fn property(&self, name: &str) -> Option<Value> {
        self.properties().get(&Key::from(name)).cloned()
    }

    fn properties(&self) -> Array {
        let mut properties = Array::new();
        let mut custom = Array::new();
        for (name, value) in &self.parts {
            if TYPOLINK_PARTS.contains(&name.as_str()) {
                properties.insert(name.as_str(), value.as_str());
            } else {
                custom.insert(name.as_str(), value.as_str());
            }
        }
        properties.insert("customParams", Value::Array(custom));
        properties
    }

    fn instance_of(&self, class: &str) -> bool {
        class.eq_ignore_ascii_case(self.class_name())
            || class.eq_ignore_ascii_case("JsonSerializable")
    }

    fn has_method(&self, name: &str) -> bool {
        matches!(
            name.to_ascii_lowercase().as_str(),
            "toarray" | "jsonserialize"
        )
    }

    fn call_method(&self, _name: &str, _arguments: Vec<Value>) -> Result<Value, typo3_php::Error> {
        let parts = self.parts.iter();
        Ok(Value::Array(
            parts
                .map(|(name, value)| (name.as_str(), Value::from(value.as_str())))
                .collect(),
        ))
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}

/// `str_getcsv($typoLink, ' ', '"', '\\')`.
fn str_getcsv(s: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut chars = s.chars().peekable();
    let mut quoted = false;
    let mut field_started = false;
    while let Some(c) = chars.next() {
        if quoted {
            match c {
                '\\' => {
                    current.push(c);
                    if let Some(next) = chars.next() {
                        current.push(next);
                    }
                }
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    current.push('"');
                }
                '"' => quoted = false,
                _ => current.push(c),
            }
            continue;
        }
        match c {
            ' ' => {
                fields.push(std::mem::take(&mut current));
                field_started = false;
            }
            '"' if !field_started => {
                quoted = true;
                field_started = true;
            }
            _ => {
                current.push(c);
                field_started = true;
            }
        }
    }
    fields.push(current);
    fields
}

/// `TypoLinkCodecService::decode()`: url, target, class, title, additionalParams and the
/// optional rel and download.
pub fn decode_typolink(typolink: &str) -> IndexMap<String, String> {
    let typolink = php_trim(typolink);
    let parts: Vec<String> = if typolink.is_empty() {
        Vec::new()
    } else {
        str_getcsv(typolink)
            .into_iter()
            .map(|part| part.replace("\\\\", "\\").replace("\\\"", "\""))
            .collect()
    };
    let part = |index: usize, dash: bool| -> Option<String> {
        parts
            .get(index)
            .filter(|p| !dash || p.as_str() != "-")
            .map(|p| php_trim(p).to_string())
    };
    let mut result = IndexMap::new();
    result.insert("url".into(), part(0, false).unwrap_or_default());
    for (index, name) in ["target", "class", "title", "additionalParams"]
        .iter()
        .enumerate()
    {
        result.insert((*name).into(), part(index + 1, true).unwrap_or_default());
    }
    if let Some(rel) = part(5, true) {
        result.insert("rel".into(), rel);
    }
    if let Some(download) = part(6, true) {
        result.insert("download".into(), download);
    }
    result
}

/// `TypoLinkCodecService::encode()`.
pub fn encode_typolink(parts: &IndexMap<String, String>) -> String {
    if !parts.contains_key("url") {
        return String::new();
    }
    let mut keys: Vec<&str> = vec!["additionalParams", "title", "class", "target", "url"];
    if parts.contains_key("rel") || parts.contains_key("download") {
        keys.insert(0, "rel");
    }
    if parts.contains_key("download") {
        keys.insert(0, "download");
    }
    let mut values = Vec::new();
    let mut set = false;
    for key in keys {
        let mut value = parts
            .get(key)
            .cloned()
            .unwrap_or_default()
            .replace('\\', "\\\\")
            .replace('"', "\\\"");
        if value.contains(' ') {
            value = format!("\"{value}\"");
        }
        if value.is_empty() && set {
            value = "-".into();
        }
        if !value.is_empty() {
            set = true;
        }
        values.push(value);
    }
    values.reverse();
    php_trim(&values.join(" ")).to_string()
}

/// A `typo3-site` array (of `parse_str()`) as PHP array.
pub fn site_array_to_php(array: &typo3_site::Array) -> Array {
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

fn site_value_to_php(value: &typo3_site::Value) -> Value {
    match value {
        typo3_site::Value::Null => Value::Null,
        typo3_site::Value::Bool(b) => Value::Bool(*b),
        typo3_site::Value::Int(i) => Value::Int(*i),
        typo3_site::Value::Float(f) => Value::Float(*f),
        typo3_site::Value::String(s) => Value::from(s.as_str()),
        typo3_site::Value::Array(a) | typo3_site::Value::Object(a) => {
            Value::Array(site_array_to_php(a))
        }
    }
}

/// A PHP array as `typo3-site` array.
pub fn php_to_site_array(array: &Array) -> typo3_site::Array {
    let mut result = typo3_site::Array::new();
    for (key, value) in array.iter() {
        let key = match key {
            Key::Int(i) => typo3_site::value::Key::Int(*i),
            Key::String(s) => typo3_site::value::Key::from(String::from_utf8_lossy(s).as_ref()),
        };
        result.insert(key, php_to_site_value(value));
    }
    result
}

fn php_to_site_value(value: &Value) -> typo3_site::Value {
    match value {
        Value::Null | Value::Object(_) => typo3_site::Value::Null,
        Value::Bool(b) => typo3_site::Value::Bool(*b),
        Value::Int(i) => typo3_site::Value::Int(*i),
        Value::Float(f) => typo3_site::Value::Float(*f),
        Value::String(s) => typo3_site::Value::String(String::from_utf8_lossy(s).into_owned()),
        Value::Array(array) => typo3_site::Value::Array(php_to_site_array(array)),
    }
}

fn int(record: &Record, field: &str) -> i64 {
    record.get(field).map_or(0, Field::as_int)
}

/// The routing environment of an instance, owned.
pub struct RoutingEnvironment {
    pub connection: Rc<Connection>,
    pub tca: Rc<Tca>,
    pub sites: Rc<Sites>,
    /// The `Context` of the request (date, visibility, frontend user groups, language).
    pub context: Context,
    pub globals: Globals,
    pub configuration: typo3_routing::Configuration,
}

/// The page links of typolink (`LinkFactory::create()` with a page parameter) generated with
/// `PageRouter`. Shortcuts to other targets, pages of type "Link", mount points, `addQueryString`,
/// link handlers other than pages and the typolink HTML are not covered.
pub struct RoutingLinkFactory {
    environment: RoutingEnvironment,
}

fn unsupported(what: &str) -> Exception {
    crate::unsupported(format!("typolink: {what}"))
}

fn page_error(error: typo3_page::Error) -> Exception {
    Exception::new("RuntimeException", error.message, error.code as i64)
}

fn routing_error(error: typo3_routing::Error) -> Exception {
    if error.class == typo3_routing::UNSUPPORTED {
        return unsupported(&error.message);
    }
    Exception::new(error.class, error.message, error.code)
}

/// The page uid, page type and fragment of a typolink URL.
fn page_target(url: &str) -> Option<(String, String, String)> {
    let (url, fragment) = match url.split_once('#') {
        Some((url, fragment)) => (url, fragment.to_string()),
        None => (url, String::new()),
    };
    if let Some(query) = url.strip_prefix("t3://page?") {
        let parameters = typo3_routing::php::parse_str(query);
        let uid = parameters
            .get("uid")
            .map(typo3_site::Value::to_php_string)?;
        let page_type = parameters
            .get("type")
            .map(typo3_site::Value::to_php_string)
            .unwrap_or_default();
        return Some((uid, page_type, fragment));
    }
    let (uid, page_type) = match url.split_once(',') {
        Some((uid, page_type)) => (uid, page_type),
        None => (url, ""),
    };
    let numeric = !uid.is_empty() && uid.bytes().all(|c| c.is_ascii_digit());
    (numeric || uid == "current").then(|| (uid.to_string(), page_type.to_string(), fragment))
}

impl RoutingLinkFactory {
    pub fn new(environment: RoutingEnvironment) -> Self {
        Self { environment }
    }

    fn environment(&self) -> typo3_routing::Environment<'_> {
        typo3_routing::Environment {
            connection: &self.environment.connection,
            tca: &self.environment.tca,
            sites: &self.environment.sites,
            context: &self.environment.context,
            globals: self.environment.globals,
            configuration: &self.environment.configuration,
            limit_to_pages: None,
        }
    }

    /// `PageDoktypeRegistry::isPageTypeViewable()`.
    fn is_viewable(&self, doktype: i64) -> bool {
        self.environment
            .tca
            .types("pages")
            .and_then(|types| types.get(&doktype.to_string()))
            .and_then(|configuration| configuration.get("isViewable"))
            .filter(|viewable| !viewable.is_null())
            .is_none_or(typo3_core::tca::php_bool)
    }

    fn repository(&self, language: LanguageAspect) -> PageRepository<'_> {
        let mut context = self.environment.context.clone();
        context.language = language;
        PageRepository::new(
            &self.environment.connection,
            &self.environment.tca,
            context,
            self.environment.globals,
        )
    }

    fn page_link(
        &self,
        uid: &str,
        page_type: &str,
        fragment: &str,
        configuration: &Array,
        request: &Request,
    ) -> Result<Option<LinkResult>> {
        let get = |name: &str| {
            configuration
                .get(&Key::from(name))
                .cloned()
                .unwrap_or(Value::Null)
        };
        for name in ["linkAccessRestrictedPages.", "page", "parameter."] {
            if get(name).to_bool() {
                return Err(unsupported(&format!("the configuration \"{name}\"")));
            }
        }
        let config = request
            .typoscript
            .as_ref()
            .map(|t| t.config.clone())
            .unwrap_or_default();
        let config_value =
            |name: &str| config.get(&Key::from(name)).cloned().unwrap_or(Value::Null);
        if config_value("linkVars").to_bool() {
            return Err(unsupported("config.linkVars"));
        }
        let page_id = if php_empty(uid) || uid == "current" {
            match request.page_id {
                Some(id) => id,
                None => match &request.site {
                    Some(site) => site.root_page_id,
                    None => return Err(unsupported("\"current\" without site")),
                },
            }
        } else {
            uid.parse::<i64>().unwrap_or(0)
        };
        let disable_group_access_check = if configuration
            .get(&Key::from("linkAccessRestrictedPages"))
            .is_some()
        {
            get("linkAccessRestrictedPages").to_bool()
        } else {
            config_value("typolinkLinkAccessRestrictedPages").to_bool()
        };
        if disable_group_access_check && config_value("typolinkLinkAccessRestrictedPages").to_bool()
        {
            return Err(unsupported("the redirect of access restricted pages"));
        }
        let mut language = match get("language") {
            Value::Null => None,
            value => Some(value_to_string(&value)?),
        };
        // resolvePage(): the page in the default language, a translation linked through its
        // default-language page in the translation's language.
        let pages = self.repository(LanguageAspect::new(0));
        let mut page = pages
            .get_page(page_id, disable_group_access_check)
            .map_err(page_error)?;
        if page.is_empty() {
            return Ok(None);
        }
        if let Some(id) = language.as_deref().filter(|l| *l != "current") {
            let id = id.parse::<i64>().unwrap_or(0);
            page = pages
                .get_language_overlay("pages", page, Some(&LanguageAspect::new(id)))
                .map_err(page_error)?
                .unwrap_or_default();
        }
        let page_language = int(&page, "sys_language_uid");
        if page_language != 0 && int(&page, "l10n_parent") != 0 {
            let parent = pages
                .get_page(int(&page, "l10n_parent"), disable_group_access_check)
                .map_err(page_error)?;
            if !parent.is_empty() {
                page = parent;
                language = Some(page_language.to_string());
            }
        }
        match int(&page, "doktype") {
            3 | 4 | 7 => {
                return Err(unsupported(
                    "links to pages of type link, shortcut or mount point",
                ));
            }
            doktype if !self.is_viewable(doktype) => return Ok(None),
            _ => {}
        }
        // calculateQueryParameters()
        let additional = format!(
            "{}{}",
            query_arguments(&get("addQueryString"), &get("addQueryString."), request)?,
            php_trim(&value_to_string(&get("additionalParams"))?)
        );
        let additional = if additional == "&" || !additional.starts_with('&') {
            String::new()
        } else {
            additional
        };
        let mut parameters = site_array_to_php(&typo3_routing::php::parse_str(&additional));
        if let Value::Array(query) = get("queryParameters")
            && !query.is_empty()
        {
            parameters = typo3_php::standard::array_replace_recursive(&parameters, &query);
        }
        parameters.remove(&Key::from("id"));
        if !php_empty(page_type) {
            parameters.insert("type", page_type);
        }
        if get("no_cache").to_bool() {
            parameters.insert("no_cache", 1);
        }
        for name in ["_language", "L"] {
            if parameters.remove(&Key::from(name)).is_some() {
                return Err(unsupported("language arguments in links"));
            }
        }
        let section = php_trim(&value_to_string(&get("section"))?).to_string();
        let section = if php_empty(&section) {
            fragment.to_string()
        } else {
            section
        };
        let fragment = if !php_empty(&section) && section.bytes().all(|c| c.is_ascii_digit()) {
            format!("c{section}")
        } else {
            section
        };
        let environment = self.environment();
        let Ok(site) = environment
            .find_site_by_page_id(int(&page, "uid"), "")
            .map_err(routing_error)?
        else {
            return Ok(None);
        };
        let current_site = request.site.as_deref();
        let current_language = request
            .language
            .clone()
            .or_else(|| current_site.and_then(Site::default_language).cloned());
        let target_language = match language.as_deref() {
            None | Some("current") => target_language(site, current_language.as_ref()),
            Some(id) => match site.language_by_id(id.parse::<i64>().unwrap_or(0)) {
                Ok(language) => language.clone(),
                Err(_) => return Ok(None),
            },
        };
        let aspect = typo3_routing::language_aspect(&target_language);
        let localized = self.repository(aspect.clone());
        if target_language.language_id > 0 {
            page = localized
                .get_language_overlay("pages", page.clone(), None)
                .map_err(page_error)?
                .unwrap_or_default();
            if matches!(int(&page, "doktype"), 3 | 4 | 7) {
                return Err(unsupported(
                    "translated pages of type link, shortcut or mount point",
                ));
            }
        }
        if !localized.is_page_suitable_for_language(&page, &aspect) {
            let hidden_in_default = int(&page, "l18n_cfg") & 1 != 0;
            let hide_untranslated = self
                .environment
                .globals
                .hide_pages_if_not_translated_by_default
                ^ (int(&page, "l18n_cfg") & 2 != 0);
            if (target_language.language_id == 0 && hidden_in_default)
                || (target_language.language_id > 0
                    && !page.contains_key("_LOCALIZED_UID")
                    && (hide_untranslated || target_language.fallback_type == "strict"))
            {
                return Ok(None);
            }
        }
        // generateUrlForPageWithSiteConfiguration()
        let mut absolute = if config_value("forceAbsoluteUrls").to_bool() {
            true
        } else {
            get("forceAbsoluteUrl").to_bool()
        };
        if current_site.is_none_or(|current| current.root_page_id != site.root_page_id)
            || current_language
                .as_ref()
                .is_none_or(|current| current.base.host != target_language.base.host)
        {
            absolute = true;
        }
        let target_page_id = if int(&page, "l10n_parent") > 0 {
            int(&page, "l10n_parent")
        } else {
            int(&page, "uid")
        };
        let same_language = current_language
            .as_ref()
            .is_some_and(|current| current.language_id == target_language.language_id);
        let url = if !php_empty(&fragment)
            && !absolute
            && same_language
            && Some(target_page_id) == request.page_id
            && parameters.is_empty()
            && request.page_arguments.is_empty()
            && !config_value("baseURL").to_bool()
        {
            format!("#{fragment}")
        } else {
            let router = PageRouter::new(environment, site, self.environment.context.clone())
                .map_err(routing_error)?;
            let uri = router
                .generate_uri(
                    &RouteTarget::Record(page.clone()),
                    &php_to_site_array(&parameters),
                    Some(&target_language),
                    &fragment,
                    if absolute {
                        UriType::AbsoluteUrl
                    } else {
                        UriType::AbsolutePath
                    },
                )
                .map_err(routing_error)?;
            let mut uri = uri;
            if absolute && !uri.host.is_empty() {
                let scheme = match configuration.get(&Key::from("forceAbsoluteUrl.")) {
                    Some(Value::Array(options)) => options
                        .get(&Key::from("scheme"))
                        .filter(|scheme| scheme.to_bool())
                        .map(value_to_string)
                        .transpose()?,
                    _ => None,
                };
                uri.scheme = scheme.unwrap_or_else(|| {
                    if uri.scheme.is_empty() {
                        "https".into()
                    } else {
                        uri.scheme.clone()
                    }
                });
            }
            uri.to_string()
        };
        Ok(Some(LinkResult {
            url: url.clone(),
            link_text: String::new(),
            attributes: vec![("href".into(), url)],
        }))
    }
}

/// `PageLinkBuilder::getQueryArguments()`: the arguments of the current page, "untrusted"
/// with the query arguments, as query string with leading "&".
fn query_arguments(
    information: &Value,
    configuration: &Value,
    request: &Request,
) -> Result<String> {
    if !information.to_bool() || matches!(information, Value::String(s) if s == b"false") {
        return Ok(String::new());
    }
    if request.page_id.is_none() {
        return Ok(String::new());
    }
    let mut current = request.page_arguments.clone();
    if matches!(information, Value::String(s) if s == b"untrusted") {
        current = typo3_php::standard::array_replace_recursive(&request.query_params, &current);
    }
    let exclude = match configuration {
        Value::Array(options) => options
            .get(&Key::from("exclude"))
            .cloned()
            .unwrap_or(Value::Null),
        _ => Value::Null,
    };
    if exclude.to_bool() {
        let items: Vec<String> = crate::php::trim_explode(",", &value_to_string(&exclude)?, false)
            .iter()
            .map(|item| urlencode(item))
            .collect();
        let excluded = site_array_to_php(&typo3_routing::php::parse_str(&items.join("&")));
        current = crate::php::array_diff_key_recursive(&current, &excluded);
    }
    let query = typo3_routing::php::http_build_query(&php_to_site_array(&current));
    Ok(if query.is_empty() {
        query
    } else {
        format!("&{query}")
    })
}

/// `urlencode()`.
fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for byte in s.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => out.push(byte as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// `getSiteLanguageOfTargetPage($site, 'current')`.
fn target_language(site: &Site, current: Option<&SiteLanguage>) -> SiteLanguage {
    let id = current.map_or(0, |language| language.language_id);
    if let Ok(language) = site.language_by_id(id) {
        return language.clone();
    }
    for fallback in current
        .map(|l| l.fallback_language_ids.clone())
        .unwrap_or_default()
    {
        if let Ok(language) = site.language_by_id(fallback) {
            return language.clone();
        }
    }
    site.default_language()
        .cloned()
        .expect("sites have a default language")
}

impl LinkFactory for RoutingLinkFactory {
    fn create(
        &self,
        link_text: &str,
        configuration: &Array,
        request: &Request,
    ) -> Result<Option<LinkResult>> {
        let parameter = match configuration.get(&Key::from("parameter")) {
            Some(value) => value_to_string(value)?,
            None => String::new(),
        };
        let parts = decode_typolink(&parameter);
        let url = parts.get("url").cloned().unwrap_or_default();
        if parts.iter().any(|(name, part)| {
            !matches!(name.as_str(), "url" | "target" | "class" | "title") && !part.is_empty()
        }) {
            return Err(unsupported(
                "typolink parameters with additional parameters, rel or download",
            ));
        }
        let Some((uid, page_type, fragment)) = page_target(&url) else {
            return Err(unsupported(&format!("the link \"{url}\"")));
        };
        let result = self.page_link(&uid, &page_type, &fragment, configuration, request)?;
        Ok(result.map(|mut result| {
            result.link_text = link_text.to_string();
            result
        }))
    }

    fn typo_link(
        &self,
        _content: &str,
        _configuration: &Array,
        _request: Option<&Request>,
    ) -> Result<String> {
        Err(unsupported("ContentObjectRenderer::typoLink()"))
    }

    fn create_url(&self, configuration: &Array, request: Option<&Request>) -> Result<String> {
        let Some(request) = request else {
            return Err(unsupported("createUrl() without request"));
        };
        Ok(self
            .create("", configuration, request)?
            .map(|result| result.url)
            .unwrap_or_default())
    }
}
