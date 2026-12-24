//! `TYPO3\CMS\Core\Configuration\Loader\YamlFileLoader` with its placeholder processors
//! (`EnvVariableProcessor`, `ValueFromReferenceArrayProcessor`).

use std::sync::LazyLock;

use regex::Regex;
use typo3_core::path::{get_file_abs_file_name, is_absolute_path, is_allowed_abs_path};
use typo3_core::php::{basename, dirname};

use crate::value::{
    Array, Key, Value, float_to_string, replace_and_append_scalar_values_recursive,
};
use crate::{Context, Error, yaml};

pub const PROCESS_PLACEHOLDERS: u32 = 0x01;
pub const PROCESS_IMPORTS: u32 = 0x02;
pub const ALLOW_EMPTY_FILE: u32 = 0x04;
pub const RETHROW_IMPORT_EXCEPTIONS: u32 = 0x08;

pub const YAML_FILE_LOADING_EXCEPTION: &str =
    "TYPO3\\CMS\\Core\\Configuration\\Loader\\Exception\\YamlFileLoadingException";
pub const YAML_PARSE_EXCEPTION: &str =
    "TYPO3\\CMS\\Core\\Configuration\\Loader\\Exception\\YamlParseException";
pub const UNEXPECTED_VALUE_EXCEPTION: &str = "UnexpectedValueException";

/// `YamlFileLoader::PATTERN_PARTS`.
static PLACEHOLDER_PARTS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"%[^(%]+?\(['"]?([^(]*?)['"]?\)%|%([^%()]*?)%"#).expect("placeholder pattern")
});

/// `YamlFileLoader`.
pub struct YamlFileLoader<'a> {
    pub context: &'a Context,
}

