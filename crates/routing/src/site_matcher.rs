//! `Routing\SiteMatcher` with `SiteRouteResult`, `BestUrlMatcher` and `MatchedRoute`.

use std::cmp::Ordering;

use indexmap::IndexMap;
use typo3_php::pcre;
use typo3_site::uri::Uri;
use typo3_site::value::{Array, Value};
use typo3_site::{Site, SiteLanguage};

use crate::php::{can_be_interpreted_as_integer, idn_to_ascii, rawurldecode, smart_strcmp};
use crate::request::Request;
use crate::symfony::{RequestContext, Route, RouteCollection, RouteOptions, SiteTarget};
use crate::uri::with_path;
use crate::{Environment, Error, null_site_language};

/// `SiteRouteResult`: the site (`None` for `NullSite`), language and remaining path.
#[derive(Debug, Clone)]
pub struct SiteRouteResult<'a> {
    pub uri: Uri,
    pub site: Option<&'a Site>,
    pub language: Option<SiteLanguage>,
    pub tail: String,
}

/// `SiteMatcher`.
pub struct SiteMatcher<'a> {
    environment: Environment<'a>,
}

/// A route that matched, with what `BestUrlMatcher` sorts by.
struct MatchedRoute {
    target: SiteTarget,
    tail: String,
    fallback: bool,
    host_score: i32,
    path_score: i64,
}

fn capture(found: &pcre::Captures, index: usize) -> Option<String> {
    found
        .get(index)
        .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
}

impl<'a> SiteMatcher<'a> {
    pub fn new(environment: Environment<'a>) -> Self {
        Self { environment }
    }

    /// `matchRequest()`.
    pub fn match_request(&self, request: &Request) -> Result<SiteRouteResult<'a>, Error> {
        let uri = canonicalize_uri(&request.uri, request)?;
        let page_id = query_or_body(request, "id")
            .filter(can_be_interpreted_as_integer)
            .map(|id| id.to_int())
            .filter(|id| *id > 0);
        let language_id = query_or_body(request, "L")
            .filter(can_be_interpreted_as_integer)
            .map(|id| id.to_int())
            .filter(|id| *id >= 0);
        let mut result = self.match_site_by_uri(&uri)?;
        if self
            .environment
            .configuration
            .allow_insecure_site_resolution_by_query_parameters
            && let (Some(page_id), Some(language_id)) = (page_id, language_id)
        {
            return self.match_site_by_query_parameters(page_id, language_id, result, &uri);
        }
        if page_id.is_some() && result.language.is_none() {
            result.language = Some(match result.site {
                Some(site) => site
                    .default_language()
                    .cloned()
                    .unwrap_or_else(null_site_language),
                None => null_site_language(),
            });
        }
        if let (Some(language_id), Some(_)) = (language_id, page_id) {
            let language = match result.site {
                Some(site) => site.language_by_id(language_id).ok().cloned(),
                None => (language_id == 0).then(null_site_language),
            };
            if let Some(language) = language {
                result.language = Some(language);
            }
        }
        Ok(result)
    }

    /// `matchByPageId()`: `None` stands for `NullSite`.
    pub fn match_by_page_id(&self, page_id: i64) -> Result<Option<&'a Site>, Error> {
        self.environment.site_by_page_id(page_id, "")
    }

    fn route_collection(&self) -> Result<RouteCollection, Error> {
        let mut collection = RouteCollection::default();
        for (index, site) in self.environment.sites.sites.values().enumerate() {
            let route = site_route(
                &site.base,
                SiteTarget {
                    site: index,
                    language: None,
                },
                true,
            )?;
            collection.add(format!("site_{}", site.identifier), route);
            for language in site.languages.values() {
                let target = SiteTarget {
                    site: index,
                    language: Some(language.language_id),
                };
                let route = site_route(&language.base, target, false)?;
                collection.add(
                    format!("site_{}_{}", site.identifier, language.language_id),
                    route,
                );
            }
        }
        Ok(collection)
    }

    fn match_site_by_uri(&self, uri: &Uri) -> Result<SiteRouteResult<'a>, Error> {
        let collection = self.route_collection()?;
        let host = if uri.host.is_empty() || uri.host == "0" {
            String::new()
        } else {
            idn_to_ascii(&uri.host).unwrap_or_default()
        };
        let context = RequestContext::new("", &host, &uri.scheme, 80, 443);
        let mut path = rawurldecode(uri.path.as_bytes());
        if path.is_empty() {
            path = b"/".to_vec();
        }
        let mut matched = pre_match_collection(&path, &collection, &context)?;
        matched.sort_by(|a, b| self.sort_matched_routes(a, b));
        let Some(best) = matched.into_iter().next() else {
            return Ok(SiteRouteResult {
                uri: uri.clone(),
                site: None,
                language: None,
                tail: String::new(),
            });
        };
        let site = &self.environment.sites.sites[best.target.site];
        Ok(SiteRouteResult {
            uri: uri.clone(),
            site: Some(site),
            language: best
                .target
                .language
                .and_then(|id| site.languages.get(&id).cloned()),
            tail: best.tail,
        })
    }

    fn sort_matched_routes(&self, a: &MatchedRoute, b: &MatchedRoute) -> Ordering {
        if a.fallback != b.fallback {
            return a.fallback.cmp(&b.fallback);
        }
        if a.host_score != b.host_score {
            return b.host_score.cmp(&a.host_score);
        }
        if a.path_score != b.path_score {
            return b.path_score.cmp(&a.path_score);
        }
        let identifier =
            |route: &MatchedRoute| &self.environment.sites.sites[route.target.site].identifier;
        smart_strcmp(identifier(b), identifier(a))
    }

    fn match_site_by_query_parameters(
        &self,
        page_id: i64,
        language_id: i64,
        fallback: SiteRouteResult<'a>,
        uri: &Uri,
    ) -> Result<SiteRouteResult<'a>, Error> {
        let Some(site) = self.environment.site_by_page_id(page_id, "")? else {
            return Ok(fallback);
        };
        let Ok(language) = site.language_by_id(language_id) else {
            return Ok(fallback);
        };
        Ok(SiteRouteResult {
            uri: uri.clone(),
            site: Some(site),
            language: Some(language.clone()),
            tail: String::new(),
        })
    }
}

