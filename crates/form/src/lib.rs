//! `typo3/cms-form`: forms that are described by YAML. Templates, labels, TypoScript and the
//! configuration of the form elements come from the files of the extension.

use typo3_extbase::Extension;

/// The classes of the extension.
pub fn extension() -> Extension {
    Extension::new("form")
}
