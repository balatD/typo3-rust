//! `ReferenceIndex::updateRefIndexTable()` for `sys_file`, as `FileIndexRepository` calls it:
//! the relations of its inline fields with a foreign field (the metadata records).

use typo3_database::{Order, Restriction};
use typo3_php::Value;

use crate::values::{self, int_at, string_at};
use crate::{Error, Fal};

const HASH_VERSION: u64 = 1;

type Relation = Vec<(&'static str, Value)>;

/// Field, foreign table, foreign field and sorting field of an inline field.
type InlineField = (String, String, String, Option<String>);

/// The inline fields with a foreign field of a table, with the foreign table and field and the
/// sorting (`foreign_sortby`, `sortby` or `default_sortby` of the foreign table).
fn inline_fields(fal: &Fal, table: &str) -> Result<Vec<InlineField>, Error> {
    let mut fields = Vec::new();
    let Some(columns) = fal.tca.columns(table) else {
        return Ok(fields);
    };
    for (name, column) in columns {
        let Some(config) = column.get("config") else {
            continue;
        };
        let kind = config
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        let foreign_table = config
            .get("foreign_table")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        let is_reference = kind == "group"
            || (["select", "category", "inline", "file"].contains(&kind)
                && !foreign_table.is_empty());
        if !is_reference {
            continue;
        }
        let foreign_field = config
            .get("foreign_field")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        if kind != "inline"
            || foreign_field.is_empty()
            || config.get("MM").is_some()
            || config.get("foreign_match_fields").is_some()
        {
            return Err(Error::unsupported(format!(
                "the reference index of {table}.{name}"
            )));
        }
        let ctrl = fal.tca.ctrl(foreign_table);
        let sorting = config
            .get("foreign_sortby")
            .or_else(|| config.get("foreign_default_sortby"))
            .or_else(|| ctrl.and_then(|ctrl| ctrl.get("sortby")))
            .or_else(|| ctrl.and_then(|ctrl| ctrl.get("default_sortby")))
            .and_then(|v| v.as_str())
            .filter(|v| !v.is_empty())
            .map(str::to_string);
        fields.push((
            name.clone(),
            foreign_table.to_string(),
            foreign_field.to_string(),
            sorting,
        ));
    }
    Ok(fields)
}

/// `updateRefIndexTable($table, $uid)` in the live workspace.
pub fn update_ref_index_table(fal: &Fal, table: &str, uid: i64) -> Result<(), Error> {
    let fields = inline_fields(fal, table)?;
    if uid < 1 || fields.is_empty() {
        return Ok(());
    }
    let mut current = current_hashes(fal, table, uid)?;
    let mut query = fal.query_with(&[Restriction::Deleted]);
    let parameter = query.create_named_parameter(uid);
    let condition = query.expr().eq("uid", &parameter);
    query.select(&["*"]).from(table, None).and_where(condition);
    let Some(record) = query.fetch_one()?.map(|row| fal.row(&row)) else {
        return remove_hashes(fal, &current);
    };
    let enable = |table: &str, key: &str| -> Option<String> {
        fal.tca
            .ctrl(table)
            .and_then(|ctrl| ctrl.get("enablecolumns"))
            .and_then(|columns| columns.get(key))
            .and_then(|field| field.as_str())
            .map(str::to_string)
    };
    let ref_fields = |table: &str, record: &typo3_php::Array| -> (i64, i64, i64) {
        let hidden = enable(table, "disabled").map_or(0, |field| int_at(record, &field));
        let starttime = enable(table, "starttime").map_or(0, |field| int_at(record, &field));
        let endtime = match enable(table, "endtime").map(|field| int_at(record, &field)) {
            Some(value) if value != 0 => value,
            _ => 2147483647,
        };
        (hidden, starttime, endtime)
    };
    let own = ref_fields(table, &record);
    let mut relations: Vec<Relation> = Vec::new();
    for (field, foreign_table, foreign_field, sorting) in fields {
        let mut children = fal.query_with(&[
            Restriction::Deleted,
            Restriction::Workspace {
                workspace_id: 0,
                include_all_versioned_records: false,
            },
        ]);
        let parameter = children.create_named_parameter(uid);
        let condition = children.expr().eq(&foreign_field, &parameter);
        children
            .select(&["uid"])
            .from(&foreign_table, None)
            .and_where(condition);
        for part in sorting
            .as_deref()
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty())
        {
            let mut words = part.split_whitespace();
            let column = words.next().unwrap_or_default();
            let order = if words
                .next()
                .is_some_and(|word| word.eq_ignore_ascii_case("desc"))
            {
                Order::Desc
            } else {
                Order::Asc
            };
            children.order_by(column, order);
        }
        let uids: Vec<i64> = children
            .fetch_all()?
            .iter()
            .map(|row| int_at(&fal.row(row), "uid"))
            .collect();
        let workspace_aware = fal.tca.is_workspace_aware(&foreign_table);
        let mut details = Vec::new();
        if !uids.is_empty() {
            let mut columns = vec!["uid".to_string()];
            for key in ["disabled", "starttime", "endtime"] {
                if let Some(column) = enable(&foreign_table, key) {
                    columns.push(column);
                }
            }
            if workspace_aware {
                columns.push("t3ver_state".into());
            }
            if columns.len() > 1 {
                let mut query = fal.query_with(&[]);
                let parameters = query.create_named_parameter_array(uids.iter().copied());
                let condition = query.expr().in_list("uid", &parameters);
                let columns: Vec<&str> = columns.iter().map(String::as_str).collect();
                query
                    .select(&columns)
                    .from(&foreign_table, None)
                    .and_where(condition)
                    .order_by("uid", Order::Asc);
                details = query.fetch_all()?.iter().map(|row| fal.row(row)).collect();
            }
        }
        for (sorting, child) in uids.iter().enumerate() {
            let detail = details
                .iter()
                .find(|row| int_at(row, "uid") == *child)
                .cloned()
                .unwrap_or_default();
            let reference = ref_fields(&foreign_table, &detail);
            relations.push(vec![
                ("tablename", Value::from(table)),
                ("recuid", Value::Int(uid)),
                ("field", Value::from(field.as_str())),
                ("hidden", Value::Int(own.0)),
                ("starttime", Value::Int(own.1)),
                ("endtime", Value::Int(own.2)),
                ("t3ver_state", Value::Int(int_at(&record, "t3ver_state"))),
                ("flexpointer", Value::from("")),
                ("softref_key", Value::from("")),
                ("softref_id", Value::from("")),
                ("sorting", Value::Int(sorting as i64)),
                ("workspace", Value::Int(0)),
                ("ref_table", Value::from(foreign_table.as_str())),
                ("ref_uid", Value::Int(*child)),
                (
                    "ref_field",
                    Value::from(string_at(&detail, "fieldname").as_str()),
                ),
                ("ref_hidden", Value::Int(reference.0)),
                ("ref_starttime", Value::Int(reference.1)),
                ("ref_endtime", Value::Int(reference.2)),
                (
                    "ref_t3ver_state",
                    Value::Int(int_at(&detail, "t3ver_state")),
                ),
                (
                    "ref_sorting",
                    Value::Int(int_at(&detail, "sorting_foreign")),
                ),
                ("ref_string", Value::from("")),
            ]);
        }
    }
    let mut to_insert = Vec::new();
    for mut relation in relations {
        let joined = relation
            .iter()
            .map(|(_, value)| values::string(value))
            .collect::<Vec<_>>()
            .join(",");
        let hash = format!(
            "{:032x}",
            xxhash_rust::xxh3::xxh3_128_with_seed(joined.as_bytes(), HASH_VERSION)
        );
        if let Some(position) = current.iter().position(|existing| *existing == hash) {
            current.remove(position);
        } else {
            relation.push(("hash", Value::from(hash)));
            to_insert.push(relation);
        }
    }
    if !to_insert.is_empty() {
        let connection = fal.connection;
        let columns: Vec<&str> = to_insert[0].iter().map(|(column, _)| *column).collect();
        let chunk_size = ((999 / columns.len()) / 2).max(1);
        for chunk in to_insert.chunks(chunk_size) {
            let mut parameters = Vec::new();
            let mut tuples = Vec::new();
            for row in chunk {
                let mut placeholders = Vec::new();
                for (column, value) in row {
                    let name = format!(":p{}", parameters.len());
                    placeholders.push(name.clone());
                    parameters.push((
                        name,
                        connection.database_value("sys_refindex", column, &values::to_db(value))?,
                    ));
                }
                tuples.push(format!("({})", placeholders.join(", ")));
            }
            let sql = format!(
                "INSERT INTO {} ({}) VALUES {}",
                connection.quote_identifier("sys_refindex"),
                columns
                    .iter()
                    .map(|column| connection.quote_identifier(column))
                    .collect::<Vec<_>>()
                    .join(", "),
                tuples.join(", ")
            );
            if connection.execute_statement(&sql, &parameters).is_err() {
                break;
            }
        }
    }
    remove_hashes(fal, &current)
}

