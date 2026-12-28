//! The `typo3-condition` objects for a request: the condition `Environment` with the
//! `Context` singleton, and the TypoScript condition matcher of
//! `PrepareTypoScriptFrontendRendering::prepareConditionMatcherVariables()`.

use std::collections::HashMap;
use std::rc::Rc;

use typo3_condition::objects::{
    Aspects, Context, DateTimeAspect, LanguageAspect, NormalizedParams, Request, RequestWrapper,
    SiteObject, UserAspect, VisibilityAspect, WorkspaceAspect, record,
};
use typo3_condition::{ConditionMatcher, Environment};
use typo3_core::PackageManager;
use typo3_page::{FallbackEntry, OverlayType, Record};
use typo3_php::datetime::{DateTime, TimeZone};
use typo3_php::{Array, Value};

use crate::Error;
use crate::bridge::php_path;
use crate::http::ServerRequest;
use crate::instance::Instance;
use crate::pipeline::FrontendRequest;

/// `Typo3Version::VERSION` and `BRANCH` of the ported release.
const VERSION: &str = "14.3.13";
const BRANCH: &str = "14.3";

pub(crate) fn environment(
    application_context: &str,
    system: &Array,
    env: &HashMap<String, String>,
    packages: &PackageManager,
    context: Rc<Context>,
) -> Environment {
    let mut variables: Vec<(&String, &String)> = env.iter().collect();
    variables.sort();
    Environment {
        application_context: application_context.to_string(),
        version: VERSION.to_string(),
        branch: BRANCH.to_string(),
        dev_ip_mask: php_path(system, &["devIPmask"])
            .map(crate::bridge::php_string)
            .unwrap_or_default(),
        features: match php_path(system, &["features"]) {
            Some(Value::Array(features)) => features.clone(),
            _ => Array::new(),
        },
        env: variables
            .into_iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect(),
        packages: packages
            .active
            .iter()
            .map(|package| package.key.clone())
            .collect(),
        context,
    }
}

/// `date_default_timezone_get()`: `SYS.phpTimeZone`, else UTC.
fn time_zone(system: &Array) -> TimeZone {
    php_path(system, &["phpTimeZone"])
        .map(crate::bridge::php_string)
        .and_then(|name| TimeZone::parse(&name))
        .unwrap_or(TimeZone::Utc)
}

fn anonymous_frontend_user() -> UserAspect {
    UserAspect {
        group_ids: [Value::Int(0), Value::Int(-1)].into_iter().collect(),
        ..UserAspect::default()
    }
}

/// The `Context` as `Application::initializeContext()` leaves it.
pub(crate) fn boot_context(time: i64, system: &Array) -> Rc<Context> {
    Rc::new(Context::new(Aspects {
        date: DateTimeAspect::new(DateTime::new(time, time_zone(system))),
        visibility: VisibilityAspect::default(),
        frontend_user: anonymous_frontend_user(),
        backend_user: UserAspect::default(),
        workspace: WorkspaceAspect { id: 0 },
        language: LanguageAspect {
            id: 0,
            content_id: 0,
            overlay_type: "off".to_string(),
            fallback_chain: Array::new(),
        },
    }))
}

/// The `Context` of a request in its current state.
pub(crate) fn context(
    page: &typo3_page::Context,
    system: &Array,
    backend_user: Option<&typo3_authentication::BackendUser>,
    frontend_user: Option<&typo3_authentication::FrontendUser>,
) -> Rc<Context> {
    let visibility = page.visibility;
    let language = &page.language;
    Rc::new(Context::new(Aspects {
        date: DateTimeAspect::new(DateTime::new(page.date.timestamp, time_zone(system))),
        visibility: VisibilityAspect {
            include_hidden_pages: visibility.include_hidden_pages,
            include_hidden_content: visibility.include_hidden_content,
            include_deleted_records: visibility.include_deleted_records,
            include_scheduled_records: visibility.include_scheduled_records,
        },
        frontend_user: frontend_user_aspect(page, frontend_user),
        backend_user: backend_user_aspect(backend_user),
        workspace: WorkspaceAspect {
            id: page.workspace.id,
        },
        language: LanguageAspect {
            id: language.id,
            content_id: language.content_id(),
            overlay_type: overlay_type(language.overlay_type).to_string(),
            fallback_chain: language
                .fallback_chain
                .iter()
                .map(|entry| match entry {
                    FallbackEntry::Language(id) => Value::Int(*id),
                    FallbackEntry::Other(marker) => Value::from(marker.as_str()),
                })
                .collect(),
        },
    }))
}

