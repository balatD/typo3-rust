//! `typo3/cms-redirects`: redirects, short URLs and QR codes. The configuration, templates and
//! labels come from the files of the extension.

mod cache;
mod change_item;
mod command;
pub mod demand;
pub mod event;
mod form;
mod history;
mod hooks;
mod hosts;
mod integrity;
mod listeners;
mod management;
mod matching;
mod middleware;
mod permission;
mod repository;
mod short_url;
mod slug;
mod source_host;
mod target;
mod view_helper;

use typo3_extbase::Extension;

/// Prefixes a class with the namespace of the extension.
macro_rules! class {
    ($name:literal) => {
        concat!("TYPO3\\CMS\\Redirects\\", $name)
    };
}
use class;

pub use source_host::evaluate_source_host;

const TABLE: &str = "sys_redirect";

/// The classes of the extension.
pub fn extension() -> Extension {
    let extension = hooks::register(Extension::new("redirects"));
    let extension = middleware::register(listeners::register(extension));
    short_url::register(management::register(form::register(command::register(
        extension,
    ))))
    .backend_route(
        class!("Controller\\RecordHistoryRollbackController::revertCorrelation"),
        history::revert_correlation,
    )
    .evaluation(class!("Evaluation\\SourceHost"), evaluate_source_host)
}
