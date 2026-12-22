//! `Database\RelationHandler`: the relations of group, select, inline, file and category fields,
//! stored as comma separated list, in an MM table or by a pointer field in the children; and
//! `DataHandling\PlainDataResolver` for the live workspace and workspace overlays of child ids.

use indexmap::IndexMap;
use typo3_database::{Restriction, Restrictions, Row, Value as DbValue};
use typo3_php::{Array, Value};

use crate::Error;
use crate::context::Ctx;
use crate::php::{self, array_at, get, string_at};
use crate::records::Fields;

/// An item of `$itemArray`: a table and id, plus MM details.
#[derive(Debug, Clone)]
pub struct Item {
    pub table: String,
    /// The uid, or the raw value of a `_NO_TABLE` item.
    pub id: Value,
    /// Further keys of the item (`fieldname`, `sorting`, `sorting_foreign`).
    pub extra: Vec<(String, Value)>,
}

impl Item {
    /// An item without extra data.
    pub fn new(table: &str, id: impl Into<Value>) -> Self {
        Self {
            table: table.to_string(),
            id: id.into(),
            extra: Vec::new(),
        }
    }

    pub fn id_int(&self) -> i64 {
        php::int(&self.id)
    }
}

/// `RelationHandler`.
pub struct RelationHandler<'c, 'a> {
    ctx: &'c Ctx<'a>,
    pub register_non_table_values: bool,
    pub table_array: IndexMap<String, Vec<Value>>,
    pub item_array: Vec<Item>,
    pub non_table_array: Vec<Value>,
    additional_where: IndexMap<String, String>,
    pub check_if_deleted: bool,
    first_table: String,
    mm_is_foreign: bool,
    mm_is_multi_table_relationship: String,
    current_table: String,
    pub undelete_record: bool,
    mm_match_fields: Array,
    multiple: bool,
    mm_table_where: String,
    mm_opposite_usage: Option<Array>,
    use_live_parent_ids: bool,
    use_live_reference_ids: bool,
    workspace_id: i64,
    purged: bool,
    register_updates: bool,
}

impl<'c, 'a> RelationHandler<'c, 'a> {
    /// `DataHandler::createRelationHandlerInstance()`.
    pub fn new(ctx: &'c Ctx<'a>, workspace_id: i64) -> Self {
        let workspaces_loaded = ctx.db.workspaces_loaded;
        Self {
            ctx,
            register_non_table_values: false,
            table_array: IndexMap::new(),
            item_array: Vec::new(),
            non_table_array: Vec::new(),
            additional_where: IndexMap::new(),
            check_if_deleted: true,
            first_table: String::new(),
            mm_is_foreign: false,
            mm_is_multi_table_relationship: String::new(),
            current_table: String::new(),
            undelete_record: false,
            mm_match_fields: Array::new(),
            multiple: false,
            mm_table_where: String::new(),
            mm_opposite_usage: None,
            use_live_parent_ids: workspaces_loaded,
            use_live_reference_ids: workspaces_loaded,
            workspace_id,
            purged: false,
            register_updates: true,
        }
    }

    /// A handler without reference index updater, as `ReferenceIndex` creates it.
    pub fn without_updater(ctx: &'c Ctx<'a>, workspace_id: i64) -> Self {
        let mut handler = Self::new(ctx, workspace_id);
        handler.register_updates = false;
        handler.use_live_parent_ids = true;
        handler.use_live_reference_ids = true;
        handler
    }

    pub fn set_workspace_id(&mut self, workspace_id: i64) {
        self.workspace_id = workspace_id;
    }

    pub fn set_use_live_parent_ids(&mut self, value: bool) {
        self.use_live_parent_ids = value;
    }

    pub fn set_use_live_reference_ids(&mut self, value: bool) {
        self.use_live_reference_ids = value;
    }

    pub fn is_purged(&self) -> bool {
        self.purged
    }

    fn register_for_update(&self, table: &str, uid: i64) {
        if self.register_updates {
            self.ctx
                .refindex
                .borrow_mut()
                .register_for_update(table, uid, self.workspace_id);
        }
    }

    /// `initializeForField()`.
    pub fn initialize_for_field(
        &mut self,
        table: &str,
        config: &Array,
        record_uid: &Value,
        current_value: &Value,
    ) -> Result<(), Error> {
        let mm = get(config, "MM").cloned().unwrap_or(Value::from(""));
        self.register_non_table_values = php::bool_at(config, "allowNonIdValues");
        let mut foreign_table = get(config, "allowed")
            .filter(|value| !value.is_null())
            .or_else(|| get(config, "foreign_table").filter(|value| !value.is_null()))
            .map(php::string)
            .unwrap_or_default();
        if string_at(config, "type") == "file" {
            foreign_table = string_at(config, "foreign_table");
        }
        let item_list = match current_value {
            Value::Array(items) => items
                .values()
                .map(php::string)
                .collect::<Vec<_>>()
                .join(","),
            other => php::string(other),
        };
        self.start(
            &item_list,
            &foreign_table,
            &php::string(&mm),
            record_uid,
            table,
            config,
        )
    }

    /// `initializeForField()` with a record: the live uid of a version is used for relations
    /// that are no MM relations.
    pub fn initialize_for_field_record(
        &mut self,
        table: &str,
        config: &Array,
        record: &Array,
        current_value: &Value,
    ) -> Result<(), Error> {
        let mut uid = Value::Int(php::int_at(record, "uid"));
        if php::empty(get(config, "MM"))
            && self
                .ctx
                .db
                .schema(table)
                .is_some_and(|schema| schema.is_workspace_aware())
            && php::int_at(record, "t3ver_oid") > 0
        {
            uid = Value::Int(php::int_at(record, "t3ver_oid"));
        }
        self.initialize_for_field(table, config, &uid, current_value)
    }

