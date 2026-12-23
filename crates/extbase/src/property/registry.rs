//! `TypeConverterRegistry`.

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use super::{TypeConverter, converter, exception};
use crate::persistence::OBJECT_STORAGE;
use crate::{Error, Extbase, Result};

struct Registration {
    class: Rc<str>,
    converter: Rc<dyn TypeConverter>,
}

/// The converters by target type and priority.
type Targets = HashMap<String, BTreeMap<i64, Registration>>;

/// The converters of Extbase and the extensions by source type.
#[derive(Default)]
pub(super) struct TypeConverterRegistry {
    converters: HashMap<String, Targets>,
}

/// `TypeHandlingUtility::normalizeType()`.
pub(crate) fn normalize_type(target_type: &str) -> &str {
    match target_type {
        "int" => "integer",
        "bool" => "boolean",
        "double" => "float",
        other => other,
    }
}

/// `TypeHandlingUtility::isSimpleType()`.
pub(crate) fn is_simple_type(target_type: &str) -> bool {
    matches!(
        normalize_type(target_type),
        "array" | "string" | "float" | "integer" | "boolean"
    )
}

/// `class_parents()` and `class_implements()`.
struct Hierarchy {
    parents: Vec<String>,
    interfaces: Vec<String>,
}

/// The parents and interfaces of a class, `None` for names that cannot be one. Whether a class
/// exists that is not declared is unknown.
fn hierarchy(class: &str, extbase: &Extbase) -> Result<Option<Hierarchy>> {
    let known = |interfaces: &[&str]| {
        Ok(Some(Hierarchy {
            parents: Vec::new(),
            interfaces: interfaces.iter().map(|&i| i.to_owned()).collect(),
        }))
    };
    let class = class.trim_start_matches('\\');
    if extbase.registry().enumeration(class).is_some() {
        return known(&["UnitEnum", "BackedEnum"]);
    }
    if extbase.registry().has_class(class) {
        let schema = extbase.class_schema(class)?;
        let parents = schema.parents().to_vec();
        let interfaces = schema.ancestors().iter();
        return Ok(Some(Hierarchy {
            interfaces: interfaces
                .filter(|name| !parents.contains(name))
                .cloned()
                .collect(),
            parents,
        }));
    }
    match class {
        "DateTime" | "DateTimeImmutable" => known(&["DateTimeInterface"]),
        "Countable" | "DateTimeInterface" => known(&[]),
        OBJECT_STORAGE => known(&[
            "Countable",
            "Iterator",
            "Traversable",
            "ArrayAccess",
            "TYPO3\\CMS\\Extbase\\Persistence\\ObjectMonitoringInterface",
        ]),
        converter::COUNTRY => known(&["Stringable"]),
        "" | "object" | "mixed" | "iterable" | "callable" | "resource" | "null" => Ok(None),
        _ => Err(Error::unsupported(format!(
            "the class {class} without Rust implementation"
        ))),
    }
}

fn highest_priority(converters: Option<&BTreeMap<i64, Registration>>) -> Option<&Registration> {
    converters?.last_key_value().map(|(_, r)| r)
}

impl TypeConverterRegistry {
    pub(super) fn new(extbase: &Extbase) -> Result<Self> {
        let mut registry = Self::default();
        let of_extensions = extbase.registry().type_converters();
        for (class, built_in) in converter::all() {
            // An extension replaces a converter by registering another one under its name.
            if !of_extensions.iter().any(|(name, _)| **name == *class) {
                registry.add(class.into(), built_in)?;
            }
        }
        for (class, converter) in of_extensions {
            registry.add(class, converter)?;
        }
        Ok(registry)
    }

    /// `add()`.
    fn add(&mut self, class: Rc<str>, converter: Rc<dyn TypeConverter>) -> Result<()> {
        let priority = converter.priority();
        let target = converter.target_type().to_owned();
        for source in converter.source_types() {
            let converters = self
                .converters
                .entry((*source).to_owned())
                .or_default()
                .entry(target.clone())
                .or_default();
            if let Some(other) = converters.get(&priority) {
                return Err(exception(
                    "DuplicateTypeConverterException",
                    1297951378,
                    format!(
                        "There exist at least two type converters which handle the conversion from \"{source}\" to \"{target}\" with priority \"{priority}\": {} and {class}",
                        other.class
                    ),
                ));
            }
            converters.insert(
                priority,
                Registration {
                    class: class.clone(),
                    converter: converter.clone(),
                },
            );
        }
        Ok(())
    }

    /// `findTypeConverter()`.
    pub(super) fn find(
        &self,
        source_type: &str,
        target_type: &str,
        extbase: &Extbase,
    ) -> Result<Rc<dyn TypeConverter>> {
        let targets = self.converters.get(source_type);
        let found = if is_simple_type(target_type) {
            highest_priority(targets.and_then(|targets| targets.get(target_type)))
        } else {
            Self::find_in_hierarchy(targets, target_type, extbase)?
        };
        found.map(|r| r.converter.clone()).ok_or_else(|| {
            exception(
                "TypeConverterException",
                1476044883,
                format!(
                    "No converter found which can be used to convert from \"{source_type}\" to \"{target_type}\"."
                ),
            )
        })
    }

    /// `findFirstEligibleTypeConverterInObjectHierarchy()`.
    fn find_in_hierarchy<'a>(
        targets: Option<&'a Targets>,
        class: &str,
        extbase: &Extbase,
    ) -> Result<Option<&'a Registration>> {
        if let Some(found) = highest_priority(targets.and_then(|targets| targets.get(class)))
            .filter(|_| class != "object")
        {
            return Ok(Some(found));
        }
        let hierarchy = hierarchy(class, extbase)?.ok_or_else(|| {
            exception(
                "InvalidTargetException",
                1297948764,
                format!(
                    "Could not find a suitable type converter for \"{class}\" because no such class or interface exists."
                ),
            )
        })?;
        let Some(targets) = targets else {
            return Ok(None);
        };
        for parent in &hierarchy.parents {
            if let Some(found) = highest_priority(targets.get(parent)) {
                return Ok(Some(found));
            }
        }
        let mut of_interfaces: BTreeMap<i64, &Registration> = BTreeMap::new();
        for interface in &hierarchy.interfaces {
            for (priority, registration) in targets.get(interface).into_iter().flatten() {
                if let Some(other) = of_interfaces.get(priority) {
                    return Err(exception(
                        "DuplicateTypeConverterException",
                        1297951338,
                        format!(
                            "There exist at least two converters which handle the conversion to an interface with priority \"{priority}\". {} and {}",
                            other.class, registration.class
                        ),
                    ));
                }
                of_interfaces.insert(*priority, registration);
            }
        }
        Ok(of_interfaces
            .last_key_value()
            .map(|(_, registration)| *registration)
            .or_else(|| highest_priority(targets.get("object"))))
    }
}
