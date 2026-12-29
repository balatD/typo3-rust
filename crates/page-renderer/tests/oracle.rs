//! Replays the PageRenderer, AssetCollector/AssetRenderer, meta tag, page title, ordering and
//! system resource results recorded on a real instance by
//! `Build/Scripts/rustFunctionalOracle.sh crates/page-renderer/oracle/PageRendererOracleTest.php`.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use serde_json::Value as Json;
use typo3_core::Environment;
use typo3_page_renderer::asset::AssetRenderer;
use typo3_page_renderer::csp::{Aspect, fetch_resource_hash, resolve_resource_value};
use typo3_page_renderer::javascript::{ImportMaps, compute_import_maps, import_map_bust};
use typo3_page_renderer::meta_tag::MetaTagManagerRegistry;
use typo3_page_renderer::ordering::order_by_dependencies;
use typo3_page_renderer::resource::{LocalStorage, PublicPrefix, VersionNumberInFilename};
use typo3_page_renderer::{
    AssetCollector, ConsumableNonce, CssOptions, Directive, DirectiveHashCollection, DocType,
    Error, FileArgument, JavaScriptModuleInstruction, JsOptions, LabelLoader, Locale, Package,
    PageRenderer, PageTitleProviderManager, Request, ResourceDefinition, SystemResources,
    UriGenerationOptions, UrlConfig,
};
use typo3_php::{Array, Key, Value};

const HASH: &str = "abc123";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repository root")
}

fn fixture() -> Json {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/page-renderer.json"
    );
    serde_json::from_str(&std::fs::read_to_string(path).expect("fixture exists"))
        .expect("valid JSON")
}

fn string(json: &Json) -> String {
    json.as_str().unwrap_or_default().to_string()
}

/// Decodes the typed values of the fixture (`encode()` in the PHP test).
fn value(json: &Json) -> Value {
    match json {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n) => n
            .as_i64()
            .map_or_else(|| Value::Float(n.as_f64().unwrap()), Value::Int),
        Json::String(s) => Value::from(s.as_str()),
        Json::Object(object) => {
            if let Some(float) = object.get("float") {
                return Value::Float(float.as_f64().expect("float"));
            }
            if let Some(pairs) = object.get("array") {
                return Value::Array(array(pairs));
            }
            panic!("unexpected encoded value {json}")
        }
        Json::Array(_) => panic!("unexpected encoded value {json}"),
    }
}

fn array(pairs: &Json) -> Array {
    pairs
        .as_array()
        .expect("pairs")
        .iter()
        .map(|pair| (Key::from(pair[0].as_str().expect("key")), value(&pair[1])))
        .collect()
}

fn typed_array(json: &Json) -> Array {
    match value(json) {
        Value::Array(array) => array,
        other => panic!("expected an array, got {other:?}"),
    }
}

fn php_string(value: Option<&Value>) -> String {
    value
        .map(typo3_page_renderer::util::to_string)
        .unwrap_or_default()
}

/// The modification time the PHP test gave the fixture files, by their paths through the
/// mounts of `setup()`.
fn fixture_mtimes(mtime: u64) -> Mtimes {
    fn walk(path: &Path, mtime: u64, mtimes: &mut HashMap<PathBuf, u64>) {
        for entry in std::fs::read_dir(path).expect("fixture directory") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                walk(&path, mtime, mtimes);
            } else {
                mtimes.insert(path, mtime);
            }
        }
    }
    let oracle = Path::new(env!("CARGO_MANIFEST_DIR")).join("oracle");
    let mut mtimes = HashMap::new();
    walk(&oracle.join("Fixtures/public"), mtime, &mut mtimes);
    walk(
        &root().join("crates/page-renderer/oracle/Extensions"),
        mtime,
        &mut mtimes,
    );
    Arc::new(mtimes)
}

type Mtimes = Arc<HashMap<PathBuf, u64>>;

struct Setup {
    environment: Json,
    packages: Vec<Package>,
    mounts: Vec<(String, PathBuf)>,
    mtimes: Mtimes,
    import_maps: ImportMaps,
    labels: Rc<Labels>,
}

struct Labels(BTreeMap<(String, String), Array>);

impl LabelLoader for Labels {
    fn labels(&self, file_reference: &str, locale: &Locale) -> Array {
        self.0
            .get(&(file_reference.to_string(), locale.name.clone()))
            .cloned()
            .unwrap_or_default()
    }
}

