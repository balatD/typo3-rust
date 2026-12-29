//! System resources (`core/Classes/SystemResource`): resolving "EXT:", "PKG:", "FAL:", "URI:"
//! identifiers, URLs and public paths to resources, and generating their public URIs including
//! the `_assets/<hash>/` publishing of package resources and cache busting.

use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;

use typo3_core::Environment;
use typo3_core::path::valid_path_str;
use typo3_site::uri::Uri;

use crate::error::{Error, Result};
use crate::util::{basename, canonical_path, has_protocol_and_scheme, md5_hex, php_trim, sha1_hex};

/// What the publisher needs from the current request (`normalizedParams`, `frontend.typoscript`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// `NormalizedParams::getSitePath()`, e.g. "/" or "/sub/".
    pub site_path: String,
    /// `NormalizedParams::getSiteUrl()`, e.g. "https://example.com/sub/".
    pub site_url: String,
    /// The frontend TypoScript config, `None` without the `frontend.typoscript` attribute.
    pub typoscript: Option<UrlConfig>,
}

/// The TypoScript settings `config.absRefPrefix` and `config.forceAbsoluteUrls`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UrlConfig {
    pub abs_ref_prefix: String,
    pub force_absolute_urls: bool,
}

/// `UriGenerationOptions`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UriGenerationOptions {
    pub uri_prefix: Option<String>,
    pub absolute_uri: bool,
    pub cache_busting: bool,
}

impl Default for UriGenerationOptions {
    fn default() -> Self {
        Self {
            uri_prefix: None,
            absolute_uri: false,
            cache_busting: true,
        }
    }
}

/// The public prefix of a public resource definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PublicPrefix {
    Static(String),
    /// `DefaultPublicPrefix`: md5 of the package path relative to the project.
    DefaultPublicPrefix,
    /// `DefaultPublicFolderPrefix`: md5 of the folder path relative to the project.
    DefaultPublicFolderPrefix,
    /// `DefaultPublicFilePrefix`: the folder prefix plus the file name.
    DefaultPublicFilePrefix,
}

/// `ResourceDefinition`, `PublicResourceDefinition` and `PublicFileDefinition`.
#[derive(Debug, Clone)]
pub enum ResourceDefinition {
    Private {
        relative_path: String,
    },
    Public {
        relative_path: String,
        prefix: PublicPrefix,
        file: bool,
    },
}

impl ResourceDefinition {
    /// `new PublicResourceDefinition($relativePath)` with the default prefix.
    pub fn public(relative_path: &str) -> Self {
        let prefix = if relative_path == "Resources/Public" {
            PublicPrefix::DefaultPublicPrefix
        } else {
            PublicPrefix::DefaultPublicFolderPrefix
        };
        Self::Public {
            relative_path: relative_path.to_string(),
            prefix,
            file: false,
        }
    }

    pub fn relative_path(&self) -> &str {
        match self {
            Self::Private { relative_path } | Self::Public { relative_path, .. } => relative_path,
        }
    }

    fn matches(&self, path: &str) -> bool {
        match self {
            Self::Public {
                relative_path,
                file: false,
                ..
            } => path.starts_with(&format!("{relative_path}/")),
            Self::Public { relative_path, .. } | Self::Private { relative_path } => {
                path.starts_with(relative_path.as_str())
            }
        }
    }
}

/// A package with what resource handling and import maps need of `PackageInterface`.
#[derive(Debug, Clone)]
pub struct Package {
    pub key: String,
    pub composer_name: Option<String>,
    /// Absolute path ending with "/".
    pub path: String,
    pub version: String,
    /// The resource definitions, defaults first (see [`Package::extension()`]).
    pub resources: Vec<ResourceDefinition>,
    /// Packages accept identifiers outside their definitions (deprecated); the app package not.
    pub create_resources_on_the_fly: bool,
    /// `Configuration/JavaScriptModules.php`, if the package has one.
    pub javascript_modules: Option<typo3_php::Array>,
}

