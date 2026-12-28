//! `RedirectRepository`: the redirects a user may see. A user who is no administrator only sees those
//! the [`PermissionGuard`] allows, which the database cannot decide alone.

use typo3_authentication::php::{to_int, to_string};
use typo3_authentication::row_to_array;
use typo3_core::Tca;
use typo3_database::{
    Connection, Order, Platform, QueryBuilder, Restriction, Restrictions, Value as DatabaseValue,
};
use typo3_extbase::{Error, Extbase, Result};
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

use crate::TABLE;
use crate::cache::uid_of;
use crate::demand::{CREATOR_NOT_FOUND, Demand};
use crate::permission::PermissionGuard;

pub(crate) struct Repository<'e> {
    pub extbase: &'e Extbase,
    pub guard: PermissionGuard<'e>,
}

fn without_deleted() -> Restrictions {
    let mut restrictions = Restrictions::default();
    restrictions.add(Restriction::Deleted);
    restrictions
}

fn direction(demand: &Demand) -> Order {
    match demand.is_descending {
        true => Order::Desc,
        false => Order::Asc,
    }
}

impl<'e> Repository<'e> {
    pub fn new(extbase: &'e Extbase) -> Result<Self> {
        Ok(Self {
            extbase,
            guard: PermissionGuard::new(extbase)?,
        })
    }

    fn is_admin(&self) -> bool {
        self.guard.user().is_admin()
    }

    /// Rows of a query on redirects, without those the user has no access to.
    fn fetch(&self, build: impl FnOnce(&mut QueryBuilder) -> Result<()>) -> Result<Vec<Array>> {
        let services = self.extbase.services();
        let (connection, tca) = (services.connection(), services.tca());
        let mut query = QueryBuilder::new(&connection, &tca, without_deleted());
        query.from(TABLE, None);
        build(&mut query)?;
        if !self.is_admin() {
            let hosts = self.guard.allowed_hosts()?;
            if hosts.is_empty() {
                return Ok(Vec::new());
            }
            let hosts = query.create_named_parameter_array(hosts.iter().map(String::as_str));
            let condition = query.expr().in_list("source_host", &hosts);
            query.and_where(condition);
        }
        let rows = query.fetch_all()?;
        let mut allowed = Vec::new();
        for row in rows.iter().map(row_to_array) {
            if self.is_admin() || self.guard.allows(&row)? {
                allowed.push(row);
            }
        }
        Ok(allowed)
    }

    /// `findRedirectsByDemand()`: the records of a page of the list.
    pub fn find(&self, demand: &Demand) -> Result<Vec<Array>> {
        if self.is_admin() {
            let offset = u64::try_from(demand.offset()).map_err(|_| {
                let message = format!(
                    "Offset must be a positive integer or zero, {} given.",
                    demand.offset()
                );
                Error::new(
                    "Doctrine\\DBAL\\Exception\\InvalidArgumentException",
                    0,
                    message,
                )
            })?;
            return self.fetch(|query| {
                query.select(&["*"]);
                filter(query, demand)?;
                sort(query, demand);
                query
                    .set_max_results(demand.limit() as u64)
                    .set_first_result(offset);
                Ok(())
            });
        }
        let redirects = self.fetch(|query| {
            query.select(&["uid", "source_host", "target"]);
            filter(query, demand)?;
            sort(query, demand);
            Ok(())
        })?;
        let uids: Vec<i64> = redirects.iter().map(uid_of).collect();
        let uids = page_of(&uids, demand);
        if uids.is_empty() {
            return Ok(Vec::new());
        }
        self.fetch(|query| {
            let uids = query.create_named_parameter_array(uids.iter().copied());
            let condition = query.expr().in_list("uid", &uids);
            query
                .select(&["*"])
                .and_where(condition)
                .order_by(&demand.order_field, direction(demand));
            Ok(())
        })
    }

    /// `countRedirectsByDemand()`.
    pub fn count(&self, demand: &Demand) -> Result<i64> {
        let redirects = self.fetch(|query| {
            query.select(&["uid", "source_host", "target"]);
            filter(query, demand)
        })?;
        Ok(redirects.len() as i64)
    }

