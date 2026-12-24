//! `Mvc\Controller\ActionController`.

use std::rc::Rc;

use indexmap::IndexMap;
use typo3_fluid::{RenderingContext, TemplateView};
use typo3_fluid_typo3::TemplatePathsArray;
use typo3_fluid_typo3::context::ExtbaseAttribute;
use typo3_fluid_typo3::messaging::{FlashMessage, Severity};
use typo3_fluid_typo3::resource::Files;
use typo3_php::array::ArrayPath;
use typo3_php::standard::array_replace_recursive;
use typo3_php::{Array, Key, Value};

use super::hash::{HashScope, validate_and_strip_hmac};
use super::request::invalid_argument_name;
use super::uri_builder::{ActionTarget, UriBuilder};
use super::{Forward, JsonView, ModuleHost, Request, Response, authorization};
use crate::configuration::{ConfigurationType, array_at, text};
use crate::domain_object::{self, DomainObject};
use crate::error::ErrorResult;
use crate::event::{BeforeActionCallEvent, BeforeActionRateLimitResponseEvent};
use crate::property::file_upload::{self, FileHandlingServiceConfiguration};
use crate::property::{PropertyMappingConfiguration, trusted_properties};
use crate::reflection::{ClassSchema, Method};
use crate::service::Propagation;
use crate::validation::ConjunctionValidator;
use crate::view_helpers::ExtbaseView;
use crate::{Error, Extbase, Result};

const TARGET_NOT_FOUND: &str = "TYPO3\\CMS\\Extbase\\Property\\Exception\\TargetNotFoundException";
const ARGUMENT_MISSING: &str =
    "TYPO3\\CMS\\Extbase\\Mvc\\Controller\\Exception\\RequiredArgumentMissingException";

/// A controller of an extension. It has no state between requests; what the PHP class keeps in
/// properties comes with the [`ActionContext`].
pub trait Controller {
    /// `ClassSchema::controller()` with the actions as methods named "…Action".
    fn schema(&self) -> ClassSchema;

    /// Whether `$defaultViewObjectName` is the `JsonView`.
    fn uses_json_view(&self) -> bool {
        false
    }

    /// The constructor, if it can fail: runs before anything of the request is checked.
    fn construct(&self, extbase: &Extbase, settings: &Array) -> Result<()> {
        let _ = (extbase, settings);
        Ok(())
    }

    /// What an overridden `processRequest()` does before that of the parent class, for every
    /// request that is dispatched to the controller, forwarded ones included.
    fn before_request(
        &self,
        request: &Request,
        module_host: Option<&dyn ModuleHost>,
    ) -> Result<()> {
        let _ = (request, module_host);
        Ok(())
    }

    /// `initializeAction()` and `initialize<Name>Action()`: runs before the arguments are
    /// converted and may change their property mapping configuration.
    fn initialize_action(&self, method: &str, context: &mut ActionContext) -> Result<()> {
        let _ = (method, context);
        Ok(())
    }

    /// `initializeView()`.
    fn initialize_view(&self, method: &str, context: &mut ActionContext) -> Result<()> {
        let _ = (method, context);
        Ok(())
    }

    /// The callback of `#[Authorize]` that is a method of the controller.
    fn authorize(
        &self,
        callback: &str,
        context: &ActionContext,
        arguments: &ActionArguments,
    ) -> Result<bool> {
        let _ = (context, arguments);
        Err(Error::unsupported(format!(
            "the authorization callback {}::{callback}()",
            self.schema().class_name()
        )))
    }

    /// Runs the action `method`, e.g. "listAction". The arguments are converted and validated.
    /// Unknown methods have to answer [`ActionContext::unknown_action`].
    fn call_action(
        &self,
        method: &str,
        context: &mut ActionContext,
        arguments: &ActionArguments,
    ) -> Result<Response>;

    /// `errorAction()`: runs instead of the action when its arguments do not validate.
    fn error_action(&self, context: &mut ActionContext) -> Result<Response> {
        let message = self.error_flash_message(context);
        context.error_response(message)
    }

