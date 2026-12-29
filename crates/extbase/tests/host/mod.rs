//! The host of the property and validation recordings: the test instance of the oracle with its
//! configuration, labels and files, and values as `oracle/OracleValues.php` writes them.

#![allow(dead_code)]

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use serde_json::{Map, Value as Json, json};
use typo3_core::{Environment, Package, PackageManager, Tca};
use typo3_database::{Connection, Row, Value as DatabaseValue};
use typo3_extbase::domain_object::DomainObject;
use typo3_extbase::error::{ErrorResult, MessageKind};
use typo3_extbase::persistence::ObjectStorage;
use typo3_extbase::property::file_upload::uploaded_file;
use typo3_extbase::{Error, HostServices, Result};
use typo3_fluid_typo3::context::{ApplicationType, NormalizedParams, Request, Services};
use typo3_fluid_typo3::date::PhpDateTime;
use typo3_fluid_typo3::icon::{IconFactory, IconFactoryConfiguration, IconRegistry};
use typo3_fluid_typo3::messaging::FlashMessageService;
use typo3_fluid_typo3::resource::{FalProvider, of_value};
use typo3_fluid_typo3::{Configuration, FrontendUser, RenderingContextFactory};
use typo3_page::{Context, Globals};
use typo3_page_renderer::{
    MetaTagManagerRegistry, PageRenderer, PageTitleProviderManager, SystemResources,
};
use typo3_php::datetime::TimeZone;
use typo3_php::{Array, Key, Value};
use typo3_resource::Fal;

