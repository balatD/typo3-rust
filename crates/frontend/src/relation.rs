//! `RelationResolver::resolve()` of the Record API in the live workspace: the related ids of a
//! field (`RelationHandler` with comma separated lists, MM tables and foreign fields) and their
//! rows (`GreedyDatabaseBackend::getRows()` with overlays and access checks).

use indexmap::IndexMap;
use typo3_backend_utility::Field;
use typo3_database::{Order, QueryBuilder, Restriction, Restrictions};
use typo3_page::{PageRepository, Record};
use typo3_php::{Array as PhpArray, Key, Value as PhpValue};

use crate::Error;
use crate::services::{Services, database_error, page_error};

/// One entry of the `itemArray` of `RelationHandler`.
#[derive(Debug, Clone)]
struct Item {
    table: String,
    id: i64,
}

fn config_string(config: &PhpArray, name: &str) -> String {
    config
        .get(&Key::from(name))
        .filter(|value| !value.is_null())
        .map(crate::bridge::php_string)
        .unwrap_or_default()
}

/// `RelationResolver::resolve()`: the related rows of a field of a record (`uid` is the
/// localized uid of translated records), as table and overlaid row, in the order of the field.
pub(crate) fn resolve(
    services: &Services,
    table: &str,
    field: &Field,
    uid: i64,
    value: &PhpValue,
) -> Result<Vec<(String, Record)>, Error> {
    if services.context.workspace.id != 0 {
        return Err(Error::unsupported(
            "relations of the Record API in workspaces (RelationHandler)",
        ));
    }
    let items = relation_items(services, table, &field.configuration, uid, value)?;
    let mut grouped: IndexMap<String, Vec<i64>> = IndexMap::new();
    for item in &items {
        grouped.entry(item.table.clone()).or_default().push(item.id);
    }
    let mut rows: IndexMap<String, Vec<Record>> = IndexMap::new();
    for (table, uids) in grouped {
        rows.insert(table.clone(), greedy_rows(services, &table, &uids)?);
    }
    let mut sorted = Vec::new();
    for item in items {
        let row = rows.get(&item.table).and_then(|rows| {
            rows.iter()
                .find(|row| row.get("uid").map_or(0, typo3_page::Field::as_int) == item.id)
        });
        if let Some(row) = row {
            sorted.push((item.table, row.clone()));
        }
    }
    Ok(sorted)
}

/// `RelationHandler::initializeForField()` and `start()`: the items of the field.
fn relation_items(
    services: &Services,
    table: &str,
    config: &PhpArray,
    uid: i64,
    value: &PhpValue,
) -> Result<Vec<Item>, Error> {
    let tca = &services.tca;
    let kind = config_string(config, "type");
    let list = match value {
        PhpValue::Array(values) => values
            .values()
            .map(crate::bridge::php_string)
            .collect::<Vec<_>>()
            .join(","),
        other => crate::bridge::php_string(other),
    };
    let allowed = if config.get(&Key::from("allowed")).is_some() {
        config_string(config, "allowed")
    } else {
        config_string(config, "foreign_table")
    };
    let tables: Vec<String> = if allowed.trim() == "*" {
        tca.table_names()
    } else {
        typo3_core::php::trim_explode(",", &allowed, true)
            .into_iter()
            .map(str::to_string)
            .collect()
    };
    let tables: Vec<String> = tables.into_iter().filter(|t| tca.has(t)).collect();
    let mut unique_tables: Vec<String> = Vec::new();
    for table in tables {
        if !unique_tables.contains(&table) {
            unique_tables.push(table);
        }
    }
    if unique_tables.is_empty() {
        return Ok(Vec::new());
    }
    let mm = config_string(config, "MM");
    if config.get(&Key::from("MM_table_where")).is_some_and(PhpValue::to_bool) {
        return Err(Error::unsupported("MM_table_where in the Record API"));
    }
    if !mm.is_empty() {
        let items = if uid != 0 {
            read_mm(services, table, config, &mm, uid, &unique_tables, &kind)?
        } else {
            read_list(&list, &unique_tables)
        };
        return purge_versioned(services, items);
    }
    if uid != 0 && !config_string(config, "foreign_field").is_empty() {
        return read_foreign_field(services, table, config, uid, &unique_tables[0]);
    }
    if !config_string(config, "foreign_default_sortby").is_empty() {
        return Err(Error::unsupported(
            "foreign_default_sortby of relations in the Record API",
        ));
    }
    Ok(read_list(&list, &unique_tables))
}

