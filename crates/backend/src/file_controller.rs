//! The file commands: `File\FileController` (`tce_file`, `file_process`, `file_exists`) and
//! `Resource\ResourceController::renameResourceAction()` (`resource_rename`) on top of
//! `typo3_resource::file_utility::ExtendedFileUtility`.

use std::rc::Rc;

use indexmap::IndexMap;
use typo3_fluid_typo3::icon::IconSize;
use typo3_fluid_typo3::messaging::{FlashMessage, Severity};
use typo3_frontend::Response;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};
use typo3_resource::factory::FileOrFolder;
use typo3_resource::file_utility::{CommandResult, ExtendedFileUtility};
use typo3_resource::{AnyFile, DuplicationBehavior, UploadedFile, class};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::clipboard::Clipboard;
use crate::data_handler::FLASH_MESSAGES;
use crate::fal::{BackendFal, fal_error};
use crate::php::to_string;
use crate::shell::Shell;

/// `SystemLogType::FILE`.
const LOG_TYPE_FILE: i64 = 2;

/// A severity of FAL as `ContextualFeedbackSeverity`.
fn severity(value: i64) -> Severity {
    Severity::try_from(value).unwrap_or(Severity::Ok)
}

/// Moves the flash messages FAL added in this request to the session queue, as the queue of
/// `FlashMessageService` stores messages with `storeInSession`.
pub(crate) fn store_fal_messages(shell: &Shell<'_, '_>, fal: &BackendFal<'_>) -> Result<(), Error> {
    let messages: Vec<_> = fal.fal.flash_messages.borrow_mut().drain(..).collect();
    for message in messages {
        let message = FlashMessage {
            message: message.message,
            title: message.title,
            severity: severity(message.severity),
            store_in_session: message.store_in_session,
        };
        if message.store_in_session {
            crate::data_handler::enqueue_in_session(shell, FLASH_MESSAGES, message)?;
        } else {
            shell.flash_messages.enqueue(FLASH_MESSAGES, message);
        }
    }
    Ok(())
}

/// `ExtendedFileUtility` with the permissions of the user: `setActionPermissions()`,
/// `setExistingFilesConflictMode()`, `start()` and `processData()`.
pub(crate) fn process_data(
    shell: &Shell<'_, '_>,
    fal: &BackendFal<'_>,
    commands: Array,
    uploaded_files: Vec<(String, UploadedFile)>,
    conflict_mode: DuplicationBehavior,
) -> Result<IndexMap<String, Vec<CommandResult>>, Error> {
    let scope = shell.scope;
    let write_log = Box::new(move |action: i64, error: i64, details: &str, data: Array| {
        let ctx = scope.auth();
        let user = scope.user.borrow();
        let user = user.as_ref().expect("backend user");
        user.writelog_data(&ctx, LOG_TYPE_FILE, action, error, details, data)
            .map_err(|error| typo3_resource::Error::unsupported(error.to_string()))
    });
    let mut utility = ExtendedFileUtility::new(&fal.fal, write_log);
    utility.set_action_permissions();
    utility.existing_files_conflict_mode = conflict_mode;
    utility.start(commands, uploaded_files);
    let result = utility.process_data();
    drop(utility);
    // the messages added before an exception stay in the queue
    store_fal_messages(shell, fal)?;
    result.map_err(fal_error)
}

/// What `FileController::init()` reads of the request.
struct Request {
    file: Array,
    redirect: String,
    clipboard: Array,
    overwrite_existing_files: DuplicationBehavior,
}

fn parameter(request: &BackendRequest, name: &str) -> Option<Value> {
    request
        .body
        .as_ref()
        .and_then(|body| body.get(&Key::from(name)))
        .or_else(|| request.query.get(&Key::from(name)))
        .filter(|value| !value.is_null())
        .cloned()
}

/// `(array)$value`.
fn to_array(value: Option<Value>) -> Array {
    match value {
        Some(Value::Array(array)) => array,
        Some(other) => [other].into_iter().collect(),
        None => Array::new(),
    }
}

