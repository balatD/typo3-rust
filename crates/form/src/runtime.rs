//! `FormRuntime`: one request to a form. It decides which page is shown, takes the submitted
//! values of the last page over when they are valid, and runs the finishers after the last page.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use typo3_extbase::error::ErrorResult;
use typo3_extbase::mvc::{PluginContent, Request};
use typo3_extbase::{ConditionResolver, Error, Extbase, Result};
use typo3_html::utility::can_be_interpreted_as_integer;
use typo3_php::array::ArrayPath;
use typo3_php::standard::array_replace_recursive;
use typo3_php::{Array, Object, Value};

use crate::array::{isset, value_by_path};
use crate::class;
use crate::event::{AfterCurrentPageIsResolvedEvent, BeforeRenderableIsValidatedEvent};
use crate::finisher::{ConfiguredFinisher, FinisherContext};
use crate::model::{
    FormDefinition, Renderable, assert_keys, form_exception, rendering_exception, string,
    type_error,
};
use crate::state::{FormSession, FormState, bad_request};
use crate::validation::EMPTY;

const RENDERER: &str = class!("Domain\\Renderer\\FluidFormRenderer");

pub struct FormRuntime {
    this: Weak<FormRuntime>,
    form: Rc<FormDefinition>,
    request: RefCell<Rc<Request>>,
    content: Option<Rc<PluginContent>>,
    state: RefCell<FormState>,
    session: RefCell<Option<FormSession>>,
    /// `None` after the last page.
    current_page: RefCell<Option<Rc<Renderable>>>,
    last_displayed_page: RefCell<Option<Rc<Renderable>>>,
    current_finisher: RefCell<Option<Rc<ConfiguredFinisher>>>,
    honeypot_name_is_missing: Cell<bool>,
    /// The content elements in the preview of the form editor by their uid.
    pub(crate) content_previews: RefCell<HashMap<i64, String>>,
    /// The elements whose files are gone since they were submitted.
    paths_without_files: RefCell<Vec<String>>,
    /// An earlier page that is not valid without them.
    page_without_files: RefCell<Option<(Rc<Renderable>, Rc<ErrorResult>)>>,
}

impl FormRuntime {
    /// `FormDefinition::bind()`.
    pub fn bind(form: Rc<FormDefinition>, request: Rc<Request>) -> Result<Rc<Self>> {
        let content = form.extbase().configuration_manager().plugin_content();
        let runtime = Rc::new_cyclic(|this| Self {
            this: this.clone(),
            form,
            request: RefCell::new(request),
            content,
            state: RefCell::default(),
            session: RefCell::default(),
            current_page: RefCell::default(),
            last_displayed_page: RefCell::default(),
            current_finisher: RefCell::default(),
            honeypot_name_is_missing: Cell::new(false),
            content_previews: RefCell::default(),
            paths_without_files: RefCell::default(),
            page_without_files: RefCell::default(),
        });
        runtime.initialize()?;
        Ok(runtime)
    }

    pub fn from_value(value: &Value) -> Option<Rc<Self>> {
        match value {
            Value::Object(object) => object.as_any()?.downcast_ref::<Self>()?.this.upgrade(),
            _ => None,
        }
    }

    pub(crate) fn rc(&self) -> Rc<Self> {
        self.this
            .upgrade()
            .expect("a runtime lives in the Rc it is created in")
    }

    pub fn to_value(&self) -> Value {
        Value::Object(self.rc())
    }

    /// `getFormDefinition()`.
    pub fn form(&self) -> &Rc<FormDefinition> {
        &self.form
    }

    pub fn extbase(&self) -> &Rc<Extbase> {
        self.form.extbase()
    }

    pub fn request(&self) -> Rc<Request> {
        self.request.borrow().clone()
    }

    /// The data of the content object of the plugin, usually a `tt_content` row.
    pub fn content_data(&self) -> Array {
        let content = self.content.as_ref();
        content
            .map(|content| content.data.clone())
            .unwrap_or_default()
    }

    pub fn state(&self) -> FormState {
        self.state.borrow().clone()
    }

    pub fn session(&self) -> Option<FormSession> {
        self.session.borrow().clone()
    }

    pub fn current_page(&self) -> Option<Rc<Renderable>> {
        self.current_page.borrow().clone()
    }

    fn last_displayed_page(&self) -> Option<Rc<Renderable>> {
        self.last_displayed_page.borrow().clone()
    }

    fn is_backend(&self) -> bool {
        self.extbase().services().request().is_backend()
    }

