//! What Extbase needs of the host it runs in.

use std::rc::Rc;

use typo3_core::Tca;
use typo3_database::Connection;
use typo3_fluid_typo3::RenderingContextFactory;
use typo3_fluid_typo3::context::Request;
use typo3_fluid_typo3::resource::FalProvider;
use typo3_page::{Context, Globals};
use typo3_php::Array;
use typo3_php::datetime::TimeZone;

use crate::Result;

/// The services and global state of one request, implemented by the frontend and the backend.
/// What belongs to a single plugin (its configuration and content object) is passed to
/// [`crate::mvc::Bootstrap::run`] instead.
pub trait HostServices {
    fn connection(&self) -> Rc<Connection>;

    fn tca(&self) -> Rc<Tca>;

    /// The aspects of `Context`.
    fn context(&self) -> Context;

    fn globals(&self) -> Globals;

    /// `$GLOBALS['TYPO3_CONF_VARS']`; `EXTCONF.extbase.extensions` holds the registered plugins.
    fn configuration_variables(&self) -> Array;

    /// The merged `Configuration/Extbase/Persistence/Classes.php` files of all packages.
    fn persistence_classes(&self) -> Array;

    /// The TypoScript setup with dotted keys: `frontend.typoscript` in the frontend, the setup of
    /// the page `BackendConfigurationManager` picks in the backend.
    fn typoscript_setup(&self) -> Result<Rc<Array>>;

    /// `$GLOBALS['TYPO3_REQUEST']`.
    fn request(&self) -> Request;

    /// `RenderingContextFactory`; its services hold the localization, the flash messages, the
    /// page renderer and the link builders.
    fn fluid(&self) -> Rc<RenderingContextFactory>;

    fn files(&self) -> Result<Rc<dyn FalProvider>>;

    /// `time()`.
    fn now(&self) -> i64;

    /// `date_default_timezone_get()`.
    fn timezone(&self) -> TimeZone;
}