/// `init()`.
fn init(shell: &Shell<'_, '_>, request: &BackendRequest) -> Result<Request, Error> {
    let mut file = to_array(parameter(request, "data"));
    let redirect_url = parameter(request, "redirect")
        .map(|value| to_string(&value))
        .unwrap_or_default();
    let environment = &shell.scope.instance.environment;
    let redirect = if file.is_empty() || !redirect_url.is_empty() {
        crate::simple_data_handler::sanitize_local_url(&redirect_url, request, environment)
    } else {
        let element = file.values().next().cloned();
        let redirect = match element {
            Some(Value::Array(elements)) => match elements.values().next() {
                Some(Value::Array(element)) => element
                    .get(&Key::from("redirect"))
                    .map(to_string)
                    .unwrap_or_default(),
                _ => String::new(),
            },
            _ => return Err(Error::unsupported("file commands that are no arrays")),
        };
        crate::simple_data_handler::sanitize_local_url(&redirect, request, environment)
    };
    let clipboard = to_array(parameter(request, "CB"));
    let rename_conflict = match file.get(&Key::from("rename")) {
        Some(Value::Array(rename)) => match rename.get(&Key::Int(0)) {
            Some(Value::Array(first)) => first.get(&Key::from("conflictMode")).map(to_string),
            _ => None,
        },
        _ => None,
    };
    let overwrite_existing_files = match rename_conflict {
        Some(mode) => {
            if let Some(Value::Array(mut rename)) = file.get(&Key::from("rename")).cloned()
                && let Some(Value::Array(mut first)) = rename.get(&Key::Int(0)).cloned()
            {
                first.remove(&Key::from("conflictMode"));
                rename.insert(Key::Int(0), Value::Array(first));
                file.insert("rename", Value::Array(rename));
            }
            DuplicationBehavior::try_from_value(&mode).unwrap_or(DuplicationBehavior::Cancel)
        }
        None => parameter(request, "overwriteExistingFiles")
            .and_then(|value| DuplicationBehavior::try_from_value(&to_string(&value)))
            .unwrap_or(DuplicationBehavior::Cancel),
    };
    let mut init = Request {
        file,
        redirect,
        clipboard,
        overwrite_existing_files,
    };
    init_clipboard(shell, &mut init)?;
    Ok(init)
}

/// `initClipboard()` with `setPasteCmd()` and `setDeleteCmd()`.
fn init_clipboard(shell: &Shell<'_, '_>, request: &mut Request) -> Result<(), Error> {
    if request.clipboard.is_empty() {
        return Ok(());
    }
    let mut clipboard = Clipboard::initialize(shell)?;
    let field = |name: &str| request.clipboard.get(&Key::from(name)).cloned();
    if field("paste").is_some_and(|value| value.to_bool()) {
        clipboard.set_current_pad(
            &field("pad")
                .map(|value| to_string(&value))
                .unwrap_or_default(),
        );
        let paste = field("paste")
            .map(|value| to_string(&value))
            .unwrap_or_default();
        let target = paste.split('|').nth(1).unwrap_or_default().to_string();
        let mode = if clipboard.current_mode() == "copy" {
            "copy"
        } else {
            "move"
        };
        let mut commands = match request.file.get(&Key::from(mode)) {
            Some(Value::Array(commands)) => commands.clone(),
            _ => Array::new(),
        };
        for (key, path) in clipboard.el_from_table("_FILE") {
            commands.push(Value::Array(
                [("data", path), ("target", Value::from(target.as_str()))]
                    .into_iter()
                    .collect(),
            ));
            if mode == "move" {
                clipboard.remove_element(&key);
            }
        }
        request.file.insert(mode, Value::Array(commands));
        clipboard.end_clipboard(shell)?;
    }
    if field("delete").is_some_and(|value| value.to_bool()) {
        clipboard.set_current_pad(
            &field("pad")
                .map(|value| to_string(&value))
                .unwrap_or_default(),
        );
        let mut commands = match request.file.get(&Key::from("delete")) {
            Some(Value::Array(commands)) => commands.clone(),
            _ => Array::new(),
        };
        for (key, path) in clipboard.el_from_table("_FILE") {
            commands.push(Value::Array([("data", path)].into_iter().collect()));
            clipboard.remove_element(&key);
        }
        request.file.insert("delete", Value::Array(commands));
        clipboard.end_clipboard(shell)?;
    }
    Ok(())
}

