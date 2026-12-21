//! FAL (`typo3-resource`) in a frontend request: the configuration of the instance, the
//! request (`PublicUrlPrefixer` with `absRefPrefix`, the frontend user groups) and the
//! metadata overlay of `FileMetadataOverlayAspect`.

use std::rc::Rc;

use typo3_core::{Environment, Tca};
use typo3_database::Connection;
use typo3_page::{Context, Field, Globals, OverlayType, PageRepository, Record};
use typo3_php::{Array as PhpArray, Key, Value as PhpValue};
use typo3_resource::{ApplicationType, Fal};

use crate::Error;
use crate::request::Request;
use crate::services::Services;

/// FAL of an instance: `$GLOBALS['TYPO3_CONF_VARS']` as FAL reads it, and whether the file
/// system counts as case sensitive (recordings from Linux replayed on macOS).
#[derive(Debug, Clone, Default)]
pub struct FalSettings {
    pub configuration: typo3_resource::Configuration,
    pub case_sensitive_file_system: bool,
}

/// `$GLOBALS['TYPO3_CONF_VARS']` as FAL reads it: `SYS`, `BE` (`fileDenyPattern`,
/// `fileadminDir`) and `GFX`.
pub fn configuration(
    system: &PhpArray,
    backend: &PhpArray,
    graphics: &PhpArray,
) -> typo3_resource::Configuration {
    let path = |array: &PhpArray, keys: &[&str]| crate::bridge::php_path(array, keys).cloned();
    let string = |array: &PhpArray, keys: &[&str]| {
        path(array, keys)
            .filter(|value| !value.is_null())
            .map(|value| crate::bridge::php_string(&value))
    };
    let mut configuration = typo3_resource::Configuration::default();
    if let Some(value) = string(backend, &["fileDenyPattern"]) {
        configuration.file_deny_pattern = value;
    }
    if let Some(value) = string(backend, &["fileadminDir"]) {
        configuration.fileadmin_dir = value;
    }
    for (key, target) in [
        ("fileCreateMask", &mut configuration.file_create_mask),
        ("folderCreateMask", &mut configuration.folder_create_mask),
        ("createGroup", &mut configuration.create_group),
        ("textfile_ext", &mut configuration.textfile_ext),
        ("mediafile_ext", &mut configuration.mediafile_ext),
        ("miscfile_ext", &mut configuration.miscfile_ext),
        ("encryptionKey", &mut configuration.encryption_key),
    ] {
        if let Some(value) = string(system, &[key]) {
            *target = value;
        }
    }
    if let Some(value) = path(system, &["UTF8filesystem"]) {
        configuration.utf8_filesystem = value.to_bool();
    }
    if let Some(PhpValue::Array(map)) = path(system, &["FileInfo", "fileExtensionToMimeType"]) {
        configuration.file_extension_to_mime_type = map
            .iter()
            .map(|(extension, mime)| {
                (
                    crate::instance::key_string(extension),
                    crate::bridge::php_string(mime),
                )
            })
            .collect();
    }
    if let Some(PhpValue::Array(map)) = path(system, &["FileInfo", "mimeTypeCompatibility"]) {
        configuration.mime_type_compatibility = map
            .iter()
            .map(|(mime, extensions)| {
                let extensions = match extensions {
                    PhpValue::Array(extensions) => extensions
                        .iter()
                        .map(|(key, value)| {
                            (
                                crate::instance::key_string(key),
                                crate::bridge::php_string(value),
                            )
                        })
                        .collect(),
                    _ => Vec::new(),
                };
                (crate::instance::key_string(mime), extensions)
            })
            .collect();
    }
    let feature = |name: &str| path(system, &["features", name]);
    configuration.enforce_file_extension_mime_type_consistency =
        feature("security.system.enforceFileExtensionMimeTypeConsistency")
            .is_none_or(|value| value.to_bool());
    configuration.enforce_allowed_file_extensions =
        feature("security.system.enforceAllowedFileExtensions")
            .is_some_and(|value| value.to_bool());
    configuration.auto_tagging =
        feature("frontend.cache.autoTagging").is_some_and(|value| value.to_bool());
    configuration.graphics = typo3_resource::config::Graphics::from_gfx(graphics);
    configuration
}

/// The FAL of a frontend request; every [`FrontendFal::fal`] is a fresh `Fal` on the
/// database, configuration and context of the request.
pub(crate) struct FrontendFal {
    connection: Rc<Connection>,
    tca: Rc<Tca>,
    environment: Environment,
    settings: Rc<FalSettings>,
    exec_time: i64,
    entry_script_url: String,
    url_prefix: String,
    context: Context,
    globals: Globals,
    /// Whether `$GLOBALS['TYPO3_REQUEST']` holds the request: only then FAL works in frontend
    /// mode (frontend restrictions, `PublicUrlPrefixer`, metadata overlays).
    global_request: bool,
}