    /// `start()`.
    pub fn start(
        &mut self,
        item_list: &str,
        table_list: &str,
        mm_table: &str,
        mm_uid: &Value,
        current_table: &str,
        config: &Array,
    ) -> Result<(), Error> {
        self.mm_is_foreign = php::bool_at(config, "MM_opposite_field");
        self.mm_table_where = string_at(config, "MM_table_where");
        self.multiple = php::bool_at(config, "multiple");
        self.mm_match_fields = array_at(config, "MM_match_fields")
            .cloned()
            .unwrap_or_default();
        self.current_table = current_table.to_string();
        if let Some(Value::Array(usage)) = get(config, "MM_oppositeUsage")
            && !usage.is_empty()
        {
            self.mm_opposite_usage = Some(usage.clone());
        }
        let mut mm_opposite_table = String::new();
        if self.mm_is_foreign {
            let allowed = if string_at(config, "type") == "group" {
                string_at(config, "allowed")
            } else {
                string_at(config, "foreign_table")
            };
            mm_opposite_table = php::trim_explode(",", &allowed, false)
                .into_iter()
                .next()
                .unwrap_or_default();
            if let Some(schema) = self.ctx.db.schema(&mm_opposite_table)
                && let Some(field) = schema.field(&string_at(config, "MM_opposite_field"))
                && field.field_type() == "group"
            {
                let allowed = field.allowed_schema_names();
                if field.allows_all_schemata() || allowed.len() > 1 {
                    self.mm_is_multi_table_relationship = allowed[0].clone();
                }
            }
        }
        let tables = if php::trim(table_list) == "*" {
            self.ctx.db.schema.names()
        } else {
            php::trim_explode(",", table_list, true)
        };
        for table in tables {
            let Some(schema) = self.ctx.db.schema(&table) else {
                continue;
            };
            self.table_array.insert(table.clone(), Vec::new());
            if self.check_if_deleted
                && let Some(delete) = schema.soft_delete_field()
            {
                let entry = self.additional_where.entry(table.clone()).or_default();
                entry.push_str(&format!(" AND {table}.{delete}=0"));
            }
        }
        if self.table_array.is_empty() {
            return Ok(());
        }
        self.first_table = self.table_array.keys().next().cloned().unwrap_or_default();
        if !mm_table.is_empty() {
            if mm_uid.to_bool() {
                self.read_mm(mm_table, mm_uid, &mm_opposite_table)?;
                self.purge_item_array(None)?;
            } else {
                self.read_list(item_list, config)?;
                self.purge_item_array(None)?;
            }
        } else if mm_uid.to_bool() && php::bool_at(config, "foreign_field") {
            self.read_foreign_field(php::int(mm_uid), config)?;
        } else {
            self.read_list(item_list, config)?;
            if let Some(sortby) =
                get(config, "foreign_default_sortby").filter(|value| value.to_bool())
            {
                self.sort_list(&php::string(sortby))?;
            }
        }
        Ok(())
    }

    /// `readList()`.
    fn read_list(&mut self, item_list: &str, config: &Array) -> Result<(), Error> {
        if php::trim(item_list).is_empty() {
            return Ok(());
        }
        let items = php::trim_explode(",", item_list, false);
        let second_table = self.table_array.keys().nth(1).cloned().unwrap_or_default();
        for value in &items {
            let mut is_set = false;
            let reversed: String = value.chars().rev().collect();
            let mut parts = reversed.splitn(2, '_');
            let id_part: String = parts.next().unwrap_or_default().chars().rev().collect();
            let table_part = parts.next().map(str::to_string);
            if php::is_integer_string(&id_part) {
                let id: i64 = id_part.parse().unwrap_or(0);
                let table_name = match table_part.as_deref().map(php::trim) {
                    Some(table) if !table.is_empty() => table.chars().rev().collect::<String>(),
                    _ => {
                        if !second_table.is_empty() && id < 0 {
                            second_table.clone()
                        } else {
                            self.first_table.clone()
                        }
                    }
                };
                if id != 0 && !table_name.is_empty() && self.table_array.contains_key(&table_name) {
                    let id = if !second_table.is_empty() {
                        id.abs()
                    } else {
                        id
                    };
                    self.item_array.push(Item::new(&table_name, id));
                    self.table_array
                        .entry(table_name)
                        .or_default()
                        .push(Value::Int(id));
                    is_set = true;
                }
            }
            if !is_set && self.register_non_table_values {
                self.item_array.push(Item::new("_NO_TABLE", value.as_str()));
                self.non_table_array.push(Value::from(value.as_str()));
            }
        }
        let foreign_table = string_at(config, "foreign_table");
        let field_type = string_at(config, "type");
        if (field_type != "inline" && field_type != "file")
            || foreign_table.is_empty()
            || !php::empty(get(config, "foreign_field"))
            || !php::empty(get(config, "MM"))
            || self.table_array.len() != 1
            || self
                .table_array
                .get(&foreign_table)
                .is_none_or(Vec::is_empty)
            || self.workspace_id == 0
            || !self
                .ctx
                .db
                .schema(&foreign_table)
                .is_some_and(|schema| schema.is_workspace_aware())
        {
            return Ok(());
        }
        if self.use_live_reference_ids {
            for index in 0..self.item_array.len() {
                let item = self.item_array[index].clone();
                self.item_array[index].id =
                    Value::Int(self.live_default_id(&item.table, &item.id)?);
            }
        } else {
            let ids: Vec<i64> = self.table_array[&foreign_table]
                .iter()
                .map(php::int)
                .collect();
            let resolved = self.resolver(&foreign_table, ids, None).get(self.ctx)?;
            self.item_array = resolved
                .into_iter()
                .map(|id| Item::new(&foreign_table, id))
                .collect();
        }
        Ok(())
    }

