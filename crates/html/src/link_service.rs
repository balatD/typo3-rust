//! `LinkService::resolve()` and `asString()` with the core link handlers and the
//! `LegacyLinkNotationConverter`. Files and folders come from the host ([`Resources`]); the
//! `AfterLinkResolvedByStringRepresentationEvent` has no core listeners.

use std::rc::Rc;

use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::utility::{can_be_interpreted_as_integer, has_protocol_and_scheme, valid_email};
use crate::value::{self, empty, get, string};

pub const UNKNOWN_LINK_HANDLER_EXCEPTION: &str =
    "TYPO3\\CMS\\Core\\LinkHandling\\Exception\\UnknownLinkHandlerException";
pub const UNKNOWN_URN_EXCEPTION: &str =
    "TYPO3\\CMS\\Core\\LinkHandling\\Exception\\UnknownUrnException";

/// A file or folder of FAL as the link handlers see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resource {
    File {
        uid: i64,
        identifier: Vec<u8>,
        name: Vec<u8>,
        /// Whether the storage is the fallback storage (uid 0).
        fallback_storage: bool,
    },
    Folder {
        storage: i64,
        identifier: Vec<u8>,
        fallback_storage: bool,
    },
}

/// FAL and the file system as the link handlers use them (`ResourceFactory`,
/// `FileNameValidator`, `is_file()` in the public path).
pub trait Resources {
    /// `ResourceFactory::getFileObject($uid)`: `None` for a file that does not exist.
    fn file(&self, uid: &[u8]) -> Result<Option<Resource>, Error>;
    /// `ResourceFactory::getFileObjectFromCombinedIdentifier($identifier)`.
    fn file_by_identifier(&self, identifier: &[u8]) -> Result<Option<Resource>, Error>;
    /// `ResourceFactory::getFolderObjectFromCombinedIdentifier($identifier)`.
    fn folder(&self, combined_identifier: &[u8]) -> Result<Option<Resource>, Error>;
    /// `ResourceFactory::retrieveFileOrFolderObject($input)`.
    fn file_or_folder(&self, input: &[u8]) -> Result<Option<Resource>, Error>;
    /// `@is_file(Environment::getPublicPath() . '/' . $path)`.
    fn public_file_exists(&self, path: &[u8]) -> Result<bool, Error>;
}

/// No FAL: every access fails loudly.
pub struct NoResources;

impl Resources for NoResources {
    fn file(&self, _uid: &[u8]) -> Result<Option<Resource>, Error> {
        Err(Error::unsupported("file links (FAL)"))
    }

    fn file_by_identifier(&self, _identifier: &[u8]) -> Result<Option<Resource>, Error> {
        Err(Error::unsupported("file links (FAL)"))
    }

    fn folder(&self, _combined_identifier: &[u8]) -> Result<Option<Resource>, Error> {
        Err(Error::unsupported("folder links (FAL)"))
    }

    fn file_or_folder(&self, _input: &[u8]) -> Result<Option<Resource>, Error> {
        Err(Error::unsupported("file and folder links (FAL)"))
    }

    fn public_file_exists(&self, _path: &[u8]) -> Result<bool, Error> {
        Err(Error::unsupported("file system lookups of legacy links"))
    }
}

/// `LinkService` with the link handlers of `$GLOBALS['TYPO3_CONF_VARS']['SYS']['linkHandler']`
/// (type → class) and `SYS/defaultScheme`.
#[derive(Clone)]
pub struct LinkService {
    pub handlers: Vec<(String, String)>,
    pub default_scheme: String,
    pub resources: Rc<dyn Resources>,
}

