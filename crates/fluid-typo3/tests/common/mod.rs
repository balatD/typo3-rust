//! The instance of the functional oracle in Rust: environment, packages, TCA, database, site,
//! localization and resources, and the services and requests of its contexts.

#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use indexmap::IndexMap;
use serde_json::{Value as Json, json};
use typo3_core::{Environment, Package, PackageManager, Tca};
use typo3_database::{Connection, Row, Value as DatabaseValue};
use typo3_fluid::Exception;
use typo3_fluid_typo3::context::{FrontendTypoScript, ROUTE_NOT_FOUND_EXCEPTION};
use typo3_fluid_typo3::date::PhpDateTime;
use typo3_fluid_typo3::icon::{
    IconConfiguration, IconFactory, IconFactoryConfiguration, IconOptions, IconProvider,
    IconRegistry,
};
use typo3_fluid_typo3::link::{RoutingEnvironment, RoutingLinkFactory};
use typo3_fluid_typo3::messaging::FlashMessageService;
use typo3_fluid_typo3::{
    ApplicationType, BackendUriBuilder, BackendUser, Configuration, FrontendUser, NormalizedParams,
    Request, Services,
};
use typo3_page_renderer::{
    ConsumableNonce, MetaTagManagerRegistry, Package as ResourcePackage, PageRenderer,
    PageTitleProviderManager, SystemResources,
};
use typo3_php::{Array, Key, Value};
use typo3_site::{SetRegistry, SiteConfiguration, Sites};

pub fn repository_root() -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

/// Loads a recording and gives the files it links with a `?<mtime>` version suffix the
/// modification time they had when it was made; a fresh checkout has other times.
pub fn fixture(name: &str) -> Json {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let recording = std::fs::read_to_string(manifest.join("tests/fixtures").join(name))
        .expect("fixture exists");
    restore_recorded_mtimes(
        &recording,
        &[
            (
                "typo3/sysext/",
                PathBuf::from(repository_root()).join("typo3/sysext"),
            ),
            (
                "typo3conf/ext/rust_oracle_fluid/",
                manifest.join("oracle/Extensions/rust_oracle_fluid"),
            ),
        ],
    );
    serde_json::from_str(&recording).expect("JSON")
}

fn restore_recorded_mtimes(recording: &str, directories: &[(&str, PathBuf)]) {
    let mut recording = recording.to_string();
    while recording.contains("\\/") {
        recording = recording.replace("\\/", "/");
    }
    let link =
        regex::Regex::new(r"((?:typo3/sysext|typo3conf/ext)/[A-Za-z0-9_./-]+)\?([0-9]{10})\b")
            .expect("valid pattern");
    let mtimes: std::collections::BTreeMap<&str, u64> = link
        .captures_iter(&recording)
        .map(|captures| {
            let path = captures.get(1).expect("path").as_str();
            (path, captures[2].parse().expect("mtime"))
        })
        .collect();
    for (path, mtime) in mtimes {
        let Some(file) = directories.iter().find_map(|(prefix, directory)| {
            path.strip_prefix(prefix).map(|rest| directory.join(rest))
        }) else {
            continue;
        };
        if let Ok(file) = std::fs::OpenOptions::new().write(true).open(file) {
            file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(mtime))
                .expect("set mtime");
        }
    }
}

pub fn string(value: &Json) -> String {
    value
        .as_str()
        .unwrap_or_else(|| panic!("not a string: {value}"))
        .to_string()
}

/// A raw JSON value of the fixture (TCA, configuration) as PHP value.
pub fn raw_value(json: &Json) -> Value {
    typo3_fluid_typo3::php::json_to_value(json)
}

