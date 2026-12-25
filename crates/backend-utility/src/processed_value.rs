//! `BackendUtility::getProcessedValue()` and `getProcessedValueExtra()`: human readable values
//! of fields by their TCA type, with `SchemaLabelResolver` (item labels, TSconfig `altLabels` and
//! `addItems`) and the relation labels of `RelationHandler` (comma separated lists, MM tables,
//! `foreign_field` relations).

use typo3_database::{Restriction, Restrictions};
use typo3_php::{Array, Key, Value};

use crate::php::{
    fixed_lgd_cs, get, get_int, get_string, strip_tags, to_int, to_string, trim_explode,
};
use crate::record::{get_record_path, resolve_record_title};
use crate::{Context, Error, database_error};

const NOT_AVAILABLE: &str =
    "LLL:EXT:core/Resources/Private/Language/locallang_common.xlf:notAvailableAbbreviation";

/// The arguments of `getProcessedValue()`.
pub struct Request<'r> {
    pub table: &'r str,
    pub column: &'r str,
    pub value: Value,
    /// `$fixed_lgd_chars`.
    pub fixed_lgd_chars: i64,
    /// `$defaultPassthrough`.
    pub default_passthrough: bool,
    /// `$noRecordLookup`.
    pub no_record_lookup: bool,
    pub uid: Value,
    pub pid: i64,
    /// `$fullRow`.
    pub full_row: Option<&'r Array>,
    /// `$theColConf`; the TCA configuration of the column when `None`.
    pub column_configuration: Option<&'r Array>,
}

impl Default for Request<'_> {
    fn default() -> Self {
        Self {
            table: "",
            column: "",
            value: Value::Null,
            fixed_lgd_chars: 0,
            default_passthrough: false,
            no_record_lookup: false,
            uid: Value::Int(0),
            pid: 0,
            full_row: None,
            column_configuration: None,
        }
    }
}

/// `BackendUtility::getProcessedValue()`: `None` for columns without TCA (PHP null).
pub fn get_processed_value(
    ctx: &Context<'_>,
    request: &Request<'_>,
) -> Result<Option<Value>, Error> {
    resolve_processed_value(ctx, request, &mut Vec::new())
}

/// `BackendUtility::getProcessedValueExtra()`.
#[allow(clippy::too_many_arguments)]
pub fn get_processed_value_extra(
    ctx: &Context<'_>,
    table: &str,
    column: &str,
    value: &Value,
    fixed_lgd_chars: i64,
    uid: &Value,
    pid: i64,
    full_row: &Array,
) -> Result<Value, Error> {
    let processed = get_processed_value(
        ctx,
        &Request {
            table,
            column,
            value: value.clone(),
            fixed_lgd_chars,
            default_passthrough: true,
            uid: uid.clone(),
            pid,
            full_row: Some(full_row),
            ..Default::default()
        },
    )?;
    if let Some(processed) = processed.filter(|value| !value.is_null()) {
        return Ok(processed);
    }
    let Some(schema) = ctx.schema(table) else {
        return Ok(Value::Null);
    };
    let tstamp = schema.ctrl_string("tstamp");
    let crdate = schema
        .ctrl("crdate")
        .map(to_string)
        .unwrap_or_else(|| "0".into());
    if column == tstamp || column == crdate {
        return Ok(Value::from(crate::date::datetime(ctx, to_int(value))));
    }
    if column == "pid" {
        return Ok(Value::from(get_record_path(ctx, to_int(value), "1=1", 20)?));
    }
    Ok(value.clone())
}

fn is_empty(value: &Value) -> bool {
    !value.to_bool()
}