    /// `canProcessFormSubmission()`: a POST request to a content object that is not cached.
    pub fn can_process_form_submission(&self) -> Result<bool> {
        Ok(self.content.as_ref().is_some_and(|content| !content.cached)
            && self.extbase().services().http()?.method == "POST")
    }

    fn initialize(&self) -> Result<()> {
        let request = self.request();
        if let Some(arguments) = request.argument(self.form.identifier()) {
            let Value::Array(arguments) = arguments else {
                return Err(type_error(
                    "TYPO3\\CMS\\Extbase\\Mvc\\Request::withArguments()",
                    1,
                    "arguments",
                    "array",
                    arguments,
                ));
            };
            let mut own = (*request).clone();
            own.set_arguments(arguments)?;
            *self.request.borrow_mut() = Rc::new(own);
        }
        self.initialize_session()?;
        self.initialize_state()?;
        crate::upload::configure_elements(self)?;
        self.process_variants()?;
        self.initialize_current_page()?;
        self.initialize_honeypot()?;
        if !self.is_first_request() && self.can_process_form_submission()? {
            self.process_submitted_values()?;
        }
        self.render_honeypot()
    }

    /// An argument whose name starts with "__" as string.
    fn internal_argument(
        &self,
        name: &str,
        method: &str,
        parameter: (&str, &str),
    ) -> Result<Option<String>> {
        match self.request().internal_argument(name) {
            None => Ok(None),
            Some(Value::String(text)) => Ok(Some(String::from_utf8_lossy(text).into_owned())),
            Some(argument) => Err(type_error(method, 1, parameter.0, parameter.1, argument)),
        }
    }

    fn initialize_session(&self) -> Result<()> {
        if !self.can_process_form_submission()? {
            return Ok(());
        }
        let method = class!("Domain\\Runtime\\FormRuntime\\FormSession::__construct()");
        let identifier =
            self.internal_argument("__session", method, ("authenticatedIdentifier", "?string"))?;
        let session = FormSession::new(self.extbase(), identifier.as_deref())?;
        *self.session.borrow_mut() = Some(session);
        Ok(())
    }

    fn initialize_state(&self) -> Result<()> {
        if !self.can_process_form_submission()? {
            return Ok(());
        }
        let method = "TYPO3\\CMS\\Core\\Crypto\\HashService::validateAndStripHmac()";
        if let Some(signed) = self.internal_argument("__state", method, ("string", "string"))? {
            let mut state = FormState::from_signed(self.extbase(), &signed)?;
            let missing = crate::upload::remove_missing_files(&mut state.form_values, "")?;
            *self.paths_without_files.borrow_mut() = missing;
            *self.state.borrow_mut() = state;
        }
        Ok(())
    }

    fn initialize_current_page(&self) -> Result<()> {
        let state = self.state();
        if !state.is_form_submitted() || !self.can_process_form_submission()? {
            let first = self.form.page_by_index(0)?;
            if !first.is_enabled() {
                return Err(form_exception(
                    1527186844,
                    "Disabling the first page is not allowed",
                ));
            }
            *self.current_page.borrow_mut() = Some(first);
            return self.dispatch_current_page(None);
        }
        let last = self.form.page_by_index(state.last_displayed_page_index)?;
        *self.last_displayed_page.borrow_mut() = Some(last.clone());
        let index = self.requested_page_index(last.index())?;
        let page = self.form.page(index);
        *self.current_page.borrow_mut() = page.clone();
        if let Some(page) = page.filter(|page| !page.is_enabled()) {
            if page.index() == 0 {
                return Err(form_exception(
                    1527186845,
                    "Disabling the first page is not allowed",
                ));
            }
            let enabled = if self.user_went_back() {
                self.previous_enabled_page()
            } else {
                self.next_enabled_page()
            };
            *self.current_page.borrow_mut() = enabled;
        }
        self.go_to_page_without_files(&last)?;
        self.dispatch_current_page(Some(last))
    }

