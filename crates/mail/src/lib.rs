//! Mails: `Mail\FluidEmail` with `TemplatedEmailFactory`, the messages of symfony/mime as far as
//! they need it, and `Mail\Mailer` with the transports "smtp", "sendmail", "mbox", "null" and "dsn"
//! for these. Other transports answer `Unsupported`; attachments, signatures and spools are not
//! ported.

pub mod event;
mod fluid_email;
mod header;
mod message;
mod smtp;
mod stream;
mod transport;

pub use fluid_email::{FluidEmail, TemplatePathOverrides};
pub use message::{Address, Attachment, Email};
pub use transport::Mailer;

pub type Result<T> = std::result::Result<T, typo3_fluid::Exception>;
