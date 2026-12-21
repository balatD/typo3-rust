//! Images of `ContentObjectRenderer`: `getImgResource()`, `imageLinkWrap()`, `getData`
//! `file:`, and the content objects `IMAGE` and `IMG_RESOURCE`.

use std::rc::Rc;

use typo3_fluid_typo3::resource::{ImageResource, Resource};
use typo3_php::{Array as PhpArray, Value as PhpValue};
use typo3_resource::factory::{self, FileOrFolder};
use typo3_resource::imaging::{Area, CropVariantCollection};
use typo3_resource::{AnyFile, Fal, File, class, processing};
use typo3_typoscript::{ArrayValue, TypoScriptArray};

use crate::bridge::php_value;
use crate::fal::fal_error;
use crate::php::preg::Regex;
use crate::renderer::{ContentObjectRenderer, conf_array, conf_string, conf_truthy, conf_value};
use crate::{Error, Value};

type FalResult<T> = std::result::Result<T, typo3_resource::Error>;

/// The `$file` of `getImgResource()` and `imageLinkWrap()`: a TypoScript value or a file
/// object.
#[derive(Clone, Debug)]
pub(crate) enum ImageFile {
    Path(String),
    Resource(Resource),
}

/// `CropVariantCollection::create($json)->getCropArea($variant)`.
fn crop_area_from_json(json: &str, variant: &str) -> Area {
    CropVariantCollection::create(json, &PhpArray::new()).crop_area(variant)
}

/// `makeAbsoluteBasedOnFile()` of a resource.
fn absolute(fal: &Fal, area: &Area, file: &Resource) -> FalResult<Area> {
    area.make_absolute(
        &file.property(fal, "width")?,
        &file.property(fal, "height")?,
    )
}

/// `MarkerBasedTemplateService::substituteMarkerArray($content, $markers, '###|###', true, true)`.
pub(crate) fn substitute_marker_array(content: &str, markers: &[(&str, String)]) -> String {
    let mut content = content.to_string();
    for (marker, value) in markers {
        let marker = format!("###{}###", marker.to_ascii_uppercase());
        content = content.replace(&marker, value);
    }
    Regex::new("/###([A-Z0-9_|\\-]*)###/is")
        .and_then(|regex| regex.replace(content.as_bytes(), b"", None).ok())
        .map_or(content, |bytes| {
            String::from_utf8_lossy(&bytes).into_owned()
        })
}

/// A frontend value as PHP value of a processing configuration.
fn configuration_value(value: &Value) -> PhpValue {
    php_value(value)
}

