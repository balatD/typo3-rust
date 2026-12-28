//! `Service\TranslationService` for the rendering of forms: labels, properties, errors and the
//! options of finishers, each looked up under several keys.

use std::rc::Rc;

use typo3_extbase::{Error, Extbase, Result};
use typo3_fluid_typo3::php::{php_empty, php_trim, to_int, value_to_string};
use typo3_localization::LocaleArgument;
use typo3_localization::extbase::load_typoscript_labels_from_extension;
use typo3_php::array::ArrayPath;
use typo3_php::format::{FormatArguments, sprintf};
use typo3_php::{Array, Value, Warnings};

use crate::array::{isset, key_string, value_by_path};
use crate::model::Renderable;
use crate::runtime::FormRuntime;
use crate::translation::{label_reference, sorted_files};

/// What is translated: the form as a whole or one of its renderables.
#[derive(Clone)]
pub enum Target {
    Runtime(Rc<FormRuntime>),
    Renderable(Rc<Renderable>),
}

impl From<Rc<Renderable>> for Target {
    fn from(renderable: Rc<Renderable>) -> Self {
        Self::Renderable(renderable)
    }
}

impl Target {
    pub fn from_value(value: &Value) -> Option<Self> {
        Renderable::from_value(value)
            .map(Self::Renderable)
            .or_else(|| FormRuntime::from_value(value).map(Self::Runtime))
    }

    pub(crate) fn identifier(&self) -> &str {
        match self {
            Self::Runtime(runtime) => runtime.form().identifier(),
            Self::Renderable(renderable) => renderable.identifier(),
        }
    }

    fn r#type(&self) -> &str {
        match self {
            Self::Runtime(runtime) => runtime.form().root().r#type(),
            Self::Renderable(renderable) => renderable.r#type(),
        }
    }

    fn label(&self) -> String {
        match self {
            Self::Runtime(runtime) => runtime.form().root().label(),
            Self::Renderable(renderable) => renderable.label(),
        }
    }

    pub(crate) fn rendering_options(&self) -> Array {
        match self {
            Self::Runtime(runtime) => runtime.form().rendering_options(),
            Self::Renderable(renderable) => renderable.rendering_options(),
        }
    }

    /// The target as a form element.
    fn element(&self) -> Option<&Rc<Renderable>> {
        match self {
            Self::Renderable(renderable) if renderable.is_form_element() => Some(renderable),
            _ => None,
        }
    }
}

/// `translate()` of the first key of the chain that has a label which is not blank.
fn lookup(
    extbase: &Extbase,
    keys: &[String],
    arguments: &Array,
    locale: Option<&str>,
) -> Result<Option<String>> {
    let fluid = extbase.services().fluid();
    let services = fluid.services();
    let request = extbase.services().request();
    let request_locale;
    let locale = match locale.filter(|locale| !php_empty(locale)) {
        Some(locale) => LocaleArgument::Key(locale),
        None => {
            request_locale = services.locale_from_request(Some(&request));
            LocaleArgument::Locale(&request_locale)
        }
    };
    let mut service = services.localization.create_language_service(locale);
    let setup = request
        .typoscript
        .as_ref()
        .map(|typoscript| &typoscript.setup);
    let overrides = setup.map(|setup| {
        load_typoscript_labels_from_extension(&services.localization, "form", setup, "")
    });
    let overrides = overrides.filter(|labels| !labels.is_empty());
    let mut label = None;
    for key in keys {
        let (file, key) = label_reference(key, None)?;
        if let Some(labels) = &overrides
            && !php_empty(&file)
        {
            service.override_labels(&file, labels);
        }
        label = service.translate(&key, &file, arguments, None)?;
        if label
            .as_deref()
            .is_some_and(|label| !php_trim(label).is_empty())
        {
            break;
        }
    }
    Ok(label)
}

/// `translate($key, $arguments, null, $locale)`.
pub(crate) fn translate(
    extbase: &Extbase,
    key: &str,
    arguments: Option<&Array>,
    locale: Option<&str>,
) -> Result<Option<String>> {
    let arguments = arguments.cloned().unwrap_or_default();
    lookup(extbase, &[key.to_owned()], &arguments, locale)
}

/// `isEmptyTranslatedValue()`.
fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => typo3_php::string::trim(text).is_empty(),
        Value::Bool(value) => !value,
        Value::Array(array) => array.is_empty(),
        _ => false,
    }
}

/// The label unless it is blank.
fn or_default(label: Option<String>, default: Value) -> Value {
    match label {
        Some(label) if !php_trim(&label).is_empty() => label.into(),
        _ => default,
    }
}

