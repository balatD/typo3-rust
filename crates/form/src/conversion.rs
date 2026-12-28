//! `FormDefinitionConversionService::sanitizeHtml()`: no markup in a form definition but what the
//! rich text editor allows in its fields, whatever storage the definition comes from.

use std::collections::HashMap;

use typo3_extbase::{Error, Extbase, Result};
use typo3_fluid_typo3::php::value_to_string;
use typo3_html::{RequestContext, SanitizerBuilderFactory, sanitizer};
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};
use typo3_site::yaml_loader::{PROCESS_IMPORTS, PROCESS_PLACEHOLDERS};

use crate::array::{isset, key_string};
use crate::configuration;

/// The preset of the editor by property path.
pub(crate) type Fields = HashMap<String, String>;

/// `extractRtePropertyPaths()`.
pub(crate) struct RichTextFields {
    /// By type of the element.
    pub(crate) elements: HashMap<String, Fields>,
    /// By identifier of the finisher.
    pub(crate) finishers: HashMap<String, Fields>,
}

fn text(array: &Array, name: &str) -> Option<String> {
    isset(array, name)
        .and_then(Value::as_str)
        .map(str::to_owned)
}

/// The preset of an editor of a text with markup.
pub(crate) fn rich_text_preset(editor: &Array) -> Option<String> {
    let is_rich_text = text(editor, "templateName").as_deref() == Some("Inspector-TextareaEditor")
        && matches!(editor.at(&["enableRichtext"]), Some(Value::Bool(true)));
    let preset = || text(editor, "richtextConfiguration");
    is_rich_text.then(|| preset().unwrap_or_else(|| "form-label".into()))
}

fn rich_text_fields(editors: Option<&Array>) -> Fields {
    let mut fields = Fields::new();
    for editor in editors.into_iter().flat_map(Array::values) {
        let Value::Array(editor) = editor else {
            continue;
        };
        let path = text(editor, "propertyPath").filter(|path| !path.is_empty());
        if let Some((path, preset)) = path.zip(rich_text_preset(editor)) {
            fields.insert(path, preset);
        }
    }
    fields
}

impl RichTextFields {
    pub(crate) fn new(prototype: &Array) -> Self {
        let mut elements = HashMap::new();
        let definitions = prototype.array_at(&["formElementsDefinition"]);
        for (name, definition) in definitions.into_iter().flat_map(Array::iter) {
            if let Value::Array(definition) = definition {
                let editors = definition.array_at(&["formEditor", "editors"]);
                elements.insert(key_string(name), rich_text_fields(editors));
            }
        }
        let mut finishers: HashMap<String, Fields> = HashMap::new();
        let collections = definitions.and_then(|definitions| {
            definitions.array_at(&["Form", "formEditor", "propertyCollections", "finishers"])
        });
        for collection in collections.into_iter().flat_map(Array::values) {
            if let Value::Array(collection) = collection
                && let Some(identifier) = text(collection, "identifier")
            {
                let fields = rich_text_fields(collection.array_at(&["editors"]));
                finishers.entry(identifier).or_default().extend(fields);
            }
        }
        Self {
            elements,
            finishers,
        }
    }
}

struct Conversion<'e> {
    extbase: &'e Extbase,
    fields: RichTextFields,
}

/// `sanitizeHtml()`.
pub(crate) fn sanitize_html(
    extbase: &Extbase,
    definition: &Array,
    prototype: &Array,
) -> Result<Array> {
    let conversion = Conversion {
        extbase,
        fields: RichTextFields::new(prototype),
    };
    conversion.element(definition, None, "")
}

fn join(path: &str, key: &Key) -> String {
    match path {
        "" => key_string(key),
        path => format!("{path}.{}", key_string(key)),
    }
}

