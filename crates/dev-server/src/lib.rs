//! The server `typo3-rust dev` builds and controls: the normal server plus a script in every HTML
//! page that reloads it when the site was booted again. The normal server does not depend on
//! this crate.
//!
//! Commands come as lines on the standard input: `reload` boots the site again, `message <text>`
//! shows a text on the pages. The server ends when the input closes. What happens goes as JSON to the
//! standard output, each on a line after a record separator, for the tool that started the server.

use std::io::{BufRead, Write};
use std::net::SocketAddr;
use std::process::ExitCode;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{Request, State};
use axum::http::header::{
    CACHE_CONTROL, CONTENT_LENGTH, CONTENT_SECURITY_POLICY, CONTENT_TYPE, HeaderMap, HeaderValue,
};
use axum::middleware::Next;
use axum::response::Response;
use axum::routing::get;
use serde_json::{Value as Json, json};
use tokio::sync::watch;
use typo3_server::command::COMMAND;
use typo3_server::{Options, Problem, PublicFile, Registration, Site};

const SCRIPT: &str = include_str!("reload.js");

/// What the pages show and compare: another id means that the site was booted again.
#[derive(Default)]
struct Status {
    id: String,
    /// The text of the tool.
    message: String,
    /// Why the site does not boot.
    error: String,
    revision: u64,
}

impl Status {
    fn version(&self) -> String {
        format!("{}.{}", self.id, self.revision)
    }
}

/// The time makes ids of a restarted server different.
fn new_id() -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.unwrap_or_default().as_nanos().to_string()
}

/// Tells the tool about something.
fn report(event: &Json) {
    // Nobody may listen any more
    let _ = writeln!(std::io::stdout(), "\u{1e}{event}");
}

