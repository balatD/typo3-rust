//! Requests every page of an instance as a visitor and says what is wrong, grouped by cause.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fmt;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use typo3_database::{Platform, Row};
use typo3_frontend::{ADDRESSED, ELEMENT, LEFT_OUT};
use typo3_page::{Context, DateTimeAspect, Globals};
use typo3_routing::{PageRouter, RouteTarget, UriType};
use typo3_site::{Array, Site};

use crate::local::LocalInstance;
use crate::session::FrontendSession;
use crate::{Config, Error, html, now};

/// The first argument of a server that checks its pages instead.
pub const COMMAND: &str = "check-pages";

/// How many addresses with the same path are followed, such as those of a calendar.
const VARIANTS: usize = 20;
/// Between two requests to another server.
const PAUSE: Duration = Duration::from_millis(250);
const SIZE: u64 = 8 * 1024 * 1024;

/// A website user. Neither the name nor the password gets into the report.
#[derive(Clone, Serialize, Deserialize)]
pub struct Login {
    pub user: String,
    pub password: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Options {
    /// The most requests.
    pub limit: usize,
    /// Only this site.
    pub site: Option<String>,
    /// The address of the original, such as "https://www.example.com", to compare with.
    pub compare: Option<String>,
    /// For the pages visitors do not see.
    pub login: Option<Login>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            limit: 5000,
            site: None,
            compare: None,
            login: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Verdict {
    Good,
    Redirect,
    /// Visitors have to log in, as intended: the content was not looked at.
    Login,
    Problem,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub site: String,
    /// `None` for an address that was only found as link or in the sitemap.
    pub page: Option<i64>,
    pub language: i64,
    pub path: String,
    pub status: u16,
    pub milliseconds: u64,
    pub verdict: Verdict,
    /// Why, without the numbers that differ from page to page.
    pub causes: Vec<String>,
    /// Requested as the website user, since visitors do not see it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub as_user: bool,
    /// Content elements visitors do not see.
    pub left_out: Vec<i64>,
    /// How many links on other pages lead here.
    pub links: usize,
    /// The original answers with the same error, which only a comparison shows.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fails_in_original: bool,
    /// What differs from the original.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub differences: Vec<String>,
}

impl Page {
    fn is_incomplete(&self) -> bool {
        self.status < 400 && self.causes.iter().any(|cause| is_missing(cause))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub pages: Vec<Page>,
    /// Addresses beyond the limit.
    pub skipped: usize,
}

/// The pages of a site, each counted once.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub site: String,
    pub pages: usize,
    pub complete: usize,
    pub incomplete: usize,
    pub broken: usize,
    /// Those of `broken` that fail in the original, too.
    pub broken_in_original: usize,
    pub redirects: usize,
    pub need_login: usize,
}

impl fmt::Display for Summary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let verb = |count: usize, one: &str, many: &str| match count {
            1 => format!("1 {one}"),
            _ => format!("{count} {many}"),
        };
        write!(
            f,
            "of {} {}, {}, {} with something left out, and {}",
            self.pages,
            if self.pages == 1 { "page" } else { "pages" },
            verb(self.complete, "is complete", "are complete"),
            verb(self.incomplete, "works", "work"),
            verb(self.broken, "does not work", "do not work"),
        )?;
        if self.broken_in_original > 0 {
            write!(
                f,
                " ({} the same error in the original)",
                verb(self.broken_in_original, "has", "have")
            )?;
        }
        write!(f, ".")?;
        if self.need_login > 0 {
            let count = verb(
                self.need_login,
                "was not checked: it needs a login",
                "were not checked: they need a login",
            );
            write!(f, " {count}.")?;
        }
        if self.redirects > 0 {
            let count = verb(self.redirects, "is a redirect", "are redirects");
            write!(f, " {count}.")?;
        }
        Ok(())
    }
}

/// One reason with the pages that have it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Cause {
    pub text: String,
    pub pages: usize,
    /// Those of the pages that fail in the original, too.
    pub in_original: usize,
    /// The content elements that are left out because of it.
    pub elements: usize,
    /// The links to pages that do not work because of it.
    pub links: usize,
    /// Some of the pages, as positions in the report.
    #[serde(skip)]
    pub examples: Vec<usize>,
}

