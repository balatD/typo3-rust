//! The parts of `$GLOBALS['TYPO3_CONF_VARS']` FAL reads.

use typo3_core::path::DEFAULT_FILE_DENY_PATTERN;

/// `$GLOBALS['TYPO3_CONF_VARS']['GFX']` as image processing reads it.
#[derive(Debug, Clone)]
pub struct Graphics {
    pub processor_enabled: bool,
    pub processor_path: String,
    /// `GraphicsMagick` or `ImageMagick`.
    pub processor: String,
    pub processor_effects: bool,
    pub processor_allow_upscaling: bool,
    pub processor_allow_frame_selection: bool,
    pub processor_strip_color_profile: bool,
    pub processor_strip_color_profile_parameters: Vec<String>,
    pub processor_colorspace: String,
    pub processor_interlace: String,
    pub processor_allow_temporary_master_image_writing: bool,
    pub gdlib: bool,
    pub gdlib_png: bool,
    pub thumbnails: bool,
    pub thumbnails_png: bool,
    pub gif_compress: bool,
    pub imagefile_ext: String,
    pub jpg_quality: i64,
    pub webp_quality: String,
    pub avif_quality: i64,
    /// Where `convert`/`identify`/`gm` live on this host, overriding `processor_path`.
    pub host_binary_path: Option<String>,
}

impl Default for Graphics {
    fn default() -> Self {
        Self {
            processor_enabled: true,
            processor_path: "/usr/bin/".into(),
            processor: "ImageMagick".into(),
            processor_effects: false,
            processor_allow_upscaling: true,
            processor_allow_frame_selection: false,
            processor_strip_color_profile: false,
            processor_strip_color_profile_parameters: vec!["+profile".into(), "*".into()],
            processor_colorspace: String::new(),
            processor_interlace: "None".into(),
            processor_allow_temporary_master_image_writing: false,
            gdlib: true,
            gdlib_png: false,
            thumbnails: true,
            thumbnails_png: true,
            gif_compress: true,
            imagefile_ext: "gif,jpg,jpeg,tif,tiff,bmp,pcx,tga,png,pdf,ai,svg,webp,avif".into(),
            jpg_quality: 85,
            webp_quality: "85".into(),
            avif_quality: -1,
            host_binary_path: None,
        }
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
    pub graphics: Graphics,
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
            graphics: Graphics::default(),
        }
    }
}
