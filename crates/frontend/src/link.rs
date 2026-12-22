//! The part of typolink (`PageLinkBuilder`) the frontend pipeline itself needs: the
//! absolute URL of a page within the current request's query arguments, as
//! `ShortcutAndMountPointRedirect::getUriToCurrentPageForRedirect()` creates it.

use typo3_page::{DOKTYPE_LINK, Field, LanguageAspect, MountPointInfo, PageRepository, Record};
use typo3_routing::{PageRouter, RouteTarget, UriType};
use typo3_site::SiteLanguage;

use crate::pipeline::{FrontendRequest, Scope};
use crate::{Error, routing};

fn int(record: &Record, field: &str) -> i64 {
    record.get(field).map_or(0, Field::as_int)
}

/// `PageLinkBuilder::buildPageRepository()`: the context with the given language.
fn repository<'a>(scope: &Scope<'a>, language: LanguageAspect) -> PageRepository<'a> {
    let mut context = scope.context.borrow().clone();
    context.language = language;
    PageRepository::new(
        &scope.instance.connection,
        &scope.instance.tca,
        context,
        scope.page_globals(),
    )
}

/// `new LanguageAspect()`.
fn default_language() -> LanguageAspect {
    LanguageAspect {
        id: 0,
        content_id: Some(0),
        ..LanguageAspect::default()
    }
}

/// `createUrl(['parameter' => "$uid,$type", 'addQueryString' => 'untrusted',
/// 'addQueryString.' => ['exclude' => 'id,type'], 'forceAbsoluteUrl' => true])`; an empty
/// string where typolink cannot link.
pub(crate) fn redirect_url(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    uid: i64,
    page_type: &str,
) -> Result<String, Error> {
    let config = &request
        .typoscript
        .as_ref()
        .expect("TypoScript is prepared")
        .config_array;
    let link_restricted = crate::bridge::ts_truthy(config, "typolinkLinkAccessRestrictedPages");
    let pages = repository(scope, default_language());
    let original = pages
        .get_page(uid, link_restricted)
        .map_err(crate::page_information::page_error)?;
    if original.is_empty() {
        return Ok(String::new());
    }
    let mut page = pages
        .resolve_shortcut_page(&original, link_restricted)
        .map_err(crate::page_information::page_error)?;
    if int(&page, "sys_language_uid") != 0 && int(&page, "l10n_parent") != 0 {
        let parent = pages
            .get_page(int(&page, "l10n_parent"), link_restricted)
            .map_err(crate::page_information::page_error)?;
        if !parent.is_empty() {
            page = pages
                .resolve_shortcut_page(&parent, link_restricted)
                .map_err(crate::page_information::page_error)?;
        }
    }
    if int(&original, "doktype") == DOKTYPE_LINK {
        return Err(Error::unsupported("links to pages of type \"Link\""));
    }
    let arguments = request
        .page_arguments
        .as_ref()
        .expect("routing is resolved");
    let mut query = typo3_routing::php::array_replace_recursive(
        arguments.query_arguments(),
        arguments.route_arguments(),
    );
    query.remove("id");
    query.remove("type");
    let mut parameters =
        typo3_routing::php::parse_str(&typo3_routing::php::http_build_query(&query));
    let link_vars = crate::typolink::link_vars::allowed_link_vars(
        crate::bridge::ts_string(config, "linkVars").unwrap_or_default(),
        &request.server.query_params,
        scope.is_backend_user_logged_in(),
    );
    if !link_vars.is_empty() {
        parameters = typo3_routing::php::array_replace_recursive(
            &typo3_routing::php::parse_str(&link_vars),
            &parameters,
        );
    }
    parameters.remove("id");
    if !page_type.is_empty() && page_type != "0" {
        parameters.insert("type", typo3_site::Value::from(page_type));
    }
    let mut language_option = None;
    for name in ["_language", "L"] {
        if let Some(value) = parameters.remove(name) {
            language_option.get_or_insert(value);
        }
    }
    if language_option.is_some() {
        return Err(Error::unsupported("language arguments in links"));
    }

    let mount_point =
        mount_point_parameter(scope, request, config, &pages, &mut page, link_restricted)?;
    if let Some(mount_point) = &mount_point {
        parameters.insert("MP", typo3_site::Value::String(mount_point.clone()));
    }

    let page_uid = int(&page, "uid");
    routing::with_environment(scope, |environment| {
        let Ok(site) = environment
            .find_site_by_page_id(page_uid, mount_point.as_deref().unwrap_or(""))
            .map_err(routing::error)?
        else {
            return Ok(String::new());
        };
        let current = request.language_or_default();
        let Some(language) = target_language(site, current.as_ref()) else {
            return Ok(String::new());
        };
        let aspect = typo3_routing::language_aspect(&language);
        let localized = repository(scope, aspect.clone());
        if language.language_id > 0 {
            let overlaid = localized
                .get_language_overlay("pages", page.clone(), None)
                .map_err(crate::page_information::page_error)?
                .unwrap_or_default();
            let shortcut = localized
                .resolve_shortcut_page(&overlaid, link_restricted)
                .map_err(crate::page_information::page_error)?;
            page = if shortcut.is_empty() {
                overlaid
            } else {
                shortcut
            };
        }
        if !localized.is_page_suitable_for_language(&page, &aspect) {
            let hidden_in_default = int(&page, "l18n_cfg") & 1 != 0;
            let hide_untranslated = scope.instance.fe_flag("hidePagesIfNotTranslatedByDefault")
                ^ (int(&page, "l18n_cfg") & 2 != 0);
            if (language.language_id == 0 && hidden_in_default)
                || (language.language_id > 0
                    && !page.contains_key("_LOCALIZED_UID")
                    && (hide_untranslated || language.fallback_type == "strict"))
            {
                return Ok(String::new());
            }
        }
        let viewable = scope
            .instance
            .tca
            .types("pages")
            .and_then(|types| types.get(&int(&page, "doktype").to_string()))
            .and_then(|configuration| configuration.get("isViewable"))
            .filter(|viewable| !viewable.is_null())
            .is_none_or(typo3_core::tca::php_bool);
        if !viewable {
            return Ok(String::new());
        }
        let context = scope.context.borrow().clone();
        let router = PageRouter::new(environment, site, context).map_err(routing::error)?;
        let uri = router
            .generate_uri(
                &RouteTarget::Record(page.clone()),
                &parameters,
                Some(&language),
                "",
                UriType::AbsoluteUrl,
            )
            .map_err(routing::error)?;
        Ok(uri.to_string())
    })
}

