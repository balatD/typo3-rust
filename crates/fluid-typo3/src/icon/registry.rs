//! `IconRegistry` with the core icon set (`T3Icons/icons.json`), the flags, the record icons
//! of TCA tables and the `Configuration/Icons.php` registrations of the packages.

use indexmap::IndexMap;
use serde_json::Value as Json;
use typo3_core::{Environment, PackageManager, Tca};

use super::IconProvider;
use crate::{Exception, Result};

/// The options of a registered icon (`$options` of `registerIcon()`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IconOptions {
    /// The image or SVG file (`EXT:…` or a public path).
    pub source: Option<String>,
    /// The sprite reference of sprite icons, e.g. `EXT:core/…/sprites/actions.svg#actions-add`.
    pub sprite: Option<String>,
    pub spinning: bool,
    pub bidi: bool,
    /// `deprecated`: marks the icon deprecated (since, until, replacement are not needed).
    pub deprecated: bool,
}

/// A registered icon: provider and options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IconConfiguration {
    pub provider: IconProvider,
    pub options: IconOptions,
}

const BACKEND_ICON_DECLARATION_DIR: &str = "EXT:core/Resources/Public/Icons/T3Icons";
const FLAG_FOLDER: &str = "EXT:core/Resources/Public/Icons/Flags/";

/// `IconRegistry`.
#[derive(Debug, Clone)]
pub struct IconRegistry {
    icons: IndexMap<String, IconConfiguration>,
    deprecated: IndexMap<String, ()>,
    file_extension_mapping: IndexMap<String, String>,
    mime_type_mapping: IndexMap<String, String>,
    default_icon_identifier: String,
}

/// The `Configuration/Icons.php` registrations of the system extensions, by package key:
/// identifier, provider and source.
pub fn sysext_icon_definitions(
    package_key: &str,
) -> &'static [(&'static str, IconProvider, &'static str)] {
    use IconProvider::{Bitmap, Svg};
    match package_key {
        "impexp" => &[
            (
                "status-reference-hard",
                Bitmap,
                "EXT:impexp/Resources/Public/Icons/status-reference-hard.png",
            ),
            (
                "status-reference-soft",
                Bitmap,
                "EXT:impexp/Resources/Public/Icons/status-reference-soft.png",
            ),
        ],
        "install" => &[
            (
                "module-install-environment",
                Svg,
                "EXT:install/Resources/Public/Icons/module-install-environment.svg",
            ),
            (
                "module-install-maintenance",
                Svg,
                "EXT:install/Resources/Public/Icons/module-install-maintenance.svg",
            ),
            (
                "module-install-settings",
                Svg,
                "EXT:install/Resources/Public/Icons/module-install-settings.svg",
            ),
            (
                "module-install-upgrade",
                Svg,
                "EXT:install/Resources/Public/Icons/module-install-upgrade.svg",
            ),
        ],
        "redirects" => &[(
            "mimetypes-x-sys_redirect",
            Svg,
            "EXT:redirects/Resources/Public/Icons/mimetypes-x-sys_redirect.svg",
        )],
        "styleguide" => &[
            (
                "tcarecords-tx_styleguide_forms-default",
                Svg,
                "EXT:styleguide/Resources/Public/Icons/tx_styleguide.svg",
            ),
            (
                "provider-svg",
                Svg,
                "EXT:styleguide/Resources/Public/Icons/provider_svg_icon.svg",
            ),
            (
                "provider-bitmap",
                Bitmap,
                "EXT:styleguide/Resources/Public/Icons/provider_bitmap_icon.png",
            ),
        ],
        "theme_camino" => &[
            (
                "theme-camino-record-listitem",
                Svg,
                "EXT:theme_camino/Resources/Public/Icons/record-listitem.svg",
            ),
            (
                "theme-camino-content-socialmedia",
                Svg,
                "EXT:theme_camino/Resources/Public/Icons/content-socialmedia.svg",
            ),
        ],
        _ => &[],
    }
}

