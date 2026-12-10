//! `TemplatePaths`: template, partial and layout resolution in root paths with formats.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;

use typo3_php::string;

use crate::error::{
    Exception, INVALID_LAYOUT_EXCEPTION, INVALID_PARTIAL_EXCEPTION,
    INVALID_TEMPLATE_RESOURCE_EXCEPTION, Result,
};

const FLUID_EXTENSION: &str = "fluid";
const STREAM_WRAPPERS: [&str; 10] = [
    "https",
    "ftps",
    "compress.zlib",
    "php",
    "file",
    "glob",
    "data",
    "http",
    "ftp",
    "phar",
];

/// `hash('xxh3', $data)`.
pub fn xxh3(data: &[u8]) -> String {
    format!("{:016x}", xxhash_rust::xxh3::xxh3_64(data))
}

/// `TemplatePaths`, with the resolution caches of the PHP object.
#[derive(Default)]
pub struct TemplatePaths {
    template_root_paths: RefCell<Vec<String>>,
    layout_root_paths: RefCell<Vec<String>>,
    partial_root_paths: RefCell<Vec<String>>,
    template_path_and_filename: RefCell<Option<String>>,
    layout_path_and_filename: RefCell<Option<String>>,
    template_source: RefCell<Option<Vec<u8>>>,
    format: RefCell<Option<String>>,
    resolved_files: RefCell<HashMap<&'static str, HashMap<String, String>>>,
    resolved_identifiers: RefCell<HashMap<String, String>>,
}

fn invalid_resource(
    class: &'static str,
    message: String,
    code: i64,
    paths: Vec<String>,
) -> Exception {
    Exception::new(class, message, code).with_evaluated_template_paths(paths)
}

/// `parse_url($path, PHP_URL_SCHEME)` as far as path sanitizing needs it.
fn url_scheme(path: &str) -> Option<&str> {
    let (scheme, rest) = path.split_once(':')?;
    let valid = !scheme.is_empty()
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    let port = !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit());
    (valid && !port).then_some(scheme)
}

/// `basename()`.
fn basename(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    trimmed.rsplit('/').next().unwrap_or(trimmed)
}

fn not_found_message(paths: &[String]) -> String {
    if paths.is_empty() {
        "No paths configured.".to_owned()
    } else {
        format!(
            "The following file paths were evaluated: \"{}\"",
            paths.join("\", \"")
        )
    }
}

impl TemplatePaths {
    pub fn new() -> Self {
        Self::default()
    }

    /// `sanitizePath()`: absolute, `/`-separated, directories with a trailing slash.
    pub fn sanitize_path(path: &str) -> String {
        if let Some(scheme) = url_scheme(path)
            && STREAM_WRAPPERS.contains(&scheme)
        {
            return path.to_owned();
        }
        if path.is_empty() || path == "0" {
            return path.to_owned();
        }
        let path = path.replace('\\', "/");
        let path = String::from_utf8_lossy(&string::replace_all(path.as_bytes(), b"//", b"/"))
            .into_owned();
        let path = if !path.starts_with('/') && path.as_bytes().get(1) != Some(&b':') {
            match std::fs::canonicalize(&path) {
                Ok(real) => Self::sanitize_path(&real.to_string_lossy()),
                Err(_) => String::new(),
            }
        } else {
            path
        };
        if !path.is_empty() && Path::new(&path).is_dir() {
            return format!("{}/", path.trim_end_matches('/'));
        }
        path
    }

    pub fn set_template_path_and_filename(&self, path: &str) {
        *self.template_path_and_filename.borrow_mut() = Some(Self::sanitize_path(path));
    }

    pub fn set_layout_path_and_filename(&self, path: &str) {
        *self.layout_path_and_filename.borrow_mut() = Some(Self::sanitize_path(path));
    }

    pub fn template_root_paths(&self) -> Vec<String> {
        self.template_root_paths.borrow().clone()
    }

    pub fn set_template_root_paths(&self, paths: &[&str]) {
        *self.template_root_paths.borrow_mut() =
            paths.iter().map(|p| Self::sanitize_path(p)).collect();
        self.clear("templates");
    }

    pub fn layout_root_paths(&self) -> Vec<String> {
        self.layout_root_paths.borrow().clone()
    }

    pub fn set_layout_root_paths(&self, paths: &[&str]) {
        *self.layout_root_paths.borrow_mut() =
            paths.iter().map(|p| Self::sanitize_path(p)).collect();
        self.clear("layouts");
    }

    pub fn partial_root_paths(&self) -> Vec<String> {
        self.partial_root_paths.borrow().clone()
    }

