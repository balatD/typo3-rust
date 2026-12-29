//! The settings of the project as `settings.yaml`, and the database they name.

use serde_json::Value as Json;
use typo3_configuration::array::at;
use typo3_configuration::{Array, Key, Value, is_computed, php};
use typo3_database::{ConnectionParameters, Driver};
use typo3_server::environment::to_json;

use super::find::{LARGEST_FILE, additional_file, inside, read_inside, relative, settings_file};
use super::{Area, Finding, Findings, Found, Severity};
use crate::Error;
use crate::secrets::is_secret;

/// The groups the Rust code reads.
const GROUPS: [&str; 9] = [
    "SYS",
    "BE",
    "FE",
    "GFX",
    "MAIL",
    "LANG",
    "RTE",
    "EXTENSIONS",
    "EXTCONF",
];

/// Settings of these groups that do nothing here, with the reason.
const WITHOUT_EFFECT: [(&str, &str, &str); 12] = [
    ("SYS", "caching", "caches live in the memory of the server"),
    ("SYS", "locking", "one server handles the requests"),
    ("SYS", "isInstalling", "there is no installer"),
    ("SYS", "exceptionalErrors", "there are no errors of PHP"),
    ("SYS", "errorHandlerErrors", "there are no errors of PHP"),
    ("SYS", "belogErrorReporting", "there are no errors of PHP"),
    ("SYS", "setMemoryLimit", "there is no PHP"),
    ("SYS", "binPath", "programs are found in the PATH"),
    ("SYS", "binSetup", "programs are found in the PATH"),
    ("SYS", "systemLocale", "the server uses UTF-8"),
    ("SYS", "messenger", "messages are not ported"),
    ("BE", "disable_exec_function", "there is no PHP"),
];

/// The environment variable for the password of the mail server.
pub const MAIL_PASSWORD_VARIABLE: &str = "TYPO3_MAIL_PASSWORD";
/// The one for the address of a mail server that has a password.
pub const MAIL_DSN_VARIABLE: &str = "TYPO3_MAIL_DSN";

fn finding(severity: Severity, subject: impl Into<String>, detail: impl Into<String>) -> Finding {
    Finding::new(Area::Settings, severity, subject, detail)
}

/// The settings for the new instance, without its database. The password of the mail server is
/// written only when the user has chosen that (`keep_passwords`).
pub fn settings(
    found: &Found,
    keep_passwords: bool,
    findings: &mut Findings,
) -> Result<Array, Error> {
    let key = at(&found.settings, &["SYS", "encryptionKey"]);
    match key {
        Some(Value::String(key)) if !key.is_empty() => {}
        Some(Value::Array(_)) => {}
        _ => {
            return Err(Error::new(format!(
                "{} has no SYS.encryptionKey, on which sessions, links and hashes depend.",
                settings_file(found).display()
            ))
            .next("If additional.php sets it, write it into the settings file of a copy of the project, and import that."));
        }
    }
    let mut result = Array::new();
    let mut taken = 0;
    for (group, values) in found.settings.iter() {
        let name = group.to_php_string();
        let Value::Array(values) = values else {
            continue;
        };
        if name == "DB" {
            continue;
        }
        if !GROUPS.contains(&name.as_str()) {
            if !values.is_empty() {
                findings.push(finding(
                    Severity::Unsupported,
                    name,
                    "the settings of this group have no counterpart and are left out",
                ));
            }
            continue;
        }
        let mut kept = Array::new();
        for (key, value) in values.iter() {
            let setting = key.to_php_string();
            let without = WITHOUT_EFFECT
                .iter()
                .find(|(group, key, _)| *group == name && *key == setting);
            if let Some((_, _, reason)) = without {
                findings.push(finding(
                    Severity::Note,
                    format!("{name}.{setting}"),
                    format!("is left out: {reason}"),
                ));
                continue;
            }
            taken += 1;
            kept.insert(key.clone(), value.clone());
        }
        if !kept.is_empty() {
            result.insert(group.clone(), kept.into());
        }
    }
    findings.push(finding(
        Severity::Taken,
        "Settings",
        format!("{taken} settings, with the encryption key"),
    ));
    hosts(&mut result, findings);
    time_zone(&result, findings);
    images(&result, findings);
    mail(&mut result, keep_passwords, findings);
    for name in variables(&result.clone().into()) {
        let is_missing = std::env::var_os(&name).is_none();
        findings.push(
            finding(
                match is_missing {
                    true => Severity::Decision,
                    false => Severity::Note,
                },
                name.clone(),
                "the settings take a value from this environment variable, as before",
            )
            .action(format!("Set {name} where the server starts.")),
        );
    }
    additional(found, findings);
    Ok(result)
}