    /// `sortList()`.
    fn sort_list(&mut self, sortby: &str) -> Result<(), Error> {
        if sortby == "uid" {
            self.item_array.sort_by(|a, b| {
                if php::compare(&a.id, &b.id) < 0 {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Greater
                }
            });
        } else if self.table_array.len() == 1 {
            let (table, ids) = self
                .table_array
                .first()
                .map(|(table, ids)| (table.clone(), ids.clone()))
                .unwrap_or_default();
            if ids.is_empty() {
                return Ok(());
            }
            self.item_array.clear();
            self.table_array.clear();
            let mut query = self.ctx.db.query_unrestricted();
            let placeholders = query.create_named_parameter_array(ids.iter().map(php::int));
            let condition = query.expr().in_list("uid", &placeholders);
            query
                .select(&["uid"])
                .from(&table, None)
                .and_where(condition);
            for (field, order) in parse_order_by(sortby) {
                query.order_by(&field, order);
            }
            for row in self.ctx.db.fetch_all(&query)? {
                let uid = get(&row, "uid").cloned().unwrap_or(Value::Null);
                self.item_array.push(Item::new(&table, uid.clone()));
                self.table_array.entry(table.clone()).or_default().push(uid);
            }
        }
        Ok(())
    }

    /// `readMM()`.
    fn read_mm(
        &mut self,
        mm_table: &str,
        uid: &Value,
        mm_opposite_table: &str,
    ) -> Result<(), Error> {
        let mut the_table = String::new();
        let mut query = self.ctx.db.query_unrestricted();
        query.select(&["*"]).from(mm_table, None);
        let (uid_local, uid_foreign, sorting, sorting_foreign) = if self.mm_is_foreign {
            ("uid_foreign", "uid_local", "sorting_foreign", "sorting")
        } else {
            ("uid_local", "uid_foreign", "sorting", "sorting_foreign")
        };
        if self.mm_is_foreign {
            if !self.mm_is_multi_table_relationship.is_empty() {
                let current = query.create_named_parameter(self.current_table.as_str());
                let expression = if self.current_table == self.mm_is_multi_table_relationship {
                    let empty = query.create_named_parameter("");
                    let expr = query.expr();
                    expr.or(vec![
                        expr.eq("tablenames", &current),
                        expr.eq("tablenames", &empty),
                    ])
                } else {
                    query.expr().eq("tablenames", &current)
                };
                query.and_where(expression);
            }
            the_table = mm_opposite_table.to_string();
        }
        if !self.mm_table_where.is_empty() {
            query.and_where(strip_logical_operator_prefix(
                &self
                    .mm_table_where
                    .replace("###THIS_UID###", &php::string(uid)),
            ));
        }
        for (field, value) in self.mm_match_fields.clone().iter() {
            let parameter = query.create_named_parameter(php::string(value));
            let condition = query.expr().eq(&php::key_string(field), &parameter);
            query.and_where(condition);
        }
        let uid_parameter = query.create_named_parameter(php::int(uid));
        let condition = query.expr().eq(uid_local, &uid_parameter);
        query.and_where(condition);
        query.order_by(sorting, typo3_database::Order::Asc);
        query.order_by(uid_foreign, typo3_database::Order::Asc);
        let mut items = Vec::new();
        for row in self.ctx.db.fetch_all(&query)? {
            if !self.mm_is_foreign {
                let tablenames = string_at(&row, "tablenames");
                the_table = if !tablenames.is_empty() && self.table_array.contains_key(&tablenames)
                {
                    tablenames
                } else {
                    self.first_table.clone()
                };
            }
            let foreign = get(&row, uid_foreign).cloned().unwrap_or(Value::Null);
            if (foreign.to_bool() || the_table == "pages")
                && !the_table.is_empty()
                && self.table_array.contains_key(&the_table)
            {
                let mut item = Item::new(&the_table, foreign.clone());
                if !php::empty(get(&row, "fieldname")) {
                    item.extra.push((
                        "fieldname".into(),
                        get(&row, "fieldname").cloned().unwrap_or(Value::Null),
                    ));
                }
                if php::isset(get(&row, sorting)) {
                    item.extra.push((
                        sorting.into(),
                        get(&row, sorting).cloned().unwrap_or(Value::Null),
                    ));
                }
                if php::isset(get(&row, sorting_foreign)) {
                    item.extra.push((
                        sorting_foreign.into(),
                        get(&row, sorting_foreign).cloned().unwrap_or(Value::Null),
                    ));
                }
                items.push(item);
                self.table_array
                    .entry(the_table.clone())
                    .or_default()
                    .push(foreign);
            }
        }
        self.item_array = items;
        Ok(())
    }

