//! `Routing\PageRouter` with `PageUriMatcher` and `RouteSorter`.

use std::cmp::Ordering;
use std::rc::Rc;

use indexmap::IndexMap;
use typo3_page::{Context, Field, PageInput, PageRepository, Record};
use typo3_php::pcre;
use typo3_site::uri::Uri;
use typo3_site::value::{Array, Key, Value};
use typo3_site::{Site, SiteLanguage};

use crate::aspect::{Aspect, MappableProcessor, create_aspects};
use crate::cache_hash::CacheHashCalculator;
use crate::enhancer::{Enhancer, mount_point_variable, resolve_type};
use crate::page_arguments::PageArguments;
use crate::php::{
    array_diff_key, array_merge, can_be_interpreted_as_integer, http_build_query, intersect_names,
    parse_str, rawurldecode,
};
use crate::request::Request;
use crate::site_matcher::SiteRouteResult;
use crate::slug_candidates::SlugCandidateProvider;
use crate::symfony::{
    GenerateError, ReferenceType, RequestContext, Route, RouteCollection, RouteOptions, generate,
};
use crate::uri::{with_fragment, with_query};
use crate::{
    Environment, Error, ROUTE_NOT_FOUND, UNSUPPORTED, language_aspect, null_site_language,
};

/// The page to generate a URI for: a page id or a page record.
#[derive(Debug, Clone)]
pub enum RouteTarget {
    PageId(i64),
    Record(Record),
}

/// `RouterInterface::ABSOLUTE_URL` / `ABSOLUTE_PATH`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UriType {
    AbsoluteUrl,
    AbsolutePath,
}

/// `PageRouter`: bound to a site and a context.
pub struct PageRouter<'a, 's> {
    environment: Environment<'a>,
    site: &'s Site,
    context: Context,
    cache_hash_calculator: CacheHashCalculator,
}

fn route_not_found(code: i64, message: String) -> Error {
    Error::new(ROUTE_NOT_FOUND, code, message)
}

fn int(record: &Record, name: &str) -> i64 {
    record.get(name).map_or(0, Field::as_int)
}

fn isset(record: &Record, name: &str) -> bool {
    record.get(name).is_some_and(|value| *value != Field::Null)
}

/// The `preg_match()` result array: named groups before their numbered entries.
fn match_attributes(found: &pcre::Captures) -> Array {
    let mut attributes = Array::new();
    for index in 0..found.len() {
        let value = Value::String(
            String::from_utf8_lossy(found.get(index).unwrap_or_default()).into_owned(),
        );
        if let Some(Some(name)) = found.names().get(index) {
            attributes.insert(
                Key::from(String::from_utf8_lossy(name).into_owned()),
                value.clone(),
            );
        }
        attributes.insert(index as i64, value);
    }
    attributes
}

impl<'a, 's> PageRouter<'a, 's> {
    /// `new PageRouter($site, $context)`; fails like the `CacheHashConfiguration` it creates.
    pub fn new(
        environment: Environment<'a>,
        site: &'s Site,
        context: Context,
    ) -> Result<Self, Error> {
        Ok(Self {
            cache_hash_calculator: CacheHashCalculator::new(environment.configuration)?,
            environment,
            site,
            context,
        })
    }

