//! `typo3/cms-beuser`: the module "Users" (`backend_user_management`) and the ViewHelpers of both
//! modules of the extension. Templates and labels come from the files of the extension.
//!
//! The module "Permissions" (`permissions_pages`) is no Extbase module and writes with the
//! DataHandler: its `PermissionController` is part of `typo3-backend`, like the
//! `SwitchUserController` of EXT:backend.

mod controller;
pub mod event;
mod information;
pub mod model;
mod repository;
mod view_helpers;

use typo3_extbase::{Error, Extension};

/// Prefixes a class with the namespace of the extension.
macro_rules! class {
    ($name:literal) => {
        concat!("TYPO3\\CMS\\Beuser\\", $name)
    };
}
use class;

/// The classes of the extension.
pub fn extension() -> Extension {
    let extension = model::classes()
        .into_iter()
        .fold(Extension::new("beuser"), Extension::class);
    let extension = repository::definitions()
        .into_iter()
        .fold(extension, Extension::repository);
    view_helpers::register(extension).controller(controller::BackendUserController)
}

/// An error of the helpers of the backend.
fn backend_error(error: typo3_backend_utility::Error) -> Error {
    error.into()
}