fn query_or_body(request: &Request, name: &str) -> Option<Value> {
    request
        .query_params
        .get(name)
        .filter(|value| !value.is_null())
        .or_else(|| {
            request
                .parsed_body
                .as_ref()
                .and_then(|body| body.get(name))
                .filter(|value| !value.is_null())
        })
        .cloned()
}

/// `canonicalizeUri()`: removes the script name (index.php) from the path.
fn canonicalize_uri(uri: &Uri, request: &Request) -> Result<Uri, Error> {
    if uri.path.is_empty() {
        return Ok(uri.clone());
    }
    let Some(normalized) = &request.normalized_params else {
        return Ok(uri.clone());
    };
    let url_path = uri.path.trim_start_matches('/');
    let script_name = normalized.script_name.trim_start_matches('/');
    let script_path = normalized.site_path.trim_start_matches('/');
    if !script_name.is_empty() && url_path.starts_with(script_name) {
        let offset = script_name.chars().count().min(url_path.len());
        let rest = String::from_utf8_lossy(&url_path.as_bytes()[offset..]).into_owned();
        return with_path(uri, &format!("/{script_path}{rest}"));
    }
    Ok(uri.clone())
}

/// A route of `getRouteCollectionForAllSites()`.
fn site_route(uri: &Uri, target: SiteTarget, fallback: bool) -> Result<Route, Error> {
    let decoded = rawurldecode(uri.path.as_bytes());
    let base_path = if decoded.is_empty() || decoded == b"0" {
        "/".to_string()
    } else {
        String::from_utf8(decoded).map_err(|_| {
            Error::new(
                "LogicException",
                0,
                "Cannot mix UTF-8 requirements with non-UTF-8 pattern.",
            )
        })?
    };
    let mut requirements = IndexMap::new();
    requirements.insert(
        "tail".to_string(),
        if base_path.ends_with('/') {
            ".*"
        } else {
            "(?:/.*)?"
        }
        .to_string(),
    );
    if let Some(port) = uri.port() {
        requirements.insert("port".to_string(), port.to_string());
    }
    let host = if uri.host.is_empty() || uri.host == "0" {
        String::new()
    } else if fallback {
        uri.host.clone()
    } else {
        idn_to_ascii(&uri.host).unwrap_or_default()
    };
    let schemes = if uri.scheme.is_empty() {
        Vec::new()
    } else {
        vec![uri.scheme.clone()]
    };
    let mut defaults = Array::new();
    defaults.insert("tail", Value::from(""));
    Route::new(
        &format!("{base_path}{{tail}}"),
        defaults,
        &requirements,
        RouteOptions {
            utf8: true,
            fallback,
            site: Some(target),
            ..RouteOptions::default()
        },
        &host,
        schemes,
    )
}

