//! Port of `Utility\RootlineUtility::get()`.
//!
//! The persistent rootline cache is dropped. Of the runtime cache only the record cache
//! matters within one `get()`: records resolved once are reused, also by the nested
//! instances created for mount points, so it is kept for the duration of a `get()`.

use std::cell::RefCell;
use std::collections::HashMap;

use indexmap::IndexMap;
use serde_json::{Map, Value as JsonValue};
use typo3_core::Tca;
use typo3_core::tca::php_bool;
use typo3_database::{Connection, QueryBuilder, Restriction, Restrictions, Value};

use crate::Error;
use crate::context::{Context, Globals};
use crate::record::{Field, Record, from_row, int};
use crate::repository::{PageRepository, VersionState};

/// Guard against rootlines that never reach the tree root.
const MAX_CTE_TRAVERSAL_LEVELS: i64 = 100;

const MOVE_POINTER: i64 = 4;
const NEW_PLACEHOLDER: i64 = 1;
const DELETE_PLACEHOLDER: i64 = 2;

/// Records resolved during one `get()`, by uid and mount point parameter.
type RecordCache = RefCell<HashMap<(i64, String), Record>>;

/// `RootlineUtility` for a page, a mount point parameter (`MP`) and a context.
pub struct RootlineUtility<'a> {
    connection: &'a Connection,
    tca: &'a Tca,
    context: Context,
    globals: Globals,
    repository: PageRepository<'a>,
    page_uid: i64,
    mount_point_parameter: String,
    parsed_mount_point_parameters: IndexMap<i64, i64>,
    workspace_uid: i64,
}

impl<'a> RootlineUtility<'a> {
    /// Fails with `MountPointsDisabledException` (1343462896) for a mount point parameter
    /// when mount points are disabled.
    pub fn new(
        uid: i64,
        mount_point_parameter: &str,
        connection: &'a Connection,
        tca: &'a Tca,
        context: Context,
        globals: Globals,
    ) -> Result<Self, Error> {
        let mount_point_parameter = sanitize_mount_point_parameter(mount_point_parameter);
        let mut parsed_mount_point_parameters = IndexMap::new();
        if !mount_point_parameter.is_empty() {
            if !globals.enable_mount_pids {
                return Err(Error::new(
                    1343462896,
                    "Mount-Point Pages are disabled for this installation. Cannot resolve a Rootline for a page with Mount-Points",
                ));
            }
            for mount_point in typo3_core::php::trim_explode(",", &mount_point_parameter, false) {
                let mut parts = mount_point
                    .split('-')
                    .map(|part| Value::Text(part.into()).as_int());
                let mounted_page = parts.next().unwrap_or(0);
                let mount_page = parts.next().unwrap_or(0);
                parsed_mount_point_parameters.insert(mounted_page, mount_page);
            }
        }
        let mut utility = Self {
            connection,
            tca,
            repository: PageRepository::new(connection, tca, context.clone(), globals),
            workspace_uid: context.workspace.id,
            context,
            globals,
            page_uid: uid,
            mount_point_parameter,
            parsed_mount_point_parameters,
        };
        utility.page_uid = utility.resolve_page_id(uid)?;
        Ok(utility)
    }

    /// `get()`: the rootline from the page up to the tree root (excluding uid 0). The PHP
    /// array is keyed from the root (0) up, iterated from the page down; the vector holds
    /// the records in that iteration order.
    pub fn get(&self) -> Result<Vec<Record>, Error> {
        self.rootline(&RecordCache::default())
    }

    fn rootline(&self, cache: &RecordCache) -> Result<Vec<Record>, Error> {
        if self.page_uid == 0 {
            return Ok(Vec::new());
        }
        let mut parsed = self.parsed_mount_point_parameters.clone();
        let page_id = self.page_uid;
        let mut page = self.record_array(page_id, cache)?;
        let mut parent_page_id = int(&page, "pid");
        if let Some(&mount_point_uid) = parsed.get(&page_id) {
            let mount_point = self.record_array(mount_point_uid, cache)?;
            page = self.process_mounted_page(page, &mount_point)?;
            parent_page_id = int(&mount_point, "pid");
            parsed.shift_remove(&page_id);
        }
        let mut rootline = self.rootline_records(parent_page_id, &parsed, cache)?;
        rootline.push(page);
        if let Some(first) = rootline.first()
            && first.get("pid") != Some(&Field::Int(0))
        {
            return Err(Error::new(
                1721913589,
                format!("Broken rootline. Could not resolve full rootline for uid {page_id}."),
            ));
        }
        rootline.reverse();
        Ok(rootline)
    }

