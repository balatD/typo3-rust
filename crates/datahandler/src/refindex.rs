//! `Database\ReferenceIndex::updateRefIndexTable()` and the `ReferenceIndexUpdater` registry the
//! DataHandler fills during a run and processes at the end of the outermost instance.

use indexmap::IndexMap;
use typo3_php::{Array, Value};

use crate::Error;
use crate::context::Ctx;
use crate::php::{self, get, int_at, string_at};
use crate::relation::{Item, RelationHandler};
use crate::schema::{RelationshipType, Schema};

/// `ReferenceIndex::HASH_VERSION`, the seed of the row hash.
const HASH_VERSION: u64 = 1;

/// `ReferenceIndexUpdater`: registered updates by workspace and table, in registration order.
#[derive(Debug, Default)]
pub struct ReferenceIndexUpdater {
    update: IndexMap<i64, IndexMap<String, Vec<i64>>>,
    update_to_item: IndexMap<i64, IndexMap<String, Vec<(i64, i64)>>>,
    drop: IndexMap<i64, IndexMap<String, Vec<i64>>>,
    workspace_aware: IndexMap<String, bool>,
}

impl ReferenceIndexUpdater {
    /// Tells which tables are workspace aware, for updates registered in a workspace.
    pub fn set_workspace_aware(&mut self, table: &str, aware: bool) {
        self.workspace_aware.insert(table.to_string(), aware);
    }

    fn live_unless_aware(&self, table: &str, workspace: i64) -> i64 {
        if workspace != 0 && !self.workspace_aware.get(table).copied().unwrap_or(false) {
            0
        } else {
            workspace
        }
    }

    /// `registerForUpdate()`.
    pub fn register_for_update(&mut self, table: &str, uid: i64, workspace: i64) {
        let workspace = self.live_unless_aware(table, workspace);
        let uids = self
            .update
            .entry(workspace)
            .or_default()
            .entry(table.to_string())
            .or_default();
        if !uids.contains(&uid) {
            uids.push(uid);
        }
    }

    /// `registerUpdateForReferencesToItem()`.
    pub fn register_update_for_references_to_item(
        &mut self,
        table: &str,
        uid: i64,
        workspace: i64,
        target_workspace: Option<i64>,
    ) {
        let workspace = self.live_unless_aware(table, workspace);
        let target = target_workspace.unwrap_or(workspace);
        let items = self
            .update_to_item
            .entry(workspace)
            .or_default()
            .entry(table.to_string())
            .or_default();
        if !items.contains(&(uid, target)) {
            items.push((uid, target));
        }
    }

    /// `registerForDrop()`.
    pub fn register_for_drop(&mut self, table: &str, uid: i64, workspace: i64) {
        let workspace = self.live_unless_aware(table, workspace);
        let uids = self
            .drop
            .entry(workspace)
            .or_default()
            .entry(table.to_string())
            .or_default();
        if !uids.contains(&uid) {
            uids.push(uid);
        }
    }
}

