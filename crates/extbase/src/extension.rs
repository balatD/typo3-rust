//! Extensions as values: the classes an extension brings, by their PHP names.

use std::any::{Any, TypeId};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use typo3_condition::{ConditionProvider, ConditionProviders, SiteOfPage};
use typo3_core::Tca;
use typo3_core::event::{CoreEvent, CoreListener, Events};
use typo3_database::Connection;
use typo3_datahandler::{DataHandlerHook, Evaluation, HookContext};
use typo3_fluid::{ViewHelper, ViewHelperRegistry};
use typo3_page_renderer::JavaScriptModuleInstruction;
use typo3_php::{Array, Value};

use crate::command::Command;
use crate::domain_object::BackedEnum;
use crate::event::Event;
use crate::form_node::{
    DisplayCondition, FieldControl, FieldControlNode, FormDataProvider, FormNode, FormNodeContext,
    NodeResult,
};
use crate::middleware::{FrontendMiddleware, MiddlewareHost};
use crate::mvc::{
    ActionArguments, ActionContext, Controller, Response, RouteContext, RouteHandler,
};
use crate::persistence::RepositoryDefinition;
use crate::property::TypeConverter;
use crate::reflection::ClassSchema;
use crate::validation::Validator;
use crate::{Error, Extbase, Result};

pub type ViewHelperFactory = Rc<dyn Fn() -> Rc<dyn ViewHelper>>;

/// A PSR-14 event listener: gets the event object, which it downcasts to the event it expects.
pub type EventListener = Rc<dyn Fn(&mut dyn Any, &Extbase) -> Result<()>>;

/// What the listener of an event of the core gets besides the event: the services that exist without
/// a running plugin or module.
pub struct CoreServices {
    pub connection: Rc<Connection>,
    pub tca: Rc<Tca>,
    /// `$GLOBALS['TYPO3_CONF_VARS']`.
    pub configuration_variables: Array,
}

type CoreEventListener = Rc<dyn Fn(&mut dyn Any, &CoreServices) -> Result<()>>;

/// The services of the request for a hook of the DataHandler.
pub fn hook_services(
    context: &HookContext,
) -> std::result::Result<Rc<Extbase>, typo3_datahandler::Error> {
    let services = context.host()?.services()?;
    services
        .downcast()
        .map_err(|_| typo3_datahandler::Error::unsupported("the services of another host"))
}

/// The method of a service class that decides about an action with `#[Authorize]`.
pub type AuthorizationCallback = Rc<dyn Fn(&ActionContext, &ActionArguments) -> Result<bool>>;
/// Creates the object of a core type from the value of a field.
pub type CoreTypeConstructor = Rc<dyn Fn(&Value) -> Result<Value>>;

/// An `itemsProcFunc`: the items of a field from the items so far.
pub type ItemsProcessor = Rc<dyn Fn(&Rc<Extbase>, &ItemsField<'_>, Array) -> Result<Array>>;

/// What an `itemsProcFunc` knows about its field.
pub struct ItemsField<'f> {
    /// The `config` of the field.
    pub config: &'f Array,
    /// The record; in a form, the values of select fields are lists.
    pub row: &'f Array,
}

/// A `label_userFunc`: the title of a record from its table and row.
pub type RecordLabel = Rc<dyn Fn(&Rc<Extbase>, &str, &Array) -> Result<String>>;

/// The names of the items of the context menu that the record of a table does not have.
pub type HiddenMenuItems = Rc<dyn Fn(&str, &str) -> &'static [&'static str]>;

/// The preview of a content element for its row and the label of its type.
pub type PreviewRenderer = Rc<dyn Fn(&Rc<Extbase>, &Array, &str) -> Result<ContentPreview>>;

/// The script that tells the browser about an update signal, for the parameter of the signal.
pub type UpdateSignal = Rc<dyn Fn(&Value) -> JavaScriptModuleInstruction>;

#[derive(Default)]
pub struct ContentPreview {
    pub html: String,
    /// Title and message of an error above the page module.
    pub error: Option<(String, String)>,
}

