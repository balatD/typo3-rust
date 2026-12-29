//! `Redirect\RedirectHandler` with `RedirectModeHandler`, `Configuration\RedirectConfiguration` and
//! `Validation\RedirectUrlValidator`: where a login or logout leads to.

use typo3_extbase::mvc::ActionContext;
use typo3_extbase::{Error, Result};
use typo3_fluid_typo3::php::{php_empty, trim_explode, value_to_string};
use typo3_html::utility::{LocalUrlContext, is_valid_url, sanitize_local_url};
use typo3_php::array::ArrayPath;
use typo3_php::pcre::preg_replace;
use typo3_php::url::parse_url;
use typo3_php::{Array, Value};

use crate::event::ModifyRedirectUrlValidationResultEvent;
use crate::repository::UserRepository;
use crate::{int, is_logged_in, parameter, text};

/// `RedirectMode`.
mod mode {
    pub const LOGIN: &str = "login";
    pub const LOGOUT: &str = "logout";
    pub const LOGIN_ERROR: &str = "loginError";
    pub const GETPOST: &str = "getpost";
    pub const USER_LOGIN: &str = "userLogin";
    pub const GROUP_LOGIN: &str = "groupLogin";
    pub const REFERRER: &str = "referer";
    pub const REFERRER_DOMAINS: &str = "refererDomains";
}

/// `RedirectConfiguration`.
pub(crate) struct RedirectConfiguration {
    modes: Vec<String>,
    first_mode: String,
    page_on_login: i64,
    domains: String,
    page_on_login_error: i64,
    page_on_logout: i64,
}

impl RedirectConfiguration {
    /// `fromSettings()`.
    pub(crate) fn from_settings(settings: &Array) -> Result<Self> {
        let modes = match settings.at(&["redirectMode"]) {
            Some(Value::Array(modes)) => modes
                .values()
                .map(value_to_string)
                .collect::<Result<_, _>>()?,
            _ => trim_explode(",", &text(settings, &["redirectMode"])?, true),
        };
        Ok(Self {
            modes,
            first_mode: text(settings, &["redirectFirstMethod"])?,
            page_on_login: int(settings, "redirectPageLogin"),
            domains: text(settings, &["domains"])?,
            page_on_login_error: int(settings, "redirectPageLoginError"),
            page_on_logout: int(settings, "redirectPageLogout"),
        })
    }

    fn has(&self, mode: &str) -> bool {
        self.modes.iter().any(|configured| configured == mode)
    }
}

/// `processRedirect()`: the address after a login or logout, empty for none.
pub(crate) fn process_redirect(
    context: &mut ActionContext,
    login_type: &str,
    configuration: &RedirectConfiguration,
    referrer_option: &str,
) -> Result<String> {
    let logged_in = is_logged_in(context);
    if login_type == "login" && !logged_in && configuration.has(mode::LOGIN_ERROR) {
        return positive_page_uri(context, configuration.page_on_login_error);
    }
    let mut urls = Vec::new();
    for mode in &configuration.modes {
        let url = match login_type {
            "login" if logged_in => after_login(context, mode, configuration, referrer_option)?,
            "logout" if mode == mode::LOGOUT => {
                positive_page_uri(context, configuration.page_on_logout)?
            }
            _ => String::new(),
        };
        if !url.is_empty() {
            urls.push(url);
        }
    }
    let url = if php_empty(&configuration.first_mode) {
        urls.pop()
    } else {
        urls.into_iter().next()
    };
    Ok(url.unwrap_or_default())
}

