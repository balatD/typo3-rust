//! `SiteConfigurationController::saveAction()` and `deleteAction()`: the data of the form as
//! site configuration, its validation, renaming and the log.

use typo3_fluid_typo3::messaging::{FlashMessage, Severity};
use typo3_frontend::Response;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};
use typo3_site::site::validate_bases;
use typo3_site::value::{Array as SiteArray, Key as SiteKey, Value as SiteValue, array_merge};
use typo3_site::yaml_loader::process_env_placeholders;

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::form_engine::data::trim_explode;
use crate::form_engine::{FormEngine, array_of, filled, sprintf, string_of, unique_id};
use crate::php::{key_string, to_int, to_string};
use crate::shell::Shell;
use crate::site_configuration::{LABELS, MODULE, first_entry, return_url, site_uri};
use crate::site_writer::{self, site_error, write_failure};

const VALIDATION_EXCEPTION: &str = "TYPO3\\CMS\\Backend\\Exception\\SiteValidationErrorException";
/// `SysLog\Type::SITE`.
pub(crate) const LOG_TYPE: i64 = 6;
/// The field types stored as they are sent.
const PLAIN_TYPES: [&str; 7] = [
    "input", "number", "email", "link", "datetime", "color", "text",
];

fn runtime(code: i64, message: impl Into<String>) -> Error {
    Error::exception("RuntimeException", code, message)
}

/// A flash message for the next page.
pub(crate) fn enqueue(
    shell: &Shell<'_, '_>,
    message: String,
    title: String,
    severity: Severity,
) -> Result<(), Error> {
    crate::data_handler::enqueue_in_session(
        shell,
        crate::data_handler::FLASH_MESSAGES,
        FlashMessage {
            message,
            title,
            severity,
            store_in_session: true,
        },
    )
}

/// `writelog()` of the user for a site.
pub(crate) fn write_log(
    shell: &Shell<'_, '_>,
    action: i64,
    error: i64,
    details: &str,
    data: &[&str],
) -> Result<(), Error> {
    let scope = shell.scope;
    let user = scope.user.borrow();
    user.as_ref().expect("backend user").writelog_of_table(
        &scope.auth(),
        LOG_TYPE,
        action,
        error,
        details,
        data.iter().map(|value| Value::from(*value)).collect(),
        "site",
    )
}

struct Save<'h, 's, 'a> {
    shell: &'h Shell<'s, 'a>,
    engine: FormEngine<'h, 's, 'a>,
    data: Array,
    /// The configuration the site has, with its imports and placeholders resolved.
    current: SiteArray,
}

