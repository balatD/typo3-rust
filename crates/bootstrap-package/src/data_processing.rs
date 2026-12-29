//! `DataProcessing/`.

use typo3_fluid_typo3::php::{to_int, trim_explode};
use typo3_fluid_typo3::resource::{self, Resource};
use typo3_frontend::extension::{
    DataProcessing, csv_to_array, flex_form_content, php_int, typoscript_to_php,
};
use typo3_frontend::{ArrayValue, ContentObjectRenderer, Error, TypoScriptArray};
use typo3_php::{Array, Key, Value};
use typo3_resource::AnyFile;
use typo3_resource::factory::{self, FileOrFolder};

use crate::icon::{Icon, file_exists};
use crate::settings::constants_below;
use crate::{as_array, class};

type Process =
    fn(&mut ContentObjectRenderer<'_>, &DataProcessing<'_>, Array) -> Result<Array, Error>;

pub const PROCESSORS: [(&str, Process); 9] = [
    (class!("DataProcessing\\ArrayProcessor"), array),
    (class!("DataProcessing\\ConstantsProcessor"), constants),
    (
        class!("DataProcessing\\ContainerContextProcessor"),
        container_context,
    ),
    (class!("DataProcessing\\CsvFileProcessor"), csv_file),
    (class!("DataProcessing\\FileFilterProcessor"), file_filter),
    (class!("DataProcessing\\FlexFormProcessor"), flex_form),
    (class!("DataProcessing\\IconsDataProcessor"), icons),
    (class!("DataProcessing\\SkiplinkProcessor"), skiplinks),
    (class!("DataProcessing\\StaticFilesProcessor"), static_files),
];

/// Text, or `default` when it is empty.
fn text_or(
    renderer: &mut ContentObjectRenderer<'_>,
    configuration: &DataProcessing<'_>,
    name: &str,
    default: &str,
) -> Result<String, Error> {
    let text = configuration.text(renderer, name, "")?;
    Ok(match text.is_empty() {
        true => default.to_string(),
        false => text,
    })
}

fn array_at<'t>(configuration: &'t TypoScriptArray, name: &str) -> Option<&'t TypoScriptArray> {
    match configuration.get(name)? {
        ArrayValue::Array(array) => Some(array),
        ArrayValue::Value(_) => None,
    }
}

/// The values of a list in TypoScript with their `stdWrap`, without empty ones.
fn values(
    renderer: &mut ContentObjectRenderer<'_>,
    configuration: &DataProcessing<'_>,
    name: &str,
) -> Result<Vec<(String, String)>, Error> {
    let Some(list) = array_at(configuration.processor, name) else {
        return Ok(Vec::new());
    };
    let mut values: Vec<(String, String)> = Vec::new();
    for name in list.keys() {
        check_key(name)?;
        let name = name.strip_suffix('.').unwrap_or(name);
        if values.iter().any(|(known, _)| known == name) {
            continue;
        }
        let value = renderer.std_wrap_value(name, list, "".into())?;
        let value = value.to_php_string();
        if !value.is_empty() {
            values.push((name.to_string(), value));
        }
    }
    Ok(values)
}

/// PHP makes integers of such keys, which `substr()` refuses.
fn check_key(name: &str) -> Result<(), Error> {
    match Key::from(name) {
        Key::String(_) => Ok(()),
        Key::Int(_) => {
            let message = "substr(): Argument #1 ($string) must be of type string, int given";
            Err(Error::Engine(message.into()))
        }
    }
}

fn is_empty(value: &Value) -> bool {
    matches!(value, Value::String(text) if text.is_empty())
}

fn unsupported(what: &str) -> Error {
    Error::Unsupported(what.into())
}

fn field(data: &Array, name: &str) -> Option<Value> {
    let record = as_array(data.get(&Key::from("data"))?)?;
    record.get(&Key::from(name)).cloned()
}

fn extensions(renderer: &ContentObjectRenderer<'_>, list: &str) -> Result<String, Error> {
    let files = renderer.files()?;
    let fal = files.fal();
    let configuration = &fal.configuration;
    Ok(match list {
        "image" => configuration.graphics.imagefile_ext.clone(),
        "media" => configuration.mediafile_ext.clone(),
        "text" => configuration.textfile_ext.clone(),
        _ => String::new(),
    })
}

fn array(
    renderer: &mut ContentObjectRenderer<'_>,
    configuration: &DataProcessing<'_>,
    mut data: Array,
) -> Result<Array, Error> {
    let values = values(renderer, configuration, "data.")?;
    let values: Array = values
        .into_iter()
        .map(|(name, value)| (Key::from(name.as_str()), Value::from(value)))
        .collect();
    let name = text_or(renderer, configuration, "as", "staticData")?;
    data.insert(name.as_str(), values);
    Ok(data)
}