/// `LanguageAspect::OVERLAYS_*`.
pub(crate) fn overlay_type(overlay_type: OverlayType) -> &'static str {
    match overlay_type {
        OverlayType::Off => "off",
        OverlayType::Mixed => "mixed",
        OverlayType::On => "on",
        OverlayType::OnWithFloating => "includeFloating",
    }
}

pub fn request_environment(
    instance: &Instance,
    page: &typo3_page::Context,
    backend_user: Option<&typo3_authentication::BackendUser>,
    frontend_user: Option<&typo3_authentication::FrontendUser>,
) -> Environment {
    environment(
        &instance.application_context,
        &instance.system,
        &instance.env,
        &instance.packages,
        context(page, &instance.system, backend_user, frontend_user),
    )
}

/// The `frontend.user` aspect: the groups of the context and the user.
fn frontend_user_aspect(
    page: &typo3_page::Context,
    user: Option<&typo3_authentication::FrontendUser>,
) -> UserAspect {
    let group_ids = &page.frontend_user.group_ids;
    let is_logged_in = user.is_some_and(|user| user.is_logged_in());
    UserAspect {
        id: user.map_or(0, |user| user.user_id()),
        username: user
            .and_then(|user| user.user_field("username"))
            .map(crate::bridge::php_string)
            .unwrap_or_default(),
        is_logged_in,
        is_admin: false,
        group_ids: group_ids.iter().map(|id| Value::Int(*id)).collect(),
        group_names: user
            .map(|user| user.group_names())
            .unwrap_or_default()
            .into_iter()
            .collect(),
        is_user_or_group_set: is_logged_in || *group_ids != [0, -1],
    }
}

/// The `backend.user` aspect (`UserAspect` of a `BackendUserAuthentication`).
pub(crate) fn backend_user_aspect(user: Option<&typo3_authentication::BackendUser>) -> UserAspect {
    let Some(user) = user.filter(|user| user.is_logged_in()) else {
        return UserAspect::default();
    };
    UserAspect {
        id: user.user_id().unwrap_or(0),
        username: user
            .user_field("username")
            .map(crate::bridge::php_string)
            .unwrap_or_default(),
        is_logged_in: true,
        is_admin: user.is_admin(),
        group_ids: user
            .user_groups_uid
            .iter()
            .map(|id| Value::Int(*id))
            .collect(),
        group_names: user
            .user_groups
            .values()
            .map(|group| {
                group
                    .get(&typo3_php::Key::from("title"))
                    .map(crate::bridge::php_string)
                    .unwrap_or_default()
            })
            .collect(),
        is_user_or_group_set: true,
    }
}

fn normalized_params(
    params: &crate::NormalizedParams,
    accept_encoding: String,
) -> NormalizedParams {
    NormalizedParams {
        http_host: params.http_host.clone(),
        is_https: params.is_https,
        request_host: params.request_host.clone(),
        request_host_only: params.request_host_only.clone(),
        request_port: params.request_port,
        script_name: params.script_name.clone(),
        request_uri: params.request_uri.clone(),
        request_url: params.request_url.clone(),
        request_script: params.request_script.clone(),
        request_dir: params.request_dir.clone(),
        is_behind_reverse_proxy: params.is_behind_reverse_proxy,
        remote_address: params.remote_address.clone(),
        script_filename: params.script_filename.clone(),
        document_root: params.document_root.clone(),
        site_url: params.site_url.clone(),
        site_path: params.site_path.clone(),
        site_script: params.site_script.clone(),
        path_info: params.path_info.clone(),
        http_referer: params.http_referer.clone(),
        http_user_agent: params.http_user_agent.clone(),
        http_accept_encoding: accept_encoding,
        http_accept_language: params.http_accept_language.clone(),
        remote_host: params.remote_host.clone(),
        query_string: params.query_string.clone(),
    }
}

