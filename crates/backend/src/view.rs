//! Fluid views of the backend (`FluidViewFactory` with `RenderingContextFactory` of
//! `typo3-fluid-typo3`) and the core `ErrorPageController`.

use std::cell::RefCell;
use std::rc::Rc;

use typo3_fluid::{TemplateView, Value};
use typo3_fluid_typo3::{
    BackendUser as ViewBackendUser, Configuration, Services, TemplatePathsArray,
};
use typo3_frontend::Instance;
use typo3_page_renderer::{
    ConsumableNonce, MetaTagManagerRegistry, PageRenderer, PageTitleProviderManager,
};
use typo3_php::Array;

use crate::Error;
use crate::application::RequestId;
use crate::instance::Backend;
use crate::php::{path, to_string};

pub(crate) fn fluid_error(error: typo3_fluid::Exception) -> Error {
    if typo3_fluid_typo3::is_unsupported(&error) {
        return Error::unsupported(error.message);
    }
    Error::exception(&error.class, error.code, error.message)
}

/// A new page renderer for the backend with the instance's resources and import maps.
pub(crate) fn page_renderer(instance: &Instance, backend: &Backend) -> Result<PageRenderer, Error> {
    PageRenderer::new(
        backend.resources.clone(),
        backend.import_maps.clone(),
        MetaTagManagerRegistry::with_default_managers(instance.packages.is_active("seo")),
    )
    .map_err(crate::page::page_renderer_error)
}

/// The `Configuration` of the ViewHelpers.
fn configuration(instance: &Instance, backend: &Backend) -> Configuration {
    let sys = |name: &str| path(&instance.system, &[name]).map(to_string);
    let features = match path(&instance.system, &["features"]) {
        Some(typo3_php::Value::Array(features)) => features
            .iter()
            .map(|(key, value)| (crate::php::key_string(key), value.to_bool()))
            .collect(),
        _ => indexmap::IndexMap::new(),
    };
    Configuration {
        ddmmyy: sys("ddmmyy").unwrap_or_else(|| "Y-m-d".into()),
        sitename: sys("sitename").unwrap_or_default(),
        features,
        namespaces: backend.fluid_namespaces.clone(),
        is_cli: backend.configuration.cli,
    }
}

/// What the ViewHelpers read of the backend request.
pub(crate) struct ViewRequest {
    pub site_url: String,
    pub site_path: String,
}

/// A view with TYPO3's ViewHelpers and the given root paths.
pub(crate) fn create_view(
    backend: &Backend,
    services: Services,
    paths: &TemplatePathsArray,
    request: Option<ViewRequest>,
) -> TemplateView {
    backend.icon_factory.flush_cache();
    let factory = typo3_fluid_typo3::RenderingContextFactory::new(Rc::new(services));
    // The view gets no request object: the ViewHelpers of the login screen read only the
    // resource request (icons) and the backend user's language, which are set directly.
    if let Some(request) = &request {
        backend
            .icon_factory
            .set_request(Some(typo3_page_renderer::Request {
                site_path: request.site_path.clone(),
                site_url: request.site_url.clone(),
                typoscript: None,
            }));
    }
    let context = factory.create(paths, None);
    TemplateView::new(Some(context))
}

/// The services of the views before anybody has signed in: the page renderer and the backend user
/// (`->user`) the labels are translated for.
pub(crate) fn services(
    instance: &Instance,
    backend: &Backend,
    page_renderer: Rc<RefCell<PageRenderer>>,
    user: Option<Array>,
    exec_time: i64,
) -> Services {
    Services {
        environment: instance.environment.clone(),
        packages: instance.packages.clone(),
        configuration: configuration(instance, backend),
        tca: backend.tca.clone(),
        localization: backend.localization.clone(),
        resources: backend.resources.clone(),
        icon_factory: backend.icon_factory.clone(),
        page_renderer,
        page_titles: Rc::new(RefCell::new(PageTitleProviderManager::new(
            instance.packages.is_active("seo"),
        ))),
        flash_messages: Rc::new(typo3_fluid_typo3::messaging::FlashMessageService::new()),
        exec_time,
        timezone: "UTC".into(),
        frontend_user: Default::default(),
        backend_user: user.map(|user| ViewBackendUser {
            user,
            user_groups: Vec::new(),
        }),
        backend_uri_builder: None,
        link_factory: None,
        content_object_renderer: None,
        connection: Some(instance.connection.clone()),
    }
}

