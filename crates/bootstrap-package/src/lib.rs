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
pub mod scss;
mod settings;
mod view_helpers;

use typo3_extbase::Extension;
use typo3_frontend::extension::{
    FrontendExtension, PageAssets, data_processor_classes, page_renderer_hooks,
};
use typo3_frontend::{ContentObjectRenderer, Error, LEFT_OUT};
use typo3_php::{Array, Value};

pub use compatibility::{COMPOSER_NAME, Support, missing_files, support};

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
    let extension = extension
        .page_renderer_pre_process(GOOGLE_FONTS, remove_google_fonts)
        .page_renderer_pre_process(scss::HOOK, scss::pre_process);
    view_helpers::register(extension)
}

const GOOGLE_FONTS: &str = class!("Hooks\\PageRenderer\\GoogleFontHook->execute");

/// `GoogleFontHook` keeps a copy of the font here, so that the browsers of the visitors do not ask Google.
/// Without the copy the font is left out for the same reason.
fn remove_google_fonts(
    renderer: &mut ContentObjectRenderer<'_>,
    assets: &mut PageAssets<'_>,
) -> Result<(), Error> {
    for files in [&mut *assets.css_libs, &mut *assets.css_files] {
        files.retain(|address, _| {
            let is_google = address.starts_with("https://fonts.googleapis.com/");
            if is_google {
                renderer.report(format!("{LEFT_OUT}the font from Google Fonts"));
            }
            !is_google
        });
    }
    Ok(())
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
