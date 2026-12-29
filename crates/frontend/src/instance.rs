//! The booted instance: what `Bootstrap::init()` and the DI container provide to the
//! frontend application, built from explicit input instead of globals.

use std::collections::HashMap;
use std::rc::Rc;

use indexmap::IndexMap;
use typo3_core::cache::PageCaches;
use typo3_core::path::{DEFAULT_FILE_DENY_PATTERN, FileNameValidator};
use typo3_core::{Environment, Package, PackageManager, Tca};
use typo3_database::Connection;
use typo3_page_renderer::resource::VersionNumberInFilename;
use typo3_page_renderer::{Package as ResourcePackage, SystemResources};
use typo3_php::Value as PhpValue;
use typo3_site::{SetRegistry, SiteConfiguration, Sites};
use typo3_typoscript::include_tree::{Context as TypoScriptContext, FrontendConfiguration};

use crate::Error;
use crate::bridge::{php_path, php_string, php_to_site_array};
use crate::conditions;

/// Everything an instance is made of.
pub struct InstanceConfiguration {
    /// `Environment`: project and public path, plus the mounts that map them to directories.
    pub environment: Environment,
    /// `Environment::getContext()`, e.g. "Production" or "Testing".
    pub application_context: String,
    /// The active packages in loading order.
    pub packages: Vec<Package>,
    /// `$GLOBALS['TCA']`.
    pub tca: Tca,
    pub connection: Connection,
    /// `$GLOBALS['TYPO3_CONF_VARS']['FE']`.
    pub frontend: typo3_php::Array,
    /// `$GLOBALS['TYPO3_CONF_VARS']['SYS']`.
    pub system: typo3_php::Array,
    /// `$GLOBALS['TYPO3_CONF_VARS']['BE']`, which the authentication of backend users reads.
    pub backend: typo3_php::Array,
    /// The process environment (`getenv()`).
    pub env: HashMap<String, String>,
    /// The time site base variant conditions see; PHP reads the site configuration lazily
    /// during the first request.
    pub boot_time: i64,
}

/// The sites of an instance and the versions read after them. Older versions stay, as requests
/// borrow sites for as long as the instance.
struct SitesVersion {
    sites: Rc<Sites>,
    next: std::cell::OnceCell<Box<SitesVersion>>,
}

impl SitesVersion {
    fn latest(&self) -> &SitesVersion {
        let mut version = self;
        while let Some(next) = version.next.get() {
            version = next;
        }
        version
    }
}

/// A booted instance: sites, sets, TypoScript and resource configuration, database and TCA.
pub struct Instance {
    pub environment: Environment,
    pub application_context: String,
    pub packages: PackageManager,
    pub tca: Tca,
    /// `date_default_timezone_get()`: `SYS.phpTimeZone`, else UTC. Each request sets it for its thread.
    pub timezone: typo3_php::datetime::TimeZone,
    /// The database, shared with services that outlive a borrow of the instance.
    pub connection: Rc<Connection>,
    /// `$GLOBALS['TYPO3_CONF_VARS']['FE']`.
    pub frontend: typo3_php::Array,
    /// `$GLOBALS['TYPO3_CONF_VARS']['SYS']`.
    pub system: typo3_php::Array,
    /// `$GLOBALS['TYPO3_CONF_VARS']['BE']`.
    pub backend: typo3_php::Array,
    pub env: HashMap<String, String>,
    /// `tca`, shared with the services of content rendering.
    pub(crate) shared_tca: Rc<Tca>,
    /// Translations, icons and ViewHelper namespaces of Fluid views, created on first use.
    fluid: std::cell::OnceCell<Rc<crate::fluid::FluidInstance>>,
    fal_settings: std::cell::RefCell<Option<Rc<crate::fal::FalSettings>>>,
    sites: SitesVersion,
    pub set_registry: Rc<SetRegistry>,
    pub(crate) typoscript_context: TypoScriptContext,
    pub(crate) resources: Rc<SystemResources>,
    /// The routing configuration (encryption key, cHash settings) of `TYPO3_CONF_VARS`.
    pub routing: typo3_routing::Configuration,
    pub(crate) locales: typo3_localization::Locales,
    pub(crate) hash: typo3_authentication::security::HashService,
    /// The mutations of Content Security Policies the packages bring.
    pub policies: typo3_csp::PackageMutations,
    pub report_limiter: typo3_csp::ReportLimiter,
    pub(crate) url_hashes: crate::hash_contents::UrlHashes,
    /// The page cache; the backend flushes it.
    pub page_cache: crate::PageCache,
    /// The login rate limiter storage (the "ratelimiter" cache).
    pub rate_limits: Rc<std::cell::RefCell<typo3_authentication::rate_limiter::Storage>>,
    extbase: std::cell::RefCell<Rc<crate::extbase::ExtbaseSettings>>,
    user_functions: std::cell::RefCell<crate::UserFunctions>,
    /// The listeners of the extensions for the events of the core.
    pub events: typo3_core::Events,
    /// `SERVER.skipUnsupportedContent`: leaves out a content element that is not supported, instead
    /// of the page.
    pub skips_unsupported_content: bool,
}

