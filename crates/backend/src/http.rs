//! Server requests as a web server and `ServerRequestFactory::fromGlobals()` create them.

use indexmap::IndexMap;
use typo3_frontend::{Headers, ServerRequest};
use typo3_site::uri::Uri;

use crate::Error;

/// The parts of an incoming HTTP request.
#[derive(Debug, Clone, Default)]
pub struct IncomingRequest {
    pub method: String,
    /// The absolute URL, e.g. "https://example.com/typo3/login?x=1".
    pub url: String,
    /// Header names and values in request order.
    pub headers: Vec<(String, String)>,
    pub cookies: IndexMap<String, String>,
    /// The form fields of a POST body (`application/x-www-form-urlencoded`), or the JSON of a
    /// report of a browser (`application/csp-report`).
    pub body: Option<String>,
    pub remote_address: String,
    /// Server parameters that replace the derived ones.
    pub server: IndexMap<String, String>,
}

/// The server request of an incoming request: `$_SERVER` like PHP's web SAPI fills it (with
/// `SCRIPT_NAME` "/index.php" below `public_path`), query and parsed body via `parse_str()`.
pub fn server_request(
    incoming: &IncomingRequest,
    public_path: &str,
) -> Result<ServerRequest, Error> {
    let uri = Uri::parse(&incoming.url)
        .map_err(|error| Error::exception(error.class, error.code, error.message))?;
    let https = uri.scheme == "https";
    let port = uri.port();
    let host = match port {
        Some(port) => format!("{}:{port}", uri.host),
        None => uri.host.clone(),
    };
    let request_uri = if uri.query.is_empty() {
        uri.path.clone()
    } else {
        format!("{}?{}", uri.path, uri.query)
    };
    let mut derived: IndexMap<String, String> = IndexMap::new();
    for (name, value) in [
        ("DOCUMENT_ROOT", public_path.to_string()),
        ("HTTP_HOST", host.clone()),
        ("SERVER_NAME", uri.host.clone()),
        (
            "SERVER_PORT",
            port.map_or_else(
                || if https { "443".into() } else { "80".into() },
                |p| p.to_string(),
            ),
        ),
        ("SERVER_ADDR", "127.0.0.1".into()),
        ("REMOTE_ADDR", incoming.remote_address.clone()),
        ("SCRIPT_NAME", "/index.php".into()),
        ("SCRIPT_FILENAME", format!("{public_path}/index.php")),
        ("PHP_SELF", "/index.php".into()),
        ("QUERY_STRING", uri.query.clone()),
        ("REQUEST_URI", request_uri),
        ("REQUEST_METHOD", incoming.method.clone()),
        ("HTTPS", if https { "on".into() } else { "off".into() }),
    ] {
        derived.insert(name.to_string(), value);
    }
    let mut headers = Headers::default();
    for (name, value) in &incoming.headers {
        derived.insert(
            format!("HTTP_{}", name.to_ascii_uppercase().replace('-', "_")),
            value.clone(),
        );
        headers.add(name, vec![value.clone()]);
    }
    if !headers.has("Host") && !uri.host.is_empty() {
        headers.set("Host", vec![host]);
    }
    let mut server_params = incoming.server.clone();
    for (name, value) in derived {
        server_params.entry(name).or_insert(value);
    }
    let query_params = typo3_routing::php::parse_str(&uri.query);
    let is_report = headers.line("Content-Type") == "application/csp-report";
    let (report, form) = match is_report {
        true => (incoming.body.clone(), None),
        false => (None, incoming.body.as_deref()),
    };
    let parsed_body = form.map(typo3_routing::php::parse_str);
    Ok(ServerRequest {
        method: incoming.method.clone(),
        uri,
        headers,
        server_params,
        cookie_params: incoming.cookies.clone(),
        query_params,
        parsed_body,
        report,
        uploaded_files: Vec::new(),
    })
}