fn setup(fixture: &Json) -> Setup {
    let environment = fixture["environment"].clone();
    let root = root().to_string_lossy().into_owned();
    let mut mounts = vec![(
        "/instance/".to_string(),
        Path::new(env!("CARGO_MANIFEST_DIR")).join("oracle/Fixtures/public"),
    )];
    let mut packages = Vec::new();
    for package in environment["packages"].as_array().expect("packages") {
        let path = string(&package["path"]);
        if path != "/instance/" {
            mounts.push((
                path.clone(),
                PathBuf::from(string(&package["realPath"]).replacen("/repository", &root, 1)),
            ));
        }
        let resources = package["resources"]
            .as_array()
            .expect("resources")
            .iter()
            .map(|definition| {
                let relative_path = string(&definition["relativePath"]);
                let prefix = match &definition["publicPrefix"] {
                    Json::String(prefix) => PublicPrefix::Static(prefix.clone()),
                    Json::Object(dynamic) => match dynamic["dynamic"].as_str() {
                        Some("DefaultPublicPrefix") => PublicPrefix::DefaultPublicPrefix,
                        Some("DefaultPublicFolderPrefix") => {
                            PublicPrefix::DefaultPublicFolderPrefix
                        }
                        Some("DefaultPublicFilePrefix") => PublicPrefix::DefaultPublicFilePrefix,
                        other => panic!("unknown prefix {other:?}"),
                    },
                    _ => PublicPrefix::DefaultPublicFolderPrefix,
                };
                match definition["type"].as_str() {
                    Some("ResourceDefinition") => ResourceDefinition::Private { relative_path },
                    Some("PublicResourceDefinition") => ResourceDefinition::Public {
                        relative_path,
                        prefix,
                        file: false,
                    },
                    Some("PublicFileDefinition") => ResourceDefinition::Public {
                        relative_path,
                        prefix,
                        file: true,
                    },
                    other => panic!("unknown definition {other:?}"),
                }
            })
            .collect();
        packages.push(Package {
            key: string(&package["key"]),
            composer_name: package["composerName"].as_str().map(str::to_string),
            path,
            version: string(&package["version"]),
            resources,
            create_resources_on_the_fly: package["createResourcesOnTheFly"]
                .as_bool()
                .expect("flag"),
            javascript_modules: (!package["javaScriptModules"].is_null())
                .then(|| typed_array(&package["javaScriptModules"])),
        });
    }
    let import_maps: Vec<(String, Array)> = typed_array(&environment["importMaps"])
        .iter()
        .map(|(key, map)| {
            let Value::Array(map) = map else {
                panic!("import map")
            };
            (
                match key {
                    Key::String(s) => String::from_utf8_lossy(s).into_owned(),
                    Key::Int(i) => i.to_string(),
                },
                map.clone(),
            )
        })
        .collect();
    let labels = environment["labels"]
        .as_array()
        .expect("labels")
        .iter()
        .map(|entry| {
            (
                (
                    string(&entry["fileRef"]),
                    Locale::new(entry["locale"].as_str().unwrap()).name,
                ),
                typed_array(&entry["labels"]),
            )
        })
        .collect();
    Setup {
        environment,
        packages,
        mounts,
        mtimes: fixture_mtimes(fixture["environment"]["mtime"].as_u64().expect("mtime")),
        import_maps: Rc::new(import_maps),
        labels: Rc::new(Labels(labels)),
    }
}

fn resources(setup: &Setup, case: &Json) -> SystemResources {
    let project_path = string(&setup.environment["projectPath"]);
    let public_path = if case["layout"] == "composer" {
        format!("{project_path}/public")
    } else {
        project_path.clone()
    };
    let versioned = case["versionNumberInFilename"].as_bool().unwrap_or(false);
    SystemResources {
        environment: Environment {
            project_path,
            public_path,
            mounts: setup.mounts.clone(),
            mtimes: setup.mtimes.clone(),
        },
        packages: setup.packages.clone(),
        files: Default::default(),
        storages: setup.environment["storages"]
            .as_array()
            .expect("storages")
            .iter()
            .map(|storage| LocalStorage {
                uid: storage["uid"].as_i64().expect("uid"),
                base_path: string(&storage["basePath"]),
                relative: storage["pathType"] == "relative",
                public: storage["public"].as_bool().unwrap_or(false),
            })
            .collect(),
        fileadmin_dir: string(&setup.environment["fileadminDir"]),
        version_number_in_filename: VersionNumberInFilename {
            frontend: versioned,
            backend: versioned,
        },
    }
}

fn request(json: &Json) -> Option<Request> {
    if json.is_null() {
        return None;
    }
    let typoscript = match &json["typoscript"] {
        Json::Null => None,
        Json::Object(config) => Some(UrlConfig {
            abs_ref_prefix: config.get("absRefPrefix").map(string).unwrap_or_default(),
            force_absolute_urls: config.get("forceAbsoluteUrls").is_some_and(|value| {
                let value = string(value);
                !value.is_empty() && value != "0"
            }),
        }),
        Json::Array(_) => Some(UrlConfig::default()),
        other => panic!("unexpected typoscript {other}"),
    };
    Some(Request {
        site_path: string(&json["sitePath"]),
        site_url: string(&json["siteUrl"]),
        typoscript,
    })
}

fn exception(error: &Error) -> Json {
    serde_json::json!({"class": error.class, "code": error.code})
}

fn nonce_counts(nonce: Option<&ConsumableNonce>) -> Json {
    match nonce {
        None => Json::Null,
        Some(nonce) => serde_json::json!({
            "inlineScript": nonce.count_inline(Some(Aspect::Directive(Directive::ScriptSrcElem))),
            "inlineStyle": nonce.count_inline(Some(Aspect::Directive(Directive::StyleSrcElem))),
            "staticScript": nonce.count_static(Some(Aspect::Directive(Directive::ScriptSrcElem))),
            "staticStyle": nonce.count_static(Some(Aspect::Directive(Directive::StyleSrcElem))),
            "total": nonce.count(),
        }),
    }
}

