//! `f:image`, `f:uri.image`, `f:image.srcset`, `f:media` and `f:link.file` with Extbase's
//! `ImageService`, and `ce:link.clickEnlarge` of fluid_styled_content.

use std::rc::Rc;

use typo3_fluid::view_helper::ArgumentDefinitions;
use typo3_fluid::{Exception, Invocation, TagBased, ViewHelper};
use typo3_php::{Array, Key, Value};
use typo3_resource::error::is_a;
use typo3_resource::factory::{self, FileOrFolder};
use typo3_resource::imaging::{Area, CropVariantCollection};
use typo3_resource::{AnyFile, Fal, ProcessedFile, class, processing};

use super::link::tag_based;
use super::{arg, arg_default, arg_required, class, request, services, string};
use crate::Result;
use crate::context::Request;
use crate::resource::{self, FalProvider, ImageResource, Resource, files_of, fluid_error};

type FalResult<T> = std::result::Result<T, typo3_resource::Error>;

fn unexpected(message: String, code: i64) -> typo3_resource::Error {
    typo3_resource::Error::exception(class::UNEXPECTED_VALUE, code, message)
}

/// `get_debug_type()` of an argument value.
fn debug_type(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(_) => "bool".into(),
        Value::Int(_) => "int".into(),
        Value::Float(_) => "float".into(),
        Value::String(_) => "string".into(),
        Value::Array(_) => "array".into(),
        Value::Object(object) => object.class_name().to_string(),
    }
}

/// `ImageService::getImage()`.
pub(crate) fn get_image(
    fal: &Fal,
    src: &str,
    image: &Value,
    treat_id_as_reference: bool,
) -> FalResult<Resource> {
    if let Some((resource, _)) = resource::of_value(image)
        && matches!(resource, Resource::File(_) | Resource::Reference(_))
    {
        return Ok(resource);
    }
    if let Value::Object(object) = image
        && object.has_method("getOriginalResource")
    {
        let resource = object
            .call_method("getOriginalResource", Vec::new())
            .map_err(|error| typo3_resource::Error::exception(&error.class, 0, error.message))?;
        if let Some((resource, _)) = resource::of_value(&resource) {
            return Ok(resource);
        }
        return Err(typo3_resource::Error::unsupported(
            "an Extbase file model without file in ImageService::getImage()",
        ));
    }
    if !image.is_null() {
        return Err(unexpected(
            format!(
                "Supplied file must be File or FileReference, {} given.",
                debug_type(image)
            ),
            1625585157,
        ));
    }
    match image_from_source_string(fal, src, treat_id_as_reference)? {
        Some(AnyFile::File(file)) => Ok(Resource::File(file)),
        Some(AnyFile::Processed(_)) => Err(unexpected(
            format!(
                "Resolved file object type {} for {src} must be File or FileReference.",
                resource::PROCESSED_FILE_CLASS
            ),
            1382687163,
        )),
        None => Err(unexpected(
            format!("Supplied {src} could not be resolved to a File or FileReference."),
            1625585158,
        )),
    }
}

/// `ImageService::getImage()` when the source string resolves to a file reference.
pub(crate) fn get_image_resource(
    fal: &Fal,
    src: &str,
    image: &Value,
    treat_id_as_reference: bool,
) -> FalResult<Resource> {
    if image.is_null()
        && treat_id_as_reference
        && typo3_resource::values::can_be_interpreted_as_integer(&Value::from(src))
    {
        let uid = typo3_resource::values::int(&Value::from(src));
        return factory::get_file_reference_object(fal, uid, None, false).map(Resource::Reference);
    }
    get_image(fal, src, image, treat_id_as_reference)
}

/// `ImageService::getImageFromSourceString()`; references are handled by the caller.
fn image_from_source_string(
    fal: &Fal,
    src: &str,
    treat_id_as_reference: bool,
) -> FalResult<Option<AnyFile>> {
    let src = if fal.is_backend_request() {
        src.strip_prefix("../").unwrap_or(src)
    } else {
        src
    };
    if typo3_resource::values::can_be_interpreted_as_integer(&Value::from(src)) {
        let uid = typo3_resource::values::int(&Value::from(src));
        if treat_id_as_reference {
            return Err(typo3_resource::Error::unsupported(
                "file references as source string",
            ));
        }
        return factory::get_file_object(fal, uid, None).map(|file| Some(AnyFile::File(file)));
    }
    if src.starts_with("t3://file") {
        return t3_file_link(fal, src);
    }
    Ok(match factory::retrieve_file_or_folder_object(fal, src)? {
        Some(FileOrFolder::File(file)) => Some(file),
        _ => None,
    })
}

/// `LinkService::resolveByStringRepresentation()` of a `t3://file` link (`FileLinkHandler`).
fn t3_file_link(fal: &Fal, link: &str) -> FalResult<Option<AnyFile>> {
    let Some(parts) = typo3_php::url::parse_url(link.as_bytes()) else {
        return Err(typo3_resource::Error::unsupported(format!(
            "the link \"{link}\""
        )));
    };
    if parts.host.as_deref() != Some(b"file".as_slice()) {
        return Err(typo3_resource::Error::unsupported(format!(
            "the link \"{link}\""
        )));
    }
    let query = typo3_php::url::parse_str(parts.query.as_deref().unwrap_or_default());
    let file = if let Some(uid) = query.get(&Key::from("uid")) {
        factory::get_file_object(fal, typo3_resource::values::int(uid), None).map(AnyFile::File)
    } else if let Some(identifier) = query
        .get(&Key::from("identifier"))
        .filter(|value| !value.is_null())
    {
        match factory::get_file_object_from_combined_identifier(
            fal,
            &typo3_resource::values::string(identifier),
        )? {
            Some(file) => Ok(file),
            None => return Ok(None),
        }
    } else {
        return Ok(None);
    };
    match file {
        Ok(file) => Ok(Some(file)),
        Err(error) if error.is(class::FILE_DOES_NOT_EXIST) => Ok(None),
        Err(error) => Err(error),
    }
}

