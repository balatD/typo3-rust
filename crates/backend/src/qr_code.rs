//! `QrCodeController`: QR codes of preview links as image and download.

use typo3_authentication::qr_code::svg_with;
use typo3_frontend::Response;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};
use typo3_resource::imaging::graphical_functions::GraphicalFunctions;

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::fal::fal_error;
use crate::php::to_string;
use crate::shell::Shell;

const MARGIN: usize = 2;

/// `QrCodeSize`.
fn size(name: &str) -> Option<usize> {
    Some(match name {
        "small" => 64,
        "medium" => 128,
        "large" => 256,
        "mega" => 512,
        _ => return None,
    })
}

fn invalid(code: i64, message: String) -> Error {
    Error::exception("InvalidArgumentException", code, message)
}

fn text(parameters: &Array, name: &str) -> String {
    parameters.at(&[name]).map(to_string).unwrap_or_default()
}

/// `getQrCodeAction()`.
pub(crate) fn image_action(request: &BackendRequest) -> Result<Response, Error> {
    let content = text(&request.query, "content");
    if content.is_empty() {
        return Err(invalid(
            1762811499,
            "Content of the QR Code cannot be empty".into(),
        ));
    }
    let size = size(&text(&request.query, "size")).unwrap_or(128);
    let mut response = Response::new(200).with_header("Content-Type", "image/svg+xml");
    response.body = svg_with(&content, size, MARGIN)?;
    Ok(response)
}

/// `downloadAction()`.
pub(crate) fn download_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let body = request.body.clone().unwrap_or_default();
    let content = text(&body, "content");
    if content.is_empty() {
        return Err(invalid(
            1762811481,
            "Content of the QR Code cannot be empty".into(),
        ));
    }
    let size = size(&text(&body, "size")).unwrap_or(64);
    let format = match body.at(&["format"]).filter(|format| !format.is_null()) {
        Some(format) => to_string(format),
        None => "svg".to_string(),
    };
    let svg = svg_with(&content, size, MARGIN)?;
    let name = format!("qrcode-{size}px-{}", crate::page::sha1_hex(&svg));
    let (mime_type, contents) = match format.as_str() {
        "svg" => ("image/svg+xml", svg.into_bytes()),
        "png" => ("image/png", png(scope, request, &name, &svg, size)?),
        _ => {
            return Err(invalid(
                1762718268,
                format!("The suffix \"{format}\" is not supported."),
            ));
        }
    };
    let mut response = Response::new(200)
        .with_header("Content-Type", mime_type)
        .with_header(
            "Content-Disposition",
            &format!("attachment; filename=\"{name}.{format}\""),
        )
        .with_header("Content-Length", &contents.len().to_string());
    match String::from_utf8(contents) {
        Ok(contents) => response.body = contents,
        Err(error) => response.binary_body = Some(error.into_bytes()),
    }
    Ok(response)
}

/// `convertTo()`: the image library makes a PNG of the SVG. Without one it stays an SVG.
fn png(
    scope: &Scope<'_>,
    request: &BackendRequest,
    name: &str,
    svg: &str,
    size: usize,
) -> Result<Vec<u8>, Error> {
    let shell = Shell::new(scope, request)?;
    let fal = crate::fal::fal(&shell)?;
    let environment = &scope.instance.environment;
    let folder = format!("{}/transient", fal.fal.var_path);
    let source = format!("{folder}/{name}.svg");
    let failed = |_| {
        let message = format!("Unable to write file {source}");
        Error::exception("RuntimeException", 1762718307, message)
    };
    std::fs::create_dir_all(environment.real_path(&folder)).map_err(failed)?;
    std::fs::write(environment.real_path(&source), svg).map_err(failed)?;
    let size = Value::from(size.to_string());
    let image = GraphicalFunctions::new(&fal.fal)
        .resize(&source, "png", &size, &size, "", &Array::new(), true)
        .map_err(fal_error)?;
    let image = image.map(|image| environment.real_path(image.file_path()));
    let contents = image.as_ref().and_then(|path| std::fs::read(path).ok());
    let _ = std::fs::remove_file(environment.real_path(&source));
    if let Some(path) = image {
        let _ = std::fs::remove_file(path);
    }
    contents.ok_or_else(|| {
        let message = format!("Failed create PNG {folder}/{name}.png from SVG {source} file.");
        Error::exception("RuntimeException", 1762718351, message)
    })
}
