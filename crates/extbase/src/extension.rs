//! Extensions as values: the classes an extension brings, by their PHP names.

use std::any::Any;
use std::collections::HashMap;
use std::rc::Rc;

use typo3_fluid::{ViewHelper, ViewHelperRegistry};

use crate::domain_object::BackedEnum;
use crate::mvc::{ActionArguments, ActionContext, Controller};
use crate::persistence::RepositoryDefinition;
use crate::property::TypeConverter;
use crate::reflection::ClassSchema;
use crate::validation::Validator;
use crate::{Error, Extbase, Result};

pub type ViewHelperFactory = Rc<dyn Fn() -> Rc<dyn ViewHelper>>;

/// A PSR-14 event listener: gets the event object, which it downcasts to the event it expects.
pub type EventListener = Rc<dyn Fn(&mut dyn Any, &Extbase) -> Result<()>>;

/// The method of a service class that decides about an action with `#[Authorize]`.
pub type AuthorizationCallback = Rc<dyn Fn(&ActionContext, &ActionArguments) -> Result<bool>>;

/// The Rust classes of an extension. Its functions for TypoScript and TCA (`userFunc`,
/// `itemsProcFunc`) take types of the hosts and are registered with them.
#[derive(Default)]
pub struct Extension {
    key: String,
    classes: Vec<ClassSchema>,
    enums: Vec<BackedEnum>,
    controllers: Vec<Rc<dyn Controller>>,
    repositories: Vec<RepositoryDefinition>,
    validators: Vec<(String, Rc<dyn Validator>)>,
    type_converters: Vec<(String, Rc<dyn TypeConverter>)>,
    view_helpers: Vec<(String, ViewHelperFactory)>,
    event_listeners: Vec<(String, EventListener)>,
    authorizations: Vec<(String, AuthorizationCallback)>,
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

    /// An event listener by class name, or "Class::method" where the listener has a method name.
    /// Which events it gets in which order is configuration.
    pub fn event_listener(
        mut self,
        class: &str,
        listener: impl Fn(&mut dyn Any, &Extbase) -> Result<()> + 'static,
    ) -> Self {
        self.event_listeners
            .push((class.to_owned(), Rc::new(listener)));
        self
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
    controllers: Table<Rc<dyn Controller>>,
    repositories: Table<Rc<RepositoryDefinition>>,
    validators: Table<Rc<dyn Validator>>,
    type_converters: Table<Rc<dyn TypeConverter>>,
    view_helpers: Vec<(String, ViewHelperFactory)>,
    event_listeners: Table<EventListener>,
    authorizations: Table<AuthorizationCallback>,
}

impl Registry {
    /// Extbase's own classes and those of the given extensions, in loading order.
    pub fn new(extensions: impl IntoIterator<Item = Extension>) -> Rc<Self> {
        let mut registry = Self {
            extension_keys: Vec::new(),
            classes: Table::new("class"),
            enums: Table::new("enum"),
            controllers: Table::new("controller"),
            repositories: Table::new("repository"),
            validators: Table::new("validator"),
            type_converters: Table::new("type converter"),
            view_helpers: Vec::new(),
            event_listeners: Table::new("event listener"),
            authorizations: Table::new("authorization callback"),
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
            self.type_converters.insert(&class, converter);
        }
        self.view_helpers.extend(extension.view_helpers);
        for (class, listener) in extension.event_listeners {
            self.event_listeners.insert(&class, listener);
        }
        for (name, callback) in extension.authorizations {
            self.authorizations.insert(&name, callback);
        }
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
        self.type_converters.get(class)
    }

    pub fn event_listener(&self, class: &str) -> Result<EventListener> {
        self.event_listeners.get(class)
    }

    pub(crate) fn authorization(&self, class: &str, method: &str) -> Result<AuthorizationCallback> {
        self.authorizations.get(&format!("{class}::{method}"))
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
