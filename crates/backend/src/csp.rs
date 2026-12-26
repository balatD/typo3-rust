//! The Content Security Policy of the backend: `ContentSecurityPolicyHeaders`,
//! `ContentSecurityPolicyReporter`, and the module for the reports of violations
//! (`CspModuleController`, `CspAjaxController`).

use typo3_authentication::security::HashAlgo;
use typo3_csp::{
    Behavior, Compilation, Disposition, Features, Mutation, NONCE_PROXY, Policy, Report,
    ReportingUrl, Reports, Resolution, Resolutions, Source, Status, Submission, Suggestion,
    mutations_to_value,
};
use typo3_fluid_typo3::icon::IconSize;
use typo3_frontend::event::{PolicyPreparedEvent, policy_of_scope};
use typo3_frontend::{Response, ServerRequest};
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope, backend_uri_from_request};
use crate::controller::json_response;
use crate::event::InvestigateMutationsEvent;
use crate::php::to_string;
use crate::shell::{Shell, json};
use crate::template::{Button, LinkButton, ModuleTemplate};

const BACKEND: &str = "backend";

pub(crate) fn error(error: typo3_csp::Error) -> Error {
    match error {
        typo3_csp::Error::Unsupported(what) => Error::unsupported(what),
        typo3_csp::Error::Database(error) => typo3_authentication::database::database_error(error),
        // A `TypeError` or `ValueError`
        typo3_csp::Error::Exception { code: 0, message } => Error::engine(message),
        typo3_csp::Error::Exception { code, message } => {
            Error::exception("InvalidArgumentException", code, message)
        }
    }
}

/// `PolicyProvider::getDefaultReportingUriBase()` for the backend.
fn reporting_uri_base(scope: &Scope<'_>, request: &BackendRequest, absolute: bool) -> String {
    let uri = backend_uri_from_request(scope, request, "");
    let mut uri = typo3_site::uri::Uri::parse(&uri).unwrap_or_default();
    if !absolute {
        uri.scheme.clear();
        uri.host.clear();
        uri.port = None;
    }
    uri.path = format!("{}@http-reporting", uri.path);
    uri.query = "csp=report".into();
    uri.to_string()
}

/// `PolicyProvider::getReportingUrlFor()`: `None` when reporting is disabled.
pub(crate) fn reporting_url(scope: &Scope<'_>, request: &BackendRequest) -> Option<String> {
    const SETTING: &str = "contentSecurityPolicyReportingUrl";
    let settings = scope.backend.be(&[SETTING]).cloned();
    let settings: Array = [(SETTING, settings.unwrap_or(Value::Null))]
        .into_iter()
        .collect();
    let configured = typo3_frontend::php_to_site_array(&settings)
        .get(SETTING)
        .and_then(ReportingUrl::parse);
    configured.unwrap_or(ReportingUrl::Local).resolve(|| {
        typo3_csp::reporting_uri(
            &reporting_uri_base(scope, request, true),
            scope.globals.request_id.microtime,
            &scope.backend.hash,
        )
    })
}

fn resolutions(scope: &Scope<'_>) -> Result<Vec<Resolution>, Error> {
    Resolutions(&scope.instance.connection).all().map_err(error)
}

/// The mutations this request adds (`PolicyRegistry`).
fn mutations_of_request(scope: &Scope<'_>) -> Vec<Mutation> {
    let mut mutations = Vec::new();
    if scope.error_page_policy.get() {
        mutations.push(Mutation::extend("style-src-elem", vec![NONCE_PROXY]));
    }
    if let Some(origin) = scope.frame_source.borrow().as_ref()
        && let Ok(source) = Source::parse(origin)
    {
        mutations.push(Mutation::extend("frame-src", vec![source]));
    }
    mutations
}