    /// `getRecordArray()`.
    fn record_array(&self, uid: i64, cache: &RecordCache) -> Result<Record, Error> {
        let key = (uid, self.mount_point_parameter.clone());
        if let Some(record) = cache.borrow().get(&key) {
            return Ok(record.clone());
        }
        let Some(row) = self.workspace_resolved_page_record(uid)? else {
            return Err(Error::new(
                1343464101,
                format!("Broken rootline. Could not resolve page with uid {uid}."),
            ));
        };
        let record = self.enrich_page_record(row, uid)?;
        cache.borrow_mut().insert(key, record.clone());
        Ok(record)
    }

    /// `processMountedPage()`.
    fn process_mounted_page(
        &self,
        mounted_page: Record,
        mount_point: &Record,
    ) -> Result<Record, Error> {
        let mount_pid = mount_point.get("mount_pid").cloned().unwrap_or(Field::Null);
        let uid = mounted_page.get("uid").cloned().unwrap_or(Field::Null);
        if mount_pid.as_int() != uid.as_int() {
            return Err(Error::new(
                1343464100,
                format!(
                    "Broken rootline. Mountpoint parameter does not match the actual rootline. mount_pid ({}) does not match page uid ({}).",
                    mount_pid.as_string(),
                    uid.as_string()
                ),
            ));
        }
        let field = |name: &str| mount_point.get(name).cloned().unwrap_or(Field::Null);
        let mount_uid = field("uid");
        let mut page = if field("mount_pid_ol").is_truthy() {
            let mut page = mounted_page;
            page.insert("_MOUNT_OL".into(), Field::Bool(true));
            page.insert(
                "_MOUNT_PAGE".into(),
                Field::Array(Record::from([
                    ("uid".to_string(), mount_uid.clone()),
                    ("pid".to_string(), field("pid")),
                    ("title".to_string(), field("title")),
                ])),
            );
            page
        } else {
            mount_point.clone()
        };
        page.insert("_MOUNTED_FROM".into(), Field::Int(self.page_uid));
        page.insert(
            "_MP_PARAM".into(),
            Field::Text(format!("{}-{}", self.page_uid, mount_uid.as_string())),
        );
        Ok(page)
    }

    /// `resolvePageId()`: in a workspace, a move pointer stands for the moved page.
    fn resolve_page_id(&self, page_id: i64) -> Result<i64, Error> {
        if page_id == 0 || self.workspace_uid == 0 {
            return Ok(page_id);
        }
        let mut query = self.query(deleted_restriction_only());
        let uid = query.create_named_parameter(page_id);
        let condition = query.expr().eq("uid", uid);
        query
            .select(&["uid", "t3ver_oid", "t3ver_state"])
            .from("pages", None)
            .and_where(condition);
        let Some(page) = query.fetch_one()?.map(from_row) else {
            return Ok(page_id);
        };
        if VersionState::of(int(&page, "t3ver_state")) != Some(VersionState::MovePointer) {
            return Ok(page_id);
        }
        let mut query = self.query(deleted_restriction_only());
        let workspace = query.create_named_parameter(self.workspace_uid);
        let state = query.create_named_parameter(MOVE_POINTER);
        let live = query.create_named_parameter(int(&page, "t3ver_oid"));
        let expression = query.expr();
        query
            .select(&["uid"])
            .from("pages", None)
            .set_max_results(1)
            .and_where(expression.and(vec![
                expression.eq("t3ver_wsid", workspace),
                expression.eq("t3ver_state", state),
                expression.eq("t3ver_oid", live),
            ]));
        let move_pointer = query.fetch_one_value()?.map_or(0, |value| value.as_int());
        Ok(if move_pointer != 0 {
            move_pointer
        } else {
            page_id
        })
    }

