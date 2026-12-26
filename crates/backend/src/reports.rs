//! The statistics of EXT:reports: `RecordStatisticsController` (`system_reports_statistics`) with
//! `DatabaseIntegrityCheck`, and `ContentStatisticsController`
//! (`system_reports_contentstatistics`). The status report is in `status_report.rs`.

use std::collections::BTreeMap;

use typo3_backend_utility::php::{fixed_lgd_cs, strip_tags};
use typo3_backend_utility::record::{get_record_path, get_record_title};
use typo3_backend_utility::{TcaSchema, processed_value::label_for_field_value};
use typo3_database::{Order, Restriction, Restrictions};
use typo3_extbase::pagination::Paginator;
use typo3_fluid_typo3::icon::IconSize;
use typo3_frontend::Response;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::form_engine::array_of;
use crate::php::{htmlspecialchars, key_string, to_int, to_string};
use crate::shell::Shell;
use crate::template::{Button, LinkButton, ModuleTemplate};
use crate::view::fluid_error;

const CORE: &str = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:";
const ITEMS_PER_PAGE: i64 = 10;
/// The fields every content element has.
const DEFAULT_FIELDS: [&str; 10] = [
    "colPos",
    "CType",
    "starttime",
    "endtime",
    "editlock",
    "sys_language_uid",
    "l18n_parent",
    "fe_group",
    "rowDescription",
    "hidden",
];

fn database_error(error: typo3_database::Error) -> Error {
    typo3_authentication::database::database_error(error)
}

fn int(row: &Array, field: &str) -> i64 {
    row.get(&Key::from(field)).map_or(0, to_int)
}

fn record_icon(shell: &Shell<'_, '_>, table: &str, row: &Array) -> Result<String, Error> {
    let icons = &shell.scope.backend.icon_factory;
    icons
        .get_icon_for_record(table, row, IconSize::Small)
        .and_then(|icon| icon.render(None))
        .map_err(fluid_error)
}

/// The pages of the tree with their versions and translations, deleted ones included
/// (`DatabaseIntegrityCheck::genTree()`).
#[derive(Default)]
struct PageTree {
    pages: Vec<i64>,
    seen: std::collections::HashSet<i64>,
    translated: usize,
    hidden: i64,
    deleted: usize,
    doktypes: BTreeMap<i64, i64>,
}

impl PageTree {
    fn collect(&mut self, shell: &Shell<'_, '_>, field: &str, id: i64) -> Result<(), Error> {
        let mut query = shell.scope.database.query_builder(Restrictions::default());
        let parameter = query.create_named_parameter(id);
        let condition = query.expr().eq(field, &parameter);
        query
            .select(&["uid", "doktype", "deleted", "hidden", "sys_language_uid"])
            .from("pages", None)
            .and_where(condition)
            .order_by("sorting", Order::Asc);
        for row in query.fetch_all().map_err(database_error)? {
            let row = typo3_authentication::row_to_array(&row);
            let uid = int(&row, "uid");
            if !self.seen.insert(uid) {
                continue;
            }
            if int(&row, "sys_language_uid") == 0 {
                self.pages.push(uid);
            } else {
                self.translated += 1;
            }
            self.deleted += usize::from(int(&row, "deleted") != 0);
            self.hidden += i64::from(int(&row, "hidden") != 0);
            *self.doktypes.entry(int(&row, "doktype")).or_default() += 1;
            self.collect(shell, "pid", uid)?;
            self.collect(shell, "t3ver_oid", uid)?;
        }
        Ok(())
    }
}

/// A record on a page that is not part of the tree.
struct LostRecord {
    uid: i64,
    pid: i64,
    title: String,
}

