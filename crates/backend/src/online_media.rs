//! Online media (YouTube, Vimeo) by URL: `OnlineMediaController` (`online_media`,
//! `online_media_create`) and `FileUpdateOnlineMediaController` (`file_update_online_media`).

use std::rc::Rc;

use typo3_fluid_typo3::messaging::{FlashMessage, Severity};
use typo3_frontend::Response;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};
use typo3_resource::File;
use typo3_resource::online_media::{OnlineMedia, transform_url_to_file};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::data_handler::{FLASH_MESSAGES, enqueue_in_session};
use crate::fal::{BackendFal, fal_error};
use crate::php::{to_int, to_string};
use crate::shell::Shell;

const CORE: &str = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:";

fn body(request: &BackendRequest, name: &str) -> Option<Value> {
    request
        .body
        .as_ref()
        .and_then(|body| body.get(&Key::from(name)))
        .cloned()
}

fn body_string(request: &BackendRequest, name: &str) -> String {
    body(request, name)
        .map(|value| to_string(&value))
        .unwrap_or_default()
}

fn extensions(list: &str) -> Vec<String> {
    typo3_core::php::trim_explode(",", list, false)
        .into_iter()
        .map(str::to_string)
        .collect()
}

/// `addMediaFromUrl()`.
fn add_media_from_url(
    shell: &Shell<'_, '_>,
    fal: &BackendFal<'_>,
    url: &str,
    target_folder: &str,
    allowed_extensions: &[String],
) -> Result<Option<OnlineMedia>, Error> {
    let mut folder = None;
    if !target_folder.is_empty() && target_folder != "0" {
        folder = match typo3_resource::factory::get_folder_object_from_combined_identifier(
            &fal.fal,
            target_folder,
        ) {
            Ok(folder) => Some(folder).filter(|folder| !folder.storage().is_fallback_storage()),
            Err(error @ typo3_resource::Error::Unsupported(_)) => return Err(fal_error(error)),
            Err(_) => None,
        };
    }
    let folder = match folder {
        Some(folder) => folder,
        None => {
            let user_folder = shell
                .ts_config()?
                .at(&["options.", "defaultUploadFolder"])
                .map(to_string)
                .unwrap_or_default();
            typo3_resource::default_upload_folder::resolve(
                &fal.fal,
                &user_folder,
                None,
                &fal.file_storages()?,
                None,
            )
            .map_err(fal_error)?
            .ok_or_else(|| {
                Error::exception(
                    "TypeError",
                    0,
                    "OnlineMediaHelperRegistry::transformUrlToFile(): Argument #2 ($targetFolder) must be of type TYPO3\\CMS\\Core\\Resource\\Folder, false given",
                )
            })?
        }
    };
    transform_url_to_file(&fal.fal, url, &folder, allowed_extensions).map_err(fal_error)
}

/// `OnlineMediaController::createAction()`.
pub(crate) fn create_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let fal = crate::fal::fal(&shell)?;
    let url = body(request, "url").filter(Value::to_bool);
    let mut data = Array::new();
    if let Some(url) = url {
        let media = add_media_from_url(
            &shell,
            &fal,
            &to_string(&url),
            &body_string(request, "targetFolder"),
            &extensions(&body_string(request, "allowed")),
        )?;
        match media {
            Some(OnlineMedia::Added(file) | OnlineMedia::AlreadyExists(file)) => {
                data.insert("file", file.uid());
            }
            None => data.insert(
                "error",
                shell.sl(&format!("{CORE}online_media.error.invalid_url"))?,
            ),
        }
    }
    Ok(crate::tree::json_response(&Value::Array(data)))
}

