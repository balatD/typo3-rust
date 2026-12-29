//! The data processors of `typo3/sysext/frontend/Classes/DataProcessing`, looked up like
//! `DataProcessorRegistry` (by identifier) and the container (by class name).

mod flex_form;
mod gallery;
mod language_menu;
mod menu;

pub(crate) use language_menu::{params_to_exclude, process as language_menu};

use typo3_php::{Array as PhpArray, Key, Value as PhpValue};
use typo3_typoscript::TypoScriptArray;

use crate::bridge::php_array;
use crate::extension::{DataProcessing, DataProcessor};
use crate::renderer::{ContentObjectRenderer, conf_array};
use crate::{Error, Value};

const NAMESPACE: &str = "TYPO3\\CMS\\Frontend\\DataProcessing\\";

/// Runs the data processor `name` (`DataProcessorInterface::process()`).
pub(crate) fn process(
    renderer: &mut ContentObjectRenderer<'_>,
    name: &str,
    content_object_configuration: &TypoScriptArray,
    configuration: &TypoScriptArray,
    data: PhpArray,
) -> Result<PhpArray, Error> {
    let class = name.trim_start_matches('\\');
    let short = class.strip_prefix(NAMESPACE).unwrap_or("");
    let identifier = match (name, short) {
        (_, "RecordTransformationProcessor") | ("record-transformation", _) => {
            "record-transformation"
        }
        (_, "SplitProcessor") | ("split", _) => "split",
        (_, "CommaSeparatedValueProcessor") | ("comma-separated-value", _) => {
            "comma-separated-value"
        }
        (_, "SiteProcessor") | ("site", _) => "site",
        (_, "SiteLanguageProcessor") | ("site-language", _) => "site-language",
        (_, "DatabaseQueryProcessor") | ("database-query", _) => "database-query",
        (_, "PageContentFetchingProcessor") | ("page-content", _) => "page-content",
        (_, "MenuProcessor") | ("menu", _) => "menu",
        (_, "LanguageMenuProcessor") | ("language-menu", _) => "language-menu",
        (_, "FlexFormProcessor") | ("flex-form", _) => "flex-form",
        (_, "FilesProcessor") | ("files", _) => "files",
        (_, "GalleryProcessor") | ("gallery", _) => "gallery",
        _ => {
            let is_meant = |processor: &DataProcessor| {
                processor.identifier.as_deref() == Some(name)
                    || processor.class.eq_ignore_ascii_case(class)
            };
            let own = renderer.provided::<DataProcessor>()?;
            if let Some(own) = own.iter().rev().find(|own| is_meant(own)) {
                if name.starts_with('\\') {
                    let message = format!("$className \"{name}\" must not start with a backslash.");
                    return Err(Error::exception(1420281366, message));
                }
                let configuration = DataProcessing {
                    content_object: content_object_configuration,
                    processor: configuration,
                };
                return (own.process)(renderer, &configuration, data);
            }
            if name.contains('\\') {
                return Err(Error::unsupported(format!("the data processor {name}")));
            }
            return Err(Error::exception(
                1427455378,
                format!("Processor class or service name \"{name}\" does not exist!"),
            ));
        }
    };
    match identifier {
        "record-transformation" => record_transformation(renderer, configuration, data),
        "split" => split(renderer, configuration, data),
        "comma-separated-value" => comma_separated_value(renderer, configuration, data),
        "site" => site(renderer, configuration, data),
        "site-language" => site_language(renderer, configuration, data),
        "database-query" => database_query(renderer, configuration, data),
        "page-content" => page_content(renderer, configuration, data),
        "menu" => menu::process(renderer, configuration, data),
        "language-menu" => language_menu::process(renderer, configuration, data),
        "files" => files(renderer, configuration, data),
        "gallery" => gallery::process(renderer, configuration, data),
        _ => flex_form::process(renderer, configuration, data),
    }
}