    /// `getGroupedRows()`: the different values of a field, of all types without one.
    fn values(&self, field: &str, redirect_type: Option<&str>) -> Result<Vec<Value>> {
        let mut fields = vec![field];
        if !self.is_admin() {
            let others = ["source_host", "target"];
            fields.extend(others.into_iter().filter(|other| *other != field));
        }
        let rows = self.fetch(|query| {
            query
                .select(&fields)
                .order_by(field, Order::Asc)
                .group_by(&fields);
            if let Some(redirect_type) = redirect_type {
                let redirect_type = query.create_named_parameter(redirect_type);
                let condition = query.expr().eq("redirect_type", redirect_type);
                query.and_where(condition);
            }
            Ok(())
        })?;
        let mut values: Vec<Value> = Vec::new();
        for row in &rows {
            let value = row.at(&[field]).cloned().unwrap_or(Value::Null);
            let is_known = |known: &Value| to_string(known) == to_string(&value);
            if !values.iter().any(is_known) {
                values.push(value);
            }
        }
        Ok(values)
    }

    /// The values as the templates list them.
    fn named_values(&self, field: &str, name: &str, redirect_type: &str) -> Result<Array> {
        let values = self.values(field, Some(redirect_type))?.into_iter();
        let named = |value| Value::Array([(name, value)].into_iter().collect());
        Ok(values.map(named).collect())
    }

    /// `findHostsOfRedirects()`.
    pub fn hosts(&self, redirect_type: &str) -> Result<Array> {
        self.named_values("source_host", "name", redirect_type)
    }

    /// `findStatusCodesOfRedirects()`.
    pub fn status_codes(&self, redirect_type: &str) -> Result<Array> {
        self.named_values("target_statuscode", "code", redirect_type)
    }

    /// `findCreationTypes()` and `findIntegrityStatusCodes()`: the labels of the used values.
    pub fn labels(&self, field: &str, redirect_type: &str) -> Result<Array> {
        let tca = self.extbase.services().tca();
        let items = tca
            .table(TABLE)
            .map(|table| &table["columns"][field]["config"]["items"]);
        let items = items.and_then(|items| items.as_array());
        let mut labels = Array::new();
        for value in self.values(field, Some(redirect_type))? {
            let text = to_string(&value);
            for item in items.into_iter().flatten() {
                let of_item = &item["value"];
                if of_item
                    .as_str()
                    .map_or_else(|| of_item.to_string(), str::to_string)
                    == text
                {
                    labels.insert(text.as_str(), item["label"].as_str().unwrap_or_default());
                }
            }
        }
        Ok(labels)
    }

    /// `findCreators()`: the records by uid, sorted by name; empty ones for users that do not exist any
    /// longer and, at the end, for redirects without a known creator.
    pub fn creators(&self, redirect_type: &str) -> Result<Vec<(i64, Array)>> {
        let ids = self.values("createdby", Some(redirect_type))?;
        let ids: Vec<i64> = ids.iter().map(to_int).collect();
        let users: Vec<i64> = ids.iter().copied().filter(|id| *id != 0).collect();
        let mut creators = Vec::new();
        if !users.is_empty() {
            let services = self.extbase.services();
            let (connection, tca) = (services.connection(), services.tca());
            let mut query = QueryBuilder::new(&connection, &tca, without_deleted());
            let uids = query.create_named_parameter_array(users.iter().copied());
            let condition = query.expr().in_list("uid", &uids);
            query
                .select(&["*"])
                .from("be_users", None)
                .and_where(condition)
                .order_by("realName", Order::Asc)
                .order_by("username", Order::Asc);
            for row in query.fetch_all()?.iter().map(row_to_array) {
                creators.push((uid_of(&row), row));
            }
        }
        for user in users {
            if !creators.iter().any(|(uid, _)| *uid == user) {
                creators.push((user, Array::new()));
            }
        }
        if ids.contains(&0) {
            creators.push((0, Array::new()));
        }
        Ok(creators)
    }
}

/// `array_slice($uids, $offset, $limit)`, which counts from the end for an offset below 0.
fn page_of<'u>(uids: &'u [i64], demand: &Demand) -> &'u [i64] {
    let length = uids.len() as i64;
    let start = match demand.offset() {
        offset if offset < 0 => (length.saturating_add(offset)).max(0),
        offset => offset.min(length),
    };
    let end = start.saturating_add(demand.limit()).min(length);
    &uids[start as usize..end as usize]
}

/// The ordering of `getQueryBuilderForDemand()`. Upstream sorts by the host twice, which changes the order
/// of equal hosts: without it SQLite takes that of an index.
fn sort(query: &mut QueryBuilder, demand: &Demand) {
    query.order_by(&demand.order_field, direction(demand));
    if demand.order_field == "source_host" {
        query.order_by("source_host", Order::Asc);
    }
}

