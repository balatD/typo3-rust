//! `PageLinkBuilder`: links to pages, generated with `PageRouter`.

use typo3_page::{
    DOKTYPE_LINK, DOKTYPE_SHORTCUT, Field, LanguageAspect, MountPointInfo, PageRepository, Record,
};
use typo3_php::{Array as PhpArray, Key};
use typo3_routing::php::{array_replace_recursive, parse_str};
use typo3_routing::{PageRouter, RouteTarget, UriType};
use typo3_site::{Site, SiteLanguage};
use typo3_typoscript::{ArrayValue, TypoScriptArray};

use super::{LinkError, LinkResult, decode, detail, php_empty, unable};
use crate::renderer::{ContentObjectRenderer, conf_array, conf_string, conf_truthy};
use crate::services::{Services, page_error};
use crate::{Error, Value};

fn int(record: &Record, field: &str) -> i64 {
    record.get(field).map_or(0, Field::as_int)
}

fn string(record: &Record, field: &str) -> String {
    record.get(field).map(Field::as_string).unwrap_or_default()
}

fn routing_error(error: typo3_routing::Error) -> Error {
    crate::routing::error(error)
}

/// `new LanguageAspect()`.
fn default_language() -> LanguageAspect {
    LanguageAspect {
        id: 0,
        content_id: Some(0),
        ..LanguageAspect::default()
    }
}

/// `PageDoktypeRegistry::isPageTypeViewable()`.
fn is_viewable(services: &Services, doktype: i64) -> bool {
    services
        .tca
        .types("pages")
        .and_then(|types| types.get(&doktype.to_string()))
        .and_then(|configuration| configuration.get("isViewable"))
        .filter(|viewable| !viewable.is_null())
        .is_none_or(typo3_core::tca::php_bool)
}

/// `(array)$configuration['queryParameters']` of a value TypoScript sets.
pub(super) fn text_query_parameters(conf: &TypoScriptArray) -> Option<typo3_site::Array> {
    let Some(ArrayValue::Value(value)) = conf.get("queryParameters") else {
        return None;
    };
    let mut parameters = typo3_site::Array::new();
    parameters.insert(0, typo3_site::Value::from(value.as_str()));
    Some(parameters)
}

/// `resolveShortcutPage()`: shortcuts and links followed, failures logged and ignored.
fn resolve_shortcut_page(
    pages: &PageRepository<'_>,
    page: Record,
    disable_group_access_check: bool,
) -> Result<Record, Error> {
    let shortcut = match pages.resolve_shortcut_page(&page, disable_group_access_check) {
        Ok(shortcut) => shortcut,
        Err(error) if is_ignored(&error) => return Ok(page),
        Err(error) => return Err(page_error(error)),
    };
    match pages.resolve_link_page(&shortcut, disable_group_access_check) {
        Ok(linked) => Ok(linked),
        Err(error) if is_ignored(&error) => Ok(shortcut),
        Err(error) => Err(page_error(error)),
    }
}

/// The exceptions `resolveShortcutPage()` catches: `PageNotFoundException`,
/// `LinkedPageNotResolvableException`, `CircularPageReferenceChainException`,
/// `PageReferenceResolvingReachedIterationLimitException`, `ShortcutTargetPageNotFoundException`.
pub(crate) fn is_ignored(error: &typo3_page::Error) -> bool {
    matches!(
        error.code,
        1301648167 | 1301648358 | 1301648404 | 1301648328 | 1294587212 | 1761831322 | 1763640566
    )
}

/// The codes of `RootLineException` and its subclasses.
const ROOT_LINE_ERRORS: [u64; 6] = [
    1343462896, 1343464100, 1343464101, 1343464103, 1721913589, 1722118090,
];