impl Save<'_, '_, '_> {
    fn field_config(&self, table: &str, field: &str) -> Array {
        self.engine
            .tca(table)
            .and_then(|tca| tca.array_at(&["columns", field, "config"]).cloned())
            .unwrap_or_default()
    }

    fn validation_message(
        &self,
        name: &str,
        arguments: &[&str],
        severity: Severity,
    ) -> Result<(), Error> {
        let label = |part: &str| self.shell.sl(&format!("{LABELS}validation.{name}.{part}"));
        let arguments: Vec<Value> = arguments.iter().map(|value| Value::from(*value)).collect();
        enqueue(
            self.shell,
            sprintf(&label("message")?, &arguments),
            label("title")?,
            severity,
        )
    }

    /// `validateAndProcessValue()` of a field of the site.
    fn processed_value(&self, field: &str, value: &Value) -> Result<SiteValue, Error> {
        let config = self.field_config("site", field);
        let is_empty = !value.to_bool() && !matches!(value, Value::String(text) if text == b"0");
        if filled(&config, "required") && is_empty {
            self.validation_message("required", &[field], Severity::Warning)?;
            return Err(Error::exception(
                VALIDATION_EXCEPTION,
                1521726421,
                format!("Field {field} is set to required, but received empty."),
            ));
        }
        let evaluations = trim_explode(",", &string_of(&config, "eval"), true);
        let has = |name: &str| evaluations.iter().any(|evaluation| evaluation == name);
        let mut result = site_value(value);
        if !evaluations.is_empty() {
            let mut text = to_string(value);
            if has("alphanum_x") {
                text.retain(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
            }
            if has("lower") {
                text = text.to_lowercase();
            }
            if has("trim") {
                text = typo3_core::php::trim(&text).to_string();
            }
            result = if has("int") {
                SiteValue::Int(to_int(&Value::from(text)))
            } else {
                SiteValue::String(text)
            };
            if evaluations
                .iter()
                .any(|name| !["alphanum_x", "lower", "trim", "int"].contains(&name.as_str()))
            {
                return Err(runtime(
                    1522491734,
                    format!(
                        "At least one not implemented 'eval' in list {}",
                        string_of(&config, "eval")
                    ),
                ));
            }
        }
        for (bound, is_outside) in [
            (
                "lower",
                (|value, bound| value < bound) as fn(i64, i64) -> bool,
            ),
            ("upper", |value, bound| value > bound),
        ] {
            if let Some(limit) = config
                .at(&["range", bound])
                .filter(|limit| !limit.is_null())
                .map(to_int)
            {
                let value = result.to_int();
                result = SiteValue::Int(if is_outside(value, limit) {
                    limit
                } else {
                    value
                });
            }
        }
        Ok(result)
    }

    /// The row a site has at the position of a child that was not sent, as it was collapsed.
    fn existing_row(&self, field: &str, id: &str) -> Option<SiteValue> {
        self.current
            .get(field)
            .and_then(|rows| rows.get(id))
            .filter(|row| row.truthy())
            .cloned()
    }

    /// The rows of an inline field or of the languages.
    fn rows(
        &self,
        table: &str,
        field: &str,
        ids: &Value,
        codes: (i64, i64),
        mut last_language_id: Option<i64>,
    ) -> Result<SiteValue, Error> {
        let mut rows = SiteArray::new();
        for id in trim_explode(",", &to_string(ids), true) {
            let sent = match self.data.at(&[table, &id]) {
                Some(value) if !value.is_null() => value,
                _ => {
                    let row = self.existing_row(field, &id).ok_or_else(|| {
                        runtime(
                            codes.0,
                            format!("No data found for table {table} with id {id}"),
                        )
                    })?;
                    rows.push(row);
                    continue;
                }
            };
            let mut row = SiteArray::new();
            if let Value::Array(fields) = sent {
                for (name, value) in fields.iter() {
                    let name = key_string(name);
                    if name == "pid" {
                        continue;
                    }
                    if let Some(last) = &mut last_language_id
                        && name == "languageId"
                        && to_int(value) == i64::MAX
                        && id.starts_with("NEW")
                    {
                        *last += 1;
                        row.insert(name, SiteValue::Int(*last));
                        continue;
                    }
                    let kind = string_of(&self.field_config(table, &name), "type");
                    let value = match kind.as_str() {
                        "check" => SiteValue::Bool(value.to_bool()),
                        "select" => site_value(value),
                        kind if PLAIN_TYPES.contains(&kind) => site_value(value),
                        kind => {
                            return Err(runtime(
                                codes.1,
                                format!("TCA type {kind} not implemented in site handling"),
                            ));
                        }
                    };
                    row.insert(name, value);
                }
            }
            rows.push(SiteValue::Array(row));
        }
        Ok(SiteValue::Array(rows))
    }

    /// The highest language id of all sites and the current one.
    fn last_language_id(&self, field: &str) -> i64 {
        let of_sites = self
            .shell
            .scope
            .instance
            .sites()
            .sites
            .values()
            .flat_map(|site| site.languages.keys().copied());
        let of_current = self
            .current
            .get(field)
            .and_then(SiteValue::as_array)
            .into_iter()
            .flat_map(SiteArray::values)
            .filter_map(|language| language.get("languageId"))
            .map(SiteValue::to_int);
        of_sites.chain(of_current).fold(0, i64::max)
    }

    /// The value of a field of the site as it is stored.
    fn field_value(&self, field: &str, value: &Value) -> Result<SiteValue, Error> {
        let config = self.field_config("site", field);
        match string_of(&config, "type").as_str() {
            kind if PLAIN_TYPES.contains(&kind) => self.processed_value(field, value),
            "inline" => {
                let table = string_of(&config, "foreign_table");
                if table.is_empty() {
                    return Err(runtime(
                        1521555037,
                        "No foreign_table found for inline type",
                    ));
                }
                self.rows(&table, field, value, (1521555177, 1521555340), None)
            }
            "siteLanguage" => {
                let last = self.last_language_id(field);
                let codes = (1624286813, 1624286814);
                self.rows("site_language", field, value, codes, Some(last))
            }
            "select" if string_of(&config, "renderType") == "selectMultipleSideBySide" => {
                Ok(match value {
                    Value::Array(_) => site_value(value),
                    value => SiteValue::Array(SiteArray::list(
                        trim_explode(",", &to_string(value), true)
                            .into_iter()
                            .map(SiteValue::String),
                    )),
                })
            }
            "select" => Ok(match value {
                Value::Array(values) => {
                    SiteValue::String(values.values().map(to_string).collect::<Vec<_>>().join(","))
                }
                value if typo3_backend_utility::php::can_be_interpreted_as_integer(value) => {
                    SiteValue::Int(to_int(value))
                }
                value => site_value(value),
            }),
            "check" => Ok(SiteValue::Bool(value.to_bool())),
            kind => Err(runtime(
                1521032781,
                format!("TCA type \"{kind}\" is not implemented in site handling"),
            )),
        }
    }

    /// `getMergeSiteData()`: options the form does not know stay.
    fn merged(&self, new: &SiteArray) -> SiteArray {
        let mut merged = array_merge(&self.current, new);
        let kept: Vec<(SiteKey, SiteArray)> = self
            .current
            .get("languages")
            .and_then(SiteValue::as_array)
            .into_iter()
            .flat_map(SiteArray::values)
            .filter_map(SiteValue::as_array)
            .map(|language| {
                let options = ["baseVariants", "typo3Language", "iso-639-1", "direction"]
                    .into_iter()
                    .filter_map(|name| {
                        let value = language.get(name).filter(|value| !value.is_null())?;
                        Some((SiteKey::from(name), value.clone()))
                    })
                    .collect();
                (language_key(language), options)
            })
            .collect();
        if let Some(SiteValue::Array(languages)) = merged.get_mut("languages") {
            let keys: Vec<SiteKey> = languages.keys().cloned().collect();
            for key in keys {
                let Some(SiteValue::Array(language)) = languages.get_mut(key) else {
                    continue;
                };
                let id = language_key(language);
                for (_, options) in kept.iter().filter(|(existing, _)| *existing == id) {
                    for (name, value) in options.iter() {
                        language.insert(name.clone(), value.clone());
                    }
                }
            }
        }
        merged
    }

    /// The rows without those that repeat a number, for which there is a message.
    fn unique_rows(
        &self,
        rows: &SiteArray,
        name: &str,
        message: &str,
        missing: Error,
    ) -> Result<SiteArray, Error> {
        let mut numbers = Vec::new();
        let mut unique = SiteArray::new();
        for row in rows.values() {
            let Some(number) = row.get(name).filter(|number| !number.is_null()) else {
                return Err(missing);
            };
            let id = number.to_int();
            if numbers.contains(&id) {
                self.validation_message(message, &[&number.to_php_string()], Severity::Warning)?;
                continue;
            }
            numbers.push(id);
            let mut row = row.as_array().cloned().unwrap_or_default();
            row.insert(name, SiteValue::Int(id));
            unique.push(SiteValue::Array(row));
        }
        Ok(unique)
    }

    /// `validateFullStructure()`.
    fn validated(
        &self,
        mut configuration: SiteArray,
        is_new: bool,
        identifier: &str,
    ) -> Result<SiteArray, Error> {
        if let Some(SiteValue::Array(handlers)) = configuration.get("errorHandling").cloned() {
            let handlers = self.unique_rows(
                &handlers,
                "errorCode",
                "duplicateErrorCode",
                runtime(1521788518, "No errorCode found"),
            )?;
            configuration.insert("errorHandling", SiteValue::Array(handlers));
        }
        let languages = match configuration.get("languages") {
            Some(SiteValue::Array(languages)) if !languages.is_empty() => languages.clone(),
            _ => {
                return Err(runtime(
                    1521789306,
                    "No default language definition found. The interface does not allow this. Aborting",
                ));
            }
        };
        let mut languages = self.unique_rows(
            &languages,
            "languageId",
            "duplicateLanguageId",
            runtime(1521789455, "languageId not found"),
        )?;
        if is_new
            && languages.len() == 1
            && let Some(SiteValue::Array(language)) = languages.get_mut(0)
        {
            language.insert("languageId", SiteValue::Int(0));
        }
        configuration.insert("languages", SiteValue::Array(languages));

        let scope = self.shell.scope;
        let errors = scope
            .instance
            .with_site_configuration(scope.globals.exec_time, |sites, evaluate| {
                let resolved = resolve_placeholders(sites.context, &configuration)?;
                let root_page_id = resolved.get("rootPageId").map_or(0, SiteValue::to_int);
                validate_bases(identifier, root_page_id, &resolved, evaluate)
            })
            .map_err(site_error)?;
        if !errors.is_empty() {
            for error in &errors {
                self.validation_message(
                    "invalidConfiguration",
                    &[&error.field, &error.message],
                    Severity::Error,
                )?;
            }
            let fields: Vec<&str> = errors.iter().map(|error| error.field.as_str()).collect();
            return Err(Error::exception(
                VALIDATION_EXCEPTION,
                1791618746,
                format!(
                    "Site configuration contains invalid options: {}",
                    fields.join(", ")
                ),
            ));
        }
        Ok(configuration
            .into_iter()
            .filter(|(_, value)| !matches!(value, SiteValue::Array(value) if value.is_empty()))
            .collect())
    }
}

