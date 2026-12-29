//! HTTP server for the Rust port of TYPO3: boots one instance from its directory and serves its
//! frontend and backend (`/typo3/…`) plus the public resources of its packages.
//!
//! The directory has `typo3conf/system/` with the list of extensions and the settings,
//! `typo3conf/sites/`, `database.sqlite` and a writable `typo3temp/`. Without the list the server
//! uses the recording of an instance of PHP, `instance.json` (packages, TCA, `TYPO3_CONF_VARS`,
//! paths and backend data with the paths `/instance` for the directory itself, `/repository` for
//! this checkout and `/extensions` for the packages outside of it).
//!
//! The crates of the port use `Rc` and are not `Send`, so the instance lives on one worker
//! thread that handles TYPO3 requests one after another; static files are served directly.

pub mod command;
pub mod database;
pub mod environment;
pub mod event;
pub mod html;
mod http_client;
pub mod left_out;
pub mod local;
pub mod pages;
mod run;
pub mod session;
pub mod testing;

use run::binary_directory;
pub use run::{Options, is_packaged, run};

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, PoisonError, RwLock, mpsc};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{ConnectInfo, Request, State};
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::response::Response as HttpResponse;
use indexmap::IndexMap;
use md5::{Digest, Md5};
use serde_json::Value as Json;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use typo3_backend::http::{IncomingRequest, server_request};
use typo3_backend::items_processor::ItemsProcessor;
use typo3_backend::{Backend, CoreApplication, RequestGlobals};
pub use typo3_bootstrap_package as bootstrap_package;
use typo3_bootstrap_package::Support;
use typo3_configuration::uncalled::Registration as Registered;
use typo3_database::ConnectionParameters;
use typo3_extbase::Extension;
use typo3_frontend::{Instance, Response, UserFunctions};
use typo3_php::{Array, Key, Value};
use typo3_scheduler::TaskDefinition;

/// The Rust code of the extensions of an instance.
pub struct Registration {
    pub extensions: Vec<Extension>,
    /// The functions TypoScript calls with `userFunc`.
    pub user_functions: UserFunctions,
    /// The functions the TCA calls with `itemsProcFunc`, by "Vendor\Class->method".
    pub items_processors: HashMap<String, ItemsProcessor>,
}

/// Where the instance comes from.
#[derive(Debug, Clone)]
pub struct Config {
    /// The directory of the instance.
    pub instance: PathBuf,
    /// The checkout with `typo3/sysext/`, `/repository` in recordings.
    pub repository: PathBuf,
    /// The directory with one directory (or link to one) for each extension outside of the
    /// checkout, by extension key; `/extensions` in recordings.
    pub extensions: PathBuf,
    /// Adds the Rust code of the extensions; called on the worker thread.
    pub register: fn(&mut Registration),
}

