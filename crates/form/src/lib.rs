//! `typo3/cms-form`: forms that are described by YAML. Templates, labels, TypoScript and the
//! configuration of the form elements come from the files of the extension.

pub mod security;

use std::rc::Rc;

use typo3_extbase::Extension;

/// The classes of the extension.
pub fn extension() -> Extension {
    let guard = Rc::new(security::FormDefinitionPersistenceGuard::default());
    let hook = security::FormDefinitionDataHandlerHook(guard.clone());
    Extension::new("form")
        .provide(guard)
        .data_handler_hook(security::HOOK, hook)
}
