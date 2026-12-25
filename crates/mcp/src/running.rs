//! The running server of a project: its state, log and requests, and requests to it.

use std::time::Duration;

use serde_json::{Value as Json, json};
use typo3_backend::http::IncomingRequest;
use typo3_project::control::{self, Status};
use typo3_project::event::{Event, Record, State};
use typo3_project::projects::{self, Entry};
use typo3_project::{Error, Project};

use crate::arguments::{Arguments, page};
use crate::redact::{cut, line};

/// The entry of a project on the list, `None` if it was never started.
pub fn entry(project: &Project) -> Result<Option<Entry>, Error> {
    projects::at(&project.directory)
}

fn status(project: &Project) -> Result<Option<Status>, Error> {
    match entry(project)? {
        Some(entry) => control::status(&entry.name),
        None => Ok(None),
    }
}

/// The port of the project, if its server answers requests.
pub fn port(project: &Project) -> Result<Option<u16>, Error> {
    let status = status(project)?.filter(|status| status.state == State::Running);
    Ok(status.map(|status| status.port))
}

pub fn describe(project: &Project) -> Json {
    match status(project) {
        Ok(Some(status)) => json!({
            "state": status.state,
            "address": format!("http://127.0.0.1:{}/", status.port),
            "requests": status.requests,
            "failedRequests": status.errors,
        }),
        Ok(None) => json!({"state": "stopped"}),
        Err(error) => json!({"state": "unknown", "problem": line(&error.to_string())}),
    }
}

fn name(project: &Project) -> Result<String, Error> {
    let never = || {
        Error::new("The project has never been started.")
            .next("Ask the user to run `typo3-rust start`.")
    };
    Ok(entry(project)?.ok_or_else(never)?.name)
}

/// The end of the log, the last line at the end.
pub fn log(project: &Project, arguments: &Arguments) -> Result<Json, Error> {
    let search = arguments.text("search").unwrap_or_default().to_lowercase();
    let lines: Vec<String> = control::log(&name(project)?, 5000)?
        .iter()
        .filter(|text| text.to_lowercase().contains(&search))
        .map(|text| cut(&line(text), 1000))
        .collect();
    let count = arguments.integer("lines").unwrap_or(100) as usize;
    let start = lines.len().saturating_sub(count.min(500));
    Ok(json!({"lines": lines[start..], "total": lines.len()}))
}

/// The requests the server remembers, the last one first.
pub fn requests(project: &Project, arguments: &Arguments) -> Result<Json, Error> {
    let events = control::events(&name(project)?)?.ok_or_else(|| {
        Error::new("The project does not run.")
            .next("Ask the user to run `typo3-rust start`, or see log.")
    })?;
    let only_problems = arguments.text("only") == Some("problems");
    let mut requests: Vec<Json> = Vec::new();
    // `None` means that the past events have ended
    for record in events.map_while(|record| record) {
        let Record { event, .. } = &record;
        if let Event::Request {
            method,
            path,
            status,
            millis,
            problem,
        } = event
            && (!only_problems || *status >= 400 || problem.is_some())
        {
            requests.push(json!({
                "time": record.clock(),
                "method": method,
                "path": line(path),
                "status": status,
                "millis": millis,
                "problem": problem.as_deref().map(|text| cut(&line(text), 1000)),
            }));
        }
    }
    requests.reverse();
    Ok(page(requests, arguments, 50))
}

pub struct Answer {
    pub status: u16,
    pub content_type: String,
    pub location: Option<String>,
    pub body: String,
}

/// Sends a request to the running server, and does not follow redirects.
pub fn send(port: u16, request: &IncomingRequest) -> Result<Answer, Error> {
    let failed =
        |error: ureq::Error| Error::new(format!("The running project does not answer: {error}"));
    let path = request.url.splitn(4, '/').nth(3).unwrap_or_default();
    let url = format!("http://127.0.0.1:{port}/{path}");
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .max_redirects(0)
        .http_status_as_error(false)
        .proxy(None)
        .timeout_global(Some(Duration::from_secs(120)))
        .build()
        .into();
    let mut headers = request.headers.clone();
    let cookies: Vec<String> = request
        .cookies
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect();
    if !cookies.is_empty() {
        headers.push(("Cookie".into(), cookies.join("; ")));
    }
    let response = match &request.body {
        Some(form) => {
            let post = agent
                .post(&url)
                .header("Content-Type", "application/x-www-form-urlencoded");
            headers
                .iter()
                .fold(post, |post, (name, value)| post.header(name, value))
                .send(form)
        }
        None => {
            let get = agent.get(&url);
            headers
                .iter()
                .fold(get, |get, (name, value)| get.header(name, value))
                .call()
        }
    };
    let mut response = response.map_err(failed)?;
    let header = |name: &str| {
        let value = response.headers().get(name);
        value
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_string()
    };
    Ok(Answer {
        status: response.status().as_u16(),
        content_type: header("content-type"),
        location: Some(header("location")).filter(|location| !location.is_empty()),
        body: String::from_utf8_lossy(&response.body_mut().read_to_vec().map_err(failed)?)
            .into_owned(),
    })
}
