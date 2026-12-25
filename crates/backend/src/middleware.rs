//! The backend middlewares of `Configuration/RequestMiddlewares.php` (backend and core) in
//! upstream order, and the backend `RequestHandler` with the `RouteDispatcher`.

use typo3_frontend::Response;
use typo3_php::{Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope, backend_route_path, backend_uri_from_request};
use crate::authentication::BackendUser;
use crate::controller;
use crate::php::{gmdate, to_string};
use crate::routing::{MatchError, RouteRedirect};
use crate::security::RequestToken;
use crate::session::SetCookieBehavior;
use crate::uri_builder::UriBuilder;
use typo3_authentication::rate_limiter::LoginRateLimiter;
use typo3_authentication::request_token::{TokenRequest, nonce_cookies};

/// A backend middleware: its identifier and `process()`.
pub(crate) struct Middleware {
    pub identifier: &'static str,
    pub process: for<'a, 'n> fn(&'a Scope<'a>, BackendRequest, Next<'n>) -> Result<Response, Error>,
}

/// The handler a middleware passes the request on to.
pub(crate) type Next<'n> = &'n dyn Fn(BackendRequest) -> Result<Response, Error>;

/// The stack from the outermost to the innermost middleware.
pub(crate) static STACK: &[Middleware] = &[
    Middleware {
        identifier: "typo3/cms-core/normalized-params-attribute",
        process: pass,
    },
    Middleware {
        identifier: "typo3/cms-backend/locked-backend",
        process: locked_backend,
    },
    Middleware {
        identifier: "typo3/cms-backend/https-redirector",
        process: https_redirector,
    },
    Middleware {
        identifier: "typo3/cms-backend/csp-report",
        process: csp_report,
    },
    Middleware {
        identifier: "typo3/cms-backend/backend-routing",
        process: backend_routing,
    },
    Middleware {
        identifier: "typo3/cms-core/request-token-middleware",
        process: request_token,
    },
    Middleware {
        identifier: "typo3/cms-backend/authentication",
        process: authentication,
    },
    Middleware {
        identifier: "typo3/cms-backend/backend-module-validator",
        process: backend_module_validator,
    },
    Middleware {
        identifier: "typo3/cms-backend/csp-headers",
        process: csp_headers,
    },
    Middleware {
        identifier: "typo3/cms-backend/js-label-importmap-resolver",
        process: pass,
    },
    Middleware {
        identifier: "typo3/cms-backend/sudo-mode-interceptor",
        process: sudo_mode_interceptor,
    },
    Middleware {
        identifier: "typo3/cms-backend/site-resolver",
        process: pass,
    },
    Middleware {
        identifier: "typo3/cms-backend/page-context",
        process: page_context,
    },
    Middleware {
        identifier: "typo3/cms-backend/response-headers",
        process: response_headers,
    },
    Middleware {
        identifier: "typo3/cms-core/response-propagation",
        process: pass,
    },
];

pub(crate) fn dispatch<'a>(
    scope: &'a Scope<'a>,
    request: BackendRequest,
) -> Result<Response, Error> {
    run(scope, STACK, request)
}

fn run<'a>(
    scope: &'a Scope<'a>,
    stack: &'static [Middleware],
    request: BackendRequest,
) -> Result<Response, Error> {
    match stack.split_first() {
        Some((middleware, inner)) => {
            let next = |request: BackendRequest| run(scope, inner, request);
            (middleware.process)(scope, request, &next)
        }
        None => request_handler(scope, request),
    }
}

fn pass<'a>(
    _scope: &'a Scope<'a>,
    request: BackendRequest,
    next: Next<'_>,
) -> Result<Response, Error> {
    next(request)
}

fn status_error(class: &str, status: u16, title: &str, message: &str, code: i64) -> Error {
    Error::Status {
        class: class.into(),
        status,
        title: title.into(),
        message: message.into(),
        code,
    }
}

