//! `RecordListDownloadController` and `DownloadRecordList`: the records of the List module as CSV
//! or JSON.

use std::rc::Rc;

use typo3_backend_utility::php::in_list;
use typo3_frontend::Response;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use super::list::DatabaseRecordList;
use super::translation;
use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::event::{
    BeforeRecordDownloadIsExecutedEvent, BeforeRecordDownloadPresetsAreDisplayedEvent,
    DownloadPreset,
};
use crate::php::{to_int, to_string};
use crate::shell::Shell;
use crate::view::{fluid_error, value_string};

const LABELS: &str = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.";

/// The name, its setting in the TSconfig, and the values by their label.
type CsvOption = (
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
);

/// `DOWNLOAD_FORMATS`: the options with their values, the default first.
const CSV_OPTIONS: [CsvOption; 2] = [
    (
        "delimiter",
        "csvDelimiter",
        &[("comma", ","), ("semicolon", ";"), ("pipe", "|")],
    ),
    (
        "quote",
        "csvQuote",
        &[("doublequote", "\""), ("singlequote", "'"), ("space", " ")],
    ),
];

fn array(entries: impl IntoIterator<Item = (&'static str, Value)>) -> Array {
    entries
        .into_iter()
        .map(|(name, value)| (Key::from(name), value))
        .collect()
}

fn text(array: &Array, path: &[&str]) -> String {
    array.at(path).map(to_string).unwrap_or_default()
}

fn sub_array(array: &Array, path: &[&str]) -> Array {
    match array.at(path) {
        Some(Value::Array(value)) => value.clone(),
        _ => Array::new(),
    }
}

/// `mod.web_list` of the page TSconfig, with dots.
fn module_ts_config(shell: &Shell<'_, '_>, id: i64) -> Result<Array, Error> {
    let ts_config = typo3_backend_utility::tsconfig::pages_ts_config(&shell.utility(), id)?;
    Ok(sub_array(&ts_config, &["mod.", "web_list."]))
}

/// The presets of the page TSconfig and of listeners. The last one with an identifier counts.
fn presets(
    shell: &Shell<'_, '_>,
    ts_config: &Array,
    table: &str,
    id: i64,
) -> Result<Vec<DownloadPreset>, Error> {
    let configured = sub_array(ts_config, &["downloadPresets.", &format!("{table}.")]);
    let mut presets = Vec::new();
    for configuration in configured.values() {
        let Value::Array(configuration) = configuration else {
            continue;
        };
        let label = text(configuration, &["label"]);
        let columns = text(configuration, &["columns"]);
        let columns = typo3_backend_utility::php::trim_explode(",", &columns, true);
        if !columns.is_empty() && !label.is_empty() {
            let columns: Vec<&str> = columns.iter().map(String::as_str).collect();
            let identifier = text(configuration, &["identifier"]);
            presets.push(DownloadPreset::new(&label, &columns, &identifier));
        }
    }
    let presets = unique(presets);
    let events = &shell.scope.instance.events;
    let event = events.dispatch(|| BeforeRecordDownloadPresetsAreDisplayedEvent {
        database_table: table.to_string(),
        presets: presets.clone(),
        id,
    })?;
    Ok(event.map_or(presets, |event| unique(event.presets)))
}

fn unique(all: Vec<DownloadPreset>) -> Vec<DownloadPreset> {
    let mut presets: Vec<DownloadPreset> = Vec::new();
    for preset in all {
        let same = |other: &&mut DownloadPreset| other.identifier == preset.identifier;
        match presets.iter_mut().find(same) {
            Some(other) => *other = preset,
            None => presets.push(preset),
        }
    }
    presets
}

/// `getFormatOptionsWithResolvedDefaults()`.
fn format_options(ts_config: &Array) -> Array {
    let mut options = Array::new();
    let mut defaults = Array::new();
    for (name, setting, values) in CSV_OPTIONS {
        let mut values: Array = values
            .iter()
            .map(|(label, value)| (Key::from(*label), Value::from(*value)))
            .collect();
        let mut default = values.values().next().map(to_string).unwrap_or_default();
        let configured = text(ts_config, &[setting]);
        if !configured.is_empty() && configured != "0" {
            if !values.values().any(|value| to_string(value) == configured) {
                values.insert("custom", configured.as_str());
            }
            default = configured;
        }
        options.insert(name, values);
        defaults.insert(name, default);
    }
    let meta = array(["full", "prefix", "none"].map(|name| (name, Value::from(name))));
    let json = array([
        (
            "options",
            Value::Array(array([("meta", Value::Array(meta))])),
        ),
        (
            "defaults",
            Value::Array(array([("meta", Value::from("prefix"))])),
        ),
    ]);
    array([
        (
            "csv",
            Value::Array(array([
                ("options", Value::Array(options)),
                ("defaults", Value::Array(defaults)),
            ])),
        ),
        ("json", Value::Array(json)),
    ])
}

/// `downloadSettingsAction()`: the form in the dialog of the button "Download".
pub(crate) fn download_settings_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let table = text(&request.query, &["table"]);
    if table.is_empty() {
        return Err(Error::exception(
            "RuntimeException",
            1624551586,
            "No table was given for downloading records",
        ));
    }
    let id = request.query.at(&["id"]).map_or(0, to_int);
    let ts_config = module_ts_config(&shell, id)?;
    let presets: Array = presets(&shell, &ts_config, &table, id)?
        .into_iter()
        .map(|preset| {
            let columns: Array = preset.columns.into_iter().map(Value::from).collect();
            let entry = array([
                ("identifier", Value::from(preset.identifier.as_str())),
                ("label", Value::from(preset.label)),
                ("columns", Value::Array(columns)),
            ]);
            (Key::from(preset.identifier.as_str()), Value::Array(entry))
        })
        .collect();
    let formats: Array = ["csv", "json"].into_iter().map(Value::from).collect();
    let view = shell.view()?;
    view.assign_multiple(&array([
        ("table", Value::from(table)),
        ("downloadArguments", Value::Array(request.query.clone())),
        ("formats", Value::Array(formats)),
        ("formatOptions", Value::Array(format_options(&ts_config))),
        ("presets", Value::Array(presets)),
    ]))
    .map_err(fluid_error)?;
    let html = view
        .render(Some("RecordDownloadSettings"))
        .map_err(fluid_error)?;
    Ok(Response::html(&value_string(&html), 200, &[]))
}