/// `main()` of a development server with the extensions `register` adds. It runs console commands like the
/// other one.
pub fn run(
    arguments: impl IntoIterator<Item = String>,
    register: fn(&mut Registration),
) -> ExitCode {
    if let Some(code) = typo3_server::compile_stylesheet() {
        return code;
    }
    let arguments: Vec<String> = arguments.into_iter().collect();
    if arguments.first().is_some_and(|first| first == COMMAND) {
        return typo3_server::run(arguments, register);
    }
    match start(arguments, register) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn start(
    arguments: impl IntoIterator<Item = String>,
    register: fn(&mut Registration),
) -> Result<(), String> {
    let Options { config, listen } = Options::parse(arguments, register)?;
    let address: SocketAddr = listen
        .parse()
        .map_err(|error| format!("{listen}: {error}"))?;
    if !address.ip().is_loopback() {
        return Err(format!(
            "{listen}: the development server is only for this machine, use 127.0.0.1"
        ));
    }
    let site = Site::boot(config).map_err(|error| error.to_string())?;
    let (sender, receiver) = watch::channel(Status {
        id: new_id(),
        ..Status::default()
    });
    let runtime = tokio::runtime::Runtime::new().map_err(|error| error.to_string())?;
    runtime.block_on(async {
        let listener = tokio::net::TcpListener::bind(address)
            .await
            .map_err(|error| format!("cannot listen on {listen}: {error}"))?;
        report(&json!({"event": "state", "state": "running"}));
        let application = router(&site, receiver);
        std::thread::spawn(move || {
            follow(std::io::stdin().lock(), &site, &sender);
            std::process::exit(0);
        });
        axum::serve(
            listener,
            application.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .map_err(|error| error.to_string())
    })
}

/// Runs the commands until the input ends.
fn follow(commands: impl BufRead, site: &Site, status: &watch::Sender<Status>) {
    for line in commands.lines().map_while(Result::ok) {
        if line == "reload" {
            let start = Instant::now();
            let result = site.reboot();
            status.send_modify(|status| match result {
                Ok(()) => {
                    let millis = start.elapsed().as_millis() as u64;
                    report(&json!({"event": "reloaded", "millis": millis}));
                    status.id = new_id();
                    status.error.clear();
                }
                Err(error) => {
                    report(&json!({"event": "failed", "message": error.to_string()}));
                    status.error = format!("{error}. This page shows the old state.");
                    status.revision += 1;
                }
            });
        } else if let Some(message) = line.strip_prefix("message ") {
            status.send_if_modified(|status| {
                let changed = status.message != message;
                status.message = message.to_string();
                status.revision += u64::from(changed);
                changed
            });
        }
    }
}

/// The site with the reload script and the two addresses it needs.
fn router(site: &Site, status: watch::Receiver<Status>) -> Router {
    site.router()
        .layer(axum::middleware::from_fn_with_state(
            status.clone(),
            add_script,
        ))
        .layer(axum::middleware::from_fn(report_request))
        .route("/_typo3-rust/reload.js", get(script))
        .route("/_typo3-rust/state", get(state).with_state(status))
}

/// Reports a request to TYPO3, or to a file that is missing.
async fn report_request(request: Request, next: Next) -> Response {
    let (method, uri) = (request.method().to_string(), request.uri().clone());
    let start = Instant::now();
    let response = next.run(request).await;
    let extensions = response.extensions();
    if extensions.get::<PublicFile>().is_none() {
        let problem = extensions.get::<Problem>().map(|problem| &problem.0);
        report(&json!({
            "event": "request",
            "method": method,
            "path": shown_address(uri.path(), uri.query()),
            "status": response.status().as_u16(),
            "millis": start.elapsed().as_millis() as u64,
            "problem": problem,
        }));
    }
    response
}

/// Path and query of an address without what can be secret: the query keeps its names, and only the
/// numbers of pages and languages as values. Long random parts of the path are left out.
fn shown_address(path: &str, query: Option<&str>) -> String {
    let is_random = |part: &str| {
        part.len() >= 32
            && part.bytes().any(|byte| byte.is_ascii_digit())
            && !part.contains(['-', '.'])
    };
    let parts: Vec<&str> = path
        .split('/')
        .map(|part| if is_random(part) { "…" } else { part })
        .collect();
    let mut address = parts.join("/");
    for (index, field) in query
        .into_iter()
        .flat_map(|query| query.split('&'))
        .enumerate()
    {
        let (name, value) = field.split_once('=').unwrap_or((field, ""));
        address.push(if index == 0 { '?' } else { '&' });
        let is_number = !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit());
        // Without a value the name can be the secret
        if is_random(name) || !field.contains('=') {
            address.push('…');
        } else if ["id", "type", "L"].contains(&name) && is_number {
            address += field;
        } else {
            address += &format!("{name}=…");
        }
    }
    address
}

async fn script() -> ([(axum::http::HeaderName, &'static str); 1], &'static str) {
    ([(CONTENT_TYPE, "text/javascript; charset=utf-8")], SCRIPT)
}

/// Answers as soon as the version is another one than the page knows.
async fn state(State(mut status): State<watch::Receiver<Status>>, request: Request) -> String {
    let known = request.uri().query().unwrap_or_default().to_string();
    match status.wait_for(|status| status.version() != known).await {
        Ok(status) => {
            let message = format!("{} {}", status.error, status.message);
            json!({"id": status.id, "version": status.version(), "message": message.trim()})
                .to_string()
        }
        Err(_) => String::new(),
    }
}

async fn add_script(
    State(status): State<watch::Receiver<Status>>,
    request: Request,
    next: Next,
) -> Response {
    // A page rendered before a reboot has to notice it
    let id = status.borrow().id.clone();
    let (mut parts, body) = next.run(request).await.into_parts();
    parts
        .headers
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    let is_html = parts
        .headers
        .get(CONTENT_TYPE)
        .is_some_and(|value| value.as_bytes().starts_with(b"text/html"));
    if !is_html {
        return Response::from_parts(parts, body);
    }
    let Ok(body) = to_bytes(body, usize::MAX).await else {
        return Response::from_parts(parts, Body::empty());
    };
    let tag = script_tag(&id, &parts.headers);
    parts.headers.remove(CONTENT_LENGTH);
    Response::from_parts(parts, Body::from(with_script(&body, &tag)))
}

/// The script tag, with the nonce if the Content Security Policy of the page asks for one.
fn script_tag(id: &str, headers: &HeaderMap) -> String {
    let nonce = headers
        .get(CONTENT_SECURITY_POLICY)
        .and_then(|policy| policy.to_str().ok())
        .and_then(script_nonce)
        .map(|nonce| format!(" nonce=\"{nonce}\""))
        .unwrap_or_default();
    format!("<script src=\"/_typo3-rust/reload.js?id={id}\"{nonce}></script>")
}

/// The nonce of the directive that decides about script files.
fn script_nonce(policy: &str) -> Option<&str> {
    let directive = |name: &str| {
        policy
            .split(';')
            .find_map(|directive| directive.trim().strip_prefix(name)?.strip_prefix(' '))
    };
    let sources = directive("script-src-elem")
        .or_else(|| directive("script-src"))
        .or_else(|| directive("default-src"))?;
    sources
        .split(' ')
        .find_map(|source| source.strip_prefix("'nonce-")?.strip_suffix('\''))
}

/// Fragments without `</body>` stay as they are.
fn with_script(body: &[u8], tag: &str) -> Vec<u8> {
    let end = b"</body>";
    match body.windows(end.len()).rposition(|part| part == end) {
        Some(position) => [&body[..position], tag.as_bytes(), &body[position..]].concat(),
        None => body.to_vec(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_goes_to_the_end_of_pages_only() {
        let tag = script_tag("7", &HeaderMap::new());
        assert_eq!(tag, "<script src=\"/_typo3-rust/reload.js?id=7\"></script>");
        assert_eq!(
            with_script(b"<body></body> <pre></body></pre></body>", "X"),
            b"<body></body> <pre></body></pre>X</body>"
        );
        assert_eq!(with_script(b"<p>fragment</p>", "X"), b"<p>fragment</p>");
    }

    #[test]
    fn addresses_are_shown_without_secrets() {
        for (address, shown) in [
            ("/", "/"),
            ("/a?id=12&L=1&type=0", "/a?id=12&L=1&type=0"),
            (
                "/typo3/module/web/layout?token=ab12&id=1",
                "/typo3/module/web/layout?token=…&id=1",
            ),
            ("/a?id=secret&otp=123456", "/a?id=…&otp=…"),
            ("/a?q=max%40example.com", "/a?q=…"),
            ("/a?secret", "/a?…"),
            ("/reset/0123456789abcdef0123456789abcdef", "/reset/…"),
            (
                "/a-page-with-a-long-name-about-something-in-2026",
                "/a-page-with-a-long-name-about-something-in-2026",
            ),
        ] {
            let (path, query) = match address.split_once('?') {
                Some((path, query)) => (path, Some(query)),
                None => (address, None),
            };
            assert_eq!(shown_address(path, query), shown);
        }
    }

    #[test]
    fn nonce_comes_from_the_directive_for_scripts() {
        for (policy, nonce) in [
            (
                "default-src 'self'; script-src 'self' 'nonce-abc'; style-src 'nonce-x'",
                Some("abc"),
            ),
            (
                "script-src 'nonce-a'; script-src-elem 'self' 'nonce-b'",
                Some("b"),
            ),
            ("default-src 'nonce-d'", Some("d")),
            ("default-src 'nonce-d'; script-src 'self'", None),
            ("style-src 'nonce-x'", None),
        ] {
            assert_eq!(script_nonce(policy), nonce, "{policy}");
        }
    }
}
