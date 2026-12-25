//! The search while typing in relation fields: `SuggestWizardController` and
//! `SuggestWizardDefaultReceiver`.

use std::collections::HashMap;

use indexmap::IndexMap;
use typo3_authentication::Permission;
use typo3_authentication::database::database_error;
use typo3_backend_utility::php::{can_be_interpreted_as_integer, int_explode, trim_explode};
use typo3_backend_utility::record::{
    crop_to_title_length, get_record, get_record_path, get_record_title, read_page_access,
    strip_logical_operator_prefix,
};
use typo3_database::{Order, QueryBuilder};
use typo3_datahandler::php::merge_recursive_with_overrule;
use typo3_datahandler::relation::parse_order_by;
use typo3_fluid_typo3::icon::IconSize;
use typo3_frontend::Response;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::form_engine::FormEngine;
use crate::php::{to_int, to_string};
use crate::shell::Shell;
use crate::view::fluid_error;

const DEFAULT_RECEIVER: &str = "TYPO3\\CMS\\Backend\\Form\\Wizard\\SuggestWizardDefaultReceiver";
const ROWS_PER_QUERY: u64 = 50;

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

/// A value that is set, as `isset()` sees it.
fn set<'v>(array: &'v Array, path: &[&str]) -> Option<&'v Value> {
    array.at(path).filter(|value| !value.is_null())
}

/// `searchAction()`.
pub(crate) fn search_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let body = request.body.clone().unwrap_or_default();
    let (table, uid) = (text(&body, &["tableName"]), text(&body, &["uid"]));
    let Some(search) = set(&body, &["value"]).map(to_string) else {
        return Err(Error::engine(
            "TypeError: SuggestWizardDefaultReceiver::splitSearchString(): Argument #1 ($searchString) must be of type string, null given",
        ));
    };
    let pid = body.at(&["pid"]).map_or(0, to_int);
    let (field, configuration) = field_configuration(&shell, &body, &table, &uid)?;

    let utility = shell.utility();
    let ts_config = typo3_backend_utility::tsconfig::pages_ts_config(&utility, pid)?;
    let foreign_where = foreign_table_where(&configuration)?;
    let mut limit = 10;
    let mut results: IndexMap<String, Value> = IndexMap::new();
    crate::element_browser::initialize_web_mounts(&shell)?;
    for foreign_table in tables_of(&shell, &configuration) {
        if utility.schema(&foreign_table).is_none() {
            continue;
        }
        let mut options = options_of_table(
            &foreign_table,
            &sub_array(&configuration, &["suggestOptions"]),
            &ts_config,
            &table,
            &field,
        );
        if set(&options, &["addWhere"]).is_none() && !foreign_where.is_empty() {
            options.insert("addWhere", foreign_where.as_str());
        }
        if let Some(clause) = set(&options, &["addWhere"]).map(to_string) {
            let path = ["TCEFORM.", &format!("{table}."), &format!("{field}.")];
            let markers = sub_array(&ts_config, &path);
            if set(&markers, &["PAGE_TSCONFIG_STR"]).is_some()
                && set(&configuration, &["foreign_table"]).is_none()
            {
                return Err(Error::exception(
                    "TypeError",
                    0,
                    "TYPO3\\CMS\\Core\\Database\\ConnectionPool::getConnectionForTable(): Argument #1 ($tableName) must be of type string, null given",
                ));
            }
            let clause = replace_markers(
                &shell,
                &clause,
                to_int(&Value::from(uid.as_str())),
                pid,
                &markers,
            );
            options.insert("addWhere", clause);
        }
        let receiver = text(&options, &["receiverClass"]);
        if !receiver.is_empty() && receiver.trim_start_matches('\\') != DEFAULT_RECEIVER {
            return Err(Error::unsupported(format!(
                "the class {receiver} for suggestions"
            )));
        }
        if !text(&options, &["renderFunc"]).is_empty() {
            return Err(Error::unsupported("renderFunc of suggestions"));
        }
        limit = set(&options, &["maxItemsInResultList"]).map_or(10, to_int);
        let mut rows = Receiver::new(&shell, &foreign_table, options)?.records(&search)?;
        // $rows + $resultRows
        for (key, row) in std::mem::take(&mut results) {
            rows.entry(key).or_insert(row);
        }
        results = rows;
    }
    let count = results.len() as i64;
    // array_splice() counts a negative offset from the end
    let count = match limit.min(count) {
        negative if negative < 0 => (count + negative).max(0),
        limit => limit,
    };
    let results: Array = results.into_values().take(count as usize).collect();
    Ok(crate::tree::json_response(&Value::Array(results)))
}

