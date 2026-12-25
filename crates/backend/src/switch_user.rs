//! `SwitchUserController`: an administrator continues as another user and returns.

use typo3_authentication::event::SwitchUserEvent;
use typo3_authentication::session::SetCookieBehavior;
use typo3_backend_utility::php::{get, get_string};
use typo3_frontend::Response;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::controller::json_response;
use crate::php::to_int;
use crate::routing::ReferenceType;
use crate::shell::json;
use crate::uri_builder::UriBuilder;

const RECENT_USERS_LIMIT: usize = 3;
const LOG_TYPE_LOGIN: i64 = 255;
const LOG_ACTION_SWITCH: i64 = 2;

fn refused() -> Response {
    json_response("{\"success\":false}", 200)
}

fn switched(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let url = UriBuilder::new(scope, request).build_uri_from_route(
        "main",
        &Array::new(),
        ReferenceType::AbsolutePath,
    )?;
    let data: Array = [("success", Value::Bool(true)), ("url", url.into())]
        .into_iter()
        .collect();
    Ok(json_response(&json(&data.into(), 0), 200))
}

/// The record of a user that may log in now.
fn target_user(scope: &Scope<'_>, uid: i64) -> Result<Option<Array>, Error> {
    let restrictions = typo3_database::Restrictions::default_container(scope.globals.access_time());
    let mut query = scope.database.query_builder(restrictions);
    let parameter = query.create_named_parameter(uid);
    let condition = query.expr().eq("uid", parameter);
    query
        .select(&["*"])
        .from("be_users", None)
        .and_where(condition);
    let row = query
        .fetch_one()
        .map_err(typo3_backend_utility::database_error)?;
    Ok(row.map(|row| typo3_authentication::row_to_array(&row)))
}

/// `generateListOfMostRecentSwitchedUsers()`.
fn recent_users(uc: &Array, target: i64) -> Array {
    let recent = match get(uc, "recentSwitchedToUsers") {
        Some(Value::Array(recent)) => recent.clone(),
        _ => Array::new(),
    };
    let mut others = recent.values().cloned().collect::<Vec<_>>();
    let known = others
        .iter()
        .position(|user| matches!(user, Value::Int(uid) if *uid == target));
    if let Some(known) = known {
        others.remove(known);
    }
    std::iter::once(Value::Int(target))
        .chain(others)
        .take(RECENT_USERS_LIMIT)
        .collect()
}

/// `switchUserAction()`.
pub(crate) fn switch_user_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let target = request
        .body
        .as_ref()
        .and_then(|body| body.get(&Key::from("targetUser")))
        .map_or(0, to_int);
    let ctx = scope.auth();
    {
        let mut user = scope.user.borrow_mut();
        let user = user.as_mut().expect("backend user");
        if target == 0
            || !user.is_admin()
            || user.user_id() == Some(target)
            || user.original_user_id_when_in_switch_user_mode().is_some()
        {
            return Ok(refused());
        }
        let Some(record) = target_user(scope, target)? else {
            return Ok(refused());
        };
        if scope.instance.packages.is_active("beuser") {
            user.uc
                .insert("startModuleOnFirstLogin", "backend_user_management");
        }
        let recent = recent_users(&user.uc, target);
        user.uc.insert("recentSwitchedToUsers", recent);
        user.write_uc(&ctx)?;
        let name = user.user_field("username").cloned();
        user.writelog(
            &ctx,
            LOG_TYPE_LOGIN,
            LOG_ACTION_SWITCH,
            0,
            "User %s switched to user %s (be_users:%s)",
            vec![
                name.unwrap_or_else(|| "".into()),
                get_string(&record, "username").into(),
                target.into(),
            ],
        )?;
        let original = user.user_id().unwrap_or(0);
        user.session.set("backuserid", original.into());
        user.session = scope
            .session_manager()
            .hand_over_session(&user.session, target)?;
        user.set_cookie = SetCookieBehavior::Send;
        ctx.events.dispatch(|| SwitchUserEvent {
            session_id: user.session.identifier().to_string(),
            target_user: record.clone(),
            current_user: user.user.clone().unwrap_or_default(),
        })?;
    }
    switched(scope, request)
}

/// `exitSwitchUserAction()`.
pub(crate) fn exit_switch_user_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    {
        let mut user = scope.user.borrow_mut();
        let user = user.as_mut().expect("backend user");
        let Some(original) = user.original_user_id_when_in_switch_user_mode() else {
            return Ok(refused());
        };
        user.session.set("backuserid", Value::Null);
        user.session = scope
            .session_manager()
            .hand_over_session(&user.session, original)?;
        user.set_cookie = SetCookieBehavior::Send;
    }
    switched(scope, request)
}
