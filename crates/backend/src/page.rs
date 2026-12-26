//! `PageRendererBackendSetupTrait` and the backend settings of the page renderer.

use indexmap::IndexMap;
use typo3_page_renderer::{BackendSettings, CssOptions, Locale as PageLocale, PageRenderer};
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::php::{path, to_string};
use crate::routing::ReferenceType;
use crate::uri_builder::UriBuilder;

pub(crate) fn page_renderer_error(error: typo3_page_renderer::Error) -> Error {
    Error::exception(error.class, error.code, error.message)
}

/// The resource request of a backend request.
pub(crate) fn resource_request(request: &BackendRequest) -> typo3_page_renderer::Request {
    typo3_page_renderer::Request {
        site_path: request.normalized_params.site_path.clone(),
        site_url: request.normalized_params.site_url.clone(),
        typoscript: None,
    }
}

/// `setUpBasicPageRendererForBackend()`.
pub(crate) fn set_up_basic_page_renderer(
    scope: &Scope<'_>,
    request: &BackendRequest,
    renderer: &mut PageRenderer,
    locale_name: &str,
) -> Result<(), Error> {
    let locale = PageLocale::new(locale_name);
    let right_to_left = locale.right_to_left;
    let lang = locale.name.clone();
    renderer.set_language(locale);
    let mut user = scope.user.borrow_mut();
    if let Some(user) = user.as_mut().filter(|user| user.is_logged_in()) {
        // setDefaultHtmlTag() with getThemeAndColorSchemeHtmlTagAttributes()
        let mut attributes = vec![("lang".to_string(), lang)];
        if right_to_left {
            attributes.push(("dir".into(), "rtl".into()));
        }
        let ts_config = user.ts_config(&scope.auth())?;
        let field = |name: &str| path(&ts_config, &["setup.", "fields.", name]).map(to_string);
        let disabled = |name: &str| {
            path(
                &ts_config,
                &["setup.", "fields.", &format!("{name}."), "disabled"],
            )
            .map(to_string)
            .unwrap_or_else(|| "0".into())
                == "1"
        };
        let uc = |name: &str| {
            user.uc
                .get(&Key::from(name))
                .filter(|value| !value.is_null())
                .map(to_string)
        };
        let mut theme = uc("theme")
            .or_else(|| field("theme"))
            .unwrap_or_else(|| "fresh".into());
        if disabled("theme") {
            theme = field("theme").unwrap_or_else(|| "fresh".into());
        }
        if theme != "modern" {
            attributes.push(("data-theme".into(), theme));
        }
        let mut scheme = uc("colorScheme")
            .or_else(|| field("colorScheme"))
            .unwrap_or_else(|| "auto".into());
        if disabled("colorScheme") {
            scheme = field("colorScheme").unwrap_or_else(|| "light".into());
        }
        if scheme != "auto" {
            attributes.push(("data-color-scheme".into(), scheme));
        }
        let attributes: Vec<String> = attributes
            .iter()
            .filter(|(_, value)| !value.is_empty())
            .map(|(name, value)| {
                format!(
                    "{}=\"{}\"",
                    name.to_ascii_lowercase(),
                    crate::php::htmlspecialchars(value)
                )
            })
            .collect();
        renderer.set_html_tag(&format!("<html {}>", attributes.join(" ")));
    }
    drop(user);
    renderer
        .set_meta_tag(
            "name",
            "viewport",
            "width=device-width, initial-scale=1",
            &Array::new(),
            false,
        )
        .map_err(page_renderer_error)?;
    let favicon = scope
        .backend
        .backend_extension_configuration()
        .get(&Key::from("backendFavicon"))
        .map(to_string)
        .filter(|favicon| !favicon.is_empty())
        .unwrap_or_else(|| "EXT:backend/Resources/Public/Icons/favicon.ico".into());
    renderer.set_fav_icon(&system_resource_uri(scope, request, &favicon)?);
    if request.has_nonce {
        renderer.set_nonce(Some(scope.nonce.borrow().clone()));
        renderer.set_apply_nonce_hint(true);
    }
    load_stylesheets(scope, renderer)
}

/// `PathUtility::getSystemResourceUri()`.
pub(crate) fn system_resource_uri(
    scope: &Scope<'_>,
    request: &BackendRequest,
    identifier: &str,
) -> Result<String, Error> {
    let resources = &scope.backend.resources;
    let resource = resources
        .create_public_resource(identifier)
        .map_err(page_renderer_error)?;
    resources
        .generate_uri(
            &resource,
            Some(&resource_request(request)),
            &Default::default(),
        )
        .map_err(page_renderer_error)
}

