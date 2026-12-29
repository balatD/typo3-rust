//! `Icons/`, `IconService` and `SvgUtility`.

use std::cell::Cell;
use std::sync::LazyLock;

use regex::bytes::Regex;
use typo3_core::path::get_file_abs_file_name;
use typo3_core::{Environment, PackageManager};
use typo3_fluid::{Exception, Invocation, Result};
use typo3_fluid_typo3::php::{hsc, php_trim};
use typo3_fluid_typo3::resource::{Resource, files_of, fluid_error};
use typo3_fluid_typo3::unsupported;
use typo3_fluid_typo3::view_helpers::{apply_processing_instructions, get_image, image_uri};
use typo3_php::{Array, Object, Value};
use typo3_resource::class as fal_class;
use typo3_resource::error::is_a;
use typo3_svg::xml::{Document, Save, XmlError};

use crate::class;

/// The icon sets of `GlyphiconsProvider` and `IoniconsProvider`.
const SETS: [&str; 2] = [
    "EXT:bootstrap_package/Resources/Public/Images/Icons/Glyphicons/",
    "EXT:bootstrap_package/Resources/Public/Images/Icons/Ionicons/",
];

enum Source {
    /// `SvgIcon`
    Set,
    /// `FileIcon`
    File(Value),
}

pub struct Icon {
    source: Source,
    identifier: String,
    name: String,
    preview: String,
    width: Cell<i64>,
    height: Cell<i64>,
}

impl Icon {
    fn create(source: Source, identifier: &str, name: &str, preview: String) -> Value {
        Value::object(Self {
            source,
            identifier: identifier.to_string(),
            name: name.to_string(),
            preview,
            width: Cell::new(16),
            height: Cell::new(16),
        })
    }

    /// `new FileIcon()` of a file.
    pub fn of_file(file: Value, resource: &Resource, url: String) -> Value {
        Self::create(
            Source::File(file),
            &resource.identifier(),
            &resource.name(),
            url,
        )
    }

    /// `getIconProviderForIdentifier($set)->getIconList()->getIcon($identifier)`; `exists` tells whether a
    /// path is a file.
    pub fn of_set(set: &str, identifier: &str, exists: impl Fn(&str) -> bool) -> Option<Value> {
        let set = SETS.iter().find(|known| **known == set)?;
        let file = identifier.strip_prefix(set)?;
        let (name, extension) = file.rsplit_once('.')?;
        let is_icon = !file.contains('/') && extension.eq_ignore_ascii_case("svg");
        (is_icon && exists(identifier))
            .then(|| Self::create(Source::Set, identifier, name, identifier.to_string()))
    }

    pub fn set_size(&self, width: Option<i64>, height: Option<i64>) {
        self.width.set(width.unwrap_or(self.width.get()));
        self.height.set(height.unwrap_or(self.height.get()));
    }

    pub fn render(&self, this: &Invocation) -> Result<String> {
        let (width, height) = (self.width.get(), self.height.get());
        let Source::File(file) = &self.source else {
            return inline_svg(
                this,
                &self.identifier,
                &Value::Null,
                Some(width),
                Some(height),
                "",
            );
        };
        let codes = [1628773040, 1628773041, 1628773042, 1628773043];
        let render = || {
            let files = files_of(&this.rendering_context())?;
            let fal = files.fal();
            let image = get_image(&fal, "", file, false).map_err(fluid_error)?;
            if image.extension() == "svg" {
                return inline_svg(this, "", file, Some(width), Some(height), "");
            }
            let instructions: Array = [
                ("width", Value::from(format!("{width}c"))),
                ("height", Value::from(format!("{height}c"))),
            ]
            .into_iter()
            .collect();
            let image = apply_processing_instructions(this, &fal, &image, &instructions)?;
            let uri = image_uri(&fal, &image, false, None)?;
            Ok(format!(
                "<img loading=\"lazy\" src=\"{uri}\" height=\"{height}\" width=\"{width}\" aria-hidden=\"true\" />"
            ))
        };
        render().map_err(|error| with_code(error, "Exception", codes))
    }
}