/// `readList()`: "uid" or "table_uid" entries; with a second table, negative uids belong to it.
fn read_list(list: &str, tables: &[String]) -> Vec<Item> {
    let mut items = Vec::new();
    if list.trim().is_empty() {
        return items;
    }
    let second = tables.get(1);
    for entry in typo3_core::php::trim_explode(",", list, false) {
        let (id, table) = match entry.rfind('_') {
            Some(position) => (&entry[position + 1..], entry[..position].trim()),
            None => (entry, ""),
        };
        if !crate::utility::str_is_integer(id) {
            continue;
        }
        let id = crate::php::string_to_int(id);
        let table = if !table.is_empty() {
            table.to_string()
        } else if second.is_some() && id < 0 {
            second.cloned().unwrap_or_default()
        } else {
            tables[0].clone()
        };
        if id != 0 && tables.contains(&table) {
            let id = if second.is_some() { id.abs() } else { id };
            items.push(Item { table, id });
        }
    }
    items
}

/// `readMM()`.
fn read_mm(
    services: &Services,
    current_table: &str,
    config: &PhpArray,
    mm: &str,
    uid: i64,
    tables: &[String],
    kind: &str,
) -> Result<Vec<Item>, Error> {
    let tca = &services.tca;
    let foreign = config
        .get(&Key::from("MM_opposite_field"))
        .is_some_and(PhpValue::to_bool);
    let mut query = QueryBuilder::new(&services.connection, tca, Restrictions::default());
    query.select(&["*"]).from(mm, None);
    let (local_field, foreign_field, sorting) = if foreign {
        ("uid_foreign", "uid_local", "sorting_foreign")
    } else {
        ("uid_local", "uid_foreign", "sorting")
    };
    let mut opposite_table = None;
    if foreign {
        let allowed = if kind == "group" {
            config_string(config, "allowed")
        } else {
            config_string(config, "foreign_table")
        };
        let opposite = typo3_core::php::trim_explode(",", &allowed, false)
            .first()
            .map(|table| table.to_string())
            .unwrap_or_default();
        let opposite_field = config_string(config, "MM_opposite_field");
        let multi_table = tca
            .columns(&opposite)
            .and_then(|columns| columns.get(&opposite_field))
            .and_then(|column| column.get("config"))
            .filter(|config| config.get("type").and_then(|t| t.as_str()) == Some("group"))
            .and_then(|config| config.get("allowed").and_then(|a| a.as_str()))
            .and_then(|allowed| {
                let names: Vec<String> = if allowed.trim() == "*" {
                    tca.table_names()
                } else {
                    typo3_core::php::trim_explode(",", allowed, true)
                        .into_iter()
                        .map(str::to_string)
                        .collect()
                };
                (allowed.trim() == "*" || names.len() > 1)
                    .then(|| names.first().cloned().unwrap_or_default())
            });
        if let Some(first) = multi_table {
            let current = query.create_named_parameter(current_table);
            let condition = if current_table == first {
                let empty = query.create_named_parameter("");
                let expr = query.expr();
                expr.or(vec![
                    expr.eq("tablenames", &current),
                    expr.eq("tablenames", &empty),
                ])
            } else {
                query.expr().eq("tablenames", &current)
            };
            query.and_where(condition);
        }
        opposite_table = Some(opposite);
    }
    if let Some(PhpValue::Array(matches)) = config.get(&Key::from("MM_match_fields")) {
        for (column, value) in matches.iter() {
            let parameter = query.create_named_parameter(crate::bridge::php_string(value));
            let condition = query
                .expr()
                .eq(&crate::instance::key_string(column), &parameter);
            query.and_where(condition);
        }
    }
    let parameter = query.create_named_parameter(uid);
    let condition = query.expr().eq(local_field, &parameter);
    query.and_where(condition);
    query.order_by(sorting, Order::Asc);
    query.order_by(foreign_field, Order::Asc);
    let mut items = Vec::new();
    for row in query.fetch_all().map_err(database_error)? {
        let table = match &opposite_table {
            Some(table) => table.clone(),
            None => match row.get("tablenames") {
                Some(typo3_database::Value::Text(name))
                    if !name.is_empty() && tables.contains(name) =>
                {
                    name.clone()
                }
                _ => tables[0].clone(),
            },
        };
        let id = row.get(foreign_field).map_or(0, |value| value.as_int());
        if (id != 0 || table == "pages") && !table.is_empty() && tables.contains(&table) {
            items.push(Item { table, id });
        }
    }
    Ok(items)
}

