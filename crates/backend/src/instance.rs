//! The booted backend of an instance: what the DI container and `TYPO3_CONF_VARS` provide to
//! the backend application beyond the frontend [`typo3_frontend::Instance`].

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use typo3_core::CoreEvent;
use typo3_frontend::Instance;
use typo3_page_renderer::resource::VersionNumberInFilename;
use typo3_page_renderer::{ImportMaps, Package as ResourcePackage, SystemResources};
use typo3_php::{Array, Key, Value};

use crate::event::BeforeModuleCreationEvent;
use crate::module::ModuleRegistry;
use crate::php::{key_string, path, to_string};
use crate::routing::Router;
use crate::security::HashService;

/// What a booted backend needs beyond the frontend instance.
#[derive(Debug, Clone, Default)]
pub struct BackendConfiguration {
    /// `$GLOBALS['TYPO3_CONF_VARS']['BE']`.
    pub backend: Array,
    /// `$GLOBALS['TYPO3_CONF_VARS']['EXTENSIONS']`.
    pub extensions: Array,
    /// `$GLOBALS['TYPO3_CONF_VARS']['EXTCONF']` (the login providers below `backend`).
    pub extconf: Array,
    /// `$GLOBALS['TYPO3_CONF_VARS']['LANG']`.
    pub lang: Array,
    /// `$GLOBALS['TYPO3_CONF_VARS']['RTE']` (the presets of the rich text editor).
    pub rte: Array,
    /// The modes and addons of the code editor (`Configuration/Backend/T3editor/*.php` of the
    /// packages), with their JavaScript modules as instruction states.
    pub code_editor: Array,
    /// `GeneralUtility::getMaxUploadFileSize()` in KB as PHP computes it; 0 when unknown.
    pub max_upload_file_size: i64,
    /// `Environment::getLabelsPath()`.
    pub labels_path: String,
    /// The routes of the packages and of their modules: identifier => path, methods, defaults,
    /// requirements, aliases and options.
    pub routes: Array,
    /// `Configuration/JavaScriptModules.php` of each package key that has one.
    pub javascript_modules: HashMap<String, Array>,
    /// The package versions (`ext_emconf`/composer), which import map URLs depend on.
    pub package_versions: HashMap<String, String>,
    /// The import maps as the "assets" cache holds them; computed when `None`.
    pub import_maps: Option<Vec<(String, Array)>>,
    /// `IconRegistry::getBackendIconsCacheIdentifier()`, derived from the package states.
    pub backend_icons_cache_identifier: String,
    /// `PackageDependentCacheIdentifier` with "JavaScriptLanguageDomain".
    pub javascript_language_domain_cache_identifier: String,
    /// The merged `Configuration/Backend/Modules.php` of the packages (`backend.modules`).
    pub modules: Vec<(String, Array)>,
    /// `SiteTcaConfiguration::getTca()`: the tables of the site configuration forms.
    pub site_tca: typo3_core::Tca,
    /// What the system information toolbar item shows of the runtime.
    pub system_information: SystemInformation,
    /// `Environment::isCli()`: the functional oracles run on the command line, where flash
    /// messages are rendered as plain text.
    pub cli: bool,
    /// `$GLOBALS['TYPO3_CONF_VARS']['GFX']`.
    pub graphics: Array,
    /// Whether FAL treats the file system as case sensitive although the host's is not (the
    /// recordings come from Linux).
    pub case_sensitive_file_system: bool,
    /// Rust handlers by the `itemsProcFunc` reference they replace.
    pub items_processors: HashMap<String, crate::items_processor::ItemsProcessor>,
    /// What extensions register and no Rust code calls; `None` when nobody looked for it.
    pub uncalled: Option<Vec<typo3_configuration::uncalled::Registration>>,
    /// The binary for image processing the server did not find.
    pub missing_processor: Option<String>,
    /// The HTTP client of the host, for the lookups of online media.
    pub http_client: Option<std::rc::Rc<dyn typo3_resource::online_media::HttpClient>>,
}