    pub fn set_partial_root_paths(&self, paths: &[&str]) {
        *self.partial_root_paths.borrow_mut() =
            paths.iter().map(|p| Self::sanitize_path(p)).collect();
        self.clear("partials");
    }

    fn clear(&self, kind: &'static str) {
        self.resolved_files.borrow_mut().remove(kind);
        if kind == "partials" {
            self.resolved_identifiers.borrow_mut().clear();
        }
    }

    pub fn format(&self) -> String {
        self.format
            .borrow()
            .clone()
            .unwrap_or_else(|| "html".to_owned())
    }

    pub fn set_format(&self, format: &str) {
        *self.format.borrow_mut() = Some(format.to_owned());
    }

    /// `setTemplateSource()`: renders this source instead of a template file.
    pub fn set_template_source(&self, source: impl Into<Vec<u8>>) {
        *self.template_source.borrow_mut() = Some(source.into());
    }

    fn cached(&self, kind: &'static str, key: &str) -> Option<String> {
        self.resolved_files.borrow().get(kind)?.get(key).cloned()
    }

    fn cache(&self, kind: &'static str, key: String, path: String) -> String {
        self.resolved_files
            .borrow_mut()
            .entry(kind)
            .or_default()
            .insert(key, path.clone());
        path
    }

    /// `resolveTemplateFileForControllerAndActionAndFormat()`.
    pub fn resolve_template_file_for_controller_and_action_and_format(
        &self,
        controller: &str,
        action: &str,
        format: Option<&str>,
        throw_on_error: bool,
    ) -> Result<Option<String>> {
        if let Some(path) = self.template_path_and_filename.borrow().clone() {
            if throw_on_error && path != "php://stdin" && !Path::new(&path).exists() {
                return Err(invalid_resource(
                    INVALID_TEMPLATE_RESOURCE_EXCEPTION,
                    format!("The specified template file \"{path}\" does not exist."),
                    1772556162,
                    vec![path.clone()],
                ));
            }
            return Ok(Some(path));
        }
        let format = match format {
            Some(f) if !f.is_empty() && f != "0" => f.to_owned(),
            _ => self.format(),
        };
        let controller = controller.replace('\\', "/").trim_matches('/').to_owned();
        let cache_key = format!("{controller}/{action}.{format}");
        if let Some(path) = self.cached("templates", &cache_key) {
            return Ok(Some(path));
        }
        let mut evaluated = Vec::new();
        if !controller.is_empty() {
            let paths: Vec<String> = self
                .template_root_paths()
                .iter()
                .map(|p| format!("{p}{controller}/"))
                .collect();
            match resolve_file_in_paths(&paths, action, &format) {
                Ok(path) => return Ok(Some(self.cache("templates", cache_key, path))),
                Err(error) => evaluated = error.evaluated_template_paths().to_vec(),
            }
        }
        match resolve_file_in_paths(&self.template_root_paths(), action, &format) {
            Ok(path) => return Ok(Some(self.cache("templates", cache_key, path))),
            Err(error) => evaluated.extend(error.evaluated_template_paths().iter().cloned()),
        }
        if throw_on_error {
            return Err(invalid_resource(
                INVALID_TEMPLATE_RESOURCE_EXCEPTION,
                format!(
                    "Tried resolving a template file for controller action \"{controller}->{action}\" in format \".{format}\", but none of the paths contained a suitable candidate. {}",
                    not_found_message(&evaluated)
                ),
                1257246929,
                evaluated,
            ));
        }
        Ok(None)
    }

    /// `getTemplateIdentifier()`.
    pub fn template_identifier(
        &self,
        controller: Option<&str>,
        action: Option<&str>,
    ) -> Result<String> {
        let controller = controller.unwrap_or_default();
        let action = action.unwrap_or_default();
        if let Some(source) = &*self.template_source.borrow() {
            return Ok(format!(
                "source_{}_{controller}_{action}_{}",
                xxh3(source),
                self.format()
            ));
        }
        let path = self.resolve_template_file_for_controller_and_action_and_format(
            controller, action, None, false,
        )?;
        Ok(create_identifier_for_file(path.as_deref()))
    }

    /// `getTemplateSource()`.
    pub fn template_source(
        &self,
        controller: Option<&str>,
        action: Option<&str>,
    ) -> Result<Vec<u8>> {
        if let Some(source) = &*self.template_source.borrow() {
            return Ok(source.clone());
        }
        let path = self
            .resolve_template_file_for_controller_and_action_and_format(
                controller.unwrap_or_default(),
                action.unwrap_or_default(),
                None,
                true,
            )?
            .unwrap_or_default();
        read_file(&path)
    }

