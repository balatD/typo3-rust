//! `ContentSecurityPolicyReporter` and `ContentSecurityPolicyHeaders`: the policies of a site in
//! the headers of its pages, and the endpoint browsers report violations to.

use typo3_csp::{
    Behavior, Compilation, Disposition, DispositionConfiguration, Features, Mutation, NONCE_PROXY,
    Policy, ReportingUrl, Resolutions, Source, Submission,
};
use typo3_page_renderer::csp::Aspect;
use typo3_page_renderer::{ConsumableNonce, Directive};
use typo3_php::Value as PhpValue;
use typo3_site::Array;
use typo3_site::uri::Uri;

use crate::Error;
use crate::application::Next;
use crate::event::{PolicyPreparedEvent, listener_error, policy_of_scope};
use crate::http::Response;
use crate::pipeline::{FrontendRequest, Scope};

pub(crate) fn error(error: typo3_csp::Error) -> Error {
    match error {
        typo3_csp::Error::Unsupported(what) => Error::unsupported(what),
        // A `TypeError` or `ValueError`
        typo3_csp::Error::Exception { code: 0, message } => Error::Engine(message),
        typo3_csp::Error::Exception { code, message } => {
            Error::exception(code.max(0) as u64, message)
        }
        error => Error::Engine(error.to_string()),
    }
}

/// `PolicyBag`.
pub(crate) struct PolicyBag {
    dispositions: Vec<(Disposition, DispositionConfiguration)>,
    behavior: Behavior,
    /// Empty until the page was generated.
    policies: Vec<(Disposition, Policy)>,
    /// Whether the page has parts that are not cached.
    has_uncached: bool,
}

/// `contentSecurityPolicies` of the site.
fn configuration<'a>(request: &FrontendRequest<'a>) -> Option<&'a Array> {
    request
        .site?
        .configuration
        .get("contentSecurityPolicies")?
        .as_array()
}

/// `Scope::frontendSite()`.
fn scope_name(request: &FrontendRequest<'_>) -> String {
    match request.site {
        Some(site) => format!("frontend.{}", site.identifier),
        None => "frontend".to_string(),
    }
}

fn features(scope: &Scope<'_>) -> Features {
    let is_on = |name: &str| {
        let feature = scope.instance.sys(&["features", name]);
        feature.is_some_and(PhpValue::to_bool)
    };
    Features {
        enforce: is_on("security.frontend.enforceContentSecurityPolicy"),
        report: is_on("security.frontend.reportContentSecurityPolicy"),
    }
}

/// `PolicyProvider::getDefaultReportingUriBase()`.
fn reporting_uri_base(request: &FrontendRequest<'_>, absolute: bool) -> String {
    let params = request.normalized_params.as_ref();
    let mut uri = match request
        .language_or_default()
        .filter(|_| request.site.is_some())
    {
        Some(language) => {
            let mut uri = language.base.clone();
            uri.path = format!("{}/", uri.path.trim_end_matches('/'));
            uri
        }
        None => {
            let path = params.map_or("/", |params| &params.site_path);
            Uri::parse(path).unwrap_or_default()
        }
    };
    if !absolute {
        uri.scheme.clear();
        uri.host.clear();
        uri.port = None;
    } else if uri.scheme.is_empty() || uri.host.is_empty() {
        let current = params.and_then(|params| Uri::parse(&params.site_url).ok());
        let current = current.unwrap_or_default();
        uri.port = current.port();
        uri.scheme = current.scheme;
        uri.host = current.host;
    }
    uri.path = format!("{}@http-reporting", uri.path);
    uri.query = "csp=report".into();
    uri.to_string()
}

/// `PolicyProvider::getReportingUrlFor()`.
fn reporting_url(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    configuration: &DispositionConfiguration,
) -> Option<String> {
    let instance = scope.instance;
    let configured = configuration.reporting_url.clone().or_else(|| {
        let setting = instance
            .frontend
            .get(&typo3_php::Key::from("contentSecurityPolicyReportingUrl"))?;
        ReportingUrl::parse(&crate::bridge::php_to_site_value(setting))
    });
    configured.unwrap_or(ReportingUrl::Local).resolve(|| {
        let time = (scope.globals.microtime * 1_000_000.0).round() as i64;
        typo3_csp::reporting_uri(&reporting_uri_base(request, true), time, &instance.hash)
    })
}