pub(crate) fn resolve_processed_value(
    ctx: &Context<'_>,
    request: &Request<'_>,
    resolving: &mut Vec<String>,
) -> Result<Option<Value>, Error> {
    let (table, column, value) = (request.table, request.column, &request.value);
    if column == "uid" {
        return Ok(Some(value.clone()));
    }
    let configuration = match request.column_configuration {
        Some(configuration) if !configuration.is_empty() => configuration.clone(),
        _ => match ctx
            .schema(table)
            .and_then(|schema| schema.field(column).cloned())
        {
            Some(field) => field.configuration,
            None => return Ok(None),
        },
    };
    let mut full_row = request.full_row.cloned().unwrap_or_default();
    if full_row.is_empty() {
        full_row.insert("uid", to_int(&request.uid));
        full_row.insert("pid", request.pid);
    } else {
        if full_row.get(&Key::from("uid")).is_none_or(Value::is_null) {
            full_row.insert("uid", to_int(&request.uid));
        }
        if full_row.get(&Key::from("pid")).is_none_or(Value::is_null) {
            full_row.insert("pid", request.pid);
        }
    }
    let uid = request.uid.clone();
    let kind = get_string(&configuration, "type");
    let label: Value = match kind.as_str() {
        "radio" => {
            let item = label_for_field_value(
                ctx,
                table,
                column,
                &to_string(value),
                &full_row,
                &configuration,
            )?;
            let label = ctx.sl(&item)?;
            if label.is_empty() && !is_empty(value) {
                value.clone()
            } else {
                Value::from(label)
            }
        }
        "inline" | "file" => {
            if uid.to_bool() {
                Value::from(
                    relation_labels(
                        ctx,
                        &configuration,
                        table,
                        &uid,
                        value,
                        request.no_record_lookup,
                        resolving,
                    )?
                    .join(", "),
                )
            } else {
                Value::from(ctx.sl(NOT_AVAILABLE)?)
            }
        }
        "select" | "category" => {
            if get(&configuration, "MM").is_some_and(Value::to_bool) {
                if uid.to_bool() {
                    Value::from(
                        relation_labels(
                            ctx,
                            &configuration,
                            table,
                            &uid,
                            value,
                            request.no_record_lookup,
                            resolving,
                        )?
                        .join(", "),
                    )
                } else {
                    Value::from(ctx.sl(NOT_AVAILABLE)?)
                }
            } else {
                let mut column_ts_config = Array::new();
                if request.pid != 0 {
                    let page_ts_config = crate::tsconfig::pages_ts_config(ctx, request.pid)?;
                    if let Some(Value::Array(config)) = crate::php::path(
                        &page_ts_config,
                        &["TCEFORM.", &format!("{table}."), &format!("{column}.")],
                    ) {
                        column_ts_config = config.clone();
                        let type_specific = match column_ts_config.get(&Key::from("types.")) {
                            Some(Value::Array(types)) => types.clone(),
                            _ => Array::new(),
                        };
                        column_ts_config.remove(&Key::from("types."));
                        let record_type = ctx
                            .schema(table)
                            .and_then(|schema| schema.record_type_of(&full_row));
                        if let Some(record_type) = record_type
                            && let Some(Value::Array(specific)) = type_specific
                                .get(&Key::from_bytes(format!("{record_type}.").as_bytes()))
                        {
                            column_ts_config = typo3_php::standard::array_replace_recursive(
                                &column_ts_config,
                                specific,
                            );
                        }
                    }
                }
                let labels = labels_for_field_values(
                    ctx,
                    table,
                    column,
                    &to_string(value),
                    &full_row,
                    &column_ts_config,
                    &configuration,
                )?;
                let mut translated = Vec::new();
                for label in labels {
                    translated.push(ctx.sl(&label)?);
                }
                let mut label = Value::from(translated.join(", "));
                let foreign_table = get_string(&configuration, "foreign_table");
                if !foreign_table.is_empty()
                    && !label.to_bool()
                    && ctx.schema(&foreign_table).is_some()
                {
                    if request.no_record_lookup {
                        label = value.clone();
                    } else {
                        let mut values = Vec::new();
                        if uid.to_bool() {
                            values = relation_labels(
                                ctx,
                                &configuration,
                                table,
                                &uid,
                                value,
                                false,
                                resolving,
                            )?;
                        }
                        label = Value::from(values.join(", "));
                    }
                }
                if is_empty(&label) && !is_empty(value) {
                    value.clone()
                } else {
                    label
                }
            }
        }
        "group" => {
            let values = relation_labels(
                ctx,
                &configuration,
                table,
                &uid,
                value,
                request.no_record_lookup,
                resolving,
            )?;
            if values.is_empty() {
                Value::from(ctx.sl(NOT_AVAILABLE)?)
            } else {
                Value::from(values.join(", "))
            }
        }
        "folder" => Value::from(trim_explode(",", &to_string(value), true).join(", ")),
        "check" => {
            let yes = "LLL:EXT:core/Resources/Private/Language/locallang_common.xlf:yes";
            let no = "LLL:EXT:core/Resources/Private/Language/locallang_common.xlf:no";
            match get(&configuration, "items") {
                Some(Value::Array(items)) if items.len() == 1 => {
                    let invert = items
                        .values()
                        .next()
                        .and_then(|item| match item {
                            Value::Array(item) => get(item, "invertStateDisplay").cloned(),
                            _ => None,
                        })
                        .is_some_and(|invert| invert.to_bool());
                    let state = value.to_bool() != invert;
                    Value::from(ctx.sl(if state { yes } else { no })?)
                }
                Some(Value::Array(items)) => {
                    let mut labels = Vec::new();
                    for (key, item) in items.iter() {
                        let index = match key {
                            Key::Int(i) => *i,
                            Key::String(_) => 0,
                        };
                        if index < 63 && to_int(value) & (1 << index) != 0 {
                            let label = match item {
                                Value::Array(item) => get_string(item, "label"),
                                _ => String::new(),
                            };
                            labels.push(ctx.sl(&label)?);
                        }
                    }
                    Value::from(labels.join(", "))
                }
                _ => Value::from(ctx.sl(if value.to_bool() { yes } else { no })?),
            }
        }
        "input" | "number" => {
            if value.is_null() {
                Value::from("")
            } else {
                value.clone()
            }
        }
        "datetime" => datetime_value(ctx, value, &configuration)?,
        "password" => {
            if value.to_bool() {
                Value::from("********")
            } else {
                Value::from("")
            }
        }
        "flex" => match value {
            Value::String(_) => Value::from(strip_tags(&to_string(value))),
            _ => Value::from(""),
        },
        "language" => {
            let mut label = value.clone();
            if uid.to_bool() {
                let page_id = if table == "pages" {
                    to_int(&uid)
                } else {
                    crate::record::get_record_wsol(ctx, table, to_int(&uid), "pid")?
                        .map(|record| get_int(&record, "pid"))
                        .unwrap_or(0)
                };
                let title = match &ctx.hooks.system_language_title {
                    Some(hook) => hook(page_id, to_int(value))?,
                    None => return Err(Error::unsupported("language titles without sites")),
                };
                if let Some(title) = title.filter(|title| !title.is_empty()) {
                    label = Value::from(title);
                }
            }
            label
        }
        "country" => {
            let find = ctx
                .hooks
                .country_label
                .ok_or_else(|| Error::unsupported("country fields"))?;
            match find(&to_string(value)) {
                Some(label) => Value::from(ctx.sl(&label)?),
                None => Value::from(""),
            }
        }
        "json" => {
            let text = match value {
                Value::String(s) if s.starts_with(b"{") || s.starts_with(b"[") => value.clone(),
                other => Value::from(
                    String::from_utf8_lossy(
                        &typo3_php::format::json_encode(other, 0).unwrap_or_default(),
                    )
                    .into_owned(),
                ),
            };
            default_value(ctx, request, &configuration, &text)?
        }
        _ => default_value(ctx, request, &configuration, value)?,
    };
    if request.fixed_lgd_chars != 0 && label.to_bool() {
        return Ok(Some(Value::from(fixed_lgd_cs(
            &to_string(&label),
            request.fixed_lgd_chars,
        ))));
    }
    Ok(Some(label))
}