impl Package {
    /// A package with the resources of `DefaultPackageResources.php`; custom definitions of
    /// `Configuration/Resources.php` are appended by the caller.
    pub fn extension(
        key: &str,
        composer_name: Option<&str>,
        path: &str,
        version: &str,
        environment: &Environment,
    ) -> Self {
        let mut resources = vec![ResourceDefinition::Private {
            relative_path: "Resources/Private".into(),
        }];
        if environment.is_dir(&format!("{path}Resources/Public")) {
            resources.push(ResourceDefinition::public("Resources/Public"));
        }
        Self {
            key: key.into(),
            composer_name: composer_name.map(Into::into),
            path: path.into(),
            version: version.into(),
            resources,
            create_resources_on_the_fly: true,
            javascript_modules: None,
        }
    }

    /// `VirtualAppPackage` ("typo3/app") with the resources of `DefaultAppResources.php`.
    pub fn app(environment: &Environment) -> Self {
        let relative = relative_public_path(environment);
        Self {
            key: APP_PACKAGE_KEY.into(),
            composer_name: Some(APP_PACKAGE_KEY.into()),
            path: format!("{}/", environment.project_path),
            version: String::new(),
            resources: ["_assets", "uploads", "typo3temp/assets"]
                .into_iter()
                .map(|folder| ResourceDefinition::public(&format!("{relative}{folder}")))
                .collect(),
            create_resources_on_the_fly: false,
            javascript_modules: None,
        }
    }

    fn name(&self) -> &str {
        self.composer_name.as_deref().unwrap_or(&self.key)
    }
}

pub const APP_PACKAGE_KEY: &str = "typo3/app";

/// `Environment::getRelativePublicPath()`.
fn relative_public_path(environment: &Environment) -> String {
    if environment.project_path == environment.public_path {
        return String::new();
    }
    format!(
        "{}/",
        environment
            .public_path
            .get(environment.project_path.len() + 1..)
            .unwrap_or("")
    )
}

/// A local FAL storage (`sys_file_storage` with the "Local" driver).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalStorage {
    pub uid: i64,
    /// The configured base path, e.g. "fileadmin/".
    pub base_path: String,
    /// `pathType` "relative" (to the public path) or "absolute".
    pub relative: bool,
    pub public: bool,
}

impl LocalStorage {
    fn absolute_base_path(&self, environment: &Environment) -> String {
        let base = if self.relative {
            format!("{}/{}", environment.public_path, self.base_path)
        } else {
            self.base_path.clone()
        };
        format!("{}/", base.trim_end_matches('/'))
    }

    /// `LocalDriver::determineBaseUrl()` without a configured "baseUri".
    fn base_uri(&self, environment: &Environment) -> Option<String> {
        let absolute = self.absolute_base_path(environment);
        let relative = absolute.strip_prefix(&format!("{}/", environment.public_path))?;
        let relative = relative.trim_end_matches('/');
        if relative.is_empty() {
            return Some(String::new());
        }
        let encoded: Vec<String> = relative.split('/').map(rawurlencode).collect();
        Some(format!("{}/", encoded.join("/")))
    }
}

fn rawurlencode(s: &str) -> String {
    String::from_utf8_lossy(&typo3_php::string::rawurlencode(s.as_bytes())).into_owned()
}

/// `$GLOBALS['TYPO3_CONF_VARS'][FE|BE]['versionNumberInFilename']`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VersionNumberInFilename {
    pub frontend: bool,
    pub backend: bool,
}

/// The files of the storages (FAL) of the current request, which the host provides.
pub trait StoredFiles {
    /// The file of an identifier like "1:/image.png" (`retrieveFileOrFolderObject()`).
    fn by_identifier(&self, identifier: &str) -> Option<StoredFile>;
    /// The file of a path like "fileadmin/image.png". The outer `None` is for a path in no storage.
    fn by_path(&self, path: &str) -> Option<Option<StoredFile>>;
    /// `getPublicUrl()` with the prefix of the request.
    fn public_url(&self, file: &StoredFile) -> Option<String>;
}