fn hashes_json(hashes: &DirectiveHashCollection) -> Json {
    let entries = hashes.entries();
    if entries.is_empty() {
        return Json::Array(Vec::new());
    }
    let mut object = serde_json::Map::new();
    for (kind, directives) in entries {
        let mut inner = serde_json::Map::new();
        for (directive, values) in directives {
            inner.insert(
                directive.into(),
                Json::Array(values.into_iter().map(Json::String).collect()),
            );
        }
        object.insert(kind.into(), Json::Object(inner));
    }
    Json::Object(object)
}

/// Named arguments of an op, with PHP truthiness and string conversion.
struct Arguments(Array);

impl Arguments {
    fn get(&self, name: &str) -> Option<&Value> {
        self.0.get(&Key::from(name))
    }

    fn string(&self, name: &str) -> String {
        php_string(self.get(name))
    }

    fn string_or(&self, name: &str, default: &str) -> String {
        self.get(name)
            .map_or_else(|| default.to_string(), |value| php_string(Some(value)))
    }

    fn bool(&self, name: &str) -> bool {
        self.get(name).is_some_and(Value::to_bool)
    }

    fn array(&self, name: &str) -> Array {
        match self.get(name) {
            Some(Value::Array(array)) => array.clone(),
            _ => Array::new(),
        }
    }

    fn file(&self, resources: &SystemResources) -> typo3_page_renderer::Result<FileArgument> {
        match self.get("file") {
            Some(Value::Array(resource)) => {
                let identifier = php_string(resource.get(&Key::from("@resource")));
                resources
                    .create_resource(&identifier)
                    .map(FileArgument::Resource)
            }
            other => Ok(FileArgument::Identifier(php_string(other))),
        }
    }

    fn js_options(&self) -> JsOptions {
        JsOptions {
            mime_type: match self.get("type") {
                Some(Value::Null) => None,
                other => Some(php_string(other)),
            },
            force_on_top: self.bool("forceOnTop"),
            all_wrap: self.string("allWrap"),
            split_char: self.string_or("splitChar", "|"),
            async_: self.bool("async"),
            integrity: self.string("integrity"),
            defer: self.bool("defer"),
            crossorigin: self.string("crossorigin"),
            nomodule: self.bool("nomodule"),
            tag_attributes: self.array("tagAttributes"),
        }
    }

    fn css_options(&self) -> CssOptions {
        CssOptions {
            rel: self.string_or("rel", "stylesheet"),
            media: self.string_or("media", "all"),
            title: self.string("title"),
            force_on_top: self.bool("forceOnTop"),
            all_wrap: self.string("allWrap"),
            split_char: self.string_or("splitChar", "|"),
            inline: self.bool("inline"),
            tag_attributes: self.array("tagAttributes"),
            integrity: self.string("integrity"),
            crossorigin: self.string("crossorigin"),
        }
    }
}

fn doc_type(name: &str) -> DocType {
    match name {
        "html5" => DocType::Html5,
        "xhtmlStrict" => DocType::XhtmlStrict,
        "xhtml11" => DocType::Xhtml11,
        "xhtmlTransitional" => DocType::XhtmlTransitional,
        "xhtmlBasic" => DocType::XhtmlBasic,
        "xhtmlRdfa10" => DocType::XhtmlRdfa10,
        "none" => DocType::None,
        other => panic!("unknown doc type {other}"),
    }
}

