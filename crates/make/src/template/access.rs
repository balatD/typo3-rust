//! A listener that takes part in access decisions.

use typo3_extbase::{CoreServices, Result};
use typo3_server::event::{self, AfterPageWithRootLineIsResolvedEvent, Record};

/// Nobody reads a page that is marked as closed, or a page below it. The response is sent instead of
/// the page, and an error ends the request.
pub fn deny_closed_pages(
    event: &mut AfterPageWithRootLineIsResolvedEvent,
    _: &CoreServices,
) -> Result<()> {
    let is_closed = |page: &Record| {
        let module = page.get("module");
        module.is_some_and(|module| module.as_string() == "__name___closed")
    };
    if event.page_information.root_line.iter().any(is_closed) {
        event.response = Some(event::Response::html("This page is closed.", 403, &[]));
    }
    Ok(())
}
