//! `ActiveTypoScriptController`: the constants and the setup of a page with the conditions the
//! user switched on, and changing single values.

use sha1::{Digest, Sha1};
use typo3_backend_utility::php::{get_int, get_string};
use typo3_core::php::{compare_regular, trim};
use typo3_fluid_typo3::messaging::{FlashMessage, Severity};
use typo3_frontend::Response;
use typo3_php::{Array, Value};
use typo3_typoscript::include_tree::{TreeType, Visitors};
use typo3_typoscript::{Ast, NodeId};

use super::{
    Condition, Module, RECORDS_OVERVIEW, Trees, enabled, exception, list, template, template_title,
    type_error, typoscript_error, view,
};
use crate::Error;
use crate::data_handler::{FLASH_MESSAGES, enqueue_in_session};
use crate::php::to_string;

const LANGUAGE: &str = "LLL:EXT:tstemplate/Resources/Private/Language/locallang_active.xlf:";

fn sha1(condition: &str) -> String {
    let digest = Sha1::digest(condition.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The constants and the setup with their conditions.
struct Active {
    constants: Ast,
    constant_conditions: Vec<Condition>,
    setup: Ast,
    setup_conditions: Vec<Condition>,
}

/// `toggle` is set if the request may change the state of the conditions.
fn build(module: &mut Module<'_, '_, '_>, trees: &Trees, toggle: bool) -> Result<Active, Error> {
    let mut tree = trees.build(TreeType::Constants)?;
    let constant_conditions =
        module.toggled_conditions(&tree, "constantConditions", sha1, toggle)?;
    let enabled_conditions = enabled(&constant_conditions);
    let mut visitors = Visitors {
        enabled_conditions: Some(&enabled_conditions),
        ast: Some(Ast::default()),
        ..Default::default()
    };
    tree.traverse(true, &mut visitors)
        .map_err(typoscript_error)?;
    let constants = visitors.ast.take().unwrap_or_default();
    let flat = constants.flatten();

    let mut tree = trees.build(TreeType::Setup)?;
    let mut visitors = Visitors {
        substitute_constants: Some(&flat),
        ..Default::default()
    };
    tree.traverse(false, &mut visitors)
        .map_err(typoscript_error)?;
    let setup_conditions = module.toggled_conditions(&tree, "setupConditions", sha1, toggle)?;
    let enabled_conditions = enabled(&setup_conditions);
    let mut visitors = Visitors {
        enabled_conditions: Some(&enabled_conditions),
        ast: Some(Ast::default()),
        ast_constants: flat.into_iter().collect(),
        ..Default::default()
    };
    tree.traverse(true, &mut visitors)
        .map_err(typoscript_error)?;
    Ok(Active {
        constants,
        constant_conditions,
        setup: visitors.ast.take().unwrap_or_default(),
        setup_conditions,
    })
}

const CONSTANTS: &str = "TypoScript constants";
const SETUP: &str = "TypoScript setup";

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
    let active = build(module, &trees, true)?;
    let setting = |name: &str| module.data(name).cloned().unwrap_or(Value::Null);
    let sort = setting("sortAlphabetically").to_bool();
    let ast_value = |mut ast: Ast, identifier: &str| {
        // the identifiers count the objects in their original order
        let identifiers = ast.identifiers(identifier);
        if sort {
            ast.sort_children();
        }
        view::node(&ast, &identifiers, ast.root())
    };
    let (constant_conditions, constant_count) = view::conditions(&active.constant_conditions);
    let (setup_conditions, setup_count) = view::conditions(&active.setup_conditions);
    let variables: Array = [
        ("templateTitle", template_title(&templates, selected)),
        ("selectedTemplateUid", Value::Int(selected)),
        ("pageUid", Value::Int(module.page_uid)),
        ("allTemplatesOnPage", list(templates)),
        ("sortAlphabetically", setting("sortAlphabetically")),
        (
            "displayConstantSubstitutions",
            setting("displayConstantSubstitutions"),
        ),
        ("displayComments", setting("displayComments")),
        ("constantConditions", constant_conditions),
        ("constantConditionsActiveCount", constant_count),
        ("constantAst", ast_value(active.constants, CONSTANTS)),
        ("setupConditions", setup_conditions),
        ("setupConditionsActiveCount", setup_count),
        ("setupAst", ast_value(active.setup, SETUP)),
    ]
    .into_iter()
    .collect();
    let view = module.page_view(&page, "locallang_active.xlf:submodule.title")?;
    view.render_response(Some("ActiveMain"), None, variables)
}

/// `empty()` of a string argument.
fn is_empty(value: &str) -> bool {
    value.is_empty() || value == "0"
}

pub(super) fn edit_action(module: &mut Module<'_, '_, '_>) -> Result<Response, Error> {
    let argument = |name: &str| module.query(name).map(to_string).unwrap_or_default();
    let kind = argument("type");
    let identifier = argument("nodeIdentifier");
    if module.page_uid == 0
        || !matches!(kind.as_str(), "constant" | "setup")
        || is_empty(&identifier)
    {
        return Err(exception(
            "RuntimeException",
            1658562276,
            "Required action argument missing or invalid",
        ));
    }
    let Some(page) = module.page_record(module.page_uid)? else {
        return module.redirect_without_page(RECORDS_OVERVIEW);
    };
    let templates = module.templates(module.page_uid)?;
    let selected = module.selected_template(&templates, None);
    let trees = module.trees(selected, true)?;
    let active = build(module, &trees, false)?;
    let (ast, name) = if kind == "constant" {
        (active.constants, CONSTANTS)
    } else {
        (active.setup, SETUP)
    };
    let Some((node, path)) = find_node(&ast, &identifier, name) else {
        return Err(exception(
            "RuntimeException",
            1675241994,
            &format!("Node with identifier {identifier} to edit not found"),
        ));
    };
    let view = module.view(&page, &get_string(&page, "title"), true)?;
    let variables: Array = [
        ("pageUid", Value::Int(module.page_uid)),
        (
            "hasTemplate",
            Value::Bool(template(&templates, selected).is_some()),
        ),
        ("templateTitle", template_title(&templates, selected)),
        ("type", Value::from(kind)),
        ("currentObjectPath", Value::from(path)),
        ("currentValue", Value::from(ast.value(node))),
    ]
    .into_iter()
    .collect();
    view.render_response(Some("ActiveEdit"), None, variables)
}

/// `AstNodeFinderVisitor`: the object with the identifier and its path.
fn find_node(ast: &Ast, identifier: &str, name: &str) -> Option<(NodeId, String)> {
    fn find(ast: &Ast, parent: NodeId, path: &str, wanted: NodeId) -> Option<String> {
        ast.children(parent).into_iter().find_map(|child| {
            let name = ast.name(child).replace('.', "\\.");
            let path = if path.is_empty() {
                name
            } else {
                format!("{path}.{name}")
            };
            if child == wanted {
                return Some(path);
            }
            find(ast, child, &path, wanted)
        })
    }
    let identifiers = ast.identifiers(name);
    let (&node, _) = identifiers.iter().find(|(_, other)| *other == identifier)?;
    if node == ast.root() {
        return Some((node, String::new()));
    }
    find(ast, ast.root(), "", node).map(|path| (node, path))
}

pub(super) fn update_action(module: &Module<'_, '_, '_>) -> Result<Response, Error> {
    let argument = |name: &str| match module.body(name) {
        Some(Value::Array(_)) => Err(type_error("An argument of the action")),
        Some(value) => Ok(to_string(value)),
        None => Ok(String::new()),
    };
    let page_uid = get_int(
        &module.shell.request.body.clone().unwrap_or_default(),
        "pageUid",
    );
    let kind = argument("type")?;
    let path = argument("currentObjectPath")?;
    let command = ["updateValue", "addChild", "clear"]
        .into_iter()
        .find(|command| module.body(command).is_some());
    let command = match command {
        Some(command)
            if page_uid != 0
                && matches!(kind.as_str(), "constant" | "setup")
                && !is_empty(&path) =>
        {
            command
        }
        _ => {
            return Err(exception(
                "RuntimeException",
                1658568446,
                "Required action argument missing or invalid",
            ));
        }
    };
    let module = &Module {
        page_uid,
        ..Module::new(module.shell)
    };
    let templates = module.templates(page_uid)?;
    let selected = module.selected_template(&templates, None);
    if selected < 1 {
        return Err(exception(
            "RuntimeException",
            1658568794,
            "No template on page found",
        ));
    }
    let message = |text: String, title: &str, severity: Severity| -> Result<(), Error> {
        let message = FlashMessage {
            message: text,
            title: module
                .shell
                .sl(&format!("{LANGUAGE}updateAction.{title}"))?,
            severity,
            store_in_session: true,
        };
        enqueue_in_session(module.shell, FLASH_MESSAGES, message)
    };
    let line = match command {
        "updateValue" => Some(format!("{path} = {}", trim(&argument("value")?))),
        "clear" => Some(format!("{path} >")),
        _ => {
            let given = argument("childName")?;
            let name = given.replace('\\', "");
            let allowed: String = name
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.'))
                .collect();
            // compared with "!="
            if is_empty(&name) || (allowed != name && compare_regular(&allowed, &name).is_ne()) {
                let text = module
                    .shell
                    .sl(&format!("{LANGUAGE}updateAction.noSpaces"))?;
                message(text, "lineNotAdded", Severity::Warning)?;
                None
            } else {
                let name = given.replace('.', "\\.");
                let value = argument("childValue")?;
                Some(format!("{path}.{name} = {}", trim(&value)))
            }
        }
    };
    if let Some(line) = line {
        let field = if kind == "constant" {
            "constants"
        } else {
            "config"
        };
        let source = template(&templates, selected)
            .map(|template| get_string(template, field))
            .unwrap_or_default();
        let fields: Array = [(field, format!("{source}\n{line}"))].into_iter().collect();
        module.save_template(Value::Int(selected), fields)?;
        message(line, "lineAdded", Severity::Ok)?;
    }
    module.redirect_to_page("typoscript_active")
}
