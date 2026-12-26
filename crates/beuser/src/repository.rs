//! `Domain\Repository`.

use std::rc::Rc;

use typo3_authentication::{Context, row_to_array};
use typo3_database::{QueryBuilder, Restrictions};
use typo3_extbase::domain_object::DomainObject;
use typo3_extbase::persistence::{
    Constraint, Query, QueryResult, QuerySettings, Repository, RepositoryDefinition, SortDirection,
};
use typo3_extbase::{Extbase, Result};
use typo3_fluid_typo3::php::{to_int, value_to_string};
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};
use typo3_resource::index::file_index_repository::escape_like_wildcards;

use crate::class;
use crate::event::{
    AfterBackendGroupListConstraintsAssembledFromDemandEvent,
    AfterBackendUserListConstraintsAssembledFromDemandEvent,
};

pub(crate) const USERS: &str = class!("Domain\\Repository\\BackendUserRepository");
pub(crate) const GROUPS: &str = class!("Domain\\Repository\\BackendUserGroupRepository");
pub(crate) const FILE_MOUNTS: &str = class!("Domain\\Repository\\FileMountRepository");

pub(crate) fn definitions() -> [RepositoryDefinition; 3] {
    [
        RepositoryDefinition::new(USERS),
        RepositoryDefinition::new(GROUPS).order_by("title", SortDirection::Ascending),
        RepositoryDefinition::new(FILE_MOUNTS).query_settings(|settings: &mut QuerySettings| {
            settings.respect_storage_page = false;
            settings.ignore_enable_fields = true;
        }),
    ]
}

pub(crate) fn repository(extbase: &Extbase, class: &str) -> Result<Repository> {
    extbase.persistence_manager().repository(class)
}

/// `createQuery()` of the users and groups: disabled records are part of the lists.
fn create_query(extbase: &Extbase, class: &str) -> Result<Query> {
    let mut query = repository(extbase, class)?.create_query()?;
    query.settings.ignore_enable_fields = true;
    Ok(query)
}

fn uids(uids: &[i64]) -> Vec<Value> {
    uids.iter().map(|uid| Value::Int(*uid)).collect()
}

/// `BackendUserRepository::findByUidList()`.
pub(crate) fn find_users(extbase: &Extbase, list: &[i64]) -> Result<QueryResult> {
    let query = create_query(extbase, USERS)?;
    let constraint = query.is_in("uid", uids(list))?;
    query.matching(constraint).execute()
}

/// `BackendUserGroupRepository::findByUidList()`: the rows.
pub(crate) fn find_groups(extbase: &Extbase, list: &[i64]) -> Result<Vec<Array>> {
    let query = create_query(extbase, GROUPS)?;
    let constraint = query.is_in("uid", uids(list))?;
    query.matching(constraint).execute_raw()
}

/// The `like` constraints of a search word with the uid it may be.
fn search(query: &Query, fields: &[&str], word: &str) -> Result<Vec<Constraint>> {
    let pattern = format!("%{}%", escape_like_wildcards(word));
    let mut constraints = Vec::new();
    for field in fields {
        constraints.push(query.like(field, &pattern)?);
    }
    let word = Value::from(word);
    if typo3_backend_utility::php::can_be_interpreted_as_integer(&word) {
        constraints.push(query.equals("uid", to_int(&word))?);
    }
    Ok(constraints)
}

fn matching(query: Query, constraints: Vec<Constraint>) -> Result<QueryResult> {
    if constraints.is_empty() {
        return query.execute();
    }
    let constraint = query.logical_and(constraints)?;
    query.matching(constraint).execute()
}