/// `if.` of a processor configuration: `false` when the processor is skipped.
pub(crate) fn applies(
    renderer: &mut ContentObjectRenderer<'_>,
    configuration: &TypoScriptArray,
) -> Result<bool, Error> {
    match conf_array(configuration, "if.") {
        Some(condition) => renderer.check_if(condition),
        None if configuration.contains_key("if.") => renderer.check_if(&TypoScriptArray::new()),
        None => Ok(true),
    }
}

/// `$cObj->stdWrapValue($key, $configuration, $default)` as string.
pub(crate) fn wrapped(
    renderer: &mut ContentObjectRenderer<'_>,
    key: &str,
    configuration: &TypoScriptArray,
    default: Value,
) -> Result<Value, Error> {
    renderer.std_wrap_value(key, configuration, default)
}

/// `RecordTransformationProcessor`.
fn record_transformation(
    renderer: &mut ContentObjectRenderer<'_>,
    configuration: &TypoScriptArray,
    mut data: PhpArray,
) -> Result<PhpArray, Error> {
    if !applies(renderer, configuration)? {
        return Ok(data);
    }
    let variable = wrapped(renderer, "variableName", configuration, Value::from("data"))?;
    let input = match data.get(&Key::from(variable.to_php_string().as_str())) {
        Some(value) if !value.is_null() => value.clone(),
        _ => PhpValue::Array(data.clone()),
    };
    let PhpValue::Array(input) = input else {
        return Ok(data);
    };
    let table = wrapped(
        renderer,
        "table",
        configuration,
        Value::from(renderer.current_table()),
    )?
    .to_php_string();
    let services = renderer.services()?;
    let files = services.fal(renderer.request()).ok();
    let (output, default_name) = if typo3_php::standard::array_is_list(&input) {
        let mut records = PhpArray::new();
        for record in input.values() {
            let PhpValue::Array(record) = record else {
                return Err(Error::type_error(
                    "RecordFactory::createResolvedRecordFromDatabaseRow(): Argument #2 ($record) must be of type array",
                ));
            };
            let record = crate::record::create_resolved_record(
                &services,
                &table,
                record.clone(),
                files.clone(),
            )?;
            records.push(PhpValue::Object(record));
        }
        (PhpValue::Array(records), "records")
    } else {
        let record = crate::record::create_resolved_record(&services, &table, input, files)?;
        (PhpValue::Object(record), "record")
    };
    let name = wrapped(renderer, "as", configuration, Value::from(default_name))?.to_php_string();
    data.insert(name.as_str(), output);
    Ok(data)
}

/// `$cObj->data[$fieldName] ?? ''` as string.
fn field_string(renderer: &ContentObjectRenderer<'_>, field: &str) -> String {
    renderer
        .data
        .get(field)
        .map(Value::to_php_string)
        .unwrap_or_default()
}

/// `SplitProcessor`.
fn split(
    renderer: &mut ContentObjectRenderer<'_>,
    configuration: &TypoScriptArray,
    mut data: PhpArray,
) -> Result<PhpArray, Error> {
    if !applies(renderer, configuration)? {
        return Ok(data);
    }
    let field = wrapped(renderer, "fieldName", configuration, Value::from(""))?;
    if !field.truthy() {
        return Ok(data);
    }
    let field = field.to_php_string();
    let value = field_string(renderer, &field);
    let name = wrapped(renderer, "as", configuration, Value::from(field.as_str()))?.to_php_string();
    let delimiter =
        wrapped(renderer, "delimiter", configuration, Value::from("\n"))?.to_php_string();
    let integers = wrapped(
        renderer,
        "filterIntegers",
        configuration,
        Value::Bool(false),
    )?
    .truthy();
    let unique = wrapped(renderer, "filterUnique", configuration, Value::Bool(false))?.truthy();
    let remove_empty = wrapped(
        renderer,
        "removeEmptyEntries",
        configuration,
        Value::Bool(false),
    )?
    .truthy();
    if delimiter.is_empty() {
        return Err(Error::Engine(
            "explode(): Argument #1 ($separator) cannot be empty".into(),
        ));
    }
    let parts: Vec<&str> = value.split(delimiter.as_str()).collect();
    let mut result: Vec<PhpValue> = Vec::new();
    for part in parts {
        if remove_empty && typo3_core::php::trim(part).is_empty() {
            continue;
        }
        if integers {
            result.push(PhpValue::Int(crate::php::string_to_int(part)));
        } else {
            result.push(PhpValue::from(typo3_core::php::trim(part)));
        }
    }
    let mut list: PhpArray = result.into_iter().collect();
    if unique {
        list = typo3_php::standard::array_unique(&list);
    }
    data.insert(name.as_str(), PhpValue::Array(list));
    Ok(data)
}