/// `handleSuccessfulLogin()`.
fn after_login(
    context: &mut ActionContext,
    mode: &str,
    configuration: &RedirectConfiguration,
    referrer_option: &str,
) -> Result<String> {
    let extbase = context.extbase.clone();
    let repository = UserRepository::new(&extbase);
    match mode {
        mode::GROUP_LOGIN => {
            for group in extbase.services().frontend_user()?.user_groups.keys() {
                match repository.find_redirect_page("fe_groups", *group)? {
                    Some(page) if page > 0 => return page_uri(context, page),
                    _ => {}
                }
            }
            Ok(String::new())
        }
        mode::USER_LOGIN => {
            let user = extbase.services().frontend_user()?.user_id();
            match repository.find_redirect_page("fe_users", user)? {
                Some(page) => page_uri(context, page),
                None => Ok(String::new()),
            }
        }
        mode::LOGIN if configuration.page_on_login != 0 => {
            page_uri(context, configuration.page_on_login)
        }
        mode::GETPOST => requested_url(context),
        mode::REFERRER if referrer_option != "off" => Ok(without_login_type(&referrer(context)?)),
        mode::REFERRER_DOMAINS if referrer_option.is_empty() => {
            if php_empty(&configuration.domains) {
                return Ok(String::new());
            }
            let url = referrer(context)?;
            if php_empty(&url) || !is_allowed_domain(&url, &configuration.domains) {
                return Ok(String::new());
            }
            Ok(without_login_type(&url))
        }
        _ => Ok(String::new()),
    }
}

/// Whether the host is one of the domains or below one. As upstream, addresses without a host or
/// without a path are not checked.
fn is_allowed_domain(url: &str, domains: &str) -> bool {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"));
    let host = rest
        .and_then(|rest| rest.split_once('/'))
        .map(|(host, _)| host);
    let is_host = |host: &&str| {
        !host.is_empty()
            && host
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'.' || c == b'-')
    };
    let Some(host) = host.filter(is_host) else {
        return true;
    };
    trim_explode(",", domains, true).iter().any(|domain| {
        host.strip_suffix(domain.as_str())
            .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
    })
}

/// Avoids a logout right after the login.
fn without_login_type(url: &str) -> String {
    let url = preg_replace(b"/[&?]logintype=[a-z]+/", b"", url.as_bytes(), -1);
    String::from_utf8_lossy(&url.unwrap_or_default()).into_owned()
}

fn positive_page_uri(context: &mut ActionContext, page: i64) -> Result<String> {
    if page > 0 {
        page_uri(context, page)
    } else {
        Ok(String::new())
    }
}

/// `buildUriForPageUid()`.
fn page_uri(context: &mut ActionContext, page: i64) -> Result<String> {
    context.uri_builder.reset().target_page_uid = Some(page);
    context.uri_builder.build()
}

/// `getLoginFormRedirectUrl()` unless redirects are disabled.
pub(crate) fn login_form_redirect_url(
    context: &ActionContext,
    configuration: &RedirectConfiguration,
) -> Result<String> {
    if configuration.has(mode::GETPOST) {
        requested_url(context)
    } else {
        Ok(String::new())
    }
}

/// `getRedirectUrlRequestParam()`: the validated `return_url` or `redirect_url` of the request.
fn requested_url(context: &ActionContext) -> Result<String> {
    let request = context.extbase.services().request();
    let mut url = String::new();
    for name in ["return_url", "redirect_url"] {
        if php_empty(&url) {
            url =
                parameter(&request, name).map_or(Ok(String::new()), |url| value_to_string(&url))?;
        }
    }
    validated(context, url)
}

/// `RedirectModeHandler::getReferrer()`.
fn referrer(context: &ActionContext) -> Result<String> {
    let request = context.extbase.services().request();
    let url =
        parameter(&request, "referer").map_or(Ok(String::new()), |url| value_to_string(&url))?;
    validated(context, url)
}

/// `getReferrerForLoginForm()`. The form of an error page leads back to the requested address.
pub(crate) fn referrer_for_login_form(context: &ActionContext) -> Result<String> {
    let modes = trim_explode(",", &text(&context.settings, &["redirectMode"])?, false);
    let uses_referrer = |mode: &String| [mode::REFERRER, mode::REFERRER_DOMAINS].contains(&&**mode);
    if !modes.iter().any(uses_referrer) {
        return Ok(String::new());
    }
    let services = context.extbase.services();
    let request = services.request();
    let option = request
        .query_params
        .at(&["tx_felogin_login", "redirectReferrer"]);
    if option.and_then(Value::as_str) == Some("off") {
        return Ok(String::new());
    }
    let url = match (
        services.http()?.original_uri,
        parameter(&request, "referer"),
    ) {
        (Some(url), _) => url,
        (None, Some(url)) => value_to_string(&url)?,
        (None, None) => text(&services.http()?.normalized_params, &["httpReferer"])?,
    };
    validated(context, url)
}

