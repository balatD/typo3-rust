//! `ClassSchema`: the properties and methods of a class with their Extbase attributes.
//!
//! Upstream reflects them from the PHP class; here an extension declares them. Declare what the
//! PHP class has: the oracle test of the crate shows how to compare a declaration with what
//! `ReflectionService` reports.

use std::fmt;
use std::rc::Rc;

use indexmap::{IndexMap, IndexSet};
use typo3_php::{Array, Value};

use super::attributes::ucfirst;
use super::types::value_name;
use super::{Authorize, FileUpload, RateLimit, Type, Types, ValidatorDefinition};
use crate::domain_object::{self, DomainObject};
use crate::persistence::{LAZY_LOADING_PROXY, LAZY_OBJECT_STORAGE, OBJECT_STORAGE, ObjectStorage};
use crate::validation::Constraint;
use crate::{Error, Result};

const NAMESPACE: &str = "TYPO3\\CMS\\Extbase\\Reflection\\ClassSchema\\Exception\\";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Visibility {
    Public,
    Protected,
    Private,
}

impl Visibility {
    pub fn as_str(self) -> &'static str {
        match self {
            Visibility::Public => "public",
            Visibility::Protected => "protected",
            Visibility::Private => "private",
        }
    }
}

fn validators_of(
    list: &mut Vec<ValidatorDefinition>,
    name: &str,
    options: impl IntoIterator<Item = (&'static str, Value)>,
) {
    list.push(ValidatorDefinition::new(
        name,
        options.into_iter().collect::<Array>(),
    ));
}

/// A property of a class.
#[derive(Debug, Clone)]
pub struct Property {
    name: String,
    visibility: Visibility,
    /// The type PHP enforces, `None` for untyped properties.
    declared: Option<Types>,
    documented: Option<Types>,
    types: Vec<Type>,
    default: Option<Value>,
    lazy: bool,
    transient: bool,
    cascade: Option<String>,
    validators: Vec<ValidatorDefinition>,
    file_upload: Option<FileUpload>,
    declaring_class: String,
}

impl Property {
    /// A protected property with the type of its PHP declaration (collections with their
    /// documented element type). Without [`Property::default`] it is uninitialized, as in PHP.
    pub fn new(name: &str, types: impl Into<Types>) -> Self {
        let declared = types.into();
        Self {
            types: declared.reported(),
            declared: Some(declared),
            ..Self::untyped(name)
        }
    }

    /// A property without type declaration, initially null.
    pub fn untyped(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            visibility: Visibility::Protected,
            declared: None,
            documented: None,
            types: Vec::new(),
            default: None,
            lazy: false,
            transient: false,
            cascade: None,
            validators: Vec::new(),
            file_upload: None,
            declaring_class: String::new(),
        }
    }

    pub fn public(mut self) -> Self {
        self.visibility = Visibility::Public;
        self
    }

    pub fn private(mut self) -> Self {
        self.visibility = Visibility::Private;
        self
    }

    pub fn default(mut self, value: impl Into<Value>) -> Self {
        self.default = Some(value.into());
        self
    }

    /// The type of a `@var` tag where it differs from the declared type.
    pub fn documented(mut self, types: impl Into<Types>) -> Self {
        let types = types.into();
        self.types = types.reported();
        self.documented = Some(types);
        self
    }

    /// `#[ORM\Lazy]`.
    pub fn lazy(mut self) -> Self {
        self.lazy = true;
        self
    }

    /// `#[ORM\Transient]`.
    pub fn transient(mut self) -> Self {
        self.transient = true;
        self
    }

    /// `#[ORM\Cascade('remove')]`.
    pub fn cascade_remove(mut self) -> Self {
        self.cascade = Some("remove".into());
        self
    }

    /// `#[Validate($name)]`.
    pub fn validate(self, name: &str) -> Self {
        self.validate_with(name, [])
    }

    /// `#[Validate($name, $options)]`.
    pub fn validate_with(
        mut self,
        name: &str,
        options: impl IntoIterator<Item = (&'static str, Value)>,
    ) -> Self {
        validators_of(&mut self.validators, name, options);
        self
    }

    /// A constraint of symfony/validator as attribute.
    pub fn constraint(mut self, constraint: impl Constraint + 'static) -> Self {
        let definition = ValidatorDefinition::constraint(Rc::new(constraint));
        self.validators.push(definition);
        self
    }

    /// `#[FileUpload]`.
    pub fn file_upload(mut self, file_upload: FileUpload) -> Self {
        self.file_upload = Some(file_upload);
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn visibility(&self) -> Visibility {
        self.visibility
    }

    /// `getTypes()`: empty for `mixed` and unknown types.
    pub fn types(&self) -> &[Type] {
        &self.types
    }

    /// `getFilteredTypes($property->filterLazyLoadingProxyAndLazyObjectStorage(...))`.
    pub fn non_proxy_types(&self) -> Vec<&Type> {
        self.types
            .iter()
            .filter(|t| {
                !matches!(
                    t.class_name.as_deref(),
                    Some(LAZY_LOADING_PROXY | LAZY_OBJECT_STORAGE)
                )
            })
            .collect()
    }

    /// `getPrimaryType()`: the first type except `LazyLoadingProxy`.
    pub fn primary_type(&self) -> Option<&Type> {
        self.types
            .iter()
            .find(|t| t.class_name.as_deref() != Some(LAZY_LOADING_PROXY))
    }

    /// `getPrimaryCollectionValueType()`.
    pub fn primary_collection_value_type(&self) -> Option<&Type> {
        self.primary_type()?.collection.as_ref()?.values.first()
    }

    pub fn is_object_storage_type(&self) -> bool {
        self.types.iter().any(|t| {
            matches!(
                t.class_name.as_deref(),
                Some(OBJECT_STORAGE | LAZY_OBJECT_STORAGE)
            )
        })
    }

    pub fn is_nullable(&self) -> bool {
        self.primary_type().is_none_or(|t| t.nullable)
    }

    pub fn is_lazy(&self) -> bool {
        self.lazy
    }

    pub fn is_transient(&self) -> bool {
        self.transient
    }

    /// `getCascadeValue()`.
    pub fn cascade(&self) -> Option<&str> {
        self.cascade.as_deref()
    }

    pub fn validators(&self) -> &[ValidatorDefinition] {
        &self.validators
    }

    pub fn file_upload_configuration(&self) -> Option<&FileUpload> {
        self.file_upload.as_ref()
    }

    /// The value of a new object, `None` while the property is uninitialized.
    pub(crate) fn initial_value(&self) -> Option<Value> {
        match (&self.default, &self.declared) {
            (None, None) => Some(Value::Null),
            (default, _) => default.clone(),
        }
    }

    /// The value as the typed property takes it, or PHP's `TypeError`.
    pub(crate) fn assign(&self, value: Value) -> Result<Value> {
        let Some(declared) = &self.declared else {
            return Ok(value);
        };
        let given = value_name(&value);
        declared.assign(value).ok_or_else(|| {
            Error::new(
                typo3_php::Error::TYPE_ERROR,
                0,
                format!(
                    "Cannot assign {given} to property {}::${} of type {declared}",
                    self.declaring_class, self.name
                ),
            )
        })
    }

    /// The type PHP enforces.
    pub(crate) fn declared(&self) -> Option<&Types> {
        self.declared.as_ref()
    }

    pub(crate) fn uninitialized(&self) -> Error {
        Error::new(
            typo3_php::Error::ERROR,
            0,
            format!(
                "Typed property {}::${} must not be accessed before initialization",
                self.declaring_class, self.name
            ),
        )
    }
}

/// A parameter of a method (`MethodParameter`).
#[derive(Debug, Clone)]
pub struct Parameter {
    name: String,
    declared: Option<Types>,
    documented: Option<Type>,
    default: Option<Value>,
    ignore_validation: bool,
    validators: Vec<ValidatorDefinition>,
}

impl Parameter {
    pub fn new(name: &str, types: impl Into<Types>) -> Self {
        Self {
            declared: Some(types.into()),
            ..Self::untyped(name)
        }
    }

    pub fn untyped(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            declared: None,
            documented: None,
            default: None,
            ignore_validation: false,
            validators: Vec::new(),
        }
    }

    /// The type of the `@param` tag of an untyped parameter.
    pub fn documented(mut self, documented: Type) -> Self {
        self.documented = Some(documented);
        self
    }

    /// Makes the parameter optional.
    pub fn default(mut self, value: impl Into<Value>) -> Self {
        self.default = Some(value.into());
        self
    }

    /// `#[IgnoreValidation]`.
    pub fn ignore_validation(mut self) -> Self {
        self.ignore_validation = true;
        self
    }

    /// `#[Validate($name)]`.
    pub fn validate(self, name: &str) -> Self {
        self.validate_with(name, [])
    }

    /// `#[Validate($name, $options)]`.
    pub fn validate_with(
        mut self,
        name: &str,
        options: impl IntoIterator<Item = (&'static str, Value)>,
    ) -> Self {
        validators_of(&mut self.validators, name, options);
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// `getType()`: a class name or builtin type, `None` for union types.
    pub fn type_name(&self) -> Option<String> {
        match (&self.declared, &self.documented) {
            (Some(declared), _) => declared.single_name(),
            (None, documented) => documented.as_ref().map(|t| t.name().to_owned()),
        }
    }

    pub fn allows_null(&self) -> bool {
        self.declared.as_ref().is_none_or(Types::is_nullable)
    }

    /// The type PHP enforces.
    pub(crate) fn declared(&self) -> Option<&Types> {
        self.declared.as_ref()
    }

    pub fn is_optional(&self) -> bool {
        self.default.is_some()
    }

    pub fn default_value(&self) -> Option<&Value> {
        self.default.as_ref()
    }

    pub fn ignores_validation(&self) -> bool {
        self.ignore_validation
    }

    pub fn validators(&self) -> &[ValidatorDefinition] {
        &self.validators
    }
}

/// The Rust implementation of a method: gets the object and one argument for each declared
/// parameter, checked against its type and completed with the defaults.
pub type MethodBody = Rc<dyn Fn(&DomainObject, &[Value]) -> Result<Value>>;

/// A method of a class. Actions of controllers have no body, see [`crate::mvc::Controller`].
#[derive(Clone)]
pub struct Method {
    name: String,
    visibility: Visibility,
    parameters: Vec<Parameter>,
    body: Option<MethodBody>,
    authorize: Vec<Authorize>,
    rate_limit: Option<RateLimit>,
    declaring_class: String,
}

impl fmt::Debug for Method {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Method")
            .field("name", &self.name)
            .field("visibility", &self.visibility)
            .field("parameters", &self.parameters)
            .finish_non_exhaustive()
    }
}

impl Method {
    /// A public method.
    pub fn new(
        name: &str,
        body: impl Fn(&DomainObject, &[Value]) -> Result<Value> + 'static,
    ) -> Self {
        Self {
            body: Some(Rc::new(body)),
            ..Self::action(name)
        }
    }

    /// An action of a controller by its method name, e.g. "listAction".
    pub fn action(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            visibility: Visibility::Public,
            parameters: Vec::new(),
            body: None,
            authorize: Vec::new(),
            rate_limit: None,
            declaring_class: String::new(),
        }
    }

    pub fn protected(mut self) -> Self {
        self.visibility = Visibility::Protected;
        self
    }

    pub fn private(mut self) -> Self {
        self.visibility = Visibility::Private;
        self
    }

    pub fn parameter(mut self, parameter: Parameter) -> Self {
        self.parameters.push(parameter);
        self
    }

    /// `#[Authorize]`, repeatable.
    pub fn authorize(mut self, authorize: Authorize) -> Self {
        self.authorize.push(authorize);
        self
    }

    /// `#[RateLimit]`.
    pub fn rate_limit(mut self, rate_limit: RateLimit) -> Self {
        self.rate_limit = Some(rate_limit);
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn visibility(&self) -> Visibility {
        self.visibility
    }

    pub fn parameters(&self) -> &[Parameter] {
        &self.parameters
    }

    pub fn authorizations(&self) -> &[Authorize] {
        &self.authorize
    }

    pub fn rate_limit_configuration(&self) -> Option<&RateLimit> {
        self.rate_limit.as_ref()
    }

    pub(crate) fn declaring_class(&self) -> &str {
        &self.declaring_class
    }

    pub(crate) fn invoke(&self, object: &DomainObject, arguments: Vec<Value>) -> Result<Value> {
        let arguments = self.bind(arguments)?;
        match &self.body {
            Some(body) => body(object, &arguments),
            None => Err(Error::unsupported(format!(
                "{}::{}() without Rust implementation",
                self.declaring_class, self.name
            ))),
        }
    }

    fn bind(&self, arguments: Vec<Value>) -> Result<Vec<Value>> {
        let passed = arguments.len();
        let mut arguments = arguments.into_iter();
        let mut bound = Vec::with_capacity(self.parameters.len());
        for (position, parameter) in self.parameters.iter().enumerate() {
            let Some(value) = arguments.next() else {
                bound.push(
                    parameter
                        .default
                        .clone()
                        .ok_or_else(|| self.too_few_arguments(passed))?,
                );
                continue;
            };
            bound.push(match &parameter.declared {
                Some(types) => self.check(position, parameter, types, value)?,
                None => value,
            });
        }
        Ok(bound)
    }

    fn check(
        &self,
        position: usize,
        parameter: &Parameter,
        types: &Types,
        value: Value,
    ) -> Result<Value> {
        let given = value_name(&value);
        let scalar = matches!(
            value,
            Value::Bool(_) | Value::Int(_) | Value::Float(_) | Value::String(_)
        );
        types.assign(value).ok_or_else(|| {
            let function = format!("{}::{}()", self.declaring_class, self.name);
            let name = &parameter.name;
            if scalar && types.has_scalar() {
                // PHP converts here, depending on the calling file.
                return Error::unsupported(format!(
                    "{function}: conversion of {given} to {types} for ${name}"
                ));
            }
            Error::new(
                typo3_php::Error::TYPE_ERROR,
                0,
                format!(
                    "{function}: Argument #{} (${name}) must be of type {types}, {given} given",
                    position + 1
                ),
            )
        })
    }

    fn too_few_arguments(&self, passed: usize) -> Error {
        let required = self.parameters.iter().filter(|p| !p.is_optional()).count();
        let bound = if required == self.parameters.len() {
            "exactly"
        } else {
            "at least"
        };
        Error::new(
            typo3_php::Error::ARGUMENT_COUNT_ERROR,
            0,
            format!(
                "Too few arguments to function {}::{}(), {passed} passed and {bound} {required} expected",
                self.declaring_class, self.name
            ),
        )
    }
}

/// The schema of a model or controller class, built by its declaration.
#[derive(Debug, Clone)]
pub struct ClassSchema {
    class_name: String,
    /// Parent classes and interfaces.
    ancestors: Vec<String>,
    /// The parent classes among them, the nearest first.
    parents: Vec<String>,
    /// Own properties first, then the inherited ones, like `ReflectionClass::getProperties()`.
    properties: IndexMap<String, Property>,
    own_properties: usize,
    /// Private properties of parent classes, which only their methods see.
    hidden: IndexMap<String, Property>,
    /// The property slots of an object: those of the parent class come first.
    slots: IndexSet<String>,
    methods: IndexMap<String, Method>,
}

impl ClassSchema {
    fn root(class_name: &str, ancestors: &[&str]) -> Self {
        Self {
            class_name: class_name.trim_start_matches('\\').to_owned(),
            ancestors: ancestors.iter().map(|&a| a.to_owned()).collect(),
            parents: Vec::new(),
            properties: IndexMap::new(),
            own_properties: 0,
            hidden: IndexMap::new(),
            slots: IndexSet::new(),
            methods: IndexMap::new(),
        }
    }

    /// A model extending `AbstractEntity`.
    pub fn entity(class_name: &str) -> Self {
        Self::extending(class_name, &domain_object::abstract_entity())
    }

    /// A model extending `AbstractValueObject`.
    pub fn value_object(class_name: &str) -> Self {
        Self::extending(class_name, &domain_object::abstract_value_object())
    }

    /// A controller; only its actions are declared, as methods named "…Action".
    pub fn controller(class_name: &str) -> Self {
        Self::root(
            class_name,
            &[
                "TYPO3\\CMS\\Extbase\\Mvc\\Controller\\ActionController",
                "TYPO3\\CMS\\Extbase\\Mvc\\Controller\\ControllerInterface",
            ],
        )
    }

    /// A class without parents that is no domain object, e.g. a data transfer object.
    pub fn plain(class_name: &str) -> Self {
        Self::root(class_name, &[])
    }

    /// `AbstractDomainObject` itself.
    pub(crate) fn domain_object(class_name: &str) -> Self {
        Self::root(
            class_name,
            &[
                "TYPO3\\CMS\\Extbase\\DomainObject\\DomainObjectInterface",
                "TYPO3\\CMS\\Extbase\\Persistence\\ObjectMonitoringInterface",
                "Stringable",
            ],
        )
    }

    /// A class extending another declared class. Upstream reports `self` parameters of inherited
    /// methods as the child class; here they keep the declared one.
    pub fn extending(class_name: &str, parent: &ClassSchema) -> Self {
        let mut schema = parent.clone();
        schema.class_name = class_name.trim_start_matches('\\').to_owned();
        schema.ancestors.push(parent.class_name.clone());
        schema.parents.insert(0, parent.class_name.clone());
        schema.own_properties = 0;
        schema.properties.retain(|name, property| {
            let private = property.visibility == Visibility::Private;
            if private {
                schema.hidden.insert(name.clone(), property.clone());
            }
            !private
        });
        schema
    }

    /// Adds an interface of the class.
    pub fn implements(mut self, interface: &str) -> Self {
        self.ancestors
            .push(interface.trim_start_matches('\\').to_owned());
        self
    }

    pub fn property(mut self, mut property: Property) -> Self {
        property.declaring_class = self.class_name.clone();
        let name = property.name.clone();
        self.properties.shift_remove(&name);
        self.properties
            .shift_insert(self.own_properties, name.clone(), property);
        self.own_properties += 1;
        self.slots.insert(name.clone());
        self.report_setter_type(&name);
        self
    }

    pub fn method(mut self, mut method: Method) -> Self {
        method.declaring_class = self.class_name.clone();
        let property = method.name.strip_prefix("set").map(lcfirst);
        self.methods.insert(method.name.clone(), method);
        if let Some(property) = property {
            self.report_setter_type(&property);
        }
        self
    }

    /// `ReflectionExtractor` prefers the parameter type of the setter to the type of the
    /// property; documented types go first.
    fn report_setter_type(&mut self, name: &str) {
        let Some(property) = self.properties.get_mut(name) else {
            return;
        };
        let documented = property.documented.is_some()
            || property
                .declared
                .as_ref()
                .is_some_and(Types::has_collection);
        let setter = self
            .methods
            .get(&format!("set{}", ucfirst(name)))
            .and_then(|method| method.parameters.first()?.declared.as_ref());
        if let Some(types) = setter.filter(|_| !documented) {
            property.types = types.reported();
        }
    }

    /// `public function getTitle() { return $this->title; }` for the property "title".
    pub fn getter(self, property: &str) -> Self {
        let name = property.to_owned();
        self.method(Method::new(
            &format!("get{}", ucfirst(property)),
            move |object, _| object.read(&name),
        ))
    }

    /// `public function setTitle(string $title) { $this->title = $title; }` with the type of the
    /// parameter.
    pub fn setter(self, property: &str, types: impl Into<Types>) -> Self {
        let name = property.to_owned();
        self.method(
            Method::new(
                &format!("set{}", ucfirst(property)),
                move |object, arguments| {
                    object.write(&name, arguments[0].clone())?;
                    Ok(Value::Null)
                },
            )
            .parameter(Parameter::new(property, types)),
        )
    }

    /// Getter and setter with the declared type of the property, which has to be added before.
    pub fn accessors(self, property: &str) -> Self {
        let types = self
            .properties
            .get(property)
            .and_then(|p| p.declared.clone())
            .unwrap_or_else(|| Type::mixed().into());
        self.getter(property).setter(property, types)
    }

    /// `public function addPost(Post $post) { $this->posts->attach($post); }`.
    pub fn adder(self, method: &str, property: &str, parameter: Parameter) -> Self {
        let name = property.to_owned();
        self.method(
            Method::new(method, move |object, arguments| {
                ObjectStorage::expect(&object.read(&name)?)?.attach(&arguments[0], Value::Null)?;
                Ok(Value::Null)
            })
            .parameter(parameter),
        )
    }

    /// `public function removePost(Post $post) { $this->posts->detach($post); }`.
    pub fn remover(self, method: &str, property: &str, parameter: Parameter) -> Self {
        let name = property.to_owned();
        self.method(
            Method::new(method, move |object, arguments| {
                ObjectStorage::expect(&object.read(&name)?)?.detach(&arguments[0])?;
                Ok(Value::Null)
            })
            .parameter(parameter),
        )
    }

    pub fn class_name(&self) -> &str {
        &self.class_name
    }

    /// Whether the class is, extends or implements `class`.
    pub fn is_a(&self, class: &str) -> bool {
        let class = class.trim_start_matches('\\');
        self.class_name.eq_ignore_ascii_case(class)
            || self.ancestors.iter().any(|a| a.eq_ignore_ascii_case(class))
    }

    /// Parent classes and interfaces.
    pub fn ancestors(&self) -> &[String] {
        &self.ancestors
    }

    /// `class_parents()`.
    pub fn parents(&self) -> &[String] {
        &self.parents
    }

    pub fn has_property(&self, name: &str) -> bool {
        self.properties.contains_key(name)
    }

    /// `getProperty()`.
    pub fn get_property(&self, name: &str) -> Result<&Property> {
        self.properties.get(name).ok_or_else(|| {
            Error::new(
                format!("{NAMESPACE}NoSuchPropertyException"),
                1546975326,
                format!("Property {}::${name} does not exist", self.class_name),
            )
        })
    }

    /// `getProperties()`.
    pub fn properties(&self) -> impl Iterator<Item = &Property> {
        self.properties.values()
    }

    /// `getDomainObjectProperties()`: without those starting with an underscore.
    pub fn domain_object_properties(&self) -> impl Iterator<Item = &Property> {
        self.properties().filter(|p| !p.name.starts_with('_'))
    }

    pub fn has_method(&self, name: &str) -> bool {
        self.methods.contains_key(name)
    }

    /// `getMethod()`.
    pub fn get_method(&self, name: &str) -> Result<&Method> {
        self.methods.get(name).ok_or_else(|| {
            Error::new(
                format!("{NAMESPACE}NoSuchMethodException"),
                1547373924,
                format!("Method {}::{name} does not exist", self.class_name),
            )
        })
    }

    /// `getMethods()`; the order differs from upstream.
    pub fn methods(&self) -> impl Iterator<Item = &Method> {
        self.methods.values()
    }

    /// `DataMapper::getType()`: the class (or builtin type) of the objects a relation holds.
    pub fn child_type(&self, property: &str) -> Result<String> {
        self.properties
            .get(property)
            .and_then(|p| {
                p.primary_collection_value_type()
                    .or_else(|| p.primary_type())
            })
            .map(|t| t.name().to_owned())
            .ok_or_else(|| {
                Error::new(
                    "TYPO3\\CMS\\Extbase\\Persistence\\Generic\\Exception\\UnexpectedTypeException",
                    1251315967,
                    "Could not determine the child object type.",
                )
            })
    }

    /// A method the way PHP looks it up when called.
    pub(crate) fn callable(&self, name: &str) -> Option<&Method> {
        self.methods.get(name).or_else(|| {
            self.methods
                .values()
                .find(|method| method.name.eq_ignore_ascii_case(name))
        })
    }

    pub(crate) fn slots(&self) -> impl Iterator<Item = (&str, &Property)> {
        self.slots
            .iter()
            .filter_map(|name| Some((name.as_str(), self.slot_property(name)?)))
    }

    /// The slot of a property as the methods of the class see it.
    pub(crate) fn slot(&self, name: &str) -> Option<(usize, &Property)> {
        Some((self.slots.get_index_of(name)?, self.slot_property(name)?))
    }

    fn slot_property(&self, name: &str) -> Option<&Property> {
        self.properties.get(name).or_else(|| self.hidden.get(name))
    }
}

pub(super) fn lcfirst(name: &str) -> String {
    String::from_utf8_lossy(&typo3_php::string::lcfirst(name.as_bytes())).into_owned()
}