/// A value the oracle encoded with `encode()`.
pub fn decode(json: &Json) -> Value {
    match json {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n) => n
            .as_i64()
            .map(Value::Int)
            .unwrap_or_else(|| Value::Float(n.as_f64().unwrap())),
        Json::String(s) => Value::from(s.as_str()),
        Json::Array(list) => Value::Array(list.iter().map(decode).collect()),
        Json::Object(object) => {
            if let Some(float) = object.get("__float") {
                return Value::Float(float.as_f64().unwrap());
            }
            if object.contains_key("__array") {
                return Value::Array(Array::new());
            }
            if let Some(pairs) = object.get("__pairs") {
                let mut array = Array::new();
                for pair in pairs.as_array().unwrap() {
                    let key = match &pair[0] {
                        Json::Number(n) => Key::Int(n.as_i64().unwrap()),
                        other => Key::from(string(other).as_str()),
                    };
                    array.insert(key, decode(&pair[1]));
                }
                return Value::Array(array);
            }
            let class = string(&object["__class"]);
            if class == "DateTime" || class == "DateTimeImmutable" {
                let zone = typo3_fluid_typo3::date::timezone(&string(&object["timezone"]))
                    .expect("supported time zone");
                return Value::object(PhpDateTime::new(
                    object["timestamp"].as_i64().unwrap(),
                    zone,
                    class == "DateTimeImmutable",
                ));
            }
            panic!("cannot decode {json}")
        }
    }
}

/// The JSON `encode()` makes of a value.
pub fn encode(value: &Value) -> Json {
    match value {
        Value::Null => Json::Null,
        Value::Bool(b) => json!(b),
        Value::Int(i) => json!(i),
        Value::Float(f) => json!({"__float": f}),
        Value::String(s) => json!(String::from_utf8_lossy(s)),
        Value::Array(array) => {
            if array.is_empty() {
                return json!({"__array": []});
            }
            if typo3_php::standard::array_is_list(array) {
                return Json::Array(array.values().map(encode).collect());
            }
            let pairs: Vec<Json> = array
                .iter()
                .map(|(key, value)| {
                    let key = match key {
                        Key::Int(i) => json!(i),
                        Key::String(s) => json!(String::from_utf8_lossy(s)),
                    };
                    json!([key, encode(value)])
                })
                .collect();
            json!({"__pairs": pairs})
        }
        Value::Object(object) => {
            json!({"__class": object.class_name(), "string": object.to_php_string().map(|s| String::from_utf8_lossy(&s).into_owned())})
        }
    }
}

fn path<'a>(json: &'a Json, keys: &[&str]) -> &'a Json {
    keys.iter().fold(json, |json, key| &json[*key])
}

/// The instance the oracle recorded, shared by all cases.
pub struct Instance {
    pub environment: Environment,
    pub packages: PackageManager,
    pub tca: Rc<Tca>,
    pub tca_tables: Vec<String>,
    pub registry: IconRegistry,
    pub localization: Rc<typo3_localization::Localization>,
    pub resources: Rc<SystemResources>,
    pub connection: Rc<Connection>,
    pub sites: Rc<Sites>,
    pub routing: typo3_routing::Configuration,
    pub confvars: Json,
    pub exec_time: i64,
    pub timezone: String,
    pub is_cli: bool,
    pub nonce: String,
    _directory: tempfile_dir::TempDir,
}

/// A minimal temporary directory, removed on drop.
pub mod tempfile_dir {
    use std::path::{Path, PathBuf};

    pub struct TempDir(PathBuf);