/// `FileController::mainAction()` (`tce_file`).
pub(crate) fn main_action(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let fal = crate::fal::fal(&shell)?;
    let init = init(&shell, request)?;
    let data = process_data(
        &shell,
        &fal,
        init.file,
        scope.globals.uploaded_files.clone(),
        init.overwrite_existing_files,
    )?;
    crate::data_handler::set_update_signal(&shell, "updateFolderTree", Value::Null)?;
    let mut redirect = init.redirect;
    if parameter(request, "edit").is_some_and(|value| value.to_bool())
        && let Some(file) = data
            .get("newfile")
            .and_then(|results| results.first())
            .and_then(typo3_resource::file_utility::file_of)
        && file.is_text_file(&fal.fal)
    {
        let mut parameters: Array = [(
            "target",
            Value::from(format!(
                "{}:{}",
                file.raw_property("storage")
                    .map(|value| to_string(&value))
                    .unwrap_or_default(),
                file.identifier()
            )),
        )]
        .into_iter()
        .collect();
        if !redirect.is_empty() {
            parameters.insert("returnUrl", redirect.as_str());
        }
        redirect = shell.uri("file_edit", &parameters)?;
    }
    if !redirect.is_empty() {
        let location = crate::simple_data_handler::location_header_url(&redirect, request);
        return Ok(Response::redirect(&location, 303, &[]));
    }
    Ok(Response::html("", 200, &[]))
}

/// `flattenFileResultDataValue()`.
fn flatten_file(
    shell: &Shell<'_, '_>,
    fal: &BackendFal<'_>,
    file: &Rc<typo3_resource::File>,
) -> Result<Value, Error> {
    let thumb_url = if file.is_image(&fal.fal).map_err(fal_error)? {
        file.process(
            &fal.fal,
            typo3_resource::processing::CONTEXT_IMAGE_PREVIEW,
            &Array::new(),
        )
        .and_then(|processed| processed.public_url(&fal.fal))
        .map_err(fal_error)?
        .unwrap_or_default()
    } else {
        String::new()
    };
    let mut array = file.to_array(&fal.fal).map_err(fal_error)?;
    array.insert(
        "date",
        typo3_backend_utility::date::date(
            &shell.utility(),
            file.modification_time(&fal.fal).map_err(fal_error)?,
        ),
    );
    array.insert(
        "icon",
        shell
            .scope
            .backend
            .icon_factory
            .get_icon_for_file_extension(&file.extension(), IconSize::Small, None)
            .and_then(|icon| icon.render(None))
            .map_err(crate::view::fluid_error)?,
    );
    array.insert("thumbUrl", thumb_url);
    array.insert(
        "path",
        file.parent_folder(&fal.fal)
            .and_then(|folder| folder.readable_path(&fal.fal, None))
            .map_err(fal_error)?,
    );
    Ok(Value::Array(array))
}

/// `flattenResultDataValue()`.
fn flatten(
    shell: &Shell<'_, '_>,
    fal: &BackendFal<'_>,
    result: &CommandResult,
) -> Result<Value, Error> {
    Ok(match result {
        CommandResult::Null => Value::Null,
        CommandResult::Bool(value) => Value::Bool(*value),
        CommandResult::File(AnyFile::File(file)) => flatten_file(shell, fal, file)?,
        CommandResult::File(AnyFile::Processed(_)) => {
            return Err(Error::unsupported(
                "processed files as result of a file command",
            ));
        }
        CommandResult::Folder(folder) => Value::from(folder.identifier()),
        CommandResult::Files(_) => return Err(Error::engine("nested results of file commands")),
    })
}

