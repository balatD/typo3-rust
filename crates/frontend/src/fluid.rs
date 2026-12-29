//! Fluid in the frontend: the services of TYPO3's ViewHelpers (`typo3-fluid-typo3`) for a
//! page request, and the bridge through which ViewHelpers call back into content rendering
//! (`f:cObject`, typolink, `f:format.html`, `f:render.record`).
//!
//! A view renders while its content object renderer waits, so the renderer hands its
//! request state over to the bridge for that time; callbacks of the view render with it and
//! the renderer takes it back afterwards. Views nest (a content element inside a page view),
//! hence a stack.

use std::cell::RefCell;
use std::rc::Rc;

use typo3_fluid_typo3::{
    Configuration, ContentObjectRenderer as ContentObjectService, LinkFactory, LinkResult,
    RenderingContextFactory, Services as ViewServices,
};
use typo3_php::{Array as PhpArray, Value as PhpValue};
use typo3_typoscript::{ArrayValue, TypoScriptArray};

use crate::bridge::{php_array, php_value};
use crate::html_view_helpers::{SANITIZE, SanitizeHtml, TRANSFORM, TransformHtml};
use crate::instance::Instance;
use crate::services::Services;
use crate::{Array, ContentObjectRenderer, Error, Request, Value};

/// `getLabelsFromResource()` of the page renderer's language.
pub struct Labels {
    pub localization: Rc<typo3_localization::Localization>,
}

impl typo3_page_renderer::LabelLoader for Labels {
    fn labels(&self, file_reference: &str, locale: &typo3_page_renderer::Locale) -> PhpArray {
        let locale = self.localization.locales.create_locale(&locale.name, None);
        let language = self
            .localization
            .create_language_service(typo3_localization::LocaleArgument::Locale(&locale));
        language
            .labels_from_resource(file_reference)
            .unwrap_or_default()
            .into_iter()
            .map(|(key, label)| (key, label.map_or(PhpValue::Null, PhpValue::from)))
            .collect()
    }
}

/// What all page requests of an instance share: translations, icons and the ViewHelper
/// namespaces.
pub(crate) struct FluidInstance {
    pub localization: Rc<typo3_localization::Localization>,
    pub icon_factory: Rc<typo3_fluid_typo3::icon::IconFactory>,
    pub configuration: Configuration,
}

impl FluidInstance {
    pub(crate) fn new(instance: &Instance) -> Result<Self, Error> {
        let system = &instance.system;
        let path = |p: &[&str]| crate::bridge::php_path(system, p);
        let mut configuration = typo3_localization::Configuration::default();
        if let Some(PhpValue::Array(user)) = path(&["localization", "locales", "user"]) {
            configuration.user_locales = user
                .iter()
                .map(|(key, name)| {
                    (
                        crate::instance::key_string(key),
                        crate::bridge::php_string(name),
                    )
                })
                .collect();
        }
        if let Some(PhpValue::Array(dependencies)) =
            path(&["localization", "locales", "dependencies"])
        {
            configuration.locale_dependencies = dependencies.clone();
        }
        let localization = Rc::new(typo3_localization::Localization::new(
            instance.environment.clone(),
            instance.packages.clone(),
            String::new(),
            configuration,
        ));
        let tca = instance.shared_tca.clone();
        let registry = typo3_fluid_typo3::icon::IconRegistry::new(
            &instance.environment,
            &instance.packages,
            &tca,
            &tca.table_names(),
        )
        .map_err(fluid_error)?;
        let icon_factory = Rc::new(typo3_fluid_typo3::icon::IconFactory::new(
            registry,
            typo3_fluid_typo3::icon::IconFactoryConfiguration::default(),
            instance.resources.clone(),
            instance.packages.clone(),
            tca,
        ));
        let configured_namespaces = match path(&["fluid", "namespaces"]) {
            Some(PhpValue::Array(namespaces)) => namespaces
                .iter()
                .map(|(key, list)| {
                    let list = match list {
                        PhpValue::Array(list) => {
                            list.values().map(crate::bridge::php_string).collect()
                        }
                        other => vec![crate::bridge::php_string(other)],
                    };
                    (crate::instance::key_string(key), list)
                })
                .collect(),
            _ => indexmap::IndexMap::new(),
        };
        let features = match path(&["features"]) {
            Some(PhpValue::Array(features)) => features
                .iter()
                .map(|(key, value)| (crate::instance::key_string(key), value.to_bool()))
                .collect(),
            _ => indexmap::IndexMap::new(),
        };
        let sys = |name: &str| path(&[name]).map(crate::bridge::php_string);
        Ok(Self {
            localization,
            icon_factory,
            configuration: Configuration {
                ddmmyy: sys("ddmmyy").unwrap_or_else(|| "Y-m-d".into()),
                sitename: sys("sitename").unwrap_or_default(),
                features,
                namespaces: typo3_fluid_typo3::context::fluid_namespaces(
                    &instance.packages,
                    &configured_namespaces,
                ),
                is_cli: false,
            },
        })
    }
}

