//! `ImageManipulationElement` (crop variants of file references) and the field wizard
//! `OtherLanguageThumbnails`.



use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};
use typo3_resource::imaging::{Area, CropVariantCollection, Ratio};
use typo3_resource::processing::CONTEXT_IMAGE_CROP_SCALE_MASK;

use super::super::{NodeResult, json, module, validation_data};
use super::expansion;
use crate::Error;
use crate::fal::fal_error;
use crate::form_engine::data::trim_explode;
use crate::form_engine::{FormData, FormEngine, string_of, unique_id};
use crate::php::{to_int, to_string};

const WIZARD_ROUTE: &str = "ajax_wizard_image_manipulation";

/// `ImageManipulationElement::$defaultConfig['cropVariants']`.
fn default_crop_variants() -> Array {
    let ratio = |title: &str, value: f64| -> Value {
        let mut ratio = Array::new();
        ratio.insert(
            "title",
            format!("LLL:EXT:core/Resources/Private/Language/locallang_wizards.xlf:imwizard.ratio.{title}"),
        );
        ratio.insert("value", Value::Float(value));
        Value::Array(ratio)
    };
    let mut ratios = Array::new();
    ratios.insert("16:9", ratio("16_9", 16.0 / 9.0));
    ratios.insert("3:2", ratio("3_2", 3.0 / 2.0));
    ratios.insert("4:3", ratio("4_3", 4.0 / 3.0));
    ratios.insert("1:1", ratio("1_1", 1.0));
    ratios.insert("NaN", ratio("free", 0.0));
    let mut area = Array::new();
    area.insert("x", Value::Float(0.0));
    area.insert("y", Value::Float(0.0));
    area.insert("width", Value::Float(1.0));
    area.insert("height", Value::Float(1.0));
    let mut variant = Array::new();
    variant.insert(
        "title",
        "LLL:EXT:core/Resources/Private/Language/locallang_wizards.xlf:imwizard.crop_variant.default",
    );
    variant.insert("allowedAspectRatios", ratios);
    variant.insert("excludeFromSync", false);
    variant.insert("selectedRatio", "NaN");
    variant.insert("cropArea", area);
    let mut variants = Array::new();
    variants.insert("default", variant);
    variants
}