fn apply(renderer: &mut PageRenderer, op: &Value) -> typo3_page_renderer::Result<()> {
    let Value::Array(op) = op else { panic!("op") };
    let target = php_string(op.get(&Key::Int(0)));
    let method = php_string(op.get(&Key::Int(1)));
    let arguments = Arguments(match op.get(&Key::Int(2)) {
        Some(Value::Array(arguments)) => arguments.clone(),
        _ => Array::new(),
    });
    let resources = Rc::new(renderer.resources().clone());
    match (target.as_str(), method.as_str()) {
        ("page", "setLanguage") => renderer.set_language(Locale::new(&arguments.string("locale"))),
        ("page", "setDocType") => renderer.set_doc_type(doc_type(&arguments.string("docType"))),
        ("page", "setNonce") => renderer.set_nonce(match arguments.get("nonce") {
            Some(Value::Null) | None => None,
            value => Some(ConsumableNonce::new(php_string(value))),
        }),
        ("page", "setTitle") => renderer.set_title(&arguments.string("title")),
        ("page", "setXmlPrologAndDocType") => {
            renderer.set_xml_prolog_and_doc_type(&arguments.string("xmlPrologAndDocType"))
        }
        ("page", "setHtmlTag") => renderer.set_html_tag(&arguments.string("htmlTag")),
        ("page", "setHeadTag") => renderer.set_head_tag(&arguments.string("headTag")),
        ("page", "setFavIcon") => renderer.set_fav_icon(&arguments.string("favIcon")),
        ("page", "setIconMimeType") => {
            renderer.set_icon_mime_type(&arguments.string("iconMimeType"))
        }
        ("page", "setTemplateFile") => renderer.set_template_file(&arguments.string("file")),
        ("page", "setBodyContent") => renderer.set_body_content(&arguments.string("content")),
        ("page", "addBodyContent") => renderer.add_body_content(&arguments.string("content")),
        ("page", "setApplyNonceHint") => {
            renderer.set_apply_nonce_hint(arguments.bool("applyNonceHint"))
        }
        ("page", "enableMoveJsFromHeaderToFooter") => {
            renderer.enable_move_js_from_header_to_footer()
        }
        ("page", "disableMoveJsFromHeaderToFooter") => {
            renderer.disable_move_js_from_header_to_footer()
        }
        ("page", "setMetaTag") => renderer.set_meta_tag(
            &arguments.string("type"),
            &arguments.string("name"),
            &arguments.string("content"),
            &arguments.array("subProperties"),
            arguments.get("replace").is_none_or(Value::to_bool),
        )?,
        ("page", "addInlineComment") => renderer.add_inline_comment(&arguments.string("comment")),
        ("page", "addHeaderData") => renderer.add_header_data(&arguments.string("data")),
        ("page", "addFooterData") => renderer.add_footer_data(&arguments.string("data")),
        ("page", "addJsLibrary") => renderer.add_js_library(
            &arguments.string("name"),
            arguments.file(&resources)?,
            arguments.js_options(),
        )?,
        ("page", "addJsFooterLibrary") => renderer.add_js_footer_library(
            &arguments.string("name"),
            arguments.file(&resources)?,
            arguments.js_options(),
        )?,
        ("page", "addJsFile") => {
            renderer.add_js_file(arguments.file(&resources)?, arguments.js_options())?
        }
        ("page", "addJsFooterFile") => {
            renderer.add_js_footer_file(arguments.file(&resources)?, arguments.js_options())?
        }
        ("page", "addJsInlineCode") => renderer.add_js_inline_code(
            &arguments.string("name"),
            &arguments.string("block"),
            arguments.bool("forceOnTop"),
            arguments.bool("csp"),
        ),
        ("page", "addJsFooterInlineCode") => renderer.add_js_footer_inline_code(
            &arguments.string("name"),
            &arguments.string("block"),
            arguments.bool("forceOnTop"),
            arguments.bool("csp"),
        ),
        ("page", "addCssFile") => {
            renderer.add_css_file(arguments.file(&resources)?, arguments.css_options())?
        }
        ("page", "addCssLibrary") => {
            renderer.add_css_library(arguments.file(&resources)?, arguments.css_options())?
        }
        ("page", "addCssInlineBlock") => renderer.add_css_inline_block(
            &arguments.string("name"),
            &arguments.string("block"),
            arguments.bool("forceOnTop"),
            arguments.bool("csp"),
        ),
        ("page", "loadJavaScriptModule") => {
            renderer.load_java_script_module(&arguments.string("specifier"))?
        }
        ("page", "addInlineLanguageLabel") => renderer.add_inline_language_label(
            &arguments.string("key"),
            arguments.get("value").cloned().unwrap_or(Value::Null),
        ),
        ("page", "addInlineLanguageLabelArray") => {
            renderer.add_inline_language_label_array(&arguments.array("array"))
        }
        ("page", "addInlineLanguageLabelFile") => renderer.add_inline_language_label_file(
            &arguments.string("fileRef"),
            &arguments.string("selectionPrefix"),
            &arguments.string("stripFromSelectionName"),
        ),
        ("page", "addInlineSetting") => {
            let namespace = arguments
                .get("namespace")
                .filter(|value| !value.is_null())
                .map(|value| php_string(Some(value)));
            renderer.add_inline_setting(
                namespace.as_deref(),
                &arguments.string("key"),
                arguments.get("value").cloned().unwrap_or(Value::Null),
            )?
        }
        ("page", "addInlineSettingArray") => {
            let namespace = arguments
                .get("namespace")
                .filter(|value| !value.is_null())
                .map(|value| php_string(Some(value)));
            renderer.add_inline_setting_array(namespace.as_deref(), &arguments.array("array"))?
        }
        ("js", "addJavaScriptModuleInstruction") => {
            let name = arguments.string("name");
            let mut instruction = match arguments.get("flags") {
                Some(Value::Int(flags)) => JavaScriptModuleInstruction::new(&name, *flags),
                _ => JavaScriptModuleInstruction::create(
                    &name,
                    arguments
                        .get("exportName")
                        .map(|value| php_string(Some(value)))
                        .as_deref(),
                ),
            };
            for item in arguments.array("items").values() {
                let Value::Array(item) = item else {
                    panic!("item")
                };
                let parts: Vec<Value> = item.values().cloned().collect();
                match php_string(parts.first()).as_str() {
                    "assign" => {
                        let Value::Array(assignments) = &parts[1] else {
                            panic!("assignments")
                        };
                        instruction.assign(assignments.clone());
                    }
                    "invoke" => {
                        let method = parts
                            .get(1)
                            .filter(|value| !value.is_null())
                            .map(|value| php_string(Some(value)));
                        instruction
                            .invoke(method.as_deref(), parts.iter().skip(2).cloned().collect());
                    }
                    "instance" => {
                        instruction.instance(parts.iter().skip(1).cloned().collect());
                    }
                    other => panic!("unknown item {other}"),
                }
            }
            let flags: Vec<i64> = arguments
                .array("addFlags")
                .values()
                .map(|value| php_string(Some(value)).parse().unwrap())
                .collect();
            instruction.add_flags(&flags);
            renderer.add_java_script_module_instruction(instruction)?;
        }
        ("js", "addGlobalAssignment") => renderer
            .java_script_renderer_mut()
            .add_global_assignment(arguments.array("payload")),
        ("js", "includeTaggedImports") => renderer
            .java_script_renderer_mut()
            .import_map_mut()
            .include_tagged_imports(&arguments.string("tag")),
        ("assets", method) => apply_asset(&mut renderer.asset_collector, method, &arguments),
        ("meta", "registerManager") => {
            let before = arguments.get("before").map(list);
            let after = list(arguments.get("after").unwrap_or(&Value::Null));
            let before = before.unwrap_or_else(|| vec!["generic".to_string()]);
            let before: Vec<&str> = before.iter().map(String::as_str).collect();
            let after: Vec<&str> = after.iter().map(String::as_str).collect();
            renderer.meta_tags.register_manager(
                &arguments.string("name"),
                &arguments.string("className"),
                &before,
                &after,
            );
        }
        ("meta", "removeAllManagers") => renderer.meta_tags.remove_all_managers(),
        ("meta", "addProperty") => {
            let property = arguments.string("property");
            let content = arguments.string("content");
            let sub_properties = arguments.array("subProperties");
            let replace = arguments.bool("replace");
            let kind = arguments.string("type");
            renderer
                .meta_tags
                .with_manager_for_property(&property, |manager| {
                    manager.add_property(&property, &content, &sub_properties, replace, &kind)
                })??;
        }
        ("meta", "removeProperty") => {
            let property = arguments.string("property");
            let kind = arguments.string("type");
            renderer
                .meta_tags
                .with_manager_for_property(&property, |manager| {
                    manager.remove_property(&property, &kind)
                })?;
        }
        ("meta", "removeAllProperties") => {
            renderer
                .meta_tags
                .with_manager_for_property(&arguments.string("property"), |manager| {
                    manager.remove_all_properties()
                })?;
        }
        (target, method) => panic!("unknown op {target}::{method}"),
    }
    Ok(())
}

