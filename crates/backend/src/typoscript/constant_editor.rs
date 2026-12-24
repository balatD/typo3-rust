//! `ConstantEditorController`: a form for the constants that comments describe, written into the
//! constants of the TypoScript record of the page.

use indexmap::IndexMap;
use typo3_backend_utility::php::{get, get_string};
use typo3_core::php::{ltrim, trim};
use typo3_fluid_typo3::icon::IconSize;
use typo3_frontend::Response;
use typo3_php::compare::identical;
use typo3_php::sort::ksort;
use typo3_php::{Array, Key, Value};
use typo3_typoscript::Ast;
use typo3_typoscript::include_tree::{TreeType, Visitors};

use super::constant_comments::Constants;
use super::{
    Module, RECORDS_OVERVIEW, exception, list, template, template_title, type_error,
    typoscript_error,
};
use crate::Error;
use crate::php::{to_int, to_string};
use crate::template::{Button, InputButton};

const LABEL: &str = "locallang_ceditor.xlf:submodule.title";

pub(super) fn handle_request(module: &mut Module<'_, '_, '_>) -> Result<Response, Error> {
    if module.page_uid == 0 {
        return module.redirect(RECORDS_OVERVIEW, &Array::new());
    }
    if let Some(response) = module.create_template()? {
        return Ok(response);
    }
    if matches!(module.body("_savedok"), Some(Value::String(save)) if save == b"1") {
        return save_action(module);
    }
    let templates = module.templates(module.page_uid)?;
    if templates.is_empty() {
        return module.no_template_action(LABEL, "ConstantEditorNoTemplate");
    }
    show_action(module, templates)
}

/// All constants of the page with their comments, whatever conditions they are in.
fn constants_of(module: &Module<'_, '_, '_>, selected: i64) -> Result<Ast, Error> {
    let mut tree = module.trees(selected, true)?.build(TreeType::Constants)?;
    let mut visitors = Visitors {
        ast: Some(Ast::default()),
        ..Default::default()
    };
    tree.traverse(false, &mut visitors)
        .map_err(typoscript_error)?;
    Ok(visitors.ast.take().unwrap_or_default())
}

fn show_action(module: &mut Module<'_, '_, '_>, templates: Vec<Array>) -> Result<Response, Error> {
    let shell = module.shell;
    let Some(page) = module.page_record(module.page_uid)? else {
        return module.redirect_without_page(RECORDS_OVERVIEW);
    };
    let requested = module.body("selectedTemplate").cloned();
    let selected = module.select_template(&templates, requested)?;
    let record = template(&templates, selected).cloned().unwrap_or_default();
    let ast = constants_of(module, selected)?;
    let own = typo3_typoscript::parse_lossless(&get_string(&record, "constants"))
        .map_err(typoscript_error)?
        .flatten();
    let constants = Constants::collect(shell, &ast, &own)?;

    let categories: Array = constants
        .categories
        .iter()
        .filter(|(_, category)| match category {
            Value::Array(category) => get(category, "usageCount").is_some_and(Value::to_bool),
            _ => false,
        })
        .map(|(key, category)| (key.clone(), category.clone()))
        .collect();
    let mut category = categories
        .first()
        .map_or_else(|| Value::from(""), |(key, _)| key.to_value());
    let stored = module
        .data("selectedCategory")
        .map(to_string)
        .unwrap_or_default();
    if categories.contains_key(&Key::from(stored.as_str())) {
        category = Value::from(stored.as_str());
    }
    if let Some(requested) = module.body("selectedCategory").map(to_string)
        && !requested.is_empty()
        && requested != "0"
        && categories.contains_key(&Key::from(requested.as_str()))
    {
        category = Value::from(requested);
    }
    if category.to_bool() && !identical(&category, &Value::from(stored)) {
        module.save_data("selectedCategory", category.clone())?;
    }

    let mut groups = Array::new();
    for constant in constants.constants.values() {
        let Value::Array(constant) = constant else {
            continue;
        };
        let field = |name: &str| get(constant, name).cloned().unwrap_or(Value::Null);
        if !identical(&field("cat"), &category) {
            continue;
        }
        let first = Key::from(to_string(&field("subcat_sorting_first")));
        let second = Key::from(to_string(&field("subcat_sorting_second")));
        let mut group = nested(&groups, &first);
        group.insert("label", field("subcat_label"));
        let mut items = nested(&group, &Key::from("items"));
        let mut list = nested(&items, &second);
        list.push(constant.clone());
        items.insert(second, list);
        group.insert("items", items);
        groups.insert(first, group);
    }
    let groups: Array = ksort(&groups)
        .iter()
        .map(|(key, group)| {
            let mut group = match group {
                Value::Array(group) => group.clone(),
                _ => Array::new(),
            };
            let items = ksort(&nested(&group, &Key::from("items")));
            group.insert("items", items);
            (key.clone(), group)
        })
        .collect();

    let mut view = module.page_view(&page, LABEL)?;
    if !categories.is_empty() {
        let title =
            shell.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.save")?;
        let button = InputButton {
            name: "_savedok".into(),
            value: "1".into(),
            title: if title.is_empty() {
                "Save".into()
            } else {
                title
            },
            form: "TypoScriptConstantEditorController".into(),
            show_label_text: true,
            ..Default::default()
        }
        .with_icon(view.icon("actions-document-save", IconSize::Small)?);
        view.doc_header.add_button(Button::Input(button), "left", 1);
    }
    let variables: Array = [
        ("templateTitle", template_title(&templates, selected)),
        ("pageUid", Value::Int(module.page_uid)),
        ("templateRecord", Value::Array(record)),
        ("allTemplatesOnPage", list(templates)),
        ("selectedTemplateUid", Value::Int(selected)),
        ("relevantCategories", Value::Array(categories)),
        ("selectedCategory", category),
        ("displayConstants", Value::Array(groups)),
    ]
    .into_iter()
    .collect();
    view.render_response(Some("ConstantEditorMain"), None, variables)
}