    /// `writeMM()`.
    pub fn write_mm(
        &mut self,
        mm_table: &str,
        uid: &Value,
        prepend_table_name: bool,
    ) -> Result<(), Error> {
        let connection = self.ctx.db.connection;
        let (uid_local, uid_foreign, sorting) = if self.mm_is_foreign {
            ("uid_foreign", "uid_local", "sorting_foreign")
        } else {
            ("uid_local", "uid_foreign", "sorting")
        };
        let table_count = self.table_array.len();
        if table_count == 0 {
            return Ok(());
        }
        let prep = table_count > 1
            || prepend_table_name
            || !self.mm_is_multi_table_relationship.is_empty();
        let quote = |value: &str| connection.quote(value);
        let additional_where_tablenames = if self.mm_is_foreign && prep {
            format!(
                "{} = {}",
                connection.quote_identifier("tablenames"),
                quote(&self.current_table)
            )
        } else {
            String::new()
        };
        let mut additional = Vec::new();
        if !self.mm_table_where.is_empty() {
            additional.push(strip_logical_operator_prefix(
                &self
                    .mm_table_where
                    .replace("###THIS_UID###", &php::string(uid)),
            ));
        }
        for (field, value) in self.mm_match_fields.iter() {
            additional.push(format!(
                "{} = {}",
                connection.quote_identifier(&php::key_string(field)),
                quote(&php::string(value))
            ));
        }
        let additional_where = self.ctx.db.query_unrestricted().expr().and(additional);

        let mut query = self.ctx.db.query_unrestricted();
        let uid_parameter = query.create_named_parameter(php::int(uid));
        let condition = query.expr().eq(uid_local, &uid_parameter);
        query
            .select(&[uid_foreign])
            .from(mm_table, None)
            .and_where(condition)
            .order_by(sorting, typo3_database::Order::Asc);
        if prep {
            query.add_select(&["tablenames"]);
        }
        if self.multiple {
            query.add_select(&["uid"]);
        }
        if !additional_where_tablenames.is_empty() {
            query.and_where(additional_where_tablenames.clone());
        }
        if !additional_where.is_empty() {
            query.and_where(additional_where.clone());
        }
        let mut old_mms: Vec<Option<(Option<String>, Value)>> = Vec::new();
        let mut old_mms_uid: Vec<i64> = Vec::new();
        for row in self.ctx.db.fetch_all(&query)? {
            let foreign = get(&row, uid_foreign).cloned().unwrap_or(Value::Null);
            if !self.mm_is_foreign && prep {
                old_mms.push(Some((Some(string_at(&row, "tablenames")), foreign)));
            } else {
                old_mms.push(Some((None, foreign)));
            }
            old_mms_uid.push(php::int_at(&row, "uid"));
        }
        let mut counter = 0i64;
        for value in self.item_array.clone() {
            counter += 1;
            let tablename = if prep || value.table == "_NO_TABLE" {
                if self.mm_is_foreign {
                    self.current_table.clone()
                } else {
                    value.table.clone()
                }
            } else {
                String::new()
            };
            let needle: (Option<String>, Value) = if !self.mm_is_foreign && prep {
                (Some(value.table.clone()), value.id.clone())
            } else {
                (None, value.id.clone())
            };
            let found = old_mms.iter().position(|old| {
                old.as_ref().is_some_and(|(table, id)| {
                    table == &needle.0 && php::loose_equals(id, &needle.1)
                })
            });
            if let Some(index) = found {
                let mut update = self.ctx.db.query_unrestricted();
                update.update(mm_table).set(sorting, counter);
                let local = update.create_named_parameter(php::int(uid));
                let foreign = update.create_named_parameter(value.id_int());
                let local_condition = update.expr().eq(uid_local, &local);
                let foreign_condition = update.expr().eq(uid_foreign, &foreign);
                update
                    .and_where(local_condition)
                    .and_where(foreign_condition);
                if !additional_where.is_empty() {
                    update.and_where(additional_where.clone());
                }
                if self.multiple {
                    let parameter = update.create_named_parameter(old_mms_uid[index]);
                    let condition = update.expr().eq("uid", &parameter);
                    update.and_where(condition);
                }
                if !tablename.is_empty() {
                    let parameter = update.create_named_parameter(tablename.as_str());
                    let condition = update.expr().eq("tablenames", &parameter);
                    update.and_where(condition);
                }
                update.execute_statement()?;
                old_mms[index] = None;
            } else {
                let mut insert = self.mm_match_fields.clone();
                insert.insert(uid_local, uid.clone());
                insert.insert(uid_foreign, value.id.clone());
                insert.insert(sorting, counter);
                if !tablename.is_empty() {
                    insert.insert("tablenames", tablename.as_str());
                    insert = self.complete_opposite_usage_values(&tablename, insert);
                }
                connection.insert_typed(mm_table, &php::array_to_row(&insert))?;
            }
            if self.mm_is_foreign {
                self.register_for_update(&value.table, value.id_int());
            }
        }
        let remaining: Vec<(usize, (Option<String>, Value))> = old_mms
            .into_iter()
            .enumerate()
            .filter_map(|(index, old)| old.map(|old| (index, old)))
            .collect();
        if !remaining.is_empty() {
            let mut delete = self.ctx.db.query_unrestricted();
            let mut clauses = Vec::new();
            for (index, (table, id)) in &remaining {
                if self.multiple {
                    let parameter = delete.create_named_parameter(old_mms_uid[*index]);
                    clauses.push(delete.expr().eq("uid", &parameter));
                } else if let Some(table) = table {
                    let table_parameter = delete.create_named_parameter(table.as_str());
                    let id_parameter = delete.create_named_parameter(php::int(id));
                    let expr = delete.expr();
                    clauses.push(expr.and(vec![
                        expr.eq("tablenames", &table_parameter),
                        expr.eq(uid_foreign, &id_parameter),
                    ]));
                } else {
                    let parameter = delete.create_named_parameter(php::int(id));
                    clauses.push(delete.expr().eq(uid_foreign, &parameter));
                }
                if self.mm_is_foreign {
                    match table {
                        Some(table) => self.register_for_update(table, php::int(id)),
                        None => self.register_for_update(&self.first_table.clone(), php::int(id)),
                    }
                }
            }
            let local = delete.create_named_parameter(php::int(uid));
            let local_condition = delete.expr().eq(uid_local, &local);
            let removes = delete.expr().or(clauses);
            delete
                .delete(mm_table)
                .and_where(local_condition)
                .and_where(removes);
            if !additional_where_tablenames.is_empty() {
                delete.and_where(additional_where_tablenames.clone());
            }
            if !additional_where.is_empty() {
                delete.and_where(additional_where.clone());
            }
            delete.execute_statement()?;
        }
        let current_table = self.current_table.clone();
        self.register_for_update(&current_table, php::int(uid));
        Ok(())
    }