/// `LockedBackendGuard`.
fn locked_backend<'a>(
    scope: &'a Scope<'a>,
    request: BackendRequest,
    next: Next<'_>,
) -> Result<Response, Error> {
    let admin_only = scope.backend.be_int(&["adminOnly"]);
    let locked = if admin_only < 0 {
        Some((
            format!(
                "Backend is locked for maintenance. [BE][adminOnly] is set to \"{admin_only}\"."
            ),
            1517949794,
        ))
    } else {
        let lock_file = match scope.backend.be_string(&["lockBackendFile"]) {
            file if !file.is_empty() => {
                format!("{}/{file}", scope.instance.environment.project_path)
            }
            _ => format!(
                "{}/typo3conf/LOCK_BACKEND",
                scope.instance.environment.public_path
            ),
        };
        if scope.instance.environment.is_file(&lock_file) {
            let contents =
                std::fs::read_to_string(scope.instance.environment.real_path(&lock_file))
                    .unwrap_or_default();
            if !contents.is_empty() {
                return Ok(Response::redirect(&contents, 302, &[]));
            }
            Some(("Backend access by browser is locked for maintenance. Remove lock by removing the file \"LOCK_BACKEND\" as configured in TYPO3_CONF_VARS[BE][lockBackendFile]. Or (better) use CLI-script \"bin/typo3 backend:unlock\".".to_string(), 1517949793))
        } else {
            None
        }
    };
    if let Some((message, code)) = locked {
        if request
            .server
            .header_line("Accept")
            .contains("application/json")
        {
            let body = format!(
                "{{\"login\":{{\"timed_out\":false,\"will_time_out\":false,\"locked\":true,\"message\":{}}}}}",
                controller::json_string(&message)
            );
            return Ok(controller::json_response(&body, 200));
        }
        return Err(status_error(
            "TYPO3\\CMS\\Backend\\Exception\\BackendLockedException",
            403,
            "TYPO3 Backend locked",
            &message,
            code,
        ));
    }
    let mask = scope.backend.be_string(&["IPmaskList"]).trim().to_string();
    if !mask.is_empty() && !typo3_frontend::cmp_ip(&request.normalized_params.remote_address, &mask)
    {
        return Err(status_error(
            "TYPO3\\CMS\\Backend\\Exception\\BackendAccessDeniedException",
            403,
            "TYPO3 Backend access denied",
            "The IP address of your client does not match the list of allowed IP addresses.",
            1517949792,
        ));
    }
    next(request)
}

/// `ForcedHttpsBackendRedirector`.
fn https_redirector<'a>(
    scope: &'a Scope<'a>,
    request: BackendRequest,
    next: Next<'_>,
) -> Result<Response, Error> {
    if scope.backend.be(&["lockSSL"]).is_some_and(Value::to_bool)
        && !request.normalized_params.is_https
    {
        let uri = backend_uri_from_request(scope, &request, "");
        let mut uri = typo3_site::uri::Uri::parse(&uri)
            .map_err(|error| Error::exception(error.class, error.code, error.message))?;
        uri.scheme = "https".into();
        let port = scope.backend.be_int(&["lockSSLPort"]);
        uri.port = (port != 0).then_some(port as u16);
        return Ok(Response::redirect(&uri.to_string(), 302, &[]));
    }
    next(request)
}

/// `ContentSecurityPolicyReporter`: requests to the reporting endpoint are denied, as storing
/// reports is not ported.
fn csp_report<'a>(
    scope: &'a Scope<'a>,
    request: BackendRequest,
    next: Next<'_>,
) -> Result<Response, Error> {
    let base = crate::csp::reporting_uri_base(scope, &request, false);
    if request.normalized_params.request_uri.starts_with(&base) {
        let is_report = request.server.method == "POST"
            && request.server.header_line("content-type") == "application/csp-report";
        if is_report {
            return Err(Error::unsupported("storing CSP reports"));
        }
        return Ok(Response::html(
            "Submission to CSP reporting endpoint denied",
            403,
            &[],
        ));
    }
    next(request)
}

/// `BackendRouteInitialization`.
fn backend_routing<'a>(
    scope: &'a Scope<'a>,
    mut request: BackendRequest,
    next: Next<'_>,
) -> Result<Response, Error> {
    let path = backend_route_path(scope.instance, scope.backend, &request.server);
    let result = match path {
        Some(path) => scope
            .backend
            .router
            .match_result(&path, &request.server.method),
        None => Err(MatchError::NotFound),
    };
    match result {
        Ok(result) => {
            request.route = Some(result);
            next(request)
        }
        Err(MatchError::MethodNotAllowed(methods)) => {
            let message = format!(
                "HTTP method is not allowed! Allowed method(s): {}",
                methods.join(", ")
            );
            Ok(Response::html(
                &message,
                405,
                &[("Allow", &methods.join(", "))],
            ))
        }
        Err(MatchError::NotFound) => {
            let uri = UriBuilder::new(scope, &request).build_uri_from_route(
                "login",
                &Default::default(),
                crate::routing::ReferenceType::AbsolutePath,
            )?;
            Ok(Response::redirect(&uri, 302, &[]))
        }
    }
}