/// A view that is being rendered: the request state of its renderer and the renderer's data
/// (`currentContentObject`).
struct Frame {
    request: Rc<RefCell<Request>>,
    data: Array,
    current_record: String,
}

/// The views being rendered, innermost last.
#[derive(Default)]
pub(crate) struct Bridge {
    frames: RefCell<Vec<Frame>>,
}

impl Bridge {
    fn current(&self) -> Result<(Rc<RefCell<Request>>, Array, String), Error> {
        self.frames
            .borrow()
            .last()
            .map(|frame| {
                (
                    frame.request.clone(),
                    frame.data.clone(),
                    frame.current_record.clone(),
                )
            })
            .ok_or_else(|| Error::unsupported("content rendering outside of a frontend view"))
    }
}

/// The Fluid side of a page request: the rendering context factory with TYPO3's
/// ViewHelpers and the bridge back to content rendering.
pub(crate) struct FluidServices {
    pub factory: Rc<RenderingContextFactory>,
    bridge: Rc<Bridge>,
    /// The request of the views, created once.
    request: typo3_fluid_typo3::Request,
}

impl FluidServices {
    pub(crate) fn new(
        services: &Services,
        shared: &FluidInstance,
        request: &Request,
    ) -> Result<Self, Error> {
        let bridge = Rc::new(Bridge::default());
        let callbacks = Rc::new(Callbacks {
            bridge: bridge.clone(),
        });
        let view_services = Rc::new(ViewServices {
            environment: services.environment.clone(),
            packages: services.packages.clone(),
            configuration: shared.configuration.clone(),
            tca: services.tca.clone(),
            localization: shared.localization.clone(),
            resources: services.resources.clone(),
            icon_factory: shared.icon_factory.clone(),
            page_renderer: services.page_renderer.clone(),
            page_titles: services.page_titles.clone(),
            flash_messages: Rc::new(crate::extbase::flash_messages(services, request)),
            exec_time: request.exec_time,
            timezone: services.time_zone(),
            frontend_user: {
                let user = request.frontend_user.as_ref().map(|user| user.borrow());
                typo3_fluid_typo3::FrontendUser {
                    id: user.as_ref().map_or(0, |user| user.user_id()),
                    group_ids: services.context.frontend_user.group_ids.clone(),
                    group_names: user.map(|user| user.group_names()).unwrap_or_default(),
                }
            },
            backend_user: None,
            backend_uri_builder: None,
            link_factory: Some(callbacks.clone()),
            content_object_renderer: Some(callbacks.clone()),
            connection: Some(services.connection.clone()),
        });
        let factory = Rc::new(RenderingContextFactory::new(view_services));
        let view_request = view_request(services, request);
        let links = (
            callbacks.clone() as Rc<dyn LinkFactory>,
            view_request.clone(),
        );
        factory.registry().register(TRANSFORM, move || {
            Rc::new(TransformHtml {
                links: Some(links.clone()),
            }) as Rc<dyn typo3_fluid::ViewHelper>
        });
        let sanitize = Rc::new(move |content: &str, build: &str| {
            callbacks.with_renderer(|renderer| {
                let build = ("build".to_string(), ArrayValue::Value(build.into()));
                renderer.html_sanitize(content, &[build].into_iter().collect())
            })
        });
        factory.registry().register(SANITIZE, move || {
            Rc::new(SanitizeHtml(sanitize.clone())) as Rc<dyn typo3_fluid::ViewHelper>
        });
        services
            .extbase_settings
            .registry
            .register_view_helpers(factory.registry());
        Ok(Self {
            factory,
            bridge,
            request: view_request,
        })
    }