fn validated(context: &ActionContext, url: String) -> Result<String> {
    Ok(if is_valid(context, &url)? {
        url
    } else {
        String::new()
    })
}

/// `RedirectUrlValidator::isValid()`: whether an address of the request may be redirected to.
fn is_valid(context: &ActionContext, url: &str) -> Result<bool> {
    if url.is_empty() {
        return Ok(false);
    }
    let params = context.extbase.services().http()?.normalized_params;
    let valid = is_relative_url(context, &params, url)?
        || is_in_current_domain(&params, url)?
        || is_in_local_domain(context, url)?;
    let event = context
        .extbase
        .dispatch(|| ModifyRedirectUrlValidationResultEvent {
            redirect_url: url.to_owned(),
            validation_result: valid,
            request: context.request.clone(),
        })?;
    Ok(event.map_or(valid, |event| event.validation_result))
}

fn html_error(error: typo3_html::Error) -> Error {
    Error::unsupported(format!("the check of a redirect address: {error}"))
}

fn is_relative_url(context: &ActionContext, params: &Array, url: &str) -> Result<bool> {
    let services = context.extbase.services();
    let lock_root_paths = match services
        .configuration_variables()
        .at(&["BE", "lockRootPath"])
    {
        Some(Value::Array(paths)) => paths
            .values()
            .map(|path| Ok(value_to_string(path)?.into_bytes()))
            .collect::<Result<_>>()?,
        Some(Value::String(path)) if !path.is_empty() => vec![path.clone()],
        _ => Vec::new(),
    };
    let site_path = text(params, &["sitePath"])?;
    let url = sanitize_local_url(
        url,
        &LocalUrlContext {
            site_url: &text(params, &["siteUrl"])?,
            site_path: &site_path,
            script_name: &text(params, &["scriptName"])?,
            project_path: &services.fluid().services().environment.project_path,
            lock_root_paths,
        },
    )
    .map_err(html_error)?;
    if url.is_empty() {
        return Ok(false);
    }
    let Some(parsed) = parse_url(url.as_bytes()) else {
        return Ok(false);
    };
    let path = parsed.path.unwrap_or_default();
    Ok(parsed.scheme.is_none()
        && parsed.host.is_none()
        && (!path.starts_with(b"/") || path.starts_with(site_path.as_bytes())))
}

/// The scheme does not matter.
fn is_in_current_domain(params: &Array, url: &str) -> Result<bool> {
    fn without_scheme(url: &str) -> &str {
        url.strip_prefix("https://")
            .or_else(|| url.strip_prefix("http://"))
            .unwrap_or(url)
    }
    let url = without_scheme(url);
    let site_url = text(params, &["siteUrl"])?;
    let host = text(params, &["httpHost"])?;
    Ok(format!("{url}/").starts_with(&format!("{host}/"))
        && url.starts_with(without_scheme(&site_url)))
}

/// Whether the host is that of a site. As upstream, the port does not matter.
fn is_in_local_domain(context: &ActionContext, url: &str) -> Result<bool> {
    if !is_valid_url(url.as_bytes()).map_err(html_error)? {
        return Ok(false);
    }
    let Some(parsed) = parse_url(url.as_bytes()) else {
        return Ok(false);
    };
    let is_http = matches!(parsed.scheme.as_deref(), Some(b"http" | b"https"));
    let Some(host) = parsed.host.filter(|_| is_http) else {
        return Ok(false);
    };
    let sites = context.extbase.services().sites()?;
    Ok(sites
        .sites
        .values()
        .any(|site| site.base.host.as_bytes() == host))
}