/// `ImageService::applyProcessingInstructions()`.
pub(crate) fn apply_processing_instructions(
    this: &Invocation,
    fal: &Fal,
    image: &Resource,
    instructions: &Array,
) -> Result<Rc<ProcessedFile>> {
    let file = match image {
        Resource::File(file) => file.clone(),
        Resource::Reference(reference) => reference.original_file(),
        Resource::Processed(processed) => processed.original_file(),
        Resource::Folder(_) => {
            return Err(crate::unsupported("processing a folder"));
        }
    };
    let processed = file
        .process(fal, processing::CONTEXT_IMAGE_CROP_SCALE_MASK, instructions)
        .map_err(fluid_error)?;
    let image_resource =
        ImageResource::from_processed_file(fal, &processed).map_err(fluid_error)?;
    if let Some(url) = &image_resource.public_url {
        services(this)?
            .page_renderer
            .borrow_mut()
            .asset_collector
            .add_media(
                url,
                &image_resource
                    .legacy_information(fal)
                    .map_err(fluid_error)?,
            );
    }
    Ok(processed)
}

/// `ImageService::getImageUri()`.
pub(crate) fn image_uri(
    fal: &Fal,
    processed: &Rc<ProcessedFile>,
    absolute: bool,
    request: Option<&Request>,
) -> Result<String> {
    let url = processed.public_url(fal).map_err(fluid_error)?;
    match url {
        Some(url) if absolute => Ok(location_header_url(&url, request)),
        url => Ok(url.unwrap_or_default()),
    }
}

/// `GeneralUtility::locationHeaderUrl()`.
pub fn location_header_url(path: &str, request: Option<&Request>) -> String {
    if path.starts_with("//") {
        return path.to_string();
    }
    let params = request.map(|request| &request.normalized_params);
    let site_url = params.map(|p| p.site_url.as_str()).unwrap_or_default();
    let site_path = params.map(|p| p.site_path.as_str()).unwrap_or_default();
    if path.starts_with('/') {
        let host = site_url
            .strip_suffix(site_path)
            .unwrap_or(site_url)
            .to_string();
        return format!("{host}{path}");
    }
    let has_scheme = typo3_php::url::parse_url(path.as_bytes())
        .and_then(|parts| parts.scheme)
        .is_some_and(|scheme| !scheme.is_empty());
    if has_scheme {
        return path.to_string();
    }
    format!("{site_url}{path}")
}

/// `GeneralUtility::inList($GLOBALS['TYPO3_CONF_VARS']['GFX']['imagefile_ext'], $extension)`.
fn valid_image_extension(fal: &Fal, extension: &str) -> bool {
    !extension.contains(',')
        && fal
            .configuration
            .graphics
            .imagefile_ext
            .split(',')
            .any(|item| item == extension)
}

fn invalid_extension_message(extension: &str) -> String {
    format!(
        "The extension {extension} is not specified in $GLOBALS['TYPO3_CONF_VARS']['GFX']['imagefile_ext'] as a valid image file extension and can not be processed."
    )
}

/// The crop string of the `crop` argument or the file's `crop` property.
fn crop_string(fal: &Fal, image: &Resource, crop: Value) -> Result<String> {
    let mut crop = crop;
    if crop.is_null()
        && image.has_property(fal, "crop").map_err(fluid_error)?
        && image.property(fal, "crop").map_err(fluid_error)?.to_bool()
    {
        crop = image.property(fal, "crop").map_err(fluid_error)?;
    }
    if let Value::Array(_) = crop {
        let json = typo3_php::format::json_encode(&crop, 0).unwrap_or_default();
        return Ok(String::from_utf8_lossy(&json).into_owned());
    }
    string(&crop)
}

/// `makeAbsoluteBasedOnFile()` of a resource.
fn absolute_area(fal: &Fal, area: &Area, file: &Resource) -> FalResult<Area> {
    area.make_absolute(
        &file.property(fal, "width")?,
        &file.property(fal, "height")?,
    )
}

/// The processing instructions of `f:image` and `f:uri.image`.
fn processing_instructions(
    this: &Invocation,
    fal: &Fal,
    image: &Resource,
    collection: &CropVariantCollection,
    crop_variant: &str,
) -> Result<Array> {
    let crop_area = collection.crop_area(crop_variant);
    let mut instructions = Array::new();
    for name in [
        "width",
        "height",
        "minWidth",
        "minHeight",
        "maxWidth",
        "maxHeight",
    ] {
        instructions.insert(name, this.argument(name));
    }
    instructions.insert(
        "crop",
        if crop_area.is_empty() {
            Value::Null
        } else {
            absolute_area(fal, &crop_area, image)
                .map_err(fluid_error)?
                .to_value()
        },
    );
    let extension = this.argument("fileExtension");
    if extension.to_bool() {
        instructions.insert("fileExtension", extension);
    }
    Ok(instructions)
}

