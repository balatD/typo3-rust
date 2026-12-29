//! `crates/backend/oracle/Extensions/rust_oracle_tsconfig` in Rust.

use typo3_extbase::mvc::{Response, RouteContext};
use typo3_extbase::{Error, Extension, Result};
use typo3_php::{Array, Key, Value};
use typo3_resource::user::BackendUserData;

pub fn extension() -> Extension {
    Extension::new("rust_oracle_tsconfig").backend_route(
        "TYPO3\\CMS\\RustOracleTsconfig\\UserController::showAction",
        show,
    )
}

fn show(context: &RouteContext) -> Result<Response> {
    let user = context.user()?;
    let get = |array: &Array, name: &str| array.get(&Key::from(name)).cloned();
    let ts_config = user.cached_ts_config().cloned().unwrap_or_default();
    let ts_config = match get(&context.request.query_params, "all") {
        Some(_) => Value::Array(ts_config),
        None => get(&ts_config, "oracle.").unwrap_or(Value::Null),
    };
    let data = |name: &str| Value::from(user.group_data.get(name).unwrap_or_default());
    let log = user.ts_config_reports().iter().map(|report| {
        // The levels of the original
        let level = match report.contains(" contains a constant ") {
            true => "notice",
            false => "error",
        };
        Value::from(format!("{level}: {report}"))
    });
    let groups = user.user_groups_uid.iter().map(|uid| Value::Int(*uid));
    let files = typo3_resource::user::file_permissions(&BackendUserData {
        admin: user.is_admin(),
        file_permissions: user
            .group_data
            .get("file_permissions")
            .unwrap_or_default()
            .into(),
        ts_config: user.cached_ts_config().cloned().unwrap_or_default(),
        ..BackendUserData::default()
    });
    let files: Array = files
        .into_iter()
        .map(|(name, is_allowed)| (name, Value::Bool(is_allowed)))
        .collect();
    let answer: Array = [
        (
            "user",
            user.user_field("username").cloned().unwrap_or(Value::Null),
        ),
        ("tsConfig", ts_config),
        ("groups", groups.collect::<Array>().into()),
        ("webmounts", data("webmounts")),
        ("isAdmin", user.is_admin().into()),
        ("fields", data("non_exclude_fields")),
        ("modify", data("tables_modify")),
        ("files", files.into()),
        ("log", log.collect::<Array>().into()),
    ]
    .into_iter()
    .collect();
    let json = typo3_php::format::json_encode(&answer.into(), 1 | 2 | 4 | 8 | 64);
    let json = json.ok_or_else(|| Error::unsupported("JSON"))?;
    Ok(Response::new("application/json; charset=utf-8", json))
}