/// The group of settings, created when it is missing.
fn group<'a>(settings: &'a mut Array, name: &str) -> Option<&'a mut Array> {
    let key = Key::from(name);
    if !matches!(settings.get(key.clone()), Some(Value::Array(_))) {
        settings.insert(key.clone(), Array::new().into());
    }
    match settings.get_mut(key) {
        Some(Value::Array(group)) => Some(group),
        _ => None,
    }
}

/// The server does not know its own name, with which the default compares.
fn hosts(settings: &mut Array, findings: &mut Findings) {
    let pattern = at(settings, &["SYS", "trustedHostsPattern"]).and_then(Value::as_str);
    if pattern.is_some_and(|pattern| pattern != "SERVER_NAME") {
        return;
    }
    if let Some(system) = group(settings, "SYS") {
        system.insert("trustedHostsPattern", ".*".into());
    }
    findings.push(
        finding(
            Severity::Note,
            "SYS.trustedHostsPattern",
            "is \".*\" now: the project compared with the name of its web server, which TYPO3 Rust does not know",
        )
        .action("Behind a proxy, name the hosts of the site, such as `www\\.example\\.com`."),
    );
}

fn time_zone(settings: &Array, findings: &mut Findings) {
    let zone = at(settings, &["SYS", "phpTimeZone"]).map(Value::to_php_string);
    if zone.is_none_or(|zone| zone.is_empty()) {
        let action = match machine_zone() {
            Some(zone) => format!(
                "Set the zone of the original in typo3conf/system/settings.yaml. This machine has `{zone}`."
            ),
            None => "Set the zone of the original in typo3conf/system/settings.yaml, such as `Europe/Berlin`.".into(),
        };
        findings.push(
            finding(
                Severity::Decision,
                "SYS.phpTimeZone",
                "is not set: dates are in UTC, and PHP may have used the zone of its php.ini",
            )
            .action(action),
        );
    }
}

/// The time zone of this machine, from `/etc/localtime`, which leads to a file with its name.
fn machine_zone() -> Option<String> {
    let file = std::fs::canonicalize("/etc/localtime").ok()?;
    let file = file.to_str()?;
    let (_, name) = file.rsplit_once("/zoneinfo/")?;
    let name = name.trim_start_matches("posix/");
    typo3_php::datetime::configured_timezone(name)
        .filter(|_| name != "UTC")
        .map(|_| name.to_string())
}

/// The server looks in the path of the settings, then in `PATH`.
fn images(settings: &Array, findings: &mut Findings) {
    let setting = |name| at(settings, &["GFX", name]);
    if setting("processor_enabled").is_some_and(|value| !value.truthy()) {
        return;
    }
    let is_image_magick = setting("processor").and_then(Value::as_str) == Some("ImageMagick");
    let (name, program) = match is_image_magick {
        true => ("ImageMagick", "convert"),
        false => ("GraphicsMagick", "gm"),
    };
    let own = setting("processor_path")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut directories = std::env::split_paths(&path);
    if std::path::Path::new(own).join(program).is_file()
        || directories.any(|directory| directory.join(program).is_file())
    {
        return;
    }
    findings.push(
        finding(
            Severity::Decision,
            "Images",
            format!("{name} is not on this machine: pages show images in their original size"),
        )
        .action(format!("Install {name}, then start the project again.")),
    );
}

