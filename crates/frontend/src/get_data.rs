//! `getData()` ("getText"), `getGlobal()` and the root line helpers.

use typo3_core::php::{trim, trim_explode, trim_explode_limit};

use crate::bridge::php_string;
use crate::fluid::{from_php_array, from_php_value};
use crate::php;
use crate::renderer::ContentObjectRenderer;
use crate::{Array, Error, Value};

impl<'r> ContentObjectRenderer<'r> {
    /// `getData()`. `field_array` defaults to the page record, as upstream.
    pub fn get_data(&mut self, string: &str, field_array: Option<&Array>) -> Result<Value, Error> {
        let page_record;
        let field_array = match field_array {
            Some(fields) => fields,
            None => {
                page_record = self.request.page.page_record.clone();
                &page_record
            }
        };
        let mut result = Value::from("");
        for section in string.split("//") {
            if result.truthy() {
                break;
            }
            let (kind, key) = match section.split_once(':') {
                Some((kind, key)) => (php::strtolower(trim(kind)), trim(key).to_string()),
                None => (php::strtolower(trim(section)), String::new()),
            };
            let without_parameters = [
                "level",
                "date",
                "current",
                "pagelayout",
                "applicationcontext",
            ];
            if key.is_empty() && !without_parameters.contains(&kind.as_str()) {
                continue;
            }
            result = self.get_data_section(&kind, key, field_array, result)?;
        }
        Ok(result)
    }