/// `loadStylesheets()`: the files and folders of `BE.stylesheets`.
fn load_stylesheets(scope: &Scope<'_>, renderer: &mut PageRenderer) -> Result<(), Error> {
    let Some(Value::Array(stylesheets)) = scope.backend.be(&["stylesheets"]) else {
        return Ok(());
    };
    let environment = &scope.instance.environment;
    for stylesheet in stylesheets.values() {
        let identifier = to_string(stylesheet);
        let Some((package, relative)) = package_resource(scope, &identifier) else {
            continue;
        };
        let absolute = format!("{}{relative}", package.path);
        let real = environment.real_path(&absolute);
        let prefix = match &package.composer_name {
            Some(name) => format!("PKG:{name}:"),
            None => format!("EXT:{}/", package.key),
        };
        if real.is_dir() {
            let mut files: Vec<String> = std::fs::read_dir(&real)
                .map(|entries| {
                    entries
                        .filter_map(|entry| entry.ok())
                        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
                        .map(|entry| entry.file_name().to_string_lossy().into_owned())
                        .filter(|name| name.to_lowercase().ends_with(".css"))
                        .collect()
                })
                .unwrap_or_default();
            files.sort();
            for file in files {
                let relative = format!("{}/{file}", relative.trim_end_matches('/'));
                renderer
                    .add_css_file(
                        format!("{prefix}{relative}").as_str(),
                        CssOptions::default(),
                    )
                    .map_err(page_renderer_error)?;
            }
        } else if real.exists() {
            renderer
                .add_css_file(
                    format!("{prefix}{relative}").as_str(),
                    CssOptions::default(),
                )
                .map_err(page_renderer_error)?;
        }
    }
    Ok(())
}

/// `SystemResourceIdentifierFactory::create()` for package resources ("EXT:" and "PKG:").
fn package_resource<'a>(
    scope: &'a Scope<'_>,
    identifier: &str,
) -> Option<(&'a typo3_core::Package, String)> {
    let packages = &scope.instance.packages.active;
    if let Some(rest) = identifier.strip_prefix("EXT:") {
        let (key, relative) = rest.split_once('/')?;
        let package = packages.iter().find(|package| package.key == key)?;
        return Some((package, relative.to_string()));
    }
    if let Some(rest) = identifier.strip_prefix("PKG:") {
        let (name, relative) = rest.split_once(':')?;
        let package = packages
            .iter()
            .find(|package| package.composer_name.as_deref() == Some(name))?;
        return Some((package, relative.to_string()));
    }
    None
}

/// The settings `renderMainJavaScriptLibraries()` adds for the backend.
pub(crate) fn backend_settings(
    scope: &Scope<'_>,
    request: &BackendRequest,
    locale_name: &str,
) -> Result<BackendSettings, Error> {
    let builder = UriBuilder::new(scope, request);
    let logged_in = scope
        .user
        .borrow()
        .as_ref()
        .is_some_and(crate::authentication::BackendUser::is_logged_in);
    let mut ajax_urls = Array::new();
    for route in scope.backend.router.routes() {
        if !logged_in && !route.is_public() {
            continue;
        }
        if route.ajax {
            let uri = builder.build_uri_from_route(
                &route.identifier,
                &Array::new(),
                ReferenceType::AbsolutePath,
            )?;
            let identifier = route
                .identifier
                .strip_prefix("ajax_")
                .unwrap_or(&route.identifier);
            ajax_urls.insert(identifier, uri);
        }
    }
    let mut virtual_imports = IndexMap::new();
    if scope.backend.router.route("language_domain").is_some() {
        let parameters: Array = [
            ("locale", Value::from(locale_name)),
            (
                "cacheBustInfix",
                Value::from(
                    scope
                        .backend
                        .configuration
                        .javascript_language_domain_cache_identifier
                        .as_str(),
                ),
            ),
            ("domain", Value::from("__DOMAIN__")),
        ]
        .into_iter()
        .collect();
        let path = builder.build_uri_from_route(
            "language_domain",
            &parameters,
            ReferenceType::AbsolutePath,
        )?;
        virtual_imports.insert("labels/".to_string(), path.replace("__DOMAIN__", ""));
    }
    Ok(BackendSettings {
        ajax_urls,
        icon_cache_identifier: sha1_hex(
            &scope.backend.configuration.backend_icons_cache_identifier,
        ),
        virtual_imports,
    })
}

pub(crate) fn sha1_hex(text: &str) -> String {
    use sha1::{Digest, Sha1};
    Sha1::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// `$GLOBALS['TYPO3_CONF_VARS']['SYS']['sitename']`.
pub(crate) fn sitename(scope: &Scope<'_>) -> String {
    path(&scope.instance.system, &["sitename"])
        .map(to_string)
        .unwrap_or_default()
}