    /// `matchRequest()`.
    pub fn match_request(
        &self,
        request: &Request,
        previous: &SiteRouteResult,
    ) -> Result<PageArguments, Error> {
        let provider =
            SlugCandidateProvider::new(&self.environment, self.context.clone(), self.site);
        let query = &request.query_params;
        let page_type = query
            .get("type")
            .filter(|value| value.is_scalar())
            .map_or_else(|| "0".to_string(), Value::to_php_string);
        if let Some(request_id) = query.get("id").filter(|value| !value.is_null()) {
            if can_be_interpreted_as_integer(request_id)
                && request_id.to_int() > 0
                && let Some(page_id) = provider
                    .real_page_id(request_id.to_int())?
                    .filter(|id| *id != 0)
            {
                return Ok(PageArguments::new(
                    page_id,
                    page_type,
                    &Array::new(),
                    &Array::new(),
                    query,
                ));
            }
            return Err(route_not_found(
                1557839801,
                "The requested page does not exist.".to_string(),
            ));
        }
        let url_path = &previous.tail;
        let Some(language) = &previous.language else {
            return Err(Error::new(
                "TypeError",
                0,
                "PageSlugCandidateProvider::getCandidatesForPath(): Argument #2 ($language) must be of type SiteLanguage, null given",
            ));
        };
        let prefixed = format!("/{}", url_path.trim_start_matches('/'));
        let candidates = provider.candidates_for_path(&prefixed, language)?;
        if candidates.is_empty() {
            return Err(route_not_found(
                1538389999,
                format!("No page candidates found for path \"{prefixed}\""),
            ));
        }
        let mut full = RouteCollection::default();
        for page in candidates {
            let default_language_id = if page.get("l10n_parent").is_some_and(Field::is_truthy) {
                int(&page, "l10n_parent")
            } else {
                int(&page, "uid")
            };
            let path = page.get("slug").map(Field::as_string).unwrap_or_default();
            let mut collection = RouteCollection::default();
            let default_route = Route::new(
                &path,
                Array::new(),
                &IndexMap::new(),
                RouteOptions {
                    utf8: true,
                    page: Some(page.clone()),
                    ..RouteOptions::default()
                },
                "",
                Vec::new(),
            )?;
            collection.add("default".to_string(), default_route);
            let enhancers = self.enhancers_for_page(default_language_id, language, &page)?;
            for enhancer in enhancers.iter().filter(|enhancer| enhancer.is_decorating()) {
                enhancer.decorate_for_matching(&mut collection, url_path)?;
            }
            for enhancer in enhancers.iter().filter(|enhancer| enhancer.is_routing()) {
                enhancer.enhance_for_matching(&mut collection)?;
            }
            let mut prefix = format!(
                "page_{}",
                page.get("_LOCALIZED_UID")
                    .filter(|value| **value != Field::Null)
                    .or_else(|| page.get("uid"))
                    .map(Field::as_string)
                    .unwrap_or_default()
            );
            if isset(&page, "MPvar") {
                prefix.push_str(&format!(
                    "_MP_{}",
                    page.get("MPvar")
                        .map(Field::as_string)
                        .unwrap_or_default()
                        .replace(',', "")
                ));
            }
            collection.add_name_prefix(&format!("{prefix}_"));
            full.add_collection(collection);
        }
        let attempts = if prefixed.ends_with('/') {
            vec![prefixed.clone(), prefixed.trim_end_matches('/').to_string()]
        } else {
            vec![prefixed.clone(), format!("{prefixed}/")]
        };
        for attempt in attempts {
            if let Some((name, result)) = self.match_routes(&full, &attempt)? {
                let route = full.get(&name).expect("matched route");
                if self.is_route_really_valid_for_language(route, language)? {
                    return self.build_page_arguments(route, &result, query);
                }
                break;
            }
        }
        Err(route_not_found(
            1538389998,
            format!("No route found for path \"{url_path}\""),
        ))
    }

    /// `PageUriMatcher::match()`.
    fn match_routes(
        &self,
        routes: &RouteCollection,
        url_path: &str,
    ) -> Result<Option<(String, Array)>, Error> {
        // The tail was decoded by the site matcher already; upstream decodes it again.
        let mut path = rawurldecode(url_path.as_bytes());
        for (name, route) in routes.iter() {
            // A decorated path stays in effect for the following routes, as upstream
            // overwrites `$urlPath` with it.
            if let Some(decorated) = &route.options.decorated_route_path {
                path = rawurldecode(decorated.as_bytes());
            }
            let compiled = route.compile()?;
            if !compiled.static_prefix.is_empty()
                && !path.starts_with(compiled.static_prefix.as_bytes())
            {
                continue;
            }
            let Ok(Some(found)) = pcre::preg_match(compiled.regex.as_bytes(), &path) else {
                continue;
            };
            let mut attributes = match_attributes(&found);
            if !MappableProcessor::resolve(&self.environment, route, &mut attributes)? {
                continue;
            }
            attributes.insert("_route", Value::String(name.clone()));
            let mut result = route.defaults().clone();
            for (key, value) in attributes.iter() {
                if matches!(key, Key::String(_)) && !value.is_null() {
                    result.insert(key.clone(), value.clone());
                }
            }
            return Ok(Some((name.clone(), result)));
        }
        Ok(None)
    }