/// The name of the field in the page TSconfig and its TCA configuration, of a column or an
/// element of a flex form.
fn field_configuration(
    shell: &Shell<'_, '_>,
    body: &Array,
    table: &str,
    uid: &str,
) -> Result<(String, Array), Error> {
    let utility = shell.utility();
    let schema = utility.schema(table).ok_or_else(|| {
        Error::exception(
            "TYPO3\\CMS\\Core\\Schema\\Exception\\UndefinedSchemaException",
            1661540376,
            format!("No TCA schema exists for the name \"{table}\"."),
        )
    })?;
    let identifier = text(body, &["dataStructureIdentifier"]);
    if identifier.is_empty() || identifier == "0" {
        let name = text(body, &["fieldName"]);
        let undefined = |schema: &str| {
            Error::exception(
                "TYPO3\\CMS\\Core\\Schema\\Exception\\UndefinedFieldException",
                1661615151,
                format!("The field \"{name}\" is not defined for the TCA schema \"{schema}\"."),
            )
        };
        let field = schema
            .field(&name)
            .cloned()
            .ok_or_else(|| undefined(table))?;
        let record_type = match text(body, &["recordTypeValue"]) {
            empty if empty.is_empty() || empty == "0" => {
                let record = get_record(&utility, table, &Value::from(uid), "*", "", true)?;
                schema.record_type_of(&record.unwrap_or_default())
            }
            record_type => Some(record_type),
        };
        let record_type = record_type.unwrap_or_default();
        let configuration = match schema.sub_schema(&record_type) {
            Some(sub_schema) => {
                let field = sub_schema.field(&name);
                let field = field.ok_or_else(|| undefined(&format!("{table}.{record_type}")))?;
                field.configuration.clone()
            }
            None => field.configuration,
        };
        return Ok((name, configuration));
    }
    let engine = FormEngine::new(shell);
    let structure = engine.data_structure_by_identifier(&identifier)?;
    let structure = structure.unwrap_or_default();
    let sheet = text(body, &["flexFormSheetName"]);
    let element = text(body, &["flexFormFieldName"]);
    let container = text(body, &["flexFormContainerName"]);
    let container_element = text(body, &["flexFormContainerFieldName"]);
    let element_path = ["sheets", &sheet, "ROOT", "el", &element];
    let (name, path, missing, code, place) = match container_element.as_str() {
        "" | "0" => (
            element.clone(),
            [&element_path[..], &["config"]].concat(),
            &element,
            1480609491,
            "flex form data structure",
        ),
        name => (
            name.to_string(),
            [&element_path[..], &["el", &container, "el", name, "config"]].concat(),
            &container,
            1480611208,
            "flex form section container data structure",
        ),
    };
    match structure.at(&path) {
        Some(Value::Array(configuration)) => Ok((name, configuration.clone())),
        _ => Err(Error::exception(
            "RuntimeException",
            code,
            format!("Specified path {missing} not found in {place}"),
        )),
    }
}

/// `getTablesToQueryFromFieldConfiguration()`.
fn tables_of(shell: &Shell<'_, '_>, configuration: &Array) -> Vec<String> {
    let Some(allowed) = set(configuration, &["allowed"]).map(to_string) else {
        let foreign_table = set(configuration, &["foreign_table"]).map(to_string);
        return foreign_table.into_iter().collect();
    };
    if allowed != "*" {
        return trim_explode(",", &allowed, false);
    }
    let is_admin = shell.is_admin();
    shell
        .utility()
        .schemas()
        .iter()
        .filter(|schema| !schema.is_hidden_in_ui())
        .filter(|schema| {
            let is_on_pages = schema.root_level() == 0 || schema.ignores_root_level_restriction();
            is_admin || (!schema.is_admin_only() && is_on_pages)
        })
        .map(|schema| schema.name().to_string())
        .collect()
}

/// `getWhereClause()`: `foreign_table_where` without its order.
fn foreign_table_where(configuration: &Array) -> Result<String, Error> {
    if set(configuration, &["foreign_table"]).is_none() {
        return Ok(String::new());
    }
    let clause = text(configuration, &["foreign_table_where"]);
    let clause =
        typo3_php::pcre::preg_replace(b"/ORDER[[:space:]]+BY.*/si", b"", clause.as_bytes(), -1)
            .map_err(|error| Error::engine(format!("{error:?}")))?;
    Ok(String::from_utf8_lossy(&clause).trim().to_string())
}

