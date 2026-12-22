//! The frontend middlewares of `Configuration/RequestMiddlewares.php` (frontend, core and
//! the testing framework's `json_response`), in the order `MiddlewareStackResolver` sorts
//! them, from the outermost to the innermost.

pub(crate) mod csp;
mod page;
mod prepare;
mod redirect;
mod site;

use std::cell::RefCell;
use std::rc::Rc;

use typo3_authentication::rate_limiter::LoginRateLimiter;
use typo3_authentication::request_token::{TokenRequest, nonce_cookies, receive};
use typo3_authentication::security::RequestToken;
use typo3_authentication::{FrontendUser, LoginRequest};
use typo3_core::php::trim;

use crate::application::{Middleware, Next};
use crate::error_controller;
use crate::http::Response;
use crate::pipeline::{FrontendRequest, Scope};
use crate::{Error, NormalizedParams, ProxyConfiguration};

pub(crate) const STACK: &[Middleware] = &[
    Middleware {
        identifier: "typo3/cms-frontend/timetracker",
        package: None,
        process: time_tracker,
    },
    Middleware {
        identifier: "typo3/cms-core/normalized-params-attribute",
        package: None,
        process: normalized_params,
    },
    Middleware {
        identifier: "typo3/cms-core/cache-tags-attribute",
        package: None,
        process: cache_data_collector,
    },
    Middleware {
        identifier: "typo3/cms-frontend/site",
        package: None,
        process: site::site_resolver,
    },
    Middleware {
        identifier: "typo3/cms-frontend/eid",
        package: None,
        process: eid,
    },
    Middleware {
        identifier: "typo3/cms-frontend/maintenance-mode",
        package: None,
        process: maintenance_mode,
    },
    Middleware {
        identifier: "typo3/cms-core/request-token-middleware",
        package: None,
        process: request_token,
    },
    Middleware {
        identifier: "typo3/cms-frontend/backend-user-authentication",
        package: None,
        process: backend_user_authentication,
    },
    Middleware {
        identifier: "typo3/json-response/frontend-user-authentication",
        package: Some("json_response"),
        process: pass,
    },
    Middleware {
        identifier: "typo3/cms-frontend/authentication",
        package: None,
        process: frontend_user_authentication,
    },
    Middleware {
        identifier: "typo3/json-response/backend-user-authentication",
        package: Some("json_response"),
        process: pass,
    },
    Middleware {
        identifier: "typo3/cms-frontend/base-redirect-resolver",
        package: None,
        process: site::base_redirect_resolver,
    },
    Middleware {
        identifier: "typo3/cms-frontend/csp-report",
        package: None,
        process: csp::reporter,
    },
    Middleware {
        identifier: "typo3/cms-frontend/static-route-resolver",
        package: None,
        process: site::static_route_resolver,
    },
    Middleware {
        identifier: "typo3/cms-frontend/page-resolver",
        package: None,
        process: page::page_resolver,
    },
    Middleware {
        identifier: "typo3/cms-frontend/preview-simulator",
        package: None,
        process: preview_simulator,
    },
    Middleware {
        identifier: "typo3/cms-frontend/page-argument-validator",
        package: None,
        process: page::page_argument_validator,
    },
    Middleware {
        identifier: "typo3/cms-frontend/prepare-tsfe-rendering",
        package: None,
        process: prepare::prepare_typoscript_frontend_rendering,
    },
    Middleware {
        identifier: "typo3/cms-core/cache-timeout",
        package: None,
        process: cache_timeout,
    },
    Middleware {
        identifier: "typo3/cms-frontend/csp-headers",
        package: None,
        process: csp::headers,
    },
    Middleware {
        identifier: "typo3/cms-core/response-propagation",
        package: None,
        process: pass,
    },
    Middleware {
        identifier: "typo3/cms-frontend/shortcut-and-mountpoint-redirect",
        package: None,
        process: redirect::shortcut_and_mount_point_redirect,
    },
    Middleware {
        identifier: "typo3/cms-frontend/content-length-headers",
        package: None,
        process: content_length,
    },
];