/// A class whose objects hold the value of a single field, besides enums and PHP's own classes.
#[derive(Clone)]
pub enum ValueClass {
    /// A subclass of `DateTime`, or of `DateTimeImmutable`.
    DateTime { class: Rc<str>, immutable: bool },
    /// An implementation of `TypeInterface`, created from the value of the field.
    CoreType(CoreTypeConstructor),
}

/// The Rust classes of an extension. Its functions for TypoScript and TCA (`userFunc`,
/// `itemsProcFunc`) take types of the hosts and are registered with them.
#[derive(Default)]
pub struct Extension {
    key: String,
    classes: Vec<ClassSchema>,
    enums: Vec<BackedEnum>,
    value_classes: Vec<(String, ValueClass)>,
    controllers: Vec<Rc<dyn Controller>>,
    repositories: Vec<RepositoryDefinition>,
    validators: Vec<(String, Rc<dyn Validator>)>,
    type_converters: Vec<(String, Rc<dyn TypeConverter>)>,
    view_helpers: Vec<(String, ViewHelperFactory)>,
    event_listeners: Vec<(String, EventListener)>,
    core_event_listeners: Vec<(String, CoreEventListener)>,
    authorizations: Vec<(String, AuthorizationCallback)>,
    backend_routes: Vec<(String, RouteHandler)>,
    frontend_middlewares: Vec<(String, FrontendMiddleware)>,
    data_handler_hooks: Vec<(String, Rc<dyn DataHandlerHook>)>,
    evaluations: Vec<(String, Evaluation)>,
    hidden_menu_items: Vec<HiddenMenuItems>,
    preview_renderers: Vec<(String, PreviewRenderer)>,
    update_signals: Vec<(String, UpdateSignal)>,
    form_nodes: Vec<(String, FormNode)>,
    items_processors: Vec<(String, ItemsProcessor)>,
    record_labels: Vec<(String, RecordLabel)>,
    field_controls: Vec<(String, FieldControlNode)>,
    form_data_providers: Vec<(String, FormDataProvider)>,
    display_conditions: Vec<(String, DisplayCondition)>,
    evaluation_scripts: Vec<(String, (String, String))>,
    commands: Vec<Command>,
    provided: Vec<(TypeId, Rc<dyn Any>)>,
}

