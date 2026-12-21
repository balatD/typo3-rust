//! `FileRepository`: files by uid and the file references of a record field.

use std::rc::Rc;

use typo3_database::{Order, Restriction, Restrictions, Visibility};
use typo3_php::{Array, Value};

use crate::file::File;
use crate::file_reference::FileReference;
use crate::values::{self, int_at};
use crate::{Error, Fal, class, factory};

/// `VersionState::MOVE_POINTER`.
const MOVE_POINTER: i64 = 4;

fn frontend_restrictions(fal: &Fal) -> Restrictions {
    let workspace = fal.aspects.borrow().workspace;
    Restrictions::frontend_container(
        fal.access_time(),
        workspace,
        fal.frontend_user_groups.clone(),
        Visibility::default(),
    )
}

/// `findByUid()`.
pub fn find_by_uid(fal: &Fal, uid: i64) -> Result<Rc<File>, Error> {
    let mut query = if fal.is_frontend_request() {
        typo3_database::QueryBuilder::new(fal.connection, fal.tca, frontend_restrictions(fal))
    } else {
        fal.query()
    };
    let parameter = query.create_named_parameter(uid);
    let condition = query.expr().eq("uid", &parameter);
    query
        .select(&["*"])
        .from("sys_file", None)
        .and_where(condition);
    let row = query.fetch_one()?.map(|row| fal.row(&row)).ok_or_else(|| {
        Error::exception(
            class::RUNTIME,
            1314354065,
            format!("Could not find row with UID \"{uid}\" in table \"sys_file\""),
        )
    })?;
    factory::get_file_object(fal, int_at(&row, "uid"), Some(row))
}

/// `resolveFileReferenceConfiguration()`: the configuration of a field with references, the
/// conventional one of a file field otherwise (flex form fields).
fn reference_configuration(
    fal: &Fal,
    table: &str,
    field: &str,
) -> Result<serde_json::Value, Error> {
    if !fal.tca.has(table) {
        return Err(Error::exception(
            "TYPO3\\CMS\\Core\\Schema\\Exception\\UndefinedSchemaException",
            1661540376,
            format!("No TCA schema exists for the name \"{table}\"."),
        ));
    }
    if let Some(config) = fal
        .tca
        .columns(table)
        .and_then(|columns| columns.get(field))
        .and_then(|column| column.get("config"))
        && config.get("foreign_table").and_then(|v| v.as_str()) == Some("sys_file_reference")
    {
        return Ok(config.clone());
    }
    Ok(serde_json::json!({
        "type": "inline",
        "foreign_table": "sys_file_reference",
        "foreign_field": "uid_foreign",
        "foreign_sortby": "sorting_foreign",
        "foreign_table_field": "tablenames",
        "foreign_match_fields": {"fieldname": field},
    }))
}

/// `findByRelation()`: the references of a record field, sorted by `sorting_foreign`.
pub fn find_by_relation(
    fal: &Fal,
    table: &str,
    field: &str,
    uid: i64,
    workspace: Option<i64>,
) -> Result<Vec<Rc<FileReference>>, Error> {
    let mut reference_uids: Vec<i64> = Vec::new();
    if fal.is_frontend_request() {
        let mut query =
            typo3_database::QueryBuilder::new(fal.connection, fal.tca, frontend_restrictions(fal));
        let foreign = query.create_named_parameter(uid);
        let table_parameter = query.create_named_parameter(table);
        let field_parameter = query.create_named_parameter(field);
        let expr = query.expr();
        let condition = expr.and(vec![
            expr.eq("uid_foreign", &foreign),
            expr.eq("tablenames", &table_parameter),
            expr.eq("fieldname", &field_parameter),
        ]);
        query
            .select(&["uid", "t3ver_state"])
            .from("sys_file_reference", None)
            .and_where(condition)
            .order_by("sorting_foreign", Order::Asc);
        for row in query.fetch_all()? {
            let row = fal.row(&row);
            if int_at(&row, "t3ver_state") == MOVE_POINTER {
                continue;
            }
            reference_uids.push(int_at(&row, "uid"));
        }
    } else {
        let workspace = workspace.unwrap_or_else(|| fal.aspects.borrow().workspace);
        let config = reference_configuration(fal, table, field)?;
        if workspace != 0 {
            return Err(Error::unsupported(
                "file references of records in workspaces (RelationHandler)",
            ));
        }
        reference_uids = read_foreign_field(fal, table, uid, &config)?;
    }
    let mut references = Vec::new();
    for reference_uid in reference_uids {
        match factory::get_file_reference_object(fal, reference_uid, None, false) {
            Ok(reference) => references.push(reference),
            Err(error) if error.is(class::RESOURCE_DOES_NOT_EXIST) => {}
            Err(error) => return Err(error),
        }
    }
    references.sort_by_key(|reference| {
        values::int(
            &reference
                .reference_property("sorting_foreign")
                .unwrap_or(Value::Null),
        )
    });
    Ok(references)
}

/// `RelationHandler::readForeignField()` of a field with a foreign field in the live workspace:
/// the uids of the children, sorted.
fn read_foreign_field(
    fal: &Fal,
    table: &str,
    uid: i64,
    config: &serde_json::Value,
) -> Result<Vec<i64>, Error> {
    let string = |key: &str| {
        config
            .get(key)
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string()
    };
    let foreign_table = string("foreign_table");
    let foreign_field = string("foreign_field");
    if config.get("MM").is_some() || config.get("symmetric_field").is_some() {
        return Err(Error::unsupported(
            "file references by MM or symmetric relations (RelationHandler)",
        ));
    }
    let mut restrictions = vec![Restriction::Deleted];
    if fal.tca.is_workspace_aware(&foreign_table) {
        restrictions.push(Restriction::Workspace {
            workspace_id: 0,
            include_all_versioned_records: false,
        });
    }
    let mut query = fal.query_with(&restrictions);
    let parent = query.create_named_parameter(uid);
    let mut conditions = vec![query.expr().eq(&foreign_field, &parent)];
    let table_field = string("foreign_table_field");
    if !table_field.is_empty() {
        let parameter = query.create_named_parameter(table);
        conditions.push(query.expr().eq(&table_field, &parameter));
    }
    if let Some(serde_json::Value::Object(matches)) = config.get("foreign_match_fields") {
        for (column, value) in matches {
            let value = match value {
                serde_json::Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            let parameter = query.create_named_parameter(value);
            conditions.push(query.expr().eq(column, &parameter));
        }
    }
    let condition = query.expr().and(conditions);
    query
        .select(&["uid"])
        .from(&foreign_table, None)
        .and_where(condition);
    let sorting = ["foreign_sortby", "foreign_default_sortby"]
        .iter()
        .find_map(|key| {
            config
                .get(*key)
                .and_then(|v| v.as_str())
                .filter(|v| !v.is_empty())
                .map(str::to_string)
        })
        .or_else(|| {
            let ctrl = fal.tca.ctrl(&foreign_table)?;
            ctrl.get("sortby")
                .or_else(|| ctrl.get("default_sortby"))
                .and_then(|v| v.as_str())
                .map(str::to_string)
        })
        .unwrap_or_default();
    for part in sorting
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
        query.order_by(column, order);
    }
    Ok(query
        .fetch_all()?
        .iter()
        .map(|row| int_at(&fal.row(row), "uid"))
        .collect())
}

/// The row of a reference uid list as array (for callers that need the raw rows).
pub fn reference_rows(references: &[Rc<FileReference>]) -> Vec<Array> {
    references
        .iter()
        .map(|reference| reference.reference_properties())
        .collect()
}