    /// One section of `getData()`; types that find nothing keep the previous (falsy) result.
    fn get_data_section(
        &mut self,
        kind: &str,
        key: String,
        field_array: &Array,
        previous: Value,
    ) -> Result<Value, Error> {
        let mut result = previous;
        match kind {
            "gp" => {
                let mut parameters = self.request.query_params.clone();
                replace_recursive(&mut parameters, &self.request.parsed_body);
                result = get_global(&key, &parameters);
            }
            "request" => result = self.request_data(&key)?,
            "tsfe" => {
                let mut parts: Vec<String> = trim_explode("|", &key, false)
                    .into_iter()
                    .map(str::to_string)
                    .collect();
                let page = &self.request.page;
                match parts.first().map(String::as_str) {
                    Some("fe_user") => {
                        parts.remove(0);
                        result = self.frontend_user_value(&parts)?;
                    }
                    Some("linkVars") => result = Value::String(self.link_vars()),
                    Some("id") => result = Value::Int(page.id),
                    Some("contentPid") => result = Value::Int(page.content_from_pid),
                    Some("rootLine") => {
                        parts.remove(0);
                        result = recursive_value(&parts, Value::Array(page.root_line.clone()));
                    }
                    Some("page") => {
                        parts.remove(0);
                        result = recursive_value(&parts, Value::Array(page.page_record.clone()));
                    }
                    Some("config") if parts.get(1).map(String::as_str) == Some("rootLine") => {
                        parts.drain(0..2);
                        result =
                            recursive_value(&parts, Value::Array(page.local_root_line.clone()));
                    }
                    _ => {}
                }
            }
            "getenv" => {
                result = match self.request.env.get(&key) {
                    Some(value) => Value::String(value.clone()),
                    None => Value::Bool(false),
                }
            }
            "getindpenv" => {
                let p = &self.request.normalized_params;
                result = match key.as_str() {
                    "HTTP_HOST" => p.http_host.clone().into(),
                    "TYPO3_HOST_ONLY" => p.request_host_only.clone().into(),
                    "TYPO3_PORT" => Value::Int(p.request_port),
                    "PATH_INFO" => p.path_info.clone().into(),
                    "QUERY_STRING" => p.query_string.clone().into(),
                    "REQUEST_URI" => p.request_uri.clone().into(),
                    "HTTP_REFERER" => p.http_referer.clone().into(),
                    "TYPO3_REQUEST_HOST" => p.request_host.clone().into(),
                    "TYPO3_REQUEST_URL" => p.request_url.clone().into(),
                    "TYPO3_REQUEST_SCRIPT" => p.request_script.clone().into(),
                    "TYPO3_REQUEST_DIR" => p.request_dir.clone().into(),
                    "TYPO3_SITE_URL" => p.site_url.clone().into(),
                    "TYPO3_SITE_SCRIPT" => p.site_script.clone().into(),
                    "TYPO3_SSL" => Value::Bool(p.is_https),
                    "TYPO3_REV_PROXY" => Value::Bool(p.is_behind_reverse_proxy),
                    "SCRIPT_NAME" => p.script_name.clone().into(),
                    "TYPO3_DOCUMENT_ROOT" => p.document_root.clone().into(),
                    "SCRIPT_FILENAME" => p.script_filename.clone().into(),
                    "REMOTE_ADDR" => p.remote_address.clone().into(),
                    "REMOTE_HOST" => p.remote_host.clone().into(),
                    "HTTP_USER_AGENT" => p.http_user_agent.clone().into(),
                    "HTTP_ACCEPT_LANGUAGE" => p.http_accept_language.clone().into(),
                    _ => Value::Null,
                }
            }
            "field" => result = get_global(&key, field_array),
            "file" => result = self.file_data_key(&key)?,
            "asset" | "path" => {
                result = self
                    .resource_uri(&key, kind == "asset")?
                    .map_or(Value::Null, Value::String);
            }
            "parameters" => result = self.parameters.get(&key).cloned().unwrap_or(Value::Null),
            "register" => {
                result = if key == "SYS_LASTCHANGED" {
                    Value::Int(self.request.page_parts.last_changed)
                } else {
                    self.request
                        .register_stack
                        .current()
                        .get(&key)
                        .cloned()
                        .unwrap_or(Value::Null)
                }
            }
            "global" => result = get_global(&key, &self.request.globals),
            "level" => result = Value::Int(self.request.page.local_root_line.len() as i64 - 1),
            "leveltitle" | "levelmedia" => {
                let parts = trim_explode(",", &key, false);
                let pointer = php::string_to_int(parts.first().copied().unwrap_or("0"));
                let slide = parts.get(1).copied().unwrap_or("");
                let index = get_key(pointer, self.request.page.local_root_line.len());
                let field = if kind == "leveltitle" {
                    "title"
                } else {
                    "media"
                };
                result = root_line_value(
                    &self.request.page.local_root_line,
                    index,
                    field,
                    php::strtolower(slide) == "slide",
                )?;
            }
            "leveluid" => {
                let index = get_key(
                    php::string_to_int(&key),
                    self.request.page.local_root_line.len(),
                );
                result = root_line_value(&self.request.page.local_root_line, index, "uid", false)?;
            }
            "levelfield" => {
                let parts = trim_explode(",", &key, false);
                let index = get_key(
                    php::string_to_int(parts.first().copied().unwrap_or("0")),
                    self.request.page.local_root_line.len(),
                );
                let field = parts.get(1).copied().unwrap_or("");
                let slide = parts.get(2).copied().unwrap_or("");
                result = root_line_value(
                    &self.request.page.local_root_line,
                    index,
                    field,
                    php::strtolower(slide) == "slide",
                )?;
            }
            "fullrootline" => {
                let parts = trim_explode(",", &key, false);
                let pointer = php::string_to_int(parts.first().copied().unwrap_or("0"));
                let field = parts.get(1).copied().unwrap_or("");
                let slide = parts.get(2).copied().unwrap_or("");
                let page = &self.request.page;
                let full_key =
                    pointer - page.local_root_line.len() as i64 + page.root_line.len() as i64;
                if full_key >= 0 {
                    result = root_line_value(
                        &page.root_line,
                        full_key,
                        field,
                        php::strtolower(slide).contains("slide"),
                    )?;
                }
            }
            "date" => {
                let format = if Value::from(key.as_str()).truthy() {
                    key
                } else {
                    "d/m Y".to_string()
                };
                result = Value::String(php::date::date(&format, self.request.exec_time, true));
            }
            "page" => result = coalesce(self.request.page.page_record.get(&key)),
            "pagelayout" => result = Value::String(self.page_layout()),
            "current" => result = self.current_val(),
            "db" => {
                let parts = trim_explode(":", &key, true);
                if parts.len() >= 2 {
                    let services = self.services()?;
                    let record = services
                        .page_repository()
                        .get_raw_record(parts[0], php::string_to_int(parts[1]), &["*"])
                        .map_err(crate::services::page_error)?;
                    if let (Some(record), Some(field)) = (record, parts.get(2)) {
                        result = record
                            .get(*field)
                            .map_or(Value::from(""), crate::bridge::field_to_value);
                    }
                }
            }
            "lll" => {
                let Some(labels) = self.request.labels.clone() else {
                    return Err(Error::unsupported("getData LLL: without a label resolver"));
                };
                let language = self.site_language()?.clone();
                result = labels(&format!("LLL:{key}"), Some(&language))?;
            }
            "cobj" => {
                if key == "parentRecordNumber" {
                    result = Value::Int(self.parent_record_number);
                }
            }
            "debug" => {
                let page = &self.request.page;
                let dumped = match key.as_str() {
                    "rootLine" => Value::Array(page.local_root_line.clone()),
                    "fullRootLine" => Value::Array(page.root_line.clone()),
                    "data" => Value::Array(self.data.clone()),
                    "page" => Value::Array(page.page_record.clone()),
                    "register" => {
                        return Err(Error::unsupported("getData debug:register (object dump)"));
                    }
                    _ => return Ok(result),
                };
                let stylesheet = !self.request.debugger_stylesheet_echoed;
                result = Value::String(crate::debug::view_array(
                    &dumped,
                    &self.request.nonce,
                    stylesheet,
                ));
                self.request.debugger_stylesheet_echoed = true;
            }
            "flexform" => {
                let parts = trim_explode(":", &key, true);
                if parts.len() == 2
                    && let Some(content) = self.data.get(parts[0]).filter(|v| !v.is_null())
                    && content.truthy()
                {
                    let content = match content {
                        Value::Array(_) => {
                            return Err(Error::type_error(
                                "convertFlexFormContentToArray(): Argument #1 ($flexFormContent) must be of type string, array given",
                            ));
                        }
                        other => other.to_php_string(),
                    };
                    let settings = crate::flexform::convert_flex_form_content_to_array(&content)?;
                    result = get_global(&parts[1].replace('.', "|"), &settings);
                }
            }
            "session" => result = self.session_value(&key)?,
            "context" => {
                let parts = trim_explode_limit(":", &key, true, 2);
                let Some(property) = parts.get(1) else {
                    return Err(Error::type_error(
                        "Context::getPropertyFromAspect(): Argument #2 ($property) must be of type string, null given",
                    ));
                };
                let default_aspect = matches!(
                    parts[0].as_str(),
                    "date"
                        | "visibility"
                        | "backend.user"
                        | "frontend.user"
                        | "workspace"
                        | "language"
                );
                result = match self.request.context.aspects.get(&parts[0]) {
                    Some(aspect) => aspect.get(property).cloned().unwrap_or(Value::from("")),
                    None if default_aspect => Value::from(""),
                    None => {
                        return Err(Error::exception(
                            1527777868,
                            format!("No aspect named \"{}\" found.", parts[0]),
                        ));
                    }
                };
                if let Value::Array(items) = &result {
                    result = Value::String(
                        items
                            .values()
                            .map(Value::to_php_string)
                            .collect::<Vec<_>>()
                            .join(","),
                    );
                }
                if !result.is_scalar() {
                    result = Value::from("");
                }
            }
            "site" => {
                let Some(site) = &self.request.site else {
                    return Err(Error::type_error(
                        "Call to a member function on null (site)",
                    ));
                };
                match key.as_str() {
                    "identifier" => result = Value::String(site.identifier.clone()),
                    "base" => result = Value::String(site.base.clone()),
                    path => {
                        if let Some(value) = value_by_path(&site.configuration, path) {
                            result = value;
                        }
                    }
                }
            }
            "sitelanguage" => {
                let language = self.site_language()?;
                let key = match key.as_str() {
                    "twoLetterIsoCode" => "locale:languageCode",
                    "flag" => "flagIdentifier",
                    other => other,
                };
                if key.starts_with("locale") {
                    let locale = &language.locale;
                    result = if key == "locale" {
                        Value::String(locale.posix.clone())
                    } else {
                        match key.split_once(':').map(|(_, p)| p) {
                            Some("languageCode") => Value::String(locale.language_code.clone()),
                            Some("countryCode") => locale.country_code.clone().into(),
                            _ => Value::String(locale.name.clone()),
                        }
                    };
                } else if let Some(value) = language.configuration.get(key).filter(|v| !v.is_null())
                {
                    result = value.clone();
                }
            }
            "sitesettings" => {
                let Some(site) = &self.request.site else {
                    return Err(Error::type_error(
                        "Call to a member function getSettings() on null",
                    ));
                };
                result = site.settings.get(&key).cloned().unwrap_or(Value::from(""));
            }
            "applicationcontext" => {
                result = Value::String(self.request.application_context.clone())
            }
            _ => {}
        }
        Ok(result)
    }

