//! `f:image` and `f:uri.image` of backend templates (image manipulation element and wizard).
//!
//! The ViewHelpers cannot reach the FAL of the request while Fluid renders, so they record what
//! they would process and render markers; [`ImageRequests::resolve`] then processes the images in
//! the order the templates asked for them and puts the results in place of the markers.

use std::cell::RefCell;
use std::rc::Rc;

use typo3_fluid::view_helper::{ArgumentDefinition, ArgumentDefinitions};
use typo3_fluid::{Invocation, TagBased, ViewHelper, ViewHelperRegistry};
use typo3_php::{Array, Key, Value};
use typo3_resource::imaging::CropVariantCollection;
use typo3_resource::processing::CONTEXT_IMAGE_CROP_SCALE_MASK;

use crate::Error;
use crate::fal::{BackendFal, fal_error};
use crate::php::{htmlspecialchars, to_int, to_string};

const MARKER: &str = "TYPO3RUSTIMAGE";

/// One `f:image` or `f:uri.image` call.
struct ImageRequest {
    /// The uid of the file (`{image.uid}` of the array standing in for the `File`).
    file: i64,
    crop: Value,
    crop_variant: String,
    /// `width`, `height`, `minWidth`, `minHeight`, `maxWidth`, `maxHeight`.
    sizes: [Value; 6],
    uri_only: bool,
    alt_given: Option<String>,
    title_given: bool,
    focus_area_given: bool,
}

/// The image calls of one rendering, in order.
#[derive(Clone, Default)]
pub(crate) struct ImageRequests(Rc<RefCell<Vec<ImageRequest>>>);

impl ImageRequests {
    /// Registers `f:image` and `f:uri.image` recording into this list.
    pub fn register(&self, registry: &ViewHelperRegistry) {
        let requests = self.clone();
        registry.register(Image::CLASS, move || {
            Rc::new(Image {
                tag: TagBased::new("img"),
                requests: requests.clone(),
                additional: RefCell::new(Array::new()),
            }) as Rc<dyn ViewHelper>
        });
        let requests = self.clone();
        registry.register(UriImage::CLASS, move || {
            Rc::new(UriImage {
                requests: requests.clone(),
            }) as Rc<dyn ViewHelper>
        });
    }

