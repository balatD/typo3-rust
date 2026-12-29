//! `ShortcutAndMountPointRedirect`.

use typo3_page::{DOKTYPE_LINK, DOKTYPE_MOUNTPOINT, DOKTYPE_SHORTCUT, Field, Record};

use typo3_typoscript::{ArrayValue, TypoScriptArray};

use crate::application::Next;
use crate::error_controller::{self, reasons};
use crate::http::Response;
use crate::pipeline::{FrontendRequest, Scope};
use crate::{ContentObjectRenderer, Error, error_handler, routing};

fn int(record: &Record, field: &str) -> i64 {
    record.get(field).map_or(0, Field::as_int)
}

pub(super) fn shortcut_and_mount_point_redirect<'a>(
    scope: &Scope<'a>,
    request: FrontendRequest<'a>,
    next: Next<'_, 'a>,
) -> Result<Response, Error> {
    let expose = scope.instance.fe_flag("exposeRedirectInformation");
    let information = request
        .page_information
        .clone()
        .expect("PrepareTypoScriptFrontendRendering set the page information");
    let page_id = request
        .page_arguments
        .as_ref()
        .map_or(0, typo3_routing::PageArguments::page_id);
    let page = match expose {
        true => format!(" at page with ID {page_id}"),
        false => String::new(),
    };
    let redirect = match redirect_uri(scope, &request) {
        Ok(redirect) => redirect,
        Err(Immediate::Response(response)) => return Ok(*response),
        Err(Immediate::Error(error)) => return Err(error),
    };
    if let Some(uri) = redirect
        && uri != request.server.uri.to_string()
    {
        let message = format!("TYPO3 Shortcut/Mountpoint{page}");
        return Ok(Response::redirect(
            &uri,
            307,
            &[("X-Redirect-By", &message)],
        ));
    }
    if int(&information.page_record, "doktype") != DOKTYPE_LINK {
        return next(request);
    }
    let link = information.page_record.get("link");
    let link = link.map(Field::as_string).unwrap_or_default();
    let parameter = [("parameter".to_string(), ArrayValue::Value(link.clone()))];
    let url = create_url(scope, &request, &parameter.into_iter().collect())?;
    let status = redirect_status(scope, &request, &link)?;
    if let Some(status) = status
        && !url.is_empty()
    {
        if !is_valid_header_value(&url) {
            let message = "Invalid header value for header \"0\"";
            return Err(Error::exception(1436717268, message));
        }
        let message = format!("TYPO3 Link{page}");
        return Ok(Response::redirect(
            &url,
            status,
            &[("X-Redirect-By", &message)],
        ));
    }
    let message = "Page of type \"Link\" could not be resolved properly";
    let uid = int(&information.page_record, "uid");
    let mut reports = scope.reports.borrow_mut();
    reports.push(format!("{message}: page {uid}"));
    drop(reports);
    let reasons = reasons("page.invalid_external_url");
    error_controller::page_not_found(scope, &request, message, reasons)
}

/// `getRedirectStatus()`: `None` for what a browser cannot be sent to.
fn redirect_status(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    link: &str,
) -> Result<Option<u16>, Error> {
    let url = typo3_fluid_typo3::link::decode_typolink(link).swap_remove("url");
    let details = error_handler::resolve_link(scope, request, &url.unwrap_or_default())?;
    let detail = |name: &str| details.get(&typo3_php::Key::from(name));
    match detail("type").and_then(typo3_php::Value::as_str) {
        Some("file") => {
            let Some(typo3_php::Value::Array(file)) = detail("file") else {
                let message = "Call to a member function getStorage() on null";
                return Err(Error::type_error(message));
            };
            let uid = file.get(&typo3_php::Key::from("uid"));
            let uid = uid.map_or(0, crate::bridge::php_int);
            let request = error_handler::content_object_request(scope, request);
            let services = request.services.as_ref().expect("a request has services");
            let fal = services.fal(&request)?;
            let file = typo3_resource::factory::get_file_object(&fal.get(), uid, None);
            let file = file.map_err(crate::fal::fal_error)?;
            Ok(file.storage().is_public().then_some(302))
        }
        Some("page") => Ok(Some(307)),
        Some("email" | "telephone" | "folder") => Ok(None),
        _ => Ok(Some(303)),
    }
}