/// `handleDownloadRequest()`.
pub(crate) fn download_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let body = request.body.clone().unwrap_or_default();
    let table = text(&body, &["table"]);
    if table.is_empty() {
        return Err(Error::exception(
            "RuntimeException",
            1623941276,
            "No table was given for downloading records",
        ));
    }
    let denied = |code: i64| {
        Error::exception(
            "TYPO3\\CMS\\Backend\\Exception\\AccessDeniedException",
            code,
            "Insufficient permissions for accessing this download",
        )
    };
    let may_select = |user: &typo3_authentication::BackendUser| user.check("tables_select", &table);
    if !scope.user.borrow().as_ref().is_some_and(may_select) {
        return Err(denied(1756895674));
    }
    let format = text(&body, &["format"]);
    if !["csv", "json"].contains(&format.as_str()) {
        return Err(Error::exception(
            "RuntimeException",
            1624562166,
            "No or an invalid download format given",
        ));
    }
    let timezone = shell.utility().timezone;
    let now = typo3_backend_utility::date::php_date("dmy-Hi", scope.globals.now, timezone);
    let filename = file_name(
        &text(&body, &["filename"]),
        &format,
        format!("{table}_{now}.{format}"),
    )?;
    let id = body.at(&["id"]).map_or(0, to_int);
    let ts_config = module_ts_config(&shell, id)?;
    let search = text(&body, &["searchString"]);
    let levels = body
        .at(&["searchLevels"])
        .filter(|levels| !levels.is_null())
        .or_else(|| ts_config.at(&["searchLevel.", "default"]))
        .map_or(0, to_int);
    let page_context = Rc::new(crate::page_context::create_with_languages(
        &shell,
        id,
        &[0],
    )?);
    let searches_everywhere = id == 0 && !search.is_empty() && levels != 0;
    if page_context.page_record.is_none() && !searches_everywhere {
        return Err(denied(1623941361));
    }
    let raw_values = body.at(&["rawValues"]).is_some_and(Value::to_bool);

    let mut list = DatabaseRecordList::new(&shell, page_context.clone());
    let languages = page_context.site.available_languages(&shell, false, id)?;
    list.set_languages_allowed_for_user(languages);
    list.start(id, &table, 0, &search, levels, 0)?;
    let preset = text(&body, &["preset"]);
    if body.at(&["allColumns"]).is_some_and(Value::to_bool) || !preset.is_empty() {
        let allowed = list.allowed_fields_for_table(&table)?;
        let allowed: Array = allowed.into_iter().map(Value::from).collect();
        list.set_fields.insert(table.as_str(), allowed);
    }
    let mut columns = list.columns_to_render(&table, false)?;
    if let Some(preset) = presets(&shell, &ts_config, &table, id)?
        .into_iter()
        .find(|candidate| !preset.is_empty() && candidate.identifier == preset)
    {
        let allowed: Vec<String> = preset
            .columns
            .into_iter()
            .filter(|column| columns.contains(column))
            .collect();
        if !allowed.is_empty() {
            columns = allowed;
        }
    }
    let mut header = Array::new();
    for column in &columns {
        let label = match raw_values {
            true => column.clone(),
            false => column_label(&shell, id, &table, column)?,
        };
        header.insert(column.as_str(), label);
    }
    let hide_translations = text(&ts_config, &["hideTranslations"]);
    let hide_translations = hide_translations == "*" || in_list(&hide_translations, &table);
    let records = records(&list, &table, &columns, hide_translations, raw_values)?;
    let events = &scope.instance.events;
    let event = events.dispatch(|| BeforeRecordDownloadIsExecutedEvent {
        header_row: header.clone(),
        records: records.clone(),
        table: table.clone(),
        format: format.clone(),
        filename: filename.clone(),
        id,
        mod_ts_config: ts_config.clone(),
        columns_to_render: columns.clone(),
        hide_translations,
    })?;
    let (header, records) = match event {
        Some(event) => (event.header_row, event.records),
        None => (header, records),
    };

    let options = format_options(&ts_config);
    let option = |name: &str| {
        body.at(&[&format, name])
            .filter(|value| !value.is_null())
            .or_else(|| options.at(&[&format, "defaults", name]))
            .map(to_string)
            .unwrap_or_default()
    };
    let content = if format == "csv" {
        let (delimiter, quote) = (option("delimiter"), option("quote"));
        let mut lines = vec![csv_line(&header, &delimiter, &quote)?];
        for record in &records {
            lines.push(csv_line(record, &delimiter, &quote)?);
        }
        lines.join(&b"\r\n"[..])
    } else {
        let records: Array = records.into_iter().map(Value::Array).collect();
        let result = match option("meta").as_str() {
            "prefix" => [(Key::from(format!("{table}:{id}").as_str()), records)]
                .into_iter()
                .collect(),
            "full" => {
                let user = scope.user.borrow();
                let user = user
                    .as_ref()
                    .and_then(|user| user.user_field("username").map(to_string));
                // not "rawValues", which the form sends
                let values = match body.at(&["rawvalues"]).is_some_and(Value::to_bool) {
                    true => "raw",
                    false => "processed",
                };
                let columns: Array = header.values().cloned().collect();
                let options = array([
                    ("columns", Value::Array(columns)),
                    ("values", Value::from(values)),
                ]);
                let mut meta = array([
                    ("table", Value::from(table.as_str())),
                    ("page", Value::Int(id)),
                    ("timestamp", Value::Int(scope.globals.exec_time)),
                    ("user", Value::from(user.unwrap_or_default())),
                    ("site", Value::from(crate::page::sitename(scope))),
                    ("options", Value::Array(options)),
                ]);
                let levels = body.at(&["searchLevels"]).map_or(0, to_int);
                if !search.is_empty() || levels != 0 {
                    let search = array([
                        ("searchTerm", Value::from(search.as_str())),
                        ("searchLevels", Value::Int(levels)),
                    ]);
                    meta.insert("search", search);
                }
                array([
                    ("meta", Value::Array(meta)),
                    ("records", Value::Array(records)),
                ])
            }
            _ => records,
        };
        typo3_php::format::json_encode(&Value::Array(result), 0).unwrap_or_default()
    };
    let mut response = Response::new(200)
        .with_header("Content-Type", "application/octet-stream")
        .with_header(
            "Content-Disposition",
            &format!("attachment; filename={filename}"),
        );
    match String::from_utf8(content) {
        Ok(content) => response.body = content,
        Err(error) => response.binary_body = Some(error.into_bytes()),
    }
    Ok(response)
}

