//! typolink: `ContentObjectRenderer::typoLink()`, `createLink()` and `createUrl()`,
//! `LinkFactory`, `LinkResult`, `TypoLinkCodecService` and the link builders of
//! `typo3/sysext/frontend/Classes/Typolink`.

pub(crate) mod link_vars;
pub(crate) mod page;
mod record;

use indexmap::IndexMap;
use typo3_php::{Array as PhpArray, Key, Value as PhpValue};
use typo3_typoscript::{ArrayValue, TypoScriptArray};

use crate::php::html::htmlspecialchars;
use crate::renderer::{ContentObjectRenderer, conf_array, conf_string, conf_truthy, conf_value};
use crate::{Error, Value, utility};

/// `UnableToLinkException`, or another error.
#[derive(Debug)]
pub(crate) enum LinkError {
    Unable {
        message: String,
        code: u64,
        link_text: String,
    },
    Error(Error),
}

impl From<Error> for LinkError {
    fn from(error: Error) -> Self {
        LinkError::Error(error)
    }
}

pub(crate) fn unable(message: impl Into<String>, code: u64, link_text: &str) -> LinkError {
    LinkError::Unable {
        message: message.into(),
        code,
        link_text: link_text.to_string(),
    }
}

/// `LinkResult`.
#[derive(Debug, Clone, Default)]
pub struct LinkResult {
    pub kind: String,
    pub url: String,
    pub target: String,
    pub additional_attributes: IndexMap<String, String>,
    pub link_text: Option<String>,
    pub configuration: TypoScriptArray,
}

impl LinkResult {
    pub(crate) fn new(kind: &str, url: &str) -> Self {
        Self {
            kind: kind.to_string(),
            url: url.to_string(),
            ..Self::default()
        }
    }

    pub(crate) fn with_target(mut self, target: &str) -> Self {
        self.target = target.to_string();
        self
    }

    pub(crate) fn with_link_text(mut self, text: &str) -> Self {
        self.link_text = Some(text.to_string());
        self
    }

    pub(crate) fn with_configuration(mut self, configuration: &TypoScriptArray) -> Self {
        self.configuration = configuration.clone();
        self
    }

    /// `withAttributes()`.
    pub(crate) fn with_attributes(mut self, attributes: &IndexMap<String, String>) -> Self {
        for (name, value) in attributes {
            match name.as_str() {
                "href" => self.url = value.clone(),
                "target" => self.target = value.clone(),
                _ => {}
            }
            self.additional_attributes
                .insert(name.clone(), value.clone());
        }
        self
    }

    /// `withAttribute()`.
    pub(crate) fn with_attribute(mut self, name: &str, value: Option<&str>) -> Self {
        match name {
            "href" => self.url = value.unwrap_or("").to_string(),
            "target" => self.target = value.unwrap_or("").to_string(),
            _ => match value {
                Some(value) => {
                    self.additional_attributes
                        .insert(name.to_string(), value.to_string());
                }
                None => {
                    self.additional_attributes.shift_remove(name);
                }
            },
        }
        self
    }

    /// `getAttribute()`.
    pub(crate) fn attribute(&self, name: &str) -> Option<String> {
        match name {
            "href" => Some(self.url.clone()),
            "target" => Some(self.target.clone()),
            _ => self.additional_attributes.get(name).cloned(),
        }
    }

    /// `getAttributes()`: href and target first.
    pub fn attributes(&self) -> Vec<(String, String)> {
        let mut attributes: IndexMap<String, String> = IndexMap::new();
        if !self.url.is_empty() && self.url != "0" {
            attributes.insert("href".into(), self.url.clone());
        }
        if !self.target.is_empty() && self.target != "0" {
            attributes.insert("target".into(), self.target.clone());
        }
        for (name, value) in &self.additional_attributes {
            attributes.insert(name.clone(), value.clone());
        }
        attributes.into_iter().collect()
    }

