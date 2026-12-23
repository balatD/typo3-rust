//! `serialize()` and `unserialize()` of request arguments that hold domain objects.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use typo3_php::{Array, Key, Object, Value};

use super::{ABSTRACT_DOMAIN_OBJECT, DomainObject};
use crate::reflection::Visibility;
use crate::{Error, Extbase, Result};

/// `serialize()`. Other objects than domain objects answer `Unsupported`.
pub(crate) fn serialize(arguments: &Array) -> Result<Vec<u8>> {
    let mut writer = Writer::default();
    writer.array(arguments)?;
    Ok(writer.out)
}

#[derive(Default)]
struct Writer {
    out: Vec<u8>,
    /// Every value has a number, which a repeated object refers to.
    count: usize,
    objects: HashMap<*const DomainObject, usize>,
}

impl Writer {
    fn value(&mut self, value: &Value) -> Result<()> {
        match value {
            Value::Array(array) => self.array(array),
            Value::Object(_) => match DomainObject::from_value(value) {
                Some(object) => self.object(&object),
                None => Err(Error::unsupported(
                    "form arguments with other objects than domain objects",
                )),
            },
            scalar => {
                self.count += 1;
                self.out.extend(typo3_php::serialize::serialize(scalar));
                Ok(())
            }
        }
    }

    fn array(&mut self, array: &Array) -> Result<()> {
        self.count += 1;
        self.out.extend(format!("a:{}:", array.len()).bytes());
        self.entries(array)
    }

    fn entries(&mut self, array: &Array) -> Result<()> {
        self.out.push(b'{');
        for (key, value) in array.iter() {
            let key = typo3_php::serialize::serialize(&key.to_value());
            self.out.extend(key);
            self.value(value)?;
        }
        self.out.push(b'}');
        Ok(())
    }

    fn object(&mut self, object: &Rc<DomainObject>) -> Result<()> {
        self.count += 1;
        if let Some(number) = self.objects.get(&Rc::as_ptr(object)) {
            self.out.extend(format!("r:{number};").bytes());
            return Ok(());
        }
        self.objects.insert(Rc::as_ptr(object), self.count);
        let class = object.class_name();
        let properties = mangled_properties(object)?;
        let header = format!("O:{}:\"{class}\":{}:", class.len(), properties.len());
        self.out.extend(header.bytes());
        self.entries(&properties)
    }
}

fn mangled_properties(object: &DomainObject) -> Result<Array> {
    let mut mangled = Array::new();
    for (name, value) in object.properties().iter() {
        let Key::String(name) = name else {
            return Err(Error::unsupported("serializing a property without name"));
        };
        let name = String::from_utf8_lossy(name);
        let name = match object.schema().slot(&name) {
            None => format!("\0{ABSTRACT_DOMAIN_OBJECT}\0{name}"),
            Some(_) => match object.schema().get_property(&name).map(|p| p.visibility()) {
                Ok(Visibility::Public) => name.into_owned(),
                Ok(Visibility::Protected) => format!("\0*\0{name}"),
                Ok(Visibility::Private) => format!("\0{}\0{name}", object.class_name()),
                Err(_) => {
                    return Err(Error::unsupported(
                        "serializing private properties of a parent class",
                    ));
                }
            },
        };
        mangled.insert(name.as_str(), value.clone());
    }
    Ok(mangled)
}

/// `unserialize()` of arguments [`serialize`] wrote; the caller has checked their signature.
pub(crate) fn unserialize(serialized: &[u8], extbase: &Extbase) -> Result<Array> {
    let error = RefCell::new(None);
    let create = |class: &[u8], properties: Array| {
        create(&String::from_utf8_lossy(class), &properties, extbase)
            .map_err(|failure| error.replace(Some(failure)))
            .ok()
    };
    match typo3_php::serialize::unserialize_with_objects(serialized, &create) {
        Some(Value::Array(arguments)) => Ok(arguments),
        _ => Err(error.take().unwrap_or_else(|| {
            Error::unsupported("the serialized arguments of the referring request")
        })),
    }
}

fn create(class: &str, properties: &Array, extbase: &Extbase) -> Result<Value> {
    let object = extbase.instantiate(class)?;
    for (name, value) in properties.iter() {
        let name = match name {
            Key::Int(number) => number.to_string(),
            Key::String(name) => String::from_utf8_lossy(name).into_owned(),
        };
        match name.rsplit('\0').next().unwrap_or_default() {
            "_isClone" => object.set_clone(value.to_bool()),
            "_cleanProperties" => object.set_clean_properties(value),
            name => object.write(name, value.clone())?,
        }
    }
    Ok(object.to_value())
}