/// `readForeignField()` in the live workspace: the children of the parent, sorted.
fn read_foreign_field(
    services: &Services,
    table: &str,
    config: &PhpArray,
    uid: i64,
    foreign_table: &str,
) -> Result<Vec<Item>, Error> {
    let tca = &services.tca;
    let mut restrictions = Restrictions::default();
    restrictions.add(Restriction::Deleted);
    if tca.is_workspace_aware(foreign_table) {
        restrictions.add(Restriction::Workspace {
            workspace_id: 0,
            include_all_versioned_records: false,
        });
    }
    let mut query = QueryBuilder::new(&services.connection, tca, restrictions);
    let parent = query.create_named_parameter(uid);
    let mut conditions = vec![
        query
            .expr()
            .eq(&config_string(config, "foreign_field"), &parent),
    ];
    let table_field = config_string(config, "foreign_table_field");
    if !table_field.is_empty() {
        let parameter = query.create_named_parameter(table);
        conditions.push(query.expr().eq(&table_field, &parameter));
    }
    if let Some(PhpValue::Array(matches)) = config.get(&Key::from("foreign_match_fields")) {
        for (column, value) in matches.iter() {
            let parameter = query.create_named_parameter(crate::bridge::php_string(value));
            conditions.push(
                query
                    .expr()
                    .eq(&crate::instance::key_string(column), &parameter),
            );
        }
    }
    let condition = query.expr().and(conditions);
    query
        .select(&["uid"])
        .from(foreign_table, None)
        .and_where(condition);
    let sorting = [
        config_string(config, "foreign_sortby"),
        config_string(config, "foreign_default_sortby"),
    ]
    .into_iter()
    .find(|sorting| !sorting.is_empty())
    .or_else(|| {
        let ctrl = tca.ctrl(foreign_table)?;
        ctrl.get("sortby")
            .or_else(|| ctrl.get("default_sortby"))
            .and_then(|value| value.as_str())
            .map(str::to_string)
    })
    .unwrap_or_default();
    for part in sorting.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let mut words = part.split_whitespace();
        let column = words.next().unwrap_or_default();
        let order = if words.next().is_some_and(|w| w.eq_ignore_ascii_case("desc")) {
            Order::Desc
        } else {
            Order::Asc
        };
        query.order_by(column, order);
    }
    Ok(query
        .fetch_all()
        .map_err(database_error)?
        .iter()
        .map(|row| Item {
            table: foreign_table.to_string(),
            id: row.get("uid").map_or(0, |uid| uid.as_int()),
        })
        .collect())
}

/// `purgeItemArray()` in the live workspace: items that are workspace versions are left out.
fn purge_versioned(services: &Services, items: Vec<Item>) -> Result<Vec<Item>, Error> {
    let tca = &services.tca;
    let mut versions: Vec<(String, i64)> = Vec::new();
    let mut tables: Vec<&str> = Vec::new();
    for item in &items {
        if !tables.contains(&item.table.as_str()) {
            tables.push(&item.table);
        }
    }
    for table in tables {
        if !tca.is_workspace_aware(table) {
            continue;
        }
        let ids: Vec<i64> = items
            .iter()
            .filter(|item| item.table == table)
            .map(|item| item.id)
            .collect();
        let mut query = QueryBuilder::new(&services.connection, tca, Restrictions::default());
        let placeholders = query.create_named_parameter_array(ids);
        let zero = query.create_named_parameter(0);
        let expr = query.expr();
        let conditions = vec![
            expr.in_list("uid", &placeholders),
            expr.neq("t3ver_wsid", &zero),
        ];
        query.select(&["uid"]).from(table, None);
        for condition in conditions {
            query.and_where(condition);
        }
        for row in query.fetch_all().map_err(database_error)? {
            versions.push((
                table.to_string(),
                row.get("uid").map_or(0, |uid| uid.as_int()),
            ));
        }
    }
    Ok(items
        .into_iter()
        .filter(|item| !versions.contains(&(item.table.clone(), item.id)))
        .collect())
}

/// `GreedyDatabaseBackend::getRows()`: the rows of the uids with the frontend restrictions of
/// the context, overlaid and access checked, in the order of the uids.
fn greedy_rows(services: &Services, table: &str, uids: &[i64]) -> Result<Vec<Record>, Error> {
    let mut unique = Vec::new();
    for uid in uids {
        if !unique.contains(uid) {
            unique.push(*uid);
        }
    }
    let visibility = &services.context.visibility;
    let restrictions = Restrictions::frontend_container(
        services.context.date.access_time(),
        0,
        services.context.frontend_user.group_ids.clone(),
        typo3_database::Visibility {
            include_hidden_pages: visibility.include_hidden_pages,
            include_hidden_content: visibility.include_hidden_content,
            include_scheduled_records: visibility.include_scheduled_records,
        },
    );
    let mut query = QueryBuilder::new(&services.connection, &services.tca, restrictions);
    let placeholders = query.create_named_parameter_array(unique.iter().copied());
    let condition = query.expr().in_list("uid", &placeholders);
    query.select(&["*"]).from(table, None).and_where(condition);
    let rows = query.fetch_all().map_err(database_error)?;
    let repository: PageRepository<'_> = services.page_repository();
    let mut result = Vec::new();
    for uid in unique {
        let Some(row) = rows
            .iter()
            .find(|row| row.get("uid").map_or(0, |value| value.as_int()) == uid)
        else {
            continue;
        };
        let mut record = Some(typo3_page::from_row(row.clone()));
        repository
            .version_ol(table, &mut record, false, false)
            .map_err(page_error)?;
        let Some(record) = record else {
            continue;
        };
        let Some(record) = repository
            .get_language_overlay(table, record, None)
            .map_err(page_error)?
        else {
            continue;
        };
        if !repository.record_access_granted(table, &record) {
            continue;
        }
        result.push(record);
    }
    Ok(result)
}