    /// `resolveEarlierPageWithRemovedUploads()`: such a page is shown again.
    fn go_to_page_without_files(&self, last: &Rc<Renderable>) -> Result<()> {
        let paths = self.paths_without_files.borrow().clone();
        if paths.is_empty() {
            return Ok(());
        }
        let pages = self.form.pages();
        let current = self.current_page().map_or(pages.len(), |page| page.index());
        for page in &pages[..current] {
            if Rc::ptr_eq(page, last) {
                continue;
            }
            let result = ErrorResult::new();
            for element in page.renderables_recursively() {
                let path = element.identifier();
                if !paths.iter().any(|known| known == path) || !element.is_enabled_with_parents() {
                    continue;
                }
                let rule = self.form.processing_rule(path);
                let value = self.state.borrow().form_value(path);
                rule.process(&value, self.extbase())?;
                let property = format!("{}.{path}", self.form.identifier());
                result.for_property(&property).merge(&rule.messages());
            }
            if result.has_errors() {
                *self.current_page.borrow_mut() = Some(page.clone());
                *self.page_without_files.borrow_mut() = Some((page.clone(), result));
                break;
            }
        }
        Ok(())
    }

    /// `determineCurrentPageIndex()`: at most the page after the last displayed one, so that no
    /// page is left out.
    fn requested_page_index(&self, last: usize) -> Result<usize> {
        let request = self.request();
        let requested = request.internal_argument("__currentPage");
        let requested = requested.cloned().unwrap_or(Value::Int(0));
        let index = can_be_interpreted_as_integer(&requested)
            .then(|| typo3_fluid_typo3::php::to_int(&requested))
            .and_then(|index| usize::try_from(index).ok())
            .ok_or_else(|| bad_request(1791791661, "The requested form page index is invalid."))?;
        Ok(index.min(last + 1))
    }

    fn dispatch_current_page(&self, last: Option<Rc<Renderable>>) -> Result<()> {
        let event = self
            .extbase()
            .dispatch(|| AfterCurrentPageIsResolvedEvent {
                current_page: self.current_page(),
                form_runtime: self.rc(),
                last_displayed_page: last,
                request: self.request(),
            })?;
        if let Some(event) = event {
            *self.current_page.borrow_mut() = event.current_page;
        }
        Ok(())
    }