pub(crate) fn root_paths(
    templates: &str,
    partials: Option<&str>,
    layouts: Option<&str>,
) -> TemplatePathsArray {
    TemplatePathsArray {
        template_root_paths: vec![(0, templates.into())],
        partial_root_paths: partials.map(|p| vec![(0, p.into())]).unwrap_or_default(),
        layout_root_paths: layouts.map(|p| vec![(0, p.into())]).unwrap_or_default(),
    }
}

pub(crate) fn value_string(value: &Value) -> String {
    match value {
        Value::String(bytes) => String::from_utf8_lossy(bytes).into_owned(),
        other => to_string(other),
    }
}

/// `ErrorPageController::errorAction()`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn error_page(
    instance: &Instance,
    backend: &Backend,
    request_id: &RequestId,
    exec_time: i64,
    title: &str,
    message: &str,
    error_code: i64,
    status: u16,
) -> Result<String, Error> {
    let mut renderer = page_renderer(instance, backend)?;
    renderer.set_nonce(Some(ConsumableNonce::new(request_id.nonce.clone())));
    let renderer = Rc::new(RefCell::new(renderer));
    let view = create_view(
        backend,
        services(instance, backend, renderer, None, exec_time),
        &root_paths("EXT:core/Resources/Private/Templates", None, None),
        None,
    );
    let variables: Array = [
        ("message", Value::from(message)),
        ("title", Value::from(title)),
        ("httpStatusCode", Value::Int(i64::from(status))),
        (
            "errorCodeUrlPrefix",
            Value::from("https://typo3.org/go/exception/CMS/"),
        ),
        (
            "donationUrl",
            Value::from("https://typo3.org/community/contribute/donate/"),
        ),
        ("errorCode", Value::Int(error_code)),
        ("requestId", Value::from(request_id.short.as_str())),
        (
            "copyrightYear",
            Value::from(format!("1998-{}", crate::php::date("Y", exec_time))),
        ),
    ]
    .into_iter()
    .collect();
    view.assign_multiple(&variables).map_err(fluid_error)?;
    let content = view.render(Some("ErrorPage/Error")).map_err(fluid_error)?;
    Ok(value_string(&content))
}

/// `BackendViewFactory::create()`: a view with the templates, partials and layouts of the
/// packages (EXT:backend first), the request of the shell and the backend user.
pub(crate) fn create_backend_view(
    shell: &crate::shell::Shell<'_, '_>,
    page_renderer: Rc<RefCell<PageRenderer>>,
    packages: &[String],
) -> Result<TemplateView, Error> {
    shell.scope.backend.icon_factory.flush_cache();
    create_backend_view_keeping_icons(shell, page_renderer, packages)
}

/// [`create_backend_view()`] for a further view of the request: the icon instances the request
/// created stay shared (`IconFactory::$iconCache`), as upstream.
pub(crate) fn create_backend_view_keeping_icons(
    shell: &crate::shell::Shell<'_, '_>,
    page_renderer: Rc<RefCell<PageRenderer>>,
    packages: &[String],
) -> Result<TemplateView, Error> {
    let instance = shell.scope.instance;
    let services = view_services(shell, page_renderer, shell.flash_messages.clone());
    let mut paths = TemplatePathsArray::default();
    for (index, package) in packages.iter().enumerate() {
        let Some(package) = instance
            .packages
            .active
            .iter()
            .find(|candidate| candidate.composer_name.as_deref() == Some(package.as_str()))
        else {
            return Err(Error::exception(
                "TYPO3\\CMS\\Core\\Package\\Exception\\UnknownPackageException",
                1166546734,
                format!("Package \"{package}\" is not available."),
            ));
        };
        let index = index as i64;
        paths.template_root_paths.push((
            index,
            format!("{}Resources/Private/Templates", package.path),
        ));
        paths
            .layout_root_paths
            .push((index, format!("{}Resources/Private/Layouts", package.path)));
        paths
            .partial_root_paths
            .push((index, format!("{}Resources/Private/Partials", package.path)));
    }
    let factory = view_factory(shell, services);
    let context = factory.create(&paths, Some(fluid_request(shell.request)));
    context.set_attribute(Rc::new(typo3_fluid_typo3::resource::Files(
        crate::fal::view_files_without_user(shell),
    )));
    Ok(TemplateView::new(Some(context)))
}