    /// `generateUri()`; `language` stands for a `SiteLanguage` given as `_language`.
    pub fn generate_uri(
        &self,
        route: &RouteTarget,
        parameters: &Array,
        language: Option<&SiteLanguage>,
        fragment: &str,
        uri_type: UriType,
    ) -> Result<Uri, Error> {
        let environment = &self.environment;
        let mut parameters = parameters.clone();
        parameters.remove("id");
        let language_option = parameters
            .remove("_language")
            .filter(|value| !value.is_null());
        let mut language = match (language, language_option) {
            (Some(language), _) => language.clone(),
            (None, Some(option)) => self.site.language_by_id(option.to_int())?.clone(),
            (None, None) => self
                .site
                .default_language()
                .cloned()
                .unwrap_or_else(null_site_language),
        };
        let page_id = match route {
            RouteTarget::PageId(id) => *id,
            RouteTarget::Record(record) => int(record, "uid"),
        };
        let context = Context {
            language: language_aspect(&language),
            ..self.context.clone()
        };
        let repository = environment.page_repository(context);
        let mut page = match route {
            RouteTarget::Record(record)
                if ["uid", "sys_language_uid", "l10n_parent", "slug"]
                    .iter()
                    .all(|name| isset(record, name))
                    && int(record, "sys_language_uid") == language.language_id
                    && (int(record, "l10n_parent") == 0 || isset(record, "_LOCALIZED_UID")) =>
            {
                record.clone()
            }
            _ => repository.get_page(page_id, true)?,
        };
        let mut page_path = page
            .get("slug")
            .filter(|v| **v != Field::Null)
            .map(Field::as_string)
            .unwrap_or_default();
        if let Some(mount_point) = parameters.get("MP").filter(|value| value.truthy()).cloned() {
            let mount_point = mount_point.to_php_string();
            let pairs: Vec<&str> = mount_point.split(',').collect();
            page_path = resolve_mount_point_parameter_into_page_slug(
                page_id,
                &page_path,
                &pairs,
                &repository,
            )?;
            let mount_point_page = pairs[0]
                .split('-')
                .nth(1)
                .map_or(0, crate::php::string_to_int);
            let target_languages: IndexMap<i64, SiteLanguage> =
                match environment.site_by_page_id(mount_point_page, "")? {
                    Some(site) => site
                        .enabled_languages()
                        .map(|l| (l.language_id, l.clone()))
                        .collect(),
                    None => IndexMap::from([(0, null_site_language())]),
                };
            if let Some(target) = target_languages.get(&language.language_id) {
                language = target.clone();
            }
            page.insert("MPvar".to_string(), Field::Text(mount_point));
            parameters.remove("MP");
        }
        let mut original = parameters.clone();
        let mut collection = RouteCollection::default();
        let default_route = Route::new(
            &format!("/{}", page_path.trim_start_matches('/')),
            Array::new(),
            &IndexMap::new(),
            RouteOptions {
                utf8: true,
                page: Some(page.clone()),
                ..RouteOptions::default()
            },
            "",
            Vec::new(),
        )?;
        collection.add("default".to_string(), default_route);
        original.remove("cHash");
        let enhancers = self.enhancers_for_page(page_id, &language, &page)?;
        for enhancer in enhancers.iter().filter(|enhancer| enhancer.is_routing()) {
            enhancer.enhance_for_generation(&mut collection, &original)?;
        }
        for enhancer in enhancers.iter().filter(|enhancer| enhancer.is_decorating()) {
            enhancer.decorate_for_generation(&mut collection, &original)?;
        }
        let request_context = request_context_from_language(&language);
        if let Some(default_route) = collection.get_mut("default") {
            default_route.options.is_default = true;
        }
        let routes = sort_routes_for_generation(&collection, &original)?;
        let reference_type = match uri_type {
            UriType::AbsolutePath => ReferenceType::AbsolutePath,
            UriType::AbsoluteUrl => ReferenceType::AbsoluteUrl,
        };
        let mut generated: Option<(Uri, PageArguments)> = None;
        for (name, candidate) in &routes {
            let mut route_parameters = candidate
                .options
                .deflated_parameters
                .clone()
                .unwrap_or_else(|| original.clone());
            if !MappableProcessor::generate(environment, candidate, &mut route_parameters)? {
                continue;
            }
            let (url, applied_defaults) = match generate(
                environment,
                &collection,
                &request_context,
                name,
                &route_parameters,
                reference_type,
            ) {
                Ok(result) => result,
                Err(GenerateError::NoMatch) => continue,
                Err(GenerateError::Error(error)) => return Err(error),
            };
            let uri = Uri::parse(&url)?;
            let mut remaining = parse_str(&uri.query);
            if let Some(enhancer) = candidate
                .options
                .enhancer
                .as_ref()
                .filter(|enhancer| enhancer.is_routing())
            {
                remaining = enhancer.inflate_parameters(&remaining, &Array::new())?;
            }
            let arguments = self.build_page_arguments(
                candidate,
                &array_merge(&applied_defaults, &route_parameters),
                &remaining,
            )?;
            generated = Some((uri, arguments));
            break;
        }
        let Some((mut uri, arguments)) = generated else {
            return Err(Error::new(
                "TYPO3\\CMS\\Core\\Routing\\InvalidRouteArgumentsException",
                1538390230,
                format!("Uri could not be built for page \"{page_id}\""),
            ));
        };
        if arguments.are_dirty() {
            return Err(Error::new(
                "TYPO3\\CMS\\Core\\Routing\\InvalidRouteArgumentsException",
                1537613247,
                "Route arguments are dirty",
            ));
        }
        if !arguments.dynamic_arguments().is_empty() {
            let calculator = &self.cache_hash_calculator;
            let mut hash_parameters = arguments.dynamic_arguments().clone();
            hash_parameters.insert("id", Value::Int(page_id));
            let relevant = calculator.relevant_parameters(&http_build_query(&hash_parameters))?;
            let cache_hash = calculator.calculate_cache_hash(&relevant);
            let mut query = arguments.query_arguments().clone();
            if !cache_hash.is_empty() {
                query.insert("cHash", Value::String(cache_hash));
            }
            uri = with_query(&uri, &http_build_query(&query))?;
        }
        if !fragment.is_empty() && fragment != "0" {
            uri = with_fragment(&uri, fragment);
        }
        Ok(uri)
    }