    /// `getGlobal()` on `$GLOBALS` (the request's `globals`).
    pub fn get_global(&self, key: &str, source: Option<&Array>) -> Value {
        get_global(key, source.unwrap_or(&self.request.globals))
    }

    /// `PageLayoutResolver::getLayoutIdentifierForPage()` for the current page.
    /// `getValueFromRecursiveData()` on the request with the attributes of a page.
    fn request_data(&self, key: &str) -> Result<Value, Error> {
        let request = &self.request;
        let keys: Vec<String> = trim_explode("|", key, false)
            .into_iter()
            .map(str::to_string)
            .collect();
        let unsupported = || Error::unsupported(format!("getData request:{key}"));
        // The methods of PHP have no case
        let getter = keys.get(1).map(|name| name.to_ascii_lowercase());
        let getter = getter.as_deref().unwrap_or_default();
        let (used, start) = match keys[0].to_ascii_lowercase().as_str() {
            "queryparams" => (1, Value::Array(request.query_params.clone())),
            "parsedbody" => (1, Value::Array(request.parsed_body.clone())),
            "method" => (1, Value::String(request.method.clone())),
            "uri" if keys.len() == 1 => (1, Value::Null),
            _ => {
                let params = &request.normalized_params;
                let value = match (keys[0].as_str(), getter) {
                    ("routing", name) => coalesce(request.routing.get(name)),
                    ("language", name) => {
                        let language = request.language.as_ref().ok_or_else(unsupported)?;
                        let name = match name {
                            "languageid" => "languageId",
                            "title" => "title",
                            "navigationtitle" => "navigationTitle",
                            "hreflang" => "hreflang",
                            "base" => return Ok(Value::from("")),
                            "locale" if keys.len() == 3 && keys[2] == "name" => {
                                return Ok(Value::String(language.locale.name.clone()));
                            }
                            _ => return Err(unsupported()),
                        };
                        coalesce(language.configuration.get(name))
                    }
                    ("site", name) => {
                        let site = request.site.as_ref().ok_or_else(unsupported)?;
                        match name {
                            "identifier" => Value::String(site.identifier.clone()),
                            "rootpageid" => coalesce(site.configuration.get("rootPageId")),
                            "configuration" => Value::Array(site.configuration.clone()),
                            "base" => Value::Null,
                            _ => return Err(unsupported()),
                        }
                    }
                    ("normalizedParams", name) => Value::String(match name {
                        "httphost" => params.http_host.clone(),
                        "requesthost" => params.request_host.clone(),
                        "requesthostonly" => params.request_host_only.clone(),
                        "requesturi" => params.request_uri.clone(),
                        "requesturl" => params.request_url.clone(),
                        "requestdir" => params.request_dir.clone(),
                        "requestscript" => params.request_script.clone(),
                        "siteurl" => params.site_url.clone(),
                        "sitepath" => params.site_path.clone(),
                        "sitescript" => params.site_script.clone(),
                        "querystring" => params.query_string.clone(),
                        "remoteaddress" => params.remote_address.clone(),
                        "httpreferer" => params.http_referer.clone(),
                        _ => return Err(unsupported()),
                    }),
                    ("frontend.page.information", "id") => Value::Int(request.page.id),
                    ("frontend.page.information", "pagerecord") => {
                        Value::Array(request.page.page_record.clone())
                    }
                    _ => return Err(unsupported()),
                };
                (2, value)
            }
        };
        let value = recursive_value(keys.get(used..).unwrap_or_default(), start);
        Ok(match value {
            Value::Null | Value::Array(_) => Value::from(""),
            value => value,
        })
    }

