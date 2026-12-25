//! `typo3-rust routes` and `typo3-rust config show`: what the server works with.

use serde_json::{Map, Value as Json, json};
use typo3_project::files::failed;
use typo3_project::{Error, Project};
use typo3_server::environment::{load_environment, to_json};

use crate::ui::{self, Color, ui};

fn environment(project: &Project) -> Result<Json, Error> {
    project.check_exists()?;
    load_environment(&project.config()).map_err(|error| Error::new(error.to_string()))
}

/// The routes of the backend and the base addresses of the sites.
pub fn routes(project: &Project, filter: Option<&str>) -> Result<(), Error> {
    let environment = environment(project)?;
    let filter = filter.unwrap_or_default().to_lowercase();
    let is_wanted = |texts: [&str; 2]| {
        texts
            .iter()
            .any(|text| text.to_lowercase().contains(&filter))
    };
    let mut routes: Vec<(String, String, String)> = Vec::new();
    for (site, base) in sites(project)? {
        if is_wanted([&site, &base]) {
            routes.push((base, format!("site {site}"), "GET, POST".into()));
        }
    }
    for (name, route) in environment["routes"].as_object().into_iter().flatten() {
        let path = route["path"].as_str().unwrap_or_default();
        let address = format!("/typo3{path}");
        if !is_wanted([name, &address]) {
            continue;
        }
        let methods: Vec<&str> = route["methods"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Json::as_str)
            .collect();
        routes.push((address, name.clone(), methods.join(", ")));
    }
    if routes.is_empty() {
        ui::note(&format!("No route contains \"{filter}\"."));
    }
    let out = ui().out;
    let width = routes.iter().map(|(path, ..)| path.chars().count()).max();
    let width = width.unwrap_or(0).min(60);
    let lines: Vec<String> = routes
        .iter()
        .map(|(path, name, methods)| {
            let path = out.paint(Color::Highlight, &format!("{path:<width$}"));
            let line = format!("  {path}  {name}  {}", out.paint(Color::Muted, methods));
            line.trim_end().to_string()
        })
        .collect();
    let routes: Vec<Json> = routes
        .iter()
        .map(|(path, name, methods)| json!({"path": path, "name": name, "methods": methods}))
        .collect();
    ui::result(json!({"routes": routes}), &lines.join("\n"));
    Ok(())
}

/// The names of the sites with the base of each language.
fn sites(project: &Project) -> Result<Vec<(String, String)>, Error> {
    let directory = project.instance.join("typo3conf/sites");
    let mut names: Vec<_> = std::fs::read_dir(&directory)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    let mut sites = Vec::new();
    for name in names {
        let path = directory.join(&name).join("config.yaml");
        let Ok(content) = std::fs::read_to_string(&path) else {
            continue;
        };
        let site = typo3_site::yaml::parse(&content, false)
            .map_err(|error| format!("{}: {}", path.display(), error.message))?;
        let site = to_json(&site);
        let base = site["base"].as_str().unwrap_or("/");
        let mut bases = vec![base.to_string()];
        for language in site["languages"].as_array().into_iter().flatten() {
            let own = language["base"].as_str().unwrap_or("/");
            let whole = match own.contains("//") {
                true => own.to_string(),
                false => format!(
                    "{}/{}",
                    base.trim_end_matches('/'),
                    own.trim_start_matches('/')
                ),
            };
            if !bases.contains(&whole) {
                bases.push(whole);
            }
        }
        sites.extend(bases.into_iter().map(|base| (name.clone(), base)));
    }
    Ok(sites)
}

/// The settings of the site, or a part of the whole configuration.
pub fn config(project: &Project, path: Option<&str>) -> Result<(), Error> {
    let environment = environment(project)?;
    let value = match path {
        Some(path) => at(&environment["confVars"], path)?,
        None => {
            let path = project.instance.join("typo3conf/system/settings.yaml");
            let content = std::fs::read_to_string(&path).map_err(failed(&path))?;
            let settings = typo3_site::yaml::parse(&content, false)
                .map_err(|error| format!("{}: {}", path.display(), error.message))?;
            to_json(&settings)
        }
    };
    let last = path
        .unwrap_or_default()
        .rsplit('.')
        .next()
        .unwrap_or_default();
    let value = without_secrets(last, &value);
    let mut lines = Vec::new();
    flatten(path.unwrap_or_default(), &value, &mut lines);
    let out = ui().out;
    let lines: Vec<String> = lines
        .iter()
        .map(|(path, value)| {
            format!(
                "  {} {value}",
                out.paint(Color::Highlight, &format!("{path}:"))
            )
        })
        .collect();
    ui::result(value, &lines.join("\n"));
    Ok(())
}