fn constants(
    renderer: &mut ContentObjectRenderer<'_>,
    configuration: &DataProcessing<'_>,
    mut data: Array,
) -> Result<Array, Error> {
    let key = text_or(renderer, configuration, "key", "page")?;
    let settings = renderer.request().settings.as_ref().map(typoscript_to_php);
    let constants = constants_below(&settings.unwrap_or_default(), &key);
    let name = text_or(renderer, configuration, "as", "constants")?;
    data.insert(name.as_str(), constants);
    Ok(data)
}

/// The containers around an element of EXT:container, the outermost first.
fn container_context(
    renderer: &mut ContentObjectRenderer<'_>,
    _: &DataProcessing<'_>,
    mut data: Array,
) -> Result<Array, Error> {
    let parent = field(&data, "tx_container_parent").filter(|parent| !parent.is_null());
    let Some(parent) = parent.filter(|parent| !matches!(parent, Value::Int(0))) else {
        return Ok(data);
    };
    let page = field(&data, "pid").map_or(0, |pid| php_int(&pid));
    let mut query = TypoScriptArray::new();
    query.insert("pidInList".into(), ArrayValue::Value(page.to_string()));
    let records = renderer.get_records("tt_content", &query)?;
    let records: Vec<Array> = records
        .iter()
        .map(typo3_frontend::extension::php_array)
        .collect();
    let column = |record: &Array, name: &str| record.get(&Key::from(name)).map_or(0, php_int);
    let mut context = Vec::new();
    let mut parent = php_int(&parent);
    let mut child_column = field(&data, "colPos").unwrap_or(Value::Null);
    while let Some(record) = records
        .iter()
        .find(|record| column(record, "uid") == parent)
    {
        // The original does not end for elements that contain each other
        if context.len() > records.len() {
            return Err(unsupported("containers that contain each other"));
        }
        let mut record = record.clone();
        let own_column = record.get(&Key::from("colPos")).cloned();
        record.insert("childColPos", child_column);
        child_column = own_column.unwrap_or(Value::Null);
        parent = column(&record, "tx_container_parent");
        context.push(Value::Array(record));
    }
    context.reverse();
    data.insert("containerContext", context.into_iter().collect::<Array>());
    Ok(data)
}

fn csv_file(
    renderer: &mut ContentObjectRenderer<'_>,
    configuration: &DataProcessing<'_>,
    data: Array,
) -> Result<Array, Error> {
    let maximum = configuration.text(renderer, "maximumColumns", "0")?;
    let maximum = to_int(&Value::from(maximum));
    let delimiter = configuration.text(renderer, "fieldDelimiter", ",")?;
    let enclosure = configuration.text(renderer, "fieldEnclosure", "\"")?;
    let mut data = renderer.process_with("files", configuration.processor, data)?;
    let name = configuration.text(renderer, "as", "files")?;
    let files = match data.remove(&Key::from(name.as_str())) {
        Some(Value::Array(files)) => files,
        _ => Array::new(),
    };
    let mut tables = Array::new();
    for file in files.values() {
        let Some((Resource::Reference(reference), files)) = resource::of_value(file) else {
            if !file.is_null() && !is_empty(file) {
                tables.push(file.clone());
            }
            continue;
        };
        if reference.extension() != "csv" {
            continue;
        }
        let content = reference.original_file().contents(&files.fal())?;
        let table = csv_to_array(&content, &delimiter, &enclosure, maximum)?;
        let entry: Array = [
            ("file", file.clone()),
            ("bodytext", Value::String(content)),
            ("table", Value::Array(table)),
        ]
        .into_iter()
        .collect();
        tables.push(entry);
    }
    data.insert(name.as_str(), tables);
    Ok(data)
}

fn file_filter(
    renderer: &mut ContentObjectRenderer<'_>,
    configuration: &DataProcessing<'_>,
    mut data: Array,
) -> Result<Array, Error> {
    let list = configuration.text(renderer, "predefinedList", "image")?;
    let allowed = extensions(renderer, &list)?;
    let allowed = configuration.text(renderer, "allowedFileExtensions", &allowed)?;
    let allowed = trim_explode(",", &allowed, false);
    let name = configuration.text(renderer, "variableName", "files")?;
    let Some(Value::Array(files)) = data.get(&Key::from(name.as_str())) else {
        return Ok(data);
    };
    let is_allowed = |value: &Value| match resource::of_value(value) {
        Some((file @ (Resource::Reference(_) | Resource::File(_)), _)) => {
            allowed.contains(&file.extension())
        }
        _ => true,
    };
    let files: Array = files
        .iter()
        .filter(|(_, value)| is_allowed(value))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    data.insert(name.as_str(), files);
    Ok(data)
}