    /// `getValueFromRecursiveData()` on the frontend user: its record, configuration and
    /// session data; other properties of the object are not ported.
    fn frontend_user_value(&self, parts: &[String]) -> Result<Value, Error> {
        let Some(user) = &self.request.frontend_user else {
            return Err(Error::unsupported("getData TSFE:fe_user without a user"));
        };
        let user = user.borrow();
        let start = match parts.first().map(String::as_str) {
            Some("user") => user
                .user
                .as_ref()
                .map_or(Value::Null, |record| Value::Array(from_php_array(record))),
            Some("uc") => Value::Array(from_php_array(&user.uc)),
            Some("userId") => Value::Int(user.user_id()),
            Some("userName") => user
                .user_field("username")
                .map_or(Value::Null, |name| Value::String(php_string(name))),
            other => {
                return Err(Error::unsupported(format!(
                    "getData TSFE:fe_user|{}",
                    other.unwrap_or_default()
                )));
            }
        };
        Ok(recursive_value(&parts[1..], start))
    }

    /// The `session` data type.
    fn session_value(&self, key: &str) -> Result<Value, Error> {
        let Some(user) = &self.request.frontend_user else {
            return Err(Error::unsupported("getData session: without a user"));
        };
        let mut parts = trim_explode("|", key, true).into_iter();
        let name = parts.next().unwrap_or_default();
        let mut value = user
            .borrow()
            .session
            .get(name)
            .map_or(Value::Null, from_php_value);
        for part in parts {
            value = match value {
                Value::Array(array) => array.get(part).cloned().unwrap_or(Value::Null),
                _ => return Ok(Value::from("")),
            };
        }
        Ok(if value.is_scalar() {
            value
        } else {
            Value::from("")
        })
    }

