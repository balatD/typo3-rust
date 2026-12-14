//! `GraphicalFunctions`: scaling, cropping and masking images with GraphicsMagick or ImageMagick,
//! with the exact command lines of TYPO3.

use typo3_php::standard::pathinfo;
use typo3_php::{Array, Value};

use super::command::{self, escape_shell_argument, image_magick_command, image_magick_file};
use super::instructions::{ImageProcessingInstructions, ImageProcessingResult};
use super::{php_int, realpath};
use crate::values::get;
use crate::{Error, Fal};

const ALLOWED_COLOR_SPACE_NAMES: [&str; 26] = [
    "CMY",
    "CMYK",
    "Gray",
    "HCL",
    "HSB",
    "HSL",
    "HWB",
    "Lab",
    "LCH",
    "LMS",
    "Log",
    "Luv",
    "OHTA",
    "Rec601Luma",
    "Rec601YCbCr",
    "Rec709Luma",
    "Rec709YCbCr",
    "RGB",
    "sRGB",
    "Transparent",
    "XYZ",
    "YCbCr",
    "YCC",
    "YIQ",
    "YCbCr",
    "YUV",
];
const WEB_IMAGE_EXT: [&str; 5] = ["gif", "jpg", "jpeg", "png", "webp"];
const BLUR_STEPS: &str = "1x2,2x2,3x2,4x3,5x3,5x4,6x4,7x5,8x5,9x5";
const SHARPEN_STEPS: &str = "1x2,2x2,3x2,2x3,3x3,4x3,3x4,4x4,4x5,5x5";

/// `MathUtility::forceIntegerInRange()`.
pub fn force_integer_in_range(value: i64, min: i64, max: i64, default: i64) -> i64 {
    let value = if default != 0 && value == 0 {
        default
    } else {
        value
    };
    value.clamp(min, max)
}

/// `GraphicalFunctions`, configured from `$GLOBALS['TYPO3_CONF_VARS']['GFX']` of the `Fal`.
pub struct GraphicalFunctions<'f, 'a> {
    fal: &'f Fal<'a>,
    /// `$addFrameSelection`.
    pub add_frame_selection: bool,
    colorspace: String,
    image_file_ext: Vec<String>,
    default_image_preview: Vec<(String, String)>,
    default_image_preview_fallback: String,
    /// `$cmds`: the default parameters by target extension.
    pub cmds: Vec<(&'static str, String)>,
    processor_enabled: bool,
    /// `$filenamePrefix`.
    pub filename_prefix: String,
    /// `$imageMagickConvert_forceFileNameBody`.
    pub force_file_name_body: String,
    /// `$dontCheckForExistingTempFile`.
    pub dont_check_for_existing_temp_file: bool,
    /// `$alternativeOutputKey`.
    pub alternative_output_key: String,
    /// `$IM_commands`: the commands executed, with their output file (or `identify` and its result).
    pub im_commands: Vec<(String, String)>,
    /// `$scalecmd`.
    pub scalecmd: String,
    jpeg_quality: i64,
    webp_quality: i64,
    avif_quality: i64,
}

impl<'f, 'a> GraphicalFunctions<'f, 'a> {
    /// `new GraphicalFunctions()`.
    pub fn new(fal: &'f Fal<'a>) -> Self {
        let graphics = &fal.configuration.graphics;
        let webp_quality = if graphics.webp_quality == "lossless" {
            101
        } else {
            force_integer_in_range(
                php_int(&Value::from(graphics.webp_quality.as_str())),
                1,
                101,
                85,
            )
        };
        let mut functions = GraphicalFunctions {
            fal,
            add_frame_selection: graphics.processor_allow_frame_selection,
            colorspace: Self::colorspace_from_configuration(fal),
            image_file_ext: graphics
                .imagefile_ext
                .split(',')
                .map(|extension| extension.trim().to_string())
                .collect(),
            default_image_preview: Vec::new(),
            default_image_preview_fallback: "png".into(),
            cmds: ["jpg", "jpeg", "gif", "png", "webp", "avif"]
                .into_iter()
                .map(|extension| (extension, String::new()))
                .collect(),
            processor_enabled: graphics.processor_enabled,
            filename_prefix: String::new(),
            force_file_name_body: String::new(),
            dont_check_for_existing_temp_file: false,
            alternative_output_key: String::new(),
            im_commands: Vec::new(),
            scalecmd: "-auto-orient -geometry".into(),
            jpeg_quality: force_integer_in_range(graphics.jpg_quality, 1, 100, 85),
            webp_quality,
            avif_quality: force_integer_in_range(graphics.avif_quality, 1, 100, 85),
        };
        if graphics.processor_effects {
            let sharpen = functions.v5_sharpen(10);
            for (extension, command) in functions.cmds.iter_mut() {
                if matches!(*extension, "jpg" | "jpeg" | "webp" | "avif") {
                    *command = sharpen.clone();
                }
            }
        }
        for (original, processed) in &graphics.image_file_conversion_formats {
            let original = original.trim();
            let processed = processed.trim().to_string();
            if original == "default" {
                functions.default_image_preview_fallback = processed;
            } else {
                match functions
                    .default_image_preview
                    .iter_mut()
                    .find(|(existing, _)| existing == original)
                {
                    Some(entry) => entry.1 = processed,
                    None => functions
                        .default_image_preview
                        .push((original.to_string(), processed)),
                }
            }
        }
        functions
    }