/// `ContentSecurityPolicyReporter`.
pub(super) fn reporter<'a>(
    scope: &Scope<'a>,
    request: FrontendRequest<'a>,
    next: Next<'_, 'a>,
) -> Result<Response, Error> {
    let Some(params) = request.normalized_params.as_ref() else {
        return next(request);
    };
    if !params
        .request_uri
        .starts_with(&reporting_uri_base(&request, false))
    {
        return next(request);
    }
    let base = reporting_uri_base(&request, true);
    let is_report = request.server.method == "POST"
        && request.server.header_line("content-type") == "application/csp-report"
        && typo3_csp::disposition_map(configuration(&request), features(scope))
            .iter()
            .any(|(_, configuration)| {
                reporting_url(scope, &request, configuration)
                    .is_some_and(|url| url.starts_with(&base))
            });
    if !is_report {
        return Ok(Response::html(
            "Submission to CSP reporting endpoint denied",
            403,
            &[],
        ));
    }
    let name = scope_name(&request);
    let parameter = |name: &str| {
        let value = request.server.query_params.get(name);
        value
            .and_then(typo3_site::Value::as_str)
            .unwrap_or_default()
    };
    let mask = scope.instance.sys(&["ipAnonymization"]);
    let mask = mask.map_or(1, typo3_authentication::php::to_int);
    let agent = request.server.server_params.get("HTTP_USER_AGENT");
    let submission = Submission {
        scope: &name,
        payload: request.server.report.as_deref().unwrap_or_default(),
        request_time: parameter("requestTime"),
        request_hash: parameter("requestHash"),
        address: &typo3_csp::anonymize_ip(&params.remote_address, mask),
        user_agent: agent.map_or("", String::as_str),
        now: scope.globals.now,
    };
    let instance = scope.instance;
    typo3_csp::receive(
        &instance.connection,
        &instance.report_limiter,
        &instance.hash,
        &submission,
    )
    .map(Response::new)
    .map_err(error)
}

/// `ContentSecurityPolicyHeaders`.
pub(super) fn headers<'a>(
    scope: &Scope<'a>,
    request: FrontendRequest<'a>,
    next: Next<'_, 'a>,
) -> Result<Response, Error> {
    let Some(bag) = policy_bag(scope, &request) else {
        return next(request);
    };
    *scope.policy_bag.borrow_mut() = Some(bag);
    let site = request.clone();
    let response = next(request)?;
    let nonce = scope.page_renderer.borrow().nonce().cloned();
    let nonce = nonce.unwrap_or_else(|| ConsumableNonce::new(&*scope.globals.request_id.nonce));
    let is_page = site.page_information.is_some();
    apply(scope, &site, response, &nonce, &[], is_page)
}

/// `ContentSecurityPolicyHeaders::applyToResponse()` for error pages. Their template uses the
/// nonce for its styles, which `ErrorPageController` adds to the policy.
pub(crate) fn apply_to_response(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    response: Response,
) -> Result<Response, Error> {
    let Some(bag) = policy_bag(scope, request) else {
        return Ok(response);
    };
    *scope.policy_bag.borrow_mut() = Some(bag);
    let mut nonce = ConsumableNonce::new(&*scope.globals.request_id.nonce);
    nonce.consume();
    let styles = [Mutation::extend("style-src-elem", vec![NONCE_PROXY])];
    let is_page = scope.replaces_cacheable_page.get();
    apply(scope, request, response, &nonce, &styles, is_page)
}

/// `None` when the site has no active disposition.
fn policy_bag(scope: &Scope<'_>, request: &FrontendRequest<'_>) -> Option<PolicyBag> {
    let configuration = configuration(request);
    let dispositions = typo3_csp::disposition_map(configuration, features(scope));
    (!dispositions.is_empty()).then(|| PolicyBag {
        dispositions,
        behavior: Behavior::of_site(configuration),
        policies: Vec::new(),
        has_uncached: false,
    })
}