/// `generateFilename()`.
fn file_name(name: &str, format: &str, default: String) -> Result<String, Error> {
    let is_valid = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
    // "$" of the pattern matches before a line feed at the end
    let line = name.strip_suffix('\n').unwrap_or(name);
    if line.is_empty() || !line.chars().all(is_valid) {
        return Ok(default);
    }
    Ok(match name.rsplit_once('.') {
        None if line != name => {
            return Err(Error::exception(
                "InvalidArgumentException",
                1436717269,
                "Invalid header value for header \"0\"",
            ));
        }
        None | Some((_, "")) => format!("{}.{format}", name.trim_end_matches('.')),
        Some((_, extension)) if extension == format => name.to_string(),
        Some(_) => default,
    })
}

/// The label of a column in the header of the download.
fn column_label(
    shell: &Shell<'_, '_>,
    id: i64,
    table: &str,
    column: &str,
) -> Result<String, Error> {
    let utility = shell.utility();
    let schema = utility.schema(table);
    let Some(field) = schema.as_ref().and_then(|schema| schema.field(column)) else {
        let label = shell.sl(&format!("{LABELS}{column}"))?;
        return Ok(match label.as_str() {
            "" | "0" => column.to_string(),
            _ => label,
        });
    };
    let ts_config = typo3_backend_utility::tsconfig::pages_ts_config(&utility, id)?;
    let path = ["TCEFORM.", &format!("{table}."), &format!("{column}.")];
    let configuration = sub_array(&ts_config, &path);
    let labels = match configuration.at(&["label."]) {
        Some(labels) => labels.clone(),
        None => Value::Array(Array::new()),
    };
    let fallback = configuration.at(&["label"]).map(to_string);
    let label = shell
        .language()
        .translate_label(&labels, &fallback.unwrap_or_else(|| field.label.clone()))
        .map_err(crate::controller::localization_error)?;
    Ok(label.trim().trim_end_matches(':').to_string())
}

