//! `ImageManipulationController` of `typo3/cms-backend` (AJAX route `wizard_image_manipulation`):
//! the content of the cropping modal, signed by the image manipulation element; and
//! `ImageProcessController` (`image_processing`), which processes deferred thumbnails.

use typo3_frontend::Response;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::fal::fal_error;
use crate::form_engine::FormEngine;
use crate::php::{to_int, to_string};
use crate::shell::Shell;

fn body_string(request: &BackendRequest, name: &str) -> String {
    request
        .body
        .as_ref()
        .and_then(|body| body.get(&Key::from(name)))
        .map(to_string)
        .unwrap_or_default()
}

/// `ImageManipulationController::getWizardContent()`.
pub(crate) fn get_wizard_content(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let arguments = body_string(request, "arguments");
    let token = scope.backend.hash.hmac(
        &arguments,
        "ajax_wizard_image_manipulation",
        typo3_authentication::security::HashAlgo::Sha1,
    );
    if token != body_string(request, "signature") {
        return Ok(Response::html("", 403, &[]));
    }
    let parsed = match crate::shell::json_decode(&arguments) {
        Some(Value::Array(parsed)) => parsed,
        _ => Array::new(),
    };
    let engine = FormEngine::new(&shell);
    let fal = engine.fal()?;
    let file_uid = parsed.get(&Key::from("image")).cloned().unwrap_or(Value::Null);
    let mut image = Value::Null;
    if typo3_backend_utility::php::can_be_interpreted_as_integer(&file_uid) {
        match typo3_resource::factory::get_file_object(&fal.fal, to_int(&file_uid), None) {
            Ok(file) => {
                let mut array = Array::new();
                array.insert("uid", file.uid());
                array.insert("name", file.name());
                array.insert("properties", file.properties(&fal.fal).map_err(fal_error)?);
                image = Value::Array(array);
            }
            Err(error) if error.is(typo3_resource::class::FILE_DOES_NOT_EXIST) => {}
            Err(error) => return Err(fal_error(error)),
        }
    }
    let mut variables = Array::new();
    variables.insert("image", image);
    variables.insert(
        "cropVariants",
        parsed
            .get(&Key::from("cropVariants"))
            .cloned()
            .unwrap_or(Value::Null),
    );
    let html = engine.render_template_with_images("Form/ImageManipulationWizard", variables)?;
    Ok(Response::html(&html, 200, &[]))
}

/// `ImageProcessController::process()`: the processed file of a deferred processing URL; any
/// error of the processing answers with status 404, files the user may not read with 403.
pub(crate) fn process(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let id = request
        .query
        .get(&Key::from("id"))
        .map(to_int)
        .unwrap_or(0);
    let fal = crate::fal::fal(&shell)?;
    let processed = match typo3_resource::processing::process_deferred(&fal.fal, id) {
        Ok(processed) => processed,
        Err(typo3_resource::Error::Unsupported(what)) => return Err(Error::unsupported(what)),
        Err(_) => return Ok(Response::html("", 404, &[])),
    };
    let readable = processed
        .original_file()
        .check_action_permission(&fal.fal, "read");
    match readable {
        Ok(false) => return Ok(Response::html("", 403, &[])),
        Err(typo3_resource::Error::Unsupported(what)) => return Err(Error::unsupported(what)),
        Err(_) => return Ok(Response::html("", 404, &[])),
        Ok(true) => {}
    }
    let url = match processed.public_url(&fal.fal) {
        Ok(url) => url.unwrap_or_default(),
        Err(typo3_resource::Error::Unsupported(what)) => return Err(Error::unsupported(what)),
        Err(_) => return Ok(Response::html("", 404, &[])),
    };
    let location = crate::simple_data_handler::location_header_url(&url, request);
    Ok(Response::redirect(&location, 302, &[]))
}
