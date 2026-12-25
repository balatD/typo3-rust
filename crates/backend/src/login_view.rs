//! What the login form shares with the forms to reset a password: the language of the browser,
//! `AuthenticationStyleInformation` and the layout "Login".

use std::cell::RefCell;
use std::rc::Rc;

use typo3_frontend::Response;
use typo3_localization::Locale;
use typo3_page_renderer::PageRenderer;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::controller::localization_error;
use crate::page::{backend_settings, page_renderer_error, resource_request, system_resource_uri};
use crate::php::{htmlspecialchars, strip_tags, to_string};
use crate::shell::Shell;
use crate::uri_builder::UriBuilder;
use crate::view::{create_view, fluid_error, root_paths, services, value_string};

/// The language of the browser for the labels, also in views.
pub(crate) fn use_browser_language(scope: &Scope<'_>, request: &BackendRequest) {
    let accept = request.server.server_params.get("HTTP_ACCEPT_LANGUAGE");
    let locales = &scope.backend.localization.locales;
    let preferred = locales.preferred_client_language(accept.map_or("", String::as_str));
    if let Some(user) = scope.user.borrow_mut().as_mut() {
        user.user
            .get_or_insert_with(Array::new)
            .insert("lang", preferred.as_str());
    }
    *scope.language.borrow_mut() = preferred;
}

/// `$GLOBALS['BE_USER']->user`.
pub(crate) fn user_record(scope: &Scope<'_>) -> Option<Array> {
    let user = scope.user.borrow();
    user.as_ref().and_then(|user| user.user.clone())
}

/// A setting of `EXTENSIONS.backend`.
fn setting(scope: &Scope<'_>, name: &str) -> String {
    let configuration = scope.backend.backend_extension_configuration();
    let value = configuration.get(&Key::from(name));
    value.map(to_string).unwrap_or_default()
}

/// `getFooterNote()`.
pub(crate) fn footnote(scope: &Scope<'_>) -> String {
    strip_tags(setting(scope, "loginFootnote").trim())
}

/// `getBackgroundImageStyles()` and `getHighlightColorStyles()`.
pub(crate) fn add_styles(scope: &Scope<'_>, request: &BackendRequest, renderer: &mut PageRenderer) {
    let background = setting(scope, "loginBackgroundImage");
    if !background.is_empty()
        && let Ok(uri) = system_resource_uri(scope, request, &background)
    {
        let styles = format!(
            "\n            .typo3-login-carousel-control.right,\n            .typo3-login-carousel-control.left,\n            .card-login {{ border: 0; }}\n            .typo3-login {{ background-image: url(\"{}\"); }}\n            .typo3-login-footnote {{ background-color: #000000; color: #ffffff; }}\n        ",
            sanitize_css_variable_value(&uri)
        );
        renderer.add_css_inline_block("loginBackgroundImage", &styles, false, true);
    }
    let highlight = setting(scope, "loginHighlightColor");
    if !highlight.is_empty() {
        let c = sanitize_css_variable_value(&highlight);
        let styles = format!(
            "\n            .typo3-login {{\n                --typo3-login-highlight: {c};\n            }}\n            .btn-login {{\n                --typo3-btn-color: #fff;\n                --typo3-btn-bg: {c};\n                --typo3-btn-border-color: hsl(from {c} h s calc(l - 5));\n                --typo3-btn-hover-color: #fff;\n                --typo3-btn-hover-bg: hsl(from {c} h s calc(l - 3));\n                --typo3-btn-hover-border-color: hsl(from {c} h s calc(l - 8));\n                --typo3-btn-focus-color: #fff;\n                --typo3-btn-focus-bg: hsl(from {c} h s calc(l - 6));\n                --typo3-btn-focus-border-color: hsl(from {c} h s calc(l - 11));\n                --typo3-btn-disabled-color: #fff;\n                --typo3-btn-disabled-bg: {c};\n                --typo3-btn-disabled-border-color: hsl(from {c} h s calc(l - 5));\n            }}\n            .card-login .card-footer {{ border-color: {c}; }}\n        "
        );
        renderer.add_css_inline_block("loginHighlightColor", &styles, false, true);
    }
}

/// `GeneralUtility::sanitizeCssVariableValue()`.
fn sanitize_css_variable_value(value: &str) -> String {
    htmlspecialchars(&value.replace(['{', '}', '\n', '\r'], ""))
}

/// The page with a template of the layout "Login".
pub(crate) fn render(
    scope: &Scope<'_>,
    request: &BackendRequest,
    mut renderer: PageRenderer,
    locale: &Locale,
    template: &str,
    variables: &Array,
) -> Result<Response, Error> {
    let localization = &scope.backend.localization;
    let language =
        localization.create_language_service(typo3_localization::LocaleArgument::Locale(locale));
    let logo = crate::view_helpers::LoginLogo::markup(
        &scope.backend.resources,
        &resource_request(request),
        &setting(scope, "loginLogo"),
        &setting(scope, "loginLogoAlt"),
        &language
            .sl("LLL:EXT:backend/Resources/Private/Language/locallang_login.xlf:typo3.altText")
            .map_err(localization_error)?,
    )?;
    renderer.set_backend(backend_settings(scope, request, locale.name())?);
    let renderer = Rc::new(RefCell::new(renderer));
    let mut services = services(
        scope.instance,
        scope.backend,
        renderer.clone(),
        Some(user_record(scope).unwrap_or_default()),
        scope.globals.exec_time,
    );
    services.backend_uri_builder = Some(Rc::new(UriBuilder::new(scope, request).detached()?));
    let view = create_view(
        scope.backend,
        services,
        &root_paths(
            "EXT:backend/Resources/Private/Templates",
            Some("EXT:backend/Resources/Private/Partials"),
            Some("EXT:backend/Resources/Private/Layouts"),
        ),
        Some(crate::view::ViewRequest {
            site_url: request.normalized_params.site_url.clone(),
            site_path: request.normalized_params.site_path.clone(),
        }),
    );
    let context = view.rendering_context();
    let resolver = context.view_helper_resolver();
    let registry = resolver.registry();
    crate::view_helpers::register(registry, logo);
    if matches!(variables.get(&Key::from("loginNewsItems")), Some(Value::Array(news)) if !news.is_empty())
    {
        let shell = Shell::new(scope, request)?;
        crate::view_helpers::sanitize::register(&shell, registry);
        crate::view_helpers::transform::links(&shell)?.register(registry);
    }
    view.assign_multiple(variables).map_err(fluid_error)?;
    let content = view.render(Some(template)).map_err(fluid_error)?;
    let mut renderer = renderer.borrow_mut();
    renderer.set_body_content(&format!("<body>{}", value_string(&content)));
    let html = renderer
        .render(&resource_request(request))
        .map_err(page_renderer_error)?;
    if let Some(nonce) = renderer.nonce() {
        *scope.nonce.borrow_mut() = nonce.clone();
    }
    Ok(Response::html(&html, 200, &[]))
}
