//! `FlexFormValueFormatter` of `typo3/cms-core`: the values of a flex field as plain text for
//! the differences of the record history.

use typo3_backend_utility::php::get;
use typo3_backend_utility::processed_value::{Request, get_processed_value};
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

use crate::Error;
use crate::data_handler::{data_handler_error, with_environment};
use crate::php::{key_string, to_string};
use crate::shell::Shell;

const VALUE_MAX_LENGTH: usize = 50;

/// An element of `$processedElements`.
struct Element {
    /// The title, `None` for sections.
    title: Option<String>,
    content: Content,
}

enum Content {
    /// The elements, and whether they get a headline (sheets).
    Children(Vec<Element>, bool),
    Value(Option<Value>),
}

/// `format()`.
pub(crate) fn format(
    shell: &Shell<'_, '_>,
    table: &str,
    field: &str,
    value: &str,
    uid: i64,
    configuration: &Array,
) -> Result<String, Error> {
    if value.is_empty() {
        return Ok(String::new());
    }
    let utility = shell.utility();
    let Some(record) = typo3_backend_utility::record::get_record(
        &utility,
        table,
        &Value::Int(uid),
        "*",
        "",
        true,
    )?
    else {
        return Ok(String::new());
    };
    let values = typo3_datahandler::flexform::xml2array(value).unwrap_or_default();
    let structure = with_environment(shell, |environment, user| {
        let ctx = typo3_datahandler::context::Ctx::new(environment, user);
        typo3_datahandler::flexform::data_structure(&ctx, table, field, configuration, &record)
            .map_err(data_handler_error)
    })?
    .ok_or_else(|| Error::unsupported(format!("the missing data structure of {table}.{field}")))?;
    let mut sheets = Vec::new();
    for (name, sheet) in structure
        .array_at(&["sheets"])
        .cloned()
        .unwrap_or_default()
        .iter()
    {
        let name = key_string(name);
        let Value::Array(sheet) = sheet else {
            continue;
        };
        let (Some(elements), Some(values)) = (
            sheet.array_at(&["ROOT", "el"]).filter(|el| !el.is_empty()),
            values
                .array_at(&["data", &name, "lDEF"])
                .filter(|values| !values.is_empty()),
        ) else {
            continue;
        };
        let title = match sheet
            .at(&["ROOT", "sheetTitle"])
            .filter(|title| title.to_bool())
        {
            Some(title) => shell.sl(&to_string(title))?,
            None => name,
        };
        sheets.push(Element {
            title: Some(title),
            content: Content::Children(process_elements(shell, elements, values)?, true),
        });
    }
    Ok(render(&sheets).trim_matches('\n').to_string())
}

/// `getProcessedElements()`.
fn process_elements(
    shell: &Shell<'_, '_>,
    structure: &Array,
    values: &Array,
) -> Result<Vec<Element>, Error> {
    let utility = shell.utility();
    let mut elements = Vec::new();
    for (key, element) in structure.iter() {
        let key = key_string(key);
        let Value::Array(element) = element else {
            continue;
        };
        let title = match get(element, "label").filter(|label| label.to_bool()) {
            Some(label) => shell.sl(&to_string(label))?,
            None => key.clone(),
        };
        if get(element, "type").map(to_string).as_deref() == Some("array") {
            let Some(values) = values.array_at(&[&key, "el"]).filter(|el| !el.is_empty()) else {
                continue;
            };
            let children = element.array_at(&["el"]).cloned().unwrap_or_default();
            let (title, children) = if get(element, "section").is_some_and(Value::to_bool) {
                let mut sections = Vec::new();
                for section in values.values() {
                    let Value::Array(section) = section else {
                        continue;
                    };
                    sections.push(Element {
                        title: None,
                        content: Content::Children(
                            process_elements(shell, &children, section)?,
                            false,
                        ),
                    });
                }
                (None, sections)
            } else {
                (Some(title), process_elements(shell, &children, values)?)
            };
            elements.push(Element {
                title,
                content: Content::Children(children, false),
            });
            continue;
        }
        let Some(Value::Array(configuration)) =
            get(element, "config").filter(|config| config.to_bool())
        else {
            continue;
        };
        let allowed = get(configuration, "allowed")
            .map(to_string)
            .filter(|tables| !tables.is_empty() && !tables.contains(','));
        let relation_table = allowed
            .or_else(|| get(configuration, "foreign_table").map(to_string))
            .unwrap_or_default();
        if utility
            .schema(&relation_table)
            .is_some_and(|schema| schema.label_generator().is_some())
        {
            return Err(Error::unsupported(
                "relations to tables with a label_userFunc in flex forms",
            ));
        }
        let value = values
            .at(&[&key, "vDEF"])
            .filter(|value| !value.is_null())
            .cloned()
            .unwrap_or_else(|| Value::from(""));
        let processed = get_processed_value(
            &utility,
            &Request {
                table: "processing",
                column: "processing",
                value,
                column_configuration: Some(configuration),
                ..Default::default()
            },
        )?;
        elements.push(Element {
            title: Some(title),
            content: Content::Value(processed),
        });
    }
    Ok(elements)
}

/// `renderFlexFormValuePlain()`.
fn render(elements: &[Element]) -> String {
    let mut output = String::new();
    for element in elements {
        let title = element.title.as_deref().unwrap_or_default();
        match &element.content {
            Content::Children(children, headline) => {
                if children.is_empty() {
                    continue;
                }
                let children = render(children);
                if *headline {
                    output.push_str(&format!(
                        "{title}\n{}\n{children}\n",
                        "-".repeat(VALUE_MAX_LENGTH)
                    ));
                } else if !children.is_empty() {
                    output.push_str(&format!("{children}\n"));
                }
            }
            Content::Value(Some(value)) if !value.is_null() => {
                let value = wrap(&to_string(value), title);
                let space = if value.contains('\n') { "" } else { " " };
                output.push_str(&format!("{title}:{space}{value}\n\n"));
            }
            Content::Value(_) => {}
        }
    }
    output
}

/// `wrapValue()`.
fn wrap(value: &str, title: &str) -> String {
    if value.is_empty() || title.chars().count() + value.chars().count() <= VALUE_MAX_LENGTH {
        return value.to_string();
    }
    let mut lines = String::new();
    for line in value.split('\n') {
        let line = line.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B']);
        if !line.is_empty() {
            lines.push('\n');
            lines.push_str(line);
        }
    }
    wordwrap(&lines, VALUE_MAX_LENGTH).replace('\n', "\n\t")
}

/// `wordwrap($text, $width, "\n")`.
fn wordwrap(text: &str, width: usize) -> String {
    let mut bytes = text.as_bytes().to_vec();
    let (mut line_start, mut last_space) = (0, 0);
    for current in 0..bytes.len() {
        if bytes[current] == b'\n' {
            line_start = current + 1;
            last_space = current + 1;
        } else if bytes[current] == b' ' {
            if current - line_start >= width {
                bytes[current] = b'\n';
                line_start = current + 1;
            }
            last_space = current;
        } else if current - line_start >= width && line_start != last_space {
            bytes[last_space] = b'\n';
            line_start = last_space + 1;
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}
