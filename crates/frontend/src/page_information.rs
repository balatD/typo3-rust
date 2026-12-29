//! `Frontend\Page\PageInformationFactory`: the page, its root line, language and
//! `sys_template` rows of a request, or the error response why there is none.

use typo3_database::Visibility;
use typo3_page::{
    DOKTYPE_BE_USER_SECTION, DOKTYPE_LINK, DOKTYPE_MOUNTPOINT, DOKTYPE_SHORTCUT, FallbackEntry,
    Field, LanguageAspect, PageInput, Record, RootlineUtility,
};
use typo3_php::{Array, Value};
use typo3_site::Site;

use crate::Error;
use crate::error_controller::{self, reasons};
use crate::event::{
    AfterPageAndLanguageIsResolvedEvent, AfterPageWithRootLineIsResolvedEvent,
    BeforePageIsResolvedEvent, listener_error,
};
use crate::http::Response;
use crate::pipeline::{FrontendRequest, PageInformation, Scope};
use crate::typolink::page::is_ignored;

/// Why no page information was created: the response and the code of a
/// `PageInformationCreationFailedException`, or an exception.
pub(crate) enum Failure {
    Response(Box<Response>, u64),
    Error(Error),
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Failure::Error(error)
    }
}

impl From<typo3_page::Error> for Failure {
    fn from(error: typo3_page::Error) -> Self {
        Failure::Error(page_error(error))
    }
}

pub(crate) fn page_error(error: typo3_page::Error) -> Error {
    Error::exception(error.code, error.message)
}

/// An error action's response as `PageInformationCreationFailedException`.
fn failed(code: u64, response: Result<Response, Error>) -> Failure {
    match response {
        Ok(response) => Failure::Response(Box::new(response), code),
        Err(error) => Failure::Error(error),
    }
}

fn int(record: &Record, field: &str) -> i64 {
    record.get(field).map_or(0, Field::as_int)
}

fn truthy(record: &Record, field: &str) -> bool {
    record.get(field).is_some_and(Field::is_truthy)
}

/// `PageInformationFactory::create()`.
pub(crate) fn create(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
) -> Result<PageInformation, Failure> {
    let arguments = request
        .page_arguments
        .as_ref()
        .expect("PageResolver set the page arguments");
    let mut information = PageInformation {
        id: arguments.page_id(),
        ..PageInformation::default()
    };
    if scope.instance.fe_flag("enable_mount_pids") {
        let mount_point = arguments
            .arguments()
            .get("MP")
            .map(typo3_site::Value::to_php_string)
            .unwrap_or_default();
        information.mount_point = typo3_core::php::trim_explode(",", &mount_point, true)
            .into_iter()
            .filter(|pair| {
                pair.split_once('-').is_some_and(|(a, b)| {
                    !a.is_empty()
                        && !b.is_empty()
                        && a.bytes().all(|c| c.is_ascii_digit())
                        && b.bytes().all(|c| c.is_ascii_digit())
                })
            })
            .collect::<Vec<_>>()
            .join(",");
    }
    let events = &scope.instance.events;
    let event = events.dispatch(|| BeforePageIsResolvedEvent {
        request: request.server.clone(),
        page_information: information.clone(),
    });
    if let Some(event) = event.map_err(listener_error)? {
        information = event.page_information;
    }
    set_page_and_root_line(scope, request, &mut information)?;
    check_cross_domain_with_direct_id(scope, request, &information)?;
    let event = events.dispatch(|| AfterPageWithRootLineIsResolvedEvent {
        request: request.server.clone(),
        page_information: information.clone(),
        response: None,
    });
    if let Some(event) = event.map_err(listener_error)? {
        if let Some(response) = event.response {
            return Err(Failure::Response(Box::new(response), 1705419743));
        }
        information = event.page_information;
    }
    setting_language(scope, request, &mut information)?;
    set_content_from_pid(scope, request, &mut information)?;
    check_backend_user_access(scope, request, &information)?;
    let event = events.dispatch(|| AfterPageAndLanguageIsResolvedEvent {
        request: request.server.clone(),
        page_information: information.clone(),
        response: None,
    });
    if let Some(event) = event.map_err(listener_error)? {
        if let Some(response) = event.response {
            return Err(Failure::Response(Box::new(response), 1705420010));
        }
        information = event.page_information;
    }
    set_sys_template_rows(scope, request, &mut information)?;
    set_local_root_line(request, &mut information);
    verify_site_or_sys_template_row_exists(scope, request, &information)?;
    Ok(information)
}

