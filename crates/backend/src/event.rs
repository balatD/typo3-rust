//! The events of the backend for the listeners of extensions.
//!
//! Upstream gives listeners the `QueryBuilder` of a list. Here they get `conditions`, SQL that each
//! record has to meet in addition; quote values with `Connection::quote()`.

use std::rc::Rc;

use typo3_core::CoreEvent;
use typo3_csp::{Policy, Report, Suggestion};
use typo3_php::Array;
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

events! {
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