    /// `getEnhancersForPage()`.
    fn enhancers_for_page(
        &self,
        page_id: i64,
        language: &SiteLanguage,
        page: &Record,
    ) -> Result<Vec<Rc<Enhancer>>, Error> {
        let mut enhancers = Vec::new();
        let Some(Value::Array(configurations)) = self.site.configuration.get("routeEnhancers")
        else {
            return Ok(enhancers);
        };
        for configuration in configurations.values() {
            let configuration = configuration.as_array().cloned().unwrap_or_default();
            if let Some(Value::Array(limitations)) = configuration.get("limitToPages")
                && !self.matches_page_limitation(limitations, page_id, page, language)?
            {
                continue;
            }
            let mut enhancer = Enhancer::create(&configuration)?;
            if let Some(aspects) = configuration.get("aspects").filter(|value| value.truthy()) {
                let aspects = aspects.as_array().cloned().unwrap_or_default();
                enhancer.set_aspects(create_aspects(
                    &self.environment,
                    &aspects,
                    language,
                    self.site,
                )?);
            }
            enhancers.push(Rc::new(enhancer));
        }
        Ok(enhancers)
    }

    /// `matchesPageLimitation()`.
    fn matches_page_limitation(
        &self,
        limitations: &Array,
        page_id: i64,
        page: &Record,
        language: &SiteLanguage,
    ) -> Result<bool, Error> {
        for limitation in limitations.values() {
            match limitation {
                Value::Int(id) => {
                    if *id == page_id {
                        return Ok(true);
                    }
                }
                Value::String(expression) if !expression.is_empty() => {
                    if page.is_empty() {
                        continue;
                    }
                    let evaluate = self
                        .environment
                        .limit_to_pages
                        .ok_or_else(|| Error::new(UNSUPPORTED, 0, "expressions in limitToPages"))?;
                    if let Ok(true) = evaluate(expression, page, self.site, language) {
                        return Ok(true);
                    }
                }
                _ => {}
            }
        }
        Ok(false)
    }

