//! `AbstractRenderable` with `AbstractFormElement`, `AbstractSection` and `Page`: a node of the
//! form.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use typo3_extbase::reflection::ObjectAccess;
use typo3_extbase::validation::ConfiguredValidator;
use typo3_extbase::{Error, Result, is_php_error};
use typo3_page_renderer::util::merge_recursive_with_overrule;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Object, Value};

use super::{
    ElementClass, ElementKind, FormDefinition, ProcessingRule, Variant, assert_keys, entries,
    inconsistent_definition, set_option, string, type_not_found, type_not_valid,
};
use crate::array::{isset, remove_null_values};
use crate::class;
use crate::event::BeforeRenderableIsRemovedFromFormEvent;

/// `NotEmptyValidator`, which makes an element required.
const NOT_EMPTY: &str = "TYPO3\\CMS\\Extbase\\Validation\\Validator\\NotEmptyValidator";

pub struct Renderable {
    pub(super) this: Weak<Renderable>,
    pub(super) form: Weak<FormDefinition>,
    pub(super) class: Rc<dyn ElementClass>,
    identifier: String,
    r#type: String,
    label: RefCell<String>,
    pub(super) rendering_options: RefCell<Array>,
    properties: RefCell<Array>,
    index: Cell<usize>,
    parent: RefCell<Weak<Renderable>>,
    pub(super) children: RefCell<Vec<Rc<Renderable>>>,
    pub(super) variants: RefCell<Vec<Rc<Variant>>>,
}

impl Renderable {
    pub(super) fn new(
        form: Weak<FormDefinition>,
        class: Rc<dyn ElementClass>,
        identifier: &str,
        r#type: &str,
    ) -> Rc<Self> {
        Rc::new_cyclic(|this| Self {
            this: this.clone(),
            form,
            class,
            identifier: identifier.to_owned(),
            r#type: r#type.to_owned(),
            label: RefCell::default(),
            rendering_options: RefCell::default(),
            properties: RefCell::default(),
            index: Cell::new(0),
            parent: RefCell::default(),
            children: RefCell::default(),
            variants: RefCell::default(),
        })
    }

    pub(super) fn rc(&self) -> Rc<Self> {
        self.this
            .upgrade()
            .expect("a renderable lives in the Rc it is created in")
    }

    pub fn from_value(value: &Value) -> Option<Rc<Self>> {
        match value {
            Value::Object(object) => object.as_any()?.downcast_ref::<Self>()?.this.upgrade(),
            _ => None,
        }
    }

    pub fn to_value(&self) -> Value {
        Value::Object(self.rc())
    }

    pub fn class(&self) -> &Rc<dyn ElementClass> {
        &self.class
    }

    pub fn kind(&self) -> ElementKind {
        self.class.kind()
    }

    /// `instanceof FormElementInterface`.
    pub fn is_form_element(&self) -> bool {
        matches!(self.kind(), ElementKind::Section | ElementKind::Element)
    }

    /// `instanceof CompositeRenderableInterface`.
    pub fn is_composite(&self) -> bool {
        self.kind() != ElementKind::Element
    }

    pub fn identifier(&self) -> &str {
        &self.identifier
    }