/// The response with the `Content-Security-Policy` header of the backend.
pub(crate) fn with_backend_policy(
    scope: &Scope<'_>,
    request: &ServerRequest,
    reporting_url: &Option<String>,
    mut response: Response,
) -> Result<Response, Error> {
    let mut mutations =
        typo3_csp::mutations_of_backend(&scope.instance.policies, &resolutions(scope)?);
    mutations.extend(mutations_of_request(scope));
    let events = &scope.instance.events;
    let mut policy = policy_of_scope(events, BACKEND, Some(request), mutations)?;
    if let Some(url) = reporting_url
        && !policy.is_empty()
    {
        policy.report(url);
    }
    let event = events.dispatch(|| PolicyPreparedEvent {
        scope: BACKEND.to_string(),
        policies: vec![(Disposition::Enforce, policy.clone())],
        behavior: Behavior::default(),
        request: request.clone(),
        content: None,
        response: Some(response.clone()),
    })?;
    let use_nonce = event.and_then(|event| event.behavior.use_nonce);
    let nonce = &scope.globals.request_id.nonce;
    let is_html = response
        .headers
        .line("Content-Type")
        .starts_with("text/html");
    if policy.is_empty() {
        return Ok(response);
    }
    let compilation = Compilation {
        nonce,
        nonce_count: scope.nonce.borrow().count(),
        use_nonce,
        hashes: &[],
        contents: scope.instance,
    };
    let header = policy.compile(&compilation).map_err(error)?;
    if use_nonce == Some(false) && is_html {
        response.body = typo3_frontend::without_nonce(&response.body, nonce);
    }
    Ok(response.with_header("Content-Security-Policy", &header))
}