/// `FileController::processAjaxRequest()` (`file_process`).
pub(crate) fn process_ajax_request(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let fal = crate::fal::fal(&shell)?;
    let init = init(&shell, request)?;
    let data = process_data(
        &shell,
        &fal,
        init.file,
        scope.globals.uploaded_files.clone(),
        init.overwrite_existing_files,
    )?;
    let mut flat = Array::new();
    flat.insert("hasErrors", false);
    for (action, results) in &data {
        for result in results {
            let mut values = match flat.get(&Key::from(action.as_str())) {
                Some(Value::Array(values)) => values.clone(),
                _ => Array::new(),
            };
            let before = values.len();
            match result {
                CommandResult::Files(files) => {
                    for file in files {
                        values.push(flatten(&shell, &fal, &CommandResult::File(file.clone()))?);
                    }
                }
                other => values.push(flatten(&shell, &fal, other)?),
            }
            if values.len() > before {
                flat.insert(action.as_str(), Value::Array(values));
            }
        }
    }
    let messages = crate::data_handler::take_all_flash_messages(&shell, FLASH_MESSAGES)?;
    let mut has_errors = false;
    if !messages.is_empty() {
        let mut list = Array::new();
        for message in &messages {
            list.push(Value::Array(
                [
                    ("title", Value::from(message.title.as_str())),
                    ("message", Value::from(message.message.as_str())),
                    ("severity", Value::Int(message.severity.value())),
                ]
                .into_iter()
                .collect(),
            ));
            if message.severity == Severity::Error {
                has_errors = true;
            }
        }
        flat.insert("messages", Value::Array(list));
        flat.insert("hasErrors", has_errors);
    }
    let mut response = crate::tree::json_response(&Value::Array(flat));
    if has_errors {
        response.status = 500;
    }
    Ok(response)
}

/// `FileController::fileExistsInFolderAction()` (`file_exists`).
pub(crate) fn file_exists_in_folder_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let fal = crate::fal::fal(&shell)?;
    let _ = init(&shell, request)?;
    let file_name = parameter(request, "fileName")
        .map(|value| to_string(&value))
        .unwrap_or_default();
    let target = parameter(request, "fileTarget")
        .map(|value| to_string(&value))
        .unwrap_or_default();
    let object = typo3_resource::factory::retrieve_file_or_folder_object(&fal.fal, &target)
        .map_err(fal_error)?;
    let folder = match object {
        Some(FileOrFolder::Folder(folder)) => folder,
        Some(FileOrFolder::File(_)) => {
            return Err(Error::exception(
                "TypeError",
                0,
                "TYPO3\\CMS\\Core\\Resource\\ResourceStorage::sanitizeFileName(): Argument #2 ($targetFolder) must be of type ?TYPO3\\CMS\\Core\\Resource\\Folder, TYPO3\\CMS\\Core\\Resource\\File given",
            ));
        }
        None => {
            return Err(Error::exception(
                "Error",
                0,
                "Call to a member function getStorage() on null",
            ));
        }
    };
    let storage = folder.storage();
    let name = storage
        .sanitize_file_name(&fal.fal, &file_name, Some(&folder))
        .map_err(fal_error)?;
    let mut result = Value::Array(Array::new());
    if folder.has_file(&fal.fal, &name).map_err(fal_error)?
        && let Some(AnyFile::File(file)) = storage
            .file_in_folder(&fal.fal, &name, &folder)
            .map_err(fal_error)?
    {
        result = flatten_file(&shell, &fal, &file)?;
    }
    Ok(crate::tree::json_response(&result))
}

const RESOURCE: &str = "LLL:EXT:backend/Resources/Private/Language/locallang_resource.xlf:";