/// The request of a condition, without the attributes of the frontend.
fn server_request(server: &ServerRequest, params: Option<&crate::NormalizedParams>) -> Request {
    let mut headers = Array::new();
    for (name, values) in server.headers.all() {
        headers.insert(
            name.as_str(),
            values.iter().map(String::as_str).collect::<Array>(),
        );
    }
    Request {
        query_params: typo3_condition::objects::site_array(&server.query_params),
        parsed_body: server.parsed_body.as_ref().map_or(Value::Null, |body| {
            Value::Array(typo3_condition::objects::site_array(body))
        }),
        headers,
        cookie_params: server
            .cookie_params
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect(),
        site: Value::Null,
        language: Value::Null,
        normalized_params: params
            .map(|params| normalized_params(params, server.header_line("Accept-Encoding"))),
        routing: None,
        frontend_user: None,
    }
}

/// The variables `BackendConfigurationManager::getTypoScriptSetup()` gives the conditions;
/// `root_line` runs from the tree root down to the page.
pub(crate) fn backend_matcher(
    environment: &Environment,
    server: &ServerRequest,
    params: &crate::NormalizedParams,
    site: Option<&typo3_site::Site>,
    page_id: i64,
    root_line: &[Record],
) -> Result<ConditionMatcher, Error> {
    let site = site.map_or_else(SiteObject::null, |site| SiteObject::new(site.clone()));
    let site = Value::object(site);
    let request = Request {
        site: site.clone(),
        ..server_request(server, Some(params))
    };
    let mut variables = Array::new();
    variables.insert("request", Value::object(RequestWrapper::new(Some(request))));
    variables.insert("pageId", Value::Int(page_id));
    // Upstream takes the first page of the sorted root line: the root page.
    let page = root_line.first().map(record).unwrap_or_default();
    variables.insert("page", Value::Array(page));
    variables.insert(
        "fullRootLine",
        root_line
            .iter()
            .map(|row| Value::Array(record(row)))
            .collect::<Array>(),
    );
    variables.insert("site", site);
    ConditionMatcher::new(variables, environment).map_err(|error| {
        Error::exception(
            error.code.max(0) as u64,
            format!("{}: {}", error.class, error.message),
        )
    })
}

/// `IncludeTreeConditionMatcherVisitor` with the variables of
/// `prepareConditionMatcherVariables()`. Root lines are given in PHP iteration order:
/// `full_root_line` from the page up, `local_root_line` from the local root down.
#[allow(clippy::too_many_arguments)]
pub(crate) fn matcher(
    environment: &Environment,
    request: &FrontendRequest<'_>,
    page_id: i64,
    page: &Record,
    full_root_line: &[Record],
    local_root_line: &[Record],
    frontend_user: Option<&typo3_authentication::FrontendUser>,
) -> Result<ConditionMatcher, Error> {
    let mut variables = request_variables(request, frontend_user);
    variables.insert("pageId", Value::Int(page_id));
    variables.insert("page", Value::Array(record(page)));
    let mut full = Array::new();
    for (index, row) in full_root_line.iter().enumerate().rev() {
        full.insert(
            (full_root_line.len() - 1 - index) as i64,
            Value::Array(record(row)),
        );
    }
    variables.insert("fullRootLine", full);
    variables.insert(
        "localRootLine",
        local_root_line
            .iter()
            .map(|row| Value::Array(record(row)))
            .collect::<Array>(),
    );
    ConditionMatcher::new(variables, environment).map_err(|error| {
        Error::exception(
            error.code.max(0) as u64,
            format!("{}: {}", error.class, error.message),
        )
    })
}