/// `currentContentObject->currentRecord` in exception messages.
fn exception_message(provider: &dyn FalProvider, what: &str, detail: &str) -> String {
    match provider.current_record() {
        Some(record) => format!("Unable to render {what} in \"{record}\": {detail}"),
        None => format!("Unable to render {what}: {detail}"),
    }
}

/// The `catch` blocks of the image ViewHelpers: missing resources, unexpected values and
/// invalid arguments become ViewHelper exceptions with the codes in this order.
fn catch_image_error(
    provider: &dyn FalProvider,
    what: &str,
    error: Exception,
    codes: [i64; 3],
) -> Exception {
    let class = error.class.to_string();
    let code = if is_a(&class, class::RESOURCE_DOES_NOT_EXIST) {
        codes[0]
    } else if is_a(&class, class::UNEXPECTED_VALUE) {
        codes[1]
    } else if is_a(&class, class::INVALID_ARGUMENT) {
        codes[2]
    } else {
        return error;
    };
    Exception::view_helper(exception_message(provider, what, &error.message), code)
}

fn register_image_arguments(arguments: &mut ArgumentDefinitions, uri: bool) -> Result<()> {
    arg_default(
        arguments,
        "src",
        "string",
        if uri {
            "src"
        } else {
            "a path to a file, a combined FAL identifier or an uid (int). If $treatIdAsReference is set, the integer is considered the uid of the sys_file_reference record. If you already got a FAL object, consider using the $image parameter instead"
        },
        "",
    )?;
    arg_default(
        arguments,
        "treatIdAsReference",
        "bool",
        "given src argument is a sys_file_reference record",
        false,
    )?;
    arg(
        arguments,
        "image",
        "object",
        if uri {
            "image"
        } else {
            "a FAL object (\\TYPO3\\CMS\\Core\\Resource\\File or \\TYPO3\\CMS\\Core\\Resource\\FileReference)"
        },
    )?;
    arg(
        arguments,
        "crop",
        "string|bool|array",
        "overrule cropping of image (setting to FALSE disables the cropping set in FileReference)",
    )?;
    arg_default(
        arguments,
        "cropVariant",
        "string",
        "select a cropping variant, in case multiple croppings have been specified or stored in FileReference",
        "default",
    )?;
    arg(
        arguments,
        "fileExtension",
        "string",
        "Custom file extension to use",
    )?;
    arg(arguments, "width", "string", "width of the image")?;
    arg(arguments, "height", "string", "height of the image")?;
    arg(arguments, "minWidth", "int", "minimum width of the image")?;
    arg(arguments, "minHeight", "int", "minimum height of the image")?;
    arg(arguments, "maxWidth", "int", "maximum width of the image")?;
    arg(arguments, "maxHeight", "int", "maximum height of the image")?;
    arg_default(arguments, "absolute", "bool", "Force absolute URL", false)?;
    arg_default(
        arguments,
        "base64",
        "bool",
        "Adds the image data base64-encoded inline to the image‘s \"src\" attribute. Useful for FluidEmail templates.",
        false,
    )
}

/// `data:<mime>;base64,<contents>` of a processed image.
fn data_uri(fal: &Fal, processed: &Rc<ProcessedFile>) -> Result<String> {
    let mime_type = processed.mime_type(fal).map_err(fluid_error)?;
    let contents = Resource::Processed(processed.clone())
        .contents(fal)
        .map_err(fluid_error)?;
    Ok(format!(
        "data:{mime_type};base64,{}",
        String::from_utf8_lossy(&typo3_php::base64::base64_encode(&contents))
    ))
}

/// The `src`/`image` check and the file extension check of the image ViewHelpers.
fn check_image_arguments(
    this: &Invocation,
    fal: &Fal,
    provider: &dyn FalProvider,
    what: &str,
    codes: [i64; 2],
) -> Result<String> {
    let src = string(&this.argument("src"))?;
    let image = this.argument("image");
    if (src.is_empty() && image.is_null()) || (!src.is_empty() && !image.is_null()) {
        return Err(Exception::invalid_argument_value(
            exception_message(
                provider,
                what,
                "You must either specify a string src or a File object.",
            ),
            codes[0],
        ));
    }
    let extension = string(&this.argument("fileExtension"))?;
    if !extension.is_empty() && !valid_image_extension(fal, &extension) {
        return Err(Exception::invalid_argument_value(
            exception_message(provider, what, &invalid_extension_message(&extension)),
            codes[1],
        ));
    }
    Ok(src)
}

/// `ImageViewHelper::isUnavailable()`.
fn is_unavailable(fal: &Fal, image: &Resource) -> Result<bool> {
    let Some(file) = image.original_file() else {
        return Ok(false);
    };
    Ok(file.is_missing(fal).map_err(fluid_error)?
        || file.is_deleted()
        || !file.storage().is_online(fal))
}

/// `f:image`.
pub struct Image {
    tag: TagBased,
}

impl Default for Image {
    fn default() -> Self {
        Self {
            tag: TagBased::new("img"),
        }
    }
}

impl ViewHelper for Image {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\ImageViewHelper");
    tag_based!();

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        TagBased::register_arguments(arguments)?;
        register_image_arguments(arguments, false)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let provider = files_of(&this.rendering_context())?;
        let fal = provider.fal();
        let src = check_image_arguments(
            this,
            &fal,
            &*provider,
            "image tag",
            [1382284106, 1618989190],
        )?;
        self.render_image(this, &fal, &src).map_err(|error| {
            catch_image_error(
                &*provider,
                "image tag",
                error,
                [1509741911, 1509741912, 1509741914],
            )
        })
    }
}