impl Instance {
    /// What the TypoScript include tree reads from the instance.
    pub fn typoscript_context(&self) -> &TypoScriptContext {
        &self.typoscript_context
    }

    /// Boots the instance: collects the site sets of the packages and reads the site
    /// configurations below `<config path>/sites`.
    pub fn boot(configuration: InstanceConfiguration) -> Result<Self, Error> {
        let InstanceConfiguration {
            environment,
            application_context,
            packages,
            tca,
            connection,
            frontend,
            system,
            backend,
            env,
            boot_time,
        } = configuration;
        let timezone = crate::bridge::php_path(&system, &["phpTimeZone"]);
        let timezone = timezone.map(crate::bridge::php_string).unwrap_or_default();
        let timezone = typo3_php::datetime::configured_timezone(&timezone)
            .ok_or_else(|| Error::unsupported(format!("SYS.phpTimeZone \"{timezone}\"")))?;
        typo3_php::datetime::set_default_timezone(timezone);
        let packages = PackageManager { active: packages };
        let site_context = site_context(&environment, &packages, &env);
        let set_registry = SetRegistry::new(&site_context).map_err(site_error)?;
        let sites = resolve_sites(
            &site_context,
            &set_registry,
            &conditions::environment(
                &application_context,
                &system,
                &env,
                &packages,
                conditions::boot_context(boot_time),
            ),
        )?;
        let typoscript_context = TypoScriptContext {
            environment: environment.clone(),
            packages: packages.clone(),
            file_name_validator: FileNameValidator::new(DEFAULT_FILE_DENY_PATTERN),
            frontend: frontend_configuration(&frontend),
        };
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
            files: Default::default(),
            storages: Vec::new(),
            fileadmin_dir: "fileadmin/".to_string(),
            version_number_in_filename: VersionNumberInFilename {
                frontend: php_path(&frontend, &["versionNumberInFilename"])
                    .is_some_and(PhpValue::to_bool),
                backend: false,
            },
        });
        let routing = typo3_routing::Configuration {
            encryption_key: php_path(&system, &["encryptionKey"])
                .map(php_string)
                .unwrap_or_default(),
            cache_hash: match php_path(&frontend, &["cacheHash"]) {
                Some(PhpValue::Array(cache_hash)) => php_to_site_array(cache_hash),
                _ => typo3_site::Array::new(),
            },
            page_not_found_on_cache_hash_error: php_path(&frontend, &["pageNotFoundOnCHashError"])
                .is_none_or(PhpValue::to_bool),
            allow_insecure_site_resolution_by_query_parameters: php_path(
                &system,
                &[
                    "features",
                    "security.frontend.allowInsecureSiteResolutionByQueryParameters",
                ],
            )
            .is_some_and(PhpValue::to_bool),
        };
        let locales = typo3_localization::Locales::new(&typo3_localization::Configuration {
            user_locales: match php_path(&system, &["localization", "locales", "user"]) {
                Some(PhpValue::Array(user)) => user
                    .iter()
                    .map(|(key, name)| (key_string(key), php_string(name)))
                    .collect(),
                _ => Vec::new(),
            },
            locale_dependencies: match php_path(
                &system,
                &["localization", "locales", "dependencies"],
            ) {
                Some(PhpValue::Array(dependencies)) => dependencies.clone(),
                _ => typo3_php::Array::new(),
            },
            ..typo3_localization::Configuration::default()
        });
        let hash = typo3_authentication::security::HashService {
            encryption_key: php_path(&system, &["encryptionKey"])
                .map(php_string)
                .unwrap_or_default(),
        };
        let policies = typo3_csp::PackageMutations::load(&environment, &packages.active)
            .map_err(crate::middleware::csp::error)?;
        let shared_tca = Rc::new(tca.clone());
        Ok(Self {
            timezone,
            environment,
            application_context,
            packages,
            tca,
            connection: Rc::new(connection),
            frontend,
            system,
            backend,
            env,
            shared_tca,
            fluid: std::cell::OnceCell::new(),
            fal_settings: std::cell::RefCell::new(None),
            sites: SitesVersion {
                sites: Rc::new(sites),
                next: std::cell::OnceCell::new(),
            },
            set_registry: Rc::new(set_registry),
            typoscript_context,
            resources,
            routing,
            locales,
            hash,
            policies,
            report_limiter: Default::default(),
            url_hashes: Default::default(),
            page_cache: crate::PageCache::default(),
            rate_limits: Default::default(),
            extbase: Default::default(),
            user_functions: Default::default(),
            events: Default::default(),
            skips_unsupported_content: false,
        })
    }

    /// The sites and invalid sites, as `SiteFinder` knows them.
    pub fn sites(&self) -> &Rc<Sites> {
        &self.sites.latest().sites
    }

    /// Reads the site configurations again (`SiteConfigurationChangedEvent`).
    pub fn reload_sites(&self, time: i64) -> Result<(), Error> {
        let sites = self
            .with_site_configuration(time, |configuration, evaluate| {
                configuration.resolve(evaluate)
            })
            .map_err(site_error)?;
        if format!("{sites:?}") == format!("{:?}", self.sites()) {
            return Ok(());
        }
        // the pages have addresses, titles and settings of the sites
        self.page_cache.flush();
        let version = SitesVersion {
            sites: Rc::new(sites),
            next: std::cell::OnceCell::new(),
        };
        let _ = self.sites.latest().next.set(Box::new(version));
        Ok(())
    }

    /// Runs `f` with the `SiteConfiguration` of the instance and the evaluator of base variant
    /// conditions.
    pub fn with_site_configuration<R>(
        &self,
        time: i64,
        f: impl FnOnce(&SiteConfiguration<'_>, typo3_site::site::ConditionEvaluator<'_>) -> R,
    ) -> R {
        let context = site_context(&self.environment, &self.packages, &self.env);
        let environment = conditions::environment(
            &self.application_context,
            &self.system,
            &self.env,
            &self.packages,
            conditions::boot_context(time),
        );
        f(
            &SiteConfiguration {
                context: &context,
                registry: &self.set_registry,
            },
            &mut typo3_condition::site_evaluator(&environment),
        )
    }

    /// The FAL settings (see [`Instance::set_fal`]).
    pub(crate) fn fal_settings(&self) -> Option<Rc<crate::fal::FalSettings>> {
        self.fal_settings.borrow().clone()
    }

    /// Enables FAL in content rendering (files, images and file links); without it, they
    /// fail as unsupported.
    pub fn set_fal(&self, settings: crate::fal::FalSettings) {
        *self.fal_settings.borrow_mut() = Some(Rc::new(settings));
    }

    /// The extensions whose Extbase plugins run in the frontend; without them, plugins fail as
    /// unsupported.
    pub fn set_extbase(&mut self, settings: crate::extbase::ExtbaseSettings) {
        self.events = settings.registry.core_events(typo3_extbase::CoreServices {
            connection: self.connection.clone(),
            tca: self.shared_tca.clone(),
            configuration_variables: settings.configuration_variables(
                &self.system,
                &self.frontend,
                &self.backend,
            ),
        });
        *self.extbase.borrow_mut() = Rc::new(settings);
    }

    /// The settings of [`Instance::set_extbase`], also for backend modules.
    pub fn extbase(&self) -> Rc<crate::extbase::ExtbaseSettings> {
        self.extbase.borrow().clone()
    }

    /// The Rust functions `USER` content objects and stdWrap call instead of PHP code.
    pub fn set_user_functions(&self, functions: crate::UserFunctions) {
        *self.user_functions.borrow_mut() = functions;
    }

    pub(crate) fn user_functions(&self) -> crate::UserFunctions {
        self.user_functions.borrow().clone()
    }

    /// The Fluid services all requests share.
    pub(crate) fn fluid(&self) -> Result<Rc<crate::fluid::FluidInstance>, Error> {
        if let Some(fluid) = self.fluid.get() {
            return Ok(fluid.clone());
        }
        let fluid = Rc::new(crate::fluid::FluidInstance::new(self)?);
        let _ = self.fluid.set(fluid.clone());
        Ok(fluid)
    }

    /// `$GLOBALS['TYPO3_CONF_VARS']['FE'][...]`.
    pub(crate) fn fe(&self, path: &[&str]) -> Option<&PhpValue> {
        php_path(&self.frontend, path)
    }

    /// `$GLOBALS['TYPO3_CONF_VARS']['SYS'][...]`.
    pub(crate) fn sys(&self, path: &[&str]) -> Option<&PhpValue> {
        php_path(&self.system, path)
    }

    pub(crate) fn fe_flag(&self, name: &str) -> bool {
        self.fe(&[name]).is_some_and(PhpValue::to_bool)
    }

    pub(crate) fn sys_string(&self, name: &str) -> String {
        self.sys(&[name]).map(php_string).unwrap_or_default()
    }

    /// `Environment::getRelativePublicPath()`.
    pub(crate) fn relative_public_path(&self) -> String {
        if self.environment.project_path == self.environment.public_path {
            return String::new();
        }
        format!(
            "{}/",
            self.environment
                .public_path
                .get(self.environment.project_path.len() + 1..)
                .unwrap_or("")
        )
    }
}