/// `RequestTokenMiddleware`.
fn request_token<'a>(
    scope: &'a Scope<'a>,
    request: BackendRequest,
    next: Next<'_>,
) -> Result<Response, Error> {
    let secure = request.normalized_params.is_https;
    let encryption_key = &scope.backend.hash.encryption_key;
    let parameter = match request
        .body
        .as_ref()
        .and_then(|body| body.get(&Key::from(RequestToken::PARAM_NAME)))
    {
        Some(value @ (Value::String(_) | Value::Int(_) | Value::Float(_) | Value::Bool(_))) => {
            to_string(value)
        }
        _ => String::new(),
    };
    typo3_authentication::request_token::receive(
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
    let site_path = request.normalized_params.site_path.clone();
    let mut response = next(request)?;
    let security = scope.security.borrow();
    for cookie in nonce_cookies(&security, secure, &site_path, encryption_key) {
        response
            .headers
            .add("Set-Cookie", vec![cookie.to_header(scope.globals.now)]);
    }
    Ok(response)
}

const PUBLIC_ROUTES: [&str; 15] = [
    "/login",
    "/login/frame",
    "/login/password-reset/forget",
    "/login/password-reset/initiate-reset",
    "/login/password-reset/validate",
    "/login/password-reset/finish",
    "/login/request-token",
    "/install/server-response-check/host",
    "/install",
    "/install.php",
    "/ajax/login",
    "/ajax/logout",
    "/ajax/login/preflight",
    "/ajax/login/refresh",
    "/ajax/login/timedout",
];

/// `BackendUserAuthenticator` (backend).
fn authentication<'a>(
    scope: &'a Scope<'a>,
    request: BackendRequest,
    next: Next<'_>,
) -> Result<Response, Error> {
    let route = request
        .route
        .as_ref()
        .map(|result| result.route.clone())
        .ok_or_else(|| Error::unsupported("request without route"))?;
    let is_ajax = route.ajax;
    *scope.user.borrow_mut() = Some(BackendUser::new(&scope.auth()));
    let rate_limiter = ensure_login_rate_limit(scope, &request)?;
    let login_required = !PUBLIC_ROUTES.contains(&route.path.as_str());
    let (started, failed_login) = {
        let mut user = scope.user.borrow_mut();
        let user = user.as_mut().expect("user set above");
        let login = crate::authentication::login_request(scope, &request);
        let started = user.start(&scope.auth(), &login);
        let started = started.map_err(|error| (error, user.first_mfa_provider()));
        (started, user.take_failed_login())
    };
    if let Some(user) = failed_login {
        crate::login_notification::warn_about_failures(scope, &request, &user)?;
    }
    let pending_provider = match started {
        Ok(()) => None,
        Err((error, provider)) if error.is_mfa_required() => provider,
        Err((error, _)) => return Err(error),
    };
    let is_second_step = route.identifier == "auth_mfa";
    if let Some(provider) = pending_provider
        && !is_second_step
        && login_required
    {
        let parameters = [("identifier", provider.identifier())];
        return redirect_to_mfa(scope, &request, "auth_mfa", &parameters);
    }
    let logged_in = scope
        .user
        .borrow()
        .as_ref()
        .is_some_and(BackendUser::is_logged_in);
    if login_required {
        if !logged_in {
            if is_ajax {
                return Ok(Response::new(401));
            }
            let redirect = RouteRedirect::from_route(&route, request.query.clone());
            let uri = UriBuilder::new(scope, &request).build_uri_with_redirect(
                "login",
                &Default::default(),
                Some(redirect),
                crate::routing::ReferenceType::AbsolutePath,
            )?;
            let response = Response::redirect(&uri, 302, &[]);
            return enrich_response(scope, &request, response);
        }
        let allowed = scope
            .user
            .borrow()
            .as_ref()
            .is_some_and(|user| user.is_user_allowed_to_login(&scope.auth()));
        if !allowed {
            let content = controller::error_page(
                scope.instance,
                scope.backend,
                &scope.globals.request_id,
                scope.globals.exec_time,
                "Login Error",
                "TYPO3 is in maintenance mode at the moment. Only administrators are allowed access.",
                1294585860,
                503,
            )?;
            let response = Response::html(&content, 503, &[]);
            return enrich_response(scope, &request, response);
        }
    }
    let mut needs_mfa_setup = false;
    if logged_in {
        let is_new = {
            let mut user = scope.user.borrow_mut();
            let user = user.as_mut().expect("user set above");
            let is_new = user.initialize_backend_login(&scope.auth())?;
            if is_new {
                let login = crate::authentication::login_request(scope, &request);
                user.handle_user_logged_in(&scope.auth(), &login)?;
            }
            is_new
        };
        if is_new {
            crate::login_notification::email_at_login(scope, &request)?;
        }
        let mut user = scope.user.borrow_mut();
        let user = user.as_mut().expect("user set above");
        if let Some(id) = rate_limiter {
            scope.backend.rate_limits.borrow_mut().remove(&id);
        }
        let has_passed = user.session_data("mfa").is_some_and(|mfa| mfa.to_bool());
        let is_switched = user
            .session_data("backuserid")
            .is_some_and(|id| id.to_bool());
        needs_mfa_setup = !is_second_step
            && !has_passed
            && !is_switched
            && user.is_mfa_setup_required(&scope.auth())?
            && route.identifier != "setup_mfa";
    }
    if needs_mfa_setup {
        return redirect_to_mfa(scope, &request, "setup_mfa", &[]);
    }
    *scope.language.borrow_mut() = scope
        .user
        .borrow()
        .as_ref()
        .and_then(|user| user.user_field("lang").map(to_string))
        .filter(|lang| !lang.is_empty())
        .unwrap_or_else(|| "en".into());
    let response = next(request.clone_for_handler())?;
    if scope.globals.collect_garbage {
        scope.session_manager().collect_garbage()?;
    }
    enrich_response(scope, &request, response)
}