/// `DownloadRecordList::getRecords()`.
fn records(
    list: &DatabaseRecordList<'_, '_, '_>,
    table: &str,
    columns: &[String],
    hide_translations: bool,
    raw_values: bool,
) -> Result<Vec<Array>, Error> {
    let schema = list.schema(table)?;
    let fields = list.fields_to_select(table, columns)?;
    let rows = list
        .query_builder(table, &fields, true, 0, 0)?
        .fetch_all()
        .map_err(typo3_authentication::database::database_error)?;
    let language_field = schema.language_field().unwrap_or_default();
    let mut result = Vec::new();
    for row in rows.iter().map(typo3_authentication::row_to_array) {
        result.push(prepare_row(list, table, row.clone(), columns, raw_values)?);
        if !schema.is_language_aware()
            || hide_translations
            || row.at(&[&language_field]).map_or(0, to_int) == -1
        {
            continue;
        }
        let uid = row.at(&["uid"]).map_or(0, to_int);
        let translations = translation::translation_info(list.shell, &schema, uid, &row)?;
        for (language, record) in translations.unwrap_or_default() {
            if !typo3_backend_utility::access::check_language_access(&list.utility, language) {
                continue;
            }
            let selected: Array = fields
                .iter()
                .filter_map(|field| Some((Key::from(field.as_str()), record.at(&[field])?.clone())))
                .collect();
            result.push(prepare_row(list, table, selected, columns, raw_values)?);
        }
    }
    Ok(result)
}