/// `ResourceController::getResourceResponseData()`.
fn resource_data(fal: &BackendFal<'_>, resource: Option<&FileOrFolder>) -> Result<Value, Error> {
    let Some(resource) = resource else {
        return Ok(Value::Null);
    };
    Ok(Value::Array(match resource {
        FileOrFolder::File(AnyFile::File(file)) => [
            ("type", Value::from("file")),
            ("identifier", Value::from(file.combined_identifier())),
            ("name", Value::from(file.name())),
            (
                "hasPreview",
                Value::Bool(
                    file.is_image(&fal.fal).map_err(fal_error)?
                        || file.is_media_file(&fal.fal).map_err(fal_error)?,
                ),
            ),
            ("uid", Value::Int(file.uid())),
            (
                "metaUid",
                file.metadata(&fal.fal)
                    .map_err(fal_error)?
                    .get(&Key::from("uid"))
                    .cloned()
                    .unwrap_or(Value::Null),
            ),
            (
                "createdAt",
                Value::Int(file.creation_time(&fal.fal).map_err(fal_error)?),
            ),
            ("size", Value::Int(file.size(&fal.fal).map_err(fal_error)?)),
        ]
        .into_iter()
        .collect(),
        FileOrFolder::File(AnyFile::Processed(_)) => {
            return Err(Error::unsupported("renaming processed files"));
        }
        FileOrFolder::Folder(folder) => [
            ("type", Value::from("folder")),
            ("identifier", Value::from(folder.combined_identifier())),
            ("name", Value::from(folder.name())),
            ("hasPreview", Value::Bool(false)),
            ("uid", Value::Null),
            ("metaUid", Value::Null),
            ("createdAt", Value::Null),
            ("size", Value::Null),
        ]
        .into_iter()
        .collect(),
    }))
}

/// `ResourceController::getResponseData()`.
fn response_data(
    shell: &Shell<'_, '_>,
    fal: &BackendFal<'_>,
    success: bool,
    message: &str,
    origin: Option<&FileOrFolder>,
    resource: Option<&FileOrFolder>,
) -> Result<Response, Error> {
    let title = shell.sl(&format!(
        "{RESOURCE}ajax.{}",
        if success { "success" } else { "error" }
    ))?;
    {
        let scope = shell.scope;
        let ctx = scope.auth();
        let user = scope.user.borrow();
        let user = user.as_ref().expect("backend user");
        user.writelog_data(
            &ctx,
            LOG_TYPE_FILE,
            typo3_resource::file_utility::action::RENAME,
            if success { 0 } else { 1 },
            message,
            Array::new(),
        )?;
    }
    let status: Array = [Value::Array(
        [
            ("severity", Value::Int(0)),
            ("title", Value::from(title)),
            ("message", Value::from(message)),
            ("storeInSession", Value::Bool(false)),
        ]
        .into_iter()
        .collect(),
    )]
    .into_iter()
    .collect();
    let data: Array = [
        ("success", Value::Bool(success)),
        ("status", Value::Array(status)),
        ("origin", resource_data(fal, origin)?),
        ("resource", resource_data(fal, resource)?),
    ]
    .into_iter()
    .collect();
    Ok(crate::tree::json_response(&Value::Array(data)))
}

/// `ResourceController::gatherInformationAction()`.
pub(crate) fn gather_information_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let fal = crate::fal::fal(&shell)?;
    let identifier = request.query.get(&Key::from("identifier")).map(to_string);
    let identifier = identifier.unwrap_or_default();
    let resource = typo3_resource::factory::retrieve_file_or_folder_object(&fal.fal, &identifier)
        .map_err(fal_error)?;
    let is_readable = match &resource {
        None => return Ok(crate::controller::json_response("", 404)),
        Some(FileOrFolder::File(AnyFile::File(file))) => {
            file.check_action_permission(&fal.fal, "read")
        }
        Some(FileOrFolder::File(AnyFile::Processed(_))) => {
            return Err(Error::unsupported("information about processed files"));
        }
        Some(FileOrFolder::Folder(folder)) => folder.check_action_permission(&fal.fal, "read"),
    };
    if !is_readable.map_err(fal_error)? {
        return Ok(crate::controller::json_response("", 403));
    }
    Ok(crate::tree::json_response(&resource_data(
        &fal,
        resource.as_ref(),
    )?))
}