/// `ContentSecurityPolicyReporter`: the response of the reporting endpoint, `None` for other
/// requests. Anybody can call it, but only reports with the signature of a policy are stored.
pub(crate) fn receive_report(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Option<Response>, Error> {
    let params = &request.normalized_params;
    let base = reporting_uri_base(scope, request, false);
    if !params.request_uri.starts_with(&base) {
        return Ok(None);
    }
    let own = reporting_uri_base(scope, request, true);
    let is_report = request.server.method == "POST"
        && request.server.header_line("content-type") == "application/csp-report"
        && reporting_url(scope, request).is_some_and(|url| url.starts_with(&own));
    if !is_report {
        return Ok(Some(Response::html(
            "Submission to CSP reporting endpoint denied",
            403,
            &[],
        )));
    }
    let parameter = |name: &str| match request.query.get(&Key::from(name)) {
        Some(value @ Value::String(_)) => to_string(value),
        _ => String::new(),
    };
    let mask = scope.sys(&["ipAnonymization"]);
    let agent = request.server.server_params.get("HTTP_USER_AGENT");
    let submission = Submission {
        scope: BACKEND,
        payload: request.server.report.as_deref().unwrap_or_default(),
        request_time: &parameter("requestTime"),
        request_hash: &parameter("requestHash"),
        address: &typo3_csp::anonymize_ip(
            &params.remote_address,
            mask.map_or(1, crate::php::to_int),
        ),
        user_agent: agent.map_or("", String::as_str),
        now: scope.globals.now,
    };
    typo3_csp::receive(
        &scope.instance.connection,
        &scope.instance.report_limiter,
        &scope.backend.hash,
        &submission,
    )
    .map(|status| Some(Response::new(status)))
    .map_err(error)
}

fn features(scope: &Scope<'_>) -> Features {
    Features {
        enforce: scope.feature("security.frontend.enforceContentSecurityPolicy"),
        report: scope.feature("security.frontend.reportContentSecurityPolicy"),
    }
}

/// `CspModuleController::mainAction()`.
pub(crate) fn main_action(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    const ROUTE: &str = "content_security_policy";
    let shell = Shell::new(scope, request)?;
    let mut view = ModuleTemplate::new(&shell, ROUTE)?;
    let title = shell.sl("backend.modules.content_security_policy:title")?;
    view.set_shortcut_context(ROUTE, &title, &Array::new())?;
    view.doc_header.automatic_reload_button = false;
    let mut reload = LinkButton {
        href: shell.uri(ROUTE, &Array::new())?,
        title: shell
            .sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.reload")?,
        icon: Some(view.icon("actions-refresh", IconSize::Small)?),
        ..Default::default()
    };
    reload.attributes.set("data-csp-reports-handler", "refresh");
    view.doc_header.add_button(Button::Link(reload), "right", 1);

    let Features { enforce, report } = features(scope);
    let mut disabled = Array::new();
    if !enforce && !report {
        let dispositions: Array = [Disposition::Enforce, Disposition::Report]
            .iter()
            .map(|disposition| Value::from(disposition.name()))
            .collect();
        disabled.insert("frontend", dispositions);
    }
    let mut custom = Array::new();
    for (name, settings) in [
        ("BE", &scope.backend.configuration.backend),
        ("FE", &scope.instance.frontend),
    ] {
        let url = settings.get(&Key::from("contentSecurityPolicyReportingUrl"));
        if let Some(url) = url.filter(|url| url.to_bool()) {
            custom.insert(name, url.clone());
        }
    }
    let status: Array = [
        ("featureDisabled", Value::Array(disabled)),
        ("customReporting", Value::Array(custom)),
    ]
    .into_iter()
    .collect();
    let sites = scope.instance.sites();
    let scopes: Array = typo3_csp::scopes(sites.sites.values().map(|site| &*site.identifier))
        .into_iter()
        .map(Value::from)
        .collect();
    let has_lowlevel = scope.instance.packages.is_active("lowlevel");
    let variables: Array = [
        ("configurationStatus", Value::Array(status)),
        ("scopes", Value::Array(scopes)),
        (
            "controlUri",
            Value::from(shell.uri("ajax_security_csp_control", &Array::new())?),
        ),
        ("extLowlevelAvailable", Value::Bool(has_lowlevel)),
    ]
    .into_iter()
    .collect();
    view.render_response(Some("Security/CspModule"), None, variables)
}

/// `Scope::tryFrom()`.
fn scope_of(value: &str) -> Option<String> {
    let mut parts = value
        .split('.')
        .map(str::trim)
        .filter(|part| !part.is_empty());
    let kind = parts
        .next()
        .filter(|kind| [BACKEND, "frontend"].contains(kind))?;
    Some(match parts.next() {
        Some(site) => format!("{kind}.{site}"),
        None => kind.to_string(),
    })
}

/// `PolicyProvider::provideFor()` for the scope and the disposition of a report.
fn policy_of(
    scope: &Scope<'_>,
    resolutions: &[Resolution],
    report: &Report,
) -> Result<Policy, Error> {
    let name = scope_of(&report.scope).ok_or_else(|| {
        let message = format!(
            "Could not resolve application type from \"{}\"",
            report.scope
        );
        Error::exception("LogicException", 1677424928, message)
    })?;
    let packages = &scope.instance.policies;
    let mut mutations = Vec::new();
    if name == BACKEND && report.disposition() == Disposition::Enforce {
        mutations = typo3_csp::mutations_of_backend(packages, resolutions);
    } else if name.starts_with("frontend") {
        let sites = scope.instance.sites();
        let site = match typo3_csp::site_of_scope(&name) {
            Some(identifier) => match sites.by_identifier(identifier) {
                Ok(site) => Some(site),
                // a site that was removed has no policy
                Err(_) => return Ok(Policy::default()),
            },
            None => None,
        };
        let site = site.map(|site| {
            let configuration = site.configuration.get("contentSecurityPolicies");
            let configuration = configuration.and_then(typo3_site::Value::as_array);
            (site.identifier.as_str(), configuration)
        });
        let of_site = typo3_csp::mutations_of_site(
            packages,
            resolutions,
            site,
            report.disposition(),
            features(scope),
        );
        mutations = of_site.map_err(error)?;
    }
    mutations.extend(mutations_of_request(scope));
    Ok(policy_of_scope(
        &scope.instance.events,
        &name,
        None,
        mutations,
    )?)
}

/// `InvestigateMutationsEvent`: what the listeners, else the core, suggest for a report.
fn suggestions(
    scope: &Scope<'_>,
    policy: &Policy,
    report: &Report,
) -> Result<Vec<Suggestion>, Error> {
    let events = &scope.instance.events;
    let event = events.dispatch(|| InvestigateMutationsEvent {
        policy: policy.clone(),
        report: report.clone(),
        mutation_suggestions: Vec::new(),
    })?;
    let of_listeners = event.map_or_else(Vec::new, |event| event.mutation_suggestions);
    typo3_csp::suggestions(policy, report, of_listeners).map_err(error)
}

fn json_of(value: Array) -> Response {
    json_response(&json(&Value::Array(value), JSON_FLAGS), 200)
}

/// `JsonResponse::DEFAULT_JSON_FLAGS`.
const JSON_FLAGS: u32 = typo3_php::format::JSON_HEX_TAG
    | typo3_php::format::JSON_HEX_APOS
    | typo3_php::format::JSON_HEX_AMP
    | typo3_php::format::JSON_HEX_QUOT
    | typo3_php::format::JSON_UNESCAPED_SLASHES;

/// `CspAjaxController::handleRequest()`. The route needs its token and a system maintainer, too.
pub(crate) fn control_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    if request.server.method == "GET" {
        return Ok(Response::new(400));
    }
    let is_maintainer = scope
        .user
        .borrow()
        .as_ref()
        .is_some_and(|user| user.is_system_maintainer(&scope.auth()));
    if !is_maintainer {
        return Ok(Response::new(403));
    }
    let body = request.body.clone().unwrap_or_default();
    let field = |name: &str| body.get(&Key::from(name)).filter(|value| !value.is_null());
    let text = |name: &str| field(name).map(to_string).unwrap_or_default();
    let action = text("action");
    let summaries: Option<Vec<String>> = match field("summaries") {
        None => Some(Vec::new()),
        Some(Value::Array(list)) => Some(list.values().map(to_string).collect()),
        Some(_) => None,
    };
    let own_scope = scope_of(&text("scope"));
    let uuid = field("uuid").map(to_string);
    if uuid
        .as_ref()
        .is_some_and(|uuid| !typo3_csp::is_uuid_v4(uuid))
    {
        return Err(Error::exception(
            "Symfony\\Component\\Uid\\Exception\\InvalidArgumentException",
            0,
            "Invalid UUIDv4.",
        ));
    }
    let suggestion = match field("suggestion") {
        Some(Value::Array(suggestion)) if !suggestion.is_empty() => {
            Some(Suggestion::from_value(suggestion).map_err(error)?)
        }
        _ => None,
    };
    let reports = Reports(&scope.instance.connection);
    let update = |status: Status, summaries: &[String]| {
        let summaries: Vec<&str> = summaries.iter().map(String::as_str).collect();
        let uuids = reports.uuids_by_summary(&summaries).map_err(error)?;
        reports
            .update_status(status, &uuids, scope.globals.now)
            .map_err(error)?;
        let uuids: Array = uuids.into_iter().map(Value::from).collect();
        Ok::<_, Error>(uuids)
    };
    match (action.as_str(), summaries, uuid, suggestion, own_scope) {
        ("fetchReports", _, _, _, own_scope) => fetch_reports(scope, own_scope.as_deref()),
        ("muteReport", Some(summaries), ..) => {
            let uuids = update(Status::Muted, &summaries)?;
            Ok(json_of([("uuids", uuids)].into_iter().collect()))
        }
        ("deleteReport", Some(summaries), ..) => {
            let uuids = update(Status::Deleted, &summaries)?;
            Ok(json_of([("uuids", uuids)].into_iter().collect()))
        }
        ("deleteReports", _, _, _, own_scope) => {
            let amount = reports.remove_all(own_scope.as_deref()).map_err(error)?;
            Ok(json_of([("amount", amount as i64)].into_iter().collect()))
        }
        ("handleReport", _, Some(uuid), ..) => handle_report(scope, &uuid),
        ("mutateReport", Some(summaries), _, Some(suggestion), Some(own_scope)) => {
            let Some(Value::String(hmac)) = field("hmac") else {
                return Err(Error::exception("TypeError", 0, "The signature is missing"));
            };
            let known = suggestion.hmac(&scope.backend.hash);
            if !typo3_csp::hash_equals(&known, &String::from_utf8_lossy(hmac)) {
                return Ok(Response::new(500));
            }
            let has_report = {
                let summaries: Vec<&str> = summaries.iter().map(String::as_str).collect();
                !reports
                    .uuids_by_summary(&summaries)
                    .map_err(error)?
                    .is_empty()
            };
            if has_report {
                accept(scope, &own_scope, suggestion, &summaries)?;
            }
            let uuids = update(Status::Handled, &summaries)?;
            let initiators: Array = summaries.into_iter().map(Value::from).collect();
            let result = [("initiators", initiators), ("uuids", uuids)];
            Ok(json_of(result.into_iter().collect()))
        }
        _ => Ok(Response::new(500)),
    }
}