    /// `getErrorFlashMessage()`, `None` for no message.
    fn error_flash_message(&self, context: &ActionContext) -> Option<String> {
        Some(format!(
            "An error occurred while trying to call {}->{}()",
            context.request.controller_class, context.method
        ))
    }
}

/// `Mvc\Controller\Argument`.
#[derive(Clone)]
pub struct Argument {
    pub name: String,
    pub data_type: String,
    pub required: bool,
    pub default_value: Value,
    pub property_mapping_configuration: PropertyMappingConfiguration,
    /// `getFileHandlingServiceConfiguration()`.
    pub file_handling: FileHandlingServiceConfiguration,
    uploaded_files: Array,
    /// The converted value.
    pub value: Value,
    /// `None` with `#[IgnoreValidation]`.
    pub validator: Option<ConjunctionValidator>,
    pub validation_results: Rc<ErrorResult>,
    has_been_validated: bool,
}

impl Argument {
    /// A required argument that nothing may be mapped to yet.
    pub fn new(name: &str, data_type: &str) -> Self {
        Self {
            name: name.to_owned(),
            data_type: data_type.to_owned(),
            required: true,
            default_value: Value::Null,
            property_mapping_configuration: PropertyMappingConfiguration::default(),
            file_handling: FileHandlingServiceConfiguration::default(),
            uploaded_files: Array::new(),
            value: Value::Null,
            validator: None,
            validation_results: ErrorResult::new(),
            has_been_validated: false,
        }
    }

    /// `getValue()`: the default value for null.
    pub fn value(&self) -> &Value {
        if self.value.is_null() {
            &self.default_value
        } else {
            &self.value
        }
    }

    /// `validate()`.
    fn validate(&mut self, extbase: &Extbase) -> Result<Rc<ErrorResult>> {
        if !self.has_been_validated {
            if let Some(validator) = &self.validator {
                let result = validator.validate(&self.value, extbase)?;
                self.validation_results.merge(&result);
            }
            let files = self
                .file_handling
                .validate(&self.value, &self.uploaded_files, extbase)?;
            self.validation_results.merge(&files);
            self.has_been_validated = true;
        }
        Ok(self.validation_results.clone())
    }
}

/// The converted arguments of an action, by parameter name.
#[derive(Clone, Default)]
pub struct ActionArguments(pub IndexMap<String, Value>);

impl ActionArguments {
    /// The value of a parameter, null if there is none.
    pub fn value(&self, name: &str) -> Value {
        self.0.get(name).cloned().unwrap_or(Value::Null)
    }

    /// The domain object of a parameter, `None` for null.
    pub fn object(&self, name: &str) -> Option<Rc<DomainObject>> {
        DomainObject::from_value(self.0.get(name)?)
    }

    /// The domain object of a parameter that does not allow null.
    pub fn required_object(&self, name: &str) -> Result<Rc<DomainObject>> {
        self.object(name).ok_or_else(|| {
            Error::new(
                typo3_php::Error::TYPE_ERROR,
                0,
                format!("Argument ${name} must be a domain object"),
            )
        })
    }
}

/// The view of an action.
pub enum View {
    Fluid(TemplateView),
    Json(JsonView),
}

/// The target of [`ActionContext::redirect_to`]; `None` keeps what the current request has.
#[derive(Debug, Clone)]
pub struct Redirect<'a> {
    pub target: ActionTarget<'a>,
    pub page_uid: Option<i64>,
    pub status: u16,
}

/// `$this` of a running action.
pub struct ActionContext<'h> {
    pub extbase: Rc<Extbase>,
    pub(super) module_host: Option<&'h dyn ModuleHost>,
    pub request: Rc<Request>,
    /// `$this->settings`.
    pub settings: Array,
    /// `$this->arguments`.
    pub arguments: IndexMap<String, Argument>,
    pub uri_builder: UriBuilder,
    /// `$this->view`.
    pub view: View,
    /// `$this->actionMethodName`.
    pub(super) method: String,
}