    fn page_layout(&self) -> String {
        let page = &self.request.page;
        let mut selected = match page.page_record.get("backend_layout") {
            None | Some(Value::Null) => Value::from(""),
            Some(value) => value.clone(),
        };
        if selected == Value::from("-1") {
            return "none".to_string();
        }
        if selected == Value::from("") || selected == Value::from("0") {
            for row in page.root_line.values().skip(1) {
                let next = row
                    .as_array()
                    .and_then(|r| r.get("backend_layout_next_level"))
                    .map(Value::to_php_string)
                    .unwrap_or_default();
                if next == "-1" {
                    selected = Value::from("none");
                    break;
                }
                selected = Value::String(next.clone());
                if !next.is_empty() && next != "0" {
                    break;
                }
            }
        }
        if selected == Value::from("0") || selected == Value::from("") {
            return "default".to_string();
        }
        selected.to_php_string()
    }
}

/// `getGlobal()` with an explicit source array.
fn get_global(key: &str, source: &Array) -> Value {
    let keys: Vec<String> = trim_explode("|", key, false)
        .into_iter()
        .map(str::to_string)
        .collect();
    let start = coalesce(source.get(&keys[0]));
    recursive_value(&keys[1..], start)
}

/// `$value ?? ''`.
fn coalesce(value: Option<&Value>) -> Value {
    value
        .filter(|v| !v.is_null())
        .cloned()
        .unwrap_or(Value::from(""))
}

/// `getValueFromRecursiveData()` without objects.
fn recursive_value(keys: &[String], start: Value) -> Value {
    let mut value = start;
    for key in keys {
        if value.is_null() {
            break;
        }
        value = match value {
            Value::Array(array) => coalesce(array.get(key)),
            _ => return Value::from(""),
        };
    }
    // The int|float|string return type turns booleans into integers.
    match value {
        Value::Bool(b) => Value::Int(i64::from(b)),
        value if value.is_scalar() => value,
        _ => Value::from(""),
    }
}

/// `getKey()`: negative pointers count from the end.
fn get_key(key: i64, count: usize) -> i64 {
    let key = if key < 0 { count as i64 + key } else { key };
    key.max(0)
}

/// `rootLineValue()`, whose `string` return type converts the value.
fn root_line_value(
    root_line: &Array,
    key: i64,
    field: &str,
    slide_back: bool,
) -> Result<Value, Error> {
    let value_at = |level: i64| -> Value {
        root_line
            .get(&level.to_string())
            .and_then(Value::as_array)
            .and_then(|row| row.get(field))
            .filter(|v| !v.is_null())
            .cloned()
            .unwrap_or(Value::from(""))
    };
    let as_string = |value: Value| match value {
        Value::Array(_) => Err(Error::type_error(
            "rootLineValue(): Return value must be of type string, array returned",
        )),
        other => Ok(Value::String(other.to_php_string())),
    };
    if !slide_back {
        return as_string(value_at(key));
    }
    let mut level = key;
    while level >= 0 {
        let value = value_at(level);
        if value.truthy() {
            return as_string(value);
        }
        level -= 1;
    }
    Ok(Value::from(""))
}

/// `array_replace_recursive()` on PHP arrays.
fn replace_recursive(base: &mut Array, replacement: &Array) {
    for (key, value) in replacement {
        match (base.get_mut(key), value) {
            (Some(Value::Array(existing)), Value::Array(nested)) => {
                replace_recursive(existing, nested)
            }
            _ => {
                base.insert(key.clone(), value.clone());
            }
        }
    }
}

/// `ArrayUtility::getValueByPath($array, $path, '.')`; `None` for a missing path.
fn value_by_path(array: &Array, path: &str) -> Option<Value> {
    let mut value = Value::Array(array.clone());
    for segment in php::str_getcsv(path, '.') {
        value = match &value {
            Value::Array(array) => array.get(&segment)?.clone(),
            _ => return None,
        };
    }
    Some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_from_the_end() {
        assert_eq!(get_key(-1, 3), 2);
        assert_eq!(get_key(-5, 3), 0);
        assert_eq!(get_key(1, 3), 1);
    }
}
