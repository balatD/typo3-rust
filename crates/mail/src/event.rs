//! `Core\Mail\Event`: the events of `Mailer::send()`.

use typo3_core::CoreEvent;

use crate::FluidEmail;

/// Dispatched before a mail is rendered and sent.
pub struct BeforeMailerSentMessageEvent {
    /// `getMessage()`, `setMessage()`.
    pub message: FluidEmail,
}

impl CoreEvent for BeforeMailerSentMessageEvent {
    const CLASS: &'static str = "TYPO3\\CMS\\Core\\Mail\\Event\\BeforeMailerSentMessageEvent";
}

/// Dispatched when the transport has taken the mail.
pub struct AfterMailerSentMessageEvent {
    pub message: FluidEmail,
}

impl CoreEvent for AfterMailerSentMessageEvent {
    const CLASS: &'static str = "TYPO3\\CMS\\Core\\Mail\\Event\\AfterMailerSentMessageEvent";
}