impl Report {
    /// The causes: first what the original does not have, then those of most pages.
    pub fn causes(&self) -> Vec<Cause> {
        let mut causes: BTreeMap<&str, Cause> = BTreeMap::new();
        for (index, page) in self.pages.iter().enumerate() {
            let mut seen = HashSet::new();
            for text in &page.causes {
                let cause = causes.entry(text).or_insert_with(|| Cause {
                    text: text.clone(),
                    pages: 0,
                    in_original: 0,
                    elements: 0,
                    links: 0,
                    examples: Vec::new(),
                });
                cause.elements += usize::from(is_left_out(text));
                if seen.insert(text) {
                    cause.pages += 1;
                    // What is left out is there in the original
                    let is_same = page.fails_in_original && !is_missing(text);
                    cause.in_original += usize::from(is_same);
                    cause.links += if page.status >= 400 { page.links } else { 0 };
                    if cause.examples.len() < 5 {
                        cause.examples.push(index);
                    }
                }
            }
        }
        let mut causes: Vec<Cause> = causes.into_values().collect();
        causes.sort_by_key(|cause| {
            (
                cause.pages == cause.in_original,
                std::cmp::Reverse(cause.pages),
            )
        });
        causes
    }

    /// Pages that work, but lack something.
    pub fn incomplete(&self) -> usize {
        self.pages
            .iter()
            .filter(|page| page.is_incomplete())
            .count()
    }

    /// What counts for a person, by site.
    pub fn summaries(&self) -> Vec<Summary> {
        let mut summaries: BTreeMap<&str, Summary> = BTreeMap::new();
        for page in &self.pages {
            let summary = summaries.entry(&page.site).or_default();
            summary.site.clone_from(&page.site);
            summary.pages += 1;
            *match page.verdict {
                Verdict::Good => &mut summary.complete,
                Verdict::Redirect => &mut summary.redirects,
                Verdict::Login => &mut summary.need_login,
                Verdict::Problem if page.is_incomplete() => &mut summary.incomplete,
                Verdict::Problem => &mut summary.broken,
            } += 1;
            summary.broken_in_original += usize::from(page.fails_in_original);
        }
        summaries.into_values().collect()
    }

    pub fn count(&self, verdict: Verdict) -> usize {
        let pages = self.pages.iter();
        pages.filter(|page| page.verdict == verdict).count()
    }
}

/// In the causes about something that is left out.
const IS_LEFT_OUT: &str = " is left out";
/// How a cause about an element that is left out starts.
const NOT_SHOWN: &str = "Content is left out, ";

/// A condition with a function an extension has in PHP never matches.
const CONDITION: &str = "TypoScript condition [";

/// Whether something of the page is not there, which is no error of the page itself.
fn is_missing(cause: &str) -> bool {
    cause.contains(IS_LEFT_OUT) || cause.starts_with(CONDITION)
}

fn is_left_out(cause: &str) -> bool {
    cause.starts_with(NOT_SHOWN)
}

/// An address to request.
struct Address {
    site: String,
    page: Option<i64>,
    language: i64,
    /// Scheme and host with port.
    origin: (String, String),
    path: String,
    /// Whether a login is needed.
    is_restricted: bool,
}

/// Requests the pages, which may write what a visit writes: without the records of files and processed
/// images some pages would show errors nobody else sees. `progress` gets the number of those that are done.
pub fn check(
    config: &Config,
    options: &Options,
    progress: &dyn Fn(usize),
) -> Result<Report, Error> {
    check_instance(&LocalInstance::boot(config)?, options, progress)
}