    fn query(&self, restrictions: Restrictions) -> QueryBuilder<'a> {
        QueryBuilder::new(self.connection, self.tca, restrictions)
    }

    /// `getRootlineRecords()`: the ancestors from the given page up, resolved in one
    /// recursive query, returned root first.
    fn rootline_records(
        &self,
        page_id: i64,
        parsed: &IndexMap<i64, i64>,
        cache: &RecordCache,
    ) -> Result<Vec<Record>, Error> {
        if page_id == 0 {
            return Ok(Vec::new());
        }
        let columns = self.connection.table_column_names("pages")?;
        let mut cte = self.query(Restrictions::default());
        let initial = self.initial_query(&mut cte, page_id)?;
        let traversal = self.traversal_query(&mut cte)?;
        let cte_fields: Vec<String> = [
            "uid",
            "pid",
            "_ORIG_pid",
            "_ORIG_uid",
            "__CTE_JOIN_UID__",
            "__CTE_LEVEL__",
            "__CTE_PATH__",
            "__CTE_IS_CYCLE__",
        ]
        .iter()
        .map(|field| cte.quote_identifier(field))
        .collect();
        let mut selected = vec!["cte.uid".to_string()];
        selected.extend(
            columns
                .iter()
                .filter(|column| *column != "uid")
                .map(|column| format!("finalpages.{column}")),
        );
        selected.extend(
            [
                "cte._ORIG_uid",
                "cte._ORIG_pid",
                "cte.__CTE_PATH__",
                "cte.__CTE_IS_CYCLE__",
                "cte.__CTE_LEVEL__",
            ]
            .map(str::to_string),
        );
        let selected: Vec<&str> = selected.iter().map(String::as_str).collect();
        let join = cte.expr().eq(
            "finalpages.uid",
            cte.quote_identifier("cte.__CTE_JOIN_UID__"),
        );
        cte.with_recursive("cte", false, &initial, &traversal, &cte_fields)
            .select(&selected)
            .from("cte", None)
            .order_by("cte.__CTE_LEVEL__", typo3_database::Order::Asc)
            .order_by("cte.uid", typo3_database::Order::Asc)
            .inner_join("pages", "finalpages", join);

        let mut records = Vec::new();
        for row in cte.fetch_all()? {
            let record = from_row(row);
            let cycling = record.get("__CTE_IS_CYCLE__").is_some_and(Field::is_truthy);
            let level = int(&record, "__CTE_LEVEL__");
            let record_id = int(&record, "uid");
            let record_pid = int(&record, "pid");
            let record = clean_workspace_resolved_page_record(record);
            if cycling {
                return Err(Error::new(
                    1343464103,
                    format!(
                        "Circular connection in rootline for page with uid {} found. Check your mountpoint configuration and page data with pid value pointing to a sub page.",
                        self.page_uid
                    ),
                ));
            }
            if level >= MAX_CTE_TRAVERSAL_LEVELS && record_pid != 0 {
                return Err(Error::new(
                    1722118090,
                    format!(
                        "Broken rootline. Could not resolve full rootline for uid {page_id}. Reached max traversal level {MAX_CTE_TRAVERSAL_LEVELS} without ending on pid 0."
                    ),
                ));
            }
            if parsed.contains_key(&record_id) {
                let nested = RootlineUtility::new(
                    record_id,
                    &self.mount_point_parameter,
                    self.connection,
                    self.tca,
                    self.context.clone(),
                    self.globals,
                )?;
                records.extend(nested.rootline(cache)?);
                break;
            }
            let key = (record_id, self.mount_point_parameter.clone());
            let cached = cache.borrow().get(&key).cloned();
            let record = match cached {
                Some(cached) => cached,
                None => {
                    let record = self.enrich_page_record(record, record_id)?;
                    cache.borrow_mut().insert(key, record.clone());
                    record
                }
            };
            records.push(record);
        }
        records.reverse();
        Ok(records)
    }

    /// `createInitialQueryBuilder()`: the page itself, workspace resolved. Parameters are
    /// bound to `cte`.
    fn initial_query(&self, cte: &mut QueryBuilder, page_id: i64) -> Result<String, Error> {
        let expr = cte.expr();
        let q = |identifier: &str| self.connection.quote_identifier(identifier);
        let mut initial = self.query(deleted_restriction_only());
        if self.workspace_uid == 0 {
            let uid = cte.create_named_parameter(page_id);
            let live = cte.create_named_parameter(0);
            initial
                .select_literal(vec![
                    q("uid"),
                    q("pid"),
                    expr.alias("null", "_ORIG_pid"),
                    expr.alias("null", "_ORIG_uid"),
                    expr.alias(&q("uid"), "__CTE_JOIN_UID__"),
                    expr.cast_int("1", "__CTE_LEVEL__"),
                    expr.cast_text(&q("uid"), "__CTE_PATH__"),
                    expr.cast_int("0 <> 0", "__CTE_IS_CYCLE__"),
                ])
                .from("pages", None)
                .and_where(expr.and(vec![expr.eq("uid", uid), expr.eq("t3ver_wsid", live)]));
            return Ok(initial.get_sql()?);
        }
        let aliases = WorkspaceAliases::new(self.connection, "");
        let mut select = vec![q("live.uid"), q("workspace_resolved.pid")];
        select.extend(aliases.orig_fields(cte));
        select.push(aliases.join_uid_field(cte));
        select.push(expr.cast_int("1", "__CTE_LEVEL__"));
        select.push(expr.cast_text(&q("live.uid"), "__CTE_PATH__"));
        select.push(expr.cast_int("0 <> 0", "__CTE_IS_CYCLE__"));
        initial.select_literal(select).from("pages", Some("source"));
        aliases.join(&mut initial, cte, self.workspace_uid);
        let uid = cte.create_named_parameter(page_id);
        let workspaces = cte.create_named_parameter_array([0, self.workspace_uid]);
        let not_deleted = aliases.not_deleted_in_workspace(cte);
        initial.and_where(expr.and(vec![
            expr.eq("source.uid", uid),
            expr.in_list("source.t3ver_wsid", &workspaces),
            not_deleted,
        ]));
        Ok(initial.get_sql()?)
    }

    /// `createTraversalQueryBuilder()`: the parent of each CTE row, workspace resolved.
    fn traversal_query(&self, cte: &mut QueryBuilder) -> Result<String, Error> {
        let expr = cte.expr();
        let q = |identifier: &str| self.connection.quote_identifier(identifier);
        let level = |c: &str| {
            expr.cast_int(
                &format!(
                    "({} + 1)",
                    expr.cast_int(&q(&format!("{c}.__CTE_LEVEL__")), "")
                ),
                "__CTE_LEVEL__",
            )
        };
        let path = |c: &str, uid: &str| {
            expr.cast_text(
                &expr.concat(&[
                    expr.trim_trailing(&format!("{c}.__CTE_PATH__"), " "),
                    expr.literal(","),
                    q(uid),
                ]),
                "__CTE_PATH__",
            )
        };
        let cycle = |c: &str, uid: &str| {
            let in_path = expr
                .in_set_column(&format!("{c}.__CTE_PATH__"), &q(uid))
                .expect("a column name");
            expr.alias(
                &format!("{} <> 0", expr.cast_int(&format!("({in_path})"), "")),
                "__CTE_IS_CYCLE__",
            )
        };
        let mut traversal = self.query(deleted_restriction_only());
        if self.workspace_uid == 0 {
            let live = cte.create_named_parameter(0);
            let not_cycling = cte.create_named_parameter(0);
            let root = cte.create_named_parameter(0);
            let max_level = cte.create_named_parameter(MAX_CTE_TRAVERSAL_LEVELS);
            traversal
                .select_literal(vec![
                    q("p.uid"),
                    q("p.pid"),
                    expr.alias("null", "_ORIG_pid"),
                    expr.alias("null", "_ORIG_uid"),
                    expr.alias(&q("p.uid"), "__CTE_JOIN_UID__"),
                    level("c"),
                    path("c", "p.uid"),
                    cycle("c", "p.uid"),
                ])
                .from("cte", Some("c"))
                .inner_join(
                    "pages",
                    "p",
                    expr.and(vec![
                        expr.eq("p.uid", q("c.pid")),
                        expr.eq("p.t3ver_wsid", live),
                        expr.neq("c.uid", q("p.uid")),
                    ]),
                )
                .and_where(expr.and(vec![
                    expr.eq("c.__CTE_IS_CYCLE__", not_cycling),
                    expr.neq("c.pid", root),
                    expr.lt("c.__CTE_LEVEL__", max_level),
                ]));
            return Ok(traversal.get_sql()?);
        }
        let aliases = WorkspaceAliases::new(self.connection, "traversal_");
        let mut select = vec![
            q("traversal_live.uid"),
            q("traversal_workspace_resolved.pid"),
        ];
        select.extend(aliases.orig_fields(cte));
        select.push(aliases.join_uid_field(cte));
        select.push(level("traversal_c"));
        select.push(path("traversal_c", "traversal_live.uid"));
        select.push(cycle("traversal_c", "traversal_live.uid"));
        let workspaces = cte.create_named_parameter_array([0, self.workspace_uid]);
        traversal
            .select_literal(select)
            .from("cte", Some("traversal_c"))
            .inner_join(
                "pages",
                "traversal_source",
                expr.and(vec![
                    expr.eq("traversal_source.uid", q("traversal_c.pid")),
                    expr.in_list("traversal_source.t3ver_wsid", &workspaces),
                ]),
            );
        aliases.join(&mut traversal, cte, self.workspace_uid);
        let not_cycling = cte.create_named_parameter(0);
        let root = cte.create_named_parameter(0);
        let max_level = cte.create_named_parameter(MAX_CTE_TRAVERSAL_LEVELS);
        let not_deleted = aliases.not_deleted_in_workspace(cte);
        traversal.and_where(expr.and(vec![
            expr.eq("traversal_c.__CTE_IS_CYCLE__", not_cycling),
            expr.neq("traversal_c.pid", root),
            expr.lt("traversal_c.__CTE_LEVEL__", max_level),
            not_deleted,
        ]));
        Ok(traversal.get_sql()?)
    }

    /// `getWorkspaceResolvedPageRecord()`: the page with its workspace version merged in.
    fn workspace_resolved_page_record(&self, page_id: i64) -> Result<Option<Record>, Error> {
        let mut query = self.query(deleted_restriction_only());
        if self.workspace_uid == 0 {
            let uid = query.create_named_parameter(page_id);
            let live = query.create_named_parameter(0);
            let expression = query.expr();
            query
                .select(&["*"])
                .from("pages", None)
                .and_where(expression.and(vec![
                    expression.eq("uid", uid),
                    expression.eq("t3ver_wsid", live),
                ]));
            return Ok(query.fetch_one()?.map(from_row));
        }
        // Upstream binds to the same builder; the port keeps the parameters apart.
        let mut parameters = self.query(Restrictions::default());
        let columns = self.connection.table_column_names("pages")?;
        let mut select = vec![self.connection.quote_identifier("live.uid")];
        select.extend(
            columns
                .iter()
                .filter(|column| *column != "uid")
                .map(|column| {
                    self.connection
                        .quote_identifier(&format!("workspace_resolved.{column}"))
                }),
        );
        let aliases = WorkspaceAliases::new(self.connection, "");
        select.extend(aliases.orig_fields(&mut parameters));
        query.select_literal(select).from("pages", Some("source"));
        aliases.join(&mut query, &mut parameters, self.workspace_uid);
        let uid = parameters.create_named_parameter(page_id);
        let workspaces = parameters.create_named_parameter_array([0, self.workspace_uid]);
        let not_deleted = aliases.not_deleted_in_workspace(&mut parameters);
        let expression = query.expr();
        query
            .and_where(expression.and(vec![
                expression.eq("source.uid", uid),
                expression.in_list("source.t3ver_wsid", &workspaces),
                not_deleted,
            ]))
            .set_max_results(1);
        let row = self
            .connection
            .fetch_all(&query.get_sql()?, parameters.parameters())?
            .into_iter()
            .next()
            .map(from_row);
        Ok(row.map(clean_workspace_resolved_page_record))
    }

    /// `enrichPageRecordArray()`: language overlay and relation fields.
    fn enrich_page_record(&self, row: Record, page_id: i64) -> Result<Record, Error> {
        let row = self
            .repository
            .get_language_overlay("pages", row, Some(&self.context.language))?
            .unwrap_or_default();
        let uid = match row.get("_LOCALIZED_UID") {
            Some(uid) if *uid != Field::Null => uid.as_int(),
            _ => page_id,
        };
        self.enrich_with_relation_fields(uid, row)
    }

    /// `enrichWithRelationFields()`: MM and foreign field relations as comma separated uids,
    /// read from the reference index.
    fn enrich_with_relation_fields(&self, uid: i64, mut page: Record) -> Result<Record, Error> {
        let mut result: IndexMap<String, Vec<(i64, i64)>> = IndexMap::new();
        let mut local_columns = Vec::new();
        let mut foreign_mapping: Vec<(String, String, String)> = Vec::new();
        if let Some(columns) = self.tca.columns("pages") {
            for (column, definition) in columns {
                let Some(config) = definition
                    .get("config")
                    .and_then(|config| config.as_object())
                else {
                    continue;
                };
                if !column_has_relation_to_resolve(config) {
                    continue;
                }
                result.insert(column.clone(), Vec::new());
                let mm = config_bool(config, "MM");
                let opposite = config_bool(config, "MM_opposite_field");
                let foreign_table = config_bool(config, "foreign_table");
                if mm && opposite && foreign_table {
                    foreign_mapping.push((
                        config_string(config, "foreign_table"),
                        config_string(config, "MM_opposite_field"),
                        column.clone(),
                    ));
                } else {
                    local_columns.push(column.clone());
                }
            }
        }
        if local_columns.is_empty() && foreign_mapping.is_empty() {
            return Ok(page);
        }
        let visibility = &self.context.visibility;
        let date = self.context.date.timestamp;
        let reference_uid = match page.get("_ORIG_uid") {
            Some(uid) if *uid != Field::Null => uid.as_int(),
            _ => uid,
        };
        let is_mapped = |table: &str, field: &str, ref_field: &str| {
            foreign_mapping
                .iter()
                .any(|(t, f, c)| t == table && f == field && c == ref_field)
        };
        let text = |row: &typo3_database::Row, field: &str| {
            row.get(field).map(Value::as_string).unwrap_or_default()
        };
        let number =
            |row: &typo3_database::Row, field: &str| row.get(field).map_or(0, Value::as_int);

        let flags = (
            visibility.include_hidden_content,
            visibility.include_scheduled_records,
            date,
        );
        let mut parameters = self.query(Restrictions::default());
        if foreign_mapping.is_empty() {
            let mut query = self.reference_query(
                &mut parameters,
                Side::Local,
                reference_uid,
                &local_columns,
                &foreign_mapping,
                flags,
            );
            query.order_by("sorting", typo3_database::Order::Asc);
            for row in self
                .connection
                .fetch_all(&query.get_sql()?, parameters.parameters())?
            {
                let uids = result.entry(text(&row, "field")).or_default();
                let next = uids.len() as i64;
                uids.push((next, number(&row, "ref_uid")));
            }
        } else if local_columns.is_empty() {
            let mut query = self.reference_query(
                &mut parameters,
                Side::Foreign,
                reference_uid,
                &local_columns,
                &foreign_mapping,
                flags,
            );
            query.order_by("ref_sorting", typo3_database::Order::Asc);
            for row in self
                .connection
                .fetch_all(&query.get_sql()?, parameters.parameters())?
            {
                if is_mapped(
                    &text(&row, "tablename"),
                    &text(&row, "field"),
                    &text(&row, "ref_field"),
                ) {
                    let uids = result.entry(text(&row, "ref_field")).or_default();
                    let next = uids.len() as i64;
                    uids.push((next, number(&row, "recuid")));
                }
            }
        } else {
            let local = self.reference_query(
                &mut parameters,
                Side::Both,
                reference_uid,
                &local_columns,
                &foreign_mapping,
                flags,
            );
            let foreign = self.reference_query(
                &mut parameters,
                Side::Foreign,
                reference_uid,
                &local_columns,
                &foreign_mapping,
                flags,
            );
            // SQLite cannot sort the parts of a UNION: rows are sorted per field afterwards.
            let sql = format!("{} UNION ALL {}", local.get_sql()?, foreign.get_sql()?);
            for row in self.connection.fetch_all(&sql, parameters.parameters())? {
                let (column, sorting, uid) = if text(&row, "tablename") == "pages" {
                    (
                        text(&row, "field"),
                        number(&row, "sorting"),
                        number(&row, "ref_uid"),
                    )
                } else if is_mapped(
                    &text(&row, "tablename"),
                    &text(&row, "field"),
                    &text(&row, "ref_field"),
                ) {
                    (
                        text(&row, "ref_field"),
                        number(&row, "ref_sorting"),
                        number(&row, "recuid"),
                    )
                } else {
                    continue;
                };
                let uids = result.entry(column).or_default();
                match uids.iter_mut().find(|(key, _)| *key == sorting) {
                    Some(existing) => existing.1 = uid,
                    None => uids.push((sorting, uid)),
                }
            }
            for uids in result.values_mut() {
                uids.sort_by_key(|&(sorting, _)| sorting);
            }
        }
        for (column, uids) in result {
            let value = uids
                .iter()
                .map(|(_, uid)| uid.to_string())
                .collect::<Vec<_>>()
                .join(",");
            page.insert(column, Field::Text(value));
        }
        Ok(page)
    }

    /// A `sys_refindex` query of `enrichWithRelationFields()`: references from the page
    /// (local) or to the page (foreign). `Side::Both` is the local part of the UNION, which
    /// selects the fields of both.
    fn reference_query(
        &self,
        parameters: &mut QueryBuilder,
        side: Side,
        uid: i64,
        local_columns: &[String],
        foreign_mapping: &[(String, String, String)],
        (include_hidden, include_scheduled, date): (bool, bool, i64),
    ) -> QueryBuilder<'a> {
        let mut query = self.query(Restrictions::default());
        let expr = query.expr();
        let local = side != Side::Foreign;
        let mut conditions = if local {
            let table = parameters.create_named_parameter("pages");
            let uid = parameters.create_named_parameter(uid);
            let fields =
                parameters.create_named_parameter_array(local_columns.iter().map(String::as_str));
            vec![
                expr.eq("tablename", table),
                expr.eq("recuid", uid),
                expr.in_list("field", &fields),
                expr.eq("workspace", self.workspace_uid),
            ]
        } else {
            let table = parameters.create_named_parameter("pages");
            let uid = parameters.create_named_parameter(uid);
            let mut tables: Vec<&str> = Vec::new();
            for (table, _, _) in foreign_mapping {
                if !tables.contains(&table.as_str()) {
                    tables.push(table);
                }
            }
            let tables = parameters.create_named_parameter_array(tables);
            let workspace = parameters.create_named_parameter(self.workspace_uid);
            vec![
                expr.eq("ref_table", table),
                expr.eq("ref_uid", uid),
                expr.in_list("tablename", &tables),
                expr.eq("workspace", workspace),
            ]
        };
        let prefix = if local { "ref_" } else { "" };
        let field = |name: &str| format!("{prefix}{name}");
        conditions.push(expr.neq(&field("t3ver_state"), DELETE_PLACEHOLDER));
        conditions.push(if include_hidden {
            expr.in_list(&field("hidden"), &["0".into(), "1".into()])
        } else {
            expr.eq(&field("hidden"), 0)
        });
        conditions.push(if include_scheduled {
            expr.lte(&field("starttime"), 2147483647)
        } else {
            expr.lt(&field("starttime"), date)
        });
        conditions.push(if include_scheduled {
            expr.gte(&field("endtime"), 0)
        } else {
            expr.gt(&field("endtime"), date)
        });
        let union = side == Side::Both || (side == Side::Foreign && !local_columns.is_empty());
        let fields: &[&str] = match (union, local) {
            (true, _) => &[
                "tablename",
                "field",
                "sorting",
                "recuid",
                "ref_uid",
                "ref_field",
                "ref_sorting",
            ],
            (false, true) => &["tablename", "field", "ref_uid"],
            (false, false) => &["tablename", "field", "recuid", "ref_field"],
        };
        query
            .select(fields)
            .from("sys_refindex", None)
            .and_where(expr.and(conditions));
        query
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Local,
    Foreign,
    Both,
}