impl Image {
    fn render_image(&self, this: &Invocation, fal: &Fal, src: &str) -> Result<Value> {
        let image = get_image_resource(
            fal,
            src,
            &this.argument("image"),
            this.argument("treatIdAsReference").to_bool(),
        )
        .map_err(fluid_error)?;
        if is_unavailable(fal, &image)? {
            return Ok(Value::from(""));
        }
        let crop = crop_string(fal, &image, this.argument("crop"))?;
        let collection = CropVariantCollection::create(&crop, &Array::new());
        let crop_variant = match string(&this.argument("cropVariant"))? {
            variant if !crate::php::php_empty(&variant) => variant,
            _ => "default".to_string(),
        };
        let instructions = processing_instructions(this, fal, &image, &collection, &crop_variant)?;
        let processed = apply_processing_instructions(this, fal, &image, &instructions)?;
        let request = request(this);
        let image_src = if this.argument("base64").to_bool() {
            data_uri(fal, &processed)?
        } else {
            let uri = image_uri(
                fal,
                &processed,
                this.argument("absolute").to_bool(),
                request.as_deref(),
            )?;
            if uri.is_empty() {
                return Ok(Value::from(""));
            }
            uri
        };
        let additional = self.tag.additional_arguments();
        let mut tag = self.tag.tag();
        if !tag.has_attribute("data-focus-area") {
            let focus_area = collection.focus_area(&crop_variant);
            if !focus_area.is_empty() {
                let absolute =
                    absolute_area(fal, &focus_area, &Resource::Processed(processed.clone()))
                        .map_err(fluid_error)?;
                tag.add_attribute(
                    "data-focus-area",
                    &Value::from(absolute.to_php_string()),
                    true,
                )?;
            }
        }
        tag.add_attribute("src", &Value::from(image_src), true)?;
        tag.add_attribute(
            "width",
            &processed.property(fal, "width").map_err(fluid_error)?,
            true,
        )?;
        tag.add_attribute(
            "height",
            &processed.property(fal, "height").map_err(fluid_error)?,
            true,
        )?;
        let alt = additional.get(&Key::from("alt"));
        match alt {
            Some(alt) if !alt.is_null() && crate::php::value_to_string(alt)?.is_empty() => {
                tag.add_attribute("alt", &Value::from(""), true)?;
            }
            Some(alt) if !alt.is_null() => {}
            _ => {
                let alternative = image.property(fal, "alternative").map_err(fluid_error)?;
                tag.add_attribute(
                    "alt",
                    &if alternative.is_null() {
                        Value::from("")
                    } else {
                        alternative
                    },
                    true,
                )?;
            }
        }
        if additional
            .get(&Key::from("title"))
            .is_none_or(Value::is_null)
        {
            let title = if image.has_property(fal, "title").map_err(fluid_error)? {
                string(&image.property(fal, "title").map_err(fluid_error)?)?
            } else {
                String::new()
            };
            let title = crate::php::php_trim(&title).to_string();
            if !title.is_empty() {
                tag.add_attribute("title", &Value::from(title), true)?;
            }
        }
        Ok(Value::String(tag.render()))
    }
}

/// `f:uri.image`.
#[derive(Default)]
pub struct UriImage;

impl ViewHelper for UriImage {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Uri\\ImageViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        register_image_arguments(arguments, true)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let provider = files_of(&this.rendering_context())?;
        let fal = provider.fal();
        let src = check_image_arguments(
            this,
            &fal,
            &*provider,
            "image URI",
            [1460976233, 1618992262],
        )?;
        uri_image(this, &fal, &src).map_err(|error| {
            catch_image_error(
                &*provider,
                "image URI",
                error,
                [1509741907, 1509741908, 1509741910],
            )
        })
    }
}

fn uri_image(this: &Invocation, fal: &Fal, src: &str) -> Result<Value> {
    let image = get_image_resource(
        fal,
        src,
        &this.argument("image"),
        this.argument("treatIdAsReference").to_bool(),
    )
    .map_err(fluid_error)?;
    let crop = crop_string(fal, &image, this.argument("crop"))?;
    let collection = CropVariantCollection::create(&crop, &Array::new());
    let crop_variant = match string(&this.argument("cropVariant"))? {
        variant if !crate::php::php_empty(&variant) => variant,
        _ => "default".to_string(),
    };
    let instructions = processing_instructions(this, fal, &image, &collection, &crop_variant)?;
    let processed = apply_processing_instructions(this, fal, &image, &instructions)?;
    if this.argument("base64").to_bool() {
        return Ok(Value::from(data_uri(fal, &processed)?));
    }
    let request = request(this);
    Ok(Value::from(image_uri(
        fal,
        &processed,
        this.argument("absolute").to_bool(),
        request.as_deref(),
    )?))
}

/// `f:image.srcset`: a `SrcsetAttribute` object.
#[derive(Default)]
pub struct Srcset;

