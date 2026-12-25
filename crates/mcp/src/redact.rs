//! What must not reach an assistant. For records and settings there are lists of what may be shown,
//! not of what is hidden; names that sound like secrets are left out in addition.

use serde_json::{Map, Value as Json, json};
use typo3_database::{Row, Value as DbValue};

/// Tables without TCA are never shown; of these only the columns here.
const USER_TABLES: [(&str, &[&str]); 5] = [
    ("be_users", &["uid", "username", "admin", "disable"]),
    ("be_groups", &["uid", "title", "hidden", "description"]),
    ("fe_groups", &["uid", "pid", "title", "hidden"]),
    ("fe_users", &[]),
    ("sys_file_storage", &["uid", "name", "driver", "is_public"]),
];

/// The part of `TYPO3_CONF_VARS` an assistant may see although it is a text of this instance.
const SETTINGS: [&str; 14] = [
    "SYS.sitename",
    "SYS.trustedHostsPattern",
    "SYS.phpTimeZone",
    "SYS.systemLocale",
    "SYS.ddmmyy",
    "SYS.hhmm",
    "GFX.processor",
    "GFX.processor_path",
    "MAIL.transport",
    "BE.cookieName",
    "FE.cookieName",
    "BE.loginSecurityLevel",
    "BE.passwordPolicy",
    "FE.passwordPolicy",
];

pub const HIDDEN: &str = "(not shown)";

/// Whether a key names a secret, such as "apiKey" or "smtp_password".
pub fn is_secret(name: &str) -> bool {
    let name = name.to_ascii_lowercase().replace(['_', '-', '.', ' '], "");
    let parts = [
        "password",
        "passwd",
        "passphrase",
        "secret",
        "token",
        "credential",
        "apikey",
        "privatekey",
        "accesskey",
        "encryptionkey",
        "licensekey",
        "authkey",
        "dsn",
        "salt",
        "smtpuser",
        "bearer",
    ];
    parts.iter().any(|part| name.contains(part)) || ["pw", "pass", "pwd", "pin"].contains(&&*name)
}

/// Whether records of a table can be shown at all.
pub fn is_readable(tca: &typo3_core::Tca, table: &str) -> bool {
    let columns = USER_TABLES.iter().find(|(name, _)| *name == table);
    tca.has(table) && columns.is_none_or(|(_, columns)| !columns.is_empty())
}

/// The fields of a record that may be shown and are not empty. Texts are cut after `length`.
pub fn record(tca: &typo3_core::Tca, table: &str, row: &Row, length: usize) -> Json {
    let allowed = USER_TABLES.iter().find(|(name, _)| *name == table);
    let definition = tca.table(table).unwrap_or(&Json::Null);
    let mut record = Map::new();
    for (name, value) in row {
        let config = &definition["columns"][name]["config"];
        let is_shown = match allowed {
            Some((_, columns)) => columns.contains(&name.as_str()),
            None => ["uid", "pid"].contains(&name.as_str()) || config.is_object(),
        };
        if !is_shown || config["type"] == "password" || is_secret(name) {
            continue;
        }
        let value = match value {
            DbValue::Null | DbValue::Blob(_) => continue,
            DbValue::Int(0) if name != "pid" => continue,
            DbValue::Int(value) => json!(value),
            DbValue::Float(value) => json!(value),
            DbValue::Text(text) if text.is_empty() || (text == "0" && name != "pid") => continue,
            DbValue::Text(text) => json!(cut(text, length)),
        };
        record.insert(name.clone(), value);
    }
    record.into()
}

/// The first characters of a text, with the length of the whole.
pub fn cut(text: &str, length: usize) -> String {
    let count = text.chars().count();
    if count <= length {
        return text.to_string();
    }
    let start: String = text.chars().take(length).collect();
    format!("{start}… ({count} characters)")
}

/// A value of `TYPO3_CONF_VARS` as text, `HIDDEN` unless it is known to be harmless: a number or
/// switch, the default of TYPO3, a file or class name, or one of `SETTINGS`.
pub fn setting(path: &str, value: &Json, default: Option<&Json>) -> String {
    let has_secret_name = path.split('.').any(is_secret);
    let text = match value {
        Json::String(text) => text.clone(),
        other => other.to_string(),
    };
    let is_name = |text: &str| {
        text.starts_with("EXT:")
            || text.starts_with("LLL:EXT:")
            || (text.contains('\\')
                && text
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "\\_:->".contains(c)))
    };
    let is_harmless = match value {
        Json::String(text) if text.is_empty() => return text.clone(),
        Json::String(_) => default == Some(value) || SETTINGS.contains(&path) || is_name(&text),
        _ => true,
    };
    match is_harmless && (!has_secret_name || default == Some(value)) {
        true => text,
        false => HIDDEN.into(),
    }
}

/// A site configuration or another file of the project without its secrets.
pub fn file(value: Json) -> Json {
    match value {
        Json::Object(map) => map
            .into_iter()
            .map(|(key, value)| {
                let value = match is_secret(&key) && !value.is_object() && !value.is_array() {
                    true => HIDDEN.into(),
                    false => file(value),
                };
                (key, value)
            })
            .collect::<Map<_, _>>()
            .into(),
        Json::Array(list) => list.into_iter().map(file).collect(),
        Json::String(text) => without_credentials(&text).into(),
        other => other,
    }
}

