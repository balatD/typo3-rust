//! `EidHandler` with the eID scripts of the core: `ShowImageController` (`tx_cms_showpic`)
//! and `FileDumpController` (`dumpFile`).
//!
//! eID scripts run before the request handler sets `$GLOBALS['TYPO3_REQUEST']`, so FAL adds
//! neither URL prefixes nor metadata overlays and creates no file dump URLs here.

use indexmap::IndexMap;
use typo3_authentication::password_hashing::constant_time_eq;
use typo3_authentication::security::HashAlgo;
use typo3_fluid_typo3::resource::Resource;
use typo3_php::standard::pathinfo;
use typo3_php::{Array as PhpArray, Key, Value as PhpValue};
use typo3_resource::imaging::manipulation::CropVariantCollection;
use typo3_resource::processing::{self, repository};
use typo3_resource::{AnyFile, Fal, class, factory};

use crate::Error;
use crate::application::Next;
use crate::bridge::{php_int, php_string, site_to_php_array};
use crate::event::{ModifyFileDumpEvent, listener_error};
use crate::fal::{FrontendFal, fal_error};
use crate::http::{Response, ServerRequest};
use crate::php::html::htmlspecialchars;
use crate::pipeline::{FrontendRequest, Scope};
use crate::utility::{can_be_interpreted_as_integer, implode_attributes};

const SHOW_IMAGE: &str = "TYPO3\\CMS\\Frontend\\Controller\\ShowImageController::processRequest";
const FILE_DUMP: &str = "TYPO3\\CMS\\Core\\Controller\\FileDumpController::dumpAction";

type FalResult<T> = Result<T, typo3_resource::Error>;

/// `EidHandler`.
pub(super) fn handler<'a>(
    scope: &Scope<'a>,
    request: FrontendRequest<'a>,
    next: Next<'_, 'a>,
) -> Result<Response, Error> {
    let body = request
        .server
        .parsed_body
        .as_ref()
        .and_then(|body| body.get("eID"));
    let eid = body
        .filter(|value| !value.is_null())
        .or_else(|| request.server.query_params.get("eID"))
        .filter(|value| !value.is_null());
    let eid = match eid {
        None => return next(request),
        Some(typo3_site::Value::String(eid)) => eid,
        Some(_) => return Ok(Response::new(400)),
    };
    let target = match scope.instance.fe(&["eID_include", eid]) {
        Some(target) if target.to_bool() => php_string(target),
        _ => return Ok(Response::new(404)),
    };
    let query = site_to_php_array(&request.server.query_params);
    let fal = FrontendFal::for_eid(scope, &request)?;
    match target.trim_start_matches('\\') {
        SHOW_IMAGE => show_image(scope, &fal.get(), &query),
        FILE_DUMP => dump_file(scope, &request.server, &fal.get(), &query),
        _ => Err(Error::unsupported(format!("the eID script {target}"))),
    }
}

fn get<'v>(array: &'v PhpArray, name: &str) -> Option<&'v PhpValue> {
    array.get(&Key::from(name)).filter(|value| !value.is_null())
}

/// `isFileValid()`.
fn is_file_valid(fal: &Fal, file: &typo3_resource::File) -> bool {
    file.storage().driver_type() != "Local"
        || typo3_resource::file_name_validator(fal)
            .is_valid(typo3_core::php::basename(&file.identifier()))
}

/// `ShowImageController::processRequest()`.
fn show_image(scope: &Scope<'_>, fal: &Fal, query: &PhpArray) -> Result<Response, Error> {
    match show_image_content(scope, fal, query) {
        Ok(content) => {
            let mut response = Response::new(200);
            response.body = content;
            Ok(response)
        }
        Err(error) if error.is(class::INVALID_ARGUMENT) => Ok(Response::new(410)),
        Err(error) if error.is(class::CORE) => Ok(Response::new(404)),
        Err(error) => Err(fal_error(error)),
    }
}