impl Extension {
    /// An extension by its key, e.g. "blog_example".
    pub fn new(key: &str) -> Self {
        Self {
            key: key.to_owned(),
            ..Self::default()
        }
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    /// A model.
    pub fn class(mut self, schema: ClassSchema) -> Self {
        self.classes.push(schema);
        self
    }

    pub fn enumeration(mut self, enumeration: BackedEnum) -> Self {
        self.enums.push(enumeration);
        self
    }

    /// A subclass of `DateTime` without own behaviour.
    pub fn date_time_class(self, class: &str) -> Self {
        self.date_class(class, false)
    }

    /// A subclass of `DateTimeImmutable` without own behaviour.
    pub fn date_time_immutable_class(self, class: &str) -> Self {
        self.date_class(class, true)
    }

    fn date_class(mut self, class: &str, immutable: bool) -> Self {
        let class = class.trim_start_matches('\\');
        let value_class = ValueClass::DateTime {
            class: class.into(),
            immutable,
        };
        self.value_classes.push((class.to_owned(), value_class));
        self
    }

    /// An implementation of `TypeInterface` with its constructor.
    pub fn core_type(
        mut self,
        class: &str,
        constructor: impl Fn(&Value) -> Result<Value> + 'static,
    ) -> Self {
        self.value_classes
            .push((class.to_owned(), ValueClass::CoreType(Rc::new(constructor))));
        self
    }

    /// A controller, registered under the class name of its schema.
    pub fn controller(mut self, controller: impl Controller + 'static) -> Self {
        self.controllers.push(Rc::new(controller));
        self
    }

    pub fn repository(mut self, repository: RepositoryDefinition) -> Self {
        self.repositories.push(repository);
        self
    }

    pub fn validator(mut self, class: &str, validator: impl Validator + 'static) -> Self {
        self.validators.push((class.to_owned(), Rc::new(validator)));
        self
    }

    pub fn type_converter(mut self, class: &str, converter: impl TypeConverter + 'static) -> Self {
        self.type_converters
            .push((class.to_owned(), Rc::new(converter)));
        self
    }

    pub fn view_helper(
        mut self,
        class: &str,
        factory: impl Fn() -> Rc<dyn ViewHelper> + 'static,
    ) -> Self {
        self.view_helpers.push((class.to_owned(), Rc::new(factory)));
        self
    }

    pub fn view_helper_classes(&self) -> impl Iterator<Item = &str> {
        self.view_helpers.iter().map(|(class, _)| class.as_str())
    }

    /// A listener of an event by class name: one of [`crate::event`] or of another extension. The
    /// listeners of an event run in the order they are registered in. `Unsupported` if the name is
    /// not that of the event the listener takes.
    pub fn event_listener<E: Event>(
        self,
        event: &str,
        listener: impl Fn(&mut E, &Extbase) -> Result<()> + 'static,
    ) -> Result<Self> {
        let event = event.trim_start_matches('\\');
        if event != E::CLASS {
            return Err(Error::unsupported(format!(
                "a listener of {} for the event {event}",
                E::CLASS
            )));
        }
        Ok(self.listen(listener))
    }

    /// [`Extension::event_listener`] with the event of the listener.
    pub fn listen<E: Event>(
        mut self,
        listener: impl Fn(&mut E, &Extbase) -> Result<()> + 'static,
    ) -> Self {
        let listener = move |event: &mut dyn Any, extbase: &Extbase| match event.downcast_mut() {
            Some(event) => listener(event, extbase),
            None => Ok(()),
        };
        self.event_listeners
            .push((E::CLASS.to_owned(), Rc::new(listener)));
        self
    }

    /// A listener of an event of the core, which is dispatched outside of plugins and modules, by
    /// class name. An error of the listener ends the request, so that it never gives access.
    /// `Unsupported` if the name is not that of the event the listener takes.
    pub fn core_event_listener<E: CoreEvent>(
        self,
        event: &str,
        listener: impl Fn(&mut E, &CoreServices) -> Result<()> + 'static,
    ) -> Result<Self> {
        let event = event.trim_start_matches('\\');
        if event != E::CLASS {
            return Err(Error::unsupported(format!(
                "a listener of {} for the event {event}",
                E::CLASS
            )));
        }
        Ok(self.listen_to_core(listener))
    }

    /// [`Extension::core_event_listener`] with the event of the listener.
    pub fn listen_to_core<E: CoreEvent>(
        mut self,
        listener: impl Fn(&mut E, &CoreServices) -> Result<()> + 'static,
    ) -> Self {
        let listener =
            move |event: &mut dyn Any, services: &CoreServices| match event.downcast_mut() {
                Some(event) => listener(event, services),
                None => Err(Error::unsupported(format!(
                    "another event than {}",
                    E::CLASS
                ))),
            };
        self.core_event_listeners
            .push((E::CLASS.to_owned(), Rc::new(listener)));
        self
    }

    /// Functions and variables for conditions, as a class in `Configuration/ExpressionLanguage.php` has
    /// them. They are asked for when conditions are evaluated.
    pub fn condition_provider(
        self,
        provider: impl Fn(&SiteOfPage) -> ConditionProvider + 'static,
    ) -> Self {
        self.listen_to_core(move |event: &mut ConditionProviders, _| {
            event.providers.push(provider(&event.site_of_page));
            Ok(())
        })
    }

    /// The `target` of backend routes: "Vendor\\Class::method", or "Vendor\\Class" for `__invoke()`.
    /// The server checks the access options of the route before it calls the handler: without
    /// `access: public` there is a user who is logged in, and the request has a valid token.
    pub fn backend_route(
        mut self,
        target: &str,
        handler: impl Fn(&RouteContext) -> Result<Response> + 'static,
    ) -> Self {
        self.backend_routes
            .push((target.to_owned(), Rc::new(handler)));
        self
    }

    /// The `target` of a middleware of the stack `frontend`. As in PHP,
    /// `Configuration/RequestMiddlewares.yaml` registers the class with its place among the others;
    /// without that the server does not start.
    pub fn frontend_middleware(
        mut self,
        class: &str,
        process: impl Fn(&dyn MiddlewareHost) -> Result<Option<Response>> + 'static,
    ) -> Self {
        let class = class.trim_start_matches('\\').to_owned();
        self.frontend_middlewares.push((class, Rc::new(process)));
        self
    }

    /// The class names of the frontend middlewares.
    pub fn frontend_middleware_classes(&self) -> impl Iterator<Item = &str> {
        self.frontend_middlewares
            .iter()
            .map(|(class, _)| class.as_str())
    }

    /// A class of the hooks `processDatamapClass`, `processCmdmapClass` or `checkModifyAccessList`.
    /// As in PHP, `ext_localconf.yaml` registers the class for one or more of them in
    /// `SC_OPTIONS`; without that the server does not start.
    pub fn data_handler_hook(mut self, class: &str, hook: impl DataHandlerHook + 'static) -> Self {
        let class = class.trim_start_matches('\\').to_owned();
        self.data_handler_hooks.push((class, Rc::new(hook)));
        self
    }

    /// The class names of the hooks of the DataHandler.
    pub fn data_handler_hook_classes(&self) -> impl Iterator<Item = &str> {
        self.data_handler_hooks
            .iter()
            .map(|(class, _)| class.as_str())
    }

    /// `evaluateFieldValue()` of a class that `eval` of a field names. As in PHP,
    /// `ext_localconf.yaml` registers the class in `SC_OPTIONS/tce/formevals`.
    pub fn evaluation(mut self, class: &str, evaluate: impl Fn(&str) -> String + 'static) -> Self {
        let class = class.trim_start_matches('\\').to_owned();
        self.evaluations.push((class, Rc::new(evaluate)));
        self
    }

    /// An item provider that takes items out of the context menu.
    pub fn hide_context_menu_items(
        mut self,
        items: impl Fn(&str, &str) -> &'static [&'static str] + 'static,
    ) -> Self {
        self.hidden_menu_items.push(Rc::new(items));
        self
    }