/// `CommaSeparatedValueProcessor` with `CsvUtility::csvToArray()`.
fn comma_separated_value(
    renderer: &mut ContentObjectRenderer<'_>,
    configuration: &TypoScriptArray,
    mut data: PhpArray,
) -> Result<PhpArray, Error> {
    if !applies(renderer, configuration)? {
        return Ok(data);
    }
    let field = wrapped(renderer, "fieldName", configuration, Value::from(""))?;
    if !field.truthy() {
        return Ok(data);
    }
    let field = field.to_php_string();
    let value = field_string(renderer, &field);
    let name = wrapped(renderer, "as", configuration, Value::from(field.as_str()))?.to_php_string();
    let maximum = wrapped(renderer, "maximumColumns", configuration, Value::Int(0))?.to_int();
    let delimiter =
        wrapped(renderer, "fieldDelimiter", configuration, Value::from(","))?.to_php_string();
    let enclosure =
        wrapped(renderer, "fieldEnclosure", configuration, Value::from("\""))?.to_php_string();
    let table = csv_to_array(value.as_bytes(), &delimiter, &enclosure, maximum)?;
    data.insert(name.as_str(), PhpValue::Array(table));
    Ok(data)
}

/// `CsvUtility::csvToArray()`.
pub(crate) fn csv_to_array(
    content: &[u8],
    delimiter: &str,
    enclosure: &str,
    maximum: i64,
) -> Result<PhpArray, Error> {
    let single = |value: &str, what: &str| -> Result<u8, Error> {
        match value.as_bytes() {
            [byte] => Ok(*byte),
            _ => Err(Error::Engine(format!(
                "fgetcsv(): Argument #{} (${what}) must be a single character",
                if what == "separator" { 3 } else { 4 }
            ))),
        }
    };
    let delimiter = single(delimiter, "separator")?;
    let enclosure = single(enclosure, "enclosure")?;
    let rows = typo3_php::csv::fgetcsv_all(content, delimiter, enclosure, Some(b'\\'));
    let line_break = crate::php::preg::Regex::new("|<br */?>|i").expect("valid pattern");
    let mut maximum_cells = 0;
    let mut table: Vec<Vec<Option<String>>> = Vec::new();
    for row in rows {
        maximum_cells = maximum_cells.max(row.len());
        table.push(
            row.into_iter()
                .map(|cell| {
                    let cell = String::from_utf8_lossy(&cell.unwrap_or_default()).into_owned();
                    Some(
                        line_break
                            .replace(cell.as_bytes(), b"\n", None)
                            .map(|b| String::from_utf8_lossy(&b).into_owned())
                            .unwrap_or(cell),
                    )
                })
                .collect(),
        );
    }
    let maximum = maximum.max(0) as usize;
    if maximum > maximum_cells {
        maximum_cells = maximum;
    }
    let mut result = PhpArray::new();
    for row in table {
        let mut cells: PhpArray = row
            .into_iter()
            .map(|cell| PhpValue::from(cell.unwrap_or_default()))
            .collect();
        for key in 0..maximum_cells {
            if maximum > 0 && maximum < maximum_cells && key >= maximum {
                cells.remove(&Key::Int(key as i64));
            } else if cells.get(&Key::Int(key as i64)).is_none() {
                cells.insert(Key::Int(key as i64), PhpValue::from(""));
            }
        }
        result.push(PhpValue::Array(cells));
    }
    Ok(result)
}