/// The policies of `PolicyProvider::prepare()`.
fn prepare(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    additional: &[Mutation],
) -> Result<(), Error> {
    let mut bag = scope.policy_bag.borrow_mut();
    let Some(bag) = bag.as_mut().filter(|bag| bag.policies.is_empty()) else {
        return Ok(());
    };
    let resolutions = Resolutions(&scope.instance.connection)
        .all()
        .map_err(error)?;
    let site = request.site.map(|site| {
        let configuration = configuration(request);
        (site.identifier.as_str(), configuration)
    });
    for (disposition, configuration) in &bag.dispositions {
        let mut mutations = typo3_csp::mutations_of_site(
            &scope.instance.policies,
            &resolutions,
            site,
            *disposition,
            features(scope),
        )
        .map_err(error)?;
        mutations.extend_from_slice(&scope.policy_mutations.borrow());
        mutations.extend_from_slice(additional);
        let events = &scope.instance.events;
        let own_scope = scope_name(request);
        let mut policy = policy_of_scope(events, &own_scope, Some(&request.server), mutations)
            .map_err(listener_error)?;
        if !policy.is_empty()
            && let Some(url) = reporting_url(scope, request, configuration)
        {
            policy.report(&url);
        }
        bag.policies.push((*disposition, policy));
    }
    Ok(())
}

impl PolicyBag {
    /// `PolicyPreparedEvent`, after the core's own listener.
    fn dispatch_prepared(
        &mut self,
        scope: &Scope<'_>,
        request: &FrontendRequest<'_>,
        content: Option<&str>,
        response: Option<&Response>,
    ) -> Result<(), Error> {
        let event = scope.instance.events.dispatch(|| PolicyPreparedEvent {
            scope: scope_name(request),
            policies: self.policies.clone(),
            behavior: self.behavior,
            request: request.server.clone(),
            content: content.map(str::to_string),
            response: response.cloned(),
        });
        if let Some(event) = event.map_err(listener_error)? {
            self.behavior = event.behavior;
        }
        Ok(())
    }

    /// `AvoidContentSecurityPolicyNonceEventListener`: a page that is cached as a whole does
    /// without a nonce if nothing needs it.
    fn avoid_nonce(&mut self, nonce: &ConsumableNonce, is_empty: bool, is_cacheable: bool) {
        if self.behavior.use_nonce.is_some() || !is_cacheable {
            return;
        }
        let consumed = |directives: &[&str]| {
            [Directive::ScriptSrcElem, Directive::StyleSrcElem]
                .into_iter()
                .any(|directive| {
                    directives.contains(&directive.value())
                        && nonce.count_inline(Some(Aspect::Directive(directive))) > 0
                })
        };
        if nonce.count() == 0
            || is_empty
            || self
                .policies
                .iter()
                .all(|(_, policy)| typo3_csp::is_nonce_avoidable(policy, consumed))
        {
            self.behavior.use_nonce = Some(false);
        }
    }
}

/// The content of a generated page as the cache gets it.
pub(crate) struct PreparedPage {
    pub content: String,
    /// The nonce that has to be replaced in later requests.
    pub nonce: Option<String>,
}

/// What `RequestHandler::handle()` does with the nonce of a generated page.
pub(crate) fn prepare_page(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    content: &str,
    has_uncached: bool,
) -> Result<Option<PreparedPage>, Error> {
    let page_renderer = scope.page_renderer.borrow();
    let Some(nonce) = page_renderer.nonce() else {
        return Ok(None);
    };
    prepare(scope, request, &[])?;
    let mut bag = scope.policy_bag.borrow_mut();
    let Some(bag) = bag.as_mut() else {
        return Ok(None);
    };
    let is_cacheable = scope.cache_instruction.is_caching_allowed() && !has_uncached;
    bag.avoid_nonce(nonce, content.is_empty(), is_cacheable);
    bag.dispatch_prepared(scope, request, Some(content), None)?;
    let use_nonce = bag
        .behavior
        .use_nonce
        .unwrap_or(nonce.count() > 0 || has_uncached);
    bag.has_uncached = has_uncached || use_nonce;
    Ok(Some(PreparedPage {
        content: match bag.behavior.use_nonce {
            Some(false) => without_nonce(content, &nonce.value),
            _ => content.to_string(),
        },
        nonce: use_nonce.then(|| nonce.value.clone()),
    }))
}