    fn colorspace_from_configuration(fal: &Fal) -> String {
        let graphics = &fal.configuration.graphics;
        if graphics.processor == "ImageMagick" && graphics.processor_colorspace.is_empty() {
            return "sRGB".into();
        }
        if graphics.processor == "GraphicsMagick" && graphics.processor_colorspace.is_empty() {
            return "RGB".into();
        }
        if ALLOWED_COLOR_SPACE_NAMES.contains(&graphics.processor_colorspace.as_str()) {
            graphics.processor_colorspace.clone()
        } else {
            "RGB".into()
        }
    }

    fn steps(steps: &str, factor: i64) -> String {
        let factor = force_integer_in_range((factor as f64 / 10.0).ceil() as i64, 0, 10, 0);
        let list: Vec<&str> = std::iter::once("").chain(steps.split(',')).collect();
        list.get(factor as usize)
            .map_or_else(String::new, |step| step.trim().to_string())
    }

    /// `v5_sharpen($factor)`.
    pub fn v5_sharpen(&self, factor: i64) -> String {
        let step = Self::steps(SHARPEN_STEPS, factor);
        if step.is_empty() || step == "0" {
            String::new()
        } else {
            format!(" -sharpen {step}")
        }
    }

    /// `v5_blur($factor)`.
    pub fn v5_blur(&self, factor: i64) -> String {
        let step = Self::steps(BLUR_STEPS, factor);
        if step.is_empty() || step == "0" {
            String::new()
        } else {
            format!(" -blur {step}")
        }
    }

    /// `randomName()`: a file name in `var/transient/` without extension.
    pub fn random_name(&self) -> Result<String, Error> {
        let directory = format!("{}/transient/", self.fal.var_path());
        self.fal
            .fs()
            .mkdir_deep(&self.fal.configuration, &directory)?;
        Ok(format!(
            "{directory}{}",
            super::md5_hex(self.fal.unique_id("").as_bytes())
        ))
    }

    /// `convert($sourceFile, $targetFileExtension)`.
    pub fn convert(
        &mut self,
        source_file: &str,
        target_file_extension: &str,
    ) -> Result<Option<ImageProcessingResult>, Error> {
        self.resize(
            source_file,
            target_file_extension,
            &Value::from(""),
            &Value::from(""),
            "",
            &Array::new(),
            false,
        )
    }