    /// The type of the honeypot elements, `None` when they are not enabled.
    fn honeypot_type(&self) -> Result<Option<String>> {
        let options = self.form.rendering_options();
        let Some(Value::Array(honeypot)) = isset(&options, "honeypot") else {
            return Ok(None);
        };
        let enable = isset(honeypot, "enable");
        if enable.is_none_or(|enable| matches!(enable, Value::Bool(false))) || self.is_backend() {
            return Ok(None);
        }
        assert_keys(honeypot, &["enable", "formElementToUse"])?;
        let method = class!("Domain\\Model\\FormElements\\AbstractSection::createElement()");
        let r#type = honeypot.at(&["formElementToUse"]).unwrap_or(&Value::Null);
        string(r#type, method, 2, "typeName").map(Some)
    }

    fn add_honeypot(&self, page: &Renderable, name: &str, r#type: &str) -> Result<()> {
        let element = page.create_element(name, r#type)?;
        let resolver = self.extbase().validator_resolver();
        element.add_validator(resolver.create_validator(EMPTY, &Array::new())?)
    }

    /// `initializeHoneypotFromRequest()`: the honeypot of the submitted page is an element of it.
    fn initialize_honeypot(&self) -> Result<()> {
        let Some(r#type) = self.honeypot_type()? else {
            return Ok(());
        };
        let Some(page) = self.last_displayed_page() else {
            return Ok(());
        };
        if page.elements().is_empty() {
            return Ok(());
        }
        let name = self.state.borrow().honeypot_name(page.index());
        match name {
            Some(name) => self.add_honeypot(&page, &name, &r#type),
            None => {
                self.honeypot_name_is_missing.set(true);
                Ok(())
            }
        }
    }

    /// `renderHoneypot()`: a new one with another name for the page that is shown.
    fn render_honeypot(&self) -> Result<()> {
        let Some(page) = self.current_page() else {
            return Ok(());
        };
        let Some(r#type) = self.honeypot_type()? else {
            return Ok(());
        };
        if page.elements().is_empty() {
            return Ok(());
        }
        if let Some(last) = self.last_displayed_page() {
            let previous = self.state.borrow().honeypot_name(last.index());
            if let Some(element) = previous.and_then(|name| self.form.element(&name)) {
                last.remove(&element)?;
            }
        }
        let name = honeypot_name();
        self.add_honeypot(&page, &name, &r#type)?;
        let names = &mut self.state.borrow_mut().honeypot_names;
        names.insert(page.index() as i64, name);
        Ok(())
    }

    /// `processVariants()`: applies the variants whose condition matches.
    pub(crate) fn process_variants(&self) -> Result<()> {
        let mut renderables = vec![self.form.root().clone()];
        renderables.extend(self.form.root().renderables_recursively());
        let mut resolver: Option<ConditionResolver> = None;
        let values = self.condition_values();
        for renderable in renderables {
            for variant in renderable.variants() {
                if typo3_fluid_typo3::php::php_empty(&variant.condition) {
                    continue;
                }
                if resolver.is_none() {
                    resolver = Some(self.condition_resolver(&values)?);
                }
                let variables = [("renderable", renderable.to_value())];
                let matches = match &resolver {
                    Some(resolver) => {
                        resolver(&variant.condition, &variables.into_iter().collect())?
                    }
                    None => Value::Null,
                };
                if matches.to_bool() {
                    renderable.set_options(&variant.options, true)?;
                    variant.applied.set(true);
                }
            }
        }
        Ok(())
    }

    fn condition_values(&self) -> Array {
        let state = self.state.borrow();
        array_replace_recursive(&state.form_values, &self.request().arguments)
    }

    /// `getConditionResolver()`.
    fn condition_resolver(&self, values: &Array) -> Result<ConditionResolver> {
        let page = self.current_page();
        let page = page.as_deref();
        let finisher = self.current_finisher.borrow();
        let finisher = finisher.as_ref().map(|f| f.identifier.as_str());
        let variables: [(&str, Value); 6] = [
            ("formRuntime", self.to_value()),
            ("formValues", values.clone().into()),
            (
                "stepIdentifier",
                page.map_or("", Renderable::identifier).into(),
            ),
            ("stepType", page.map_or("", Renderable::r#type).into()),
            ("finisherIdentifier", finisher.unwrap_or_default().into()),
            ("contentObject", self.content_data().into()),
        ];
        self.extbase()
            .services()
            .condition_resolver("form", variables.into_iter().collect())
    }

    fn is_first_request(&self) -> bool {
        self.last_displayed_page.borrow().is_none()
    }

    /// `isAfterLastPage()`: the form is complete.
    pub fn is_after_last_page(&self) -> bool {
        self.current_page.borrow().is_none()
    }

    /// `userWentBackToPreviousStep()`.
    fn user_went_back(&self) -> bool {
        match (self.current_page(), self.last_displayed_page()) {
            (Some(current), Some(last)) => current.index() < last.index(),
            _ => false,
        }
    }

    /// `processSubmittedFormValues()`: with errors the page is shown again.
    fn process_submitted_values(&self) -> Result<()> {
        let Some(last) = self.last_displayed_page() else {
            return Ok(());
        };
        let result = self.map_and_validate_page(&last)?;
        if self.honeypot_name_is_missing.get() {
            result.add_error(typo3_extbase::error::Message::error(
                "The form state does not contain the honeypot name of the submitted page.",
                1792099637,
            ));
        }
        if result.has_errors() && !self.user_went_back() {
            *self.current_page.borrow_mut() = Some(last);
            self.show_errors(result);
        }
        let without_files = self.page_without_files.borrow().clone();
        if let (Some((page, result)), Some(current)) = (without_files, self.current_page())
            && Rc::ptr_eq(&page, &current)
        {
            self.show_errors(result);
        }
        Ok(())
    }

    /// `setOriginalRequestMappingResults()`.
    fn show_errors(&self, result: Rc<ErrorResult>) {
        let mut request = (*self.request()).clone();
        request.original_request_mapping_results = Some(result);
        *self.request.borrow_mut() = Rc::new(request);
    }

    /// `mapAndValidatePage()`: takes over the values of the elements of the page, and of no others.
    fn map_and_validate_page(&self, page: &Rc<Renderable>) -> Result<Rc<ErrorResult>> {
        let result = ErrorResult::new();
        let arguments = self.request().arguments.clone();
        let validated = |value: Value, renderable: &Rc<Renderable>| -> Result<Value> {
            let event = self
                .extbase()
                .dispatch(|| BeforeRenderableIsValidatedEvent {
                    value: value.clone(),
                    form_runtime: self.rc(),
                    renderable: renderable.clone(),
                    request: self.request(),
                })?;
            Ok(event.map_or(value, |event| event.value))
        };
        validated(Value::Null, page)?;
        let mut paths: Vec<String> = Vec::new();
        for element in page.renderables_recursively() {
            if !element.is_enabled_with_parents() {
                continue;
            }
            let identifier = element.identifier();
            let value = value_by_path(&arguments, identifier).unwrap_or(Value::Null);
            let value = validated(value, &element)?;
            self.state.borrow_mut().set_form_value(identifier, value)?;
            for (end, _) in identifier
                .match_indices('.')
                .chain([(identifier.len(), "")])
            {
                let path = identifier[..end].to_owned();
                if !paths.contains(&path) {
                    paths.push(path);
                }
            }
        }
        // The more parts a path has, the earlier it is processed.
        paths.sort_by_key(|path| std::cmp::Reverse(path.matches('.').count()));
        for path in paths {
            let Some(rule) = self.form.find_processing_rule(&path) else {
                continue;
            };
            let value = self.state.borrow().form_value(&path);
            let value = rule
                .process(&value, self.extbase())
                .map_err(|error| property_mapping_error(error, &path, &value, &rule))?;
            let property = format!("{}.{path}", self.form.identifier());
            result.for_property(&property).merge(&rule.messages());
            self.state.borrow_mut().set_form_value(&path, value)?;
        }
        Ok(result)
    }

    /// `overrideCurrentPage()`.
    pub fn override_current_page(&self, index: i64) -> Result<()> {
        *self.current_page.borrow_mut() = Some(self.form.page_by_index(index)?);
        Ok(())
    }

    /// `render()`: the current page, or what the finishers answer.
    pub fn render(&self) -> Result<String> {
        let Some(page) = self.current_page() else {
            return self.invoke_finishers();
        };
        self.process_variants()?;
        self.state.borrow_mut().last_displayed_page_index = page.index() as i64;
        match self.form.renderer_class_name().trim_start_matches('\\') {
            "" => Err(rendering_exception(
                1326095912,
                format!(
                    "The form definition \"{}\" does not have a rendererClassName set.",
                    self.form.identifier()
                ),
            )),
            RENDERER => crate::renderer::render(&self.rc()),
            renderer => Err(Error::unsupported(format!(
                "the form renderer {renderer} without Rust implementation"
            ))),
        }
    }

    fn invoke_finishers(&self) -> Result<String> {
        FinisherContext::new(self.rc()).run_all()
    }

    pub(crate) fn set_current_finisher(&self, finisher: &Rc<ConfiguredFinisher>) {
        *self.current_finisher.borrow_mut() = Some(finisher.clone());
    }

    /// `getPreviousPage()` and `getNextPage()`: enabled or not.
    fn neighbour(&self, offset: isize) -> Option<Rc<Renderable>> {
        let index = self.current_page()?.index().checked_add_signed(offset)?;
        self.form.page(index)
    }

    /// `getPreviousEnabledPage()`.
    pub fn previous_enabled_page(&self) -> Option<Rc<Renderable>> {
        let current = self.current_page()?.index();
        let pages = self.form.pages();
        pages[..current].iter().rfind(|p| p.is_enabled()).cloned()
    }

    /// `getNextEnabledPage()`.
    pub fn next_enabled_page(&self) -> Option<Rc<Renderable>> {
        let current = self.current_page()?.index();
        let pages = self.form.pages();
        pages[current + 1..]
            .iter()
            .find(|p| p.is_enabled())
            .cloned()
    }

    /// `getElementValue()`: the value so far, or the default.
    pub fn element_value(&self, identifier: &str) -> Result<Value> {
        let value = self.state.borrow().form_value(identifier);
        if value.is_null() {
            return self.form.default_value(identifier);
        }
        Ok(value)
    }

    /// `offsetGet()`: the value of an element, or else a property of the form.
    pub fn value(&self, name: &str) -> Result<Value> {
        let value = self.element_value(name)?;
        if !value.is_null() {
            return Ok(value);
        }
        find_method(&format!("get{name}")).map_or(Ok(Value::Null), |method| self.call(method))
    }

    /// `offsetSet()`.
    pub fn set_element_value(&self, identifier: &str, value: Value) -> Result<()> {
        self.state.borrow_mut().set_form_value(identifier, value)
    }
}

/// A value the property mapper cannot convert at all.
fn property_mapping_error(
    error: Error,
    path: &str,
    value: &Value,
    rule: &crate::model::ProcessingRule,
) -> Error {
    match &error {
        Error::Exception(exception)
            if exception
                .class
                .starts_with("TYPO3\\CMS\\Extbase\\Property\\Exception") =>
        {
            let data_type = rule.data_type.borrow().clone().unwrap_or_default();
            Error::new(
                class!("Domain\\Runtime\\Exception\\PropertyMappingException"),
                1480024933,
                format!(
                    "Failed to process FormValue at \"{path}\" from \"{}\" to \"{data_type}\"",
                    crate::validation::gettype(value)
                ),
            )
        }
        _ => error,
    }
}

/// `substr(str_shuffle($characters), 0, random_int(5, 26))`: every character at most once.
fn honeypot_name() -> String {
    let mut characters: Vec<char> = ('a'..='z').chain('A'..='Z').chain('0'..='9').collect();
    let length = 5 + random_below(22);
    let mut name = String::new();
    for _ in 0..length {
        name.push(characters.swap_remove(random_below(characters.len())));
    }
    name
}

/// A random number from 0 to `limit - 1`, each as likely.
fn random_below(limit: usize) -> usize {
    let limit = limit as u8;
    loop {
        let byte = typo3_authentication::php::random_bytes(1)[0];
        if byte < u8::MAX - u8::MAX % limit {
            return usize::from(byte % limit);
        }
    }
}

const METHODS: &[&str] = &[
    "getIdentifier",
    "getType",
    "getLabel",
    "getTemplateName",
    "getRenderingOptions",
    "getRendererClassName",
    "getPages",
    "getCurrentPage",
    "getPreviousPage",
    "getNextPage",
    "getPreviousEnabledPage",
    "getNextEnabledPage",
    "getFormState",
    "getFormDefinition",
    "canProcessFormSubmission",
    "getRequest",
    "getResponse",
    "getFormSession",
    "getCurrentFinisher",
    "getCurrentSiteLanguage",
];

fn find_method(name: &str) -> Option<&'static str> {
    let mut methods = METHODS.iter().copied();
    methods.find(|method| method.eq_ignore_ascii_case(name))
}

impl FormRuntime {
    fn call(&self, method: &str) -> Result<Value> {
        let root = self.form.root();
        let page = |page: Option<Rc<Renderable>>| page.map_or(Value::Null, |p| p.to_value());
        Ok(match method {
            "getIdentifier" => root.identifier().into(),
            "getType" => root.r#type().into(),
            "getLabel" => root.label().into(),
            "getTemplateName" => root.template_name().into(),
            "getRenderingOptions" => root.rendering_options().into(),
            "getRendererClassName" => self.form.renderer_class_name().into(),
            "getPages" => crate::model::list(self.form.pages()),
            "getCurrentPage" => page(self.current_page()),
            "getPreviousPage" => page(self.neighbour(-1)),
            "getNextPage" => page(self.neighbour(1)),
            "getPreviousEnabledPage" => page(self.previous_enabled_page()),
            "getNextEnabledPage" => page(self.next_enabled_page()),
            "getFormState" => self.state.borrow().to_value(),
            "getFormDefinition" => root.to_value(),
            "canProcessFormSubmission" => self.can_process_form_submission()?.into(),
            method => {
                return Err(Error::unsupported(format!(
                    "FormRuntime::{method}() in templates and expressions"
                )));
            }
        })
    }

    fn offset(offset: &Value) -> Result<String> {
        Ok(typo3_fluid_typo3::php::value_to_string(offset)?)
    }
}

impl Object for FormRuntime {
    fn class_name(&self) -> &str {
        class!("Domain\\Runtime\\FormRuntime")
    }

    fn instance_of(&self, name: &str) -> bool {
        [
            self.class_name(),
            class!("Domain\\Model\\Renderable\\RootRenderableInterface"),
            "ArrayAccess",
        ]
        .iter()
        .any(|known| known.eq_ignore_ascii_case(name.trim_start_matches('\\')))
    }

    fn has_method(&self, name: &str) -> bool {
        find_method(name).is_some()
    }

    fn call_method(&self, name: &str, _: Vec<Value>) -> Result<Value, typo3_php::Error> {
        let method = find_method(name).ok_or_else(|| {
            typo3_php::Error::new(
                typo3_php::Error::ERROR,
                format!("Call to undefined method {}::{name}()", self.class_name()),
            )
        })?;
        self.call(method).map_err(Into::into)
    }

    fn is_array_access(&self) -> bool {
        true
    }

    /// The value of an element comes before the property of the form with its name.
    fn offset_exists(&self, offset: &Value) -> bool {
        let Ok(name) = Self::offset(offset) else {
            return false;
        };
        self.element_value(&name)
            .is_ok_and(|value| !value.is_null())
            || ["get", "has", "is"]
                .iter()
                .any(|prefix| self.has_method(&format!("{prefix}{name}")))
    }

    fn offset_get(&self, offset: &Value) -> Result<Value, typo3_php::Error> {
        Ok(self.value(&Self::offset(offset)?)?)
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}
