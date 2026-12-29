//! A page as a visitor sees it.

use serde_json::{Value as Json, json};
use typo3_project::{Error, Project};
use typo3_server::html::{element, text_of};
use typo3_server::local::LocalInstance;

use crate::arguments::Arguments;
use crate::reader::Reader;
use crate::redact;
use crate::running::{self, Answer};

/// The characters of one answer.
const LENGTH: usize = 20_000;

/// The path of a request: no other host, and not the backend.
fn check_path(path: &str) -> Result<(), Error> {
    let decoded = typo3_php::url::rawurldecode(path.as_bytes());
    let decoded = String::from_utf8_lossy(&decoded);
    let lower = decoded.replace('\\', "/").to_ascii_lowercase();
    let is_path = path.starts_with('/')
        && !lower.starts_with("//")
        && !decoded.chars().any(|c| c.is_control() || c.is_whitespace());
    if !is_path {
        return Err(Error::new(
            "The path starts with one slash, such as /about?type=1.",
        ));
    }
    let mut parts = lower
        .split(['/', '?', '#'])
        .filter(|part| !part.is_empty() && *part != ".");
    if parts.next() == Some("typo3") {
        return Err(Error::new(
            "The backend is not available here, only pages of the website.",
        ));
    }
    Ok(())
}

/// The scheme and host of a site, "localhost" for one that answers to any.
fn address(
    project: &Project,
    reader: &Reader,
    site: Option<&str>,
) -> Result<(String, String), Error> {
    let Some(name) = site else {
        return Ok(("http".into(), "localhost".into()));
    };
    let sites = reader.site().instance.sites();
    let site = sites.by_identifier(name).map_err(|_| {
        let project = project.directory.display();
        Error::new(format!("{project} has no site \"{name}\".")).next("sites lists them.")
    })?;
    let (scheme, host) = (&site.base.scheme, &site.base.host);
    Ok((
        if scheme.is_empty() { "http" } else { scheme }.to_string(),
        if host.is_empty() { "localhost" } else { host }.to_string(),
    ))
}

pub fn render(project: &Project, arguments: &Arguments) -> Result<Json, Error> {
    let path = arguments.required("path");
    check_path(path)?;
    let reader = Reader::new(project)?;
    let (scheme, host) = address(project, &reader, arguments.text("site"))?;
    if let Some(port) = running::port(project)? {
        // A site without host answers to the address of the server
        let host = match host.as_str() {
            "localhost" => format!("127.0.0.1:{port}"),
            _ => host,
        };
        let request = LocalInstance::visit(&scheme, &host, path);
        return Ok(describe(&running::send(port, &request)?, arguments));
    }
    let response = reader.site().get(&scheme, &host, path);
    let header = |name: &str| response.headers.line(name);
    let page = Answer {
        status: response.status,
        content_type: header("Content-Type"),
        location: Some(header("Location")).filter(|location| !location.is_empty()),
        body: response.body.clone(),
    };
    let mut answer = describe(&page, arguments);
    if project.crates().next().is_some() {
        answer["note"] = "The project is not running, so this comes from a copy without the Rust code of its extensions: their plugins answer with status 501. Ask the user to run `typo3-rust start`.".into();
    }
    Ok(answer)
}

fn describe(page: &Answer, arguments: &Arguments) -> Json {
    let mut answer = json!({
        "status": page.status,
        "contentType": page.content_type,
    });
    if let Some(location) = &page.location {
        answer["location"] = location.as_str().into();
    }
    let is_html = page.body.trim_start().starts_with('<');
    if is_html {
        answer["title"] = element(&page.body, "title").unwrap_or_default().into();
    }
    let text = match arguments.text("format") {
        Some("html") => page.body.clone(),
        _ if is_html => text_of(&page.body),
        _ => page.body.clone(),
    };
    let text = if page.status >= 500 {
        redact::line(&text)
    } else {
        text
    };
    let offset = arguments.integer("offset").unwrap_or(0) as usize;
    let part: String = text.chars().skip(offset).take(LENGTH).collect();
    let next = offset + part.chars().count();
    if next < text.chars().count() {
        answer["nextOffset"] = next.into();
    }
    answer["body"] = part.into();
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_paths_of_the_website() {
        for path in ["/", "/about?type=1", "/typo3-news", "/a/typo3"] {
            assert!(check_path(path).is_ok(), "{path}");
        }
        for path in [
            "",
            "about",
            "//example.com/",
            "/\\example.com",
            "http://example.com/",
            "/typo3",
            "/typo3/login",
            "/TYPO3/",
            "/%74ypo3/login",
            "/%2Fexample.com",
            "/a\r\nHost: b",
            "/a%0d%0ab",
            "/./typo3/login",
        ] {
            assert!(check_path(path).is_err(), "{path}");
        }
    }
}
