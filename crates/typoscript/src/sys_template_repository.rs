//! Port of `TypoScript\IncludeTree\SysTemplateRepository::getSysTemplateRowsByRootline()`.

use std::collections::HashMap;

use typo3_core::Tca;
use typo3_database::{
    Connection, Error, Order, QueryBuilder, Restriction, Restrictions, Row, Visibility,
};

use crate::include_tree::SysTemplateRow;

/// The restrictions for `sys_template` (`getSysTemplateQueryRestrictionContainer()`).
fn restrictions(access_time: i64, visibility: Visibility) -> Restrictions {
    let mut restrictions = Restrictions::default_container(access_time);
    if visibility.include_hidden_content {
        restrictions.remove(&Restriction::Hidden);
    }
    if visibility.include_scheduled_records {
        restrictions.remove(&Restriction::StartTime { access_time });
        restrictions.remove(&Restriction::EndTime { access_time });
    }
    restrictions
}

/// The first `sys_template` per rootline page, site root first. `rootline` holds page
/// uids from the current page up to the root.
pub fn rows_by_rootline(
    connection: &Connection,
    tca: &Tca,
    rootline: &[i64],
    access_time: i64,
    visibility: Visibility,
) -> Result<Vec<Row>, Error> {
    rows_by_rootline_with_uid_override(connection, tca, rootline, 0, access_time, visibility)
}

/// `getSysTemplateRowsByRootlineWithUidOverride()`: `template_uid` is the record taken on the
/// first page of the rootline, 0 the first one.
pub fn rows_by_rootline_with_uid_override(
    connection: &Connection,
    tca: &Tca,
    rootline: &[i64],
    template_uid: i64,
    access_time: i64,
    visibility: Visibility,
) -> Result<Vec<Row>, Error> {
    if rootline.is_empty() {
        return Ok(Vec::new());
    }
    let root_first: Vec<i64> = rootline.iter().rev().copied().collect();
    let mut query = QueryBuilder::new(connection, tca, restrictions(access_time, visibility));
    let pids: Vec<String> = root_first.iter().map(|pid| pid.to_string()).collect();
    let condition = query.expr().in_list("sys_template.pid", &pids);
    query
        .select(&["sys_template.*"])
        .from("sys_template", None)
        .and_where(condition)
        .order_by("sys_template.root", Order::Desc)
        .order_by("sys_template.sorting", Order::Asc);
    let mut rows = query.fetch_all()?;
    if template_uid != 0 && rootline[0] != 0 {
        let int = |row: &Row, field: &str| row.get(field).map(|value| value.as_int());
        rows.retain(|row| {
            int(row, "pid") != Some(rootline[0]) || int(row, "uid") == Some(template_uid)
        });
    }
    // Upstream joins the rootline as a value list to sort by depth; a stable sort is equivalent.
    rows.sort_by_key(|row| {
        root_first
            .iter()
            .position(|&pid| Some(&pid) == row.get("pid").map(|v| v.as_int()).as_ref())
    });
    let mut last_pid = None;
    rows.retain(|row| {
        let pid = row.get("pid").map(|v| v.as_int());
        let first = last_pid != pid;
        last_pid = pid;
        first
    });
    Ok(rows)
}

/// All enabled `sys_template` rows by uid, what `basedOn` resolves against.
pub fn enabled_by_uid(
    connection: &Connection,
    tca: &Tca,
    access_time: i64,
    visibility: Visibility,
) -> Result<HashMap<i64, SysTemplateRow>, Error> {
    let mut query = QueryBuilder::new(connection, tca, restrictions(access_time, visibility));
    query.select(&["*"]).from("sys_template", None);
    Ok(query
        .fetch_all()?
        .iter()
        .map(SysTemplateRow::from_row)
        .map(|row| (row.uid, row))
        .collect())
}

impl SysTemplateRow {
    pub fn from_row(row: &Row) -> Self {
        let int = |field: &str| row.get(field).map_or(0, |v| v.as_int());
        let text = |field: &str| row.get(field).map(|v| v.as_string()).unwrap_or_default();
        let nullable = |field: &str| {
            row.get(field)
                .filter(|v| !v.is_null())
                .map(|v| v.as_string())
        };
        Self {
            uid: int("uid"),
            pid: int("pid"),
            title: text("title"),
            root: int("root") != 0,
            clear: int("clear"),
            constants: nullable("constants"),
            config: nullable("config"),
            include_static_file: text("include_static_file"),
            based_on: text("basedOn"),
            include_static_after_based_on: int("includeStaticAfterBasedOn") != 0,
            static_file_mode: int("static_file_mode"),
        }
    }
}