/// The aliases of the four joined `pages` tables resolving a workspace version: the
/// source record, its live record (a move pointer points to it), the workspace version and
/// the resolved record. Parameters are bound to a separate builder.
struct WorkspaceAliases<'c> {
    connection: &'c Connection,
    source: String,
    live: String,
    workspace: String,
    resolved: String,
}

impl<'c> WorkspaceAliases<'c> {
    fn new(connection: &'c Connection, prefix: &str) -> Self {
        Self {
            connection,
            source: format!("{prefix}source"),
            live: format!("{prefix}live"),
            workspace: format!("{prefix}workspace"),
            resolved: format!("{prefix}workspace_resolved"),
        }
    }

    fn quote(&self, alias: &str, field: &str) -> String {
        self.connection
            .quote_identifier(&format!("{alias}.{field}"))
    }

    /// `_ORIG_pid` for move pointers and `_ORIG_uid` for versions other than new records.
    fn orig_fields(&self, parameters: &mut QueryBuilder) -> [String; 2] {
        let expr = parameters.expr();
        let state = format!("{}.t3ver_state", self.workspace);
        let move_pointer = parameters.create_named_parameter(MOVE_POINTER);
        let new_placeholder = parameters.create_named_parameter(NEW_PLACEHOLDER);
        [
            expr.if_(
                &expr.and(vec![
                    expr.is_not_null(&state),
                    expr.eq(&state, move_pointer),
                ]),
                &self.quote(&self.live, "pid"),
                "null",
                Some("_ORIG_pid"),
            ),
            expr.if_(
                &expr.and(vec![
                    expr.is_not_null(&state),
                    expr.neq(&state, new_placeholder),
                ]),
                &self.quote(&self.workspace, "uid"),
                "null",
                Some("_ORIG_uid"),
            ),
        ]
    }

