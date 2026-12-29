//! CONTENT and RECORDS with `getRecords()`, `getQuery()` and the helpers of the `select`
//! property (`getQueryConstraints()`, `getLanguageRestriction()`, `checkPidArray()`,
//! `getQueryMarkers()`, `getSlidePids()`), plus the `QueryHelper` functions they use.

use typo3_core::php::{trim, trim_explode};
use typo3_database::Connection;
use typo3_page::{Field, Record};
use typo3_typoscript::{ArrayValue, TypoScriptArray};

use crate::bridge::record_to_array;
use crate::event::{ModifyRecordsAfterFetchingContentEvent, listener_error};
use crate::menu::categories::category_records;
use crate::php::{self, preg::Regex};
use crate::renderer::{ContentObjectRenderer, conf_array, conf_string, conf_truthy, conf_value};
use crate::services::{Services, database_error, page_error};
use crate::{Array, Error, Value, utility};

fn int(record: &Record, field: &str) -> i64 {
    record.get(field).map_or(0, Field::as_int)
}

/// `GeneralUtility::intExplode(',', $list)`.
fn int_explode(list: &str) -> Vec<i64> {
    list.split(',').map(php::string_to_int).collect()
}

/// `array_unique()` keeping the first occurrence.
fn unique(values: Vec<i64>) -> Vec<i64> {
    let mut result = Vec::new();
    for value in values {
        if !result.contains(&value) {
            result.push(value);
        }
    }
    result
}