/// `OnlineMediaController::mainAction()`.
pub(crate) fn main_action(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let fal = crate::fal::fal(&shell)?;
    let mut redirect = body_string(request, "redirect");
    let new_media = match body(request, "data") {
        Some(Value::Array(data)) => match data.get(&Key::from("newMedia")) {
            Some(Value::Array(new_media)) => new_media.clone(),
            _ => Array::new(),
        },
        _ => Array::new(),
    };
    for media in new_media.values() {
        let Value::Array(media) = media else {
            continue;
        };
        let field = |name: &str| {
            media
                .get(&Key::from(name))
                .filter(|value| value.to_bool())
                .map(to_string)
        };
        let (Some(url), Some(target)) = (field("url"), field("target")) else {
            continue;
        };
        let allowed = field("allowed").map_or_else(Vec::new, |allowed| extensions(&allowed));
        let failed = "online_media.error.new_media.failed";
        let (message, title, severity) =
            match add_media_from_url(&shell, &fal, &url, &target, &allowed)? {
                Some(OnlineMedia::Added(file)) => {
                    (file.name(), "online_media.new_media.added", Severity::Ok)
                }
                Some(OnlineMedia::AlreadyExists(file)) => (
                    crate::form_engine::sprintf(
                        &shell.sl(&format!("{CORE}online_media.error.already_exists"))?,
                        &[Value::from(file.name())],
                    ),
                    failed,
                    Severity::Warning,
                ),
                None => (
                    shell.sl(&format!("{CORE}online_media.error.invalid_url"))?,
                    failed,
                    Severity::Error,
                ),
            };
        let message = FlashMessage {
            message,
            title: shell.sl(&format!("{CORE}{title}"))?,
            severity,
            store_in_session: true,
        };
        enqueue_in_session(&shell, FLASH_MESSAGES, message)?;
        if (redirect.is_empty() || redirect == "0")
            && let Some(own) = field("redirect")
        {
            redirect = own;
        }
    }
    let redirect = crate::simple_data_handler::sanitize_local_url(
        &redirect,
        request,
        &scope.instance.environment,
    );
    if redirect.is_empty() {
        return Err(Error::exception(
            "RuntimeException",
            1511945040,
            "No redirect after uploading a media found, probably a mis-use of the template not sending the proper Return URL.",
        ));
    }
    Ok(Response::redirect(&redirect, 303, &[]))
}

/// `FileUpdateOnlineMediaController::handleRequest()`.
pub(crate) fn update_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let respond = |success: bool, status: u16| {
        crate::controller::json_response(&format!("{{\"success\":{success}}}"), status)
    };
    let shell = Shell::new(scope, request)?;
    let fal = crate::fal::fal(&shell)?;
    let resource = match body(request, "resource") {
        Some(Value::Array(resource)) => resource,
        _ => Array::new(),
    };
    let uid = resource.get(&Key::from("uid")).filter(|uid| !uid.is_null());
    let is_file = resource
        .get(&Key::from("type"))
        .is_some_and(|kind| to_string(kind) == "file");
    let (true, Some(uid)) = (is_file, uid) else {
        return Ok(respond(false, 400));
    };
    let file = match typo3_resource::factory::get_file_object(&fal.fal, to_int(uid), None) {
        Ok(file) => file,
        Err(error) if error.is(typo3_resource::class::FILE_DOES_NOT_EXIST) => {
            return Ok(respond(false, 400));
        }
        Err(error) => return Err(fal_error(error)),
    };
    if !can_update(&shell, &fal, &file)? {
        return Ok(respond(false, 400));
    }
    typo3_resource::online_media::update_preview_image(&fal.fal, &file).map_err(fal_error)?;
    let metadata = typo3_resource::online_media::metadata(&fal.fal, &file).map_err(fal_error)?;
    file.metadata_add(metadata.unwrap_or_default());
    file.metadata_save(&fal.fal).map_err(fal_error)?;
    Ok(respond(true, 200))
}

fn can_update(shell: &Shell<'_, '_>, fal: &BackendFal<'_>, file: &Rc<File>) -> Result<bool, Error> {
    Ok(
        typo3_resource::online_media::has_online_media_helper(&fal.fal, &file.extension())
            && file
                .check_action_permission(&fal.fal, "editMeta")
                .map_err(fal_error)?
            && file
                .metadata(&fal.fal)
                .map_err(fal_error)?
                .get(&Key::from("uid"))
                .is_some()
            && shell
                .scope
                .user
                .borrow()
                .as_ref()
                .is_some_and(|user| user.check("tables_modify", "sys_file_metadata")),
    )
}