/// A middleware without effect on the requests this port handles: the testing framework's
/// user simulation (`json_response`) without a simulated user, `ResponsePropagation` (no
/// `PropagateResponseException` is raised here).
fn pass<'a>(
    _scope: &Scope<'a>,
    request: FrontendRequest<'a>,
    next: Next<'_, 'a>,
) -> Result<Response, Error> {
    next(request)
}

/// `TimeTrackerInitialization`: the parse time header of debug mode is not produced.
fn time_tracker<'a>(
    scope: &Scope<'a>,
    request: FrontendRequest<'a>,
    next: Next<'_, 'a>,
) -> Result<Response, Error> {
    if scope.instance.fe_flag("debug") {
        return Err(Error::unsupported("FE.debug (X-TYPO3-Parsetime)"));
    }
    next(request)
}

/// `NormalizedParamsAttribute`.
fn normalized_params<'a>(
    scope: &Scope<'a>,
    mut request: FrontendRequest<'a>,
    next: Next<'_, 'a>,
) -> Result<Response, Error> {
    let instance = scope.instance;
    let configuration = ProxyConfiguration {
        reverse_proxy_ip: instance.sys_string("reverseProxyIP"),
        reverse_proxy_header_multi_value: instance.sys_string("reverseProxyHeaderMultiValue"),
        reverse_proxy_ssl: instance.sys_string("reverseProxySSL"),
        reverse_proxy_prefix: instance.sys_string("reverseProxyPrefix"),
        reverse_proxy_prefix_ssl: instance.sys_string("reverseProxyPrefixSSL"),
    };
    request.normalized_params = Some(NormalizedParams::from_server_params(
        &request.server.server_params,
        &configuration,
        &format!("{}/index.php", instance.environment.public_path),
        &instance.environment.public_path,
    ));
    next(request)
}

/// `CacheDataCollectorAttribute`: writes the page cache entry once the response is complete,
/// as the uncached content and outer middlewares may restrict its lifetime.
fn cache_data_collector<'a>(
    scope: &Scope<'a>,
    request: FrontendRequest<'a>,
    next: Next<'_, 'a>,
) -> Result<Response, Error> {
    let response = next(request)?;
    if let Some((identifier, page)) = scope.cache_entry.take() {
        scope.instance.page_cache.set(
            identifier,
            page,
            &scope.cache_collector.borrow(),
            scope.globals.exec_time,
        );
    }
    Ok(response)
}

/// `EidHandler`: eID scripts are not ported.
fn eid<'a>(
    _scope: &Scope<'a>,
    request: FrontendRequest<'a>,
    next: Next<'_, 'a>,
) -> Result<Response, Error> {
    let body = request
        .server
        .parsed_body
        .as_ref()
        .and_then(|body| body.get("eID"));
    let eid = body
        .filter(|value| !value.is_null())
        .or_else(|| request.server.query_params.get("eID"))
        .filter(|value| !value.is_null());
    match eid {
        None => next(request),
        Some(typo3_site::Value::String(eid)) => Err(Error::unsupported(format!("eID \"{eid}\""))),
        Some(_) => Ok(Response::new(400)),
    }
}

/// `MaintenanceMode`.
fn maintenance_mode<'a>(
    scope: &Scope<'a>,
    request: FrontendRequest<'a>,
    next: Next<'_, 'a>,
) -> Result<Response, Error> {
    let remote = request
        .normalized_params
        .as_ref()
        .map(|params| params.remote_address.clone())
        .unwrap_or_default();
    if scope.instance.fe_flag("pageUnavailable_force")
        && !crate::cmp_ip(&remote, &scope.instance.sys_string("devIPmask"))
    {
        return error_controller::unavailable(
            scope,
            &request,
            "This page is temporarily unavailable.",
            typo3_php::Array::new(),
        );
    }
    next(request)
}