    /// `getJson()`, which the string cast of `adapt($result, STRING_CAST_JSON)` gives.
    pub fn json(&self) -> String {
        let string = |value: &str| {
            if php_empty(value) {
                PhpValue::Null
            } else {
                PhpValue::from(value)
            }
        };
        let attribute = |name: &str| string(&self.attribute(name).unwrap_or_default());
        let additional: PhpArray = self
            .attributes()
            .iter()
            .filter(|(name, _)| !matches!(name.as_str(), "href" | "target" | "class" | "title"))
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        let mut result = PhpArray::new();
        result.insert("href", string(&self.url));
        result.insert("target", string(&self.target));
        result.insert("class", attribute("class"));
        result.insert("title", attribute("title"));
        result.insert("linkText", string(self.link_text.as_deref().unwrap_or("")));
        result.insert("additionalAttributes", additional);
        let json = typo3_php::format::json_encode(&PhpValue::Array(result), 0);
        String::from_utf8_lossy(&json.unwrap_or_default()).into_owned()
    }

    /// `getHtml()`.
    pub fn html(&self) -> String {
        let mut safe: IndexMap<String, String> = IndexMap::new();
        for (name, value) in self.attributes() {
            let name = name.to_ascii_lowercase();
            if !safe.contains_key(&name) {
                safe.insert(name, htmlspecialchars(&value, true, true));
            }
        }
        let attributes: Vec<String> = safe
            .iter()
            .map(|(name, value)| format!("{name}=\"{value}\""))
            .collect();
        format!(
            "<a {}>{}</a>",
            attributes.join(" "),
            self.link_text.as_deref().unwrap_or("")
        )
    }
}

/// `TypoLinkCodecService::decode()`.
pub(crate) fn decode(typolink: &str) -> IndexMap<String, String> {
    let typolink = typo3_core::php::trim(typolink);
    let parts: Vec<String> = if typolink.is_empty() {
        Vec::new()
    } else {
        typo3_condition::utility::str_getcsv(typolink.as_bytes(), b' ', b'"', b'\\')
            .into_iter()
            .map(|part| {
                String::from_utf8_lossy(&part.unwrap_or_default())
                    .replace("\\\\", "\\")
                    .replace("\\\"", "\"")
            })
            .collect()
    };
    let part = |index: usize, dash: bool| -> Option<String> {
        parts
            .get(index)
            .filter(|p| !dash || p.as_str() != "-")
            .map(|p| typo3_core::php::trim(p).to_string())
    };
    let mut result = IndexMap::new();
    result.insert("url".to_string(), part(0, false).unwrap_or_default());
    for (index, name) in ["target", "class", "title", "additionalParams"]
        .iter()
        .enumerate()
    {
        result.insert(
            (*name).to_string(),
            part(index + 1, true).unwrap_or_default(),
        );
    }
    if let Some(rel) = part(5, true) {
        result.insert("rel".to_string(), rel);
    }
    if let Some(download) = part(6, true) {
        result.insert("download".to_string(), download);
    }
    result
}

/// `TypoLinkCodecService::encode()`.
pub(crate) fn encode(parts: &IndexMap<String, String>) -> String {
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
            value = "-".to_string();
        }
        if !value.is_empty() {
            set = true;
        }
        values.push(value);
    }
    values.reverse();
    typo3_core::php::trim(&values.join(" ")).to_string()
}