    /// `resize($sourceFile, $targetFileExtension, $width, $height, $additionalParameters,
    /// $options, $forceCreation)`: the scaled (and cropped) image in `typo3temp/assets/images/`;
    /// `width`/`height` are ints or strings with the `m`/`c` modifiers.
    #[allow(clippy::too_many_arguments)]
    pub fn resize(
        &mut self,
        source_file: &str,
        target_file_extension: &str,
        width: &Value,
        height: &Value,
        additional_parameters: &str,
        options: &Array,
        force_creation: bool,
    ) -> Result<Option<ImageProcessingResult>, Error> {
        if !self.processor_enabled {
            return self.image_dimensions(source_file);
        }
        let Some(info) = self.image_dimensions(source_file)? else {
            return Ok(None);
        };
        let original_extension = info.extension().to_lowercase();
        let mut target = target_file_extension
            .trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
            .to_lowercase();
        if target.is_empty() {
            target = original_extension.clone();
        }
        let mut use_fallback = false;
        if target == "web" {
            if WEB_IMAGE_EXT.contains(&original_extension.as_str())
                || (original_extension == "avif" && self.avif_support_available())
            {
                target = original_extension.clone();
            } else {
                use_fallback = true;
            }
        } else if (target == "avif" && !self.avif_support_available())
            || (target == "webp" && !self.webp_support_available())
        {
            use_fallback = true;
        }
        if use_fallback {
            target = self.determine_default_processing_file_extension(&original_extension);
        }
        if !self.image_file_ext.contains(&target) {
            return Ok(None);
        }
        let additional = additional_parameters
            .trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
            .to_string();
        let frame = if self.add_frame_selection
            && get(options, "frame").is_some_and(|frame| !frame.is_null())
        {
            php_int(get(options, "frame").unwrap_or(&Value::Null))
        } else {
            0
        };
        let instructions = ImageProcessingInstructions::from_crop_scale_values(
            info.width(),
            info.height(),
            width,
            height,
            options,
            self.fal.configuration.graphics.processor_allow_upscaling,
        )?;
        let original_width = if info.width() != 0 {
            Value::Int(info.width())
        } else {
            width.clone()
        };
        let original_height = if info.height() != 0 {
            Value::Int(info.height())
        } else {
            height.clone()
        };
        let no_scale_option = get(options, "noScale").is_some_and(Value::to_bool);
        let no_scale = (!original_width.to_bool() && !original_height.to_bool())
            || (instructions.width == info.width() && instructions.height == info.height())
            || no_scale_option;
        let additional_truthy = !additional.is_empty() && additional != "0";
        if no_scale
            && instructions.crop_area.is_none()
            && !additional_truthy
            && frame == 0
            && target == original_extension
            && !force_creation
        {
            if no_scale_option {
                return Ok(Some(ImageProcessingResult::new(
                    source_file,
                    instructions.width,
                    instructions.height,
                )));
            }
            return Ok(Some(info));
        }
        let mut command = String::new();
        if let Some(crop) = instructions.crop_area {
            let round = |value: f64| {
                typo3_php::php::float_to_int(typo3_php::format::round(
                    value,
                    0,
                    typo3_php::format::RoundingMode::HalfUp,
                ))
            };
            command.push_str(&format!(
                " -crop {}x{}+{}+{}! +repage ",
                round(crop.width()),
                round(crop.height()),
                round(crop.offset_left()),
                round(crop.offset_top())
            ));
        }
        if get(options, "sample").is_some_and(Value::to_bool) {
            command.push_str("-auto-orient -sample");
        } else {
            command.push_str(&self.scalecmd);
        }
        command.push_str(&format!(" {}x{}!", instructions.width, instructions.height));
        let additional = self.modify_strip_profile_parameters(&additional, options);
        if !additional.is_empty() && additional != "0" {
            command.push(' ');
            command.push_str(&additional);
        } else if let Some((_, default)) =
            self.cmds.iter().find(|(extension, _)| *extension == target)
        {
            command.push_str(default);
        }
        if !command.contains("-quality") && (target == "jpg" || target == "jpeg") {
            command.push_str(&format!(" -quality {}", self.jpeg_quality));
        }
        if target == "webp" && !command.contains("-quality") && !command.contains("webp:lossless") {
            if self.webp_quality == 101 {
                command.push_str(" -define webp:lossless=true");
            } else {
                command.push_str(&format!(" -quality {}", self.webp_quality));
            }
        }
        if target == "avif" && !command.contains("-quality") {
            command.push_str(&format!(" -quality {}", self.avif_quality));
        }
        if !command.contains("-colorspace") {
            command.push_str(&format!(
                " -colorspace {}",
                escape_shell_argument(&self.colorspace)
            ));
        }
        let crop_string = instructions
            .crop_area
            .map_or_else(String::new, |area| area.to_php_string());
        let mut output_name =
            if !self.alternative_output_key.is_empty() && self.alternative_output_key != "0" {
                super::md5_hex(
                    format!(
                        "{command}{crop_string}{}{}[{frame}]",
                        typo3_php::standard::basename(source_file),
                        self.alternative_output_key
                    )
                    .as_bytes(),
                )
            } else {
                let mtime = self
                    .fal
                    .fs()
                    .mtime(source_file)
                    .map_or_else(String::new, |mtime| mtime.to_string());
                super::md5_hex(
                    format!("{command}{crop_string}{source_file}{mtime}[{frame}]").as_bytes(),
                )
            };
        if !self.force_file_name_body.is_empty() && self.force_file_name_body != "0" {
            output_name = std::mem::take(&mut self.force_file_name_body);
        }
        let directory = format!("{}/typo3temp/assets/images/", self.fal.public_path());
        self.fal
            .fs()
            .mkdir_deep(&self.fal.configuration, &directory)?;
        let output = format!("{directory}{}{output_name}.{target}", self.filename_prefix);
        let fs = self.fal.fs();
        if self.dont_check_for_existing_temp_file || !fs.file_exists(&output) {
            let temporary = self.temporary_output_path(&output);
            self.image_magick_exec(source_file, &temporary, &command, frame)?;
            if fs.file_exists(&temporary) {
                fs.rename(&temporary, &output);
            }
        }
        if fs.file_exists(&output) {
            if !additional.is_empty() && additional != "0" {
                return self.image_dimensions(&output);
            }
            return Ok(Some(ImageProcessingResult::new(
                &output,
                instructions.width,
                instructions.height,
            )));
        }
        Ok(None)
    }