/// `processRequest()`.
pub(super) fn process_request(
    extbase: &Rc<Extbase>,
    controller: &dyn Controller,
    request: &Request,
    module_host: Option<&dyn ModuleHost>,
) -> Result<Response> {
    let settings = extbase.configuration_manager().get_configuration(
        ConfigurationType::Settings,
        None,
        None,
    )?;
    controller.construct(extbase, &settings)?;
    controller.before_request(request, module_host)?;
    let request = Rc::new(request.clone());
    let schema = extbase.class_schema(&request.controller_class)?;
    let method = format!("{}Action", request.action_name);
    if schema.callable(&method).is_none() {
        return Err(Error::new(
            "TYPO3\\CMS\\Extbase\\Mvc\\Exception\\NoSuchActionException",
            1186669086,
            format!(
                "An action \"{method}\" does not exist in controller \"{}\".",
                schema.class_name()
            ),
        ));
    }
    let action = schema.get_method(&method)?;
    let mut context = ActionContext {
        arguments: action_arguments(extbase, schema.class_name(), action)?,
        uri_builder: UriBuilder::new(extbase.clone(), request.clone()),
        view: View::Json(JsonView::default()),
        extbase: extbase.clone(),
        module_host,
        settings,
        method,
        request,
    };
    for message in context.request.original_flash_messages.clone() {
        context.enqueue_flash_message(FlashMessage {
            store_in_session: false,
            ..message
        })?;
    }
    let token = context
        .request
        .internal_argument("__trustedProperties")
        .cloned();
    trusted_properties::initialize_property_mapping(
        extbase,
        &token.unwrap_or(Value::Null),
        &mut context.arguments,
    )?;
    let http_method = extbase.services().http()?.method;
    for argument in context.arguments.values_mut() {
        if argument.validator.is_some() {
            file_upload::initialize_uploads(
                &http_method,
                &argument.data_type,
                &mut argument.property_mapping_configuration,
                &mut argument.file_handling,
                extbase,
            )?;
        }
    }
    let method = context.method.clone();
    controller.initialize_action(&method, &mut context)?;
    context.map_request_arguments()?;
    context.view = context.resolve_view(controller.uses_json_view())?;
    controller.initialize_view(&method, &mut context)?;
    let response = call_action(controller, action, &mut context)?;
    context.render_assets()?;
    Ok(response)
}

/// `initializeActionMethodArguments()` and `initializeActionMethodValidators()`.
fn action_arguments(
    extbase: &Extbase,
    class: &str,
    action: &Method,
) -> Result<IndexMap<String, Argument>> {
    let mut arguments = IndexMap::new();
    for parameter in action.parameters() {
        let data_type = parameter.type_name().ok_or_else(|| {
            Error::new(
                "TYPO3\\CMS\\Extbase\\Mvc\\Exception\\InvalidArgumentTypeException",
                1253175643,
                format!(
                    "The argument type for parameter ${} of method {class}->{}() could not be detected.",
                    parameter.name(),
                    action.name()
                ),
            )
        })?;
        let data_type = match data_type.as_str() {
            "int" => "integer".to_owned(),
            "bool" => "boolean".to_owned(),
            _ => data_type,
        };
        let argument = Argument {
            required: !parameter.is_optional(),
            default_value: parameter.default_value().cloned().unwrap_or(Value::Null),
            ..Argument::new(parameter.name(), &data_type)
        };
        arguments.insert(parameter.name().to_owned(), argument);
    }
    let resolver = extbase.validator_resolver();
    for (parameter, argument) in action.parameters().iter().zip(arguments.values_mut()) {
        if parameter.ignores_validation() {
            continue;
        }
        let mut validator = ConjunctionValidator::default();
        for definition in parameter.validators() {
            validator
                .validators
                .push(resolver.create_defined_validator(definition)?);
        }
        let base = resolver.get_base_validator_conjunction(&argument.data_type)?;
        validator.validators.extend(base.validators);
        argument.validator = Some(validator);
    }
    Ok(arguments)
}