impl ContentObjectRenderer<'_> {
    /// `typoLink()`.
    pub fn typo_link(&mut self, link_text: &str, conf: &TypoScriptArray) -> Result<String, Error> {
        let mut result = match self.create_link(link_text, conf) {
            Ok(result) => result,
            Err(LinkError::Unable { link_text, .. }) => return Ok(link_text),
            Err(LinkError::Error(error)) => return Err(error),
        };
        match conf.get("returnLast") {
            Some(ArrayValue::Value(last)) if last == "url" => return Ok(result.url),
            Some(ArrayValue::Value(last)) if last == "target" => return Ok(result.target),
            Some(ArrayValue::Value(last)) if last == "result" => return Ok(result.json()),
            _ => {}
        }
        let wrap = self
            .std_wrap_value("wrap", conf, Value::from(""))?
            .to_php_string();
        if conf_truthy(conf, "ATagBeforeWrap") {
            let text = self
                .wrap(
                    Value::from(result.link_text.clone().unwrap_or_default()),
                    &Value::from(wrap.as_str()),
                    "|",
                )?
                .to_php_string();
            result.link_text = Some(text);
            return Ok(result.html());
        }
        Ok(self
            .wrap(Value::from(result.html()), &Value::from(wrap.as_str()), "|")?
            .to_php_string())
    }

    /// `createUrl()`.
    pub fn create_url(&mut self, conf: &TypoScriptArray) -> Result<String, Error> {
        match self.create_link("", conf) {
            Ok(result) => Ok(result.url),
            Err(LinkError::Unable { .. }) => Ok(String::new()),
            Err(LinkError::Error(error)) => Err(error),
        }
    }

    /// `LinkFactory::create()`, `None` for an `UnableToLinkException`.
    pub fn create_link_result(
        &mut self,
        link_text: &str,
        conf: &TypoScriptArray,
    ) -> Result<Option<LinkResult>, Error> {
        match self.create_link(link_text, conf) {
            Ok(result) => Ok(Some(result)),
            Err(LinkError::Unable { .. }) => Ok(None),
            Err(LinkError::Error(error)) => Err(error),
        }
    }

    /// `createLink()` with `LinkFactory::create()`.
    pub(crate) fn create_link(
        &mut self,
        link_text: &str,
        conf: &TypoScriptArray,
    ) -> Result<LinkResult, LinkError> {
        let query_parameters = self.link_query_parameters.take();
        let mut conf = conf.clone();
        let parameter = if let Some(properties) = conf.get("parameter.").cloned() {
            let mut parts = decode(&conf_string(&conf, "parameter"));
            let properties = match properties {
                ArrayValue::Array(properties) => Some(properties),
                ArrayValue::Value(_) => None,
            };
            let modified = self
                .std_wrap_internal(
                    parts.get("url").cloned().unwrap_or_default(),
                    properties.as_ref(),
                )?
                .unwrap_or_default();
            for (key, value) in decode(&modified) {
                if !typo3_core::php::trim(&value).is_empty() {
                    parts.insert(key, value);
                }
            }
            encode(&parts)
        } else {
            typo3_core::php::trim(&conf_string(&conf, "parameter")).to_string()
        };
        let (parameter, target, class_list, title, rel, download) =
            resolve_typolink_parameter_string(&parameter, &mut conf)?;
        let Some(details) = self.resolve_link_details(&parameter, &conf)? else {
            return Err(unable(
                format!("Could not resolve link details from {parameter}"),
                1642001442,
                link_text,
            ));
        };
        let mut result =
            self.build_link_result(link_text, details, &target, &conf, query_parameters)?;
        result = self.add_additional_anchor_tag_attributes(result, &conf)?;
        if !rel.is_empty() {
            result = result.with_attribute("rel", Some(&rel));
        }
        result = self.add_java_script_open_window_attributes(result, &conf)?;
        result = self.add_security_rel_values(result);
        let title = if php_empty(&title) {
            typo3_core::php::trim(
                &self
                    .std_wrap_value("title", &conf, Value::from(""))?
                    .to_php_string(),
            )
            .to_string()
        } else {
            title
        };
        if !php_empty(&title) {
            result = result.with_attribute("title", Some(&title));
        }
        if !php_empty(&class_list) {
            result = result.with_attribute("class", Some(&class_list));
        }
        if !download.is_empty() {
            result = result.with_attribute(
                "download",
                Some(if download == "true" { "" } else { &download }),
            );
        }
        if conf_truthy(&conf, "userFunc") {
            return Err(Error::unsupported("typolink.userFunc").into());
        }
        Ok(result)
    }

    /// `LinkFactory::resolveLinkDetails()`.
    fn resolve_link_details(
        &mut self,
        parameter: &str,
        conf: &TypoScriptArray,
    ) -> Result<Option<PhpArray>, LinkError> {
        let mut details = if parameter.is_empty() || parameter == "0" {
            let tag_params = self
                .std_wrap_value("ATagParams", conf, Value::from(""))?
                .to_php_string();
            let attributes = utility::get_tag_attributes(&tag_params, false);
            if attributes.contains_key("id") || attributes.contains_key("name") {
                let mut details = PhpArray::new();
                details.insert("type", "inpage");
                details.insert("url", "");
                Some(details)
            } else {
                None
            }
        } else {
            let services = self.services()?;
            let link_service = services.link_service();
            match link_service.resolve(parameter.as_bytes()) {
                Ok(details) => Some(details),
                Err(typo3_html::Error::Exception { class, .. })
                    if class == typo3_html::link_service::UNKNOWN_LINK_HANDLER_EXCEPTION
                        || class.ends_with("InvalidPathException") =>
                {
                    None
                }
                Err(error) => return Err(html_error(error).into()),
            }
        };
        if let Some(details) = &mut details {
            details.insert("typoLinkParameter", parameter);
        }
        Ok(details)
    }

    /// `LinkFactory::buildLinkResult()`.
    pub(crate) fn build_link_result(
        &mut self,
        link_text: &str,
        mut details: PhpArray,
        target: &str,
        conf: &TypoScriptArray,
        query_parameters: Option<typo3_site::Array>,
    ) -> Result<LinkResult, LinkError> {
        let kind = details
            .get(&Key::from("type"))
            .map(crate::bridge::php_string);
        let builder = match kind.as_deref() {
            Some(kind) => {
                crate::bridge::php_path(&self.services()?.frontend, &["typolinkBuilder", kind])
                    .map(crate::bridge::php_string)
            }
            None => None,
        };
        if let Some(builder) = builder {
            details.insert("target", target);
            let builder = builder.trim_start_matches('\\').to_string();
            let short = builder
                .strip_prefix("TYPO3\\CMS\\Frontend\\Typolink\\")
                .unwrap_or("");
            return match short {
                "PageLinkBuilder" => {
                    self.build_page_link(&details, conf, link_text, query_parameters)
                }
                "ExternalUrlLinkBuilder" => self.build_url_link(&details, conf, link_text),
                "EmailLinkBuilder" => self.build_email_link(&details, conf, link_text),
                "TelephoneLinkBuilder" => Ok(build_telephone_link(&details, conf, link_text)),
                "LegacyLinkBuilder" => self.build_legacy_link(&details, conf, link_text),
                "FileOrFolderLinkBuilder" => self.build_file_link(&details, conf, link_text),
                "DatabaseRecordLinkBuilder" => {
                    self.build_record_link(&details, conf, link_text, query_parameters)
                }
                _ => Err(Error::unsupported(format!("the typolink builder {builder}")).into()),
            };
        }
        if let Some(url) = details.get(&Key::from("url")) {
            let url = crate::bridge::php_string(url);
            return Ok(LinkResult::new(kind.as_deref().unwrap_or(""), &url)
                .with_target(target)
                .with_configuration(conf)
                .with_link_text(link_text));
        }
        Err(unable(
            format!(
                "No suitable link handler for resolving {}",
                details
                    .get(&Key::from("typoLinkParameter"))
                    .map(crate::bridge::php_string)
                    .unwrap_or_default()
            ),
            1642000232,
            link_text,
        ))
    }

    /// `LinkFactory::addAdditionalAnchorTagAttributes()`.
    fn add_additional_anchor_tag_attributes(
        &mut self,
        result: LinkResult,
        conf: &TypoScriptArray,
    ) -> Result<LinkResult, Error> {
        let local = self
            .std_wrap_value("ATagParams", conf, Value::from(""))?
            .to_php_string();
        let global = conf_string(&self.request.config, "ATagParams");
        let params = typo3_core::php::trim(&format!("{global} {local}")).to_string();
        if php_empty(&params) {
            return Ok(result);
        }
        let mut attributes = utility::get_tag_attributes(&params, true);
        attributes.shift_remove("href");
        Ok(result.with_attributes(&attributes))
    }

    /// `LinkFactory::addJavaScriptOpenWindowInformationAttributes()`.
    fn add_java_script_open_window_attributes(
        &mut self,
        result: LinkResult,
        conf: &TypoScriptArray,
    ) -> Result<LinkResult, Error> {
        let target = result.target.clone();
        if target.is_empty() || target == "0" {
            return Ok(result);
        }
        let regex =
            crate::php::preg::Regex::new("/^([0-9]+)x([0-9]+)(:(.*)|.*)$/").expect("valid pattern");
        let Ok(Some(captures)) = regex.captures(target.as_bytes()) else {
            return Ok(result);
        };
        let group = |index: usize| {
            String::from_utf8_lossy(crate::php::preg::group(target.as_bytes(), &captures, index))
                .into_owned()
        };
        let (width, height, parameters) = (group(1), group(2), group(4));
        let list = crate::php::strtolower(&format!(
            "{},{parameters}",
            conf_string(conf, "JSwindow_params")
        ));
        let mut window_target = match conf.get("target") {
            Some(_) => conf_string(conf, "target"),
            None => "FEopenLink".to_string(),
        };
        let mut features: IndexMap<String, String> = IndexMap::new();
        for item in typo3_core::php::trim_explode(",", &list, true) {
            let (name, value) = match item.split_once('=') {
                Some((name, value)) => (name, value),
                None => {
                    return Err(Error::Engine("Undefined array key 1".into()));
                }
            };
            if name == "target" {
                window_target = value.to_string();
            } else {
                features.insert(name.to_string(), format!("{name}={value}"));
            }
        }
        features.insert("width".into(), format!("width={width}"));
        features.insert("height".into(), format!("height={height}"));
        let mut attributes = IndexMap::new();
        attributes.insert("data-window-url".to_string(), result.url.clone());
        attributes.insert("data-window-target".to_string(), window_target.clone());
        attributes.insert(
            "data-window-features".to_string(),
            features.values().cloned().collect::<Vec<_>>().join(","),
        );
        let result = result
            .with_attributes(&attributes)
            .with_attribute("target", Some(&window_target));
        self.add_default_frontend_javascript()?;
        Ok(result)
    }

    /// `LinkFactory::addSecurityRelValues()`.
    fn add_security_rel_values(&self, result: LinkResult) -> LinkResult {
        let mut target = result.target.clone();
        if target.is_empty() || target == "0" {
            target = result.attribute("data-window-target").unwrap_or_default();
        }
        if matches!(target.as_str(), "" | "_self" | "_parent" | "_top")
            || self.is_internal_url(&result.url)
        {
            return result;
        }
        let mut rel: Vec<String> = match result.attribute("rel") {
            Some(rel) => typo3_core::php::trim_explode(" ", &rel, false)
                .into_iter()
                .map(str::to_string)
                .collect(),
            None => Vec::new(),
        };
        if !rel
            .iter()
            .any(|value| value == "noopener" || value == "noreferrer")
        {
            let configured = conf_string(&self.request.config, "linkSecurityRelValue");
            if self.request.config.contains_key("linkSecurityRelValue")
                && crate::php::strtolower(&configured) == "noopener"
            {
                rel.push("noopener".into());
            } else {
                rel.push("noreferrer".into());
            }
        }
        result.with_attribute("rel", Some(&rel.join(" ")))
    }

    /// `LinkFactory::isInternalUrl()`.
    fn is_internal_url(&self, url: &str) -> bool {
        let Some(parts) = typo3_php::url::parse_url(url.as_bytes()) else {
            return false;
        };
        if parts.host.is_none() {
            return true;
        }
        let host = format!("{}/", self.request.normalized_params.request_host);
        format!("{url}/")
            .to_ascii_lowercase()
            .starts_with(&host.to_ascii_lowercase())
    }

    /// `DefaultJavaScriptAssetTrait::addDefaultFrontendJavaScript()`.
    pub(crate) fn add_default_frontend_javascript(&mut self) -> Result<(), Error> {
        let remove = match self.request.config.get("removeDefaultJS") {
            Some(ArrayValue::Value(value)) => value.clone(),
            Some(ArrayValue::Array(_)) => "Array".into(),
            None => "external".into(),
        };
        if remove == "1" {
            return Ok(());
        }
        let services = self.services()?;
        let mut path = "EXT:frontend/Resources/Public/JavaScript/default_frontend.js".to_string();
        if remove == "external" {
            let file = typo3_core::path::get_file_abs_file_name(
                &services.environment,
                &services.packages,
                &path,
            );
            let source = std::fs::read_to_string(services.environment.real_path(&file))
                .map_err(|error| Error::exception(0, format!("Could not read {file}: {error}")))?;
            path =
                crate::request_handler::write_temporary_file(&services.environment, "js", &source)?;
        }
        let mut attributes = typo3_php::Array::new();
        attributes.insert("async", "async");
        services
            .page_renderer
            .borrow_mut()
            .asset_collector
            .add_java_script(
                "frontend-default",
                &path,
                &attributes,
                &typo3_php::Array::new(),
            );
        Ok(())
    }

    /// `AbstractTypolinkBuilder::forceAbsoluteUrl()`.
    pub(crate) fn force_absolute_url(&self, url: &str, conf: &TypoScriptArray) -> String {
        let force = if conf_truthy(&self.request.config, "forceAbsoluteUrls") {
            true
        } else {
            !php_empty_value(&conf_value(conf, "forceAbsoluteUrl"))
        };
        if url.is_empty() || url == "0" || !force {
            return url.to_string();
        }
        let regex = crate::php::preg::Regex::new("#^(?:([a-z]+):)?(?:(//)([^/]*))?(.*)$#")
            .expect("valid pattern");
        let Ok(Some(captures)) = regex.captures(url.as_bytes()) else {
            return url.to_string();
        };
        let group = |index: usize| {
            String::from_utf8_lossy(crate::php::preg::group(url.as_bytes(), &captures, index))
                .into_owned()
        };
        let (mut scheme, mut host, mut path) = (group(1), group(3), group(4));
        let mut modified = false;
        let params = &self.request.normalized_params;
        if host.is_empty() || host == "0" {
            scheme = if params.is_https { "https" } else { "http" }.to_string();
            host = params.http_host.clone();
            if self.url_prefix().is_empty() {
                path = path.trim_start_matches('/').to_string();
                if params.site_path.starts_with('/') {
                    path = format!("/{path}");
                }
                path = format!("{}{path}", params.site_path.trim_end_matches('/'));
            }
            modified = true;
        }
        let forced = conf_array(conf, "forceAbsoluteUrl.")
            .map(|options| conf_string(options, "scheme"))
            .unwrap_or_default();
        if !php_empty(&forced) && scheme != forced {
            scheme = forced;
            modified = true;
        }
        if !path.is_empty() {
            path = format!("/{}", path.trim_start_matches('/'));
            modified = true;
        }
        if !modified {
            return url.to_string();
        }
        let delimiter = if scheme.is_empty() { "//" } else { "://" };
        format!("{scheme}{delimiter}{host}{path}")
    }

    /// `FrontendUrlPrefix::getUrlPrefix()`.
    pub(crate) fn url_prefix(&self) -> String {
        if conf_truthy(&self.request.config, "forceAbsoluteUrls") {
            return self.request.normalized_params.site_url.clone();
        }
        let prefix =
            typo3_core::php::trim(&conf_string(&self.request.config, "absRefPrefix")).to_string();
        if prefix == "auto" {
            self.request.normalized_params.site_path.clone()
        } else {
            prefix
        }
    }

    /// `AbstractTypolinkBuilder::resolveTargetAttribute()`.
    pub(crate) fn resolve_target_attribute(
        &mut self,
        conf: &TypoScriptArray,
        name: &str,
    ) -> Result<String, Error> {
        let mut target = String::new();
        if conf.contains_key(name) && !conf_string(conf, name).is_empty() {
            target = conf_string(conf, name);
        } else if !conf_truthy(conf, "directImageLink") {
            let config = &self.request.config;
            target = match name {
                "extTarget" | "fileTarget" => conf_string(config, name),
                "target" => conf_string(config, "intTarget"),
                _ => String::new(),
            };
        }
        if let Some(properties) = conf_array(conf, &format!("{name}.")).filter(|p| !p.is_empty()) {
            target = self
                .std_wrap_internal(target, Some(properties))?
                .unwrap_or_default();
        }
        Ok(target)
    }

    /// `ExternalUrlLinkBuilder::buildLink()`.
    fn build_url_link(
        &mut self,
        details: &PhpArray,
        conf: &TypoScriptArray,
        link_text: &str,
    ) -> Result<LinkResult, LinkError> {
        let url = detail(details, "url");
        let target = detail(details, "target");
        let url = self.force_absolute_url(&url, conf);
        let fallback = if url.starts_with('/') && !url.starts_with("//") {
            "target"
        } else {
            "extTarget"
        };
        let link_text = fallback_link_text(link_text, &url);
        let target = if php_empty(&target) {
            self.resolve_target_attribute(conf, fallback)?
        } else {
            target
        };
        Ok(LinkResult::new("url", &url)
            .with_configuration(conf)
            .with_target(&target)
            .with_link_text(&link_text))
    }

    /// `EmailLinkBuilder::buildLink()` with `processEmailLink()`.
    fn build_email_link(
        &mut self,
        details: &PhpArray,
        conf: &TypoScriptArray,
        link_text: &str,
    ) -> Result<LinkResult, LinkError> {
        let address = detail(details, "email");
        let mut link_text = if php_empty(link_text) {
            htmlspecialchars(&address, true, true)
        } else {
            link_text.to_string()
        };
        let services = self.services()?;
        let link_service = services.link_service();
        let mut url =
            String::from_utf8_lossy(&link_service.as_string(details).map_err(html_error)?)
                .into_owned();
        let config = self.request.config.clone();
        let mut attributes = IndexMap::new();
        let spam_protect =
            crate::php::string_to_int(&conf_string(&config, "spamProtectEmailAddresses"))
                .clamp(-10, 10);
        if spam_protect != 0 {
            url = encrypt_email(&url, spam_protect);
            attributes.insert("data-mailto-token".to_string(), url.clone());
            attributes.insert("data-mailto-vector".to_string(), spam_protect.to_string());
            url = "#".to_string();
            self.add_default_frontend_javascript()?;
            let mut at = "(at)".to_string();
            let configured =
                typo3_core::php::trim(&conf_string(&config, "spamProtectEmailAddresses_atSubst"))
                    .to_string();
            if !configured.is_empty() {
                at = configured;
            }
            let mut protected = htmlspecialchars(&address, true, true).replace('@', &at);
            if conf_truthy(&config, "spamProtectEmailAddresses_lastDotSubst") {
                let mut dot = typo3_core::php::trim(&conf_string(
                    &config,
                    "spamProtectEmailAddresses_lastDotSubst",
                ))
                .to_string();
                if php_empty(&dot) {
                    dot = "(dot)".into();
                }
                if let Some(position) = protected.rfind('.') {
                    let rest = &protected[position + 1..];
                    if !rest.is_empty() && !rest.contains('.') {
                        protected = format!("{}{dot}{rest}", &protected[..position]);
                    }
                }
            }
            link_text = crate::php::str_ireplace(
                &htmlspecialchars(&address, true, true),
                &protected,
                &link_text,
            );
        }
        Ok(LinkResult::new("email", &url)
            .with_target(&detail(details, "target"))
            .with_configuration(conf)
            .with_link_text(&link_text)
            .with_attributes(&attributes))
    }

    /// `LegacyLinkBuilder::buildLink()`.
    fn build_legacy_link(
        &mut self,
        details: &PhpArray,
        conf: &TypoScriptArray,
        link_text: &str,
    ) -> Result<LinkResult, LinkError> {
        let mut target = detail(details, "target");
        let file = detail(details, "file");
        let url_detail = detail(details, "url");
        let (kind, url, link_text) = if !php_empty(&file) {
            let link_text = fallback_link_text(
                link_text,
                &String::from_utf8_lossy(&typo3_routing::php::rawurldecode(file.as_bytes())),
            );
            let prefix = self.url_prefix();
            let location = if file.starts_with('/') {
                file.clone()
            } else {
                format!("{prefix}{file}")
            };
            let url = self.force_absolute_url(&location, conf);
            if php_empty(&target) {
                target = self.resolve_target_attribute(conf, "fileTarget")?;
            }
            ("file", url, link_text)
        } else if !php_empty(&url_detail) {
            if php_empty(&target) {
                target = self.resolve_target_attribute(conf, "extTarget")?;
            }
            (
                "url",
                url_detail.clone(),
                fallback_link_text(link_text, &url_detail),
            )
        } else {
            return Err(unable(
                format!("Unknown link detected, so {link_text} was not linked."),
                1490990031,
                link_text,
            ));
        };
        Ok(LinkResult::new(kind, &url)
            .with_target(&target)
            .with_configuration(conf)
            .with_link_text(&link_text))
    }

    /// `FileOrFolderLinkBuilder::buildLink()`: needs FAL.
    fn build_file_link(
        &mut self,
        details: &PhpArray,
        conf: &TypoScriptArray,
        link_text: &str,
    ) -> Result<LinkResult, LinkError> {
        let resource = [
            details.get(&Key::from("file")),
            details.get(&Key::from("folder")),
        ]
        .into_iter()
        .flatten()
        .find(|value| value.to_bool())
        .cloned();
        let Some(PhpValue::Array(resource)) = resource else {
            return Err(unable(
                format!(
                    "File \"{}\" did not exist, so \"{link_text}\" was not linked.",
                    detail(details, "typoLinkParameter")
                ),
                1490989449,
                link_text,
            ));
        };
        let location =
            self.link_resource_public_url(&resource, &detail(details, "typoLinkParameter"))?;
        let link_text = fallback_link_text(
            link_text,
            &String::from_utf8_lossy(&typo3_routing::php::rawurldecode(location.as_bytes())),
        );
        let mut url = location;
        let fragment = detail(details, "fragment");
        if !php_empty(&fragment) {
            url = format!("{url}#{fragment}");
        }
        let url = self.force_absolute_url(&url, conf);
        let mut target = detail(details, "target");
        if php_empty(&target) {
            target = self.resolve_target_attribute(conf, "fileTarget")?;
        }
        Ok(LinkResult::new(&detail(details, "type"), &url)
            .with_configuration(conf)
            .with_target(&target)
            .with_link_text(&link_text))
    }
}