const FILE_EXTENSION_MAPPING: &[(&str, &str)] = &[
    ("htm", "mimetypes-text-html"),
    ("html", "mimetypes-text-html"),
    ("css", "mimetypes-text-css"),
    ("js", "mimetypes-text-js"),
    ("csv", "mimetypes-text-csv"),
    ("php", "mimetypes-text-php"),
    ("php6", "mimetypes-text-php"),
    ("php5", "mimetypes-text-php"),
    ("php4", "mimetypes-text-php"),
    ("php3", "mimetypes-text-php"),
    ("inc", "mimetypes-text-php"),
    ("ts", "mimetypes-text-ts"),
    ("typoscript", "mimetypes-text-typoscript"),
    ("txt", "mimetypes-text-text"),
    ("class", "mimetypes-text-text"),
    ("tmpl", "mimetypes-text-text"),
    ("jpg", "mimetypes-media-image"),
    ("jpeg", "mimetypes-media-image"),
    ("gif", "mimetypes-media-image"),
    ("png", "mimetypes-media-image"),
    ("bmp", "mimetypes-media-image"),
    ("tif", "mimetypes-media-image"),
    ("tiff", "mimetypes-media-image"),
    ("tga", "mimetypes-media-image"),
    ("psd", "mimetypes-media-image"),
    ("eps", "mimetypes-media-image"),
    ("ai", "mimetypes-media-image"),
    ("svg", "mimetypes-media-image"),
    ("pcx", "mimetypes-media-image"),
    ("avi", "mimetypes-media-video"),
    ("mpg", "mimetypes-media-video"),
    ("mpeg", "mimetypes-media-video"),
    ("mov", "mimetypes-media-video"),
    ("vimeo", "mimetypes-media-video-vimeo"),
    ("youtube", "mimetypes-media-video-youtube"),
    ("wav", "mimetypes-media-audio"),
    ("mp3", "mimetypes-media-audio"),
    ("ogg", "mimetypes-media-audio"),
    ("flac", "mimetypes-media-audio"),
    ("opus", "mimetypes-media-audio"),
    ("mid", "mimetypes-media-audio"),
    ("swf", "mimetypes-media-flash"),
    ("swa", "mimetypes-media-flash"),
    ("exe", "mimetypes-application"),
    ("com", "mimetypes-application"),
    ("t3x", "mimetypes-compressed"),
    ("t3d", "mimetypes-compressed"),
    ("zip", "mimetypes-compressed"),
    ("tgz", "mimetypes-compressed"),
    ("gz", "mimetypes-compressed"),
    ("pdf", "mimetypes-pdf"),
    ("doc", "mimetypes-word"),
    ("dot", "mimetypes-word"),
    ("docm", "mimetypes-word"),
    ("docx", "mimetypes-word"),
    ("dotm", "mimetypes-word"),
    ("dotx", "mimetypes-word"),
    ("sxw", "mimetypes-word"),
    ("rtf", "mimetypes-word"),
    ("xls", "mimetypes-excel"),
    ("xlsm", "mimetypes-excel"),
    ("xlsx", "mimetypes-excel"),
    ("xltm", "mimetypes-excel"),
    ("xltx", "mimetypes-excel"),
    ("sxc", "mimetypes-excel"),
    ("pps", "mimetypes-powerpoint"),
    ("ppsx", "mimetypes-powerpoint"),
    ("ppt", "mimetypes-powerpoint"),
    ("pptm", "mimetypes-powerpoint"),
    ("pptx", "mimetypes-powerpoint"),
    ("potm", "mimetypes-powerpoint"),
    ("potx", "mimetypes-powerpoint"),
    ("mount", "apps-filetree-mount"),
    ("folder", "apps-filetree-folder-default"),
    ("default", "mimetypes-other-other"),
];

const MIME_TYPE_MAPPING: &[(&str, &str)] = &[
    ("video/*", "mimetypes-media-video"),
    ("audio/*", "mimetypes-media-audio"),
    ("image/*", "mimetypes-media-image"),
    ("text/*", "mimetypes-text-text"),
];