/// `ResourceController::replaceResourceAction()` (`resource_replace`): the uploaded file takes the
/// place of another one.
pub(crate) fn replace_resource_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let fal = crate::fal::fal(&shell)?;
    let label = |name: &str| shell.sl(&format!("{RESOURCE}ajax.error.message.{name}"));
    let uploaded_files = scope.globals.uploaded_files.clone();
    if uploaded_files.is_empty() {
        let message = label("resourceNotAvailableToUpload")?;
        return response_data(&shell, &fal, false, &message, None, None);
    }
    let parameter = |name: &str| {
        let body = request.body.as_ref();
        body.and_then(|body| body.get(&Key::from(name)).cloned())
    };
    let uid = parameter("uid").unwrap_or(Value::Null);
    let origin =
        typo3_resource::factory::retrieve_file_or_folder_object(&fal.fal, &to_string(&uid))
            .map_err(fal_error)?;
    let Some(origin) = origin else {
        return response_data(&shell, &fal, false, &label("resourceNotFound")?, None, None);
    };
    let keep_name = parameter("keepFilename").is_some_and(|keep| keep.to_bool());
    let mut commands = Array::new();
    commands.set_at(&["replace", "1", "data"], 1);
    commands.set_at(&["replace", "1", "uid"], uid);
    commands.set_at(&["replace", "1", "keepFilename"], keep_name);
    let mode = DuplicationBehavior::Replace;
    let result = process_data(&shell, &fal, commands, uploaded_files, mode)?;
    let messages = crate::data_handler::take_all_flash_messages(&shell, FLASH_MESSAGES)?;
    let messages: Vec<String> = messages
        .into_iter()
        .map(|message| message.message)
        .collect();
    let messages = messages.join("\n");
    let replacement = match result.get("replace").and_then(|results| results.first()) {
        Some(CommandResult::Files(files)) => files.first().cloned().map(FileOrFolder::File),
        _ => None,
    };
    let success = replacement.is_some();
    response_data(
        &shell,
        &fal,
        success,
        &messages,
        Some(&origin),
        replacement.as_ref(),
    )
}

/// `renderResultException()`: the message of the exception with those in it.
fn rendered_result(shell: &Shell<'_, '_>, error: typo3_resource::Error) -> Error {
    let typo3_resource::Error::Result {
        code,
        message,
        messages,
    } = error
    else {
        return fal_error(error);
    };
    let messages: Vec<String> = messages
        .iter()
        .map(|message| message.compile(&|label| shell.sl(label).unwrap_or_default()))
        .collect();
    let message = format!("{message}: {}", messages.join(" | "));
    Error::exception(class::RESULT, code, message)
}

/// `LinkController::resourceAction()` (`link_resource`): the link to a file or folder the user
/// selects in the link browser.
pub(crate) fn link_resource_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let fal = crate::fal::fal(&shell)?;
    let (link, message) = match resource_link(&fal, request) {
        Ok(link) => (Value::from(link), None),
        Err(Error::Exception { class, .. }) if class == class::RESULT => {
            return Err(Error::unsupported("a ResultException of a link"));
        }
        Err(Error::Exception {
            class,
            code,
            message,
        }) if !["Error", "TypeError", "ValueError"].contains(&class.as_str()) => {
            let is_forbidden = [
                class::INSUFFICIENT_FILE_ACCESS_PERMISSIONS,
                class::INSUFFICIENT_FOLDER_ACCESS_PERMISSIONS,
            ]
            .contains(&class.as_str());
            let label = match code {
                1679039650 => "resourceOutsideOfStorages",
                1679039649 => "resourceNotFileOrFolder",
                _ if is_forbidden => "resourceNoPermissionRead",
                _ => "",
            };
            let message = match label {
                "" => message,
                label => shell.sl(&format!("{RESOURCE}ajax.error.message.{label}"))?,
            };
            (Value::Null, Some(message))
        }
        Err(error) => return Err(error),
    };
    let success = message.is_none();
    let mut status = Array::new();
    if let Some(message) = message.filter(|message| !message.is_empty()) {
        let title = shell.sl(&format!("{RESOURCE}ajax.error"))?;
        let flash_message: Array = [
            ("severity", Value::Int(2)),
            ("title", Value::from(title)),
            ("message", Value::from(message)),
            ("storeInSession", Value::Bool(false)),
        ]
        .into_iter()
        .collect();
        status.push(flash_message);
    }
    let data: Array = [
        ("success", Value::Bool(success)),
        ("status", Value::Array(status)),
        ("link", link),
    ]
    .into_iter()
    .collect();
    Ok(crate::tree::json_response(&Value::Array(data)))
}