fn default_value(
    ctx: &Context<'_>,
    request: &Request<'_>,
    configuration: &Array,
    value: &Value,
) -> Result<Value, Error> {
    if request.default_passthrough {
        Ok(value.clone())
    } else if configuration.get(&Key::from("MM")).is_some() {
        Ok(Value::from(ctx.sl(NOT_AVAILABLE)?))
    } else if value.to_bool() {
        Ok(Value::from(fixed_lgd_cs(
            &strip_tags(&to_string(value)),
            200,
        )))
    } else {
        Ok(Value::from(""))
    }
}

/// The `datetime` case of `getProcessedValue()` for timestamps (`DateTimeFactory`).
fn datetime_value(ctx: &Context<'_>, value: &Value, configuration: &Array) -> Result<Value, Error> {
    let db_type = get_string(configuration, "dbType");
    if matches!(db_type.as_str(), "date" | "datetime" | "time") {
        return Err(Error::unsupported("native date and time fields"));
    }
    let format = match get_string(configuration, "format").as_str() {
        format @ ("datetime" | "date" | "time" | "timesec" | "datetimesec") => format.to_string(),
        _ => "datetime".to_string(),
    };
    let text = to_string(value);
    if value.is_null() || text.is_empty() {
        return Ok(Value::from(""));
    }
    let nullable = get(configuration, "nullable").is_some_and(Value::to_bool);
    if !crate::php::can_be_interpreted_as_integer(value) {
        return Err(Error::unsupported("date strings in datetime fields"));
    }
    let timestamp = to_int(value);
    if !nullable && timestamp == 0 {
        return Ok(Value::from(""));
    }
    let timezone = ctx.timezone;
    Ok(Value::from(match format.as_str() {
        "date" => {
            let midnight = {
                let parts: Vec<i64> = crate::date::php_date("Y n j", timestamp, timezone)
                    .split(' ')
                    .map(|part| part.parse().unwrap_or(0))
                    .collect();
                let offset = crate::date::php_date("Z", timestamp, timezone)
                    .parse::<i64>()
                    .unwrap_or(0);
                days_from_civil(parts[0], parts[1], parts[2]) * 86400 - offset
            };
            let mut suffix = String::new();
            if !get(configuration, "disableAgeDisplay").is_some_and(Value::to_bool) {
                let interval = crate::date::diff(ctx.auth.exec_time, midnight, timezone);
                suffix = format!(
                    " ({})",
                    crate::date::format_date_interval(
                        interval,
                        &ctx.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.minutesHoursDaysYears")?
                    )
                );
            }
            format!("{}{suffix}", crate::date::date(ctx, midnight))
        }
        "time" => crate::date::php_date("H:i", timestamp, typo3_php::datetime::TimeZone::Utc),
        "timesec" => crate::date::php_date("H:i:s", timestamp, typo3_php::datetime::TimeZone::Utc),
        "datetimesec" => crate::date::datetimesec(ctx, timestamp),
        _ => crate::date::datetime(ctx, timestamp),
    }))
}