impl Conversion<'_> {
    /// `sanitizeValuesRecursively()`.
    fn element(&self, array: &Array, r#type: Option<&str>, path: &str) -> Result<Array> {
        let own_type = text(array, "type");
        let r#type = own_type.as_deref().or(r#type);
        let none = Fields::new();
        let fields = r#type
            .and_then(|name| self.fields.elements.get(name))
            .unwrap_or(&none);
        let mut result = array.clone();
        for (key, value) in array.iter() {
            let path = join(path, key);
            let sanitized = match (key_string(key).as_str(), value) {
                ("renderables", Value::Array(children)) => {
                    self.each(children, |child| self.element(child, None, ""))?
                }
                ("finishers", Value::Array(finishers)) => self.each(finishers, |finisher| {
                    let identifier = text(finisher, "identifier");
                    let fields =
                        identifier.and_then(|identifier| self.fields.finishers.get(&identifier));
                    self.finisher(finisher, fields.unwrap_or(&none), "")
                })?,
                (_, Value::Array(nested)) => self.element(nested, r#type, &path)?.into(),
                (_, value) => self.value(value, fields.get(&path))?,
            };
            result.insert(key.clone(), sanitized);
        }
        Ok(result)
    }

    /// The arrays of a list; other entries stay.
    fn each(&self, list: &Array, sanitize: impl Fn(&Array) -> Result<Array>) -> Result<Value> {
        let mut result = list.clone();
        for (key, value) in list.iter() {
            if let Value::Array(value) = value {
                result.insert(key.clone(), sanitize(value)?);
            }
        }
        Ok(result.into())
    }

    /// `sanitizeFinisherRecursively()`.
    fn finisher(&self, array: &Array, fields: &Fields, path: &str) -> Result<Array> {
        let mut result = array.clone();
        for (key, value) in array.iter() {
            let path = join(path, key);
            let sanitized = match value {
                Value::Array(nested) => self.finisher(nested, fields, &path)?.into(),
                value => self.value(value, fields.get(&path))?,
            };
            result.insert(key.clone(), sanitized);
        }
        Ok(result)
    }

    fn value(&self, value: &Value, preset: Option<&String>) -> Result<Value> {
        let Value::String(text) = value else {
            return Ok(value.clone());
        };
        let Some(preset) = preset else {
            return Ok(Value::String(typo3_php::string::strip_tags(text, None)));
        };
        let build = configuration::sanitizer_build(self.extbase, preset)?;
        self.sanitize(text, build.as_deref().unwrap_or("default"))
    }

    /// `sanitizeWithBuild()`.
    fn sanitize(&self, text: &[u8], build: &str) -> Result<Value> {
        let services = self.extbase.services();
        let variables = services.configuration_variables();
        let host = services.http()?.normalized_params;
        let host = host.at(&["requestHost"]).map(value_to_string).transpose()?;
        let paths = match variables.at(&["BE", "lockRootPath"]) {
            Some(Value::Array(paths)) => paths
                .values()
                .map(|path| Ok(value_to_string(path)?.into_bytes()))
                .collect::<Result<Vec<_>>>()?,
            _ => Vec::new(),
        };
        let fluid = services.fluid();
        let context = RequestContext {
            request_host: host.map(String::into_bytes),
            project_path: fluid
                .services()
                .environment
                .project_path
                .clone()
                .into_bytes(),
            lock_root_paths: paths,
        };
        let by_class = sanitizer::builder_of_class(build, &context);
        let builder = match by_class.filter(|_| build.contains('\\')) {
            Some(builder) => builder,
            None => {
                let mut factory = SanitizerBuilderFactory::with_default_presets(context);
                if let Some(Value::Array(presets)) = variables.at(&["SYS", "htmlSanitizer"]) {
                    let presets = presets
                        .iter()
                        .map(|(name, class)| Ok((key_string(name), value_to_string(class)?)));
                    factory.presets = presets.collect::<Result<_>>()?;
                }
                factory.build(build).map_err(html_error)?
            }
        };
        let sanitizer = builder.build().map_err(html_error)?;
        let sanitized = sanitizer
            .sanitize(text, None)
            .map_err(|error| html_error(error.into()))?;
        Ok(Value::String(sanitized))
    }
}

fn html_error(error: typo3_html::Error) -> Error {
    match error {
        typo3_html::Error::Unsupported(what) => Error::unsupported(what),
        error => Error::new("Exception", 0, error.to_string()),
    }
}

struct Presets<'e>(&'e Extbase);

impl typo3_html::richtext::PresetLoader for Presets<'_> {
    fn load(&self, name: &[u8]) -> std::result::Result<Option<Array>, typo3_html::Error> {
        let name = String::from_utf8_lossy(name);
        let variables = self.0.services().configuration_variables();
        let file = variables.at(&["RTE", "Presets", &name]);
        let Some(file) = file.and_then(Value::as_str) else {
            return Ok(None);
        };
        configuration::load_path(self.0, file, PROCESS_PLACEHOLDERS | PROCESS_IMPORTS)
            .map(Some)
            .map_err(|error| typo3_html::Error::unsupported(error.to_string()))
    }
}

/// `resolveSanitizerBuildFromPreset()`.
pub(crate) fn sanitizer_build(extbase: &Extbase, preset: &str) -> Result<Option<String>> {
    let page_ts_config = extbase.services().page_ts_config(0)?;
    let rte = page_ts_config.array_at(&["RTE."]);
    let field = [("richtextConfiguration", preset)].into_iter().collect();
    let configuration = typo3_html::richtext::get_configuration(
        "tx_form_dummy",
        "dummy_field",
        "",
        &field,
        &rte.cloned().unwrap_or_default(),
        &Presets(extbase),
    )
    .map_err(html_error)?;
    let build = configuration.at(&["proc.", "HTMLparser_db.", "htmlSanitize.", "build"]);
    Ok(build.map(value_to_string).transpose()?)
}