    pub fn r#type(&self) -> &str {
        &self.r#type
    }

    pub fn label(&self) -> String {
        self.label.borrow().clone()
    }

    pub fn set_label(&self, label: &str) {
        *self.label.borrow_mut() = label.to_owned();
    }

    pub fn index(&self) -> usize {
        self.index.get()
    }

    pub fn rendering_options(&self) -> Array {
        self.rendering_options.borrow().clone()
    }

    pub fn set_rendering_option(&self, name: &str, value: &Value) {
        set_option(
            &mut self.rendering_options.borrow_mut(),
            &name.into(),
            value,
        );
    }

    /// `getProperties()`; pages have none.
    pub fn properties(&self) -> Array {
        self.properties.borrow().clone()
    }

    pub fn set_property(&self, name: &str, value: &Value) {
        set_option(&mut self.properties.borrow_mut(), &name.into(), value);
    }

    /// `getParentRenderable()`.
    pub fn parent(&self) -> Option<Rc<Renderable>> {
        self.parent.borrow().upgrade()
    }

    /// `getRootForm()`.
    pub fn root_form(&self) -> Result<Rc<FormDefinition>> {
        let mut root = self.parent();
        while let Some(parent) = &root {
            if parent.kind() == ElementKind::Form {
                break;
            }
            root = parent.parent();
        }
        root.and_then(|root| root.form.upgrade()).ok_or_else(|| {
            inconsistent_definition(
                1326803398,
                format!(
                    "The form element \"{}\" is not attached to a parent form.",
                    self.identifier
                ),
            )
        })
    }

    /// `getUniqueIdentifier()`.
    pub fn unique_identifier(&self) -> Result<String> {
        let form = self.root_form()?;
        let identifier = format!("{}-{}", form.identifier(), self.identifier);
        if self.kind() == ElementKind::Section {
            return Ok(identifier);
        }
        // The pattern works on bytes.
        let identifier: String = identifier
            .bytes()
            .map(|byte| match byte {
                b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'-' => char::from(byte),
                _ => '_',
            })
            .collect();
        let mut characters = identifier.chars();
        let first = characters.next().map(|first| first.to_ascii_lowercase());
        Ok(first.into_iter().chain(characters).collect())
    }

    /// `getTemplateName()`.
    pub fn template_name(&self) -> String {
        if self.class.class_name() == crate::elements::UNKNOWN {
            return "UnknownElement".into();
        }
        let options = self.rendering_options.borrow();
        match options.at(&["templateName"]) {
            Some(name) if name.to_bool() => {
                typo3_fluid_typo3::php::value_to_string(name).unwrap_or_default()
            }
            _ => self.r#type.clone(),
        }
    }

    /// `isEnabled()`: of this renderable alone.
    pub fn is_enabled(&self) -> bool {
        isset(&self.rendering_options.borrow(), "enabled").is_none_or(Value::to_bool)
    }

    /// Whether the renderable and all it is in are enabled.
    pub fn is_enabled_with_parents(&self) -> bool {
        self.is_enabled()
            && self
                .parent()
                .is_none_or(|parent| parent.is_enabled_with_parents())
    }

    /// `getProcessingRule()` of the form for this element.
    pub fn processing_rule(&self) -> Result<Rc<ProcessingRule>> {
        Ok(self.root_form()?.processing_rule(&self.identifier))
    }

    /// `setDataType()`.
    pub fn set_data_type(&self, data_type: &str) -> Result<()> {
        *self.processing_rule()?.data_type.borrow_mut() = Some(data_type.to_owned());
        Ok(())
    }

    /// `isRequired()`.
    pub fn is_required(&self) -> Result<bool> {
        Ok(self.class.class_name() != crate::elements::UNKNOWN
            && self.processing_rule()?.has_validator(NOT_EMPTY))
    }

    /// `getDefaultValue()`; sections have none.
    pub fn default_value(&self) -> Result<Value> {
        if !self.has_value() {
            return Ok(Value::Null);
        }
        self.root_form()?.default_value(&self.identifier)
    }

    fn has_value(&self) -> bool {
        self.kind() == ElementKind::Element && self.class.class_name() != crate::elements::UNKNOWN
    }

    /// `setDefaultValue()`: arrays are merged with the current one.
    pub fn set_default_value(&self, value: &Value) -> Result<()> {
        if !self.has_value() {
            return Ok(());
        }
        let form = self.root_form()?;
        let value = match (form.default_value(&self.identifier)?, value) {
            (Value::Array(mut current), Value::Array(value)) => {
                merge_recursive_with_overrule(&mut current, value);
                remove_null_values(&current).into()
            }
            (_, value) => value.clone(),
        };
        form.set_default_value(&self.identifier, value)
    }

    /// `setOptions()`. With `reset` the validators replace the ones so far.
    pub fn set_options(&self, options: &Array, reset: bool) -> Result<()> {
        if let ElementKind::Form = self.kind() {
            return self.root_or_self()?.set_options(options, reset);
        }
        if self.is_form_element() && self.class.class_name() != crate::elements::UNKNOWN {
            if let Some(value) = isset(options, "defaultValue") {
                self.set_default_value(value)?;
            }
            for (name, value) in entries(options, "properties")?.iter() {
                set_option(&mut self.properties.borrow_mut(), name, value);
            }
        }
        self.set_common_options(options)?;
        if isset(options, "validators").is_some() {
            let validators = entries(options, "validators")?;
            self.root_form()?
                .create_validators(self, &validators, reset)?;
        }
        self.create_variants(options)?;
        assert_keys(
            options,
            &[
                "label",
                "defaultValue",
                "properties",
                "renderingOptions",
                "validators",
                "formEditor",
                "variants",
            ],
        )
    }

    pub(super) fn root_or_self(&self) -> Result<Rc<FormDefinition>> {
        self.form
            .upgrade()
            .ok_or_else(|| Error::unsupported("a form after the end of its request"))
    }

    /// "label" and "renderingOptions".
    pub(super) fn set_common_options(&self, options: &Array) -> Result<()> {
        if let Some(label) = isset(options, "label") {
            let method = class!("Domain\\Model\\Renderable\\AbstractRenderable::setLabel()");
            self.set_label(&string(label, method, 1, "label")?);
        }
        for (name, value) in entries(options, "renderingOptions")?.iter() {
            set_option(&mut self.rendering_options.borrow_mut(), name, value);
        }
        Ok(())
    }

    pub(super) fn create_variants(&self, options: &Array) -> Result<()> {
        for variant in entries(options, "variants")?.values() {
            let Value::Array(variant) = variant else {
                return Err(Error::unsupported("a variant that is no mapping"));
            };
            let variant = Rc::new(Variant::new(variant)?);
            let mut variants = self.variants.borrow_mut();
            let known = variants
                .iter_mut()
                .find(|known| known.identifier == variant.identifier);
            match known {
                Some(known) => *known = variant,
                None => variants.push(variant),
            }
        }
        Ok(())
    }

    pub fn variants(&self) -> Vec<Rc<Variant>> {
        self.variants.borrow().clone()
    }

    /// `createValidator()`: the validator of the prototype with this identifier.
    pub fn create_validator(&self, identifier: &str, options: &Array) -> Result<()> {
        self.root_form()?
            .create_validator(self, identifier, options)
    }

    pub fn add_validator(&self, validator: ConfiguredValidator) -> Result<()> {
        self.processing_rule()?.add_validator(validator);
        Ok(())
    }

    /// `getElements()` or `getPages()`.
    pub fn elements(&self) -> Vec<Rc<Renderable>> {
        self.children.borrow().clone()
    }

    /// `getRenderablesRecursively()`.
    pub fn renderables_recursively(&self) -> Vec<Rc<Renderable>> {
        let mut all = Vec::new();
        for child in self.elements() {
            let nested = child.renderables_recursively();
            all.push(child);
            all.extend(nested);
        }
        all
    }

    /// `addRenderable()` of a renderable without parent.
    pub(super) fn add(&self, child: Rc<Renderable>) -> Result<()> {
        child.index.set(self.children.borrow().len());
        *child.parent.borrow_mut() = self.this.clone();
        if child.is_form_element()
            && let Ok(form) = child.root_form()
        {
            form.register(&child)?;
        }
        self.children.borrow_mut().push(child);
        Ok(())
    }

    /// `createElement()`: an element of a type of the prototype, at the end of this section.
    pub fn create_element(&self, identifier: &str, r#type: &str) -> Result<Rc<Renderable>> {
        let form = self.root_form()?;
        let definition = match form.type_definitions().at(&[r#type]) {
            Some(Value::Array(definition)) => definition.clone(),
            Some(value) if !value.is_null() => {
                return Err(Error::unsupported(format!(
                    "the type \"{type}\" that is no mapping"
                )));
            }
            _ => {
                let options = form.rendering_options();
                let skip = options.at(&["skipUnknownElements"]);
                if !matches!(skip, Some(Value::Bool(true))) {
                    return Err(type_not_found(
                        1382364019,
                        format!(
                            "Type \"{type}\" not found. Probably some configuration is missing."
                        ),
                    ));
                }
                let class = super::element_class(form.extbase(), crate::elements::UNKNOWN)?;
                return self.attach(&form, class, identifier, r#type, 1382364370);
            }
        };
        let class = isset(&definition, "implementationClassName").ok_or_else(|| {
            type_not_found(
                1325689855,
                format!(
                    "The \"implementationClassName\" was not set in type definition \"{type}\"."
                ),
            )
        })?;
        let name = typo3_fluid_typo3::php::value_to_string(class)?;
        let class = super::element_class(form.extbase(), &name)?;
        if !matches!(class.kind(), ElementKind::Section | ElementKind::Element) {
            return Err(type_not_valid(
                1327318156,
                format!(
                    "The \"implementationClassName\" for element \"{identifier}\" (\"{name}\") does not implement the FormElementInterface."
                ),
            ));
        }
        let code = match class.kind() {
            ElementKind::Section => 1477082501,
            _ => 1477082502,
        };
        let element = self.attach(&form, class.clone(), identifier, r#type, code)?;
        let mut options = definition;
        options.remove(&"implementationClassName".into());
        element.set_options(&options, false)?;
        class.initialize(&element, form.extbase())?;
        Ok(element)
    }

    fn attach(
        &self,
        form: &Rc<FormDefinition>,
        class: Rc<dyn ElementClass>,
        identifier: &str,
        r#type: &str,
        code_if_empty: i64,
    ) -> Result<Rc<Renderable>> {
        if identifier.is_empty() {
            let message = match code_if_empty {
                1477082502 => "The given identifier string is empty.",
                _ => "The given identifier was empty.",
            };
            return Err(super::identifier_not_valid(code_if_empty, message));
        }
        let element = Renderable::new(Rc::downgrade(form), class, identifier, r#type);
        self.add(element.clone())?;
        Ok(element)
    }

    /// `removeElement()` and `removePage()`.
    pub fn remove(&self, child: &Rc<Renderable>) -> Result<()> {
        if !child
            .parent()
            .is_some_and(|parent| Rc::ptr_eq(&parent, &self.rc()))
        {
            return Err(inconsistent_definition(
                1326090127,
                "The renderable to be removed must be part of the calling parent renderable.",
            ));
        }
        self.children
            .borrow_mut()
            .retain(|known| !Rc::ptr_eq(known, child));
        child.on_remove()
    }

    /// `onRemoveFromParentRenderable()`.
    fn on_remove(&self) -> Result<()> {
        for child in self.elements() {
            child.on_remove()?;
        }
        let form = self.root_or_self()?;
        let event = form
            .extbase()
            .dispatch(|| BeforeRenderableIsRemovedFromFormEvent {
                renderable: self.rc(),
                prevent_removal: false,
            })?;
        if event.is_some_and(|event| event.prevent_removal) {
            return Ok(());
        }
        if self.root_form().is_ok() {
            form.unregister(self);
        }
        *self.parent.borrow_mut() = Weak::new();
        Ok(())
    }
}

/// The methods templates and expressions may call.
const METHODS: &[&str] = &[
    "getType",
    "getIdentifier",
    "getLabel",
    "getRenderingOptions",
    "getIndex",
    "getTemplateName",
    "isEnabled",
    "getParentRenderable",
    "getRootForm",
    "getRendererClassName",
];
const ELEMENT_METHODS: &[&str] = &[
    "getUniqueIdentifier",
    "getProperties",
    "getDefaultValue",
    "isRequired",
];
const SECTION_METHODS: &[&str] = &["getElements", "getElementsRecursively"];
const FORM_METHODS: &[&str] = &["getPages", "getPersistenceIdentifier", "getElements"];

pub(crate) fn list(renderables: Vec<Rc<Renderable>>) -> Value {
    let values = renderables.iter().map(|renderable| renderable.to_value());
    Value::Array(values.collect())
}

impl Renderable {
    fn method(&self, name: &str) -> Option<&'static str> {
        let more: &[&[&'static str]] = match self.kind() {
            ElementKind::Form => &[FORM_METHODS, &["getRenderablesRecursively"]],
            ElementKind::Page => &[SECTION_METHODS, &["getRenderablesRecursively"]],
            ElementKind::Section => &[
                SECTION_METHODS,
                ELEMENT_METHODS,
                &["getRenderablesRecursively"],
            ],
            ElementKind::Element => &[ELEMENT_METHODS],
        };
        let methods = METHODS.iter().chain(more.iter().copied().flatten());
        methods
            .copied()
            .find(|method| method.eq_ignore_ascii_case(name))
    }

    fn call(&self, method: &str) -> Result<Value> {
        Ok(match method {
            "getType" => self.r#type().into(),
            "getIdentifier" => self.identifier().into(),
            "getLabel" => self.label().into(),
            "getRenderingOptions" => self.rendering_options().into(),
            "getIndex" => (self.index() as i64).into(),
            "getTemplateName" => self.template_name().into(),
            "isEnabled" => self.is_enabled().into(),
            "getParentRenderable" => self.parent().map_or(Value::Null, |p| p.to_value()),
            "getRootForm" => self.root_form()?.root().to_value(),
            "getRendererClassName" if self.kind() == ElementKind::Form => {
                self.root_or_self()?.renderer_class_name().into()
            }
            "getRendererClassName" => self.root_form()?.renderer_class_name().into(),
            "getUniqueIdentifier" => self.unique_identifier()?.into(),
            "getProperties" => self.properties().into(),
            "getDefaultValue" => self.default_value()?,
            "isRequired" => self.is_required()?.into(),
            "getElements" if self.kind() == ElementKind::Form => {
                let elements = self.root_or_self()?.elements();
                let elements = elements
                    .iter()
                    .map(|element| (Key::from(element.identifier()), element.to_value()));
                Value::Array(elements.collect())
            }
            "getElements" | "getPages" => list(self.elements()),
            "getElementsRecursively" | "getRenderablesRecursively" => {
                list(self.renderables_recursively())
            }
            _ => self.root_or_self()?.persistence_identifier().into(),
        })
    }
}

impl Object for Renderable {
    fn class_name(&self) -> &str {
        self.class.class_name()
    }

    fn instance_of(&self, name: &str) -> bool {
        let of_kind: &[&str] = match self.kind() {
            ElementKind::Form => &[
                class!("Domain\\Model\\FormDefinition"),
                class!("Domain\\Model\\Renderable\\CompositeRenderableInterface"),
            ],
            ElementKind::Page => &[
                class!("Domain\\Model\\FormElements\\Page"),
                class!("Domain\\Model\\FormElements\\AbstractSection"),
                class!("Domain\\Model\\Renderable\\CompositeRenderableInterface"),
            ],
            ElementKind::Section => &[
                class!("Domain\\Model\\FormElements\\Section"),
                class!("Domain\\Model\\FormElements\\AbstractSection"),
                class!("Domain\\Model\\FormElements\\FormElementInterface"),
                class!("Domain\\Model\\Renderable\\CompositeRenderableInterface"),
            ],
            ElementKind::Element => &[class!("Domain\\Model\\FormElements\\FormElementInterface")],
        };
        const ALL: [&str; 4] = [
            class!("Domain\\Model\\Renderable\\AbstractRenderable"),
            class!("Domain\\Model\\Renderable\\RenderableInterface"),
            class!("Domain\\Model\\Renderable\\RootRenderableInterface"),
            class!("Domain\\Model\\Renderable\\VariableRenderableInterface"),
        ];
        [self.class_name()]
            .iter()
            .chain(self.class.parents())
            .chain(of_kind)
            .chain(&ALL)
            .any(|known| known.eq_ignore_ascii_case(name.trim_start_matches('\\')))
    }

    fn has_method(&self, name: &str) -> bool {
        self.method(name).is_some()
    }

    fn call_method(&self, name: &str, arguments: Vec<Value>) -> Result<Value, typo3_php::Error> {
        if name == typo3_condition::FORM_PROPERTY {
            let path = arguments
                .first()
                .and_then(Value::as_str)
                .unwrap_or_default();
            return match ObjectAccess::get_property_path(&self.to_value(), path) {
                Err(Error::Exception(e)) if !is_php_error(&e.class) => Ok(Value::Null),
                result => result.map_err(Into::into),
            };
        }
        match self.method(name) {
            Some(method) => self.call(method).map_err(Into::into),
            None => Err(typo3_php::Error::new(
                typo3_php::Error::ERROR,
                format!("Call to undefined method {}::{name}()", self.class_name()),
            )),
        }
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}
