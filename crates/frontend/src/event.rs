//! `Frontend\Event`: the events of a page request.

use std::rc::Rc;

use typo3_core::{CoreEvent, EventError, Events};
use typo3_csp::{Behavior, Disposition, Mutation, Policy};
use typo3_fluid_typo3::resource::Resource;
use typo3_page::{Context, Record};
use typo3_site::Site;

use crate::{Array, Error, Response, ServerRequest, TypoScriptArray};

/// `frontend.page.information`. Root lines are vectors in PHP iteration order: `root_line`
/// from the page up to the tree root, `local_root_line` from the local root down to the page.
#[derive(Debug, Clone, Default)]
pub struct PageInformation {
    pub id: i64,
    pub mount_point: String,
    pub content_from_pid: i64,
    pub page_record: Record,
    pub original_shortcut_page_record: Record,
    pub original_mount_point_page_record: Record,
    pub root_line: Vec<Record>,
    pub local_root_line: Vec<Record>,
    pub sys_template_rows: Vec<typo3_database::Row>,
}

/// Dispatched before the page of a request is read: only its id and mount point are known.
pub struct BeforePageIsResolvedEvent {
    pub request: ServerRequest,
    /// `setPageInformation()`.
    pub page_information: PageInformation,
}

/// Dispatched when the page and its root line are known and the regular checks have passed.
pub struct AfterPageWithRootLineIsResolvedEvent {
    pub request: ServerRequest,
    /// `setPageInformation()`.
    pub page_information: PageInformation,
    /// `setResponse()`: answers instead of the page.
    pub response: Option<Response>,
}

/// Dispatched when the language of the page is known, too.
pub struct AfterPageAndLanguageIsResolvedEvent {
    pub request: ServerRequest,
    /// `setPageInformation()`.
    pub page_information: PageInformation,
    /// `setResponse()`: answers instead of the page.
    pub response: Option<Response>,
}

/// Dispatched before `FileDumpController` sends a file.
pub struct ModifyFileDumpEvent {
    /// `setFile()`.
    pub file: Resource,
    pub request: ServerRequest,
    /// `setResponse()`: answers instead of the file, and ends the propagation.
    pub response: Option<Response>,
}

impl CoreEvent for ModifyFileDumpEvent {
    const CLASS: &'static str = "TYPO3\\CMS\\Core\\Resource\\Event\\ModifyFileDumpEvent";

    fn is_propagation_stopped(&self) -> bool {
        self.response.is_some()
    }
}

/// Dispatched with the values that tell the cached variants of a page apart.
pub struct BeforePageCacheIdentifierIsHashedEvent {
    pub request: ServerRequest,
    /// `setPageCacheIdentifierParameters()`.
    pub page_cache_identifier_parameters: typo3_php::Array,
}

/// Dispatched before a page is taken from the cache.
pub struct ShouldUseCachedPageDataIfAvailableEvent {
    pub request: ServerRequest,
    /// `setShouldUseCachedPageData()`.
    pub should_use_cached_page_data: bool,
}

/// Dispatched when the items of a menu are known.
pub struct FilterMenuItemsEvent {
    pub all_menu_items: Vec<Record>,
    /// `setFilteredMenuItems()`: the items the menu shows.
    pub filtered_menu_items: Vec<Record>,
    pub menu_configuration: TypoScriptArray,
    pub item_configuration: TypoScriptArray,
    pub banned_menu_items: Vec<i64>,
    pub excluded_doktypes: Vec<i64>,
    pub site: Option<Rc<Site>>,
    pub context: Context,
    pub current_page: Record,
}

/// Dispatched with the hreflang tags of a page, which has them if there is more than one.
pub struct ModifyHrefLangTagsEvent {
    pub request: ServerRequest,
    /// `setHrefLangs()`: the language tag and the address of the page in that language.
    pub href_langs: indexmap::IndexMap<String, String>,
}

/// Dispatched with the records of a `CONTENT` object, for each level of `slide`.
pub struct ModifyRecordsAfterFetchingContentEvent {
    /// `setRecords()`.
    pub records: Vec<Array>,
    pub final_content: String,
    pub slide: i64,
    pub slide_collect: i64,
    pub slide_collect_reverse: bool,
    pub slide_collect_fuzzy: bool,
    pub configuration: TypoScriptArray,
}

