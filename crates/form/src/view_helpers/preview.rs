//! `formvh:be.renderContentElementPreview`: the content element in the preview of the form editor.

use std::any::Any;

use typo3_fluid::view_helper::ArgumentDefinitions;
use typo3_fluid::{Invocation, Result, ViewHelper};
use typo3_php::Value;

use super::{argument, with_default};
use crate::class;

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

    fn render(&self, _: &Invocation) -> Result<Value> {
        Err(typo3_fluid_typo3::unsupported(
            "the preview of a content element in the form editor",
        ))
    }
}
