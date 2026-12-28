//! `sys_log` entries of the DataHandler (`DataHandler::log()` through
//! `LogEntryRepository::writeLogEntryForBackendUser()`), the details formatting of
//! `LogDataTrait` and `RecordHistoryStore` writing `sys_history`.

use typo3_php::{Array, Value};

use crate::Error;
use crate::context::Ctx;
use crate::correlation_id::CorrelationId;
use crate::php;

/// `SysLog\Type`.
pub mod log_type {
    pub const DB: i64 = 1;
    pub const CACHE: i64 = 3;
}

/// `SysLog\Action\Database`.
pub mod action {
    pub const INSERT: i64 = 1;
    pub const UPDATE: i64 = 2;
    pub const DELETE: i64 = 3;
    pub const MOVE: i64 = 4;
    pub const CHECK: i64 = 5;
    pub const LOCALIZE: i64 = 6;
    pub const VERSIONIZE: i64 = 7;
    pub const DISCARD: i64 = 9;
}

/// `SysLog\Error`.
pub mod error {
    pub const MESSAGE: i64 = 0;
    pub const USER_ERROR: i64 = 1;
    pub const SYSTEM_ERROR: i64 = 2;
    pub const WARNING: i64 = 4;
}

/// `Type::toChannel()`.
fn channel(log_type: i64) -> &'static str {
    match log_type {
        1 => "content",
        2 => "file",
        5 => "php",
        6 => "site",
        255 => "user",
        _ => "default",
    }
}

/// `Type::toLevel()`.
fn level(log_type: i64, error: i64) -> &'static str {
    const LEVELS: [&str; 8] = [
        "emergency",
        "alert",
        "critical",
        "error",
        "warning",
        "notice",
        "info",
        "debug",
    ];
    let level = if log_type == 5 { "error" } else { "info" };
    let error_level = match error {
        1 | 4 => Some("warning"),
        2 => Some("error"),
        3 => Some("notice"),
        _ => None,
    };
    let rank = |name: &str| LEVELS.iter().position(|l| *l == name).unwrap_or(6);
    match error_level {
        Some(error_level) if rank(error_level) < rank(level) => error_level,
        _ => level,
    }
}

/// `LogEntryRepository::writeLogEntryForBackendUser()`: returns the uid of the entry.
#[allow(clippy::too_many_arguments)]
pub fn write_log_entry(
    ctx: &Ctx<'_>,
    log_type: i64,
    action: i64,
    error: i64,
    details: &str,
    data: &Array,
    table: &str,
    record_uid: i64,
    event_pid: i64,
) -> Result<i64, Error> {
    let mut data = data.clone();
    let original_user = ctx.user.original_user_id_when_in_switch_user_mode();
    if let Some(original_user) = original_user {
        data.insert("originalUser", original_user);
    }
    let log_data = if data.is_empty() {
        String::new()
    } else {
        php::json_encode(&Value::Array(data)).unwrap_or_default()
    };
    let mut row = Array::new();
    row.insert("userid", ctx.user.user_id().unwrap_or(0));
    row.insert("type", log_type);
    row.insert("channel", channel(log_type));
    row.insert("level", level(log_type, error));
    row.insert("action", action);
    row.insert("error", error);
    row.insert("details", details);
    row.insert("log_data", log_data);
    row.insert("tablename", table);
    row.insert("recuid", record_uid);
    row.insert("IP", ctx.log_ip.as_str());
    row.insert("tstamp", ctx.exec_time);
    row.insert("event_pid", event_pid);
    row.insert("workspace", ctx.user.workspace);
    let connection = ctx.db.connection;
    let types = [
        typo3_database::ParameterType::Integer,
        typo3_database::ParameterType::Integer,
        typo3_database::ParameterType::String,
        typo3_database::ParameterType::String,
        typo3_database::ParameterType::Integer,
        typo3_database::ParameterType::Integer,
        typo3_database::ParameterType::String,
        typo3_database::ParameterType::String,
        typo3_database::ParameterType::String,
        typo3_database::ParameterType::Integer,
        typo3_database::ParameterType::String,
        typo3_database::ParameterType::Integer,
        typo3_database::ParameterType::Integer,
        typo3_database::ParameterType::Integer,
    ];
    let bound: typo3_database::Row = row
        .iter()
        .zip(types)
        .map(|((key, value), binding)| (php::key_string(key), binding.bind(&php::to_db(value))))
        .collect();
    connection.insert("sys_log", &bound)?;
    Ok(connection.last_insert_id()?)
}

/// `LogDataTrait::formatLogDetailsStatic()`.
pub fn format_log_details(details: &str, substitutes: &Array) -> String {
    let arguments: Vec<Value> = substitutes.values().cloned().collect();
    let mut result = php::sprintf(details, &arguments).unwrap_or_else(|| details.to_string());
    if let Ok(matches) = typo3_php::pcre::preg_match_all(b"/{([A-z]+)}/", result.as_bytes()) {
        let bytes = result.as_bytes();
        let mut output = Vec::new();
        let mut last = 0;
        for found in &matches {
            let Some((start, end)) = found.span(0) else {
                continue;
            };
            output.extend_from_slice(&bytes[last..start]);
            let name = String::from_utf8_lossy(found.get(1).unwrap_or_default()).into_owned();
            match php::get(substitutes, &name).filter(|value| !value.is_null()) {
                Some(value) => output.extend_from_slice(&php::bytes(value)),
                None => output.extend_from_slice(&bytes[start..end]),
            }
            last = end;
        }
        output.extend_from_slice(&bytes[last..]);
        result = String::from_utf8_lossy(&output).into_owned();
    }
    result.replace("%s", "")
}

/// `RecordHistoryStore` actions.
pub mod history_action {
    pub const ADD: i64 = 1;
    pub const MODIFY: i64 = 2;
    pub const MOVE: i64 = 3;
    pub const DELETE: i64 = 4;
    pub const UNDELETE: i64 = 5;
}

/// `RecordHistoryStore` of the backend user: writes a `sys_history` row and returns its uid.
pub fn write_history(
    ctx: &Ctx<'_>,
    action: i64,
    table: &str,
    uid: i64,
    payload: Option<Array>,
    correlation_id: &CorrelationId,
) -> Result<i64, Error> {
    let workspace = ctx.user.workspace;
    let mut data = Array::new();
    data.insert("actiontype", action);
    data.insert("usertype", "BE");
    data.insert("userid", ctx.user.user_id().unwrap_or(0));
    let original_user = ctx.user.original_user_id_when_in_switch_user_mode();
    data.insert("originaluserid", original_user.unwrap_or(0));
    data.insert("tablename", table);
    data.insert("recuid", uid);
    data.insert("tstamp", ctx.exec_time);
    if let Some(mut payload) = payload {
        if workspace != 0 && action != history_action::DELETE && action != history_action::UNDELETE
        {
            payload.insert("workspace", workspace);
        }
        data.insert(
            "history_data",
            php::json_encode(&Value::Array(payload)).unwrap_or_default(),
        );
    }
    data.insert("workspace", workspace);
    let subject = php::md5(format!("{table}:{uid}").as_bytes());
    data.insert(
        "correlation_id",
        match correlation_id.subject() {
            Some(_) => correlation_id.to_string(),
            None => correlation_id.with_subject(&subject).to_string(),
        },
    );
    let connection = ctx.db.connection;
    connection.insert_typed("sys_history", &php::array_to_row(&data))?;
    Ok(connection.last_insert_id()?)
}