impl ContentObjectRenderer<'_> {
    /// `PageLinkBuilder::buildLink()`; `query_parameters` is `$configuration['queryParameters']`.
    pub(super) fn build_page_link(
        &mut self,
        details: &PhpArray,
        conf: &TypoScriptArray,
        link_text: &str,
        query_parameters: Option<typo3_site::Array>,
    ) -> Result<LinkResult, LinkError> {
        let services = self.services()?;
        let mut details = details.clone();
        let mut target = detail(&details, "target");
        let mut conf = conf.clone();
        if !conf.contains_key("additionalParams") {
            conf.insert("additionalParams".into(), ArrayValue::Value(String::new()));
        }
        let query_parameters = query_parameters
            .or_else(|| text_query_parameters(&conf))
            .unwrap_or_default();
        let page_object = self.link_page.take();
        let mut treat_as_external = false;
        let mut url: Option<String> = None;
        let mut result_type = "page".to_string();
        let page_uid = detail(&details, "pageuid");
        if php_empty(&page_uid) || page_uid == "current" {
            // Backend requests have a site, but no page
            let page_id = match (self.request.page.id, &services.site) {
                (0, Some(site)) => site.root_page_id,
                (page_id, _) => page_id,
            };
            details.insert("pageuid", page_id);
        }
        let config = self.request.config.clone();
        let disable_group_access_check = if conf.contains_key("linkAccessRestrictedPages") {
            conf_truthy(&conf, "linkAccessRestrictedPages")
        } else {
            conf_truthy(&config, "typolinkLinkAccessRestrictedPages")
        };
        let mut original_page = self.resolve_page(
            &services,
            &mut details,
            &mut conf,
            disable_group_access_check,
            false,
            page_object.as_ref(),
        )?;
        let mut page = self.resolve_page(
            &services,
            &mut details,
            &mut conf,
            disable_group_access_check,
            true,
            page_object.as_ref(),
        )?;
        if page.is_empty() {
            return Err(unable(
                format!(
                    "Page id \"{}\" was not found, so \"{link_text}\" was not linked.",
                    detail(&details, "pageuid")
                ),
                1490987336,
                link_text,
            ));
        }
        let mut fragment = self.calculate_url_fragment(&conf, &details)?;
        let mut parameters =
            self.calculate_query_parameters(&mut conf, &details, &query_parameters)?;
        if let Some(mount_point) = self.calculate_mount_point_parameters(
            &services,
            &mut page,
            disable_group_access_check,
            link_text,
        )? {
            parameters.insert("MP", typo3_site::Value::String(mount_point));
        }
        let mount_point = parameters
            .get("MP")
            .map(typo3_site::Value::to_php_string)
            .unwrap_or_default();
        let page_uid = int(&page, "uid");
        let site_of_target = services.with_routing(|environment| {
            environment
                .find_site_by_page_id(page_uid, &mount_point)
                .map(|site| site.ok().cloned())
        });
        let Some(site) = site_of_target.map_err(routing_error)? else {
            return Err(unable(
                format!("Could not link to page with ID: {page_uid}"),
                1546887172,
                link_text,
            ));
        };
        let language_option = match conf.get("language") {
            Some(ArrayValue::Value(language)) => language.clone(),
            Some(ArrayValue::Array(_)) => "Array".into(),
            None => "current".into(),
        };
        let target_language =
            match self.site_language_of_target_page(&services, &site, &language_option) {
                Ok(language) => language,
                Err(LinkError::Unable { message, code, .. }) => {
                    return Err(unable(message, code, link_text));
                }
                Err(error) => return Err(error),
            };
        let aspect = typo3_routing::language_aspect(&target_language);
        let pages = services.page_repository_for_language(aspect.clone());
        if target_language.language_id > 0 {
            let translation =
                self.translation_of_shortcut_with_different_target(&original_page, &pages)?;
            let object_language = page_object
                .as_ref()
                .map(|object| int(object, "sys_language_uid"));
            let requested = page_object
                .as_ref()
                .and_then(|object| object.get("_REQUESTED_OVERLAY_LANGUAGE"))
                .map(Field::as_int);
            let object_page_id = page_object.as_ref().map(|object| {
                if int(object, "l10n_parent") > 0 {
                    int(object, "l10n_parent")
                } else {
                    int(object, "uid")
                }
            });
            page = match translation {
                Some(translation) => translation,
                None if object_page_id == Some(int(&page, "uid"))
                    && (object_language == Some(aspect.id)
                        || requested == Some(aspect.id)
                        || object_language == Some(0)) =>
                {
                    page_object.clone().unwrap_or_default()
                }
                None => pages
                    .get_language_overlay("pages", page.clone(), None)
                    .map_err(page_error)?
                    .unwrap_or_default(),
            };
            let shortcut = resolve_shortcut_page(&pages, page.clone(), disable_group_access_check)?;
            if !shortcut.is_empty() {
                page = shortcut;
            }
            if int(&original_page, "doktype") == DOKTYPE_LINK {
                original_page = pages
                    .get_language_overlay("pages", original_page.clone(), None)
                    .map_err(page_error)?
                    .unwrap_or_default();
            }
        }
        if !pages.is_page_suitable_for_language(&page, &aspect) {
            let l18n_cfg = int(&page, "l18n_cfg");
            let hidden_in_default = l18n_cfg & 1 != 0;
            let hide_if_not_translated =
                services.globals.hide_pages_if_not_translated_by_default ^ (l18n_cfg & 2 != 0);
            let parameter = details
                .get(&Key::from("typoLinkParameter"))
                .map(crate::bridge::php_string)
                .unwrap_or_else(|| "unknown".into());
            if target_language.language_id == 0 && hidden_in_default {
                return Err(unable(
                    format!(
                        "Default language of page  \"{parameter}\" is hidden, so \"{link_text}\" was not linked."
                    ),
                    1551621985,
                    link_text,
                ));
            }
            if target_language.language_id > 0
                && !page.contains_key("_LOCALIZED_UID")
                && (hide_if_not_translated || target_language.fallback_type == "strict")
            {
                return Err(unable(
                    format!(
                        "Fallback to default language of page \"{parameter}\" is disabled, so \"{link_text}\" was not linked."
                    ),
                    1551621996,
                    link_text,
                ));
            }
        }
        if int(&original_page, "doktype") == DOKTYPE_LINK {
            let parts = decode(&string(&original_page, "link"));
            let link_service = services.link_service();
            let target_parts = link_service
                .resolve(parts.get("url").cloned().unwrap_or_default().as_bytes())
                .map_err(super::html_error)?;
            if detail(&target_parts, "type") == "page" {
                treat_as_external = false;
                conf.insert(
                    "additionalParams".into(),
                    ArrayValue::Value(parts.get("additionalParams").cloned().unwrap_or_default()),
                );
                let mut typolink_details = PhpArray::new();
                for (key, value) in &parts {
                    typolink_details.insert(key.as_str(), value.as_str());
                }
                parameters = self.calculate_query_parameters(
                    &mut conf,
                    &typolink_details,
                    &query_parameters,
                )?;
                target = parts.get("target").cloned().unwrap_or_default();
                let target_fragment = target_parts.get(&Key::from("fragment"));
                fragment = match target_fragment {
                    Some(value)
                        if crate::utility::can_be_interpreted_as_integer(
                            &crate::fluid::from_php_value(value),
                        ) =>
                    {
                        format!("c{}", crate::bridge::php_string(value))
                    }
                    Some(value) => crate::bridge::php_string(value),
                    None => String::new(),
                };
                if detail(&target_parts, "pageuid") == "current" {
                    if int(&original_page, "uid") == self.request.page.id {
                        return Err(unable(
                            format!(
                                "Page \"{}\" of type \"Link\" links to itself (\"current page\"), so \"{link_text}\" was not linked.",
                                int(&original_page, "uid")
                            ),
                            1784639469,
                            link_text,
                        ));
                    }
                    conf.insert(
                        "parameter".into(),
                        ArrayValue::Value(string(&original_page, "link")),
                    );
                    conf.shift_remove("parameter.");
                    self.link_query_parameters = Some(query_parameters);
                    let result = self.create_link(link_text, &conf)?;
                    target = result.target;
                    url = Some(result.url);
                }
            } else {
                conf.insert(
                    "parameter".into(),
                    ArrayValue::Value(string(&original_page, "link")),
                );
                conf.shift_remove("parameter.");
                if !conf.contains_key("extTarget") {
                    let page_target = string(&original_page, "target");
                    let value = if original_page.contains_key("target")
                        && !typo3_core::php::trim(&page_target).is_empty()
                    {
                        page_target
                    } else {
                        target.clone()
                    };
                    conf.insert("extTarget".into(), ArrayValue::Value(value));
                }
                self.link_query_parameters = Some(query_parameters);
                let result = self.create_link(link_text, &conf)?;
                target = result.target.clone();
                if php_empty(&result.url) {
                    return Err(unable(
                        format!(
                            "Link on page \"{}\" does not have a proper target link, so \"{link_text}\" was not linked.",
                            int(&original_page, "uid")
                        ),
                        1551621999,
                        link_text,
                    ));
                }
                url = Some(result.url);
                result_type = result.kind;
                treat_as_external = true;
            }
        } else if !is_viewable(&services, int(&page, "doktype")) {
            return Err(unable(
                format!(
                    "Link to page of type {} is not possible.",
                    string(&page, "doktype")
                ),
                1742757285,
                link_text,
            ));
        }
        let url = match url {
            Some(url) => url,
            None => {
                let uri =
                    self.generate_url(&services, &page, &site, parameters, &fragment, &conf)?;
                if uri.scheme.is_empty() || uri.host.is_empty() {
                    treat_as_external = false;
                } else {
                    treat_as_external = services
                        .site
                        .as_ref()
                        .is_none_or(|current| current.root_page_id != site.root_page_id);
                }
                uri.to_string()
            }
        };
        let target = self.calculate_target_attribute(&page, &conf, treat_as_external, &target)?;
        let mut result = LinkResult::new(&result_type, &url);
        if self.should_modify_url_for_access_restricted_page(&services, &conf, &page) {
            let page_type = detail(&details, "pagetype");
            let url = self.url_for_access_restricted_page(&services, &url, &page, &page_type)?;
            result = LinkResult::new(&result_type, &url);
            let options = conf_array(&self.request.config, "typolinkLinkAccessRestrictedPages.");
            let attributes = options.map(|options| conf_string(options, "ATagParams"));
            let attributes = attributes.unwrap_or_default();
            if !attributes.is_empty() {
                let attributes = crate::utility::get_tag_attributes(&attributes, false);
                result = result.with_attributes(&attributes);
            }
        }
        self.tag_linked_page(&page)?;
        let link_text = self.parse_fallback_link_text(link_text, &string(&page, "title"))?;
        result = result
            .with_configuration(&conf)
            .with_target(&target)
            .with_link_text(&link_text);
        Ok(result)
    }

    /// `calculateUrlFragment()`.
    fn calculate_url_fragment(
        &mut self,
        conf: &TypoScriptArray,
        details: &PhpArray,
    ) -> Result<String, Error> {
        let default = detail(details, "fragment");
        let fragment = typo3_core::php::trim(
            &self
                .std_wrap_value("section", conf, Value::from(default))?
                .to_php_string(),
        )
        .to_string();
        let prefix = if !php_empty(&fragment)
            && crate::utility::can_be_interpreted_as_integer(&Value::from(fragment.as_str()))
        {
            "c"
        } else {
            ""
        };
        Ok(format!("{prefix}{fragment}"))
    }

    /// `calculateQueryParameters()`.
    fn calculate_query_parameters(
        &mut self,
        conf: &mut TypoScriptArray,
        details: &PhpArray,
        query_parameters: &typo3_site::Array,
    ) -> Result<typo3_site::Array, Error> {
        if let Some(parameters) = details.get(&Key::from("parameters")) {
            let parameters = crate::bridge::php_string(parameters);
            let existing = conf_string(conf, "additionalParams");
            conf.insert(
                "additionalParams".into(),
                ArrayValue::Value(format!("{existing}&{}", parameters.trim_start_matches('&'))),
            );
        }
        let mut query = if conf_truthy(conf, "addQueryString") {
            self.query_arguments(
                &conf_string(conf, "addQueryString"),
                conf_array(conf, "addQueryString.")
                    .cloned()
                    .unwrap_or_default(),
            )?
        } else {
            String::new()
        };
        query.push_str(typo3_core::php::trim(
            &self
                .std_wrap_value("additionalParams", conf, Value::from(""))?
                .to_php_string(),
        ));
        if query == "&" || !query.starts_with('&') {
            query = String::new();
        }
        let mut parameters = parse_str(&query);
        parameters = array_replace_recursive(&parameters, query_parameters);
        let link_vars = self.link_vars();
        if !link_vars.is_empty() {
            parameters = array_replace_recursive(&parse_str(&link_vars), &parameters);
        }
        parameters.remove("id");
        let page_type = detail(details, "pagetype");
        if !php_empty(&page_type) {
            parameters.insert("type", typo3_site::Value::from(page_type.as_str()));
        }
        let no_cache = self
            .std_wrap_value("no_cache", conf, Value::from(""))?
            .to_php_string();
        conf.insert("no_cache".into(), ArrayValue::Value(no_cache.clone()));
        if !php_empty(&no_cache) {
            parameters.insert("no_cache", typo3_site::Value::Int(1));
        }
        for name in ["_language", "L"] {
            if let Some(value) = parameters.remove(name).filter(|value| !value.is_null())
                && !conf.contains_key("language")
            {
                match value {
                    typo3_site::Value::Array(_) => {
                        return Err(Error::unsupported("an array as language argument of links"));
                    }
                    value => {
                        conf.insert("language".into(), ArrayValue::Value(value.to_php_string()));
                    }
                }
            }
        }
        Ok(parameters)
    }

    /// `calculateGlobalQueryParameters()`.
    pub(crate) fn link_vars(&self) -> String {
        let logged_in = self
            .request
            .context
            .aspects
            .get("backend.user")
            .and_then(|aspect| aspect.get("isLoggedIn"))
            .is_some_and(Value::truthy);
        super::link_vars::allowed_link_vars(
            &conf_string(&self.request.config, "linkVars"),
            &crate::bridge::site_array_from(&self.request.query_params),
            logged_in,
        )
    }

    /// `getQueryArguments()`.
    fn query_arguments(
        &mut self,
        information: &str,
        configuration: TypoScriptArray,
    ) -> Result<String, Error> {
        if php_empty(information) || information == "false" {
            return Ok(String::new());
        }
        let services = self.services()?;
        let Some(arguments) = services.page_arguments.as_ref() else {
            return Ok(String::new());
        };
        let mut current = arguments.route_arguments().clone();
        if information == "untrusted" {
            current = array_replace_recursive(arguments.query_arguments(), &current);
        }
        let exclude = conf_string(&configuration, "exclude");
        if !php_empty(&exclude) {
            let items: Vec<String> = typo3_core::php::trim_explode(",", &exclude, false)
                .into_iter()
                .map(urlencode)
                .collect();
            let excluded = parse_str(&items.join("&"));
            current = typo3_routing::php::array_diff_key_recursive(&current, &excluded);
        }
        let query = typo3_routing::php::http_build_query(&current);
        Ok(if query.is_empty() {
            query
        } else {
            format!("&{query}")
        })
    }

    /// `calculateMountPointParameters()`.
    fn calculate_mount_point_parameters(
        &mut self,
        services: &Services,
        page: &mut Record,
        disable_group_access_check: bool,
        link_text: &str,
    ) -> Result<Option<String>, LinkError> {
        let mut pairs = Vec::new();
        if !conf_truthy(&self.request.config, "MP_disableTypolinkClosestMPvalue") {
            let closest = self.closest_mount_point_value(services, int(page, "uid"))?;
            if !php_empty(&closest) {
                pairs.push(closest);
            }
        }
        let pages = services.page_repository();
        let info = pages
            .get_mount_point_info(int(page, "uid"), Some(page))
            .map_err(page_error)?;
        if let MountPointInfo::Mount(mount) = info
            && mount.overlay.is_truthy()
        {
            *page = pages
                .get_page(mount.mount_pid, disable_group_access_check)
                .map_err(page_error)?;
            if page.is_empty() {
                return Err(unable(
                    format!(
                        "Mount point \"{}\" was not available, so \"{link_text}\" was not linked.",
                        mount.mount_pid
                    ),
                    1490987337,
                    link_text,
                ));
            }
            pairs.push(mount.mp_var.clone());
        }
        if pairs.is_empty() {
            return Ok(None);
        }
        // Not for a shortcut of another site
        let shortcut = int(page, "_SHORTCUT_ORIGINAL_PAGE_UID");
        if shortcut != 0 {
            let site = services
                .with_routing(|environment| {
                    let site = environment.find_site_by_page_id(shortcut, "")?;
                    site.map(|site| site.identifier.clone())
                })
                .map_err(routing_error)?;
            let current = services.site.as_ref().map(|site| &site.identifier);
            if current != Some(&site) {
                return Ok(None);
            }
        }
        Ok(Some(crate::php::rawurlencode(&pairs.join(","))))
    }

    /// `getClosestMountPointValueForPage()`.
    fn closest_mount_point_value(
        &self,
        services: &Services,
        page_id: i64,
    ) -> Result<String, Error> {
        let mount_point = &services.page.mount_point;
        if !services.globals.enable_mount_pids
            || mount_point.is_empty()
            || services.ignores_mount_point.get()
        {
            return Ok(String::new());
        }
        if self.request.page.id == page_id {
            return Ok(mount_point.clone());
        }
        let current: Vec<&crate::Array> = self
            .request
            .page
            .local_root_line
            .values()
            .rev()
            .filter_map(|page| match page {
                Value::Array(page) => Some(page),
                _ => None,
            })
            .collect();
        if current.is_empty() {
            return Ok(String::new());
        }
        let target = typo3_page::RootlineUtility::new(
            page_id,
            "",
            &services.connection,
            &services.tca,
            services.context.clone(),
            services.globals,
        )
        .and_then(|utility| utility.get());
        let target = match target {
            Ok(target) => target,
            // RootLineException
            Err(error) if ROOT_LINE_ERRORS.contains(&error.code) => return Ok(String::new()),
            Err(error) => return Err(page_error(error)),
        };
        let value =
            |page: &crate::Array, field: &str| page.get(field).cloned().unwrap_or(Value::Null);
        let mut pairs = Vec::new();
        let mut is_inside = false;
        for page in &target {
            for (index, ancestor) in current.iter().enumerate() {
                if value(ancestor, "_MOUNT_OL").truthy()
                    && value(ancestor, "uid").to_int() == int(page, "uid")
                {
                    is_inside = true;
                }
                let pair = value(ancestor, "_MP_PARAM");
                if is_inside && pair.truthy() {
                    pairs.insert(0, pair.to_php_string());
                }
                // Not at the root of the site, which other branches share
                if value(ancestor, "pid").to_int() == int(page, "pid") && index + 1 != current.len()
                {
                    is_inside = true;
                }
            }
            if is_inside {
                break;
            }
        }
        Ok(pairs.join(","))
    }

    /// `calculateTargetAttribute()`.
    fn calculate_target_attribute(
        &mut self,
        page: &Record,
        conf: &TypoScriptArray,
        treat_as_external: bool,
        target: &str,
    ) -> Result<String, Error> {
        if treat_as_external {
            if !php_empty(target) {
                return Ok(target.to_string());
            }
            return self.resolve_target_attribute(conf, "extTarget");
        }
        let page_target = string(page, "target");
        let target =
            if page.contains_key("target") && !typo3_core::php::trim(&page_target).is_empty() {
                page_target
            } else {
                target.to_string()
            };
        if php_empty(&target) {
            return self.resolve_target_attribute(conf, "target");
        }
        Ok(target)
    }

    /// `shouldModifyUrlForAccessRestrictedPage()`.
    fn should_modify_url_for_access_restricted_page(
        &self,
        services: &Services,
        conf: &TypoScriptArray,
        page: &Record,
    ) -> bool {
        let configured = conf_string(&self.request.config, "typolinkLinkAccessRestrictedPages");
        if conf_truthy(conf, "linkAccessRestrictedPages")
            || php_empty(&configured)
            || configured == "NONE"
        {
            return false;
        }
        let Some(field) = services.tca.user_group_field("pages") else {
            return false;
        };
        let groups = string(page, &field);
        if php_empty(&groups) {
            return false;
        }
        let groups: Vec<&str> = groups.split(',').collect();
        !services
            .context
            .frontend_user
            .group_ids
            .iter()
            .any(|id| groups.contains(&id.to_string().as_str()))
    }

    /// `modifyUrlForAccessRestrictedPage()`: the page of the configuration instead of the restricted one. If
    /// that is a shortcut to a restricted page, the original asks for it forever; here the link stays.
    fn url_for_access_restricted_page(
        &mut self,
        services: &Services,
        url: &str,
        page: &Record,
        page_type: &str,
    ) -> Result<String, Error> {
        if services.links_to_login.get() {
            self.report(
                "config.typolinkLinkAccessRestrictedPages leads to a page with access restrictions"
                    .into(),
            );
            return Ok(url.to_string());
        }
        let config = &self.request.config;
        let login_page = conf_string(config, "typolinkLinkAccessRestrictedPages");
        let parameters = conf_string(config, "typolinkLinkAccessRestrictedPages_addParams")
            .replace("###RETURN_URL###", &crate::php::rawurlencode(url))
            .replace("###PAGE_ID###", &string(page, "uid"));
        let login_page = services
            .page_repository()
            .get_page(crate::php::string_to_int(&login_page), false)
            .map_err(page_error)?;
        let mut parameter = string(&login_page, "uid");
        if !php_empty(page_type) {
            parameter = format!("{parameter},{page_type}");
        }
        let link = [("parameter", parameter), ("additionalParams", parameters)];
        let link = link
            .into_iter()
            .map(|(name, value)| (name.to_string(), ArrayValue::Value(value)))
            .collect();
        services.links_to_login.set(true);
        let url = self.create_url(&link);
        services.links_to_login.set(false);
        url
    }

    /// `resolvePage()`; `page_object` is the page record `$conf['page']` of menus.
    fn resolve_page(
        &mut self,
        services: &Services,
        details: &mut PhpArray,
        conf: &mut TypoScriptArray,
        disable_group_access_check: bool,
        follow_links: bool,
        page_object: Option<&Record>,
    ) -> Result<Record, Error> {
        let pages = services.page_repository_for_language(default_language());
        let uid_value = details.get(&Key::from("pageuid")).cloned();
        let uid = uid_value.as_ref().map_or(0, crate::bridge::php_int);
        let same_uid = |page: &Record| matches!(&uid_value, Some(typo3_php::Value::Int(id)) if *id == int(page, "uid"));
        let page_object = page_object.map(|object| match object.get("_TRANSLATION_SOURCE") {
            Some(Field::Page(source)) => source.as_ref(),
            _ => object,
        });
        let mut page = match page_object {
            Some(object) if same_uid(object) => object.clone(),
            _ => pages
                .get_page(uid, disable_group_access_check)
                .map_err(page_error)?,
        };
        if let Some(ArrayValue::Value(language)) = conf.get("language")
            && language != "current"
        {
            let id = crate::php::string_to_int(language);
            let aspect = LanguageAspect {
                id,
                content_id: Some(id),
                ..LanguageAspect::default()
            };
            page = pages
                .get_language_overlay("pages", page, Some(&aspect))
                .map_err(page_error)?
                .unwrap_or_default();
        }
        if follow_links {
            page = resolve_shortcut_page(&pages, page, disable_group_access_check)?;
        }
        let language_field = services.tca.language_field("pages").unwrap_or_default();
        let parent_field = services
            .tca
            .trans_orig_pointer_field("pages")
            .unwrap_or_default();
        let language = int(&page, &language_field);
        if language == 0 || !page.get(&parent_field).is_some_and(Field::is_truthy) {
            return Ok(page);
        }
        let mut parent = pages
            .get_page(int(&page, &parent_field), disable_group_access_check)
            .map_err(page_error)?;
        if parent.is_empty() {
            return Ok(page);
        }
        if follow_links {
            parent = resolve_shortcut_page(&pages, parent, disable_group_access_check)?;
        }
        details.insert("pageuid", int(&parent, "uid"));
        conf.insert("language".into(), ArrayValue::Value(language.to_string()));
        Ok(parent)
    }

    /// `getTranslationOfShortcutWithDifferentTarget()`.
    fn translation_of_shortcut_with_different_target(
        &self,
        page: &Record,
        pages: &PageRepository<'_>,
    ) -> Result<Option<Record>, Error> {
        if int(page, "doktype") != DOKTYPE_SHORTCUT {
            return Ok(None);
        }
        let translated = pages
            .get_language_overlay("pages", page.clone(), None)
            .map_err(page_error)?
            .unwrap_or_default();
        if !translated.contains_key("_LOCALIZED_UID") {
            return Ok(None);
        }
        let doktype = int(&translated, "doktype");
        if doktype == DOKTYPE_LINK {
            return Ok(None);
        }
        if doktype == DOKTYPE_SHORTCUT
            && int(&translated, "shortcut") == int(page, "shortcut")
            && int(&translated, "shortcut_mode") == int(page, "shortcut_mode")
        {
            return Ok(None);
        }
        Ok(Some(translated))
    }

    /// `getSiteLanguageOfTargetPage()`.
    fn site_language_of_target_page(
        &self,
        services: &Services,
        site: &Site,
        language: &str,
    ) -> Result<SiteLanguage, LinkError> {
        let current = services.language_or_default();
        let use_current = language == "current";
        let id = if use_current {
            current.as_ref().map_or(0, |language| language.language_id)
        } else {
            crate::php::string_to_int(language)
        };
        if let Ok(language) = site.language_by_id(id) {
            return Ok(language.clone());
        }
        if use_current {
            for fallback in current
                .as_ref()
                .map(|language| language.fallback_language_ids.clone())
                .unwrap_or_default()
            {
                if let Ok(language) = site.language_by_id(fallback) {
                    return Ok(language.clone());
                }
            }
            return site.default_language().cloned().ok_or_else(|| {
                LinkError::Error(Error::type_error(
                    "Site::getDefaultLanguage(): Return value must be of type SiteLanguage",
                ))
            });
        }
        Err(unable(
            format!(
                "The target page does not have a language with ID {id} configured in its site configuration."
            ),
            1535477406,
            "",
        ))
    }

    /// `generateUrlForPageWithSiteConfiguration()`.
    fn generate_url(
        &mut self,
        services: &Services,
        page: &Record,
        site: &Site,
        parameters: typo3_site::Array,
        fragment: &str,
        conf: &TypoScriptArray,
    ) -> Result<typo3_site::uri::Uri, LinkError> {
        let current_site = services.site.as_deref();
        let current_language = services.language_or_default();
        let language_option = match conf.get("language") {
            Some(ArrayValue::Value(language)) => language.clone(),
            _ => "current".into(),
        };
        let target_language =
            self.site_language_of_target_page(services, site, &language_option)?;
        let mut absolute = if conf_truthy(&self.request.config, "forceAbsoluteUrls") {
            true
        } else {
            conf_truthy(conf, "forceAbsoluteUrl")
        };
        if current_site.is_none_or(|current| current.root_page_id != site.root_page_id)
            || current_language
                .as_ref()
                .is_none_or(|current| current.base.host != target_language.base.host)
        {
            absolute = true;
        }
        let target_page_id = if int(page, "l10n_parent") > 0 {
            int(page, "l10n_parent")
        } else {
            int(page, "uid")
        };
        let same_language = current_language
            .as_ref()
            .is_some_and(|current| current == &target_language);
        let no_route_arguments = services
            .page_arguments
            .as_ref()
            .is_none_or(|arguments| arguments.arguments().is_empty());
        if !php_empty(fragment)
            && !absolute
            && same_language
            && target_page_id == self.request.page.id
            && (!conf_truthy(conf, "addQueryString") || !conf.contains_key("addQueryString."))
            && !conf_truthy(&self.request.config, "baseURL")
            && parameters.is_empty()
            && no_route_arguments
        {
            return Ok(typo3_site::uri::Uri {
                fragment: fragment.to_string(),
                ..typo3_site::uri::Uri::default()
            });
        }
        let page = page.clone();
        let uri = services.with_routing(|environment| {
            let router = PageRouter::new(environment, site, services.context.clone())?;
            router.generate_uri(
                &RouteTarget::Record(page),
                &parameters,
                Some(&target_language),
                fragment,
                if absolute {
                    UriType::AbsoluteUrl
                } else {
                    UriType::AbsolutePath
                },
            )
        });
        let mut uri = match uri {
            Ok(uri) => uri,
            Err(error) if error.class.ends_with("InvalidRouteArgumentsException") => {
                return Err(unable(
                    format!(
                        "The target page could not be linked. Error: {}",
                        error.message
                    ),
                    1535472406,
                    "",
                ));
            }
            Err(error) => return Err(routing_error(error).into()),
        };
        if absolute && !uri.host.is_empty() {
            let forced = conf_array(conf, "forceAbsoluteUrl.")
                .map(|options| conf_string(options, "scheme"))
                .filter(|scheme| !php_empty(scheme));
            uri.scheme = forced.unwrap_or_else(|| {
                if uri.scheme.is_empty() {
                    "https".into()
                } else {
                    uri.scheme.clone()
                }
            });
        }
        Ok(uri)
    }

    /// `parseFallbackLinkTextIfLinkTextIsEmpty()`.
    fn parse_fallback_link_text(
        &mut self,
        original: &str,
        fallback: &str,
    ) -> Result<String, Error> {
        if !original.is_empty() {
            return Ok(original.to_string());
        }
        let (_, conf) = self.merge_ts_ref("< lib.parseFunc", &TypoScriptArray::new());
        if !conf.is_empty() {
            let mut makelinks = TypoScriptArray::new();
            makelinks.insert("makelinks".into(), ArrayValue::Value("0".into()));
            return self.parse_func(fallback, Some(&makelinks), Some("< lib.parseFunc"));
        }
        Ok(crate::php::html::htmlspecialchars(fallback, true, true))
    }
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