/// `ViewFactoryInterface::create()` for a part of the page of the request.
pub(crate) fn create_view_of_paths(
    shell: &crate::shell::Shell<'_, '_>,
    paths: &TemplatePathsArray,
) -> TemplateView {
    let services = view_services(shell, shell.renderer.clone(), shell.flash_messages.clone());
    let factory = view_factory(shell, services);
    let request = Some(fluid_request(shell.request));
    TemplateView::new(Some(factory.create(paths, request)))
}

/// `ViewFactoryInterface::create()` without template paths, for a view with links to content.
pub(crate) fn create_content_view(
    shell: &crate::shell::Shell<'_, '_>,
    links: Rc<dyn typo3_fluid_typo3::context::LinkFactory>,
) -> Result<TemplateView, Error> {
    let services = view_services(shell, shell.renderer.clone(), shell.flash_messages.clone());
    let mut services = Rc::into_inner(services).expect("services of this view");
    services.link_factory = Some(links);
    let factory = view_factory(shell, Rc::new(services));
    let request = Some(fluid_request(shell.request));
    let context = factory.create(&TemplatePathsArray::default(), request);
    Ok(TemplateView::new(Some(context)))
}

/// `RenderingContextFactory` with the ViewHelpers of the extensions.
pub(crate) fn view_factory(
    shell: &crate::shell::Shell<'_, '_>,
    services: Rc<Services>,
) -> typo3_fluid_typo3::RenderingContextFactory {
    let factory = typo3_fluid_typo3::RenderingContextFactory::new(services);
    let extensions = shell.scope.instance.extbase();
    extensions
        .registry
        .register_view_helpers(factory.registry());
    crate::view_helpers::sanitize::register(shell, factory.registry());
    crate::view_helpers::transform::register(factory.registry());
    crate::typoscript::view::register(factory.registry());
    factory
}

/// The services of the views of a logged-in user.
pub(crate) fn view_services(
    shell: &crate::shell::Shell<'_, '_>,
    page_renderer: Rc<RefCell<PageRenderer>>,
    flash_messages: Rc<typo3_fluid_typo3::messaging::FlashMessageService>,
) -> Rc<Services> {
    let scope = shell.scope;
    let instance = scope.instance;
    let backend = scope.backend;
    let (user, groups) = {
        let user = scope.user.borrow();
        match user.as_ref() {
            Some(user) => (
                user.user.clone(),
                user.user_groups_uid
                    .iter()
                    .filter_map(|uid| user.user_groups.get(uid).cloned())
                    .collect(),
            ),
            None => (None, Vec::new()),
        }
    };
    Rc::new(Services {
        environment: instance.environment.clone(),
        packages: instance.packages.clone(),
        configuration: configuration(instance, backend),
        tca: backend.tca.clone(),
        localization: backend.localization.clone(),
        resources: backend.resources.clone(),
        icon_factory: backend.icon_factory.clone(),
        page_renderer,
        page_titles: Rc::new(RefCell::new(PageTitleProviderManager::new(
            instance.packages.is_active("seo"),
        ))),
        flash_messages,
        exec_time: scope.globals.exec_time,
        timezone: backend.configuration.system_information.timezone.clone(),
        frontend_user: Default::default(),
        backend_user: user.map(|user| ViewBackendUser {
            user,
            user_groups: groups,
        }),
        backend_uri_builder: Some(Rc::new(shell.uri.clone())),
        link_factory: shell.content_links.borrow().clone(),
        content_object_renderer: None,
        connection: Some(instance.connection.clone()),
    })
}

/// The request the ViewHelpers see.
pub(crate) fn fluid_request(
    request: &crate::application::BackendRequest,
) -> typo3_fluid_typo3::Request {
    typo3_fluid_typo3::Request {
        application_type: typo3_fluid_typo3::ApplicationType::Backend,
        uri: request.server.uri.to_string(),
        query_params: request.query.clone(),
        parsed_body: request.body.clone(),
        normalized_params: typo3_fluid_typo3::NormalizedParams {
            request_uri: request.normalized_params.request_uri.clone(),
            site_url: request.normalized_params.site_url.clone(),
            site_path: request.normalized_params.site_path.clone(),
        },
        site: None,
        language: None,
        page_id: None,
        page_arguments: Array::new(),
        route: request
            .route
            .as_ref()
            .map(|result| result.route.identifier.clone()),
        module: request
            .route
            .as_ref()
            .and_then(|result| result.route.module.clone()),
        typoscript: None,
    }
}
