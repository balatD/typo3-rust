//! The DI container of one request, as far as Extbase is concerned.

use std::cell::{OnceCell, RefCell};
use std::rc::{Rc, Weak};

use typo3_fluid_typo3::date::PhpDateTime;
use typo3_php::Value;

use crate::configuration::ConfigurationManager;
use crate::domain_object::DomainObject;
use crate::mvc::CacheService;
use crate::persistence::PersistenceManager;
use crate::property::PropertyMapper;
use crate::reflection::ClassSchema;
use crate::validation::ValidatorResolver;
use crate::{Error, HostServices, Registry, Result};

/// The declared classes, the services of the host and Extbase's singletons. The singletons and
/// the domain objects refer to it weakly, so it ends with the request.
pub struct Extbase {
    this: Weak<Extbase>,
    registry: Rc<Registry>,
    services: Rc<dyn HostServices>,
    configuration_manager: OnceCell<ConfigurationManager>,
    persistence_manager: OnceCell<PersistenceManager>,
    property_mapper: OnceCell<PropertyMapper>,
    validator_resolver: OnceCell<ValidatorResolver>,
    cache_service: CacheService,
    reported_error: RefCell<Option<Error>>,
}

impl Extbase {
    pub fn new(registry: Rc<Registry>, services: Rc<dyn HostServices>) -> Rc<Self> {
        Rc::new_cyclic(|this| Self {
            this: this.clone(),
            registry,
            services,
            configuration_manager: OnceCell::new(),
            persistence_manager: OnceCell::new(),
            property_mapper: OnceCell::new(),
            validator_resolver: OnceCell::new(),
            cache_service: CacheService::default(),
            reported_error: RefCell::new(None),
        })
    }

    /// The shared reference to this container, which is alive while it is borrowed.
    pub fn shared(&self) -> Rc<Self> {
        self.this.upgrade().expect("a container that is in use")
    }

    pub fn registry(&self) -> &Rc<Registry> {
        &self.registry
    }

    pub fn services(&self) -> &Rc<dyn HostServices> {
        &self.services
    }

    /// `ReflectionService::getClassSchema()`.
    pub fn class_schema(&self, class: &str) -> Result<Rc<ClassSchema>> {
        self.registry.class_schema(class)
    }

    /// `new $class(...$arguments)` of a domain object.
    pub fn create(&self, class: &str, arguments: Vec<Value>) -> Result<Rc<DomainObject>> {
        let object = self.instantiate(class)?;
        if object.schema().has_method("__construct") {
            object.call("__construct", arguments)?;
        }
        Ok(object)
    }

    /// `newInstanceWithoutConstructor()` of a domain object. Like upstream,
    /// `DataMapper::createEmptyObject()` has to call `initializeObject()` if the class has it.
    pub fn instantiate(&self, class: &str) -> Result<Rc<DomainObject>> {
        DomainObject::instantiate(self.class_schema(class)?, self.this.clone())
    }

    /// `new \DateTime()`, without microseconds.
    pub fn now(&self) -> Value {
        Value::object(PhpDateTime::new(
            self.services.now(),
            self.services.timezone(),
            false,
        ))
    }

    pub fn configuration_manager(&self) -> &ConfigurationManager {
        self.configuration_manager
            .get_or_init(|| ConfigurationManager::new(self.this.clone()))
    }

    pub fn persistence_manager(&self) -> &PersistenceManager {
        self.persistence_manager
            .get_or_init(|| PersistenceManager::new(self.this.clone()))
    }

    pub fn property_mapper(&self) -> &PropertyMapper {
        self.property_mapper
            .get_or_init(|| PropertyMapper::new(self.this.clone()))
    }

    pub fn validator_resolver(&self) -> &ValidatorResolver {
        self.validator_resolver
            .get_or_init(|| ValidatorResolver::new(self.this.clone()))
    }

    pub fn cache_service(&self) -> &CacheService {
        &self.cache_service
    }

    /// Keeps the first error of a place that cannot return one: `foreach`, `count()` and string
    /// conversion of lazy relations in templates. The caller of such code has to look for it
    /// with [`Extbase::take_reported_error`].
    pub fn report_error(&self, error: Error) {
        self.reported_error.borrow_mut().get_or_insert(error);
    }

    pub fn take_reported_error(&self) -> Option<Error> {
        self.reported_error.borrow_mut().take()
    }
}