pub(crate) fn language_aspect(request: &FrontendRequest<'_>) -> LanguageAspect {
    request
        .language_or_default()
        .map(|language| typo3_routing::language_aspect(&language))
        .unwrap_or_default()
}

/// `setPageAndRootline()`.
fn set_page_and_root_line(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    information: &mut PageInformation,
) -> Result<(), Failure> {
    let mut id = information.id;
    let repository = scope.page_repository();
    let mut mount_point = information.mount_point.clone();
    let mut page = repository.get_page(id, false)?;
    if page.is_empty() {
        let tca = &scope.instance.tca;
        let include_hidden_pages = scope.context.borrow().visibility.include_hidden_pages;
        if let Some(hidden_field) = tca.disabled_field("pages")
            && !include_hidden_pages
        {
            let raw = repository.get_page_no_check(id)?;
            if raw.is_empty() || truthy(&raw, &hidden_field) {
                return Err(failed(
                    1674144383,
                    error_controller::page_not_found(
                        scope,
                        request,
                        "The requested page does not exist!",
                        reasons("page"),
                    ),
                ));
            }
        }
        let without_group_check = repository.get_page(id, true)?;
        if !without_group_check.is_empty() {
            let mut reasons = reasons("access.page");
            let direct_access: Array = [Value::Array(typo3_condition::objects::record(
                &without_group_check,
            ))]
            .into_iter()
            .collect();
            reasons.insert("direct_access", direct_access);
            return Err(failed(
                1705325336,
                error_controller::access_denied(
                    scope,
                    request,
                    "ID was not an accessible page",
                    reasons,
                ),
            ));
        }
        return Err(failed(
            1533931330,
            error_controller::page_not_found(
                scope,
                request,
                "The requested page does not exist!",
                reasons("page"),
            ),
        ));
    }
    information.page_record = page.clone();
    let doktype = int(
        &repository.get_page_overlay(
            PageInput::Record(page.clone()),
            Some(&language_aspect(request)),
        )?,
        "doktype",
    );
    if !is_page_type_viewable(scope, doktype) {
        return Err(failed(
            1533931343,
            error_controller::page_not_found(
                scope,
                request,
                "The requested page does not exist!",
                reasons("access.pagetype"),
            ),
        ));
    }
    let mut doktype = doktype;
    if doktype == DOKTYPE_LINK || doktype == DOKTYPE_SHORTCUT {
        mount_point.clear();
        information.mount_point.clear();
        setting_language(scope, request, information)?;
        let repository = scope.page_repository();
        page = information.page_record.clone();
        doktype = int(&page, "doktype");
        if doktype == DOKTYPE_LINK {
            information.original_shortcut_page_record = page.clone();
            // Links to anything but a page come back unchanged.
            page = repository
                .resolve_link_page(&page, false)
                .map_err(|error| {
                    if !is_ignored(&error) {
                        return error.into();
                    }
                    failed(
                        1705335066,
                        error_controller::page_not_found(
                            scope,
                            request,
                            "ID was not an accessible page",
                            reasons("page"),
                        ),
                    )
                })?;
            information.page_record = page.clone();
            id = int(&page, "uid");
            information.id = id;
            doktype = int(&page, "doktype");
        }
        if doktype == DOKTYPE_SHORTCUT {
            information.original_shortcut_page_record = page.clone();
            page = repository
                .resolve_shortcut_page(&page, false)
                .map_err(|error| {
                    if !is_ignored(&error) {
                        return error.into();
                    }
                    failed(
                        1705335065,
                        error_controller::page_not_found(
                            scope,
                            request,
                            "ID was not an accessible page",
                            reasons("page"),
                        ),
                    )
                })?;
            information.page_record = page.clone();
            id = int(&page, "uid");
            information.id = id;
        }
    }
    if int(&page, "doktype") == DOKTYPE_MOUNTPOINT && truthy(&page, "mount_pid_ol") {
        let original = page.clone();
        information.original_mount_point_page_record = original.clone();
        page = repository.get_page(int(&original, "mount_pid"), false)?;
        if page.is_empty() {
            return Err(failed(
                1705425523,
                error_controller::page_not_found(
                    scope,
                    request,
                    "The requested page does not exist!",
                    reasons("page"),
                ),
            ));
        }
        information.page_record = page.clone();
        let pair = format!("{}-{}", int(&page, "uid"), int(&original, "uid"));
        mount_point =
            if mount_point.is_empty() || !information.original_shortcut_page_record.is_empty() {
                pair
            } else {
                format!("{mount_point},{pair}")
            };
        information.mount_point = mount_point.clone();
        id = int(&page, "uid");
        information.id = id;
    }
    information.root_line = root_line_or_throw(scope, request, id, &mount_point)?;
    check_root_line_for_include_section(scope, request, information)?;
    Ok(())
}