    /// `renderPageModulePreviewContent()` of a class that `previewRenderer` of a content type names;
    /// header, footer and the link to the form stay those of `StandardContentPreviewRenderer`.
    pub fn preview_renderer(
        mut self,
        class: &str,
        render: impl Fn(&Rc<Extbase>, &Array, &str) -> Result<ContentPreview> + 'static,
    ) -> Self {
        self.preview_renderers
            .push((class.to_owned(), Rc::new(render)));
        self
    }

    /// A function in `SC_OPTIONS/t3lib/class.t3lib_befunc.php/updateSignalHook`, for a signal that
    /// `BackendUtility::setUpdateSignal()` has set: the next module answers with the script.
    pub fn update_signal(
        mut self,
        name: &str,
        script: impl Fn(&Value) -> JavaScriptModuleInstruction + 'static,
    ) -> Self {
        self.update_signals.push((name.to_owned(), Rc::new(script)));
        self
    }

    /// `render()` of a FormEngine node: an element, a field information or a field wizard. As in PHP,
    /// `ext_localconf.yaml` registers the class in `SYS/formEngine/nodeRegistry`.
    pub fn form_node(
        mut self,
        class: &str,
        render: impl Fn(&FormNodeContext) -> Result<NodeResult> + 'static,
    ) -> Self {
        let class = class.trim_start_matches('\\').to_owned();
        self.form_nodes.push((class, Rc::new(render)));
        self
    }

    /// The class names of the FormEngine nodes and field controls.
    pub fn form_node_classes(&self) -> impl Iterator<Item = &str> {
        let controls = self.field_controls.iter().map(|(class, _)| class.as_str());
        let nodes = self.form_nodes.iter().map(|(class, _)| class.as_str());
        nodes.chain(controls)
    }

    /// `render()` of a field control, registered like [`Extension::form_node`].
    pub fn field_control(
        mut self,
        class: &str,
        render: impl Fn(&FormNodeContext) -> Result<Option<FieldControl>> + 'static,
    ) -> Self {
        self.field_controls
            .push((class.to_owned(), Rc::new(render)));
        self
    }

