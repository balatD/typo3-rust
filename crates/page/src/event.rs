//! `Core\Domain\Access\RecordAccessGrantedEvent` and `Core\Domain\Event`.

use indexmap::IndexMap;
use typo3_core::CoreEvent;

use crate::{Context, Record};

/// Dispatched before the access of a frontend user to a record is checked.
pub struct RecordAccessGrantedEvent {
    pub table: String,
    /// `updateRecord()`: the record the regular checks see, if no listener decides.
    pub record: Record,
    pub context: Context,
    /// `setAccessGranted()`: the first listener that decides ends the propagation, and nothing else
    /// is checked.
    pub access_granted: Option<bool>,
}

impl CoreEvent for RecordAccessGrantedEvent {
    const CLASS: &'static str = "TYPO3\\CMS\\Core\\Domain\\Access\\RecordAccessGrantedEvent";

    fn is_propagation_stopped(&self) -> bool {
        self.access_granted.is_some()
    }
}

/// Dispatched before `PageRepository::getPage()` reads a page.
pub struct BeforePageIsRetrievedEvent {
    /// `setPageId()`.
    pub page_id: i64,
    /// `skipGroupAccessCheck()`, `respectGroupAccessCheck()`.
    pub skip_group_access_check: bool,
    pub context: Context,
    /// `setPage()`: this page instead, without any check.
    pub page: Option<Record>,
}

impl CoreEvent for BeforePageIsRetrievedEvent {
    const CLASS: &'static str = "TYPO3\\CMS\\Core\\Domain\\Event\\BeforePageIsRetrievedEvent";
}

/// Dispatched with the conditions that hide records from frontend queries.
pub struct ModifyDefaultConstraintsForDatabaseQueryEvent {
    pub table: String,
    pub table_alias: String,
    /// `setConstraints()`: SQL conditions by name, all of which a record has to meet. Quote values
    /// with `Connection::quote()`.
    pub constraints: IndexMap<String, String>,
    pub enable_fields_to_ignore: Vec<String>,
    pub context: Context,
}

impl CoreEvent for ModifyDefaultConstraintsForDatabaseQueryEvent {
    const CLASS: &'static str =
        "TYPO3\\CMS\\Core\\Domain\\Event\\ModifyDefaultConstraintsForDatabaseQueryEvent";
}