/// `SiteProcessor`.
fn site(
    renderer: &mut ContentObjectRenderer<'_>,
    configuration: &TypoScriptArray,
    mut data: PhpArray,
) -> Result<PhpArray, Error> {
    let name = wrapped(renderer, "as", configuration, Value::from("site"))?.to_php_string();
    let services = renderer.services()?;
    data.insert(
        name.as_str(),
        services.site.as_ref().map_or(PhpValue::Null, |site| {
            PhpValue::object(typo3_condition::objects::SiteObject::new((**site).clone()))
        }),
    );
    Ok(data)
}

/// `SiteLanguageProcessor`.
fn site_language(
    renderer: &mut ContentObjectRenderer<'_>,
    configuration: &TypoScriptArray,
    mut data: PhpArray,
) -> Result<PhpArray, Error> {
    let name = wrapped(renderer, "as", configuration, Value::from("siteLanguage"))?.to_php_string();
    let services = renderer.services()?;
    data.insert(
        name.as_str(),
        services
            .language
            .as_ref()
            .map_or(PhpValue::Null, |language| {
                PhpValue::Array(crate::bridge::site_to_php_array(&language.to_array()))
            }),
    );
    Ok(data)
}

/// `DatabaseQueryProcessor`.
fn database_query(
    renderer: &mut ContentObjectRenderer<'_>,
    configuration: &TypoScriptArray,
    mut data: PhpArray,
) -> Result<PhpArray, Error> {
    if !applies(renderer, configuration)? {
        return Ok(data);
    }
    let table = wrapped(renderer, "table", configuration, Value::from(""))?;
    if !table.truthy() {
        return Ok(data);
    }
    let table = table.to_php_string();
    let mut configuration = configuration.clone();
    configuration.shift_remove("table.");
    configuration.shift_remove("table");
    let name = wrapped(renderer, "as", &configuration, Value::from("records"))?.to_php_string();
    let records = renderer.get_records(&table, &configuration)?;
    let mut processed = PhpArray::new();
    for (key, record) in records.into_iter().enumerate() {
        let mut child = ContentObjectRenderer::new(&mut *renderer.request);
        child.start(record.clone(), &table);
        let mut variables = PhpArray::new();
        variables.insert("data", PhpValue::Array(php_array(&record)));
        let variables = child.process_data(&configuration, variables)?;
        processed.insert(Key::Int(key as i64), PhpValue::Array(variables));
    }
    data.insert(name.as_str(), PhpValue::Array(processed));
    Ok(data)
}

/// `PageContentFetchingProcessor`.
fn page_content(
    renderer: &mut ContentObjectRenderer<'_>,
    configuration: &TypoScriptArray,
    mut data: PhpArray,
) -> Result<PhpArray, Error> {
    if !applies(renderer, configuration)? {
        return Ok(data);
    }
    let name = wrapped(renderer, "as", configuration, Value::from("content"))?.to_php_string();
    let areas = crate::page_layout::fetched_content_areas(renderer)?;
    data.insert(name.as_str(), PhpValue::Object(std::rc::Rc::new(areas)));
    Ok(data)
}

/// `FilesProcessor`: only records without files are rendered; files need FAL.
fn files(
    renderer: &mut ContentObjectRenderer<'_>,
    configuration: &TypoScriptArray,
    data: PhpArray,
) -> Result<PhpArray, Error> {
    crate::files::files_processor(renderer, configuration, data)
}