impl YamlFileLoader<'_> {
    /// `load()`: `file_name` is relative to the public path, absolute or "EXT:…".
    pub fn load(&self, file_name: &str, flags: u32) -> Result<Array, Error> {
        self.load_and_parse(file_name, flags, None)
    }

    fn load_and_parse(
        &self,
        file_name: &str,
        flags: u32,
        current_file_name: Option<&str>,
    ) -> Result<Array, Error> {
        let environment = &self.context.environment;
        let sanitized = self.streamlined_file_name(file_name, current_file_name)?;
        let readable = environment.file_exists(&sanitized);
        if flags & RETHROW_IMPORT_EXCEPTIONS != 0 && !readable {
            return Err(Error::new(
                YAML_FILE_LOADING_EXCEPTION,
                1792579693,
                format!("YAML file \"{file_name}\" could not be loaded"),
            ));
        }
        let content = if readable {
            environment.read(&sanitized).unwrap_or_default()
        } else {
            String::new()
        };
        let parsed = yaml::parse(&content, false).map_err(|error| {
            Error::new(
                YAML_PARSE_EXCEPTION,
                1740817000,
                format!(
                    "YAML file \"{file_name}\" has syntax errors: {}",
                    error.message
                ),
            )
        })?;
        let mut content = match parsed {
            Value::Null if flags & ALLOW_EMPTY_FILE != 0 => Array::new(),
            Value::Array(array) => array,
            _ => {
                return Err(Error::new(
                    YAML_PARSE_EXCEPTION,
                    1497332874,
                    format!("YAML file \"{file_name}\" does not contain data."),
                ));
            }
        };
        if flags & PROCESS_IMPORTS != 0 {
            content = self.process_imports(content, flags, &sanitized)?;
        }
        if flags & PROCESS_PLACEHOLDERS != 0 {
            let reference = content.clone();
            content = self.process_placeholders(&content, &reference)?;
        }
        Ok(content)
    }

    fn streamlined_file_name(
        &self,
        file_name: &str,
        current_file_name: Option<&str>,
    ) -> Result<String, Error> {
        let environment = &self.context.environment;
        let packages = &self.context.packages;
        let streamlined =
            match current_file_name.filter(|current| !current.is_empty() && *current != "0") {
                Some(current) if !file_name.starts_with("EXT:") && !is_absolute_path(file_name) => {
                    let path = absolute_path_of_relative_referenced_file(current, file_name);
                    if !is_allowed_abs_path(environment, &path) {
                        return Err(Error::new(
                            YAML_FILE_LOADING_EXCEPTION,
                            1560319866,
                            "Referencing a file which is outside of TYPO3s main folder",
                        ));
                    }
                    path
                }
                _ => get_file_abs_file_name(environment, packages, file_name),
            };
        if streamlined.is_empty() || streamlined == "0" {
            return Err(Error::new(
                YAML_FILE_LOADING_EXCEPTION,
                1485784246,
                format!("YAML File \"{file_name}\" could not be loaded"),
            ));
        }
        Ok(streamlined)
    }

    fn process_imports(
        &self,
        mut content: Array,
        flags: u32,
        file_name: &str,
    ) -> Result<Array, Error> {
        let Some(Value::Array(imports)) = content.get("imports").cloned() else {
            return Ok(content);
        };
        let reversed: Vec<Value> = imports.values().rev().cloned().collect();
        content.insert(
            "imports",
            Value::Array(Array::list(reversed.iter().cloned())),
        );
        for import in reversed {
            let result = (|| -> Result<(), Error> {
                let Value::Array(import) = import else {
                    return Err(Error::type_error(
                        "YamlFileLoader::processPlaceholders(): Argument #1 ($content) must be of type array",
                    ));
                };
                let import = self.process_placeholders(&import, &content)?;
                let resource = import
                    .get("resource")
                    .map(Value::to_php_string)
                    .unwrap_or_default();
                if import.get("glob").is_some_and(Value::truthy) {
                    let pattern = self.streamlined_file_name(&resource, Some(file_name))?;
                    for file in glob(self.context, &pattern).into_iter().rev() {
                        let imported = self.load_and_parse(&file, flags, Some(file_name))?;
                        content = replace_and_append_scalar_values_recursive(&imported, &content);
                    }
                } else {
                    let imported = self.load_and_parse(&resource, flags, Some(file_name))?;
                    content = replace_and_append_scalar_values_recursive(&imported, &content);
                }
                Ok(())
            })();
            match result {
                Err(error)
                    if error.class == YAML_PARSE_EXCEPTION
                        || error.class == YAML_FILE_LOADING_EXCEPTION =>
                {
                    if flags & RETHROW_IMPORT_EXCEPTIONS != 0 {
                        return Err(error);
                    }
                }
                result => result?,
            }
        }
        content.remove("imports");
        Ok(content)
    }

    /// `processPlaceholders()`: keys and values containing "%…%" are replaced, depth first.
    pub(crate) fn process_placeholders(
        &self,
        content: &Array,
        reference: &Array,
    ) -> Result<Array, Error> {
        let mut result = content.clone();
        for (key, value) in content.iter() {
            let mut key = key.clone();
            if let Key::String(name) = &key
                && contains_placeholder(name)
            {
                let resolved = self.process_placeholder_line(name, reference)?;
                let resolved_key = value_to_key(&resolved)?;
                if result.isset(resolved_key.clone()) {
                    if resolved == Value::String(name.clone()) {
                        return Err(Error::new(
                            UNEXPECTED_VALUE_EXCEPTION,
                            1719672440,
                            format!(
                                "Unresolvable placeholder key \"{name}\" could not be substituted."
                            ),
                        ));
                    }
                    return Err(Error::new(
                        UNEXPECTED_VALUE_EXCEPTION,
                        1719316250,
                        format!(
                            "Placeholder key \"{name}\" can not be substituted with \"{}\" because key already exists",
                            resolved.to_php_string()
                        ),
                    ));
                }
                result.remove(key.clone());
                key = resolved_key;
                result.insert(key.clone(), value.clone());
            }
            match value {
                Value::Array(nested) => {
                    let processed = self.process_placeholders(nested, reference)?;
                    result.insert(key, Value::Array(processed));
                }
                Value::String(line) if contains_placeholder(line) => {
                    let processed = self.process_placeholder_line(line, reference)?;
                    result.insert(key, processed);
                }
                _ => {}
            }
        }
        Ok(result)
    }

    fn process_placeholder_line(&self, line: &str, reference: &Array) -> Result<Value, Error> {
        let mut line = Value::String(line.to_string());
        for (part_key, part) in placeholder_parts(line.as_str().unwrap_or_default())? {
            let result = self.process_single_placeholder(&part_key, &part, reference)?;
            if line == Value::String(part_key.clone()) {
                line = result.clone();
            } else if let Some(replacement) = numeric_or_string(&result) {
                line = Value::String(line.to_php_string().replace(&part_key, &replacement));
            } else {
                return Err(Error::new(
                    UNEXPECTED_VALUE_EXCEPTION,
                    1581502783,
                    "Placeholder can not be substituted if result is not string or numeric",
                ));
            }
            if result != Value::String(part_key.clone())
                && let Value::String(current) = &line
                && contains_placeholder(current)
            {
                line = self.process_placeholder_line(&current.clone(), reference)?;
            }
        }
        Ok(line)
    }

    fn process_single_placeholder(
        &self,
        placeholder: &str,
        value: &str,
        reference: &Array,
    ) -> Result<Value, Error> {
        let result = if placeholder.contains("%env(") {
            self.context
                .env
                .get(value)
                .map(|value| Value::String(value.clone()))
        } else if !placeholder.contains('(') {
            value_from_reference(value, reference)
                .map(|result| match result {
                    Value::Array(array) => self
                        .process_placeholders(&array, reference)
                        .map(Value::Array),
                    result => Ok(result),
                })
                .transpose()?
        } else {
            None
        };
        Ok(match result {
            Some(Value::Null) | None => Value::String(placeholder.to_string()),
            Some(result) => result,
        })
    }
}