impl Config {
    /// The installation this binary lies in, or the checkout it was built from. A release is built
    /// with `TYPO3_RUST_RELEASE` and knows no path of the machine that built it.
    pub fn default_repository() -> Option<PathBuf> {
        let built_from = match option_env!("TYPO3_RUST_RELEASE") {
            Some(_) => None,
            None => Some(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")),
        };
        binary_directory()
            .filter(|directory| directory.join("typo3/sysext/core").is_dir())
            .or_else(|| built_from.map(PathBuf::from))
    }

    /// The real directory of a package from its `realPath`.
    fn package_directory(&self, real_path: &str) -> PathBuf {
        for (name, directory) in [
            ("/repository/", &self.repository),
            ("/extensions/", &self.extensions),
            ("/instance/", &self.instance),
        ] {
            if let Some(path) = real_path.strip_prefix(name) {
                return directory.join(path);
            }
        }
        PathBuf::from(real_path)
    }
}

/// A failure while starting the server.
#[derive(Debug)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

/// A request for the worker thread and where its response goes.
struct Job {
    request: IncomingRequest,
    uploads: Vec<Upload>,
    reply: oneshot::Sender<(Response, Option<Problem>)>,
}

/// Why a request failed, without the values it sent. It is an extension of the HTTP response.
#[derive(Debug, Clone, PartialEq)]
pub struct Problem(pub String);

/// Marks the HTTP response with a public file, which TYPO3 does not see.
#[derive(Debug, Clone)]
pub struct PublicFile;

/// A file of a `multipart/form-data` body: form field, client file name and type, content.
struct Upload {
    field: String,
    name: String,
    media_type: String,
    content: Vec<u8>,
}

/// A booted instance: what the HTTP handlers use.
struct Booted {
    worker: mpsc::Sender<Job>,
    /// URL prefix => directory of public files.
    public_directories: Vec<(String, PathBuf)>,
    max_request_size: usize,
    /// What extensions register and no Rust code calls.
    uncalled: Vec<Registered>,
    foreign_code: Vec<String>,
}

impl Booted {
    fn new(config: &Config) -> Result<Self, Error> {
        let (environment, database) = environment::load_with_database(config)?;
        let mut public_directories = public_directories(config, &environment);
        let max_request_size = environment["maxRequestSize"]
            .as_u64()
            .map_or(MAX_REQUEST_SIZE, |size| size as usize);
        let uncalled = uncalled(&environment, &registration(config, &environment))?;
        let foreign_code = foreign_code(&environment);
        let (worker, storages) = start_worker(config.clone(), environment, database)?;
        public_directories.extend(storages);
        Ok(Self {
            uncalled,
            foreign_code,
            max_request_size,
            worker,
            public_directories,
        })
    }
}

/// The Rust code of the active system extensions and the extensions of the project.
fn registration(config: &Config, environment: &Json) -> Registration {
    let mut registration = Registration {
        extensions: system_extensions(environment),
        user_functions: user_functions(environment),
        items_processors: HashMap::new(),
    };
    (config.register)(&mut registration);
    registration
}

/// The registrations without Rust code. Fails for a hook in Rust that no configuration registers,
/// as it would never run.
fn uncalled(environment: &Json, registration: &Registration) -> Result<Vec<Registered>, Error> {
    let same = |a: &str, b: &str| a.trim_start_matches('\\').eq_ignore_ascii_case(b);
    let middlewares: Vec<&str> = registration
        .extensions
        .iter()
        .flat_map(Extension::frontend_middleware_classes)
        .collect();
    for middleware in &middlewares {
        let stack = environment["middlewares"]["frontend"].as_object();
        let mut classes = stack.into_iter().flatten();
        if !classes.any(|(_, class)| same(class.as_str().unwrap_or(""), middleware)) {
            return Err(Error(format!(
                "the middleware {middleware} would never run: register it in Configuration/RequestMiddlewares.yaml"
            )));
        }
    }
    let hooks: Vec<&str> = registration
        .extensions
        .iter()
        .flat_map(Extension::data_handler_hook_classes)
        .collect();
    for hook in &hooks {
        let lists = environment["dataHandlerHooks"].as_object();
        let mut classes = lists
            .into_iter()
            .flatten()
            .flat_map(|(_, list)| list.as_array());
        if !classes.any(|list| {
            list.iter()
                .any(|class| same(class.as_str().unwrap_or(""), hook))
        }) {
            return Err(Error(format!(
                "the DataHandler hook {hook} would never run: register it in ext_localconf.yaml"
            )));
        }
    }
    let mut uncalled = typo3_backend::snapshot::uncalled(environment).unwrap_or_default();
    let extensions = registration.extensions.iter();
    let nodes: Vec<&str> = extensions.flat_map(Extension::form_node_classes).collect();
    let extensions = registration.extensions.iter();
    let tasks = extensions.flat_map(Extension::provided::<TaskDefinition>);
    let tasks: Vec<&str> = tasks.map(|task| task.class.as_str()).collect();
    let extensions = registration.extensions.iter();
    let providers = extensions.flat_map(Extension::form_data_provider_classes);
    let providers: Vec<&str> = providers.collect();
    let extensions = registration.extensions.iter();
    let functions = extensions.flat_map(typo3_frontend::extension::page_renderer_hooks);
    let page_renderer: Vec<&str> = functions
        .filter_map(|function| function.split("->").next())
        .collect();
    uncalled.retain(|entry| {
        let classes = match entry {
            entry if entry.is_data_handler_hook() => &hooks,
            entry if entry.is_frontend_middleware() => &middlewares,
            entry if entry.is_page_renderer_hook() => &page_renderer,
            entry if entry.is_form_node() => &nodes,
            entry if entry.is_scheduler_task() => &tasks,
            entry if entry.is_form_data_provider() => &providers,
            _ => return true,
        };
        !classes.iter().any(|class| same(&entry.class, class))
    });
    Ok(uncalled)
}

/// Says which registrations of extensions have no effect: a missing check is a security problem.
fn report_uncalled(uncalled: &[Registered]) {
    if !uncalled.is_empty() {
        eprintln!("WARNING: extensions register this, but no Rust code calls it:");
    }
    for entry in uncalled {
        eprintln!("- {entry}");
    }
}

fn report_foreign_code(texts: &[String]) {
    for text in texts {
        eprintln!("WARNING: {text}");
    }
}

/// An instance that answers requests.
#[derive(Clone)]
pub struct Site {
    config: Arc<Config>,
    booted: Arc<RwLock<Booted>>,
}

impl Site {
    /// Boots the instance; fails if it does not boot.
    pub fn boot(config: Config) -> Result<Self, Error> {
        let booted = Booted::new(&config)?;
        report_uncalled(&booted.uncalled);
        report_foreign_code(&booted.foreign_code);
        Ok(Self {
            booted: Arc::new(RwLock::new(booted)),
            config: Arc::new(config),
        })
    }

    /// Boots the instance again from its files. Requests go to the old one until the new one is
    /// ready, and still do when it does not boot.
    pub fn reboot(&self) -> Result<(), Error> {
        let booted = Booted::new(&self.config)?;
        let mut current = self.booted.write().unwrap_or_else(PoisonError::into_inner);
        if booted.uncalled != current.uncalled {
            report_uncalled(&booted.uncalled);
        }
        if booted.foreign_code != current.foreign_code {
            report_foreign_code(&booted.foreign_code);
        }
        *current = booted;
        Ok(())
    }

