//! TYPO3's Fluid integration (`typo3/cms-fluid`): the rendering context with TYPO3's
//! ViewHelper namespaces, the ViewHelpers of the `fluid`, `core` and `backend` system
//! extensions, and the icon API of `typo3/cms-core` (`IconRegistry`, `IconFactory`, `Icon`).

pub mod context;
pub mod cropper;
pub mod date;
pub mod icon;
pub mod icu;
pub mod link;
pub mod messaging;
pub mod php;
pub mod rendering;
pub mod resource;
pub mod view_helpers;

pub use context::{
    ApplicationType, BackendUriBuilder, BackendUser, Configuration, ContentObjectRenderer,
    FrontendTypoScript, FrontendUser, LinkFactory, LinkResult, NormalizedParams,
    RenderingContextFactory, Request, Services, TemplatePathsArray, view_of,
};

pub use typo3_fluid::{Exception, Result};

/// The exception class of things this port does not implement.
pub const UNSUPPORTED: &str = "Unsupported";

/// An exception for functionality the port leaves out, e.g. FAL or Extbase.
pub fn unsupported(what: impl Into<String>) -> Exception {
    Exception::new(UNSUPPORTED, what, 0)
}

/// Whether an exception stands for unported functionality.
pub fn is_unsupported(error: &Exception) -> bool {
    error.class == UNSUPPORTED
}

/// An exception of `typo3-page-renderer` with the fully qualified class name upstream throws.
pub(crate) fn resource_error(error: typo3_page_renderer::Error) -> Exception {
    let namespace = match error.class {
        "CanNotResolveSystemResourceException"
        | "CanNotResolvePublicResourceException"
        | "InvalidSystemResourceIdentifierException"
        | "SystemResourceDoesNotExistException"
        | "CanNotResolveSystemResourceIdentifierException" => {
            "TYPO3\\CMS\\Core\\SystemResource\\Exception\\"
        }
        "CanNotGenerateUriException" => "TYPO3\\CMS\\Core\\SystemResource\\Exception\\",
        _ => "",
    };
    Exception::new(
        format!("{namespace}{}", error.class),
        error.message,
        error.code,
    )
}