/// A file of a storage with what a resource needs of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredFile {
    pub storage: i64,
    pub identifier: String,
    /// `ResourceStorage::isPublic()`.
    pub is_public: bool,
    /// The absolute path of the file.
    pub path: String,
    pub sha1: String,
}

/// The [`StoredFiles`] of the request that runs now.
#[derive(Clone, Default)]
pub struct FilesOfRequest(RefCell<Option<Rc<dyn StoredFiles>>>);

impl fmt::Debug for FilesOfRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FilesOfRequest")
    }
}

/// `SystemResourceFactory` and `DefaultSystemResourcePublisher` with their configuration.
#[derive(Debug, Clone)]
pub struct SystemResources {
    pub environment: Environment,
    /// Active packages in loading order, plus the app package ([`Package::app()`]).
    pub packages: Vec<Package>,
    pub storages: Vec<LocalStorage>,
    /// `$GLOBALS['TYPO3_CONF_VARS']['BE']['fileadminDir']`.
    pub fileadmin_dir: String,
    pub version_number_in_filename: VersionNumberInFilename,
    /// Comes before `storages`.
    pub files: FilesOfRequest,
}

/// A resolved resource (`StaticResourceInterface`).
#[derive(Debug, Clone)]
pub enum Resource {
    /// `UriResource`.
    Uri(UriResource),
    /// `PackageResource`, or `PublicPackageFile` with a public definition.
    Package(PackageResource),
    /// A FAL `File` of a local storage.
    Fal(FalFile),
}

#[derive(Debug, Clone)]
pub struct UriResource {
    given: String,
    uri: Uri,
}

impl UriResource {
    pub(crate) fn from_uri(given: &str, uri: Uri) -> Self {
        Self {
            given: given.into(),
            uri,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PackageResource {
    package_name: String,
    package_path: String,
    pub relative_path: String,
    /// The public definition for a `PublicPackageFile`.
    public: Option<ResourceDefinition>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FalFile {
    pub storage: i64,
    pub identifier: String,
    stored: Option<Rc<StoredFile>>,
}

impl From<StoredFile> for Resource {
    fn from(file: StoredFile) -> Self {
        Resource::Fal(FalFile {
            storage: file.storage,
            identifier: file.identifier.clone(),
            stored: Some(Rc::new(file)),
        })
    }
}

impl Resource {
    /// `SystemResourceInterface`: everything with contents, not URLs.
    pub fn is_system_resource(&self) -> bool {
        !matches!(self, Resource::Uri(_))
    }

    /// `PublicResourceInterface`.
    pub fn is_public(&self) -> bool {
        !matches!(
            self,
            Resource::Package(PackageResource { public: None, .. })
        )
    }

    /// The short class name upstream uses.
    pub fn class_name(&self) -> &'static str {
        match self {
            Resource::Uri(_) => "UriResource",
            Resource::Package(PackageResource {
                public: Some(_), ..
            }) => "PublicPackageFile",
            Resource::Package(_) => "PackageResource",
            Resource::Fal(_) => "File",
        }
    }
}

impl fmt::Display for Resource {
    /// `getResourceIdentifier()`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Resource::Uri(resource) if resource.uri.authority().is_empty() => {
                f.write_str(&resource.given)
            }
            Resource::Uri(resource) => write!(f, "{}", resource.uri),
            Resource::Package(resource) => write!(
                f,
                "PKG:{}:{}",
                resource.package_name, resource.relative_path
            ),
            Resource::Fal(file) => write!(f, "FAL:{}:{}", file.storage, file.identifier),
        }
    }
}

/// `MathUtility::canBeInterpretedAsInteger()` for strings.
fn is_integer_string(s: &str) -> bool {
    let trimmed = s.strip_prefix('-').unwrap_or(s);
    !trimmed.is_empty()
        && trimmed.bytes().all(|b| b.is_ascii_digit())
        && s.parse::<i64>().is_ok_and(|i| i.to_string() == s)
}