impl ContentObjectRenderer<'_> {
    /// `getImgResource()`: `None` for files that cannot be resolved or processed.
    pub(crate) fn get_img_resource(
        &mut self,
        file: ImageFile,
        conf: &TypoScriptArray,
    ) -> Result<Option<ImageResource>, Error> {
        if let ImageFile::Path(path) = &file
            && (path.is_empty() || path == "0")
            && conf.is_empty()
        {
            return Ok(None);
        }
        if matches!(&file, ImageFile::Path(path) if path == "GIFBUILDER") {
            return Err(Error::unsupported("GIFBUILDER"));
        }
        let fal = self.fal()?;
        let mut reference = None;
        let object = match file {
            ImageFile::Resource(Resource::File(file)) => Some(AnyFile::File(file)),
            ImageFile::Resource(Resource::Reference(file)) => {
                let original = file.original_file();
                reference = Some(Resource::Reference(file));
                Some(AnyFile::File(original))
            }
            ImageFile::Resource(other) => {
                return Err(Error::unsupported(format!(
                    "getImgResource() of a {}",
                    other.class_name()
                )));
            }
            ImageFile::Path(path) => match self.resolve_image_path(&fal.get(), path, conf)? {
                Some((object, found_reference)) => {
                    reference = found_reference;
                    object
                }
                None => return Ok(None),
            },
        };
        let fal_context = fal.get();
        let fal = &fal_context;
        match object {
            Some(AnyFile::File(file)) => {
                let mut configuration = PhpArray::new();
                for (name, key) in [
                    ("width", "width"),
                    ("height", "height"),
                    ("fileExtension", "ext"),
                ] {
                    let value = self.std_wrap_value(key, conf, Value::from(""))?;
                    configuration.insert(name, configuration_value(&value));
                }
                for (name, key) in [
                    ("maxWidth", "maxW"),
                    ("maxHeight", "maxH"),
                    ("minWidth", "minW"),
                    ("minHeight", "minH"),
                ] {
                    let value = self.std_wrap_value(key, conf, Value::from(""))?;
                    configuration.insert(name, value.to_int());
                }
                let no_scale = self.std_wrap_value("noScale", conf, Value::from(""))?;
                configuration.insert("noScale", configuration_value(&no_scale));
                let sample = self.std_wrap_value("sample", conf, Value::from(""))?;
                configuration.insert("sample", sample.truthy());
                let params = self.std_wrap_value("params", conf, Value::from(""))?;
                configuration.insert("additionalParameters", configuration_value(&params));
                let frame = self.std_wrap_value("frame", conf, Value::from(""))?;
                configuration.insert("frame", frame.to_int());
                let crop = match &reference {
                    None => {
                        self.crop_area_from_typoscript(fal, &Resource::File(file.clone()), conf)?
                    }
                    Some(reference) => self.crop_area_from_file_reference(fal, reference, conf)?,
                };
                configuration.insert("crop", crop.map_or(PhpValue::Null, Area::to_value));
                if let Some(strip) = conf.get("stripProfile") {
                    configuration.insert(
                        "stripProfile",
                        match strip {
                            ArrayValue::Value(value) => PhpValue::from(value.as_str()),
                            ArrayValue::Array(array) => {
                                crate::bridge::typoscript_to_php(array).into()
                            }
                        },
                    );
                }
                if !file.is_image(fal).map_err(fal_error)? {
                    return Ok(None);
                }
                if let Some(mask) = conf.get("m.") {
                    let ArrayValue::Array(mask) = mask else {
                        return Err(Error::unsupported("m. that is no array"));
                    };
                    let mut masks = PhpArray::new();
                    for (name, key) in [
                        ("maskImage", "mask"),
                        ("backgroundImage", "bgImg"),
                        ("maskBottomImage", "bottomImg"),
                        ("maskBottomImageMask", "bottomImg_mask"),
                    ] {
                        let path = conf_string(mask, key);
                        let sub = conf_array(mask, &format!("{key}."))
                            .cloned()
                            .unwrap_or_default();
                        let processed = self
                            .get_img_resource(ImageFile::Path(path), &sub)?
                            .and_then(|resource| resource.processed_file);
                        masks.insert(
                            name,
                            processed.map_or(PhpValue::Null, |processed| {
                                PhpValue::Object(Rc::new(processing::FileObject(
                                    AnyFile::Processed(processed),
                                )))
                            }),
                        );
                    }
                    configuration.insert("maskImages", masks);
                }
                let processed = file
                    .process(
                        fal,
                        processing::CONTEXT_IMAGE_CROP_SCALE_MASK,
                        &configuration,
                    )
                    .map_err(fal_error)?;
                if processed.is_processed(fal).map_err(fal_error)? {
                    return ImageResource::from_processed_file(fal, &processed)
                        .map(Some)
                        .map_err(fal_error);
                }
                Ok(None)
            }
            Some(AnyFile::Processed(processed)) => {
                ImageResource::from_processed_file(fal, &processed)
                    .map(Some)
                    .map_err(fal_error)
            }
            None => Ok(None),
        }
    }

    /// The `$file` string of `getImgResource()` as file object (and file reference); `None`
    /// when a resource exception was caught.
    #[allow(clippy::type_complexity)]
    fn resolve_image_path(
        &mut self,
        fal: &Fal,
        mut file: String,
        conf: &TypoScriptArray,
    ) -> Result<Option<(Option<AnyFile>, Option<Resource>)>, Error> {
        let mut imported = String::new();
        if let Some(import) = conf_array(conf, "import.").filter(|import| !import.is_empty()) {
            let import = import.clone();
            imported = typo3_core::php::trim(
                &self
                    .std_wrap_internal(String::new(), Some(&import))?
                    .unwrap_or_default(),
            )
            .to_string();
            if !imported.is_empty() {
                file = imported.clone();
            }
        }
        let result: FalResult<(Option<AnyFile>, Option<Resource>)> =
            if crate::utility::can_be_interpreted_as_integer(&Value::from(file.as_str())) {
                let uid = crate::php::string_to_int(&file);
                let treat = self.std_wrap_value("treatIdAsReference", conf, Value::from(""))?;
                if treat.truthy() {
                    factory::get_file_reference_object(fal, uid, None, false).map(|reference| {
                        (
                            Some(AnyFile::File(reference.original_file())),
                            Some(Resource::Reference(reference)),
                        )
                    })
                } else {
                    factory::get_file_object(fal, uid, None)
                        .map(|file| (Some(AnyFile::File(file)), None))
                }
            } else {
                let combined =
                    Regex::new("/^(0|[1-9][0-9]*):/").is_some_and(|regex| regex.is_match(&file));
                if !combined && imported.to_bool_like() && conf_truthy_raw(conf, "import") {
                    file = format!("{}{file}", conf_string(conf, "import"));
                }
                factory::retrieve_file_or_folder_object(fal, &file).map(|object| match object {
                    Some(FileOrFolder::File(file)) => (Some(file), None),
                    _ => (None, None),
                })
            };
        match result {
            Ok(found) => Ok(Some(found)),
            Err(error) if error.is(class::RESOURCE) => Ok(None),
            Err(error) => Err(fal_error(error)),
        }
    }

    /// `getCropAreaFromFileReference()`.
    fn crop_area_from_file_reference(
        &mut self,
        fal: &Fal,
        reference: &Resource,
        conf: &TypoScriptArray,
    ) -> Result<Option<Area>, Error> {
        if !conf.contains_key("crop") && !conf.contains_key("crop.") {
            let variant = match conf.get("cropVariant") {
                Some(ArrayValue::Value(variant)) => variant.clone(),
                Some(ArrayValue::Array(_)) => "Array".into(),
                None => "default".into(),
            };
            let crop = reference.property(fal, "crop").map_err(fal_error)?;
            let area = crop_area_from_json(&typo3_resource::values::string(&crop), &variant);
            return if area.is_empty() {
                Ok(None)
            } else {
                absolute(fal, &area, reference).map(Some).map_err(fal_error)
            };
        }
        self.crop_area_from_typoscript(fal, reference, conf)
    }

    /// `getCropAreaFromFromTypoScriptSettings()`.
    fn crop_area_from_typoscript(
        &mut self,
        fal: &Fal,
        file: &Resource,
        conf: &TypoScriptArray,
    ) -> Result<Option<Area>, Error> {
        let settings = if let Some(crop) = conf_array(conf, "crop.") {
            let crop = crop.clone();
            self.std_wrap_internal(conf_string(conf, "crop"), Some(&crop))?
        } else {
            match conf.get("crop") {
                Some(ArrayValue::Value(crop)) => Some(crop.clone()),
                _ => None,
            }
        };
        let Some(settings) = settings else {
            return Ok(None);
        };
        let variant = match conf.get("cropVariant") {
            Some(ArrayValue::Value(variant)) => variant.clone(),
            Some(ArrayValue::Array(_)) => "Array".into(),
            None => "default".into(),
        };
        let json_area = crop_area_from_json(&settings, &variant);
        let mut area = if json_area.is_empty() {
            None
        } else {
            Some(absolute(fal, &json_area, file).map_err(fal_error)?)
        };
        let numbers = Regex::new("/^[0-9]+,[0-9]+,[0-9]+,[0-9]+$/")
            .is_some_and(|regex| regex.is_match(&settings));
        if json_area.is_empty() && numbers {
            let parts: Vec<f64> = settings
                .split(',')
                .map(crate::php::string_to_float)
                .collect();
            let string_area = Area::new(parts[0], parts[1], parts[2], parts[3]);
            area = if string_area.is_empty() {
                None
            } else {
                Some(string_area)
            };
        }
        Ok(area)
    }

    /// `ImageResourceContentObject::render()` (`IMG_RESOURCE`).
    pub(crate) fn render_img_resource(&mut self, conf: &TypoScriptArray) -> Result<String, Error> {
        let file = conf_string(conf, "file");
        let file_conf = conf_array(conf, "file.").cloned().unwrap_or_default();
        let Some(resource) = self.get_img_resource(ImageFile::Path(file), &file_conf)? else {
            return Ok(String::new());
        };
        let url = resource.public_url.unwrap_or_default();
        match conf_array(conf, "stdWrap.") {
            Some(std_wrap) => {
                let std_wrap = std_wrap.clone();
                Ok(self
                    .std_wrap_internal(url, Some(&std_wrap))?
                    .unwrap_or_default())
            }
            None => Ok(url),
        }
    }

    /// `ImageContentObject::render()` (`IMAGE`).
    pub(crate) fn render_image(&mut self, conf: &TypoScriptArray) -> Result<String, Error> {
        if let Some(condition) = conf_array(conf, "if.").filter(|c| !c.is_empty())
            && !self.check_if(condition)?
        {
            return Ok(String::new());
        }
        let value = self.c_image(conf)?;
        match conf_array(conf, "stdWrap.") {
            Some(std_wrap) => {
                let std_wrap = std_wrap.clone();
                Ok(self
                    .std_wrap_internal(value, Some(&std_wrap))?
                    .unwrap_or_default())
            }
            None => Ok(value),
        }
    }

    /// `ImageContentObject::cImage()`.
    fn c_image(&mut self, conf: &TypoScriptArray) -> Result<String, Error> {
        let file = conf_string(conf, "file");
        let file_conf = conf_array(conf, "file.").cloned().unwrap_or_default();
        let Some(resource) = self.get_img_resource(ImageFile::Path(file.clone()), &file_conf)?
        else {
            return Ok(String::new());
        };
        let Some(source) = resource.public_url.clone() else {
            return Ok(String::new());
        };
        let fal = self.fal()?;
        let information = resource.legacy_information(&fal.get()).map_err(fal_error)?;
        self.services()?
            .page_renderer
            .borrow_mut()
            .asset_collector
            .add_media(&source, &information);
        let layout_key = self
            .std_wrap_value("layoutKey", conf, Value::from(""))?
            .to_php_string();
        let template = self.image_tag_template(&layout_key, conf)?;
        let source_collection = self.image_source_collection(&layout_key, conf, &file)?;
        let alt_param = self.alt_param(conf)?;
        let mut params = self
            .std_wrap_value("params", conf, Value::from(""))?
            .to_php_string();
        if !params.is_empty() && !params.starts_with(' ') {
            params = format!(" {params}");
        }
        let self_closing = if self.request.is_xml_compliant() {
            " /"
        } else {
            ""
        };
        let mut value = substitute_marker_array(
            &template,
            &[
                ("width", resource.width.to_string()),
                ("height", resource.height.to_string()),
                (
                    "src",
                    crate::php::html::htmlspecialchars(&source, true, true),
                ),
                ("params", params),
                ("altParams", alt_param),
                ("sourceCollection", source_collection),
                ("selfClosingTagSlash", self_closing.to_string()),
            ],
        );
        let link_wrap = self
            .std_wrap_value("linkWrap", conf, Value::from(""))?
            .to_php_string();
        if !link_wrap.is_empty() {
            value = self.image_link_wrap_template(&value, &link_wrap);
        } else if conf_truthy(conf, "imageLinkWrap") {
            let original = String::from_utf8_lossy(&typo3_routing::php::urldecode(
                resource.full_path.as_bytes(),
            ))
            .into_owned();
            let link_conf = conf_array(conf, "imageLinkWrap.")
                .cloned()
                .unwrap_or_default();
            value = self.image_link_wrap(&value, ImageFile::Path(original), &link_conf)?;
        }
        let wrap = self.std_wrap_value("wrap", conf, Value::from(""))?;
        if !wrap.to_php_string().is_empty() {
            value = self
                .wrap(Value::from(value), &conf_value(conf, "wrap"), "|")?
                .to_php_string();
        }
        Ok(value)
    }

    /// `getImageTagTemplate()`.
    fn image_tag_template(
        &mut self,
        layout_key: &str,
        conf: &TypoScriptArray,
    ) -> Result<String, Error> {
        if Value::from(layout_key).truthy()
            && let Some(layout) = conf_array(conf, "layout.")
            && let Some(layout) = conf_array(layout, &format!("{layout_key}."))
        {
            let layout = layout.clone();
            return Ok(self
                .std_wrap_value("element", &layout, Value::from(""))?
                .to_php_string());
        }
        Ok("<img src=\"###SRC###\" width=\"###WIDTH###\" height=\"###HEIGHT###\" ###PARAMS### ###ALTPARAMS### ###SELFCLOSINGTAGSLASH###>".into())
    }

    /// `getImageSourceCollection()`.
    fn image_source_collection(
        &mut self,
        layout_key: &str,
        conf: &TypoScriptArray,
        file: &str,
    ) -> Result<String, Error> {
        let layout = conf_array(conf, "layout.")
            .and_then(|layout| conf_array(layout, &format!("{layout_key}.")))
            .cloned();
        let collections = conf_array(conf, "sourceCollection.").cloned();
        let has_source = layout.as_ref().is_some_and(|layout| {
            conf_truthy(layout, "source")
                || conf_array(layout, "source.").is_some_and(|source| !source.is_empty())
        });
        let (Some(layout), Some(collections)) = (layout, collections) else {
            return Ok(String::new());
        };
        if !Value::from(layout_key).truthy() || collections.is_empty() || !has_source {
            return Ok(String::new());
        }
        let mut active = Vec::new();
        for (key, configuration) in &collections {
            if !key.ends_with('.') {
                continue;
            }
            let configuration = match configuration {
                ArrayValue::Array(configuration) => configuration.clone(),
                ArrayValue::Value(_) => TypoScriptArray::new(),
            };
            let applies = match conf_array(&configuration, "if.").filter(|c| !c.is_empty()) {
                Some(condition) => {
                    let condition = condition.clone();
                    self.check_if(&condition)?
                }
                None => true,
            };
            if applies {
                active.push(configuration);
            }
        }
        let split = crate::files::explode_configuration_for_option_split(&layout, active.len());
        let file_conf = conf_array(conf, "file.").cloned().unwrap_or_default();
        let mut collection = String::new();
        for (index, source_configuration) in active.into_iter().enumerate() {
            let layout = split.get(index).cloned().unwrap_or_default();
            let source_layout = self
                .std_wrap_value("source", &layout, Value::from(""))?
                .to_php_string();
            let mut render_conf = file_conf.clone();
            let quality = self.std_wrap_value("quality", &source_configuration, Value::from(""))?;
            if quality.truthy() {
                render_conf.insert(
                    "params".into(),
                    ArrayValue::Value(format!("-quality {}", quality.to_int())),
                );
            }
            let density = self
                .std_wrap_value("pixelDensity", &source_configuration, Value::Int(1))?
                .to_int();
            for key in [
                "width",
                "height",
                "maxW",
                "minW",
                "maxH",
                "minH",
                "maxWidth",
                "maxHeight",
                "XY",
            ] {
                let mut dimension = self
                    .std_wrap_value(key, &source_configuration, Value::from(""))?
                    .to_php_string();
                if dimension.is_empty() {
                    dimension = self
                        .std_wrap_value(key, &file_conf, Value::from(""))?
                        .to_php_string();
                }
                if dimension.is_empty() {
                    continue;
                }
                let value = if dimension.contains('c') && (key == "width" || key == "height") {
                    let (number, rest) = dimension.split_once('c').unwrap_or((&dimension, ""));
                    let mut value = format!("{}c", crate::php::string_to_int(number) * density);
                    if Value::from(rest).truthy() {
                        value.push_str(rest);
                    }
                    value
                } else if key == "XY" {
                    let parts = crate::utility::int_explode(",", &dimension);
                    let mut value = (parts[0] * density).to_string();
                    if parts.get(1).is_some_and(|part| *part != 0) {
                        value = format!("{value},{}", parts[1] * density);
                    }
                    value
                } else {
                    (crate::php::string_to_int(&dimension) * density).to_string()
                };
                render_conf.insert(key.into(), ArrayValue::Value(value));
                render_conf.shift_remove(&format!("{key}."));
            }
            let Some(resource) =
                self.get_img_resource(ImageFile::Path(file.to_string()), &render_conf)?
            else {
                continue;
            };
            let mut markers: Vec<(String, String)> = Vec::new();
            for (key, value) in &source_configuration {
                if let ArrayValue::Value(value) = value {
                    markers.push((key.clone(), value.clone()));
                } else {
                    markers.push((key.clone(), "Array".into()));
                }
            }
            let set = |markers: &mut Vec<(String, String)>, key: &str, value: String| match markers
                .iter_mut()
                .find(|(existing, _)| existing == key)
            {
                Some(entry) => entry.1 = value,
                None => markers.push((key.to_string(), value)),
            };
            set(&mut markers, "width", resource.width.to_string());
            set(&mut markers, "height", resource.height.to_string());
            set(
                &mut markers,
                "src",
                crate::php::html::htmlspecialchars(
                    &resource.public_url.clone().unwrap_or_default(),
                    true,
                    true,
                ),
            );
            set(
                &mut markers,
                "selfClosingTagSlash",
                if self.request.is_xml_compliant() {
                    " /".into()
                } else {
                    String::new()
                },
            );
            let markers: Vec<(&str, String)> = markers
                .iter()
                .map(|(key, value)| (key.as_str(), value.clone()))
                .collect();
            collection.push_str(&substitute_marker_array(&source_layout, &markers));
        }
        Ok(collection)
    }

    /// `ImageContentObject::linkWrap()`.
    fn image_link_wrap_template(&self, content: &str, wrap: &str) -> String {
        let mut parts: Vec<String> = wrap.split('|').map(str::to_string).collect();
        let first = parts[0].clone();
        if let Some(regex) = Regex::new("/\\{([0-9]*)\\}/")
            && let Ok(Some(found)) = regex.captures(first.as_bytes())
        {
            let group = |index| {
                String::from_utf8_lossy(crate::php::preg::group(first.as_bytes(), &found, index))
                    .into_owned()
            };
            let whole = group(0);
            let index = group(1);
            let uid = self
                .request
                .page
                .local_root_line
                .get(&index)
                .and_then(|page| page.as_array())
                .and_then(|page| page.get("uid"))
                .filter(|uid| uid.truthy())
                .map(Value::to_php_string);
            if let Some(uid) = uid {
                parts[0] = parts[0].replace(&whole, &uid);
            }
        }
        format!(
            "{}{content}{}",
            typo3_core::php::trim(&parts[0]),
            typo3_core::php::trim(parts.get(1).map(String::as_str).unwrap_or(""))
        )
    }

    /// `ImageContentObject::getAltParam()`.
    fn alt_param(&mut self, conf: &TypoScriptArray) -> Result<String, Error> {
        let alt = typo3_core::php::trim(
            &self
                .std_wrap_value("altText", conf, Value::from(""))?
                .to_php_string(),
        )
        .to_string();
        let title = typo3_core::php::trim(
            &self
                .std_wrap_value("titleText", conf, Value::from(""))?
                .to_php_string(),
        )
        .to_string();
        let hsc = |s: &str| crate::php::html::htmlspecialchars(s, true, true);
        let mut param = format!(" alt=\"{}\"", hsc(&alt));
        let handling = self.std_wrap_value("emptyTitleHandling", conf, Value::from(""))?;
        let handling = match &handling {
            Value::String(handling) => handling.as_str(),
            _ => "",
        };
        if Value::from(title.as_str()).truthy() || handling == "keepEmpty" {
            param.push_str(&format!(" title=\"{}\"", hsc(&title)));
        } else if handling == "useAlt" {
            param.push_str(&format!(" title=\"{}\"", hsc(&alt)));
        }
        Ok(param)
    }

    /// `imageLinkWrap()`.
    pub(crate) fn image_link_wrap(
        &mut self,
        string: &str,
        image_file: ImageFile,
        conf: &TypoScriptArray,
    ) -> Result<String, Error> {
        let enable = self.std_wrap_value("enable", conf, Value::from(""))?;
        if !enable.truthy() {
            return Ok(string.to_string());
        }
        let typolink = conf_array(conf, "typolink.").cloned().unwrap_or_default();
        let content = self.typo_link(string, &typolink)?;
        let mut image_file = image_file;
        if let (Some(file_conf), ImageFile::Path(path)) = (conf_array(conf, "file."), &image_file) {
            let file_conf = file_conf.clone();
            image_file = ImageFile::Path(
                self.std_wrap_internal(path.clone(), Some(&file_conf))?
                    .unwrap_or_default(),
            );
        }
        let fal_rc = self.fal()?;
        let fal_context = fal_rc.get();
        let fal = &fal_context;
        let file: Option<Rc<File>> = match &image_file {
            ImageFile::Resource(Resource::File(file)) => Some(file.clone()),
            ImageFile::Resource(Resource::Reference(reference)) => Some(reference.original_file()),
            ImageFile::Resource(other) => {
                return Err(Error::unsupported(format!(
                    "imageLinkWrap() of a {}",
                    other.class_name()
                )));
            }
            ImageFile::Path(path) => {
                if crate::utility::can_be_interpreted_as_integer(&Value::from(path.as_str())) {
                    Some(
                        factory::get_file_object(fal, crate::php::string_to_int(path), None)
                            .map_err(fal_error)?,
                    )
                } else {
                    match factory::get_file_object_from_combined_identifier(fal, path)
                        .map_err(fal_error)?
                    {
                        Some(AnyFile::File(file)) => Some(file),
                        Some(AnyFile::Processed(_)) => {
                            return Err(Error::unsupported("imageLinkWrap() of a processed file"));
                        }
                        None => None,
                    }
                }
            }
        };
        let Some(file) = file.filter(|_| content == string) else {
            return Ok(content);
        };
        // `$conf` is changed below; `php_conf` mirrors it with the values TypoScript arrays
        // cannot hold (null, the crop area), as the processing configuration of the popup.
        let mut conf = conf.clone();
        let mut php_conf = crate::bridge::typoscript_to_php(&conf);
        let mut parameters = PhpArray::new();
        if self
            .std_wrap_value("sample", &conf, Value::from(""))?
            .truthy()
        {
            parameters.insert("sample", 1);
        }
        for name in [
            "width",
            "height",
            "effects",
            "bodyTag",
            "title",
            "wrap",
            "crop",
            "cropVariant",
        ] {
            if let Some(properties) = conf_array(&conf, &format!("{name}.")) {
                let properties = properties.clone();
                let value = self.std_wrap_internal(conf_string(&conf, name), Some(&properties))?;
                match value {
                    Some(value) => {
                        php_conf.insert(name, value.as_str());
                        conf.insert(name.into(), ArrayValue::Value(value));
                    }
                    None => {
                        php_conf.insert(name, PhpValue::Null);
                        conf.shift_remove(name);
                    }
                };
            }
            if conf_truthy(&conf, name) {
                parameters.insert(name, PhpValue::from(conf_string(&conf, name)));
            }
        }
        let mut crop_string = parameters
            .get(&typo3_php::Key::from("crop"))
            .map(typo3_resource::values::string)
            .unwrap_or_default();
        if !Value::from(crop_string.as_str()).truthy()
            && let ImageFile::Resource(reference @ Resource::Reference(_)) = &image_file
            && reference.has_property(fal, "crop").map_err(fal_error)?
        {
            let crop = reference.property(fal, "crop").map_err(fal_error)?;
            if crop.to_bool() {
                crop_string = typo3_resource::values::string(&crop);
            }
        }
        let variant = parameters
            .get(&typo3_php::Key::from("cropVariant"))
            .map(typo3_resource::values::string)
            .filter(|variant| Value::from(variant.as_str()).truthy())
            .unwrap_or_else(|| "default".into());
        let crop_area = crop_area_from_json(&crop_string, &variant);
        let absolute_area =
            absolute(fal, &crop_area, &Resource::File(file.clone())).map_err(fal_error)?;
        let crop_value = if crop_area.is_empty() {
            None
        } else {
            Some(absolute_area)
        };
        php_conf.insert("crop", crop_value.map_or(PhpValue::Null, Area::to_value));
        // An area object in `$conf['crop']` is set but no string: getImgResource() ignores it.
        match crop_value {
            Some(_) => conf.insert("crop".into(), ArrayValue::Array(TypoScriptArray::new())),
            None => conf.shift_remove("crop"),
        };
        let crop_json =
            typo3_php::format::json_encode(&PhpValue::Array(absolute_area.as_array()), 0)
                .unwrap_or_default();
        parameters.insert("crop", PhpValue::String(crop_json));
        let parameters_json =
            typo3_php::format::json_encode(&PhpValue::Array(parameters), 0).unwrap_or_default();
        let encoded = String::from_utf8_lossy(&typo3_php::base64::base64_encode(&parameters_json))
            .into_owned();
        let services = self.services()?;
        let hash = typo3_authentication::security::HashService {
            encryption_key: services.routing.encryption_key.clone(),
        };
        let hmac = hash.hmac(
            &format!("{}|{encoded}", file.uid()),
            "tx_cms_showpic",
            typo3_authentication::security::HashAlgo::Sha3_256,
        );
        let mut params = format!("&md5={hmac}");
        for (index, chunk) in encoded.as_bytes().chunks(64).enumerate() {
            params.push_str(&format!(
                "&parameters%5B{index}%5D={}",
                String::from_utf8_lossy(&typo3_php::string::rawurlencode(chunk))
            ));
        }
        let mut url = format!(
            "{}index.php?eID=tx_cms_showpic&file={}{params}",
            self.url_prefix(),
            file.uid()
        );
        if self
            .std_wrap_value("directImageLink", &conf, Value::from(""))?
            .truthy()
        {
            let image_conf = conf.clone();
            let resource = self.get_img_resource(image_file.clone(), &image_conf)?;
            url = resource.and_then(|r| r.public_url).unwrap_or_default();
            if url.is_empty() {
                url = match &image_file {
                    ImageFile::Resource(resource) => resource
                        .public_url(fal)
                        .map_err(fal_error)?
                        .unwrap_or_default(),
                    ImageFile::Path(path) => path.clone(),
                };
            }
        }
        let mut target = self
            .std_wrap_value("target", &conf, Value::from(""))?
            .to_php_string();
        if target.is_empty() {
            target = "thePicture".into();
        }
        let window = self.std_wrap_value("JSwindow", &conf, Value::from(""))?;
        php_conf.insert("JSwindow", configuration_value(&window));
        let mut string = string.to_string();
        let (open, close) = if window.truthy() {
            let window_conf = conf_array(&conf, "JSwindow.").cloned().unwrap_or_default();
            let alt_url = self.std_wrap_value("altUrl", &window_conf, Value::from(""))?;
            if alt_url.truthy() {
                return Err(Error::unsupported("JSwindow.altUrl of imageLinkWrap"));
            }
            let processed = file
                .process(fal, processing::CONTEXT_IMAGE_CROP_SCALE_MASK, &php_conf)
                .map_err(fal_error)?;
            let expand = self
                .std_wrap_value("expand", &window_conf, Value::from(""))?
                .to_php_string();
            let offset = crate::utility::int_explode(",", &format!("{expand},"));
            let new_window = self.std_wrap_value("newWindow", &window_conf, Value::from(""))?;
            let width =
                typo3_resource::values::int(&processed.property(fal, "width").map_err(fal_error)?);
            let height =
                typo3_resource::values::int(&processed.property(fal, "height").map_err(fal_error)?);
            let mut window_params: indexmap::IndexMap<String, String> = indexmap::IndexMap::new();
            window_params.insert("width".into(), (width + offset[0]).to_string());
            window_params.insert("height".into(), (height + offset[1]).to_string());
            window_params.insert("status".into(), "0".into());
            window_params.insert("menubar".into(), "0".into());
            let custom = self
                .std_wrap_value("params", &window_conf, Value::from(""))?
                .to_php_string();
            for parameter in custom.split(',') {
                let mut parts = parameter.split('=');
                let key = parts.next().unwrap_or_default();
                if key.is_empty() {
                    continue;
                }
                match parts.next() {
                    Some(value) if !value.is_empty() => {
                        window_params.insert(key.to_string(), value.to_string());
                    }
                    _ => {
                        window_params.shift_remove(key);
                    }
                }
            }
            let hsc = |s: &str| crate::php::html::htmlspecialchars(s, true, true);
            let features: String = window_params
                .iter()
                .map(|(key, value)| format!("{}={},", hsc(key), hsc(value)))
                .collect();
            let window_target = if new_window.truthy() {
                crate::php::hash::hash("md5", url.as_bytes()).unwrap_or_default()
            } else {
                "thePicture".to_string()
            };
            let attributes: Vec<(&str, String)> = vec![
                ("href", url.clone()),
                ("data-window-url", url.clone()),
                ("data-window-target", window_target),
                (
                    "data-window-features",
                    features.trim_end_matches(',').to_string(),
                ),
                ("target", target.clone()),
            ];
            let attributes: indexmap::IndexMap<String, String> = attributes
                .into_iter()
                .map(|(key, value)| (key.to_string(), value))
                .collect();
            let tag_params = conf_string(&self.request.config, "ATagParams");
            let tag_params = typo3_core::php::trim(&tag_params);
            let open = format!(
                "<a {}{}>",
                crate::utility::implode_attributes(&attributes),
                if tag_params.is_empty() {
                    String::new()
                } else {
                    format!(" {tag_params}")
                }
            );
            self.add_default_frontend_javascript()?;
            (open, "</a>".to_string())
        } else {
            let mut link_params = conf_array(&conf, "linkParams.")
                .cloned()
                .unwrap_or_default();
            link_params.insert(
                "directImageLink".into(),
                ArrayValue::Value(if conf_truthy(&conf, "directImageLink") {
                    "1".into()
                } else {
                    String::new()
                }),
            );
            link_params.insert("parameter".into(), ArrayValue::Value(url.clone()));
            string = self.typo_link(&string, &link_params)?;
            (String::new(), String::new())
        };
        if let Some(std_wrap) = conf_array(&conf, "stdWrap.") {
            let std_wrap = std_wrap.clone();
            string = self
                .std_wrap_internal(string, Some(&std_wrap))?
                .unwrap_or_default();
        }
        Ok(format!("{open}{string}{close}"))
    }

    /// `getFileDataKey()` of `getData` `file:`.
    pub(crate) fn file_data_key(&mut self, key: &str) -> Result<Value, Error> {
        let parts = typo3_core::php::trim_explode(":", key, false);
        let parts: Vec<&str> = if parts.len() > 3 {
            let mut limited: Vec<&str> = parts[..2].to_vec();
            let rest = key.splitn(3, ':').nth(2).unwrap_or_default();
            limited.push(typo3_core::php::trim(rest));
            limited
        } else {
            parts
        };
        let keyword = parts.first().copied().unwrap_or_default();
        let Some(information) = parts.get(1).copied() else {
            return Err(Error::unsupported("getData file: without a property"));
        };
        let fal_rc = self.fal()?;
        let fal_context = fal_rc.get();
        let fal = &fal_context;
        let file = if keyword == "current" {
            self.current_file.clone()
        } else if crate::utility::can_be_interpreted_as_integer(&Value::from(keyword)) {
            match factory::get_file_object(fal, crate::php::string_to_int(keyword), None) {
                Ok(file) => Some(Resource::File(file)),
                Err(error) if error.is(class::RESOURCE) => None,
                Err(error) => return Err(fal_error(error)),
            }
        } else {
            None
        };
        let Some(file) = file.filter(Resource::is_file_interface) else {
            return Ok(Value::from("Error: no file object"));
        };
        let value = match information {
            "name" => PhpValue::from(file.name()),
            "uid" => PhpValue::Int(file.uid()),
            "originalUid" => match &file {
                Resource::Reference(reference) => PhpValue::Int(reference.original_file().uid()),
                _ => PhpValue::Null,
            },
            "size" => PhpValue::Int(file.size(fal).map_err(fal_error)?),
            "sha1" => match &file {
                Resource::File(file) => PhpValue::from(file.sha1(fal).map_err(fal_error)?),
                Resource::Reference(reference) => {
                    PhpValue::from(reference.original_file().sha1(fal).map_err(fal_error)?)
                }
                _ => {
                    return Err(Error::unsupported(
                        "getData file:…:sha1 of a processed file",
                    ));
                }
            },
            "extension" => PhpValue::from(file.extension()),
            "mimetype" => PhpValue::from(file.mime_type(fal).map_err(fal_error)?),
            "contents" => PhpValue::String(file.contents(fal).map_err(fal_error)?),
            "publicUrl" => file
                .public_url(fal)
                .map_err(fal_error)?
                .map_or(PhpValue::Null, PhpValue::from),
            property => file.property(fal, property).map_err(|error| {
                if error.is(class::INVALID_ARGUMENT) {
                    Error::exception(error.code().max(0) as u64, error.message())
                } else {
                    fal_error(error)
                }
            })?,
        };
        Ok(crate::fluid::from_php_value(&value))
    }
}

/// `!empty($conf[$key])` for a raw configuration value.
fn conf_truthy_raw(conf: &TypoScriptArray, key: &str) -> bool {
    match conf.get(key) {
        Some(ArrayValue::Value(value)) => Value::from(value.as_str()).truthy(),
        Some(ArrayValue::Array(array)) => !array.is_empty(),
        None => false,
    }
}

trait BoolLike {
    fn to_bool_like(&self) -> bool;
}

impl BoolLike for String {
    /// PHP truthiness of a string.
    fn to_bool_like(&self) -> bool {
        Value::from(self.as_str()).truthy()
    }
}
