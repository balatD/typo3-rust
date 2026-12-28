//! `Domain\Model\FormElements`: the classes of the elements of the standard prototype.

use std::rc::Rc;

use typo3_extbase::domain::Country;
use typo3_extbase::persistence::ObjectStorage;
use typo3_extbase::property::DATE_TIME_CONVERTER;
use typo3_extbase::{Error, Extbase, Result};
use typo3_fluid_typo3::date::PhpDateTime;
use typo3_fluid_typo3::php::value_to_string;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use crate::model::{ElementClass, ElementKind, FILE_UPLOAD, Renderable};
use crate::runtime::FormRuntime;
use crate::translation_frontend::{translate, translate_element_value};
use crate::{array::isset, class, upload};

pub(crate) const UNKNOWN: &str = class!("Domain\\Model\\FormElements\\UnknownFormElement");
const GENERIC: &str = class!("Domain\\Model\\FormElements\\GenericFormElement");
const PROCESSABLE: &str =
    class!("Domain\\Model\\FormElements\\ProcessableValueFormElementInterface");
const STRINGABLE: &str = class!("Domain\\Model\\FormElements\\StringableFormElementInterface");

pub(crate) fn all() -> Vec<Rc<dyn ElementClass>> {
    let plain = |class_name, kind, parents| -> Rc<dyn ElementClass> {
        Rc::new(Plain {
            class_name,
            kind,
            parents,
        })
    };
    vec![
        plain(GENERIC, ElementKind::Element, &[]),
        plain(UNKNOWN, ElementKind::Element, &[]),
        plain(
            class!("Domain\\Model\\FormElements\\Page"),
            ElementKind::Page,
            &[],
        ),
        plain(
            class!("Domain\\Model\\FormElements\\Section"),
            ElementKind::Section,
            &[],
        ),
        plain(
            class!("Domain\\Model\\FormElements\\GridRow"),
            ElementKind::Section,
            &[class!("Domain\\Model\\FormElements\\GridRowInterface")],
        ),
        plain(
            class!("Domain\\Model\\FormElements\\GridColumn"),
            ElementKind::Section,
            &[class!("Domain\\Model\\FormElements\\GridColumnInterface")],
        ),
        Rc::new(Optionable),
        Rc::new(CountrySelect),
        Rc::new(Date),
        Rc::new(DatePicker),
        Rc::new(FileUpload),
    ]
}

/// The class of the form itself.
pub(crate) struct FormClass;

impl ElementClass for FormClass {
    fn class_name(&self) -> &str {
        class!("Domain\\Model\\FormDefinition")
    }

    fn kind(&self) -> ElementKind {
        ElementKind::Form
    }
}

/// A class without behaviour of its own.
struct Plain {
    class_name: &'static str,
    kind: ElementKind,
    parents: &'static [&'static str],
}

impl ElementClass for Plain {
    fn class_name(&self) -> &str {
        self.class_name
    }

    fn kind(&self) -> ElementKind {
        self.kind
    }

    fn parents(&self) -> &[&str] {
        self.parents
    }
}

/// `$options[$value] ?? $value`; what cannot be a key stays as it is.
fn option_label(value: &Value, options: &Array) -> Result<Value> {
    let key = match value {
        Value::Null => Key::from(""),
        Value::Bool(value) => Key::Int(i64::from(*value)),
        Value::Int(value) => Key::Int(*value),
        Value::String(value) => Key::from_bytes(value),
        _ => return Err(illegal_offset()),
    };
    let label = options.get(&key).filter(|label| !label.is_null());
    Ok(label.unwrap_or(value).clone())
}

/// A list or an object as key of an array.
pub(crate) fn illegal_offset() -> Error {
    Error::new(typo3_php::Error::TYPE_ERROR, 0, "Illegal offset type")
}

/// The labels of the chosen options.
pub(crate) fn option_labels(value: &Value, options: &Array) -> Result<Value> {
    match value {
        Value::Array(values) => {
            let labels = values.values().map(|value| option_label(value, options));
            Ok(Value::Array(labels.collect::<Result<_>>()?))
        }
        value => option_label(value, options),
    }
}

/// `GenericOptionableFormElement`.
struct Optionable;

impl ElementClass for Optionable {
    fn class_name(&self) -> &str {
        class!("Domain\\Model\\FormElements\\GenericOptionableFormElement")
    }

    fn parents(&self) -> &[&str] {
        &[GENERIC, PROCESSABLE]
    }

    fn process_value(
        &self,
        element: &Rc<Renderable>,
        value: &Value,
        runtime: &Rc<FormRuntime>,
    ) -> Result<Option<Value>> {
        if element.properties().array_at(&["options"]).is_none() {
            return Ok(Some(value.clone()));
        }
        let element = element.clone().into();
        Ok(Some(
            match translate_element_value(&element, &["options"], runtime, None)? {
                Value::Array(options) => option_labels(value, &options)?,
                _ => value.clone(),
            },
        ))
    }
}

struct CountrySelect;