/// `fetchReportsAction()`.
fn fetch_reports(scope: &Scope<'_>, own_scope: Option<&str>) -> Result<Response, Error> {
    let reports = Reports(&scope.instance.connection)
        .new_by_summary(own_scope)
        .map_err(error)?;
    let resolutions = resolutions(scope)?;
    let timezone = &scope.backend.configuration.system_information.timezone;
    let timezone = crate::form_engine::render::datetime::server_zone(timezone)?;
    let date = |time: i64| typo3_backend_utility::date::php_date("Y-m-d\\TH:i:sP", time, timezone);
    let mut list = Array::new();
    for (report, count) in reports {
        let policy = policy_of(scope, &resolutions, &report)?;
        let hashes: Array = suggestions(scope, &policy, &report)?
            .iter()
            .map(|suggestion| Value::from(suggestion.hash()))
            .collect();
        let mut attributes = Array::new();
        if !hashes.is_empty() {
            attributes.push("fixable");
        }
        let mut entry = report.to_value(&date);
        entry.insert("count", count);
        entry.insert("attributes", attributes);
        entry.insert("mutationHashes", hashes);
        list.push(entry);
    }
    Ok(json_of(list))
}

/// `handleReportAction()`: the suggestions for a report, the most specific ones first.
fn handle_report(scope: &Scope<'_>, uuid: &str) -> Result<Response, Error> {
    let report = Reports(&scope.instance.connection)
        .by_uuid(uuid)
        .map_err(error)?;
    let Some(report) = report else {
        return Ok(json_of(Array::new()));
    };
    let policy = policy_of(scope, &resolutions(scope)?, &report)?;
    let mut suggestions = suggestions(scope, &policy, &report)?;
    suggestions.sort_by_key(|suggestion| std::cmp::Reverse(suggestion.priority));
    let list = suggestions
        .iter()
        .map(|suggestion| suggestion.to_value(&scope.backend.hash));
    Ok(json_of(list.collect()))
}

/// Adds a suggestion to the policy of a scope.
fn accept(
    scope: &Scope<'_>,
    own_scope: &str,
    suggestion: Suggestion,
    initiators: &[String],
) -> Result<(), Error> {
    const SECRET: &str = "TYPO3\\CMS\\Backend\\Security\\ContentSecurityPolicy\\CspAjaxController";
    let content: Array = [
        Value::from(own_scope),
        Value::from(suggestion.identifier.as_str()),
        mutations_to_value(&suggestion.mutations),
    ]
    .into_iter()
    .collect();
    let content = json(&Value::Array(content), 0);
    let resolution = Resolution {
        summary: scope.backend.hash.hmac(&content, SECRET, HashAlgo::Sha1),
        scope: own_scope.to_string(),
        identifier: suggestion.identifier,
        mutations: suggestion.mutations,
    };
    let initiators: Vec<&str> = initiators.iter().map(String::as_str).collect();
    Resolutions(&scope.instance.connection)
        .add(&resolution, &initiators, scope.globals.now)
        .map_err(error)
}