fn current_hashes(fal: &Fal, table: &str, uid: i64) -> Result<Vec<String>, Error> {
    let mut query = fal.query_with(&[]);
    let table_parameter = query.create_named_parameter(table);
    let uid_parameter = query.create_named_parameter(uid);
    let workspace_parameter = query.create_named_parameter(0);
    let expr = query.expr();
    let condition = expr.and(vec![
        expr.eq("tablename", &table_parameter),
        expr.eq("recuid", &uid_parameter),
        expr.eq("workspace", &workspace_parameter),
    ]);
    query
        .select(&["hash"])
        .from("sys_refindex", None)
        .and_where(condition);
    let mut hashes = Vec::new();
    for row in query.fetch_all()? {
        let hash = string_at(&fal.row(&row), "hash");
        if !hashes.contains(&hash) {
            hashes.push(hash);
        }
    }
    Ok(hashes)
}

fn remove_hashes(fal: &Fal, hashes: &[String]) -> Result<(), Error> {
    for chunk in hashes.chunks(989) {
        let mut query = fal.query_with(&[]);
        let placeholders = query.create_named_parameter_array(chunk.iter().map(String::as_str));
        let condition = query.expr().in_list("hash", &placeholders);
        query.delete("sys_refindex").and_where(condition);
        query.execute_statement()?;
    }
    Ok(())
}