    /// `__CTE_JOIN_UID__`: the record whose fields are selected.
    fn join_uid_field(&self, parameters: &mut QueryBuilder) -> String {
        let expr = parameters.expr();
        let state = format!("{}.t3ver_state", self.workspace);
        let new_placeholder = parameters.create_named_parameter(NEW_PLACEHOLDER);
        expr.if_(
            &expr.and(vec![
                expr.is_not_null(&state),
                expr.neq(&state, new_placeholder),
            ]),
            &self.quote(&self.resolved, "uid"),
            &self.quote(&self.live, "uid"),
            Some("__CTE_JOIN_UID__"),
        )
    }

    fn join(&self, query: &mut QueryBuilder, parameters: &mut QueryBuilder, workspace_uid: i64) {
        let expr = parameters.expr();
        let f = |alias: &str, field: &str| format!("{alias}.{field}");
        let positive = parameters.create_named_parameter(0);
        let move_pointer = parameters.create_named_parameter(MOVE_POINTER);
        let live_condition = expr.eq(
            &f(&self.live, "uid"),
            expr.if_(
                &expr.and(vec![
                    expr.gt(&f(&self.source, "t3ver_oid"), positive),
                    expr.eq(&f(&self.source, "t3ver_state"), move_pointer),
                ]),
                &self.quote(&self.source, "t3ver_oid"),
                &self.quote(&self.source, "uid"),
                None,
            ),
        );
        let workspace = parameters.create_named_parameter(workspace_uid);
        let new_placeholder = parameters.create_named_parameter(NEW_PLACEHOLDER);
        let workspace_condition = expr.and(vec![
            expr.eq(&f(&self.workspace, "t3ver_wsid"), workspace),
            expr.or(vec![
                expr.and(vec![
                    expr.eq(&f(&self.workspace, "uid"), self.quote(&self.live, "uid")),
                    expr.eq(&f(&self.workspace, "t3ver_state"), new_placeholder),
                ]),
                expr.eq(
                    &f(&self.workspace, "t3ver_oid"),
                    self.quote(&self.live, "uid"),
                ),
            ]),
        ]);
        let resolved_condition = expr.eq(
            &f(&self.resolved, "uid"),
            expr.if_(
                &expr.is_not_null(&f(&self.workspace, "uid")),
                &self.quote(&self.workspace, "uid"),
                &self.quote(&self.live, "uid"),
                None,
            ),
        );
        query
            .inner_join("pages", &self.live, live_condition)
            .left_join("pages", &self.workspace, workspace_condition)
            .inner_join("pages", &self.resolved, resolved_condition);
    }

