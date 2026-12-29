//! The file abstraction layer of a backend request: a `typo3_resource::Fal` with the
//! configuration (`TYPO3_CONF_VARS`), the clock, the request, the language and the logged-in
//! user (`getFileMountRecords()`, `getFilePermissions()`) of the request.

use std::cell::Cell;
use std::rc::Rc;

use typo3_php::{Array, Key, Value};
use typo3_resource::user::BackendUserData;
use typo3_resource::{ApplicationType, Configuration, Fal, ResourceStorage};

use crate::Error;
use crate::php::{path, to_int, to_string};
use crate::shell::Shell;

thread_local! {
    /// `time()` of the request being handled.
    static NOW: Cell<i64> = const { Cell::new(0) };
}

pub(crate) fn clock() -> i64 {
    NOW.with(Cell::get)
}

/// An error of FAL as error of the backend.
pub(crate) fn fal_error(error: typo3_resource::Error) -> Error {
    match error {
        typo3_resource::Error::Exception {
            class,
            code,
            message,
        } => Error::exception(&class, code, message),
        typo3_resource::Error::Result { code, message, .. } => {
            Error::exception(typo3_resource::class::RESULT, code, message)
        }
        typo3_resource::Error::Database(message) => Error::engine(message),
        typo3_resource::Error::Unsupported(what) => Error::unsupported(what),
    }
}

/// The parts of `$GLOBALS['TYPO3_CONF_VARS']` FAL reads.
pub(crate) fn configuration(shell: &Shell<'_, '_>) -> Configuration {
    let scope = shell.scope;
    let system = &scope.instance.system;
    let backend = &scope.backend.configuration.backend;
    let graphics = &scope.backend.configuration.graphics;
    let string = |array: &Array, keys: &[&str]| path(array, keys).map(to_string);
    let mut configuration = Configuration::default();
    if let Some(value) = string(backend, &["fileDenyPattern"]) {
        configuration.file_deny_pattern = value;
    }
    if let Some(value) = string(backend, &["fileadminDir"]) {
        configuration.fileadmin_dir = value;
    }
    configuration.lock_root_paths = typo3_frontend::lock_root_paths(backend);
    if let Some(value) = string(system, &["fileCreateMask"]) {
        configuration.file_create_mask = value;
    }
    if let Some(value) = string(system, &["folderCreateMask"]) {
        configuration.folder_create_mask = value;
    }
    if let Some(value) = string(system, &["createGroup"]) {
        configuration.create_group = value;
    }
    if let Some(value) = path(system, &["UTF8filesystem"]) {
        configuration.utf8_filesystem = value.to_bool();
    }
    for (key, target) in [
        ("textfile_ext", &mut configuration.textfile_ext),
        ("mediafile_ext", &mut configuration.mediafile_ext),
        ("miscfile_ext", &mut configuration.miscfile_ext),
        ("encryptionKey", &mut configuration.encryption_key),
    ] {
        if let Some(value) = string(system, &[key]) {
            *target = value;
        }
    }
    if let Some(Value::Array(map)) = path(system, &["FileInfo", "fileExtensionToMimeType"]) {
        configuration.file_extension_to_mime_type = map
            .iter()
            .map(|(extension, mime)| (crate::php::key_string(extension), to_string(mime)))
            .collect();
    }
    if let Some(Value::Array(map)) = path(system, &["FileInfo", "mimeTypeCompatibility"]) {
        configuration.mime_type_compatibility = map
            .iter()
            .map(|(mime, extensions)| {
                let extensions = match extensions {
                    Value::Array(extensions) => extensions
                        .iter()
                        .map(|(key, value)| (crate::php::key_string(key), to_string(value)))
                        .collect(),
                    _ => Vec::new(),
                };
                (crate::php::key_string(mime), extensions)
            })
            .collect();
    }
    if let Some(Value::Array(helpers)) = path(system, &["fal", "onlineMediaHelpers"]) {
        configuration.online_media_helpers = helpers
            .iter()
            .map(|(extension, class_name)| {
                (crate::php::key_string(extension), to_string(class_name))
            })
            .collect();
    }
    configuration.enforce_file_extension_mime_type_consistency = path(
        system,
        &[
            "features",
            "security.system.enforceFileExtensionMimeTypeConsistency",
        ],
    )
    .is_none_or(Value::to_bool);
    configuration.enforce_allowed_file_extensions =
        scope.feature("security.system.enforceAllowedFileExtensions");
    configuration.auto_tagging = scope.feature("frontend.cache.autoTagging");
    let max_upload = scope.backend.configuration.max_upload_file_size;
    if max_upload > 0 {
        configuration.max_upload_file_size = max_upload;
    }
    let gfx = &mut configuration.graphics;
    let flag = |key: &str| path(graphics, &[key]).map(Value::to_bool);
    if let Some(value) = flag("processor_enabled") {
        gfx.processor_enabled = value;
    }
    if let Some(value) = string(graphics, &["processor_path"]) {
        gfx.processor_path = value;
    }
    if let Some(value) = string(graphics, &["processor"]) {
        gfx.processor = value;
    }
    if let Some(value) = flag("processor_effects") {
        gfx.processor_effects = value;
    }
    if let Some(value) = flag("processor_allowUpscaling") {
        gfx.processor_allow_upscaling = value;
    }
    if let Some(value) = flag("processor_allowFrameSelection") {
        gfx.processor_allow_frame_selection = value;
    }
    if let Some(value) = flag("processor_stripColorProfileByDefault") {
        gfx.processor_strip_color_profile_by_default = value;
    }
    if let Some(Value::Array(parameters)) =
        path(graphics, &["processor_stripColorProfileParameters"])
    {
        gfx.processor_strip_color_profile_parameters = parameters.values().map(to_string).collect();
    }
    if let Some(value) = string(graphics, &["processor_stripColorProfileCommand"]) {
        gfx.processor_strip_color_profile_command = Some(value);
    }
    if let Some(value) = string(graphics, &["processor_colorspace"]) {
        gfx.processor_colorspace = value;
    }
    if let Some(value) = string(graphics, &["processor_interlace"]) {
        gfx.processor_interlace = value;
    }
    if let Some(value) = flag("thumbnails") {
        gfx.thumbnails = value;
    }
    if let Some(Value::Array(formats)) = path(graphics, &["imageFileConversionFormats"]) {
        gfx.image_file_conversion_formats = formats
            .iter()
            .filter(|(_, format)| matches!(format, Value::String(_)))
            .map(|(extension, format)| (crate::php::key_string(extension), to_string(format)))
            .collect();
    }
    if let Some(value) = string(graphics, &["imagefile_ext"]) {
        gfx.imagefile_ext = value;
    }
    if let Some(value) = path(graphics, &["jpg_quality"]) {
        gfx.jpg_quality = to_int(value);
    }
    if let Some(value) = string(graphics, &["webp_quality"]) {
        gfx.webp_quality = value;
    }
    if let Some(value) = path(graphics, &["avif_quality"]) {
        gfx.avif_quality = to_int(value);
    }
    configuration
}

