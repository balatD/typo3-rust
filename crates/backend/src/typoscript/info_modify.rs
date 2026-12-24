//! `InfoModifyController`: the TypoScript record of a page, or creating one.

use typo3_backend_utility::php::get_string;
use typo3_frontend::Response;
use typo3_php::{Array, Value};

use super::{Module, RECORDS_OVERVIEW, list, template};
use crate::Error;

const LABEL: &str = "locallang_info.xlf:submodule.title";

pub(super) fn handle_request(module: &mut Module<'_, '_, '_>) -> Result<Response, Error> {
    if module.page_uid == 0 {
        return module.redirect(RECORDS_OVERVIEW, &Array::new());
    }
    if let Some(response) = module.create_template()? {
        return Ok(response);
    }
    let templates = module.templates(module.page_uid)?;
    if templates.is_empty() {
        return module.no_template_action(LABEL, "InfoModifyNoTemplate");
    }
    let Some(page) = module.page_record(module.page_uid)? else {
        return module.redirect_without_page(RECORDS_OVERVIEW);
    };
    let requested = module
        .body("selectedTemplate")
        .or_else(|| module.query("selectedTemplate"))
        .cloned();
    let selected = module.select_template(&templates, requested)?;
    let record = template(&templates, selected).cloned().unwrap_or_default();
    let lines = |field: &str| {
        let source = get_string(&record, field);
        let trimmed = typo3_core::php::trim(&source);
        let is_empty = trimmed.is_empty() || trimmed == "0";
        let lines = if is_empty {
            0
        } else {
            source.split('\n').count()
        };
        Value::Int(lines as i64)
    };
    let view = module.page_view(&page, LABEL)?;
    let variables: Array = [
        ("pageUid", Value::Int(module.page_uid)),
        (
            "previousPage",
            Value::Array(module.closest_page_with_template()?),
        ),
        ("numberOfConstantsLines", lines("constants")),
        ("numberOfSetupLines", lines("config")),
        ("templateRecord", Value::Array(record)),
        ("allTemplatesOnPage", list(templates)),
    ]
    .into_iter()
    .collect();
    view.render_response(Some("InfoModifyMain"), None, variables)
}