/// `getConfigurationForTable()`: the TCA, then the TSconfig of all fields, then that of the field.
fn options_of_table(
    foreign_table: &str,
    options: &Array,
    ts_config: &Array,
    table: &str,
    field: &str,
) -> Array {
    let mut result = sub_array(options, &["default"]);
    let of_table = format!("{foreign_table}.");
    let of_field = ["TCEFORM.", &format!("{table}."), &format!("{field}.")];
    let of_field = sub_array(ts_config, &[&of_field[..], &["suggest."]].concat());
    let of_all = sub_array(ts_config, &["TCEFORM.", "suggest."]);
    for (options, key) in [
        (options, foreign_table),
        (&of_all, "default."),
        (&of_all, &of_table),
        (&of_field, "default."),
        (&of_field, &of_table),
    ] {
        result = merge_recursive_with_overrule(&result, &sub_array(options, &[key]));
    }
    result
}

fn replace_markers(
    shell: &Shell<'_, '_>,
    clause: &str,
    uid: i64,
    pid: i64,
    ts_config: &Array,
) -> String {
    let connection = &shell.scope.instance.connection;
    let mut clause = format!(" {clause}")
        .replace("###THIS_UID###", &uid.to_string())
        .replace("###CURRENT_PID###", &pid.to_string());
    if let Some(id) = set(ts_config, &["PAGE_TSCONFIG_ID"]) {
        clause = clause.replace("###PAGE_TSCONFIG_ID###", &to_int(id).to_string());
    }
    if let Some(ids) = set(ts_config, &["PAGE_TSCONFIG_IDLIST"]) {
        let ids = int_explode(&to_string(ids), false);
        let ids: Vec<String> = ids.iter().map(i64::to_string).collect();
        clause = clause.replace("###PAGE_TSCONFIG_IDLIST###", &ids.join(","));
    }
    if let Some(string) = set(ts_config, &["PAGE_TSCONFIG_STR"]) {
        // quoted, but without the quotes: they are in the clause
        let string = connection.quote(&to_string(string));
        clause = clause.replace("###PAGE_TSCONFIG_STR###", string.trim_matches('\''));
    }
    crate::form_engine::data::quote_database_identifiers(connection, &clause)
}

/// `SuggestWizardDefaultReceiver`.
struct Receiver<'h, 's, 'a> {
    shell: &'h Shell<'s, 'a>,
    utility: typo3_backend_utility::Context<'h>,
    table: String,
    options: Array,
    max_items: i64,
    allowed_pages: Vec<i64>,
}

impl<'h, 's, 'a> Receiver<'h, 's, 'a> {
    fn new(shell: &'h Shell<'s, 'a>, table: &str, options: Array) -> Result<Self, Error> {
        let mut allowed_pages = Vec::new();
        if let Some(pages) = set(&options, &["pidList"]) {
            allowed_pages = int_explode(&to_string(pages), true);
            let depth = options.at(&["pidDepth"]).map_or(0, to_int);
            if depth != 0 {
                allowed_pages =
                    crate::record_list::list::flattened_pages(shell, &allowed_pages, depth, "")?;
            }
        }
        Ok(Self {
            shell,
            utility: shell.utility(),
            table: table.to_string(),
            max_items: set(&options, &["maxItemsInResultList"]).map_or(10, to_int),
            options,
            allowed_pages,
        })
    }