impl ViewHelper for Srcset {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Image\\SrcsetViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg(
            arguments,
            "image",
            "TYPO3\\CMS\\Core\\Resource\\FileInterface|TYPO3\\CMS\\Extbase\\Domain\\Model\\File|TYPO3\\CMS\\Extbase\\Domain\\Model\\FileReference",
            "A FAL object (\\TYPO3\\CMS\\Core\\Resource\\File or \\TYPO3\\CMS\\Core\\Resource\\FileReference); if not specified, ViewHelper children will be used as a fallback.",
        )?;
        arg_required(
            arguments,
            "srcset",
            "string",
            "Comma-separated list of width descriptors (e. g. 200w) or pixel density descriptors (e. g. 2x).",
        )?;
        arg(
            arguments,
            "referenceWidth",
            "int",
            "Image width that will be used as base (1x) when calculating srcset with pixel density descriptors (e. g. 2x). This is irrelevant for width descriptors.",
        )?;
        arg(
            arguments,
            "crop",
            "string|bool|array",
            "Overrule cropping of image (setting to FALSE disables the cropping set in FileReference)",
        )?;
        arg_default(
            arguments,
            "cropVariant",
            "string",
            "Select a cropping variant, in case multiple croppings have been specified or stored in FileReference",
            "default",
        )?;
        arg(
            arguments,
            "fileExtension",
            "string",
            "Use the specified target file extension for generated images; files will be converted if necessary",
        )?;
        arg_default(
            arguments,
            "absolute",
            "bool",
            "Force absolute URL for generated images",
            false,
        )
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let provider = files_of(&this.rendering_context())?;
        let fal = provider.fal();
        let mut image = this.argument("image");
        if image.is_null() {
            image = this.render_children()?;
        }
        let image = match resource::of_value(&image) {
            Some((resource, _)) if resource.is_file_interface() => resource,
            _ => {
                return Err(Exception::invalid_argument_value(
                    "A valid file object must be specified.",
                    1697797783,
                ));
            }
        };
        let extension = this.argument("fileExtension");
        let extension = if extension.is_null() {
            None
        } else {
            let extension = string(&extension)?;
            if !valid_image_extension(&fal, &extension) {
                return Err(Exception::invalid_argument_value(
                    invalid_extension_message(&extension),
                    1697797923,
                ));
            }
            Some(extension)
        };
        let crop = crop_string(&fal, &image, this.argument("crop"))?;
        let crop_variant = string(&this.argument("cropVariant"))?;
        let crop_area =
            CropVariantCollection::create(&crop, &Array::new()).crop_area(&crop_variant);
        let crop_area = if crop_area.is_empty() {
            Value::Null
        } else {
            absolute_area(&fal, &crop_area, &image)
                .map_err(fluid_error)?
                .to_value()
        };
        let descriptors = crate::php::trim_explode(",", &string(&this.argument("srcset"))?, true);
        let reference_width = this.argument("referenceWidth");
        let mut candidates =
            srcset_candidates(&descriptors, &reference_width).map_err(|message| {
                Exception::invalid_argument_value(
                    format!("Invalid srcset configuration provided: {message}"),
                    1774530722,
                )
            })?;
        let request = request(this);
        for candidate in &mut candidates {
            let mut instructions = Array::new();
            instructions.insert("width", candidate.calculated_width()?);
            instructions.insert("crop", crop_area.clone());
            if let Some(extension) = &extension {
                instructions.insert("fileExtension", extension.as_str());
            }
            let processed = apply_processing_instructions(this, &fal, &image, &instructions)?;
            let width = processed.property(&fal, "width").map_err(fluid_error)?;
            if let Descriptor::Width(declared) = &mut candidate.descriptor
                && !typo3_php::compare::identical(&width, &Value::Int(*declared))
            {
                *declared = crate::php::to_int(&width);
            }
            candidate.uri = Some(image_uri(
                &fal,
                &processed,
                this.argument("absolute").to_bool(),
                request.as_deref(),
            )?);
        }
        Ok(Value::object(SrcsetAttribute { candidates }))
    }
}

#[derive(Debug, Clone)]
enum Descriptor {
    Width(i64),
    Density {
        density: f64,
        reference_width: Option<i64>,
    },
}

/// `SrcsetCandidate` with its URI.
#[derive(Debug, Clone)]
struct Candidate {
    descriptor: Descriptor,
    uri: Option<String>,
}

impl Candidate {
    /// `SrcsetCandidate::createFromDescriptor()`.
    fn from_descriptor(
        descriptor: &str,
        reference_width: Option<i64>,
    ) -> std::result::Result<Candidate, String> {
        let bytes = descriptor.as_bytes();
        let (value, mode) = match bytes.split_last() {
            Some((mode, value)) => (value, *mode),
            None => (bytes, 0),
        };
        if let Some(number) = typo3_php::php::is_numeric(value) {
            let number = match number {
                typo3_php::php::Number::Int(i) => Value::Int(i),
                typo3_php::php::Number::Float(f) => Value::Float(f),
            };
            if mode == b'x' {
                return Ok(Candidate {
                    descriptor: Descriptor::Density {
                        density: crate::php::to_float(&Value::String(value.to_vec())),
                        reference_width,
                    },
                    uri: None,
                });
            }
            if mode == b'w' {
                let _ = number;
                return Ok(Candidate {
                    descriptor: Descriptor::Width(crate::php::to_int(&Value::String(
                        value.to_vec(),
                    ))),
                    uri: None,
                });
            }
        }
        Err(format!(
            "Invalid srcset descriptor provided, must be a numeric value that ends with \"w\" or \"x\": {descriptor}"
        ))
    }

