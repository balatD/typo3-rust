//! Mails: `Mail\FluidEmail` with `TemplatedEmailFactory`, the messages of symfony/mime as far as
//! they need it, and `Mail\Mailer` with the transports "mbox" and "null". Other transports answer
//! `Unsupported`; attachments, signatures and spools are not ported.

mod fluid_email;
mod header;
mod message;
mod transport;

pub use fluid_email::{FluidEmail, TemplatePathOverrides};
pub use message::{Address, Email};
pub use transport::Mailer;

pub type Result<T> = std::result::Result<T, typo3_fluid::Exception>;
