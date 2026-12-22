//! `TYPO3\CMS\Extbase\Error`: messages and the results of property mapping and validation.

mod message;
mod result;

pub use message::{Message, MessageKind};
pub use result::ErrorResult;