    impl TempDir {
        pub fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "typo3-fluid-typo3-{name}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        pub fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

fn database(environment: &Json) -> Connection {
    let connection = Connection::open_in_memory().expect("SQLite");
    for statement in environment["schema"].as_array().expect("schema") {
        let statement = statement.as_str().expect("statement");
        if statement.contains("sqlite_sequence") {
            continue;
        }
        connection
            .execute_batch(statement)
            .expect("schema statement");
    }
    for (table, rows) in environment["database"].as_object().expect("tables") {
        for row in rows.as_array().expect("rows") {
            let row: Row = row
                .as_object()
                .expect("row")
                .iter()
                .map(|(column, value)| {
                    let value = match value {
                        Json::Null => DatabaseValue::Null,
                        Json::Number(n) if n.is_i64() => DatabaseValue::Int(n.as_i64().unwrap()),
                        Json::Number(n) => DatabaseValue::Float(n.as_f64().unwrap()),
                        Json::String(s) => DatabaseValue::Text(s.clone()),
                        other => panic!("unexpected column value {other}"),
                    };
                    (column.clone(), value)
                })
                .collect();
            connection.insert(table, &row).expect("row");
        }
    }
    connection
}

fn php_array_of(json: &Json) -> Array {
    match raw_value(json) {
        Value::Array(array) => array,
        _ => Array::new(),
    }
}

impl Instance {
    pub fn new(environment_json: &Json) -> Self {
        let directory = tempfile_dir::TempDir::new("oracle");
        let root = repository_root();
        let site_path = directory.path().join("typo3conf/sites/main");
        std::fs::create_dir_all(&site_path).unwrap();
        std::fs::write(
            site_path.join("config.yaml"),
            string(&environment_json["site"]),
        )
        .unwrap();
        std::fs::create_dir_all(directory.path().join("labels")).unwrap();
        let mut mounts = vec![("/instance/".to_string(), directory.path().to_path_buf())];
        let mut active = Vec::new();
        for package in environment_json["packages"].as_array().expect("packages") {
            let package_path = string(&package["path"]);
            mounts.push((
                package_path.clone(),
                PathBuf::from(string(&package["realPath"]).replacen("/repository", &root, 1)),
            ));
            active.push(Package {
                key: string(&package["key"]),
                composer_name: package["composerName"].as_str().map(str::to_string),
                path: package_path,
            });
        }
        let labels_path = string(&environment_json["labelsPath"]);
        mounts.push((format!("{labels_path}/"), directory.path().join("labels")));
        mounts.push((
            "/repository/".to_string(),
            PathBuf::from(format!("{root}/")),
        ));
        let environment = Environment {
            project_path: string(&environment_json["projectPath"]),
            public_path: string(&environment_json["publicPath"]),
            mounts,
        };
        let packages = PackageManager { active };
        let tca = Rc::new(Tca::new(
            environment_json["tca"].as_object().expect("TCA").clone(),
        ));
        let tca_tables: Vec<String> = environment_json["tcaTables"]
            .as_array()
            .unwrap()
            .iter()
            .map(string)
            .collect();
        let registry =
            IconRegistry::new(&environment, &packages, &tca, &tca_tables, &fixture_icons())
                .expect("icon registry");
        let confvars = environment_json["confVars"].clone();
        let lang = &confvars["LANG"];
        let localization_configuration = typo3_localization::Configuration {
            format_priority: lang["format"]["priority"].as_str().map(str::to_string),
            require_approved_localizations: lang["requireApprovedLocalizations"]
                .as_bool()
                .unwrap_or(true),
            resource_overrides: php_array_of(&lang["resourceOverrides"]),
            available_locales: lang["availableLocales"]
                .as_array()
                .map(|list| list.iter().map(string).collect())
                .unwrap_or_default(),
            user_locales: path(&confvars, &["SYS", "localization", "locales", "user"])
                .as_object()
                .map(|users| {
                    users
                        .iter()
                        .map(|(key, name)| (key.clone(), string(name)))
                        .collect()
                })
                .unwrap_or_default(),
            locale_dependencies: php_array_of(path(
                &confvars,
                &["SYS", "localization", "locales", "dependencies"],
            )),
        };
        let localization = Rc::new(typo3_localization::Localization::new(
            environment.clone(),
            packages.clone(),
            labels_path,
            localization_configuration,
        ));
        let mut resource_packages: Vec<ResourcePackage> = packages
            .active
            .iter()
            .map(|package| {
                ResourcePackage::extension(
                    &package.key,
                    package.composer_name.as_deref(),
                    &package.path,
                    "",
                    &environment,
                )
            })
            .collect();
        resource_packages.push(ResourcePackage::app(&environment));
        let resources = Rc::new(SystemResources {
            environment: environment.clone(),
            packages: resource_packages,
            storages: Vec::new(),
            fileadmin_dir: "fileadmin/".to_string(),
            version_number_in_filename: typo3_page_renderer::resource::VersionNumberInFilename {
                frontend: path(&confvars, &["FE", "versionNumberInFilename"])
                    .as_bool()
                    .unwrap_or(false),
                backend: false,
            },
        });
        let site_context = typo3_site::Context {
            environment: environment.clone(),
            packages: packages.clone(),
            sites_path: "/instance/typo3conf/sites".to_string(),
            env: HashMap::new(),
        };
        let set_registry = SetRegistry::new(&site_context).expect("set registry");
        let sites = SiteConfiguration {
            context: &site_context,
            registry: &set_registry,
        }
        .resolve(&mut |_| Ok(false))
        .expect("sites");
        let routing = typo3_routing::Configuration {
            encryption_key: string(path(&confvars, &["SYS", "encryptionKey"])),
            cache_hash: typo3_fluid_typo3::link::php_to_site_array(&php_array_of(path(
                &confvars,
                &["FE", "cacheHash"],
            ))),
            page_not_found_on_cache_hash_error: true,
            allow_insecure_site_resolution_by_query_parameters: false,
        };
        Self {
            registry,
            environment,
            packages,
            tca,
            tca_tables,
            localization,
            resources,
            connection: Rc::new(database(environment_json)),
            sites: Rc::new(sites),
            routing,
            exec_time: environment_json["execTime"].as_i64().unwrap(),
            timezone: string(&environment_json["timezone"]),
            is_cli: environment_json["isCli"].as_bool().unwrap(),
            nonce: string(&environment_json["nonce"]),
            confvars,
            _directory: directory,
        }
    }

