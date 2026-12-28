//! `RecordHistoryRollbackController`: undoes what the notification about a changed slug offers.

use typo3_authentication::php::{to_int, to_string};
use typo3_database::{Order, QueryBuilder, Restrictions};
use typo3_datahandler::CorrelationId;
use typo3_extbase::mvc::{Response, RouteContext};
use typo3_extbase::{Error, Result};
use typo3_php::array::ArrayPath;
use typo3_php::format::{
    JSON_HEX_AMP, JSON_HEX_APOS, JSON_HEX_QUOT, JSON_HEX_TAG, JSON_UNESCAPED_SLASHES,
};
use typo3_php::{Array, Value};

use crate::permission::with_all_permissions;

const LABELS: &str = "LLL:EXT:redirects/Resources/Private/Language/locallang_slug_service.xlf:";

/// `revertCorrelation()`.
pub(crate) fn revert_correlation(context: &RouteContext) -> Result<Response> {
    let body = context.request.parsed_body.clone().unwrap_or_default();
    let ids = match body.at(&["correlation_ids"]) {
        None | Some(Value::Null) => Array::new(),
        Some(Value::Array(ids)) => ids.clone(),
        Some(_) => return Err(type_error("the correlation ids are no array")),
    };
    // All of them are read before the first one is undone
    let ids: Vec<CorrelationId> = ids
        .values()
        .map(|id| match id {
            Value::Array(_) => Err(type_error("a correlation id is an array")),
            id => Ok(CorrelationId::parse(&to_string(id))?),
        })
        .collect::<Result<_>>()?;
    for id in &ids {
        roll_back(context, id)?;
    }
    let has = |kind: &str| {
        ids.iter()
            .any(|id| id.aspects().get(1).is_some_and(|aspect| aspect == kind))
    };
    let (status, label) = match (has("redirect"), has("slug")) {
        (true, true) => ("ok", "revert_update_success"),
        (true, false) => ("ok", "revert_redirects_success"),
        (false, _) => ("error", "redirects_error"),
    };
    let utility = context.host.utility();
    let mut result = Array::new();
    result.insert("status", status);
    for part in ["title", "message"] {
        let text = utility.sl(&format!("{LABELS}{label}_{part}"));
        result.insert(part, text.map_err(Error::from)?);
    }
    // JsonResponse::DEFAULT_JSON_FLAGS
    let flags = JSON_HEX_TAG | JSON_HEX_APOS | JSON_HEX_AMP | JSON_HEX_QUOT;
    json_response(&result, flags | JSON_UNESCAPED_SLASHES)
}

/// `rollBackCorrelation()`: only of changes the user has made, but then also without the
/// permission for redirects.
fn roll_back(context: &RouteContext, id: &CorrelationId) -> Result<()> {
    let user = context.user()?;
    let services = context.extbase.services();
    let (connection, tca) = (services.connection(), services.tca());
    let mut query = QueryBuilder::new(&connection, &tca, Restrictions::default());
    let id = query.create_named_parameter(id.to_string().as_str());
    let condition = query.expr().eq("correlation_id", id);
    query
        .select(&["uid", "userid"])
        .from("sys_history", None)
        .and_where(condition)
        .order_by("uid", Order::Desc);
    let entries = query.fetch_all()?;
    let entries: Vec<Array> = entries
        .iter()
        .map(typo3_authentication::row_to_array)
        .collect();
    let number = |entry: &Array, name: &str| entry.at(&[name]).map_or(0, to_int);
    let is_own = |entry: &Array| Some(number(entry, "userid")) == user.user_id();
    if !entries.first().is_some_and(is_own) {
        return Ok(());
    }
    let permissions = with_all_permissions(&user).group_data;
    for entry in &entries {
        context
            .host
            .roll_back_history(number(entry, "uid"), &permissions)?;
    }
    Ok(())
}

fn type_error(message: &str) -> Error {
    Error::new(typo3_php::Error::TYPE_ERROR, 0, message)
}

/// `json_encode()` as a response.
pub(crate) fn json_response(data: &Array, flags: u32) -> Result<Response> {
    let json = typo3_php::format::json_encode(&Value::Array(data.clone()), flags);
    let json = json.ok_or_else(|| Error::unsupported("text that is no UTF-8 in JSON"))?;
    Ok(Response::new("application/json; charset=utf-8", json))
}