/// `DownloadRecordList::prepareRow()`.
fn prepare_row(
    list: &DatabaseRecordList<'_, '_, '_>,
    table: &str,
    mut row: Array,
    columns: &[String],
    raw_values: bool,
) -> Result<Array, Error> {
    let label_field = list.schema(table)?.label_field().unwrap_or_default();
    for column in columns
        .iter()
        .filter(|column| !raw_values && *column != "pid")
    {
        let value = if *column == label_field {
            Value::from(typo3_backend_utility::record::get_record_title(
                &list.utility,
                table,
                &row,
                false,
                true,
            )?)
        } else {
            typo3_backend_utility::processed_value::get_processed_value_extra(
                &list.utility,
                table,
                column,
                row.at(&[column]).unwrap_or(&Value::Null),
                0,
                row.at(&["uid"]).unwrap_or(&Value::Null),
                0,
                &row,
            )?
        };
        row.insert(column.as_str(), value);
    }
    Ok(row
        .iter()
        .filter(|(key, _)| {
            columns
                .iter()
                .any(|column| Key::from(column.as_str()) == **key)
        })
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect())
}

/// `CsvUtility::csvValues()`: every value that is not a number is quoted, and does not start with
/// a character that makes a spreadsheet take it as a formula.
fn csv_line(row: &Array, delimiter: &str, quote: &str) -> Result<Vec<u8>, Error> {
    let character = |argument: &str, text: &str| match text.as_bytes() {
        [character] => Ok(*character),
        _ => Err(Error::exception(
            "ValueError",
            0,
            format!("fputcsv(): Argument {argument} must be a single character"),
        )),
    };
    let delimiter = character("#3 ($separator)", delimiter)?;
    let quote = character("#4 ($enclosure)", quote)?;
    if row.values().any(|value| matches!(value, Value::Array(_))) {
        return Err(Error::exception(
            "RuntimeException",
            1625562833,
            "Unexpected type array for cell value",
        ));
    }
    let cells: Vec<typo3_php::csv::Cell> = row
        .values()
        .map(|value| {
            let text = to_bytes(value);
            if typo3_php::php::is_numeric(&text).is_some() {
                return typo3_php::csv::Cell::Plain(text);
            }
            let is_control = |byte: &&u8| b"\t\n\x0b\x0c\r\x85=+*%/@-".contains(byte);
            let start = text.iter().take_while(is_control).count();
            match (value, &text[start..]) {
                (_, number) if typo3_php::php::is_numeric(number).is_some() => {
                    typo3_php::csv::Cell::Plain(number.to_vec())
                }
                (Value::String(_), []) => typo3_php::csv::Cell::Plain(Vec::new()),
                (_, text) => typo3_php::csv::Cell::Enclosed(text.to_vec()),
            }
        })
        .collect();
    Ok(typo3_php::csv::fputcsv(&cells, delimiter, quote, b'\\'))
}

fn to_bytes(value: &Value) -> Vec<u8> {
    match value {
        Value::String(text) => text.to_vec(),
        value => to_string(value).into_bytes(),
    }
}