    /// `getCalculatedWidth()`.
    fn calculated_width(&self) -> Result<i64> {
        match self.descriptor {
            Descriptor::Width(width) => Ok(width),
            Descriptor::Density {
                density,
                reference_width: Some(reference_width),
            } => Ok(typo3_php::php::float_to_int(
                density * reference_width as f64,
            )),
            Descriptor::Density { .. } => Err(Exception::new(
                class::INVALID_ARGUMENT,
                format!(
                    "Reference width needs to be specified if pixel density descriptors (e. g. 2x) are used in srcset: {}",
                    self.descriptor()
                ),
                1697743145,
            )),
        }
    }

    /// `getDescriptor()`.
    fn descriptor(&self) -> String {
        match self.descriptor {
            Descriptor::Width(width) => format!("{width}w"),
            Descriptor::Density { density, .. } => {
                format!("{}x", typo3_php::php::float_to_string(density))
            }
        }
    }

    /// `generateSrcset()` with the sanitized URI.
    fn generate_srcset(&self) -> String {
        let uri = self
            .uri
            .as_deref()
            .unwrap_or_default()
            .replace(' ', "%20")
            .replace(',', "%2C");
        format!("{uri} {}", self.descriptor())
    }

    fn is_density(&self) -> bool {
        matches!(self.descriptor, Descriptor::Density { .. })
    }
}

/// `SrcsetAttribute::createFromDescriptors()`; the message of the exception otherwise.
fn srcset_candidates(
    descriptors: &[String],
    reference_width: &Value,
) -> std::result::Result<Vec<Candidate>, String> {
    let reference_width = match reference_width {
        Value::Null => None,
        other => Some(crate::php::to_int(other)),
    };
    let mut candidates: Vec<Candidate> = Vec::new();
    for descriptor in descriptors {
        let candidate = Candidate::from_descriptor(descriptor, reference_width)?;
        if let Some(first) = candidates.first()
            && first.is_density() != candidate.is_density()
        {
            return Err(format!(
                "Invalid mix of w and x descriptors in srcset: {}, ..., {}",
                first.generate_srcset(),
                candidate.generate_srcset()
            ));
        }
        candidates.push(candidate);
    }
    Ok(candidates)
}

/// `SrcsetAttribute`: the candidates, rendered by `__toString()`.
#[derive(Debug)]
struct SrcsetAttribute {
    candidates: Vec<Candidate>,
}

impl typo3_php::Object for SrcsetAttribute {
    fn class_name(&self) -> &str {
        "TYPO3\\CMS\\Core\\Html\\Srcset\\SrcsetAttribute"
    }

    fn to_php_string(&self) -> Option<Vec<u8>> {
        let mut unique: indexmap::IndexMap<String, String> = indexmap::IndexMap::new();
        for candidate in &self.candidates {
            unique.insert(candidate.descriptor(), candidate.generate_srcset());
        }
        Some(
            unique
                .into_values()
                .collect::<Vec<_>>()
                .join(", ")
                .into_bytes(),
        )
    }
}

/// `f:media`.
pub struct Media {
    tag: TagBased,
}

impl Default for Media {
    fn default() -> Self {
        Self {
            tag: TagBased::new("img"),
        }
    }
}

impl ViewHelper for Media {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\MediaViewHelper");
    tag_based!();

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        TagBased::register_arguments(arguments)?;
        arg_required(arguments, "file", "object", "File")?;
        arg_default(
            arguments,
            "additionalConfig",
            "array",
            "This array can hold additional configuration that is passed though to the Renderer object",
            Value::Array(Array::new()),
        )?;
        arg(
            arguments,
            "width",
            "string",
            "This can be a numeric value representing the fixed width of in pixels. But you can also perform simple calculations by adding \"m\" or \"c\" to the value. See imgResource.width for possible options.",
        )?;
        arg(
            arguments,
            "height",
            "string",
            "This can be a numeric value representing the fixed height in pixels. But you can also perform simple calculations by adding \"m\" or \"c\" to the value. See imgResource.width for possible options.",
        )?;
        arg_default(
            arguments,
            "cropVariant",
            "string",
            "select a cropping variant, in case multiple croppings have been specified or stored in FileReference",
            "default",
        )?;
        arg(
            arguments,
            "fileExtension",
            "string",
            "Custom file extension to use for images",
        )?;
        arg(
            arguments,
            "loading",
            "string",
            "Native lazy-loading for images property. Can be \"lazy\", \"eager\" or \"auto\". Used on image files only.",
        )?;
        arg(
            arguments,
            "decoding",
            "string",
            "Provides an image decoding hint to the browser. Can be \"sync\", \"async\" or \"auto\"",
        )
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let mut file_argument = this.argument("file");
        let additional_config = match this.argument("additionalConfig") {
            Value::Array(config) => config,
            Value::Null => Array::new(),
            other => typo3_php::operators::to_array(&other),
        };
        let width = match this.argument("width") {
            Value::Null => Value::Int(0),
            width => width,
        };
        let height = match this.argument("height") {
            Value::Null => Value::Int(0),
            height => height,
        };
        if let Value::Object(object) = &file_argument
            && object.has_method("getOriginalResource")
        {
            file_argument = object.call_method("getOriginalResource", Vec::new())?;
        }
        let (file, provider) = match resource::of_value(&file_argument) {
            Some((resource, provider)) if resource.is_file_interface() => (resource, provider),
            _ => {
                let class = match &file_argument {
                    Value::Object(object) => object.class_name().to_string(),
                    _ => {
                        return Err(Exception::new(
                            "TypeError",
                            format!(
                                "get_class(): Argument #1 ($object) must be of type object, {} given",
                                debug_type(&file_argument)
                            ),
                            0,
                        ));
                    }
                };
                return Err(Exception::invalid_argument_value(
                    format!("Supplied file object type {class} must be FileInterface."),
                    1454252193,
                ));
            }
        };
        let fal = provider.fal();
        let extension = this.argument("fileExtension");
        let extension = if extension.is_null() {
            String::new()
        } else {
            string(&extension)?
        };
        if !extension.is_empty() && !valid_image_extension(&fal, &extension) {
            return Err(Exception::invalid_argument_value(
                invalid_extension_message(&extension),
                1619030957,
            ));
        }
        let request = request(this);
        let renderer = crate::rendering::renderer(&fal, &file).map_err(fluid_error)?;
        let Some(renderer) = renderer else {
            return self.render_image(this, &fal, &file, &width, &height, &extension);
        };
        let mut arguments = Array::new();
        let all =
            typo3_php::array::array_merge(&[&this.arguments(), &self.tag.additional_arguments()]);
        for (name, value) in all.iter() {
            if php_value_empty(value) || matches!(value, Value::String(s) if s == b"null") {
                continue;
            }
            arguments.insert(name.clone(), value.clone());
        }
        let options = typo3_php::array::array_merge_recursive(&arguments, &additional_config);
        let html = renderer
            .render(&fal, &file, &width, &height, options, request.as_deref())
            .map_err(fluid_error)?;
        Ok(Value::String(html.into_bytes()))
    }
}