    /// The FAL of the request for the views.
    pub(crate) fn files(
        &self,
        fal: Rc<crate::fal::FrontendFal>,
    ) -> Rc<dyn typo3_fluid_typo3::resource::FalProvider> {
        Rc::new(ViewFiles {
            fal,
            bridge: self.bridge.clone(),
        })
    }

    pub(crate) fn view_request(&self) -> typo3_fluid_typo3::Request {
        self.request.clone()
    }

    /// Runs `f` with the request state of the view that is being rendered.
    pub(crate) fn with_current_request<T>(
        &self,
        f: impl FnOnce(&mut Request) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let (request, _, _) = self.bridge.current()?;
        let mut request = request
            .try_borrow_mut()
            .map_err(|_| Error::unsupported("nested content rendering of one view"))?;
        f(&mut request)
    }
}

/// The request as the ViewHelpers see it.
fn view_request(services: &Services, request: &Request) -> typo3_fluid_typo3::Request {
    let params = &request.normalized_params;
    typo3_fluid_typo3::Request {
        application_type: typo3_fluid_typo3::ApplicationType::Frontend,
        uri: params.request_url.clone(),
        query_params: php_array(&request.query_params),
        parsed_body: (!request.parsed_body.is_empty()).then(|| php_array(&request.parsed_body)),
        normalized_params: typo3_fluid_typo3::NormalizedParams {
            request_uri: params.request_uri.clone(),
            site_url: params.site_url.clone(),
            site_path: params.site_path.clone(),
        },
        site: services.site.clone(),
        language: services.language.clone(),
        page_id: Some(request.page.id),
        page_arguments: services
            .page_arguments
            .as_ref()
            .map(|arguments| crate::bridge::site_to_php_array(arguments.route_arguments()))
            .unwrap_or_default(),
        route: None,
        module: None,
        typoscript: Some(typo3_fluid_typo3::FrontendTypoScript {
            setup: Rc::new(
                request
                    .setup
                    .as_ref()
                    .map(crate::bridge::typoscript_to_php)
                    .unwrap_or_default(),
            ),
            settings: Rc::new(
                request
                    .settings
                    .as_ref()
                    .map(crate::bridge::typoscript_to_php)
                    .unwrap_or_default(),
            ),
            config: Rc::new(crate::bridge::typoscript_to_php(&request.config)),
        }),
    }
}

impl Services {
    /// The Fluid services of the request, created on first use.
    pub(crate) fn fluid(&self, request: &Request) -> Result<Rc<FluidServices>, Error> {
        if let Some(fluid) = self.fluid.get() {
            return Ok(fluid.clone());
        }
        let shared = self
            .fluid_instance
            .as_ref()
            .ok_or_else(|| Error::unsupported("Fluid without the instance's Fluid services"))?;
        let fluid = Rc::new(FluidServices::new(self, shared, request)?);
        let _ = self.fluid.set(fluid.clone());
        Ok(fluid)
    }
}

/// The FAL of the views: the request's FAL with the renderer of the view being rendered.
struct ViewFiles {
    fal: Rc<crate::fal::FrontendFal>,
    bridge: Rc<Bridge>,
}

