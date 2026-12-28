//! The events of the backend for the listeners of extensions.
//!
//! Upstream gives listeners the `QueryBuilder` of a list. Here they get `conditions`, SQL that each
//! record has to meet in addition; quote values with `Connection::quote()`.

use std::collections::BTreeMap;
use std::rc::Rc;

use indexmap::IndexMap;
use typo3_core::CoreEvent;
use typo3_csp::{Policy, Report, Suggestion};
use typo3_frontend::ServerRequest;
use typo3_php::Array;
use typo3_resource::event::EventResource;
use typo3_resource::{File, Folder};

use crate::Error;

macro_rules! events {
    ($($(#[$doc:meta])* $name:ident($class:literal) { $($(#[$field_doc:meta])* $field:ident: $type:ty,)* })*) => {
        $(
            $(#[$doc])*
            pub struct $name {
                $($(#[$field_doc])* pub $field: $type,)*
            }

            impl CoreEvent for $name {
                const CLASS: &'static str =
                    concat!("TYPO3\\CMS\\Backend\\", $class, "\\", stringify!($name));
            }
        )*
    };
}

/// Builds addresses of the backend for the user of the request.
#[derive(Clone)]
pub struct BackendUris(pub(crate) crate::uri_builder::DetachedUriBuilder);

impl BackendUris {
    /// `UriBuilder::buildUriFromRoute()`.
    pub fn uri(&self, route: &str, parameters: &Array) -> typo3_extbase::Result<String> {
        self.0
            .build(
                route,
                parameters,
                crate::routing::ReferenceType::AbsolutePath,
            )
            .map_err(crate::extbase::to_extbase_error)
    }
}

/// `$GLOBALS['LANG']`.
#[derive(Clone)]
pub struct BackendLabels {
    pub(crate) localization: Rc<typo3_localization::Localization>,
    pub(crate) locale: typo3_localization::Locale,
}

impl BackendLabels {
    /// `sL()`.
    pub fn sl(&self, label: &str) -> typo3_extbase::Result<String> {
        let locale = typo3_localization::LocaleArgument::Locale(&self.locale);
        let language = self.localization.create_language_service(locale);
        language
            .sl(label)
            .map_err(crate::controller::localization_error)
            .map_err(crate::extbase::to_extbase_error)
    }
}

/// An action of a record in a list.
#[derive(Clone)]
pub enum RecordAction {
    /// What the core shows, also when the user may not do it.
    Core,
    /// A link with the identifier of an icon and a text or label.
    Link {
        icon: String,
        title: String,
        href: String,
    },
}

/// The actions by identifier, in their order.
pub type RecordActions = IndexMap<String, RecordAction>;

/// A button of the document header.
#[derive(Clone)]
pub enum HeaderButton {
    /// One of the core or a module with its CSS classes.
    Core { classes: String },
    /// `createLinkButton()` with the identifier of an icon and a text or label, which is shown.
    Link {
        icon: String,
        title: String,
        href: String,
    },
    /// `createGenericButton()` with the tag of a custom element.
    Element {
        tag: String,
        icon: String,
        label: String,
        attributes: Vec<(String, String)>,
    },
}

/// The buttons by position ("left", "right") and group.
pub type HeaderButtons = IndexMap<String, BTreeMap<i64, Vec<HeaderButton>>>;

/// An item of the page tree.
#[derive(Clone)]
pub struct PageTreeItem {
    /// The record of the page (`_page`).
    pub page: Array,
    /// The properties of the item as the browser gets them, e.g. `name`.
    pub values: Array,
}

/// An item of the tree of folders.
#[derive(Clone)]
pub struct FileStorageTreeItem {
    pub folder: Folder,
    /// The properties of the item as the browser gets them, e.g. `name`.
    pub values: Array,
}

/// Dispatched for a report of a violation, before the core looks for suggestions itself.
pub struct InvestigateMutationsEvent {
    pub policy: Policy,
    pub report: Report,
    /// `setMutationSuggestions()`: what a system maintainer can add to the policy.
    pub mutation_suggestions: Vec<Suggestion>,
}

impl CoreEvent for InvestigateMutationsEvent {
    const CLASS: &'static str =
        "TYPO3\\CMS\\Core\\Security\\ContentSecurityPolicy\\Event\\InvestigateMutationsEvent";
}

/// Dispatched with the actions of each file and folder in the module Media.
pub struct ProcessFileListActionsEvent {
    pub resource: EventResource,
    /// The identifiers; an action that is removed is not shown.
    pub actions: Vec<String>,
}

impl CoreEvent for ProcessFileListActionsEvent {
    const CLASS: &'static str = "TYPO3\\CMS\\Filelist\\Event\\ProcessFileListActionsEvent";
}

/// The columns of a download of records, by the page TSconfig.
#[derive(Clone)]
pub struct DownloadPreset {
    pub identifier: String,
    pub label: String,
    pub columns: Vec<String>,
}

impl DownloadPreset {
    pub fn new(label: &str, columns: &[&str], identifier: &str) -> Self {
        let columns: Vec<String> = columns.iter().map(ToString::to_string).collect();
        let identifier = match identifier {
            "" | "0" => crate::file_list::md5(&format!("{label}{}", columns.concat())),
            identifier => identifier.to_string(),
        };
        Self {
            identifier,
            label: label.to_string(),
            columns,
        }
    }
}

/// `SearchDemand`: what the live search looks for.
#[derive(Clone)]
pub struct SearchDemand {
    pub query: String,
    pub page_id: i64,
    pub limit: i64,
    pub offset: i64,
    /// The PHP classes of the wanted providers, all without any.
    pub search_providers: Vec<String>,
}

impl SearchDemand {
    pub fn new(query: &str) -> Self {
        Self {
            query: query.to_string(),
            page_id: 0,
            limit: 20,
            offset: 0,
            search_providers: Vec::new(),
        }
    }
}

/// A result of the live search.
#[derive(Clone)]
pub struct ResultItem {
    /// The PHP class of the provider.
    pub provider: String,
    pub item_title: String,
    pub type_label: String,
    /// The identifiers of the icon and its overlay.
    pub icon: Option<(String, Option<String>)>,
    pub thumbnail_url: Option<String>,
    /// Texts by label.
    pub properties: Array,
    pub actions: Vec<ResultItemAction>,
    /// The first action without one.
    pub default_action: Option<ResultItemAction>,
    pub language: Option<Array>,
    /// What the browser gets in addition, e.g. `table`.
    pub extra_data: Array,
    /// What the browser does not get, e.g. `row`.
    pub internal_data: Array,
}

impl ResultItem {
    pub(crate) fn new(provider: &str) -> Self {
        Self {
            provider: provider.to_string(),
            item_title: String::new(),
            type_label: String::new(),
            icon: None,
            thumbnail_url: None,
            properties: Array::new(),
            actions: Vec::new(),
            default_action: None,
            language: None,
            extra_data: Array::new(),
            internal_data: Array::new(),
        }
    }
}

/// A link of a [`ResultItem`].
#[derive(Clone)]
pub struct ResultItemAction {
    pub identifier: String,
    pub label: String,
    /// The identifiers of the icon and its overlay.
    pub icon: Option<(String, Option<String>)>,
    pub url: String,
}

events! {
    /// Dispatched before the form of the live search is shown.
    BeforeLiveSearchFormIsBuiltEvent("Search\\Event") {
        /// `setHints()`: labels, the form shows one of them.
        hints: Vec<String>,
        request: ServerRequest,
        search_demand: SearchDemand,
        /// `setAdditionalViewData()`: more variables for the template.
        additional_view_data: Array,
    }
    /// Dispatched before the live search looks for records other than pages. A search reads this
    /// twice, for the number of records and for the records.
    BeforeSearchInDatabaseRecordProviderEvent("Search\\Event") {
        /// `setSearchPageIds()`: the pages whose records a user finds who is no administrator.
        search_page_ids: Vec<i64>,
        search_demand: SearchDemand,
        ignored_tables: Vec<String>,
    }
    /// Dispatched for each table of a live search. A record has to meet one of the constraints.
    ModifyConstraintsForLiveSearchEvent("Search\\Event") {
        /// SQL conditions; quote values with `Connection::quote()`.
        constraints: Vec<String>,
        table_name: String,
        search_demand: SearchDemand,
    }
    /// Dispatched with the query for each table of a live search.
    ModifyQueryForLiveSearchEvent("Search\\Event") {
        table_name: String,
        /// SQL that each record has to meet in addition.
        conditions: Vec<String>,
    }
    /// Dispatched for each result of a live search.
    ModifyResultItemInLiveSearchEvent("Search\\Event") {
        result_item: ResultItem,
    }
    /// Dispatched with the presets for a download of records, for the form and the download.
    BeforeRecordDownloadPresetsAreDisplayedEvent("RecordList\\Event") {
        database_table: String,
        /// `setPresets()`.
        presets: Vec<DownloadPreset>,
        id: i64,
    }
    /// Dispatched before records are written to a download.
    BeforeRecordDownloadIsExecutedEvent("RecordList\\Event") {
        /// `setHeaderRow()`: the labels by column.
        header_row: Array,
        /// `setRecords()`.
        records: Vec<Array>,
        table: String,
        /// "csv" or "json".
        format: String,
        filename: String,
        id: i64,
        /// `mod.web_list` with dots.
        mod_ts_config: Array,
        columns_to_render: Vec<String>,
        hide_translations: bool,
    }
    /// Dispatched when a user has a new password from the link in a mail.
    PasswordHasBeenResetEvent("Authentication\\Event") {
        user_id: i64,
    }
    /// Dispatched when the regular checks have decided whether the user may edit a record.
    ModifyEditFormUserAccessEvent("Form\\Event") {
        /// `getAccessDeniedException()`.
        access_denied_exception: Option<Error>,
        table_name: String,
        /// "new" or "edit".
        command: String,
        database_row: Array,
        /// `allowUserAccess()`, `denyUserAccess()`.
        user_has_access: bool,
    }
    /// Dispatched before the module Records reads the records of a table.
    ModifyDatabaseQueryForRecordListingEvent("View\\Event") {
        table: String,
        page_id: i64,
        fields: Vec<String>,
        first_result: i64,
        max_results: i64,
        conditions: Vec<String>,
    }
    /// Dispatched with the actions of each record of a list. Listeners may replace and remove them.
    ModifyRecordListRecordActionsEvent("RecordList\\Event") {
        table: String,
        record: Array,
        primary: RecordActions,
        secondary: RecordActions,
        /// `getRecordList()->listURL()`.
        list_url: String,
        uris: BackendUris,
    }
    /// Dispatched with the actions for the selected records of a table.
    ModifyRecordListTableActionsEvent("RecordList\\Event") {
        table: String,
        /// The identifiers; an action that is removed is not shown.
        actions: Vec<String>,
    }
    /// Dispatched with the cells of a record before the row is rendered.
    AfterRecordListRowPreparedEvent("RecordList\\Event") {
        table: String,
        record: Array,
        /// `setData()`: HTML by column.
        data: IndexMap<String, String>,
        list_url: String,
        uris: BackendUris,
    }
    /// Dispatched before the module Layout reads the content of a page.
    ModifyDatabaseQueryForContentEvent("View\\Event") {
        table: String,
        page_id: i64,
        conditions: Vec<String>,
    }
    /// Dispatched when the items of the page tree are ready.
    AfterPageTreeItemsPreparedEvent("Controller\\Event") {
        query: Array,
        search_query: Option<String>,
        /// `setItems()`.
        items: Vec<PageTreeItem>,
    }
    /// Dispatched when the items of the tree of folders are ready.
    AfterFileStorageTreeItemsPreparedEvent("Controller\\Event") {
        query: Array,
        /// `setItems()`.
        items: Vec<FileStorageTreeItem>,
    }
    /// Dispatched before the page tree is searched, after the core's own listeners.
    BeforePageTreeIsFilteredEvent("Tree\\Repository") {
        /// SQL conditions, one of which a page has to meet.
        search_parts: Vec<String>,
        /// Pages that are found, too.
        search_uids: Vec<i64>,
        search_phrase: String,
        conditions: Vec<String>,
    }
    /// Dispatched with the tabs of the link browser.
    ModifyAllowedItemsEvent("Controller\\Event") {
        /// `addAllowedItem()`, `removeAllowedItem()`.
        allowed_items: Vec<String>,
        current_link_parts: Array,
    }
    /// Dispatched for each file the file browser may show.
    IsFileSelectableEvent("ElementBrowser\\Event") {
        file: Rc<File>,
        /// `allowFileSelection()`, `denyFileSelection()`: false hides the file.
        is_file_selectable: bool,
    }
    /// Dispatched with the buttons in the document header of a module.
    ModifyButtonBarEvent("Template\\Components") {
        /// `setButtons()`: a button that is left as it is stays the same; those of the core cannot be
        /// moved to another place.
        buttons: HeaderButtons,
        /// `PageRenderer::loadJavaScriptModule()`.
        java_script_modules: Vec<String>,
        /// The identifier of the route.
        route: String,
        /// The query parameters of the request.
        query: Array,
        /// The parameter `returnUrl` if it stays on this installation, or else the address of the request.
        return_url: String,
        uris: BackendUris,
        labels: BackendLabels,
    }
    /// Dispatched before changes are rolled back with the history.
    BeforeHistoryRollbackStartEvent("History\\Event") {
        /// "ALL", "table:uid" or "table:uid:field".
        rollback_fields: String,
    }
    /// Dispatched when a rollback has ended, also after an error.
    AfterHistoryRollbackFinishedEvent("History\\Event") {
        rollback_fields: String,
    }
    /// Dispatched when the server starts, for each module.
    BeforeModuleCreationEvent("Module") {
        identifier: String,
        /// `setConfiguration()`.
        configuration: Array,
    }
    /// Dispatched before the user is asked for the password again.
    SudoModeRequiredEvent("Security\\SudoMode\\Event") {
        /// The `AccessClaim`: `id`, `subjects`, `instruction`, `origin`, `expiration`.
        claim: Array,
        /// `setVerificationRequired()`: false lets the request pass.
        verification_required: bool,
    }
    /// Dispatched with the password the user entered, before it is checked.
    SudoModeVerifyEvent("Security\\SudoMode\\Event") {
        claim: Array,
        password: String,
        use_install_tool_password: bool,
        /// `setVerified()`: true replaces the check of the password.
        verified: bool,
    }
}

/// Dispatched with the information about the system in the toolbar. Its listeners get Extbase
/// (`Extension::listen()`).
pub struct SystemInformationToolbarCollectorEvent {
    /// `addSystemInformation()`.
    pub information: Vec<SystemInformationEntry>,
    /// `addSystemMessage()`.
    pub messages: Vec<SystemMessage>,
}

impl typo3_extbase::event::Event for SystemInformationToolbarCollectorEvent {
    const CLASS: &'static str =
        "TYPO3\\CMS\\Backend\\Backend\\Event\\SystemInformationToolbarCollectorEvent";
}

/// The values of `InformationStatus`, from the least to the most important.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum InformationStatus {
    Notice,
    Info,
    Ok,
    Warning,
    Error,
}

impl InformationStatus {
    pub(crate) fn value(self) -> &'static str {
        match self {
            Self::Notice => "",
            Self::Info => "info",
            Self::Ok => "success",
            Self::Warning => "warning",
            Self::Error => "danger",
        }
    }
}

pub struct SystemInformationEntry {
    /// A label.
    pub title: String,
    pub value: String,
    pub icon: String,
    pub status: InformationStatus,
}

pub struct SystemMessage {
    /// HTML.
    pub text: String,
    pub status: InformationStatus,
    pub count: i64,
    /// The module the message links to, with its parameters.
    pub module: String,
    pub parameters: String,
}

/// Its listeners get the user and the sites with `Extension::listen()`, after those of
/// `Extension::listen_to_core()`.
impl typo3_extbase::event::Event for ModifyEditFormUserAccessEvent {
    const CLASS: &'static str = <Self as CoreEvent>::CLASS;
}