    pub fn configuration(&self) -> Configuration {
        let sys = &self.confvars["SYS"];
        Configuration {
            ddmmyy: string(&sys["ddmmyy"]),
            sitename: string(&sys["sitename"]),
            features: sys["features"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(name, value)| (name.clone(), raw_value(value).to_bool()))
                .collect(),
            namespaces: typo3_fluid_typo3::context::fluid_namespaces(
                &self.packages,
                &IndexMap::new(),
            ),
            is_cli: self.is_cli,
        }
    }

    pub fn icon_factory(&self) -> IconFactory {
        let sys = &self.confvars["SYS"]["IconFactory"];
        let configuration = IconFactoryConfiguration {
            record_status_mapping: sys["recordStatusMapping"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(status, icon)| (status.clone(), string(icon)))
                .collect(),
            overlay_priorities: sys["overlayPriorities"]
                .as_array()
                .unwrap()
                .iter()
                .map(string)
                .collect(),
            exec_time: self.exec_time,
        };
        IconFactory::new(
            self.registry.clone(),
            configuration,
            self.resources.clone(),
            self.packages.clone(),
            self.tca.clone(),
        )
    }

    /// The request of a recorded context, `None` for "none".
    pub fn request(&self, context: &Json) -> Option<Request> {
        if context.is_null() {
            return None;
        }
        let frontend = context["type"] == "fe";
        let site = self.sites.by_identifier("main").expect("site").clone();
        let language = context["language"]
            .as_i64()
            .map(|id| site.language_by_id(id).expect("language").clone());
        Some(Request {
            application_type: if frontend {
                ApplicationType::Frontend
            } else {
                ApplicationType::Backend
            },
            uri: string(&context["uri"]),
            query_params: match decode(&context["queryParams"]) {
                Value::Array(array) => array,
                _ => Array::new(),
            },
            parsed_body: None,
            normalized_params: NormalizedParams {
                request_uri: string(&context["requestUri"]),
                site_url: string(&context["siteUrl"]),
                site_path: string(&context["sitePath"]),
            },
            site: frontend.then(|| Rc::new(site)),
            language,
            page_id: context["pageId"].as_i64(),
            page_arguments: Array::new(),
            route: context["route"].as_str().map(str::to_string),
            module: context["module"].as_str().map(str::to_string),
            typoscript: frontend.then(|| FrontendTypoScript {
                setup: Rc::new(php_array_of(&context["setup"])),
                config: Rc::new(Array::new()),
            }),
        })
    }