/// `redirectToMfaEndpoint()`: nothing but this step is open now. AJAX requests are refused.
fn redirect_to_mfa(
    scope: &Scope<'_>,
    request: &BackendRequest,
    endpoint: &str,
    parameters: &[(&str, &str)],
) -> Result<Response, Error> {
    let route = request.route.as_ref().map(|result| result.route.clone());
    let route = route.ok_or_else(|| Error::unsupported("request without route"))?;
    if route.ajax {
        return Ok(Response::new(401));
    }
    let redirect = RouteRedirect::from_query(&request.query)?
        .unwrap_or_else(|| RouteRedirect::from_route(&route, request.query.clone()));
    let uri = UriBuilder::new(scope, request).build_uri_with_redirect(
        endpoint,
        &parameters.iter().copied().collect(),
        Some(redirect),
        crate::routing::ReferenceType::AbsolutePath,
    )?;
    let user = scope.user.borrow();
    let user = user.as_ref().expect("the user of the first step");
    let response = Response::redirect(&uri, 302, &[]);
    let response = controller::apply_session_cookie(scope, request, user, response);
    Ok(without_cache(scope, response))
}

/// `applyHeadersToResponse()`.
fn without_cache(scope: &Scope<'_>, mut response: Response) -> Response {
    if !response.headers.line("Cache-Control").is_empty() {
        return response;
    }
    for (name, value) in [
        ("Expires", "0".to_string()),
        (
            "Last-Modified",
            format!("{} GMT", gmdate("D, d M Y H:i:s", scope.globals.now)),
        ),
        ("Cache-Control", "no-cache, no-store".to_string()),
        ("Pragma", "no-cache".to_string()),
    ] {
        response.headers.set(name, vec![value]);
    }
    response
}

