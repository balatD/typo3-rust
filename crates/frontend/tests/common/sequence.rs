//! Replays request sequences of one or more browsers recorded by a subclass of
//! `oracle/FrontendLoginOracleTest.php`. Responses have to be identical byte for byte, and so
//! the observed tables and page cache entries after every request. Random values (JWTs, nonces,
//! session ids, password hashes) are numbered by first appearance on both sides; request id and
//! clock come from the recording.

use std::rc::Rc;

use indexmap::IndexMap;
use regex::Regex;
use serde_json::{Value as Json, json};
use tempfile::TempDir;
use typo3_authentication::BackendUser;
use typo3_datahandler::records::Db;
use typo3_datahandler::{
    DataHandler, Environment, NoContentRestrictions, NoFiles, NoItemsProcessors, NoLabels,
    NoRichtextProcessor, PageTsConfigProvider,
};
use typo3_frontend::{
    Application, Instance, RequestGlobals, RequestId, ServerRequest, UserFunctions, Value,
};
use typo3_php::{Array as PhpArray, Key, Value as PhpValue};

use crate::{common, uploads};

/// `Classes/UserFunctions.php` of the fixture extension "rust_oracle_login".
pub fn user_functions() -> UserFunctions {
    let name = |function: &str| format!("TYPO3\\CMS\\RustOracleLogin\\UserFunctions->{function}");
    let mut functions = UserFunctions::default();
    functions.register(
        &name("requestToken"),
        Rc::new(|renderer, _, conf| {
            let option = |key: &str| match conf.get(key) {
                Some(typo3_frontend::ArrayValue::Value(value)) => Some(value.clone()),
                _ => None,
            };
            let mut params = PhpArray::new();
            if let Some(pid) = option("pid") {
                params.insert("pid", pid);
            }
            let scope = option("scope").unwrap_or("core/user-auth/fe".into());
            let token = renderer.request().request_token(&scope, params).unwrap();
            Ok(Value::String(format!(
                "<input type=\"hidden\" name=\"__RequestToken\" value=\"{token}\">"
            )))
        }),
    );
    functions.register(
        &name("session"),
        Rc::new(|renderer, _, _| {
            let request = renderer.request();
            let mut user = request.frontend_user.as_ref().unwrap().borrow_mut();
            for kind in ["ses", "user"] {
                if let Some(Value::Array(values)) = request.parsed_body.get(kind) {
                    for (key, value) in values {
                        let value = match value {
                            Value::String(value) if value.is_empty() => PhpValue::Null,
                            value => php_value(value),
                        };
                        user.set_key(kind, key, value);
                    }
                }
            }
            let current: PhpArray = ["ses", "user"]
                .iter()
                .map(|kind| user.key(kind, "oracle").cloned().unwrap_or(PhpValue::Null))
                .collect();
            let json = typo3_php::format::json_encode(&PhpValue::Array(current), 0).unwrap();
            Ok(Value::String(format!(
                "<code>{}</code>",
                String::from_utf8_lossy(&json)
            )))
        }),
    );
    functions.register(
        &name("fail"),
        Rc::new(|_, _, _| {
            Err(typo3_frontend::Error::Exception {
                code: 1766400000,
                message: "Oracle failure".into(),
            })
        }),
    );
    functions
}

fn php_value(value: &Value) -> PhpValue {
    match value {
        Value::Array(array) => PhpValue::Array(
            array
                .iter()
                .map(|(key, value)| (key.as_str(), php_value(value)))
                .collect(),
        ),
        other => PhpValue::from(other.to_php_string()),
    }
}

fn replace_recursive(target: &mut Json, source: &Json) {
    match (target, source) {
        (Json::Object(target), Json::Object(source)) => {
            for (key, value) in source {
                replace_recursive(target.entry(key.clone()).or_insert(Json::Null), value);
            }
        }
        (Json::Array(target), Json::Array(source)) => {
            for (index, value) in source.iter().enumerate() {
                match target.get_mut(index) {
                    Some(item) => replace_recursive(item, value),
                    None => target.push(value.clone()),
                }
            }
        }
        // an empty PHP array
        (_, Json::Array(source)) if source.is_empty() => {}
        (target, source) => *target = source.clone(),
    }
}

/// Numbers random values by first appearance.
#[derive(Default)]
struct Normalizer {
    seen: IndexMap<String, String>,
}