/// The array key of a language id.
fn language_key(language: &SiteArray) -> SiteKey {
    match language.get("languageId") {
        Some(id) => SiteKey::from(id.to_php_string()),
        None => SiteKey::from(""),
    }
}

/// `resolvePlaceholders()`: environment placeholders, as loading the configuration resolves them.
fn resolve_placeholders(
    context: &typo3_site::Context,
    configuration: &SiteArray,
) -> Result<SiteArray, typo3_site::Error> {
    configuration
        .iter()
        .map(|(key, value)| {
            let value = match value {
                SiteValue::Array(value) => SiteValue::Array(resolve_placeholders(context, value)?),
                value => process_env_placeholders(context, value)?,
            };
            Ok((key.clone(), value))
        })
        .collect()
}

/// A value of the request as value of a site.
pub(crate) fn site_value(value: &Value) -> SiteValue {
    match value {
        Value::Null | Value::Object(_) => SiteValue::Null,
        Value::Bool(value) => SiteValue::Bool(*value),
        Value::Int(value) => SiteValue::Int(*value),
        Value::Float(value) => SiteValue::Float(*value),
        Value::String(_) => SiteValue::String(to_string(value)),
        Value::Array(values) => SiteValue::Array(site_array(values)),
    }
}

pub(crate) fn site_array(array: &Array) -> SiteArray {
    array
        .iter()
        .map(|(key, value)| (SiteKey::from(key_string(key)), site_value(value)))
        .collect()
}