/// `callActionMethod()`: validation, authorization and the rate limit decide in this order
/// whether the action runs.
fn call_action(
    controller: &dyn Controller,
    action: &Method,
    context: &mut ActionContext<'_>,
) -> Result<Response> {
    context.initialize_file_deletions()?;
    if context.validate()?.has_errors() {
        return controller.error_action(context);
    }
    // A refused request must neither store nor delete files.
    let arguments = context.action_arguments();
    let denied = authorization::check(controller, context, action.authorizations(), &arguments)?;
    if let Some(response) = denied {
        return Ok(response);
    }
    if let Some(response) = context.exceeded_rate_limit(action)? {
        return Ok(response);
    }
    for argument in context.arguments.values() {
        file_upload::apply_deletions(argument.value(), &argument.file_handling, &context.extbase)?;
        file_upload::map_uploaded_files(
            argument.value(),
            &argument.property_mapping_configuration,
            &argument.file_handling,
            &argument.uploaded_files,
            &context.extbase,
        )?;
    }
    let arguments = context.action_arguments();
    context.extbase.dispatch(|| BeforeActionCallEvent {
        controller_class_name: context.request.controller_class.clone(),
        action_method_name: context.method.clone(),
        prepared_arguments: arguments.clone(),
        request: context.request.clone(),
    })?;
    let method = context.method.clone();
    controller.call_action(&method, context, &arguments)
}

/// `addDefaultPathToPaths()`.
fn root_paths(configuration: &Array, name: &str, default: String) -> Vec<(i64, String)> {
    let configured = array_at(configuration, &["view", name]);
    let mut paths: Vec<(&Key, String)> = configured
        .iter()
        .map(|(key, path)| (key, text(Some(path))))
        .collect();
    if configured.keys().all(|key| matches!(key, Key::Int(_))) {
        paths.sort_by_key(|(key, _)| match key {
            Key::Int(int) => *int,
            Key::String(_) => 0,
        });
    }
    let mut paths: Vec<String> = paths.into_iter().map(|(_, path)| path).collect();
    if !paths.contains(&default) {
        paths.insert(0, default);
    }
    (0..).zip(paths).collect()
}

