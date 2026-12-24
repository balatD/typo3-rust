//! `SiteWriter`: what it writes to the `config.yaml` and `settings.yaml` of a site, with
//! `YamlPlaceholderGuard`. The caller writes the files.

use typo3_core::php::compare_regular;

use crate::site::SiteConfiguration;
use crate::value::{Array, Key, Value, identical, merge_recursive_with_overrule};
use crate::yaml_loader::{PROCESS_IMPORTS, placeholders};
use crate::{Error, yaml_dump};

pub const SITE_CONFIGURATION_WRITE_EXCEPTION: &str =
    "TYPO3\\CMS\\Core\\Configuration\\Exception\\SiteConfigurationWriteException";
const UNSET: &str = "__UNSET";

impl SiteConfiguration<'_> {
    /// The content `write()` gives the `config.yaml` of a site: only what the configuration
    /// changes is changed in an existing file. `protect` refuses new placeholders.
    pub fn config_file_content(
        &self,
        identifier: &str,
        configuration: &Array,
        protect: bool,
    ) -> Result<String, Error> {
        let environment = &self.context.environment;
        let folder = format!("{}/{identifier}", self.context.sites_path);
        let file = format!("{folder}/config.yaml");
        let mut new = configuration.clone();
        if !environment.file_exists(&folder) {
            if protect {
                protect_placeholders(&Array::new(), &new, &mut Vec::new())?;
            }
        } else if environment.file_exists(&file) {
            new = self.loader().load(&file, 0)?;
            let processed = self.loader().load(&file, PROCESS_IMPORTS)?;
            let modified = replace_recursive(
                &find_removed(&processed, configuration),
                &find_modified(&processed, configuration),
            );
            if protect {
                protect_placeholders(&new, &modified, &mut Vec::new())?;
            }
            merge_recursive_with_overrule(&mut new, &modified);
        }
        Ok(yaml_dump::dump(&Value::Array(sorted(new)), false))
    }
}

/// The content `writeSettings()` gives the `settings.yaml` of a site.
pub fn settings_file_content(settings: &Array) -> String {
    if settings.is_empty() {
        "# No site specific settings defined".to_string()
    } else {
        yaml_dump::dump(&Value::Array(settings.clone()), true)
    }
}

/// `sortConfiguration()`: by key, the imports last.
fn sorted(mut configuration: Array) -> Array {
    let imports = configuration
        .get("imports")
        .is_some_and(|imports| !imports.is_null())
        .then(|| configuration.remove("imports"))
        .flatten();
    let mut entries: Vec<(Key, Value)> = configuration.into_iter().collect();
    entries.sort_by(|(a, _), (b, _)| compare_regular(&a.to_php_string(), &b.to_php_string()));
    entries.extend(imports.map(|imports| (Key::from("imports"), imports)));
    entries.into_iter().collect()
}

fn find_modified(current: &Array, new: &Array) -> Array {
    let mut differences = Array::new();
    for (key, value) in new.iter() {
        let existing = current.get(key.clone()).filter(|value| !value.is_null());
        if existing.is_some_and(|existing| identical(existing, value)) {
            continue;
        }
        let difference = match (existing, value) {
            (Some(_), Value::Null) => Value::from(UNSET),
            (Some(Value::Array(existing)), Value::Array(value)) => {
                Value::Array(find_modified(existing, value))
            }
            _ => value.clone(),
        };
        differences.insert(key.clone(), difference);
    }
    differences
}

fn find_removed(current: &Array, new: &Array) -> Array {
    let mut removed = Array::new();
    for (key, value) in current.iter() {
        match new.get(key.clone()).filter(|value| !value.is_null()) {
            None => removed.insert(key.clone(), Value::from(UNSET)),
            Some(Value::Array(new)) => {
                if let Value::Array(value) = value {
                    let nested = find_removed(value, new);
                    if !nested.is_empty() {
                        removed.insert(key.clone(), Value::Array(nested));
                    }
                }
            }
            Some(_) => {}
        }
    }
    removed
}

/// `array_replace_recursive()`.
fn replace_recursive(base: &Array, replacement: &Array) -> Array {
    let mut result = base.clone();
    for (key, value) in replacement.iter() {
        let merged = match (result.get(key.clone()), value) {
            (Some(Value::Array(existing)), Value::Array(value)) => {
                Value::Array(replace_recursive(existing, value))
            }
            _ => value.clone(),
        };
        result.insert(key.clone(), merged);
    }
    result
}

/// `YamlPlaceholderGuard::protectPlaceholders()`: placeholders may stay, but not be added.
fn protect_placeholders(
    current: &Array,
    modified: &Array,
    steps: &mut Vec<String>,
) -> Result<(), Error> {
    for (key, value) in modified.iter() {
        let existing = current.get(key.clone()).filter(|value| !value.is_null());
        steps.push(key.to_php_string());
        match value {
            Value::Array(value) => {
                let empty = Array::new();
                let existing = match existing {
                    None => &empty,
                    Some(Value::Array(existing)) => existing,
                    Some(existing) => {
                        return Err(Error::type_error(format!(
                            "TYPO3\\CMS\\Core\\Configuration\\Loader\\YamlPlaceholderGuard::protectPlaceholders(): Argument #1 ($current) must be of type array, {} given",
                            existing.gettype()
                        )));
                    }
                };
                protect_placeholders(existing, value, steps)?;
            }
            Value::String(value) => {
                let existing = placeholders(existing.and_then(Value::as_str).unwrap_or_default());
                let added: Vec<&str> = placeholders(value)
                    .into_iter()
                    .filter(|placeholder| !existing.contains(placeholder))
                    .collect();
                if !added.is_empty() {
                    return Err(Error::new(
                        SITE_CONFIGURATION_WRITE_EXCEPTION,
                        1670361271,
                        format!(
                            "Introducing placeholder{} {} for {} is not allowed",
                            if added.len() == 1 { "" } else { "s" },
                            added.join(", "),
                            steps.join(".")
                        ),
                    ));
                }
            }
            _ => {}
        }
        steps.pop();
    }
    Ok(())
}