    /// The constructor's conditions, `prepareSelectStatement()` and `prepareOrderByStatement()`.
    fn query(&self, search: &str) -> Result<QueryBuilder<'h>, Error> {
        let database = &self.shell.scope.database;
        let restrictions = crate::record_list::translation::live_restrictions(self.shell);
        let mut query = database.query_builder(restrictions);
        query
            .select_literal(vec![format!("{}.*", query.quote_identifier(&self.table))])
            .from(&self.table, None);
        if self.table == "pages" {
            let clause = self.utility.page_perms_clause(Permission::PAGE_SHOW);
            query.and_where(strip_logical_operator_prefix(&clause));
            let condition = query.expr().eq("sys_language_uid", 0);
            query.and_where(condition);
        }
        if let Some(clause) = set(&self.options, &["addWhere"]) {
            query.and_where(strip_logical_operator_prefix(&to_string(clause)));
        }
        let schema = self.utility.schema(&self.table).expect("a known table");
        if !search.is_empty() {
            let mut fields =
                trim_explode(",", &text(&self.options, &["additionalSearchFields"]), true);
            fields.extend(crate::record_list::list::label_fields_of_all_types(&schema));
            let mut unique: Vec<String> = Vec::new();
            for field in fields {
                if !unique.contains(&field) {
                    unique.push(field);
                }
            }
            let words = typo3_php::standard::str_getcsv(search.as_bytes(), b' ', b'"', Some(b'\\'));
            for word in words {
                let word = String::from_utf8_lossy(&word).into_owned();
                let mut alternatives = Vec::new();
                let uid = Value::from(word.as_str());
                if can_be_interpreted_as_integer(&uid) && to_int(&uid) > 0 {
                    alternatives.push(query.expr().eq("uid", to_int(&uid)));
                }
                let is_anywhere =
                    set(&self.options, &["searchWholePhrase"]).is_none_or(Value::to_bool);
                let pattern = format!(
                    "{}{}%",
                    if is_anywhere { "%" } else { "" },
                    typo3_resource::index::file_index_repository::escape_like_wildcards(&word)
                );
                for field in &unique {
                    let pattern = query.create_named_parameter(pattern.as_str());
                    alternatives.push(query.expr().like(field, &pattern));
                }
                let condition = query.expr().or(alternatives);
                query.and_where(condition);
            }
        }
        if !self.allowed_pages.is_empty() {
            let pages: Vec<String> = self.allowed_pages.iter().map(i64::to_string).collect();
            let condition = query.expr().in_list("pid", &pages);
            query.and_where(condition);
        }
        let condition = text(&self.options, &["searchCondition"]);
        if !condition.is_empty() {
            query.and_where(strip_logical_operator_prefix(&condition));
        }
        let order = text(&self.options, &["orderBy"]);
        if order.is_empty() || order == "0" {
            if let Some(label) = schema.label_field().filter(|label| !label.is_empty()) {
                query.order_by(&label, Order::Asc);
            }
        } else {
            for (field, order) in parse_order_by(&order) {
                query.order_by(&field, order);
            }
        }
        query
            .order_by("uid", Order::Asc)
            .set_max_results(ROWS_PER_QUERY);
        Ok(query)
    }

    /// `queryTable()`: queries again while the user may not see records, but not for ever.
    fn records(&self, search: &str) -> Result<IndexMap<String, Value>, Error> {
        let mut query = self.query(search)?;
        let mut records = IndexMap::new();
        let mut accessible_pages = HashMap::new();
        for page in 0..(self.max_items + 1).max(1) as u64 {
            query.set_first_result(page * ROWS_PER_QUERY);
            let rows = query.fetch_all().map_err(database_error)?;
            for row in rows.iter().map(typo3_authentication::row_to_array) {
                let uid = row.at(&["uid"]).map_or(0, to_int);
                let page = match self.table.as_str() {
                    "pages" => uid,
                    _ => row.at(&["pid"]).map_or(0, to_int),
                };
                let is_accessible = match accessible_pages.get(&page) {
                    Some(is_accessible) => *is_accessible,
                    None => {
                        let clause = self.utility.page_perms_clause(Permission::PAGE_SHOW);
                        let page_record = read_page_access(&self.utility, page, &clause)?;
                        accessible_pages.insert(page, page_record.is_some());
                        page_record.is_some()
                    }
                };
                if !is_accessible {
                    continue;
                }
                records.insert(
                    format!("{}_{uid}", self.table),
                    self.entry(&row, uid, page)?,
                );
                if records.len() as i64 >= self.max_items {
                    return Ok(records);
                }
            }
            if (rows.len() as u64) < ROWS_PER_QUERY {
                break;
            }
        }
        Ok(records)
    }

    fn entry(&self, row: &Array, uid: i64, page: i64) -> Result<Value, Error> {
        let icons = &self.shell.scope.backend.icon_factory;
        let icon = icons
            .get_icon_for_record(&self.table, row, IconSize::Small)
            .map_err(fluid_error)?;
        let overlay = icon
            .overlay_icon()
            .map(|icon| Value::from(icon.identifier()));
        let title_limit = self.options.at(&["maxPathTitleLength"]).map_or(0, to_int);
        let mut path = get_record_path(&self.utility, page, "", title_limit.max(0))?;
        if self.table == "pages" {
            // without the page itself
            let parents = path
                .strip_suffix('/')
                .unwrap_or(&path)
                .rfind('/')
                .unwrap_or(0);
            path = format!("{}/", &path[..parents]);
        }
        let title = get_record_title(&self.utility, &self.table, row, false, true)?;
        Ok(Value::Array(array([
            ("table", Value::from(self.table.as_str())),
            (
                "label",
                Value::from(crop_to_title_length(&self.utility, &title, 0)),
            ),
            ("path", Value::from(path)),
            ("uid", Value::Int(uid)),
            (
                "icon",
                Value::Array(array([
                    ("identifier", Value::from(icon.identifier())),
                    ("overlay", overlay.unwrap_or(Value::Null)),
                ])),
            ),
        ])))
    }
}