    /// `addData()` of a form data provider. As in PHP, `ext_localconf.yaml` registers the class in
    /// `SYS/formEngine/formDataGroup` with its place among the others.
    pub fn form_data_provider(
        mut self,
        class: &str,
        add_data: impl Fn(&Rc<Extbase>, &mut Array) -> Result<()> + 'static,
    ) -> Self {
        self.form_data_providers
            .push((class.to_owned(), Rc::new(add_data)));
        self
    }

    /// The class names of the form data providers.
    pub fn form_data_provider_classes(&self) -> impl Iterator<Item = &str> {
        self.form_data_providers
            .iter()
            .map(|(class, _)| class.as_str())
    }

    /// The function "Vendor\\Class->method" of a `displayCond` with "USER:".
    pub fn display_condition(
        mut self,
        function: &str,
        is_shown: impl Fn(&Rc<Extbase>, &Array, &[String]) -> Result<bool> + 'static,
    ) -> Self {
        self.display_conditions
            .push((function.to_owned(), Rc::new(is_shown)));
        self
    }

    /// `returnFieldJS()` of an evaluation: the JavaScript module and its export.
    pub fn evaluation_script(mut self, class: &str, module: &str, export: &str) -> Self {
        let script = (module.to_owned(), export.to_owned());
        self.evaluation_scripts.push((class.to_owned(), script));
        self
    }

    /// The function "Vendor\\Class->method" of an `itemsProcFunc` that needs the services of the request.
    pub fn items_processor(
        mut self,
        function: &str,
        process: impl Fn(&Rc<Extbase>, &ItemsField<'_>, Array) -> Result<Array> + 'static,
    ) -> Self {
        self.items_processors
            .push((function.to_owned(), Rc::new(process)));
        self
    }

    /// The function "Vendor\\Class->method" of a `label_userFunc`. It returns the title of a record.
    pub fn record_label(
        mut self,
        function: &str,
        label: impl Fn(&Rc<Extbase>, &str, &Array) -> Result<String> + 'static,
    ) -> Self {
        self.record_labels
            .push((function.to_owned(), Rc::new(label)));
        self
    }

    /// A console command, which `typo3-rust command <name>` runs.
    pub fn command(mut self, command: Command) -> Self {
        self.commands.push(command);
        self
    }

    /// A value for other extensions, which get it by its type with [`Registry::provided`]. It lives
    /// until the instance boots again.
    pub fn provide<T: 'static>(mut self, value: T) -> Self {
        self.provided.push((TypeId::of::<T>(), Rc::new(value)));
        self
    }

    /// The values of a type from [`Extension::provide`].
    pub fn provided<T: 'static>(&self) -> impl Iterator<Item = &T> {
        let values = self.provided.iter();
        values.filter_map(|(_, value)| value.downcast_ref())
    }

    /// The callback `[$class, $method]` of `#[Authorize]`.
    pub fn authorization(
        mut self,
        class: &str,
        method: &str,
        callback: impl Fn(&ActionContext, &ActionArguments) -> Result<bool> + 'static,
    ) -> Self {
        self.authorizations
            .push((format!("{class}::{method}"), Rc::new(callback)));
        self
    }
}

/// Classes by name; PHP class names ignore ASCII case.
struct Table<T> {
    what: &'static str,
    entries: HashMap<String, T>,
}

fn key(class: &str) -> String {
    class.trim_start_matches('\\').to_ascii_lowercase()
}

impl<T: Clone> Table<T> {
    fn new(what: &'static str) -> Self {
        Self {
            what,
            entries: HashMap::new(),
        }
    }

    /// Later extensions replace classes of earlier ones, which is how PHP's `XCLASS` ends up.
    fn insert(&mut self, class: &str, entry: T) {
        self.entries.insert(key(class), entry);
    }

    fn find(&self, class: &str) -> Option<T> {
        self.entries.get(&key(class)).cloned()
    }

    fn get(&self, class: &str) -> Result<T> {
        self.find(class).ok_or_else(|| {
            Error::unsupported(format!(
                "the {} {class} without Rust implementation",
                self.what
            ))
        })
    }
}