impl FormEngine<'_, '_, '_> {
    /// `ImageManipulationElement`.
    pub(in super::super) fn image_manipulation_element(
        &self,
        data: &FormData,
    ) -> Result<NodeResult, Error> {
        let mut result = NodeResult::default();
        let base = data.array(&["parameterArray", "fieldConf", "config"]);
        let mut config = self.populate_image_manipulation_configuration(&base)?;
        let fal = self.fal()?;
        let file_field = string_of(&config, "file_field");
        let file_uid = match data.at(&["databaseRow", &file_field]) {
            Some(Value::Array(items)) => items
                .at(&["0", "uid"])
                .cloned()
                .unwrap_or(Value::Array(items.clone())),
            Some(value) if value.to_bool() => value.clone(),
            _ => Value::Null,
        };
        if !typo3_backend_utility::php::can_be_interpreted_as_integer(&file_uid) {
            return Ok(result);
        }
        let file = match typo3_resource::factory::get_file_object(&fal.fal, to_int(&file_uid), None)
        {
            Ok(file) => file,
            Err(error)
                if error.is(typo3_resource::class::FILE_DOES_NOT_EXIST)
                    || error.is(typo3_resource::class::INVALID_ARGUMENT) =>
            {
                return Ok(result);
            }
            Err(error) => return Err(fal_error(error)),
        };
        let mut value = data.string(&["parameterArray", "itemFormElValue"]);
        let width = file.property(&fal.fal, "width").map_err(fal_error)?;
        let height = file.property(&fal.fal, "height").map_err(fal_error)?;
        // processConfiguration()
        let crop_variants = config.array_at(&["cropVariants"]).cloned().unwrap_or_default();
        let sync_available = crop_variants_are_equal(&crop_variants);
        let mut collection = CropVariantCollection::create(&value, &crop_variants);
        if !config.get(&Key::from("readOnly")).is_some_and(Value::to_bool) && width.to_bool() {
            collection = collection
                .apply_ratio_restriction_to_selected_crop_area(&width, &height)
                .map_err(fal_error)?;
            value = collection.to_php_string();
        }
        config.insert("cropVariants", collection.as_array());
        let allowed = trim_explode(",", &string_of(&config, "allowedExtensions"), true).join(", ");
        config.insert("allowedExtensions", allowed.as_str());
        config.insert("syncAvailable", sync_available);
        let information = self.element_information(data, Array::new(), &mut result)?;
        let control = self.element_control(data, Array::new(), &mut result)?;
        let wizards = expansion(&[
            ("localizationStateSelector", &[], false),
            ("otherLanguageThumbnails", &["localizationStateSelector"], false),
            ("defaultLanguageDifferences", &["otherLanguageThumbnails"], false),
        ]);
        let wizard = self.element_wizard(data, wizards, &mut result)?;
        let extension = file.extension().to_lowercase();
        let allowed_extension = trim_explode(",", &allowed.to_lowercase(), true).contains(&extension);
        let mut image = Array::new();
        image.insert("uid", file.uid());
        image.insert("name", file.name());
        image.insert("properties", file.properties(&fal.fal).map_err(fal_error)?);
        let mut field = Array::new();
        field.insert("value", value.as_str());
        field.insert(
            "name",
            data.at(&["parameterArray", "itemFormElName"])
                .cloned()
                .unwrap_or(Value::Null),
        );
        let mut form_engine = Array::new();
        form_engine.insert("field", field);
        form_engine.insert("validation", "[]");
        let mut payload_arguments = Array::new();
        payload_arguments.insert("cropVariants", collection.as_array());
        payload_arguments.insert("image", file.uid());
        let arguments_json = json(&Value::Array(payload_arguments));
        let mut payload = Array::new();
        payload.insert("arguments", arguments_json.as_str());
        payload.insert(
            "signature",
            self.shell.scope.backend.hash.hmac(
                &arguments_json,
                WIZARD_ROUTE,
                typo3_authentication::security::HashAlgo::Sha1,
            ),
        );
        if allowed_extension {
            let mut instruction = module("@typo3/backend/image-manipulation.js");
            instruction.invoke(Some("initializeTrigger"), Vec::new());
            result.module(instruction);
            form_engine.set_at(
                &["field", "id"],
                unique_id("formengine-image-manipulation-"),
            );
            if config.get(&Key::from("required")).is_some_and(Value::to_bool) {
                let mut required = Array::new();
                required.insert("required", true);
                form_engine.insert("validation", validation_data(&required, 0));
            }
        }
        let mut variables = Array::new();
        variables.insert("fieldInformation", information);
        variables.insert("fieldControl", control);
        variables.insert("fieldWizard", wizard);
        variables.insert("isAllowedFileExtension", allowed_extension);
        variables.insert("image", image);
        variables.insert("formEngine", form_engine);
        variables.insert("config", config);
        variables.insert("wizardUri", self.uri(WIZARD_ROUTE, &Array::new())?);
        variables.insert("wizardPayload", json(&Value::Array(payload)));
        variables.insert("previewUrl", "");
        let rendered =
            self.render_template_with_images("Form/ImageManipulationElement", variables)?;
        result.html = self.wrap_with_fieldset_and_legend(data, &rendered)?;
        Ok(result)
    }

    /// `ImageManipulationElement::populateConfiguration()`.
    fn populate_image_manipulation_configuration(&self, base: &Array) -> Result<Array, Error> {
        let defaults = default_crop_variants();
        let mut default_config = Array::new();
        default_config.insert("file_field", "uid_local");
        default_config.insert("allowedExtensions", Value::Null);
        if !base.contains_key(&Key::from("cropVariants")) {
            default_config.insert("cropVariants", defaults.clone());
        }
        let mut config =
            typo3_php::standard::array_replace_recursive(&default_config, base);
        let Some(Value::Array(variants)) = config.get(&Key::from("cropVariants")).cloned() else {
            return Err(Error::exception(
                "TYPO3\\CMS\\Backend\\Form\\Exception\\InvalidConfigurationException",
                1485377267,
                "Crop variants configuration must be an array",
            ));
        };
        let mut prepared = Array::new();
        for (id, variant) in variants.iter() {
            let mut variant = match variant {
                Value::Array(variant) => variant.clone(),
                _ => Array::new(),
            };
            if let Some(Value::Array(default)) = defaults.get(id) {
                for (key, value) in default.iter() {
                    if !variant.contains_key(key) {
                        variant.insert(key.clone(), value.clone());
                    }
                }
            }
            let mut ratios = Array::new();
            if let Some(Value::Array(allowed)) = variant.get(&Key::from("allowedAspectRatios")) {
                for (ratio_id, ratio) in allowed.iter() {
                    let disabled = match ratio {
                        Value::Array(ratio) => ratio
                            .get(&Key::from("disabled"))
                            .is_some_and(Value::to_bool),
                        _ => {
                            return Err(Error::engine(
                                "aspect ratios that are no arrays (TypeError)",
                            ));
                        }
                    };
                    if !disabled {
                        let ratio_id = Ratio::prepare_aspect_ratio_id(&crate::form_engine::key_string(ratio_id));
                        ratios.insert(ratio_id.as_str(), ratio.clone());
                    }
                }
            }
            variant.insert("allowedAspectRatios", ratios.clone());
            if variant.get(&Key::from("disabled")).is_some_and(Value::to_bool) {
                continue;
            }
            if ratios.is_empty() {
                return Err(Error::exception(
                    "TYPO3\\CMS\\Backend\\Form\\Exception\\InvalidConfigurationException",
                    1620147893,
                    format!(
                        "Crop variants configuration {} contains no allowed aspect ratios",
                        crate::form_engine::key_string(id)
                    ),
                ));
            }
            if !variant.get(&Key::from("cropArea")).is_some_and(Value::to_bool) {
                variant.insert("cropArea", Area::create_empty().as_array());
            }
            prepared.insert(id.clone(), variant);
        }
        config.insert("cropVariants", prepared);
        if config
            .get(&Key::from("allowedExtensions"))
            .is_none_or(Value::is_null)
        {
            config.insert(
                "allowedExtensions",
                self.fal()?.fal.configuration.graphics.imagefile_ext.as_str(),
            );
        }
        Ok(config)
    }

    /// `OtherLanguageThumbnails`.
    pub(in super::super) fn other_language_thumbnails(
        &self,
        data: &FormData,
    ) -> Result<NodeResult, Error> {
        let mut result = NodeResult::default();
        let field = data.array(&["parameterArray", "fieldConf"]);
        let l10n_display = field
            .get(&Key::from("l10n_display"))
            .map(to_string)
            .unwrap_or_default();
        let crop_variants = match field.at(&["config", "cropVariants"]) {
            Some(Value::Array(variants)) => Value::Array(variants.clone()),
            Some(other) => other.clone(),
            None => {
                let mut variants = Array::new();
                variants.insert("default", Array::new());
                Value::Array(variants)
            }
        };
        let Some(Value::Array(default_row)) = data.at(&["defaultLanguageRow"]).cloned() else {
            return Ok(result);
        };
        let Value::Array(crop_variants) = crop_variants else {
            return Ok(result);
        };
        if crop_variants.is_empty()
            || field.at(&["config", "type"]).map(to_string).as_deref() != Some("imageManipulation")
            || typo3_backend_utility::php::in_list(&l10n_display, "hideDiff")
            || typo3_backend_utility::php::in_list(&l10n_display, "defaultAsReadonly")
        {
            return Ok(result);
        }
        let mut languages = Array::new();
        languages.insert(
            Key::Int(
                default_row
                    .get(&Key::from("sys_language_uid"))
                    .map(to_int)
                    .unwrap_or(0),
            ),
            Value::Array(default_row.clone()),
        );
        if let Some(Value::Array(additional)) = data.at(&["additionalLanguageRows"]) {
            for (key, row) in additional.iter() {
                if !languages.contains_key(key) {
                    languages.insert(key.clone(), row.clone());
                }
            }
        }
        let fal = self.fal()?;
        let mut html = Vec::new();
        for (language, row) in languages.iter() {
            let Value::Array(row) = row else { continue };
            let file_uid = row.get(&Key::from("uid_local")).map(to_int).unwrap_or(0);
            if file_uid == 0 {
                continue;
            }
            let file = match typo3_resource::factory::get_file_object(&fal.fal, file_uid, None) {
                Ok(file) => file,
                Err(error)
                    if error.is(typo3_resource::class::FILE_DOES_NOT_EXIST)
                        || error.is(typo3_resource::class::INVALID_ARGUMENT) =>
                {
                    continue;
                }
                Err(error) => return Err(fal_error(error)),
            };
            let collection = CropVariantCollection::create(
                &row.get(&Key::from("crop")).map(to_string).unwrap_or_default(),
                &crop_variants,
            );
            let mut images = Vec::new();
            for variant in crop_variants.keys() {
                let mut configuration = Array::new();
                configuration.insert("maxWidth", "145");
                configuration.insert("maxHeight", "45");
                configuration.insert(
                    "crop",
                    collection
                        .crop_area(&crate::form_engine::key_string(variant))
                        .make_absolute_based_on_file(&fal.fal, &file)
                        .map_err(fal_error)?
                        .to_value(),
                );
                let url = file
                    .process(&fal.fal, CONTEXT_IMAGE_CROP_SCALE_MASK, &configuration)
                    .map_err(fal_error)?
                    .public_url(&fal.fal)
                    .map_err(fal_error)?
                    .unwrap_or_default();
                if !url.is_empty() {
                    let property = |name: &str| -> Result<String, Error> {
                        Ok(match row.get(&Key::from(name)).filter(|v| !v.is_null()) {
                            Some(value) => to_string(value),
                            None => to_string(&file.property(&fal.fal, name).map_err(fal_error)?),
                        })
                    };
                    images.push(format!(
                        "<img {} />",
                        typo3_backend_utility::php::implode_attributes(&[
                            ("loading".to_string(), "lazy".to_string()),
                            ("src".into(), url),
                            ("alt".into(), property("alternative")?),
                            ("title".into(), property("title")?),
                        ])
                    ));
                }
            }
            if !images.is_empty() {
                let icon = data
                    .at(&[
                        "systemLanguageRows",
                        &to_int(&language.to_value()).to_string(),
                        "flagIconIdentifier",
                    ])
                    .map(to_string)
                    .unwrap_or_else(|| "flags-multiple".into());
                html.push("<div class=\"t3-form-original-language\">".to_string());
                html.push(self.icon_html(&icon)?);
                html.push(images.join("\n"));
                html.push("</div>".into());
            }
        }
        result.html = html.join("\n");
        Ok(result)
    }
}

