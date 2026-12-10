//! `ShortcutAndMountPointRedirect`.

use typo3_page::{DOKTYPE_LINK, DOKTYPE_MOUNTPOINT, DOKTYPE_SHORTCUT, Field, Record};

use crate::application::Next;
use crate::error_controller::{self, reasons};
use crate::http::Response;
use crate::pipeline::{FrontendRequest, Scope};
use crate::{Error, link, routing};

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
    let redirect = match redirect_uri(scope, &request) {
        Ok(redirect) => redirect,
        Err(Immediate::Response(response)) => return Ok(*response),
        Err(Immediate::Error(error)) => return Err(error),
    };
    if let Some(uri) = redirect
        && uri != request.server.uri.to_string()
    {
        let message = format!(
            "TYPO3 Shortcut/Mountpoint{}",
            if expose {
                format!(" at page with ID {page_id}")
            } else {
                String::new()
            }
        );
        return Ok(Response::redirect(
            &uri,
            307,
            &[("X-Redirect-By", &message)],
        ));
    }
    if int(&information.page_record, "doktype") == DOKTYPE_LINK {
        return Err(Error::unsupported("redirects of pages of type \"Link\""));
    }
    next(request)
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
    let page_type = request
        .page_arguments
        .as_ref()
        .map(|arguments| arguments.page_type().to_string())
        .unwrap_or_default();
    link::redirect_url(
        scope,
        request,
        int(&information.page_record, "uid"),
        &page_type,
    )
}
