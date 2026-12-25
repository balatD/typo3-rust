//! `Core\Authentication\Event` and the events of the user authentication of the frontend and the
//! backend.

use indexmap::IndexMap;
use typo3_core::CoreEvent;
use typo3_php::Array;

use crate::mfa::{Properties, Provider};
use crate::password_policy::ContextData;
use crate::security::ReceivedRequestToken;
use crate::session::UserSession;
use crate::{BackendUser, Error, FrontendUser, LoginData, LoginRequest};

/// `AbstractUserAuthentication` as the events have it.
#[derive(Clone)]
pub enum User {
    Backend(Box<BackendUser>),
    Frontend(Box<FrontendUser>),
}

impl User {
    /// `$user->user`: the record of the user, `None` if nobody is logged in.
    pub fn record(&self) -> Option<&Array> {
        match self {
            Self::Backend(user) => user.user.as_ref(),
            Self::Frontend(user) => user.user.as_ref(),
        }
    }

    /// `isBackendAttempt()`.
    pub fn is_backend(&self) -> bool {
        matches!(self, Self::Backend(_))
    }
}

/// What the events have of the PSR-7 request.
#[derive(Debug, Clone, Default)]
pub struct EventRequest {
    pub cookies: IndexMap<String, String>,
    pub query: Array,
    pub body: Option<Array>,
    pub remote_address: String,
}

impl EventRequest {
    pub fn new(request: &LoginRequest<'_>, remote_address: &str) -> Self {
        Self {
            cookies: request.cookies.clone(),
            query: request.query.clone(),
            body: request.body.cloned(),
            remote_address: remote_address.to_string(),
        }
    }
}

/// Dispatched when the groups of a user and their subgroups are resolved.
pub struct AfterGroupsResolvedEvent {
    /// "be_groups" or "fe_groups".
    pub source_database_table: String,
    /// `setGroups()`: the records, subgroups before the group that has them.
    pub groups: Vec<Array>,
    pub original_group_ids: Vec<i64>,
    pub user_data: Array,
}

/// Dispatched when the groups of a frontend user are resolved, also without a user.
pub struct ModifyResolvedFrontendGroupsEvent {
    pub user: FrontendUser,
    /// `setGroups()`.
    pub groups: Vec<Array>,
    pub request: EventRequest,
}

/// Dispatched when a user has logged in. An error refuses the login of this request.
pub struct AfterUserLoggedInEvent {
    /// The user, whose changes stay.
    pub user: User,
    pub request: EventRequest,
}

/// Dispatched when a login failed.
pub struct LoginAttemptFailedEvent {
    pub user: User,
    pub request: EventRequest,
    /// Without the password.
    pub login_data: LoginData,
}

/// Dispatched when the code of the second step of a login is wrong.
pub struct MfaVerificationFailedEvent {
    pub user: BackendUser,
    pub request: EventRequest,
    pub provider: Provider,
    /// Those of all providers after this attempt.
    pub properties: Properties,
}

impl MfaVerificationFailedEvent {
    /// `isProviderLocked()`.
    pub fn is_provider_locked(&self) -> bool {
        self.provider.is_locked(&self.properties)
    }
}

/// Dispatched before the password policy checks a new password.
pub struct EnrichPasswordValidationContextDataEvent {
    /// `getContextData()`, which listeners may change.
    pub context_data: ContextData,
    pub user_data: Array,
    pub initiating_class: String,
}

/// Dispatched before the request token of a login is checked.
pub struct BeforeRequestTokenProcessedEvent {
    pub user: User,
    pub request: EventRequest,
    /// `setRequestToken()`.
    pub request_token: ReceivedRequestToken,
}

/// Dispatched before the session of a user is removed.
pub struct BeforeUserLogoutEvent {
    pub user: User,
    pub user_session: UserSession,
    /// `disableRegularLogoutProcess()` sets it to false: the user stays logged in.
    pub should_logout: bool,
}

/// Dispatched before an administrator continues as another user.
pub struct SwitchUserEvent {
    pub session_id: String,
    pub target_user: Array,
    pub current_user: Array,
}

/// Dispatched before the user TSconfig of the extensions is read.
pub struct BeforeLoadedUserTsConfigEvent {
    /// `addTsConfig()`: TSconfig before that of the extensions.
    pub ts_config: Vec<String>,
}

macro_rules! classes {
    ($($event:ident = $class:literal,)*) => {
        $(impl CoreEvent for $event {
            const CLASS: &'static str = $class;
        })*
    };
}

classes! {
    AfterGroupsResolvedEvent = "TYPO3\\CMS\\Core\\Authentication\\Event\\AfterGroupsResolvedEvent",
    ModifyResolvedFrontendGroupsEvent =
        "TYPO3\\CMS\\Frontend\\Authentication\\ModifyResolvedFrontendGroupsEvent",
    AfterUserLoggedInEvent = "TYPO3\\CMS\\Core\\Authentication\\Event\\AfterUserLoggedInEvent",
    LoginAttemptFailedEvent = "TYPO3\\CMS\\Core\\Authentication\\Event\\LoginAttemptFailedEvent",
    MfaVerificationFailedEvent =
        "TYPO3\\CMS\\Core\\Authentication\\Event\\MfaVerificationFailedEvent",
    EnrichPasswordValidationContextDataEvent =
        "TYPO3\\CMS\\Core\\PasswordPolicy\\Event\\EnrichPasswordValidationContextDataEvent",
    BeforeRequestTokenProcessedEvent =
        "TYPO3\\CMS\\Core\\Authentication\\Event\\BeforeRequestTokenProcessedEvent",
    BeforeUserLogoutEvent = "TYPO3\\CMS\\Core\\Authentication\\Event\\BeforeUserLogoutEvent",
    BeforeLoadedUserTsConfigEvent =
        "TYPO3\\CMS\\Core\\TypoScript\\IncludeTree\\Event\\BeforeLoadedUserTsConfigEvent",
    SwitchUserEvent = "TYPO3\\CMS\\Backend\\Authentication\\Event\\SwitchUserEvent",
}

impl From<typo3_core::EventError> for Error {
    fn from(error: typo3_core::EventError) -> Self {
        match error.into_exception() {
            Ok((class, code, message)) => Error::exception(&class, code, message),
            Err(what) => Error::Unsupported(what),
        }
    }
}

impl LoginData {
    /// `removeSensitiveLoginDataForLoggingInfo()`.
    pub(crate) fn without_password(&self) -> Self {
        Self {
            uident: "********".into(),
            uident_text: "********".into(),
            ..self.clone()
        }
    }
}