impl SystemResources {
    /// The files paths below `fileadmin/` and identifiers of files lead to while `run` runs.
    /// They refer to the instance and to a visitor, so they must not stay.
    pub fn with_stored_files<T>(&self, files: Rc<dyn StoredFiles>, run: impl FnOnce() -> T) -> T {
        let before = self.files.0.replace(Some(files));
        let result = run();
        self.files.0.replace(before);
        result
    }

    fn stored_files(&self) -> Option<Rc<dyn StoredFiles>> {
        self.files.0.borrow().clone()
    }

    /// `PackageManager::getPackage()` by key or composer name.
    pub fn package(&self, key: &str) -> Option<&Package> {
        let key = self
            .packages
            .iter()
            .find(|package| package.composer_name.as_deref() == Some(key))
            .map_or(key, |package| package.key.as_str());
        self.packages.iter().find(|package| package.key == key)
    }

    /// `PackageManager::extractPackageKeyFromPackagePath()`.
    fn extract_package_key(&self, path: &str) -> Option<&str> {
        let rest = path.strip_prefix("EXT:")?;
        let active = self
            .packages
            .iter()
            .filter(|package| package.key != APP_PACKAGE_KEY)
            .map(|package| package.key.as_str());
        let names = self
            .packages
            .iter()
            .filter_map(|package| package.composer_name.as_deref());
        active.chain(names).find(|key| {
            !key.is_empty()
                && rest
                    .strip_prefix(key)
                    .is_some_and(|tail| tail.starts_with('/'))
        })
    }

    /// `SystemResourceFactory::createResource()`.
    pub fn create_resource(&self, resource_string: &str) -> Result<Resource> {
        match self.create_from_identifier(resource_string) {
            Ok(resource) => Ok(resource),
            Err(None) => {
                let project_path = &self.environment.project_path;
                if resource_string.starts_with(project_path.as_str())
                    || (resource_string.starts_with('/')
                        && self.environment.file_exists(resource_string))
                {
                    return Err(Error::cannot_resolve(
                        1760618195,
                        "Absolute paths are not allowed as resource identifiers",
                    ));
                }
                let relative = resource_string.trim_start_matches('/');
                if let Some(file) = self.create_from_legacy_fal_path(relative)? {
                    return Ok(file);
                }
                self.create_from_relative_public_path(relative)
            }
            Err(Some(error)) => Err(error),
        }
    }

    /// `SystemResourceFactory::createPublicResource()`.
    pub fn create_public_resource(&self, resource_string: &str) -> Result<Resource> {
        let resource = self.create_resource(resource_string)?;
        if !resource.is_public() || !self.is_published(&resource) {
            return Err(Error::new(
                "CanNotResolvePublicResourceException",
                1758098512,
                format!(
                    "Resolved resource \"{resource}\" is not a public resource. Given resource identifier: \"{resource_string}\""
                ),
            ));
        }
        Ok(resource)
    }

    fn is_published(&self, resource: &Resource) -> bool {
        match resource {
            Resource::Fal(FalFile {
                stored: Some(file), ..
            }) => file.is_public,
            Resource::Fal(file) => self
                .storages
                .iter()
                .any(|storage| storage.uid == file.storage && storage.public),
            _ => true,
        }
    }