impl ActionContext<'_> {
    /// The error of an action without Rust implementation.
    pub fn unknown_action<T>(&self, method: &str) -> Result<T> {
        Err(Error::unsupported(format!(
            "{}::{method}() without Rust implementation",
            self.request.controller_class
        )))
    }

    /// `$this->view->assign()`.
    pub fn assign(&mut self, name: &str, value: impl Into<Value>) -> Result<()> {
        match &mut self.view {
            View::Fluid(view) => {
                view.assign(name, value)?;
            }
            View::Json(view) => view.assign(name, value.into()),
        }
        Ok(())
    }

    /// `$this->view->render()`.
    pub fn render_view(&self) -> Result<Vec<u8>> {
        let content = match &self.view {
            View::Fluid(view) => view
                .render(None)
                .map_err(Error::from)
                .and_then(|content| Ok(typo3_fluid_typo3::php::value_to_bytes(&content)?)),
            View::Json(view) => view.render(&self.extbase),
        };
        match self.extbase.take_reported_error() {
            Some(error) => Err(error),
            None => content,
        }
    }

    /// `htmlResponse()`: the given content or the rendered view.
    pub fn html_response(&mut self, html: Option<&str>) -> Result<Response> {
        self.response("text/html; charset=utf-8", html)
    }

    /// `jsonResponse()`.
    pub fn json_response(&mut self, json: Option<&str>) -> Result<Response> {
        self.response("application/json; charset=utf-8", json)
    }

    fn response(&self, content_type: &str, content: Option<&str>) -> Result<Response> {
        let body = match content {
            Some(content) => content.as_bytes().to_vec(),
            None => self.render_view()?,
        };
        Ok(Response::new(content_type, body))
    }

    /// `redirect()`; without controller and extension to those of the current request.
    pub fn redirect(
        &mut self,
        action: &str,
        controller: Option<&str>,
        extension: Option<&str>,
        arguments: &Array,
    ) -> Result<Response> {
        self.redirect_to(&Redirect {
            target: ActionTarget {
                action: Some(action),
                controller,
                extension,
                plugin: None,
                arguments: arguments.clone(),
            },
            page_uid: None,
            status: 303,
        })
    }

    /// `redirect()` with all its options.
    pub fn redirect_to(&mut self, redirect: &Redirect<'_>) -> Result<Response> {
        self.uri_builder.reset().create_absolute_uri = true;
        self.uri_builder.target_page_uid = redirect.page_uid;
        let site_url = self.extbase.services().request().normalized_params.site_url;
        if site_url.starts_with("https:") {
            self.uri_builder.absolute_uri_scheme = Some("https".into());
        }
        let uri = self.uri_builder.uri_for(&redirect.target)?;
        self.redirect_to_uri_with_status(&uri, redirect.status)
    }

    /// `redirectToUri()`.
    pub fn redirect_to_uri(&mut self, uri: &str) -> Result<Response> {
        self.redirect_to_uri_with_status(uri, 303)
    }

    fn redirect_to_uri_with_status(&self, uri: &str, status: u16) -> Result<Response> {
        let request = self.extbase.services().request();
        let uri = typo3_fluid_typo3::view_helpers::location_header_url(uri, Some(&request));
        Ok(Response {
            status,
            headers: vec![("location".into(), uri)],
            body: Vec::new(),
            forward: None,
            module: None,
        })
    }

    /// `AllowedMethodsTrait::assertAllowedHttpMethod()`: ends the request unless its method is the
    /// given one.
    pub fn assert_allowed_http_method(&self, allowed: &str) -> Result<()> {
        let services = self.extbase.services();
        if services.http()?.method == allowed {
            return Ok(());
        }
        let response = Propagation::Response {
            status: 405,
            headers: vec![
                ("Allow".into(), allowed.into()),
                ("Content-Type".into(), "text/html; charset=utf-8".into()),
            ],
            body: format!("HTTP method is not allowed! Allowed method(s): {allowed}").into_bytes(),
        };
        Err(services.propagate(response, 1732193708))
    }

    /// `throwStatus()`: ends the request with this response; the exception to return.
    pub fn throw_status(&self, status: u16, message: &str, content: Option<&str>) -> Error {
        let body = content.map_or_else(|| format!("{status} {message}"), str::to_owned);
        let response = Propagation::Response {
            status,
            headers: Vec::new(),
            body: body.into_bytes(),
        };
        self.extbase.services().propagate(response, 1476045871)
    }

    /// `addFlashMessage()` with a severity of `ContextualFeedbackSeverity`.
    pub fn add_flash_message(&mut self, body: &str, title: &str, severity: i64) -> Result<()> {
        self.enqueue_flash_message(FlashMessage {
            message: body.to_owned(),
            title: title.to_owned(),
            severity: Severity::try_from(severity).unwrap_or(Severity::Ok),
            store_in_session: true,
        })
    }

    /// `addFlashMessage()` with a message that may be kept out of the session.
    pub fn enqueue_flash_message(&self, message: FlashMessage) -> Result<()> {
        let queue = self.flash_message_queue()?;
        let fluid = self.extbase.services().fluid();
        Ok(fluid
            .services()
            .flash_messages
            .add_message(&queue, message)?)
    }

    fn flash_message_queue(&self) -> Result<String> {
        flash_message_queue(&self.extbase, &self.request)
    }

    /// `LocalizationUtility::translate()` in the language of the request.
    pub fn translate(
        &self,
        key: &str,
        extension: &str,
        arguments: Option<&Array>,
    ) -> Result<Option<String>> {
        let services = self.extbase.services();
        Ok(typo3_fluid_typo3::view_helpers::translate(
            services.fluid().services(),
            Some(&services.request()),
            key,
            extension,
            &self.request.plugin_name,
            arguments,
        )?)
    }

    fn framework_configuration(&self) -> Result<Array> {
        self.extbase.configuration_manager().get_configuration(
            ConfigurationType::Framework,
            None,
            None,
        )
    }

    /// `mapRequestArgumentsToControllerArguments()`.
    fn map_request_arguments(&mut self) -> Result<()> {
        let result = self.map_arguments();
        let Err(Error::Exception(exception)) = &result else {
            return result;
        };
        let option = match &*exception.class {
            TARGET_NOT_FOUND => "showPageNotFoundIfTargetNotFoundException",
            ARGUMENT_MISSING => "showPageNotFoundIfRequiredArgumentIsMissingException",
            _ => return result,
        };
        let framework = self.framework_configuration()?;
        if framework.at(&["mvc", option]).is_some_and(Value::to_bool) {
            let response = Propagation::PageNotFound(exception.message.clone());
            return Err(self.extbase.services().propagate(response, 1720242346));
        }
        result
    }

    fn map_arguments(&mut self) -> Result<()> {
        let request = self.request.clone();
        let is_post = self.extbase.services().http()?.method == "POST";
        for argument in self.arguments.values_mut() {
            match request.argument(&argument.name) {
                Some(raw) => map_argument(&self.extbase, argument, raw)?,
                None if argument.required => {
                    return Err(Error::new(
                        ARGUMENT_MISSING,
                        1298012500,
                        format!(
                            "Required argument \"{}\" is not set for {}->{}.",
                            argument.name, request.controller_class, request.action_name
                        ),
                    ));
                }
                None => {}
            }
            if is_post {
                argument.uploaded_files = array_at(&request.uploaded_files, &[&argument.name]);
            }
        }
        Ok(())
    }

    fn action_arguments(&self) -> ActionArguments {
        let arguments = self.arguments.iter();
        ActionArguments(
            arguments
                .map(|(name, argument)| (name.clone(), argument.value().clone()))
                .collect(),
        )
    }

    /// `initializeFileUploadDeletionConfigurationsFromRequest()`.
    fn initialize_file_deletions(&mut self) -> Result<()> {
        let method = self.extbase.services().http()?.method;
        let namespace = super::extension_service::plugin_namespace(
            &self.extbase,
            Some(&self.request.extension_name),
            Some(&self.request.plugin_name),
        )?;
        for argument in self.arguments.values_mut() {
            let value = argument.value().clone();
            file_upload::initialize_deletions(
                &method,
                &self.request,
                &namespace,
                &argument.name,
                &value,
                &mut argument.file_handling,
                &self.extbase,
            )?;
        }
        Ok(())
    }

    /// `Arguments::validate()`.
    fn validate(&mut self) -> Result<Rc<ErrorResult>> {
        let results = ErrorResult::new();
        for argument in self.arguments.values_mut() {
            let result = argument.validate(&self.extbase)?;
            results.for_property(&argument.name).merge(&result);
        }
        Ok(results)
    }

    /// `resolveView()`.
    fn resolve_view(&self, json: bool) -> Result<View> {
        if json {
            let mut view = JsonView::default();
            view.assign("settings", self.settings.clone().into());
            return Ok(View::Json(view));
        }
        let configuration = self.framework_configuration()?;
        let directory = |name: &str| {
            format!(
                "EXT:{}/Resources/Private/{name}/",
                self.request.extension_key()
            )
        };
        let paths = TemplatePathsArray {
            template_root_paths: root_paths(
                &configuration,
                "templateRootPaths",
                directory("Templates"),
            ),
            layout_root_paths: root_paths(&configuration, "layoutRootPaths", directory("Layouts")),
            partial_root_paths: root_paths(
                &configuration,
                "partialRootPaths",
                directory("Partials"),
            ),
        };
        let services = self.extbase.services();
        let context = services.fluid().create(&paths, Some(services.request()));
        if !self.request.format.is_empty() {
            context.template_paths().set_format(&self.request.format);
        }
        context.set_controller_name(&self.request.controller_name);
        context.set_controller_action(Some(&self.request.action_name));
        attach_request(&self.extbase, &self.request, &context)?;
        let view = TemplateView::new(Some(context));
        view.assign("settings", self.settings.clone())?;
        Ok(View::Fluid(view))
    }

    /// `renderAssetsForRequest()`.
    fn render_assets(&self) -> Result<()> {
        let View::Fluid(view) = &self.view else {
            return Ok(());
        };
        let fluid = self.extbase.services().fluid();
        for section in ["HeaderAssets", "FooterAssets"] {
            let assets = view.render_section(section.as_bytes(), Array::new(), true)?;
            let assets = typo3_fluid_typo3::php::value_to_string(&assets)?;
            let trimmed = typo3_fluid_typo3::php::php_trim(&assets);
            if typo3_fluid_typo3::php::php_empty(trimmed) {
                continue;
            }
            let mut page_renderer = fluid.services().page_renderer.borrow_mut();
            if section == "HeaderAssets" {
                page_renderer.add_header_data(&assets);
            } else {
                page_renderer.add_footer_data(&assets);
            }
        }
        match self.extbase.take_reported_error() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    /// `errorAction()` of the `ActionController`: back to the form with the errors and a flash
    /// message, or a plain message if the request does not name its form.
    pub fn error_response(&mut self, flash_message: Option<String>) -> Result<Response> {
        let Some(mut forward) = self.referring_request()? else {
            let message = format!(
                "Validation failed while trying to call {}->{}().\n",
                self.request.controller_class, self.method
            );
            return Ok(self.html_response(Some(&message))?.with_status(400));
        };
        if let Some(message) = flash_message {
            self.enqueue_flash_message(FlashMessage {
                message,
                title: String::new(),
                severity: Severity::Error,
                store_in_session: false,
            })?;
        }
        let fluid = self.extbase.services().fluid();
        forward.flash_messages = fluid
            .services()
            .flash_messages
            .get_all_messages_and_flush(&self.flash_message_queue()?)?;
        Ok(Response::forward(forward).with_status(400))
    }

    /// `forwardToReferringRequest()`: the action whose form was submitted. Its signature keeps
    /// clients from choosing any action.
    fn referring_request(&mut self) -> Result<Option<Forward>> {
        let Some(Value::Array(referrer)) = self.request.internal_argument("__referrer").cloned()
        else {
            return Ok(None);
        };
        let Some(Value::String(signed_request)) = referrer.at(&["@request"]) else {
            return Ok(None);
        };
        let signed_request = String::from_utf8_lossy(signed_request);
        let json =
            validate_and_strip_hmac(&self.extbase, &signed_request, HashScope::ReferringRequest)?;
        let target: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
        let Value::Array(target) = typo3_fluid_typo3::php::json_to_value(&target) else {
            return Err(Error::new(
                typo3_php::Error::TYPE_ERROR,
                0,
                "array_replace_recursive(): Argument #2 must be of type array, null given",
            ));
        };
        let mut arguments = Array::new();
        if let Some(Value::String(signed)) = referrer.at(&["arguments"]) {
            let signed = String::from_utf8_lossy(signed);
            let encoded =
                validate_and_strip_hmac(&self.extbase, &signed, HashScope::ReferringArguments)?;
            arguments = domain_object::unserialize(
                &typo3_php::base64::base64_decode(encoded.as_bytes()),
                &self.extbase,
            )?;
        }
        let replaced = array_replace_recursive(&arguments, &target);
        let mut arguments = Array::new();
        for (name, value) in replaced.iter() {
            let Key::String(bytes) = name else {
                return Err(invalid_argument_name(1623940985));
            };
            if bytes.is_empty() {
                return Err(invalid_argument_name(1623940985));
            }
            let is_reserved = [
                "@extension",
                "@subpackage",
                "@controller",
                "@action",
                "@format",
            ]
            .iter()
            .any(|reserved| reserved.as_bytes() == &**bytes);
            if !bytes.starts_with(b"__") && !is_reserved {
                arguments.insert(name.clone(), value.clone());
            }
        }
        let part = |name: &str, default: &str| match replaced.at(&[name]) {
            None | Some(Value::Null) => default.to_owned(),
            value => text(value),
        };
        Ok(Some(Forward {
            action_name: part("@action", "index"),
            controller_name: Some(part("@controller", "Standard")),
            extension_name: Some(part("@extension", "")),
            arguments: Some(arguments),
            arguments_validation_result: Some(self.validate()?),
            flash_messages: Vec::new(),
        }))
    }

    /// `handleRateLimit()`: the response for a client that called the action too often.
    fn exceeded_rate_limit(&self, action: &Method) -> Result<Option<Response>> {
        let Some(limit) = action.rate_limit_configuration() else {
            return Ok(None);
        };
        let class = self.request.controller_class.replace('\\', "-");
        let id = format!("extbase-{class}-{}", self.method).to_ascii_lowercase();
        if self
            .extbase
            .services()
            .consume_rate_limit(&id, None, limit)?
        {
            return Ok(None);
        }
        let mut message = None;
        if !limit.message.is_empty() {
            message = self.translate(&limit.message, &self.request.extension_name, None)?;
        }
        if message.is_none() {
            message = self.translate("ratelimit.action.defaultmessage", "extbase", None)?;
        }
        let response =
            Response::new("text/html; charset=utf-8", message.unwrap_or_default()).with_status(429);
        let event = self
            .extbase
            .dispatch(|| BeforeActionRateLimitResponseEvent {
                request: self.request.clone(),
                controller_class_name: self.request.controller_class.clone(),
                action_method_name: self.method.clone(),
                rate_limit: limit.clone(),
                response: response.clone(),
            })?;
        Ok(Some(event.map_or(response, |event| event.response)))
    }
}

