//! `Frontend\Controller\ErrorController` with the page error handlers of the site
//! (`Site::getErrorHandler()`), and core's `ErrorPageController` rendering the default
//! Fluid error page.

use std::rc::Rc;

use typo3_fluid::view_helper::ArgumentDefinitions;
use typo3_fluid::{
    ArgumentDefinition, Invocation, RenderingContext, TemplatePaths, TemplateView, ViewHelper,
    ViewHelperRegistry,
};
use typo3_php::{Array, Value};

use crate::http::Response;
use crate::pipeline::{FrontendRequest, Scope};
use crate::{Error, error_handler};

/// `Typo3Information::URL_EXCEPTION` and `URL_DONATE`.
const URL_EXCEPTION: &str = "https://typo3.org/go/exception/CMS/";
const URL_DONATE: &str = "https://typo3.org/community/contribute/donate/";
const ERROR_TEMPLATES: &str = "EXT:core/Resources/Private/Templates";

/// `['code' => $code]`, the reasons array of the error actions.
pub(crate) fn reasons(code: &str) -> Array {
    [("code", code)].into_iter().collect()
}

/// `pageNotFoundAction()`.
pub(crate) fn page_not_found(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    message: &str,
    reasons: Array,
) -> Result<Response, Error> {
    action(
        scope,
        request,
        404,
        (
            "Page Not Found",
            "The page did not exist or was inaccessible.",
        ),
        message,
        reasons,
    )
}

/// `accessDeniedAction()`.
pub(crate) fn access_denied(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    message: &str,
    reasons: Array,
) -> Result<Response, Error> {
    action(
        scope,
        request,
        403,
        (
            "Access Denied",
            "You do not have the necessary permissions to access this resource.",
        ),
        message,
        reasons,
    )
}

/// `internalErrorAction()`: requests from a `devIPmask` address get the exception instead.
pub(crate) fn internal_error(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    message: &str,
    reasons: Array,
) -> Result<Response, Error> {
    if is_request_from_dev_ip(scope, request) {
        return Err(Error::exception(1607585445, message));
    }
    action(
        scope,
        request,
        500,
        (
            "Internal Server Error",
            "An error occurred while processing your request. Please try again later.",
        ),
        message,
        reasons,
    )
}

/// `unavailableAction()`.
pub(crate) fn unavailable(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    message: &str,
    reasons: Array,
) -> Result<Response, Error> {
    if is_request_from_dev_ip(scope, request) {
        return Err(Error::exception(1518472181, message));
    }
    action(
        scope,
        request,
        503,
        (
            "Service Unavailable",
            "The application is currently down for maintenance. Please check back shortly.",
        ),
        message,
        reasons,
    )
}

fn is_request_from_dev_ip(scope: &Scope<'_>, request: &FrontendRequest<'_>) -> bool {
    let remote = request
        .normalized_params
        .as_ref()
        .map(|params| params.remote_address.as_str())
        .unwrap_or_default();
    crate::cmp_ip(remote, &scope.instance.sys_string("devIPmask"))
}

fn action(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    status: u16,
    (title, text): (&str, &str),
    message: &str,
    reasons: Array,
) -> Result<Response, Error> {
    if let Some(site) = request.site {
        // `getErrorHandler()`
        let configuration = site
            .error_handlers
            .get(&i64::from(status))
            .or_else(|| site.error_handlers.get(&0));
        if let Some(configuration) = configuration {
            let setting = |name: &str| {
                let value = configuration.get(name);
                value.and_then(typo3_site::Value::as_str)
            };
            let handler = match setting("errorHandler") {
                Some("PHP") => Some(handler_of_class(
                    setting("errorPhpClassFQCN").unwrap_or_default(),
                    status,
                )?),
                handler => handler,
            };
            match handler {
                Some("Fluid") => {
                    return fluid_page_error_handler(
                        scope,
                        status,
                        configuration,
                        message,
                        reasons,
                    );
                }
                Some("Page") => {
                    let source = configuration.get("errorContentSource");
                    let source = source.map(typo3_site::Value::to_php_string);
                    let source = source.unwrap_or_default();
                    return error_handler::page_content(scope, request, status, &source);
                }
                Some("LoginRedirect") => {
                    return error_handler::redirect_to_login(
                        scope,
                        request,
                        status,
                        configuration,
                        message,
                        &reasons,
                    );
                }
                _ => {}
            }
        }
    }
    if request
        .server
        .header_line("Accept")
        .contains("application/json")
    {
        let mut response = Response::new(status);
        response.headers.set(
            "Content-Type",
            vec!["application/json; charset=utf-8".to_string()],
        );
        response.body = format!("{{\"reason\":{}}}", json_string(message));
        return Ok(response);
    }
    let content = error_page(
        scope,
        title,
        &format!("{text} Reason: {message}"),
        0,
        status,
    )?;
    crate::middleware::csp::apply_to_response(scope, request, Response::html(&content, status, &[]))
}