/// What FAL reads of the logged-in user; `None` without one.
pub(crate) fn user_data(shell: &Shell<'_, '_>) -> Result<Option<BackendUserData>, Error> {
    let scope = shell.scope;
    let user = scope.user.borrow();
    let Some(user) = user.as_ref().filter(|user| user.user.is_some()) else {
        return Ok(None);
    };
    let field = |name: &str| user.user_field(name).map(to_string).unwrap_or_default();
    let be = |name: &str| scope.backend.be_string(&[name]);
    Ok(Some(BackendUserData {
        uid: user.user_field("uid").map(to_int).unwrap_or(0),
        username: field("username"),
        admin: user.is_admin(),
        workspace: user.workspace,
        options: user.user_field("options").map(to_int).unwrap_or(0),
        file_mounts: user
            .group_data
            .get("filemounts")
            .unwrap_or_default()
            .to_string(),
        file_permissions: user
            .group_data
            .get("file_permissions")
            .unwrap_or_default()
            .to_string(),
        groups: user
            .user_groups
            .iter()
            .map(|(uid, group)| {
                (
                    *uid,
                    group
                        .get(&Key::from("title"))
                        .map(to_string)
                        .unwrap_or_default(),
                )
            })
            .collect(),
        ts_config: shell.ts_config()?,
        uc: user.uc.clone(),
        user_home_path: be("userHomePath"),
        group_home_path: be("groupHomePath"),
        user_upload_dir: be("userUploadDir"),
    }))
}

/// The FAL state of a backend request with its logged-in user.
pub(crate) struct BackendFal<'s> {
    pub fal: Fal<'s>,
    pub user: Option<BackendUserData>,
}

impl<'s> BackendFal<'s> {
    /// `getFileStorages()` of the user.
    pub fn file_storages(&self) -> Result<Vec<Rc<ResourceStorage>>, Error> {
        self.storages().map_err(fal_error)
    }

    /// `getFileStorages()` of the user with the errors of FAL.
    pub fn storages(&self) -> Result<Vec<Rc<ResourceStorage>>, typo3_resource::Error> {
        match &self.user {
            Some(user) => typo3_resource::user::file_storages(&self.fal, user),
            None => Ok(Vec::new()),
        }
    }

    /// `evaluateUserSpecificFileFilterSettings()`.
    pub fn evaluate_user_specific_file_filter_settings(&self) {
        if let Some(user) = &self.user {
            typo3_resource::user::evaluate_user_specific_file_filter_settings(&self.fal, user);
        }
    }