    /// `readForeignField()`.
    fn read_foreign_field(&mut self, uid: i64, config: &Array) -> Result<(), Error> {
        let mut uid = uid;
        if self.use_live_parent_ids {
            uid = self.live_default_id(&self.current_table.clone(), &Value::Int(uid))?;
        }
        if uid == 0 {
            return Ok(());
        }
        let foreign_table = string_at(config, "foreign_table");
        let foreign_table_field = string_at(config, "foreign_table_field");
        let Some(schema) = self.ctx.db.schema(&foreign_table).cloned() else {
            return Ok(());
        };
        let mut restrictions = Restrictions::default();
        if !self.undelete_record {
            restrictions.add(Restriction::Deleted);
        }
        if schema.is_workspace_aware() {
            restrictions.add(Restriction::Workspace {
                workspace_id: self.workspace_id,
                include_all_versioned_records: false,
            });
        }
        let mut query = self.ctx.db.query(restrictions);
        query.select(&["uid"]).from(&foreign_table, None);
        let foreign_field = string_at(config, "foreign_field");
        let symmetric_field = string_at(config, "symmetric_field");
        if !symmetric_field.is_empty() {
            let a = query.create_named_parameter(uid);
            let b = query.create_named_parameter(uid);
            let expr = query.expr();
            let condition = expr.or(vec![
                expr.eq(&foreign_field, &a),
                expr.eq(&symmetric_field, &b),
            ]);
            query.and_where(condition);
        } else {
            let parameter = query.create_named_parameter(uid);
            let condition = query.expr().eq(&foreign_field, &parameter);
            query.and_where(condition);
        }
        if !foreign_table_field.is_empty() && !self.current_table.is_empty() {
            let parameter = query.create_named_parameter(self.current_table.as_str());
            let condition = query.expr().eq(&foreign_table_field, &parameter);
            query.and_where(condition);
        }
        if let Some(match_fields) = array_at(config, "foreign_match_fields") {
            for (field, value) in match_fields.iter() {
                let parameter = query.create_named_parameter(php::string(value));
                let condition = query.expr().eq(&php::key_string(field), &parameter);
                query.and_where(condition);
            }
        }
        let mut sortby = String::new();
        let mut sorting_statement: Vec<String> = Vec::new();
        if !php::empty(get(config, "foreign_sortby")) {
            if !php::empty(get(config, "symmetric_sortby")) && !symmetric_field.is_empty() {
                // sorted from the side the relation is seen from; the resolver applies it
                let quote = |field: &str| self.ctx.db.connection.quote_identifier(field);
                sorting_statement.push(format!(
                    "CASE WHEN {} = {uid} THEN {} ELSE {} END",
                    quote(&foreign_field),
                    quote(&string_at(config, "foreign_sortby")),
                    quote(&string_at(config, "symmetric_sortby")),
                ));
            } else {
                sortby = string_at(config, "foreign_sortby");
            }
        } else if !php::empty(get(config, "foreign_default_sortby")) {
            sortby = string_at(config, "foreign_default_sortby");
        } else if let Some(field) = schema.sort_by_field() {
            sortby = field;
        } else if !php::empty(get(&schema.ctrl, "default_sortby")) {
            sortby = string_at(&schema.ctrl, "default_sortby");
        }
        if !sortby.is_empty() {
            for (field, order) in parse_order_by(&sortby) {
                query.order_by(&field, order);
                sorting_statement.push(format!(
                    "{} {}",
                    self.ctx.db.connection.quote_identifier(&field),
                    if order == typo3_database::Order::Asc {
                        "ASC"
                    } else {
                        "DESC"
                    }
                ));
            }
        }
        let mut ids: Vec<i64> = Vec::new();
        for row in self.ctx.db.fetch_all(&query)? {
            let id = php::int_at(&row, "uid");
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        if !ids.is_empty() {
            let resolved = self
                .resolver(&foreign_table, ids, Some(sorting_statement))
                .get(self.ctx)?;
            let mut items = Vec::new();
            for id in resolved {
                items.push(Item::new(&foreign_table, id));
                self.table_array
                    .entry(foreign_table.clone())
                    .or_default()
                    .push(Value::Int(id));
            }
            self.item_array = items;
        }
        Ok(())
    }

    /// `writeForeignField()`.
    pub fn write_foreign_field(
        &mut self,
        config: &Array,
        parent_uid: &Value,
        update_to_uid: i64,
    ) -> Result<(), Error> {
        let mut parent_uid = parent_uid.clone();
        let mut update_to_uid = update_to_uid;
        let current_table = self.current_table.clone();
        if self.use_live_parent_ids {
            parent_uid = Value::Int(self.live_default_id(&current_table, &parent_uid)?);
            if update_to_uid != 0 {
                update_to_uid = self.live_default_id(&current_table, &Value::Int(update_to_uid))?;
            }
        }
        let foreign_table = string_at(config, "foreign_table");
        let foreign_field = string_at(config, "foreign_field");
        let symmetric_field = string_at(config, "symmetric_field");
        let foreign_table_field = string_at(config, "foreign_table_field");
        let match_fields = array_at(config, "foreign_match_fields")
            .cloned()
            .unwrap_or_default();
        let Some(schema) = self.ctx.db.schema(&foreign_table).cloned() else {
            return Ok(());
        };
        if !php::can_be_interpreted_as_integer(&parent_uid) || self.table_array.is_empty() {
            return Ok(());
        }
        if update_to_uid <= 0 {
            update_to_uid = 0;
        }
        let mut fields = vec!["uid", "pid", foreign_field.as_str()];
        if !symmetric_field.is_empty() {
            fields.push(symmetric_field.as_str());
        }
        if schema.is_workspace_aware() {
            fields.extend(["t3ver_wsid", "t3ver_state", "t3ver_oid"]);
        }
        let mut counter = 0i64;
        for item in self.item_array.clone() {
            let mut row = Array::new();
            if !symmetric_field.is_empty() || schema.is_workspace_aware() {
                match self
                    .ctx
                    .db
                    .get_record(&item.table, &item.id, Fields::List(&fields), true)?
                {
                    Some(record) if !record.is_empty() => row = record,
                    _ => continue,
                }
            }
            let on_symmetric_side = !symmetric_field.is_empty()
                && php::can_be_interpreted_as_integer(get(&row, "uid").unwrap_or(&Value::Null))
                && php::loose_equals(
                    &Value::from(php::string(&parent_uid)),
                    get(&row, &symmetric_field).unwrap_or(&Value::Null),
                );
            let mut update_values = match_fields.clone();
            if update_to_uid == 0 {
                if on_symmetric_side {
                    update_values.insert(symmetric_field.as_str(), parent_uid.clone());
                } else {
                    update_values.insert(foreign_field.as_str(), parent_uid.clone());
                }
                if !foreign_table_field.is_empty() && !current_table.is_empty() {
                    update_values.insert(foreign_table_field.as_str(), current_table.as_str());
                }
                let mut sortby = String::new();
                if php::bool_at(config, "foreign_sortby") {
                    sortby = string_at(config, "foreign_sortby");
                } else if let Some(field) = schema.sort_by_field() {
                    sortby = field;
                }
                if on_symmetric_side && php::bool_at(config, "symmetric_sortby") {
                    sortby = string_at(config, "symmetric_sortby");
                } else {
                    sortby = parse_order_by_raw(&sortby)
                        .into_iter()
                        .map(|(field, order)| match order {
                            Some(order) => format!("{field} {order}"),
                            None => field,
                        })
                        .collect::<Vec<_>>()
                        .join(",");
                }
                if !sortby.is_empty() {
                    counter += 1;
                    update_values.insert(sortby.as_str(), counter);
                }
            } else if on_symmetric_side {
                update_values.insert(symmetric_field.as_str(), update_to_uid);
            } else {
                update_values.insert(foreign_field.as_str(), update_to_uid);
            }
            if !update_values.is_empty() {
                if let Some(tstamp) = schema.updated_at_field() {
                    update_values.insert(tstamp.as_str(), self.ctx.exec_time);
                }
                let mut identifiers = Row::new();
                identifiers.insert("uid".into(), DbValue::Int(item.id_int()));
                self.ctx.db.connection.update(
                    &item.table,
                    &php::array_to_row(&update_values),
                    &identifiers,
                )?;
                self.register_for_update(&item.table, item.id_int());
            }
        }
        Ok(())
    }

    /// `getValueArray()`.
    pub fn value_array(&self, prepend_table_name: bool) -> Vec<String> {
        if self.table_array.is_empty() {
            return Vec::new();
        }
        let prep = self.table_array.len() > 1 || prepend_table_name;
        self.item_array
            .iter()
            .map(|item| {
                if prep && item.table != "_NO_TABLE" {
                    format!("{}_{}", item.table, php::string(&item.id))
                } else {
                    php::string(&item.id)
                }
            })
            .collect()
    }

    /// `countItems(false)`.
    pub fn count_items(&self) -> i64 {
        self.item_array.len() as i64
    }

    /// `getFromDB()`: the records of the items, by table and uid.
    pub fn from_db(&self) -> Result<IndexMap<String, IndexMap<i64, Array>>, Error> {
        let mut results: IndexMap<String, IndexMap<i64, Array>> = IndexMap::new();
        for (table, ids) in &self.table_array {
            if ids.is_empty() {
                continue;
            }
            let mut query = self.ctx.db.query_unrestricted();
            let placeholders = query.create_named_parameter_array(ids.iter().map(php::int));
            let condition = query.expr().in_list("uid", &placeholders);
            query.select(&["*"]).from(table, None).and_where(condition);
            if let Some(additional) = self.additional_where.get(table).filter(|w| !w.is_empty()) {
                query.and_where(strip_logical_operator_prefix(additional));
            }
            for row in self.ctx.db.fetch_all(&query)? {
                results
                    .entry(table.clone())
                    .or_default()
                    .insert(php::int_at(&row, "uid"), row);
            }
        }
        Ok(results)
    }

    /// `convertItemArray()`: live ids to version ids, in a workspace only.
    pub fn convert_item_array(&mut self) -> Result<bool, Error> {
        if self.workspace_id == 0 {
            return Ok(false);
        }
        Err(Error::unsupported("relations in workspaces"))
    }

    /// `purgeItemArray()`.
    pub fn purge_item_array(&mut self, workspace_id: Option<i64>) -> Result<bool, Error> {
        let workspace_id = workspace_id.unwrap_or(self.workspace_id);
        let mut purged_any = false;
        for (table, ids) in self.table_array.clone() {
            if ids.is_empty()
                || !self
                    .ctx
                    .db
                    .schema(&table)
                    .is_some_and(|schema| schema.is_workspace_aware())
            {
                continue;
            }
            let purged = if workspace_id == 0 {
                self.purge_versioned_ids(&table, &ids)?
            } else {
                self.purge_live_versioned_ids(&table, &ids, workspace_id)?
            };
            let removed: Vec<Value> = ids
                .iter()
                .filter(|id| {
                    !purged
                        .iter()
                        .any(|kept| php::string(kept) == php::string(id))
                })
                .cloned()
                .collect();
            for id in &removed {
                self.remove_from_item_array(&table, id);
            }
            self.table_array.insert(table.clone(), purged);
            if !removed.is_empty() {
                purged_any = true;
            }
        }
        self.purged = self.purged || purged_any;
        Ok(purged_any)
    }

    fn sanitized(ids: &[Value]) -> Vec<Value> {
        let mut unique: Vec<Value> = Vec::new();
        for id in ids.iter().filter(|id| id.to_bool()) {
            if !unique
                .iter()
                .any(|existing| php::string(existing) == php::string(id))
            {
                unique.push(id.clone());
            }
        }
        unique
    }

    fn purge_versioned_ids(&self, table: &str, ids: &[Value]) -> Result<Vec<Value>, Error> {
        let mut ids = Self::sanitized(ids);
        if ids.is_empty() {
            return Ok(ids);
        }
        let mut query = self.ctx.db.query_unrestricted();
        let placeholders = query.create_named_parameter_array(ids.iter().map(php::int));
        let zero = query.create_named_parameter(0);
        let expr = query.expr();
        let condition = expr.and(vec![
            expr.in_list("uid", &placeholders),
            expr.neq("t3ver_wsid", &zero),
        ]);
        query
            .select(&["uid", "t3ver_oid", "t3ver_state"])
            .from(table, None)
            .and_where(condition)
            .order_by("t3ver_state", typo3_database::Order::Desc);
        for version in self.ctx.db.fetch_all(&query)? {
            let uid = php::int_at(&version, "uid");
            ids.retain(|id| php::int(id) != uid);
        }
        Ok(ids)
    }

    fn purge_live_versioned_ids(
        &self,
        table: &str,
        ids: &[Value],
        workspace: i64,
    ) -> Result<Vec<Value>, Error> {
        let mut ids = Self::sanitized(ids);
        if ids.is_empty() {
            return Ok(ids);
        }
        let mut query = self.ctx.db.query_unrestricted();
        let placeholders = query.create_named_parameter_array(ids.iter().map(php::int));
        let zero = query.create_named_parameter(0);
        let expr = query.expr();
        let condition = expr.and(vec![
            expr.in_list("uid", &placeholders),
            expr.neq("t3ver_wsid", &zero),
        ]);
        query
            .select(&["uid", "t3ver_oid", "t3ver_state", "t3ver_wsid"])
            .from(table, None)
            .and_where(condition)
            .order_by("t3ver_state", typo3_database::Order::Desc);
        for row in self.ctx.db.fetch_all(&query)? {
            let version = php::int_at(&row, "uid");
            let live = php::int_at(&row, "t3ver_oid");
            if php::int_at(&row, "t3ver_wsid") != workspace {
                ids.retain(|id| php::int(id) != version);
                continue;
            }
            let has = |uid: i64, ids: &[Value]| ids.iter().any(|id| php::int(id) == uid);
            if has(live, &ids) && has(version, &ids) {
                ids.retain(|id| php::int(id) != live);
            }
        }
        Ok(ids)
    }

    fn remove_from_item_array(&mut self, table: &str, id: &Value) -> bool {
        if let Some(index) = self
            .item_array
            .iter()
            .position(|item| item.table == table && php::string(&item.id) == php::string(id))
        {
            self.item_array.remove(index);
            return true;
        }
        false
    }

    /// `completeOppositeUsageValues()`.
    fn complete_opposite_usage_values(&self, table: &str, values: Array) -> Array {
        let Some(usage) = &self.mm_opposite_usage else {
            return values;
        };
        let Some(Value::Array(fields)) = get(usage, table) else {
            return values;
        };
        if fields.is_empty() || fields.len() > 1 {
            return values;
        }
        let field_name = fields.values().next().map(php::string).unwrap_or_default();
        let Some(field) = self
            .ctx
            .db
            .schema(table)
            .and_then(|schema| schema.field(&field_name))
        else {
            return values;
        };
        match array_at(&field.config, "MM_match_fields") {
            Some(match_fields) if !match_fields.is_empty() => {
                php::array_merge(match_fields, &values)
            }
            _ => values,
        }
    }

    /// `getLiveDefaultId()`.
    fn live_default_id(&self, table: &str, id: &Value) -> Result<i64, Error> {
        Ok(match self.ctx.db.live_version_id_of_record(table, id)? {
            Some(live) => live,
            None => php::int(id),
        })
    }

    fn resolver(
        &self,
        table: &str,
        ids: Vec<i64>,
        sorting: Option<Vec<String>>,
    ) -> PlainDataResolver {
        let mut resolver = PlainDataResolver::new(table, ids, sorting);
        resolver.workspace_id = self.workspace_id;
        resolver.keep_delete_placeholder = true;
        resolver.keep_live_ids = self.use_live_reference_ids;
        resolver
    }
}

/// `PlainDataResolver`.
pub struct PlainDataResolver {
    table: String,
    live_ids: Vec<i64>,
    sorting: Option<Vec<String>>,
    pub workspace_id: i64,
    pub keep_live_ids: bool,
    pub keep_delete_placeholder: bool,
    pub keep_move_placeholder: bool,
}

impl PlainDataResolver {
    /// A resolver for the live ids of a table, sorted by the given fields.
    pub fn new(table: &str, live_ids: Vec<i64>, sorting: Option<Vec<String>>) -> Self {
        Self {
            table: table.to_string(),
            live_ids: reindex(live_ids.into_iter().filter(|id| *id != 0).collect()),
            sorting,
            workspace_id: 0,
            keep_live_ids: false,
            keep_delete_placeholder: false,
            keep_move_placeholder: true,
        }
    }

