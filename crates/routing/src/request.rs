//! The parts of a PSR-7 server request routing reads.

use typo3_site::uri::Uri;
use typo3_site::value::Array;

use crate::Error;
use crate::php::parse_str;

/// `NormalizedParams` as far as `SiteMatcher::canonicalizeUri()` reads it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NormalizedParams {
    /// `getScriptName()`, e.g. "/index.php".
    pub script_name: String,
    /// `getSitePath()`, e.g. "/".
    pub site_path: String,
}

/// A frontend request: URI, method, query parameters and parsed body.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub uri: Uri,
    pub method: String,
    pub query_params: Array,
    pub parsed_body: Option<Array>,
    /// The `normalizedParams` attribute.
    pub normalized_params: Option<NormalizedParams>,
}

impl Request {
    /// A GET request with the query parameters `parse_str()` makes of the URI's query.
    pub fn get(uri: &str) -> Result<Self, Error> {
        let uri = Uri::parse(uri)?;
        Ok(Self {
            query_params: parse_str(&uri.query),
            uri,
            method: "GET".to_string(),
            parsed_body: None,
            normalized_params: None,
        })
    }
}
