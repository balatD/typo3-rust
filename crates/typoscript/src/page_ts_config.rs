//! `TYPO3\\CMS\\Core\\TypoScript\\PageTsConfigFactory` for collected sources, without user TSconfig.

use crate::ast::Ast;
use crate::include_tree::{Context, Visitors, ts_config_tree};
use crate::{Error, TypoScriptArray};

/// `create()`: `sources` are the name, file path and content of every page TSconfig in loading
/// order, `site_settings` the flat settings of the site (constants), `evaluate` decides
/// condition expressions.
pub fn create(
    context: &Context,
    sources: &[(String, String, String)],
    site_settings: &[(String, String)],
    evaluate: &mut dyn FnMut(&str) -> Result<bool, Error>,
) -> Result<TypoScriptArray, Error> {
    let constants: String = site_settings
        .iter()
        .map(|(identifier, value)| format!("{identifier} = {value}\n"))
        .collect();
    let flat_settings = crate::parse(&constants, &Default::default())?.flatten();
    let mut tree = ts_config_tree(context, sources, crate::tokenizer::tokenize)?;
    let mut visitors = Visitors {
        substitute_constants: Some(&flat_settings),
        evaluate: Some(evaluate),
        ast: Some(Ast::default()),
        ast_constants: flat_settings
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        ..Default::default()
    };
    tree.traverse(true, &mut visitors)?;
    Ok(visitors.ast.take().expect("set above").to_array())
}