fn mail(settings: &mut Array, keep_passwords: bool, findings: &mut Findings) {
    let Some(Value::Array(mail)) = settings.get_mut("MAIL") else {
        return;
    };
    let is_text = |value: Option<&Value>| {
        value
            .and_then(Value::as_str)
            .is_some_and(|text| !text.is_empty())
    };
    let variable = |name: &str| {
        let reference = Array::from_iter([
            (Key::from("env"), Value::from(name)),
            (Key::from("default"), Value::from("")),
        ]);
        Value::Array(Array::from_iter([(Key::from("$get"), reference.into())]))
    };
    let dsn_has_password = mail.get("dsn").and_then(Value::as_str).is_some_and(|dsn| {
        dsn.split_once("://")
            .is_some_and(|(_, rest)| rest.contains('@'))
    });
    for (key, name, is_password) in [
        (
            "transport_smtp_password",
            MAIL_PASSWORD_VARIABLE,
            is_text(mail.get("transport_smtp_password")),
        ),
        ("dsn", MAIL_DSN_VARIABLE, dsn_has_password),
    ] {
        if !is_password {
            continue;
        }
        let subject = format!("MAIL.{key}");
        if keep_passwords {
            findings.push(finding(
                Severity::Taken,
                subject,
                "is in settings.yaml, which only you can read",
            ));
            continue;
        }
        mail.insert(key, variable(name));
        findings.push(
            finding(
                Severity::Decision,
                subject,
                format!("has a password, which is not written into a file: it comes from the environment variable {name}"),
            )
            .action(format!(
                "Set {name} where the server starts, or import with `--keep-passwords`."
            )),
        );
    }
}

/// The names of the environment variables settings refer to: `{env: NAME}` in a reference or a
/// condition.
fn variables(value: &Value) -> Vec<String> {
    let Value::Array(array) = value else {
        return Vec::new();
    };
    let own = array.get("env").and_then(Value::as_str);
    let own = own.filter(|name| ![MAIL_PASSWORD_VARIABLE, MAIL_DSN_VARIABLE].contains(name));
    let mut names: Vec<String> = array.values().flat_map(variables).collect();
    names.extend(own.map(str::to_string));
    names.sort();
    names.dedup();
    names
}

/// `additional.php` is code, which is not run: the settings it assigns are named.
fn additional(found: &Found, findings: &mut Findings) {
    let path = additional_file(found);
    if !path.is_file() {
        return;
    }
    let place = relative(&found.root, &path);
    let mut push = |line: usize, subject: String, detail: String| {
        findings.push(
            finding(Severity::Decision, subject, detail)
                .place(&place, line)
                .action("Write what the new project needs into typo3conf/system/additional.yaml."),
        );
    };
    let source = match read_inside(&found.root, &path, LARGEST_FILE) {
        Ok(source) => source,
        Err(error) => return push(1, "additional.php".into(), error.message),
    };
    let translation = php::translate(&source, php::Kind::Localconf, &php::Classes::default());
    let operations = match &translation.value {
        Value::Array(operations) => operations.values().collect(),
        _ => Vec::new(),
    };
    for (operation, line) in operations.into_iter().zip(&translation.lines) {
        let mut found = Vec::new();
        assignments(operation, false, &mut found);
        for (path, detail) in found {
            let subject = match path.is_empty() {
                true => "additional.php".to_string(),
                false => path.join("."),
            };
            push(*line, subject, detail);
        }
    }
}

/// The settings an operation changes, each with what happens to it.
fn assignments(operation: &Value, is_conditional: bool, found: &mut Vec<(Vec<String>, String)>) {
    let Value::Array(operation) = operation else {
        return;
    };
    let is_conditional = is_conditional || operation.get("when").is_some();
    let condition = match is_conditional {
        true => " under a condition",
        false => "",
    };
    for (name, arguments) in operation.iter() {
        let name = name.to_php_string();
        if name == "$unfinished" {
            found.push((Vec::new(), "has code, which is not run".into()));
            continue;
        }
        if name == "operations" || name == "else" {
            if let Value::Array(operations) = arguments {
                for operation in operations.values() {
                    assignments(operation, is_conditional, found);
                }
            }
            continue;
        }
        let Some(Value::Array(path)) = arguments.get("path") else {
            continue;
        };
        let path: Vec<String> = path.values().map(Value::to_php_string).collect();
        // `array_replace_recursive()` with several settings
        if name == "merge"
            && let Some(Value::Array(values)) = arguments.get("value")
        {
            let mut settings = Vec::new();
            leaves(values, path, &mut settings);
            for (path, value) in settings {
                let detail = format!(
                    "is set to {} here{condition}, which is not taken over",
                    shown(&path, value)
                );
                found.push((path, detail));
            }
            continue;
        }
        let detail = match arguments.get("value") {
            Some(value) if name == "set" => format!(
                "is set to {} here{condition}, which is not taken over",
                shown(&path, value)
            ),
            _ => format!("is changed here{condition}, which is not taken over"),
        };
        found.push((path, detail));
    }
}