/// The exception for a missing file, a folder instead of a file, a file outside of the storages and a missing
/// storage.
pub fn with_code(error: Exception, class: &'static str, codes: [i64; 4]) -> Exception {
    let classes = [
        fal_class::RESOURCE_DOES_NOT_EXIST,
        fal_class::UNEXPECTED_VALUE,
        "RuntimeException",
        fal_class::INVALID_ARGUMENT,
    ];
    let kind = classes.iter().position(|class| is_a(&error.class, class));
    match kind {
        Some(kind) if !typo3_fluid_typo3::is_unsupported(&error) => {
            Exception::new(class, error.message, codes[kind])
        }
        _ => error,
    }
}

impl Object for Icon {
    fn class_name(&self) -> &str {
        match self.source {
            Source::Set => class!("Icons\\SvgIcon"),
            Source::File(_) => class!("Icons\\FileIcon"),
        }
    }

    fn has_method(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    fn call_method(
        &self,
        name: &str,
        _: Vec<Value>,
    ) -> std::result::Result<Value, typo3_php::Error> {
        self.get(name).ok_or_else(|| {
            let message = format!("Call to undefined method {}::{name}()", self.class_name());
            typo3_php::Error::new(typo3_php::Error::ERROR, message)
        })
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}

impl Icon {
    fn get(&self, method: &str) -> Option<Value> {
        Some(match (method.to_ascii_lowercase().as_str(), &self.source) {
            ("getidentifier", _) => Value::from(self.identifier.as_str()),
            ("getname", _) => Value::from(self.name.as_str()),
            ("getpreviewimage", _) => Value::from(self.preview.as_str()),
            ("getwidth", _) => Value::Int(self.width.get()),
            ("getheight", _) => Value::Int(self.height.get()),
            ("getsrc", Source::Set) => Value::from(self.identifier.as_str()),
            ("getfile", Source::File(file)) => file.clone(),
            _ => return None,
        })
    }
}

/// `SvgUtility::getInlineSvg()`.
pub fn inline_svg(
    this: &Invocation,
    source: &str,
    image: &Value,
    width: Option<i64>,
    height: Option<i64>,
    class: &str,
) -> Result<String> {
    if source.is_empty() == image.is_null() {
        let message = "You must either specify a string src or a File object.";
        return Err(Exception::new("Exception", message, 1530601100));
    }
    let codes = [1530601100, 1530601101, 1530601102, 1530601103];
    let content = || {
        let files = files_of(&this.rendering_context())?;
        let fal = files.fal();
        let image = get_image(&fal, source, image, false).map_err(fluid_error)?;
        if image.extension() != "svg" {
            return Ok(None);
        }
        image.contents(&fal).map(Some).map_err(fluid_error)
    };
    let Some(content) = content().map_err(|error| with_code(error, "Exception", codes))? else {
        return Ok(String::new());
    };
    static SCRIPT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i-u)<script[\s\S]*?>[\s\S]*?</script>").expect("valid pattern")
    });
    let content = SCRIPT.replace_all(&content, &b""[..]);
    let Ok(content) = std::str::from_utf8(&content) else {
        return Err(unsupported("an SVG file that is not UTF-8"));
    };
    let mut svg = match Document::load(php_trim(content), false) {
        Ok(document) => document.root,
        Err(XmlError::NotWellFormed) => return Ok(String::new()),
        Err(XmlError::Unsupported(what)) => return Err(unsupported(what)),
    };
    let size = |size: Option<i64>| size.filter(|size| *size > 0).map(|size| size.to_string());
    svg.set_attribute("class", &hsc(class));
    for (name, value) in [("width", size(width)), ("height", size(height))] {
        if let Some(value) = value {
            svg.set_attribute(name, &value);
        }
    }
    svg.set_attribute("aria-hidden", "true");
    Ok(svg.save(Save::default()))
}

/// `file_exists(GeneralUtility::getFileAbsFileName($file))`
pub fn file_exists(environment: &Environment, packages: &PackageManager, file: &str) -> bool {
    let file = get_file_abs_file_name(environment, packages, file);
    !file.is_empty() && environment.real_path(&file).exists()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_are_files_of_their_set() {
        let icon = |identifier: &str| Icon::of_set(SETS[0], identifier, |_| true).is_some();
        assert!(icon(&format!("{}a.svg", SETS[0])));
        for name in ["../a.svg", "nested/a.svg", "a.png", "a"] {
            assert!(!icon(&format!("{}{name}", SETS[0])), "{name}");
        }
        assert!(!icon(&format!("{}a.svg", SETS[1])));
        assert!(Icon::of_set("fileadmin/", "fileadmin/a.svg", |_| true).is_none());
    }
}