/// `isValidHeaderValue()`.
fn is_valid_header_value(value: &str) -> bool {
    value
        .bytes()
        .all(|byte| byte == b'\t' || (32..127).contains(&byte) || (128..255).contains(&byte))
}

enum Immediate {
    Response(Box<Response>),
    Error(Error),
}

impl From<Error> for Immediate {
    fn from(error: Error) -> Self {
        Immediate::Error(error)
    }
}

/// `getRedirectUri()`: the shortcut target, else the mount point context.
fn redirect_uri(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
) -> Result<Option<String>, Immediate> {
    let information = request.page_information.as_ref().expect("page information");
    let shortcut = &information.original_shortcut_page_record;
    if !shortcut.is_empty() && int(shortcut, "doktype") == DOKTYPE_SHORTCUT {
        let requested_id = request
            .server
            .query_params
            .get("id")
            .map_or(0, typo3_site::Value::to_int);
        if requested_id > 0 {
            let uid = if shortcut.get("l10n_parent").is_some_and(Field::is_truthy) {
                int(shortcut, "l10n_parent")
            } else {
                int(shortcut, "uid")
            };
            let target = routing::with_environment(scope, |environment| {
                environment
                    .site_by_page_id(uid, "")
                    .map(|site| site.map(|site| site.identifier.clone()))
            })
            .map_err(routing::error)?;
            let current = request.site.map(|site| site.identifier.clone());
            if target != current {
                return Err(
                    match error_controller::page_not_found(
                        scope,
                        request,
                        "ID was outside the domain",
                        reasons("access.host_mismatch"),
                    ) {
                        Ok(response) => Immediate::Response(Box::new(response)),
                        Err(error) => Immediate::Error(error),
                    },
                );
            }
        }
        return Ok(Some(uri_to_current_page(scope, request)?));
    }
    let mount_point = &information.original_mount_point_page_record;
    if !mount_point.is_empty() && int(mount_point, "doktype") == DOKTYPE_MOUNTPOINT {
        return Ok(Some(uri_to_current_page(scope, request)?));
    }
    Ok(None)
}

/// `getUriToCurrentPageForRedirect()`.
fn uri_to_current_page(scope: &Scope<'_>, request: &FrontendRequest<'_>) -> Result<String, Error> {
    let information = request.page_information.as_ref().expect("page information");
    let uid = int(&information.page_record, "uid");
    let page_type = request.page_arguments.as_ref();
    let page_type = page_type.map(|arguments| arguments.page_type().to_string());
    let parameter = match page_type.as_deref() {
        None | Some("" | "0") => uid.to_string(),
        Some(page_type) => format!("{uid},{page_type}"),
    };
    let exclude = [("exclude".to_string(), ArrayValue::Value("id,type".into()))];
    let link = [
        ("parameter", ArrayValue::Value(parameter)),
        ("addQueryString", ArrayValue::Value("untrusted".into())),
        (
            "addQueryString.",
            ArrayValue::Array(exclude.into_iter().collect()),
        ),
        ("forceAbsoluteUrl", ArrayValue::Value("1".into())),
    ];
    let link = link
        .into_iter()
        .map(|(name, value)| (name.to_string(), value))
        .collect();
    create_url(scope, request, &link)
}

/// `ContentObjectRenderer::createUrl()` with the request.
fn create_url(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    link: &TypoScriptArray,
) -> Result<String, Error> {
    let mut request = error_handler::content_object_request(scope, request);
    ContentObjectRenderer::new(&mut request).create_url(link)
}