/// `calculateMountPointParameters()`: the closest mount point of the current request, as far
/// as it is the current page, and the mount point the page is overlaid by.
fn mount_point_parameter(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    config: &typo3_typoscript::TypoScriptArray,
    pages: &PageRepository<'_>,
    page: &mut Record,
    link_restricted: bool,
) -> Result<Option<String>, Error> {
    let mut pairs = Vec::new();
    let information = request.page_information.as_ref().expect("page information");
    if !crate::bridge::ts_truthy(config, "MP_disableTypolinkClosestMPvalue")
        && scope.instance.fe_flag("enable_mount_pids")
        && !information.mount_point.is_empty()
    {
        if information.id != int(page, "uid") {
            return Err(Error::unsupported(
                "the closest mount point of a page other than the current one",
            ));
        }
        pairs.push(information.mount_point.clone());
    }
    let info = pages
        .get_mount_point_info(int(page, "uid"), Some(page))
        .map_err(crate::page_information::page_error)?;
    if let MountPointInfo::Mount(mount) = info
        && mount.overlay.is_truthy()
    {
        *page = pages
            .get_page(mount.mount_pid, link_restricted)
            .map_err(crate::page_information::page_error)?;
        if page.is_empty() {
            return Err(Error::exception(
                1490987337,
                format!("Mount point \"{}\" was not available", mount.mount_pid),
            ));
        }
        pairs.push(mount.mp_var.clone());
    }
    if pairs.is_empty() {
        return Ok(None);
    }
    if page.contains_key("_SHORTCUT_ORIGINAL_PAGE_UID") {
        return Err(Error::unsupported(
            "mount point parameters of shortcut targets",
        ));
    }
    Ok(Some(crate::php::rawurlencode(&pairs.join(","))))
}

/// `getSiteLanguageOfTargetPage($site, 'current')`.
fn target_language(
    site: &typo3_site::Site,
    current: Option<&SiteLanguage>,
) -> Option<SiteLanguage> {
    let id = current.map_or(0, |language| language.language_id);
    if let Ok(language) = site.language_by_id(id) {
        return Some(language.clone());
    }
    for fallback in current
        .map(|language| language.fallback_language_ids.clone())
        .unwrap_or_default()
    {
        if let Ok(language) = site.language_by_id(fallback) {
            return Some(language.clone());
        }
    }
    site.default_language().cloned()
}