/// `initialize()`, `main()` and `processImage()`.
fn show_image_content(scope: &Scope<'_>, fal: &Fal, query: &PhpArray) -> FalResult<String> {
    let invalid = |message: &str, code: i64| {
        typo3_resource::Error::exception(class::INVALID_ARGUMENT, code, message)
    };
    let (Some(file_uid), Some(PhpValue::Array(parameters))) = (
        get(query, "file").filter(|file| file.to_bool()),
        get(query, "parameters"),
    ) else {
        return Err(invalid("No valid fileUid given", 1476048455));
    };
    let file_uid = php_string(file_uid);
    let encoded: String = parameters.values().map(php_string).collect();
    let hmac = scope.instance.hash.hmac(
        &format!("{file_uid}|{encoded}"),
        "tx_cms_showpic",
        HashAlgo::Sha3_256,
    );
    let valid = matches!(get(query, "md5"), Some(PhpValue::String(given)) if constant_time_eq(hmac.as_bytes(), given));
    if !valid {
        return Err(invalid("hash does not match", 1476048456));
    }

    let decoded = typo3_php::base64::base64_decode(encoded.as_bytes());
    let parameters = match typo3_site::value::json_decode(&String::from_utf8_lossy(&decoded), 512) {
        Some(typo3_site::Value::Array(parameters) | typo3_site::Value::Object(parameters)) => {
            site_to_php_array(&parameters)
        }
        _ => PhpArray::new(),
    };

    let integer_uid = can_be_interpreted_as_integer(&crate::Value::from(file_uid.as_str()));
    let file = if integer_uid {
        Some(factory::get_file_object(
            fal,
            crate::php::string_to_int(&file_uid),
            None,
        )?)
    } else {
        match factory::retrieve_file_or_folder_object(fal, &file_uid)? {
            Some(factory::FileOrFolder::File(AnyFile::File(file))) => Some(file),
            Some(factory::FileOrFolder::File(AnyFile::Processed(_))) => {
                return Err(typo3_resource::Error::unsupported(
                    "eID \"tx_cms_showpic\" of a processed file",
                ));
            }
            _ => None,
        }
    };
    let Some(file) = file.filter(|file| is_file_valid(fal, file)) else {
        return Err(typo3_resource::Error::exception(
            class::CORE,
            1594043425,
            "File processing for local storage is denied",
        ));
    };
    let insecure_frame = scope
        .instance
        .sys(&[
            "features",
            "security.frontend.allowInsecureFrameOptionInShowImageController",
        ])
        .is_some_and(PhpValue::to_bool);
    let frame = get(query, "frame")
        .filter(|_| insecure_frame)
        .map(php_string)
        .filter(|frame| can_be_interpreted_as_integer(&crate::Value::from(frame.as_str())))
        .map_or(PhpValue::Null, |frame| {
            PhpValue::Int(crate::php::string_to_int(&frame))
        });

    let string = |name: &str| get(&parameters, name).map(php_string).unwrap_or_default();
    let size = |name: &str| {
        get(&parameters, name)
            .map_or(0, php_int)
            .clamp(0, 2_000_000_000)
    };
    let max = if format!("{}{}", string("width"), string("height")).contains('m') {
        "m"
    } else {
        ""
    };
    let mut configuration = PhpArray::new();
    configuration.insert("width", format!("{}{max}", size("width")).as_str());
    configuration.insert("height", size("height"));
    configuration.insert("frame", frame);
    configuration.insert(
        "crop",
        get(&parameters, "crop").cloned().unwrap_or(PhpValue::Null),
    );
    let processed = file.process(
        fal,
        processing::CONTEXT_IMAGE_CROP_SCALE_MASK,
        &configuration,
    )?;

    let title = parameters
        .get(&Key::from("title"))
        .map_or_else(|| "Image".to_string(), php_string);
    if get(&parameters, "title").is_none()
        && parameters.contains_key(&Key::from("title"))
        && !file.property(fal, "title")?.to_bool()
    {
        return Err(typo3_resource::Error::exception(
            "TypeError",
            0,
            "htmlspecialchars(): Argument #1 ($string) must be of type string, null given",
        ));
    }
    let property = |name: &str| -> FalResult<String> {
        let value = file.property(fal, name)?;
        Ok(if value.to_bool() {
            php_string(&value)
        } else {
            title.clone()
        })
    };
    let attributes = IndexMap::from([
        (
            "src".to_string(),
            processed.public_url(fal)?.unwrap_or_default(),
        ),
        ("alt".to_string(), property("alternative")?),
        ("title".to_string(), property("title")?),
        (
            "width".to_string(),
            php_string(&processed.property(fal, "width")?),
        ),
        (
            "height".to_string(),
            php_string(&processed.property(fal, "height")?),
        ),
    ]);
    let body_tag = match parameters.get(&Key::from("bodyTag")) {
        Some(body_tag) => php_string(body_tag),
        None => "<body>".to_string(),
    };
    Ok(SHOW_IMAGE_TEMPLATE
        .replace(
            "###TITLE###",
            &htmlspecialchars(&property("title")?, true, true),
        )
        .replace(
            "###IMAGE###",
            &format!("<img {}>", implode_attributes(&attributes)),
        )
        .replace("###BODY###", &body_tag))
}