    /// The application: public files, everything else through TYPO3.
    pub fn router(&self) -> Router {
        Router::new().fallback(dispatch).with_state(self.clone())
    }
}

/// Has to be the first thing in `main()` of a program with the server: it returns the exit code when the
/// program was started to compile a stylesheet.
pub fn compile_stylesheet() -> Option<std::process::ExitCode> {
    typo3_bootstrap_package::scss::main()
}

/// Seconds since 1970.
pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs() as i64)
}

/// The body of a request may have 16 MiB, unless `SERVER.maxRequestSize` says something else.
const MAX_REQUEST_SIZE: usize = 16 * 1024 * 1024;

/// The recording of PHP.
fn read_snapshot(config: &Config) -> Result<Json, Error> {
    let path = config.instance.join("instance.json");
    let json = std::fs::read_to_string(&path).map_err(|error| {
        Error(format!(
            "cannot read {}: {error}. An instance has {} or the instance.json of PHP.",
            path.display(),
            environment::EXTENSIONS_FILE
        ))
    })?;
    let mut environment: Json = serde_json::from_str(&json)
        .map_err(|error| Error(format!("invalid {}: {error}", path.display())))?;
    for package in environment["packages"].as_array_mut().into_iter().flatten() {
        let directory = config.package_directory(package["realPath"].as_str().unwrap_or_default());
        package["realPath"] = Json::from(directory.to_string_lossy());
    }
    Ok(environment)
}

fn is_active(environment: &Json, key: &str) -> bool {
    let packages = environment["packages"].as_array();
    packages.is_some_and(|all| all.iter().any(|package| package["key"] == key))
}

/// The functions of the active system extensions for TypoScript and hooks.
fn user_functions(environment: &Json) -> UserFunctions {
    let mut functions = UserFunctions::default();
    if is_active(environment, "seo") {
        typo3_seo::register_user_functions(&mut functions);
    }
    functions
}

/// The Rust code of the active system extensions.
fn system_extensions(environment: &Json) -> Vec<Extension> {
    let is_active = |key: &str| is_active(environment, key);
    let mut extensions = Vec::new();
    if is_active("backend") {
        extensions.push(typo3_backend::extension());
    }
    if is_active("felogin") {
        extensions.push(typo3_felogin::extension());
    }
    if is_active("form") {
        extensions.push(typo3_form::extension());
    }
    if is_active("redirects") {
        extensions.push(typo3_redirects::extension());
    }
    if is_active("belog") {
        extensions.push(typo3_belog::extension());
    }
    if is_active("beuser") {
        extensions.push(typo3_beuser::extension());
    }
    if is_active("scheduler") {
        extensions.push(typo3_scheduler::extension());
    }
    if is_active("seo") {
        extensions.push(typo3_seo::extension());
    }
    if let Some((directory, version)) = find_bootstrap_package(environment)
        && !matches!(
            typo3_bootstrap_package::support(&version, &directory),
            Support::None(_)
        )
    {
        extensions.push(typo3_bootstrap_package::extension());
    }
    extensions
}

/// The directory and version of the extension bootstrap_package.
fn find_bootstrap_package(environment: &Json) -> Option<(PathBuf, String)> {
    let packages = environment["packages"].as_array()?;
    let package = packages
        .iter()
        .find(|package| package["composerName"] == typo3_bootstrap_package::COMPOSER_NAME)?;
    let directory = PathBuf::from(package["realPath"].as_str()?);
    let extension = typo3_configuration::packages::read(&directory).ok()??;
    Some((directory, extension.version))
}

/// What is to say about the Rust code for extensions of others.
pub fn foreign_code(environment: &Json) -> Vec<String> {
    let Some((directory, version)) = find_bootstrap_package(environment) else {
        return Vec::new();
    };
    let support = match typo3_bootstrap_package::support(&version, &directory) {
        Support::Compared => None,
        Support::Similar(why) | Support::None(why) => Some(why),
    };
    let missing = typo3_bootstrap_package::missing_files(&directory);
    let texts = support.into_iter().chain(missing);
    texts
        .map(|text| format!("bootstrap_package: {text}"))
        .collect()
}

/// Boots the instance from the snapshot.
fn boot(
    config: &Config,
    environment: &Json,
    connection: typo3_database::Connection,
) -> Result<(Instance, Backend), Error> {
    let (mut instance, mut backend) = typo3_backend::snapshot::configurations(
        environment,
        &config.repository,
        &config.instance,
        connection,
        now(),
    );
    // for `%env()%` in site configurations and `getenv()` in conditions
    instance.env = std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .collect();
    let registration = registration(config, environment);
    if backend.uncalled.is_some() {
        backend.uncalled = Some(uncalled(environment, &registration)?);
    }
    backend.items_processors = registration.items_processors;
    backend.http_client = Some(Rc::new(http_client::UreqClient::default()));
    backend.missing_processor = find_processor(&mut backend.graphics);
    let fal = typo3_frontend::FalSettings {
        configuration: typo3_frontend::fal_configuration(
            &instance.system,
            &instance.backend,
            &backend.graphics,
        ),
        case_sensitive_file_system: backend.case_sensitive_file_system,
        http_client: backend.http_client.clone(),
    };
    let mut instance = Instance::boot(instance)
        .map_err(|error| Error(format!("instance does not boot: {error}")))?;
    instance.set_fal(fal);
    instance.set_user_functions(registration.user_functions);
    instance.set_extbase(typo3_backend::snapshot::extbase(
        environment,
        registration.extensions,
    ));
    instance.skips_unsupported_content = environment["skipUnsupportedContent"] == true;
    if instance.skips_unsupported_content {
        let registry = instance.extbase().registry.clone();
        left_out::report(&left_out::find(
            environment,
            &instance.connection,
            &registry,
        )?);
    }
    let backend = Backend::boot(&instance, backend)
        .map_err(|error| Error(format!("backend does not boot: {error}")))?;
    Ok((instance, backend))
}

