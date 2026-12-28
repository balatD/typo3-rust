//! What extensions take part in: the events of the core for [`Extension::core_event_listener`], and
//! the hooks of the DataHandler for [`Extension::data_handler_hook`]. The events for
//! [`Extension::event_listener`] are in `typo3_extbase::event` and `typo3_felogin::event`.
//!
//! ```
//! use typo3_extbase::Extension;
//! use typo3_php::Array;
//! use typo3_server::event::{DataHandlerHook, HookContext, HookError};
//!
//! const TABLE: &str = "tx_booklist_domain_model_item";
//!
//! struct Guard;
//!
//! impl DataHandlerHook for Guard {
//!     fn check_record_update_access(
//!         &self,
//!         table: &str,
//!         _uid: i64,
//!         _fields: &Array,
//!         access: Option<bool>,
//!         context: &mut HookContext,
//!     ) -> Result<Option<bool>, HookError> {
//!         if table == TABLE && !context.user.is_admin() {
//!             return Ok(Some(false));
//!         }
//!         Ok(access)
//!     }
//! }
//!
//! Extension::new("book_list").data_handler_hook("Vendor\\BookList\\Hooks\\Guard", Guard);
//! ```
//!
//! [`Extension::core_event_listener`]: typo3_extbase::Extension::core_event_listener
//! [`Extension::data_handler_hook`]: typo3_extbase::Extension::data_handler_hook
//! [`Extension::event_listener`]: typo3_extbase::Extension::event_listener

pub use typo3_authentication::event::*;
pub use typo3_backend::event::*;
pub use typo3_core::CoreEvent;
pub use typo3_csp::{Mode, Mutation, Policy, Source, Suggestion};
pub use typo3_datahandler::{
    AccessListContext, DataHandlerHook, Error as HookError, HookCommand, HookContext,
};
pub use typo3_frontend::Response;
pub use typo3_frontend::event::*;
pub use typo3_mail::event::*;
pub use typo3_page::event::*;
pub use typo3_page::{Field, Record};
pub use typo3_resource::event::*;
pub use typo3_seo::event::*;