/// `check()` of a booted instance.
pub fn check_instance(
    instance: &LocalInstance,
    options: &Options,
    progress: &dyn Fn(usize),
) -> Result<Report, Error> {
    let original = options.compare.as_deref().map(Original::new).transpose()?;
    let login = options.login.as_ref();
    let session = login
        .map(|login| FrontendSession::open(&instance.instance, &instance.backend, login))
        .transpose()?;
    let mut waiting: VecDeque<Address> = VecDeque::new();
    let mut origins = HashMap::new();
    let sites = instance.instance.sites().clone();
    let identifiers = sites.sites.keys().cloned();
    let is_wanted = |name: &String| options.site.as_ref().is_none_or(|site| site == name);
    let identifiers: Vec<String> = identifiers.filter(is_wanted).collect();
    if let Some(site) = options.site.as_ref().filter(|_| identifiers.is_empty()) {
        return Err(Error(format!("There is no site \"{site}\".")));
    }
    if original.is_some() && identifiers.len() > 1 {
        return Err(Error(format!(
            "The project has several sites ({}): name the one to compare with --site.",
            identifiers.join(", ")
        )));
    }
    for identifier in &identifiers {
        let site = sites
            .by_identifier(identifier)
            .map_err(|error| Error(error.message))?;
        let origin = origin(site);
        origins.insert(origin.1.clone(), (identifier.clone(), origin.clone()));
        waiting.extend(addresses(instance, site, &origin)?);
        // Pages that only it names are found through the links of the sitemap
        waiting.push_back(Address {
            site: identifier.clone(),
            page: None,
            language: 0,
            origin,
            path: format!("{}/sitemap.xml", site.base.path.trim_end_matches('/')),
            is_restricted: false,
        });
    }
    let mut known: HashSet<(String, String)> = waiting
        .iter()
        .map(|address| (address.origin.1.clone(), address.path.clone()))
        .collect();
    let mut links: HashMap<(String, String), usize> = HashMap::new();
    let mut variants: HashMap<String, usize> = HashMap::new();
    let mut report = Report::default();
    while let Some(address) = waiting.pop_front() {
        if report.pages.len() >= options.limit {
            report.skipped = waiting.len() + 1;
            break;
        }
        let (mut page, mut body) = request(instance, &address, original.as_ref(), None);
        if let (Verdict::Login, Some(session)) = (page.verdict, &session) {
            let cookie = session.cookie(&address.origin.1)?;
            // The original knows no login: it is compared as visitors see it
            let differences = page.differences;
            (page, body) = request(instance, &address, None, Some(cookie));
            page.differences = differences;
        }
        // Without EXT:seo there is no sitemap
        let is_sitemap = address.path.ends_with("/sitemap.xml") && address.page.is_none();
        if page.status < 300 {
            let found = match is_sitemap || body.starts_with("<?xml") {
                true => locations(&body),
                false => html::links(&body),
            };
            for link in found {
                let Some((site, origin, path)) = own_path(&link, &address, &origins) else {
                    continue;
                };
                // Such as a link that deletes something of the user or logs out
                if page.as_user && path.contains('?') {
                    continue;
                }
                let place = (origin.1.clone(), path.clone());
                *links.entry(place.clone()).or_default() += usize::from(!is_sitemap);
                if !known.insert(place) {
                    continue;
                }
                let name = path.split('?').next().unwrap_or_default().to_string();
                let count = variants.entry(format!("{}{name}", origin.1)).or_default();
                *count += 1;
                if *count <= VARIANTS {
                    waiting.push_back(Address {
                        site,
                        page: None,
                        language: address.language,
                        origin,
                        path,
                        is_restricted: page.as_user,
                    });
                }
            }
        }
        if !(is_sitemap && page.status == 404) {
            report.pages.push(page);
            progress(report.pages.len());
        }
    }
    let hosts: HashMap<&String, &String> = origins
        .iter()
        .map(|(host, (site, _))| (site, host))
        .collect();
    for page in &mut report.pages {
        if let Some(host) = hosts.get(&page.site) {
            let place = ((*host).clone(), page.path.clone());
            page.links = links.get(&place).copied().unwrap_or(0);
        }
    }
    Ok(report)
}

fn origin(site: &Site) -> (String, String) {
    let or = |text: &str, default: &str| match text {
        "" => default.to_string(),
        text => text.to_string(),
    };
    let host = or(&site.base.host, "localhost");
    let host = match site.base.port {
        Some(port) => format!("{host}:{port}"),
        None => host,
    };
    (or(&site.base.scheme, "http"), host)
}