pub fn fixture(name: &str) -> Json {
    let path = format!("{}/tests/fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

pub fn repository() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

pub struct Files {
    connection: Rc<Connection>,
    tca: Rc<Tca>,
    environment: Environment,
    configuration: typo3_resource::Configuration,
}

impl FalProvider for Files {
    fn fal(&self) -> Fal<'_> {
        let mut fal = Fal::new(
            &self.connection,
            &self.tca,
            &self.environment,
            self.configuration.clone(),
            1_700_000_000,
        );
        fal.case_sensitive_file_system = true;
        fal
    }
}

pub struct Host {
    pub now: Cell<i64>,
    pub parsed_body: RefCell<Option<Array>>,
    pub connection: Rc<Connection>,
    /// The directory of the test instance.
    pub directory: PathBuf,
    pub configuration: Array,
    files: Rc<Files>,
    fluid: Rc<RenderingContextFactory>,
    tca: Rc<Tca>,
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

thread_local! {
    static INSTANCES: Cell<usize> = const { Cell::new(0) };
}

impl Host {
    pub fn new(environment: &Json) -> Rc<Self> {
        Self::with_connection(environment, database(environment))
    }

    pub fn with_connection(environment: &Json, connection: Connection) -> Rc<Self> {
        let number = INSTANCES.replace(INSTANCES.get() + 1);
        let directory = std::env::temp_dir().join(format!(
            "typo3-extbase-{}-{:?}-{number}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(directory.join("fileadmin")).unwrap();
        let repository = repository();
        let mut mounts = vec![("/instance/".to_string(), directory.clone())];
        let mut active = Vec::new();
        for package in environment["packages"].as_array().unwrap() {
            let path = package["path"].as_str().unwrap().to_string();
            let real = package["realPath"].as_str().unwrap();
            mounts.push((
                path.clone(),
                repository.join(real.strip_prefix("/repository/").unwrap()),
            ));
            active.push(Package {
                key: package["key"].as_str().unwrap().to_string(),
                composer_name: package["composerName"].as_str().map(str::to_string),
                path,
            });
        }
        let core_environment = Environment {
            project_path: "/instance".into(),
            public_path: "/instance".into(),
            mounts,
            mtimes: Default::default(),
        };
        let connection = Rc::new(connection);
        let tca = Rc::new(Tca::new(
            environment["tca"].as_object().cloned().unwrap_or_default(),
        ));
        let configuration = match typo3_fluid_typo3::php::json_to_value(&environment["confVars"]) {
            Value::Array(array) => array,
            _ => Array::new(),
        };
        let files = Rc::new(Files {
            connection: connection.clone(),
            tca: tca.clone(),
            environment: core_environment.clone(),
            configuration: file_configuration(&environment["confVars"]),
        });
        let packages = PackageManager { active };
        let fluid = fluid(&core_environment, &packages, &tca);
        Rc::new(Self {
            now: Cell::new(1_700_000_000),
            parsed_body: RefCell::new(None),
            connection,
            directory,
            configuration,
            files,
            fluid: Rc::new(RenderingContextFactory::new(Rc::new(fluid))),
            tca,
        })
    }
}

pub fn file_configuration(variables: &Json) -> typo3_resource::Configuration {
    let sys = &variables["SYS"];
    let text = |name: &str| sys[name].as_str().unwrap().to_string();
    let types = &sys["FileInfo"]["mimeTypeCompatibility"];
    typo3_resource::Configuration {
        textfile_ext: text("textfile_ext"),
        mediafile_ext: text("mediafile_ext"),
        miscfile_ext: text("miscfile_ext"),
        encryption_key: text("encryptionKey"),
        utf8_filesystem: sys["UTF8filesystem"] == true,
        mime_type_compatibility: types
            .as_object()
            .into_iter()
            .flatten()
            .map(|(mime, map)| {
                let map = map.as_object().into_iter().flatten();
                (
                    mime.clone(),
                    map.map(|(extension, to)| (extension.clone(), to.as_str().unwrap().into()))
                        .collect(),
                )
            })
            .collect(),
        ..typo3_resource::Configuration::default()
    }
}

/// The rows of the recording.
pub fn insert_rows(connection: &Connection, environment: &Json) {
    for (table, rows) in environment["rows"].as_object().into_iter().flatten() {
        for row in rows.as_array().unwrap() {
            let row: Row = row
                .as_object()
                .unwrap()
                .iter()
                .map(|(column, value)| {
                    let value = match value {
                        Json::Null => DatabaseValue::Null,
                        Json::Number(n) => DatabaseValue::Int(n.as_i64().unwrap()),
                        Json::String(s) => DatabaseValue::Text(s.clone()),
                        other => panic!("column value {other}"),
                    };
                    (column.clone(), value)
                })
                .collect();
            connection.insert(table, &row).unwrap();
        }
    }
}

fn database(environment: &Json) -> Connection {
    let connection = Connection::open_in_memory().unwrap();
    for statement in environment["schema"].as_array().into_iter().flatten() {
        connection
            .execute_batch(statement.as_str().unwrap())
            .unwrap();
    }
    insert_rows(&connection, environment);
    connection
}

fn fluid(environment: &Environment, packages: &PackageManager, tca: &Rc<Tca>) -> Services {
    let resources = Rc::new(SystemResources {
        environment: environment.clone(),
        packages: Vec::new(),
        files: Default::default(),
        storages: Vec::new(),
        fileadmin_dir: "fileadmin/".into(),
        version_number_in_filename: typo3_page_renderer::resource::VersionNumberInFilename {
            frontend: false,
            backend: false,
        },
    });
    let icons = IconRegistry::new(environment, packages, tca, &[]).unwrap();
    let icon_configuration = IconFactoryConfiguration {
        record_status_mapping: Default::default(),
        overlay_priorities: Vec::new(),
        exec_time: 1_700_000_000,
    };
    let page_renderer = PageRenderer::new(
        resources.clone(),
        Rc::new(Vec::new()),
        MetaTagManagerRegistry::with_default_managers(false),
    )
    .unwrap();
    Services {
        environment: environment.clone(),
        packages: packages.clone(),
        configuration: Configuration::default(),
        tca: tca.clone(),
        localization: Rc::new(typo3_localization::Localization::new(
            environment.clone(),
            packages.clone(),
            "/instance/labels".into(),
            typo3_localization::Configuration {
                format_priority: Some("xlf".into()),
                require_approved_localizations: true,
                resource_overrides: Array::new(),
                available_locales: Vec::new(),
                user_locales: Vec::new(),
                locale_dependencies: Array::new(),
            },
        )),
        resources: resources.clone(),
        icon_factory: Rc::new(IconFactory::new(
            icons,
            icon_configuration,
            resources,
            packages.clone(),
            tca.clone(),
        )),
        page_renderer: Rc::new(RefCell::new(page_renderer)),
        page_titles: Rc::new(RefCell::new(PageTitleProviderManager::new(false))),
        flash_messages: Rc::new(FlashMessageService::new()),
        exec_time: 1_700_000_000,
        timezone: "UTC".into(),
        frontend_user: FrontendUser::default(),
        backend_user: None,
        backend_uri_builder: None,
        link_factory: None,
        content_object_renderer: None,
        connection: None,
    }
}

impl HostServices for Host {
    fn connection(&self) -> Rc<Connection> {
        self.connection.clone()
    }
    fn tca(&self) -> Rc<Tca> {
        self.tca.clone()
    }
    fn context(&self) -> Context {
        Context::default()
    }
    fn globals(&self) -> Globals {
        unimplemented!()
    }
    fn configuration_variables(&self) -> Array {
        self.configuration.clone()
    }
    fn persistence_classes(&self) -> Array {
        Array::new()
    }
    fn typoscript_setup(&self) -> Result<Rc<Array>> {
        Ok(Rc::new(Array::new()))
    }
    fn request(&self) -> Request {
        Request {
            application_type: ApplicationType::Frontend,
            uri: "https://example.com/".into(),
            query_params: Array::new(),
            parsed_body: self.parsed_body.borrow().clone(),
            normalized_params: NormalizedParams::default(),
            site: None,
            language: None,
            page_id: None,
            page_arguments: Array::new(),
            route: None,
            module: None,
            typoscript: None,
        }
    }
    fn fluid(&self) -> Rc<RenderingContextFactory> {
        self.fluid.clone()
    }
    fn files(&self) -> Result<Rc<dyn FalProvider>> {
        Ok(self.files.clone())
    }
    fn now(&self) -> i64 {
        self.now.get()
    }
    fn timezone(&self) -> TimeZone {
        TimeZone::Utc
    }
}

// Values

fn key(json: &Json) -> Key {
    match json {
        Json::Number(int) => Key::Int(int.as_i64().unwrap()),
        other => Key::from(other.as_str().unwrap()),
    }
}

/// The value of a dump without objects.
pub fn value(json: &Json) -> Value {
    match json {
        Json::Object(object) => {
            if let Some(float) = object.get("float") {
                return Value::Float(float.as_str().unwrap().parse().unwrap());
            }
            if let Some(hex) = object.get("hex") {
                let hex = hex.as_str().unwrap();
                let byte = |i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap();
                return Value::String((0..hex.len()).step_by(2).map(byte).collect());
            }
            let mut array = Array::new();
            for pair in object["array"].as_array().unwrap() {
                array.insert(key(&pair[0]), value(&pair[1]));
            }
            Value::Array(array)
        }
        Json::Null => Value::Null,
        Json::Bool(bool) => Value::Bool(*bool),
        Json::Number(int) => Value::Int(int.as_i64().unwrap()),
        Json::String(string) => Value::from(string.as_str()),
        Json::Array(_) => panic!("an array has to be a dump: {json}"),
    }
}

fn text(bytes: &[u8]) -> Json {
    match std::str::from_utf8(bytes) {
        Ok(text) => json!(text),
        Err(_) => {
            let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
            json!({"hex": hex})
        }
    }
}

pub fn dump(value: &Value) -> Json {
    dump_to(value, 4)
}

fn dump_to(value: &Value, depth: usize) -> Json {
    match value {
        Value::Null => Json::Null,
        Value::Bool(bool) => json!(bool),
        Value::Int(int) => json!(int),
        Value::Float(float) => json!({"float": typo3_php::php::float_to_string(*float)}),
        Value::String(string) => text(string),
        Value::Array(array) => {
            let entries: Vec<Json> = array
                .iter()
                .map(|(key, value)| json!([dump_to(&key.to_value(), depth), dump_to(value, depth)]))
                .collect();
            json!({"array": entries})
        }
        Value::Object(object) => {
            let class = object.class_name();
            if object.instance_of("UnitEnum") {
                let name = dump(&object.property("name").unwrap());
                return json!({"enum": format!("{class}::{}", name.as_str().unwrap())});
            }
            if let Some(date) = object
                .as_any()
                .and_then(|o| o.downcast_ref::<PhpDateTime>())
            {
                return json!({"class": class, "date": text(&date.get().format(b"Y-m-d\\TH:i:s e"))});
            }
            if depth == 0 {
                return json!({"class": class});
            }
            if let Some(storage) = ObjectStorage::from_value(value) {
                let items = storage.to_vec().unwrap();
                let items: Vec<Json> = items.iter().map(|i| dump_to(i, depth - 1)).collect();
                return json!({"class": class, "items": items});
            }
            if let Some(file) = uploaded_file(value) {
                return json!({"class": class, "name": file.client_filename});
            }
            if let Some((resource, _)) = of_value(value) {
                return json!({"class": class, "identifier": resource.identifier()});
            }
            let properties: Map<String, Json> = object
                .properties()
                .iter()
                .map(|(name, value)| (dump(&name.to_value()), value))
                .map(|(name, value)| (name.as_str().unwrap().to_string(), value))
                .filter(|(name, _)| name != "_isClone" && name != "_cleanProperties")
                .map(|(name, value)| (name, dump_to(value, depth - 1)))
                .collect();
            json!({"class": class, "properties": properties})
        }
    }
}

/// The names of an array dump or an ordinary list as JSON object.
pub fn dump_errors(result: &ErrorResult) -> Json {
    result
        .flattened_errors()
        .into_iter()
        .map(|(path, errors)| {
            let errors: Vec<Json> = errors
                .iter()
                .map(|error| {
                    json!({
                        "class": match error.kind {
                            MessageKind::ValidationError => "TYPO3\\CMS\\Extbase\\Validation\\Error",
                            _ => "TYPO3\\CMS\\Extbase\\Error\\Error",
                        },
                        "message": error.message,
                        "code": error.code,
                        "arguments": dump(&error.arguments.clone().into()),
                    })
                })
                .collect();
            json!([path, errors])
        })
        .collect()
}

/// A result or an exception; what is not supported is no outcome upstream has.
pub fn outcome(result: Result<Json>) -> (&'static str, Json) {
    match result {
        Ok(value) => ("result", value),
        Err(Error::Exception(e)) => ("exception", json!([e.class, e.code, e.message])),
        Err(Error::Unsupported(what)) => ("unsupported", json!(what)),
    }
}

/// The recording was made with PHP 8.2, where messages of type errors say "bool"; the port
/// follows PHP 8.3, which names the value.
pub fn with_bool_names(json: &Json) -> Json {
    let text = json.to_string();
    let text = text
        .replace("\\\"true\\\" given", "\\\"bool\\\" given")
        .replace("\\\"false\\\" given", "\\\"bool\\\" given")
        .replace(", true given", ", bool given")
        .replace(", false given", ", bool given");
    serde_json::from_str(&text).unwrap()
}

pub fn assert_no_failures(count: usize, failures: &[String]) {
    assert!(
        failures.is_empty(),
        "{} of {count} differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

pub fn difference(what: &str, expected: &Json, actual: &Json) -> String {
    format!("{what}\n  expected {expected}\n  actual   {actual}")
}

/// Compares the answers that are not supported with their list.
pub fn assert_unsupported(actual: Vec<String>, expected: &[&str]) {
    assert_eq!(
        actual,
        expected.iter().map(|n| n.to_string()).collect::<Vec<_>>(),
        "cases without support"
    );
}

/// The object a value holds.
pub fn object(value: &Value) -> Rc<DomainObject> {
    DomainObject::from_value(value).expect("a domain object")
}