impl typo3_fluid_typo3::resource::FalProvider for ViewFiles {
    fn fal(&self) -> typo3_resource::Fal<'_> {
        self.fal.get()
    }

    fn current_record(&self) -> Option<String> {
        self.bridge
            .frames
            .borrow()
            .last()
            .map(|frame| frame.current_record.clone())
    }
}

impl ContentObjectRenderer<'_> {
    /// Gives a rendering context the FAL of the request (FAL ViewHelpers), if the instance
    /// has FAL.
    pub(crate) fn attach_files(
        &self,
        fluid: &FluidServices,
        context: &typo3_fluid::RenderingContext,
    ) -> Result<(), Error> {
        let services = self.services()?;
        if services.fal_settings.is_none() {
            return Ok(());
        }
        let fal = services.fal(self.request())?;
        context.set_attribute(Rc::new(typo3_fluid_typo3::resource::Files(
            fluid.files(fal),
        )));
        Ok(())
    }

    /// Hands the request state to the bridge while `render` runs a view of this renderer,
    /// and takes it back afterwards.
    pub(crate) fn with_view<T>(
        &mut self,
        fluid: &FluidServices,
        render: impl FnOnce() -> Result<T, Error>,
    ) -> Result<T, Error> {
        let shared = Rc::new(RefCell::new(std::mem::take(&mut *self.request)));
        fluid.bridge.frames.borrow_mut().push(Frame {
            request: shared.clone(),
            data: self.data.clone(),
            current_record: self.current_record.clone(),
        });
        let result = render();
        fluid.bridge.frames.borrow_mut().pop();
        *self.request = match Rc::try_unwrap(shared) {
            Ok(request) => request.into_inner(),
            Err(shared) => shared.borrow().clone(),
        };
        result
    }
}

/// The callbacks of the ViewHelpers into content rendering.
struct Callbacks {
    bridge: Rc<Bridge>,
}

/// The links of views that belong to no renderer, on a request of their own.
pub(crate) fn callbacks_on_request(request: Request) -> Rc<dyn LinkFactory> {
    let bridge = Rc::new(Bridge::default());
    bridge.frames.borrow_mut().push(Frame {
        request: Rc::new(RefCell::new(request)),
        data: Array::new(),
        current_record: String::new(),
    });
    Rc::new(Callbacks { bridge })
}

impl Callbacks {
    /// Runs `f` with a new content object renderer on the current view's request, with the
    /// view's renderer as parent (`currentContentObject`).
    fn with_renderer<T>(
        &self,
        f: impl FnOnce(&mut ContentObjectRenderer<'_>) -> Result<T, Error>,
    ) -> typo3_fluid::Result<T> {
        let (request, data, current_record) = self.bridge.current().map_err(to_fluid_error)?;
        let mut request = request
            .try_borrow_mut()
            .map_err(|_| typo3_fluid_typo3::unsupported("nested content rendering of one view"))?;
        let mut renderer = ContentObjectRenderer::new(&mut request);
        renderer.set_parent(data, &current_record);
        f(&mut renderer).map_err(to_fluid_error)
    }
}

impl ContentObjectService for Callbacks {
    fn c_obj_get_single(
        &self,
        _request: &typo3_fluid_typo3::Request,
        data: &PhpArray,
        table: &str,
        current: Option<&PhpValue>,
        name: &str,
        conf: &PhpArray,
        _key: &str,
    ) -> typo3_fluid::Result<String> {
        self.with_renderer(|renderer| {
            renderer.start(from_php_array(data), table);
            if let Some(current) = current {
                renderer.set_current_val(from_php_value(current));
            }
            renderer.cobj_get_single(name, &typoscript_from_php(conf))
        })
    }

    fn parse_func(
        &self,
        _request: Option<&typo3_fluid_typo3::Request>,
        data: &PhpArray,
        table: &str,
        current: Option<&PhpValue>,
        value: &str,
        reference: &str,
    ) -> typo3_fluid::Result<String> {
        self.with_renderer(|renderer| {
            renderer.start(from_php_array(data), table);
            if let Some(current) = current {
                renderer.set_current_val(from_php_value(current));
            }
            renderer.parse_func(value, None, Some(reference))
        })
    }

