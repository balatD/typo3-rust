//! `Generic\LazyLoadingProxy` and what lazy relations ask of the `DataMapper`.

use std::rc::{Rc, Weak};

use typo3_php::{Array, Object, Value};

use crate::Result;
use crate::domain_object::{DomainObject, string};

pub const LAZY_LOADING_PROXY: &str = "TYPO3\\CMS\\Extbase\\Persistence\\Generic\\LazyLoadingProxy";
pub const LAZY_OBJECT_STORAGE: &str =
    "TYPO3\\CMS\\Extbase\\Persistence\\Generic\\LazyObjectStorage";

/// The methods of `DataMapper` that lazy relations call. `field_value` is the raw value of the
/// database field.
pub trait RelationLoader {
    /// `fetchRelated($parent, $property, $fieldValue, false)`, iterated.
    fn fetch_related(
        &self,
        parent: &Rc<DomainObject>,
        property: &str,
        field_value: &Value,
    ) -> Result<Vec<Value>>;

    /// `mapResultToPropertyValue()` of `fetchRelated()`: the object of a relation to one, or null.
    fn load_property_value(
        &self,
        parent: &Rc<DomainObject>,
        property: &str,
        field_value: &Value,
    ) -> Result<Value>;

    /// `countRelated()` where the column is a `Relation::HAS_MANY`; `None` for other relations,
    /// which count the loaded objects.
    fn count_related(
        &self,
        parent: &Rc<DomainObject>,
        property: &str,
        field_value: &Value,
    ) -> Result<Option<usize>>;
}

/// The relation a proxy or lazy storage stands for.
#[derive(Clone)]
pub(super) struct Relation {
    pub parent: Rc<DomainObject>,
    pub property: String,
    pub field_value: Value,
    pub loader: Rc<dyn RelationLoader>,
}

/// Stands for the object of a lazy relation until it is used. Like upstream, templates do not
/// see through it: a getter of the model has to call [`LazyLoadingProxy::load_real_instance`].
pub struct LazyLoadingProxy {
    this: Weak<LazyLoadingProxy>,
    relation: Relation,
}

impl LazyLoadingProxy {
    pub fn new(
        parent: Rc<DomainObject>,
        property: &str,
        field_value: Value,
        loader: Rc<dyn RelationLoader>,
    ) -> Rc<Self> {
        Self::of(Relation {
            parent,
            property: property.to_owned(),
            field_value,
            loader,
        })
    }

    fn of(relation: Relation) -> Rc<Self> {
        Rc::new_cyclic(|this| Self {
            this: this.clone(),
            relation,
        })
    }

    pub fn from_value(value: &Value) -> Option<Rc<Self>> {
        match value {
            Value::Object(object) => object.as_any()?.downcast_ref::<Self>()?.this.upgrade(),
            _ => None,
        }
    }

    pub fn to_value(self: &Rc<Self>) -> Value {
        Value::Object(self.clone())
    }

    /// The value itself, or what a proxy stands for: for getters of models that resolve their
    /// lazy relation.
    pub fn resolve(value: Value) -> Result<Value> {
        match Self::from_value(&value) {
            Some(proxy) => proxy.load_real_instance(),
            None => Ok(value),
        }
    }

    /// `_loadRealInstance()`: loads the object and puts it in the place of the proxy.
    pub fn load_real_instance(&self) -> Result<Value> {
        let Relation {
            parent,
            property,
            field_value,
            loader,
        } = &self.relation;
        let current = parent.get_property(property);
        if Self::from_value(&current).is_none() {
            return Ok(current);
        }
        let value = loader.load_property_value(parent, property, field_value)?;
        parent.set_property(property, value.clone())?;
        parent.memorize_clean_state(Some(property));
        Ok(value)
    }

    /// `_getTypeAndUidString()`.
    pub fn type_and_uid_string(&self) -> Result<String> {
        let class = self
            .relation
            .parent
            .schema()
            .child_type(&self.relation.property)?;
        let uid = string(&self.relation.field_value)?;
        Ok(format!("{class}:{}", String::from_utf8_lossy(&uid)))
    }

    /// `getUid()`, without loading the object.
    pub fn uid(&self) -> i64 {
        typo3_php::operators::to_int(
            &self.relation.field_value,
            &mut typo3_php::Warnings(&mut Vec::new()),
        )
    }

    /// `__get()`.
    fn get(&self, name: &str) -> Result<Value> {
        let instance = self.load_real_instance()?;
        if let Some(object) = DomainObject::from_value(&instance) {
            return Ok(object.get_property(name));
        }
        match instance {
            Value::Object(object) => Ok(object.read_property(name)?.unwrap_or(Value::Null)),
            _ => Ok(Value::Null),
        }
    }
}

impl Object for LazyLoadingProxy {
    fn class_name(&self) -> &str {
        LAZY_LOADING_PROXY
    }

    fn property(&self, name: &str) -> Option<Value> {
        self.read_property(name).ok().flatten()
    }

    /// `property_exists()` finds the private properties, reading them ends up in `__get()`.
    fn read_property(&self, name: &str) -> Result<Option<Value>, typo3_php::Error> {
        match name {
            "dataMapper" | "parentObject" | "propertyName" | "fieldValue" => {
                Ok(Some(self.get(name)?))
            }
            _ => Ok(None),
        }
    }

    fn properties(&self) -> Array {
        [
            ("parentObject", self.relation.parent.to_value()),
            ("propertyName", self.relation.property.as_str().into()),
            ("fieldValue", self.relation.field_value.clone()),
        ]
        .into_iter()
        .collect()
    }

    fn public_properties(&self) -> Array {
        Array::new()
    }

    /// `method_exists()`: the methods of the proxy itself.
    fn has_method(&self, name: &str) -> bool {
        [
            "_loadRealInstance",
            "_getTypeAndUidString",
            "getUid",
            "__toString",
        ]
        .iter()
        .any(|method| method.eq_ignore_ascii_case(name))
    }

    /// Any other method is called on the real object (`__call()`).
    fn call_method(&self, name: &str, arguments: Vec<Value>) -> Result<Value, typo3_php::Error> {
        match name.to_ascii_lowercase().as_str() {
            "_loadrealinstance" => Ok(self.load_real_instance()?),
            "_gettypeanduidstring" => Ok(self.type_and_uid_string()?.into()),
            "getuid" => Ok(self.uid().into()),
            _ => match self.load_real_instance()? {
                Value::Object(object) => object.call_method(name, arguments),
                _ => Ok(Value::Null),
            },
        }
    }

    fn to_php_string(&self) -> Option<Vec<u8>> {
        match self.load_real_instance() {
            Ok(Value::Object(object)) => object.to_php_string(),
            Ok(_) => None,
            Err(error) => {
                if let Ok(extbase) = self.relation.parent.extbase() {
                    extbase.report_error(error);
                }
                None
            }
        }
    }

    fn instance_of(&self, class: &str) -> bool {
        [
            LAZY_LOADING_PROXY,
            "TYPO3\\CMS\\Extbase\\Persistence\\Generic\\LoadingStrategyInterface",
            "Iterator",
            "Traversable",
            "Stringable",
        ]
        .iter()
        .any(|name| name.eq_ignore_ascii_case(class))
    }

    fn php_clone(&self) -> Option<Value> {
        Some(Self::of(self.relation.clone()).to_value())
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}
