//! The validators of uploaded files. They take an uploaded file or an object storage of them.

use typo3_php::standard::pathinfo;
use typo3_php::string::{ENT_DEFAULT, htmlspecialchars, mb_strtolower};
use typo3_php::{Array, Key, Value, Warnings, pcre, php};
use typo3_resource::{Fal, UploadedFile, image_info, mime};

use super::simple::int;
use super::{AbstractValidator, SupportedOption, Validation, invalid_options};
use crate::domain_object;
use crate::persistence::ObjectStorage;
use crate::property::file_upload::uploaded_file;
use crate::{Error, Result};

/// `ensureFileUploadTypes()`: the files with the property their errors belong to, "" for a
/// single file.
fn files_of(value: &Value) -> Result<Vec<(String, UploadedFile)>> {
    if let Some(file) = uploaded_file(value) {
        return Ok(vec![(String::new(), file.clone())]);
    }
    let Some(storage) = ObjectStorage::from_value(value) else {
        return Err(Error::new(
            "InvalidArgumentException",
            1712057926,
            "Value to validate must be a TYPO3\\CMS\\Core\\Http\\UploadedFile",
        ));
    };
    storage
        .to_vec()?
        .iter()
        .enumerate()
        .map(|(index, file)| match uploaded_file(file) {
            Some(file) => Ok((index.to_string(), file.clone())),
            None => Err(Error::new(
                "InvalidArgumentException",
                1722763902,
                "Value to validate must be an ObjectStorage of TYPO3\\CMS\\Core\\Http\\UploadedFile",
            )),
        })
        .collect()
}

/// `addErrorForProperty()` or `addError()`.
fn add_error(validation: &Validation, property: &str, message: String, code: i64) {
    let result = validation.result.for_property(property);
    result.add_error(crate::error::Message::validation_error(message, code));
}