fn resource_link(fal: &BackendFal<'_>, request: &BackendRequest) -> Result<String, Error> {
    let body = request.body.as_ref();
    let identifier = body
        .and_then(|body| body.get(&Key::from("identifier")))
        .filter(|identifier| identifier.to_bool())
        .map(to_string);
    let resource = match identifier {
        Some(identifier) => {
            typo3_resource::factory::retrieve_file_or_folder_object(&fal.fal, &identifier)
                .map_err(fal_error)?
        }
        None => None,
    };
    let storage = match &resource {
        Some(FileOrFolder::File(AnyFile::File(file))) => file.storage(),
        Some(FileOrFolder::Folder(folder)) => folder.storage(),
        _ => {
            return Err(Error::exception(
                "InvalidArgumentException",
                1679039649,
                "Resource must be a file or a folder",
            ));
        }
    };
    if storage.is_fallback_storage() {
        return Err(Error::exception(
            class::INSUFFICIENT_FILE_ACCESS_PERMISSIONS,
            1679039650,
            "You are not allowed to access files outside your storages",
        ));
    }
    let encode = |identifier: &str| {
        String::from_utf8_lossy(&typo3_php::url::urlencode(identifier.as_bytes())).into_owned()
    };
    match &resource {
        Some(FileOrFolder::File(AnyFile::File(file))) => {
            if !file
                .check_action_permission(&fal.fal, "read")
                .map_err(fal_error)?
            {
                return Err(Error::exception(
                    class::INSUFFICIENT_FILE_ACCESS_PERMISSIONS,
                    1779001351,
                    "You are not allowed to access this file",
                ));
            }
            Ok(match file.uid() {
                uid if uid > 0 => format!("t3://file?uid={uid}"),
                _ => format!("t3://file?identifier={}", encode(&file.identifier())),
            })
        }
        // reading the folder checked the permission
        Some(FileOrFolder::Folder(folder)) => Ok(format!(
            "t3://folder?storage={}&identifier={}",
            storage.uid(),
            encode(&format!("/{}", folder.identifier().trim_start_matches('/')))
        )),
        _ => unreachable!("checked above"),
    }
}