/// `RecordStatisticsController::handleRequest()`.
pub(crate) fn record_statistics_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let mut view = ModuleTemplate::new(&shell, "system_reports_statistics")?;
    view.layout = "normal";
    let title = shell.sl("reports.modules.statistics:title")?;
    view.set_title(&shell.sl("reports.modules.overview:title")?, &title);
    view.add_module_menu(&Array::new())?;
    view.set_shortcut_context("system_reports_statistics", &title, &Array::new())?;
    let mut tree = PageTree::default();
    tree.collect(&shell, "pid", 0)?;
    let variables: Array = [
        ("pages", Value::Array(page_statistics(&shell, &tree)?)),
        ("doktypes", Value::Array(doktype_statistics(&shell, &tree)?)),
        ("tables", Value::Array(table_statistics(&shell, &tree)?)),
    ]
    .into_iter()
    .collect();
    view.render_response(Some("RecordStatistics"), None, variables)
}

/// `collectPageStatistics()`.
fn page_statistics(shell: &Shell<'_, '_>, tree: &PageTree) -> Result<Array, Error> {
    let mut statistics = Array::new();
    for (name, flag, count) in [
        ("total_pages", "", tree.pages.len() as i64),
        ("translated_pages", "", tree.translated as i64),
        ("hidden_pages", "hidden", tree.hidden),
        ("deleted_pages", "deleted", tree.deleted as i64),
    ] {
        let mut row = Array::new();
        if !flag.is_empty() {
            row.insert(flag, 1);
        }
        let entry: Array = [
            ("icon", Value::from(record_icon(shell, "pages", &row)?)),
            ("count", Value::Int(count)),
        ]
        .into_iter()
        .collect();
        statistics.insert(name, entry);
    }
    Ok(statistics)
}

/// The select items of a column.
fn items(schema: &TcaSchema, field: &str) -> Vec<Array> {
    let Some(field) = schema.field(field) else {
        return Vec::new();
    };
    array_of(&field.configuration, "items")
        .values()
        .filter_map(|item| match item {
            Value::Array(item) => Some(item.clone()),
            _ => None,
        })
        .filter(|item| item.get(&Key::from("value")).map(to_string).as_deref() != Some("--div--"))
        .collect()
}

fn item_text(item: &Array, name: &str) -> String {
    item.get(&Key::from(name))
        .map(to_string)
        .unwrap_or_default()
}

/// `collectDoktypeStatistics()`.
fn doktype_statistics(shell: &Shell<'_, '_>, tree: &PageTree) -> Result<Array, Error> {
    let schema = shell.utility().schema("pages");
    let schema = schema.ok_or_else(|| Error::engine("pages have no schema"))?;
    let mut statistics = Array::new();
    for item in items(&schema, "doktype") {
        let doktype = item
            .get(&Key::from("value"))
            .cloned()
            .unwrap_or(Value::Null);
        let label = shell.sl(&item_text(&item, "label"))?;
        let row: Array = [("doktype", doktype.clone())].into_iter().collect();
        let count = tree.doktypes.get(&to_int(&doktype)).copied();
        let entry: Array = [
            ("icon", Value::from(record_icon(shell, "pages", &row)?)),
            (
                "title",
                Value::from(format!("{label} ({})", to_string(&doktype))),
            ),
            ("count", Value::Int(count.unwrap_or(0))),
        ]
        .into_iter()
        .collect();
        statistics.push(entry);
    }
    Ok(statistics)
}