/// The classes of all extensions of an instance.
pub struct Registry {
    extension_keys: Vec<String>,
    classes: Table<Rc<ClassSchema>>,
    enums: Table<BackedEnum>,
    value_classes: Table<ValueClass>,
    controllers: Table<Rc<dyn Controller>>,
    repositories: Table<Rc<RepositoryDefinition>>,
    validators: Table<Rc<dyn Validator>>,
    type_converters: Table<(Rc<str>, Rc<dyn TypeConverter>)>,
    view_helpers: Vec<(String, ViewHelperFactory)>,
    event_listeners: HashMap<String, Vec<EventListener>>,
    core_event_listeners: Vec<(String, CoreEventListener)>,
    authorizations: Table<AuthorizationCallback>,
    backend_routes: Table<RouteHandler>,
    frontend_middlewares: Table<FrontendMiddleware>,
    data_handler_hooks: Table<Rc<dyn DataHandlerHook>>,
    preview_renderers: Table<PreviewRenderer>,
    update_signals: HashMap<String, UpdateSignal>,
    form_nodes: Table<FormNode>,
    items_processors: Table<ItemsProcessor>,
    record_labels: Table<RecordLabel>,
    field_controls: Table<FieldControlNode>,
    form_data_providers: Table<FormDataProvider>,
    display_conditions: Table<DisplayCondition>,
    evaluation_scripts: HashMap<String, (String, String)>,
    commands: BTreeMap<String, Command>,
    hidden_menu_items: Vec<HiddenMenuItems>,
    evaluations: Vec<(String, Evaluation)>,
    provided: Vec<(TypeId, Rc<dyn Any>)>,
}

impl Registry {
    /// Extbase's own classes and those of the given extensions, in loading order.
    pub fn new(extensions: impl IntoIterator<Item = Extension>) -> Rc<Self> {
        let mut registry = Self {
            extension_keys: Vec::new(),
            classes: Table::new("class"),
            enums: Table::new("enum"),
            value_classes: Table::new("value class"),
            controllers: Table::new("controller"),
            repositories: Table::new("repository"),
            validators: Table::new("validator"),
            type_converters: Table::new("type converter"),
            view_helpers: Vec::new(),
            event_listeners: HashMap::new(),
            core_event_listeners: Vec::new(),
            authorizations: Table::new("authorization callback"),
            backend_routes: Table::new("backend route target"),
            frontend_middlewares: Table::new("frontend middleware"),
            data_handler_hooks: Table::new("DataHandler hook"),
            preview_renderers: Table::new("preview renderer"),
            update_signals: HashMap::new(),
            form_nodes: Table::new("FormEngine node"),
            items_processors: Table::new("itemsProcFunc"),
            record_labels: Table::new("label_userFunc"),
            field_controls: Table::new("field control"),
            form_data_providers: Table::new("form data provider"),
            display_conditions: Table::new("display condition user function"),
            evaluation_scripts: HashMap::new(),
            commands: BTreeMap::new(),
            hidden_menu_items: Vec::new(),
            evaluations: Vec::new(),
            provided: Vec::new(),
        };
        for extension in std::iter::once(crate::domain::extension()).chain(extensions) {
            registry.add(extension);
        }
        Rc::new(registry)
    }

