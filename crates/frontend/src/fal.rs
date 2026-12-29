//! FAL (`typo3-resource`) in a frontend request: the configuration of the instance, the
//! request (`PublicUrlPrefixer` with `absRefPrefix`, the frontend user groups) and the
//! metadata overlay of `FileMetadataOverlayAspect`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use typo3_core::{Environment, Tca};
use typo3_database::Connection;
use typo3_page::{Context, Field, Globals, OverlayType, PageRepository, Record};
use typo3_php::{Array as PhpArray, Key, Value as PhpValue};
use typo3_resource::{ApplicationType, Fal};

use crate::Error;
use crate::page_cache::CacheDataCollector;
use crate::request::Request;
use crate::services::Services;

/// FAL of an instance: `$GLOBALS['TYPO3_CONF_VARS']` as FAL reads it, and whether the file
/// system counts as case sensitive (recordings from Linux replayed on macOS).
#[derive(Debug, Clone, Default)]
pub struct FalSettings {
    pub configuration: typo3_resource::Configuration,
    pub case_sensitive_file_system: bool,
    /// The HTTP client for the lookups of online media.
    pub http_client: Option<Rc<dyn typo3_resource::online_media::HttpClient>>,
}

/// `BE/lockRootPath`, an array or the string of earlier versions.
pub fn lock_root_paths(backend: &PhpArray) -> Vec<String> {
    match crate::bridge::php_path(backend, &["lockRootPath"]) {
        Some(PhpValue::Array(paths)) => paths.values().map(crate::bridge::php_string).collect(),
        Some(PhpValue::String(path)) if !path.is_empty() => {
            vec![String::from_utf8_lossy(path).into_owned()]
        }
        _ => Vec::new(),
    }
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
    configuration.lock_root_paths = lock_root_paths(backend);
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
    if let Some(PhpValue::Array(helpers)) = path(system, &["fal", "onlineMediaHelpers"]) {
        configuration.online_media_helpers = helpers
            .iter()
            .map(|(extension, class_name)| {
                (
                    crate::instance::key_string(extension),
                    crate::bridge::php_string(class_name),
                )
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

thread_local! {
    static NOW: Cell<i64> = const { Cell::new(0) };
}

/// `time()` of the request.
pub(crate) fn clock() -> i64 {
    match NOW.with(Cell::get) {
        0 => typo3_resource::system_time(),
        now => now,
    }
}

pub(crate) fn set_clock(now: i64) {
    NOW.with(|clock| clock.set(now));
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
    cache_collector: Rc<RefCell<CacheDataCollector>>,
    streamed_files: Rc<RefCell<Vec<String>>>,
    resources: Rc<typo3_page_renderer::SystemResources>,
    /// The FAL of the backend, which replaces the one of the frontend.
    host: Option<Rc<dyn typo3_fluid_typo3::resource::FalProvider>>,
}

impl FrontendFal {
    /// The file fields of records in the backend, with its FAL.
    pub(crate) fn of_host(
        services: &Services,
        request: &Request,
        host: Rc<dyn typo3_fluid_typo3::resource::FalProvider>,
    ) -> Self {
        FrontendFal {
            host: Some(host),
            ..Self::new(services, Rc::default(), request)
        }
    }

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
            cache_collector: request.cache_collector.clone(),
            streamed_files: Rc::default(),
            resources: services.resources.clone(),
            host: None,
        }
    }

    pub(crate) fn is_of_host(&self) -> bool {
        self.host.is_some()
    }

    /// The FAL of an eID script: without `$GLOBALS['TYPO3_REQUEST']`.
    pub(crate) fn for_eid(
        scope: &crate::pipeline::Scope<'_>,
        request: &crate::pipeline::FrontendRequest<'_>,
    ) -> Result<Self, Error> {
        let settings = scope
            .instance
            .fal_settings()
            .ok_or_else(|| Error::unsupported("files (FAL is not configured for this instance)"))?;
        set_clock(scope.globals.now);
        Ok(FrontendFal {
            connection: scope.instance.connection.clone(),
            tca: scope.instance.shared_tca.clone(),
            environment: scope.instance.environment.clone(),
            settings,
            exec_time: scope.globals.exec_time,
            entry_script_url: request
                .normalized_params
                .as_ref()
                .map(|params| format!("{}index.php", params.site_url))
                .unwrap_or_default(),
            url_prefix: String::new(),
            context: scope.context.borrow().clone(),
            globals: scope.page_globals(),
            global_request: false,
            cache_collector: scope.cache_collector.clone(),
            streamed_files: Rc::default(),
            resources: scope.instance.resources.clone(),
            host: None,
        })
    }

    /// The `typo3-resource` FAL.
    pub(crate) fn get(&self) -> Fal<'_> {
        if let Some(host) = &self.host {
            return host.fal();
        }
        let mut fal = Fal::new(
            &self.connection,
            &self.tca,
            &self.environment,
            self.settings.configuration.clone(),
            self.exec_time,
        );
        fal.clock = clock;
        fal.events = self.context.events.clone();
        fal.add_cache_tag = Some(Box::new(|tag: &str| {
            self.cache_collector.borrow_mut().add_unlimited_tag(tag);
        }));
        fal.case_sensitive_file_system = self.settings.case_sensitive_file_system;
        fal.http_client = self.settings.http_client.clone();
        fal.streamed_files = self.streamed_files.clone();
        fal.extension_url = Some(crate::extension_url(self.resources.clone()));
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

impl FrontendFal {
    /// `RelationResolver::resolveFileReferences()` of a file field in the live workspace: the
    /// reference uids of the field (`RelationHandler::readForeignField()`), their rows
    /// (`GreedyDatabaseBackend::getRows()` with overlays and access checks) as references.
    pub(crate) fn resolve_file_references(
        &self,
        table: &str,
        field: &str,
        config: &PhpArray,
        uid: i64,
    ) -> Result<Vec<Rc<typo3_resource::FileReference>>, Error> {
        use typo3_database::{Order, QueryBuilder, Restriction, Restrictions};
        if self.context.workspace.id != 0 {
            return Err(Error::unsupported(
                "file fields of the Record API in workspaces (RelationHandler)",
            ));
        }
        let string = |name: &str| {
            config
                .get(&Key::from(name))
                .filter(|value| !value.is_null())
                .map(crate::bridge::php_string)
                .unwrap_or_default()
        };
        let foreign_table = string("foreign_table");
        if config.get(&Key::from("MM")).is_some() || foreign_table.is_empty() {
            return Err(Error::unsupported(format!(
                "the file field {table}.{field} without a foreign table"
            )));
        }
        let mut restrictions = Restrictions::default();
        restrictions.add(Restriction::Deleted);
        restrictions.add(Restriction::Workspace {
            workspace_id: 0,
            include_all_versioned_records: false,
        });
        let mut query = QueryBuilder::new(&self.connection, &self.tca, restrictions);
        let parent = query.create_named_parameter(uid);
        let mut conditions = vec![query.expr().eq(&string("foreign_field"), &parent)];
        let table_field = string("foreign_table_field");
        if !table_field.is_empty() {
            let parameter = query.create_named_parameter(table);
            conditions.push(query.expr().eq(&table_field, &parameter));
        }
        if let Some(PhpValue::Array(matches)) = config.get(&Key::from("foreign_match_fields")) {
            for (column, value) in matches.iter() {
                let parameter = query.create_named_parameter(crate::bridge::php_string(value));
                conditions.push(
                    query
                        .expr()
                        .eq(&crate::instance::key_string(column), &parameter),
                );
            }
        }
        let condition = query.expr().and(conditions);
        query
            .select(&["uid"])
            .from(&foreign_table, None)
            .and_where(condition);
        let sorting = [string("foreign_sortby"), string("foreign_default_sortby")]
            .into_iter()
            .find(|sorting| !sorting.is_empty())
            .unwrap_or_default();
        for part in sorting.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let mut words = part.split_whitespace();
            let column = words.next().unwrap_or_default();
            let order = if words.next().is_some_and(|w| w.eq_ignore_ascii_case("desc")) {
                Order::Desc
            } else {
                Order::Asc
            };
            query.order_by(column, order);
        }
        let ids: Vec<i64> = query
            .fetch_all()
            .map_err(crate::services::database_error)?
            .iter()
            .map(|row| row.get("uid").map_or(0, |uid| uid.as_int()))
            .collect();
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let visibility = &self.context.visibility;
        let restrictions = Restrictions::frontend_container(
            self.context.date.access_time(),
            0,
            self.context.frontend_user.group_ids.clone(),
            typo3_database::Visibility {
                include_hidden_pages: visibility.include_hidden_pages,
                include_hidden_content: visibility.include_hidden_content,
                include_scheduled_records: visibility.include_scheduled_records,
            },
        );
        let mut query = QueryBuilder::new(&self.connection, &self.tca, restrictions);
        let placeholders = query.create_named_parameter_array(ids.iter().copied());
        let condition = query.expr().in_list("uid", &placeholders);
        query
            .select(&["*"])
            .from(&foreign_table, None)
            .and_where(condition);
        let rows = query.fetch_all().map_err(crate::services::database_error)?;
        let repository = PageRepository::new(
            &self.connection,
            &self.tca,
            self.context.clone(),
            self.globals,
        );
        let fal = self.get();
        let mut references = Vec::new();
        let mut seen = Vec::new();
        for id in ids {
            if seen.contains(&id) {
                continue;
            }
            seen.push(id);
            let Some(row) = rows
                .iter()
                .find(|row| row.get("uid").map_or(0, |uid| uid.as_int()) == id)
            else {
                continue;
            };
            let mut record = Some(typo3_page::from_row(row.clone()));
            repository
                .version_ol(&foreign_table, &mut record, false, false)
                .map_err(crate::services::page_error)?;
            let Some(record) = record else {
                continue;
            };
            let Some(record) = repository
                .get_language_overlay(&foreign_table, record, None)
                .map_err(crate::services::page_error)?
            else {
                continue;
            };
            if !repository.record_access_granted(&foreign_table, &record) {
                continue;
            }
            let reference = typo3_resource::FileReference::new(&fal, from_record(&record))
                .map_err(fal_error)?;
            references.push(Rc::new(reference));
        }
        Ok(references)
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

/// A PHP array as record.
pub fn to_record(array: &PhpArray) -> Record {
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

/// A record as PHP array.
pub fn from_record(record: &Record) -> PhpArray {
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