/// The type of a class of the core. Other classes have no Rust code.
fn handler_of_class(class: &str, status: u16) -> Result<&'static str, Error> {
    if class.is_empty() {
        let message = "$className must be a non empty string.";
        return Err(Error::exception(1288965219, message));
    }
    if class.starts_with('\\') {
        let message = format!("$className \"{class}\" must not start with a backslash.");
        return Err(Error::exception(1420281366, message));
    }
    match class.strip_prefix("TYPO3\\CMS\\Core\\Error\\PageErrorHandler\\") {
        Some("PageContentErrorHandler") => Ok("Page"),
        Some("FluidPageErrorHandler") => Ok("Fluid"),
        Some("RedirectLoginErrorHandler") => Ok("LoginRedirect"),
        _ => Err(Error::unsupported(format!(
            "the page error handler {class} for the status {status}"
        ))),
    }
}

/// `json_encode()` with `JsonResponse::DEFAULT_JSON_FLAGS`.
fn json_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\u0022"),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '<' => out.push_str("\\u003C"),
            '>' => out.push_str("\\u003E"),
            '&' => out.push_str("\\u0026"),
            '\'' => out.push_str("\\u0027"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c if (c as u32) < 0x80 => out.push(c),
            c => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{unit:04x}"));
                }
            }
        }
    }
    out.push('"');
    out
}