    fn add(&mut self, extension: Extension) {
        self.extension_keys.push(extension.key);
        for schema in extension.classes {
            let class = schema.class_name().to_owned();
            self.classes.insert(&class, Rc::new(schema));
        }
        for enumeration in extension.enums {
            let class = enumeration.class_name().to_owned();
            self.enums.insert(&class, enumeration);
        }
        for (class, value_class) in extension.value_classes {
            self.value_classes.insert(&class, value_class);
        }
        for controller in extension.controllers {
            let schema = controller.schema();
            let class = schema.class_name().to_owned();
            self.classes.insert(&class, Rc::new(schema));
            self.controllers.insert(&class, controller);
        }
        for repository in extension.repositories {
            let class = repository.class_name().to_owned();
            self.repositories.insert(&class, Rc::new(repository));
        }
        for (class, validator) in extension.validators {
            self.validators.insert(&class, validator);
        }
        for (class, converter) in extension.type_converters {
            let name = class.trim_start_matches('\\').into();
            self.type_converters.insert(&class, (name, converter));
        }
        self.view_helpers.extend(extension.view_helpers);
        for (event, listener) in extension.event_listeners {
            self.event_listeners
                .entry(event)
                .or_default()
                .push(listener);
        }
        self.core_event_listeners
            .extend(extension.core_event_listeners);
        for (name, callback) in extension.authorizations {
            self.authorizations.insert(&name, callback);
        }
        for (target, handler) in extension.backend_routes {
            self.backend_routes.insert(&target, handler);
        }
        for (class, middleware) in extension.frontend_middlewares {
            self.frontend_middlewares.insert(&class, middleware);
        }
        for (class, hook) in extension.data_handler_hooks {
            self.data_handler_hooks.insert(&class, hook);
        }
        for (class, renderer) in extension.preview_renderers {
            self.preview_renderers.insert(&class, renderer);
        }
        self.update_signals.extend(extension.update_signals);
        for (class, node) in extension.form_nodes {
            self.form_nodes.insert(&class, node);
        }
        for (function, processor) in extension.items_processors {
            self.items_processors.insert(&function, processor);
        }
        for (function, label) in extension.record_labels {
            self.record_labels.insert(&function, label);
        }
        for (class, control) in extension.field_controls {
            self.field_controls.insert(&class, control);
        }
        for (class, provider) in extension.form_data_providers {
            self.form_data_providers.insert(&class, provider);
        }
        for (function, condition) in extension.display_conditions {
            self.display_conditions.insert(&function, condition);
        }
        self.evaluation_scripts.extend(extension.evaluation_scripts);
        for command in extension.commands {
            self.commands.insert(command.name.clone(), command);
        }
        self.hidden_menu_items.extend(extension.hidden_menu_items);
        self.evaluations.extend(extension.evaluations);
        self.provided.extend(extension.provided);
    }

    pub fn extension_keys(&self) -> &[String] {
        &self.extension_keys
    }

    pub fn class_schema(&self, class: &str) -> Result<Rc<ClassSchema>> {
        self.classes.get(class)
    }

    /// Whether a model or controller is declared (`class_exists()` for these classes).
    pub fn has_class(&self, class: &str) -> bool {
        self.classes.find(class).is_some()
    }

    /// The enum of a property type, `None` if the class is no declared enum.
    pub fn enumeration(&self, class: &str) -> Option<BackedEnum> {
        self.enums.find(class)
    }

    /// The date or core type class of a property type, `None` if the class is neither.
    pub fn value_class(&self, class: &str) -> Option<ValueClass> {
        self.value_classes.find(class)
    }

    pub fn controller(&self, class: &str) -> Result<Rc<dyn Controller>> {
        self.controllers.get(class)
    }

    pub fn repository(&self, class: &str) -> Result<Rc<RepositoryDefinition>> {
        self.repositories.get(class)
    }

    /// The validator of an extension; Extbase's own ones belong to `ValidatorResolver`.
    pub fn validator(&self, class: &str) -> Result<Rc<dyn Validator>> {
        self.validators.get(class)
    }

    pub fn has_validator(&self, class: &str) -> bool {
        self.validators.find(class).is_some()
    }

    /// The type converter of an extension; Extbase's own ones belong to `PropertyMapper`.
    pub fn type_converter(&self, class: &str) -> Result<Rc<dyn TypeConverter>> {
        Ok(self.type_converters.get(class)?.1)
    }

    /// The type converters of all extensions with their class names.
    pub(crate) fn type_converters(&self) -> Vec<(Rc<str>, Rc<dyn TypeConverter>)> {
        let mut converters: Vec<_> = self.type_converters.entries.values().cloned().collect();
        converters.sort_by(|(a, _), (b, _)| a.cmp(b));
        converters
    }

    pub(crate) fn event_listeners(&self, event: &str) -> &[EventListener] {
        self.event_listeners.get(event).map_or(&[], Vec::as_slice)
    }

    pub fn has_event_listeners(&self, event: &str) -> bool {
        self.event_listeners.contains_key(event)
    }