/// `ensureLoginRateLimit()`: the limiter id when a login is attempted.
fn ensure_login_rate_limit(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Option<String>, Error> {
    if !BackendUser::is_active_login(&crate::authentication::login_request(scope, request)) {
        return Ok(None);
    }
    let remote_address = &request.normalized_params.remote_address;
    let excluded = scope.backend.be_string(&["loginRateLimitIpExcludeList"]);
    let auth = scope.auth();
    LoginRateLimiter {
        login_type: "BE",
        configuration: auth.backend,
        system: auth.system,
        remote_address,
        excluded: typo3_frontend::cmp_ip(remote_address, excluded.trim()),
        now: scope.globals.request_id.microtime as f64 / 1_000_000.0,
        exception_code: 1616175867,
    }
    .consume(&mut scope.backend.rate_limits.borrow_mut())
}

/// `enrichResponseWithHeadersAndCookieInformation()`.
fn enrich_response(
    scope: &Scope<'_>,
    request: &BackendRequest,
    mut response: Response,
) -> Result<Response, Error> {
    let mut user = scope.user.borrow_mut();
    if let Some(user) = user.as_mut() {
        let mut set_cookie = true;
        if !user.is_logged_in() {
            if request.server.cookie_params.contains_key(&user.name) {
                user.set_cookie = SetCookieBehavior::Remove;
            } else {
                set_cookie = false;
            }
        }
        if set_cookie {
            response = crate::controller::apply_session_cookie(scope, request, user, response);
        }
    }
    Ok(without_cache(scope, response))
}

/// `BackendModuleValidator`: module access, the `module` and `moduleData` attributes.
fn backend_module_validator<'a>(
    scope: &'a Scope<'a>,
    mut request: BackendRequest,
    next: Next<'_>,
) -> Result<Response, Error> {
    let is_module_route = request.route.as_ref().is_some_and(|result| {
        result.route.module.is_some() || result.route.inherit_access_from_module.is_some()
    });
    if scope.user.borrow().is_none() || !is_module_route {
        return next(request);
    }
    match crate::modules::validate(scope, &request)? {
        crate::modules::Validation::Respond(response) => Ok(response),
        crate::modules::Validation::Pass => next(request),
        crate::modules::Validation::Continue {
            module,
            module_data,
            persist,
        } => {
            // the last used sub module of a parent module brings its own controller
            if let Some(result) = &mut request.route
                && result.route.module.as_ref() != Some(&module)
                && let Some(route) = scope.backend.router.route(&module)
            {
                result.route.module = route.module.clone();
                result.route.target = route.target.clone();
                result.route.action = route.action.clone();
                result.route.package_name = route.package_name.clone();
            }
            request.module = Some(module);
            request.module_data = Some(module_data);
            let response = next(request)?;
            if persist {
                let mut user = scope.user.borrow_mut();
                if let Some(user) = user.as_mut() {
                    user.write_uc(&scope.auth())?;
                }
            }
            Ok(response)
        }
    }
}

/// `ContentSecurityPolicyHeaders`.
fn csp_headers<'a>(
    scope: &'a Scope<'a>,
    mut request: BackendRequest,
    next: Next<'_>,
) -> Result<Response, Error> {
    request.has_nonce = true;
    let base = crate::csp::reporting_url(scope, &request);
    let response = next(request)?;
    if response.headers.has("Content-Security-Policy")
        || response.headers.has("Content-Security-Policy-Report-Only")
    {
        return Ok(response);
    }
    let policy = crate::csp::backend_policy(scope, &base);
    Ok(response.with_header("Content-Security-Policy", &policy))
}

/// `SudoModeInterceptor`.
fn sudo_mode_interceptor<'a>(
    scope: &'a Scope<'a>,
    request: BackendRequest,
    next: Next<'_>,
) -> Result<Response, Error> {
    let intercepted = request.clone_for_handler();
    next(request).or_else(|error| crate::sudo_mode::intercept(scope, &intercepted, error))
}

/// `PageContextInitialization`: the `pageContext` attribute of modules of the page tree.
fn page_context<'a>(
    scope: &'a Scope<'a>,
    mut request: BackendRequest,
    next: Next<'_>,
) -> Result<Response, Error> {
    let page_tree = request.module.as_deref().is_some_and(|module| {
        scope.backend.modules.navigation_component(module)
            == "@typo3/backend/tree/page-tree-element"
    });
    let request_page_context = request
        .route
        .as_ref()
        .is_some_and(|result| result.route.request_page_context);
    if !(page_tree || request_page_context)
        || scope
            .user
            .borrow()
            .as_ref()
            .is_none_or(|user| user.user.is_none())
    {
        return next(request);
    }
    let mut module_data = request.module_data.take();
    let context = {
        let shell = crate::shell::Shell::new(scope, &request)?;
        let page_id = crate::page_context::request_page_id(&shell, &request)?;
        crate::page_context::create_from_request(&shell, page_id, module_data.as_mut())?
    };
    request.module_data = module_data;
    request.page_context = Some(std::rc::Rc::new(context));
    next(request)
}

/// `AdditionalResponseHeaders`.
fn response_headers<'a>(
    scope: &'a Scope<'a>,
    request: BackendRequest,
    next: Next<'_>,
) -> Result<Response, Error> {
    let mut response = next(request)?;
    let lock_ssl = scope.backend.be(&["lockSSL"]).is_some_and(Value::to_bool);
    if let Some(Value::Array(headers)) = scope.backend.be(&["HTTP", "Response", "Headers"]) {
        for (key, header) in headers.iter() {
            if !lock_ssl && crate::php::key_string(key) == "strictTransportSecurity" {
                continue;
            }
            let header = to_string(header);
            let Some((name, value)) = header.split_once(':') else {
                continue;
            };
            response.headers.add(name, vec![value.trim().to_string()]);
        }
    }
    Ok(response)
}