/// The runtime the system information toolbar item describes: PHP upstream, recorded by the
/// oracles; the port's own values otherwise.
#[derive(Debug, Clone)]
pub struct SystemInformation {
    pub php_version: String,
    /// `PHP_OS . ' ' . php_uname('r')`.
    pub operating_system: String,
    /// `PHP_OS_FAMILY`.
    pub operating_system_family: String,
    /// `$_SERVER['SERVER_SOFTWARE']`.
    pub web_server: String,
    /// "xdebug 3.3.0" and the like.
    pub debuggers: Vec<String>,
    /// Connection name => `getPlatformServerVersion()`.
    pub databases: Vec<(String, String)>,
    pub composer_mode: bool,
    /// `date_default_timezone_get()`.
    pub timezone: String,
}

impl Default for SystemInformation {
    fn default() -> Self {
        Self {
            php_version: format!("none (Rust port {})", env!("CARGO_PKG_VERSION")),
            operating_system: std::env::consts::OS.to_string(),
            operating_system_family: match std::env::consts::OS {
                "linux" => "Linux",
                "macos" => "Darwin",
                "windows" => "Windows",
                _ => "Unknown",
            }
            .to_string(),
            web_server: "typo3-rust".to_string(),
            debuggers: Vec::new(),
            databases: vec![("Default".to_string(), "SQLite".to_string())],
            composer_mode: true,
            timezone: "UTC".to_string(),
        }
    }
}

/// A booted backend.
pub struct Backend {
    pub configuration: BackendConfiguration,
    pub router: Rc<Router>,
    pub modules: ModuleRegistry,
    pub(crate) resources: Rc<SystemResources>,
    pub(crate) import_maps: ImportMaps,
    pub(crate) localization: Rc<typo3_localization::Localization>,
    pub(crate) tca: Rc<typo3_core::Tca>,
    pub(crate) icon_factory: Rc<typo3_fluid_typo3::icon::IconFactory>,
    /// The ViewHelper namespaces of the active packages.
    pub(crate) fluid_namespaces: indexmap::IndexMap<String, Vec<String>>,
    pub(crate) hash: HashService,
    /// Password hashes the status report checked, and whether the password is a well-known one.
    pub(crate) known_passwords: RefCell<HashMap<String, bool>>,
    /// The rate limiter storage (the "ratelimiter" cache).
    pub(crate) rate_limits: RefCell<typo3_authentication::rate_limiter::Storage>,
}

impl Backend {
    /// The English text of a label, for the console.
    pub fn english_label(&self, label: &str) -> Result<String, crate::Error> {
        let english = typo3_localization::LocaleArgument::Key("en");
        let language = self.localization.create_language_service(english);
        language
            .sl(label)
            .map_err(crate::controller::localization_error)
    }