    fn workspace_enabled(&self, ctx: &Ctx<'_>) -> bool {
        ctx.db.workspaces_loaded
            && ctx
                .db
                .schema(&self.table)
                .is_some_and(|schema| schema.is_workspace_aware())
    }

    /// `get()`.
    pub fn get(&self, ctx: &Ctx<'_>) -> Result<Vec<i64>, Error> {
        if self.workspace_id != 0 && self.workspace_enabled(ctx) {
            return Err(Error::unsupported("resolving workspace versions"));
        }
        let mut ids = self.live_ids.clone();
        ids = self.process_sorting(ctx, ids)?;
        if self.keep_live_ids && self.workspace_enabled(ctx) && !ids.is_empty() {
            let mut query = ctx.db.query_deleted();
            let placeholders = query.create_named_parameter_array(ids.iter().copied());
            let condition = query.expr().in_list("uid", &placeholders);
            query
                .select(&["uid", "t3ver_oid"])
                .from(&self.table, None)
                .and_where(condition);
            let rows = ctx.db.fetch_all(&query)?;
            ids = ids
                .into_iter()
                .map(|id| {
                    rows.iter()
                        .find(|row| php::int_at(row, "uid") == id)
                        .map(|row| php::int_at(row, "t3ver_oid"))
                        .filter(|oid| *oid != 0)
                        .unwrap_or(id)
                })
                .collect();
            ids = reindex(ids);
        }
        Ok(ids)
    }