/// `BackendFormProtection::validateToken()`: an invalid token leaves a message, which AJAX
/// requests do not store.
pub(crate) fn validate_token(
    scope: &Scope<'_>,
    request: &BackendRequest,
    token: &str,
    form: &str,
    action: &str,
) -> Result<bool, Error> {
    let valid = typo3_authentication::form_protection::validate_token(
        &scope.auth(),
        scope.user.borrow_mut().as_mut(),
        token,
        form,
        action,
    )?;
    if !valid
        && !request
            .route
            .as_ref()
            .is_some_and(|result| result.route.ajax)
    {
        let shell = crate::shell::Shell::new(scope, request)?;
        crate::data_handler::enqueue_in_session(
            &shell,
            crate::data_handler::FLASH_MESSAGES,
            typo3_fluid_typo3::messaging::FlashMessage {
                message: shell.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:error.formProtection.tokenInvalid")?,
                title: String::new(),
                severity: typo3_fluid_typo3::messaging::Severity::Error,
                store_in_session: true,
            },
        )?;
    }
    Ok(valid)
}

/// `RequestHandler::handle()` with `RouteDispatcher::dispatch()`.
fn request_handler<'a>(scope: &'a Scope<'a>, request: BackendRequest) -> Result<Response, Error> {
    let route = request
        .route
        .as_ref()
        .map(|result| result.route.clone())
        .ok_or_else(|| Error::unsupported("request without route"))?;
    scope.typo3_request.set(true);
    if scope.feature("security.backend.enforceReferrer")
        && let Some(response) = controller::enforce_referrer(scope, &request, &route)?
    {
        return Ok(response);
    }
    if !route.is_public() {
        let token = request
            .query
            .get(&Key::from("token"))
            .filter(|token| matches!(token, Value::String(s) if !s.is_empty()))
            .map(to_string)
            .or_else(|| {
                Some(request.server.header_line("X-CSRF-Token")).filter(|token| !token.is_empty())
            })
            .or_else(|| {
                match request
                    .body
                    .as_ref()
                    .and_then(|body| body.get(&Key::from("token")))
                {
                    Some(Value::String(token)) => Some(String::from_utf8_lossy(token).into_owned()),
                    _ => None,
                }
            })
            .unwrap_or_default();
        let builder = UriBuilder::new(scope, &request);
        if token.is_empty() {
            if route.ajax {
                return Ok(Response::new(401));
            }
            let redirect = RouteRedirect::from_route(&route, request.query.clone());
            let uri = builder.build_uri_with_redirect(
                "login",
                &Default::default(),
                Some(redirect),
                crate::routing::ReferenceType::AbsolutePath,
            )?;
            return Ok(Response::redirect(&uri, 302, &[]));
        }
        if !validate_token(scope, &request, &token, "route", &route.identifier)? {
            if route.ajax {
                return Ok(Response::new(401));
            }
            let uri = builder.build_uri_from_route(
                "login",
                &Default::default(),
                crate::routing::ReferenceType::AbsolutePath,
            )?;
            return Ok(Response::redirect(&uri, 302, &[]));
        }
    }
    // The paths of the login need no user, and without one every token is valid: an extension may
    // use such a path without `access: public`
    let logged_in = {
        let user = scope.user.borrow();
        user.as_ref().is_some_and(BackendUser::is_logged_in)
    };
    if !logged_in && !route.is_public() {
        let registry = &scope.instance.extbase().registry;
        if registry.backend_route(&route.target).is_some() {
            return Ok(Response::new(401));
        }
    }
    crate::sudo_mode::assert_route(scope, &request, &route)?;
    controller::dispatch(scope, &request, &route)
}

impl BackendRequest {
    /// The request as the inner handler sees it; attributes are values, so a copy.
    pub(crate) fn clone_for_handler(&self) -> BackendRequest {
        BackendRequest {
            server: self.server.clone(),
            normalized_params: self.normalized_params.clone(),
            query: self.query.clone(),
            body: self.body.clone(),
            route: self.route.clone(),
            has_nonce: self.has_nonce,
            module: self.module.clone(),
            module_data: self.module_data.clone(),
            page_context: self.page_context.clone(),
        }
    }
}