fn list(value: &Value) -> Vec<String> {
    match value {
        Value::Array(array) => array
            .values()
            .map(|value| php_string(Some(value)))
            .collect(),
        _ => Vec::new(),
    }
}

fn apply_asset(collector: &mut AssetCollector, method: &str, arguments: &Arguments) {
    let identifier = arguments.string("identifier");
    let source = arguments.string("source");
    let attributes = arguments.array("attributes");
    let options = arguments.array("options");
    match method {
        "addJavaScript" => collector.add_java_script(&identifier, &source, &attributes, &options),
        "addInlineJavaScript" => {
            collector.add_inline_java_script(&identifier, &source, &attributes, &options)
        }
        "addStyleSheet" => collector.add_style_sheet(&identifier, &source, &attributes, &options),
        "addInlineStyleSheet" => {
            collector.add_inline_style_sheet(&identifier, &source, &attributes, &options)
        }
        "addJavaScriptModule" => collector.add_java_script_module(&identifier),
        other => panic!("unknown asset method {other}"),
    }
}

/// Positional asset collector calls of the "assets" cases.
fn apply_positional_asset(collector: &mut AssetCollector, op: &Value) {
    let Value::Array(op) = op else { panic!("op") };
    let method = php_string(op.get(&Key::Int(0)));
    let Some(Value::Array(arguments)) = op.get(&Key::Int(1)) else {
        panic!("arguments")
    };
    let argument = |i: i64| arguments.get(&Key::Int(i)).cloned().unwrap_or(Value::Null);
    let as_array = |value: Value| match value {
        Value::Array(array) => array,
        _ => Array::new(),
    };
    let first = php_string(Some(&argument(0)));
    match method.as_str() {
        "addJavaScript" => collector.add_java_script(
            &first,
            &php_string(Some(&argument(1))),
            &as_array(argument(2)),
            &as_array(argument(3)),
        ),
        "addInlineJavaScript" => collector.add_inline_java_script(
            &first,
            &php_string(Some(&argument(1))),
            &as_array(argument(2)),
            &as_array(argument(3)),
        ),
        "addStyleSheet" => collector.add_style_sheet(
            &first,
            &php_string(Some(&argument(1))),
            &as_array(argument(2)),
            &as_array(argument(3)),
        ),
        "addInlineStyleSheet" => collector.add_inline_style_sheet(
            &first,
            &php_string(Some(&argument(1))),
            &as_array(argument(2)),
            &as_array(argument(3)),
        ),
        "addMedia" => collector.add_media(&first, &as_array(argument(1))),
        "addJavaScriptModule" => collector.add_java_script_module(&first),
        "removeJavaScript" => collector.remove_java_script(&first),
        "removeInlineJavaScript" => collector.remove_inline_java_script(&first),
        "removeStyleSheet" => collector.remove_style_sheet(&first),
        "removeInlineStyleSheet" => collector.remove_inline_style_sheet(&first),
        "removeMedia" => collector.remove_media(&first),
        other => panic!("unknown asset method {other}"),
    }
}