    /// Records without workspace version, or whose version is no delete placeholder.
    fn not_deleted_in_workspace(&self, parameters: &mut QueryBuilder) -> String {
        let expr = parameters.expr();
        let uid = format!("{}.uid", self.workspace);
        let delete_placeholder = parameters.create_named_parameter(DELETE_PLACEHOLDER);
        expr.or(vec![
            expr.is_null(&uid),
            expr.and(vec![
                expr.is_not_null(&uid),
                expr.neq(
                    &format!("{}.t3ver_state", self.workspace),
                    delete_placeholder,
                ),
            ]),
        ])
    }
}

fn deleted_restriction_only() -> Restrictions {
    Restrictions {
        restrictions: vec![Restriction::Deleted],
        visibility: None,
    }
}

/// `cleanWorkspaceResolvedPageRecord()`: CTE helper fields go, empty `_ORIG_*` fields too.
fn clean_workspace_resolved_page_record(mut row: Record) -> Record {
    for field in ["__CTE_PATH__", "__CTE_IS_CYCLE__", "__CTE_LEVEL__"] {
        row.shift_remove(field);
    }
    for field in ["_ORIG_uid", "_ORIG_pid"] {
        if row.get(field) == Some(&Field::Null) {
            row.shift_remove(field);
        }
    }
    row
}

