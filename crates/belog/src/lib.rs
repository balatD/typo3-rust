//! `typo3/cms-belog`: the module "Log" (`system_log`). Templates, labels and the TypoScript come
//! from the files of the extension. The message about new errors in the system information
//! (`SystemInformationEventListener`) is part of `typo3-backend`.

mod constraint;
mod controller;
mod repository;
mod view_helpers;

use std::rc::Rc;

use typo3_extbase::Extension;

/// Prefixes a class with the namespace of the extension.
macro_rules! class {
    ($name:literal) => {
        concat!("TYPO3\\CMS\\Belog\\", $name)
    };
}
use class;

/// The classes of the extension.
pub fn extension() -> Extension {
    Extension::new("belog")
        .class(constraint::schema())
        .controller(controller::BackendLogController)
        .view_helper(class!("ViewHelpers\\FormatDetailsViewHelper"), || {
            Rc::new(view_helpers::FormatDetails)
        })
        .view_helper(class!("ViewHelpers\\UsernameViewHelper"), || {
            Rc::new(view_helpers::Username)
        })
        .view_helper(class!("ViewHelpers\\WorkspaceTitleViewHelper"), || {
            Rc::new(view_helpers::WorkspaceTitle)
        })
}