/// `PageDoktypeRegistry::isPageTypeViewable()`.
fn is_page_type_viewable(scope: &Scope<'_>, doktype: i64) -> bool {
    scope
        .instance
        .tca
        .types("pages")
        .and_then(|types| types.get(&doktype.to_string()))
        .and_then(|configuration| configuration.get("isViewable"))
        .filter(|viewable| !viewable.is_null())
        .is_none_or(typo3_core::tca::php_bool)
}

/// `getRootlineOrThrow()`.
fn root_line_or_throw(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    id: i64,
    mount_point: &str,
) -> Result<Vec<Record>, Failure> {
    let context = scope.context.borrow().clone();
    let root_line = RootlineUtility::new(
        id,
        mount_point,
        &scope.instance.connection,
        &scope.instance.tca,
        context,
        scope.page_globals(),
    )
    .and_then(|utility| utility.get());
    let root_line = root_line.unwrap_or_default();
    if !root_line.is_empty() {
        return Ok(root_line);
    }
    Err(failed(
        1533931350,
        error_controller::internal_error(
            scope,
            request,
            "The requested page did not have a proper connection to the tree root!",
            reasons("page.rootline"),
        ),
    ))
}

/// `checkBackendUserAccess()`: who previews a hidden page needs the permission to see it, or
/// has to be a visitor who may.
fn check_backend_user_access(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    information: &PageInformation,
) -> Result<(), Failure> {
    if !scope.is_backend_user_logged_in() || !scope.preview.get() {
        return Ok(());
    }
    let page = &information.page_record;
    let show = typo3_authentication::Permission::PAGE_SHOW;
    let is_shown = match scope.backend_user.borrow().as_ref() {
        Some(user) => user
            .does_user_have_access(
                &scope.auth(""),
                &typo3_condition::objects::record(page),
                show,
            )
            .map_err(crate::middleware::authentication_error)?,
        None => false,
    };
    if is_shown || scope.page_repository().record_access_granted("pages", page) {
        return Ok(());
    }
    Err(failed(
        1705422293,
        error_controller::access_denied(
            scope,
            request,
            "ID was not an accessible page",
            reasons("access.page"),
        ),
    ))
}