    /// `Err(None)` is `CanNotResolveSystemResourceIdentifierException`, which falls back to paths.
    fn create_from_identifier(
        &self,
        potential: &str,
    ) -> std::result::Result<Resource, Option<Error>> {
        let identifier = if has_protocol_and_scheme(potential) {
            format!("URI:{potential}")
        } else {
            potential.to_string()
        };
        let kind = identifier.split(':').next().unwrap_or("");
        match kind {
            "EXT" => {
                let key = self.extract_package_key(&identifier).ok_or_else(|| {
                    Error::invalid_identifier(
                        1758884297,
                        format!("Can not create system resource identifier from \"{identifier}\"."),
                    )
                })?;
                let converted = format!(
                    "PKG:{key}:{}",
                    identifier.get(key.len() + 5..).unwrap_or("")
                );
                let (key, relative) = parse_three_parts(&converted)?;
                Ok(self.create_from_package_path(&key, &relative, &identifier)?)
            }
            "PKG" => {
                let (key, relative) = parse_three_parts(&identifier)?;
                Ok(self.create_from_package_path(&key, &relative, &identifier)?)
            }
            "FAL" => {
                let (storage, fal_identifier) = parse_three_parts(&identifier)?;
                if !is_integer_string(&storage) {
                    return Err(Some(Error::invalid_identifier(
                        1760433315,
                        format!(
                            "Given identifier \"{identifier}\" is invalid. Storage id must be integer."
                        ),
                    )));
                }
                let storage: i64 = storage.parse().unwrap_or(0);
                let file = match self.stored_files() {
                    Some(files) => files
                        .by_identifier(&format!("{storage}:{fal_identifier}"))
                        .filter(|file| file.storage != 0)
                        .map(Resource::from),
                    None => self.fal_file(storage, &fal_identifier),
                };
                file.ok_or_else(|| {
                    Some(Error::cannot_resolve(
                        1759397430,
                        format!("Can not resolve \"{identifier}\" to a system resource"),
                    ))
                })
            }
            "URI" => {
                let uri = potential.strip_prefix("URI:").unwrap_or(potential);
                Uri::parse(uri)
                    .map(|uri| Resource::Uri(UriResource { given: potential.into(), uri }))
                    .map_err(|_| {
                        Some(Error::invalid_identifier(
                            1761732010,
                            format!("Can not resolve system resource identifier \"{potential}\". Invalid URI."),
                        ))
                    })
            }
            _ => Err(None),
        }
    }

    /// `SystemResourceIdentifierFactory::createFromPackagePath()` plus `createFromPackageIdentifier()`.
    fn create_from_package_path(&self, key: &str, relative: &str, given: &str) -> Result<Resource> {
        if relative.is_empty() || relative.starts_with('/') || !valid_path_str(relative) {
            return Err(Error::invalid_identifier(
                1763381514,
                format!(
                    "Relative package path \"{relative}\" must not be empty, must not start with a slash (\"/\") and must not contain invalid characters (e.g. ../ back path). (Given identifier \"{given}\")"
                ),
            ));
        }
        let package = self.package(key).ok_or_else(|| {
            Error::invalid_identifier(
                1763381504,
                format!(
                    "Package with key \"{key}\" does not exist. (Given identifier \"{given}\")"
                ),
            )
        })?;
        let definition = match package
            .resources
            .iter()
            .find(|definition| definition.matches(relative))
        {
            Some(definition) => definition.clone(),
            None if package.create_resources_on_the_fly => ResourceDefinition::Private {
                relative_path: relative.into(),
            },
            None => {
                return Err(Error::new(
                    "SystemResourceDefinitionNotFoundException",
                    1763381519,
                    format!(
                        "Project path \"{relative}\" is not allowed. Define custom resources if required."
                    ),
                ));
            }
        };
        Ok(Resource::Package(PackageResource {
            package_name: package.name().into(),
            package_path: package.path.clone(),
            relative_path: relative.into(),
            public: matches!(definition, ResourceDefinition::Public { .. }).then_some(definition),
        }))
    }

    fn storage(&self, uid: i64) -> Option<&LocalStorage> {
        self.storages.iter().find(|storage| storage.uid == uid)
    }

    /// `ResourceStorage::getFile()`/`getObjectFromCombinedIdentifier()` for existing files.
    fn fal_file(&self, uid: i64, identifier: &str) -> Option<Resource> {
        let storage = self.storage(uid)?;
        let path = format!(
            "{}{}",
            storage.absolute_base_path(&self.environment),
            identifier.trim_start_matches('/')
        );
        if identifier.is_empty() || !self.environment.is_file(&path) {
            return None;
        }
        let identifier = if identifier.starts_with('/') {
            identifier.to_string()
        } else {
            format!("/{identifier}")
        };
        Some(Resource::Fal(FalFile {
            storage: uid,
            identifier,
            stored: None,
        }))
    }

