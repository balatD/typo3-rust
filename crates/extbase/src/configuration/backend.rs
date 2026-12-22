//! `BackendConfigurationManager`. The TypoScript of the page comes from the host.

use typo3_database::{Order, QueryBuilder, Restriction, Restrictions};
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

use super::{Plugin, extbase_configuration, merge, resolve_storage_pid};
use crate::{Error, Extbase, Result};

pub(super) fn configuration(extbase: &Extbase, plugin: &Plugin<'_>) -> Result<Array> {
    let services = extbase.services();
    let setup = services.typoscript_setup()?;
    let mut framework = extbase_configuration(&setup);
    let storage_pid = framework.at(&["persistence", "storagePid"]);
    if storage_pid.is_none_or(Value::is_null) {
        framework.set_at(
            &["persistence", "storagePid"],
            current_page_id(&services.request()),
        );
    }
    let (mut configuration, ..) = plugin.typoscript(&setup, "module.");
    configuration.insert("controllerConfiguration", Array::new());
    merge(&mut framework, &configuration);
    resolve_storage_pid(extbase, &mut framework, |pids, depth| {
        recursive_pids(extbase, pids, depth)
    })?;
    Ok(framework)
}

/// `getCurrentPageId()`: the page id in the "id" parameter of a backend request, 0 without one.
pub fn current_page_id(request: &typo3_fluid_typo3::Request) -> i64 {
    let isset = |array: &Array| array.at(&["id"]).filter(|id| !id.is_null()).cloned();
    let id = request
        .parsed_body
        .as_ref()
        .and_then(isset)
        .or_else(|| isset(&request.query_params));
    let id = match id {
        Some(Value::Int(id)) => id,
        Some(Value::String(id)) => {
            let int = typo3_fluid_typo3::php::to_int(&Value::String(id.clone()));
            if int.to_string().as_bytes() == id {
                int
            } else {
                0
            }
        }
        _ => 0,
    };
    id.max(0)
}

/// `getRecursiveStoragePids()`: only pages the user may see.
fn recursive_pids(extbase: &Extbase, pids: &[i64], depth: i64) -> Result<Vec<i64>> {
    if depth <= 0 {
        return Ok(pids.to_vec());
    }
    let clause = extbase.services().page_show_clause()?;
    let mut all: Vec<i64> = Vec::new();
    for pid in pids {
        let pid = pid.abs();
        let mut found = vec![pid];
        children(extbase, pid, depth, &clause, &mut found)?;
        for pid in found {
            if !all.contains(&pid) {
                all.push(pid);
            }
        }
    }
    Ok(all)
}

/// `getPageChildrenRecursive()`.
fn children(
    extbase: &Extbase,
    pid: i64,
    depth: i64,
    clause: &str,
    found: &mut Vec<i64>,
) -> Result<()> {
    if pid == 0 || depth <= 0 {
        return Ok(());
    }
    let (connection, tca) = (extbase.services().connection(), extbase.services().tca());
    let mut restrictions = Restrictions::default();
    restrictions.add(Restriction::Deleted);
    let mut query = QueryBuilder::new(&connection, &tca, restrictions);
    let parent = query.create_named_parameter(pid);
    let language = query.create_named_parameter(0);
    let (parent, language) = (
        query.expr().eq("pid", &parent),
        query.expr().eq("sys_language_uid", &language),
    );
    query
        .select(&["uid"])
        .from("pages", None)
        .and_where(parent)
        .and_where(language)
        .and_where(clause.trim().to_owned())
        .order_by("uid", Order::Asc);
    let rows = query
        .fetch_all()
        .map_err(|error| Error::new("Doctrine\\DBAL\\Exception", 0, error.message))?;
    for row in rows {
        if let Some(typo3_database::Value::Int(uid)) = row.get("uid") {
            found.push(*uid);
            children(extbase, *uid, depth - 1, clause, found)?;
        }
    }
    Ok(())
}
