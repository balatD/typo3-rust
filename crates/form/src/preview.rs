//! The page of a form as the form editor shows it (`FormEditorController::renderFormPageAction()`).

use std::collections::HashMap;
use std::rc::Rc;

use typo3_extbase::mvc::Request;
use typo3_extbase::{Extbase, Result};
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

use crate::runtime::FormRuntime;
use crate::{Forms, model};

/// Renders a page of a definition that need not be stored. The persistence identifier is that of
/// the form in the editor, and
/// `content_previews` renders the content elements by their uid.
pub fn render_preview(
    extbase: &Rc<Extbase>,
    request: &Rc<Request>,
    definition: &Array,
    prototype: Option<&str>,
    page_index: i64,
    persistence_identifier: Option<&str>,
    content_previews: impl FnOnce() -> Result<HashMap<i64, String>>,
) -> Result<String> {
    let mut definition = definition.clone();
    definition.set_at(&["renderingOptions", "previewMode"], Value::Bool(true));
    let forms = Forms::new(extbase, None);
    let form = model::build(&forms, &definition, prototype)?;
    if let Some(identifier) = persistence_identifier {
        form.root()
            .set_rendering_option("formPersistenceIdentifier", &identifier.into());
    }
    let runtime = FormRuntime::bind(form, request.clone())?;
    runtime.override_current_page(page_index)?;
    runtime.content_previews.replace(content_previews()?);
    runtime.render()
}