/// The addresses of the pages of a site that visitors may know, in all languages.
fn addresses(
    instance: &LocalInstance,
    site: &Site,
    origin: &(String, String),
) -> Result<Vec<Address>, Error> {
    let connection = &instance.instance.connection;
    let time = now();
    let sql = "SELECT uid, pid, doktype, l10n_parent, sys_language_uid, fe_group, extendToSubpages, \
        hidden, starttime, endtime FROM pages WHERE deleted = 0 AND t3ver_wsid = 0 ORDER BY sorting, uid";
    let sql = match connection.platform() {
        Platform::PostgreSql => sql.replace("extendToSubpages", "\"extendToSubpages\""),
        _ => sql.to_string(),
    };
    let rows = connection
        .fetch_all(&sql, &[])
        .map_err(|error| Error(format!("database: {}", error.message)))?;
    let int = |row: &Row, name: &str| row[name].as_int();
    let is_shown = |row: &Row| {
        let end = int(row, "endtime");
        int(row, "hidden") == 0 && int(row, "starttime") <= time && (end == 0 || end > time)
    };
    let is_restricted = |row: &Row| {
        let groups = row["fe_group"].as_string();
        // -1 is for visitors without login
        !matches!(groups.as_str(), "" | "0" | "-1")
    };
    let mut children: HashMap<i64, Vec<&Row>> = HashMap::new();
    let mut translations: HashMap<(i64, i64), &Row> = HashMap::new();
    let mut root = None;
    for row in &rows {
        match int(row, "sys_language_uid") {
            0 if int(row, "uid") == site.root_page_id => root = Some(row),
            0 => children.entry(int(row, "pid")).or_default().push(row),
            language => {
                translations.insert((int(row, "l10n_parent"), language), row);
            }
        }
    }
    let context = Context {
        date: DateTimeAspect { timestamp: time },
        events: instance.instance.events.clone(),
        ..Context::default()
    };
    let conditions = typo3_frontend::request_environment(&instance.instance, &context, None, None);
    let evaluator = typo3_condition::routing_evaluator(&conditions);
    let frontend = |name: &str| {
        let option = instance.instance.frontend.get(&name.into());
        option.is_some_and(typo3_php::Value::to_bool)
    };
    let environment = typo3_routing::Environment {
        connection,
        tca: &instance.instance.tca,
        sites: instance.instance.sites(),
        context: &context,
        globals: Globals {
            sim_exec_time: time,
            sim_access_time: time - time % 60,
            enable_mount_pids: frontend("enable_mount_pids"),
            hide_pages_if_not_translated_by_default: frontend("hidePagesIfNotTranslatedByDefault"),
        },
        configuration: &instance.instance.routing,
        limit_to_pages: Some(&evaluator),
    };
    let router = PageRouter::new(environment, site, context.clone())
        .map_err(|error| Error(error.message))?;
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    let mut open: Vec<(&Row, bool)> = root.into_iter().map(|row| (row, false)).collect();
    while let Some((row, is_below_restricted)) = open.pop() {
        let uid = int(row, "uid");
        let is_inherited = int(row, "extendToSubpages") != 0;
        if !seen.insert(uid) || is_inherited && !is_shown(row) {
            continue;
        }
        let restricted = is_below_restricted || is_restricted(row);
        let below = children.get(&uid).into_iter().flatten().rev();
        open.extend(below.map(|row| (*row, is_below_restricted || restricted && is_inherited)));
        // Folders, separators and the recycler have no page
        if !is_shown(row) || matches!(int(row, "doktype"), 6 | 199 | 254 | 255) {
            continue;
        }
        for language in site.enabled_languages() {
            let id = language.language_id;
            if id > 0
                && !translations
                    .get(&(uid, id))
                    .is_some_and(|row| is_shown(row))
            {
                continue;
            }
            let target = RouteTarget::PageId(uid);
            let uri = router.generate_uri(
                &target,
                &Array::new(),
                Some(language),
                "",
                UriType::AbsoluteUrl,
            );
            // A page the site itself cannot link to
            let Ok(uri) = uri else {
                continue;
            };
            let path = path_of(&uri.to_string());
            found.push(Address {
                site: site.identifier.clone(),
                page: Some(uid),
                language: id,
                origin: origin.clone(),
                path,
                is_restricted: restricted,
            });
        }
    }
    Ok(found)
}

/// Path and query of an address, without the fragment.
fn path_of(address: &str) -> String {
    let rest = address.split_once("://").map_or(address, |(_, rest)| {
        rest.find('/').map_or("/", |at| &rest[at..])
    });
    let path = rest.split('#').next().unwrap_or_default();
    match path.starts_with('/') {
        true => path.to_string(),
        false => format!("/{path}"),
    }
}