/// `https://name:password@host/` without the part before the host.
fn without_credentials(text: &str) -> String {
    let Some((scheme, rest)) = text.split_once("://") else {
        return text.to_string();
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    match rest[..end].rfind('@') {
        Some(at) => format!("{scheme}://{}", &rest[at + 1..]),
        None => text.to_string(),
    }
}

/// A line of a log or an error without addresses of people and without the values of secrets.
pub fn line(text: &str) -> String {
    let is_separator = |c: char| c.is_whitespace() || "\"'<>()[]{},;".contains(c);
    let mut result = String::new();
    let mut hides_next = false;
    for part in text.split_inclusive(is_separator) {
        let word = part.trim_end_matches(is_separator);
        let end = &part[word.len()..];
        if word.is_empty() {
            result += end;
            continue;
        }
        let shown = match word {
            _ if hides_next => HIDDEN.into(),
            word => masked(word),
        };
        let label = word.trim_end_matches([':', '=']);
        let is_scheme = ["bearer", "basic"].contains(&&*word.to_ascii_lowercase());
        let is_label = label.len() < word.len()
            && (is_secret(label)
                || ["authorization", "cookie", "set-cookie"]
                    .contains(&&*label.to_ascii_lowercase()));
        hides_next = is_scheme || (!hides_next && is_label);
        result += &shown;
        result += end;
    }
    result
}

fn masked(word: &str) -> String {
    let is_mail = word
        .split_once('@')
        .is_some_and(|(name, host)| !name.is_empty() && host.contains('.'));
    // Also with a port
    let address = word.trim_end_matches(['.', ':']);
    let host = match address.rsplit_once(':') {
        Some((host, port)) if host.contains('.') && port.parse::<u16>().is_ok() => host,
        _ => address,
    };
    let is_address = host
        .parse::<std::net::IpAddr>()
        .is_ok_and(|address| !address.is_loopback() && !address.is_unspecified());
    if is_address {
        return "(address)".into();
    }
    if is_mail && !word.contains("://") {
        return "(e-mail)".into();
    }
    // `?token=…&password=…` and `password=…`
    let mut shown = String::new();
    for part in without_credentials(word).split_inclusive(['&', '?']) {
        match part.split_once('=') {
            Some((name, value)) if is_secret(name) && !value.is_empty() => {
                let end = if value.ends_with('&') { "&" } else { "" };
                shown += &format!("{name}={HIDDEN}{end}");
            }
            _ => shown += part,
        }
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_secrets() {
        for name in [
            "encryptionKey",
            "password",
            "transport_smtp_password",
            "transport_smtp_username_token",
            "apiKey",
            "API_KEY",
            "client_secret",
            "accessToken",
            "dsn",
            "pin",
            "transport_dsn",
            "smtp_user",
        ] {
            assert!(is_secret(name), "{name}");
        }
        for name in [
            "title", "sorting", "passage", "keywords", "monkey", "spinner",
        ] {
            assert!(!is_secret(name), "{name}");
        }
    }

    #[test]
    fn only_harmless_settings_are_shown() {
        let default = json!("abc");
        for (path, value, default, shown) in [
            ("SYS.encryptionKey", json!("0123"), Some(json!("")), HIDDEN),
            (
                "SYS.sitename",
                json!("My site"),
                Some(json!("New TYPO3 site")),
                "My site",
            ),
            (
                "SYS.something",
                default.clone(),
                Some(default.clone()),
                "abc",
            ),
            ("SYS.something", json!("def"), Some(default.clone()), HIDDEN),
            ("EXTENSIONS.shop.account", json!("12-345"), None, HIDDEN),
            ("EXTENSIONS.shop.enabled", json!(true), None, "true"),
            ("EXTENSIONS.shop.pin", json!(1234), None, HIDDEN),
            (
                "RTE.Presets.mine",
                json!("EXT:mine/a.yaml"),
                None,
                "EXT:mine/a.yaml",
            ),
            (
                "EXTCONF.a.class",
                json!("Vendor\\Shop\\A"),
                None,
                "Vendor\\Shop\\A",
            ),
            ("EXTCONF.a.class", json!("DOMAIN\\user pass"), None, HIDDEN),
            (
                "MAIL.transport_smtp_server",
                json!("mail.example.com:25"),
                None,
                HIDDEN,
            ),
        ] {
            assert_eq!(setting(path, &value, default.as_ref()), shown, "{path}");
        }
    }

    #[test]
    fn files_without_secrets() {
        let given = json!({"base": "https://me:secret@example.com/?a@b", "settings": {"apiKey": "x", "title": "a@b"}, "list": [{"token": 1}]});
        let shown = json!({"base": "https://example.com/?a@b", "settings": {"apiKey": HIDDEN, "title": "a@b"}, "list": [{"token": HIDDEN}]});
        assert_eq!(file(given), shown);
    }

    #[test]
    fn lines_without_addresses_and_secrets() {
        for (given, shown) in [
            (
                "GET / from 203.0.113.7:5123 done",
                "GET / from (address) done",
            ),
            ("2001:db8::1 asked", "(address) asked"),
            ("listens on 127.0.0.1:8080", "listens on 127.0.0.1:8080"),
            ("mail to <jo@example.com>", "mail to <(e-mail)>"),
            (
                "GET /typo3/a?token=abc&id=1",
                "GET /typo3/a?token=(not shown)&id=1",
            ),
            ("password: abc def", "password: (not shown) def"),
            (
                "Authorization: Bearer abc",
                "Authorization: (not shown) (not shown)",
            ),
            ("at 12:30:01 it was 14.3.13", "at 12:30:01 it was 14.3.13"),
            ("Class \\A::b() failed", "Class \\A::b() failed"),
        ] {
            assert_eq!(line(given), shown);
        }
    }
}