    /// Processes the recorded images and replaces their markers in the rendered output.
    pub fn resolve(&self, fal: &BackendFal<'_>, output: &str) -> Result<String, Error> {
        let requests = std::mem::take(&mut *self.0.borrow_mut());
        let mut output = output.to_string();
        for (index, request) in requests.into_iter().enumerate() {
            let file =
                typo3_resource::factory::get_file_object(&fal.fal, request.file, None)
                    .map_err(fal_error)?;
            let crop_string = match &request.crop {
                Value::Null => {
                    let crop = file.property(&fal.fal, "crop").map_err(fal_error)?;
                    if crop.to_bool() { to_string(&crop) } else { String::new() }
                }
                Value::Array(_) => crate::shell::json(&request.crop, 0),
                crop => to_string(crop),
            };
            let collection = CropVariantCollection::create(&crop_string, &Array::new());
            let variant = if request.crop_variant.is_empty() {
                "default".to_string()
            } else {
                request.crop_variant.clone()
            };
            let area = collection.crop_area(&variant);
            let mut instructions = Array::new();
            for (name, value) in ["width", "height", "minWidth", "minHeight", "maxWidth", "maxHeight"]
                .iter()
                .zip(request.sizes.iter())
            {
                instructions.insert(*name, value.clone());
            }
            instructions.insert(
                "crop",
                if area.is_empty() {
                    Value::Null
                } else {
                    area.make_absolute_based_on_file(&fal.fal, &file)
                        .map_err(fal_error)?
                        .to_value()
                },
            );
            let processed = file
                .process(&fal.fal, CONTEXT_IMAGE_CROP_SCALE_MASK, &instructions)
                .map_err(fal_error)?;
            let url = processed
                .public_url(&fal.fal)
                .map_err(fal_error)?
                .unwrap_or_default();
            let marker = |part: &str| format!("{MARKER}{index}{part}");
            if request.uri_only {
                output = output.replace(&marker("URI"), &htmlspecialchars(&url));
                continue;
            }
            if url.is_empty() {
                return Err(Error::unsupported(
                    "images without public URL in backend templates",
                ));
            }
            let property = |name: &str| -> Result<Value, Error> {
                processed.property(&fal.fal, name).map_err(fal_error)
            };
            let focus = collection.focus_area(&variant);
            let focus_attribute = format!(" data-focus-area=\"{}\"", marker("FOCUS"));
            if request.focus_area_given || focus.is_empty() {
                output = output.replace(&focus_attribute, "");
            } else {
                let absolute = focus
                    .make_absolute(&property("width")?, &property("height")?)
                    .map_err(fal_error)?;
                output = output.replace(
                    &focus_attribute,
                    &format!(
                        " data-focus-area=\"{}\"",
                        htmlspecialchars(&absolute.to_php_string())
                    ),
                );
            }
            output = output.replace(&marker("SRC"), &htmlspecialchars(&url));
            output = output.replace(&marker("WIDTH"), &htmlspecialchars(&to_string(&property("width")?)));
            output = output.replace(&marker("HEIGHT"), &htmlspecialchars(&to_string(&property("height")?)));
            if request.alt_given.is_none() {
                let alternative = file.property(&fal.fal, "alternative").map_err(fal_error)?;
                output = output.replace(&marker("ALT"), &htmlspecialchars(&to_string(&alternative)));
            }
            if !request.title_given {
                let title = if file.has_property(&fal.fal, "title").map_err(fal_error)? {
                    to_string(&file.property(&fal.fal, "title").map_err(fal_error)?)
                        .trim()
                        .to_string()
                } else {
                    String::new()
                };
                let attribute = format!(" title=\"{}\"", marker("TITLE"));
                output = if title.is_empty() {
                    output.replace(&attribute, "")
                } else {
                    output.replace(&attribute, &format!(" title=\"{}\"", htmlspecialchars(&title)))
                };
            }
        }
        Ok(output)
    }
}

/// The arguments of `ImageViewHelper` and `Uri\ImageViewHelper`.
/// The definitions without the cache by class name, which holds those of `typo3-fluid-typo3`.
pub(super) fn own_arguments(view_helper: &dyn ViewHelper) -> typo3_fluid::Result<Rc<ArgumentDefinitions>> {
    let mut definitions = ArgumentDefinitions::default();
    view_helper.initialize_arguments(&mut definitions)?;
    Ok(Rc::new(definitions))
}

fn image_arguments(arguments: &mut ArgumentDefinitions) -> typo3_fluid::Result<()> {
    let definitions = [
        ("src", "string", Some(Value::from(""))),
        ("treatIdAsReference", "bool", Some(Value::Bool(false))),
        ("image", "mixed", None),
        ("crop", "string|bool|array", None),
        ("cropVariant", "string", Some(Value::from("default"))),
        ("fileExtension", "string", None),
        ("width", "string", None),
        ("height", "string", None),
        ("minWidth", "int", None),
        ("minHeight", "int", None),
        ("maxWidth", "int", None),
        ("maxHeight", "int", None),
        ("absolute", "bool", Some(Value::Bool(false))),
        ("base64", "bool", Some(Value::Bool(false))),
    ];
    for (name, kind, default) in definitions {
        let mut definition = ArgumentDefinition::new(name, kind, name);
        if let Some(default) = default {
            definition = definition.default(default);
        }
        arguments.register(definition)?;
    }
    Ok(())
}

/// The recorded request of an invocation.
fn request_of(this: &Invocation, uri_only: bool) -> typo3_fluid::Result<ImageRequest> {
    let unsupported = |what: &str| typo3_fluid::Exception::new("Unsupported", what, 0);
    if !to_string(&this.argument("src")).is_empty() {
        return Err(unsupported("images by src in backend templates"));
    }
    if this.argument("fileExtension").to_bool() || this.argument("base64").to_bool() {
        return Err(unsupported("fileExtension and base64 of images in backend templates"));
    }
    if this.argument("absolute").to_bool() {
        return Err(unsupported("absolute image URLs in backend templates"));
    }
    let Value::Array(image) = this.argument("image") else {
        return Err(unsupported("images that are no files in backend templates"));
    };
    Ok(ImageRequest {
        file: image.get(&Key::from("uid")).map(to_int).unwrap_or(0),
        crop: this.argument("crop"),
        crop_variant: to_string(&this.argument("cropVariant")),
        sizes: [
            this.argument("width"),
            this.argument("height"),
            this.argument("minWidth"),
            this.argument("minHeight"),
            this.argument("maxWidth"),
            this.argument("maxHeight"),
        ],
        uri_only,
        alt_given: None,
        title_given: false,
        focus_area_given: false,
    })
}