/// The site, origin and path of a link to a page of the instance.
fn own_path(
    link: &str,
    from: &Address,
    origins: &HashMap<String, (String, (String, String))>,
) -> Option<(String, (String, String), String)> {
    let link = link.trim();
    let (site, origin) = if let Some((scheme, rest)) = link.split_once("://") {
        if !["http", "https"].contains(&scheme) {
            return None;
        }
        origins.get(rest.split(['/', '?', '#']).next()?)?.clone()
    } else if link.starts_with('/') && !link.starts_with("//") {
        (from.site.clone(), from.origin.clone())
    } else {
        return None;
    };
    let path = path_of(link);
    let name = path.split('?').next().unwrap_or_default();
    let is_file = ["/fileadmin/", "/_assets/", "/typo3temp/", "/typo3conf/"]
        .iter()
        .any(|directory| name.starts_with(directory));
    let is_backend = name == "/typo3" || name.starts_with("/typo3/");
    let is_text = !path.contains(|c: char| c.is_control() || c.is_whitespace());
    (!is_file && !is_backend && is_text).then_some((site, origin, path))
}

/// The addresses in a sitemap.
fn locations(xml: &str) -> Vec<String> {
    let parts = xml.split("<loc>").skip(1);
    let parts = parts.filter_map(|part| part.split("</loc>").next());
    parts
        .map(|part| part.trim().replace("&amp;", "&"))
        .collect()
}

fn request(
    instance: &LocalInstance,
    address: &Address,
    original: Option<&Original>,
    cookie: Option<(String, String)>,
) -> (Page, String) {
    let mut request = LocalInstance::visit(&address.origin.0, &address.origin.1, &address.path);
    let as_user = cookie.is_some();
    request.cookies.extend(cookie);
    let start = Instant::now();
    let (response, failure) =
        crate::handle(&instance.instance, &instance.backend, &request, Vec::new());
    let milliseconds = start.elapsed().as_millis() as u64;
    let mut causes = Vec::new();
    let mut left_out = Vec::new();
    for problem in &response.problems {
        let (cause, element) = cause_of(problem);
        causes.push(cause);
        left_out.extend(element);
    }
    let status = response.status;
    let verdict = match status {
        // To the login form
        300..=399 if address.is_restricted && !as_user => Verdict::Login,
        300..=399 => Verdict::Redirect,
        401 | 403 if address.is_restricted => Verdict::Login,
        400.. => {
            if response.problems.is_empty() {
                causes.push(match (status, failure) {
                    (404, _) if address.page.is_none() => {
                        "Status 404: a link leads to a page that does not exist".to_string()
                    }
                    (501, Some(failure)) if failure.starts_with(ADDRESSED) => {
                        let what = first_line(&failure);
                        let (what, reason) = what.split_once(": ").unwrap_or((&what, ""));
                        format!("The {what} do not work, status 501: {reason}")
                    }
                    (_, Some(failure)) => format!("Status {status}: {}", first_line(&failure)),
                    _ => match reason(&response.body) {
                        Some(reason) => format!("Status {status}: {}", first_line(&reason)),
                        None => format!("Status {status}"),
                    },
                });
            }
            Verdict::Problem
        }
        _ if causes.is_empty() => Verdict::Good,
        _ => Verdict::Problem,
    };
    let (differences, original_status) = match original {
        Some(original) => {
            std::thread::sleep(PAUSE);
            original.differences(&address.path, status, &response.body)
        }
        None => (Vec::new(), None),
    };
    let page = Page {
        site: address.site.clone(),
        page: address.page,
        language: address.language,
        path: address.path.clone(),
        status,
        milliseconds,
        verdict,
        causes,
        as_user,
        left_out,
        links: 0,
        fails_in_original: verdict == Verdict::Problem
            && status >= 400
            && original_status == Some(status),
        differences,
    };
    (page, response.body)
}

/// What an error page of TYPO3 says.
fn reason(body: &str) -> Option<String> {
    let (_, rest) = body.split_once("class=\"typo3-error-page-message\">")?;
    let text = html::text_of(&format!("{}<", rest.split_once("</p>")?.0));
    let reason = text
        .split_once("Reason: ")
        .map(|(_, reason)| reason.to_string());
    reason.or(Some(text)).filter(|reason| !reason.is_empty())
}