/// `RequestTokenMiddleware`.
fn request_token<'a>(
    scope: &Scope<'a>,
    request: FrontendRequest<'a>,
    next: Next<'_, 'a>,
) -> Result<Response, Error> {
    let (secure, site_path) = request
        .normalized_params
        .as_ref()
        .map(|params| (params.is_https, params.site_path.clone()))
        .unwrap_or_default();
    let parameter = request
        .server
        .parsed_body
        .as_ref()
        .and_then(|body| body.get(RequestToken::PARAM_NAME))
        .filter(|value| !matches!(value, typo3_site::Value::Array(_)))
        .map(typo3_site::Value::to_php_string)
        .unwrap_or_default();
    let encryption_key = &scope.instance.hash.encryption_key;
    receive(
        &mut scope.security.borrow_mut(),
        &TokenRequest {
            method: &request.server.method,
            cookies: &request.server.cookie_params,
            header: request.server.header_line(RequestToken::HEADER_NAME),
            parameter,
            secure,
        },
        encryption_key,
        scope.globals.now,
    );
    let mut response = next(request)?;
    let security = scope.security.borrow();
    for cookie in nonce_cookies(&security, secure, &site_path, encryption_key) {
        response
            .headers
            .add("Set-Cookie", vec![cookie.to_header(scope.globals.now)]);
    }
    Ok(response)
}

/// `BackendUserAuthenticator`: a backend user session of the cookie becomes the
/// `backend.user` aspect (with its groups) when the user may log in; responses to a logged-in
/// backend user are not cached by clients.
fn backend_user_authentication<'a>(
    scope: &Scope<'a>,
    request: FrontendRequest<'a>,
    next: Next<'_, 'a>,
) -> Result<Response, Error> {
    let remote_address = request
        .server
        .server_params
        .get("REMOTE_ADDR")
        .cloned()
        .unwrap_or_default();
    let cookie_name = typo3_authentication::BackendUser::cookie_name(&scope.auth(""));
    if request.server.cookie_params.contains_key(&cookie_name) {
        let user = initialize_backend_user(scope, &request, &remote_address)?;
        *scope.backend_user.borrow_mut() = user;
    }
    let logged_in = scope.is_backend_user_logged_in();
    if logged_in {
        let header = |name: &str| {
            request
                .server
                .server_params
                .get(name)
                .map(|value| value.to_ascii_lowercase())
                .unwrap_or_default()
        };
        if header("HTTP_CACHE_CONTROL") == "no-cache" || header("HTTP_PRAGMA") == "no-cache" {
            scope.cache_instruction.disable_cache();
        }
    }
    let mut response = next(request)?;
    if logged_in && response.headers.line("Cache-Control").is_empty() {
        let now = scope.globals.exec_time;
        for (name, value) in [
            ("Expires", "0".to_string()),
            (
                "Last-Modified",
                format!(
                    "{} GMT",
                    typo3_authentication::php::gmdate("D, d M Y H:i:s", now)
                ),
            ),
            ("Cache-Control", "no-cache, no-store".to_string()),
            ("Pragma", "no-cache".to_string()),
        ] {
            response.headers.set(name, vec![value]);
        }
    }
    Ok(response)
}

/// `initializeBackendUser()` with `isAuthenticated()`.
fn initialize_backend_user(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    remote_address: &str,
) -> Result<Option<typo3_authentication::BackendUser>, Error> {
    let ctx = scope.auth(remote_address);
    let params = request
        .normalized_params
        .as_ref()
        .ok_or_else(|| Error::unsupported("request without normalized parameters"))?;
    let query = crate::bridge::site_to_php_array(&request.server.query_params);
    let body = request
        .server
        .parsed_body
        .as_ref()
        .map(crate::bridge::site_to_php_array);
    let login = typo3_authentication::LoginRequest {
        cookies: &request.server.cookie_params,
        query: &query,
        body: body.as_ref(),
        cookie_scope: typo3_authentication::cookie_scope(
            &ctx,
            &params.request_host_only,
            &params.site_path,
        ),
    };
    let mut user = typo3_authentication::BackendUser::for_frontend(&ctx);
    user.start(&ctx, &login).map_err(authentication_error)?;
    if user.is_logged_in() {
        user.fetch_group_data(&ctx).map_err(authentication_error)?;
    }
    let mask = trim(&ctx.be_string(&["IPmaskList"])).to_string();
    if !mask.is_empty() && !crate::cmp_ip(&params.remote_address, &mask) {
        return Ok(None);
    }
    if ctx.be(&["lockSSL"]).is_some_and(typo3_php::Value::to_bool) && !params.is_https {
        return Ok(None);
    }
    // backendCheckLogin()
    if !user.is_logged_in()
        || ctx.be_int(&["adminOnly"]) < 0
        || !user.is_user_allowed_to_login(&ctx)
    {
        return Ok(None);
    }
    Ok(Some(user))
}