/// `saveAction()`.
pub(crate) fn save_action(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let sites = scope
        .instance
        .with_site_configuration(scope.globals.exec_time, |sites, evaluate| {
            sites.resolve_raw(evaluate)
        })
        .map_err(site_error)?;
    let site_of_page = |page_id: i64| {
        sites
            .values()
            .rev()
            .find(|site| site.root_page_id == page_id)
    };
    let invalid_sites = &scope.instance.sites().invalid_sites;
    let body = request.body.clone().unwrap_or_default();
    let return_url = return_url(&shell)?;
    if body.get(&Key::from("closeDoc")).map(to_int) == Some(1) {
        return Ok(Response::redirect(&return_url, 302, &[]));
    }
    let is_save_close = filled(&body, "_saveandclosedok");
    if !filled(&body, "_savedok") && !is_save_close {
        return Err(runtime(1520370364, "Either save or save and close"));
    }
    let Some(site_rows) = body.array_at(&["data", "site"]) else {
        return Err(runtime(1521030950, "No site data or site identifier given"));
    };
    let (sent_page_id, row) = first_entry(site_rows)
        .map(|(id, row)| match row {
            Value::Array(row) => (id, row.clone()),
            _ => (id, Array::new()),
        })
        .unwrap_or_default();
    let is_placeholder = sent_page_id.contains("%env(");
    let mut page_id = site_writer::processed_page_id(&shell, &Value::from(sent_page_id.as_str()))?;
    let mut current = SiteArray::new();
    let mut current_identifier = None;
    if let Some(site) = site_of_page(page_id) {
        current = site.configuration.clone();
        current_identifier = Some(site.identifier.clone());
    } else if let Some(site) = invalid_sites
        .values()
        .find(|site| site.root_page_id == Some(page_id))
    {
        current = site_array(&site_writer::load(&shell, &site.identifier)?);
        current_identifier = Some(site.identifier.clone());
    } else {
        page_id = body.get(&Key::from("rootPageId")).map_or(0, to_int);
        if page_id <= 0 {
            return Err(runtime(1521719709, "No root page id found"));
        }
    }
    let is_new = current_identifier.is_none();
    let save = Save {
        shell: &shell,
        engine: FormEngine::for_sites(&shell)?,
        data: array_of(&body, "data"),
        current,
    };

    // validateAndProcessIdentifier()
    let sent_identifier = Value::from(string_of(&row, "identifier"));
    let mut identifier = save
        .processed_value("identifier", &sent_identifier)?
        .to_php_string();
    let taken = if is_new {
        sites.contains_key(&identifier) || invalid_sites.contains_key(&identifier)
    } else {
        sites
            .get(&identifier)
            .is_some_and(|site| site.root_page_id != page_id)
    };
    if taken {
        let original = identifier.clone();
        let mut message = "identifierExists";
        if is_new {
            identifier = unique_id(&format!("{identifier}-"));
            message = "identifierRenamed";
        } else if let Some(site) = site_of_page(page_id) {
            identifier = site.identifier.clone();
        }
        if identifier != original {
            save.validation_message(message, &[&original, &identifier], Severity::Warning)?;
        }
    }

    let result = (|| -> Result<(), Error> {
        let mut new = SiteArray::new();
        new.insert(
            "rootPageId",
            if is_placeholder {
                SiteValue::String(sent_page_id.clone())
            } else {
                SiteValue::Int(page_id)
            },
        );
        for (field, value) in row.iter() {
            let field = key_string(field);
            if field != "identifier" {
                let value = save.field_value(&field, value)?;
                new.insert(field, value);
            }
        }
        let configuration = save.validated(save.merged(&new), is_new, &identifier)?;
        if let Some(message) = write_failure(persist(
            &shell,
            current_identifier.as_deref(),
            &identifier,
            &configuration,
        ))? {
            enqueue(&shell, message, String::new(), Severity::Warning)?;
        }
        Ok(())
    })();
    match result {
        // the messages say why nothing was saved
        Err(Error::Exception { class, .. }) if class == VALIDATION_EXCEPTION => {}
        result => result?,
    }
    if is_save_close {
        return Ok(Response::redirect(&return_url, 302, &[]));
    }
    let uri = site_uri(&shell, "edit", &identifier, Some(&return_url))?;
    Ok(Response::redirect(&uri, 302, &[]))
}