/// `collectTableStatistics()`: the records of all tables and those that are lost.
fn table_statistics(shell: &Shell<'_, '_>, tree: &PageTree) -> Result<Array, Error> {
    let utility = shell.utility();
    let connection = &shell.scope.instance.connection;
    let mut pages = vec!["0".to_string()];
    pages.extend(tree.pages.iter().map(i64::to_string));
    let pages = pages.join(", ");
    let mut tables = shell.scope.instance.tca.table_names();
    tables.sort();
    let count = |table: &str, deleted: &str| -> Result<i64, Error> {
        let rows = connection
            .fetch_all(
                &format!(
                    "SELECT COUNT(uid) AS count FROM {} WHERE pid IN ({pages}){deleted}",
                    connection.quote_identifier(table)
                ),
                &[],
            )
            .map_err(database_error)?;
        Ok(rows
            .first()
            .and_then(|row| row.get("count"))
            .map_or(0, typo3_database::Value::as_int))
    };
    let lost = |table: &str| -> Result<Vec<LostRecord>, Error> {
        let rows = connection
            .fetch_all(
                &format!(
                    "SELECT * FROM {} WHERE pid NOT IN ({pages})",
                    connection.quote_identifier(table)
                ),
                &[],
            )
            .map_err(database_error)?;
        rows.iter()
            .map(|row| {
                let row = typo3_authentication::row_to_array(row);
                let title = get_record_title(&utility, table, &row, false, true)?;
                Ok(LostRecord {
                    uid: int(&row, "uid"),
                    pid: int(&row, "pid"),
                    title: strip_tags(&title),
                })
            })
            .collect()
    };
    let lost_pages: Vec<i64> = lost("pages")?.iter().map(|page| page.uid).collect();
    let error_icon = shell
        .scope
        .backend
        .icon_factory
        .get_icon("status-dialog-error", IconSize::Small, None, None)
        .and_then(|icon| icon.render(None))
        .map_err(fluid_error)?;
    let mut statistics = Array::new();
    for table in &tables {
        let Some(schema) = utility.schema(table) else {
            continue;
        };
        if schema.is_hidden_in_ui() {
            continue;
        }
        let records = lost(table)?;
        let mut number = Value::Int(0);
        if count(table, "")? != 0 {
            let deleted = schema
                .soft_delete_field()
                .map(|field| format!(" AND {} = 0", connection.quote_identifier(&field)));
            number = Value::from(format!(
                "{}/{}",
                count(table, &deleted.unwrap_or_default())?,
                records.len()
            ));
        }
        let list: Vec<String> = records
            .iter()
            .map(|record| {
                let (class, icon) = if lost_pages.contains(&record.pid) {
                    ("record-noicon", "")
                } else {
                    ("record", error_icon.as_str())
                };
                format!(
                    "<div class=\"{class}\">{icon}uid:{}, pid:{}, {}</div>",
                    record.uid,
                    record.pid,
                    htmlspecialchars(&fixed_lgd_cs(&strip_tags(&record.title), 20))
                )
            })
            .collect();
        let entry: Array = [
            (
                "icon",
                Value::from(record_icon(shell, table, &Array::new())?),
            ),
            ("title", Value::from(shell.sl(&schema.title())?)),
            ("count", number),
            ("lostRecords", Value::from(list.join("\n"))),
        ]
        .into_iter()
        .collect();
        statistics.insert(table.as_str(), entry);
    }
    Ok(statistics)
}

/// `ContentStatisticsController::handleRequest()`.
pub(crate) fn content_statistics_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    const ROUTE: &str = "system_reports_contentstatistics";
    let shell = Shell::new(scope, request)?;
    let mut view = ModuleTemplate::new(&shell, ROUTE)?;
    view.layout = "normal";
    let title = shell.sl("reports.messages:contentStatistics.title")?;
    view.set_title(&shell.sl("reports.modules.overview:title")?, &title);
    view.add_module_menu(&Array::new())?;
    let schema = shell.utility().schema("tt_content");
    let schema = schema.ok_or_else(|| Error::engine("tt_content has no schema"))?;
    let content_type = match request.query.get(&Key::from("ctype")) {
        Some(Value::Array(_)) => {
            return Err(Error::engine("the content type is not a string"));
        }
        Some(content_type) => to_string(content_type),
        None => String::new(),
    };
    if content_type.is_empty() || !schema.has_sub_schema(&content_type) {
        view.set_shortcut_context(ROUTE, &title, &Array::new())?;
        let data = content_types(&shell, &schema)?;
        let variables = [("data", Value::Array(data))].into_iter().collect();
        return view.render_response(Some("ContentStatistics"), None, variables);
    }
    let back = LinkButton {
        href: shell.uri(ROUTE, &Array::new())?,
        title: shell.sl(&format!("{CORE}labels.goBack"))?,
        show_label_text: true,
        icon: Some(view.icon("actions-view-go-back", IconSize::Small)?),
        ..Default::default()
    };
    view.doc_header.add_button(Button::Link(back), "left", 1);
    let arguments: Array = [("ctype", content_type.as_str())].into_iter().collect();
    view.set_shortcut_context(ROUTE, &title, &arguments)?;
    let page = request.query.get(&Key::from("page")).map_or(1, to_int);
    let variables = content_type_records(&shell, &content_type, page)?;
    view.render_response(Some("ContentStatisticsDetail"), None, variables)
}