    /// `imageMagickConvert()`: `resize()` as legacy array (`[width, height, extension, file]`).
    #[allow(clippy::too_many_arguments)]
    pub fn image_magick_convert(
        &mut self,
        image_file: &str,
        target_file_extension: &str,
        width: &Value,
        height: &Value,
        parameters: &str,
        frame: &Value,
        options: &Array,
        must_create: bool,
    ) -> Result<Option<Array>, Error> {
        let mut options = options.clone();
        if !matches!(frame, Value::String(text) if text.is_empty()) {
            options.insert("frame", php_int(frame));
        }
        let result = self.resize(
            image_file,
            target_file_extension,
            width,
            height,
            parameters,
            &options,
            must_create,
        )?;
        Ok(result.map(|result| result.to_legacy_array()))
    }

    /// `mask($inputFile, $outputFile, $maskImage, $maskBackgroundImage, $params, $options)`.
    pub fn mask(
        &mut self,
        input_file: &str,
        output_file: &str,
        mask_image: &str,
        mask_background_image: &str,
        params: &str,
        options: &Array,
    ) -> Result<(), Error> {
        let params = self.modify_strip_profile_parameters(params, options);
        let temporary = self.random_name()?;
        let intermediate_mask = format!("{temporary}_mask.png");
        self.image_magick_exec(mask_image, &intermediate_mask, &params, 0)?;
        let intermediate_background = format!("{temporary}_bgImg.miff");
        self.image_magick_exec(mask_background_image, &intermediate_background, &params, 0)?;
        self.combine_exec(
            &intermediate_background,
            input_file,
            &intermediate_mask,
            output_file,
        )?;
        self.fal.fs().unlink(&intermediate_mask);
        self.fal.fs().unlink(&intermediate_background);
        Ok(())
    }

    /// `getImageDimensions($imageFile, true)`: `None` for missing files, extensions that are no
    /// images and images without width.
    pub fn image_dimensions(
        &mut self,
        image_file: &str,
    ) -> Result<Option<ImageProcessingResult>, Error> {
        let extension = image_file
            .rfind('.')
            .map_or(image_file, |position| &image_file[position + 1..])
            .to_lowercase();
        if !self.fal.fs().file_exists(image_file) {
            return Ok(None);
        }
        if !self.image_file_ext.contains(&extension) && extension != "svg" {
            return Ok(None);
        }
        if !self.fal.fs().is_file(image_file) {
            return Ok(None);
        }
        let (width, height) = crate::image_info::dimensions_with(self, image_file)?;
        if width == 0 {
            return Ok(None);
        }
        let path = realpath(self.fal, image_file).unwrap_or_default();
        Ok(Some(ImageProcessingResult::new(&path, width, height)))
    }

