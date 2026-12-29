//! Extbase, ported from `typo3/sysext/extbase`, for extensions whose classes are written in Rust.
//!
//! PHP classes do not run. An [`Extension`] declares its classes under their PHP names (models as
//! [`reflection::ClassSchema`], controllers, repositories, validators, …), everything else of it
//! (TCA, TypoScript, FlexForms, templates, plugin registration) comes from its files. A class
//! that is not declared answers [`Error::Unsupported`].
//!
//! A host (frontend or backend) implements [`HostServices`] and creates one [`Extbase`] for each
//! request; it stands for the DI container and holds the singletons.

mod backend_access;
pub mod command;
pub mod configuration;
mod container;
pub mod domain;
pub mod domain_object;
pub mod error;
pub mod event;
mod exception;
mod extension;
pub mod form_node;
mod mail;
pub mod middleware;
pub mod mvc;
pub mod pagination;
pub mod persistence;
pub mod property;
pub mod reflection;
mod service;
mod translation;
pub mod validation;
pub mod view_helpers;

pub use backend_access::link_service;
pub use container::Extbase;
pub use exception::{Error, Exception, Result, is_php_error};
pub use extension::{ItemsField, 
    AuthorizationCallback, ContentPreview, CoreServices, CoreTypeConstructor, EventListener,
    Extension, PreviewRenderer, Registry, ValueClass, ViewHelperFactory, hook_services,
};
pub use service::{
    ConditionResolver, HostServices, HttpRequest, PROPAGATE_RESPONSE, Propagation,
    exception_of_status, status_of_exception,
};
pub use typo3_datahandler::{Evaluation, Hooks as DataHandlerHooks};