/// `QueryHelper::quoteDatabaseIdentifiers()`: `{#name}` as quoted identifier.
pub fn quote_database_identifiers(connection: &Connection, sql: &str) -> String {
    if !sql.contains("{#") {
        return sql.to_string();
    }
    let mut out = String::new();
    let mut rest = sql;
    while let Some(start) = rest.find("{#") {
        let after = &rest[start + 2..];
        match after.find('}') {
            Some(end) if end > 0 => {
                out.push_str(&rest[..start]);
                out.push_str(&connection.quote_identifier(&after[..end]));
                rest = &after[end + 1..];
            }
            _ => {
                out.push_str(&rest[..start + 2]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// `QueryHelper::stripLogicalOperatorPrefix()`.
pub fn strip_logical_operator_prefix(constraint: &str) -> String {
    let mut rest = trim(constraint);
    loop {
        let lower = rest.get(..3).map(str::to_ascii_lowercase);
        let skip = if lower.as_deref() == Some("and") {
            3
        } else if rest.get(..2).map(str::to_ascii_lowercase).as_deref() == Some("or") {
            2
        } else {
            break;
        };
        rest = rest[skip..].trim_start_matches(|c: char| c.is_ascii_whitespace());
    }
    rest.to_string()
}

/// `QueryHelper::splitOutsideParentheses()`.
fn split_outside_parentheses(subject: &str, delimiter: char) -> Vec<String> {
    if !subject.contains(['(', '"', '\'']) {
        return trim_explode(&delimiter.to_string(), subject, false)
            .into_iter()
            .map(str::to_string)
            .collect();
    }
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut depth = 0i64;
    let mut quote: Option<char> = None;
    for c in subject.chars() {
        if let Some(q) = quote {
            current.push(c);
            if c == q {
                quote = None;
            }
            continue;
        }
        if c == '"' || c == '\'' {
            quote = Some(c);
            current.push(c);
            continue;
        }
        if c == '(' {
            depth += 1;
        } else if c == ')' {
            depth -= 1;
        }
        if c == delimiter && depth == 0 {
            parts.push(std::mem::take(&mut current));
            continue;
        }
        current.push(c);
    }
    parts.push(current);
    parts
}

/// Removes leading keywords like "ORDER BY" (`preg_replace('/^(?:ORDER[[:space:]]*BY[[:space:]]*)+/i', ...)`).
fn strip_keyword_prefix(input: &str, first: &str, second: &str) -> String {
    let mut rest = trim(input);
    while let Some(head) = rest.get(..first.len()) {
        if !head.eq_ignore_ascii_case(first) {
            break;
        }
        let after = rest[first.len()..].trim_start_matches(|c: char| c.is_ascii_whitespace());
        let Some(head) = after.get(..second.len()) else {
            break;
        };
        if !head.eq_ignore_ascii_case(second) {
            break;
        }
        rest = after[second.len()..].trim_start_matches(|c: char| c.is_ascii_whitespace());
    }
    rest.to_string()
}

/// `QueryHelper::parseOrderBy()`.
pub(crate) fn parse_order_by(input: &str) -> Vec<(Option<String>, Option<String>)> {
    if input.is_empty() {
        return Vec::new();
    }
    let input = strip_keyword_prefix(input, "ORDER", "BY");
    split_outside_parentheses(&input, ',')
        .into_iter()
        .map(|part| trim(&part).to_string())
        .filter(|part| !part.is_empty())
        .map(|expression| {
            let parts = split_outside_parentheses(&expression, ' ');
            let field = parts.first().filter(|p| !p.is_empty()).cloned();
            let order = parts.get(1).filter(|p| !p.is_empty()).cloned();
            (field, order)
        })
        .collect()
}

/// `QueryHelper::parseGroupBy()`.
pub(crate) fn parse_group_by(input: &str) -> Vec<String> {
    if input.is_empty() {
        return Vec::new();
    }
    let input = strip_keyword_prefix(input, "GROUP", "BY");
    trim_explode(",", &input, true)
        .into_iter()
        .map(str::to_string)
        .collect()
}

/// `QueryHelper::parseJoin()`: table name, alias and join condition.
pub(crate) fn parse_join(input: &str) -> (String, String, Option<String>) {
    let input = trim(input);
    let mut delimiters = " ".to_string();
    let first = input.chars().next();
    let input = match first {
        Some('`') => {
            delimiters.push('`');
            &input[1..]
        }
        Some('"') => {
            delimiters.push('"');
            &input[1..]
        }
        Some('[') => {
            delimiters.push_str("[]");
            &input[1..]
        }
        _ => input,
    };
    let mut tokenizer = Strtok::new(input);
    let table = tokenizer.next(&delimiters).unwrap_or_default();
    let alias = tokenizer.next(&delimiters).unwrap_or_default();
    let (alias, condition) = if alias.eq_ignore_ascii_case("as") {
        let alias = tokenizer.next(&delimiters).unwrap_or_default();
        tokenizer.next(" ");
        (Some(alias), tokenizer.rest())
    } else if alias.eq_ignore_ascii_case("on") {
        (None, tokenizer.rest())
    } else {
        tokenizer.next(" ");
        (Some(alias), tokenizer.rest())
    };
    let alias = alias.map(|alias| match alias.chars().next() {
        Some('`' | '"' | '[') => php::substr(&alias, 1, None)
            .get(..alias.len().saturating_sub(2))
            .unwrap_or("")
            .to_string(),
        _ => alias,
    });
    let alias = match alias {
        Some(alias) if !alias.is_empty() && alias != "0" => alias,
        _ => table.clone(),
    };
    (table, alias, condition)
}

/// PHP's `strtok()`.
struct Strtok<'a> {
    rest: &'a str,
}

impl<'a> Strtok<'a> {
    fn new(s: &'a str) -> Self {
        Self { rest: s }
    }

    fn next(&mut self, delimiters: &str) -> Option<String> {
        let trimmed = self.rest.trim_start_matches(|c| delimiters.contains(c));
        if trimmed.is_empty() {
            self.rest = "";
            return None;
        }
        match trimmed.find(|c| delimiters.contains(c)) {
            Some(end) => {
                let token = trimmed[..end].to_string();
                let delimiter_len = trimmed[end..].chars().next().map_or(1, char::len_utf8);
                self.rest = &trimmed[end + delimiter_len..];
                Some(token)
            }
            None => {
                self.rest = "";
                Some(trimmed.to_string())
            }
        }
    }

    /// `strtok('')`: the remainder, `None` (false) when nothing is left.
    fn rest(&mut self) -> Option<String> {
        let rest = std::mem::take(&mut self.rest);
        (!rest.is_empty()).then(|| rest.to_string())
    }
}

/// The parts of the query `getQueryConstraints()` returns.
#[derive(Default)]
struct QueryParts {
    where_: Option<String>,
    group_by: Option<Vec<String>>,
    order_by: Option<Vec<(Option<String>, Option<String>)>>,
    uid_in_list_order_by: Option<String>,
}

/// The `select` properties `getQuery()` resolves with stdWrap.
const SELECT_PROPERTIES: [&str; 13] = [
    "pidInList",
    "uidInList",
    "languageField",
    "selectFields",
    "max",
    "begin",
    "groupBy",
    "orderBy",
    "join",
    "leftjoin",
    "rightjoin",
    "recursive",
    "where",
];

impl ContentObjectRenderer<'_> {
    /// `ContentContentObject::render()`.
    pub(crate) fn render_content(&mut self, conf: &TypoScriptArray) -> Result<String, Error> {
        if let Some(condition) = conf_array(conf, "if.").filter(|c| !c.is_empty())
            && !self.check_if(condition)?
        {
            return Ok(String::new());
        }
        let mut conf = conf.clone();
        let mut value = String::new();
        let table = trim(
            &self
                .std_wrap_value("table", &conf, Value::from(""))?
                .to_php_string(),
        )
        .to_string();
        conf.insert("table".into(), ArrayValue::Value(table.clone()));
        let select = match conf.get("select.") {
            Some(ArrayValue::Array(select)) if !select.is_empty() => select.clone(),
            _ => TypoScriptArray::new(),
        };
        conf.insert("select.".into(), ArrayValue::Array(select));
        let (render_name, render_key) = if conf_truthy(&conf, "renderObj") {
            (conf_string(&conf, "renderObj"), "renderObj")
        } else {
            (format!("<{table}"), "")
        };
        let _ = render_key;
        let render_conf = conf_array(&conf, "renderObj.").cloned().unwrap_or_default();
        let mut slide = self
            .std_wrap_value("slide", &conf, Value::from(""))?
            .to_int();
        let slide_conf = conf_array(&conf, "slide.").cloned().unwrap_or_default();
        let mut collect = self
            .std_wrap_value("collect", &slide_conf, Value::from(""))?
            .to_int();
        let mut collect_reverse = self
            .std_wrap_value("collectReverse", &slide_conf, Value::from(""))?
            .truthy();
        let mut collect_fuzzy = self
            .std_wrap_value("collectFuzzy", &slide_conf, Value::from(""))?
            .truthy();
        if collect == 0 {
            collect_fuzzy = true;
        }
        let mut temporary = String::new();
        loop {
            let mut rendered = String::new();
            let select = conf_array(&conf, "select.").cloned().unwrap_or_default();
            let mut records = self.get_records(&table, &select)?;
            let events = self.services()?.context.events.clone();
            let event = events.dispatch(|| ModifyRecordsAfterFetchingContentEvent {
                records: records.clone(),
                final_content: value.clone(),
                slide,
                slide_collect: collect,
                slide_collect_reverse: collect_reverse,
                slide_collect_fuzzy: collect_fuzzy,
                configuration: conf.clone(),
            });
            if let Some(event) = event.map_err(listener_error)? {
                records = event.records;
                value = event.final_content;
                slide = event.slide;
                collect = event.slide_collect;
                collect_reverse = event.slide_collect_reverse;
                collect_fuzzy = event.slide_collect_fuzzy;
                conf = event.configuration;
            }
            if !records.is_empty() {
                let parent = (self.data.clone(), self.current_record.clone());
                self.current_record_number = 0;
                for row in records {
                    self.current_record_number += 1;
                    let number = self.current_record_number;
                    self.last_changed(row.get("tstamp").unwrap_or(&Value::Int(0)));
                    let mut child = ContentObjectRenderer::new(&mut *self.request);
                    child.set_parent(parent.0.clone(), &parent.1);
                    child.parent_record_number = number;
                    child.start(row, &table);
                    temporary = child.cobj_get_single_internal(&render_name, Some(&render_conf))?;
                    rendered.push_str(&temporary);
                }
            }
            if collect_reverse {
                value = format!("{rendered}{value}");
            } else {
                value.push_str(&rendered);
            }
            if collect > 0 {
                collect -= 1;
            }
            let mut again = false;
            if slide != 0 {
                if slide > 0 {
                    slide -= 1;
                }
                let mut select = conf_array(&conf, "select.").cloned().unwrap_or_default();
                let pids = self.get_slide_pids(
                    &conf_string(&select, "pidInList"),
                    conf_array(&select, "pidInList.")
                        .cloned()
                        .unwrap_or_default(),
                )?;
                select.shift_remove("pidInList.");
                select.insert("pidInList".into(), ArrayValue::Value(pids.clone()));
                conf.insert("select.".into(), ArrayValue::Array(select));
                again = !pids.is_empty();
            }
            if !(again && slide != 0 && ((temporary.is_empty() && collect_fuzzy) || collect != 0)) {
                break;
            }
        }
        let wrap = self.std_wrap_value("wrap", &conf, Value::from(""))?;
        let mut content = Value::String(value);
        if wrap.truthy() {
            content = self.wrap(content, &wrap, "|")?;
        }
        if let Some(properties) = conf.get("stdWrap.") {
            let properties = match properties {
                ArrayValue::Array(properties) => Some(properties),
                ArrayValue::Value(_) => None,
            };
            return Ok(self
                .std_wrap_internal(content.to_php_string(), properties)?
                .unwrap_or_default());
        }
        Ok(content.to_php_string())
    }

    /// `RecordsContentObject::render()`.
    pub(crate) fn render_records(&mut self, conf: &TypoScriptArray) -> Result<String, Error> {
        let mut value = String::new();
        let tables = self
            .std_wrap_value("tables", conf, Value::from(""))?
            .to_php_string();
        if !tables.is_empty() {
            let mut table_list: Vec<String> = Vec::new();
            for table in trim_explode(",", &tables, true) {
                if !table_list.iter().any(|t| t == table) {
                    table_list.push(table.to_string());
                }
            }
            if let Some(configured) = conf_array(conf, "conf.") {
                for key in configured.keys() {
                    if !key.ends_with('.') && !table_list.contains(key) {
                        table_list.push(key.clone());
                    }
                }
            }
            let source = self
                .std_wrap_value("source", conf, Value::from(""))?
                .to_php_string();
            let categories = self
                .std_wrap_value("categories", conf, Value::from(""))?
                .to_php_string();
            let services = self.services()?;
            let (items, data) = if !source.is_empty() {
                collect_records_from_source(&services, &source, &table_list)?
            } else if !categories.is_empty() {
                let options = conf_array(conf, "categories.").cloned();
                let field = self
                    .std_wrap_value("relation", &options.unwrap_or_default(), Value::from(""))?
                    .to_php_string();
                collect_records_from_categories(&services, &categories, &table_list, &field)?
            } else {
                (Vec::new(), indexmap::IndexMap::new())
            };
            if !items.is_empty() {
                let parent = (self.data.clone(), self.current_record.clone());
                self.current_record_number = 0;
                let pages = services.page_repository();
                for (table, id) in items {
                    let Some(row) = data.get(&table).and_then(|rows| rows.get(&id)) else {
                        continue;
                    };
                    let mut row = Some(row.clone());
                    // Those of categories have their overlay
                    if !source.is_empty() {
                        pages
                            .version_ol(&table, &mut row, false, false)
                            .map_err(page_error)?;
                    }
                    let row = match row {
                        row if source.is_empty() => row,
                        Some(row) => pages
                            .get_language_overlay(&table, row, None)
                            .map_err(page_error)?,
                        None => None,
                    };
                    let Some(row) = row else {
                        continue;
                    };
                    if !self.is_records_page_accessible(&services, &table, &row, conf)? {
                        continue;
                    }
                    let configured = conf_array(conf, "conf.");
                    let configured_name = configured
                        .map(|c| conf_value(c, &table))
                        .filter(Value::truthy);
                    let name = configured_name
                        .map_or_else(|| format!("<{table}"), |name| name.to_php_string());
                    let render_conf = configured
                        .and_then(|c| conf_array(c, &format!("{table}.")))
                        .filter(|c| !c.is_empty())
                        .cloned()
                        .unwrap_or_default();
                    self.current_record_number += 1;
                    let number = self.current_record_number;
                    let row = record_to_array(&row);
                    self.last_changed(row.get("tstamp").unwrap_or(&Value::Int(0)));
                    let mut child = ContentObjectRenderer::new(&mut *self.request);
                    child.set_parent(parent.0.clone(), &parent.1);
                    child.parent_record_number = number;
                    child.start(row, &table);
                    value.push_str(&child.cobj_get_single_internal(&name, Some(&render_conf))?);
                }
            }
        }
        let wrap = self.std_wrap_value("wrap", conf, Value::from(""))?;
        let mut content = Value::String(value);
        if wrap.truthy() {
            content = self.wrap(content, &wrap, "|")?;
        }
        if let Some(properties) = conf.get("stdWrap.") {
            let properties = match properties {
                ArrayValue::Array(properties) => Some(properties),
                ArrayValue::Value(_) => None,
            };
            return Ok(self
                .std_wrap_internal(content.to_php_string(), properties)?
                .unwrap_or_default());
        }
        Ok(content.to_php_string())
    }

    /// `RecordsContentObject::isRecordsPageAccessible()`.
    fn is_records_page_accessible(
        &mut self,
        services: &Services,
        table: &str,
        row: &Record,
        conf: &TypoScriptArray,
    ) -> Result<bool, Error> {
        let page_id = if table == "pages" {
            int(row, "uid")
        } else {
            int(row, "pid")
        };
        if page_id == self.request.page.id {
            return Ok(true);
        }
        if self
            .std_wrap_value("dontCheckPid", conf, Value::from(""))?
            .truthy()
        {
            return Ok(true);
        }
        Ok(!services
            .page_repository()
            .filter_accessible_page_ids(&[page_id], None)
            .map_err(page_error)?
            .is_empty())
    }

    /// `getSlidePids()`.
    pub(crate) fn get_slide_pids(
        &mut self,
        pid_list: &str,
        pid_conf: TypoScriptArray,
    ) -> Result<String, Error> {
        let mut pid_list = if pid_conf.is_empty() {
            trim(pid_list).to_string()
        } else {
            trim(
                &self
                    .std_wrap_internal(pid_list.to_string(), Some(&pid_conf))?
                    .unwrap_or_default(),
            )
            .to_string()
        };
        if pid_list.is_empty() {
            pid_list = "this".to_string();
        }
        let services = self.services()?;
        let content_pid = self.request.page.content_from_pid;
        let list = int_explode(&pid_list.replace("this", &content_pid.to_string()));
        let list = self.check_pid_array(&services, list)?;
        let pages = services.page_repository();
        let mut result = Vec::new();
        for uid in list {
            let page = pages.get_page(uid, false).map_err(page_error)?;
            if !page.get("is_siteroot").is_some_and(Field::is_truthy) {
                result.push(
                    page.get("pid")
                        .map(|pid| Value::from(pid.as_string()).to_php_string())
                        .unwrap_or_default(),
                );
            }
        }
        Ok(result.join(","))
    }

    /// `checkPidArray()`.
    pub(crate) fn check_pid_array(
        &self,
        services: &Services,
        page_ids: Vec<i64>,
    ) -> Result<Vec<i64>, Error> {
        if page_ids.is_empty() {
            return Ok(Vec::new());
        }
        if page_ids == [self.request.page.id] {
            return Ok(page_ids);
        }
        services
            .page_repository()
            .filter_accessible_page_ids(&page_ids, None)
            .map_err(page_error)
    }

    /// `numRows()`: the number of records the `select` of the configuration finds.
    pub fn num_rows(&mut self, conf: &TypoScriptArray) -> Result<i64, Error> {
        let services = self.services()?;
        let mut select = conf_array(conf, "select.").cloned().unwrap_or_default();
        select.insert("selectFields".into(), ArrayValue::Value("count(*)".into()));
        let table = conf_string(conf, "table");
        let rows = self.exec_get_query(&services, &table, &select)?;
        Ok(rows
            .first()
            .and_then(|row| row.values().next())
            .map_or(0, Field::as_int))
    }

    /// `getRecords()`: the rows of the query with workspace and language overlay.
    pub fn get_records(
        &mut self,
        table: &str,
        conf: &TypoScriptArray,
    ) -> Result<Vec<Array>, Error> {
        let services = self.services()?;
        let rows = self.exec_get_query(&services, table, conf)?;
        let pages = services.page_repository();
        let mut records = Vec::new();
        for row in rows {
            let mut row = Some(row);
            pages
                .version_ol(table, &mut row, true, false)
                .map_err(page_error)?;
            let Some(row) = row else {
                continue;
            };
            if let Some(row) = pages
                .get_language_overlay(table, row, None)
                .map_err(page_error)?
            {
                records.push(record_to_array(&row));
            }
        }
        self.tag_records(table, &records);
        Ok(records)
    }

    /// `exec_getQuery()`.
    pub(crate) fn exec_get_query(
        &mut self,
        services: &Services,
        table: &str,
        conf: &TypoScriptArray,
    ) -> Result<Vec<Record>, Error> {
        let sql = self.get_query(services, table, conf)?;
        if sql.is_empty() {
            return Ok(Vec::new());
        }
        Ok(services
            .connection
            .fetch_all(&sql, &[])
            .map_err(database_error)?
            .into_iter()
            .map(typo3_page::from_row)
            .collect())
    }

    /// `getQuery()`: the SELECT statement of a `select` configuration.
    pub(crate) fn get_query(
        &mut self,
        services: &Services,
        table: &str,
        conf: &TypoScriptArray,
    ) -> Result<String, Error> {
        let connection = &services.connection;
        let mut conf = conf.clone();
        for property in SELECT_PROPERTIES {
            let key = format!("{property}.");
            let value = match conf.get(&key) {
                Some(_) => {
                    let value = conf_value(&conf, property);
                    let value = if value.is_null() {
                        String::new()
                    } else {
                        value.to_php_string()
                    };
                    let properties = conf_array(&conf, &key).cloned();
                    self.std_wrap_internal(value, properties.as_ref())?
                        .unwrap_or_default()
                }
                None => conf_string(&conf, property),
            };
            let value = trim(&value).to_string();
            if value.is_empty() {
                conf.shift_remove(property);
            } else if matches!(
                property,
                "languageField" | "selectFields" | "join" | "leftjoin" | "rightjoin" | "where"
            ) {
                conf.insert(
                    property.into(),
                    ArrayValue::Value(quote_database_identifiers(connection, &value)),
                );
            } else {
                conf.insert(property.into(), ArrayValue::Value(value));
            }
            conf.shift_remove(&key);
        }
        let markers = self.get_query_markers(connection, &conf)?;
        for (marker, marker_value) in &markers {
            for property in [
                "uidInList",
                "selectFields",
                "where",
                "max",
                "begin",
                "groupBy",
                "orderBy",
                "join",
                "leftjoin",
                "rightjoin",
            ] {
                if conf_truthy(&conf, property) {
                    let replaced = conf_string(&conf, property)
                        .replace(&format!("###{marker}###"), marker_value);
                    conf.insert(property.into(), ArrayValue::Value(replaced));
                }
            }
        }
        if conf.contains_key("recursive") {
            let recursive = php::string_to_int(&conf_string(&conf, "recursive"));
            conf.insert("recursive".into(), ArrayValue::Value(recursive.to_string()));
            if recursive > 0 {
                let content_pid = self.request.page.content_from_pid;
                let pids: Vec<i64> = trim_explode(",", &conf_string(&conf, "pidInList"), true)
                    .into_iter()
                    .map(|pid| {
                        if pid == "this" {
                            content_pid
                        } else {
                            php::string_to_int(pid)
                        }
                    })
                    .collect();
                let expanded = services
                    .page_repository()
                    .get_page_ids_recursive(&pids, recursive)
                    .map_err(page_error)?;
                let list: Vec<String> = expanded.values().map(i64::to_string).collect();
                conf.insert("pidInList".into(), ArrayValue::Value(list.join(",")));
            }
        }
        if conf_string(&conf, "pidInList").is_empty() {
            conf.insert("pidInList".into(), ArrayValue::Value("this".into()));
        }
        let parts = self.get_query_constraints(services, table, &conf)?;

        let quote = |identifier: &str| connection.quote_identifier(identifier);
        let mut select = "*".to_string();
        let mut order_by: Vec<String> = Vec::new();
        if let Some(orderings) = &parts.order_by {
            for (field, order) in orderings {
                let field = quote(field.as_deref().unwrap_or(""));
                order_by.push(match order {
                    Some(order) => format!("{field} {order}"),
                    None => field,
                });
            }
        } else if let Some(case) = &parts.uid_in_list_order_by
            && parts.group_by.is_none()
            && !aggregate_regex().is_match(&conf_string_or(&conf, "selectFields", "*"))
        {
            order_by.push(case.clone());
        }
        if conf_truthy(&conf, "selectFields") {
            select = sanitize_select_part(services, &conf_string(&conf, "selectFields"), table);
        }
        let mut joins = String::new();
        for (property, kind) in [
            ("join", "INNER"),
            ("leftjoin", "LEFT"),
            ("rightjoin", "RIGHT"),
        ] {
            if conf_truthy(&conf, property) {
                let (join_table, alias, condition) = parse_join(&conf_string(&conf, property));
                joins = format!(
                    " {kind} JOIN {} {} ON {}",
                    quote(&join_table),
                    quote(&alias),
                    condition.unwrap_or_default()
                );
                break;
            }
        }
        let mut sql = format!("SELECT {select} FROM {}{joins}", quote(table));
        if let Some(condition) = parts.where_.as_ref().filter(|c| !c.is_empty()) {
            sql.push_str(&format!(" WHERE {condition}"));
        }
        if let Some(group_by) = &parts.group_by {
            let fields: Vec<String> = group_by.iter().map(|field| quote(field)).collect();
            sql.push_str(&format!(" GROUP BY {}", fields.join(", ")));
        }
        if !order_by.is_empty() {
            sql.push_str(&format!(" ORDER BY {}", order_by.join(", ")));
        }
        let (mut max, mut begin) = (conf_value(&conf, "max"), conf_value(&conf, "begin"));
        if max.truthy() || begin.truthy() {
            let total_requested =
                php::strtolower(&format!("{}{}", begin.to_php_string(), max.to_php_string()))
                    .contains("total");
            if total_requested {
                let count_sql = format!("SELECT COUNT(*) FROM ({sql})");
                let count = match connection.fetch_all(&count_sql, &[]) {
                    Ok(rows) => rows
                        .first()
                        .and_then(|row| row.values().next())
                        .map_or(0, typo3_database::Value::as_int),
                    Err(_) => return Ok(String::new()),
                };
                if !max.is_null() {
                    max = Value::String(php::str_ireplace(
                        "total",
                        &count.to_string(),
                        &max.to_php_string(),
                    ));
                }
                if !begin.is_null() {
                    begin = Value::String(php::str_ireplace(
                        "total",
                        &count.to_string(),
                        &begin.to_php_string(),
                    ));
                }
            }
            let mut first_result = 0;
            if !begin.is_null() && php::compare_strings(&begin.to_php_string(), "0").is_gt() {
                first_result = self.calc(&begin.to_php_string())?.clamp(0, 2_000_000_000);
            }
            if !max.is_null() {
                let max = self.calc(&max.to_php_string())?.clamp(0, 2_000_000_000);
                let limit = if max == 0 { 100000 } else { max };
                sql.push_str(&format!(" LIMIT {limit} OFFSET {first_result}"));
            } else if first_result > 0 {
                sql.push_str(&format!(" LIMIT -1 OFFSET {first_result}"));
            }
        }
        for (marker, marker_value) in &markers {
            sql = sql.replace(&format!("###{marker}###"), marker_value);
        }
        Ok(sql)
    }

    /// `getQueryConstraints()`.
    fn get_query_constraints(
        &mut self,
        services: &Services,
        table: &str,
        conf: &TypoScriptArray,
    ) -> Result<QueryParts, Error> {
        let connection = &services.connection;
        let quote = |identifier: &str| connection.quote_identifier(identifier);
        let content_pid = self.request.page.content_from_pid;
        let mut constraints: Vec<String> = Vec::new();
        let mut pid_uid_flag = 0;
        let mut ignore_pid = false;
        let mut parts = QueryParts::default();
        let in_workspace = services.context.workspace.id != 0;

        let uid_in_list = conf_string(conf, "uidInList");
        if !trim(&uid_in_list).is_empty() {
            let list = unique(int_explode(
                &uid_in_list.replace("this", &content_pid.to_string()),
            ));
            let in_list = |field: &str| {
                format!(
                    "{} IN ({})",
                    quote(&format!("{table}.{field}")),
                    list.iter()
                        .map(i64::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            };
            let consider_move_pointers =
                in_workspace && table != "pages" && services.tca.is_workspace_aware(table);
            if consider_move_pointers {
                constraints.push(format!(
                    "({}) OR (({} = 4) AND ({}))",
                    in_list("uid"),
                    quote(&format!("{table}.t3ver_state")),
                    in_list("t3ver_oid")
                ));
            } else {
                constraints.push(in_list("uid"));
            }
            let mut cases = Vec::new();
            for (position, uid) in list.iter().enumerate() {
                let mut condition = format!("{} = {uid}", quote(&format!("{table}.uid")));
                if consider_move_pointers {
                    condition = format!(
                        "({condition}) OR ({} = {uid})",
                        quote(&format!("{table}.t3ver_oid"))
                    );
                }
                cases.push(format!("WHEN {condition} THEN {position}"));
            }
            parts.uid_in_list_order_by =
                Some(format!("CASE {} ELSE {} END", cases.join(" "), list.len()));
            pid_uid_flag += 1;
        }
        if table.starts_with("static_") {
            pid_uid_flag += 1;
        }
        let pid_in_list = conf_string(conf, "pidInList");
        if !trim(&pid_in_list).is_empty() {
            let list = int_explode(&pid_in_list.replace("this", &content_pid.to_string()));
            let mut list = self.check_pid_array(services, list)?;
            if utility::in_list(&pid_in_list, "root") {
                list.push(0);
            }
            if utility::in_list(&pid_in_list, "-1") {
                list.push(-1);
                ignore_pid = true;
            }
            if !list.is_empty() {
                constraints.push(format!(
                    "{} IN ({})",
                    quote(&format!("{table}.pid")),
                    list.iter()
                        .map(i64::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
                pid_uid_flag += 1;
            } else {
                pid_uid_flag = 0;
            }
        }
        if pid_uid_flag == 0 {
            constraints.push(format!("{} = 0", quote(&format!("{table}.uid"))));
        }
        let where_ = trim(
            &self
                .std_wrap_value("where", conf, Value::from(""))?
                .to_php_string(),
        )
        .to_string();
        if Value::from(where_.as_str()).truthy() {
            constraints.push(strip_logical_operator_prefix(&where_));
        }
        if let Some(language) = self.get_language_restriction(services, table, conf)? {
            constraints.push(language);
        }
        let ignore: Vec<(&str, bool)> = if ignore_pid {
            vec![("pid", true)]
        } else {
            Vec::new()
        };
        constraints.extend(
            services
                .page_repository()
                .get_default_constraints(table, &ignore, None)
                .into_values(),
        );
        if !constraints.is_empty() {
            parts.where_ = Some(and_expression(&constraints));
        }
        let group_by = trim(
            &self
                .std_wrap_value("groupBy", conf, Value::from(""))?
                .to_php_string(),
        )
        .to_string();
        if Value::from(group_by.as_str()).truthy() {
            parts.group_by = Some(parse_group_by(&group_by));
        }
        let order_by = trim(
            &self
                .std_wrap_value("orderBy", conf, Value::from(""))?
                .to_php_string(),
        )
        .to_string();
        if Value::from(order_by.as_str()).truthy() {
            parts.order_by = Some(parse_order_by(&order_by));
        }
        Ok(parts)
    }

    /// `getLanguageRestriction()`.
    fn get_language_restriction(
        &mut self,
        services: &Services,
        table: &str,
        conf: &TypoScriptArray,
    ) -> Result<Option<String>, Error> {
        let quote = |identifier: &str| services.connection.quote_identifier(identifier);
        let tca = &services.tca;
        let parent_field = if tca.is_language_aware(table) {
            tca.trans_orig_pointer_field(table).unwrap_or_default()
        } else {
            String::new()
        };
        let mut language_field = String::new();
        let configured = conf_value(conf, "languageField");
        if configured.truthy() || configured.is_null() {
            let has_field = tca
                .columns(table)
                .is_some_and(|columns| columns.contains_key(&configured.to_php_string()));
            if !configured.is_null() && has_field {
                language_field = configured.to_php_string();
            } else if tca.is_language_aware(table) {
                language_field =
                    format!("{table}.{}", tca.language_field(table).unwrap_or_default());
            }
        }
        if !Value::from(language_field.as_str()).truthy() {
            return Ok(None);
        }
        let aspect = &services.context.language;
        let field = quote(&language_field);
        if aspect.do_overlays() && !parent_field.is_empty() {
            let mut query = format!("{field} IN (0, -1)");
            let include = if conf.contains_key("includeRecordsWithoutDefaultTranslation")
                || conf_truthy(conf, "includeRecordsWithoutDefaultTranslation.")
            {
                let value = match conf_array(conf, "includeRecordsWithoutDefaultTranslation.") {
                    Some(properties) => self
                        .std_wrap_internal(
                            conf_string(conf, "includeRecordsWithoutDefaultTranslation"),
                            Some(properties),
                        )?
                        .unwrap_or_default(),
                    None => conf_string(conf, "includeRecordsWithoutDefaultTranslation"),
                };
                let value = trim(&value);
                !value.is_empty() && value != "0"
            } else {
                aspect.overlay_type != typo3_page::OverlayType::On
            };
            if include {
                query = format!(
                    "({query}) OR (({} = 0) AND ({field} = {}))",
                    quote(&format!("{table}.{parent_field}")),
                    aspect.content_id()
                );
            }
            return Ok(Some(query));
        }
        Ok(Some(format!("{field} IN ({}, -1)", aspect.content_id())))
    }

    /// `getQueryMarkers()`.
    fn get_query_markers(
        &mut self,
        connection: &Connection,
        conf: &TypoScriptArray,
    ) -> Result<Vec<(String, String)>, Error> {
        let Some(markers) = conf_array(conf, "markers.") else {
            return Ok(Vec::new());
        };
        let mut values = Vec::new();
        for (dotted, definition) in markers {
            let Some(marker) = dotted.strip_suffix('.') else {
                continue;
            };
            let ArrayValue::Array(definition) = definition else {
                continue;
            };
            let value = conf_value(definition, "value");
            let value = self.std_wrap_internal(
                if value.is_null() {
                    String::new()
                } else {
                    value.to_php_string()
                },
                Some(definition),
            )?;
            let numeric = |value: &str| -> Option<String> {
                php::numeric_string(value).map(|_| {
                    let float = php::string_to_float(value);
                    let int = php::string_to_int(value);
                    if (int as f64) == float {
                        int.to_string()
                    } else {
                        php::float_to_string(float)
                    }
                })
            };
            let rendered = match value {
                None => "NULL".to_string(),
                Some(value) => {
                    if let Some(number) = numeric(&value) {
                        number
                    } else if conf_truthy(definition, "commaSeparatedList") {
                        let items = trim_explode(",", &value, false);
                        if items.len() > 1 {
                            let quoted: Vec<String> = items
                                .iter()
                                .map(|item| {
                                    if let Some(number) = numeric(item) {
                                        return number;
                                    }
                                    let unquoted = item
                                        .strip_prefix('\'')
                                        .and_then(|i| i.strip_suffix('\''))
                                        .filter(|i| !i.contains('\''))
                                        .or_else(|| {
                                            item.strip_prefix('"')
                                                .and_then(|i| i.strip_suffix('"'))
                                                .filter(|i| !i.contains('"'))
                                        })
                                        .unwrap_or(item);
                                    connection.quote(unquoted)
                                })
                                .collect();
                            quoted.join(",")
                        } else {
                            connection.quote(&value)
                        }
                    } else {
                        connection.quote(&value)
                    }
                }
            };
            values.push((marker.to_string(), rendered));
        }
        Ok(values)
    }
}

/// `(string)($conf[$key] ?? $default)`.
fn conf_string_or(conf: &TypoScriptArray, key: &str, default: &str) -> String {
    match conf.get(key) {
        Some(_) => conf_string(conf, key),
        None => default.to_string(),
    }
}

fn aggregate_regex() -> Regex {
    Regex::new(r"/(count|max|min|avg|sum)\([^\)]+\)|distinct/i").expect("valid pattern")
}

/// `ExpressionBuilder::and()` of a list of constraints.
fn and_expression(constraints: &[String]) -> String {
    let parts: Vec<&String> = constraints.iter().filter(|c| !c.is_empty()).collect();
    match parts.as_slice() {
        [] => String::new(),
        [single] => (*single).clone(),
        _ => parts
            .iter()
            .map(|part| format!("({part})"))
            .collect::<Vec<_>>()
            .join(" AND "),
    }
}

/// `sanitizeSelectPart()`: adds uid, pid, the language and workspace fields to a field list.
fn sanitize_select_part(services: &Services, select: &str, table: &str) -> String {
    let tca = &services.tca;
    if !tca.has(table) {
        return select.to_string();
    }
    let connection = &services.connection;
    let quoted_table = php::preg::quote(table, Some('/'));
    let matches = |field: &str, subject: &str| {
        Regex::new(&format!(
            r"/(^\s*|,\s*|{quoted_table}\.){field}(\s*,|\s*$)/"
        ))
        .is_some_and(|regex| regex.is_match(subject))
    };
    let mut select = select.to_string();
    if !matches(r"\*", &select) && !aggregate_regex().is_match(&select) {
        let add = |field: &str, select: &mut String| {
            if !matches(field, select) {
                select.push_str(&format!(
                    ", {} AS {}",
                    connection.quote_identifier(&format!("{table}.{field}")),
                    connection.quote_identifier(field)
                ));
            }
        };
        add("uid", &mut select);
        add("pid", &mut select);
        if tca.is_language_aware(table)
            && let Some(field) = tca.language_field(table)
        {
            add(&field, &mut select);
        }
        if tca.is_workspace_aware(table) {
            add("t3ver_state", &mut select);
        }
    }
    select
}

type RecordsByTable = indexmap::IndexMap<String, indexmap::IndexMap<i64, Record>>;

/// `collectRecordsFromCategories()`: the records of each table with their overlays and categories. What
/// fails for a category is left out, as upstream.
fn collect_records_from_categories(
    services: &Services,
    selected: &str,
    tables: &[String],
    field: &str,
) -> Result<(Vec<(String, i64)>, RecordsByTable), Error> {
    let mut categories: Vec<i64> = Vec::new();
    for category in trim_explode(",", selected, true) {
        let category = php::string_to_int(category);
        if !categories.contains(&category) {
            categories.push(category);
        }
    }
    let mut items = Vec::new();
    let mut results = RecordsByTable::new();
    for table in tables {
        let mut records: indexmap::IndexMap<i64, (Record, Vec<String>)> = indexmap::IndexMap::new();
        for category in &categories {
            let found = match category_records(services, *category, table, field) {
                Ok(found) => found.unwrap_or_default(),
                Err(Error::Unsupported(what)) => return Err(Error::Unsupported(what)),
                Err(_) => continue,
            };
            for record in found {
                let entry = records.entry(int(&record, "uid")).or_default();
                entry.0 = record;
                entry.1.push(category.to_string());
            }
        }
        let rows = results.entry(table.clone()).or_default();
        for (uid, (mut record, categories)) in records {
            items.push((table.clone(), uid));
            record.insert("_categories".into(), Field::Text(categories.join(",")));
            rows.insert(uid, record);
        }
    }
    Ok((items, results))
}

/// `collectRecordsFromSource()`: `RelationHandler::start()` with `readList()` and
/// `getFromDB()` restricted by the default constraints of each table.
fn collect_records_from_source(
    services: &Services,
    source: &str,
    tables: &[String],
) -> Result<(Vec<(String, i64)>, RecordsByTable), Error> {
    let tca = &services.tca;
    let mut table_array: indexmap::IndexMap<String, Vec<i64>> = indexmap::IndexMap::new();
    for table in tables {
        if tca.has(table) {
            table_array.insert(table.clone(), Vec::new());
        }
    }
    let mut items = Vec::new();
    if table_array.is_empty() {
        return Ok((items, RecordsByTable::new()));
    }
    let first_table = table_array.keys().next().cloned().unwrap_or_default();
    let second_table = table_array.keys().nth(1).cloned().unwrap_or_default();
    if !trim(source).is_empty() {
        for value in trim_explode(",", source, false) {
            let reversed: String = value.chars().rev().collect();
            let (id, table) = match reversed.split_once('_') {
                Some((id, table)) => (id.chars().rev().collect::<String>(), Some(table)),
                None => (reversed.chars().rev().collect::<String>(), None),
            };
            if !utility::str_is_integer(&id) {
                continue;
            }
            let id_value = php::string_to_int(&id);
            let table = match table.map(trim).filter(|t| !t.is_empty() && *t != "0") {
                Some(table) => table.chars().rev().collect::<String>(),
                None => {
                    if !second_table.is_empty() && id_value < 0 {
                        second_table.clone()
                    } else {
                        first_table.clone()
                    }
                }
            };
            if id_value != 0 && !table.is_empty() && table_array.contains_key(&table) {
                let id_value = if second_table.is_empty() {
                    id_value
                } else {
                    id_value.abs()
                };
                items.push((table.clone(), id_value));
                table_array.get_mut(&table).expect("checked").push(id_value);
            }
        }
    }
    let pages = services.page_repository();
    let mut results = RecordsByTable::new();
    for (table, ids) in &table_array {
        if ids.is_empty() {
            continue;
        }
        let constraints = pages.get_default_constraints(table, &[], None);
        let connection = &services.connection;
        let mut sql = format!(
            "SELECT * FROM {} WHERE {} IN ({})",
            connection.quote_identifier(table),
            connection.quote_identifier("uid"),
            ids.iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        );
        if !constraints.is_empty() {
            let additional: Vec<String> = constraints.into_values().collect();
            sql = format!(
                "SELECT * FROM {} WHERE ({} IN ({})) AND ({})",
                connection.quote_identifier(table),
                connection.quote_identifier("uid"),
                ids.iter()
                    .map(i64::to_string)
                    .collect::<Vec<_>>()
                    .join(", "),
                strip_logical_operator_prefix(&additional.join(" AND "))
            );
        }
        for row in connection.fetch_all(&sql, &[]).map_err(database_error)? {
            let record = typo3_page::from_row(row);
            results
                .entry(table.clone())
                .or_default()
                .insert(int(&record, "uid"), record);
        }
    }
    Ok((items, results))
}