impl FrontendFal {
    pub(crate) fn new(services: &Services, settings: Rc<FalSettings>, request: &Request) -> Self {
        FrontendFal {
            connection: services.connection.clone(),
            tca: services.tca.clone(),
            environment: services.environment.clone(),
            settings,
            exec_time: request.exec_time,
            entry_script_url: format!("{}index.php", request.normalized_params.site_url),
            url_prefix: url_prefix(request),
            context: services.context.clone(),
            globals: services.globals,
            global_request: request.global_request,
        }
    }

    /// The `typo3-resource` FAL.
    pub(crate) fn get(&self) -> Fal<'_> {
        let mut fal = Fal::new(
            &self.connection,
            &self.tca,
            &self.environment,
            self.settings.configuration.clone(),
            self.exec_time,
        );
        fal.case_sensitive_file_system = self.settings.case_sensitive_file_system;
        fal.frontend_user_groups = self.context.frontend_user.group_ids.clone();
        {
            let language = &self.context.language;
            let mut aspects = fal.aspects.borrow_mut();
            aspects.workspace = self.context.workspace.id;
            aspects.visibility = typo3_database::Visibility {
                include_hidden_pages: self.context.visibility.include_hidden_pages,
                include_hidden_content: self.context.visibility.include_hidden_content,
                include_scheduled_records: self.context.visibility.include_scheduled_records,
            };
            aspects.language_content_id = language.content_id();
            aspects.language_overlay_type = match language.overlay_type {
                OverlayType::Off => "off",
                OverlayType::Mixed => "mixed",
                OverlayType::On => "on",
                OverlayType::OnWithFloating => "includeFloating",
            }
            .into();
            aspects.language_fallback_chain = language
                .fallback_chain
                .iter()
                .map(|entry| match entry {
                    typo3_page::FallbackEntry::Language(id) => id.to_string(),
                    typo3_page::FallbackEntry::Other(other) => other.clone(),
                })
                .collect();
        }
        if !self.global_request {
            return fal;
        }
        fal.request = Some(typo3_resource::Request {
            application: ApplicationType::Frontend,
            entry_script_url: self.entry_script_url.clone(),
            eid: false,
        });
        fal.url_prefix = Some(self.url_prefix.clone());
        let connection = &*self.connection;
        let tca = &*self.tca;
        let context = self.context.clone();
        let globals = self.globals;
        fal.metadata_overlay = Some(Box::new(move |row: &PhpArray| {
            metadata_overlay(connection, tca, &context, globals, row)
        }));
        fal
    }
}

impl typo3_fluid_typo3::resource::FalProvider for FrontendFal {
    fn fal(&self) -> Fal<'_> {
        self.get()
    }
}

/// `FrontendUrlPrefix::getUrlPrefix()`.
pub(crate) fn url_prefix(request: &Request) -> String {
    use crate::renderer::{conf_string, conf_truthy};
    if conf_truthy(&request.config, "forceAbsoluteUrls") {
        return request.normalized_params.site_url.clone();
    }
    let prefix = typo3_core::php::trim(&conf_string(&request.config, "absRefPrefix")).to_string();
    if prefix == "auto" {
        request.normalized_params.site_path.clone()
    } else {
        prefix
    }
}

fn to_field(value: &PhpValue) -> Field {
    match value {
        PhpValue::Null => Field::Null,
        PhpValue::Bool(b) => Field::Bool(*b),
        PhpValue::Int(i) => Field::Int(*i),
        PhpValue::Float(f) => Field::Float(*f),
        PhpValue::String(s) => Field::Text(String::from_utf8_lossy(s).into_owned()),
        PhpValue::Array(array) => Field::Array(to_record(array)),
        PhpValue::Object(_) => Field::Null,
    }
}

fn to_record(array: &PhpArray) -> Record {
    array
        .iter()
        .map(|(key, value)| (crate::instance::key_string(key), to_field(value)))
        .collect()
}

fn to_php(field: &Field) -> PhpValue {
    match field {
        Field::Null => PhpValue::Null,
        Field::Bool(b) => PhpValue::Bool(*b),
        Field::Int(i) => PhpValue::Int(*i),
        Field::Float(f) => PhpValue::Float(*f),
        Field::Text(s) => PhpValue::from(s.as_str()),
        Field::Array(record) => PhpValue::Array(from_record(record)),
        Field::Page(record) => PhpValue::Array(from_record(record)),
    }
}

