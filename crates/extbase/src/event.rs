//! `TYPO3\CMS\Extbase\Event`: the PSR-14 events Extbase dispatches. What a listener may replace is
//! read again after the dispatch, changes of other fields have no effect.
//!
//! An extension declares its own events by implementing [`Event`] and dispatches them with
//! [`Extbase::dispatch`]. The events of the core are here as far as extensions cause them.

use std::any::Any;
use std::rc::Rc;

use typo3_php::Array;

use crate::domain_object::DomainObject;
use crate::mvc::{ActionArguments, Request, Response};
use crate::persistence::Query;
use crate::property::file_upload::FileUploadConfiguration;
use crate::reflection::{Authorize, RateLimit};
use crate::{Extbase, Result};

/// An event with its class name in PHP.
pub trait Event: Any {
    const CLASS: &'static str;

    /// `StoppableEventInterface`: the remaining listeners are not called.
    fn is_propagation_stopped(&self) -> bool {
        false
    }
}

macro_rules! events {
    ($($(#[$doc:meta])* $name:ident($namespace:literal) { $($(#[$field_doc:meta])* $field:ident: $type:ty,)* })*) => {
        $(
            $(#[$doc])*
            pub struct $name {
                $($(#[$field_doc])* pub $field: $type,)*
            }

            impl Event for $name {
                const CLASS: &'static str = concat!(
                    "TYPO3\\CMS\\Extbase\\Event\\", $namespace, "\\", stringify!($name)
                );
            }
        )*
    };
}

events! {
    BeforeFlexFormConfigurationOverrideEvent("Configuration") {
        framework_configuration: Array,
        original_flex_form_configuration: Array,
        /// `setFlexFormConfiguration()`.
        flex_form_configuration: Array,
    }
    AfterRequestDispatchedEvent("Mvc") {
        request: Request,
        response: Response,
    }
    BeforeActionAuthorizationDeniedEvent("Mvc") {
        request: Rc<Request>,
        controller_class_name: String,
        action_method_name: String,
        authorize: Authorize,
        failure_reason: AuthorizationFailureReason,
        /// `setResponse()`: answers instead of the "access denied" page.
        response: Option<Response>,
    }
    BeforeActionCallEvent("Mvc") {
        controller_class_name: String,
        action_method_name: String,
        prepared_arguments: ActionArguments,
        request: Rc<Request>,
    }
    BeforeActionRateLimitResponseEvent("Mvc") {
        request: Rc<Request>,
        controller_class_name: String,
        action_method_name: String,
        rate_limit: RateLimit,
        /// `setResponse()`.
        response: Response,
    }
    AfterObjectThawedEvent("Persistence") {
        object: Rc<DomainObject>,
        record: Array,
    }
    EntityAddedToPersistenceEvent("Persistence") {
        object: Rc<DomainObject>,
    }
    EntityFinalizedAfterPersistenceEvent("Persistence") {
        object: Rc<DomainObject>,
    }
    EntityPersistedEvent("Persistence") {
        object: Rc<DomainObject>,
    }
    EntityRemovedFromPersistenceEvent("Persistence") {
        object: Rc<DomainObject>,
    }
    EntityUpdatedInPersistenceEvent("Persistence") {
        object: Rc<DomainObject>,
    }
    ModifyQueryBeforeFetchingObjectCountEvent("Persistence") {
        /// `setQuery()`.
        query: Query,
    }
    ModifyQueryBeforeFetchingObjectDataEvent("Persistence") {
        /// `setQuery()`.
        query: Query,
    }
    ModifyResultAfterFetchingObjectCountEvent("Persistence") {
        query: Query,
        /// `setResult()`.
        result: usize,
    }
    ModifyResultAfterFetchingObjectDataEvent("Persistence") {
        query: Query,
        /// `setResult()`.
        result: Vec<Array>,
    }
    ModifyUploadedFileTargetFilenameEvent("Service") {
        /// `setTargetFilename()`.
        target_filename: String,
        configuration: FileUploadConfiguration,
    }
}

/// The identifier of a data structure of a flex field, before it is parsed.
pub struct AfterFlexFormDataStructureIdentifierInitializedEvent {
    pub table_name: String,
    pub field_name: String,
    pub row: Array,
    /// `setIdentifier()`.
    pub identifier: Array,
}

impl Event for AfterFlexFormDataStructureIdentifierInitializedEvent {
    const CLASS: &'static str = "TYPO3\\CMS\\Core\\Configuration\\Event\\AfterFlexFormDataStructureIdentifierInitializedEvent";
}

pub struct AfterFlexFormDataStructureParsedEvent {
    /// `setDataStructure()`.
    pub data_structure: Array,
    pub identifier: Array,
}

impl Event for AfterFlexFormDataStructureParsedEvent {
    const CLASS: &'static str =
        "TYPO3\\CMS\\Core\\Configuration\\Event\\AfterFlexFormDataStructureParsedEvent";
}

/// `Security\AuthorizationFailureReason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthorizationFailureReason {
    NotLoggedIn,
    MissingGroup,
    CallbackDenied,
}

impl Extbase {
    /// `EventDispatcher::dispatch()`: the event after its listeners, `None` without any.
    pub fn dispatch<E: Event>(&self, event: impl FnOnce() -> E) -> Result<Option<E>> {
        let listeners = self.registry().event_listeners(E::CLASS);
        if listeners.is_empty() {
            return Ok(None);
        }
        let mut event = event();
        for listener in listeners {
            listener(&mut event, self)?;
            if event.is_propagation_stopped() {
                break;
            }
        }
        Ok(Some(event))
    }
}
