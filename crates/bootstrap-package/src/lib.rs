//! The PHP code of [bk2k/bootstrap-package](https://github.com/benjaminkott/bootstrap_package) by Benjamin
//! Kott, MIT (see `LICENSE`), in Rust. Templates, TypoScript, SCSS, images and the TCA are those of the
//! extension in the project.
//!
//! Not here: Google Fonts (the original loads them from Google), the icon wizard, the version in the
//! toolbar and the upgrade wizards.

mod compatibility;
mod condition;
mod data_processing;
mod external_media;
mod icon;
mod image_variants;
mod settings;
mod view_helpers;

use typo3_extbase::Extension;
use typo3_frontend::extension::{FrontendExtension, data_processor_classes, page_renderer_hooks};
use typo3_php::{Array, Value};

pub use compatibility::{COMPOSER_NAME, Support, support};

/// A class of the extension.
macro_rules! class {
    ($name:literal) => {
        concat!("BK2K\\BootstrapPackage\\", $name)
    };
}
pub(crate) use class;

pub fn extension() -> Extension {
    let mut extension = Extension::new("bootstrap_package").condition_provider(condition::provider);
    for (class, process) in data_processing::PROCESSORS {
        extension = extension.data_processor(class, None, process);
    }
    view_helpers::register(extension)
}

/// Whether the code has a counterpart for a class of the original.
pub fn covers(class: &str) -> bool {
    let class = class.trim_start_matches('\\');
    let extension = extension();
    let functions = page_renderer_hooks(&extension);
    let hooks = functions.filter_map(|function| function.split("->").next());
    data_processor_classes(&extension)
        .chain(extension.view_helper_classes())
        .chain(hooks)
        .any(|covered| covered == class)
}

fn as_array(value: &Value) -> Option<&Array> {
    match value {
        Value::Array(array) => Some(array),
        _ => None,
    }
}
