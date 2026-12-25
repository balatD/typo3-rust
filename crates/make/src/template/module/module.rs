//! The backend module `__signature__`: the pages that were changed last.

use typo3_backend_utility::record::read_page_access;
use typo3_extbase::mvc::{Response, RouteContext};
use typo3_extbase::{Error, Extension, Result};
use typo3_php::{Array, Value};
use typo3_server::Registration;

/// The target of the route in `Configuration/Backend/Modules.yaml`.
const INDEX: &str = "__Vendor__\\__Name__\\Controller\\__Element__Controller::index";
/// The permission to see a page.
const SHOW: i64 = 1;

pub fn register(registration: &mut Registration) {
    registration
        .extensions
        .push(Extension::new("__key__").backend_route(INDEX, index));
}

fn index(context: &RouteContext) -> Result<Response> {
    let mut view = context.module_view("__Element__/Index");
    view.title = "__title__".into();
    view.variables.insert("pages", changed_pages(context)?);
    Ok(context.module_response(view))
}

/// The server checks the access to the module, but the module decides which records it shows.
fn changed_pages(context: &RouteContext) -> Result<Array> {
    let utility = context.host.utility();
    let clause = utility.page_perms_clause(SHOW);
    let sql = "SELECT uid, title, tstamp FROM pages
        WHERE deleted = 0 AND sys_language_uid = 0 ORDER BY tstamp DESC, uid LIMIT 200";
    let rows = utility
        .auth
        .database
        .connection
        .fetch_all(sql, &[])
        .map_err(|error| Error::unsupported(error.message))?;
    let mut pages = Array::new();
    for row in rows {
        let may_see = read_page_access(&utility, row["uid"].as_int(), &clause)
            .map_err(|error| Error::unsupported(error.to_string()))?;
        if may_see.is_some() && pages.len() < 20 {
            let page: Array = [
                ("title", Value::from(row["title"].as_string())),
                ("tstamp", Value::Int(row["tstamp"].as_int())),
            ]
            .into_iter()
            .collect();
            pages.push(page);
        }
    }
    Ok(pages)
}