/// `getCountInformation()`: deleted, hidden and visible elements by content type.
fn count_information(shell: &Shell<'_, '_>) -> Result<Array, Error> {
    let connection = &shell.scope.instance.connection;
    let ctype = connection.quote_identifier("CType");
    let sql = format!(
        "SELECT {ctype}, deleted, hidden, COUNT(*) AS count FROM tt_content GROUP BY {ctype}, hidden, deleted"
    );
    let rows = connection.fetch_all(&sql, &[]).map_err(database_error)?;
    let mut counts = Array::new();
    for row in &rows {
        let row = typo3_authentication::row_to_array(row);
        let content_type = Key::from(item_text(&row, "CType").as_str());
        let mut entry = match counts.get(&content_type) {
            Some(Value::Array(entry)) => entry.clone(),
            _ => [("deleted", 0), ("hidden", 0), ("visible", 0)]
                .into_iter()
                .collect(),
        };
        let state = if int(&row, "deleted") == 1 {
            "deleted"
        } else if int(&row, "hidden") == 1 {
            "hidden"
        } else {
            "visible"
        };
        entry.insert(state, int(&entry, state) + int(&row, "count"));
        counts.insert(content_type, entry);
    }
    Ok(counts)
}

/// `collectStatistic()`: the content types that are used and those that are not, by group.
fn content_types(shell: &Shell<'_, '_>, schema: &TcaSchema) -> Result<Array, Error> {
    let counts = count_information(shell)?;
    let type_field = schema.type_field().unwrap_or_default();
    let mut result = Array::new();
    if let Some(field) = schema.field(&type_field) {
        for (group, label) in array_of(&field.configuration, "itemGroups").iter() {
            for usage in ["exists", "unused"] {
                result.set_at(&[usage, &key_string(group), "header"], label.clone());
            }
        }
    }
    for item in items(schema, &type_field) {
        let content_type = item_text(&item, "value");
        let count = counts.get(&Key::from(content_type.as_str())).cloned();
        let is_used = matches!(&count, Some(Value::Array(count))
            if int(count, "visible") != 0 || int(count, "hidden") != 0);
        let usage = if is_used { "exists" } else { "unused" };
        let group = item_text(&item, "group");
        if result.at(&[usage, &group, "elements"]).is_none() {
            result.set_at(&[usage, &group, "elements"], Array::new());
        }
        if result
            .at(&[usage, &group, "header"])
            .is_none_or(Value::is_null)
        {
            result.set_at(&[usage, &group, "header"], group.as_str());
        }
        let value = |name: &str| item.get(&Key::from(name)).cloned().unwrap_or(Value::Null);
        let description = match value("description") {
            Value::Array(description) => description
                .get(&Key::from("description"))
                .cloned()
                .unwrap_or(Value::Array(description)),
            Value::Null => Value::from(""),
            description => description,
        };
        let mut entry: Array = [
            ("iconIdentifier", value("icon")),
            ("iconOverlay", value("iconOverlay")),
            ("title", value("label")),
            ("description", description),
            ("count", count.unwrap_or_else(|| Array::new().into())),
        ]
        .into_iter()
        .collect();
        if let Some(sub_schema) = schema.sub_schema(&content_type) {
            let fields: Array = sub_schema
                .fields()
                .iter()
                .filter(|field| !DEFAULT_FIELDS.contains(&field.name.as_str()))
                .map(|field| {
                    let mut configuration = field.configuration.clone();
                    let exclude = shell
                        .scope
                        .instance
                        .tca
                        .table("tt_content")
                        .and_then(|table| table.get("columns")?.get(&field.name)?.get("exclude"));
                    if let Some(exclude) = exclude {
                        configuration
                            .insert("exclude", typo3_backend_utility::php::json_to_php(exclude));
                    }
                    let value: Array = [
                        ("name", Value::from(field.name.as_str())),
                        ("label", Value::from(field.label.as_str())),
                        ("type", Value::from(field.kind())),
                        ("configuration", Value::Array(configuration)),
                    ]
                    .into_iter()
                    .collect();
                    (field.name.as_str(), Value::Array(value))
                })
                .collect();
            entry.insert("fields", fields);
        }
        result.set_at(&[usage, &group, "elements", &content_type], entry);
    }
    Ok(result)
}