/// The placeholders in a string.
pub(crate) fn placeholders(value: &str) -> Vec<&str> {
    PLACEHOLDER_PARTS
        .find_iter(value)
        .map(|placeholder| placeholder.as_str())
        .collect()
}

/// `EnvPlaceholderProcessor::process()` of a string it can process; other values and strings
/// stay as they are.
pub fn process_env_placeholders(context: &Context, value: &Value) -> Result<Value, Error> {
    match value {
        Value::String(line) if line.contains("%env(") => {
            YamlFileLoader { context }.process_placeholder_line(line, &Array::new())
        }
        value => Ok(value.clone()),
    }
}

/// `containsPlaceholder()`.
fn contains_placeholder(value: &str) -> bool {
    value.matches('%').count() >= 2
}

/// `getParts()`: placeholders paired with their names. Names are paired by position after
/// dropping empty ones, which is how upstream pairs them, mixed placeholder kinds included.
fn placeholder_parts(line: &str) -> Result<Vec<(String, String)>, Error> {
    let mut matches = Vec::new();
    let mut first_groups = Vec::new();
    let mut second_groups = Vec::new();
    for captures in PLACEHOLDER_PARTS.captures_iter(line) {
        matches.push(captures[0].to_string());
        first_groups.push(captures.get(1).map(|m| m.as_str().to_string()));
        second_groups.push(captures.get(2).map(|m| m.as_str().to_string()));
    }
    let names: Vec<String> = first_groups
        .into_iter()
        .chain(second_groups)
        .flatten()
        .filter(|name| !name.is_empty() && name != "0")
        .collect();
    if names.len() != matches.len() {
        return Err(Error::new(
            "ValueError",
            0,
            "array_combine(): Argument #1 ($keys) and argument #2 ($values) must have the same number of elements",
        ));
    }
    let mut parts: Vec<(String, String)> = Vec::new();
    for (key, name) in matches.into_iter().zip(names) {
        match parts.iter_mut().find(|(existing, _)| *existing == key) {
            Some(part) => part.1 = name,
            None => parts.push((key, name)),
        }
    }
    Ok(parts)
}