    /// `getLayoutPathAndFilename()`.
    pub fn layout_path_and_filename(&self, name: &str) -> Result<String> {
        if let Some(path) = self.layout_path_and_filename.borrow().clone() {
            return Ok(path);
        }
        let format = self.format();
        let key = format!("{name}.{format}");
        if let Some(path) = self.cached("layouts", &key) {
            return Ok(path);
        }
        match resolve_file_in_paths(&self.layout_root_paths(), name, &format) {
            Ok(path) => Ok(self.cache("layouts", key, path)),
            Err(error) => Err(invalid_resource(
                INVALID_LAYOUT_EXCEPTION,
                format!(
                    "Tried resolving a template file for layout \"{name}\" in format \".{format}\", but none of the paths contained a suitable candidate. {}",
                    not_found_message(error.evaluated_template_paths())
                ),
                1772564027,
                error.evaluated_template_paths().to_vec(),
            )),
        }
    }

    pub fn layout_identifier(&self, name: &str) -> Result<String> {
        let path = self.layout_path_and_filename(name)?;
        Ok(create_identifier_for_file(Some(&path)))
    }

    pub fn layout_source(&self, name: &str) -> Result<Vec<u8>> {
        read_file(&self.layout_path_and_filename(name)?)
    }

    /// `getPartialPathAndFilename()`.
    pub fn partial_path_and_filename(&self, name: &str) -> Result<String> {
        let format = self.format();
        let key = format!("{name}.{format}");
        if let Some(path) = self.cached("partials", &key) {
            return Ok(path);
        }
        match resolve_file_in_paths(&self.partial_root_paths(), name, &format) {
            Ok(path) => Ok(self.cache("partials", key, path)),
            Err(error) => Err(invalid_resource(
                INVALID_PARTIAL_EXCEPTION,
                format!(
                    "Tried resolving a template file for partial \"{name}\" in format \".{format}\", but none of the paths contained a suitable candidate. {}",
                    not_found_message(error.evaluated_template_paths())
                ),
                1772564387,
                error.evaluated_template_paths().to_vec(),
            )),
        }
    }

    pub fn partial_identifier(&self, name: &str) -> Result<String> {
        let key = format!("{name}.{}", self.format());
        if let Some(identifier) = self.resolved_identifiers.borrow().get(&key) {
            return Ok(identifier.clone());
        }
        let path = self.partial_path_and_filename(name)?;
        let identifier = create_identifier_for_file(Some(&path));
        self.resolved_identifiers
            .borrow_mut()
            .insert(key, identifier.clone());
        Ok(identifier)
    }

    pub fn partial_source(&self, name: &str) -> Result<Vec<u8>> {
        read_file(&self.partial_path_and_filename(name)?)
    }
}

fn read_file(path: &str) -> Result<Vec<u8>> {
    std::fs::read(path).map_err(|error| {
        Exception::new(
            "TypeError",
            format!("file_get_contents({path}): Failed to open stream: {error}"),
            0,
        )
    })
}

/// `resolveFileInPaths()`: the last root path wins; `.fluid.<format>`, `.<format>` and
/// extensionless names, each also with an uppercase first letter.
fn resolve_file_in_paths(paths: &[String], name: &str, format: &str) -> Result<String> {
    let mut candidates = Vec::new();
    for path in paths.iter().rev() {
        candidates.push(format!("{path}{name}.{FLUID_EXTENSION}.{format}"));
        candidates.push(format!("{path}{name}.{format}"));
        candidates.push(format!("{path}{name}"));
        let upper = String::from_utf8_lossy(&string::ucfirst(name.as_bytes())).into_owned();
        if upper != name {
            candidates.push(format!("{path}{upper}.{FLUID_EXTENSION}.{format}"));
            candidates.push(format!("{path}{upper}.{format}"));
            candidates.push(format!("{path}{upper}"));
        }
    }
    for candidate in &candidates {
        if Path::new(candidate).is_file() {
            return Ok(candidate.clone());
        }
    }
    Err(invalid_resource(
        INVALID_TEMPLATE_RESOURCE_EXCEPTION,
        format!(
            "The Fluid template file \"{name}\" could not be loaded. Tried paths: \"{}\"",
            candidates.join("\", \"")
        ),
        1225709595,
        candidates,
    ))
}

/// `createIdentifierForFile()`.
fn create_identifier_for_file(path: Option<&str>) -> String {
    let mut modified = 0u64;
    let mut prefix = String::new();
    if let Some(path) = path
        && path != "php://stdin"
        && let Ok(metadata) = std::fs::metadata(path)
    {
        modified = metadata
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        prefix = basename(path).replace('.', "_");
    }
    let data = format!("{}|{modified}", path.unwrap_or_default());
    format!("template_{prefix}_{}", xxh3(data.as_bytes()))
}