    fn render_record(
        &self,
        _request: &typo3_fluid_typo3::Request,
        table: &str,
        data: &PhpArray,
    ) -> typo3_fluid::Result<String> {
        self.with_renderer(|renderer| renderer.render_record(table, from_php_array(data)))
    }

    fn image_link_wrap(
        &self,
        _request: &typo3_fluid_typo3::Request,
        data: Option<&PhpArray>,
        content: &str,
        image: &PhpValue,
        configuration: &PhpArray,
    ) -> typo3_fluid::Result<String> {
        let Some((image, _)) = typo3_fluid_typo3::resource::of_value(image) else {
            return Err(typo3_fluid_typo3::unsupported(
                "ce:link.clickEnlarge with an image that is no FAL object",
            ));
        };
        self.with_renderer(|renderer| {
            let page = renderer.request().page.page_record.clone();
            renderer.start(page, "pages");
            renderer.current_file = Some(image.clone());
            if let Some(data) = data {
                renderer.data = from_php_array(data);
            }
            let mut configuration = plain_array_to_typoscript(configuration);
            configuration.insert("enable".into(), ArrayValue::Value("1".into()));
            renderer.image_link_wrap(
                content,
                crate::image::ImageFile::Resource(image),
                &configuration,
            )
        })
    }
}

/// The configuration of a link as TypoScript; `queryParameters` are PHP values, which the
/// renderer takes apart from it.
fn link_configuration(
    renderer: &mut crate::ContentObjectRenderer<'_>,
    configuration: &PhpArray,
) -> TypoScriptArray {
    let mut configuration = configuration.clone();
    renderer.link_query_parameters = match configuration.remove(&"queryParameters".into()) {
        Some(PhpValue::Array(parameters)) => Some(crate::bridge::php_to_site_array(&parameters)),
        _ => None,
    };
    typoscript_from_php(&configuration)
}

impl LinkFactory for Callbacks {
    fn create(
        &self,
        link_text: &str,
        configuration: &PhpArray,
        _request: &typo3_fluid_typo3::Request,
    ) -> typo3_fluid::Result<Option<LinkResult>> {
        self.with_renderer(|renderer| {
            let configuration = link_configuration(renderer, configuration);
            Ok(renderer
                .create_link_result(link_text, &configuration)?
                .map(|result| LinkResult {
                    url: result.url.clone(),
                    link_text: result.link_text.clone().unwrap_or_default(),
                    attributes: result.attributes(),
                }))
        })
    }

    fn typo_link(
        &self,
        content: &str,
        configuration: &PhpArray,
        _request: Option<&typo3_fluid_typo3::Request>,
    ) -> typo3_fluid::Result<String> {
        self.with_renderer(|renderer| {
            let configuration = link_configuration(renderer, configuration);
            renderer.typo_link(content, &configuration)
        })
    }