    /// The dispatcher for the events of the core with the listeners of all extensions.
    pub fn core_events(&self, services: CoreServices) -> Events {
        let services = Rc::new(services);
        Events::new(self.core_event_listeners.iter().map(|(event, listener)| {
            let (listener, services) = (listener.clone(), services.clone());
            let run: CoreListener =
                Rc::new(move |event| listener(event, &services).map_err(Into::into));
            (event.clone(), run)
        }))
    }

    pub(crate) fn authorization(&self, class: &str, method: &str) -> Result<AuthorizationCallback> {
        self.authorizations.get(&format!("{class}::{method}"))
    }

    /// The handler for the target of a backend route, if an extension brings one.
    pub fn backend_route(&self, target: &str) -> Option<RouteHandler> {
        self.backend_routes.find(target)
    }

    /// The frontend middleware of a class name, if an extension brings one.
    pub fn frontend_middleware(&self, class: &str) -> Option<FrontendMiddleware> {
        self.frontend_middlewares.find(class)
    }

    /// The hook of a class name, if an extension brings one.
    pub fn data_handler_hook(&self, class: &str) -> Option<Rc<dyn DataHandlerHook>> {
        self.data_handler_hooks.find(class)
    }

    pub fn hides_context_menu_item(&self, table: &str, identifier: &str, item: &str) -> bool {
        let mut providers = self.hidden_menu_items.iter();
        providers.any(|items| items(table, identifier).contains(&item))
    }

    pub fn preview_renderer(&self, class: &str) -> Option<PreviewRenderer> {
        self.preview_renderers.find(class)
    }

    pub fn update_signal(&self, name: &str) -> Option<UpdateSignal> {
        self.update_signals.get(name).cloned()
    }

    /// The FormEngine node of a class; `Unsupported` if no extension brings it.
    pub fn form_node(&self, class: &str) -> Result<FormNode> {
        self.form_nodes.get(class)
    }

    /// The `itemsProcFunc` of a function, if an extension brings one.
    pub fn items_processor(&self, function: &str) -> Option<ItemsProcessor> {
        self.items_processors.find(function)
    }

    /// The `label_userFunc` of a function, if an extension brings one.
    pub fn record_label(&self, function: &str) -> Option<RecordLabel> {
        self.record_labels.find(function)
    }

    /// The field control of a class; `Unsupported` if no extension brings it.
    pub fn field_control(&self, class: &str) -> Result<FieldControlNode> {
        self.field_controls.get(class)
    }

    /// The form data provider of a class; `Unsupported` if no extension brings it.
    pub fn form_data_provider(&self, class: &str) -> Result<FormDataProvider> {
        self.form_data_providers.get(class)
    }

    /// The display condition of a function; `Unsupported` if no extension brings it.
    pub fn display_condition(&self, function: &str) -> Result<DisplayCondition> {
        self.display_conditions.get(function)
    }

    /// The JavaScript module of an evaluation and its export.
    pub fn evaluation_script(&self, class: &str) -> Option<&(String, String)> {
        self.evaluation_scripts.get(class)
    }

    /// The console commands of all extensions by name.
    pub fn commands(&self) -> &BTreeMap<String, Command> {
        &self.commands
    }

    /// The evaluations of all extensions by class name.
    pub fn evaluations(&self) -> &[(String, Evaluation)] {
        &self.evaluations
    }

    /// The values of a type from [`Extension::provide`], in loading order.
    pub fn provided<T: 'static>(&self) -> impl Iterator<Item = Rc<T>> {
        let values = self.provided.iter();
        values
            .filter(|(id, _)| *id == TypeId::of::<T>())
            .filter_map(|(_, value)| value.clone().downcast().ok())
    }

    /// Makes the ViewHelpers of Extbase and the extensions known to the template engine. The
    /// hosts call it for the views of every request, also outside of plugins.
    pub fn register_view_helpers(&self, registry: &ViewHelperRegistry) {
        crate::view_helpers::register(registry);
        for (class, factory) in &self.view_helpers {
            let factory = factory.clone();
            registry.register(class, move || factory());
        }
    }
}