/// Days since 1970-01-01 of a civil date.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month_index = (month + 9) % 12;
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146097 + day_of_era - 719468
}

/// `SchemaLabelResolver::resolveFromTsConfig()`.
fn label_from_ts_config(value: &str, column_ts_config: &Array) -> Option<String> {
    if value.is_empty()
        && let Some(label) = column_ts_config.get(&Key::from("altLabels"))
    {
        return Some(to_string(label));
    }
    for name in ["addItems.", "altLabels."] {
        if let Some(Value::Array(labels)) = column_ts_config.get(&Key::from(name))
            && let Some(label) = labels.get(&Key::from_bytes(value.as_bytes()))
        {
            return Some(to_string(label));
        }
    }
    None
}

/// `SchemaLabelResolver::resolveItems()`: the `items` of the field, processed by its
/// `itemsProcFunc` through [`crate::Hooks::items_processor`].
pub fn field_items(
    ctx: &Context<'_>,
    table: &str,
    column: &str,
    row: &Array,
    configuration: &Array,
) -> Result<Vec<Array>, Error> {
    let items = match configuration.get(&Key::from("items")) {
        Some(Value::Array(items)) => items.clone(),
        Some(_) => return Ok(Vec::new()),
        None => Array::new(),
    };
    let processed = if !get_string(configuration, "itemsProcFunc").is_empty()
        || get(configuration, "itemsProcessors").is_some_and(Value::to_bool)
    {
        match &ctx.hooks.items_processor {
            Some(processor) => match processor(table, column, row, &items)? {
                Some(items) => items,
                None => {
                    return Err(Error::unsupported(format!(
                        "the itemsProcFunc of {table}.{column}"
                    )));
                }
            },
            None => {
                return Err(Error::unsupported(format!(
                    "the itemsProcFunc of {table}.{column}"
                )));
            }
        }
    } else {
        items
    };
    Ok(processed
        .values()
        .filter_map(|item| match item {
            Value::Array(item) => Some(item.clone()),
            _ => None,
        })
        .collect())
}

