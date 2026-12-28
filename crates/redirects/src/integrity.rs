//! `IntegrityService`: redirects that never apply, because another one comes before them or
//! because their source is the address of a page.

use typo3_authentication::php::{to_int, to_string};
use typo3_authentication::row_to_array;
use typo3_core::Tca;
use typo3_database::{Connection, Order, QueryBuilder, Restriction, Restrictions};
use typo3_extbase::{Error, Extbase, Result};
use typo3_php::Array;
use typo3_php::array::ArrayPath;
use typo3_site::Site;
use typo3_site::uri::Uri;

use crate::TABLE;
use crate::cache::{uid_of, with_one_slash};
use crate::event::{
    AfterPageUrlsForSiteForRedirectIntegrityHaveBeenCollectedEvent, RedirectIntegrityCheckEvent,
};
use crate::matching::match_redirect;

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
    /// A [`conflict`], or what a listener has found.
    pub integrity_status: String,
    pub source_host: String,
    pub source_path: String,
    pub target: String,
    pub uid: i64,
    pub shadowed_by: Option<i64>,
}

impl Conflict {
    fn of(redirect: &Array, status: &str) -> Self {
        Self {
            uri: text(redirect, "target"),
            integrity_status: status.into(),
            source_host: text(redirect, "source_host"),
            source_path: text(redirect, "source_path"),
            target: text(redirect, "target"),
            uid: uid_of(redirect),
            shadowed_by: None,
        }
    }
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
                    shadowed_by: Some(uid_of(by)),
                    ..Conflict::of(redirect, conflict::SHADOWED)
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

/// `findConflictingRedirects()`: redirects from the address of a page, of one site or of all.
pub(crate) fn find_self_references(
    extbase: &Extbase,
    identifier: Option<&str>,
) -> Result<Vec<Conflict>> {
    let all = extbase.services().sites()?;
    let sites: Vec<&Site> = match identifier {
        None => all.sites.values().collect(),
        Some(identifier) => vec![all.sites.get(identifier).ok_or_else(|| {
            Error::new(
                "TYPO3\\CMS\\Core\\Exception\\SiteNotFoundException",
                1521716628,
                format!("No site found for identifier {identifier}"),
            )
        })?],
    };
    let mut conflicts = Vec::new();
    for site in sites {
        for url in page_urls(extbase, site)? {
            let uri = Uri::parse(&url)?;
            let domain = match uri.port() {
                Some(port) => format!("{}:{port}", uri.host),
                None => uri.host.clone(),
            };
            if let Some(redirect) = match_redirect(extbase, &domain, &uri.path, "")? {
                conflicts.push(Conflict {
                    uri: uri.to_string(),
                    ..Conflict::of(&redirect, conflict::SELF_REFERENCE)
                });
            }
        }
    }
    Ok(conflicts)
}

/// `getAllPageUrlsForSite()`: without the suffixes of route enhancers.
fn page_urls(extbase: &Extbase, site: &Site) -> Result<Vec<String>> {
    let languages = site.enabled_languages();
    let mut urls: Vec<String> = languages
        .map(|language| url_of(&language.base, ""))
        .collect();
    let (connection, tca) = (extbase.services().connection(), extbase.services().tca());
    let time = extbase.services().globals().sim_access_time;
    let mut query = pages(&connection, &tca, time);
    let root = query.create_named_parameter(site.root_page_id);
    let expr = query.expr();
    let condition = expr.or(vec![expr.eq("uid", &root), expr.eq("l10n_parent", &root)]);
    query.and_where(condition);
    for page in query.fetch_all()?.iter().map(row_to_array) {
        urls.extend(url_of_page(site, &page));
    }
    let event =
        extbase.dispatch(
            || AfterPageUrlsForSiteForRedirectIntegrityHaveBeenCollectedEvent {
                site: site.clone(),
                page_urls: urls.clone(),
            },
        )?;
    let urls = event.map_or(urls, |event| event.page_urls);
    let mut unique: Vec<String> = Vec::new();
    for url in urls {
        if !unique.contains(&url) {
            unique.push(url);
        }
    }
    Ok(unique)
}

/// Pages a visitor can see.
fn pages<'c>(connection: &'c Connection, tca: &'c Tca, access_time: i64) -> QueryBuilder<'c> {
    let restrictions = Restrictions::default_container(access_time);
    let mut query = QueryBuilder::new(connection, tca, restrictions);
    query
        .select(&["uid", "slug", "sys_language_uid"])
        .from("pages", None);
    query
}

fn url_of(base: &Uri, slug: &str) -> String {
    format!("{}/{slug}", base.to_string().trim_end_matches('/'))
}

/// `None` for a language the site does not have, and for the start page, whose address is the base.
fn url_of_page(site: &Site, page: &Array) -> Option<String> {
    let language = number(page, "sys_language_uid");
    let language = site.language_by_id(language).ok()?;
    let slug = text(page, "slug");
    let slug = slug.trim_start_matches('/');
    (!slug.is_empty()).then(|| url_of(&language.base, slug))
}

/// `AddUrlsForSubPagesForIntegrityCheck`.
pub(crate) fn add_sub_pages(
    event: &mut AfterPageUrlsForSiteForRedirectIntegrityHaveBeenCollectedEvent,
    extbase: &Extbase,
) -> Result<()> {
    let root = event.site.root_page_id;
    add_urls_below(&event.site, root, extbase, &mut event.page_urls)
}

fn add_urls_below(site: &Site, page: i64, extbase: &Extbase, urls: &mut Vec<String>) -> Result<()> {
    let (connection, tca) = (extbase.services().connection(), extbase.services().tca());
    let time = extbase.services().globals().sim_access_time;
    let mut query = pages(&connection, &tca, time);
    let page = query.create_named_parameter(page);
    let condition = query.expr().eq("pid", page);
    query.and_where(condition);
    for page in query.fetch_all()?.iter().map(row_to_array) {
        let Some(url) = url_of_page(site, &page) else {
            continue;
        };
        urls.push(url);
        // Translations have the page of the default language as parent
        if number(&page, "sys_language_uid") == 0 {
            add_urls_below(site, uid_of(&page), extbase, urls)?;
        }
    }
    Ok(())
}

/// `checkRedirectIntegrity()`: what listeners find.
pub(crate) fn check_with_listeners(extbase: &Extbase) -> Result<Vec<Conflict>> {
    let (connection, tca) = (extbase.services().connection(), extbase.services().tca());
    let mut restrictions = Restrictions::default();
    restrictions.add(Restriction::Deleted);
    let mut query = QueryBuilder::new(&connection, &tca, restrictions);
    query.select(&["*"]).from(TABLE, None);
    let mut conflicts = Vec::new();
    for redirect in query.fetch_all()?.iter().map(row_to_array) {
        let event = extbase.dispatch(|| RedirectIntegrityCheckEvent {
            redirect: redirect.clone(),
            integrity_status: None,
        })?;
        let status = event.and_then(|event| event.integrity_status);
        if let Some(status) = status.filter(|status| status != conflict::NO_CONFLICT) {
            conflicts.push(Conflict::of(&redirect, &status));
        }
    }
    Ok(conflicts)
}

/// `resetIntegrityStatus()`: of redirects that have no conflict any longer.
pub(crate) fn reset_status(extbase: &Extbase, except: &[i64], keep: &[&str]) -> Result<()> {
    let (connection, tca) = (extbase.services().connection(), extbase.services().tca());
    let mut restrictions = Restrictions::default();
    restrictions.add(Restriction::Deleted);
    let mut query = QueryBuilder::new(&connection, &tca, restrictions);
    let none = query.create_named_parameter(conflict::NO_CONFLICT);
    let condition = query.expr().neq("integrity_status", none);
    query
        .select(&["uid", "integrity_status"])
        .from(TABLE, None)
        .and_where(condition);
    for redirect in query.fetch_all()?.iter().map(row_to_array) {
        let is_kept = keep.contains(&text(&redirect, "integrity_status").as_str());
        if !except.contains(&uid_of(&redirect)) && !is_kept {
            set_status(extbase, uid_of(&redirect), conflict::NO_CONFLICT)?;
        }
    }
    Ok(())
}
