//! The events of the extension. Listeners register with `Extension::listen_to_core()`.

use typo3_core::CoreEvent;
use typo3_extbase::event::Event;
use typo3_extbase::middleware::MiddlewareRequest;
use typo3_extbase::mvc::{ModuleView, Response};
use typo3_fluid_typo3::Request;
use typo3_php::Array;
use typo3_site::Site;
use typo3_site::uri::Uri;

use crate::class;
use crate::demand::Demand;

pub use crate::change_item::{RedirectSource, SlugRedirectChangeItem, SourceKind};

macro_rules! events {
    ($($(#[$doc:meta])* $name:ident { $($(#[$field_doc:meta])* $field:ident: $type:ty,)* })*) => {
        $(
            $(#[$doc])*
            pub struct $name {
                $($(#[$field_doc])* pub $field: $type,)*
            }

            impl CoreEvent for $name {
                const CLASS: &'static str =
                    concat!("TYPO3\\CMS\\Redirects\\Event\\", stringify!($name));
            }
        )*
    };
}

events! {
    /// Dispatched for the host of a request and for `*`, before the redirects of the host are searched.
    BeforeRedirectMatchDomainEvent {
        domain: String,
        /// Decoded.
        path: String,
        query: String,
        /// The host whose redirects are searched next.
        match_domain_name: String,
        /// `setMatchedRedirect()`: the record of `sys_redirect` to use. Its target gets no further
        /// check.
        matched_redirect: Option<Array>,
    }
    /// Dispatched with the response of a redirect.
    RedirectWasHitEvent {
        request: MiddlewareRequest,
        /// `setResponse()`.
        response: Response,
        /// `setMatchedRedirect()`: the record of `sys_redirect`.
        matched_redirect: Array,
        target_url: Uri,
        /// `$GLOBALS['EXEC_TIME']`.
        time: i64,
    }
    /// Dispatched for each page whose slug changes, with the addresses that get a redirect.
    SlugRedirectChangeItemCreatedEvent {
        /// `setSlugRedirectChangeItem()`.
        slug_redirect_change_item: SlugRedirectChangeItem,
    }
    /// Dispatched before a redirect for a changed slug is written.
    ModifyAutoCreateRedirectRecordBeforePersistingEvent {
        slug_redirect_change_item: SlugRedirectChangeItem,
        source: RedirectSource,
        /// `setRedirectRecord()`.
        redirect_record: Array,
    }
    /// Dispatched when a redirect for a changed slug is written.
    AfterAutoCreateRedirectHasBeenPersistedEvent {
        slug_redirect_change_item: SlugRedirectChangeItem,
        source: RedirectSource,
        /// With its `uid`.
        redirect_record: Array,
    }
}

/// Dispatched before the module "Redirects" is shown. Every field may be changed but the request.
/// Listeners register with `Extension::listen()`.
#[derive(Clone)]
pub struct ModifyRedirectManagementControllerViewDataEvent {
    pub demand: Demand,
    /// The records of this page of the list.
    pub redirects: Array,
    /// `name` of the hosts that have redirects.
    pub hosts: Array,
    /// `code` of the status codes in use.
    pub status_codes: Array,
    /// Labels by value.
    pub creation_types: Array,
    pub show_hit_counter: bool,
    pub view: ModuleView,
    pub request: Request,
    /// Labels by value.
    pub integrity_status_codes: Array,
    /// `label`, `avatar` and `filterValue` by the uid of the user.
    pub creators: Array,
}

impl Event for ModifyRedirectManagementControllerViewDataEvent {
    const CLASS: &'static str = class!("Event\\ModifyRedirectManagementControllerViewDataEvent");
}

/// Dispatched for each site the integrity check looks at. Listeners register with
/// `Extension::listen()`.
pub struct AfterPageUrlsForSiteForRedirectIntegrityHaveBeenCollectedEvent {
    pub site: Site,
    /// `setPageUrls()`: a redirect from one of these is a conflict.
    pub page_urls: Vec<String>,
}

impl Event for AfterPageUrlsForSiteForRedirectIntegrityHaveBeenCollectedEvent {
    const CLASS: &'static str =
        class!("Event\\AfterPageUrlsForSiteForRedirectIntegrityHaveBeenCollectedEvent");
}

/// Dispatched for each redirect by the integrity check. Listeners register with
/// `Extension::listen()`.
pub struct RedirectIntegrityCheckEvent {
    pub redirect: Array,
    /// `setIntegrityStatus()`: anything but `None` and "no_conflict" is reported.
    pub integrity_status: Option<String>,
}

impl Event for RedirectIntegrityCheckEvent {
    const CLASS: &'static str = class!("Event\\RedirectIntegrityCheckEvent");
}