fn field_configuration(
    ctx: &Context<'_>,
    table: &str,
    column: &str,
    configuration: &Array,
) -> Array {
    if !configuration.is_empty() {
        return configuration.clone();
    }
    ctx.schema(table)
        .and_then(|schema| {
            schema
                .field(column)
                .map(|field| field.configuration.clone())
        })
        .unwrap_or_default()
}

/// `SchemaLabelResolver::getLabelForFieldValue()`: the (untranslated) label of a value.
pub fn label_for_field_value(
    ctx: &Context<'_>,
    table: &str,
    column: &str,
    value: &str,
    row: &Array,
    column_ts_config: &Array,
) -> Result<String, Error> {
    label_for_field_value_with_configuration(
        ctx,
        table,
        column,
        value,
        row,
        column_ts_config,
        &Array::new(),
    )
}

/// `SchemaLabelResolver::getLabelForFieldValue()` with a field configuration.
pub fn label_for_field_value_with_configuration(
    ctx: &Context<'_>,
    table: &str,
    column: &str,
    value: &str,
    row: &Array,
    column_ts_config: &Array,
    configuration: &Array,
) -> Result<String, Error> {
    if !column_ts_config.is_empty()
        && let Some(label) = label_from_ts_config(value, column_ts_config)
    {
        return Ok(label);
    }
    let configuration = field_configuration(ctx, table, column, configuration);
    if configuration.is_empty() {
        return Ok(String::new());
    }
    for item in field_items(ctx, table, column, row, &configuration)? {
        if get(&item, "value").map(to_string).unwrap_or_default() == value {
            return Ok(get_string(&item, "label"));
        }
    }
    Ok(String::new())
}

/// `SchemaLabelResolver::getLabelsForFieldValues()`: the (untranslated) labels of a value list.
pub fn labels_for_field_values(
    ctx: &Context<'_>,
    table: &str,
    column: &str,
    value_list: &str,
    row: &Array,
    column_ts_config: &Array,
    configuration: &Array,
) -> Result<Vec<String>, Error> {
    let configuration = field_configuration(ctx, table, column, configuration);
    if value_list.is_empty() || configuration.is_empty() {
        return Ok(Vec::new());
    }
    let items = field_items(ctx, table, column, row, &configuration)?;
    let mut labels = Vec::new();
    for key in trim_explode(",", value_list, false) {
        let mut label = None;
        if !column_ts_config.is_empty() {
            label = label_from_ts_config(&key, column_ts_config);
        }
        if label.is_none() {
            label = items
                .iter()
                .find(|item| get(item, "value").map(to_string).unwrap_or_default() == key)
                .map(|item| get_string(item, "label"));
        }
        if let Some(label) = label {
            labels.push(label);
        }
    }
    Ok(labels)
}

/// One item of a `RelationHandler`.
#[derive(Debug, Clone)]
pub struct RelationItem {
    pub table: String,
    pub uid: i64,
}