/// The `Resolver` of a context with its variables.
pub(crate) fn resolver(
    context: &str,
    mut variables: Array,
    of_request: &Array,
    environment: &Environment,
) -> typo3_extbase::ConditionResolver {
    for (name, value) in of_request.iter() {
        variables.insert(name.clone(), value.clone());
    }
    let resolver = typo3_condition::Resolver::new(context, variables, environment);
    Box::new(move |expression, variables| {
        resolver
            .evaluate_with(expression, variables)
            .map_err(|error| typo3_extbase::Error::new(error.class, error.code, error.message))
    })
}

/// Expressions of modules, with "request", "site" and "siteLanguage".
pub struct BackendConditions {
    environment: Environment,
    variables: Array,
}

impl BackendConditions {
    pub fn new(
        instance: &Instance,
        server: &ServerRequest,
        params: &crate::NormalizedParams,
        site: Option<&typo3_site::Site>,
        context: &typo3_page::Context,
        user: Option<&typo3_authentication::BackendUser>,
    ) -> Self {
        let site = site.map_or_else(SiteObject::null, |site| SiteObject::new(site.clone()));
        let site = Value::object(site);
        let request = Request {
            site: site.clone(),
            ..server_request(server, Some(params))
        };
        let mut variables = Array::new();
        variables.insert("request", Value::object(RequestWrapper::new(Some(request))));
        variables.insert("site", site);
        variables.insert("siteLanguage", Value::Null);
        Self {
            environment: request_environment(instance, context, user, None),
            variables,
        }
    }

    /// The environment for the conditions of routes.
    pub fn environment(&self) -> &Environment {
        &self.environment
    }

    /// The `Resolver` of a context with its variables.
    pub fn resolver(&self, context: &str, variables: Array) -> typo3_extbase::ConditionResolver {
        resolver(context, variables, &self.variables, &self.environment)
    }
}

/// "request", "site" and "siteLanguage" as conditions see them.
pub(crate) fn request_variables(
    request: &FrontendRequest<'_>,
    frontend_user: Option<&typo3_authentication::FrontendUser>,
) -> Array {
    let site = Rc::new(match request.site {
        Some(site) => SiteObject::new(site.clone()),
        None => SiteObject::null(),
    });
    let language = match &request.language {
        Some(language) => site
            .language(language.language_id)
            .filter(|object| object.language() == language)
            .map_or_else(
                || {
                    Value::object(typo3_condition::objects::SiteLanguageObject::new(
                        language.clone(),
                    ))
                },
                |object| Value::Object(object),
            ),
        None => Value::Null,
    };
    let wrapped = Request {
        site: Value::Object(site.clone()),
        language: language.clone(),
        routing: request.page_arguments.clone(),
        frontend_user: frontend_user.map(|user| typo3_condition::objects::FrontendUser {
            user: user.user.clone().map_or(Value::Null, Value::Array),
            session: Some(user.session.data().clone()),
        }),
        ..server_request(&request.server, request.normalized_params.as_ref())
    };
    let mut variables = Array::new();
    variables.insert("request", Value::object(RequestWrapper::new(Some(wrapped))));
    variables.insert("site", Value::Object(site));
    variables.insert("siteLanguage", language);
    variables
}

/// `IncludeTreeConditionMatcherVisitor` with the variables of `PageTsConfigFactory::create()`;
/// `root_line` runs from the tree root down to the page.
pub(crate) fn page_ts_config_matcher(
    environment: &Environment,
    site: Option<&typo3_site::Site>,
    page_id: i64,
    page: &Array,
    root_line: &[Array],
) -> Result<ConditionMatcher, Error> {
    let mut variables = Array::new();
    variables.insert(
        "fullRootLine",
        root_line
            .iter()
            .cloned()
            .map(Value::Array)
            .collect::<Array>(),
    );
    let site = site.map_or_else(SiteObject::null, |site| SiteObject::new(site.clone()));
    variables.insert("site", Value::object(site));
    variables.insert("page", Value::Array(page.clone()));
    variables.insert("pageId", Value::Int(page_id));
    ConditionMatcher::new(variables, environment).map_err(|error| {
        Error::exception(
            error.code.max(0) as u64,
            format!("{}: {}", error.class, error.message),
        )
    })
}
