//! The events of the form framework. A listener gets the event of its type with
//! [`Extension::event_listener`](typo3_extbase::Extension::event_listener); fields with a setter
//! are read again afterwards.

use typo3_extbase::event::Event;
use typo3_php::Array;

use crate::class;

/// A form definition was read, before TypoScript changes it.
pub struct AfterFormDefinitionLoadedEvent {
    /// `setFormDefinition()`.
    pub form_definition: Array,
    pub persistence_identifier: String,
    pub cache_key: String,
}

impl Event for AfterFormDefinitionLoadedEvent {
    const CLASS: &'static str = class!("Mvc\\Persistence\\Event\\AfterFormDefinitionLoadedEvent");
}
