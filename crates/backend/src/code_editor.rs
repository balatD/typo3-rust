//! The AJAX controllers of the code editor's TypoScript mode in `typo3/cms-backend`:
//! `TypoScriptReferenceController` (route `code_editor_tsref`) and `CodeCompletionController`
//! (route `code_editor_codecompletion_load_templates`).

use typo3_frontend::Response;
use typo3_php::{Array, Key, Value};
use typo3_typoscript::{ArrayValue, Ast, TypoScriptArray};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::php::to_int;
use crate::shell::Shell;

/// `TypoScriptReferenceController::loadReference()`.
pub(crate) fn load_reference(scope: &Scope<'_>) -> Result<Response, Error> {
    let instance = scope.instance;
    let file = typo3_core::path::get_file_abs_file_name(
        &instance.environment,
        &instance.packages,
        "EXT:backend/Resources/Private/tsref.xml",
    );
    let xml = std::fs::read_to_string(instance.environment.real_path(&file))
        .map_err(|error| Error::unsupported(format!("reading tsref.xml: {error}")))?;
    let mut types = Array::new();
    // The type element being read, with its properties
    let mut current: Option<(String, Array, Array)> = None;
    for element in elements(&xml) {
        match element {
            Element::Start {
                name,
                attributes,
                empty,
            } if name == "type" => {
                let attribute = |key: &str| {
                    attributes
                        .iter()
                        .find(|(name, _)| name == key)
                        .map(|(_, value)| value.clone())
                };
                let id = attribute("id").unwrap_or_default();
                let mut type_name = attribute("name").unwrap_or_default();
                if !Value::from(type_name.as_str()).to_bool() {
                    type_name = id.clone();
                }
                let mut definition = Array::new();
                definition.insert("name", type_name);
                if let Some(extends) = attribute("extends") {
                    definition.insert("extends", extends);
                }
                if empty {
                    types.insert(id.as_str(), type_entry(Array::new(), definition));
                } else {
                    current = Some((id, Array::new(), definition));
                }
            }
            Element::Start {
                name, attributes, ..
            } if name == "property" => {
                if let Some((_, properties, _)) = &mut current {
                    let attribute = |key: &str| {
                        attributes
                            .iter()
                            .find(|(name, _)| name == key)
                            .map(|(_, value)| value.clone())
                            .unwrap_or_default()
                    };
                    let mut property = Array::new();
                    property.insert("name", attribute("name"));
                    property.insert("type", attribute("type"));
                    properties.insert(attribute("name").as_str(), property);
                }
            }
            Element::End { name } if name == "type" => {
                if let Some((id, properties, definition)) = current.take() {
                    types.insert(id.as_str(), type_entry(properties, definition));
                }
            }
            _ => {}
        }
    }
    Ok(crate::tree::json_response(&Value::Array(types)))
}

/// `['properties' => ..., 'name' => ..., 'extends' => ...]` of a type.
fn type_entry(properties: Array, definition: Array) -> Value {
    let mut entry = Array::new();
    entry.insert("properties", properties);
    for (key, value) in definition.iter() {
        entry.insert(key.clone(), value.clone());
    }
    Value::Array(entry)
}

enum Element {
    Start {
        name: String,
        attributes: Vec<(String, String)>,
        empty: bool,
    },
    End {
        name: String,
    },
}

/// The start and end tags of an XML document, skipping the declaration, comments and CDATA.
fn elements(xml: &str) -> Vec<Element> {
    let mut result = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find('<') {
        rest = &rest[start..];
        let skip = |rest: &str, close: &str| rest.find(close).map(|end| end + close.len());
        let consumed = if rest.starts_with("<![CDATA[") {
            skip(rest, "]]>")
        } else if rest.starts_with("<!--") {
            skip(rest, "-->")
        } else if rest.starts_with("<?") || rest.starts_with("<!") {
            skip(rest, ">")
        } else if let Some(end) = rest.find('>') {
            let tag = &rest[1..end];
            if let Some(name) = tag.strip_prefix('/') {
                result.push(Element::End {
                    name: name.trim().to_string(),
                });
            } else {
                let empty = tag.ends_with('/');
                let tag = tag.trim_end_matches('/');
                let name_end = tag.find(char::is_whitespace).unwrap_or(tag.len());
                result.push(Element::Start {
                    name: tag[..name_end].to_string(),
                    attributes: attributes(&tag[name_end..]),
                    empty,
                });
            }
            Some(end + 1)
        } else {
            None
        };
        match consumed {
            Some(length) => rest = &rest[length..],
            None => break,
        }
    }
    result
}

fn attributes(mut text: &str) -> Vec<(String, String)> {
    let mut attributes = Vec::new();
    loop {
        text = text.trim_start();
        let Some(equals) = text.find('=') else {
            break;
        };
        let name = text[..equals].trim().to_string();
        let value_part = text[equals + 1..].trim_start();
        let Some(quote) = value_part
            .chars()
            .next()
            .filter(|c| *c == '"' || *c == '\'')
        else {
            break;
        };
        let Some(end) = value_part[1..].find(quote) else {
            break;
        };
        let value = value_part[1..1 + end]
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&");
        attributes.push((name, value));
        text = &value_part[end + 2..];
    }
    attributes
}

/// `CodeCompletionController::loadCompletions()`.
pub(crate) fn load_completions(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let label = |key: &str| {
        shell.sl(&format!(
            "LLL:EXT:backend/Resources/Private/Language/locallang_codeeditor.xlf:{key}"
        ))
    };
    let is_admin = scope
        .user
        .borrow()
        .as_ref()
        .is_some_and(typo3_authentication::BackendUser::is_admin);
    if !is_admin {
        return Ok(html_response(&label("noPermission")?, 500));
    }
    let page_id = to_int(
        &request
            .body
            .as_ref()
            .and_then(|body| body.get(&Key::from("pageId")))
            .or_else(|| request.query.get(&Key::from("pageId")))
            .cloned()
            .unwrap_or(Value::Null),
    );
    if page_id == 0 {
        return Ok(html_response(&label("pageIDInteger")?, 500));
    }
    let templates = merged_templates(scope, page_id)?;
    Ok(crate::tree::json_response(&Value::Array(templates)))
}