impl IconRegistry {
    /// The registry after the container built it: the core icon set with aliases, the record
    /// icons of the TCA tables named in `tca_tables` (their `ctrl.iconfile`, unless a
    /// `tcarecords-<table>-default` icon exists), the flags and the `Icons.php` registrations
    /// of the active system extensions, then `additional` ones in the order the packages
    /// register them. `Tca` cannot list its tables, so the caller names them.
    pub fn new(
        environment: &Environment,
        packages: &PackageManager,
        tca: &Tca,
        tca_tables: &[String],
        additional: &[(String, IconConfiguration)],
    ) -> Result<Self> {
        let mut registry = Self {
            icons: IndexMap::new(),
            deprecated: IndexMap::new(),
            file_extension_mapping: FILE_EXTENSION_MAPPING
                .iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect(),
            mime_type_mapping: MIME_TYPE_MAPPING
                .iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect(),
            default_icon_identifier: "default-not-found".to_string(),
        };
        registry.register_backend_icons(environment, packages)?;
        registry.register_tca_icons(tca, tca_tables);
        registry.register_flags(environment, packages);
        for package in &packages.active {
            for (identifier, provider, source) in sysext_icon_definitions(&package.key) {
                registry.register_icon(
                    identifier,
                    *provider,
                    IconOptions {
                        source: Some(source.to_string()),
                        ..IconOptions::default()
                    },
                );
            }
        }
        for (identifier, configuration) in additional {
            registry.register_icon(
                identifier,
                configuration.provider,
                configuration.options.clone(),
            );
        }
        Ok(registry)
    }

    fn register_backend_icons(
        &mut self,
        environment: &Environment,
        packages: &PackageManager,
    ) -> Result<()> {
        let path = typo3_core::path::get_file_abs_file_name(
            environment,
            packages,
            &format!("{BACKEND_ICON_DECLARATION_DIR}/icons.json"),
        );
        let json: Json = environment
            .read(&path)
            .and_then(|content| serde_json::from_str(&content).ok())
            .unwrap_or(Json::Null);
        if let Some(icons) = json["icons"].as_object() {
            for declaration in icons.values() {
                let options = IconOptions {
                    sprite: Some(format!(
                        "{BACKEND_ICON_DECLARATION_DIR}/{}",
                        declaration["sprite"].as_str().unwrap_or_default()
                    )),
                    spinning: declaration["category"] == "spinner",
                    bidi: declaration["bidi"] == Json::Bool(true),
                    ..IconOptions::default()
                };
                self.register_icon(
                    declaration["identifier"].as_str().unwrap_or_default(),
                    IconProvider::SvgSprite,
                    options,
                );
            }
        }
        let mut aliases = IndexMap::new();
        if let Some(declared) = json["aliases"].as_object() {
            for (alias, identifier) in declared {
                let identifier = identifier.as_str().unwrap_or_default();
                let Some(configuration) = self.icons.get(identifier) else {
                    return Err(Exception::new(
                        "InvalidArgumentException",
                        format!("No icon with identifier \"{identifier}\" registered."),
                        1602251838,
                    ));
                };
                aliases.insert(alias.clone(), configuration.clone());
            }
        }
        // array_merge($this->icons, $this->iconAliases)
        for (alias, configuration) in aliases {
            self.icons.insert(alias, configuration);
        }
        Ok(())
    }

    fn register_tca_icons(&mut self, tca: &Tca, tables: &[String]) {
        let mut found = Vec::new();
        for table in tables {
            let identifier = format!("tcarecords-{table}-default");
            let Some(iconfile) = tca.ctrl(table).and_then(|ctrl| ctrl.get("iconfile")) else {
                continue;
            };
            if self.icons.contains_key(&identifier) || iconfile.is_null() {
                continue;
            }
            found.push((identifier, crate::php::json_to_string(iconfile)));
        }
        for (identifier, source) in found {
            let provider = Self::detect_icon_provider(&source);
            self.icons.insert(
                identifier,
                IconConfiguration {
                    provider,
                    options: IconOptions {
                        source: Some(source),
                        ..IconOptions::default()
                    },
                },
            );
        }
    }