/// `ReferenceIndexUpdater::update()`.
pub fn update(ctx: &Ctx<'_>) -> Result<(), Error> {
    let to_item = std::mem::take(&mut ctx.refindex.borrow_mut().update_to_item);
    for (workspace, tables) in to_item {
        for (table, items) in tables {
            for (uid, target) in items {
                let mut query = ctx.db.query_unrestricted();
                let table_parameter = query.create_named_parameter(table.as_str());
                let uid_parameter = query.create_named_parameter(uid);
                let workspace_parameter = query.create_named_parameter(workspace);
                let expr = query.expr();
                let condition = expr.and(vec![
                    expr.eq("ref_table", &table_parameter),
                    expr.eq("ref_uid", &uid_parameter),
                    expr.eq("workspace", &workspace_parameter),
                ]);
                query
                    .select(&["tablename", "recuid"])
                    .from("sys_refindex", None)
                    .and_where(condition);
                for row in ctx.db.fetch_all(&query)? {
                    ctx.refindex.borrow_mut().register_for_update(
                        &string_at(&row, "tablename"),
                        int_at(&row, "recuid"),
                        target,
                    );
                }
            }
        }
    }
    let drops = std::mem::take(&mut ctx.refindex.borrow_mut().drop);
    for (workspace, tables) in drops {
        for (table, uids) in tables {
            for uid in uids {
                let mut query = ctx.db.query_unrestricted();
                let workspace_parameter = query.create_named_parameter(workspace);
                let table_a = query.create_named_parameter(table.as_str());
                let uid_a = query.create_named_parameter(uid);
                let table_b = query.create_named_parameter(table.as_str());
                let uid_b = query.create_named_parameter(uid);
                let expr = query.expr();
                let condition = expr.and(vec![
                    expr.eq("workspace", &workspace_parameter),
                    expr.or(vec![
                        expr.and(vec![
                            expr.eq("tablename", &table_a),
                            expr.eq("recuid", &uid_a),
                        ]),
                        expr.and(vec![
                            expr.eq("ref_table", &table_b),
                            expr.eq("ref_uid", &uid_b),
                        ]),
                    ]),
                ]);
                query.delete("sys_refindex").and_where(condition);
                query.execute_statement()?;
            }
        }
    }
    let updates = std::mem::take(&mut ctx.refindex.borrow_mut().update);
    for (workspace, tables) in updates {
        for (table, uids) in tables {
            for uid in uids {
                update_ref_index_table(ctx, &table, uid, workspace)?;
            }
        }
    }
    Ok(())
}