    /// `isRouteReallyValidForLanguage()`.
    fn is_route_really_valid_for_language(
        &self,
        route: &Route,
        language: &SiteLanguage,
    ) -> Result<bool, Error> {
        let tca = self.environment.tca;
        if !tca.is_language_aware("pages") {
            return Ok(true);
        }
        let page = route.options.page.clone().unwrap_or_default();
        let field = tca.language_field("pages").unwrap_or_default();
        let language_id = int(&page, &field);
        if language.language_id == 0 || language.language_id == language_id {
            return Ok(true);
        }
        let default_page_id = if language_id > 0 {
            int(&page, "l10n_parent")
        } else {
            int(&page, "uid")
        };
        let repository = self.environment.page_repository(self.context.clone());
        let localized = repository.get_page_overlay(
            PageInput::Uid(default_page_id),
            Some(&typo3_page::LanguageAspect::new(language.language_id)),
        )?;
        Ok(localized.is_empty())
    }

    /// `buildPageArguments()`.
    fn build_page_arguments(
        &self,
        route: &Route,
        results: &Array,
        remaining: &Array,
    ) -> Result<PageArguments, Error> {
        let variables = route.path_variables()?;
        let mut route_arguments = intersect_names(results, &variables);
        assert_maximum_static_mappable_amount(route, &route_arguments)?;
        if let Some(enhancer) = route
            .options
            .enhancer
            .as_ref()
            .filter(|enhancer| enhancer.is_routing())
        {
            return enhancer.build_result(route, results, remaining);
        }
        let page = route.options.page.clone().unwrap_or_default();
        let page_id = if int(&page, "l10n_parent") > 0 {
            int(&page, "l10n_parent")
        } else if int(&page, "t3ver_oid") > 0 {
            int(&page, "t3ver_oid")
        } else {
            int(&page, "uid")
        };
        let mut remaining = remaining.clone();
        let page_type = resolve_type(route, &mut remaining, true);
        if let Some(mount_point) = mount_point_variable(&page) {
            route_arguments.insert("MP", mount_point);
        }
        Ok(PageArguments::new(
            page_id,
            page_type,
            &route_arguments,
            &Array::new(),
            &remaining,
        ))
    }
}

/// `assertMaximumStaticMappableAmount()`.
fn assert_maximum_static_mappable_amount(route: &Route, arguments: &Array) -> Result<(), Error> {
    let names: Vec<String> = arguments.keys().map(Key::to_php_string).collect();
    if names.is_empty() {
        return Ok(());
    }
    let mappers = route.filter_aspects(
        |aspect: &Aspect| aspect.is_static_mappable() && aspect.is_countable(),
        &names,
    );
    if mappers.is_empty() {
        return Ok(());
    }
    let product: f64 = mappers
        .values()
        .map(|mapper| mapper.count() as f64)
        .product();
    if product > 10000.0 {
        return Err(Error::new(
            "OverflowException",
            1537696772,
            "Possible range of all mappers is larger than 10000 items",
        ));
    }
    Ok(())
}

/// `RequestContextFactory::fromSiteLanguage()`.
fn request_context_from_language(language: &SiteLanguage) -> RequestContext {
    let base = &language.base;
    let scheme = base.scheme.as_str();
    let port = base.port().map(i64::from);
    RequestContext::new(
        base.path.trim_end_matches('/'),
        &base.host,
        if scheme.is_empty() || scheme == "0" {
            "https"
        } else {
            scheme
        },
        if scheme == "http" {
            port.unwrap_or(80)
        } else {
            80
        },
        if scheme == "https" {
            port.unwrap_or(443)
        } else {
            443
        },
    )
}

/// `resolveMountPointParameterIntoPageSlug()`.
fn resolve_mount_point_parameter_into_page_slug(
    page_id: i64,
    page_path: &str,
    pairs: &[&str],
    repository: &PageRepository,
) -> Result<String, Error> {
    let mut prefixes_to_remove = Vec::new();
    let mut prefixes_to_add = Vec::new();
    for pair in pairs {
        let mut ids = pair.split('-').map(crate::php::string_to_int);
        let mount_root = ids.next().unwrap_or(0);
        let mounted_page = ids.next().unwrap_or(0);
        let info = repository.get_mount_point_info(mounted_page, None)?;
        if info == typo3_page::MountPointInfo::None {
            continue;
        }
        if page_id == mounted_page {
            continue;
        }
        let slug = |record: Record| {
            let slug = record.get("slug").map(Field::as_string).unwrap_or_default();
            if slug == "/" { String::new() } else { slug }
        };
        prefixes_to_add.push(slug(repository.get_page_no_check(mounted_page)?));
        prefixes_to_remove.push(slug(repository.get_page_no_check(mount_root)?));
    }
    prefixes_to_add.reverse();
    prefixes_to_remove.reverse();
    let mut page_path = page_path.to_string();
    let mut additions = prefixes_to_add.into_iter();
    for prefix in prefixes_to_remove {
        let replacement = additions.next().unwrap_or_default();
        if !prefix.is_empty() && page_path.starts_with(&prefix) {
            page_path = page_path[prefix.len()..].to_string();
        }
        let rest = if page_path != "/" {
            format!("/{}", page_path.trim_start_matches('/'))
        } else {
            String::new()
        };
        page_path = format!("{replacement}{rest}");
    }
    Ok(page_path)
}