    fn create_url(
        &self,
        configuration: &PhpArray,
        _request: Option<&typo3_fluid_typo3::Request>,
    ) -> typo3_fluid::Result<String> {
        self.with_renderer(|renderer| {
            let configuration = link_configuration(renderer, configuration);
            renderer.create_url(&configuration)
        })
    }
}

/// A Fluid exception as error of the frontend.
pub(crate) fn fluid_error(error: typo3_fluid::Exception) -> Error {
    if typo3_fluid_typo3::is_unsupported(&error) {
        return Error::Unsupported(error.message);
    }
    if error.class == typo3_extbase::PROPAGATE_RESPONSE {
        return Error::Propagate;
    }
    if let Some((status, title)) = typo3_extbase::status_of_exception(&error.class) {
        return Error::Status {
            status,
            title: title.into(),
            message: error.message,
            code: error.code,
        };
    }
    if error.class == "Error" || error.class.ends_with("TypeError") || error.class == "ValueError" {
        return Error::Engine(error.message);
    }
    Error::exception(error.code.max(0) as u64, error.message)
}

/// An error of the frontend as Fluid exception.
pub(crate) fn to_fluid_error(error: Error) -> typo3_fluid::Exception {
    match error {
        Error::Unsupported(what) => typo3_fluid_typo3::unsupported(what),
        Error::Exception { code, message } => {
            typo3_fluid::Exception::new("Exception", message, code as i64)
        }
        Error::Status {
            status,
            message,
            code,
            ..
        } => typo3_fluid::Exception::new(typo3_extbase::exception_of_status(status), message, code),
        Error::Propagate => typo3_fluid::Exception::new(typo3_extbase::PROPAGATE_RESPONSE, "", 0),
        Error::Engine(message) => typo3_fluid::Exception::new("Error", message, 0),
        Error::NotUtf8 => typo3_fluid_typo3::unsupported("byte strings that are not UTF-8"),
    }
}

/// A `typo3-php` value as value of the frontend; objects become their string form or null.
pub(crate) fn from_php_value(value: &PhpValue) -> Value {
    match value {
        PhpValue::Null => Value::Null,
        PhpValue::Bool(b) => Value::Bool(*b),
        PhpValue::Int(i) => Value::Int(*i),
        PhpValue::Float(f) => Value::Float(*f),
        PhpValue::String(s) => Value::String(String::from_utf8_lossy(s).into_owned()),
        PhpValue::Array(array) => Value::Array(from_php_array(array)),
        PhpValue::Object(object) => object.to_php_string().map_or(Value::Null, |s| {
            Value::String(String::from_utf8_lossy(&s).into_owned())
        }),
    }
}

pub(crate) fn from_php_array(array: &PhpArray) -> Array {
    array
        .iter()
        .map(|(key, value)| (crate::instance::key_string(key), from_php_value(value)))
        .collect()
}

/// A PHP array of TypoScript configuration (`$conf`) as TypoScript array.
pub(crate) fn typoscript_from_php(array: &PhpArray) -> TypoScriptArray {
    array
        .iter()
        .map(|(key, value)| {
            let key = crate::instance::key_string(key);
            let value = match value {
                PhpValue::Array(nested) => ArrayValue::Array(typoscript_from_php(nested)),
                other => ArrayValue::Value(crate::bridge::php_string(other)),
            };
            (key, value)
        })
        .collect()
}

/// A frontend value as `typo3-php` value.
pub(crate) fn to_php_value(value: &Value) -> PhpValue {
    php_value(value)
}

/// `TypoScriptService::convertPlainArrayToTypoScriptArray()`.
pub(crate) fn plain_array_to_typoscript(plain: &PhpArray) -> TypoScriptArray {
    let mut result = TypoScriptArray::new();
    for (key, value) in plain.iter() {
        let key = crate::instance::key_string(key);
        match value {
            PhpValue::Array(nested) => {
                let mut nested = nested.clone();
                let node_key = typo3_php::Key::from("_typoScriptNodeValue");
                if let Some(node) = nested
                    .get(&node_key)
                    .filter(|node| !node.is_null())
                    .cloned()
                {
                    result.insert(
                        key.clone(),
                        ArrayValue::Value(crate::bridge::php_string(&node)),
                    );
                    nested.remove(&node_key);
                }
                result.insert(
                    format!("{key}."),
                    ArrayValue::Array(plain_array_to_typoscript(&nested)),
                );
            }
            other => {
                result.insert(key, ArrayValue::Value(crate::bridge::php_string(other)));
            }
        }
    }
    result
}

/// `TypoScriptService::convertTypoScriptArrayToPlainArray()`.
pub(crate) fn typoscript_to_plain_array(typoscript: &TypoScriptArray) -> PhpArray {
    typo3_page_renderer::page_title::convert_typoscript_array_to_plain_array(
        &crate::bridge::typoscript_to_php(typoscript),
    )
}