fn encode(value: &Value) -> Json {
    match value {
        Value::Null => Json::Null,
        Value::Bool(b) => Json::Bool(*b),
        Value::Int(i) => Json::from(*i),
        Value::Float(f) => serde_json::json!({"float": f}),
        Value::String(s) => Json::String(String::from_utf8_lossy(s).into_owned()),
        Value::Array(array) => serde_json::json!({"array": array
            .iter()
            .map(|(key, value)| serde_json::json!([match key {
                Key::Int(i) => i.to_string(),
                Key::String(s) => String::from_utf8_lossy(s).into_owned(),
            }, encode(value)]))
            .collect::<Vec<_>>()}),
        Value::Object(_) => panic!("objects are not recorded"),
    }
}

fn new_renderer(setup: &Setup, resources: &Rc<SystemResources>) -> PageRenderer {
    let mut renderer = PageRenderer::new(
        resources.clone(),
        setup.import_maps.clone(),
        MetaTagManagerRegistry::with_default_managers(true),
    )
    .expect("the generator meta tag is accepted");
    renderer.set_label_loader(setup.labels.clone());
    renderer
}

fn run_page_case(setup: &Setup, case: &Json) -> Json {
    let resources = Rc::new(resources(setup, case));
    let request = request(&case["request"]).expect("page cases have a request");
    let mut renderer = new_renderer(setup, &resources);
    renderer.set_nonce(case["nonce"].as_str().map(ConsumableNonce::new));
    let ops = typed_array(&case["ops"]);
    let after = case.get("after").map(typed_array).unwrap_or_default();
    let mut result = serde_json::Map::new();
    let mut step = "ops";
    let outcome = (|| -> typo3_page_renderer::Result<()> {
        for op in ops.values() {
            apply(&mut renderer, op)?;
        }
        step = "render";
        match case["mode"].as_str().unwrap_or("render") {
            "render" | "frontend" => {
                result.insert("html".into(), renderer.render(&request)?.into());
            }
            "twice" => {
                result.insert("html".into(), renderer.render(&request)?.into());
                step = "after";
                for op in after.values() {
                    apply(&mut renderer, op)?;
                }
                step = "render2";
                result.insert("html2".into(), renderer.render(&request)?.into());
            }
            "uncached" => {
                let cached = renderer.render_page_with_uncached_objects(HASH)?;
                result.insert("html".into(), cached.clone().into());
                step = "after";
                for op in after.values() {
                    apply(&mut renderer, op)?;
                }
                step = "render2";
                let html = renderer
                    .render_java_script_and_css_for_processing_of_uncached_content_objects(
                        &request,
                        &cached,
                        HASH,
                        &mut typo3_page_renderer::NoHooks,
                    )?;
                result.insert("html2".into(), html.into());
            }
            "state" => {
                let state = renderer.state();
                let collector = renderer.asset_collector.clone();
                let nonce = renderer.nonce().cloned();
                let mut restored = new_renderer(setup, &resources);
                restored.asset_collector = collector;
                restored.update_state(state);
                restored.set_nonce(nonce);
                renderer = restored;
                step = "after";
                for op in after.values() {
                    apply(&mut renderer, op)?;
                }
                step = "render2";
                result.insert("html".into(), renderer.render(&request)?.into());
            }
            other => panic!("unknown mode {other}"),
        }
        Ok(())
    })();
    if let Err(error) = outcome {
        result.insert("exception".into(), exception(&error));
        result.insert("step".into(), step.into());
    }
    result.insert("nonce".into(), nonce_counts(renderer.nonce()));
    result.insert("hashes".into(), hashes_json(&renderer.hashes));
    Json::Object(result)
}