/// `Environment::getConfigPath()`: "typo3conf" below the public path in classic mode, "config"
/// below the project path in composer mode.
pub fn config_path(environment: &Environment) -> String {
    if environment.project_path == environment.public_path {
        format!("{}/typo3conf", environment.public_path)
    } else {
        format!("{}/config", environment.project_path)
    }
}

fn site_context(
    environment: &Environment,
    packages: &PackageManager,
    env: &HashMap<String, String>,
) -> typo3_site::Context {
    typo3_site::Context {
        environment: environment.clone(),
        packages: packages.clone(),
        sites_path: format!("{}/sites", config_path(environment)),
        env: env.clone(),
    }
}

fn resolve_sites(
    context: &typo3_site::Context,
    registry: &SetRegistry,
    condition_environment: &typo3_condition::Environment,
) -> Result<Sites, Error> {
    SiteConfiguration { context, registry }
        .resolve(&mut typo3_condition::site_evaluator(condition_environment))
        .map_err(site_error)
}

fn site_error(error: typo3_site::Error) -> Error {
    Error::exception(
        error.code as u64,
        format!("{}: {}", error.class, error.message),
    )
}

fn frontend_configuration(frontend: &typo3_php::Array) -> FrontendConfiguration {
    let string = |name: &str| {
        php_path(frontend, &[name])
            .map(php_string)
            .unwrap_or_default()
    };
    let scoped = |name: &str| -> IndexMap<String, String> {
        match php_path(frontend, &[name]) {
            Some(PhpValue::Array(scoped)) => scoped
                .iter()
                .map(|(key, value)| (key_string(key), php_string(value)))
                .collect(),
            _ => IndexMap::new(),
        }
    };
    FrontendConfiguration {
        default_typoscript_constants: string("defaultTypoScript_constants"),
        default_typoscript_setup: string("defaultTypoScript_setup"),
        default_typoscript_constants_scoped: scoped("defaultTypoScript_constants."),
        default_typoscript_setup_scoped: scoped("defaultTypoScript_setup."),
        content_rendering_templates: match php_path(frontend, &["contentRenderingTemplates"]) {
            Some(PhpValue::Array(templates)) => templates.values().map(php_string).collect(),
            _ => Vec::new(),
        },
    }
}

/// A key of an array as string.
pub fn key_string(key: &typo3_php::Key) -> String {
    match key {
        typo3_php::Key::Int(i) => i.to_string(),
        typo3_php::Key::String(s) => String::from_utf8_lossy(s).into_owned(),
    }
}