fn at(conf: &Json, path: &str) -> Result<Json, Error> {
    let mut value = conf;
    for part in path.split('.') {
        let next = match value {
            Json::Object(entries) => entries.get(part),
            Json::Array(list) => part.parse().ok().and_then(|index: usize| list.get(index)),
            _ => None,
        };
        value = next.ok_or_else(|| {
            let known: Vec<&str> = match value {
                Json::Object(entries) => entries.keys().map(String::as_str).take(30).collect(),
                _ => Vec::new(),
            };
            Error::new(format!("There is no `{part}` in the configuration."))
                .next(format!("There are: {}", known.join(", ")))
        })?;
    }
    Ok(value.clone())
}

/// What is shown instead of a secret.
const HIDDEN: &str = "(hidden)";

/// Whether a setting with this name is secret.
fn is_secret(name: &str) -> bool {
    let name = name.to_lowercase().replace(['_', '-'], "");
    let words = [
        "password",
        "passwd",
        "secret",
        "token",
        "apikey",
        "encryptionkey",
        "privatekey",
        "accesskey",
        "credential",
        "dsn",
        "salt",
        "passphrase",
    ];
    // The name of a policy
    name != "passwordpolicy" && words.iter().any(|word| name.contains(word))
}

fn without_secrets(name: &str, value: &Json) -> Json {
    match value {
        Json::Object(entries) => entries
            .iter()
            .map(|(name, value)| (name.clone(), without_secrets(name, value)))
            .collect::<Map<_, _>>()
            .into(),
        Json::Array(list) => list
            .iter()
            .map(|value| without_secrets(name, value))
            .collect(),
        Json::String(text) if !text.is_empty() && (is_secret(name) || has_login(text)) => {
            HIDDEN.into()
        }
        Json::Number(_) if is_secret(name) => HIDDEN.into(),
        value => value.clone(),
    }
}

/// An address such as "smtp://user:password@host".
fn has_login(text: &str) -> bool {
    text.split_once("://").is_some_and(|(_, rest)| {
        let host = rest.split('/').next().unwrap_or_default();
        host.contains('@')
    })
}

fn flatten(path: &str, value: &Json, lines: &mut Vec<(String, String)>) {
    let below = |name: &str| match path.is_empty() {
        true => name.to_string(),
        false => format!("{path}.{name}"),
    };
    match value {
        Json::Object(entries) if !entries.is_empty() => {
            for (name, value) in entries {
                flatten(&below(name), value, lines);
            }
        }
        Json::Array(list) if !list.is_empty() => {
            for (index, value) in list.iter().enumerate() {
                flatten(&below(&index.to_string()), value, lines);
            }
        }
        value => lines.push((path.to_string(), value.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_hidden() {
        let conf = json!({
            "SYS": {"encryptionKey": "abc", "sitename": "Mine", "passwordPolicies": {"default": {"minimum": 8}}},
            "BE": {"passwordPolicy": "default", "installToolPassword": "$argon2i$x", "passwordHashing": {"className": "Argon"}},
            "MAIL": {"transport_smtp_password": "x", "dsn": "smtp://me:x@host", "other": "https://me:x@host/a", "url": "https://host/a@b"},
            "EXTENSIONS": {"shop": {"api_key": 42, "tokens": ["a", "b"], "empty_secret": ""}},
        });
        let shown = without_secrets("", &conf);
        let text = shown.to_string();
        for secret in ["abc", "argon2i", "me:x", "42", "\"a\""] {
            assert!(!text.contains(secret), "{secret}: {text}");
        }
        assert_eq!(shown["SYS"]["sitename"], "Mine");
        assert_eq!(
            shown["SYS"]["passwordPolicies"],
            conf["SYS"]["passwordPolicies"]
        );
        assert_eq!(shown["BE"]["passwordPolicy"], "default");
        assert_eq!(
            shown["BE"]["passwordHashing"],
            conf["BE"]["passwordHashing"]
        );
        assert_eq!(shown["MAIL"]["url"], conf["MAIL"]["url"]);
        assert_eq!(shown["EXTENSIONS"]["shop"]["empty_secret"], "");
    }

    #[test]
    fn a_part_of_the_configuration() {
        let conf = json!({"SYS": {"a": [{"b": 1}]}});
        assert_eq!(at(&conf, "SYS.a.0.b").unwrap(), 1);
        let error = at(&conf, "SYS.x").unwrap_err();
        assert_eq!(error.next.as_deref(), Some("There are: a"));
        let mut lines = Vec::new();
        flatten("", &conf, &mut lines);
        assert_eq!(lines, [("SYS.a.0.b".to_string(), "1".to_string())]);
    }
}
