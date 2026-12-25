//! The Rust code of the extension `__key__`. Everything else of it (TCA, registrations, templates,
//! labels) is in the usual TYPO3 files.

use typo3_extbase::Extension;
use typo3_server::Registration;

/// Called by the server when it boots.
pub fn register(registration: &mut Registration) {
    registration.extensions.push(Extension::new("__key__"));
}