fn leaves<'a>(values: &'a Array, path: Vec<String>, found: &mut Vec<(Vec<String>, &'a Value)>) {
    for (key, value) in values.iter() {
        let mut path = path.clone();
        path.push(key.to_php_string());
        match value {
            Value::Array(values)
                if !values.is_empty() && !values.is_list() && !is_computed(values) =>
            {
                leaves(values, path, found)
            }
            _ => found.push((path, value)),
        }
    }
}

/// A value for people, never one that can be secret.
fn shown(path: &[String], value: &Value) -> String {
    let is_hidden =
        path.iter().any(|name| is_secret(name)) || path.first().is_some_and(|name| name == "DB");
    match value {
        _ if is_hidden => "a value that is not shown".into(),
        Value::Array(array) if is_computed(array) => {
            "a value that depends on the environment".into()
        }
        Value::Array(_) => "a list of values".into(),
        Value::String(text) if text.contains("://") || text.len() > 80 => "a text".into(),
        Value::String(text) => format!("`{text}`"),
        other => format!("`{}`", to_json(other)),
    }
}

/// What the user says about the database of the project, instead of its settings.
#[derive(Debug, Clone, Default)]
pub struct Source {
    pub host: Option<String>,
    pub port: Option<u16>,
    pub user: Option<String>,
    /// The environment variable with the password.
    pub password_env: Option<String>,
    pub name: Option<String>,
}

/// The database of the project. Errors never have a value of the settings but host and name.
pub fn database(
    found: &Found,
    source: &Source,
    outside: &[std::path::PathBuf],
    findings: &mut Findings,
) -> Result<ConnectionParameters, Error> {
    let connections = at(&found.settings, &["DB", "Connections"]);
    if let Some(Value::Array(connections)) = connections {
        for name in connections
            .keys()
            .filter(|key| key.as_str() != Some("Default"))
        {
            findings.push(Finding::new(
                Area::Database,
                Severity::Unsupported,
                format!("DB.Connections.{}", name.to_php_string()),
                "is a second connection, whose tables are not taken over: TYPO3 Rust has one",
            ));
        }
    }
    let mut settings = at(&found.settings, &["DB", "Connections", "Default"])
        .map(to_json)
        .and_then(|settings| settings.as_object().cloned())
        .unwrap_or_default();
    for (key, value) in [
        ("host", source.host.clone().map(Json::from)),
        ("port", source.port.map(Json::from)),
        ("user", source.user.clone().map(Json::from)),
        ("dbname", source.name.clone().map(Json::from)),
    ] {
        if let Some(value) = value {
            settings.insert(key.into(), value);
        }
    }
    if source.host.is_some() {
        settings.remove("unix_socket");
    }
    if let Some(name) = &source.password_env {
        let password = std::env::var(name)
            .map_err(|_| Error::new(format!("The environment variable {name} is not set.")))?;
        settings.insert("password".into(), password.into());
    }
    for (name, value) in settings.iter_mut() {
        if let Some(present) = from_environment(name, value)? {
            *value = present;
        }
    }
    if settings.is_empty() || !(settings.contains_key("driver") || settings.contains_key("url")) {
        return Err(Error::new(format!(
            "{} names no database.",
            settings_file(found).display()
        ))
        .next("It is probably set in additional.php, which is code and not run. Export the database (DDEV: `ddev export-db --file=dump.sql.gz`) and import with `--dump dump.sql.gz`."));
    }
    // The setting for TYPO3 is no part of the connection
    settings.remove("tableoptions");
    settings.remove("defaultTableOptions");
    settings.remove("initCommands");
    let mut parameters = ConnectionParameters::from_settings(&settings.into())
        .map_err(|error| Error::new(error.message))?;
    if parameters.driver == Driver::Sqlite {
        let path = parameters.path.take().unwrap_or_default();
        parameters.path = Some(sqlite_file(found, &path, outside, findings)?);
    }
    Ok(parameters)
}