    /// `createFromLegacyFalPath()` with `StorageRepository::findBestMatchingStorageByLocalPath()`.
    fn create_from_legacy_fal_path(&self, resource_string: &str) -> Result<Option<Resource>> {
        if !resource_string.starts_with(self.fileadmin_dir.as_str()) {
            return Ok(None);
        }
        let missing = || {
            Error::cannot_resolve(
                1758700078,
                format!("Can not resolve file with URI \"{resource_string}\""),
            )
        };
        if let Some(files) = self.stored_files() {
            return match files.by_path(resource_string) {
                Some(file) => file.map(Resource::from).map(Some).ok_or_else(missing),
                None => Ok(None),
            };
        }
        let mut local_path = canonical_path(resource_string);
        if !local_path.starts_with('/') {
            local_path = format!("/{local_path}");
        }
        let mut best = (0, 0);
        for storage in &self.storages {
            let relative = storage
                .relative
                .then(|| format!("/{}/", canonical_path(&storage.base_path).trim_matches('/')));
            for base in relative
                .into_iter()
                .chain([storage.absolute_base_path(&self.environment)])
            {
                if let Some(common) = common_prefix(&base, &local_path)
                    && common.len() >= base.len()
                    && common.len() > best.1
                {
                    best = (storage.uid, common.len());
                }
            }
        }
        if best.1 > 0 {
            local_path = local_path[best.1 - 1..].to_string();
        }
        if best.0 <= 0 {
            return Ok(None);
        }
        match self.fal_file(best.0, &local_path) {
            Some(file) => Ok(Some(file)),
            None => Err(missing()),
        }
    }

    /// `createResourceFromRelativePublicPath()`.
    fn create_from_relative_public_path(&self, relative: &str) -> Result<Resource> {
        let absolute = format!("{}/{relative}", self.environment.public_path);
        let stripped = Uri::parse(&absolute)
            .map(|uri| uri.path)
            .unwrap_or_else(|_| absolute.clone());
        if !self.environment.file_exists(&stripped) {
            return Err(Error::cannot_resolve(
                1759740281,
                format!("Can not resolve relative public path \"{relative}\" to a system resource"),
            ));
        }
        let package_relative = absolute
            .get(self.environment.project_path.len() + 1..)
            .unwrap_or("");
        self.create_from_package_path(APP_PACKAGE_KEY, package_relative, relative)
    }

    /// The path of an existing system resource (`getValidatedFileInfo()`).
    pub fn file_path(&self, resource: &Resource) -> Result<String> {
        let path = match resource {
            Resource::Package(resource) => {
                format!("{}{}", resource.package_path, resource.relative_path)
            }
            Resource::Fal(FalFile {
                stored: Some(file), ..
            }) => file.path.clone(),
            Resource::Fal(file) => {
                let storage = self
                    .storage(file.storage)
                    .ok_or_else(|| Error::cannot_resolve(1759397430, "Unknown storage"))?;
                format!(
                    "{}{}",
                    storage.absolute_base_path(&self.environment),
                    file.identifier.trim_start_matches('/')
                )
            }
            Resource::Uri(_) => {
                return Err(Error::new("Error", 0, "URI resources have no contents"));
            }
        };
        if !self.environment.is_file(&path) {
            return Err(Error::new(
                "SystemResourceDoesNotExistException",
                1758785343,
                format!(
                    "Referenced system resource \"{resource}\" does not exist, or is not a file"
                ),
            ));
        }
        Ok(path)
    }

    /// The contents of a system resource (`getContents()`).
    pub fn contents(&self, resource: &Resource) -> Result<Vec<u8>> {
        let path = self.file_path(resource)?;
        std::fs::read(self.environment.real_path(&path)).map_err(|error| {
            Error::new(
                "SystemResourceDoesNotExistException",
                1758714587,
                error.to_string(),
            )
        })
    }