impl ElementClass for CountrySelect {
    fn class_name(&self) -> &str {
        class!("Domain\\Model\\FormElements\\CountrySelect")
    }

    fn parents(&self) -> &[&str] {
        &[GENERIC, PROCESSABLE]
    }

    fn process_value(
        &self,
        _: &Rc<Renderable>,
        value: &Value,
        runtime: &Rc<FormRuntime>,
    ) -> Result<Option<Value>> {
        let code = match value {
            Value::Null => String::new(),
            value => value_to_string(value)?,
        };
        let Some(country) = Country::by_iso_code(&code) else {
            return Ok(Some(value.clone()));
        };
        let label = translate(
            runtime.extbase(),
            &country.localized_name_label(),
            None,
            None,
        )?;
        Ok(Some(label.unwrap_or_default().into()))
    }
}

fn date(value: &Value) -> Option<&PhpDateTime> {
    match value {
        Value::Object(object) => object.as_any()?.downcast_ref::<PhpDateTime>(),
        _ => None,
    }
}

fn format(value: &Value, format: &str) -> Result<Option<String>> {
    let date = date(value).ok_or_else(|| {
        Error::new(
            typo3_php::Error::ERROR,
            0,
            "Call to a member function format() on a value that is no date",
        )
    })?;
    let formatted = date.get().format(format.as_bytes());
    Ok(Some(String::from_utf8_lossy(&formatted).into_owned()))
}

fn text(properties: &Array, name: &str) -> Result<Option<String>> {
    Ok(isset(properties, name).map(value_to_string).transpose()?)
}

struct Date;

impl ElementClass for Date {
    fn class_name(&self) -> &str {
        class!("Domain\\Model\\FormElements\\Date")
    }

    fn parents(&self) -> &[&str] {
        &[STRINGABLE, PROCESSABLE]
    }

    fn initialize(&self, element: &Rc<Renderable>, _: &Rc<Extbase>) -> Result<()> {
        element.set_data_type("DateTime")?;
        let rule = element.processing_rule()?;
        rule.configuration.borrow_mut().set_type_converter_option(
            DATE_TIME_CONVERTER,
            "dateFormat",
            "Y-m-d".into(),
        )?;
        Ok(())
    }

    fn process_value(
        &self,
        element: &Rc<Renderable>,
        value: &Value,
        _: &Rc<FormRuntime>,
    ) -> Result<Option<Value>> {
        Ok(Some(match date(value) {
            Some(_) => self.value_to_string(element, value)?.into(),
            None => value.clone(),
        }))
    }

    fn value_to_string(&self, element: &Renderable, value: &Value) -> Result<Option<String>> {
        let display_format = text(&element.properties(), "displayFormat")?;
        format(value, display_format.as_deref().unwrap_or("Y-m-d"))
    }
}

struct DatePicker;

impl ElementClass for DatePicker {
    fn class_name(&self) -> &str {
        class!("Domain\\Model\\FormElements\\DatePicker")
    }

    fn parents(&self) -> &[&str] {
        &[STRINGABLE]
    }

    fn initialize(&self, element: &Rc<Renderable>, _: &Rc<Extbase>) -> Result<()> {
        element.set_data_type("DateTime")
    }

    fn value_to_string(&self, element: &Renderable, value: &Value) -> Result<Option<String>> {
        let properties = element.properties();
        let mut pattern = text(&properties, "dateFormat")?;
        let has_time = isset(&properties, "displayTimeSelector").is_some_and(Value::to_bool);
        if let Some(pattern) = pattern.as_mut().filter(|_| has_time) {
            pattern.push_str(" H:i");
        }
        format(value, pattern.as_deref().unwrap_or("Y-m-d\\TH:i:sP"))
    }
}

struct FileUpload;

impl ElementClass for FileUpload {
    fn class_name(&self) -> &str {
        FILE_UPLOAD
    }

    fn parents(&self) -> &[&str] {
        &[STRINGABLE, PROCESSABLE]
    }

    fn initialize(&self, element: &Rc<Renderable>, _: &Rc<Extbase>) -> Result<()> {
        upload::initialize_element(element)
    }

    fn process_value(
        &self,
        _: &Rc<Renderable>,
        value: &Value,
        _: &Rc<FormRuntime>,
    ) -> Result<Option<Value>> {
        let mut names = file_names(value)?.into_iter().map(Value::from);
        Ok(Some(match ObjectStorage::from_value(value) {
            Some(_) => Value::Array(names.collect()),
            None => names.next().unwrap_or_else(|| value.clone()),
        }))
    }

    fn value_to_string(&self, _: &Renderable, value: &Value) -> Result<Option<String>> {
        Ok(Some(file_names(value)?.join(", ")))
    }
}

/// `getFileNames()`.
fn file_names(value: &Value) -> Result<Vec<String>> {
    let files = upload::files_of(value)?;
    let files = files.iter().filter_map(upload::reference);
    Ok(files.filter_map(|file| Some(file.file()?.name())).collect())
}