fn message_options(names: &[&'static str]) -> Vec<SupportedOption> {
    names
        .iter()
        .map(|name| SupportedOption::new(name, Value::Null))
        .collect()
}

fn extension(file: &UploadedFile) -> String {
    pathinfo(&file.client_filename)
        .extension
        .unwrap_or_default()
}

/// `FileInfo::getMimeType()` of the uploaded file, `None` where it is `false`.
fn mime_type(fal: &Fal, file: &UploadedFile) -> Result<Option<String>> {
    Ok(mime::file_info_mime_type(fal, &file.temporary_path, "")?)
}

fn strings(value: &Value) -> Result<Vec<String>> {
    let Value::Array(array) = value else {
        return Ok(Vec::new());
    };
    array
        .values()
        .map(|value| Ok(String::from_utf8_lossy(&domain_object::string(value)?).into_owned()))
        .collect()
}

fn arguments<const N: usize>(values: [&str; N]) -> Array {
    values.into_iter().collect()
}

/// The extension of the client file name has to belong to the type of the content.
pub(super) struct FileExtensionMimeTypeConsistency;

impl AbstractValidator for FileExtensionMimeTypeConsistency {
    fn supported_options(&self) -> Vec<SupportedOption> {
        message_options(&["notAllowedMessage"])
    }

    fn is_valid(&self, value: &Value, validation: &Validation) -> Result<()> {
        let files = validation.extbase.services().files()?;
        let fal = files.fal();
        for (property, file) in files_of(value)? {
            let mime_type = mime_type(&fal, &file)?;
            let extension = extension(&file);
            let assumed = mime::mime_types_for_file_extension(&extension);
            if mime_type.as_deref() == Some("") || assumed.is_empty() {
                continue;
            }
            let mime_type = mime_type.unwrap_or_default();
            let compatible = mime::compatible_mime_type(&fal, &mime_type, &extension);
            if !assumed.contains(&mime_type) && !compatible.is_some_and(|m| assumed.contains(&m)) {
                // Upstream ignores the option for the message.
                let message = validation.translate(
                    "LLL:EXT:extbase/Resources/Private/Language/locallang.xlf:validation.fileextensionmimetypeconsistency.notallowed",
                    "",
                    &arguments([&mime_type, &extension]),
                )?;
                add_error(validation, &property, message, 1754045716);
            }
        }
        Ok(())
    }
}

/// The extension of the client file name has to be in a list.
pub(super) struct FileExtension;

impl AbstractValidator for FileExtension {
    fn supported_options(&self) -> Vec<SupportedOption> {
        message_options(&[
            "allowedFileExtensions",
            "useStorageDefaults",
            "notAllowedMessage",
        ])
    }

    fn is_valid(&self, value: &Value, validation: &Validation) -> Result<()> {
        let files = files_of(value)?;
        let mut allowed = strings(validation.option("allowedFileExtensions"))?;
        let use_defaults = validation.option("useStorageDefaults").to_bool();
        if allowed.is_empty() && !use_defaults {
            return Err(invalid_options(
                1754043328,
                "Either the option \"allowedFileExtensions\" must be an array with at least one item, or the option \"useStorageDefaults\" must be enabled.",
            ));
        }
        if use_defaults {
            let variables = validation.extbase.services().configuration_variables();
            if let Some(Value::Array(sys)) = variables.get(&Key::from("SYS")) {
                for name in ["textfile_ext", "mediafile_ext", "miscfile_ext"] {
                    let list = sys.get(&Key::from(name)).and_then(Value::as_str);
                    let list = typo3_core::php::trim_explode(",", list.unwrap_or_default(), true);
                    allowed.extend(list.into_iter().map(str::to_owned));
                }
            }
        }
        let lower = |text: &str| mb_strtolower(text.as_bytes());
        for (property, file) in files {
            let extension = extension(&file);
            if !allowed.iter().any(|a| lower(a) == lower(&extension)) {
                let message = validation.message(
                    "notAllowedMessage",
                    "validation.fileextension.notallowed",
                    &arguments([&extension]),
                )?;
                add_error(validation, &property, message, 1754043401);
            }
        }
        Ok(())
    }
}

/// The client file name must not match `BE/fileDenyPattern`.
pub(super) struct FileName;

impl AbstractValidator for FileName {
    fn supported_options(&self) -> Vec<SupportedOption> {
        message_options(&["message"])
    }

    fn is_valid(&self, value: &Value, validation: &Validation) -> Result<()> {
        let files = validation.extbase.services().files()?;
        let names = typo3_resource::file_name_validator(&files.fal());
        for (property, file) in files_of(value)? {
            if !names.is_valid(&file.client_filename) {
                let label = "validation.denyphpupload.notallowed";
                let message = validation.message("message", label, &Array::new())?;
                add_error(validation, &property, message, 1711367029);
            }
        }
        Ok(())
    }
}

pub(super) struct FileSize;

/// `GeneralUtility::getBytesFromSizeMeasurement()`.
fn bytes_from_size(measurement: &str) -> i64 {
    let mut bytes = php::strtod(measurement.as_bytes()).0;
    let unit = |letter: char| {
        measurement
            .to_ascii_uppercase()
            .find(letter)
            .is_some_and(|position| position > 0)
    };
    if unit('G') {
        bytes *= 1024.0 * 1024.0 * 1024.0;
    } else if unit('M') {
        bytes *= 1024.0 * 1024.0;
    } else if unit('K') {
        bytes *= 1024.0;
    }
    bytes as i64
}

/// `GeneralUtility::formatSize()` in the C locale.
pub fn format_size(size: i64, labels: &str) -> String {
    let (base, labels) = match labels {
        "" | "iec" => (1024f64, " | Ki| Mi| Gi| Ti| Pi| Ei| Zi| Yi".to_owned()),
        "si" => (1000f64, " | k| M| G| T| P| E| Z| Y".to_owned()),
        labels => (1024f64, labels.replace('"', "")),
    };
    let labels: Vec<&str> = labels.split('|').collect();
    let size = size.max(0) as f64;
    let mut multiplier = ((if size > 0.0 { size.ln() } else { 0.0 }) / base.ln()).floor();
    if size / base.powf(multiplier) > base * 0.9 {
        multiplier += 1.0;
    }
    let multiplier = multiplier.min((labels.len() - 1) as f64);
    let units = size / base.powf(multiplier);
    let decimals = if multiplier > 0.0 && units < 20.0 {
        2
    } else {
        0
    };
    let number = typo3_php::format::number_format(units, decimals, b".", b"");
    format!(
        "{}{}",
        String::from_utf8_lossy(&number),
        labels[multiplier as usize]
    )
}

impl AbstractValidator for FileSize {
    fn supported_options(&self) -> Vec<SupportedOption> {
        let mut options = vec![
            SupportedOption::new("minimum", "0B"),
            SupportedOption::new("maximum", format!("{}B", i64::MAX)),
            SupportedOption::new("byteSizeUnits", " Bytes| Kilobyte| Megabyte| Gigabyte"),
        ];
        options.extend(message_options(&["lessMessage", "exceedMessage"]));
        options
    }

    fn is_valid(&self, value: &Value, validation: &Validation) -> Result<()> {
        let files = files_of(value)?;
        let size = |name: &str, code: i64| -> Result<i64> {
            let measurement = domain_object::string(validation.option(name))?;
            match pcre::preg_match(b"/^(\\d*\\.?\\d+)(B|K|M|G)$/i", &measurement) {
                Ok(Some(_)) => {}
                _ => {
                    return Err(invalid_options(
                        code,
                        format!(
                            "The option \"{name}\" has an invalid format. Valid formats are something like this: \"10B|K|M|G\"."
                        ),
                    ));
                }
            }
            Ok(bytes_from_size(&String::from_utf8_lossy(&measurement)))
        };
        let minimum = size("minimum", 1708595605)?;
        let maximum = size("maximum", 1708595606)?;
        let units = domain_object::string(validation.option("byteSizeUnits"))?;
        let units = htmlspecialchars(
            &units,
            ENT_DEFAULT,
            b"UTF-8",
            true,
            &mut Warnings(&mut Vec::new()),
        );
        let units = String::from_utf8_lossy(&units);
        let provider = validation.extbase.services().files()?;
        for (property, file) in files {
            let size = image_info::size(&provider.fal(), &file.temporary_path);
            if size < minimum {
                let message = validation.message(
                    "lessMessage",
                    "validation.filesize.less",
                    &arguments([&format_size(minimum, &units)]),
                )?;
                add_error(validation, &property, message, 1708595754);
            }
            if size > maximum {
                let message = validation.message(
                    "exceedMessage",
                    "validation.filesize.exceed",
                    &arguments([&format_size(maximum, &units)]),
                )?;
                add_error(validation, &property, message, 1708595755);
            }
        }
        Ok(())
    }
}

pub(super) struct ImageDimensions;

impl AbstractValidator for ImageDimensions {
    fn supported_options(&self) -> Vec<SupportedOption> {
        let mut options = vec![
            SupportedOption::new("width", Value::Null),
            SupportedOption::new("height", Value::Null),
            SupportedOption::new("minWidth", 0),
            SupportedOption::new("maxWidth", i64::MAX),
            SupportedOption::new("minHeight", 0),
            SupportedOption::new("maxHeight", i64::MAX),
        ];
        options.extend(message_options(&[
            "heightMessage",
            "widthMessage",
            "minWidthMessage",
            "maxWidthMessage",
            "minHeightMessage",
            "maxHeightMessage",
        ]));
        options
    }

    /// Files without recognizable dimensions are accepted.
    fn is_valid(&self, value: &Value, validation: &Validation) -> Result<()> {
        let files = files_of(value)?;
        let option = |name: &str| int(validation.option(name));
        for (minimum, maximum, code) in [
            ("minWidth", "maxWidth", 1716008127),
            ("minHeight", "maxHeight", 1716008128),
        ] {
            if option(minimum) > option(maximum) {
                return Err(invalid_options(
                    code,
                    format!("The option \"{minimum}\" must not be greater than \"{maximum}\""),
                ));
            }
        }
        let provider = validation.extbase.services().files()?;
        for (property, file) in files {
            let (width, height) = image_info::dimensions(&provider.fal(), &file.temporary_path)?;
            if width == 0 || height == 0 {
                continue;
            }
            let is_set = |name: &str| !validation.option(name).is_null();
            let checks = [
                (
                    is_set("width") && option("width") != width,
                    "width",
                    1715964040,
                ),
                (
                    is_set("height") && option("height") != height,
                    "height",
                    1715964041,
                ),
                (option("minWidth") > width, "minWidth", 1715964042),
                (option("minHeight") > height, "minHeight", 1715964043),
                (option("maxWidth") < width, "maxWidth", 1715964044),
                (option("maxHeight") < height, "maxHeight", 1715964045),
            ];
            for (_, name, code) in checks.into_iter().filter(|(failed, _, _)| *failed) {
                let message = validation.message(
                    &format!("{name}Message"),
                    &format!(
                        "validation.imagedimensions.{}.notvalid",
                        name.to_ascii_lowercase()
                    ),
                    &[validation.option(name).clone()].into_iter().collect(),
                )?;
                add_error(validation, &property, message, code);
            }
        }
        Ok(())
    }
}

/// The type of the content has to be in a list, and the extension has to belong to one of these
/// types.
pub(super) struct MimeType;

impl AbstractValidator for MimeType {
    fn supported_options(&self) -> Vec<SupportedOption> {
        let mut options = vec![
            SupportedOption::new("allowedMimeTypes", Value::Null).required(),
            SupportedOption::new("ignoreFileExtensionCheck", false),
        ];
        options.extend(message_options(&[
            "notAllowedMessage",
            "invalidExtensionMessage",
        ]));
        options
    }

    fn is_valid(&self, value: &Value, validation: &Validation) -> Result<()> {
        let files = files_of(value)?;
        let allowed = strings(validation.option("allowedMimeTypes"))?;
        if allowed.is_empty() {
            return Err(invalid_options(
                1708526223,
                "The option \"allowedMimeTypes\" must be an array with at least one item.",
            ));
        }
        let ignore_extension = validation.option("ignoreFileExtensionCheck").to_bool();
        let provider = validation.extbase.services().files()?;
        for (property, file) in files {
            let mime_type = mime_type(&provider.fal(), &file)?;
            if !mime_type
                .as_ref()
                .is_some_and(|mime| allowed.contains(mime))
            {
                let message = validation.message(
                    "notAllowedMessage",
                    "validation.mimetype.notallowed",
                    &arguments([&mime_type.unwrap_or_default()]),
                )?;
                add_error(validation, &property, message, 1708538973);
            }
            // Of several files, an error of one spares the following ones the check.
            if ignore_extension || validation.result.has_errors() {
                continue;
            }
            let extension = extension(&file);
            let assumed = mime::mime_types_for_file_extension(&extension);
            if !assumed.iter().any(|mime| allowed.contains(mime)) {
                let message = validation.message(
                    "invalidExtensionMessage",
                    "validation.mimetype.invalidextension",
                    &arguments([&extension]),
                )?;
                add_error(validation, &property, message, 1718469466);
            }
        }
        Ok(())
    }
}