fn nested(array: &Array, key: &Key) -> Array {
    match array.get(key) {
        Some(Value::Array(inner)) => inner.clone(),
        _ => Array::new(),
    }
}

fn save_action(module: &Module<'_, '_, '_>) -> Result<Response, Error> {
    let templates = module.templates(module.page_uid)?;
    let selected = module.selected_template(&templates, None);
    if selected < 1 {
        return Err(exception(
            "RuntimeException",
            1661350211,
            "No template found on page",
        ));
    }
    let source = template(&templates, selected)
        .map(|template| get_string(template, "constants"))
        .unwrap_or_default();
    let ast = constants_of(module, selected)?;
    let own = IndexMap::new();
    let constants = Constants::collect(module.shell, &ast, &own)?;
    let mut lines = Lines::new(&source);
    if lines.update(module, &constants.constants)? && lines.lines.iter().any(Option::is_some) {
        let source: Vec<String> = lines.lines.into_iter().flatten().collect();
        let fields: Array = [("constants", source.join("\n"))].into_iter().collect();
        module.save_template(Value::Int(selected), fields)?;
    }
    module.redirect_to_page("web_typoscript_constanteditor")
}

/// The constants of a record by line; a removed line leaves a gap.
struct Lines {
    lines: Vec<Option<String>>,
    /// The line that assigns a constant.
    positions: IndexMap<String, usize>,
}

/// `forceIntegerInRange()` with the limits of a definition.
fn integer_in_range(value: &Value, constant: &Array, minimum: i64) -> String {
    let limit = |name: &str, default: i64| get(constant, name).map_or(default, to_int);
    let value = to_int(value).max(limit("typeIntMin", minimum));
    value.min(limit("typeIntMax", i64::MAX)).to_string()
}

/// The colour as `#RRGGBB` or `#RGB`; missing digits are 0.
fn color(value: &str) -> String {
    let digits: String = value.chars().filter(char::is_ascii_hexdigit).collect();
    let length = if digits.len() > 3 { 6 } else { 3 };
    let digits: String = digits.chars().take(length).collect();
    format!("#{digits:0<length$}").to_ascii_uppercase()
}

impl Lines {
    fn new(source: &str) -> Self {
        let lines: Vec<&str> = source.split('\n').collect();
        let mut positions = IndexMap::new();
        find_positions(&lines, &mut positions, "", 0, &mut 0);
        Self {
            lines: lines.into_iter().map(|l| Some(l.to_string())).collect(),
            positions,
        }
    }