/// The value of a setting that depends on the environment: `{$get: {env: NAME}}`, or `$if` with
/// the variable as its condition. `None` for any other setting.
fn from_environment(name: &str, value: &Json) -> Result<Option<Json>, Error> {
    if let Some(reference) = value.get("$get") {
        let variable = reference["env"].as_str().unwrap_or_default();
        let present = std::env::var(variable).ok().map(Json::from);
        let default = reference
            .get("default")
            .filter(|default| default.is_string());
        return match present.or(default.cloned()) {
            Some(present) => Ok(Some(present)),
            None => Err(Error::new(format!(
                "The settings take DB.Connections.Default.{name} from the environment variable {variable}, which is not set."
            ))
            .next(format!(
                "Set it as it is for the project, for example with `export {variable}=…`."
            ))),
        };
    }
    let Some(choice) = value.get("$if") else {
        return Ok(None);
    };
    let Some(variable) = choice["when"]["enabled"]["env"].as_str() else {
        return Err(Error::new(format!(
            "The settings compute DB.Connections.Default.{name}, which is not supported."
        ))
        .next("Export the database and import with `--dump`."));
    };
    // What PHP takes for true
    let is_set = std::env::var(variable).is_ok_and(|text| !text.is_empty() && text != "0");
    let chosen = &choice[if is_set { "then" } else { "else" }];
    Ok(Some(match from_environment(name, chosen)? {
        Some(present) => present,
        None => chosen.clone(),
    }))
}

/// The file of SQLite. The settings have an absolute path, and in a container it is another one
/// than here: then it is the file with the same end below the project.
fn sqlite_file(
    found: &Found,
    path: &std::path::Path,
    outside: &[std::path::PathBuf],
    findings: &mut Findings,
) -> Result<std::path::PathBuf, Error> {
    if path.is_file() {
        let real = crate::files::canonical(path)?;
        if outside.iter().any(|allowed| real.starts_with(allowed)) {
            return Ok(real);
        }
        return inside(&found.root, path).map_err(|error| {
            error.next("Allow it with `--outside` and the directory of the file.")
        });
    }
    let parts: Vec<_> = path
        .components()
        .filter(|part| matches!(part, std::path::Component::Normal(_)))
        .collect();
    for start in 1..parts.len().saturating_sub(1) {
        let candidate = found
            .root
            .join(parts[start..].iter().collect::<std::path::PathBuf>());
        if candidate.is_file() {
            let file = inside(&found.root, &candidate)?;
            findings.push(Finding::new(
                Area::Database,
                Severity::Note,
                relative(&found.root, &file),
                format!(
                    "is the database: the settings name {}, which does not exist on this machine",
                    path.display()
                ),
            ));
            return Ok(file);
        }
    }
    Err(Error::new(format!(
        "The database of the project, {}, does not exist on this machine.",
        path.display()
    ))
    .next("Copy the file to this place, or set the right path in a copy of the project."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn databases_from_the_environment() {
        let settings = |code: &str| {
            let source = format!("<?php\nreturn ['a' => {code}];");
            let value = php::read_settings(source.as_bytes()).unwrap();
            to_json(value.get("a").unwrap())
        };
        // Always set, and never set
        let (set, missing) = ("PATH", "IMPORT_TEST_NOT_SET");
        let path = std::env::var(set).unwrap();
        for (code, expected) in [
            ("'db'".to_string(), None),
            (format!("getenv('{set}')"), Some(path.as_str())),
            (format!("getenv('{set}') ?: 'db'"), Some(path.as_str())),
            (format!("getenv('{missing}') ?: 'db'"), Some("db")),
            (format!("$_ENV['{missing}'] ?? 'db'"), Some("db")),
        ] {
            let found = from_environment("host", &settings(&code)).unwrap();
            assert_eq!(found, expected.map(Json::from), "{code}");
        }
        for code in [
            "getenv('IMPORT_TEST_NOT_SET')",
            "$_ENV['IMPORT_TEST_NOT_SET']",
        ] {
            let error = from_environment("password", &settings(code)).unwrap_err();
            assert!(error.message.contains(missing), "{error}");
        }
    }
}