    /// Boots the backend of an instance.
    pub fn boot(
        instance: &Instance,
        configuration: BackendConfiguration,
    ) -> Result<Self, crate::Error> {
        let environment = &instance.environment;
        let modules = ModuleRegistry::with_events(&configuration.modules, &instance.events)?;
        let mut routes = configuration.routes.clone();
        if instance
            .events
            .has_listeners(BeforeModuleCreationEvent::CLASS)
        {
            // The routes come from the configuration the listeners have changed
            routes = routes
                .iter()
                .filter(|(_, route)| match route {
                    Value::Array(route) => path(route, &["options", "module"]).is_none(),
                    _ => true,
                })
                .map(|(identifier, route)| (identifier.clone(), route.clone()))
                .collect();
            modules.add_routes(&mut routes)?;
        }
        let router = Rc::new(Router::new(&routes, &modules)?);
        let mut resource_packages: Vec<ResourcePackage> = instance
            .packages
            .active
            .iter()
            .map(|package| {
                let mut resource_package = ResourcePackage::extension(
                    &package.key,
                    package.composer_name.as_deref(),
                    &package.path,
                    configuration
                        .package_versions
                        .get(&package.key)
                        .map_or("", String::as_str),
                    environment,
                );
                resource_package.javascript_modules =
                    configuration.javascript_modules.get(&package.key).cloned();
                resource_package
            })
            .collect();
        resource_packages.push(ResourcePackage::app(environment));
        let resources = Rc::new(SystemResources {
            environment: environment.clone(),
            packages: resource_packages,
            files: Default::default(),
            storages: Vec::new(),
            fileadmin_dir: "fileadmin/".to_string(),
            version_number_in_filename: VersionNumberInFilename {
                frontend: path(&instance.frontend, &["versionNumberInFilename"])
                    .is_some_and(Value::to_bool),
                backend: path(&configuration.backend, &["versionNumberInFilename"])
                    .is_some_and(Value::to_bool),
            },
        });
        let encryption_key = path(&instance.system, &["encryptionKey"])
            .map(to_string)
            .unwrap_or_default();
        let import_maps: ImportMaps = Rc::new(match &configuration.import_maps {
            Some(maps) => maps.clone(),
            None => {
                let development = instance.application_context.starts_with("Development");
                let bust = typo3_page_renderer::javascript::import_map_bust(
                    &resources,
                    encryption_key.as_bytes(),
                    development.then(|| {
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map_or(0, |d| d.as_secs() as i64)
                    }),
                );
                typo3_page_renderer::javascript::compute_import_maps(&resources, Some(&bust))
            }
        });
        let localization = Rc::new(typo3_localization::Localization::new(
            environment.clone(),
            instance.packages.clone(),
            configuration.labels_path.clone(),
            localization_configuration(&configuration.lang, &instance.system),
        ));
        let tca = Rc::new(instance.tca.clone());
        let registry = typo3_fluid_typo3::icon::IconRegistry::new(
            environment,
            &instance.packages,
            &tca,
            &tca.table_names(),
        )
        .map_err(crate::view::fluid_error)?;
        let icon_factory = Rc::new(typo3_fluid_typo3::icon::IconFactory::new(
            registry,
            typo3_fluid_typo3::icon::IconFactoryConfiguration::default(),
            resources.clone(),
            instance.packages.clone(),
            tca.clone(),
        ));
        let configured_namespaces = match path(&instance.system, &["fluid", "namespaces"]) {
            Some(Value::Array(namespaces)) => namespaces
                .iter()
                .map(|(key, list)| {
                    let list = match list {
                        Value::Array(list) => list.values().map(to_string).collect(),
                        other => vec![to_string(other)],
                    };
                    (key_string(key), list)
                })
                .collect(),
            _ => indexmap::IndexMap::new(),
        };
        let fluid_namespaces = typo3_fluid_typo3::context::fluid_namespaces(
            &instance.packages,
            &configured_namespaces,
        );
        Ok(Self {
            router,
            modules,
            resources,
            import_maps,
            localization,
            tca,
            icon_factory,
            fluid_namespaces,
            hash: HashService { encryption_key },
            known_passwords: RefCell::new(HashMap::new()),
            rate_limits: RefCell::new(HashMap::new()),
            configuration,
        })
    }

    /// `$GLOBALS['TYPO3_CONF_VARS']['BE'][...]`.
    pub(crate) fn be(&self, keys: &[&str]) -> Option<&Value> {
        path(&self.configuration.backend, keys)
    }

    pub(crate) fn be_int(&self, keys: &[&str]) -> i64 {
        self.be(keys).map(crate::php::to_int).unwrap_or(0)
    }

    pub(crate) fn be_string(&self, keys: &[&str]) -> String {
        self.be(keys).map(to_string).unwrap_or_default()
    }

    /// `ExtensionConfiguration->get('backend')`.
    pub(crate) fn backend_extension_configuration(&self) -> Array {
        match self.configuration.extensions.get(&Key::from("backend")) {
            Some(Value::Array(configuration)) => configuration.clone(),
            _ => Array::new(),
        }
    }
}

fn localization_configuration(lang: &Array, system: &Array) -> typo3_localization::Configuration {
    let mut configuration = typo3_localization::Configuration::default();
    if let Some(priority) = path(lang, &["format", "priority"]) {
        configuration.format_priority = Some(to_string(priority));
    }
    if let Some(require) = path(lang, &["requireApprovedLocalizations"]) {
        configuration.require_approved_localizations = require.to_bool();
    }
    if let Some(Value::Array(overrides)) = path(lang, &["resourceOverrides"]) {
        configuration.resource_overrides = overrides.clone();
    }
    if let Some(Value::Array(locales)) = path(lang, &["availableLocales"]) {
        configuration.available_locales = locales.values().map(to_string).collect();
    }
    if let Some(Value::Array(user)) = path(system, &["localization", "locales", "user"]) {
        configuration.user_locales = user
            .iter()
            .map(|(key, name)| (key_string(key), to_string(name)))
            .collect();
    }
    if let Some(Value::Array(dependencies)) =
        path(system, &["localization", "locales", "dependencies"])
    {
        configuration.locale_dependencies = dependencies.clone();
    }
    configuration
}