/// `checkRootlineForIncludeSection()`.
fn check_root_line_for_include_section(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    information: &PageInformation,
) -> Result<(), Failure> {
    let repository = scope.page_repository();
    for entry in &information.root_line {
        if !repository.access_granted_for_page_in_root_line(entry) {
            let mut reasons = reasons("access.subsection");
            let sub_section: Array = [Value::Array(typo3_condition::objects::record(entry))]
                .into_iter()
                .collect();
            reasons.insert("sub_section", sub_section);
            return Err(failed(
                1705337296,
                error_controller::access_denied(
                    scope,
                    request,
                    "Subsection was found and not accessible",
                    reasons,
                ),
            ));
        }
        if int(entry, "doktype") == DOKTYPE_BE_USER_SECTION {
            return Err(failed(
                1705416744,
                error_controller::access_denied(
                    scope,
                    request,
                    "Subsection was found and not accessible",
                    reasons("access.subsection"),
                ),
            ));
        }
    }
    Ok(())
}

/// `checkCrossDomainWithDirectId()`.
fn check_cross_domain_with_direct_id(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    information: &PageInformation,
) -> Result<(), Failure> {
    let directly_requested = request
        .server
        .query_params
        .get("id")
        .map_or(0, typo3_site::Value::to_int);
    let shortcut = int(&information.original_shortcut_page_record, "uid");
    if directly_requested != 0 && shortcut != directly_requested {
        let root = request.site.map_or(0, |site| site.root_page_id);
        if !information
            .root_line
            .iter()
            .any(|page| int(page, "uid") == root)
        {
            return Err(failed(
                1705397417,
                error_controller::page_not_found(
                    scope,
                    request,
                    "ID was outside the domain",
                    reasons("access.host_mismatch"),
                ),
            ));
        }
    }
    Ok(())
}

/// `LanguageAspect::getLegacyLanguageMode()`.
fn legacy_language_mode(aspect: &LanguageAspect) -> &'static str {
    match aspect.fallback_chain.as_slice() {
        [FallbackEntry::Other(marker)] if marker == "off" => "",
        [] => "strict",
        _ => "content_fallback",
    }
}

/// `settingLanguage()`: sets the final language aspect of the context.
fn setting_language(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    information: &mut PageInformation,
) -> Result<(), Failure> {
    let mut aspect = language_aspect(request);
    let mut language_id = aspect.id;
    let mut content_id = aspect.content_id();
    let page = information.page_record.clone();
    let visibility = int(&page, "l18n_cfg");
    let hide_default_language = visibility & 1 != 0;
    let hide_if_not_translated =
        scope.instance.fe_flag("hidePagesIfNotTranslatedByDefault") ^ (visibility & 2 != 0);
    if aspect.id > 0 {
        let overlay = scope
            .page_repository()
            .get_page_overlay(PageInput::Record(page.clone()), Some(&aspect))?;
        let overlaid_language = overlay.get("sys_language_uid").map_or(0, Field::as_int);
        if overlaid_language != aspect.id {
            if hide_if_not_translated {
                return Err(failed(
                    1533931388,
                    error_controller::page_not_found(
                        scope,
                        request,
                        "Page is not available in the requested language.",
                        reasons("language"),
                    ),
                ));
            }
            match legacy_language_mode(&aspect) {
                "strict" => {
                    return Err(failed(
                        1533931395,
                        error_controller::page_not_found(
                            scope,
                            request,
                            "Page is not available in the requested language (strict).",
                            reasons("language.strict"),
                        ),
                    ));
                }
                "content_fallback" => {
                    for entry in &aspect.fallback_chain {
                        match entry {
                            FallbackEntry::Language(0) => {
                                content_id = 0;
                                break;
                            }
                            FallbackEntry::Language(id) if overlaid_language == *id => {
                                content_id = *id;
                                break;
                            }
                            FallbackEntry::Other(marker) if marker.is_empty() => {
                                content_id = 0;
                                break;
                            }
                            FallbackEntry::Other(marker) if marker == "pageNotFound" => {
                                return Err(failed(
                                    1533931402,
                                    error_controller::page_not_found(
                                        scope,
                                        request,
                                        "Page is not available in the requested language (fallbacks did not apply).",
                                        reasons("language.fallbacks"),
                                    ),
                                ));
                            }
                            _ => {}
                        }
                    }
                }
                _ => {
                    language_id = 0;
                    content_id = 0;
                }
            }
        }
        aspect = LanguageAspect {
            id: language_id,
            content_id: Some(content_id),
            ..aspect
        };
        information.page_record = overlay;
    }
    scope.context.borrow_mut().language = aspect.clone();
    if (aspect.content_id() == 0 || aspect.id == 0) && hide_default_language {
        return Err(failed(
            1533931423,
            error_controller::page_not_found(
                scope,
                request,
                "Page is not available in default language.",
                reasons("language.default"),
            ),
        ));
    }
    if aspect.id > 0 {
        information.root_line = root_line_or_throw(
            scope,
            request,
            information.id,
            &information.mount_point.clone(),
        )?;
    }
    Ok(())
}