fn authentication_error(error: typo3_authentication::Error) -> Error {
    match error {
        typo3_authentication::Error::Unsupported(what) => Error::Unsupported(what),
        typo3_authentication::Error::Status {
            status,
            title,
            message,
            code,
            ..
        } => Error::Status {
            status,
            title,
            message,
            code,
        },
        other => Error::Engine(other.to_string()),
    }
}

/// `PreviewSimulator`: a backend user previews hidden pages and pages below access restricted
/// ones; simulated times and frontend groups are not ported.
fn preview_simulator<'a>(
    scope: &Scope<'a>,
    request: FrontendRequest<'a>,
    next: Next<'_, 'a>,
) -> Result<Response, Error> {
    if !scope.is_backend_user_logged_in() {
        return next(request);
    }
    let query = &request.server.query_params;
    if query.contains_key("ADMCMD_simTime") || query.contains_key("ADMCMD_simUser") {
        return Err(Error::unsupported(
            "frontend preview (simulated time or user group)",
        ));
    }
    if let Some(arguments) = &request.page_arguments {
        let page_id = arguments.page_id();
        let repository = scope.page_repository();
        let language = scope.context.borrow().language.clone();
        let hidden = repository
            .check_if_page_is_hidden(page_id, &language)
            .map_err(|error| Error::exception(error.code, error.message))?;
        if hidden || root_line_requires_preview(scope, page_id)? {
            scope.preview.set(true);
            scope.context.borrow_mut().visibility.include_hidden_pages = true;
        }
    }
    next(request)
}

/// `checkIfRootlineRequiresPreview()`: an ancestor that extends its access restrictions to
/// its subpages and is hidden, scheduled or group restricted.
fn root_line_requires_preview(scope: &Scope<'_>, page_id: i64) -> Result<bool, Error> {
    let now = scope.globals.sim_access_time;
    let mut current = page_id;
    for depth in 0..100 {
        let mut query = typo3_database::QueryBuilder::new(
            &scope.instance.connection,
            &scope.instance.tca,
            typo3_database::Restrictions::default(),
        );
        let parameter = query.create_named_parameter(current);
        let condition = query.expr().eq("uid", &parameter);
        query
            .select(&[
                "pid",
                "hidden",
                "starttime",
                "endtime",
                "fe_group",
                "extendToSubpages",
            ])
            .from("pages", None)
            .and_where(condition);
        let Some(row) = query
            .fetch_one()
            .map_err(|error| Error::exception(error.code, error.message))?
        else {
            break;
        };
        let number = |name: &str| {
            row.get(name)
                .map(typo3_database::Value::as_int)
                .unwrap_or(0)
        };
        if depth > 0 && number("extendToSubpages") != 0 {
            let group = row
                .get("fe_group")
                .map(typo3_database::Value::as_string)
                .unwrap_or_default();
            if number("hidden") != 0
                || number("starttime") > now
                || (number("endtime") != 0 && number("endtime") <= now)
                || !(group.is_empty() || group == "0")
            {
                return Ok(true);
            }
        }
        current = number("pid");
        if current == 0 {
            break;
        }
    }
    Ok(false)
}