impl Normalizer {
    /// With `hashes`, also what is derived from a random hash: signatures and the serialized
    /// arguments of a form.
    fn normalize(&mut self, text: &str, hashes: bool) -> String {
        let mut patterns = vec![
            ("jwt", r"eyJ[A-Za-z0-9_-]*\.[A-Za-z0-9_-]*\.[A-Za-z0-9_-]*"),
            ("nonce", r"typo3nonce_[A-Za-z0-9_-]{22}"),
            (
                "argon2",
                r"\$argon2id?\$v=19\$m=\d+,t=\d+,p=\d+\$[A-Za-z0-9+/]+\$[A-Za-z0-9+/]+",
            ),
        ];
        let mut out = text.to_string();
        if hashes {
            patterns.push(("hex", r"[0-9a-f]{64}"));
            out = Regex::new(r#"(\[arguments\]\\" value=\\")([A-Za-z0-9+/=]+)([0-9a-f]{64}\\")"#)
                .unwrap()
                .replace_all(&out, |captures: &regex::Captures| {
                    let arguments = typo3_php::base64::base64_decode(captures[2].as_bytes());
                    let arguments = json!(String::from_utf8(arguments).unwrap()).to_string();
                    let arguments = arguments.trim_matches('"');
                    format!("{}{arguments}{}", &captures[1], &captures[3])
                })
                .into_owned();
        }
        out = self.normalize_forms(&out);
        for (kind, pattern) in patterns {
            out = Regex::new(pattern)
                .unwrap()
                .replace_all(&out, |captures: &regex::Captures| {
                    let count = self.seen.len() + 1;
                    self.seen
                        .entry(captures[0].to_string())
                        .or_insert_with(|| format!("<{kind}:{count}>"))
                        .clone()
                })
                .into_owned();
        }
        out
    }
}

/// The ids of objects are keys in the object storages of a state.
fn without_object_ids(state: &str) -> String {
    let ids = Regex::new("i:([0-9]+);(a:2:\\{s:3:\"obj\"|i:[0-9]+;)").unwrap();
    let storage = Regex::new("(?s)\\*\0storage\"(.*?)removedObjectsPositions").unwrap();
    storage
        .replace_all(state, |found: &regex::Captures| {
            ids.replace_all(&found[0], "i:<id>;$2").into_owned()
        })
        .into_owned()
}

impl Normalizer {
    fn number(&mut self, kind: &str, value: &str) -> String {
        let count = self.seen.len() + 1;
        let entry = self.seen.entry(value.to_string());
        entry.or_insert_with(|| format!("<{kind}:{count}>")).clone()
    }