/// `BackendUserRepository::findDemanded()`.
pub(crate) fn find_demanded(extbase: &Extbase, demand: &Rc<DomainObject>) -> Result<QueryResult> {
    let query =
        create_query(extbase, USERS)?.set_orderings([("userName", SortDirection::Ascending)]);
    let number = |name: &str| Ok::<_, typo3_extbase::Error>(to_int(&demand.read(name)?));
    let mut constraints = Vec::new();
    let user_name = value_to_string(&demand.read("userName")?)?;
    if !user_name.is_empty() {
        let words = search(&query, &["userName", "realName"], &user_name)?;
        constraints.push(query.logical_or(words)?);
    }
    match number("userType")? {
        1 => constraints.push(query.equals("admin", 1)?),
        2 => constraints.push(query.equals("admin", 0)?),
        _ => {}
    }
    match number("status")? {
        1 => constraints.push(query.equals("disable", 0)?),
        2 => constraints.push(query.equals("disable", 1)?),
        _ => {}
    }
    match number("logins")? {
        1 => {
            let never = query.equals("lastlogin", 0)?;
            constraints.push(query.logical_not(never)?);
        }
        2 => constraints.push(query.equals("lastlogin", 0)?),
        3 => {
            let variables = extbase.services().configuration_variables();
            let timeout = variables.at(&["BE", "sessionTimeout"]);
            let timeout = timeout.filter(|timeout| !timeout.is_null());
            let since = extbase.services().now() - timeout.map_or(28800, to_int);
            constraints.push(query.greater_than_or_equal("lastlogin", since)?);
        }
        _ => {}
    }
    let group = number("backendUserGroup")?;
    if group != 0 {
        let mut groups = vec![group];
        groups.extend(parent_groups(extbase, vec![group])?);
        let mut any = Vec::new();
        for group in groups {
            any.push(query.equals("usergroup", group)?);
            for pattern in [
                format!("{group},%"),
                format!("%,{group}"),
                format!("%,{group},%"),
            ] {
                any.push(query.like("usergroup", &pattern)?);
            }
        }
        constraints.push(query.logical_or(any)?);
    }
    let event = extbase.dispatch(|| AfterBackendUserListConstraintsAssembledFromDemandEvent {
        demand: demand.clone(),
        query: query.clone(),
        constraints: constraints.clone(),
    })?;
    matching(query, event.map_or(constraints, |event| event.constraints))
}

/// `GroupResolver::findAllParentGroupIds()` for "be_groups".
fn parent_groups(extbase: &Extbase, groups: Vec<i64>) -> Result<Vec<i64>> {
    let services = extbase.services();
    let (connection, tca) = (services.connection(), services.tca());
    let mut processed = groups.clone();
    let mut parents = Vec::new();
    let mut level = groups;
    while !level.is_empty() {
        let restrictions = Restrictions::default_container(services.globals().sim_access_time);
        let mut query = QueryBuilder::new(&connection, &tca, restrictions);
        let expr = query.expr();
        let any = level
            .iter()
            .map(|group| expr.in_set("subgroup", &group.to_string()))
            .collect::<Result<_, _>>()?;
        query
            .select(&["uid"])
            .from("be_groups", None)
            .and_where(expr.or(any));
        level.clear();
        for row in query.fetch_all()? {
            let uid = typo3_backend_utility::php::get_int(&row_to_array(&row), "uid");
            if !processed.contains(&uid) {
                processed.push(uid);
                level.push(uid);
            }
        }
        parents.extend(&level);
    }
    Ok(parents)
}

/// `BackendUserGroupRepository::findByFilter()`.
pub(crate) fn find_by_filter(extbase: &Extbase, demand: &Rc<DomainObject>) -> Result<QueryResult> {
    let query = create_query(extbase, GROUPS)?.set_orderings([("title", SortDirection::Ascending)]);
    let title = value_to_string(&demand.read("title")?)?;
    let mut constraints = Vec::new();
    if !title.is_empty() {
        let words = search(&query, &["title"], &title)?;
        constraints.push(query.logical_or(words)?);
    }
    let event = extbase.dispatch(
        || AfterBackendGroupListConstraintsAssembledFromDemandEvent {
            demand: demand.clone(),
            query: query.clone(),
            constraints: constraints.clone(),
        },
    )?;
    matching(query, event.map_or(constraints, |event| event.constraints))
}

/// An entry of `BackendUserSessionRepository::findAllActive()`.
pub(crate) struct Session {
    /// The hashed identifier.
    pub id: String,
    pub ip: String,
    pub timestamp: i64,
    pub user: i64,
}

impl Session {
    pub fn to_value(&self) -> Value {
        let session: Array = [
            ("id", Value::from(self.id.as_str())),
            ("ip", self.ip.as_str().into()),
            ("timestamp", self.timestamp.into()),
            ("ses_userid", self.user.into()),
        ]
        .into_iter()
        .collect();
        session.into()
    }
}

/// `SessionBackendInterface::getAll()`: also of sessions that have expired.
pub(crate) fn sessions(ctx: &Context<'_>) -> Result<Vec<Session>> {
    let rows = ctx.database.select_all("be_sessions", &[])?;
    Ok(rows
        .iter()
        .map(|row| {
            let text = |name: &str| row.get(name).map(|v| v.as_string()).unwrap_or_default();
            let int = |name: &str| row.get(name).map_or(0, |value| value.as_int());
            Session {
                id: text("ses_id"),
                ip: text("ses_iplock"),
                timestamp: int("ses_tstamp"),
                user: int("ses_userid"),
            }
        })
        .collect())
}

/// `BackendUserSessionRepository::findAllActive()`.
pub(crate) fn sorted_sessions(ctx: &Context<'_>) -> Result<Vec<Session>> {
    let mut sessions = sessions(ctx)?;
    sessions.sort_by_key(|session| session.timestamp);
    Ok(sessions)
}