/// Finds the GraphicsMagick or ImageMagick binary on this host: in `GFX/processor_path` or else
/// in `PATH`. Without it images are not processed, as upstream with
/// `GFX/processor_enabled = false`: the frontend shows the original files. Returns the name of a
/// missing binary.
fn find_processor(graphics: &mut Array) -> Option<String> {
    let setting = |name: &str| {
        graphics
            .get(&Key::from(name))
            .cloned()
            .unwrap_or(Value::Null)
    };
    if !setting("processor_enabled").to_bool() {
        return None;
    }
    let string = |name: &str| setting(name).as_str().unwrap_or_default().to_string();
    let binary = if string("processor") == "GraphicsMagick" {
        "gm"
    } else {
        "convert"
    };
    if Path::new(&string("processor_path")).join(binary).is_file() {
        return None;
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    match std::env::split_paths(&path).find(|directory| directory.join(binary).is_file()) {
        Some(directory) => {
            graphics.insert(
                "processor_path",
                format!("{}/", directory.display()).as_str(),
            );
            None
        }
        None => {
            eprintln!(
                "{binary} not found: image processing disabled (GFX/processor_enabled = false)"
            );
            graphics.insert("processor_enabled", false);
            Some(binary.to_string())
        }
    }
}

/// The directories public files are served from: `Resources/Public/` of the packages (also
/// as `_assets/<hash>/`), `typo3temp/` and the default storage `fileadmin/`. Those of other
/// storages come from the database.
fn public_directories(config: &Config, environment: &Json) -> PublicDirectories {
    let project_path = environment["projectPath"].as_str().unwrap_or("/instance");
    let mut directories = vec![
        ("/typo3temp/".to_string(), config.instance.join("typo3temp")),
        ("/fileadmin/".to_string(), config.instance.join("fileadmin")),
    ];
    for package in environment["packages"].as_array().into_iter().flatten() {
        let path = package["path"].as_str().unwrap_or_default();
        let real = PathBuf::from(package["realPath"].as_str().unwrap_or_default());
        let Some(relative) = path.strip_prefix(project_path) else {
            continue;
        };
        directories.push((
            format!("{relative}Resources/Public/"),
            real.join("Resources/Public"),
        ));
        let hash: String = Md5::digest(relative.trim_start_matches('/').as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        directories.push((format!("/_assets/{hash}/"), real.join("Resources/Public")));
    }
    directories
}

/// URL prefixes with the directories they are served from.
type PublicDirectories = Vec<(String, PathBuf)>;

/// The public storages besides `fileadmin/`: directories of their own in the instance, as a web
/// server would serve them.
fn public_storages(config: &Config, connection: &typo3_database::Connection) -> PublicDirectories {
    let rows = connection.fetch_all(
        "SELECT configuration FROM sys_file_storage WHERE driver = 'Local' AND is_public = 1 AND is_online = 1",
        &[],
    );
    let private = ["fileadmin", "typo3conf", "typo3temp", "typo3", "snapshots"];
    rows.unwrap_or_default()
        .iter()
        .filter_map(|row| {
            let xml = row["configuration"].as_string();
            let settings =
                typo3_resource::flexform::convert_flex_form_content_to_array(&xml).ok()?;
            let setting = |name: &str| {
                let value = settings.get(&Key::from(name))?;
                value.as_str().map(str::to_string)
            };
            let path = setting("basePath")?;
            let path = path.trim_matches('/');
            let parts: Vec<&str> = path.split('/').collect();
            let is_inside = setting("pathType").as_deref() == Some("relative")
                && parts
                    .iter()
                    .all(|part| !part.is_empty() && !part.starts_with('.'))
                && !private.contains(&parts[0].to_lowercase().as_str());
            is_inside.then(|| (format!("/{path}/"), config.instance.join(path)))
        })
        .collect()
}

/// Runs TYPO3 requests on the current thread until the channel closes.
fn work(config: &Config, instance: &Instance, backend: &Backend, jobs: mpsc::Receiver<Job>) {
    let flushed = command::flushed_file(&config.instance);
    let last_flush = || {
        let file = std::fs::metadata(&flushed);
        file.and_then(|file| file.modified()).ok()
    };
    let mut seen = last_flush();
    for job in jobs {
        // A command in another process has changed something
        let flush = last_flush();
        if flush != seen {
            seen = flush;
            typo3_core::PageCaches::flush(&instance.page_cache);
        }
        let files: Vec<String> = job.uploads.iter().map(|file| file.name.clone()).collect();
        let (response, problem) = handle(instance, backend, &job.request, job.uploads);
        let problem = problem.map(|text| Problem(without_values(&text, &job.request, &files)));
        let _ = job.reply.send((response, problem));
    }
}

fn error_response(status: u16, title: &str, message: &str) -> Response {
    let escape = |text: &str| {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    Response::html(
        &format!(
            "<!DOCTYPE html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><title>{}</title></head><body><h1>{}</h1><p>{}</p></body></html>",
            escape(title),
            escape(title),
            escape(message)
        ),
        status,
        &[],
    )
}

/// A message without cookies, form fields, query values and names of uploaded files, which may
/// be secret.
fn without_values(message: &str, request: &IncomingRequest, files: &[String]) -> String {
    let query = request.url.split_once('?').map_or("", |(_, query)| query);
    let form = request.body.as_deref().unwrap_or_default();
    let fields = query.split('&').chain(form.split('&'));
    let mut values: Vec<String> = fields
        .filter_map(|field| Some(field.split_once('=')?.1))
        .map(|value| typo3_routing::php::urldecode(value.as_bytes()))
        .map(|value| String::from_utf8_lossy(&value).into_owned())
        .chain(request.cookies.values().cloned())
        .chain(files.iter().cloned())
        // Shorter ones are parts of ordinary words
        .filter(|value| value.chars().count() > 3)
        .collect();
    values.sort_by_key(|value| std::cmp::Reverse(value.len()));
    values
        .iter()
        .fold(message.to_string(), |text, value| text.replace(value, "…"))
}

/// One request through `index.php`: the backend for backend routes, else the frontend. A failure
/// comes with its message.
fn handle(
    instance: &Instance,
    backend: &Backend,
    incoming: &IncomingRequest,
    uploads: Vec<Upload>,
) -> (Response, Option<String>) {
    let failure = |status: u16, title: &str, message: String| {
        (error_response(status, title, &message), Some(message))
    };
    let request = match server_request(incoming, &instance.environment.public_path) {
        Ok(request) => request,
        Err(error) => return failure(400, "Bad Request", error.to_string()),
    };
    let mut globals = RequestGlobals::now();
    for upload in uploads {
        match uploaded_file(instance, &globals, upload) {
            Ok(file) => globals.uploaded_files.push(file),
            Err(error) => return failure(500, "Upload failed", error.to_string()),
        }
    }
    let uploaded_files = globals.uploaded_files.clone();
    let frontend_id = typo3_frontend::RequestId {
        short: globals.request_id.short.clone(),
        nonce: globals.request_id.nonce.clone(),
    };
    let frontend_globals = typo3_frontend::RequestGlobals {
        microtime: globals.request_id.microtime as f64 / 1_000_000.0,
        collect_garbage: globals.collect_garbage,
        ..typo3_frontend::RequestGlobals::at(globals.exec_time, frontend_id)
    };
    let result = CoreApplication::new(instance, backend).handle(request, globals, |mut request| {
        request.uploaded_files = uploaded_files;
        typo3_frontend::Application::new(instance)
            .handle(request, frontend_globals)
            .map_err(|error| match error {
                typo3_frontend::Error::Unsupported(what) => typo3_backend::Error::Unsupported(what),
                typo3_frontend::Error::Status {
                    status,
                    title,
                    message,
                    code,
                } => typo3_backend::Error::Status {
                    class: "TYPO3\\CMS\\Core\\Error\\Http\\StatusException".into(),
                    status,
                    title,
                    message,
                    code,
                },
                other => typo3_backend::Error::Engine(other.to_string()),
            })
    });
    match result {
        Ok(response) => {
            let problem = (!response.problems.is_empty()).then(|| response.problems.join("; "));
            (response, problem)
        }
        Err(typo3_backend::Error::Unsupported(what)) => {
            failure(501, "Not supported by the Rust port yet", what)
        }
        Err(typo3_backend::Error::Status {
            status,
            title,
            message,
            ..
        }) => failure(status, &title, message),
        Err(_) if !instance.connection.is_available() => failure(
            503,
            "The database is not available",
            "The database server does not answer. The page works again as soon as it is back."
                .into(),
        ),
        Err(error) => failure(500, "Oops, an error occurred!", error.to_string()),
    }
}

/// Writes an uploaded file to `typo3temp/var/transient/` like PHP writes it to its upload
/// directory; FAL moves it from there.
fn uploaded_file(
    instance: &Instance,
    globals: &RequestGlobals,
    upload: Upload,
) -> std::io::Result<(String, typo3_resource::UploadedFile)> {
    let path = format!(
        "{}/typo3temp/var/transient/upload-{}-{}",
        instance.environment.project_path,
        globals.request_id.short,
        upload.field.replace(['/', '[', ']'], "_")
    );
    let real = instance.environment.real_path(&path);
    if let Some(parent) = real.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&real, &upload.content)?;
    Ok((
        upload.field,
        typo3_resource::UploadedFile {
            temporary_path: path,
            size: upload.content.len() as i64,
            error: 0,
            client_filename: upload.name,
            client_media_type: upload.media_type,
            is_array: false,
        },
    ))
}

/// Starts the worker thread with the booted instance; fails if the instance does not boot.
fn start_worker(
    config: Config,
    environment: Json,
    database: ConnectionParameters,
) -> Result<(mpsc::Sender<Job>, PublicDirectories), Error> {
    let (sender, receiver) = mpsc::channel::<Job>();
    let (ready, booted) = mpsc::channel::<Result<PublicDirectories, Error>>();
    std::thread::Builder::new()
        .name("typo3".into())
        .spawn(move || {
            let wait = crate::database::wait_at_start();
            let booted = crate::database::connect(&database, wait)
                .and_then(|connection| boot(&config, &environment, connection));
            match booted {
                Ok((instance, backend)) => {
                    let _ = ready.send(Ok(public_storages(&config, &instance.connection)));
                    work(&config, &instance, &backend, receiver);
                    // Whatever still refers to the instance, its connection ends with it.
                    instance.connection.close();
                }
                Err(error) => {
                    let _ = ready.send(Err(error));
                }
            }
        })
        .map_err(|error| Error(error.to_string()))?;
    let storages = booted.recv().map_err(|error| Error(error.to_string()))??;
    Ok((sender, storages))
}

/// Serves until the listener fails.
pub async fn serve(listener: TcpListener, config: Config) -> Result<(), Error> {
    axum::serve(
        listener,
        Site::boot(config)?
            .router()
            .into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await
    .map_err(|error| Error(error.to_string()))
}

fn content_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/vnd.microsoft.icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "eot" => "application/vnd.ms-fontobject",
        "html" | "htm" => "text/html; charset=utf-8",
        "txt" => "text/plain; charset=utf-8",
        "xml" => "application/xml",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

/// A public file for the URL path, if there is one. Neither the path nor a symbolic link leads out
/// of the public directory; `typo3temp/var/` is private as in the `.htaccess` of TYPO3.
fn public_file(public_directories: &[(String, PathBuf)], path: &str) -> Option<PathBuf> {
    let decoded =
        String::from_utf8_lossy(&typo3_routing::php::rawurldecode(path.as_bytes())).into_owned();
    let (prefix, directory) = public_directories
        .iter()
        .filter(|(prefix, _)| decoded.starts_with(prefix.as_str()))
        .max_by_key(|(prefix, _)| prefix.len())?;
    let directory = directory.canonicalize().ok()?;
    let file = directory
        .join(decoded[prefix.len()..].trim_start_matches('/'))
        .canonicalize()
        .ok()?;
    let relative = file.strip_prefix(&directory).ok()?;
    // Files like `.htaccess` are private there, too
    let is_hidden = relative
        .components()
        .any(|part| part.as_os_str().as_encoded_bytes().starts_with(b"."));
    let private = is_hidden || prefix == "/typo3temp/" && relative.starts_with("var");
    (file.is_file() && !private).then_some(file)
}

async fn dispatch(
    State(site): State<Site>,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
    request: Request,
) -> HttpResponse {
    let path = request.uri().path().to_string();
    let (worker, file, max_request_size) = {
        let booted = site.booted.read().unwrap_or_else(PoisonError::into_inner);
        let file = public_file(&booted.public_directories, &path);
        (booted.worker.clone(), file, booted.max_request_size)
    };
    if let Some(file) = file {
        return match tokio::fs::read(&file).await {
            Ok(contents) => HttpResponse::builder()
                .header("Content-Type", content_type(&file))
                .extension(PublicFile)
                .body(Body::from(contents))
                .unwrap_or_default(),
            Err(_) => status(StatusCode::NOT_FOUND),
        };
    }
    let (incoming, uploads) = match incoming_request(request, remote, max_request_size).await {
        Ok(incoming) => incoming,
        Err(code) => return status(code),
    };
    let (reply, response) = oneshot::channel();
    let sent = worker
        .send(Job {
            request: incoming,
            uploads,
            reply,
        })
        .is_ok();
    drop(worker);
    if !sent {
        return status(StatusCode::SERVICE_UNAVAILABLE);
    }
    match response.await {
        Ok((response, problem)) => {
            if response.delay > 0 {
                tokio::time::sleep(Duration::from_millis(response.delay.into())).await;
            }
            let mut response = http_response(response);
            if let Some(problem) = problem {
                response.extensions_mut().insert(problem);
            }
            response
        }
        Err(_) => status(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

fn status(code: StatusCode) -> HttpResponse {
    HttpResponse::builder()
        .status(code)
        .body(Body::empty())
        .unwrap_or_default()
}

/// The parts of an HTTP request TYPO3 reads.
async fn incoming_request(
    request: Request,
    remote: SocketAddr,
    max_request_size: usize,
) -> Result<(IncomingRequest, Vec<Upload>), StatusCode> {
    let (parts, body) = request.into_parts();
    let host = parts
        .headers
        .get("host")
        .and_then(|host| host.to_str().ok())
        .unwrap_or("localhost")
        .to_string();
    let path_and_query = parts
        .uri
        .path_and_query()
        .map_or("/", |pq| pq.as_str())
        .to_string();
    let mut headers = Vec::new();
    let mut cookies = IndexMap::new();
    for (name, value) in &parts.headers {
        let Ok(value) = value.to_str() else {
            continue;
        };
        if name == "cookie" {
            for pair in value.split(';') {
                if let Some((name, value)) = pair.trim().split_once('=') {
                    let value =
                        String::from_utf8_lossy(&typo3_routing::php::urldecode(value.as_bytes()))
                            .into_owned();
                    cookies
                        .entry(name.replace(['.', ' '], "_"))
                        .or_insert(value);
                }
            }
        }
        headers.push((header_name(name.as_str()), value.to_string()));
    }
    let content_type = parts
        .headers
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let is_report = content_type == "application/csp-report";
    let max_request_size = match is_report {
        true => typo3_csp::MAX_REPORT_SIZE.min(max_request_size),
        false => max_request_size,
    };
    let bytes = to_bytes(body, max_request_size).await.map_err(|error| {
        let source = std::error::Error::source(&error);
        match source.is_some_and(|source| source.is::<http_body_util::LengthLimitError>()) {
            true => StatusCode::PAYLOAD_TOO_LARGE,
            false => StatusCode::BAD_REQUEST,
        }
    })?;
    let mut uploads = Vec::new();
    let body = if parts.method != "POST" {
        None
    } else if content_type.starts_with("application/x-www-form-urlencoded") {
        Some(String::from_utf8_lossy(&bytes).into_owned())
    } else if content_type.starts_with("multipart/form-data") {
        multipart_fields(&content_type, &bytes, &mut uploads)
    } else if is_report {
        Some(String::from_utf8_lossy(&bytes).into_owned())
    } else {
        None
    };
    let incoming = IncomingRequest {
        method: parts.method.to_string(),
        url: format!("http://{host}{path_and_query}"),
        headers,
        cookies,
        body,
        remote_address: remote.ip().to_string(),
        server: IndexMap::new(),
    };
    Ok((incoming, uploads))
}

/// The fields of a `multipart/form-data` body as URL-encoded form, which PHP would parse into
/// `$_POST` the same way; the uploaded files go to `uploads`.
fn multipart_fields(content_type: &str, body: &[u8], uploads: &mut Vec<Upload>) -> Option<String> {
    let boundary = content_type
        .split(';')
        .filter_map(|part| part.trim().strip_prefix("boundary="))
        .next()?
        .trim_matches('"');
    let delimiter = format!("--{boundary}");
    let mut fields = Vec::new();
    for part in split_bytes(body, delimiter.as_bytes()).into_iter().skip(1) {
        if part.starts_with(b"--") {
            break;
        }
        let part = part.strip_prefix(b"\r\n").unwrap_or(part);
        let Some(end) = part.windows(4).position(|window| window == b"\r\n\r\n") else {
            continue;
        };
        let head = String::from_utf8_lossy(&part[..end]);
        let content = &part[end + 4..];
        let content = content.strip_suffix(b"\r\n").unwrap_or(content);
        let disposition = head.lines().find(|line| {
            line.to_ascii_lowercase()
                .starts_with("content-disposition:")
        })?;
        let parameter = |key: &str| {
            disposition
                .split(';')
                .filter_map(|item| item.trim().strip_prefix(key))
                .next()
                .map(|value| value.trim_matches('"').to_string())
        };
        let name = parameter("name=")?;
        if let Some(file_name) = parameter("filename=") {
            if !file_name.is_empty() {
                let media_type = head
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .starts_with("content-type:")
                            .then(|| line["content-type:".len()..].trim().to_string())
                    })
                    .unwrap_or_default();
                uploads.push(Upload {
                    field: name,
                    name: file_name,
                    media_type,
                    content: content.to_vec(),
                });
            }
            continue;
        }
        let value = String::from_utf8_lossy(content);
        fields.push(format!(
            "{}={}",
            typo3_routing::php::rawurlencode(name.as_bytes()),
            typo3_routing::php::rawurlencode(value.as_bytes())
        ));
    }
    Some(fields.join("&"))
}

/// `body` split at every occurrence of `delimiter`.
fn split_bytes<'b>(body: &'b [u8], delimiter: &[u8]) -> Vec<&'b [u8]> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut index = 0;
    while index + delimiter.len() <= body.len() {
        if &body[index..index + delimiter.len()] == delimiter {
            parts.push(&body[start..index]);
            index += delimiter.len();
            start = index;
        } else {
            index += 1;
        }
    }
    parts.push(&body[start..]);
    parts
}

/// Header names as clients usually send them ("accept-language" => "Accept-Language").
fn header_name(name: &str) -> String {
    name.split('-')
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join("-")
}

fn http_response(response: Response) -> HttpResponse {
    let body = match &response.file {
        Some(file) => match std::fs::read(file) {
            Ok(content) => Body::from(content),
            Err(error) => {
                return http_response(error_response(
                    500,
                    "Oops, an error occurred!",
                    &error.to_string(),
                ));
            }
        },
        None => match response.binary_body {
            Some(body) => Body::from(body),
            None => Body::from(response.body),
        },
    };
    // PHP's `header()` makes a 302 of a response with an address, which browsers would not follow
    // otherwise; step-up authentication relies on it.
    let has_address = response.headers.has("Location") && !response.headers.has("WWW-Authenticate");
    let status = if has_address && !matches!(response.status, 201 | 300..=399) {
        302
    } else {
        response.status
    };
    let mut builder = HttpResponse::builder()
        .status(StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR));
    if let Some(headers) = builder.headers_mut() {
        for (name, values) in response.headers.all() {
            let Ok(name) = HeaderName::from_bytes(name.as_bytes()) else {
                continue;
            };
            for value in values {
                if let Ok(value) = HeaderValue::from_str(value) {
                    headers.append(name.clone(), value);
                }
            }
        }
        // PHP's `default_mimetype`
        headers
            .entry(CONTENT_TYPE)
            .or_insert(HeaderValue::from_static("text/html; charset=UTF-8"));
    }
    builder.body(body).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use typo3_datahandler::DataHandlerHook;

    use super::*;

    #[test]
    fn redirect_addresses_change_the_status_as_in_php() {
        for (status, header, sent) in [
            (401, "location", 302),
            (200, "Location", 302),
            (404, "location", 302),
            (201, "location", 201),
            (303, "location", 303),
            (401, "X-Other", 401),
        ] {
            let mut response = Response::new(status);
            response.headers.set(header, vec!["/x".into()]);
            assert_eq!(http_response(response).status(), sent, "{status} {header}");
        }
    }

    #[test]
    fn problems_do_not_repeat_what_a_request_sent() {
        let request = IncomingRequest {
            method: "POST".into(),
            url: "http://localhost/typo3/module?token=a1b2c3&id=12".into(),
            headers: Vec::new(),
            cookies: [("be_typo_user".to_string(), "eyJhbGciOi".to_string())].into(),
            body: Some("p_field=s%C3%BCper+secret&x=no".into()),
            remote_address: "127.0.0.1".into(),
            server: IndexMap::new(),
        };
        let message = "no a1b2c3, eyJhbGciOi, \"süper secret\", Mr X.pdf for 12";
        assert_eq!(
            without_values(message, &request, &["Mr X.pdf".into()]),
            "no …, …, \"…\", … for 12"
        );
    }

    #[test]
    fn only_active_system_extensions_are_registered() {
        let keys = |packages: Json| {
            let extensions = system_extensions(&serde_json::json!({ "packages": packages }));
            let keys = extensions
                .iter()
                .map(|extension| extension.key().to_owned());
            keys.collect::<Vec<_>>()
        };
        let package = |key: &str| serde_json::json!({ "key": key });
        assert!(keys(Json::Null).is_empty());
        assert!(keys(vec![package("core")].into()).is_empty());
        assert_eq!(
            keys(vec![package("core"), package("felogin")].into()),
            ["felogin"]
        );
        assert_eq!(keys(vec![package("beuser")].into()), ["beuser"]);
        assert_eq!(keys(vec![package("form")].into()), ["form"]);
    }

    struct Guard;

    impl DataHandlerHook for Guard {}

    #[test]
    fn a_node_with_rust_code_is_no_longer_uncalled() {
        let entry = |kind: &str, class: &str| json!({"extension": "my_ext", "kind": kind, "class": class, "isCheck": false});
        let environment = json!({"uncalled": [
            entry("FormEngine node", "\\My\\Element"),
            entry("FormEngine node", "My\\Other"),
            entry("FormEngine node resolver", "My\\Element"),
        ]});
        let extension = Extension::new("my_ext");
        let extension = extension.form_node("My\\element", |_| Ok(Default::default()));
        let registration = Registration {
            extensions: vec![extension],
            user_functions: UserFunctions::default(),
            items_processors: HashMap::new(),
        };
        let left = uncalled(&environment, &registration).unwrap();
        let left = left.iter().map(|entry| (&*entry.kind, &*entry.class));
        let left: Vec<_> = left.collect();
        let resolver = ("FormEngine node resolver", "My\\Element");
        assert_eq!(left, [("FormEngine node", "My\\Other"), resolver]);
    }

    #[test]
    fn a_hook_with_rust_code_is_no_longer_uncalled() {
        let hook = "hook processCmdmapClass (t3lib/class.t3lib_tcemain.php)";
        let entry = |kind: &str, class: &str| json!({"extension": "my_ext", "kind": kind, "class": class, "isCheck": true});
        let environment = json!({
            "uncalled": [
                entry(hook, "\\My\\Guard"),
                entry(hook, "My\\Other"),
                entry("middleware", "My\\Guard"),
            ],
            "dataHandlerHooks": {"processCmdmapClass": ["\\My\\Guard", "My\\Other"]},
        });
        let registration = |class: &str| Registration {
            extensions: vec![Extension::new("my_ext").data_handler_hook(class, Guard)],
            user_functions: UserFunctions::default(),
            items_processors: HashMap::new(),
        };
        let left = uncalled(&environment, &registration("my\\guard")).unwrap();
        let left = left.iter().map(|entry| (&*entry.kind, &*entry.class));
        let left: Vec<_> = left.collect();
        assert_eq!(left, [(hook, "My\\Other"), ("middleware", "My\\Guard")]);
        let error = uncalled(&environment, &registration("My\\Missing")).unwrap_err();
        assert!(
            error.0.contains("My\\Missing would never run"),
            "{}",
            error.0
        );
    }
}