    /// The sessions of the form framework and the names of its honeypots. A state with such a name
    /// is compared without its signature, all others with it.
    fn normalize_forms(&mut self, text: &str) -> String {
        let session = Regex::new(r"\b([0-9a-f]{40})\|[0-9a-f]{64}").unwrap();
        let mut out = session
            .replace_all(text, |found: &regex::Captures| {
                self.number("session", &found[1])
            })
            .into_owned();
        let processed = Regex::new(r"_processed_/[0-9a-f]/(?:[0-9a-f]/)?").unwrap();
        out = processed.replace_all(&out, "_processed_/").into_owned();
        let folder = Regex::new(r"form_([0-9a-f]{40})").unwrap();
        out = folder
            .replace_all(&out, |found: &regex::Captures| {
                format!("form_{}", self.number("folder", &found[1]))
            })
            .into_owned();
        let state = r#"(\[__state\]\\" value=\\")([A-Za-z0-9+/=]+)[0-9a-f]{64}"#;
        let state = Regex::new(state).unwrap();
        let list = Regex::new(r#"honeypotNames";a:\d+:\{([^}]+)\}"#).unwrap();
        let name = Regex::new(r#"s:\d+:"([^"]+)""#).unwrap();
        let mut names: Vec<String> = Vec::new();
        out = state
            .replace_all(&out, |found: &regex::Captures| {
                let decoded = typo3_php::base64::base64_decode(found[2].as_bytes());
                let decoded = String::from_utf8_lossy(&decoded).into_owned();
                if decoded.contains("ObjectStorage") {
                    let decoded = without_object_ids(&decoded);
                    let decoded = json!(decoded).to_string();
                    return format!("{}{}", &found[1], decoded.trim_matches('"'));
                }
                let Some(list) = list.captures(&decoded) else {
                    return found[0].to_string();
                };
                names.extend(name.captures_iter(&list[1]).map(|name| name[1].to_string()));
                let decoded = json!(decoded).to_string();
                format!("{}{}", &found[1], decoded.trim_matches('"'))
            })
            .into_owned();
        if names.is_empty() {
            return out;
        }
        // The values of a page shown before are still in the state.
        let known = self
            .seen
            .iter()
            .filter(|(_, number)| number.starts_with("<honeypot:"));
        names.extend(known.map(|(name, _)| name.clone()));
        let trusted = r#"(\[__trustedProperties\]\\" value=\\"[^\\]+?)[0-9a-f]{64}\\""#;
        out = Regex::new(trusted)
            .unwrap()
            .replace_all(&out, "$1\\\"")
            .into_owned();
        for name in names {
            let number = self.number("honeypot", &name);
            out = out.replace(
                &format!("s:{}:\\\"{name}", name.len()),
                &format!("s:\\\"{name}"),
            );
            out = out.replace(&name, &number);
        }
        out
    }
}

/// The mails of an mbox file without the soft line breaks of quoted-printable, which may be inside
/// of random values, and with their positions; random values have the same length on both sides.
fn mails(mbox: &str) -> String {
    let mut text = Regex::new("<[0-9a-f]{32}@")
        .unwrap()
        .replace_all(mbox, "<id@")
        .into_owned();
    let boundaries: Vec<String> = Regex::new(r"boundary=([A-Za-z0-9_-]{8})\r\n")
        .unwrap()
        .captures_iter(&text)
        .map(|found| found[1].to_string())
        .collect();
    for boundary in boundaries {
        text = text.replace(&boundary, "boundary");
    }
    let breaks: Vec<usize> = text.match_indices("=\r\n").map(|(at, _)| at).collect();
    // The version of the logos in the checkout is its modification time.
    let text = Regex::new(r"(/Images/typo3_[a-z]+\.svg\?)[0-9]+")
        .unwrap()
        .replace_all(&text.replace("=\r\n", ""), "${1}<mtime>")
        .into_owned();
    format!("{text}{breaks:?}")
}

/// `mailPart()` of EXT:felogin's oracle: the link of the latest mail or its hash.
fn mail_part(instance: &Instance, part: &str) -> String {
    let mbox = mbox(instance).replace("=\r\n", "");
    let decoded =
        Regex::new("=([0-9A-F]{2})")
            .unwrap()
            .replace_all(&mbox, |found: &regex::Captures| {
                char::from(u8::from_str_radix(&found[1], 16).unwrap()).to_string()
            });
    let link = Regex::new(r#"https?://[^\s"<]*tx_felogin_login[^\s"<]*"#).unwrap();
    let url = link.find_iter(&decoded).last().unwrap().as_str();
    let url = url.replace("&amp;", "&");
    if part == "url" {
        return url;
    }
    let hash = Regex::new("%5Bhash%5D=([0-9]+)%7C([0-9a-f]+)").unwrap();
    let hash = hash.captures(&url).unwrap();
    format!("{}|{}", &hash[1], &hash[2])
}

fn mbox(instance: &Instance) -> String {
    let settings = instance.extbase();
    let file = match settings.other_configuration.get(&Key::from("MAIL")) {
        Some(PhpValue::Array(mail)) => mail.get(&Key::from("transport_mbox_file")).cloned(),
        _ => None,
    };
    let file = file.unwrap();
    let file = instance.environment.real_path(file.as_str().unwrap());
    std::fs::read_to_string(file).unwrap_or_default()
}

/// The cookies of a browser and the latest value it received for each name.
#[derive(Default)]
struct Browser {
    cookies: IndexMap<String, String>,
    latest: IndexMap<String, String>,
}

impl Browser {
    fn update(&mut self, set_cookies: &[String]) {
        for set_cookie in set_cookies {
            let mut parts = set_cookie.split(';');
            let (name, value) = parts.next().unwrap().split_once('=').unwrap();
            if value == "deleted" || parts.any(|part| part.trim().eq_ignore_ascii_case("Max-Age=0"))
            {
                self.cookies.shift_remove(name);
            } else {
                let value = typo3_routing::php::urldecode(value.as_bytes());
                let value = String::from_utf8(value).unwrap();
                self.cookies.insert(name.to_string(), value.clone());
                self.latest.insert(name.to_string(), value);
            }
        }
    }
}

/// What placeholders refer to.
struct Responses<'a> {
    instance: &'a Instance,
    bodies: Vec<String>,
}

/// What stands for a field that is not sent.
const MISSING: &str = "\0missing";

/// The placeholders of the oracle's `placeholderResolver()`.
fn resolve(template: &str, responses: &Responses, browser: &Browser) -> String {
    let bodies = &responses.bodies;
    Regex::new(
        r"\{(requestToken|cookie|field|shownField|checkbox|mail|action|honeypot)(?::([^}]+))?\}",
    )
    .unwrap()
    .replace_all(template, |captures: &regex::Captures| {
        let argument = captures.get(2).map(|argument| argument.as_str());
        if &captures[1] == "cookie" {
            return browser.latest[argument.unwrap()].clone();
        }
        if &captures[1] == "mail" {
            return mail_part(responses.instance, argument.unwrap());
        }
        if ["field", "shownField", "checkbox"].contains(&&captures[1]) {
            let name = regex::escape(argument.unwrap());
            let attributes = match &captures[1] {
                "field" | "shownField" => format!("name=\"{name}\""),
                _ => format!("id=\"{name}\" name=\"[^\"]*\""),
            };
            let field = Regex::new(&format!("{attributes} value=\"([^\"]*)\"")).unwrap();
            let is_shown = &captures[1] == "shownField";
            let mut candidates = bodies.iter().rev().filter(|body| !body.is_empty());
            let value = match is_shown {
                true => candidates.next().and_then(|body| field.captures(body)),
                false => candidates.find_map(|body| field.captures(body)),
            };
            let missing = if is_shown { MISSING } else { "" };
            return value.map_or_else(
                || missing.to_string(),
                |found| {
                    found[1]
                        .replace("&quot;", "\"")
                        .replace("&#039;", "'")
                        .replace("&lt;", "<")
                        .replace("&gt;", ">")
                        .replace("&amp;", "&")
                },
            );
        }
        let candidates: Vec<&String> = match argument {
            Some(index) => vec![&bodies[index.parse::<usize>().unwrap()]],
            None => bodies.iter().rev().collect(),
        };
        let pattern = match &captures[1] {
            "action" => r#" action="([^"]*)""#,
            "honeypot" => r#" data-id="([A-Za-z0-9]{5,26})""#,
            _ => r#"name="__RequestToken" value="([^"]*)""#,
        };
        let value = Regex::new(pattern).unwrap();
        candidates
            .iter()
            .find_map(|body| {
                value
                    .captures(body)
                    .map(|found| found[1].replace("&amp;", "&"))
            })
            .unwrap_or_default()
    })
    .into_owned()
}

/// A request body as `$_POST`: nested arrays and strings.
fn parsed_body(body: &Json, responses: &Responses, browser: &Browser) -> typo3_site::Array {
    let children: Vec<(String, &Json)> = match body {
        Json::Object(object) => object.iter().map(|(k, v)| (k.clone(), v)).collect(),
        Json::Array(list) => (0..).map(|i: usize| i.to_string()).zip(list).collect(),
        // no form data
        _ => Vec::new(),
    };
    let mut array = typo3_site::Array::new();
    for (key, value) in children {
        let key = resolve(&key, responses, browser);
        let key = match key.parse::<i64>() {
            Ok(int) if int.to_string() == key => typo3_site::Key::Int(int),
            _ => typo3_site::Key::from(key.as_str()),
        };
        let value = match value {
            Json::String(text) => match resolve(text, responses, browser) {
                missing if missing == MISSING => continue,
                text => typo3_site::Value::String(text),
            },
            nested => typo3_site::Value::Array(parsed_body(nested, responses, browser)),
        };
        array.insert(key, value);
    }
    array
}

fn strings(json: &Json) -> IndexMap<String, String> {
    json.as_object()
        .into_iter()
        .flatten()
        .map(|(key, value)| (key.clone(), value.as_str().unwrap().to_string()))
        .collect()
}

fn server_request(step: &Json, responses: &Responses, browser: &Browser) -> ServerRequest {
    let url = resolve(step["url"].as_str().unwrap(), responses, browser);
    let mut request = ServerRequest::get(&url).unwrap();
    request.method = step["method"].as_str().unwrap().to_string();
    // the oracle hands the URL over as it is, like a web server
    request.uri = typo3_site::uri::Uri::parse(&url).unwrap();
    let target = match request.uri.query.as_str() {
        "" => request.uri.path.clone(),
        query => format!("{}?{query}", request.uri.path),
    };
    request.server_params.insert("REQUEST_URI".into(), target);
    let query = request.uri.query.clone();
    request.server_params.insert("QUERY_STRING".into(), query);
    request.server_params.extend(strings(&step["server"]));
    for (name, value) in strings(&step["headers"]) {
        request
            .headers
            .set(&name, vec![resolve(&value, responses, browser)]);
    }
    request.cookie_params = match &step["cookies"] {
        Json::Null => browser.cookies.clone(),
        Json::Array(_) => IndexMap::new(),
        cookies => {
            let mut cookies: IndexMap<String, String> = strings(cookies)
                .into_iter()
                .map(|(name, value)| (name, resolve(&value, responses, browser)))
                .collect();
            for (name, value) in &browser.cookies {
                cookies.entry(name.clone()).or_insert(value.clone());
            }
            cookies
        }
    };
    if !step["body"].is_null() {
        request.parsed_body = Some(parsed_body(&step["body"], responses, browser));
    }
    request
}

/// The page TSconfig of the root line, one `path = value` per line.
struct PageTsConfig;

impl PageTsConfigProvider for PageTsConfig {
    fn page_ts_config(
        &self,
        mut page_id: i64,
        db: &Db<'_>,
    ) -> Result<PhpArray, typo3_datahandler::Error> {
        let mut tcemain = PhpArray::new();
        while page_id > 0 {
            let Some(page) = db.record_raw("pages", page_id)? else {
                break;
            };
            let field = |name: &str| typo3_datahandler::php::string_at(&page, name);
            if let Some((path, value)) = field("TSconfig").split_once('=') {
                let name = path.trim().strip_prefix("TCEMAIN.").unwrap();
                if tcemain.get(&Key::from(name)).is_none() {
                    tcemain.insert(name, value.trim());
                }
            }
            page_id = typo3_datahandler::php::int_at(&page, "pid");
        }
        Ok([("TCEMAIN.", tcemain)].into_iter().collect())
    }
}

fn backend_user(instance: &Instance, uid: i64) -> BackendUser {
    let row = instance
        .connection
        .fetch_all(
            "SELECT * FROM be_users WHERE uid = :uid",
            &[(":uid".to_string(), typo3_database::Value::Int(uid))],
        )
        .unwrap()
        .remove(0);
    let user = typo3_authentication::row_to_array(&row);
    let mut ts_config = PhpArray::new();
    if let Some(PhpValue::String(line)) = user.get(&Key::from("TSconfig"))
        && let Some((path, value)) = String::from_utf8_lossy(line).split_once('=')
    {
        let name = path.trim().strip_prefix("options.clearCache.").unwrap();
        let clear_cache: PhpArray = [(name, value.trim())].into_iter().collect();
        let options: PhpArray = [("clearCache.", clear_cache)].into_iter().collect();
        ts_config.insert("options.", options);
    }
    let mut group_data = typo3_authentication::GroupData::default();
    for list in ["non_exclude_fields", "tables_modify", "pagetypes_select"] {
        group_data.set(list, String::new());
    }
    BackendUser::from_state(
        user,
        group_data,
        Vec::new(),
        0,
        0,
        PhpArray::new(),
        ts_config,
    )
}

/// `executeBackendStep()`: the DataHandler with the page cache of the instance.
fn run_data_handler(instance: &Instance, step: &Json) {
    let user = backend_user(instance, step["backendUserId"].as_i64().unwrap_or(1));
    let environment = Environment {
        connection: &instance.connection,
        tca: &instance.tca,
        exec_time: step["globals"]["execTime"].as_i64().unwrap(),
        workspaces_loaded: false,
        page_ts_config: &PageTsConfig,
        labels: &NoLabels,
        files: &NoFiles,
        items_processor: &NoItemsProcessors,
        content_restrictions: &NoContentRestrictions,
        richtext: &NoRichtextProcessor,
        password_hashing: PhpArray::new(),
        password_policies: PhpArray::new(),
        system_maintainers: Vec::new(),
        sites: std::cell::RefCell::default(),
        default_permissions: PhpArray::new(),
        timezone: "UTC".into(),
        page_caches: Some(&instance.page_cache),
        security: None,
        hooks: None,
        hook_host: None,
        events: Default::default(),
    };
    let map = |name: &str| match common::php_value(&step[name]) {
        PhpValue::Array(map) => map,
        _ => PhpArray::new(),
    };
    let mut data_handler = DataHandler::new(&environment, &user);
    data_handler.start(map("data"), map("commands")).unwrap();
    data_handler.process_datamap().unwrap();
    data_handler.process_cmdmap().unwrap();
    if let Some(command) = step["clearCache"].as_str() {
        data_handler.clear_cache_cmd(command).unwrap();
    }
    assert_eq!(data_handler.error_log(), Vec::<String>::new().as_slice());
}

/// The file operations of `executeBackendStep()`.
fn run_file_operation(instance: &Instance, confvars: &Json, step: &Json) {
    let section = |name: &str| match common::php_value(&confvars[name]) {
        PhpValue::Array(section) => section,
        _ => PhpArray::new(),
    };
    let mut fal = typo3_resource::Fal::new(
        &instance.connection,
        &instance.tca,
        &instance.environment,
        typo3_frontend::fal_configuration(&section("SYS"), &section("BE"), &PhpArray::new()),
        step["globals"]["execTime"].as_i64().unwrap(),
    );
    fal.case_sensitive_file_system = true;
    fal.page_caches = Some(&instance.page_cache);
    let file = || typo3_resource::factory::get_file_object(&fal, 1, None).unwrap();
    let folder = |identifier: &str| {
        typo3_resource::factory::get_folder_object_from_combined_identifier(&fal, identifier)
            .unwrap()
    };
    let rename = typo3_resource::DuplicationBehavior::Rename;
    if let Some(name) = step["renameFile"].as_str() {
        file().rename(&fal, name, rename).unwrap();
    } else if let Some(name) = step["renameFolder"].as_str() {
        folder("1:/docs/").rename(&fal, name).unwrap();
    } else if let Some(target) = step["moveFolder"].as_str() {
        folder("1:/docs/")
            .move_to(&fal, &folder(target), None, rename)
            .unwrap();
    } else {
        file().delete(&fal).unwrap();
    }
}

/// The files below a directory with the hashes of their contents.
fn stored_files(root: &std::path::Path, directory: &std::path::Path) -> Vec<String> {
    use sha1::Digest;
    let mut files = Vec::new();
    for entry in std::fs::read_dir(directory).into_iter().flatten() {
        let path = entry.unwrap().path();
        let name = path.strip_prefix(root).unwrap().to_string_lossy();
        if path.is_dir() {
            files.push(format!("{name}/"));
            files.extend(stored_files(root, &path));
        } else {
            let hash = sha1::Sha1::digest(std::fs::read(&path).unwrap());
            files.push(format!("{name} {hash:x}"));
        }
    }
    files
}

fn observed_tables(instance: &Instance) -> Json {
    let rows = |sql: &str| -> Json {
        let rows = instance.connection.fetch_all(sql, &[]).unwrap();
        rows.into_iter()
            .map(|row| {
                row.into_iter()
                    .map(|(column, value)| {
                        let value = match value {
                            typo3_database::Value::Null => Json::Null,
                            typo3_database::Value::Int(i) => Json::from(i),
                            typo3_database::Value::Float(f) if f.fract() == 0.0 => {
                                (f as i64).into()
                            }
                            typo3_database::Value::Float(f) => Json::from(f),
                            typo3_database::Value::Text(s) => Json::from(s),
                            typo3_database::Value::Bool(b) => Json::Bool(b),
                            typo3_database::Value::Blob(b) => {
                                Json::from(String::from_utf8(b).unwrap())
                            }
                        };
                        (column, value)
                    })
                    .collect::<serde_json::Map<String, Json>>()
            })
            .collect()
    };
    let mut cache = instance.page_cache.entries();
    cache.sort_by(|a, b| a.identifier.cmp(&b.identifier));
    let cache: Vec<Json> = cache
        .into_iter()
        .map(|mut entry| {
            entry.tags.sort();
            json!({"identifier": entry.identifier, "expires": entry.expires, "tags": entry.tags})
        })
        .collect();
    let mut tables = json!({
        "fe_sessions": rows("SELECT * FROM fe_sessions ORDER BY ses_tstamp, ses_userid, ses_id"),
        "fe_users": rows("SELECT uid, password, lastlogin, is_online, uc FROM fe_users ORDER BY uid"),
        "sys_log": rows("SELECT * FROM sys_log WHERE type NOT IN (1, 2) ORDER BY uid"),
        "pages": rows(&format!(
            "SELECT uid, {} FROM pages ORDER BY uid",
            instance.connection.quote_identifier("SYS_LASTCHANGED")
        )),
        "cache": cache,
    });
    if instance.packages.is_active("blog_example") {
        tables["blogs"] = rows("SELECT * FROM tx_blogexample_domain_model_blog ORDER BY uid");
        tables["categories"] =
            rows("SELECT * FROM sys_category_record_mm ORDER BY uid_foreign, uid_local");
        tables["events"] = rows("SELECT * FROM tx_rustoracleextbase_event ORDER BY uid");
        for (name, rows) in uploads::observed(&instance.connection, &instance.environment) {
            tables[name] = rows;
        }
    }
    if instance.packages.is_active("rust_oracle_files") {
        for table in ["sys_file", "sys_file_metadata", "sys_file_processedfile"] {
            tables[table] = rows(&format!("SELECT * FROM {table} ORDER BY uid"));
        }
        for file in tables["sys_file"].as_array_mut().unwrap() {
            file["creation_date"] = Json::Null;
            for column in ["tstamp", "last_indexed"] {
                if file[column].as_i64() > Some(1733300000) {
                    file[column] = "now".into();
                }
            }
        }
        let directory = instance
            .environment
            .real_path("/instance/typo3temp/assets/_processed_");
        let mut processed = stored_files(&directory, &directory);
        processed.retain(|file| !file.ends_with('/'));
        processed.sort();
        tables["processed"] = json!(processed);
    }
    if instance.packages.is_active("rust_oracle_felogin") {
        tables["mails"] = mails(&mbox(instance)).into();
        tables["hashes"] =
            rows("SELECT uid, tstamp, felogin_forgotHash FROM fe_users ORDER BY uid");
        tables["events"] = rows("SELECT * FROM tx_rustoraclefelogin_event ORDER BY uid");
    }
    if instance.packages.is_active("rust_oracle_formfrontend") {
        tables["events"] = rows("SELECT * FROM tx_rustoracleformfrontend_event ORDER BY uid");
        let submissions = "SELECT * FROM tx_rustoracleformfrontend_submission ORDER BY uid";
        tables["submissions"] = rows(submissions);
        let plain = "SELECT * FROM tx_rustoracleformfrontend_plain ORDER BY name, value";
        tables["plain"] = rows(plain);
        tables["files"] = rows(
            "SELECT uid, storage, type, missing, identifier, extension, mime_type, name, sha1, size FROM sys_file ORDER BY uid",
        );
        let extbase = instance.extbase();
        if extbase.other_configuration.contains_key(&Key::from("MAIL")) {
            tables["mails"] = mails(&mbox(instance)).into();
        }
        let directory = instance.environment.real_path("/instance/fileadmin");
        tables["stored"] = json!(stored_files(&directory, &directory));
    }
    tables
}

/// Leaves the page of the identifiers, which depend on the hash in the address.
fn hide_cache_identifiers(cache: &mut Json) {
    let entries = cache.as_array_mut().unwrap();
    for entry in entries.iter_mut() {
        let identifier = entry["identifier"].as_str().unwrap();
        entry["identifier"] = identifier.split('_').next().unwrap().into();
    }
    entries.sort_by_key(Json::to_string);
}

/// The recorded tables with the sessions in an order that does not depend on random ids.
fn recorded_tables(step: &Json) -> Json {
    let mut tables = step["database"].clone();
    if let Some(sessions) = tables["fe_sessions"].as_array_mut() {
        sessions.sort_by_key(|session| {
            (
                session["ses_tstamp"].as_i64(),
                session["ses_userid"].as_i64(),
                session["ses_id"].as_str().map(str::to_string),
            )
        });
    }
    if let Some(mbox) = tables["mails"].as_str() {
        tables["mails"] = mails(mbox).into();
    }
    tables
}

fn compare(what: &str, expected: &Json, actual: &Json, failures: &mut Vec<String>) {
    let keys = expected.as_object().unwrap().keys();
    for key in keys.filter(|key| expected[*key] != actual[*key]) {
        failures.push(format!(
            "{what}: {key}\n  expected: {}\n  actual:   {}",
            expected[key], actual[key]
        ));
    }
}

/// The differences between the recording and the responses of an instance `prepare` has set up.
pub fn run_scenario(
    environment: &Json,
    name: &str,
    scenario: &Json,
    prepare: &dyn Fn(&mut Instance),
) -> Vec<String> {
    let mut environment = environment.clone();
    replace_recursive(&mut environment["confVars"], &scenario["configuration"]);
    let directory = TempDir::new().unwrap();
    let mut boot = json!({
        "executions": scenario["executions"],
        "database": environment["database"],
        "sites": scenario.get("sites").unwrap_or(&environment["sites"]),
        "execTime": 0,
        "files": {
            "fileadmin/readme.txt": {"content": "UmVhZCBtZQ==", "mtime": 1733400000},
            "fileadmin/docs/manual.txt": {"content": "TWFudWFs", "mtime": 1733400000},
            "fileadmin/archive/index.html": {"content": "", "mtime": 1733400000},
        },
    });
    if let Some(files) = scenario["files"].as_object() {
        boot["files"].as_object_mut().unwrap().extend(files.clone());
    }
    let mut instance = common::instance(&environment, &boot, directory.path());
    prepare(&mut instance);
    let execute = |statements: &Json| {
        for statement in statements.as_array().into_iter().flatten() {
            let statement = statement.as_str().unwrap();
            instance.connection.execute_batch(statement).unwrap();
        }
    };
    execute(&scenario["sql"]);
    let mut failures = Vec::new();
    let mut browsers: IndexMap<String, Browser> = IndexMap::new();
    let mut responses = Responses {
        instance: &instance,
        bodies: Vec::new(),
    };
    let has_random_hashes = scenario["steps"].to_string().contains("{mail:");
    let mut expected_normalizer = Normalizer::default();
    let mut actual_normalizer = Normalizer::default();
    for (index, step) in scenario["steps"].as_array().unwrap().iter().enumerate() {
        let what = format!("{name} #{index}");
        execute(&step["sql"]);
        if step["url"].is_null() {
            let file_operations = ["renameFile", "deleteFile", "renameFolder", "moveFolder"];
            if file_operations.iter().any(|name| !step[name].is_null()) {
                run_file_operation(&instance, &environment["confVars"], step);
            } else {
                run_data_handler(&instance, step);
            }
            responses.bodies.push(String::new());
        } else {
            if let Json::Object(session) = &step["session"] {
                let row = session
                    .iter()
                    .map(|(column, value)| {
                        let value = match value {
                            Json::Number(n) => typo3_database::Value::Int(n.as_i64().unwrap()),
                            value => typo3_database::Value::from(value.as_str().unwrap_or("")),
                        };
                        (column.clone(), value)
                    })
                    .collect();
                instance.connection.insert("be_sessions", &row).unwrap();
            }
            let browser = browsers
                .entry(step["browser"].as_str().unwrap_or_default().to_string())
                .or_default();
            browser.cookies.extend(strings(&step["browserCookies"]));
            let mut request = server_request(step, &responses, browser);
            request.uploaded_files = uploads::files(
                &step["uploadedFiles"],
                &instance.environment,
                directory.path(),
            );
            let expected = &step["response"];
            let globals = &expected["globals"];
            let exec_time = globals["execTime"].as_i64().unwrap();
            let globals = RequestGlobals {
                now: globals["timeAfter"].as_i64().unwrap(),
                microtime: globals["microtime"].as_f64().unwrap() / 1_000_000.0,
                ..RequestGlobals::at(
                    exec_time,
                    RequestId {
                        short: globals["requestId"].as_str().unwrap().to_string(),
                        nonce: common::request_id(expected["body"].as_str().unwrap()).nonce,
                    },
                )
            };
            match Application::new(&instance).handle(request, globals) {
                Ok(mut response) => {
                    if (200..=3000).contains(&response.delay) {
                        let header = ("X-Oracle-Delayed", vec!["1".into()]);
                        response.headers.set(header.0, header.1);
                    }
                    let parse_time = response.headers.line("X-TYPO3-Parsetime");
                    if !matches!(parse_time.as_str(), "" | "0ms") {
                        response = response.with_header("X-TYPO3-Parsetime", "time");
                    }
                    browser.update(&response.headers.get("Set-Cookie"));
                    let headers = |headers: Vec<(String, Vec<String>)>| -> serde_json::Map<_, _> {
                        headers
                            .into_iter()
                            .map(|(name, values)| (name, json!(values)))
                            .collect()
                    };
                    if let Some(file) = &response.file {
                        response.body = std::fs::read_to_string(file).expect("text file");
                    }
                    let actual = json!({
                        "status": response.status,
                        "headers": headers(common::actual_headers(&response)),
                        "body": response.body,
                    });
                    let expected = json!({
                        "status": expected["status"],
                        "headers": headers(common::recorded_headers(expected)),
                        "body": expected["body"],
                    });
                    let normalize = |value: &Json, normalizer: &mut Normalizer| -> Json {
                        let text = normalizer.normalize(&value.to_string(), has_random_hashes);
                        serde_json::from_str(&text).unwrap()
                    };
                    let mut expected = normalize(&expected, &mut expected_normalizer);
                    let mut actual = normalize(&actual, &mut actual_normalizer);
                    let body = expected["body"].to_string();
                    if body.contains("<honeypot:") || body.contains("<id>") {
                        // The names and the ids of objects have different lengths.
                        for response in [&mut expected, &mut actual] {
                            response["headers"]["Content-Length"] = Json::Null;
                        }
                    }
                    let body = |json: &Json| json["body"].as_str().unwrap().to_string();
                    if body(&expected) != body(&actual) {
                        failures.push(format!(
                            "{what}: body differs at {}",
                            common::first_difference(&body(&expected), &body(&actual))
                        ));
                    }
                    let head = |json: &Json| json!([json["status"], json["headers"]]).to_string();
                    if head(&expected) != head(&actual) {
                        failures.push(format!(
                            "{what}: status and headers\n  expected: {}\n  actual:   {}",
                            head(&expected),
                            head(&actual)
                        ));
                    }
                    responses.bodies.push(response.body);
                }
                Err(typo3_frontend::Error::Status {
                    status,
                    title,
                    message,
                    code,
                }) => {
                    let recorded = &expected["exception"];
                    let actual = json!({"title": title, "message": message, "code": code});
                    let recorded_status = recorded["statusHeaders"].to_string();
                    if ["title", "message", "code"]
                        .iter()
                        .any(|key| actual[key] != recorded[key])
                        || !recorded_status.contains(&status.to_string())
                    {
                        failures.push(format!("{what}: {actual} instead of {recorded}"));
                    }
                    responses.bodies.push(String::new());
                }
                Err(error) => {
                    let recorded = &expected["exception"];
                    let (code, message) = match &error {
                        typo3_frontend::Error::Exception { code, message } => (*code, message),
                        typo3_frontend::Error::Engine(message) => (0, message),
                        _ => (0, &String::new()),
                    };
                    // The place of a call, and where the files of fixture extensions are.
                    let recorded_message = recorded["message"].as_str().unwrap_or_default();
                    let recorded_message = recorded_message.split(", called in").next().unwrap();
                    let root = common::repository_root();
                    let extensions = root.join("crates/extbase/oracle/Extensions");
                    let message = message
                        .replace(extensions.to_str().unwrap(), "/instance/typo3conf/ext")
                        .replace(root.join("typo3").to_str().unwrap(), "/instance/typo3");
                    if recorded["code"] != code || recorded_message != message {
                        failures.push(format!("{what}: {error} instead of {recorded}"));
                        return failures;
                    }
                    responses.bodies.push(String::new());
                }
            }
        }
        let normalize = |tables: &Json, normalizer: &mut Normalizer| -> Json {
            serde_json::from_str(&normalizer.normalize(&tables.to_string(), true)).unwrap()
        };
        let mut expected = normalize(&recorded_tables(step), &mut expected_normalizer);
        let mut actual = normalize(&observed_tables(&instance), &mut actual_normalizer);
        for tables in [&mut expected, &mut actual] {
            if let Some(Json::Array(stored)) = tables.get_mut("stored") {
                stored.sort_by_key(Json::to_string);
            }
            // Sessions of the same second are ordered by their random ids in the database.
            let sessions = tables["fe_sessions"].as_array_mut().unwrap();
            sessions.sort_by_key(Json::to_string);
        }
        if has_random_hashes {
            for tables in [&mut expected, &mut actual] {
                hide_cache_identifiers(&mut tables["cache"]);
            }
        }
        compare(&what, &expected, &actual, &mut failures);
    }
    failures
}