    pub fn is_admin(&self) -> bool {
        self.user.as_ref().is_some_and(|user| user.admin)
    }
}

/// The FAL of a backend request (`ApplicationType::BE`), with the user of the request and
/// `LanguageService::sL()` for the messages FAL adds.
pub(crate) fn fal<'s>(shell: &'s Shell<'_, '_>) -> Result<BackendFal<'s>, Error> {
    let scope = shell.scope;
    NOW.with(|now| now.set(scope.globals.now));
    let instance = scope.instance;
    let mut fal = Fal::new(
        &instance.connection,
        &instance.tca,
        &instance.environment,
        configuration(shell),
        scope.globals.exec_time,
    );
    fal.clock = clock;
    fal.events = instance.events.clone();
    fal.case_sensitive_file_system = scope.backend.configuration.case_sensitive_file_system;
    fal.http_client = scope.backend.configuration.http_client.clone();
    fal.extension_url = Some(typo3_frontend::extension_url(
        scope.backend.resources.clone(),
    ));
    let params = &shell.request.normalized_params;
    fal.request = Some(typo3_resource::Request {
        application: ApplicationType::Backend,
        entry_script_url: format!("{}index.php", params.site_url),
        eid: false,
    });
    fal.page_caches = Some(&shell.scope.instance.page_cache);
    fal.url_prefix = Some(params.site_path.clone());
    fal.translate = Some(Box::new(move |label: &str| {
        shell.sl(label).unwrap_or_default()
    }));
    fal.backend_uri_builder = Some(Box::new(move |route: &str, parameters| {
        let parameters: Array = parameters
            .iter()
            .map(|(name, value)| (*name, Value::from(value.as_str())))
            .collect();
        let uri = shell
            .uri(route, &parameters)
            .map_err(|error| typo3_resource::Error::unsupported(error.to_string()))?;
        Ok(crate::simple_data_handler::location_header_url(
            &uri,
            shell.request,
        ))
    }));
    let user = user_data(shell)?;
    if let Some(data) = &user {
        fal.user = Some(typo3_resource::user::user(&fal, data).map_err(fal_error)?);
    }
    Ok(BackendFal { fal, user })
}

/// The FAL of the templates of a request (`f:media`), which outlives the borrow of the shell.
struct TemplateFiles {
    events: typo3_core::Events,
    connection: Rc<typo3_database::Connection>,
    tca: Rc<typo3_core::tca::Tca>,
    environment: typo3_core::Environment,
    configuration: Configuration,
    exec_time: i64,
    case_sensitive_file_system: bool,
    site_url: String,
    site_path: String,
    request_host: String,
    uri: crate::uri_builder::DetachedUriBuilder,
    resources: Rc<typo3_page_renderer::SystemResources>,
    /// Whose file permissions and mounts count; templates only read files they were given.
    user: Option<typo3_resource::User>,
}

impl typo3_fluid_typo3::resource::FalProvider for TemplateFiles {
    fn fal(&self) -> Fal<'_> {
        let mut fal = Fal::new(
            &self.connection,
            &self.tca,
            &self.environment,
            self.configuration.clone(),
            self.exec_time,
        );
        fal.clock = clock;
        fal.events = self.events.clone();
        fal.case_sensitive_file_system = self.case_sensitive_file_system;
        fal.extension_url = Some(typo3_frontend::extension_url(self.resources.clone()));
        fal.request = Some(typo3_resource::Request {
            application: ApplicationType::Backend,
            entry_script_url: format!("{}index.php", self.site_url),
            eid: false,
        });
        fal.url_prefix = Some(self.site_path.clone());
        fal.backend_uri_builder = Some(Box::new(move |route: &str, parameters| {
            let parameters: Array = parameters
                .iter()
                .map(|(name, value)| (*name, Value::from(value.as_str())))
                .collect();
            let uri = self
                .uri
                .build(
                    route,
                    &parameters,
                    crate::routing::ReferenceType::AbsolutePath,
                )
                .map_err(|error| typo3_resource::Error::unsupported(error.to_string()))?;
            Ok(format!("{}{uri}", self.request_host))
        }));
        fal.user = self.user.clone();
        fal
    }
}

fn files(shell: &Shell<'_, '_>, user: Option<typo3_resource::User>) -> TemplateFiles {
    let scope = shell.scope;
    NOW.with(|now| now.set(scope.globals.now));
    let params = &shell.request.normalized_params;
    TemplateFiles {
        events: scope.instance.events.clone(),
        connection: scope.instance.connection.clone(),
        tca: scope.backend.tca.clone(),
        environment: scope.instance.environment.clone(),
        configuration: configuration(shell),
        exec_time: scope.globals.exec_time,
        case_sensitive_file_system: scope.backend.configuration.case_sensitive_file_system,
        site_url: params.site_url.clone(),
        site_path: params.site_path.clone(),
        request_host: params.request_host.clone(),
        uri: shell.uri.clone(),
        resources: scope.backend.resources.clone(),
        user,
    }
}

