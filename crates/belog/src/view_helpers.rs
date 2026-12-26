//! The ViewHelpers of the list (`TYPO3\CMS\Belog\ViewHelpers`).

use std::rc::Rc;

use typo3_database::Value as DbValue;
use typo3_datahandler::php::string as to_string;
use typo3_fluid::view_helper::{ArgumentDefinition, ArgumentDefinitions};
use typo3_fluid::{Exception, Invocation, Result, ViewHelper};
use typo3_fluid_typo3::Services;
use typo3_fluid_typo3::php::to_int;
use typo3_php::format::FormatArguments;
use typo3_php::{Array, Key, Value};

use crate::class;

fn required(arguments: &mut ArgumentDefinitions, name: &str, kind: &str, text: &str) -> Result<()> {
    arguments.register(ArgumentDefinition::new(name, kind, text).required())?;
    Ok(())
}

/// The field of a record that is not deleted.
fn field_of(this: &Invocation, table: &str, field: &str, uid: i64) -> Result<String> {
    let services: Rc<Services> = Services::of(&this.rendering_context())?;
    let connection = services
        .connection
        .as_ref()
        .ok_or_else(|| Exception::new("RuntimeException", "The log needs the database", 0))?;
    let rows = connection
        .fetch_all(
            &format!(
                "SELECT {} FROM {} WHERE uid = :uid AND deleted = 0",
                connection.quote_identifier(field),
                connection.quote_identifier(table)
            ),
            &[(":uid".into(), DbValue::Int(uid))],
        )
        .map_err(|error| Exception::new("RuntimeException", error.message, error.code as i64))?;
    Ok(match rows.first().and_then(|row| row.get(field)) {
        Some(DbValue::Text(value)) => value.clone(),
        _ => String::new(),
    })
}

/// `belog:username`: empty for unknown users.
pub(crate) struct Username;

impl ViewHelper for Username {
    fn class_name(&self) -> &str {
        class!("ViewHelpers\\UsernameViewHelper")
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        required(arguments, "uid", "int", "Uid of the user")
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let uid = to_int(&this.argument("uid"));
        field_of(this, "be_users", "username", uid).map(Value::from)
    }
}

/// `belog:workspaceTitle`; without EXT:workspaces there is only the live workspace.
pub(crate) struct WorkspaceTitle;

impl ViewHelper for WorkspaceTitle {
    fn class_name(&self) -> &str {
        class!("ViewHelpers\\WorkspaceTitleViewHelper")
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        required(arguments, "uid", "int", "UID of the workspace")
    }

    fn render(&self, _: &Invocation) -> Result<Value> {
        Err(typo3_fluid_typo3::unsupported("the log of workspaces"))
    }
}

/// `belog:formatDetails`: the message with its substitutions; the template escapes it.
pub(crate) struct FormatDetails;

impl ViewHelper for FormatDetails {
    fn class_name(&self) -> &str {
        class!("ViewHelpers\\FormatDetailsViewHelper")
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        required(
            arguments,
            "logEntry",
            "array",
            "Log entry instance to be rendered",
        )
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let Value::Array(entry) = this.argument("logEntry") else {
            return Err(Exception::new("TypeError", "The log entry is missing", 0));
        };
        let mut substitutes = match entry.get(&Key::from("logData")) {
            Some(Value::Array(data)) => data.clone(),
            _ => Array::new(),
        };
        // only the names of files, not their folders
        if entry.get(&Key::from("type")).map(to_int) == Some(2) {
            substitutes = substitutes
                .iter()
                .map(|(key, value)| (key.clone(), Value::from(basename(&to_string(value)))))
                .collect();
        }
        let details = entry
            .get(&Key::from("details"))
            .map(to_string)
            .unwrap_or_default();
        Ok(Value::from(format_details(&details, &substitutes)))
    }
}

/// `PathUtility::basename()`.
fn basename(path: &str) -> String {
    let path = path.trim_end_matches('/');
    path.rsplit('/').next().unwrap_or_default().to_string()
}

/// `sprintf()`, the text as it is where PHP throws.
pub(crate) fn sprintf(text: &str, values: &[Value]) -> String {
    let formatted = typo3_php::format::sprintf(
        text.as_bytes(),
        values,
        FormatArguments::Array,
        &mut typo3_php::Warnings(&mut Vec::new()),
    );
    match formatted {
        Ok(text) => String::from_utf8_lossy(&text).into_owned(),
        Err(_) => text.to_string(),
    }
}

/// `LogDataTrait::formatLogDetailsStatic()`.
fn format_details(details: &str, substitutes: &Array) -> String {
    let values: Vec<Value> = substitutes.values().cloned().collect();
    let text = sprintf(details, &values);
    let mut out = String::new();
    let mut rest = text.as_str();
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        // the characters of "[A-z]", which are more than letters
        let length = rest[1..]
            .bytes()
            .take_while(|c| (b'A'..=b'z').contains(c))
            .count();
        let is_placeholder = length > 0 && rest.as_bytes().get(length + 1) == Some(&b'}');
        if !is_placeholder {
            out.push('{');
            rest = &rest[1..];
            continue;
        }
        let name = &rest[1..=length];
        match substitutes
            .get(&Key::from(name))
            .filter(|value| !value.is_null())
        {
            Some(value) => out.push_str(&to_string(value)),
            None => out.push_str(&rest[..length + 2]),
        }
        rest = &rest[length + 2..];
    }
    out.push_str(rest);
    out.replace("%s", "")
}
