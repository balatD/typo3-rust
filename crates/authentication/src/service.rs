//! The core `AuthenticationService` and `GroupResolver`, shared by backend and frontend users.

use indexmap::IndexMap;
use typo3_database::{Order, Restriction, Restrictions, Row, Value as DbValue};
use typo3_php::Array;

use crate::event::AfterGroupsResolvedEvent;
use crate::php::{to_int, to_string};
use crate::user::{LoginData, field, int_explode, row_to_array};
use crate::{Context, Error, database::database_error};

/// The outcomes of `authUser()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AuthResult {
    EmptyCredentials,
    NoHashMethod,
    WrongPassword,
    Authenticated,
}

impl AuthResult {
    /// The status code `authUser()` returns.
    pub fn status(self) -> i64 {
        match self {
            Self::EmptyCredentials | Self::NoHashMethod => 100,
            Self::WrongPassword => 0,
            Self::Authenticated => 200,
        }
    }
}

/// `getRawUserByUid()`.
pub(crate) fn raw_user_by_uid(
    ctx: &Context<'_>,
    table: &str,
    restrictions: Restrictions,
    uid: i64,
) -> Result<Option<Array>, Error> {
    let mut query = ctx.database.query_builder(restrictions);
    let parameter = query.create_named_parameter(uid);
    let condition = query.expr().eq("uid", &parameter);
    query.select(&["*"]).from(table, None).and_where(condition);
    Ok(query
        .fetch_one()
        .map_err(database_error)?
        .map(|row| row_to_array(&row)))
}

/// `AbstractAuthenticationService::fetchUserRecord()`.
pub(crate) fn fetch_user_record(
    ctx: &Context<'_>,
    table: &str,
    mut restrictions: Restrictions,
    username: &str,
) -> Result<Option<Array>, Error> {
    if username.is_empty() || username == "0" {
        return Ok(None);
    }
    let mut query = ctx.database.query_builder(Restrictions::default());
    query.restrictions.add(Restriction::Deleted);
    let parameter = query.create_named_parameter(username);
    let condition = query.expr().eq("username", &parameter);
    // enable_clause: the user restrictions as expression, deleted handled twice like upstream
    restrictions
        .restrictions
        .retain(|restriction| *restriction != Restriction::Deleted);
    query
        .restrictions
        .restrictions
        .extend(restrictions.restrictions);
    query.select(&["*"]).from(table, None).and_where(condition);
    query.order_by("uid", Order::Asc);
    let rows = query.fetch_all().map_err(database_error)?;
    Ok(rows.first().map(row_to_array))
}

/// `AuthenticationService::authUser()`: checks the password, replaces an outdated hash.
pub(crate) fn auth_user(
    ctx: &Context<'_>,
    login_type: &str,
    table: &str,
    login: &LoginData,
    user: &Array,
) -> Result<AuthResult, Error> {
    if login.uident_text.is_empty() || login.uname.is_empty() {
        return Ok(AuthResult::EmptyCredentials);
    }
    let stored = field(user, "password").map(to_string).unwrap_or_default();
    let factory = ctx.password_hash_factory();
    let instance = match factory.get(&stored, login_type) {
        Ok(instance) => instance,
        Err(Error::Exception {
            code: 1533818591, ..
        }) => return Ok(AuthResult::NoHashMethod),
        Err(error) => return Err(error),
    };
    let default = factory.default_hash_instance(login_type)?;
    if !instance.check_password(login.uident_text.as_bytes(), &stored)? {
        return Ok(AuthResult::WrongPassword);
    }
    if (instance.is_hash_update_needed(&stored)? || default != instance)
        && let Some(hash) = default.hashed_password(login.uident_text.as_bytes())?
    {
        let uid = field(user, "uid").map(to_int).unwrap_or(0);
        let mut values = Row::new();
        values.insert("password".into(), DbValue::Text(hash));
        ctx.database
            .update(table, &values, &[("uid", DbValue::Int(uid))])?;
    }
    Ok(AuthResult::Authenticated)
}

/// `AuthenticationService::mimicAuthUser()`: hashing for the timing only.
pub(crate) fn mimic_auth_user(ctx: &Context<'_>, login_type: &str) {
    if let Ok(hash) = ctx
        .password_hash_factory()
        .default_hash_instance(login_type)
    {
        let _ = hash.hashed_password(&crate::php::random_bytes(10));
    }
}

/// `evaluateMfaRequirements()`: users with an active MFA provider are not supported.
pub(crate) fn require_no_mfa_provider(user: Option<&Array>) -> Result<(), Error> {
    let mfa = user
        .and_then(|user| field(user, "mfa"))
        .map(to_string)
        .unwrap_or_default();
    if mfa.contains("\"active\":true") {
        return Err(Error::unsupported("multi-factor authentication"));
    }
    Ok(())
}

/// `GroupResolver::resolveGroupsForUser()`.
pub(crate) fn resolve_groups_for_user(
    ctx: &Context<'_>,
    table: &str,
    user: &Array,
) -> Result<Vec<Array>, Error> {
    let ids = int_explode(&field(user, "usergroup").map(to_string).unwrap_or_default());
    let groups = resolve_groups(ctx, table, &ids, &[])?;
    let event = ctx.events.dispatch(|| AfterGroupsResolvedEvent {
        source_database_table: table.to_string(),
        groups: groups.clone(),
        original_group_ids: ids,
        user_data: user.clone(),
    })?;
    Ok(event.map_or(groups, |event| event.groups))
}

/// `GroupResolver::fetchGroupsRecursive()`: the groups with their subgroups before them.
fn resolve_groups(
    ctx: &Context<'_>,
    table: &str,
    ids: &[i64],
    processed: &[i64],
) -> Result<Vec<Array>, Error> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut query = ctx
        .database
        .query_builder(Restrictions::default_container(ctx.access_time()));
    let placeholders = query.create_named_parameter_array(ids.iter().copied());
    let condition = query.expr().in_list("uid", &placeholders);
    query.select(&["*"]).from(table, None).and_where(condition);
    let mut found: IndexMap<i64, Array> = IndexMap::new();
    for row in query.fetch_all().map_err(database_error)? {
        let row = row_to_array(&row);
        let uid = field(&row, "uid").map(to_int).unwrap_or(0);
        found.insert(uid, row);
    }
    let mut groups = Vec::new();
    for id in ids {
        let Some(group) = found.get(id) else {
            continue;
        };
        if processed.contains(id) {
            continue;
        }
        let subgroups = int_explode(&field(group, "subgroup").map(to_string).unwrap_or_default());
        if !subgroups.is_empty() {
            let mut processed = processed.to_vec();
            processed.push(*id);
            groups.extend(resolve_groups(ctx, table, &subgroups, &processed)?);
        }
        groups.push(group.clone());
    }
    Ok(groups)
}
