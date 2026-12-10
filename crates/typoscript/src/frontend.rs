//! Port of `TYPO3\CMS\Core\TypoScript\FrontendTypoScriptFactory` without its cache: the
//! result equals what the cached path produces.

use std::collections::HashMap;

use indexmap::IndexMap;

use crate::ast::Ast;
use crate::include_tree::{
    Context, SiteTypoScript, SysTemplateRow, SysTemplateTreeBuilder, TreeType, Visitors,
};
use crate::{Error, TypoScriptArray};

#[derive(Debug, Clone)]
pub struct FrontendTypoScript {
    /// The constants ("settings") tree.
    pub settings: Ast,
    pub flat_settings: IndexMap<String, String>,
    pub settings_conditions: IndexMap<String, bool>,
    pub setup_conditions: IndexMap<String, bool>,
    /// The setup tree. Its `config` nodes carry the page `config.` merged in, as upstream.
    pub setup: Ast,
    /// Taken before the config merge.
    pub setup_array: TypoScriptArray,
    pub config_array: TypoScriptArray,
    /// The PAGE object of the requested type without its `config.`; `None` if there is none.
    pub page_array: Option<TypoScriptArray>,
}

pub struct FrontendTypoScriptFactory<'a> {
    pub context: &'a Context,
    /// Enabled `sys_template` rows by uid, for `basedOn`.
    pub based_on: &'a HashMap<i64, SysTemplateRow>,
}

impl FrontendTypoScriptFactory<'_> {
    /// `createSettingsAndSetupConditions()` followed by `createSetupConfigOrFullSetup()` with
    /// a full setup. `evaluate` decides condition expressions with the request's variables.
    pub fn create(
        &self,
        rows: &[SysTemplateRow],
        site: Option<&SiteTypoScript>,
        page_type: &str,
        evaluate: &mut dyn FnMut(&str) -> Result<bool, Error>,
    ) -> Result<FrontendTypoScript, Error> {
        let builder = SysTemplateTreeBuilder {
            context: self.context,
            based_on: self.based_on,
        };

        let mut constants_tree = builder.build(TreeType::Constants, rows, site)?;
        let mut visitors = Visitors {
            evaluate: Some(&mut *evaluate),
            ast: Some(Ast::default()),
            ..Default::default()
        };
        constants_tree.traverse(true, &mut visitors)?;
        let settings = visitors.ast.take().expect("set above");
        let flat_settings = settings.flatten();
        let mut visitors = Visitors {
            evaluate: Some(&mut *evaluate),
            ..Default::default()
        };
        constants_tree.traverse(false, &mut visitors)?;
        let settings_conditions = visitors.verdicts;

        let mut setup_tree = builder.build(TreeType::Setup, rows, site)?;
        let mut visitors = Visitors {
            substitute_constants: Some(&flat_settings),
            evaluate: Some(&mut *evaluate),
            ..Default::default()
        };
        setup_tree.traverse(false, &mut visitors)?;
        let setup_conditions = visitors.verdicts;

        let mut setup_tree = builder.build(TreeType::Setup, rows, site)?;
        let mut visitors = Visitors {
            substitute_constants: Some(&flat_settings),
            evaluate: Some(&mut *evaluate),
            ast: Some(Ast::default()),
            ast_constants: flat_settings
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            ..Default::default()
        };
        setup_tree.traverse(true, &mut visitors)?;
        let mut setup = visitors.ast.take().expect("set above");
        let setup_array = setup.to_array();

        let root = setup.root();
        let page_node = setup.children(root).into_iter().find(|&node| {
            setup.value(node) == Some("PAGE")
                && match setup.child_by_name(node, "typeNum") {
                    Some(type_num) => setup.value(type_num) == Some(page_type),
                    None => page_type == "0",
                }
        });
        let page_root = setup.new_root(
            &page_node
                .map(|node| setup.children(node))
                .unwrap_or_default(),
        );
        let config = setup.child_by_name(root, "config");
        let page_config = setup.child_by_name(page_root, "config");
        let merged = setup.merge_config(config, page_config);
        if setup.child_by_name(merged, "absRefPrefix").is_none() {
            setup.add_value_child(merged, "absRefPrefix", "auto");
        }
        if setup.child_by_name(merged, "doctype").is_none() {
            setup.add_value_child(merged, "doctype", "html5");
        }
        let config_array = setup.array_of(merged);
        let page_array = page_node.map(|_| {
            setup.remove_child_by_name(page_root, "config");
            setup.array_of(page_root)
        });

        Ok(FrontendTypoScript {
            settings,
            flat_settings,
            settings_conditions,
            setup_conditions,
            setup,
            setup_array,
            config_array,
            page_array,
        })
    }
}