    /// `getImageDimensions($imageFile)`: the legacy array.
    pub fn image_dimensions_array(&mut self, image_file: &str) -> Result<Option<Array>, Error> {
        Ok(self
            .image_dimensions(image_file)?
            .map(|result| result.to_legacy_array()))
    }

    /// `imageMagickIdentify($imagefile)`: `[width, height, extension, file, type]` as strings.
    pub fn image_magick_identify(
        &mut self,
        image_file: &str,
    ) -> Result<Option<[String; 5]>, Error> {
        if !self.processor_enabled {
            return Ok(None);
        }
        let result = self.execute_identify_command(image_file)?;
        Ok(parse_identify_result(result.as_deref(), image_file))
    }

    /// `executeIdentifyCommandForImageFile()`: the last line of the output of `identify`.
    pub fn execute_identify_command(&mut self, image_file: &str) -> Result<Option<String>, Error> {
        let frame = self.add_frame_selection.then_some(0);
        let file = image_magick_file(self.fal, image_file, frame)?;
        let command = image_magick_command(
            &self.fal.configuration.graphics,
            "identify",
            &format!("-format \"%w %h %e %m\" {file}"),
            "",
        );
        let executed = command::exec(self.fal, &command);
        let result = if executed.last_line.is_some() {
            executed.output.last().cloned()
        } else {
            None
        };
        self.im_commands.push(("identify".into(), command));
        Ok(result)
    }

    /// `imageMagickExec($input, $output, $params, $frame)`: `convert`; the return value of
    /// `CommandUtility::exec()`.
    pub fn image_magick_exec(
        &mut self,
        input: &str,
        output: &str,
        params: &str,
        frame: i64,
    ) -> Result<Option<String>, Error> {
        if !self.processor_enabled {
            return Ok(Some(String::new()));
        }
        let frame = self.add_frame_selection.then_some(frame);
        let parameters = format!(
            "{params} {} {}",
            image_magick_file(self.fal, input, frame)?,
            escape_shell_argument(output)
        );
        let command =
            image_magick_command(&self.fal.configuration.graphics, "convert", &parameters, "");
        self.im_commands.push((output.to_string(), command.clone()));
        let result = command::exec(self.fal, &command);
        self.fal
            .fs()
            .fix_permissions(&self.fal.configuration, output, false);
        Ok(result.last_line)
    }

    /// `combineExec($input, $overlay, $mask, $output)`: `composite`.
    pub fn combine_exec(
        &mut self,
        input: &str,
        overlay: &str,
        mask: &str,
        output: &str,
    ) -> Result<Option<String>, Error> {
        if !self.processor_enabled {
            return Ok(Some(String::new()));
        }
        let the_mask = format!("{}.png", self.random_name()?);
        let no_alpha = if self.fal.configuration.graphics.processor == "ImageMagick" {
            " -alpha off "
        } else {
            " +matte "
        };
        self.image_magick_exec(mask, &the_mask, &format!("-colorspace GRAY{no_alpha}"), 0)?;
        let temporary = self.temporary_output_path(output);
        let parameters = format!(
            "-compose over -quality {}{no_alpha}{} {} {} {}",
            self.jpeg_quality,
            image_magick_file(self.fal, input, None)?,
            image_magick_file(self.fal, overlay, None)?,
            image_magick_file(self.fal, &the_mask, None)?,
            escape_shell_argument(&temporary)
        );
        let command =
            image_magick_command(&self.fal.configuration.graphics, "combine", &parameters, "");
        self.im_commands.push((output.to_string(), command.clone()));
        let result = command::exec(self.fal, &command);
        let fs = self.fal.fs();
        if fs.file_exists(&temporary) {
            fs.rename(&temporary, output);
        }
        fs.fix_permissions(&self.fal.configuration, output, false);
        if fs.is_file(&the_mask) {
            fs.unlink(&the_mask);
        }
        Ok(result.last_line)
    }