/// `BestUrlMatcher::preMatchCollection()`.
fn pre_match_collection(
    pathinfo: &[u8],
    routes: &RouteCollection,
    context: &RequestContext,
) -> Result<Vec<MatchedRoute>, Error> {
    let mut matched = Vec::new();
    let trimmed = {
        let end = pathinfo
            .iter()
            .rposition(|byte| *byte != b'/')
            .map_or(0, |p| p + 1);
        if end == 0 {
            b"/".to_vec()
        } else {
            pathinfo[..end].to_vec()
        }
    };
    for (_, route) in routes.iter() {
        let compiled = route.compile()?;
        let static_prefix = compiled.static_prefix.trim_end_matches('/');
        if !static_prefix.is_empty() && !trimmed.starts_with(static_prefix.as_bytes()) {
            continue;
        }
        let position = compiled.regex.rfind('$').expect("anchored");
        let has_trailing_slash = compiled.regex.as_bytes()[position - 1] == b'/';
        let start = position - usize::from(has_trailing_slash);
        let regex = format!(
            "{}/?${}",
            &compiled.regex[..start],
            &compiled.regex[position + 1..]
        );
        let Ok(Some(mut found)) = pcre::preg_match(regex.as_bytes(), pathinfo) else {
            continue;
        };
        let mut has_trailing_var = trimmed != pathinfo
            && matches!(
                pcre::preg_match(br"#\{[\w\x80-\xFF]+\}/?$#", route.path().as_bytes()),
                Ok(Some(_))
            );
        if has_trailing_var {
            let last = found.get(compiled.path_variables.len());
            let condition = has_trailing_slash
                || last.is_none_or(|last| last.last().is_some_and(|byte| *byte != b'/'));
            if condition
                && let Ok(Some(trimmed_match)) = pcre::preg_match(regex.as_bytes(), &trimmed)
            {
                if has_trailing_slash {
                    found = trimmed_match;
                } else {
                    has_trailing_var = false;
                }
            }
        }
        let mut host_score = 0;
        if let Some(host_regex) = &compiled.host_regex {
            match pcre::preg_match(host_regex.as_bytes(), context.host.as_bytes()) {
                Ok(Some(host_match)) => {
                    let full = host_match.get(0).unwrap_or_default();
                    if !full.is_empty() && full != b"0" {
                        host_score = 1;
                    }
                }
                _ => continue,
            }
        }
        if pathinfo != b"/" && !has_trailing_var && has_trailing_slash == (trimmed == pathinfo) {
            continue;
        }
        if !route.schemes().is_empty() && !route.has_scheme(&context.scheme) {
            continue;
        }
        let tail_index = found
            .names()
            .iter()
            .position(|name| name.as_deref() == Some(b"tail".as_slice()));
        let tail = tail_index
            .and_then(|index| capture(&found, index))
            .unwrap_or_default();
        let complete = found.get(0).unwrap_or_default();
        let tail_match = found.get(1).unwrap_or_default();
        let path_score = if tail_match.is_empty() {
            complete.len() as i64
        } else {
            typo3_php::string::rfind(complete, tail_match).map_or(0, |position| position as i64)
        };
        matched.push(MatchedRoute {
            target: route.options.site.expect("site route"),
            tail,
            fallback: route.options.fallback,
            host_score,
            path_score,
        });
    }
    Ok(matched)
}