/// `collectStatisticForCtype()`: the content elements of a type, by page.
fn content_type_records(
    shell: &Shell<'_, '_>,
    content_type: &str,
    page: i64,
) -> Result<Array, Error> {
    let utility = shell.utility();
    let mut restrictions = Restrictions::default();
    restrictions.add(Restriction::Deleted);
    let mut query = shell.scope.database.query_builder(restrictions);
    let parameter = query.create_named_parameter(content_type);
    let condition = query.expr().eq("CType", &parameter);
    query
        .select(&[
            "uid", "pid", "header", "tstamp", "crdate", "hidden", "fe_group",
        ])
        .from("tt_content", None)
        .and_where(condition)
        .order_by("uid", Order::Desc);
    let rows: Array = query
        .fetch_all()
        .map_err(database_error)?
        .iter()
        .map(|row| Value::Array(typo3_authentication::row_to_array(row)))
        .collect();
    let paginator = Paginator::of_array(&rows, page, ITEMS_PER_PAGE)
        .map_err(crate::extbase::from_extbase_error)?;
    let mut shown = Array::new();
    if let Value::Array(rows) = paginator.paginated_items() {
        for row in rows.values() {
            let Value::Array(row) = row else {
                continue;
            };
            let mut row = row.clone();
            row.insert("path", get_record_path(&utility, int(&row, "pid"), "", 0)?);
            row.insert(
                "tstamp_formatted",
                typo3_backend_utility::date::datetime(&utility, int(&row, "tstamp")),
            );
            shown.push(row);
        }
    }
    let label = label_for_field_value(
        &utility,
        "tt_content",
        "CType",
        content_type,
        &Array::new(),
        &Array::new(),
    )?;
    let count = count_information(shell)?;
    let count = count.get(&Key::from(content_type)).cloned();
    // SimplePagination
    let (pages, current) = (paginator.number_of_pages(), paginator.current_page_number());
    let page_number = |number: i64, exists: bool| {
        if exists {
            Value::Int(number)
        } else {
            Value::Null
        }
    };
    let pages: Array = [("numberOfPages", pages), ("currentPageNumber", current)]
        .into_iter()
        .collect();
    let numbers: Array = [
        ("previousPageNumber", page_number(current - 1, current > 1)),
        (
            "nextPageNumber",
            page_number(current + 1, current < paginator.number_of_pages()),
        ),
        (
            "startRecordNumber",
            Value::Int(paginator.key_of_first_paginated_item() + 1),
        ),
        (
            "endRecordNumber",
            Value::Int(paginator.key_of_last_paginated_item() + 1),
        ),
    ]
    .into_iter()
    .collect();
    Ok([
        ("ctype", Value::from(content_type)),
        ("label", Value::from(label)),
        ("count", count.unwrap_or_else(|| Array::new().into())),
        ("rows", Value::Array(shown)),
        ("paginator", Value::Array(pages)),
        ("pagination", Value::Array(numbers)),
    ]
    .into_iter()
    .collect())
}