/// The "translationFiles" of the options, or else of the form.
fn files(options: Option<&Array>, runtime: &FormRuntime) -> Result<Vec<String>> {
    let own = options.and_then(|options| isset(options, "translationFiles"));
    let form = runtime.form().rendering_options();
    let files = match own.filter(|files| files.to_bool()) {
        Some(files) => Some(files.clone()),
        None => form.at(&["translation", "translationFiles"]).cloned(),
    };
    match files {
        Some(Value::Array(files)) => sorted_files(&files),
        other => Err(Error::unsupported(format!(
            "translationFiles that are no list: {}",
            typo3_php::php::type_name(&other.unwrap_or(Value::Null))
        ))),
    }
}

/// The identifier of the definition; that of the form has the uid of the content element.
fn original_identifier(runtime: &FormRuntime) -> Result<Option<String>> {
    let options = runtime.form().rendering_options();
    let identifier = isset(&options, "_originalIdentifier").map(value_to_string);
    let identifier = identifier.transpose()?;
    Ok(identifier.filter(|identifier| !php_empty(identifier)))
}

/// `$arguments` of a path below "arguments".
fn arguments(options: Option<&Array>, path: &str) -> Result<Array> {
    let all = options.and_then(|options| isset(options, "arguments"));
    match all {
        Some(Value::Array(all)) => match value_by_path(all, path) {
            None | Some(Value::Null) => Ok(Array::new()),
            Some(Value::Array(arguments)) => Ok(arguments),
            Some(_) => Err(Error::unsupported(format!(
                "the translation arguments of \"{path}\" that are no list"
            ))),
        },
        _ => Ok(Array::new()),
    }
}