/// The parameters of a route for sorting: deflated ones or the original parameters.
fn route_parameters<'r>(route: &'r Route, original: &'r Array) -> &'r Array {
    route
        .options
        .deflated_parameters
        .as_ref()
        .unwrap_or(original)
}

fn names(variables: &[String]) -> Array {
    variables
        .iter()
        .enumerate()
        .map(|(index, name)| (Key::from(name.as_str()), Value::Int(index as i64)))
        .collect()
}

/// `RouteSorter::compareForGeneration()`.
fn compare_for_generation(a: &Route, b: &Route, original: &Array) -> Result<Ordering, Error> {
    const LATER: i64 = 1;
    const EARLIER: i64 = -1;
    let to_ordering = |value: i64| value.cmp(&0);
    match (a.options.is_default, b.options.is_default) {
        (true, true) => return Ok(Ordering::Equal),
        (true, false) => return Ok(to_ordering(LATER)),
        (false, true) => return Ok(to_ordering(-LATER)),
        _ => {}
    }
    let (variables_a, variables_b) = (a.path_variables()?, b.path_variables()?);
    match (variables_a.is_empty(), variables_b.is_empty()) {
        (true, true) => return Ok(Ordering::Equal),
        (true, false) => return Ok(to_ordering(LATER)),
        (false, true) => return Ok(to_ordering(-LATER)),
        _ => {}
    }
    let (all_a, all_b) = (names(&variables_a), names(&variables_b));
    let (parameters_a, parameters_b) =
        (route_parameters(a, original), route_parameters(b, original));
    let missing_a = array_diff_key(&all_a, parameters_a);
    let missing_b = array_diff_key(&all_b, parameters_b);
    if missing_a.is_empty() && missing_b.is_empty() {
        return Ok(to_ordering(
            (all_a.len() as i64 - all_b.len() as i64) * EARLIER,
        ));
    }
    if missing_a.is_empty() {
        return Ok(to_ordering(EARLIER));
    }
    if missing_b.is_empty() {
        return Ok(to_ordering(-EARLIER));
    }
    let mandatory_a = array_diff_key(&array_diff_key(&all_a, a.defaults()), parameters_a);
    let mandatory_b = array_diff_key(&array_diff_key(&all_b, b.defaults()), parameters_b);
    if mandatory_a.is_empty() && !mandatory_b.is_empty() {
        return Ok(to_ordering(EARLIER));
    }
    if !mandatory_a.is_empty() && mandatory_b.is_empty() {
        return Ok(to_ordering(-EARLIER));
    }
    let (defaults_a, defaults_b) = (
        intersect_names(a.defaults(), &variables_a),
        intersect_names(b.defaults(), &variables_b),
    );
    let missing_defaults = array_diff_key(&defaults_a, parameters_a).len() as i64
        - array_diff_key(&defaults_b, parameters_b).len() as i64;
    if missing_defaults != 0 {
        return Ok(to_ordering(missing_defaults * LATER));
    }
    let defaults = defaults_a.len() as i64 - defaults_b.len() as i64;
    if defaults != 0 {
        return Ok(to_ordering(defaults * LATER));
    }
    Ok(Ordering::Equal)
}

/// `RouteSorter::sortRoutesForGeneration()`.
fn sort_routes_for_generation(
    collection: &RouteCollection,
    original: &Array,
) -> Result<Vec<(String, Route)>, Error> {
    let mut routes: Vec<(String, Route)> = collection
        .iter()
        .map(|(name, route)| (name.clone(), route.clone()))
        .collect();
    for (_, route) in &routes {
        route.compile()?;
    }
    routes.sort_by(|(_, a), (_, b)| {
        compare_for_generation(a, b, original).unwrap_or(Ordering::Equal)
    });
    Ok(routes)
}