    /// `DefaultSystemResourcePublisher::generateUri()`; `request` is the explicit request or,
    /// upstream, `$GLOBALS['TYPO3_REQUEST']`.
    pub fn generate_uri(
        &self,
        resource: &Resource,
        request: Option<&Request>,
        options: &UriGenerationOptions,
    ) -> Result<String> {
        if !self.is_published(resource) {
            return Err(Error::new(
                "CanNotGenerateUriException",
                1761211273,
                format!("Can not generate Uri for an unpublished resource {resource}"),
            ));
        }
        let prefix = match &options.uri_prefix {
            Some(prefix) => prefix.clone(),
            None => match request {
                None => "/".to_string(),
                Some(request) => match &request.typoscript {
                    Some(config) if config.force_absolute_urls => request.site_url.clone(),
                    Some(config) => {
                        let prefix = php_trim(&config.abs_ref_prefix);
                        if prefix == "auto" {
                            request.site_path.clone()
                        } else {
                            prefix.to_string()
                        }
                    }
                    None => request.site_path.clone(),
                },
            },
        };
        match resource {
            Resource::Uri(resource) => Ok(resource.uri.to_string()),
            Resource::Package(package_resource) => {
                let Some(definition) = &package_resource.public else {
                    return Err(Error::new("Error", 0, "Not a public resource"));
                };
                let absolute = format!(
                    "{}{}",
                    package_resource.package_path, package_resource.relative_path
                );
                let path = self.calculate_uri_path(package_resource, definition, &prefix);
                let uri = self.make_absolute(Uri::parse(&path)?, request, options)?;
                if !options.cache_busting {
                    return Ok(uri.to_string());
                }
                Ok(self
                    .cache_busting(&absolute, uri, request.is_some())
                    .to_string())
            }
            Resource::Fal(FalFile {
                stored: Some(file), ..
            }) => {
                let url = self.stored_files().and_then(|files| files.public_url(file));
                let url = url.ok_or_else(|| {
                    Error::new(
                        "CanNotGenerateUriException",
                        1758619473,
                        format!("Can not create a public Uri for a file {resource}"),
                    )
                })?;
                let mut uri = self.make_absolute(Uri::parse(&url)?, request, options)?;
                if options.cache_busting {
                    let separator = if uri.query.is_empty() { "" } else { "&" };
                    uri.query = format!("{}{separator}{}", uri.query, file.sha1);
                }
                Ok(uri.to_string())
            }
            Resource::Fal(file) => {
                let storage = self
                    .storage(file.storage)
                    .ok_or_else(|| Error::cannot_resolve(1759397430, "Unknown storage"))?;
                let base_uri = storage.base_uri(&self.environment).ok_or_else(|| {
                    Error::new(
                        "CanNotGenerateUriException",
                        1758619473,
                        format!("Can not create a public Uri for a file {resource}"),
                    )
                })?;
                let encoded: Vec<String> = file
                    .identifier
                    .trim_start_matches('/')
                    .split('/')
                    .map(rawurlencode)
                    .collect();
                // Upstream applies the prefix on CLI; in web requests the frontend's
                // `PublicUrlPrefixer` prefixes FAL URLs the same way.
                let public_url = format!("{prefix}{base_uri}{}", encoded.join("/"));
                let mut uri = self.make_absolute(Uri::parse(&public_url)?, request, options)?;
                if options.cache_busting {
                    let sha1 = sha1_hex(&self.contents(resource)?);
                    uri.query = if uri.query.is_empty() {
                        sha1
                    } else {
                        format!("{}&{sha1}", uri.query)
                    };
                }
                Ok(uri.to_string())
            }
        }
    }

