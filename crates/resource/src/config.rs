//! The parts of `$GLOBALS['TYPO3_CONF_VARS']` FAL reads.

use typo3_core::path::DEFAULT_FILE_DENY_PATTERN;

/// `$GLOBALS['TYPO3_CONF_VARS']['GFX']` as image processing reads it, with the defaults of
/// `DefaultConfiguration.php`.
#[derive(Debug, Clone)]
pub struct Graphics {
    pub thumbnails: bool,
    pub imagefile_ext: String,
    /// `imageFileConversionFormats`: extension of the original → extension of processed files,
    /// `default` for all others (entries that are no strings are left out).
    pub image_file_conversion_formats: Vec<(String, String)>,
    pub processor_enabled: bool,
    /// Where TYPO3 expects `gm`/`convert`/`identify`/`composite`; part of the command lines.
    pub processor_path: String,
    /// `GraphicsMagick` or `ImageMagick`.
    pub processor: String,
    pub processor_effects: bool,
    pub processor_allow_upscaling: bool,
    pub processor_allow_frame_selection: bool,
    pub processor_strip_color_profile_by_default: bool,
    pub processor_strip_color_profile_parameters: Vec<String>,
    /// The legacy `processor_stripColorProfileCommand`, which wins over the parameters if set.
    pub processor_strip_color_profile_command: Option<String>,
    pub processor_colorspace: String,
    pub processor_interlace: String,
    /// `(int)` of the configured value.
    pub jpg_quality: i64,
    /// A number or `lossless`.
    pub webp_quality: String,
    /// `(int)` of the configured value.
    pub avif_quality: i64,
    /// Where the binaries live on this host, replacing `processor_path` when the commands run
    /// (the command lines keep `processor_path`).
    pub host_binary_path: Option<String>,
}

impl Default for Graphics {
    fn default() -> Self {
        Self {
            thumbnails: true,
            imagefile_ext: "gif,jpg,jpeg,tif,tiff,bmp,pcx,tga,png,pdf,ai,svg,webp,avif".into(),
            image_file_conversion_formats: [
                ("jpg", "jpg"),
                ("jpeg", "jpeg"),
                ("gif", "gif"),
                ("png", "png"),
                ("svg", "svg"),
                ("webp", "webp"),
                ("default", "png"),
            ]
            .into_iter()
            .map(|(from, to)| (from.to_string(), to.to_string()))
            .collect(),
            processor_enabled: true,
            processor_path: "/usr/bin/".into(),
            processor: "ImageMagick".into(),
            processor_effects: false,
            processor_allow_upscaling: true,
            processor_allow_frame_selection: true,
            processor_strip_color_profile_by_default: true,
            processor_strip_color_profile_parameters: vec!["+profile".into(), "*".into()],
            processor_strip_color_profile_command: None,
            processor_colorspace: String::new(),
            processor_interlace: "None".into(),
            jpg_quality: 85,
            webp_quality: "85".into(),
            avif_quality: 85,
            host_binary_path: None,
        }
    }
}