/// `ValueFromReferenceArrayProcessor::process()`; `None` where it throws.
fn value_from_reference(path: &str, reference: &Array) -> Option<Value> {
    let mut current = Value::Array(reference.clone());
    for part in path.split('.') {
        current = match &current {
            Value::Array(array) => array.get(part).filter(|value| !value.is_null())?.clone(),
            Value::String(string) => {
                let offset: i64 = part
                    .parse()
                    .ok()
                    .filter(|_| typo3_core::php::is_int_key(part))?;
                let offset = if offset < 0 {
                    string.len() as i64 + offset
                } else {
                    offset
                };
                let byte = *string.as_bytes().get(usize::try_from(offset).ok()?)?;
                Value::String(String::from_utf8_lossy(&[byte]).into_owned())
            }
            _ => return None,
        };
    }
    Some(current)
}

/// `is_string($result) || is_numeric($result)` and the string `str_replace()` uses.
fn numeric_or_string(value: &Value) -> Option<String> {
    match value {
        Value::String(string) => Some(string.clone()),
        Value::Int(int) => Some(int.to_string()),
        Value::Float(float) => Some(float_to_string(*float)),
        _ => None,
    }
}

/// The array key PHP derives from a value.
fn value_to_key(value: &Value) -> Result<Key, Error> {
    Ok(match value {
        Value::String(string) => Key::from(string.as_str()),
        Value::Int(int) => Key::Int(*int),
        Value::Bool(bool) => Key::Int(i64::from(*bool)),
        Value::Null => Key::String(String::new()),
        Value::Float(float) => Key::Int(crate::value::float_to_int(*float)),
        Value::Array(_) | Value::Object(_) => {
            return Err(Error::type_error("Illegal offset type in isset or empty"));
        }
    })
}

/// `PathUtility::getAbsolutePathOfRelativeReferencedFileOrPath()`.
pub fn absolute_path_of_relative_referenced_file(base: &str, include: &str) -> String {
    let file_name = basename(include);
    let base_path = if base.ends_with('/') {
        base.to_string()
    } else {
        dirname(base)
    };
    let directory = canonical_path(&format!("{base_path}/{}", dirname(include)));
    format!(
        "{}/{file_name}",
        if directory == "/" { "" } else { &directory }
    )
}

/// `PathUtility::getCanonicalPath()` for non-Windows paths.
pub fn canonical_path(path: &str) -> String {
    let path = typo3_core::php::trim(&path.replace('\\', "/")).to_string();
    let (protocol, path) = match path.split_once("://") {
        Some((protocol, rest)) => (format!("{protocol}://"), rest.to_string()),
        None => (String::new(), path),
    };
    let (prefix, path) = if is_absolute_path(&path) {
        ("/", path.trim_start_matches('/').to_string())
    } else {
        ("", path)
    };
    let mut parts: Vec<&str> = path.split('/').collect();
    let part = |parts: &[&str], index: isize| -> &'static str {
        match usize::try_from(index)
            .ok()
            .and_then(|index| parts.get(index))
        {
            Some(&"") | None => "",
            Some(&".") => ".",
            Some(&"..") => "..",
            Some(_) => "x",
        }
    };
    let mut index: isize = 0;
    while index < parts.len() as isize {
        if part(&parts, index).is_empty() && (index as usize) < parts.len() {
            parts.remove(index as usize);
            index -= 1;
        }
        if part(&parts, index) == "." {
            parts.remove(index as usize);
            index -= 1;
        }
        if part(&parts, index) == ".." {
            if index >= 1 {
                parts.drain(index as usize - 1..=index as usize);
                index -= 2;
            } else if !prefix.is_empty() {
                parts.remove(index as usize);
                index -= 1;
            }
        }
        index += 1;
    }
    format!("{protocol}{prefix}{}", parts.join("/"))
}