/// The cause of a problem, and the content element that is left out.
fn cause_of(problem: &str) -> (String, Option<i64>) {
    if let Some(rest) = problem.strip_prefix(LEFT_OUT) {
        if let Some((uid, rest)) = rest
            .strip_prefix(ELEMENT)
            .and_then(|rest| rest.split_once(" ("))
            && let Some((content_type, reason)) = rest.split_once("): ")
        {
            let cause = format!("{NOT_SHOWN}{content_type}: {}", first_line(reason));
            return (cause, uid.parse().ok());
        }
        let mut what = first_line(rest);
        if let Some(first) = what.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        return (format!("{what}{IS_LEFT_OUT}"), None);
    }
    // "Oops, an error occurred! Code: … Exception 123: reason"
    let reason = problem
        .find("Exception ")
        .map_or(problem, |at| &problem[at..]);
    (first_line(reason), None)
}

fn first_line(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default();
    line.chars().take(300).collect()
}

/// The site the project was made from.
struct Original {
    /// Without a slash at the end.
    address: String,
    agent: ureq::Agent,
}

impl Original {
    fn new(address: &str) -> Result<Self, Error> {
        let address = address.trim_end_matches('/');
        let host = ["http://", "https://"]
            .iter()
            .find_map(|scheme| address.strip_prefix(scheme))
            .filter(|host| !host.is_empty() && !host.contains(['/', '?', '#', '@', ' ', '\\']));
        if host.is_none() {
            return Err(Error(
                "The address to compare with is a scheme and a host, such as https://www.example.com.".into(),
            ));
        }
        let config = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_global(Some(Duration::from_secs(30)))
            .http_status_as_error(false)
            // A redirect may lead to another host
            .max_redirects(0)
            .max_redirects_will_error(false)
            .user_agent("typo3-rust")
            .build();
        Ok(Self {
            address: address.to_string(),
            agent: config.into(),
        })
    }

    /// What differs, and the status of the original.
    fn differences(&self, path: &str, status: u16, body: &str) -> (Vec<String>, Option<u16>) {
        let result = self.agent.get(format!("{}{path}", self.address)).call();
        let result = result.and_then(|mut response| {
            let status = response.status().as_u16();
            let body = response.body_mut().with_config().limit(SIZE);
            Ok((status, body.lossy_utf8(true).read_to_string()?))
        });
        match result {
            Ok((other, original)) => (compare(status, body, other, &original), Some(other)),
            Err(error) => (vec![format!("the original does not answer: {error}")], None),
        }
    }
}

/// What differs from the original, as sentences.
fn compare(status: u16, body: &str, original_status: u16, original: &str) -> Vec<String> {
    if status != original_status {
        return vec![format!("status {status} instead of {original_status}")];
    }
    if status >= 300 {
        return Vec::new();
    }
    let mut found = Vec::new();
    let title = |html: &str| html::element(html, "title").unwrap_or_default();
    let (own, other) = (title(body), title(original));
    if own != other {
        found.push(format!("title \"{own}\" instead of \"{other}\""));
    }
    let (own, other) = (html::headings(body), html::headings(original));
    for (name, missing) in [
        ("missing", without(&other, &own)),
        ("additional", without(&own, &other)),
    ] {
        if !missing.is_empty() {
            found.push(format!("{name} headings: {}", some(&missing)));
        }
    }
    let lines =
        |html: &str| -> Vec<String> { html::text_of(html).lines().map(str::to_string).collect() };
    let (own, other) = (lines(body), lines(original));
    let (missing, additional) = (without(&other, &own), without(&own, &other));
    if !missing.is_empty() || !additional.is_empty() {
        let mut text = format!(
            "text: {} of {} lines missing, {} additional",
            missing.len(),
            other.len(),
            additional.len()
        );
        if let Some(first) = missing.first().or(additional.first()) {
            text += &format!(", first \"{}\"", first.chars().take(80).collect::<String>());
        }
        found.push(text);
    }
    found
}

/// The entries of a list that another does not have as often.
fn without(list: &[String], other: &[String]) -> Vec<String> {
    let mut counts: HashMap<&String, usize> = HashMap::new();
    for entry in other {
        *counts.entry(entry).or_default() += 1;
    }
    let mut left = Vec::new();
    for entry in list {
        match counts.get_mut(entry).filter(|count| **count > 0) {
            Some(count) => *count -= 1,
            None => left.push(entry.clone()),
        }
    }
    left
}

