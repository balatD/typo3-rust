//! `RedirectService::getTargetUrl()`: where a redirect leads to.

use std::rc::Rc;

use typo3_authentication::php::{to_int, to_string};
use typo3_authentication::row_to_array;
use typo3_database::{QueryBuilder, Restriction, Restrictions};
use typo3_extbase::Result;
use typo3_extbase::middleware::{MiddlewareHost, SiteLink};
use typo3_fluid_typo3::link::decode_typolink;
use typo3_php::array::ArrayPath;
use typo3_php::pcre::preg_match;
use typo3_php::standard::array_replace_recursive;
use typo3_php::string::replace_all;
use typo3_php::url::{http_build_query, parse_str, rawurldecode};
use typo3_php::{Array, Key, Value};
use typo3_site::Site;
use typo3_site::uri::Uri;

/// The address, `None` if there is nothing to redirect to.
pub(crate) fn target_url(host: &dyn MiddlewareHost, redirect: &Array) -> Result<Option<Uri>> {
    let request = host.request();
    let flag = |name: &str| redirect.at(&[name]).is_some_and(Value::to_bool);
    let mut query_params = match flag("keep_query_parameters") {
        true => request.query_params.clone(),
        false => Array::new(),
    };
    let target = redirect.at(&["target"]).map(to_string).unwrap_or_default();
    let mut parts = decode_typolink(&target);
    let url = parts.swap_remove("url").unwrap_or_default();
    let details = link_details(host, &url)?;
    let additional = parts.swap_remove("additionalParams").unwrap_or_default();
    if additional != "0" {
        for (name, value) in url_parameters(&additional) {
            query_params.insert(name, value);
        }
    }
    let url = details.at(&["url"]).filter(|url| url.to_bool());
    if let Some(Value::String(url)) = url {
        let url = match flag("is_regexp") {
            true => with_captures(host, redirect, url.clone()),
            false => url.clone(),
        };
        let mut url = Uri::parse(&with_encoded_bytes(url))?;
        if flag("force_https") {
            url.scheme = "https".into();
        }
        if !query_params.is_empty() {
            url = add_query_params(query_params, url);
        }
        if url.host.is_empty() || url.host == "0" {
            url.host = request.uri.host.clone();
        }
        return Ok(Some(url));
    }
    let Some(site) = site_for(host, &details)? else {
        return Ok(None);
    };
    let link = host.site_link(&SiteLink {
        site: &site,
        details: &details,
        parameter: &target,
        query_params: &query_params,
        scheme: flag("force_https").then_some("https"),
    })?;
    Ok(link.map(|link| Uri::parse(&link)).transpose()?)
}

/// `resolveLinkDetailsFromLinkTarget()`: with the `url` of external links and files.
fn link_details(host: &dyn MiddlewareHost, target: &str) -> Result<Array> {
    let mut details = match host.link_service().resolve(target.as_bytes()) {
        Ok(details) => details,
        Err(typo3_html::Error::Exception { class, .. })
            if class == typo3_resource::class::INVALID_PATH =>
        {
            return Ok(Array::new());
        }
        Err(error) => return Err(error.into()),
    };
    details.insert("typoLinkParameter", target);
    match details.at(&["type"]).map(to_string).as_deref() {
        Some("file") => {
            if let Some(uid) = details.at(&["file", "uid"]).map(to_int) {
                let files = host.files()?;
                let fal = files.fal();
                let file = typo3_resource::factory::get_file_object(&fal, uid, None)?;
                details.insert("url", optional(file.public_url(&fal)?));
            }
        }
        Some("folder") => {
            let part = |name: &str| details.at(&["folder", name]).map(to_string);
            if let (Some(storage), Some(folder)) = (part("storage"), part("identifier")) {
                let files = host.files()?;
                let fal = files.fal();
                let folder = format!("{storage}:{folder}");
                let folder = typo3_resource::factory::get_folder_object_from_combined_identifier(
                    &fal, &folder,
                )?;
                details.insert("url", optional(folder.public_url(&fal)?));
            }
        }
        // A relative address, also one with captures of a regular expression
        Some("unknown") if target.starts_with('/') => {
            return Ok([("type", "url"), ("url", target)].into_iter().collect());
        }
        _ => {}
    }
    Ok(details)
}

fn optional(url: Option<String>) -> Value {
    url.map_or(Value::Null, |url| url.as_str().into())
}

/// `GeneralUtility::explodeUrl2Array()`.
fn url_parameters(query: &str) -> Vec<(Key, Value)> {
    let parameters = query.split('&').filter(|parameter| !parameter.is_empty());
    parameters
        .map(|parameter| {
            let (name, value) = parameter.split_once('=').unwrap_or((parameter, ""));
            let name = Key::from_bytes(&rawurldecode(name.as_bytes()));
            (name, Value::String(rawurldecode(value.as_bytes())))
        })
        .collect()
}

