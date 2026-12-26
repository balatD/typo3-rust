//! The rich text transformation for the replayed runs: `RteHtmlParser` of typo3-html with the
//! recorded feature flag, presets, sanitizer builders, link handlers and request host, the RTE
//! presets loaded with the `YamlFileLoader` of typo3-site, and the recorded `RTE.` page TSconfig.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use serde_json::Value as Json;
use typo3_datahandler::{Array, Key, Value};
use typo3_html::link_service::{LinkService, NoResources};
use typo3_html::richtext::PresetLoader;
use typo3_html::rte_html_parser::RteEnvironment;
use typo3_html::{Error, RequestContext, SanitizerBuilderFactory};
use typo3_html::{datahandler::RtePageTsConfig, datahandler::RteRichtextProcessor};

use super::{decode_array, repository};

/// `typo3_site` values as PHP values.
fn php_value(value: &typo3_site::value::Value) -> Value {
    use typo3_site::value::Value as SiteValue;
    match value {
        SiteValue::Null => Value::Null,
        SiteValue::Bool(b) => Value::Bool(*b),
        SiteValue::Int(i) => Value::Int(*i),
        SiteValue::Float(f) => Value::Float(*f),
        SiteValue::String(s) => Value::from(s.as_str()),
        SiteValue::Array(array) | SiteValue::Object(array) => Value::Array(php_array(array)),
    }
}

fn php_array(array: &typo3_site::value::Array) -> Array {
    let mut result = Array::new();
    for (key, value) in array.iter() {
        let key = match key {
            typo3_site::value::Key::Int(i) => Key::Int(*i),
            typo3_site::value::Key::String(s) => Key::from(s.as_str()),
        };
        result.insert(key, php_value(value));
    }
    result
}

/// The packages of the repository for `EXT:` paths.
fn site_context() -> typo3_site::Context {
    let root = repository().canonicalize().unwrap_or_else(|_| repository());
    let root = root.to_string_lossy().into_owned();
    let mut active = Vec::new();
    let sysext = std::path::Path::new(&root).join("typo3/sysext");
    for entry in std::fs::read_dir(&sysext).into_iter().flatten().flatten() {
        let key = entry.file_name().to_string_lossy().into_owned();
        active.push(typo3_core::package::Package {
            composer_name: Some(format!("typo3/cms-{}", key.replace('_', "-"))),
            path: format!("{}/", entry.path().to_string_lossy()),
            key,
        });
    }
    typo3_site::Context {
        environment: typo3_core::Environment {
            project_path: root.clone(),
            public_path: root,
            mounts: Vec::new(),
            mtimes: Default::default(),
        },
        packages: typo3_core::package::PackageManager { active },
        sites_path: String::new(),
        env: HashMap::new(),
    }
}

thread_local! {
    static CONTEXT: typo3_site::Context = site_context();
    static PRESETS: RefCell<HashMap<String, Option<Array>>> = RefCell::new(HashMap::new());
}

/// `$GLOBALS['TYPO3_CONF_VARS']['RTE']['Presets']` loaded with the `YamlFileLoader`.
struct YamlPresets(HashMap<Vec<u8>, String>);

impl PresetLoader for YamlPresets {
    fn load(&self, name: &[u8]) -> Result<Option<Array>, Error> {
        let Some(file) = self.0.get(name) else {
            return Ok(None);
        };
        let cached = PRESETS.with(|cache| cache.borrow().get(file).cloned());
        if let Some(cached) = cached {
            return Ok(cached);
        }
        let loaded = CONTEXT.with(|context| {
            let loader = typo3_site::yaml_loader::YamlFileLoader { context };
            loader
                .load(
                    file,
                    typo3_site::yaml_loader::PROCESS_PLACEHOLDERS
                        | typo3_site::yaml_loader::PROCESS_IMPORTS,
                )
                .map(|array| Some(php_array(&array)))
                .map_err(|error| Error::exception(error.class, error.code, error.message))
        })?;
        PRESETS.with(|cache| cache.borrow_mut().insert(file.clone(), loaded.clone()));
        Ok(loaded)
    }
}

/// The `RTE.` page TSconfig of the pages the recording knows.
struct RecordedRteTsConfig {
    configurations: Vec<Array>,
    pages: HashMap<i64, usize>,
}

impl RtePageTsConfig for RecordedRteTsConfig {
    fn rte_page_ts_config(&self, page_id: i64) -> Result<Array, Error> {
        let index = self
            .pages
            .get(&page_id)
            .ok_or_else(|| Error::unsupported(format!("page TSconfig of page {page_id}")))?;
        Ok(match self.configurations[*index].get(&Key::from("RTE.")) {
            Some(Value::Array(rte)) => rte.clone(),
            _ => Array::new(),
        })
    }
}

fn strings(json: &Json) -> Vec<(String, String)> {
    json.as_object()
        .into_iter()
        .flatten()
        .map(|(key, value)| (key.clone(), value.as_str().unwrap_or_default().to_string()))
        .collect()
}

/// The processor of a recorded run; runs recorded before the RTE data was added get the
/// defaults of TYPO3 (sanitizer disabled, no request).
pub fn processor(environment: &Json, page_ts_config: &Json) -> RteRichtextProcessor {
    let rte = &environment["rte"];
    let context = RequestContext {
        request_host: rte["requestHost"]
            .as_str()
            .map(|host| host.as_bytes().to_vec()),
        project_path: b"/instance".to_vec(),
        lock_root_paths: Vec::new(),
    };
    let mut sanitizers = SanitizerBuilderFactory::with_default_presets(context.clone());
    if rte["htmlSanitizer"].is_object() {
        sanitizers.presets = strings(&rte["htmlSanitizer"]);
    }
    let mut link_service = LinkService::new(Rc::new(NoResources));
    if rte["linkHandler"].is_object() {
        link_service.handlers = strings(&rte["linkHandler"]);
    }
    link_service.default_scheme = rte["defaultScheme"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let presets = YamlPresets(
        strings(&rte["presets"])
            .into_iter()
            .map(|(name, file)| (name.into_bytes(), file))
            .collect(),
    );
    let page_ts = RecordedRteTsConfig {
        configurations: page_ts_config["configurations"]
            .as_array()
            .into_iter()
            .flatten()
            .map(decode_array)
            .collect(),
        pages: page_ts_config["pages"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|pair| {
                (
                    pair[0].as_i64().unwrap_or(0),
                    pair[1].as_u64().unwrap_or(0) as usize,
                )
            })
            .collect(),
    };
    RteRichtextProcessor::new(
        RteEnvironment {
            html_sanitize_rte: rte["htmlSanitizeRte"].as_bool().unwrap_or(false),
            sanitizers,
            link_service,
            broken_link_analysis: None,
        },
        Rc::new(presets),
        Rc::new(page_ts),
    )
}