/// A row of `sys_refindex`, in column order of the hash.
type Relation = Vec<(&'static str, Value)>;

/// `ReferenceIndex::updateRefIndexTable()`.
pub fn update_ref_index_table(
    ctx: &Ctx<'_>,
    table: &str,
    uid: i64,
    workspace: i64,
) -> Result<(), Error> {
    let Some(schema) = ctx.db.schema(table).cloned() else {
        return Ok(());
    };
    if uid < 1 || relation_fields(&schema).is_empty() {
        return Ok(());
    }
    let record = ctx.db.record(table, uid)?;
    let mut current = current_relation_hashes(ctx, table, uid, workspace)?;
    let Some(record) = record else {
        remove_relation_hashes(ctx, &current)?;
        return Ok(());
    };
    let relations = compile_rows(ctx, &schema, &record, workspace)?;
    let mut to_insert: Vec<Relation> = Vec::new();
    for mut relation in relations {
        let joined = relation
            .iter()
            .map(|(_, value)| php::string(value))
            .collect::<Vec<_>>()
            .join(",");
        let hash = format!(
            "{:032x}",
            xxhash_rust::xxh3::xxh3_128_with_seed(joined.as_bytes(), HASH_VERSION)
        );
        if let Some(index) = current.iter().position(|existing| *existing == hash) {
            current.remove(index);
        } else {
            relation.push(("hash", Value::from(hash)));
            to_insert.push(relation);
        }
    }
    if !to_insert.is_empty() {
        let columns: Vec<&str> = to_insert[0].iter().map(|(column, _)| *column).collect();
        let chunk_size = (999 / columns.len()) / 2;
        for chunk in to_insert.chunks(chunk_size.max(1)) {
            if bulk_insert(ctx, &columns, chunk).is_err() {
                break;
            }
        }
    }
    remove_relation_hashes(ctx, &current)
}

/// `BulkInsertQuery` of one chunk: a single INSERT with one row per relation.
fn bulk_insert(ctx: &Ctx<'_>, columns: &[&str], rows: &[Relation]) -> Result<(), Error> {
    let connection = ctx.db.connection;
    let mut parameters = Vec::new();
    let mut tuples = Vec::new();
    for row in rows {
        let mut placeholders = Vec::new();
        for (column, value) in row {
            let name = format!(":p{}", parameters.len());
            placeholders.push(name.clone());
            parameters.push((
                name,
                connection.database_value("sys_refindex", column, &php::to_db(value))?,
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
    connection.execute_statement(&sql, &parameters)?;
    Ok(())
}

fn current_relation_hashes(
    ctx: &Ctx<'_>,
    table: &str,
    uid: i64,
    workspace: i64,
) -> Result<Vec<String>, Error> {
    let mut query = ctx.db.query_unrestricted();
    let table_parameter = query.create_named_parameter(table);
    let uid_parameter = query.create_named_parameter(uid);
    let workspace_parameter = query.create_named_parameter(workspace);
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
    for row in ctx.db.fetch_all(&query)? {
        let hash = string_at(&row, "hash");
        if !hashes.contains(&hash) {
            hashes.push(hash);
        }
    }
    Ok(hashes)
}

fn remove_relation_hashes(ctx: &Ctx<'_>, hashes: &[String]) -> Result<(), Error> {
    if hashes.is_empty() {
        return Ok(());
    }
    for chunk in hashes.chunks(989) {
        let mut query = ctx.db.query_unrestricted();
        let placeholders = query.create_named_parameter_array(chunk.iter().map(String::as_str));
        let condition = query.expr().in_list("hash", &placeholders);
        query.delete("sys_refindex").and_where(condition);
        query.execute_statement()?;
    }
    Ok(())
}

/// `isDbReferenceField()`.
fn is_db_reference_field(config: &Array) -> bool {
    let field_type = string_at(config, "type");
    field_type == "group"
        || (["select", "category", "inline", "file"].contains(&field_type.as_str())
            && !php::empty(get(config, "foreign_table")))
}

/// `getTableRelationFields()`.
fn relation_fields(schema: &Schema) -> Vec<String> {
    schema
        .fields()
        .filter(|field| {
            is_db_reference_field(&field.config)
                || field.is_type(&["flex"])
                || field.soft_reference_keys().is_some()
        })
        .map(|field| field.name.clone())
        .collect()
}

/// `getRelationsFromRelationField()`.
pub(crate) fn relations_from_relation_field(
    ctx: &Ctx<'_>,
    table: &str,
    value: &Value,
    config: &Array,
    uid: i64,
    workspace: i64,
) -> Result<Vec<Item>, Error> {
    if config.is_empty() {
        return Ok(Vec::new());
    }
    let field_type = string_at(config, "type");
    let foreign_table = string_at(config, "foreign_table");
    if (field_type == "inline" || field_type == "file")
        && !foreign_table.is_empty()
        && php::empty(get(config, "MM"))
    {
        let mut handler = RelationHandler::without_updater(ctx, workspace);
        handler.set_use_live_reference_ids(false);
        handler.start(
            &php::string(value),
            &foreign_table,
            "",
            &Value::Int(uid),
            table,
            config,
        )?;
        return Ok(handler.item_array);
    }
    if is_db_reference_field(config) {
        let allowed = if field_type == "group" {
            string_at(config, "allowed")
        } else {
            foreign_table
        };
        if php::bool_at(config, "MM_opposite_field") {
            return Ok(Vec::new());
        }
        let mut handler = RelationHandler::without_updater(ctx, workspace);
        handler.start(
            &php::string(value),
            &allowed,
            &string_at(config, "MM"),
            &Value::Int(uid),
            table,
            config,
        )?;
        if workspace > 0 && !php::empty(get(config, "MM")) {
            return Err(Error::unsupported(
                "reference index of MM relations in workspaces",
            ));
        }
        return Ok(handler.item_array);
    }
    Ok(Vec::new())
}

/// Soft reference elements by parser key.
type SoftReferences = Vec<(String, Vec<(String, crate::softref::Element)>)>;

/// The relations of a field: database relations, flex form relations and soft references.
#[derive(Default)]
struct FieldRelations {
    items: Vec<Item>,
    flex_db: Vec<(String, Vec<Item>)>,
    flex_softrefs: Vec<(String, SoftReferences)>,
    softrefs: SoftReferences,
}

/// `getRelations()`.
fn relations(
    ctx: &Ctx<'_>,
    schema: &Schema,
    record: &Array,
    workspace: i64,
) -> Result<Vec<(String, FieldRelations)>, Error> {
    let mut result: Vec<(String, FieldRelations)> = Vec::new();
    let uid = int_at(record, "uid");
    for field_name in relation_fields(schema) {
        let Some(field) = schema.field(&field_name) else {
            continue;
        };
        let value = get(record, &field_name).cloned().unwrap_or(Value::Null);
        let mut relations = FieldRelations::default();
        let mut has = false;
        let items = relations_from_relation_field(
            ctx,
            &schema.name,
            &value,
            &field.config,
            uid,
            workspace,
        )?;
        if !items.is_empty() {
            relations.items = items;
            has = true;
        }
        if field.is_type(&["flex"]) && matches!(&value, Value::String(s) if !s.is_empty()) {
            let (db, softrefs) = crate::flexform::reference_index_relations(
                ctx,
                &schema.name,
                &field_name,
                record,
                workspace,
            )?;
            if !db.is_empty() || !softrefs.is_empty() {
                relations = FieldRelations {
                    flex_db: db,
                    flex_softrefs: softrefs,
                    ..FieldRelations::default()
                };
                has = true;
            }
        }
        if !php::string(&value).is_empty()
            && let Some(keys) = field.soft_reference_keys()
        {
            let mut content = php::string(&value);
            for (key, parameters) in crate::softref::parsers(&keys.join(",")) {
                if let Some(parsed) = crate::softref::parse_with_parameters(
                    ctx,
                    &key,
                    &parameters,
                    &schema.name,
                    &field_name,
                    uid,
                    &content,
                    "",
                )? {
                    relations.softrefs.push((key.clone(), parsed.elements));
                    if let Some(new_content) = parsed.content {
                        content = new_content;
                    }
                    has = true;
                }
            }
        }
        if has {
            result.push((field_name, relations));
        }
    }
    Ok(result)
}

fn ref_fields(ctx: &Ctx<'_>, table: &str, record: &Array) -> (i64, i64, i64) {
    let Some(schema) = ctx.db.schema(table) else {
        return (0, 0, 2147483647);
    };
    let enable = |key: &str| php::path(&schema.ctrl, &["enablecolumns", key]).map(php::string);
    let hidden = enable("disabled").map_or(0, |field| int_at(record, &field));
    let starttime = enable("starttime").map_or(0, |field| int_at(record, &field));
    let endtime = match enable("endtime") {
        Some(field) => {
            let value = int_at(record, &field);
            if value == 0 { 2147483647 } else { value }
        }
        None => 2147483647,
    };
    (hidden, starttime, endtime)
}

/// `compileReferenceIndexRowsForRecord()`.
fn compile_rows(
    ctx: &Ctx<'_>,
    schema: &Schema,
    record: &Array,
    workspace: i64,
) -> Result<Vec<Relation>, Error> {
    let table = schema.name.as_str();
    let (hidden, starttime, endtime) = ref_fields(ctx, table, record);
    let t3ver_state = int_at(record, "t3ver_state");
    let uid = int_at(record, "uid");
    let row = |field: &str,
               flexpointer: &str,
               softref_key: &str,
               softref_id: &str,
               sorting: i64,
               ref_table: &str,
               ref_uid: i64,
               ref_field: &str,
               reference: (i64, i64, i64),
               ref_t3ver_state: i64,
               ref_sorting: i64,
               ref_string: &str|
     -> Relation {
        vec![
            ("tablename", Value::from(table)),
            ("recuid", Value::Int(uid)),
            ("field", Value::from(field)),
            ("hidden", Value::Int(hidden)),
            ("starttime", Value::Int(starttime)),
            ("endtime", Value::Int(endtime)),
            ("t3ver_state", Value::Int(t3ver_state)),
            ("flexpointer", Value::from(flexpointer)),
            ("softref_key", Value::from(softref_key)),
            ("softref_id", Value::from(softref_id)),
            ("sorting", Value::Int(sorting)),
            ("workspace", Value::Int(workspace)),
            ("ref_table", Value::from(ref_table)),
            ("ref_uid", Value::Int(ref_uid)),
            ("ref_field", Value::from(ref_field)),
            ("ref_hidden", Value::Int(reference.0)),
            ("ref_starttime", Value::Int(reference.1)),
            ("ref_endtime", Value::Int(reference.2)),
            ("ref_t3ver_state", Value::Int(ref_t3ver_state)),
            ("ref_sorting", Value::Int(ref_sorting)),
            ("ref_string", Value::from(ref_string)),
        ]
    };
    let mut rows = Vec::new();
    for (field_name, mut relations) in relations(ctx, schema, record, workspace)? {
        let Some(field) = schema.field(&field_name) else {
            continue;
        };
        if schema.is_workspace_aware()
            && php::isset(get(record, "t3ver_wsid"))
            && int_at(record, "t3ver_wsid") != workspace
        {
            if !field.is_relational() || field.relationship_type() != RelationshipType::ManyToMany {
                continue;
            }
            relations.softrefs.clear();
        }
        if !relations.items.is_empty() {
            let mut items: Vec<(Item, Array)> = relations
                .items
                .iter()
                .map(|item| (item.clone(), Array::new()))
                .collect();
            if field.is_type(&["inline", "file"])
                && field.is_relational()
                && field.relationship_type().is_singular()
            {
                enrich_inline(ctx, &mut items)?;
            }
            if field.is_type(&["inline", "group", "select"])
                && field.is_relational()
                && field.relationship_type() == RelationshipType::ManyToMany
            {
                items = enrich_many_to_many(ctx, items)?;
            }
            for (sorting, (item, details)) in items.iter().enumerate() {
                let mut ref_record = details.clone();
                for (key, value) in &item.extra {
                    ref_record.insert(key.as_str(), value.clone());
                }
                let reference = ref_fields(ctx, &item.table, &ref_record);
                rows.push(row(
                    &field_name,
                    "",
                    "",
                    "",
                    sorting as i64,
                    &item.table,
                    item.id_int(),
                    &string_at(&ref_record, "fieldname"),
                    reference,
                    int_at(&ref_record, "t3ver_state"),
                    int_at(&ref_record, "sorting_foreign"),
                    "",
                ));
            }
        }
        for (key, elements) in &relations.softrefs {
            for (id, element) in elements {
                if let Some(relation) = softref_row(ctx, element)? {
                    let (ref_table, ref_uid, ref_string, reference, ref_state) = relation;
                    rows.push(row(
                        &field_name,
                        "",
                        key,
                        id,
                        0,
                        &ref_table,
                        ref_uid,
                        "",
                        reference,
                        ref_state,
                        0,
                        &ref_string,
                    ));
                }
            }
        }
        for (pointer, items) in &relations.flex_db {
            for (sorting, item) in items.iter().enumerate() {
                let field = item
                    .extra
                    .iter()
                    .find(|(key, _)| key == "fieldname")
                    .map(|(_, value)| php::string(value))
                    .unwrap_or_default();
                rows.push(row(
                    &field_name,
                    pointer,
                    "",
                    "",
                    sorting as i64,
                    &item.table,
                    item.id_int(),
                    &field,
                    (0, 0, 2147483647),
                    0,
                    0,
                    "",
                ));
            }
        }
        for (pointer, keys) in &relations.flex_softrefs {
            for (key, elements) in keys {
                for (id, element) in elements {
                    if let Some(relation) = softref_row(ctx, element)? {
                        let (ref_table, ref_uid, ref_string, reference, ref_state) = relation;
                        rows.push(row(
                            &field_name,
                            pointer,
                            key,
                            id,
                            0,
                            &ref_table,
                            ref_uid,
                            "",
                            reference,
                            ref_state,
                            0,
                            &ref_string,
                        ));
                    }
                }
            }
        }
    }
    Ok(rows)
}

type SoftrefRow = (String, i64, String, (i64, i64, i64), i64);

/// The referenced table, uid, string and enable fields of a soft reference element.
fn softref_row(
    ctx: &Ctx<'_>,
    element: &crate::softref::Element,
) -> Result<Option<SoftrefRow>, Error> {
    match element.subst_type.as_str() {
        "db" => {
            let mut parts = element.record_ref.splitn(2, ':');
            let ref_table = parts.next().unwrap_or_default().to_string();
            let ref_uid = php::int(&Value::from(parts.next().unwrap_or_default()));
            match ctx.db.record(&ref_table, ref_uid)? {
                Some(record) => {
                    let reference = ref_fields(ctx, &ref_table, &record);
                    let state = int_at(&record, "t3ver_state");
                    Ok(Some((ref_table, ref_uid, String::new(), reference, state)))
                }
                None => Ok(None),
            }
        }
        "string" => {
            let value = String::from_utf8_lossy(&typo3_php::string::mb_substr(
                element.token_value.as_bytes(),
                0,
                Some(1024),
            ))
            .into_owned();
            Ok(Some((
                "_STRING".to_string(),
                0,
                value,
                (0, 0, 2147483647),
                0,
            )))
        }
        _ => Ok(None),
    }
}

/// `enrichInlineRelations()`.
fn enrich_inline(ctx: &Ctx<'_>, items: &mut [(Item, Array)]) -> Result<(), Error> {
    let Some(first) = items.first() else {
        return Ok(());
    };
    let table = first.0.table.clone();
    let Some(schema) = ctx.db.schema(&table) else {
        return Ok(());
    };
    let mut fields = vec!["uid".to_string()];
    for key in ["disabled", "starttime", "endtime"] {
        if let Some(field) = php::path(&schema.ctrl, &["enablecolumns", key]) {
            fields.push(php::string(field));
        }
    }
    if schema.is_workspace_aware() {
        fields.push("t3ver_state".into());
    }
    if fields.len() == 1 {
        return Ok(());
    }
    let mut query = ctx.db.query_unrestricted();
    let placeholders =
        query.create_named_parameter_array(items.iter().map(|(item, _)| item.id_int()));
    let condition = query.expr().in_list("uid", &placeholders);
    let field_refs: Vec<&str> = fields.iter().map(String::as_str).collect();
    query
        .select(&field_refs)
        .from(&table, None)
        .and_where(condition)
        .order_by("uid", typo3_database::Order::Asc);
    let rows = ctx.db.fetch_all(&query)?;
    for (item, details) in items.iter_mut() {
        if let Some(row) = rows.iter().find(|row| int_at(row, "uid") == item.id_int()) {
            *details = row.clone();
        }
    }
    Ok(())
}

/// The foreign records of MM relations: soft-deleted ones are dropped, enable fields added.
fn enrich_many_to_many(
    ctx: &Ctx<'_>,
    items: Vec<(Item, Array)>,
) -> Result<Vec<(Item, Array)>, Error> {
    let mut by_table: IndexMap<String, Vec<i64>> = IndexMap::new();
    for (item, _) in &items {
        let uids = by_table.entry(item.table.clone()).or_default();
        if !uids.contains(&item.id_int()) {
            uids.push(item.id_int());
        }
    }
    let mut records: IndexMap<(String, i64), Array> = IndexMap::new();
    for (table, uids) in &by_table {
        let Some(schema) = ctx.db.schema(table) else {
            continue;
        };
        let mut fields = vec!["uid".to_string()];
        for key in ["disabled", "starttime", "endtime"] {
            if let Some(field) = php::path(&schema.ctrl, &["enablecolumns", key]) {
                fields.push(php::string(field));
            }
        }
        if schema.is_workspace_aware() {
            fields.push("t3ver_state".into());
        }
        let mut query = ctx.db.query_deleted();
        let list = uids.iter().map(i64::to_string).collect::<Vec<_>>();
        let condition = query.expr().in_list("uid", &list);
        let field_refs: Vec<&str> = fields.iter().map(String::as_str).collect();
        query
            .select(&field_refs)
            .from(table, None)
            .and_where(condition);
        for row in ctx.db.fetch_all(&query)? {
            records.insert((table.clone(), int_at(&row, "uid")), row);
        }
    }
    Ok(items
        .into_iter()
        .filter_map(|(item, _)| {
            records
                .get(&(item.table.clone(), item.id_int()))
                .map(|record| (item, record.clone()))
        })
        .collect())
}