/// The core handler classes by type.
pub fn default_handlers() -> Vec<(String, String)> {
    [
        ("page", "PageLinkHandler"),
        ("file", "FileLinkHandler"),
        ("folder", "FolderLinkHandler"),
        ("url", "UrlLinkHandler"),
        ("email", "EmailLinkHandler"),
        ("record", "RecordLinkHandler"),
        ("telephone", "TelephoneLinkHandler"),
    ]
    .into_iter()
    .map(|(kind, class)| {
        (
            kind.to_string(),
            format!("TYPO3\\CMS\\Core\\LinkHandling\\{class}"),
        )
    })
    .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Handler {
    Page,
    File,
    Folder,
    Url,
    Email,
    Record,
    Telephone,
}

fn unknown_link_handler(message: String, code: i64) -> Error {
    Error::exception(UNKNOWN_LINK_HANDLER_EXCEPTION, code, message)
}

fn resource_value(resource: &Resource) -> Value {
    let mut array = Array::new();
    match resource {
        Resource::File {
            uid,
            identifier,
            name,
            fallback_storage,
        } => {
            array.insert("class", "File");
            array.insert("uid", Value::Int(*uid));
            array.insert("identifier", Value::String(identifier.clone()));
            array.insert("name", Value::String(name.clone()));
            array.insert("fallbackStorage", Value::Bool(*fallback_storage));
        }
        Resource::Folder {
            storage,
            identifier,
            fallback_storage,
        } => {
            array.insert("class", "Folder");
            array.insert("storage", Value::Int(*storage));
            array.insert("identifier", Value::String(identifier.clone()));
            array.insert("fallbackStorage", Value::Bool(*fallback_storage));
        }
    }
    Value::Array(array)
}

fn resource_class(value: Option<&Value>) -> Option<(Vec<u8>, &Array)> {
    match value {
        Some(Value::Array(array)) => get(array, "class").map(|class| (string(class), array)),
        _ => None,
    }
}

impl LinkService {
    pub fn new(resources: Rc<dyn Resources>) -> Self {
        Self {
            handlers: default_handlers(),
            default_scheme: "http".into(),
            resources,
        }
    }

    fn handler(&self, kind: &[u8]) -> Result<Option<Handler>, Error> {
        let Some((_, class)) = self
            .handlers
            .iter()
            .find(|(name, _)| name.as_bytes() == kind)
        else {
            return Ok(None);
        };
        let short = class.trim_start_matches('\\');
        let handler = match short.strip_prefix("TYPO3\\CMS\\Core\\LinkHandling\\") {
            Some("PageLinkHandler") => Handler::Page,
            Some("FileLinkHandler") => Handler::File,
            Some("FolderLinkHandler") => Handler::Folder,
            Some("UrlLinkHandler") => Handler::Url,
            Some("EmailLinkHandler") => Handler::Email,
            Some("RecordLinkHandler") => Handler::Record,
            Some("TelephoneLinkHandler") => Handler::Telephone,
            _ => return Err(Error::unsupported(format!("link handler {class}"))),
        };
        Ok(Some(handler))
    }

    /// `UrlLinkHandler::getDefaultScheme()`.
    fn default_scheme(&self) -> &str {
        if self.default_scheme.is_empty() || self.default_scheme == "0" {
            "http"
        } else {
            &self.default_scheme
        }
    }

    /// `LinkService::resolve($linkParameter)`.
    pub fn resolve(&self, link: &[u8]) -> Result<Array, Error> {
        match self.resolve_by_string_representation(link) {
            Err(Error::Exception { class, .. }) if class == UNKNOWN_URN_EXCEPTION => {
                self.resolve_legacy(link)
            }
            other => other,
        }
    }

    /// `LinkService::resolveByStringRepresentation($urn)`. An exception of a link handler is
    /// replaced by the one the `finally` block throws for a result without type.
    pub fn resolve_by_string_representation(&self, urn: &[u8]) -> Result<Array, Error> {
        let mut resolve_exception = None;
        let result = match self.resolve_urn(urn, &mut resolve_exception) {
            Ok(result) => result,
            Err(Error::Exception { .. }) => Array::new(),
            Err(unsupported) => return Err(unsupported),
        };
        if empty(get(&result, "type")) {
            return Err(resolve_exception.unwrap_or_else(|| {
                Error::exception(
                    UNKNOWN_URN_EXCEPTION,
                    1457177667,
                    "No valid URN to resolve found",
                )
            }));
        }
        Ok(result)
    }

    fn resolve_urn(
        &self,
        urn: &[u8],
        resolve_exception: &mut Option<Error>,
    ) -> Result<Array, Error> {
        let mut result = Array::new();
        if urn.len() >= 5 && urn[..5].eq_ignore_ascii_case(b"t3://") {
            let parsed = typo3_php::url::parse_url(urn);
            let kind = parsed
                .as_ref()
                .and_then(|parts| parts.host.clone())
                .unwrap_or_default();
            let data = match parsed.as_ref().and_then(|parts| parts.query.as_ref()) {
                Some(query) => {
                    typo3_php::url::parse_str(&typo3_php::string::htmlspecialchars_decode(
                        query,
                        typo3_php::string::ENT_QUOTES,
                    ))
                }
                None => Array::new(),
            };
            let fragment = parsed.as_ref().and_then(|parts| parts.fragment.clone());
            match self.handler(&kind)? {
                Some(handler) => {
                    result = self.resolve_handler_data(handler, data)?;
                    result.insert("type", Value::String(kind.clone()));
                }
                None => {
                    *resolve_exception = Some(unknown_link_handler(
                        format!(
                            "LinkHandler for {} was not registered",
                            String::from_utf8_lossy(&kind)
                        ),
                        1460581769,
                    ));
                }
            }
            if let Some(fragment) = fragment
                && Value::String(fragment.clone()).to_bool()
            {
                result.insert("fragment", Value::String(fragment));
            }
        } else if self.handler(b"url")?.is_some() && has_protocol_and_scheme(urn) {
            let mut data = Array::new();
            data.insert("url", Value::String(urn.to_vec()));
            result = self.resolve_handler_data(Handler::Url, data)?;
            result.insert("type", "url");
        } else if self.handler(b"email")?.is_some()
            && urn.to_ascii_lowercase().starts_with(b"mailto:")
        {
            let mut data = Array::new();
            data.insert("email", Value::String(urn.to_vec()));
            result = self.resolve_handler_data(Handler::Email, data)?;
            result.insert("type", "email");
        } else if self.handler(b"telephone")?.is_some()
            && urn.to_ascii_lowercase().starts_with(b"tel:")
        {
            let mut data = Array::new();
            data.insert("telephone", Value::String(urn.to_vec()));
            result = self.resolve_handler_data(Handler::Telephone, data)?;
            result.insert("type", "telephone");
        }
        Ok(result)
    }

    fn resolve_handler_data(&self, handler: Handler, mut data: Array) -> Result<Array, Error> {
        let mut result = Array::new();
        match handler {
            Handler::Page => {
                if let Some(uid) = get(&data, "uid").cloned()
                    && !uid.is_null()
                {
                    let page = if can_be_interpreted_as_integer(&uid) {
                        Value::Int(value::int(&uid))
                    } else {
                        uid
                    };
                    result.insert("pageuid", page);
                    data.remove(&Key::from("uid"));
                }
                if let Some(page_type) = get(&data, "type").cloned()
                    && !page_type.is_null()
                {
                    result.insert("pagetype", page_type);
                    data.remove(&Key::from("type"));
                }
                if !data.is_empty() {
                    result.insert(
                        "parameters",
                        Value::String(typo3_php::url::http_build_query(&data, true)),
                    );
                }
                if result.is_empty() {
                    result.insert("pageuid", "current");
                }
            }
            Handler::Url => {
                let url = value::string_parameter(
                    get(&data, "url").unwrap_or(&Value::Null),
                    "addHttpSchemeAsFallback",
                    true,
                )?;
                result.insert("url", Value::String(self.add_http_scheme_as_fallback(&url)));
            }
            Handler::Email => {
                let email = value::string_or_empty(get(&data, "email"));
                let parts = typo3_php::url::parse_url(&email);
                let path = parts
                    .as_ref()
                    .and_then(|parts| parts.path.clone())
                    .unwrap_or_default();
                data.insert(
                    "email",
                    Value::String(typo3_php::string::trim(&path).to_vec()),
                );
                if let Some(query) = parts.as_ref().and_then(|parts| parts.query.as_ref()) {
                    let parsed = typo3_php::url::parse_str(query);
                    for additional in ["subject", "cc", "bcc", "body"] {
                        if let Some(found) = get(&parsed, additional)
                            && !found.is_null()
                        {
                            let found = value::string_parameter(found, "trim", true)?;
                            data.insert(
                                additional,
                                Value::String(typo3_php::string::trim(&found).to_vec()),
                            );
                        }
                    }
                }
                result = data;
            }
            Handler::Telephone => {
                let telephone = value::string_or_empty(get(&data, "telephone"));
                result.insert(
                    "telephone",
                    Value::String(typo3_php::standard::substr(&telephone, 4, None).to_vec()),
                );
            }
            Handler::Record => {
                if empty(get(&data, "identifier")) || empty(get(&data, "uid")) {
                    return Err(Error::exception(
                        "InvalidArgumentException",
                        1486155151,
                        "The RecordLinkHandler expects identifier, uid as $data configuration",
                    ));
                }
                result = data.clone();
                data.remove(&Key::from("identifier"));
                data.remove(&Key::from("uid"));
                if !data.is_empty() {
                    result.insert(
                        "parameters",
                        Value::String(typo3_php::url::http_build_query(&data, true)),
                    );
                }
            }
            Handler::File => {
                let file = if get(&data, "uid").is_some_and(is_numeric) {
                    self.resources
                        .file(&string(get(&data, "uid").expect("set")))?
                } else if let Some(Value::String(identifier)) = get(&data, "identifier")
                    && !identifier.is_empty()
                {
                    self.resources.file_by_identifier(identifier)?
                } else {
                    None
                };
                let file = file.filter(|file| match file {
                    Resource::File {
                        identifier, name, ..
                    } => {
                        valid_file_name(
                            typo3_php::standard::basename(&String::from_utf8_lossy(identifier))
                                .as_bytes(),
                        ) && valid_file_name(name)
                    }
                    Resource::Folder { .. } => true,
                });
                result.insert("file", file.as_ref().map_or(Value::Null, resource_value));
                if !empty(get(&data, "fragment")) {
                    result.insert(
                        "fragment",
                        get(&data, "fragment").cloned().unwrap_or(Value::Null),
                    );
                }
            }
            Handler::Folder => {
                let mut combined = match get(&data, "storage") {
                    Some(storage) if !storage.is_null() => string(storage),
                    _ => b"0".to_vec(),
                };
                combined.push(b':');
                combined.extend_from_slice(&value::string_or_empty(get(&data, "identifier")));
                let folder = self.resources.folder(&combined)?;
                result.insert(
                    "folder",
                    folder.as_ref().map_or(Value::Null, resource_value),
                );
            }
        }
        Ok(result)
    }

    /// `UrlLinkHandler::addHttpSchemeAsFallback()`.
    fn add_http_scheme_as_fallback(&self, url: &[u8]) -> Vec<u8> {
        if !Value::String(url.to_vec()).to_bool() {
            return url.to_vec();
        }
        if url.starts_with(b"/") {
            return url.to_vec();
        }
        let scheme = typo3_php::url::parse_url(url).and_then(|parts| parts.scheme);
        match scheme {
            Some(scheme) if Value::String(scheme.clone()).to_bool() => {
                let lower = scheme.to_ascii_lowercase();
                if lower == b"javascript" || lower == b"data" {
                    Vec::new()
                } else {
                    url.to_vec()
                }
            }
            _ => {
                let mut out = self.default_scheme().as_bytes().to_vec();
                out.extend_from_slice(b"://");
                out.extend_from_slice(url);
                out
            }
        }
    }

    /// `LinkService::asString($parameters)`.
    pub fn as_string(&self, parameters: &Array) -> Result<Vec<u8>, Error> {
        let kind = value::string_or_empty(get(parameters, "type"));
        let Some(handler) = self.handler(&kind)? else {
            if let Some(url) = get(parameters, "url")
                && !url.is_null()
                && url.to_bool()
            {
                return Ok(string(url));
            }
            return Err(unknown_link_handler(
                format!(
                    "No valid handlers found for type: {}",
                    String::from_utf8_lossy(&kind)
                ),
                1460629247,
            ));
        };
        let mut out = Vec::new();
        match handler {
            Handler::Page => {
                out.extend_from_slice(b"t3://page");
                if let Some(page) = get(parameters, "pageuid")
                    && !page.is_null()
                {
                    out.extend_from_slice(b"?uid=");
                    out.extend_from_slice(&string(page));
                }
                while out.last() == Some(&b':') {
                    out.pop();
                }
                if let Some(page_type) = get(parameters, "pagetype")
                    && !page_type.is_null()
                    && !string(page_type).is_empty()
                {
                    out.extend_from_slice(b"&type=");
                    out.extend_from_slice(&string(page_type));
                }
                if !empty(get(parameters, "parameters")) {
                    out.push(b'&');
                    let parameters = string(get(parameters, "parameters").expect("set"));
                    let start = parameters
                        .iter()
                        .take_while(|c| matches!(c, b'?' | b'&'))
                        .count();
                    out.extend_from_slice(&parameters[start..]);
                }
                if !empty(get(parameters, "fragment")) {
                    out.push(b'#');
                    out.extend_from_slice(&string(get(parameters, "fragment").expect("set")));
                }
            }
            Handler::Url => {
                let url = value::string_parameter(
                    get(parameters, "url").unwrap_or(&Value::Null),
                    "addHttpSchemeAsFallback",
                    true,
                )?;
                out = self.add_http_scheme_as_fallback(&url);
            }
            Handler::Email => {
                let mut query = Array::new();
                for additional in ["subject", "cc", "bcc", "body"] {
                    if let Some(found) = get(parameters, additional)
                        && !found.is_null()
                    {
                        let trimmed = typo3_php::string::trim(&string(found)).to_vec();
                        query.insert(
                            additional,
                            Value::String(typo3_php::url::rawurldecode(&trimmed)),
                        );
                    }
                }
                out.extend_from_slice(b"mailto:");
                out.extend_from_slice(typo3_php::string::trim(&value::string_or_empty(get(
                    parameters, "email",
                ))));
                if !query.is_empty() {
                    out.push(b'?');
                    out.extend_from_slice(&typo3_php::url::http_build_query(&query, true));
                }
            }
            Handler::Telephone => {
                let telephone = value::string_or_empty(get(parameters, "telephone"));
                out.extend_from_slice(b"tel:");
                out.extend_from_slice(
                    &typo3_php::pcre::preg_replace(br"/(?:[^\d\+,;]+)/", b"", &telephone, -1)
                        .unwrap_or_default(),
                );
            }
            Handler::Record => {
                if empty(get(parameters, "identifier")) || empty(get(parameters, "uid")) {
                    return Err(Error::exception(
                        "InvalidArgumentException",
                        1486155150,
                        "The RecordLinkHandler expects identifier and uid as $parameter configuration.",
                    ));
                }
                out.extend_from_slice(b"t3://record?identifier=");
                out.extend_from_slice(&string(get(parameters, "identifier").expect("set")));
                out.extend_from_slice(b"&uid=");
                out.extend_from_slice(&string(get(parameters, "uid").expect("set")));
                if !empty(get(parameters, "parameters")) {
                    out.push(b'&');
                    let parameters = string(get(parameters, "parameters").expect("set"));
                    let start = parameters
                        .iter()
                        .take_while(|c| matches!(c, b'?' | b'&'))
                        .count();
                    out.extend_from_slice(&parameters[start..]);
                }
                if !empty(get(parameters, "fragment")) {
                    out.push(b'#');
                    out.extend_from_slice(&string(get(parameters, "fragment").expect("set")));
                }
            }
            Handler::File => {
                let Some((class, file)) = resource_class(get(parameters, "file")) else {
                    return Ok(Vec::new());
                };
                if class != b"File" {
                    return Ok(Vec::new());
                }
                out.extend_from_slice(b"t3://file");
                let uid = value::int(get(file, "uid").unwrap_or(&Value::Null));
                if uid > 0 {
                    out.extend_from_slice(b"?uid=");
                    out.extend_from_slice(uid.to_string().as_bytes());
                } else {
                    out.extend_from_slice(b"?identifier=");
                    out.extend_from_slice(&typo3_php::url::urlencode(&value::string_or_empty(
                        get(file, "identifier"),
                    )));
                }
                if !empty(get(parameters, "fragment")) {
                    out.push(b'#');
                    out.extend_from_slice(&string(get(parameters, "fragment").expect("set")));
                }
            }
            Handler::Folder => {
                let Some((class, folder)) = resource_class(get(parameters, "folder")) else {
                    return Ok(Vec::new());
                };
                if class != b"Folder" {
                    return Ok(Vec::new());
                }
                out.extend_from_slice(b"t3://folder?storage=");
                out.extend_from_slice(&string(get(folder, "storage").unwrap_or(&Value::Null)));
                out.extend_from_slice(b"&identifier=");
                let identifier = value::string_or_empty(get(folder, "identifier"));
                let start = identifier.iter().take_while(|c| **c == b'/').count();
                let mut path = b"/".to_vec();
                path.extend_from_slice(&identifier[start..]);
                out.extend_from_slice(&typo3_php::url::urlencode(&path));
            }
        }
        Ok(out)
    }

    /// `LegacyLinkNotationConverter::resolve($linkParameter)`.
    pub fn resolve_legacy(&self, link: &[u8]) -> Result<Array, Error> {
        let decoded = typo3_php::url::rawurldecode(typo3_php::string::trim(link));
        if decoded.len() >= 7 && decoded[..7].eq_ignore_ascii_case(b"phar://") {
            return Err(Error::exception(
                "RuntimeException",
                1530030673,
                "phar scheme not allowed as soft reference target",
            ));
        }
        let mut result = Array::new();
        if link.len() >= 5 && link[..5].eq_ignore_ascii_case(b"file:") {
            return self.mixed_identifier(&link[5..]);
        }
        let path = typo3_php::url::parse_url(link)
            .and_then(|parts| parts.path)
            .unwrap_or_default();
        if valid_email(&path) {
            result.insert("type", "email");
            result.insert("email", Value::String(link.to_vec()));
        } else if link.starts_with(b"tel:") {
            result.insert("type", "telephone");
            result.insert("telephone", Value::String(link.to_vec()));
        } else if let Some(colon) = link.iter().position(|c| *c == b':') {
            let keyword = &link[..colon];
            let handler_value = &link[colon + 1..];
            let kind = typo3_php::string::trim(keyword).to_ascii_lowercase();
            if handler_value.is_empty() {
                result.insert("type", "unknown");
                result.insert("url", Value::String(link.to_vec()));
                return Ok(result);
            }
            result.insert("type", Value::String(kind.clone()));
            result.insert("url", Value::String(link.to_vec()));
            result.insert("value", Value::String(handler_value.to_vec()));
            if kind == b"record" {
                let Some(second) = handler_value.iter().position(|c| *c == b':') else {
                    return Err(Error::type_error(
                        "explode(): Argument #2 ($string) must be of type string, null given",
                    ));
                };
                let identifier = &handler_value[..second];
                let table_and_uid: Vec<&[u8]> =
                    handler_value[second + 1..].split(|c| *c == b':').collect();
                let mut record = Array::new();
                record.insert("identifier", Value::String(identifier.to_vec()));
                if table_and_uid.len() > 1 {
                    record.insert("table", Value::String(table_and_uid[0].to_vec()));
                    record.insert(
                        "uid",
                        Value::Int(value::int(&Value::String(table_and_uid[1].to_vec()))),
                    );
                } else {
                    record.insert("table", Value::String(identifier.to_vec()));
                    record.insert(
                        "uid",
                        Value::Int(value::int(&Value::String(table_and_uid[0].to_vec()))),
                    );
                }
                result = typo3_php::array::array_merge(&[&result, &record]);
            }
        } else {
            let file_char = link.iter().position(|c| *c == b'/').unwrap_or(0);
            let url_char = link.iter().position(|c| *c == b'.').unwrap_or(0);
            let mut link = link.to_vec();
            let mut is_id_or_alias = can_be_interpreted_as_integer(&Value::String(link.clone()));
            if let Ok(Some(found)) =
                typo3_php::pcre::preg_match(br"#../(?:index\.php)?\?id=([^&]+)#", &link)
            {
                link = found.get(1).unwrap_or_default().to_vec();
                is_id_or_alias = true;
            }
            let mut contains_slash = false;
            let mut is_local_file = 0;
            if !is_id_or_alias {
                let decoded = typo3_php::url::rawurldecode(&link);
                let root_file = decoded
                    .split(|c| *c == b'?')
                    .next()
                    .unwrap_or_default()
                    .to_vec();
                contains_slash = root_file.contains(&b'/');
                let extension = pathinfo_extension(&root_file).to_ascii_lowercase();
                let trimmed = Value::String(typo3_php::string::trim(&root_file).to_vec()).to_bool();
                if !contains_slash
                    && trimmed
                    && (self.resources.public_file_exists(&root_file)?
                        || extension == b"php"
                        || extension == b"html"
                        || extension == b"htm")
                {
                    is_local_file = 1;
                } else if contains_slash {
                    is_local_file = 2;
                }
            }
            if !is_id_or_alias
                && is_local_file != 1
                && url_char != 0
                && (!contains_slash || url_char < file_char)
            {
                result.insert("type", "url");
                let mut url = self.default_scheme().as_bytes().to_vec();
                url.extend_from_slice(b"://");
                url.extend_from_slice(&link);
                result.insert("url", Value::String(url));
            } else if contains_slash || is_local_file != 0 {
                return self.mixed_identifier(&link);
            } else {
                return Ok(page_related_parameters(&link));
            }
        }
        Ok(result)
    }

    /// `getFileOrFolderObjectFromMixedIdentifier()`.
    fn mixed_identifier(&self, mixed: &[u8]) -> Result<Array, Error> {
        let mut result = Array::new();
        let (identifier, fragment) = match mixed.iter().position(|c| *c == b'#') {
            Some(hash) => (&mixed[..hash], Some(&mixed[hash + 1..])),
            None => (mixed, None),
        };
        let resource = self.resources.file_or_folder(identifier)?;
        let fallback = match &resource {
            Some(
                Resource::File {
                    fallback_storage, ..
                }
                | Resource::Folder {
                    fallback_storage, ..
                },
            ) => *fallback_storage,
            None => false,
        };
        if fallback {
            result.insert("type", "url");
            result.insert("url", Value::String(mixed.to_vec()));
            return Ok(result);
        }
        match &resource {
            Some(file @ Resource::File { .. }) => {
                result.insert("type", "file");
                result.insert("file", resource_value(file));
            }
            Some(folder @ Resource::Folder { .. }) => {
                result.insert("type", "folder");
                result.insert("folder", resource_value(folder));
            }
            None => {
                if mixed.starts_with(b"/") {
                    result.insert("type", "url");
                    result.insert("url", Value::String(mixed.to_vec()));
                } else {
                    result.insert("type", "unknown");
                    result.insert("file", Value::String(mixed.to_vec()));
                }
                return Ok(result);
            }
        }
        if let Some(fragment) = fragment
            && Value::String(fragment.to_vec()).to_bool()
        {
            result.insert("fragment", Value::String(fragment.to_vec()));
        }
        Ok(result)
    }
}

/// `is_numeric()`.
fn is_numeric(value: &Value) -> bool {
    match value {
        Value::Int(_) | Value::Float(_) => true,
        Value::String(s) => typo3_php::php::is_numeric(s).is_some(),
        _ => false,
    }
}

/// `FileNameValidator::isValid()` with the default deny pattern.
fn valid_file_name(name: &[u8]) -> bool {
    let pattern: &[u8] = if name.is_empty() {
        br"/[[:cntrl:]]/"
    } else {
        br"/(?:[[:cntrl:]]|\.(php[3-8]?|phpsh|phtml|pht|phar|shtml|cgi)(\..*)?$|\.pl$|^\.htaccess$)/iu"
    };
    matches!(typo3_php::pcre::preg_match(pattern, name), Ok(None))
}

/// `pathinfo($path)['extension'] ?? ''`.
fn pathinfo_extension(path: &[u8]) -> Vec<u8> {
    let base = typo3_php::standard::basename(&String::from_utf8_lossy(path)).to_string();
    match base.rfind('.') {
        Some(dot) => base.as_bytes()[dot + 1..].to_vec(),
        None => Vec::new(),
    }
}

/// `LegacyLinkNotationConverter::resolvePageRelatedParameters()`.
fn page_related_parameters(data: &[u8]) -> Array {
    let mut result = Array::new();
    result.insert("type", "page");
    let mut data = data.to_vec();
    if let Some(hash) = data.iter().position(|c| *c == b'#') {
        result.insert("fragment", Value::String(data[hash + 1..].to_vec()));
        data.truncate(hash);
    }
    if let Some(separator) = data
        .iter()
        .position(|c| *c == b'?')
        .or_else(|| data.iter().position(|c| *c == b'&'))
    {
        result.insert("parameters", Value::String(data[separator + 1..].to_vec()));
        data.truncate(separator);
    }
    let end = data.len() - data.iter().rev().take_while(|c| **c == b',').count();
    data.truncate(end);
    if !Value::String(data.clone()).to_bool() {
        result.insert("pageuid", "current");
    } else if data[0] == b'#' {
        result.insert("pageuid", "current");
        result.insert("fragment", Value::String(data[1..].to_vec()));
    } else if let Some(comma) = data.iter().position(|c| *c == b',') {
        result.insert("pageuid", Value::String(data[..comma].to_vec()));
        result.insert("pagetype", Value::String(data[comma + 1..].to_vec()));
    } else if data.contains(&b'/') {
        let start = data.iter().take_while(|c| **c == b'/').count();
        let end = data.len() - data.iter().rev().take_while(|c| **c == b'/').count();
        let trimmed = if start < end {
            &data[start..end]
        } else {
            &[][..]
        };
        let segments: Vec<Vec<u8>> = trimmed.split(|c| *c == b'/').map(<[u8]>::to_vec).collect();
        result.insert("pageuid", Value::String(segments[0].clone()));
        let rest = &segments[1..];
        for (index, segment) in rest.iter().enumerate() {
            let next = rest.get(index + 1).cloned().unwrap_or_default();
            if value::int(&Value::String(segment.clone())) % 2 == 0
                && Value::String(next.clone()).to_bool()
            {
                let mut key = b"page".to_vec();
                key.extend_from_slice(segment);
                result.insert(value::key(&key), Value::String(next));
            }
        }
    } else {
        result.insert("pageuid", Value::String(data));
    }
    if let Some(page) = get(&result, "pageuid").cloned()
        && can_be_interpreted_as_integer(&page)
    {
        result.insert("pageuid", Value::Int(value::int(&page)));
    }
    result
}
