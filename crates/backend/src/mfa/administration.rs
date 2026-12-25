//! `MfaAjaxController`: administrators deactivate the providers of others.

use typo3_authentication::mfa::{Properties, Provider, UserProviders};
use typo3_authentication::user::row_to_array;
use typo3_database::{Restriction, Restrictions};
use typo3_frontend::Response;
use typo3_php::{Array, Value};

use super::{LABELS, body_parameter, parameter, sprintf};
use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::php::{path, to_int, to_string};
use crate::shell::Shell;

/// `setBeUserByUid()` of a user who is not deleted.
pub(crate) fn user_record(
    scope: &Scope<'_>,
    table: &str,
    uid: i64,
) -> Result<Option<Array>, Error> {
    let mut restrictions = Restrictions::default();
    restrictions.add(Restriction::Deleted);
    // Website users elsewhere are only found when their storage page does not matter.
    let check_pid = path(&scope.instance.frontend, &["checkFeUserPid"]);
    if table == "be_users" || check_pid.is_none_or(Value::to_bool) {
        restrictions.add(Restriction::PageIdList {
            table_names: vec![table.to_owned()],
            page_ids: vec![0],
        });
    }
    let mut query = scope.database.query_builder(restrictions);
    let parameter = query.create_named_parameter(uid);
    let condition = query.expr().eq("uid", &parameter);
    query.select(&["*"]).from(table, None).and_where(condition);
    let row = query
        .fetch_one()
        .map_err(typo3_authentication::database::database_error)?;
    Ok(row.as_ref().map(row_to_array))
}

/// `isAllowedToPerformAction()`: administrators, for system maintainers only maintainers.
pub(crate) fn is_allowed(scope: &Scope<'_>, table: &str, user: Option<&Array>) -> bool {
    let ctx = scope.auth();
    let current = scope.user.borrow();
    let Some(current) = current.as_ref().filter(|current| current.is_admin()) else {
        return false;
    };
    let field = |name: &str| {
        user.and_then(|user| user.get(&name.into()))
            .map_or(0, to_int)
    };
    // `isSystemMaintainer(true)`: only those of the setting
    let is_maintainer = match path(ctx.system, &["systemMaintainers"]) {
        Some(Value::Array(maintainers)) => {
            field("admin") & 1 == 1 && maintainers.values().any(|uid| to_int(uid) == field("uid"))
        }
        _ => false,
    };
    table != "be_users" || !is_maintainer || current.is_system_maintainer(&ctx)
}

pub(crate) fn handle_request(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let table = body_parameter(request, "tableName");
    let table = ["be_users", "fe_users"]
        .into_iter()
        .find(|known| *known == table);
    let uid = to_int(&body_parameter(request, "userId").into());
    let is_known = parameter(request, "action", "") == "deactivate" && uid != 0;
    let Some(table) = table.filter(|_| is_known) else {
        return respond(&shell, false, "invalidRequest", &[], None);
    };
    let user = user_record(scope, table, uid)?;
    if !is_allowed(scope, table, user.as_ref()) {
        return respond(&shell, false, "insufficientPermissions", &[], None);
    }
    let mut user = user.unwrap_or_default();
    let name = user.get(&"username".into()).map(to_string);
    let name = name.unwrap_or_default();
    let active = Provider::active(&Properties::of(&user));
    let ctx = scope.auth();
    let mut deactivate = |provider| {
        let user = &mut user;
        let ctx = &ctx;
        UserProviders { ctx, user, table }.deactivate(provider)
    };
    let identifier = body_parameter(request, "provider");
    let (is_done, label, arguments) = if identifier.is_empty() {
        for provider in &active {
            deactivate(*provider)?;
        }
        if active.is_empty() {
            (false, "deactivate.providersNotDeactivated", Vec::new())
        } else {
            (true, "deactivate.providersDeactivated", vec![name])
        }
    } else if let Some(provider) = Provider::from_identifier(&identifier) {
        let title = shell.sl(&provider.label("title"))?;
        if active.contains(&provider) && deactivate(provider)? {
            (true, "deactivate.providerDeactivated", vec![title, name])
        } else {
            (false, "deactivate.providerNotDeactivated", vec![title])
        }
    } else {
        (false, "deactivate.providerNotFound", vec![identifier])
    };
    let remaining = Provider::active(&Properties::of(&user)).len();
    respond(&shell, is_done, label, &arguments, Some(remaining))
}

/// `getResponseData()`.
fn respond(
    shell: &Shell<'_, '_>,
    is_done: bool,
    label: &str,
    arguments: &[String],
    remaining: Option<usize>,
) -> Result<Response, Error> {
    let text = shell.sl(&format!("{LABELS}ajax.{label}"))?;
    let outcome = if is_done { "success" } else { "error" };
    let arguments: Vec<Value> = arguments.iter().map(|text| text.as_str().into()).collect();
    let message: Array = [
        ("severity", Value::Int(0)),
        (
            "title",
            shell.sl(&format!("{LABELS}ajax.{outcome}"))?.into(),
        ),
        ("message", sprintf(&text, &arguments).into()),
        ("storeInSession", false.into()),
    ]
    .into_iter()
    .collect();
    let messages: Array = [Value::Array(message)].into_iter().collect();
    let mut payload: Array = [
        ("success", is_done.into()),
        ("status", Value::Array(messages)),
    ]
    .into_iter()
    .collect();
    if let Some(remaining) = remaining {
        payload.insert("remaining", remaining as i64);
    }
    let json = crate::shell::json(&Value::Array(payload), 0);
    Ok(crate::controller::json_response(&json, 200))
}