fn run_assets_case(setup: &Setup, case: &Json) -> Json {
    let resources = resources(setup, case);
    let request = request(&case["request"]);
    let mut collector = AssetCollector::new();
    for op in typed_array(&case["ops"]).values() {
        apply_positional_asset(&mut collector, op);
    }
    let mut nonce = case["nonce"].as_str().map(ConsumableNonce::new);
    let mut hashes = DirectiveHashCollection::new();
    let ending_slash = case["endingSlash"].as_str().unwrap_or("").to_string();
    let mut result = serde_json::Map::new();
    {
        let mut renderer = AssetRenderer {
            collector: &collector,
            resources: &resources,
            request: request.as_ref(),
            hashes: &mut hashes,
        };
        let outcome = |rendered: typo3_page_renderer::Result<String>| match rendered {
            Ok(html) => serde_json::json!({"html": html}),
            Err(error) => serde_json::json!({"exception": exception(&error)}),
        };
        let mut calls = Vec::new();
        for priority in [false, true] {
            calls.push(outcome(Ok(
                renderer.render_inline_java_script(priority, nonce.as_mut())
            )));
        }
        result.insert(
            "inlineJavaScript".into(),
            Json::Array(std::mem::take(&mut calls)),
        );
        for priority in [false, true] {
            calls.push(outcome(
                renderer.render_java_script(priority, nonce.as_mut()),
            ));
        }
        result.insert("javaScript".into(), Json::Array(std::mem::take(&mut calls)));
        for priority in [false, true] {
            calls.push(outcome(Ok(
                renderer.render_inline_style_sheets(priority, nonce.as_mut())
            )));
        }
        result.insert(
            "inlineStyleSheets".into(),
            Json::Array(std::mem::take(&mut calls)),
        );
        for priority in [false, true] {
            calls.push(outcome(renderer.render_style_sheets(
                priority,
                &ending_slash,
                nonce.as_mut(),
            )));
        }
        result.insert("styleSheets".into(), Json::Array(calls));
    }
    let media: Array = collector
        .media()
        .iter()
        .map(|(file, information)| (file.as_str(), Value::Array(information.clone())))
        .collect();
    result.insert("media".into(), encode(&Value::Array(media)));
    result.insert(
        "javaScriptModules".into(),
        Json::Array(
            collector
                .java_script_modules()
                .into_iter()
                .map(Json::String)
                .collect(),
        ),
    );
    result.insert(
        "has".into(),
        serde_json::json!({
            "javaScript": collector.has_java_script("file1"),
            "inlineJavaScript": collector.has_inline_java_script("identifier_1"),
            "styleSheet": collector.has_style_sheet("file1"),
            "inlineStyleSheet": collector.has_inline_style_sheet("identifier_1"),
            "media": collector.has_media("fileadmin/foo.png"),
        }),
    );
    result.insert("nonce".into(), nonce_counts(nonce.as_ref()));
    result.insert("hashes".into(), hashes_json(&hashes));
    Json::Object(result)
}

fn run_resource_case(setup: &Setup, case: &Json) -> Json {
    let resources = resources(setup, case);
    let request = request(&case["request"]);
    let identifier = string(&case["identifier"]);
    let mut result = serde_json::Map::new();
    result.insert(
        "resource".into(),
        match resources.create_resource(&identifier) {
            Ok(resource) => {
                serde_json::json!({"string": resource.to_string(), "class": resource.class_name()})
            }
            Err(error) => serde_json::json!({"exception": exception(&error)}),
        },
    );
    let options = match &case["options"] {
        Json::Null => UriGenerationOptions::default(),
        Json::Object(options) => UriGenerationOptions {
            uri_prefix: options.get("uriPrefix").map(string),
            absolute_uri: options
                .get("absoluteUri")
                .and_then(Json::as_bool)
                .unwrap_or(false),
            cache_busting: options
                .get("cacheBusting")
                .and_then(Json::as_bool)
                .unwrap_or(true),
        },
        other => panic!("unexpected options {other}"),
    };
    let uri = resources
        .create_public_resource(&identifier)
        .and_then(|resource| resources.generate_uri(&resource, request.as_ref(), &options));
    result.insert(
        "uri".into(),
        match uri {
            Ok(uri) => serde_json::json!({"string": uri}),
            Err(error) => serde_json::json!({"exception": exception(&error)}),
        },
    );
    if !identifier.contains("//") && !identifier.starts_with("URI:") {
        let hash = resolve_resource_value(&resources, &identifier).map(|resource| {
            resource
                .and_then(|resource| fetch_resource_hash(&resources, &resource))
                .map(|hash| hash.export())
        });
        result.insert(
            "hash".into(),
            match hash {
                Ok(hash) => serde_json::json!({"string": hash}),
                Err(error) => serde_json::json!({"exception": exception(&error)}),
            },
        );
    }
    Json::Object(result)
}

fn run_meta_tag_registry_case(case: &Json) -> Json {
    let mut registry = MetaTagManagerRegistry::new();
    for registration in case["registrations"].as_array().expect("registrations") {
        let names = |json: &Json| {
            json.as_array()
                .expect("list")
                .iter()
                .map(string)
                .collect::<Vec<_>>()
        };
        let before = names(&registration[2]);
        let after = names(&registration[3]);
        registry.register_manager(
            &string(&registration[0]),
            &string(&registration[1]),
            &before.iter().map(String::as_str).collect::<Vec<_>>(),
            &after.iter().map(String::as_str).collect::<Vec<_>>(),
        );
    }
    let outcome = (|| -> typo3_page_renderer::Result<Json> {
        let managers: Vec<Json> = registry
            .all_managers()?
            .into_iter()
            .map(|(name, class)| {
                let name = match name {
                    Key::Int(i) => i.to_string(),
                    Key::String(s) => String::from_utf8_lossy(&s).into_owned(),
                };
                serde_json::json!([name, class])
            })
            .collect();
        let mut properties = Vec::new();
        for property in case["properties"].as_array().expect("properties") {
            properties.push(Json::String(
                registry.manager_class_for_property(property.as_str().unwrap())?,
            ));
        }
        Ok(serde_json::json!({"managers": managers, "properties": properties}))
    })();
    outcome.unwrap_or_else(|error| serde_json::json!({"exception": exception(&error)}))
}