/// `empty($value)`.
pub(crate) fn php_value_empty(value: &Value) -> bool {
    match value {
        Value::Object(_) => false,
        other => !other.to_bool(),
    }
}

impl Media {
    fn render_image(
        &self,
        this: &Invocation,
        fal: &Fal,
        image: &Resource,
        width: &Value,
        height: &Value,
        extension: &str,
    ) -> Result<Value> {
        let crop_variant = match string(&this.argument("cropVariant"))? {
            variant if !crate::php::php_empty(&variant) => variant,
            _ => "default".to_string(),
        };
        let crop = match image {
            Resource::Reference(reference) => {
                string(&reference.property(fal, "crop").map_err(fluid_error)?)?
            }
            _ => String::new(),
        };
        let collection = CropVariantCollection::create(&crop, &Array::new());
        let crop_area = collection.crop_area(&crop_variant);
        let mut instructions = Array::new();
        instructions.insert("width", width.clone());
        instructions.insert("height", height.clone());
        instructions.insert(
            "crop",
            if crop_area.is_empty() {
                Value::Null
            } else {
                absolute_area(fal, &crop_area, image)
                    .map_err(fluid_error)?
                    .to_value()
            },
        );
        if !crate::php::php_empty(extension) {
            instructions.insert("fileExtension", extension);
        }
        let processed = apply_processing_instructions(this, fal, image, &instructions)?;
        let request = request(this);
        let uri = image_uri(fal, &processed, false, request.as_deref())?;
        let additional = self.tag.additional_arguments();
        let mut tag = self.tag.tag();
        if !tag.has_attribute("data-focus-area") {
            let focus_area = collection.focus_area(&crop_variant);
            if !focus_area.is_empty() {
                let absolute =
                    absolute_area(fal, &focus_area, &Resource::Processed(processed.clone()))
                        .map_err(fluid_error)?;
                tag.add_attribute(
                    "data-focus-area",
                    &Value::from(absolute.to_php_string()),
                    true,
                )?;
            }
        }
        tag.add_attribute("src", &Value::from(uri), true)?;
        tag.add_attribute(
            "width",
            &processed.property(fal, "width").map_err(fluid_error)?,
            true,
        )?;
        tag.add_attribute(
            "height",
            &processed.property(fal, "height").map_err(fluid_error)?,
            true,
        )?;
        for (name, allowed) in [
            ("loading", ["lazy", "eager", "auto"]),
            ("decoding", ["sync", "async", "auto"]),
        ] {
            if let Value::String(value) = this.argument(name)
                && allowed
                    .iter()
                    .any(|allowed| allowed.as_bytes() == value.as_slice())
            {
                tag.add_attribute(name, &Value::String(value), true)?;
            }
        }
        let alt = image.property(fal, "alternative").map_err(fluid_error)?;
        let title = image.property(fal, "title").map_err(fluid_error)?;
        if additional
            .get(&Key::from("alt"))
            .is_none_or(php_value_empty)
        {
            tag.add_attribute(
                "alt",
                &if alt.is_null() { Value::from("") } else { alt },
                true,
            )?;
        }
        if additional
            .get(&Key::from("title"))
            .is_none_or(php_value_empty)
            && !php_value_empty(&title)
        {
            tag.add_attribute("title", &title, true)?;
        }
        Ok(Value::String(tag.render()))
    }
}

/// `f:link.file`.
pub struct LinkFile {
    tag: TagBased,
}

impl Default for LinkFile {
    fn default() -> Self {
        Self {
            tag: TagBased::new("a"),
        }
    }
}

