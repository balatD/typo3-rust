//! Local stand-ins for TYPO3 ViewHelpers that `typo3-fluid-typo3` does not provide yet,
//! registered over its unsupported stubs. Remove once the ViewHelper port has them:
//!
//! - `TYPO3\CMS\Backend\ViewHelpers\LoginLogoViewHelper`.
//! - `TYPO3\CMS\Fluid\ViewHelpers\ImageViewHelper` and `Uri\ImageViewHelper` of FAL files in
//!   backend templates ([`image`]).
//! - `TYPO3\CMS\Fluid\ViewHelpers\Sanitize\HtmlViewHelper` ([`sanitize`]).
//! - `TYPO3\CMS\Fluid\ViewHelpers\Transform\HtmlViewHelper` without links ([`transform`]).
//! - `TYPO3\CMS\Core\ViewHelpers\IconForResourceViewHelper` of folders in backend templates
//!   ([`icon_for_resource`]).

pub(crate) mod icon_for_resource;
pub(crate) mod image;
pub(crate) mod sanitize;
pub(crate) mod transform;

use std::rc::Rc;

use typo3_fluid::view_helper::ArgumentDefinitions;
use typo3_fluid::{Invocation, ViewHelper, ViewHelperRegistry};
use typo3_page_renderer::{SystemResources, UriGenerationOptions};
use typo3_php::Value;
use typo3_svg::{SvgDocument, SvgError};

/// `LoginLogoViewHelper`, rendering a logo resolved beforehand.
pub(crate) struct LoginLogo {
    pub markup: String,
}

impl LoginLogo {
    pub const CLASS: &'static str = "TYPO3\\CMS\\Backend\\ViewHelpers\\LoginLogoViewHelper";

    /// The markup of `render()`: the inline, sanitized SVG of a local SVG logo, else an
    /// `<img>` of the logo URL.
    pub(crate) fn markup(
        resources: &SystemResources,
        request: &typo3_page_renderer::Request,
        configured_logo: &str,
        configured_alt: &str,
        default_alt: &str,
    ) -> Result<String, crate::Error> {
        let mut alt = default_alt.to_string();
        let logo = if configured_logo.is_empty() {
            None
        } else {
            resources.create_public_resource(configured_logo).ok()
        };
        let logo = match logo {
            Some(logo) => {
                if !configured_alt.trim().is_empty() {
                    alt = configured_alt.trim().to_string();
                }
                logo
            }
            None => resources
                .create_public_resource(
                    "PKG:typo3/cms-core:Resources/Public/Images/typo3_variable.svg",
                )
                .map_err(crate::page::page_renderer_error)?,
        };
        let is_svg = match &logo {
            typo3_page_renderer::Resource::Package(package) => {
                package.relative_path.ends_with(".svg")
            }
            _ => false,
        };
        if is_svg && let Ok(contents) = resources.contents(&logo) {
            match SvgDocument::from_string_and_sanitize(&contents, true) {
                Ok(mut document) => {
                    document.root_mut().set_attribute("aria-hidden", "true");
                    return Ok(document.to_inline_markup());
                }
                Err(SvgError::Invalid(_)) => {}
                Err(SvgError::Unsupported(what)) => {
                    return Err(crate::Error::unsupported(what.0));
                }
            }
        }
        let uri = resources
            .generate_uri(&logo, Some(request), &UriGenerationOptions::default())
            .map_err(crate::page::page_renderer_error)?;
        Ok(format!(
            "<img src=\"{}\" alt=\"{}\">",
            crate::php::htmlspecialchars(&uri),
            crate::php::htmlspecialchars(&alt)
        ))
    }
}

impl ViewHelper for LoginLogo {
    fn class_name(&self) -> &str {
        Self::CLASS
    }

    fn initialize_arguments(
        &self,
        _arguments: &mut ArgumentDefinitions,
    ) -> typo3_fluid::Result<()> {
        Ok(())
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, _this: &Invocation) -> typo3_fluid::Result<Value> {
        Ok(Value::from(self.markup.as_str()))
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// Registers the stand-ins over the stubs of the registry.
pub(crate) fn register(registry: &ViewHelperRegistry, login_logo: String) {
    registry.register(LoginLogo::CLASS, move || {
        Rc::new(LoginLogo {
            markup: login_logo.clone(),
        }) as Rc<dyn ViewHelper>
    });
}