impl Graphics {
    /// The configuration of `$GLOBALS['TYPO3_CONF_VARS']['GFX']`; keys it lacks keep their default.
    pub fn from_gfx(gfx: &typo3_php::Array) -> Graphics {
        use typo3_php::Value;
        let mut graphics = Graphics::default();
        let get = |name: &str| {
            gfx.get(&typo3_php::Key::from(name))
                .filter(|value| !value.is_null())
        };
        let string = |name: &str| get(name).map(crate::values::string);
        let flag = |name: &str| get(name).map(Value::to_bool);
        let int = |name: &str| get(name).map(crate::values::int);
        if let Some(value) = flag("thumbnails") {
            graphics.thumbnails = value;
        }
        if let Some(value) = string("imagefile_ext") {
            graphics.imagefile_ext = value;
        }
        if let Some(value) = get("imageFileConversionFormats") {
            graphics.image_file_conversion_formats = match value {
                Value::Array(formats) => formats
                    .iter()
                    .filter_map(|(key, value)| match value {
                        Value::String(_) => {
                            Some((crate::values::key_string(key), crate::values::string(value)))
                        }
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            };
        }
        if let Some(value) = flag("processor_enabled") {
            graphics.processor_enabled = value;
        }
        if let Some(value) = string("processor_path") {
            graphics.processor_path = value;
        }
        if let Some(value) = string("processor") {
            graphics.processor = value;
        }
        if let Some(value) = flag("processor_effects") {
            graphics.processor_effects = value;
        }
        if let Some(value) = flag("processor_allowUpscaling") {
            graphics.processor_allow_upscaling = value;
        }
        if let Some(value) = flag("processor_allowFrameSelection") {
            graphics.processor_allow_frame_selection = value;
        }
        if let Some(value) = flag("processor_stripColorProfileByDefault") {
            graphics.processor_strip_color_profile_by_default = value;
        }
        if let Some(Value::Array(parameters)) = get("processor_stripColorProfileParameters") {
            graphics.processor_strip_color_profile_parameters =
                parameters.values().map(crate::values::string).collect();
        }
        graphics.processor_strip_color_profile_command =
            string("processor_stripColorProfileCommand");
        if let Some(value) = string("processor_colorspace") {
            graphics.processor_colorspace = value;
        }
        if let Some(value) = string("processor_interlace") {
            graphics.processor_interlace = value;
        }
        if let Some(value) = int("jpg_quality") {
            graphics.jpg_quality = value;
        }
        if let Some(value) = string("webp_quality") {
            graphics.webp_quality = value;
        }
        if let Some(value) = int("avif_quality") {
            graphics.avif_quality = value;
        }
        graphics
    }
}

#[derive(Debug, Clone)]
pub struct Configuration {
    /// `BE/fileDenyPattern`.
    pub file_deny_pattern: String,
    /// `SYS/fileCreateMask`.
    pub file_create_mask: String,
    /// `SYS/folderCreateMask`.
    pub folder_create_mask: String,
    /// `SYS/createGroup`.
    pub create_group: String,
    /// `SYS/UTF8filesystem`.
    pub utf8_filesystem: bool,
    /// `BE/fileadminDir`.
    pub fileadmin_dir: String,
    /// `BE/lockRootPath`.
    pub lock_root_paths: Vec<String>,
    /// `GeneralUtility::getMaxUploadFileSize()` in kilobytes (PHP's upload limits).
    pub max_upload_file_size: i64,
    pub textfile_ext: String,
    pub mediafile_ext: String,
    pub miscfile_ext: String,
    /// `SYS/FileInfo/fileExtensionToMimeType`.
    pub file_extension_to_mime_type: Vec<(String, String)>,
    /// `SYS/FileInfo/mimeTypeCompatibility`.
    pub mime_type_compatibility: Vec<(String, Vec<(String, String)>)>,
    /// `security.system.enforceFileExtensionMimeTypeConsistency`.
    pub enforce_file_extension_mime_type_consistency: bool,
    /// `security.system.enforceAllowedFileExtensions`.
    pub enforce_allowed_file_extensions: bool,
    /// `frontend.cache.autoTagging`.
    pub auto_tagging: bool,
    /// `SYS/encryptionKey`.
    pub encryption_key: String,
    /// `SYS/fal/onlineMediaHelpers`: file extension → class name.
    pub online_media_helpers: Vec<(String, String)>,
    pub graphics: Graphics,
}

impl Configuration {
    /// `GeneralUtility::isAllowedAbsPath()`.
    pub(crate) fn is_allowed_abs_path(
        &self,
        environment: &typo3_core::Environment,
        path: &str,
    ) -> bool {
        typo3_core::path::is_allowed_abs_path(environment, path)
            || typo3_core::path::is_allowed_additional_path(path, &self.lock_root_paths)
    }
}

impl Default for Configuration {
    fn default() -> Self {
        Self {
            file_deny_pattern: DEFAULT_FILE_DENY_PATTERN.into(),
            file_create_mask: "0664".into(),
            folder_create_mask: "2775".into(),
            create_group: String::new(),
            utf8_filesystem: false,
            fileadmin_dir: "fileadmin/".into(),
            lock_root_paths: Vec::new(),
            max_upload_file_size: 2048,
            textfile_ext: "css,csv,htm,html,js,json,md,rst,rtf,sql,srt,tmpl,ts,txt,typoscript,xlf,xml,yaml,yml".into(),
            mediafile_ext: "3gp,aac,ai,aif,avif,bmp,flac,gif,heic,ico,jpeg,jpg,m4a,m4v,mov,mp3,mp4,ogg,opus,pdf,png,psd,svg,vimeo,wav,webm,webp,youtube".into(),
            miscfile_ext: "7z,doc,docm,docx,dot,dotm,dotx,epub,gz,ics,mobi,odp,ods,odt,potm,potx,ppam,pps,ppsm,ppsx,ppt,pptm,pptx,rar,sldm,sldx,tar,vcard,vcf,xlam,xls,xlsb,xlsm,xlsx,xlt,xltm,xltx,zip".into(),
            file_extension_to_mime_type: Vec::new(),
            mime_type_compatibility: Vec::new(),
            enforce_file_extension_mime_type_consistency: true,
            enforce_allowed_file_extensions: false,
            auto_tagging: false,
            encryption_key: String::new(),
            online_media_helpers: [("youtube", "YouTubeHelper"), ("vimeo", "VimeoHelper")]
                .map(|(extension, class_name)| {
                    (
                        extension.to_string(),
                        format!("TYPO3\\CMS\\Core\\Resource\\OnlineMedia\\Helpers\\{class_name}"),
                    )
                })
                .into(),
            graphics: Graphics::default(),
        }
    }
}