const SHOW_IMAGE_TEMPLATE: &str = "<!DOCTYPE html>
<html>
<head>
\t<title>###TITLE###</title>
\t<meta name=\"robots\" content=\"noindex,follow\" />
</head>
###BODY###
\t###IMAGE###
</body>
</html>";

/// `FileDumpController::dumpAction()`.
fn dump_file(
    scope: &Scope<'_>,
    request: &ServerRequest,
    fal: &Fal,
    query: &PhpArray,
) -> Result<Response, Error> {
    let parameters = dump_parameters(query);
    let valid = matches!(
        get(query, "token"),
        Some(PhpValue::String(token)) if is_token_valid(scope, &parameters, token)
    );
    if !valid {
        return Ok(Response::new(403));
    }
    let file = match dumped_file(fal, &parameters) {
        Ok(file) => file,
        Err(error) if error.is(class::EXCEPTION) => None,
        Err(error) => return Err(fal_error(error)),
    };
    let Some(mut file) = file else {
        return Ok(Response::new(404));
    };
    let event = scope.instance.events.dispatch(|| ModifyFileDumpEvent {
        file: file.clone(),
        request: request.clone(),
        response: None,
    });
    if let Some(event) = event.map_err(listener_error)? {
        file = event.file;
        if let Some(response) = event.response {
            return Ok(with_policy(&file.name(), response));
        }
    }
    stream(fal, &parameters, file).map_err(fal_error)
}

/// `buildParametersFromRequest()`, with the values as strings.
fn dump_parameters(query: &PhpArray) -> IndexMap<&'static str, String> {
    let mut parameters = IndexMap::from([("eID", "dumpFile".to_string())]);
    for name in ["t", "f", "r", "p", "s", "cv", "dl", "fn"] {
        let Some(value) = get(query, name).map(php_string) else {
            continue;
        };
        if value.is_empty() || value == "0" {
            continue;
        }
        let value = match name {
            "f" | "r" | "p" | "dl" => crate::php::string_to_int(&value).to_string(),
            _ => value,
        };
        parameters.insert(name, value);
    }
    parameters
}

/// `FileDumpService::isTokenValid()`.
fn is_token_valid(
    scope: &Scope<'_>,
    parameters: &IndexMap<&'static str, String>,
    token: &[u8],
) -> bool {
    let selectors: Vec<&str> = ["f", "r", "p"]
        .into_iter()
        .filter(|selector| parameters.contains_key(selector))
        .collect();
    let [selector] = selectors[..] else {
        return false;
    };
    if token.is_empty() || parameters.get("t").map(String::as_str) != Some(selector) {
        return false;
    }
    let values: Vec<&str> = parameters.values().map(String::as_str).collect();
    let expected = scope.instance.hash.hmac(
        &values.join("|"),
        "resourceStorageDumpFile",
        HashAlgo::Sha3_256,
    );
    constant_time_eq(expected.as_bytes(), token)
}