/// Renames the site if its identifier changed and writes it, both with a log entry.
fn persist(
    shell: &Shell<'_, '_>,
    current: Option<&str>,
    identifier: &str,
    configuration: &SiteArray,
) -> Result<(), Error> {
    if let Some(current) = current.filter(|current| *current != identifier) {
        site_writer::rename(shell, current, identifier)?;
        let details = "Site configuration '%s' was renamed to '%s'.";
        write_log(shell, 3, 0, details, &[current, identifier])?;
    }
    site_writer::write(shell, identifier, configuration, true)?;
    let (action, details) = if current.is_none() {
        (1, "Site configuration '%s' was created.")
    } else {
        (2, "Site configuration '%s' was updated.")
    };
    write_log(shell, action, 0, details, &[identifier])
}

/// `deleteAction()`.
pub(crate) fn delete_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let identifier = request
        .body
        .as_ref()
        .and_then(|body| body.get(&Key::from("site")))
        .filter(|identifier| identifier.to_bool())
        .map(to_string)
        .ok_or_else(|| runtime(1521565182, "Not site identifier given"))?;
    match write_failure(site_writer::delete(&shell, &identifier))? {
        Some(message) => enqueue(&shell, message, String::new(), Severity::Warning)?,
        None => write_log(
            &shell,
            4,
            0,
            "Site configuration '%s' was deleted.",
            &[&identifier],
        )?,
    }
    Ok(Response::redirect(
        &shell.uri(MODULE, &Array::new())?,
        302,
        &[],
    ))
}
