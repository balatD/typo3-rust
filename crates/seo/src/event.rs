//! `Seo\Event`.

use typo3_core::CoreEvent;
use typo3_frontend::ServerRequest;
use typo3_page::Record;

/// `CanonicalGenerationDisabledException`: why a page gets no canonical link by itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanonicalGenerationDisabled {
    pub code: i64,
    pub message: &'static str,
}

/// Dispatched with the canonical link of a page, also when it has none.
pub struct ModifyUrlForCanonicalTagEvent {
    pub request: ServerRequest,
    /// The page record in the language of the request.
    pub page: Record,
    /// `setUrl()`: the address in the tag, empty for no tag.
    pub url: String,
    pub canonical_generation_disabled: Option<CanonicalGenerationDisabled>,
}

impl CoreEvent for ModifyUrlForCanonicalTagEvent {
    const CLASS: &'static str = "TYPO3\\CMS\\Seo\\Event\\ModifyUrlForCanonicalTagEvent";
}