/// `ResourceController::renameResourceAction()` (`resource_rename`).
pub(crate) fn rename_resource_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let fal = crate::fal::fal(&shell)?;
    let body = request.body.clone().unwrap_or_default();
    let identifier = body
        .get(&Key::from("identifier"))
        .filter(|value| value.to_bool())
        .map(to_string);
    let origin = match identifier {
        Some(identifier) => {
            typo3_resource::factory::retrieve_file_or_folder_object(&fal.fal, &identifier)
                .map_err(fal_error)?
        }
        None => None,
    };
    let sprintf = |label: &str, arguments: &[&str]| -> Result<String, Error> {
        Ok(typo3_backend_utility::php::sprintf(
            &shell.sl(&format!("{RESOURCE}{label}"))?,
            arguments,
        ))
    };
    let outcome = (|| -> Result<Result<(FileOrFolder, FileOrFolder, String), Response>, Error> {
        let origin = match &origin {
            Some(origin @ (FileOrFolder::Folder(_) | FileOrFolder::File(AnyFile::File(_)))) => {
                origin.clone()
            }
            _ => {
                return Err(Error::exception(
                    "InvalidArgumentException",
                    1676979120,
                    "Resource must be a file or a folder",
                ));
            }
        };
        let (storage, permitted) = match &origin {
            FileOrFolder::Folder(folder) => (
                folder.storage(),
                folder
                    .check_action_permission(&fal.fal, "rename")
                    .map_err(fal_error)?,
            ),
            FileOrFolder::File(AnyFile::File(file)) => (
                file.storage(),
                file.check_action_permission(&fal.fal, "rename")
                    .map_err(fal_error)?,
            ),
            FileOrFolder::File(AnyFile::Processed(_)) => unreachable!("checked above"),
        };
        if storage.is_fallback_storage() {
            return Err(Error::exception(
                class::INSUFFICIENT_FILE_ACCESS_PERMISSIONS,
                1676299579,
                "You are not allowed to access files outside your storages",
            ));
        }
        if !permitted {
            return Err(Error::exception(
                class::INSUFFICIENT_FILE_ACCESS_PERMISSIONS,
                1676979130,
                "You are not allowed to rename the resource",
            ));
        }
        let name = body
            .get(&Key::from("resourceName"))
            .filter(|value| value.to_bool())
            .map(to_string);
        let Some(name) = name.filter(|name| !name.trim().is_empty()) else {
            return Err(Error::exception(
                "InvalidArgumentException",
                1676978732,
                "The resource name cannot be empty",
            ));
        };
        let old_name = match &origin {
            FileOrFolder::Folder(folder) => folder.name().to_string(),
            FileOrFolder::File(file) => file.name(),
        };
        if old_name == name {
            let message = sprintf("ajax.error.message.resourceNameNotDifferent", &[&old_name])?;
            return Ok(Err(response_data(
                &shell,
                &fal,
                true,
                &message,
                Some(&origin),
                None,
            )?));
        }
        let renamed = match &origin {
            FileOrFolder::Folder(folder) => {
                FileOrFolder::Folder(folder.rename(&fal.fal, &name).map_err(fal_error)?)
            }
            FileOrFolder::File(AnyFile::File(file)) => FileOrFolder::File(
                file.rename(&fal.fal, &name, DuplicationBehavior::Rename)
                    .map_err(|error| rendered_result(&shell, error))?,
            ),
            FileOrFolder::File(AnyFile::Processed(_)) => unreachable!("checked above"),
        };
        let new_name = match &renamed {
            FileOrFolder::Folder(folder) => folder.name().to_string(),
            FileOrFolder::File(file) => file.name(),
        };
        if new_name == old_name {
            let message = sprintf("ajax.error.message.resourceNotRenamed", &[&old_name])?;
            return Ok(Err(response_data(
                &shell,
                &fal,
                false,
                &message,
                Some(&origin),
                None,
            )?));
        }
        Ok(Ok((origin, renamed, old_name)))
    })();
    match outcome {
        Ok(Ok((origin, renamed, old_name))) => {
            let new_name = match &renamed {
                FileOrFolder::Folder(folder) => folder.name().to_string(),
                FileOrFolder::File(file) => file.name(),
            };
            let message = sprintf("ajax.success.message.renamed", &[&old_name, &new_name])?;
            // the origin is the same object as the renamed file (`File::rename()` updates it)
            let origin = match (&origin, &renamed) {
                (FileOrFolder::File(_), FileOrFolder::File(_)) => renamed.clone(),
                _ => origin,
            };
            response_data(&shell, &fal, true, &message, Some(&origin), Some(&renamed))
        }
        Ok(Err(response)) => Ok(response),
        Err(Error::Exception {
            class,
            code,
            message,
        }) if class != typo3_resource::class::RESULT => {
            // `catch (\Exception)` does not catch the errors of the engine
            if ["Error", "TypeError", "ValueError", "ArgumentCountError"].contains(&class.as_str())
            {
                return Err(Error::Exception {
                    class,
                    code,
                    message,
                });
            }
            let message = match code {
                1676979120 => shell.sl(&format!(
                    "{RESOURCE}ajax.error.message.resourceNotFileOrFolder"
                ))?,
                1676299579 => shell.sl(&format!(
                    "{RESOURCE}ajax.error.message.resourceOutsideOfStorages"
                ))?,
                1676979130 => shell.sl(&format!(
                    "{RESOURCE}ajax.error.message.resourceNoPermissionRename"
                ))?,
                1676978732 => shell.sl(&format!(
                    "{RESOURCE}ajax.error.message.resourceNameCannotBeEmpty"
                ))?,
                _ => message,
            };
            response_data(&shell, &fal, false, &message, None, None)
        }
        Err(Error::Exception { message, .. }) => {
            response_data(&shell, &fal, false, &message, None, None)
        }
        Err(error) => Err(error),
    }
}