    /// `temporaryOutputPath($output)`: a unique path next to the output with its extension.
    pub fn temporary_output_path(&self, output: &str) -> String {
        let info = pathinfo(output);
        let mut name = format!("{}.{}.tmp", info.filename, uniqid_more_entropy(self.fal));
        if let Some(extension) = info.extension.filter(|extension| !extension.is_empty()) {
            name.push('.');
            name.push_str(&extension);
        }
        match info.dirname.as_deref() {
            Some(".") | None => name,
            Some(directory) => format!("{directory}/{name}"),
        }
    }

    /// `modifyImageMagickStripProfileParameters($parameters, $options)`.
    fn modify_strip_profile_parameters(&self, parameters: &str, options: &Array) -> String {
        let Some(strip) = get(options, "stripProfile").filter(|value| !value.is_null()) else {
            return parameters.to_string();
        };
        let strip_command = command::strip_color_profile_command(&self.fal.configuration.graphics);
        if strip.to_bool() && !strip_command.is_empty() {
            return format!("{strip_command} {parameters}");
        }
        format!("{parameters}###SkipStripProfile###")
    }

    /// `determineDefaultProcessingFileExtension($originalFileExtension)`.
    pub fn determine_default_processing_file_extension(
        &self,
        original_file_extension: &str,
    ) -> String {
        if self
            .fal
            .configuration
            .graphics
            .image_file_conversion_formats
            .is_empty()
            || original_file_extension.is_empty()
        {
            return self.default_image_preview_fallback.clone();
        }
        let original = original_file_extension.to_lowercase();
        self.default_image_preview
            .iter()
            .find(|(extension, _)| *extension == original)
            .map_or_else(
                || self.default_image_preview_fallback.clone(),
                |(_, processed)| processed.clone(),
            )
    }

    pub fn is_processing_enabled(&self) -> bool {
        self.processor_enabled
    }

    pub fn webp_support_available(&mut self) -> bool {
        self.is_convert_support_available_for_format("WEBP")
    }

    pub fn avif_support_available(&mut self) -> bool {
        self.is_convert_support_available_for_format("AVIF")
    }

    /// `isConvertSupportAvailableForFormat()`: whether `convert -list format` lists it as `rw`.
    pub fn is_convert_support_available_for_format(&mut self, format: &str) -> bool {
        let command = image_magick_command(
            &self.fal.configuration.graphics,
            "convert",
            "-list format",
            "",
        );
        let executed = command::exec(self.fal, &command);
        self.im_commands.push((String::new(), command));
        executed.output.iter().any(|line| {
            let line = line.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B']);
            line.starts_with(format) && line.contains(" rw")
        })
    }

    /// The `Fal` the functions work with.
    pub fn fal(&self) -> &'f Fal<'a> {
        self.fal
    }

    pub fn image_file_ext(&self) -> &[String] {
        &self.image_file_ext
    }

    pub fn set_image_file_ext(&mut self, extensions: Vec<String>) {
        self.image_file_ext = extensions;
    }
}

/// The result of `imageMagickIdentify()` for the output of `identify -format "%w %h %e %m"`.
pub fn parse_identify_result(result: Option<&str>, image_file: &str) -> Option<[String; 5]> {
    let result = result.filter(|result| !result.is_empty() && *result != "0")?;
    let parts: Vec<&str> = result.split(' ').collect();
    let part = |index: usize| parts.get(index).copied().unwrap_or("").to_string();
    let (width, height) = (part(0), part(1));
    if php_int(&Value::from(width.as_str())) != 0 && php_int(&Value::from(height.as_str())) != 0 {
        return Some([
            width,
            height,
            part(2).to_lowercase(),
            image_file.to_string(),
            part(3).to_lowercase(),
        ]);
    }
    None
}

/// `uniqid('', true)`: 13 hex digits of the time and a random float below 10 with 8 decimals.
fn uniqid_more_entropy(fal: &Fal) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let hash = super::md5_hex(format!("{}{}", fal.unique_id(""), now.as_nanos()).as_bytes());
    let random = u64::from_str_radix(&hash[..15], 16).unwrap_or(0) % 1_000_000_000;
    format!(
        "{:08x}{:05x}{}.{:08}",
        now.as_secs(),
        now.subsec_micros(),
        random / 100_000_000,
        random % 100_000_000
    )
}
