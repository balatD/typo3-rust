//! `TemplateAnalyzerController`: the include trees of a page, their errors and sources.

use typo3_frontend::Response;
use typo3_php::{Array, Value};
use typo3_typoscript::include_tree::{IncludeTree, ROOT_INCLUDE, TreeType};

use super::{Module, RECORDS_OVERVIEW, list, template_title, view};
use crate::Error;

fn identifiers(tree: &IncludeTree, tree_type: TreeType) -> Vec<String> {
    tree.identifiers(match tree_type {
        TreeType::Constants => "constants tstemplate includes",
        _ => "setup tstemplate includes",
    })
}

pub(super) fn index_action(module: &mut Module<'_, '_, '_>) -> Result<Response, Error> {
    if module.page_uid == 0 {
        return module.redirect(RECORDS_OVERVIEW, &Array::new());
    }
    let Some(page) = module.page_record(module.page_uid)? else {
        return module.redirect_without_page(RECORDS_OVERVIEW);
    };
    let templates = module.templates(module.page_uid)?;
    let requested = module.body("selectedTemplate").cloned();
    let selected = module.select_template(&templates, requested)?;
    let trees = module.trees(selected, true)?;
    let mut variables: Array = [
        ("pageUid", Value::Int(module.page_uid)),
        ("templateTitle", template_title(&templates, selected)),
        ("allTemplatesOnPage", list(templates)),
        ("selectedTemplateUid", Value::Int(selected)),
    ]
    .into_iter()
    .collect();
    for (tree_type, name) in [
        (TreeType::Constants, "constant"),
        (TreeType::Setup, "setup"),
    ] {
        let tree = trees.build(tree_type)?;
        let identifiers = identifiers(&tree, tree_type);
        let errors = tree.syntax_errors();
        variables.insert(
            format!("{name}IncludeTree"),
            view::include(&tree, &identifiers, ROOT_INCLUDE),
        );
        variables.insert(
            format!("{name}Errors"),
            view::errors(&tree, &identifiers, &errors),
        );
        variables.insert(format!("{name}ErrorCount"), errors.len() as i64);
    }
    let view = module.page_view(&page, "locallang_analyzer.xlf:submodule.title")?;
    view.render_response(Some("Analyzer"), None, variables)
}

/// The tree a source is asked from, its identifiers and that of the include. Unlike the index,
/// upstream does not end the root line at the site.
fn source(
    module: &Module<'_, '_, '_>,
) -> Result<Option<(IncludeTree, Vec<String>, String)>, Error> {
    let Some((tree_type, identifier)) = super::source_parameters(module) else {
        return Ok(None);
    };
    let templates = module.templates(module.page_uid)?;
    let selected = module.selected_template(&templates, None);
    let tree = module.trees(selected, false)?.build(tree_type)?;
    let identifiers = identifiers(&tree, tree_type);
    Ok(Some((tree, identifiers, identifier)))
}

pub(super) fn source_action(module: &Module<'_, '_, '_>) -> Result<Response, Error> {
    Ok(match source(module)? {
        Some((tree, identifiers, identifier)) => {
            super::source_response(&tree, &identifiers, &identifier)
        }
        None => Response::new(400),
    })
}

pub(super) fn source_with_includes_action(module: &Module<'_, '_, '_>) -> Result<Response, Error> {
    Ok(match source(module)? {
        Some((tree, identifiers, identifier)) => {
            super::source_with_includes_response(&tree, &identifiers, &identifier)
        }
        None => Response::new(400),
    })
}