/// A page of the cache has parts that are not cached.
pub(crate) fn restore_page(scope: &Scope<'_>, has_uncached: bool) {
    if let Some(bag) = scope.policy_bag.borrow_mut().as_mut() {
        bag.has_uncached = has_uncached;
    }
}

/// `ResponseService::dropNonceFromHtml()`.
pub fn without_nonce(html: &str, nonce: &str) -> String {
    let attribute = format!("nonce=\"{nonce}\"");
    let mut parts = html.split(&attribute);
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        out.truncate(
            out.trim_end_matches([' ', '\t', '\n', '\r', '\x0B', '\x0C'])
                .len(),
        );
        out.push_str(part);
    }
    out.replace(nonce, "")
}

fn apply(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    mut response: Response,
    nonce: &ConsumableNonce,
    additional: &[Mutation],
    is_page: bool,
) -> Result<Response, Error> {
    if [Disposition::Enforce, Disposition::Report]
        .iter()
        .any(|disposition| response.headers.has(disposition.header()))
    {
        return Ok(response);
    }
    let is_new = scope
        .policy_bag
        .borrow()
        .as_ref()
        .is_some_and(|bag| bag.policies.is_empty());
    prepare(scope, request, additional)?;
    let mut bag = scope.policy_bag.borrow_mut();
    let Some(bag) = bag.as_mut() else {
        return Ok(response);
    };
    let is_cacheable = is_page && scope.cache_instruction.is_caching_allowed() && !bag.has_uncached;
    bag.avoid_nonce(nonce, response.body.is_empty(), is_cacheable);
    bag.dispatch_prepared(scope, request, None, Some(&response))?;
    let hashes = match bag.behavior.use_hash {
        Some(true) => hashes(scope),
        _ => Vec::new(),
    };
    let compilation = Compilation {
        nonce: &nonce.value,
        nonce_count: nonce.count(),
        use_nonce: bag.behavior.use_nonce,
        hashes: &hashes,
        contents: scope.instance,
    };
    for (disposition, policy) in &bag.policies {
        if !policy.is_empty() {
            let header = policy.compile(&compilation).map_err(error)?;
            response = response.with_header(disposition.header(), &header);
        }
    }
    if is_new
        && bag.behavior.use_nonce == Some(false)
        && response
            .headers
            .line("Content-Type")
            .starts_with("text/html")
    {
        response.body = without_nonce(&response.body, &nonce.value);
    }
    Ok(response)
}

/// `DirectiveHashCollection::asMutationCollections()`.
fn hashes(scope: &Scope<'_>) -> Vec<Mutation> {
    let mut by_directive: Vec<(&'static str, Vec<String>)> = Vec::new();
    for (_, directives) in scope.page_renderer.borrow().hashes.entries() {
        for (directive, hashes) in directives {
            let index = by_directive
                .iter()
                .position(|(name, _)| *name == directive)
                .unwrap_or_else(|| {
                    by_directive.push((directive, Vec::new()));
                    by_directive.len() - 1
                });
            for hash in hashes {
                if !by_directive[index].1.contains(&hash) {
                    by_directive[index].1.push(hash);
                }
            }
        }
    }
    by_directive
        .into_iter()
        .flat_map(|(directive, hashes)| {
            hashes.into_iter().filter_map(move |hash| {
                let source = Source::parse(&format!("'{hash}'")).ok()?;
                Some(Mutation::extend(directive, vec![source]))
            })
        })
        .collect()
}
