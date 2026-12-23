//! The icon providers: `SvgSpriteIconProvider`, `SvgIconProvider` and `BitmapIconProvider`.

use typo3_page_renderer::{Request as ResourceRequest, SystemResources, UriGenerationOptions};

use super::{IconOptions, InlineMarkup};
use crate::php::{empty_option, hsc};
use crate::{Exception, Result};

/// `IconProviderInterface` implementations of the core.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconProvider {
    SvgSprite,
    Svg,
    Bitmap,
}

impl IconProvider {
    pub fn class_name(self) -> &'static str {
        match self {
            Self::SvgSprite => "TYPO3\\CMS\\Core\\Imaging\\IconProvider\\SvgSpriteIconProvider",
            Self::Svg => "TYPO3\\CMS\\Core\\Imaging\\IconProvider\\SvgIconProvider",
            Self::Bitmap => "TYPO3\\CMS\\Core\\Imaging\\IconProvider\\BitmapIconProvider",
        }
    }

    /// The provider of a class name, as `Icons.php` files give it.
    pub fn from_class_name(class: &str) -> Option<Self> {
        let class = class.trim_start_matches('\\');
        [Self::SvgSprite, Self::Svg, Self::Bitmap]
            .into_iter()
            .find(|provider| provider.class_name().eq_ignore_ascii_case(class))
    }

    /// `prepareIconMarkup()`: the markup and the "inline" alternative.
    pub(crate) fn prepare_markup(
        self,
        identifier: &str,
        dimension: (i64, i64),
        options: &IconOptions,
        resources: &SystemResources,
        packages: &typo3_core::PackageManager,
        request: Option<&ResourceRequest>,
    ) -> Result<(String, Option<InlineMarkup>)> {
        let public_path = |source: &str| -> Result<String> {
            let resource = resources
                .create_public_resource(source)
                .map_err(crate::resource_error)?;
            resources
                .generate_uri(&resource, request, &UriGenerationOptions::default())
                .map_err(crate::resource_error)
        };
        let svg_file = |source: &str| {
            let file =
                typo3_core::path::get_file_abs_file_name(&resources.environment, packages, source);
            resources.environment.real_path(&file)
        };
        let invalid =
            |message: String, code: i64| Exception::new("InvalidArgumentException", message, code);
        match self {
            Self::SvgSprite => {
                let Some(sprite) = options.sprite.as_deref().filter(|s| !empty_option(s)) else {
                    return Err(invalid(
                        format!(
                            "[{identifier}] The option \"sprite\" is required and must not be empty"
                        ),
                        1603439142,
                    ));
                };
                let markup = format!(
                    "<svg class=\"icon-color\"><use xlink:href=\"{}\" /></svg>",
                    hsc(&public_path(sprite)?)
                );
                let inline = match options.source.as_deref().filter(|s| !empty_option(s)) {
                    Some(source) => InlineMarkup::SanitizedSvg(svg_file(source)),
                    None => InlineMarkup::Markup(markup.clone()),
                };
                Ok((markup, Some(inline)))
            }
            Self::Svg => {
                let Some(source) = options.source.as_deref().filter(|s| !empty_option(s)) else {
                    return Err(invalid(
                        format!(
                            "[{identifier}] The option \"source\" is required and must not be empty"
                        ),
                        1460976566,
                    ));
                };
                let markup = format!(
                    "<img src=\"{}\" width=\"{}\" height=\"{}\" alt=\"\" />",
                    hsc(&public_path(source)?),
                    dimension.0,
                    dimension.1
                );
                Ok((markup, Some(InlineMarkup::SanitizedSvg(svg_file(source)))))
            }
            Self::Bitmap => {
                let Some(source) = options.source.as_deref().filter(|s| !empty_option(s)) else {
                    return Err(invalid(
                        format!(
                            "[{identifier}] The option \"source\" is required and must not be empty"
                        ),
                        1440754980,
                    ));
                };
                let path = public_path(source)?;
                let markup = format!(
                    "<img src=\"{}\" width=\"{}\" height=\"{}\" alt=\"\" />",
                    hsc(&path),
                    dimension.0,
                    dimension.1
                );
                let file = if typo3_core::path::is_absolute_path(source) {
                    source.to_string()
                } else {
                    typo3_core::path::get_file_abs_file_name(
                        &resources.environment,
                        packages,
                        source,
                    )
                };
                let inline = if resources.environment.file_exists(&file) {
                    format!(
                        "<svg version=\"1.1\" xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {0} {1}\" width=\"{0}\" height=\"{1}\"><image width=\"{0}\" height=\"{0}\" xlink:href=\"{2}\"/></svg>",
                        dimension.0, dimension.1, path
                    )
                } else {
                    String::new()
                };
                Ok((markup, Some(InlineMarkup::Markup(inline))))
            }
        }
    }
}