    fn process_sorting(&self, ctx: &Ctx<'_>, ids: Vec<i64>) -> Result<Vec<i64>, Error> {
        let Some(sorting) = self.sorting.as_ref().filter(|sorting| !sorting.is_empty()) else {
            return Ok(ids);
        };
        if ids.len() < 2 {
            return Ok(ids);
        }
        let list = ids
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT {} FROM {} WHERE {} IN ({list}) ORDER BY {}, {} ASC",
            ctx.db.connection.quote_identifier("uid"),
            ctx.db.connection.quote_identifier(&self.table),
            ctx.db.connection.quote_identifier("uid"),
            sorting.join(", "),
            ctx.db.connection.quote_identifier("uid"),
        );
        Ok(reindex(
            ctx.db
                .connection
                .fetch_all(&sql, &[])?
                .iter()
                .map(|row| row.get("uid").map_or(0, DbValue::as_int))
                .collect(),
        ))
    }
}

/// `reindex()`: unique ids in order.
fn reindex(ids: Vec<i64>) -> Vec<i64> {
    let mut unique = Vec::new();
    for id in ids {
        if !unique.contains(&id) {
            unique.push(id);
        }
    }
    unique
}

/// `QueryHelper::parseOrderBy()` with the order as Order (ascending by default).
pub fn parse_order_by(input: &str) -> Vec<(String, typo3_database::Order)> {
    parse_order_by_raw(input)
        .into_iter()
        .map(|(field, order)| {
            let order = if order
                .as_deref()
                .is_some_and(|o| o.eq_ignore_ascii_case("DESC"))
            {
                typo3_database::Order::Desc
            } else {
                typo3_database::Order::Asc
            };
            (field, order)
        })
        .collect()
}

