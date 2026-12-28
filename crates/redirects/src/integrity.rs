//! `IntegrityService`: redirects that never apply, because another one comes before them or
//! because their source is the address of a page.

use typo3_authentication::php::{to_int, to_string};
use typo3_authentication::row_to_array;
use typo3_database::{Order, QueryBuilder, Restriction, Restrictions};
use typo3_extbase::{Extbase, Result};
use typo3_php::Array;
use typo3_php::array::ArrayPath;

use crate::TABLE;
use crate::cache::{uid_of, with_one_slash};

/// `RedirectConflict`.
pub mod conflict {
    pub const NO_CONFLICT: &str = "no_conflict";
    pub const SELF_REFERENCE: &str = "self_reference";
    pub const SHADOWED: &str = "shadowed";
}

/// A redirect with a conflict.
#[derive(Debug, Clone, PartialEq)]
pub struct Conflict {
    /// The address of the page, or the target of the redirect.
    pub uri: String,
    pub integrity_status: String,
    pub source_host: String,
    pub source_path: String,
    pub target: String,
    pub uid: i64,
    pub shadowed_by: Option<i64>,
}

fn text(row: &Array, name: &str) -> String {
    row.at(&[name]).map(to_string).unwrap_or_default()
}

fn number(row: &Array, name: &str) -> i64 {
    row.at(&[name]).map_or(0, to_int)
}

/// `findShadowedRedirects()`: of these hosts, of all without any.
pub(crate) fn find_shadowed(extbase: &Extbase, hosts: &[String]) -> Result<Vec<Conflict>> {
    let (connection, tca) = (extbase.services().connection(), extbase.services().tca());
    let mut restrictions = Restrictions::default();
    restrictions
        .add(Restriction::Hidden)
        .add(Restriction::Deleted);
    let mut query = QueryBuilder::new(&connection, &tca, restrictions);
    query
        .select(&[
            "uid",
            "source_host",
            "source_path",
            "is_regexp",
            "respect_query_parameters",
            "starttime",
            "endtime",
            "target",
        ])
        .from(TABLE, None)
        .order_by("uid", Order::Asc);
    if !hosts.is_empty() {
        let hosts = query.create_named_parameter_array(hosts.iter().map(String::as_str));
        let condition = query.expr().in_list("source_host", &hosts);
        query.and_where(condition);
    }
    let mut groups: Vec<(String, Vec<(i64, Array)>)> = Vec::new();
    for row in query.fetch_all()? {
        let row = row_to_array(&row);
        let (key, priority) = match_key_and_priority(&row);
        match groups.iter_mut().find(|(known, _)| *known == key) {
            Some((_, rows)) => rows.push((priority, row)),
            None => groups.push((key, vec![(priority, row)])),
        }
    }
    let mut shadowed = Vec::new();
    for (_, mut redirects) in groups {
        redirects.sort_by_key(|(priority, _)| *priority);
        for (index, (_, redirect)) in redirects.iter().enumerate() {
            let mut before = redirects[..index].iter();
            if let Some((_, by)) = before.find(|(_, before)| is_active_whenever(before, redirect)) {
                shadowed.push(Conflict {
                    uri: text(redirect, "target"),
                    integrity_status: conflict::SHADOWED.into(),
                    source_host: text(redirect, "source_host"),
                    source_path: text(redirect, "source_path"),
                    target: text(redirect, "target"),
                    uid: uid_of(redirect),
                    shadowed_by: Some(uid_of(by)),
                });
            }
        }
    }
    Ok(shadowed)
}

/// `getMatchKeyAndPriority()`: redirects with the same key match the same requests.
fn match_key_and_priority(redirect: &Array) -> (String, i64) {
    let host = match text(redirect, "source_host") {
        host if host.is_empty() => "*".to_string(),
        host => host,
    };
    let path = text(redirect, "source_path");
    let respects_query = number(redirect, "respect_query_parameters") != 0;
    if number(redirect, "is_regexp") != 0 {
        return (
            format!("{host}|regexp|{}|{path}", i64::from(respects_query)),
            0,
        );
    }
    if !respects_query {
        return (format!("{host}|flat|{}", with_one_slash(&path)), 0);
    }
    let Some((path, query)) = path.split_once('?') else {
        return (format!("{host}|query|{path}"), 0);
    };
    // A source path with a slash before the query is only checked if none without the slash exists.
    let trimmed = path.trim_end_matches('/');
    let key = format!("{host}|query|{trimmed}?{query}");
    (key, i64::from(trimmed != path))
}

/// `isActiveWhenever()`: whether the redirect is active all the time the other one is.
fn is_active_whenever(redirect: &Array, other: &Array) -> bool {
    if number(redirect, "starttime") > number(other, "starttime") {
        return false;
    }
    let (end, other_end) = (number(redirect, "endtime"), number(other, "endtime"));
    end == 0 || (other_end != 0 && end >= other_end)
}

/// `setIntegrityStatus()`.
pub(crate) fn set_status(extbase: &Extbase, uid: i64, status: &str) -> Result<()> {
    let (connection, tca) = (extbase.services().connection(), extbase.services().tca());
    let mut query = QueryBuilder::new(&connection, &tca, Restrictions::default());
    let uid = query.create_named_parameter(uid);
    let condition = query.expr().eq("uid", uid);
    query
        .update(TABLE)
        .and_where(condition)
        .set("integrity_status", status);
    query.execute_statement()?;
    Ok(())
}

/// `updateShadowedIntegrityStatus()`: the redirects of these hosts that are shadowed now.
pub(crate) fn update_shadowed(extbase: &Extbase, hosts: &[String]) -> Result<Vec<Conflict>> {
    let shadowed = find_shadowed(extbase, hosts)?;
    for conflict in &shadowed {
        set_status(extbase, conflict.uid, &conflict.integrity_status)?;
    }
    let (connection, tca) = (extbase.services().connection(), extbase.services().tca());
    let mut query = QueryBuilder::new(&connection, &tca, Restrictions::default());
    let hosts = query.create_named_parameter_array(hosts.iter().map(String::as_str));
    let was_shadowed = query.create_named_parameter(conflict::SHADOWED);
    let mut conditions = vec![
        query.expr().in_list("source_host", &hosts),
        query.expr().eq("integrity_status", was_shadowed),
    ];
    if !shadowed.is_empty() {
        let uids = query.create_named_parameter_array(shadowed.iter().map(|redirect| redirect.uid));
        conditions.push(query.expr().not_in_list("uid", &uids));
    }
    query
        .update(TABLE)
        .set("integrity_status", conflict::NO_CONFLICT);
    for condition in conditions {
        query.and_where(condition);
    }
    query.execute_statement()?;
    Ok(shadowed)
}