/// `glob()` without flags: sorted matches, wildcards do not match a leading dot.
fn glob(context: &Context, pattern: &str) -> Vec<String> {
    let environment = &context.environment;
    let segments: Vec<&str> = pattern.split('/').collect();
    let mut candidates = vec![String::new()];
    for (index, segment) in segments.iter().enumerate() {
        if index == 0 && segment.is_empty() {
            continue;
        }
        let last = index + 1 == segments.len();
        let mut next = Vec::new();
        for base in &candidates {
            if segment.contains(['*', '?', '[']) {
                let directory = if base.is_empty() {
                    "/".to_string()
                } else {
                    base.clone()
                };
                for entry in environment.scandir(&directory) {
                    if entry.starts_with('.') && !segment.starts_with('.') {
                        continue;
                    }
                    let path = format!("{base}/{entry}");
                    if fnmatch(segment, &entry) && (last || environment.is_dir(&path)) {
                        next.push(path);
                    }
                }
            } else {
                let path = format!("{base}/{segment}");
                if !last || environment.file_exists(&path) {
                    next.push(path);
                }
            }
        }
        candidates = next;
    }
    candidates.sort();
    candidates
}

/// Shell wildcard matching of one path segment.
fn fnmatch(pattern: &str, name: &str) -> bool {
    fn matches(pattern: &[char], name: &[char]) -> bool {
        match pattern.first() {
            None => name.is_empty(),
            Some('*') => (0..=name.len()).any(|skip| matches(&pattern[1..], &name[skip..])),
            Some('?') => !name.is_empty() && matches(&pattern[1..], &name[1..]),
            Some('[') => {
                let Some(close) = pattern
                    .iter()
                    .skip(2)
                    .position(|c| *c == ']')
                    .map(|p| p + 2)
                else {
                    return name.first() == Some(&'[') && matches(&pattern[1..], &name[1..]);
                };
                let Some(c) = name.first() else {
                    return false;
                };
                let class = &pattern[1..close];
                let (negate, class) = match class.first() {
                    Some('!' | '^') => (true, &class[1..]),
                    _ => (false, class),
                };
                let mut found = false;
                let mut i = 0;
                while i < class.len() {
                    if i + 2 < class.len() && class[i + 1] == '-' {
                        found |= class[i] <= *c && *c <= class[i + 2];
                        i += 3;
                    } else {
                        found |= class[i] == *c;
                        i += 1;
                    }
                }
                found != negate && matches(&pattern[close + 1..], &name[1..])
            }
            Some('\\') if pattern.len() > 1 => {
                name.first() == Some(&pattern[1]) && matches(&pattern[2..], &name[1..])
            }
            Some(c) => name.first() == Some(c) && matches(&pattern[1..], &name[1..]),
        }
    }
    let pattern: Vec<char> = pattern.chars().collect();
    let name: Vec<char> = name.chars().collect();
    matches(&pattern, &name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_paths_resolve_dots() {
        assert_eq!(canonical_path("/a/b/../c/./d//e"), "/a/c/d/e");
        assert_eq!(canonical_path("/../a"), "/a");
        assert_eq!(canonical_path("a/../../b"), "../b");
        assert_eq!(
            absolute_path_of_relative_referenced_file("/a/b/file.yaml", "../c/x.yaml"),
            "/a/c/x.yaml"
        );
        assert_eq!(
            absolute_path_of_relative_referenced_file("/a/b/", "x.yaml"),
            "/a/b/x.yaml"
        );
    }

    #[test]
    fn placeholder_names_pair_by_position() {
        let parts = placeholder_parts("%foo% %env(BAR)%").unwrap();
        assert_eq!(
            parts,
            [
                ("%foo%".into(), "BAR".into()),
                ("%env(BAR)%".into(), "foo".into())
            ]
        );
        assert!(placeholder_parts("%env()%").is_err());
    }

    #[test]
    fn wildcards_match_segments() {
        assert!(fnmatch("*.yaml", "a.yaml"));
        assert!(!fnmatch("*.yaml", "a.yml"));
        assert!(fnmatch("[a-c]?.yaml", "bx.yaml"));
        assert!(!fnmatch("[!a-c]?.yaml", "bx.yaml"));
    }
}