/// `FrontendUserAuthenticator`.
fn frontend_user_authentication<'a>(
    scope: &Scope<'a>,
    request: FrontendRequest<'a>,
    next: Next<'_, 'a>,
) -> Result<Response, Error> {
    let params = request
        .normalized_params
        .clone()
        .ok_or_else(|| Error::unsupported("request without normalized parameters"))?;
    let remote_address = request
        .server
        .server_params
        .get("REMOTE_ADDR")
        .cloned()
        .unwrap_or_default();
    let query = crate::bridge::site_to_php_array(&request.server.query_params);
    let body = request
        .server
        .parsed_body
        .as_ref()
        .map(crate::bridge::site_to_php_array);
    let ctx = scope.auth(&remote_address);
    let cookie_scope =
        FrontendUser::cookie_scope(&ctx, &params.request_host_only, &params.site_path);
    let login = LoginRequest {
        cookies: &request.server.cookie_params,
        query: &query,
        body: body.as_ref(),
        cookie_scope: cookie_scope.clone(),
    };
    let rate_limiter = ensure_login_rate_limit(scope, &login, &params.remote_address)?;
    let mut user = FrontendUser::new(&ctx);
    user.start(&ctx, &login).map_err(authentication_error)?;
    user.fetch_group_data(&ctx).map_err(authentication_error)?;
    let group_ids = user
        .create_user_aspect(&ctx)
        .map_err(authentication_error)?;
    scope.context.borrow_mut().frontend_user.group_ids = group_ids;
    if let Some(id) = rate_limiter.filter(|_| user.is_logged_in()) {
        scope.instance.rate_limits.borrow_mut().remove(&id);
    }
    let user = Rc::new(RefCell::new(user));
    *scope.frontend_user.borrow_mut() = Some(user.clone());

    let mut response = next(request)?;

    let mut user = user.borrow_mut();
    user.store_session_data(&ctx)
        .map_err(authentication_error)?;
    if let Some(cookie) = user.response_cookie(&ctx, &cookie_scope, params.is_https) {
        response
            .headers
            .add("Set-Cookie", vec![cookie.to_header(scope.globals.now)]);
    }
    if response.headers.has("Set-Cookie") && scope.globals.collect_garbage {
        ctx.frontend_session_manager()
            .collect_garbage()
            .map_err(authentication_error)?;
    }
    Ok(response)
}

/// `ensureLoginRateLimit()`: the limiter id when a login is attempted.
fn ensure_login_rate_limit(
    scope: &Scope<'_>,
    login: &LoginRequest<'_>,
    remote_address: &str,
) -> Result<Option<String>, Error> {
    if !FrontendUser::is_active_login(login).map_err(authentication_error)? {
        return Ok(None);
    }
    let instance = scope.instance;
    let excluded = instance
        .fe(&["loginRateLimitIpExcludeList"])
        .map(crate::bridge::php_string)
        .unwrap_or_default();
    LoginRateLimiter {
        login_type: "FE",
        configuration: &instance.frontend,
        system: &instance.system,
        remote_address,
        excluded: crate::cmp_ip(remote_address, trim(&excluded)),
        now: scope.globals.microtime,
        exception_code: 1616175847,
    }
    .consume(&mut instance.rate_limits.borrow_mut())
    .map_err(authentication_error)
}

/// `CacheTimeout`: `config.cache_clearAtMidnight` limits the cache lifetime.
fn cache_timeout<'a>(
    scope: &Scope<'a>,
    request: FrontendRequest<'a>,
    next: Next<'_, 'a>,
) -> Result<Response, Error> {
    let clear_at_midnight = request.typoscript.as_ref().is_some_and(|typoscript| {
        crate::bridge::ts_truthy(&typoscript.config_array, "cache_clearAtMidnight")
    });
    let response = next(request)?;
    if clear_at_midnight {
        let now = scope.globals.exec_time;
        let midnight = now - now.rem_euclid(86400) + 86400;
        if midnight > now {
            scope
                .cache_collector
                .borrow_mut()
                .restrict_maximum_lifetime(midnight - now);
        }
    }
    Ok(response)
}

/// `ContentLengthResponseHeader`.
fn content_length<'a>(
    scope: &Scope<'a>,
    request: FrontendRequest<'a>,
    next: Next<'_, 'a>,
) -> Result<Response, Error> {
    let enabled = request.typoscript.as_ref().is_none_or(|typoscript| {
        match typoscript.config_array.get("enableContentLengthHeader") {
            None => true,
            Some(_) => {
                crate::bridge::ts_truthy(&typoscript.config_array, "enableContentLengthHeader")
            }
        }
    });
    let response = next(request)?;
    if enabled && !scope.is_backend_user_logged_in() {
        let length = response.body.len().to_string();
        return Ok(response.with_header("Content-Length", &length));
    }
    Ok(response)
}