/// `FluidPageErrorHandler::handlePageError()`.
fn fluid_page_error_handler(
    scope: &Scope<'_>,
    status: u16,
    configuration: &typo3_site::Array,
    message: &str,
    reasons: Array,
) -> Result<Response, Error> {
    let instance = scope.instance;
    let setting = |name: &str| {
        configuration
            .get(name)
            .and_then(typo3_site::Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let template = setting("errorFluidTemplate")
        .map(|file| {
            typo3_core::path::get_file_abs_file_name(
                &instance.environment,
                &instance.packages,
                &file,
            )
        })
        .filter(|path| !path.is_empty() && instance.environment.is_file(path))
        .ok_or_else(|| {
            Error::exception(
                1764510148,
                "FluidPageErrorHandler: Configured Fluid template file not found.",
            )
        })?;
    let (view, _) = view(scope)?;
    let paths = view.rendering_context().template_paths();
    let real = |path: String| {
        let absolute = typo3_core::path::get_file_abs_file_name(
            &instance.environment,
            &instance.packages,
            &path,
        );
        instance
            .environment
            .real_path(&absolute)
            .to_string_lossy()
            .into_owned()
    };
    if let Some(root) = setting("errorFluidTemplatesRootPath") {
        paths.set_template_root_paths(&[&real(root)]);
    }
    if let Some(root) = setting("errorFluidLayoutsRootPath") {
        paths.set_layout_root_paths(&[&real(root)]);
    }
    if let Some(root) = setting("errorFluidPartialsRootPath") {
        paths.set_partial_root_paths(&[&real(root)]);
    }
    paths.set_template_path_and_filename(
        &instance.environment.real_path(&template).to_string_lossy(),
    );
    let mut variables = Array::new();
    variables.insert("message", message);
    variables.insert("reasons", reasons);
    view.assign_multiple(&variables).map_err(fluid_error)?;
    let content = view.render(None).map_err(fluid_error)?;
    Ok(Response::html(&fluid_string(&content), status, &[]))
}

/// `ErrorPageController::errorAction()`.
pub(crate) fn error_page(
    scope: &Scope<'_>,
    title: &str,
    message: &str,
    error_code: i64,
    status: u16,
) -> Result<String, Error> {
    let instance = scope.instance;
    let (view, _) = view(scope)?;
    let templates = typo3_core::path::get_file_abs_file_name(
        &instance.environment,
        &instance.packages,
        ERROR_TEMPLATES,
    );
    view.rendering_context()
        .template_paths()
        .set_template_root_paths(&[&instance.environment.real_path(&templates).to_string_lossy()]);
    let copyright_year = format!(
        "1998-{}",
        crate::php::date::date("Y", scope.globals.exec_time, true)
    );
    let variables: Array = [
        ("message", Value::from(message)),
        ("title", Value::from(title)),
        ("httpStatusCode", Value::Int(i64::from(status))),
        ("errorCodeUrlPrefix", Value::from(URL_EXCEPTION)),
        ("donationUrl", Value::from(URL_DONATE)),
        ("errorCode", Value::Int(error_code)),
        (
            "requestId",
            Value::from(scope.globals.request_id.short.as_str()),
        ),
        ("copyrightYear", Value::from(copyright_year.as_str())),
    ]
    .into_iter()
    .collect();
    view.assign_multiple(&variables).map_err(fluid_error)?;
    let content = view.render(Some("ErrorPage/Error")).map_err(fluid_error)?;
    Ok(fluid_string(&content))
}

/// A view as `FluidViewFactory::create()` makes it, with the namespaces of the
/// `Configuration/Fluid/Namespaces.php` files of core and fluid.
fn view(scope: &Scope<'_>) -> Result<(TemplateView, RenderingContext), Error> {
    let registry = ViewHelperRegistry::standalone();
    let nonce = scope.globals.request_id.nonce.clone();
    registry.register(NonceViewHelper::CLASS, move || {
        Rc::new(NonceViewHelper {
            nonce: nonce.clone(),
        }) as Rc<dyn ViewHelper>
    });
    let context = RenderingContext::new(registry);
    let resolver = context.view_helper_resolver();
    resolver.add_namespace("f", Some("TYPO3\\CMS\\Fluid\\ViewHelpers"));
    resolver.add_namespace("core", Some("TYPO3\\CMS\\Core\\ViewHelpers"));
    context.set_template_paths(Rc::new(TemplatePaths::new()));
    context.set_controller_name("Default");
    context.set_controller_action(Some("Default"));
    let view = TemplateView::new(Some(context.clone()));
    Ok((view, context))
}

fn fluid_error(error: typo3_fluid::Exception) -> Error {
    Error::exception(
        error.code.max(0) as u64,
        format!("{}: {}", error.class, error.message),
    )
}

fn fluid_string(value: &Value) -> String {
    match value {
        Value::String(bytes) => String::from_utf8_lossy(bytes).into_owned(),
        other => crate::bridge::php_string(other),
    }
}

/// `TYPO3\CMS\Fluid\ViewHelpers\Security\NonceViewHelper`: the nonce of `RequestId`.
struct NonceViewHelper {
    nonce: String,
}

impl NonceViewHelper {
    const CLASS: &'static str = "TYPO3\\CMS\\Fluid\\ViewHelpers\\Security\\NonceViewHelper";
}

impl ViewHelper for NonceViewHelper {
    fn class_name(&self) -> &str {
        Self::CLASS
    }

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> typo3_fluid::Result<()> {
        arguments.register(ArgumentDefinition::new(
            "directive",
            "string",
            "Value of the CSP directive",
        ))?;
        arguments.register(
            ArgumentDefinition::new("scope", "string", "`inline` or `static`").default("inline"),
        )?;
        Ok(())
    }

    fn render(&self, _this: &Invocation) -> typo3_fluid::Result<Value> {
        Ok(Value::from(self.nonce.as_str()))
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}
