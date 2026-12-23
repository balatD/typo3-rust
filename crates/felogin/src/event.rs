//! `Event`: what listeners of other extensions can take part in. A listener gets the event of its
//! type with [`Extension::event_listener`](typo3_extbase::Extension::event_listener); fields with
//! a setter are read again afterwards. The controller of the confirmed events is not passed on.

use std::rc::Rc;

use typo3_extbase::event::Event;
use typo3_extbase::mvc::Request;
use typo3_fluid::TemplateView;
use typo3_mail::FluidEmail;
use typo3_php::Array;

use crate::class;

macro_rules! events {
    ($($(#[$doc:meta])* $name:ident($class:literal) { $($(#[$field_doc:meta])* $field:ident: $type:ty,)* })*) => {
        $(
            $(#[$doc])*
            pub struct $name {
                $($(#[$field_doc])* pub $field: $type,)*
            }

            impl Event for $name {
                const CLASS: &'static str = class!($class);
            }
        )*
    };
}

events! {
    /// The login succeeded.
    LoginConfirmedEvent("Event\\LoginConfirmedEvent") {
        view: TemplateView,
        request: Rc<Request>,
    }
    /// The logout succeeded.
    LogoutConfirmedEvent("Event\\LogoutConfirmedEvent") {
        view: TemplateView,
        request: Rc<Request>,
    }
    LoginErrorOccurredEvent("Event\\LoginErrorOccurredEvent") {
        request: Rc<Request>,
    }
    /// Before the login form is rendered.
    ModifyLoginFormViewEvent("Event\\ModifyLoginFormViewEvent") {
        view: TemplateView,
        request: Rc<Request>,
    }
    BeforeRedirectEvent("Event\\BeforeRedirectEvent") {
        login_type: String,
        /// `setRedirectUrl()`; an empty one cancels the redirect. It is not validated again.
        redirect_url: String,
        request: Rc<Request>,
    }
    ModifyRedirectUrlValidationResultEvent("Event\\ModifyRedirectUrlValidationResultEvent") {
        redirect_url: String,
        /// `setValidationResult()`: whether a redirect to the address is allowed.
        validation_result: bool,
        request: Rc<Request>,
    }
    /// Before a new password is stored.
    PasswordChangeEvent("Event\\PasswordChangeEvent") {
        user: Array,
        password_hash: String,
        raw_password: String,
        request: Rc<Request>,
    }
    SendRecoveryEmailEvent("Event\\SendRecoveryEmailEvent") {
        /// `getEmail()`, which listeners may change.
        email: FluidEmail,
        /// `getUserInformation()`, without the password.
        user: Array,
    }
}
