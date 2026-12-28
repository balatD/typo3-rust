//! The middleware `RedirectHandler`: answers with a redirect before a page is looked for.

use typo3_authentication::php::to_int;
use typo3_database::{QueryBuilder, Restrictions};
use typo3_extbase::middleware::MiddlewareHost;
use typo3_extbase::mvc::Response;
use typo3_extbase::{CoreServices, Extension, Result};
use typo3_php::array::ArrayPath;
use typo3_php::sort::ksort;
use typo3_php::url::{http_build_query, parse_str};
use typo3_php::{Array, Value};
use typo3_site::uri::Uri;

use crate::cache::uid_of;
use crate::event::RedirectWasHitEvent;
use crate::matching::match_redirect;
use crate::target::target_url;
use crate::{TABLE, class};

pub(crate) fn register(extension: Extension) -> Extension {
    extension
        .frontend_middleware(class!("Http\\Middleware\\RedirectHandler"), process)
        .listen_to_core(increment_hit_count)
}

/// `process()`.
fn process(host: &dyn MiddlewareHost) -> Result<Option<Response>> {
    let request = host.request();
    let uri = &request.uri;
    let port = uri.port().map_or(String::new(), |port| format!(":{port}"));
    let domain = format!("{}{port}", uri.host);
    let Some(redirect) = match_redirect(&host, &domain, &uri.path, &uri.query)? else {
        return Ok(None);
    };
    let Some(url) = target_url(host, &redirect)? else {
        return Ok(None);
    };
    if leads_to_itself(uri, &url) {
        host.report(format!(
            "Redirect {} points to itself and is ignored",
            uid_of(&redirect)
        ));
        return Ok(None);
    }
    let status = redirect.at(&["target_statuscode"]).map_or(0, to_int);
    let headers = [
        ("location".to_string(), url.to_string()),
        (
            "X-Redirect-By".to_string(),
            format!("TYPO3 Redirect {}", uid_of(&redirect)),
        ),
    ];
    let mut response = Response::new("", Vec::new());
    response.status = u16::try_from(status).unwrap_or(0);
    response.headers = headers.to_vec();
    let event = host.events().dispatch(|| RedirectWasHitEvent {
        request: request.clone(),
        response: response.clone(),
        matched_redirect: redirect,
        target_url: url,
        time: host.exec_time(),
    })?;
    Ok(Some(event.map_or(response, |event| event.response)))
}

/// `redirectUriWillRedirectToCurrentUri()`: a browser would ask for the same address again.
fn leads_to_itself(request: &Uri, target: &Uri) -> bool {
    if target.to_string().is_empty() {
        return true;
    }
    let is_set = |part: &str| !part.is_empty() && part != "0";
    let is_absolute = is_set(&target.host) && is_set(&target.scheme);
    comparable(request, is_absolute) == comparable(target, is_absolute)
}

/// `sanitizeUriForComparison()`: without the parts a request does not have, and with the query in a
/// fixed order.
fn comparable(uri: &Uri, is_absolute: bool) -> String {
    let mut uri = uri.clone();
    if !is_absolute {
        uri.scheme.clear();
        uri.host.clear();
        uri.port = None;
    }
    uri.user_info.clear();
    uri.fragment.clear();
    if !matches!(uri.query.as_str(), "" | "0") {
        let query = http_build_query(&ksort(&parse_str(uri.query.as_bytes())), true);
        uri = uri.with_query(&String::from_utf8_lossy(&query));
    }
    uri.to_string()
}

/// `IncrementHitCount`.
fn increment_hit_count(event: &mut RedirectWasHitEvent, services: &CoreServices) -> Result<()> {
    let is_set = |array: &Array, path: &[&str]| array.at(path).is_some_and(Value::to_bool);
    let feature = ["SYS", "features", "redirects.hitCount"];
    if is_set(&event.matched_redirect, &["disable_hitcount"])
        || !is_set(&services.configuration_variables, &feature)
    {
        return Ok(());
    }
    let mut query = QueryBuilder::new(&services.connection, &services.tca, Restrictions::default());
    let uid = query.create_named_parameter(uid_of(&event.matched_redirect));
    let condition = query.expr().eq("uid", uid);
    let next = format!("{}+1", query.quote_identifier("hitcount"));
    query
        .update(TABLE)
        .and_where(condition)
        .set_literal("hitcount", &next)
        .set("lasthiton", event.time);
    query.execute_statement()?;
    Ok(())
}
