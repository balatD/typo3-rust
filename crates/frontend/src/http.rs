//! The PSR-7 messages of the frontend application: the incoming server request and the
//! response with TYPO3's header semantics (`TYPO3\CMS\Core\Http\Message`).

use std::path::PathBuf;

use indexmap::IndexMap;
use typo3_site::uri::Uri;
use typo3_site::value::Array;

use crate::Error;

/// A server request as `ServerRequestFactory::fromGlobals()` creates it.
#[derive(Debug, Clone)]
pub struct ServerRequest {
    pub method: String,
    pub uri: Uri,
    pub headers: Headers,
    /// `$_SERVER`.
    pub server_params: IndexMap<String, String>,
    pub cookie_params: IndexMap<String, String>,
    pub query_params: Array,
    pub parsed_body: Option<Array>,
    /// The body of a report of a browser (`application/csp-report`).
    pub report: Option<String>,
    /// The uploaded files with the names of their form fields.
    pub uploaded_files: Vec<(String, typo3_resource::UploadedFile)>,
}

impl ServerRequest {
    /// A GET request as the testing framework's `executeFrontendSubRequest()` sends it: the
    /// query parameters `parse_str()` makes of the URL, the URI query rebuilt from them, and
    /// the server parameters `SCRIPT_NAME`, `HTTP_HOST`, `SERVER_NAME`, `HTTPS` and
    /// `REMOTE_ADDR` (127.0.0.1).
    pub fn get(url: &str) -> Result<Self, Error> {
        let mut uri =
            Uri::parse(url).map_err(|error| Error::exception(error.code as u64, error.message))?;
        let query_params = typo3_routing::php::parse_str(&uri.query);
        uri.query = typo3_routing::php::http_build_query(&query_params);
        let mut server_params = IndexMap::new();
        server_params.insert("SCRIPT_NAME".to_string(), "/index.php".to_string());
        server_params.insert("HTTP_HOST".to_string(), uri.host.clone());
        server_params.insert("SERVER_NAME".to_string(), uri.host.clone());
        let https = if uri.scheme == "https" { "on" } else { "off" };
        server_params.insert("HTTPS".to_string(), https.to_string());
        server_params.insert("REMOTE_ADDR".to_string(), "127.0.0.1".to_string());
        let mut headers = Headers::default();
        if !uri.host.is_empty() {
            let host = match uri.port() {
                Some(port) => format!("{}:{port}", uri.host),
                None => uri.host.clone(),
            };
            headers.set("Host", vec![host]);
        }
        Ok(Self {
            method: "GET".to_string(),
            uri,
            headers,
            server_params,
            cookie_params: IndexMap::new(),
            query_params,
            parsed_body: None,
            report: None,
            uploaded_files: Vec::new(),
        })
    }

    /// `getHeaderLine()`.
    pub fn header_line(&self, name: &str) -> String {
        self.headers.line(name)
    }
}

/// Message headers: original names in insertion order, looked up without case.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Headers {
    headers: IndexMap<String, Vec<String>>,
    lowercased: IndexMap<String, String>,
}

impl Headers {
    /// `withHeader()`: sets the header under exactly this name. A header of the same name in
    /// another case stays, as in TYPO3's `Message`.
    pub fn set(&mut self, name: &str, values: Vec<String>) {
        self.headers.insert(name.to_string(), values);
        self.lowercased
            .insert(name.to_ascii_lowercase(), name.to_string());
    }

    /// `withAddedHeader()`.
    pub fn add(&mut self, name: &str, values: Vec<String>) {
        match self.lowercased.get(&name.to_ascii_lowercase()).cloned() {
            Some(existing) => self.headers.entry(existing).or_default().extend(values),
            None => self.set(name, values),
        }
    }

    /// `withoutHeader()`.
    pub fn remove(&mut self, name: &str) {
        if let Some(existing) = self.lowercased.shift_remove(&name.to_ascii_lowercase()) {
            self.headers.shift_remove(&existing);
        }
    }

    /// `hasHeader()`.
    pub fn has(&self, name: &str) -> bool {
        self.lowercased.contains_key(&name.to_ascii_lowercase())
    }

    /// `getHeader()`.
    pub fn get(&self, name: &str) -> Vec<String> {
        self.lowercased
            .get(&name.to_ascii_lowercase())
            .and_then(|existing| self.headers.get(existing))
            .cloned()
            .unwrap_or_default()
    }

    /// `getHeaderLine()`.
    pub fn line(&self, name: &str) -> String {
        self.get(name).join(",")
    }

    /// `getHeaders()`.
    pub fn all(&self) -> &IndexMap<String, Vec<String>> {
        &self.headers
    }
}

/// A response: status, headers and body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub headers: Headers,
    pub body: String,
    /// The body of responses that are no text, instead of `body`.
    pub binary_body: Option<Vec<u8>>,
    /// The file streamed as body instead of `body` (`SelfEmittableLazyOpenStream`).
    pub file: Option<PathBuf>,
    /// The server sends the response so many milliseconds later (`usleep()` in PHP).
    pub delay: u32,
    /// Errors the page shows only as "Oops, an error occurred!", for the log.
    pub problems: Vec<String>,
}

impl Response {
    /// `new Response()`: 200, no headers, empty body.
    pub fn new(status: u16) -> Self {
        Self {
            status,
            headers: Headers::default(),
            body: String::new(),
            binary_body: None,
            file: None,
            delay: 0,
            problems: Vec::new(),
        }
    }

    /// `new HtmlResponse($content, $status, $headers)`: "text/html; charset=utf-8" unless
    /// the headers name a content type.
    pub fn html(content: &str, status: u16, headers: &[(&str, &str)]) -> Self {
        let mut response = Self::new(status);
        for (name, value) in headers {
            response.headers.set(name, vec![value.to_string()]);
        }
        if !response.headers.has("Content-Type") {
            response
                .headers
                .set("Content-Type", vec!["text/html; charset=utf-8".to_string()]);
        }
        response.body = content.to_string();
        response
    }

    /// `new RedirectResponse($uri, $status, $headers)`: "location" comes last.
    pub fn redirect(uri: &str, status: u16, headers: &[(&str, &str)]) -> Self {
        let mut response = Self::new(status);
        for (name, value) in headers {
            response.headers.set(name, vec![value.to_string()]);
        }
        response.headers.set("location", vec![uri.to_string()]);
        response
    }

    /// `withHeader()` with a single value.
    pub fn with_header(mut self, name: &str, value: &str) -> Self {
        self.headers.set(name, vec![value.to_string()]);
        self
    }
}