/// A file as the object templates get.
pub(crate) fn template_file(shell: &Shell<'_, '_>, file: Rc<typo3_resource::File>) -> Value {
    typo3_fluid_typo3::resource::value(
        typo3_fluid_typo3::resource::Resource::File(file),
        Rc::new(files(shell, None)),
    )
}

/// The FAL of a view that only processes and links files.
pub(crate) fn view_files_without_user(
    shell: &Shell<'_, '_>,
) -> Rc<dyn typo3_fluid_typo3::resource::FalProvider> {
    Rc::new(files(shell, None))
}

/// The FAL of a view, with the permissions of the user.
pub(crate) fn view_files(
    shell: &Shell<'_, '_>,
) -> Result<Rc<dyn typo3_fluid_typo3::resource::FalProvider>, Error> {
    let user = fal(shell)?.fal.user.clone();
    if user.is_none() {
        return Err(Error::unsupported("files of a view without backend user"));
    }
    Ok(Rc::new(files(shell, user)))
}

/// `IconFactory::getIconForResource()` for a folder: the icon identifier and the overlay.
pub(crate) fn folder_icon_identifiers(
    fal: &Fal<'_>,
    folder: &typo3_resource::Folder,
    mount_root: bool,
    folder_open: bool,
) -> Result<(String, Option<String>), Error> {
    use typo3_resource::folder_role;
    let storage = folder.storage();
    if !storage.is_browsable(fal) && mount_root {
        return Ok(("apps-filetree-folder-locked".into(), None));
    }
    let mut identifier = None;
    let mut overlay = None;
    if storage.root_level_folder(true).identifier() == folder.identifier() {
        identifier = Some("apps-filetree-root".to_string());
    }
    if mount_root {
        identifier = Some("apps-filetree-mount".to_string());
        let role = folder.role(fal).map_err(fal_error)?;
        if role == folder_role::READONLY_MOUNT {
            overlay = Some("overlay-locked".to_string());
        } else if role == folder_role::USER_MOUNT {
            overlay = Some("overlay-restricted".to_string());
        }
    }
    let identifier = match identifier {
        Some(identifier) => identifier,
        None => {
            let role = folder.role(fal).map_err(fal_error)?;
            if role == folder_role::TEMPORARY {
                "apps-filetree-folder-temp".to_string()
            } else if role == folder_role::RECYCLER {
                "apps-filetree-folder-recycler".to_string()
            } else if folder_open {
                "apps-filetree-folder-opened".to_string()
            } else {
                "apps-filetree-folder-default".to_string()
            }
        }
    };
    if folder.is_inaccessible()
        || !storage.is_browsable(fal)
        || !storage
            .check_folder_action_permission(fal, "add", Some(folder))
            .map_err(fal_error)?
    {
        overlay = Some("overlay-locked".to_string());
    }
    Ok((identifier, overlay))
}

/// `IconFactory::getIconForResource()` for a file: the icon identifier and the overlay.
pub(crate) fn file_icon_identifiers(
    shell: &Shell<'_, '_>,
    fal: &Fal<'_>,
    file: &Rc<typo3_resource::File>,
) -> Result<(String, Option<String>), Error> {
    let registry = shell.scope.backend.icon_factory.registry();
    let mime_type = file.mime_type(fal).map_err(fal_error)?;
    let identifier = match registry.icon_identifier_for_mime_type(&mime_type) {
        Some(identifier) => identifier.to_string(),
        None => {
            let by_extension = registry.icon_identifier_for_file_extension(&file.extension());
            if by_extension != "mimetypes-other-other" {
                by_extension.to_string()
            } else {
                let main_type = mime_type.split('/').next().unwrap_or_default();
                registry
                    .icon_identifier_for_mime_type(&format!("{main_type}/*"))
                    .unwrap_or(by_extension)
                    .to_string()
            }
        }
    };
    let overlay = file
        .is_missing(fal)
        .map_err(fal_error)?
        .then(|| "overlay-missing".to_string());
    Ok((identifier, overlay))
}

/// `IconFactory::getIcon()` of an identifier and overlay.
pub(crate) fn icon(
    shell: &Shell<'_, '_>,
    (identifier, overlay): &(String, Option<String>),
    size: typo3_fluid_typo3::icon::IconSize,
) -> Result<Rc<typo3_fluid_typo3::icon::Icon>, Error> {
    shell
        .scope
        .backend
        .icon_factory
        .get_icon(identifier, size, overlay.as_deref(), None)
        .map_err(crate::view::fluid_error)
}
