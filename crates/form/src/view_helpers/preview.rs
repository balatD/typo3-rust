//! The ViewHelpers `formvh:be.*` of the form editor.

use std::any::Any;

use typo3_extbase::validation::format_size;
use typo3_fluid::view_helper::ArgumentDefinitions;
use typo3_fluid::{Invocation, Result, ViewHelper};
use typo3_fluid_typo3::php::to_int;
use typo3_fluid_typo3::resource::files_of;
use typo3_php::Value;

use super::{argument, form_runtime, with_default};
use crate::class;

/// `formvh:be.maximumFileSize`: what the server accepts, "10M".
pub(super) struct MaximumFileSize;

impl ViewHelper for MaximumFileSize {
    fn class_name(&self) -> &str {
        class!("ViewHelpers\\Be\\MaximumFileSizeViewHelper")
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let files = files_of(&this.rendering_context())?;
        let size = files.fal().configuration.max_upload_file_size * 1024;
        let size = format_size(size, "|k|M|G|T|P|E|Z|Y");
        // Validators take whole numbers only
        let unit = size.trim_start_matches(|char: char| char.is_ascii_digit() || char == '.');
        let number = size.split('.').next().unwrap_or_default();
        Ok(format!("{}{unit}", number.trim_end_matches(unit)).into())
    }
}

/// `formvh:be.renderContentElementPreview`: the content element in the preview of the form editor.
pub(super) struct RenderContentElementPreview;

impl ViewHelper for RenderContentElementPreview {
    fn class_name(&self) -> &str {
        class!("ViewHelpers\\Be\\RenderContentElementPreviewViewHelper")
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        argument(arguments, "contentElementUid", "int")?;
        with_default(arguments, "formPersistenceIdentifier", "string", "")
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let uid = to_int(&this.argument("contentElementUid"));
        let runtime = form_runtime(this)?;
        let previews = runtime.content_previews.borrow();
        let preview = previews.get(&uid).ok_or_else(|| {
            typo3_fluid_typo3::unsupported("content elements outside of the form definition")
        })?;
        Ok(preview.as_str().into())
    }
}