    fn frontend_user(&self, context: &Json) -> FrontendUser {
        let user = &context["frontendUser"];
        if user.is_null() {
            return FrontendUser {
                id: 0,
                group_ids: vec![0, -1],
                group_names: Vec::new(),
            };
        }
        FrontendUser {
            id: user["id"].as_i64().unwrap(),
            group_ids: user["groupIds"]
                .as_array()
                .unwrap()
                .iter()
                .map(|id| id.as_i64().unwrap())
                .collect(),
            group_names: user["groupNames"]
                .as_array()
                .unwrap()
                .iter()
                .map(string)
                .collect(),
        }
    }

    fn backend_user(&self, context: &Json) -> Option<BackendUser> {
        let user = context.get("backendUser")?;
        let groups = context["backendUserGroups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|group| {
                [
                    ("uid", Value::Int(group["uid"].as_i64().unwrap())),
                    ("title", Value::from(string(&group["title"]))),
                ]
                .into_iter()
                .collect()
            })
            .collect();
        Some(BackendUser {
            user: match decode(user) {
                Value::Array(array) => array,
                _ => Array::new(),
            },
            user_groups: groups,
        })
    }

    /// The services of a case in a context, with fresh request-scoped state.
    pub fn services(
        &self,
        context: &Json,
        route_calls: Option<&Json>,
    ) -> (Rc<Services>, Rc<RecordedRoutes>) {
        let routes = Rc::new(RecordedRoutes::new(route_calls));
        let frontend_user = self.frontend_user(context);
        let mut page_renderer = PageRenderer::new(
            self.resources.clone(),
            Rc::new(Vec::new()),
            MetaTagManagerRegistry::with_default_managers(false),
        )
        .expect("page renderer");
        page_renderer.set_nonce(Some(ConsumableNonce::new(self.nonce.clone())));
        let routing_context = typo3_page::Context {
            date: typo3_page::DateTimeAspect {
                timestamp: self.exec_time,
            },
            frontend_user: typo3_page::UserAspect {
                group_ids: frontend_user.group_ids.clone(),
            },
            ..typo3_page::Context::default()
        };
        let link_factory = RoutingLinkFactory::new(RoutingEnvironment {
            connection: self.connection.clone(),
            tca: self.tca.clone(),
            sites: self.sites.clone(),
            context: routing_context,
            globals: typo3_page::Globals {
                sim_exec_time: self.exec_time,
                sim_access_time: self.exec_time - self.exec_time % 60,
                enable_mount_pids: true,
                hide_pages_if_not_translated_by_default: path(
                    &self.confvars,
                    &["FE", "hidePagesIfNotTranslatedByDefault"],
                )
                .as_bool()
                .unwrap_or(false),
            },
            configuration: self.routing.clone(),
        });
        let services = Rc::new(Services {
            environment: self.environment.clone(),
            packages: self.packages.clone(),
            configuration: self.configuration(),
            tca: self.tca.clone(),
            localization: self.localization.clone(),
            resources: self.resources.clone(),
            icon_factory: Rc::new(self.icon_factory()),
            page_renderer: Rc::new(RefCell::new(page_renderer)),
            page_titles: Rc::new(RefCell::new(PageTitleProviderManager::new(false))),
            flash_messages: Rc::new(FlashMessageService::new()),
            exec_time: self.exec_time,
            timezone: self.timezone.clone(),
            frontend_user,
            backend_user: self.backend_user(context),
            backend_uri_builder: Some(routes.clone()),
            link_factory: Some(Rc::new(link_factory)),
            content_object_renderer: None,
            connection: Some(self.connection.clone()),
        });
        (services, routes)
    }
}

/// `Configuration/Icons.php` of the fixture extension `rust_oracle_fluid`.
pub fn fixture_icons() -> Vec<(String, IconConfiguration)> {
    let source = |file: &str| {
        Some(format!(
            "EXT:rust_oracle_fluid/Resources/Public/Icons/{file}"
        ))
    };
    let icon = |provider, source: Option<String>, sprite: Option<String>| IconConfiguration {
        provider,
        options: IconOptions {
            source,
            sprite,
            ..IconOptions::default()
        },
    };
    let mut spinning = icon(IconProvider::SvgSprite, None, source("sprite.svg#spinner"));
    spinning.options.spinning = true;
    spinning.options.bidi = true;
    vec![
        (
            "rust-oracle-svg".into(),
            icon(IconProvider::Svg, source("item.svg"), None),
        ),
        (
            "rust-oracle-bitmap".into(),
            icon(IconProvider::Bitmap, source("item.png"), None),
        ),
        (
            "rust-oracle-bitmap-missing".into(),
            icon(IconProvider::Bitmap, source("missing.png"), None),
        ),
        (
            "rust-oracle-sprite".into(),
            icon(IconProvider::SvgSprite, None, source("sprite.svg#item")),
        ),
        ("rust-oracle-spinning".into(), spinning),
        (
            "rust-oracle-detected-svg".into(),
            icon(
                IconRegistry::detect_icon_provider("item.svg"),
                source("item.svg"),
                None,
            ),
        ),
        (
            "rust-oracle-detected-png".into(),
            icon(
                IconRegistry::detect_icon_provider("item.png"),
                source("item.png"),
                None,
            ),
        ),
        (
            "rust-oracle-item-a".into(),
            icon(IconProvider::SvgSprite, None, source("sprite.svg#a")),
        ),
        (
            "rust-oracle-item-b-hidden".into(),
            icon(IconProvider::SvgSprite, None, source("sprite.svg#b")),
        ),
        (
            "rust-oracle-masked-special".into(),
            icon(IconProvider::SvgSprite, None, source("sprite.svg#special")),
        ),
        (
            "rust-oracle-quote\"&<".into(),
            icon(
                IconProvider::SvgSprite,
                None,
                source("sprite.svg#quote&\"x\""),
            ),
        ),
    ]
}

/// Answers `buildUriFromRoute()` with the calls the oracle recorded for the case.
pub struct RecordedRoutes {
    calls: RefCell<Vec<(Json, bool)>>,
}

impl RecordedRoutes {
    pub fn new(calls: Option<&Json>) -> Self {
        Self {
            calls: RefCell::new(
                calls
                    .and_then(Json::as_array)
                    .map(|calls| calls.iter().map(|call| (call.clone(), false)).collect())
                    .unwrap_or_default(),
            ),
        }
    }

