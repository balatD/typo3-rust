//! `TYPO3\CMS\Extbase\Mvc`, `Core\Bootstrap`, `Http\ForwardResponse`, `Authorization` and
//! `Service\{ExtensionService, CacheService}`. `Service\FileHandlingService` (`#[FileUpload]`)
//! is not ported: requests it would handle answer [`crate::Error::Unsupported`].

mod authorization;
mod bootstrap;
mod cache_service;
mod controller;
mod dispatcher;
pub mod extension_service;
mod hash;
mod json_view;
mod module_view;
mod request;
mod request_builder;
mod response;
mod trusted_properties;
mod uri_builder;

pub use bootstrap::{BackendModule, Bootstrap, PluginContent, PluginOutcome};
pub use cache_service::CacheService;
pub use controller::{
    ActionArguments, ActionContext, Argument, Controller, Redirect, View, attach_request,
    flash_message_queue,
};
pub use dispatcher::Dispatcher;
pub(crate) use hash::{HashScope, append_hmac};
pub use json_view::JsonView;
pub use module_view::{ModuleRenderer, ModuleView};
pub use request::Request;
pub use response::{Forward, Response};
pub(crate) use trusted_properties::token as trusted_properties_token;
pub use uri_builder::{ActionTarget, UriBuilder};