/// `sanitizeMountPointParameter()`: only `<int>-<int>` pairs are kept.
fn sanitize_mount_point_parameter(parameter: &str) -> String {
    let parameter = typo3_core::php::trim(parameter);
    if parameter.is_empty() {
        return String::new();
    }
    typo3_core::php::trim_explode(",", parameter, false)
        .into_iter()
        .filter(|mount_point| {
            mount_point.split_once('-').is_some_and(|(a, b)| {
                !a.is_empty()
                    && !b.is_empty()
                    && a.bytes().all(|c| c.is_ascii_digit())
                    && b.bytes().all(|c| c.is_ascii_digit())
            })
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// `columnHasRelationToResolve()`: relations stored in MM tables or foreign fields.
fn column_has_relation_to_resolve(config: &Map<String, JsonValue>) -> bool {
    let kind = config_string(config, "type");
    let has_type = config_bool(config, "type");
    if config_bool(config, "MM")
        && has_type
        && matches!(kind.as_str(), "select" | "inline" | "group")
    {
        return true;
    }
    if config_bool(config, "foreign_field")
        && has_type
        && matches!(kind.as_str(), "inline" | "file")
    {
        return true;
    }
    kind == "category" && config_string(config, "relationship") == "manyToMany"
}

/// `!empty($config[$key])`.
fn config_bool(config: &Map<String, JsonValue>, key: &str) -> bool {
    config.get(key).is_some_and(php_bool)
}

/// `(string)($config[$key] ?? '')` of a scalar.
fn config_string(config: &Map<String, JsonValue>, key: &str) -> String {
    match config.get(key) {
        Some(JsonValue::String(s)) => s.clone(),
        Some(JsonValue::Number(n)) => n.to_string(),
        Some(JsonValue::Bool(true)) => "1".to_string(),
        _ => String::new(),
    }
}