/// `setArgumentValue()`.
fn map_argument(extbase: &Extbase, argument: &mut Argument, raw: &Value) -> Result<()> {
    if raw.is_null() {
        return Ok(());
    }
    if let Value::Object(object) = raw
        && object.instance_of(&argument.data_type)
    {
        argument.value = raw.clone();
        return Ok(());
    }
    let mapper = extbase.property_mapper();
    mapper.reset_messages();
    let configuration = &argument.property_mapping_configuration;
    match mapper.convert(raw, &argument.data_type, Some(configuration)) {
        Ok(value) => argument.value = value,
        // An optional argument is null then.
        Err(Error::Exception(exception))
            if exception.class == TARGET_NOT_FOUND && !argument.required => {}
        Err(error) => return Err(error),
    }
    argument.validation_results.merge(&mapper.messages());
    Ok(())
}

/// Gives the ViewHelpers of a rendering context the Extbase request and the files.
pub fn attach_request(
    extbase: &Rc<Extbase>,
    request: &Rc<Request>,
    context: &RenderingContext,
) -> Result<()> {
    context.set_attribute(Rc::new(ExtbaseAttribute {
        extension_name: request.extension_name.clone(),
        plugin_name: request.plugin_name.clone(),
        flash_message_queue: flash_message_queue(extbase, request)?,
    }));
    context.set_attribute(Rc::new(ExtbaseView {
        extbase: extbase.clone(),
        request: request.clone(),
    }));
    match extbase.services().files() {
        Ok(files) => context.set_attribute(Rc::new(Files(files))),
        Err(Error::Unsupported(_)) => {}
        Err(error) => return Err(error),
    }
    Ok(())
}

/// The identifier of the flash message queue of a plugin.
pub fn flash_message_queue(extbase: &Extbase, request: &Request) -> Result<String> {
    let namespace = super::extension_service::plugin_namespace(
        extbase,
        Some(&request.extension_name),
        Some(&request.plugin_name),
    )?;
    Ok(format!("extbase.flashmessages.{namespace}"))
}