/// `ImageManipulationElement::checkIfCropVariantsAreEqual()`.
fn crop_variants_are_equal(crop_variants: &Array) -> bool {
    let valid: Vec<Array> = crop_variants
        .values()
        .filter_map(|variant| match variant {
            Value::Array(variant) => Some(variant.clone()),
            _ => None,
        })
        .filter(|variant| {
            !variant
                .get(&Key::from("excludeFromSync"))
                .is_some_and(Value::to_bool)
        })
        .collect();
    if valid.len() <= 1 {
        return true;
    }
    let flattened: Vec<Vec<(String, Value)>> = valid
        .into_iter()
        .map(|mut variant| {
            variant.remove(&Key::from("title"));
            let mut flat = Vec::new();
            flatten_sorted(&variant, "", &mut flat);
            flat
        })
        .collect();
    let first = &flattened[0];
    flattened[1..].iter().all(|variant| {
        variant.len() == first.len()
            && variant.iter().zip(first.iter()).all(|((ka, va), (kb, vb))| {
                ka == kb && typo3_php::compare::identical(va, vb)
            })
    })
}

/// `ArrayUtility::flatten(ArrayUtility::sortByKeyRecursive($array))`.
fn flatten_sorted(array: &Array, prefix: &str, out: &mut Vec<(String, Value)>) {
    let mut entries: Vec<(String, Value)> = array
        .iter()
        .map(|(key, value)| (crate::form_engine::key_string(key), value.clone()))
        .collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    for (key, value) in entries {
        let path = format!("{prefix}{key}");
        match value {
            Value::Array(nested) if !nested.is_empty() => {
                flatten_sorted(&nested, &format!("{path}."), out);
            }
            value => out.push((path, value)),
        }
    }
}
