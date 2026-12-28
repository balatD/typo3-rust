//! The events of the form framework. A listener gets the event of its type with
//! [`Extension::event_listener`](typo3_extbase::Extension::event_listener); fields with a setter
//! are read again afterwards.

use std::rc::Rc;

use typo3_extbase::event::Event;
use typo3_extbase::mvc::Request;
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

macro_rules! form_events {
    ($($(#[$doc:meta])* $name:ident)*) => {
        $(
            $(#[$doc])*
            pub struct $name {
                pub form_persistence_identifier: String,
                pub form: Array,
                pub request: Rc<Request>,
            }

            impl Event for $name {
                const CLASS: &'static str =
                    concat!("TYPO3\\CMS\\Form\\Event\\", stringify!($name));
            }
        )*
    };
}

form_events! {
    /// Listeners may change the identifier and the form.
    BeforeFormIsCreatedEvent
    /// Listeners may change the identifier and the copy.
    BeforeFormIsDuplicatedEvent
}

/// Before a form without references is deleted.
pub struct BeforeFormIsDeletedEvent {
    pub form_persistence_identifier: String,
    pub request: Rc<Request>,
    /// The form stays, and the user sees that it cannot be deleted.
    pub prevent_deletion: bool,
}

impl Event for BeforeFormIsDeletedEvent {
    const CLASS: &'static str = class!("Event\\BeforeFormIsDeletedEvent");

    fn is_propagation_stopped(&self) -> bool {
        self.prevent_deletion
    }
}