/// `RelationHandler::initializeForField()` and its `itemArray`: the related records of a field.
pub fn relation_items(
    ctx: &Context<'_>,
    configuration: &Array,
    table: &str,
    uid: &Value,
    value: &Value,
) -> Result<Vec<RelationItem>, Error> {
    let kind = get_string(configuration, "type");
    let foreign_table = if kind == "file" {
        get_string(configuration, "foreign_table")
    } else {
        get(configuration, "allowed")
            .or_else(|| get(configuration, "foreign_table"))
            .map(to_string)
            .unwrap_or_default()
    };
    let tables = trim_explode(",", &foreign_table, true);
    let mm = get_string(configuration, "MM");
    let foreign_field = get_string(configuration, "foreign_field");
    if !mm.is_empty() {
        return mm_items(ctx, configuration, table, uid, &mm, &tables);
    }
    if !foreign_field.is_empty() {
        return foreign_field_items(ctx, configuration, uid, &tables, &foreign_field, table);
    }
    let mut items = Vec::new();
    let list = match value {
        Value::Array(values) => values.values().map(to_string).collect::<Vec<_>>().join(","),
        other => to_string(other),
    };
    for entry in trim_explode(",", &list, true) {
        let (item_table, item_uid) = match entry.rfind('_') {
            Some(position) if kind == "group" || tables.len() > 1 => {
                let candidate = &entry[..position];
                if tables.iter().any(|table| table == candidate)
                    || (tables == ["*"] && ctx.schema(candidate).is_some())
                {
                    (candidate.to_string(), entry[position + 1..].to_string())
                } else {
                    (tables.first().cloned().unwrap_or_default(), entry.clone())
                }
            }
            _ => (tables.first().cloned().unwrap_or_default(), entry.clone()),
        };
        let item_uid = to_int(&Value::from(item_uid.as_str()));
        if item_uid > 0
            && !item_table.is_empty()
            && !items
                .iter()
                .any(|item: &RelationItem| item.table == item_table && item.uid == item_uid)
        {
            items.push(RelationItem {
                table: item_table,
                uid: item_uid,
            });
        }
    }
    Ok(items)
}

fn mm_items(
    ctx: &Context<'_>,
    configuration: &Array,
    table: &str,
    uid: &Value,
    mm: &str,
    tables: &[String],
) -> Result<Vec<RelationItem>, Error> {
    if !crate::php::can_be_interpreted_as_integer(uid) {
        return Ok(Vec::new());
    }
    let opposite = get(configuration, "MM_opposite_field").is_some_and(Value::to_bool);
    if get(configuration, "MM_table_where").is_some_and(Value::to_bool) {
        return Err(Error::unsupported("MM_table_where"));
    }
    let (local, foreign, sorting) = if opposite {
        ("uid_foreign", "uid_local", "sorting_foreign")
    } else {
        ("uid_local", "uid_foreign", "sorting")
    };
    let connection = ctx.auth.database.connection;
    let mut sql = format!(
        "SELECT * FROM {} WHERE {} = :uid",
        connection.quote_identifier(mm),
        connection.quote_identifier(local)
    );
    let mut parameters = vec![(":uid".to_string(), typo3_database::Value::Int(to_int(uid)))];
    let _ = table;
    if let Some(Value::Array(match_fields)) = get(configuration, "MM_match_fields") {
        for (index, (field, value)) in match_fields.iter().enumerate() {
            let name = format!(":match{index}");
            let field = match field {
                Key::String(s) => String::from_utf8_lossy(s).into_owned(),
                Key::Int(i) => i.to_string(),
            };
            sql.push_str(&format!(
                " AND {} = {name}",
                connection.quote_identifier(&field)
            ));
            parameters.push((name, typo3_database::Value::Text(to_string(value))));
        }
    }
    sql.push_str(&format!(
        " ORDER BY {}",
        connection.quote_identifier(sorting)
    ));
    let rows = connection
        .fetch_all(&sql, &parameters)
        .map_err(database_error)?;
    let mut items = Vec::new();
    for row in rows {
        let item_uid = row
            .get(foreign)
            .map(typo3_database::Value::as_int)
            .unwrap_or(0);
        let item_table = if tables.len() > 1 || tables.first().is_some_and(|table| table == "*") {
            match row.get("tablenames") {
                Some(typo3_database::Value::Text(name)) => name.clone(),
                _ => String::new(),
            }
        } else {
            tables.first().cloned().unwrap_or_default()
        };
        items.push(RelationItem {
            table: item_table,
            uid: item_uid,
        });
    }
    Ok(items)
}