    pub fn unused(&self) -> Vec<Json> {
        self.calls
            .borrow()
            .iter()
            .filter(|(_, used)| !used)
            .map(|(call, _)| call.clone())
            .collect()
    }
}

impl BackendUriBuilder for RecordedRoutes {
    fn build_uri_from_route(
        &self,
        name: &str,
        parameters: &Array,
        reference_type: &str,
    ) -> typo3_fluid::Result<String> {
        let parameters = encode(&Value::Array(parameters.clone()));
        let mut calls = self.calls.borrow_mut();
        let found = calls.iter_mut().find(|(call, used)| {
            !*used
                && call["route"] == name
                && call["referenceType"] == reference_type
                && serde_json::to_string(&call["parameters"]).unwrap()
                    == serde_json::to_string(&parameters).unwrap()
        });
        let Some((call, used)) = found else {
            return Err(Exception::new(
                "UnexpectedRouteCall",
                format!("unrecorded buildUriFromRoute({name}, {parameters}, {reference_type})"),
                0,
            ));
        };
        *used = true;
        if let Some(error) = call.get("error") {
            return Err(Exception::new(
                if error["code"] == 1476050190 {
                    ROUTE_NOT_FOUND_EXCEPTION.to_string()
                } else {
                    string(&error["class"])
                },
                "recorded",
                error["code"].as_i64().unwrap(),
            ));
        }
        Ok(string(&call["uri"]))
    }
}

/// The short class name, for comparing exceptions of differently namespaced ports.
pub fn short_class(class: &str) -> &str {
    class.rsplit('\\').next().unwrap_or(class)
}

pub fn exists(path: &Path) -> bool {
    path.exists()
}