    fn register_flags(&mut self, environment: &Environment, packages: &PackageManager) {
        let folder = typo3_core::path::get_file_abs_file_name(environment, packages, FLAG_FOLDER);
        let mut files = environment.scandir(&folder);
        files.sort();
        for file in files {
            let Some(name) = file.strip_suffix(".webp") else {
                continue;
            };
            self.icons.insert(
                format!("flags-{}", name.to_ascii_lowercase()),
                IconConfiguration {
                    provider: IconProvider::Bitmap,
                    options: IconOptions {
                        source: Some(format!("{FLAG_FOLDER}{file}")),
                        ..IconOptions::default()
                    },
                },
            );
        }
    }

    /// `registerIcon()`.
    pub fn register_icon(
        &mut self,
        identifier: &str,
        provider: IconProvider,
        options: IconOptions,
    ) {
        if options.deprecated {
            self.deprecated.insert(identifier.to_string(), ());
        }
        self.icons.insert(
            identifier.to_string(),
            IconConfiguration { provider, options },
        );
    }

    /// `registerAlias()`.
    pub fn register_alias(&mut self, alias: &str, identifier: &str) -> Result<()> {
        let configuration = self.icons.get(identifier).cloned().ok_or_else(|| {
            Exception::new(
                "InvalidArgumentException",
                format!("No icon with identifier \"{identifier}\" registered."),
                1602251838,
            )
        })?;
        self.icons.insert(alias.to_string(), configuration);
        Ok(())
    }

    /// `registerFileExtension()`.
    pub fn register_file_extension(&mut self, extension: &str, identifier: &str) {
        self.file_extension_mapping
            .insert(extension.to_string(), identifier.to_string());
    }

    /// `registerMimeTypeIcon()`.
    pub fn register_mime_type_icon(&mut self, mime_type: &str, identifier: &str) {
        self.mime_type_mapping
            .insert(mime_type.to_string(), identifier.to_string());
    }

    pub fn is_registered(&self, identifier: &str) -> bool {
        self.icons.contains_key(identifier)
    }

    pub fn is_deprecated(&self, identifier: &str) -> bool {
        self.deprecated.contains_key(identifier)
    }

    pub fn default_icon_identifier(&self) -> &str {
        &self.default_icon_identifier
    }

    /// `getIconConfigurationByIdentifier()`.
    pub fn icon_configuration(&self, identifier: &str) -> Result<&IconConfiguration> {
        self.icons.get(identifier).ok_or_else(|| {
            Exception::new(
                "TYPO3\\CMS\\Core\\Exception",
                format!("Icon with identifier \"{identifier}\" is not registered\""),
                1437425804,
            )
        })
    }

    /// `getAllRegisteredIconIdentifiers()`.
    pub fn all_registered_icon_identifiers(&self) -> Vec<&str> {
        self.icons.keys().map(String::as_str).collect()
    }

    /// `getIconIdentifierForFileExtension()`.
    pub fn icon_identifier_for_file_extension(&self, extension: &str) -> &str {
        self.file_extension_mapping
            .get(extension)
            .or_else(|| self.file_extension_mapping.get("default"))
            .map(String::as_str)
            .unwrap_or_default()
    }

    /// `getIconIdentifierForMimeType()`.
    pub fn icon_identifier_for_mime_type(&self, mime_type: &str) -> Option<&str> {
        self.mime_type_mapping.get(mime_type).map(String::as_str)
    }

    /// `detectIconProvider()`.
    pub fn detect_icon_provider(reference: &str) -> IconProvider {
        if reference.to_lowercase().ends_with("svg") {
            IconProvider::Svg
        } else {
            IconProvider::Bitmap
        }
    }
}