/// The conditions of `getQueryBuilderForDemand()`.
fn filter(query: &mut QueryBuilder, demand: &Demand) -> Result<()> {
    let mut conditions = Vec::new();
    if !matches!(demand.redirect_type.as_str(), "" | "0") {
        let value = query.create_named_parameter(demand.redirect_type.as_str());
        conditions.push(query.expr().eq("redirect_type", value));
    }
    if !demand.source_hosts.is_empty() {
        let hosts = demand.source_hosts.iter().map(String::as_str);
        let hosts = query.create_named_parameter_array(hosts);
        conditions.push(query.expr().in_list("source_host", &hosts));
    }
    for (field, search) in [
        ("source_path", &demand.source_path),
        ("target", &demand.target),
    ] {
        if !search.is_empty() {
            let search = query.connection().escape_like_wildcards(search);
            let search = query.create_named_parameter(format!("%{search}%").as_str());
            conditions.push(query.expr().like(field, search));
        }
    }
    if !demand.status_codes.is_empty() {
        let codes = query.create_named_parameter_array(demand.status_codes.iter().copied());
        conditions.push(query.expr().in_list("target_statuscode", &codes));
    }
    if demand.max_hits > 0 {
        let hits = query.create_named_parameter(demand.max_hits);
        conditions.push(query.expr().lt("hitcount", hits));
        // Without counting the number says nothing
        let counted = query.create_named_parameter(0);
        conditions.push(query.expr().eq("disable_hitcount", counted));
    }
    for (field, value) in [
        ("creation_type", demand.creation_type),
        ("protected", demand.protected),
    ] {
        if let Some(value) = value {
            let value = query.create_named_parameter(value);
            conditions.push(query.expr().eq(field, value));
        }
    }
    if !demand.integrity_status.is_empty() {
        let status = query.create_named_parameter(demand.integrity_status.as_str());
        conditions.push(query.expr().eq("integrity_status", status));
    }
    match demand.created_by {
        Some(CREATOR_NOT_FOUND) => {
            let nobody = query.create_named_parameter(0);
            conditions.push(query.expr().neq("createdby", nobody));
            let users = existing_users(query.connection());
            conditions.push(query.expr().not_in_list("createdby", &[users]));
        }
        Some(user) => {
            let user = query.create_named_parameter(user);
            conditions.push(query.expr().eq("createdby", user));
        }
        None => {}
    }
    for condition in conditions {
        query.and_where(condition);
    }
    Ok(())
}

fn existing_users(connection: &Connection) -> String {
    let name = |name: &str| connection.quote_identifier(name);
    format!(
        "SELECT {} FROM {} WHERE {} = 0",
        name("uid"),
        name("be_users"),
        name("deleted")
    )
}

/// `removeByDemand()`: what the command `redirects:cleanup` deletes; protected redirects stay. The status
/// codes are as given: PostgreSQL refuses text that is no number, the drivers of the others make 0 of it.
pub fn remove(
    connection: &Connection,
    tca: &Tca,
    demand: &Demand,
    status_codes: &[String],
) -> Result<u64> {
    let mut query = QueryBuilder::new(connection, tca, Restrictions::default());
    let unprotected = query.create_named_parameter(0);
    let mut conditions = vec![query.expr().eq("protected", unprotected)];
    if demand.max_hits > 0 {
        let hits = query.create_named_parameter(demand.max_hits);
        conditions.push(query.expr().lt("hitcount", hits));
    }
    if !demand.source_hosts.is_empty() {
        let hosts = demand.source_hosts.iter().map(String::as_str);
        let hosts = query.create_named_parameter_array(hosts);
        conditions.push(query.expr().in_list("source_host", &hosts));
    }
    if !status_codes.is_empty() {
        let is_checked_by_server = connection.platform() == Platform::PostgreSql;
        let codes = status_codes.iter().map(|code| match is_checked_by_server {
            true => DatabaseValue::from(code.as_str()),
            false => DatabaseValue::Int(to_int(&code.as_str().into())),
        });
        let codes = query.create_named_parameter_array(codes);
        conditions.push(query.expr().in_list("target_statuscode", &codes));
    }
    if let Some(time) = demand.older_than {
        let time = query.create_named_parameter(time);
        conditions.push(query.expr().lt("createdon", time));
    }
    if !demand.source_path.is_empty() {
        // Wildcards are up to the caller
        let path = query.create_named_parameter(demand.source_path.as_str());
        conditions.push(query.expr().like("source_path", path));
    }
    if let Some(creation_type) = demand.creation_type {
        let creation_type = query.create_named_parameter(creation_type);
        conditions.push(query.expr().eq("creation_type", creation_type));
    }
    if !demand.integrity_status.is_empty() {
        let status = query.create_named_parameter(demand.integrity_status.as_str());
        conditions.push(query.expr().eq("integrity_status", status));
    }
    query.delete(TABLE);
    for condition in conditions {
        query.and_where(condition);
    }
    Ok(query.execute_statement()?)
}