impl ViewHelper for LinkFile {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Link\\FileViewHelper");
    tag_based!();

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        TagBased::register_arguments(arguments)?;
        arg_required(
            arguments,
            "file",
            resource::FILE_INTERFACE,
            "Specifies the file to create a link to",
        )?;
        arg(
            arguments,
            "download",
            "bool",
            "Specifies if file should be downloaded instead of displayed",
        )?;
        arg(
            arguments,
            "filename",
            "string",
            "Specifies an alternative filename. If filename contains a file extension, this must be the same as from 'file'.",
        )
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let Some((file, provider)) = resource::of_value(&this.argument("file"))
            .filter(|(resource, _)| resource.is_file_interface())
        else {
            return Err(Exception::invalid_argument_value(
                format!(
                    "Argument 'file' must be an instance of {}",
                    resource::FILE_INTERFACE
                ),
                1621511632,
            ));
        };
        let fal = provider.fal();
        let Some(public_url) = file.public_url(&fal).map_err(fluid_error)? else {
            return Ok(Value::from(""));
        };
        let download = this.argument("download").to_bool();
        let filename = self.alternative_filename(this, &file)?;
        let dump = public_url.contains("dumpFile");
        let public_url = if dump {
            file_dump_url(&fal, &file, download, &filename)?
        } else {
            public_url
        };
        let mut tag = self.tag.tag();
        if download && !dump {
            tag.add_attribute("download", &Value::from(filename), true)?;
        }
        tag.add_attribute("href", &Value::from(public_url), true)?;
        drop(tag);
        let children = this.render_children()?;
        let mut tag = self.tag.tag();
        let content = if children.to_bool() {
            crate::php::value_to_bytes(&children)?
        } else {
            crate::php::hsc_bytes(file.name().as_bytes())
        };
        tag.set_content(Some(content));
        tag.force_closing_tag(true);
        Ok(Value::String(tag.render()))
    }
}

/// `createFileDumpUrl()`.
fn file_dump_url(fal: &Fal, file: &Resource, download: bool, filename: &str) -> Result<String> {
    let Some(request) = &fal.request else {
        return Err(crate::unsupported("file dump URLs without request"));
    };
    let kind = match file {
        Resource::File(_) => "f",
        Resource::Reference(_) => "r",
        _ => "p",
    };
    let mut parameters = Array::new();
    parameters.insert("eID", "dumpFile");
    parameters.insert("t", kind);
    parameters.insert(kind, file.uid());
    if download {
        parameters.insert("dl", 1);
    }
    if !filename.is_empty() {
        parameters.insert("fn", filename);
    }
    let values: Vec<String> = parameters.values().map(string).collect::<Result<_>>()?;
    let token = typo3_resource::hash::hmac_sha3_256(
        &format!(
            "{}resourceStorageDumpFile",
            fal.configuration.encryption_key
        ),
        &values.join("|"),
    );
    parameters.insert("token", token.as_str());
    let query = typo3_php::url::http_build_query(&parameters, true);
    Ok(format!(
        "{}?{}",
        request.entry_script_url,
        String::from_utf8_lossy(&query)
    ))
}

impl LinkFile {
    /// `getAlternativeFilename()`.
    fn alternative_filename(&self, this: &Invocation, file: &Resource) -> Result<String> {
        let filename = match this.argument("filename") {
            Value::Null => String::new(),
            other => string(&other)?,
        };
        let valid = typo3_php::pcre::preg_match(br"/^[0-9a-z._\-]+$/i", filename.as_bytes());
        if filename.is_empty() || !matches!(valid, Ok(Some(_))) {
            return Ok(String::new());
        }
        let mut filename = filename;
        if typo3_php::standard::pathinfo(&filename)
            .extension
            .unwrap_or_default()
            .is_empty()
        {
            filename = format!("{}.{}", filename.trim_end_matches('.'), file.extension());
        }
        Ok(
            if typo3_php::standard::pathinfo(&filename)
                .extension
                .unwrap_or_default()
                == file.extension()
            {
                filename
            } else {
                String::new()
            },
        )
    }
}

/// `ce:link.clickEnlarge` of fluid_styled_content.
#[derive(Default)]
pub struct ClickEnlarge;

impl ViewHelper for ClickEnlarge {
    class!("TYPO3\\CMS\\FluidStyledContent\\ViewHelpers\\Link\\ClickEnlargeViewHelper");

    fn escape_output(&self) -> bool {
        false
    }

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg_required(
            arguments,
            "image",
            resource::FILE_INTERFACE,
            "The original image file",
        )?;
        arg_required(
            arguments,
            "configuration",
            "array",
            "TypoScript properties for the \"imageLinkWrap\" function",
        )
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let image = this.argument("image");
        let Some(request) = request(this) else {
            return Err(crate::unsupported("ce:link.clickEnlarge without a request"));
        };
        let context = this.rendering_context();
        let provider = context.variable_provider();
        let data = if provider.exists(b"data") {
            match provider.get(b"data")? {
                Value::Array(data) => Some(data),
                _ => Some(Array::new()),
            }
        } else {
            None
        };
        let configuration = match this.argument("configuration") {
            Value::Array(configuration) => configuration,
            _ => Array::new(),
        };
        let content = crate::php::value_to_string(&this.render_children()?)?;
        let services = services(this)?;
        let Some(renderer) = services.content_object_renderer.clone() else {
            return Err(crate::unsupported(
                "ce:link.clickEnlarge without content rendering",
            ));
        };
        Ok(Value::from(renderer.image_link_wrap(
            &request,
            data.as_ref(),
            &content,
            &image,
            &configuration,
        )?))
    }
}
