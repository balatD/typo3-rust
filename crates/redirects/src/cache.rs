//! `RedirectCacheService`: the redirects of a host by the way they are matched, in the page cache.

use std::rc::Rc;

use sha1::{Digest, Sha1};
use typo3_authentication::php::{to_int, to_string};
use typo3_authentication::row_to_array;
use typo3_core::{Events, Tca};
use typo3_database::{Connection, Order, QueryBuilder, Restriction, Restrictions};
use typo3_extbase::middleware::MiddlewareHost;
use typo3_extbase::{Extbase, Result};
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

use crate::TABLE;

/// The redirects by the name of [`redirects`], source path and uid.
pub mod kind {
    pub const FLAT: &str = "flat";
    pub const QUERY: &str = "respect_query_parameters";
    pub const REGEXP: &str = "regexp_flat";
    pub const REGEXP_QUERY: &str = "regexp_query_parameters";
}

/// What the search for a redirect needs, in the backend and in a frontend request.
pub(crate) trait Services {
    fn connection(&self) -> Rc<Connection>;
    fn tca(&self) -> Rc<Tca>;
    fn events(&self) -> Events;
    /// `$GLOBALS['SIM_ACCESS_TIME']`.
    fn access_time(&self) -> i64;
    fn cached(&self, identifier: &str) -> Result<Option<Array>>;
    fn cache(&self, identifier: &str, data: Array) -> Result<()>;
    fn report(&self, message: String);
}

impl Services for Extbase {
    fn connection(&self) -> Rc<Connection> {
        self.services().connection()
    }

    fn tca(&self) -> Rc<Tca> {
        self.services().tca()
    }

    fn events(&self) -> Events {
        self.services().context().events
    }

    fn access_time(&self) -> i64 {
        self.services().globals().sim_access_time
    }

    fn cached(&self, identifier: &str) -> Result<Option<Array>> {
        self.services().page_cache_data(identifier)
    }

    fn cache(&self, identifier: &str, data: Array) -> Result<()> {
        self.services().set_page_cache_data(identifier, data)
    }

    /// The integrity check has a result of its own.
    fn report(&self, _: String) {}
}

impl Services for &dyn MiddlewareHost {
    fn connection(&self) -> Rc<Connection> {
        (**self).connection()
    }

    fn tca(&self) -> Rc<Tca> {
        (**self).tca()
    }

    fn events(&self) -> Events {
        (**self).events()
    }

    fn access_time(&self) -> i64 {
        (**self).access_time()
    }

    fn cached(&self, identifier: &str) -> Result<Option<Array>> {
        Ok((**self).cached(identifier))
    }

    fn cache(&self, identifier: &str, data: Array) -> Result<()> {
        (**self).cache(identifier, data);
        Ok(())
    }

    fn report(&self, message: String) {
        (**self).report(message);
    }
}

/// `getRedirects()`.
pub(crate) fn redirects(services: &impl Services, host: &str) -> Result<Array> {
    match services.cached(&identifier(host))? {
        Some(redirects) => Ok(redirects),
        None => rebuild_for_host(services, host),
    }
}

/// `rebuildForHost()`.
pub(crate) fn rebuild_for_host(services: &impl Services, host: &str) -> Result<Array> {
    let (connection, tca) = (services.connection(), services.tca());
    let mut restrictions = Restrictions::default();
    restrictions
        .add(Restriction::Hidden)
        .add(Restriction::Deleted);
    let mut query = QueryBuilder::new(&connection, &tca, restrictions);
    let hosts: &[&str] = match host {
        "" | "*" => &["", "*"],
        host => &[host],
    };
    let hosts: Vec<String> = hosts
        .iter()
        .map(|host| {
            let host = query.create_named_parameter(*host);
            query.expr().eq("source_host", host)
        })
        .collect();
    let condition = query.expr().or(hosts);
    query
        .select(&["*"])
        .from(TABLE, None)
        .and_where(condition)
        .order_by("respect_query_parameters", Order::Desc)
        .order_by("uid", Order::Asc);
    let mut redirects = Array::new();
    for row in query.fetch_all()? {
        let mut row = row_to_array(&row);
        row.remove(&"description".into());
        let flag = |name: &str| row.at(&[name]).is_some_and(Value::to_bool);
        let text = |name: &str| row.at(&[name]).map(to_string).unwrap_or_default();
        let (uid, path) = (text("uid"), text("source_path"));
        let kind = match (flag("is_regexp"), flag("respect_query_parameters")) {
            (true, true) => kind::REGEXP_QUERY,
            (true, false) => kind::REGEXP,
            (false, true) => kind::QUERY,
            (false, false) => kind::FLAT,
        };
        let path = match kind {
            kind::FLAT => with_one_slash(&path),
            _ => path,
        };
        redirects.set_at(&[kind, &path, &uid], row);
    }
    services.cache(&identifier(host), redirects.clone())?;
    Ok(redirects)
}

/// `rebuildAll()`: also for hosts that only have hidden or deleted redirects.
pub(crate) fn rebuild_all(extbase: &Extbase) -> Result<()> {
    let (connection, tca) = (extbase.services().connection(), extbase.services().tca());
    let mut query = QueryBuilder::new(&connection, &tca, Restrictions::default());
    query
        .select(&["source_host"])
        .from(TABLE, None)
        .group_by(&["source_host"]);
    for row in query.fetch_all()? {
        let host = row_to_array(&row);
        let host = host.at(&["source_host"]).filter(|host| !host.is_null());
        rebuild_for_host(extbase, &host.map_or("*".into(), to_string))?;
    }
    Ok(())
}

/// `rtrim($path, '/') . '/'`.
pub(crate) fn with_one_slash(path: &str) -> String {
    format!("{}/", path.trim_end_matches('/'))
}

fn identifier(host: &str) -> String {
    let hash = Sha1::digest(host.as_bytes());
    let hash: String = hash.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("redirects_{hash}")
}

/// The host of the redirect with a uid, also of a hidden or deleted one.
pub(crate) fn host_of(extbase: &Extbase, uid: i64) -> Result<Option<String>> {
    let row = crate::permission::record(extbase, TABLE, uid, &["source_host"], false)?;
    let host = row.as_ref().and_then(|row| row.at(&["source_host"]));
    Ok(host.filter(|host| !host.is_null()).map(to_string))
}

pub(crate) fn uid_of(redirect: &Array) -> i64 {
    redirect.at(&["uid"]).map_or(0, to_int)
}