fn some(list: &[String]) -> String {
    let names: Vec<String> = list
        .iter()
        .take(3)
        .map(|name| format!("\"{name}\""))
        .collect();
    match list.len() {
        0..=3 => names.join(", "),
        count => format!("{} and {} more", names.join(", "), count - 3),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn causes_have_no_numbers_of_the_element() {
        let problem =
            format!("{LEFT_OUT}{ELEMENT}12 (news_pi1): the class Vendor\\News has no Rust code");
        let expected = "Content is left out, news_pi1: the class Vendor\\News has no Rust code";
        assert_eq!(cause_of(&problem), (expected.to_string(), Some(12)));
        let title = format!("{LEFT_OUT}the page title provider Vendor\\Title");
        let expected = "The page title provider Vendor\\Title is left out";
        assert_eq!(cause_of(&title), (expected.to_string(), None));
        let oops = "Oops, an error occurred! Request: 1a2b Exception 1257246929: Tried to resolve";
        assert_eq!(
            cause_of(oops),
            ("Exception 1257246929: Tried to resolve".to_string(), None)
        );
    }

    #[test]
    fn what_is_left_out_is_no_error_of_the_original() {
        let texts = [
            "Status 404",
            "The page title provider A is left out",
            "TypoScript condition [isShop()] could not be parsed: The function",
        ];
        let page = Page {
            site: "main".into(),
            page: Some(1),
            language: 0,
            path: "/".into(),
            status: 404,
            milliseconds: 1,
            verdict: Verdict::Problem,
            causes: texts.map(str::to_string).into(),
            as_user: false,
            left_out: Vec::new(),
            links: 0,
            fails_in_original: true,
            differences: Vec::new(),
        };
        let report = Report {
            pages: vec![page],
            skipped: 0,
        };
        let causes = report.causes();
        let found = causes
            .iter()
            .map(|cause| (cause.text.as_str(), cause.in_original));
        let expected = [(texts[1], 0), (texts[2], 0), (texts[0], 1)];
        assert_eq!(found.collect::<Vec<_>>(), expected);
    }

    #[test]
    fn only_links_to_own_pages_are_followed() {
        let origin = ("https".to_string(), "a.example".to_string());
        let origins = HashMap::from([(
            "a.example".to_string(),
            ("main".to_string(), origin.clone()),
        )]);
        let from = Address {
            site: "main".into(),
            page: None,
            language: 0,
            origin,
            path: "/".into(),
            is_restricted: false,
        };
        let path = |link: &str| own_path(link, &from, &origins).map(|(_, _, path)| path);
        assert_eq!(path("/a?b=1#c"), Some("/a?b=1".into()));
        assert_eq!(path("https://a.example"), Some("/".into()));
        assert_eq!(path("https://a.example/b"), Some("/b".into()));
        for link in [
            "https://b.example/a",
            "https://a.example.b/a",
            "https://a.example@b.example/",
            "//b.example/a",
            "mailto:a@b.example",
            "javascript:alert(1)",
            "#c",
            "/fileadmin/a.pdf",
            "/typo3/login",
            "/a\r\nHost: b",
        ] {
            assert_eq!(path(link), None, "{link}");
        }
    }

    #[test]
    fn the_original_is_one_host() {
        for address in ["https://a.example", "http://127.0.0.1:8080/"] {
            assert!(Original::new(address).is_ok(), "{address}");
        }
        for address in [
            "a.example",
            "ftp://a.example",
            "https://",
            "https://a.example/path",
            "https://user@a.example",
        ] {
            assert!(Original::new(address).is_err(), "{address}");
        }
    }

    #[test]
    fn differences_are_named() {
        let page = "<title>A</title><body><h1>One</h1><p>Text</p></body>";
        assert!(compare(200, page, 200, page).is_empty());
        assert_eq!(compare(501, "", 200, page), ["status 501 instead of 200"]);
        let other = "<title>B</title><body><h1>Two</h1><p>Text</p><p>More</p></body>";
        assert_eq!(
            compare(200, page, 200, other),
            [
                "title \"A\" instead of \"B\"",
                "missing headings: \"h1 Two\"",
                "additional headings: \"h1 One\"",
                "text: 2 of 3 lines missing, 1 additional, first \"Two\"",
            ]
        );
    }
}