/// `replaceRegExpCaptureGroup()`: `$1` and the like are replaced by what the visitor has asked for,
/// without anything from a question mark on.
fn with_captures(host: &dyn MiddlewareHost, redirect: &Array, mut url: Vec<u8>) -> Vec<u8> {
    let uri = &host.request().uri;
    let mut subject = rawurldecode(uri.path.as_bytes());
    let respects_query = redirect.at(&["respect_query_parameters"]);
    if respects_query.is_some_and(Value::to_bool) && !matches!(uri.query.as_str(), "" | "0") {
        subject.push(b'?');
        subject.extend(rawurldecode(uri.query.as_bytes()));
    }
    let source = redirect.at(&["source_path"]).map(to_string);
    let Ok(Some(found)) = preg_match(source.unwrap_or_default().as_bytes(), &subject) else {
        return url;
    };
    for index in 0..found.len() {
        let value = found.get(index).unwrap_or_default();
        let value = value.split(|byte| *byte == b'?').next().unwrap_or_default();
        let name = found.names().get(index).cloned().flatten();
        for key in name.into_iter().chain([index.to_string().into_bytes()]) {
            url = replace_all(&url, &[b"$", key.as_slice()].concat(), value);
        }
    }
    url
}

/// The bytes a visitor sent that are no text, as they are in an address.
fn with_encoded_bytes(url: Vec<u8>) -> String {
    String::from_utf8(url).unwrap_or_else(|error| {
        let encode = |byte: &u8| match byte.is_ascii() {
            true => char::from(*byte).to_string(),
            false => format!("%{byte:02X}"),
        };
        error.as_bytes().iter().map(encode).collect()
    })
}

/// `addQueryParams()`: those of the target replace the ones of the request.
fn add_query_params(mut query_params: Array, url: Uri) -> Uri {
    if !matches!(url.query.as_str(), "" | "0") {
        query_params = array_replace_recursive(&query_params, &parse_str(url.query.as_bytes()));
    }
    let query = http_build_query(&query_params, true);
    match String::from_utf8_lossy(&query).as_ref() {
        "" | "0" => url,
        query => url.with_query(query),
    }
}

/// `resolveSite()`: the site of the request, else that of the page or record.
fn site_for(host: &dyn MiddlewareHost, details: &Array) -> Result<Option<Rc<Site>>> {
    if let Some(site) = &host.request().site {
        return Ok(Some(site.clone()));
    }
    let number = |name: &str| details.at(&[name]).map_or(0, to_int);
    match details.at(&["type"]).map(to_string).as_deref() {
        Some("page") => host.site_of_page(number("pageuid")),
        Some("record") => {
            let identifier = details.at(&["identifier"]).map(to_string);
            site_of_record(host, &identifier.unwrap_or_default(), number("uid"))
        }
        _ => Ok(None),
    }
}

/// `resolveSiteOfRecord()`: the site that has the record and the configuration of its links, or the
/// only one with the configuration for a record outside of sites.
fn site_of_record(
    host: &dyn MiddlewareHost,
    identifier: &str,
    uid: i64,
) -> Result<Option<Rc<Site>>> {
    if identifier.is_empty() || uid <= 0 {
        return Ok(None);
    }
    let mut outside = Vec::new();
    for candidate in host.sites().sites.values() {
        let Some(table) = record_table(host, candidate, identifier)? else {
            continue;
        };
        let Some(page) = page_of_record(host, &table, uid)? else {
            continue;
        };
        match host.site_of_page(page)? {
            Some(site) if site.identifier == candidate.identifier => return Ok(Some(site)),
            Some(_) => {}
            None => outside.push(Rc::new(candidate.clone())),
        }
    }
    Ok(match outside.len() {
        1 => outside.pop(),
        _ => None,
    })
}

/// `getRecordLinkTable()`.
fn record_table(
    host: &dyn MiddlewareHost,
    site: &Site,
    identifier: &str,
) -> Result<Option<String>> {
    let Some(configuration) = host.page_ts_config(site)? else {
        return Ok(None);
    };
    let handler = format!("{identifier}.");
    let path = [
        "TCEMAIN.",
        "linkHandler.",
        &handler,
        "configuration.",
        "table",
    ];
    let table = configuration.at(&path).map(to_string);
    Ok(table.filter(|table| !table.is_empty() && host.tca().has(table)))
}

/// `getPidOfRecord()`: also of a hidden record.
fn page_of_record(host: &dyn MiddlewareHost, table: &str, uid: i64) -> Result<Option<i64>> {
    let (connection, tca) = (host.connection(), host.tca());
    let mut restrictions = Restrictions::default();
    restrictions.add(Restriction::Deleted);
    let mut query = QueryBuilder::new(&connection, &tca, restrictions);
    let uid = query.create_named_parameter(uid);
    let condition = query.expr().eq("uid", uid);
    query
        .select(&["pid"])
        .from(table, None)
        .and_where(condition);
    let row = query.fetch_one()?;
    Ok(row.map(|row| row_to_array(&row).at(&["pid"]).map_or(0, to_int)))
}