    /// `updateTemplateConstants()`: whether something changed.
    fn update(&mut self, module: &Module<'_, '_, '_>, constants: &Array) -> Result<bool, Error> {
        let Some(Value::Array(data)) = module.body("data") else {
            return Ok(false);
        };
        let check = match module.body("check") {
            Some(Value::Array(check)) => check.clone(),
            _ => Array::new(),
        };
        let mut changed = false;
        for (key, value) in data.iter() {
            let Some(Value::Array(constant)) = constants.get(key) else {
                continue;
            };
            let name = to_string(&key.to_value());
            let state = check.get(key).filter(|state| !state.is_null());
            let is_checked = matches!(state, Some(Value::String(state)) if state == b"checked");
            if !is_checked {
                if state.is_none() || self.positions.contains_key(&name) {
                    if let Some(&position) = self.positions.get(&name) {
                        self.lines[position] = None;
                    }
                    changed = true;
                }
                continue;
            }
            let value = new_value(constant, value)?;
            if get(constant, "value").map(to_string).unwrap_or_default() != value {
                self.set(&name, &value);
                changed = true;
            }
        }
        Ok(changed)
    }

    /// `addOrUpdateValueInConstantsArray()`.
    fn set(&mut self, name: &str, value: &str) {
        let value = trim(value);
        let Some(&position) = self.positions.get(name) else {
            self.lines.push(Some(format!("{name} = {value}")));
            return;
        };
        if let Some(line) = &mut self.lines[position]
            && let Some((left, _)) = line.split_once('=')
        {
            *line = format!("{left}= {value}");
        }
    }
}

/// The posted value of a constant as it is written.
fn new_value(constant: &Array, value: &Value) -> Result<String, Error> {
    let text = || match value {
        Value::Array(_) => Err(type_error("The value of a constant")),
        value => Ok(to_string(value)),
    };
    Ok(match get_string(constant, "type").as_str() {
        "int" => integer_in_range(value, constant, i64::MIN),
        "int+" => integer_in_range(value, constant, 0),
        "color" if value.to_bool() => color(&text()?),
        "comment" => if value.to_bool() { "" } else { "#" }.to_string(),
        "wrap" => {
            let Value::Array(value) = value else {
                return Err(type_error("The parts of a wrap"));
            };
            let part = |name: &str| match get(value, name) {
                Some(Value::Array(_)) => Err(type_error("The part of a wrap")),
                part => Ok(part.cloned().unwrap_or(Value::Null)),
            };
            let (left, right) = (part("left")?, part("right")?);
            if left.to_bool() || right.to_bool() {
                format!("{}|{}", to_string(&left), to_string(&right))
            } else {
                String::new()
            }
        }
        "offset" => {
            let Value::Array(value) = value else {
                return Err(type_error("The parts of an offset"));
            };
            let values: Vec<String> = value.values().map(to_string).collect();
            values.join(",").trim_end_matches(',').to_string()
        }
        "boolean" if value.to_bool() => match get(constant, "trueValue") {
            Some(value) if value.to_bool() => to_string(value),
            _ => "1".to_string(),
        },
        _ => text()?,
    })
}

/// `calculateConstantPositions()`: the lines that assign a value, with the blocks around them.
fn find_positions(
    lines: &[&str],
    positions: &mut IndexMap<String, usize>,
    prefix: &str,
    mut level: usize,
    next: &mut usize,
) {
    while let Some(line) = lines.get(*next) {
        let line = ltrim(line);
        *next += 1;
        if line.is_empty() || line == "0" || line.starts_with('[') {
            continue;
        }
        if line.starts_with('}') {
            // The level stays raised behind a block, as upstream: the next brace too many ends
            // the search.
            if level > 0 {
                return;
            }
        } else if !line.starts_with(['#', '/']) {
            let end = line.find([' ', '{', '=', '<']).unwrap_or(line.len());
            let name = format!("{prefix}{}", &line[..end]);
            let operator = ltrim(&line[end..]);
            if operator.starts_with('=') {
                positions.insert(name, *next - 1);
            } else if operator.starts_with('{') {
                level += 1;
                find_positions(lines, positions, &format!("{name}."), level, next);
            }
        }
    }
}