fn run_ordering_case(case: &Json) -> Json {
    match order_by_dependencies(&typed_array(&case["items"])) {
        Ok(order) => serde_json::json!({"order": order.iter().map(|key| match key {
            Key::Int(i) => i.to_string(),
            Key::String(s) => String::from_utf8_lossy(s).into_owned(),
        }).collect::<Vec<_>>()}),
        Err(error) => serde_json::json!({"exception": exception(&error)}),
    }
}

fn run_page_title_case(case: &Json) -> Json {
    let mut manager = PageTitleProviderManager::new(true);
    manager.record_title = string(&case["recordTitle"]);
    let cache = case.get("cache").map(typed_array).unwrap_or_default();
    manager.set_page_title_cache(
        cache
            .iter()
            .map(|(key, value)| (php_key(key), php_string(Some(value))))
            .collect(),
    );
    match manager.title(
        &typed_array(&case["config"]),
        &typed_array(&case["pageRecord"]),
    ) {
        Ok(title) => {
            let cache: Array = manager
                .page_title_cache()
                .iter()
                .map(|(class, title)| (class.as_str(), title.as_str()))
                .collect();
            serde_json::json!({"title": title, "cache": encode(&Value::Array(cache))})
        }
        Err(error) => serde_json::json!({"exception": exception(&error)}),
    }
}

fn php_key(key: &Key) -> String {
    match key {
        Key::Int(i) => i.to_string(),
        Key::String(s) => String::from_utf8_lossy(s).into_owned(),
    }
}

/// Compares like PHPUnit's `assertSame()` on the decoded JSON, reporting the first differences.
#[test]
fn page_renderer_matches_the_oracle() {
    let fixture = fixture();
    let setup = setup(&fixture);
    let mut failures: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut counts: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for case in fixture["cases"].as_array().expect("cases") {
        let kind = string(&case["kind"]);
        let actual = match kind.as_str() {
            "page" => run_page_case(&setup, case),
            "assets" => run_assets_case(&setup, case),
            "resource" => run_resource_case(&setup, case),
            "metaTagRegistry" => run_meta_tag_registry_case(case),
            "ordering" => run_ordering_case(case),
            "pageTitle" => run_page_title_case(case),
            other => panic!("unknown kind {other}"),
        };
        let count = counts.entry(kind.clone()).or_default();
        count.0 += 1;
        if actual == case["result"] {
            count.1 += 1;
        } else {
            failures.entry(kind).or_default().push(format!(
                "{}\n  expected: {}\n  actual:   {}",
                string(&case["name"]),
                case["result"],
                actual
            ));
        }
    }
    for (kind, (total, passed)) in &counts {
        eprintln!("{kind}: {passed}/{total}");
    }
    let report: Vec<String> = failures
        .values()
        .flat_map(|list| list.iter().take(5).cloned())
        .collect();
    assert!(
        failures.is_empty(),
        "{} failing cases, first ones:\n{}",
        failures.values().map(Vec::len).sum::<usize>(),
        report.join("\n")
    );
}

/// The import maps computed by the port equal the recorded ones; entries of recursively
/// imported folders are compared as sets, since PHP lists them in `readdir()` order.
#[test]
fn import_maps_are_computed_like_upstream() {
    let fixture = fixture();
    let setup = setup(&fixture);
    let resources = resources(&setup, &Json::Null);
    let hex = |name: &str| {
        let text = string(&setup.environment[name]);
        (0..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
            .collect::<Vec<u8>>()
    };
    let mut resources = resources;
    resources.environment.project_path = String::from_utf8(hex("projectPathHex")).unwrap();
    let bust = import_map_bust(&resources, &hex("encryptionKeyHex"), None);
    resources.environment.project_path = string(&setup.environment["projectPath"]);
    let computed = compute_import_maps(&resources, Some(&bust));
    let sorted = |maps: &[(String, Array)]| -> Vec<(String, Json)> {
        maps.iter()
            .map(|(key, map)| {
                let mut entries: Vec<(String, String)> = match map.get(&Key::from("imports")) {
                    Some(Value::Array(imports)) => imports
                        .iter()
                        .map(|(k, v)| (php_key(k), php_string(Some(v))))
                        .collect(),
                    _ => Vec::new(),
                };
                entries.sort();
                let mut rest = map.clone();
                rest.remove(&Key::from("imports"));
                (
                    key.clone(),
                    serde_json::json!({"imports": entries, "rest": encode(&Value::Array(rest))}),
                )
            })
            .collect()
    };
    assert_eq!(sorted(&computed), sorted(&setup.import_maps));
}