/// Dispatched before the page TSconfig of the extensions is read.
pub struct BeforeLoadedPageTsConfigEvent {
    /// `addTsConfig()`: TSconfig before that of the extensions.
    pub ts_config: Vec<String>,
}

impl CoreEvent for BeforeLoadedPageTsConfigEvent {
    const CLASS: &'static str =
        "TYPO3\\CMS\\Core\\TypoScript\\IncludeTree\\Event\\BeforeLoadedPageTsConfigEvent";
}

/// Dispatched when the page TSconfig of extensions, site and pages is read.
pub struct ModifyLoadedPageTsConfigEvent {
    /// `setTsConfig()`: name and content, later ones win. An entry that is missing stays; empty
    /// its content to remove it.
    pub ts_config: Vec<(String, String)>,
    /// The pages from the root of the site down to the page.
    pub root_line: Vec<typo3_php::Array>,
}

impl CoreEvent for ModifyLoadedPageTsConfigEvent {
    const CLASS: &'static str =
        "TYPO3\\CMS\\Core\\TypoScript\\IncludeTree\\Event\\ModifyLoadedPageTsConfigEvent";
}

impl CoreEvent for ModifyRecordsAfterFetchingContentEvent {
    const CLASS: &'static str =
        "TYPO3\\CMS\\Frontend\\ContentObject\\Event\\ModifyRecordsAfterFetchingContentEvent";
}

/// Dispatched when the Content Security Policy of a scope is put together, also to look into a
/// report about it.
pub struct PolicyMutatedEvent {
    /// "backend" or "frontend.<site>".
    pub scope: String,
    /// `None` for a report.
    pub request: Option<ServerRequest>,
    pub default_policy: Policy,
    /// `setCurrentPolicy()`: the policy that is sent.
    pub current_policy: Policy,
    pub mutations: Vec<Mutation>,
    /// `stopPropagation()`.
    pub is_propagation_stopped: bool,
}

impl CoreEvent for PolicyMutatedEvent {
    const CLASS: &'static str =
        "TYPO3\\CMS\\Core\\Security\\ContentSecurityPolicy\\Event\\PolicyMutatedEvent";

    fn is_propagation_stopped(&self) -> bool {
        self.is_propagation_stopped
    }
}

/// Dispatched when the policies of a request are ready: for a page that is not cached when its
/// content exists, and for each response.
pub struct PolicyPreparedEvent {
    pub scope: String,
    pub policies: Vec<(Disposition, Policy)>,
    /// Whether nonces and hashes are used.
    pub behavior: Behavior,
    pub request: ServerRequest,
    /// The content of the page, before there is a response.
    pub content: Option<String>,
    pub response: Option<Response>,
}

impl CoreEvent for PolicyPreparedEvent {
    const CLASS: &'static str =
        "TYPO3\\CMS\\Core\\Security\\ContentSecurityPolicy\\Event\\PolicyPreparedEvent";
}

/// The policy after the mutations and the listeners (`PolicyProvider::provideFor()`).
pub fn policy_of_scope(
    events: &Events,
    scope: &str,
    request: Option<&ServerRequest>,
    mutations: Vec<Mutation>,
) -> Result<Policy, EventError> {
    let mut policy = Policy::default();
    policy.mutate(&mutations);
    let event = events.dispatch(|| PolicyMutatedEvent {
        scope: scope.to_string(),
        request: request.cloned(),
        default_policy: Policy::default(),
        current_policy: policy.clone(),
        mutations,
        is_propagation_stopped: false,
    })?;
    Ok(event.map_or(policy, |event| event.current_policy))
}

macro_rules! classes {
    ($($event:ident,)*) => {
        $(impl CoreEvent for $event {
            const CLASS: &'static str =
                concat!("TYPO3\\CMS\\Frontend\\Event\\", stringify!($event));
        })*
    };
}

classes! {
    BeforePageIsResolvedEvent,
    AfterPageWithRootLineIsResolvedEvent,
    AfterPageAndLanguageIsResolvedEvent,
    BeforePageCacheIdentifierIsHashedEvent,
    ShouldUseCachedPageDataIfAvailableEvent,
    FilterMenuItemsEvent,
    ModifyHrefLangTagsEvent,
}

/// The error of a listener ends the request.
pub fn listener_error(error: EventError) -> Error {
    match error.into_exception() {
        Ok((_, code, message)) => Error::exception(code as u64, message),
        Err(what) => Error::Unsupported(what),
    }
}