/// `createFileObjectByParameters()`.
fn dumped_file(
    fal: &Fal,
    parameters: &IndexMap<&'static str, String>,
) -> FalResult<Option<Resource>> {
    let uid = |name: &str| {
        parameters
            .get(name)
            .map(|uid| crate::php::string_to_int(uid))
    };
    if let Some(uid) = uid("f") {
        let file = factory::get_file_object(fal, uid, None)?;
        let gone = file.is_deleted() || file.is_missing(fal)? || !is_file_valid(fal, &file);
        return Ok((!gone).then_some(Resource::File(file)));
    }
    if let Some(uid) = uid("r") {
        let reference = factory::get_file_reference_object(fal, uid, None, false)?;
        let gone = reference.is_missing(fal)? || !is_file_valid(fal, &reference.original_file());
        return Ok((!gone).then_some(Resource::Reference(reference)));
    }
    if let Some(uid) = uid("p") {
        let processed = repository::find_by_uid(fal, uid)?;
        let gone = processed.is_deleted() || !is_file_valid(fal, &processed.original_file());
        return Ok((!gone).then_some(Resource::Processed(processed)));
    }
    Ok(None)
}

/// Processes the file as the parameters ask for and streams it (`streamFile()`).
fn stream(
    fal: &Fal,
    parameters: &IndexMap<&'static str, String>,
    file: Resource,
) -> FalResult<Response> {
    let mut instructions = PhpArray::new();
    if let Some(variant) = parameters.get("cv") {
        let crop = match &file {
            Resource::Reference(_) => php_string(&file.property(fal, "crop")?),
            _ => String::new(),
        };
        let area = CropVariantCollection::create(&crop, &PhpArray::new()).crop_area(variant);
        let area = if area.is_empty() {
            PhpValue::Null
        } else {
            area.make_absolute(
                &file.property(fal, "width")?,
                &file.property(fal, "height")?,
            )?
            .to_value()
        };
        instructions.insert("crop", area);
    }
    if let Some(size) = parameters.get("s") {
        let size = typo3_core::php::trim_explode(":", size, false);
        for (index, name) in ["width", "height"].into_iter().enumerate() {
            instructions.insert(
                name,
                size.get(index)
                    .map_or(PhpValue::Null, |value| PhpValue::from(*value)),
            );
        }
        for (index, name) in ["minWidth", "minHeight", "maxWidth", "maxHeight"]
            .into_iter()
            .enumerate()
        {
            let value = size
                .get(index + 2)
                .filter(|value| !value.is_empty() && **value != "0");
            instructions.insert(
                name,
                value.map_or(PhpValue::Null, |value| {
                    PhpValue::Int(crate::php::string_to_int(value))
                }),
            );
        }
    }
    let file = match (file.original_file(), file) {
        (Some(original), _) if !instructions.is_empty() => AnyFile::Processed(original.process(
            fal,
            processing::CONTEXT_IMAGE_CROP_SCALE_MASK,
            &instructions,
        )?),
        (Some(original), _) => AnyFile::File(original),
        (None, Resource::Processed(processed)) => AnyFile::Processed(processed),
        (None, _) => unreachable!("dumped files are files"),
    };

    let storage = file.storage();
    let (headers, path) = storage.stream_file(
        fal,
        &file,
        parameters.contains_key("dl"),
        parameters.get("fn").map(String::as_str),
        None,
    )?;
    let mut response = Response::new(200);
    for (name, value) in headers {
        response.headers.set(&name, vec![value]);
    }
    if !storage.is_public() {
        response = response.with_header("Cache-Control", "no-cache, no-store");
    }
    response.file = Some(fal.environment.real_path(&path));

    Ok(with_policy(&file.name(), response))
}

/// `applyContentSecurityPolicy()`.
fn with_policy(file_name: &str, mut response: Response) -> Response {
    let extension = pathinfo(file_name).extension.unwrap_or_default();
    let content_type = response.headers.line("content-type");
    let policy = if extension == "pdf" || content_type == "application/pdf" {
        "default-src 'self' 'unsafe-inline'; script-src 'none'; object-src 'self'; plugin-types application/pdf;"
    } else if extension == "svg" || content_type == "image/svg+xml" {
        "default-src 'self'; script-src 'none'; style-src 'unsafe-inline'; object-src 'none';"
    } else {
        "default-src 'self'; script-src 'none'; style-src 'none'; object-src 'none';"
    };
    response
        .headers
        .add("content-security-policy", vec![policy.to_string()]);
    response
}