fn foreign_field_items(
    ctx: &Context<'_>,
    configuration: &Array,
    uid: &Value,
    tables: &[String],
    foreign_field: &str,
    table: &str,
) -> Result<Vec<RelationItem>, Error> {
    let Some(foreign_table) = tables.first() else {
        return Ok(Vec::new());
    };
    if !crate::php::can_be_interpreted_as_integer(uid) {
        return Ok(Vec::new());
    }
    let mut restrictions = Restrictions::default();
    restrictions.add(Restriction::Deleted);
    let mut query = ctx.auth.database.query_builder(restrictions);
    let parameter = query.create_named_parameter(to_int(uid));
    let condition = query.expr().eq(foreign_field, &parameter);
    query
        .select(&["uid"])
        .from(foreign_table, None)
        .and_where(condition);
    let table_field = get_string(configuration, "foreign_table_field");
    if !table_field.is_empty() {
        let parameter = query.create_named_parameter(table);
        let condition = query.expr().eq(&table_field, &parameter);
        query.and_where(condition);
    }
    if let Some(Value::Array(match_fields)) = get(configuration, "foreign_match_fields") {
        for (field, value) in match_fields.iter() {
            let field = match field {
                Key::String(s) => String::from_utf8_lossy(s).into_owned(),
                Key::Int(i) => i.to_string(),
            };
            let parameter = query.create_named_parameter(to_string(value));
            let condition = query.expr().eq(&field, &parameter);
            query.and_where(condition);
        }
    }
    let sort_by = get_string(configuration, "foreign_sortby");
    let default_sort_by = get_string(configuration, "foreign_default_sortby");
    if !sort_by.is_empty() {
        query.order_by(&sort_by, typo3_database::Order::Asc);
    } else if !default_sort_by.is_empty() {
        return Err(Error::unsupported("foreign_default_sortby"));
    }
    Ok(query
        .fetch_all()
        .map_err(database_error)?
        .into_iter()
        .map(|row| RelationItem {
            table: foreign_table.clone(),
            uid: row
                .get("uid")
                .map(typo3_database::Value::as_int)
                .unwrap_or(0),
        })
        .collect())
}

/// `BackendUtility::resolveRelationLabels()`.
fn relation_labels(
    ctx: &Context<'_>,
    configuration: &Array,
    table: &str,
    uid: &Value,
    value: &Value,
    no_record_lookup: bool,
    resolving: &mut Vec<String>,
) -> Result<Vec<String>, Error> {
    let items = relation_items(ctx, configuration, table, uid, value)?;
    if no_record_lookup {
        return Ok(items.iter().map(|item| item.uid.to_string()).collect());
    }
    let marker = format!("{table}:{}", to_string(uid));
    let added = !resolving.contains(&marker);
    if added {
        resolving.push(marker.clone());
    }
    let mut labels = Vec::new();
    for item in &items {
        let Some(record) =
            crate::record::get_record(ctx, &item.table, &Value::Int(item.uid), "*", "", true)?
        else {
            continue;
        };
        if resolving.contains(&format!("{}:{}", item.table, item.uid)) {
            labels.push(format!("[{}]", item.uid));
            continue;
        }
        let mut title = resolve_record_title(ctx, &item.table, &record, false, true, resolving)?;
        let prefix = get_string(configuration, "foreign_table_prefix");
        if !prefix.is_empty() {
            title = format!("{}{title}", ctx.sl(&prefix)?);
        }
        labels.push(title);
    }
    if added {
        resolving.retain(|existing| *existing != marker);
    }
    Ok(labels)
}