fn flex_form(
    renderer: &mut ContentObjectRenderer<'_>,
    configuration: &DataProcessing<'_>,
    mut data: Array,
) -> Result<Array, Error> {
    let name = text_or(renderer, configuration, "fieldName", "pi_flexform")?;
    let Some(Value::String(content)) = field(&data, &name) else {
        return Ok(data);
    };
    let content =
        String::from_utf8(content).map_err(|_| unsupported("a FlexForm that is not UTF-8"))?;
    let content = flex_form_content(&content)?;
    let target = configuration.text(renderer, "as", "")?;
    if !target.is_empty() {
        data.insert(target.as_str(), content);
    } else if let Some(Value::Array(record)) = data.get_mut(&Key::from("data")) {
        record.insert(name.as_str(), content);
    }
    Ok(data)
}

fn icons(
    renderer: &mut ContentObjectRenderer<'_>,
    configuration: &DataProcessing<'_>,
    mut data: Array,
) -> Result<Array, Error> {
    let set = configuration.text(renderer, "iconSet", "")?;
    let identifier = configuration.text(renderer, "iconIdentifier", "")?;
    let file_field = configuration.text(renderer, "iconFileFieldName", "")?;
    let mut icon = None;
    if !set.is_empty() && !identifier.is_empty() {
        let services = renderer.services()?;
        let exists = |file: &str| file_exists(&services.environment, &services.packages, file);
        icon = Icon::of_set(&set, &identifier, exists);
    } else if !file_field.is_empty() {
        let mut references = TypoScriptArray::new();
        references.insert("fieldName".into(), ArrayValue::Value(file_field));
        let mut files = TypoScriptArray::new();
        files.insert("references.".into(), ArrayValue::Array(references));
        let found = renderer.process_with("files", &files, Array::new())?;
        let found = found.get(&Key::from("files")).and_then(as_array);
        let file = found.and_then(|files| files.get(&Key::Int(0)));
        if let Some((file, (resource, files))) =
            file.and_then(|file| Some((file, resource::of_value(file)?)))
        {
            let url = resource.public_url(&files.fal())?.unwrap_or_default();
            icon = Some(Icon::of_file(file.clone(), &resource, url));
        }
    }
    let name = configuration.text(renderer, "as", "icon")?;
    data.insert(name.as_str(), icon.unwrap_or(Value::Null));
    Ok(data)
}

fn skiplinks(
    renderer: &mut ContentObjectRenderer<'_>,
    configuration: &DataProcessing<'_>,
    mut data: Array,
) -> Result<Array, Error> {
    let mut links = Vec::new();
    let entries = array_at(configuration.processor, "entries.");
    for (name, entry) in entries.into_iter().flatten() {
        check_key(name)?;
        let ArrayValue::Array(entry) = entry else {
            continue;
        };
        let text = |name: &str| match entry.get(name) {
            Some(ArrayValue::Value(value)) => Some(Value::from(value.as_str())),
            _ => None,
        };
        let (Some(label), Some(section)) = (text("label"), text("section")) else {
            continue;
        };
        let or_null = |value: Value| match is_empty(&value) {
            true => Value::Null,
            false => value,
        };
        let priority = text("priority").map_or(0, |value| php_int(&value));
        let link: Array = [
            ("label", or_null(label)),
            ("section", or_null(section)),
            ("priority", Value::Int(priority)),
        ]
        .into_iter()
        .collect();
        links.push((priority, Value::Array(link)));
    }
    links.sort_by_key(|(priority, _)| std::cmp::Reverse(*priority));
    let links: Array = links.into_iter().map(|(_, link)| link).collect();
    let name = text_or(renderer, configuration, "as", "skiplinks")?;
    data.insert(name.as_str(), links);
    Ok(data)
}

fn static_files(
    renderer: &mut ContentObjectRenderer<'_>,
    configuration: &DataProcessing<'_>,
    mut data: Array,
) -> Result<Array, Error> {
    if !configuration.applies(renderer)? {
        return Ok(data);
    }
    let paths = values(renderer, configuration, "files.")?;
    let files = renderer.files()?;
    let services = renderer.services()?;
    let mut found = Array::new();
    for (name, path) in paths {
        if file_exists(&services.environment, &services.packages, &path) {
            let resource = factory::retrieve_file_or_folder_object(&files.fal(), &path)?;
            let resource = resource.map(|resource| match resource {
                FileOrFolder::File(AnyFile::File(file)) => Resource::File(file),
                FileOrFolder::File(AnyFile::Processed(file)) => Resource::Processed(file),
                FileOrFolder::Folder(folder) => Resource::Folder(folder),
            });
            let value = resource.map(|resource| resource::value(resource, files.clone()));
            found.insert(name.as_str(), value.unwrap_or(Value::Null));
        }
    }
    let name = text_or(renderer, configuration, "as", "staticFiles")?;
    data.insert(name.as_str(), found);
    Ok(data)
}