/// `f:image`.
struct Image {
    tag: TagBased,
    requests: ImageRequests,
    /// `$this->additionalArguments`.
    additional: RefCell<Array>,
}

impl Image {
    const CLASS: &'static str = "TYPO3\\CMS\\Fluid\\ViewHelpers\\ImageViewHelper";
}

impl ViewHelper for Image {
    fn class_name(&self) -> &str {
        Self::CLASS
    }

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> typo3_fluid::Result<()> {
        TagBased::register_arguments(arguments)?;
        image_arguments(arguments)
    }

    fn argument_definitions(&self) -> typo3_fluid::Result<Rc<ArgumentDefinitions>> {
        own_arguments(self)
    }

    fn validate_additional_arguments(
        &self,
        _node: &typo3_fluid::node::ViewHelperNode,
        _arguments: &[Key],
    ) -> typo3_fluid::Result<()> {
        Ok(())
    }

    fn handle_additional_arguments(
        &self,
        _this: &Invocation,
        arguments: Array,
    ) -> typo3_fluid::Result<()> {
        *self.additional.borrow_mut() = arguments.clone();
        self.tag.handle_additional_arguments(arguments);
        Ok(())
    }

    fn initialize(&self, this: &Invocation) -> typo3_fluid::Result<()> {
        self.tag.initialize(this)
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> typo3_fluid::Result<Value> {
        let mut request = request_of(this, false)?;
        let index = self.requests.0.borrow().len();
        let marker = |part: &str| Value::from(format!("{MARKER}{index}{part}"));
        let mut tag = self.tag.tag();
        request.focus_area_given = tag.has_attribute("data-focus-area");
        if !request.focus_area_given {
            tag.add_attribute("data-focus-area", &marker("FOCUS"), true)?;
        }
        tag.add_attribute("src", &marker("SRC"), true)?;
        tag.add_attribute("width", &marker("WIDTH"), true)?;
        tag.add_attribute("height", &marker("HEIGHT"), true)?;
        let additional = self.additional.borrow();
        let given = |name: &str| {
            additional
                .get(&Key::from(name))
                .filter(|value| !value.is_null())
                .cloned()
        };
        match given("alt") {
            Some(alt) if to_string(&alt).is_empty() => {
                tag.add_attribute("alt", &Value::from(""), true)?;
                request.alt_given = Some(String::new());
            }
            Some(alt) => request.alt_given = Some(to_string(&alt)),
            None => tag.add_attribute("alt", &marker("ALT"), true)?,
        }
        if given("title").is_some() {
            request.title_given = true;
        } else {
            tag.add_attribute("title", &marker("TITLE"), true)?;
        }
        let html = tag.render();
        self.requests.0.borrow_mut().push(request);
        Ok(Value::String(html))
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// `f:uri.image`.
struct UriImage {
    requests: ImageRequests,
}

impl UriImage {
    const CLASS: &'static str = "TYPO3\\CMS\\Fluid\\ViewHelpers\\Uri\\ImageViewHelper";
}

impl ViewHelper for UriImage {
    fn class_name(&self) -> &str {
        Self::CLASS
    }

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> typo3_fluid::Result<()> {
        image_arguments(arguments)
    }

    fn argument_definitions(&self) -> typo3_fluid::Result<Rc<ArgumentDefinitions>> {
        own_arguments(self)
    }

    fn render(&self, this: &Invocation) -> typo3_fluid::Result<Value> {
        let request = request_of(this, true)?;
        let index = self.requests.0.borrow().len();
        self.requests.0.borrow_mut().push(request);
        Ok(Value::from(format!("{MARKER}{index}URI")))
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}