/// `TelephoneLinkBuilder::buildLink()`.
fn build_telephone_link(details: &PhpArray, conf: &TypoScriptArray, link_text: &str) -> LinkResult {
    let link_text = if php_empty(link_text) {
        detail(details, "telephone")
    } else {
        link_text.to_string()
    };
    LinkResult::new(
        &detail(details, "type"),
        &detail(details, "typoLinkParameter"),
    )
    .with_configuration(conf)
    .with_link_text(&link_text)
}

/// `LinkFactory::resolveTypolinkParameterString()`: url, target, class, title, rel and
/// download; additional parameters go to the configuration.
fn resolve_typolink_parameter_string(
    parameter: &str,
    conf: &mut TypoScriptArray,
) -> Result<(String, String, String, String, String, String), LinkError> {
    let parts = decode(parameter);
    let url = parts.get("url").cloned().unwrap_or_default();
    let keyword: String = url
        .split(':')
        .next()
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_whitespace() && !c.is_control())
        .collect::<String>()
        .to_ascii_lowercase();
    if keyword == "javascript" || keyword == "data" {
        return Err(unable(
            format!("Insecure scheme for linking detected with \"{parameter}'"),
            1641986533,
            "",
        ));
    }
    let additional = parts.get("additionalParams").cloned().unwrap_or_default();
    if !additional.is_empty() {
        let existing = conf_string(conf, "additionalParams");
        let first = additional
            .chars()
            .next()
            .map(String::from)
            .unwrap_or_default();
        let value = if format!("{existing}{first}") == "&" {
            additional.clone()
        } else {
            format!("&{additional}")
        };
        conf.insert("additionalParams".into(), ArrayValue::Value(value));
    }
    let get = |name: &str| parts.get(name).cloned().unwrap_or_default();
    Ok((
        url,
        get("target"),
        get("class"),
        get("title"),
        get("rel"),
        get("download"),
    ))
}