fn html_response(body: &str, status: u16) -> Response {
    let mut response = Response::new(status);
    response
        .headers
        .set("Content-Type", vec!["text/html; charset=utf-8".into()]);
    response.body = body.to_string();
    response
}

/// `getMergedTemplates()`: the setup of the `sys_template` records of the rootline, without
/// condition matching and constant substitution. The backend request has no site attribute
/// here (no `id` parameter), so site sets do not contribute.
fn merged_templates(scope: &Scope<'_>, page_id: i64) -> Result<Array, Error> {
    let instance = scope.instance;
    let globals = typo3_page::Globals {
        sim_exec_time: scope.globals.exec_time,
        sim_access_time: scope.globals.access_time(),
        enable_mount_pids: crate::php::path(&instance.frontend, &["enable_mount_pids"])
            .is_some_and(Value::to_bool),
        hide_pages_if_not_translated_by_default: crate::php::path(
            &instance.frontend,
            &["hidePagesIfNotTranslatedByDefault"],
        )
        .is_some_and(Value::to_bool),
    };
    let page_error = |error: typo3_page::Error| {
        let class = if error.code == 1343464101 {
            "TYPO3\\CMS\\Core\\Exception\\Page\\PageNotFoundException"
        } else {
            "RuntimeException"
        };
        Error::exception(class, error.code as i64, error.message)
    };
    let rootline = typo3_page::RootlineUtility::new(
        page_id,
        "",
        &instance.connection,
        &instance.tca,
        typo3_page::Context {
            events: instance.events.clone(),
            ..Default::default()
        },
        globals,
    )
    .and_then(|utility| utility.get())
    .map_err(page_error)?;
    let uids: Vec<i64> = rootline
        .iter()
        .map(|page| page.get("uid").map(typo3_page::Field::as_int).unwrap_or(0))
        .collect();
    let visibility = typo3_database::Visibility::default();
    let database_error = typo3_authentication::database::database_error;
    let rows = typo3_typoscript::sys_template_repository::rows_by_rootline(
        &instance.connection,
        &instance.tca,
        &uids,
        scope.globals.access_time(),
        visibility,
    )
    .map_err(database_error)?;
    let based_on = typo3_typoscript::sys_template_repository::enabled_by_uid(
        &instance.connection,
        &instance.tca,
        scope.globals.access_time(),
        visibility,
    )
    .map_err(database_error)?;
    let rows: Vec<_> = rows
        .iter()
        .map(typo3_typoscript::include_tree::SysTemplateRow::from_row)
        .collect();
    let typoscript_error = |error: typo3_typoscript::Error| {
        Error::exception("RuntimeException", error.code as i64, error.message)
    };
    let mut tree = typo3_typoscript::include_tree::SysTemplateTreeBuilder {
        context: instance.typoscript_context(),
        based_on: &based_on,
    }
    .build(typo3_typoscript::include_tree::TreeType::Setup, &rows, None)
    .map_err(typoscript_error)?;
    let mut visitors = typo3_typoscript::include_tree::Visitors {
        ast: Some(Ast::default()),
        ..Default::default()
    };
    tree.traverse(false, &mut visitors)
        .map_err(typoscript_error)?;
    let ast = visitors.ast.take().unwrap_or_default();
    Ok(tree_walk_cleanup(&ast.to_array()))
}

/// `treeWalkCleanup()`.
fn tree_walk_cleanup(branch: &TypoScriptArray) -> Array {
    let mut cleaned = Array::new();
    for (key, value) in branch {
        match value {
            ArrayValue::Array(children) => {
                let sub_branch = tree_walk_cleanup(children);
                if !sub_branch.is_empty() {
                    let key = Key::from(key.trim_end_matches('.'));
                    let mut entry = match cleaned.get(&key) {
                        Some(Value::Array(entry)) => entry.clone(),
                        _ => Array::new(),
                    };
                    entry.insert("c", sub_branch);
                    cleaned.insert(key, entry);
                }
            }
            ArrayValue::Value(value) => {
                if !value.is_empty() {
                    let value: String = value.chars().take(20).collect();
                    let key = Key::from(key.as_str());
                    let mut entry = match cleaned.get(&key) {
                        Some(Value::Array(entry)) => entry.clone(),
                        _ => Array::new(),
                    };
                    entry.insert("v", value);
                    cleaned.insert(key, entry);
                }
            }
        }
    }
    cleaned
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elements_skip_cdata_and_read_attributes() {
        let xml = "<?xml version=\"1.0\"?><a><type id=\"x\" name=\"\"><description><![CDATA[<TD> </type>]]></description><property name=\"p\" type=\"&amp;\"/></type><type id=\"y\"/></a>";
        let names: Vec<String> = elements(xml)
            .into_iter()
            .map(|element| match element {
                Element::Start {
                    name,
                    attributes,
                    empty,
                } => format!("{name}{attributes:?}{empty}"),
                Element::End { name } => format!("/{name}"),
            })
            .collect();
        assert_eq!(
            names,
            [
                "a[]false",
                "type[(\"id\", \"x\"), (\"name\", \"\")]false",
                "description[]false",
                "/description",
                "property[(\"name\", \"p\"), (\"type\", \"&\")]true",
                "/type",
                "type[(\"id\", \"y\")]true",
                "/a",
            ]
        );
    }
}