/// The keys of a property, the most specific one first.
fn element_keys(
    target: &Target,
    runtime: &FormRuntime,
    files: &[String],
    original: Option<&str>,
    property: &str,
) -> Vec<String> {
    let form = runtime.form();
    let (identifier, r#type) = (target.identifier(), target.r#type());
    let mut keys = Vec::new();
    for file in files {
        if let Some(original) = original {
            if let Target::Runtime(_) = target {
                keys.push(format!("{file}:{original}.element.{original}.{property}"));
                keys.push(format!("{file}:element.{original}.{property}"));
            } else {
                keys.push(format!("{file}:{original}.element.{identifier}.{property}"));
            }
        }
        keys.push(format!(
            "{file}:{}.element.{identifier}.{property}",
            form.identifier()
        ));
        keys.push(format!("{file}:element.{identifier}.{property}"));
        keys.push(format!("{file}:element.{type}.{property}"));
    }
    keys
}

/// `translateFormElementValue()`.
pub(crate) fn translate_element_value(
    target: &Target,
    path: &[&str],
    runtime: &Rc<FormRuntime>,
    locale: Option<&str>,
) -> Result<Value> {
    if path.is_empty() {
        return Err(Error::new(
            "InvalidArgumentException",
            1476216007,
            "The argument \"propertyParts\" is empty",
        ));
    }
    let property = path.join(".");
    let options = target.rendering_options();
    let mut kind = "properties";
    let default = match (property.as_str(), target.element()) {
        ("label", _) => target.label().into(),
        ("defaultValue", Some(element)) => element.default_value()?,
        (_, Some(element)) => element
            .properties()
            .at(path)
            .cloned()
            .unwrap_or(Value::Null),
        (_, None) => {
            kind = "renderingOptions";
            options.at(path).cloned().unwrap_or(Value::Null)
        }
    };
    let translation = options.array_at(&["translation"]);
    let translates_empty = translation
        .and_then(|translation| isset(translation, "translatePropertyValueIfEmpty"))
        .is_none_or(Value::to_bool);
    if is_empty(&default) && !translates_empty {
        return Ok(default);
    }
    let default = if is_empty(&default) {
        "".into()
    } else {
        default
    };
    let files = files(translation, runtime)?;
    let own_locale = translation
        .and_then(|translation| isset(translation, "language"))
        .map(value_to_string)
        .transpose()?;
    let locale = locale
        .filter(|locale| !php_empty(locale))
        .or(own_locale.as_deref());
    let arguments = arguments(translation, &property)?;
    let original = original_identifier(runtime)?;
    let translate = |property: &str, default: Value| -> Result<Value> {
        let keys = element_keys(target, runtime, &files, original.as_deref(), property);
        let label = lookup(runtime.extbase(), &keys, &arguments, locale)?;
        Ok(or_default(label, default))
    };
    let each = |entries: &Array, prefix: &str| -> Result<Value> {
        let mut translated = Array::new();
        for (key, value) in entries.iter() {
            let property = format!("{prefix}.{}", key_string(key));
            translated.insert(key.clone(), translate(&property, value.clone())?);
        }
        Ok(translated.into())
    };
    match (property.as_str(), &default) {
        ("options", Value::Array(labels)) => each(labels, &format!("{kind}.options")),
        ("fluidAdditionalAttributes", Value::Array(attributes)) => each(attributes, kind),
        ("fluidAdditionalAttributes", _) => Ok(Array::new().into()),
        _ => translate(&format!("{kind}.{property}"), default),
    }
}

/// `translateFormElementError()`.
pub(crate) fn translate_element_error(
    target: &Target,
    code: i64,
    arguments: &Array,
    default: &str,
    runtime: &Rc<FormRuntime>,
) -> Result<String> {
    if code == 0 {
        return Err(Error::new(
            "InvalidArgumentException",
            1489272978,
            "The argument \"code\" is empty",
        ));
    }
    if let Some(element) = target.element()
        && let Some(Value::Array(messages)) =
            isset(&element.properties(), "validationErrorMessages")
    {
        for message in messages.values() {
            let Value::Array(message) = message else {
                return Err(Error::unsupported(
                    "a validation message that is no mapping",
                ));
            };
            if message.at(&["code"]).map_or(0, to_int) == code {
                let text = isset(message, "message").map(value_to_string);
                let arguments: Vec<Value> = arguments.values().cloned().collect();
                let text = sprintf(
                    text.transpose()?.unwrap_or_default().as_bytes(),
                    &arguments,
                    FormatArguments::Variadic,
                    &mut Warnings(&mut Vec::new()),
                )?;
                return Ok(String::from_utf8_lossy(&text).into_owned());
            }
        }
    }
    let options = target.rendering_options();
    let files = files(options.array_at(&["translation"]), runtime)?;
    let locale = isset(&options, "language").map(value_to_string);
    let locale = locale.transpose()?;
    let original = original_identifier(runtime)?;
    let form = runtime.form();
    let (form, identifier) = (form.identifier(), target.identifier());
    let mut keys = Vec::new();
    for file in &files {
        let mut add = |key: String| keys.push(format!("{file}:{key}"));
        if let Some(original) = &original {
            if let Target::Runtime(_) = target {
                add(format!("{original}.validation.error.{original}.{code}"));
                add(format!("validation.error.{original}.{code}"));
            } else {
                add(format!("{original}.validation.error.{identifier}.{code}"));
            }
            add(format!("{original}.validation.error.{code}"));
        }
        add(format!("{form}.validation.error.{identifier}.{code}"));
        add(format!("{form}.validation.error.{code}"));
        add(format!("validation.error.{identifier}.{code}"));
        add(format!("validation.error.{code}"));
    }
    let label = lookup(runtime.extbase(), &keys, arguments, locale.as_deref())?;
    Ok(value_to_string(&or_default(label, default.into()))?)
}

/// `translateFinisherOption()`; `options` are those below "translation" of the finisher.
pub(crate) fn translate_finisher_option(
    runtime: &Rc<FormRuntime>,
    finisher: &str,
    option: &str,
    value: &str,
    options: &Array,
) -> Result<String> {
    for (argument, name, code) in [
        (finisher, "finisherIdentifier", 1476216059),
        (option, "optionKey", 1476216060),
    ] {
        if php_empty(argument) {
            return Err(Error::new(
                "InvalidArgumentException",
                code,
                format!("The argument \"{name}\" is empty"),
            ));
        }
    }
    let excluded = options.array_at(&["propertiesExcludedFromTranslation"]);
    if excluded.is_some_and(|names| names.values().any(|name| name.as_str() == Some(option))) {
        return Ok(value.to_owned());
    }
    let finisher = finisher.strip_suffix("Finisher").unwrap_or(finisher);
    let files = files(Some(options), runtime)?;
    let translates_empty =
        isset(options, "translatePropertyValueIfEmpty").is_none_or(Value::to_bool);
    if php_empty(value) && !translates_empty {
        return Ok(value.to_owned());
    }
    let locale = isset(options, "language").map(value_to_string);
    let locale = locale.transpose()?;
    let arguments = arguments(Some(options), option)?;
    let original = original_identifier(runtime)?;
    let form = runtime.form();
    let mut keys = Vec::new();
    for file in &files {
        if let Some(original) = &original {
            keys.push(format!("{file}:{original}.finisher.{finisher}.{option}"));
        }
        keys.push(format!(
            "{file}:{}.finisher.{finisher}.{option}",
            form.identifier()
        ));
        keys.push(format!("{file}:finisher.{finisher}.{option}"));
    }
    let label = lookup(runtime.extbase(), &keys, &arguments, locale.as_deref())?;
    Ok(value_to_string(&or_default(label, value.into()))?)
}