/// `encryptEmail()`.
fn encrypt_email(string: &str, offset: i64) -> String {
    let shift = |n: i64, start: i64, end: i64| -> u8 {
        let mut n = n + offset;
        if offset > 0 && n > end {
            n = start + (n - end - 1);
        } else if offset < 0 && n < start {
            n = end - (start - n - 1);
        }
        n as u8
    };
    let mut out = Vec::new();
    for byte in string.bytes() {
        let value = i64::from(byte);
        out.push(match value {
            43..=58 => shift(value, 43, 58),
            64..=90 => shift(value, 64, 90),
            97..=122 => shift(value, 97, 122),
            _ => byte,
        });
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `encodeFallbackLinkTextIfLinkTextIsEmpty()`.
fn fallback_link_text(original: &str, fallback: &str) -> String {
    if !original.is_empty() {
        return original.to_string();
    }
    htmlspecialchars(fallback, true, true)
}

/// A value of the link details as string.
pub(crate) fn detail(details: &PhpArray, name: &str) -> String {
    details
        .get(&Key::from(name))
        .map(crate::bridge::php_string)
        .unwrap_or_default()
}

/// PHP's `empty()` of a string.
pub(crate) fn php_empty(value: &str) -> bool {
    value.is_empty() || value == "0"
}

fn php_empty_value(value: &Value) -> bool {
    !value.truthy()
}

pub(crate) fn html_error(error: typo3_html::Error) -> Error {
    match error {
        typo3_html::Error::Exception { code, message, .. } => {
            Error::exception(code.max(0) as u64, message)
        }
        typo3_html::Error::Unsupported(what) => Error::Unsupported(what),
    }
}