/// `QueryHelper::parseOrderBy()`: field names with their direction if given.
pub fn parse_order_by_raw(input: &str) -> Vec<(String, Option<String>)> {
    let input = php::trim(input);
    let lower = input.to_ascii_lowercase();
    let input = if lower.starts_with("order by") {
        php::trim(&input[8..])
    } else {
        input
    };
    php::trim_explode(",", input, true)
        .into_iter()
        .map(|part| {
            let mut pieces = part.split_whitespace();
            let field = pieces.next().unwrap_or_default().to_string();
            let order = pieces.next().map(str::to_ascii_uppercase);
            (field, order)
        })
        .collect()
}

/// `QueryHelper::stripLogicalOperatorPrefix()`.
pub fn strip_logical_operator_prefix(constraint: &str) -> String {
    let mut rest = php::trim(constraint);
    loop {
        let lower = rest.to_ascii_lowercase();
        if lower.starts_with("and")
            && rest[3..].starts_with(|c: char| c.is_whitespace() || c == '(')
        {
            rest = rest[3..].trim_start();
        } else if lower.starts_with("or")
            && rest[2..].starts_with(|c: char| c.is_whitespace() || c == '(')
        {
            rest = rest[2..].trim_start();
        } else {
            break;
        }
    }
    rest.to_string()
}