    /// `DefaultSystemResourceUriGenerator::calculateUriPath()` with `ResourcePublishingContext`.
    fn calculate_uri_path(
        &self,
        resource: &PackageResource,
        definition: &ResourceDefinition,
        prefix: &str,
    ) -> String {
        let ResourceDefinition::Public {
            relative_path: definition_path,
            prefix: public_prefix,
            ..
        } = definition
        else {
            unreachable!("public resources carry a public definition")
        };
        let project_length = self.environment.project_path.len();
        let folder_path = format!("{}{definition_path}", resource.package_path);
        let relative_to_project = |path: &str| path.get(project_length..).unwrap_or("").to_string();
        let publishing_prefix = match public_prefix {
            PublicPrefix::Static(prefix) => prefix.clone(),
            PublicPrefix::DefaultPublicPrefix => {
                md5_hex(relative_to_project(&resource.package_path).as_bytes())
            }
            PublicPrefix::DefaultPublicFolderPrefix => {
                md5_hex(relative_to_project(&folder_path).as_bytes())
            }
            PublicPrefix::DefaultPublicFilePrefix => {
                format!(
                    "{}/{}",
                    md5_hex(relative_to_project(&folder_path).as_bytes()),
                    basename(definition_path)
                )
            }
        };
        if folder_path.starts_with(self.environment.public_path.as_str()) {
            let absolute = format!("{}{}", resource.package_path, resource.relative_path);
            return format!(
                "{prefix}{}",
                absolute
                    .get(self.environment.public_path.len() + 1..)
                    .unwrap_or("")
            );
        }
        let rest = resource
            .relative_path
            .get(definition_path.len()..)
            .unwrap_or("");
        format!("{prefix}_assets/{publishing_prefix}{rest}")
    }

    fn make_absolute(
        &self,
        uri: Uri,
        request: Option<&Request>,
        options: &UriGenerationOptions,
    ) -> Result<Uri> {
        let Some(request) = request else {
            return Ok(uri);
        };
        if !options.absolute_uri || !uri.host.is_empty() {
            return Ok(uri);
        }
        let site = Uri::parse(&request.site_url)?;
        Ok(Uri {
            scheme: site.scheme.clone(),
            user_info: site.user_info.clone(),
            host: site.host.clone(),
            port: site.port(),
            ..uri
        })
    }

    /// `CacheBustingUri::fromFileSystemPath()`.
    fn cache_busting(&self, absolute: &str, uri: Uri, frontend: bool) -> Uri {
        let Ok(path) = Uri::parse(absolute).map(|uri| uri.path) else {
            return uri;
        };
        if !self.environment.is_file(&path) {
            return uri;
        }
        let Some(mtime) = self.environment.mtime(&path) else {
            return uri;
        };
        let rewrite = if frontend {
            self.version_number_in_filename.frontend
        } else {
            self.version_number_in_filename.backend
        };
        if rewrite {
            let mut parts: Vec<String> = uri.path.split('.').map(str::to_string).collect();
            let extension = parts.pop().unwrap_or_default();
            parts.push(mtime.to_string());
            parts.push(extension);
            return Uri {
                path: parts.join("."),
                ..uri
            };
        }
        let query = if uri.query.is_empty() {
            mtime.to_string()
        } else {
            format!("{}&{mtime}", uri.query)
        };
        Uri { query, ..uri }
    }
}

/// `SystemResourceIdentifierFactory::parseIdentifier()`: "TYPE:a:b" into (a, b).
fn parse_three_parts(identifier: &str) -> std::result::Result<(String, String), Option<Error>> {
    let parts: Vec<&str> = identifier.split(':').collect();
    if parts.len() != 3 {
        return Err(Some(Error::invalid_identifier(
            1760386146,
            format!(
                "Given system resource identifier \"{identifier}\" is invalid. An identifier consists of three parts, separated by a colon (\":\")."
            ),
        )));
    }
    Ok((parts[1].to_string(), parts[2].to_string()))
}

/// `PathUtility::getCommonPrefix()` for two paths.
fn common_prefix(first: &str, second: &str) -> Option<String> {
    let mut common: Option<String> = None;
    let mut compare = String::new();
    for part in first.split('/') {
        compare.push_str(part);
        compare.push('/');
        if !format!("{second}/").starts_with(&compare) {
            break;
        }
        common = Some(compare.clone());
    }
    common.map(|path| format!("{}/", path.trim_end_matches('/')))
}