fn from_record(record: &Record) -> PhpArray {
    record
        .iter()
        .map(|(key, field)| (Key::from(key.as_str()), to_php(field)))
        .collect()
}

/// `FileMetadataOverlayAspect::languageAndWorkspaceOverlay()`: `versionOL()` and
/// `getLanguageOverlay()` of the metadata record.
fn metadata_overlay(
    connection: &Connection,
    tca: &Tca,
    context: &Context,
    globals: Globals,
    row: &PhpArray,
) -> Result<Option<PhpArray>, typo3_resource::Error> {
    let repository = PageRepository::new(connection, tca, context.clone(), globals);
    let mut record = Some(to_record(row));
    repository
        .version_ol("sys_file_metadata", &mut record, false, false)
        .map_err(page_error)?;
    let Some(record) = record else {
        return Ok(Some(row.clone()));
    };
    let overlaid = repository
        .get_language_overlay("sys_file_metadata", record, None)
        .map_err(page_error)?;
    Ok(overlaid.map(|record| from_record(&record)))
}

fn page_error(error: typo3_page::Error) -> typo3_resource::Error {
    typo3_resource::Error::exception("RuntimeException", 0, error.to_string())
}

/// An error of FAL as error of the frontend.
pub(crate) fn fal_error(error: typo3_resource::Error) -> Error {
    match error {
        typo3_resource::Error::Exception { code, message, .. }
        | typo3_resource::Error::Result { code, message, .. } => {
            Error::exception(code.max(0) as u64, message)
        }
        typo3_resource::Error::Database(message) => Error::Engine(message),
        typo3_resource::Error::Unsupported(what) => Error::Unsupported(what),
    }
}

impl crate::ContentObjectRenderer<'_> {
    /// `getPublicUrl()` of a file or folder the link service resolved (`FileOrFolderLinkBuilder`).
    /// A processed file of a legacy file link (whose uid is no `sys_file` uid) is resolved again
    /// from the typolink parameter.
    pub(crate) fn link_resource_public_url(
        &self,
        resource: &PhpArray,
        parameter: &str,
    ) -> Result<String, Error> {
        let fal = self.fal()?;
        let fal = fal.get();
        let get = |name: &str| {
            resource
                .get(&Key::from(name))
                .cloned()
                .unwrap_or(PhpValue::Null)
        };
        let string = |name: &str| crate::bridge::php_string(&get(name));
        let url = if string("class") == "Folder" {
            typo3_resource::factory::get_folder_object_from_combined_identifier(
                &fal,
                &format!(
                    "{}:{}",
                    crate::bridge::php_int(&get("storage")),
                    string("identifier")
                ),
            )
            .and_then(|folder| folder.public_url(&fal))
        } else {
            let uid = crate::bridge::php_int(&get("uid"));
            let identifier = string("identifier");
            let file = if uid > 0 {
                match typo3_resource::factory::get_file_object(&fal, uid, None) {
                    Ok(file) if file.identifier() == identifier => {
                        Ok(typo3_resource::AnyFile::File(file))
                    }
                    other => match typo3_resource::factory::retrieve_file_or_folder_object(
                        &fal, parameter,
                    ) {
                        Ok(Some(typo3_resource::factory::FileOrFolder::File(file)))
                            if file.identifier() == identifier =>
                        {
                            Ok(file)
                        }
                        _ => other.map(typo3_resource::AnyFile::File),
                    },
                }
            } else {
                typo3_resource::factory::get_file_object_from_combined_identifier(
                    &fal,
                    &format!("0:{}", string("identifier")),
                )
                .and_then(|file| {
                    file.ok_or_else(|| {
                        typo3_resource::Error::unsupported("a file link that does not resolve")
                    })
                })
            };
            file.and_then(|file| file.public_url(&fal))
        };
        Ok(url.map_err(fal_error)?.unwrap_or_default())
    }
}

impl Services {
    /// The FAL of the request, created on first use; without FAL settings of the instance,
    /// files are not supported.
    pub(crate) fn fal(&self, request: &Request) -> Result<Rc<FrontendFal>, Error> {
        if let Some(fal) = self.fal.get() {
            return Ok(fal.clone());
        }
        let settings = self
            .fal_settings
            .clone()
            .ok_or_else(|| Error::unsupported("files (FAL is not configured for this instance)"))?;
        let fal = Rc::new(FrontendFal::new(self, settings, request));
        let _ = self.fal.set(fal.clone());
        Ok(fal)
    }
}