/// `setContentFromPid()`.
fn set_content_from_pid(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    information: &mut PageInformation,
) -> Result<(), Failure> {
    let content_from_pid = int(&information.page_record, "content_from_pid");
    if content_from_pid == 0 {
        information.content_from_pid = information.id;
        return Ok(());
    }
    let mut target = PageInformation {
        id: content_from_pid,
        ..PageInformation::default()
    };
    set_page_and_root_line(scope, request, &mut target)?;
    information.content_from_pid = target.id;
    Ok(())
}

fn is_typoscript_root(site: Option<&Site>) -> bool {
    site.is_some_and(Site::is_typoscript_root)
}

/// `setSysTemplateRows()`.
fn set_sys_template_rows(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    information: &mut PageInformation,
) -> Result<(), Failure> {
    let mut uids = Vec::new();
    for page in &information.root_line {
        let uid = int(page, "uid");
        uids.push(uid);
        if is_typoscript_root(request.site)
            && request.site.is_some_and(|site| site.root_page_id == uid)
        {
            break;
        }
    }
    let visibility = scope.context.borrow().visibility;
    information.sys_template_rows = typo3_typoscript::sys_template_repository::rows_by_rootline(
        &scope.instance.connection,
        &scope.instance.tca,
        &uids,
        scope.access_time(),
        Visibility {
            include_hidden_pages: visibility.include_hidden_pages,
            include_hidden_content: visibility.include_hidden_content,
            include_scheduled_records: visibility.include_scheduled_records,
        },
    )
    .map_err(|error| Error::exception(error.code, error.message))?;
    Ok(())
}

/// `setLocalRootLine()`.
fn set_local_root_line(request: &FrontendRequest<'_>, information: &mut PageInformation) {
    let mut local = Vec::new();
    for page in &information.root_line {
        local.insert(0, page.clone());
        let uid = int(page, "uid");
        if request
            .site
            .is_some_and(|site| site.root_page_id == uid && site.is_typoscript_root())
        {
            break;
        }
        let root_template = information
            .sys_template_rows
            .iter()
            .rev()
            .find(|row| row.get("pid").map(typo3_database::Value::as_int) == Some(uid))
            .is_some_and(|row| row.get("root").map(typo3_database::Value::as_int) == Some(1));
        if uid > 0 && root_template {
            break;
        }
    }
    information.local_root_line = local;
}

/// `verifySiteOrSysTemplateRowExists()`.
fn verify_site_or_sys_template_row_exists(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    information: &PageInformation,
) -> Result<(), Failure> {
    if let Some(site) = request.site
        && !site.is_typoscript_root()
        && information.sys_template_rows.is_empty()
    {
        return Err(failed(
            1705656657,
            error_controller::internal_error(
                scope,
                request,
                "No site configuration or TypoScript template record found!",
                reasons("rendering_instructions"),
            ),
        ));
    }
    Ok(())
}
