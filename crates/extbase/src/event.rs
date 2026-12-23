//! `TYPO3\CMS\Extbase\Event`: the PSR-14 events Extbase dispatches. What a listener may replace is
//! read again after the dispatch, changes of other fields have no effect.
//!
//! An extension declares its own events by implementing [`Event`] and dispatches them with
//! [`Extbase::dispatch`]. The events of the core are here as far as extensions cause them.

use std::any::Any;
use std::rc::Rc;

use typo3_authentication::password_policy::ContextData;
use typo3_mail::FluidEmail;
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

/// Dispatched before the password policy checks a new password.
pub struct EnrichPasswordValidationContextDataEvent {
    /// `getContextData()`, which listeners may change.
    pub context_data: ContextData,
    pub user_data: Array,
    pub initiating_class: String,
}

impl Event for EnrichPasswordValidationContextDataEvent {
    const CLASS: &'static str =
        "TYPO3\\CMS\\Core\\PasswordPolicy\\Event\\EnrichPasswordValidationContextDataEvent";
}

/// Dispatched before a mail is rendered and sent.
pub struct BeforeMailerSentMessageEvent {
    /// `getMessage()`, `setMessage()`.
    pub message: FluidEmail,
}

impl Event for BeforeMailerSentMessageEvent {
    const CLASS: &'static str = "TYPO3\\CMS\\Core\\Mail\\Event\\BeforeMailerSentMessageEvent";
}

/// Dispatched when the transport has taken the mail.
pub struct AfterMailerSentMessageEvent {
    pub message: FluidEmail,
}

impl Event for AfterMailerSentMessageEvent {
    const CLASS: &'static str = "TYPO3\\CMS\\Core\\Mail\\Event\\AfterMailerSentMessageEvent";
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
        }
        Ok(Some(event))
    }
}
