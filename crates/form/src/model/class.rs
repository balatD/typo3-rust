//! The `implementationClassName` of elements and finishers.

use std::rc::Rc;

use typo3_extbase::{Error, Extbase, Result};
use typo3_php::Value;

use super::Renderable;
use crate::elements;
use crate::finisher::Finisher;
use crate::runtime::FormRuntime;

/// What a renderable may contain and which interfaces it has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElementKind {
    Form,
    /// An `AbstractSection` that is no form element.
    Page,
    /// A `Section`: a form element with elements in it.
    Section,
    Element,
}

/// The class of a form element. An extension registers its own with [`Classes`].
pub trait ElementClass {
    /// The PHP name.
    fn class_name(&self) -> &str;

    fn kind(&self) -> ElementKind {
        ElementKind::Element
    }

    /// The PHP classes and interfaces `instanceof` knows besides those of the kind.
    fn parents(&self) -> &[&str] {
        &[]
    }

    /// `initializeFormElement()`.
    fn initialize(&self, element: &Rc<Renderable>, extbase: &Rc<Extbase>) -> Result<()> {
        let _ = (element, extbase);
        Ok(())
    }

    /// `ProcessableValueFormElementInterface::processElementValue()`, `None` without the interface.
    fn process_value(
        &self,
        element: &Rc<Renderable>,
        value: &Value,
        runtime: &Rc<FormRuntime>,
    ) -> Result<Option<Value>> {
        let _ = (element, value, runtime);
        Ok(None)
    }

    /// `StringableFormElementInterface::valueToString()`, `None` without the interface.
    fn value_to_string(&self, element: &Renderable, value: &Value) -> Result<Option<String>> {
        let _ = (element, value);
        Ok(None)
    }
}

/// Classes in Rust for the `implementationClassName` of a prototype. An extension hands them over
/// with [`Extension::provide`](typo3_extbase::Extension::provide); validators are those of Extbase
/// ([`Extension::validator`](typo3_extbase::Extension::validator)).
#[derive(Default)]
pub struct Classes {
    elements: Vec<Rc<dyn ElementClass>>,
    finishers: Vec<(String, Rc<dyn Finisher>)>,
}

impl Classes {
    pub fn element(mut self, class: impl ElementClass + 'static) -> Self {
        self.elements.push(Rc::new(class));
        self
    }

    pub fn finisher(mut self, class: &str, finisher: impl Finisher + 'static) -> Self {
        self.finishers.push((class.to_owned(), Rc::new(finisher)));
        self
    }
}

pub(crate) const FILE_UPLOAD: &str = crate::class!("Domain\\Model\\FormElements\\FileUpload");

fn is_class(name: &str, class: &str) -> bool {
    name.trim_start_matches('\\')
        .eq_ignore_ascii_case(class.trim_start_matches('\\'))
}

/// The class of an extension comes before the one of the same name here.
pub(crate) fn element_class(extbase: &Extbase, name: &str) -> Result<Rc<dyn ElementClass>> {
    let registered: Vec<_> = extbase.registry().provided::<Classes>().collect();
    let registered = registered
        .iter()
        .rev()
        .flat_map(|classes| &classes.elements);
    registered
        .cloned()
        .chain(elements::all())
        .find(|class| is_class(class.class_name(), name))
        .ok_or_else(|| {
            Error::unsupported(format!(
                "the form element {name} without Rust implementation"
            ))
        })
}

pub(crate) fn finisher_class(extbase: &Extbase, name: &str) -> Result<Rc<dyn Finisher>> {
    let registered: Vec<_> = extbase.registry().provided::<Classes>().collect();
    let registered = registered
        .iter()
        .rev()
        .flat_map(|classes| &classes.finishers);
    registered
        .cloned()
        .chain(crate::finisher::all())
        .find(|(class, _)| is_class(class, name))
        .map(|(_, finisher)| finisher)
        .ok_or_else(|| {
            Error::unsupported(format!("the finisher {name} without Rust implementation"))
        })
}
