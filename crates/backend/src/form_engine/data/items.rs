//! The item providers: `AbstractItemProvider` with `TcaSelectItems`, `TcaRadioItems`,
//! `TcaCheckboxItems`, `TcaSelectTreeItems`, `TcaCategory`, `TcaLanguage` and `TcaCountry`, the
//! backend layout restrictions of `tt_content` (`TcaTtContentCtypeItemsRestrictionByBackendLayout`,
//! `TcaTtContentColPosItemsRestrictionByBackendLayout`), `TcaColumnsRemoveEmptyRelations`,
//! `TcaTablePermission`, `SelectItemProcessor::groupAndSortItems()` and the items processors of
//! `BackendLayoutView`.

use typo3_authentication::Permission;
use typo3_backend_utility::php::{can_be_interpreted_as_integer, in_list};
use typo3_database::{Restriction, Restrictions};
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

mod processors;
mod sites;
mod tree;

use super::trim_explode;
use crate::Error;
use crate::form_engine::{FormData, FormEngine, array_of, filled, key_string, string_of};
use crate::items_processor::ItemsProcessorContext;
use crate::php::{to_int, to_string};

const LANGUAGE_ALL: i64 = -1;

fn is_divider(item: &Array) -> bool {
    matches!(item.get(&Key::from("value")), Some(Value::String(s)) if s == b"--div--")
}

fn item_value(item: &Value) -> Value {
    match item {
        Value::Array(item) => item
            .get(&Key::from("value"))
            .cloned()
            .unwrap_or(Value::Null),
        _ => Value::Null,
    }
}

/// `$array[$key]` of an item value used as array key, like PHP does.
fn value_key(value: &Value) -> Key {
    match value {
        Value::Int(i) => Key::Int(*i),
        Value::Bool(b) => Key::Int(i64::from(*b)),
        Value::Null => Key::from(""),
        Value::Float(f) => Key::Int(*f as i64),
        other => Key::from(to_string(other).as_str()),
    }
}

impl FormEngine<'_, '_, '_> {
    /// `pageTsConfig['TCEFORM.'][$table.'.'][$field.'.']`.
    fn field_ts_config(r: &FormData, field: &str) -> Array {
        let table = format!("{}.", r.table());
        match r.at(&["pageTsConfig", "TCEFORM.", &table, &format!("{field}.")]) {
            Some(Value::Array(config)) => config.clone(),
            _ => Array::new(),
        }
    }

    /// `addItemsFromPageTsConfig()`.
    fn add_items_from_page_ts_config(&self, r: &FormData, field: &str, mut items: Array) -> Array {
        let ts = Self::field_ts_config(r, field);
        let Some(Value::Array(add_items)) = ts.get(&Key::from("addItems.")) else {
            return items;
        };
        if add_items.is_empty() {
            return items;
        }
        for (value, label) in add_items.iter() {
            let value = key_string(value);
            if value.ends_with('.') {
                continue;
            }
            let mut icon = Value::Null;
            let mut group = Value::Null;
            if let Some(Value::Array(sub)) = add_items.get(&Key::from(format!("{value}.").as_str()))
            {
                if filled(sub, "icon") {
                    icon = sub.get(&Key::from("icon")).cloned().unwrap_or(Value::Null);
                }
                if filled(sub, "group") {
                    group = sub.get(&Key::from("group")).cloned().unwrap_or(Value::Null);
                }
            }
            let mut item = Array::new();
            item.insert("label", label.clone());
            item.insert("value", Key::from(value.as_str()).to_value());
            item.insert("icon", icon);
            item.insert("group", group);
            items.push(item);
        }
        items
    }

    /// `addItemsFromFolder()`.
    fn add_items_from_folder(
        &self,
        r: &FormData,
        field: &str,
        items: Array,
    ) -> Result<Array, Error> {
        if r.filled(&[
            "processedTca",
            "columns",
            field,
            "config",
            "fileFolderConfig",
            "folder",
        ]) {
            return Err(Error::unsupported(
                "select items from a folder (fileFolderConfig)",
            ));
        }
        Ok(items)
    }

    /// `addItemsFromForeignTable()`.
    fn add_items_from_foreign_table(
        &self,
        r: &FormData,
        field: &str,
        mut items: Array,
    ) -> Result<Array, Error> {
        let Some(Value::String(foreign)) = r
            .at(&["processedTca", "columns", field, "config", "foreign_table"])
            .cloned()
        else {
            return Ok(items);
        };
        if foreign.is_empty() {
            return Ok(items);
        }
        let foreign = String::from_utf8_lossy(&foreign).into_owned();
        let mut prefix = String::new();
        if r.filled(&[
            "processedTca",
            "columns",
            field,
            "config",
            "foreign_table_prefix",
        ]) {
            prefix = self.sl(&r.string(&[
                "processedTca",
                "columns",
                field,
                "config",
                "foreign_table_prefix",
            ]))?;
        }
        let rows = self.fetch_foreign_table_rows(r, field, None, 0, false)?;
        let group_field = r.string(&[
            "processedTca",
            "columns",
            field,
            "config",
            "foreign_table_item_group",
        ]);
        let schema = self.utility.schema(&foreign);
        for row in rows {
            if typo3_backend_utility::php::get_int(&row, "t3ver_state") == 2 {
                continue;
            }
            if schema
                .as_ref()
                .is_some_and(|s| !s.ctrl_string("selicon_field").is_empty())
            {
                return Err(Error::unsupported("selicon_field of foreign tables"));
            }
            let ctrl = self
                .shell
                .scope
                .instance
                .tca
                .ctrl(&foreign)
                .cloned()
                .unwrap_or_default();
            let icon = self
                .shell
                .scope
                .backend
                .icon_factory
                .map_record_type_to_icon_identifier(&foreign, &row, &ctrl)
                .map_err(crate::view::fluid_error)?;
            let title = typo3_backend_utility::record::get_record_title(
                &self.utility,
                &foreign,
                &row,
                false,
                true,
            )?;
            let mut item = Array::new();
            item.insert("label", format!("{prefix}{title}"));
            item.insert(
                "value",
                row.get(&Key::from("uid")).cloned().unwrap_or(Value::Null),
            );
            item.insert("icon", icon);
            item.insert(
                "group",
                if group_field.is_empty() {
                    Value::Null
                } else {
                    row.get(&Key::from(group_field.as_str()))
                        .cloned()
                        .unwrap_or(Value::Null)
                },
            );
            item.insert("_row", row);
            items.push(item);
        }
        Ok(items)
    }

    /// `fetchForeignTableRows()` with `buildForeignTableQueryBuilder()` and
    /// `processForeignTableClause()`.
    fn fetch_foreign_table_rows(
        &self,
        r: &FormData,
        field: &str,
        limit: Option<i64>,
        offset: i64,
        apply_page_ts_config: bool,
    ) -> Result<Vec<Array>, Error> {
        let foreign = r.string(&["processedTca", "columns", field, "config", "foreign_table"]);
        if foreign.is_empty() {
            return Ok(Vec::new());
        }
        let Some(schema) = self.utility.schema(&foreign) else {
            return Err(Error::exception(
                "UnexpectedValueException",
                1439569743,
                format!(
                    "Field {field} of table {} reference to foreign table {foreign}, but this table is not defined in TCA",
                    r.table()
                ),
            ));
        };
        let clause = self.process_foreign_table_clause(r, &foreign, field)?;
        let connection = &self.shell.scope.instance.connection;
        let quote = |identifier: &str| connection.quote_identifier(identifier);
        let mut restrictions = Restrictions::default();
        restrictions.add(Restriction::Deleted);
        restrictions.add(Restriction::Workspace {
            workspace_id: self.user(|user| user.workspace.max(0)),
            include_all_versioned_records: false,
        });
        let mut query = self.utility.auth.database.query_builder(restrictions);
        // getCommonSelectFields()
        let mut fields: Vec<String> = vec!["uid".into(), "pid".into()];
        if schema.has_label() {
            for name in schema.all_label_field_names() {
                fields.push(name);
            }
        }
        if schema.supports_sub_schema()
            && let Some(type_field) = schema.type_field()
        {
            fields.push(type_field);
        }
        if schema.is_workspace_aware() {
            fields.push("t3ver_state".into());
            fields.push("t3ver_wsid".into());
        }
        for key in ["selicon_field", "typeicon_column"] {
            let value = schema.ctrl_string(key);
            if !value.is_empty() {
                fields.push(value);
            }
        }
        for capability in [
            schema.soft_delete_field(),
            schema.disabled_field(),
            schema.start_time_field(),
            schema.end_time_field(),
            schema.user_group_field(),
        ]
        .into_iter()
        .flatten()
        {
            fields.push(capability);
        }
        let mut unique: Vec<String> = Vec::new();
        for name in fields {
            if !unique.contains(&name) {
                unique.push(name);
            }
        }
        let select: Vec<String> = unique
            .iter()
            .map(|name| quote(&format!("{foreign}.{name}")))
            .collect();
        query.select_literal(select).from(&foreign, None);
        if !clause.where_clause.is_empty() {
            query.and_where(clause.where_clause.clone());
        }
        let mut order_by: Vec<(String, String)> = Vec::new();
        if !clause.order_by.is_empty() {
            for (name, order) in &clause.order_by {
                order_by.push((name.clone(), order.clone()));
            }
        } else if let Some(default) = schema.default_sorting() {
            for (name, order) in typo3_datahandler::relation::parse_order_by_raw(&default) {
                if !name.is_empty() {
                    order_by.push((format!("{foreign}.{name}"), order.unwrap_or_default()));
                }
            }
        }
        let mut inner_order = Vec::new();
        for (name, order) in &order_by {
            inner_order.push(order_sql(&quote(name), order));
        }
        let mut inner_limit = String::new();
        if let Some(limit) = &clause.limit {
            match limit.get(1) {
                Some(count) if *count != 0 => {
                    inner_limit = format!(" LIMIT {count} OFFSET {}", limit[0])
                }
                _ => {
                    if let Some(count) = limit.first().filter(|c| **c != 0) {
                        inner_limit = format!(" LIMIT {count}");
                    }
                }
            }
        }
        let root_level = schema.root_level();
        if root_level == 1 {
            let parameter = query.create_named_parameter(0);
            query.and_where(format!(
                "{} = {parameter}",
                quote(&format!("{foreign}.pid"))
            ));
        } else if root_level != -1 {
            let perms = self.utility.page_perms_clause(Permission::PAGE_SHOW);
            query.and_where(typo3_backend_utility::record::strip_logical_operator_prefix(&perms));
            if foreign != "pages" {
                query.from("pages", None);
                query.and_where(format!(
                    "{} = {}",
                    quote("pages.uid"),
                    quote(&format!("{foreign}.pid"))
                ));
            }
        }
        let mut inner = query
            .get_sql()
            .map_err(typo3_backend_utility::database_error)?;
        let mut parameters: Vec<(String, typo3_database::Value)> = query.parameters().to_vec();
        if !inner_order.is_empty() {
            inner.push_str(&format!(" ORDER BY {}", inner_order.join(", ")));
        }
        inner.push_str(&inner_limit);
        let mut outer_conditions = Vec::new();
        if apply_page_ts_config {
            let ts = Self::field_ts_config(r, field);
            for (key, operator) in [("keepItems", "IN"), ("removeItems", "NOT IN")] {
                let Some(Value::String(list)) = ts.get(&Key::from(key)) else {
                    continue;
                };
                let uids: Vec<i64> = trim_explode(",", &String::from_utf8_lossy(list), false)
                    .iter()
                    .filter(|uid| {
                        let int = to_int(&Value::from(uid.as_str()));
                        int > 0 && int.to_string() == **uid
                    })
                    .map(|uid| to_int(&Value::from(uid.as_str())))
                    .collect();
                if uids.is_empty() {
                    if key == "keepItems" {
                        return Ok(Vec::new());
                    }
                    continue;
                }
                outer_conditions.push(format!(
                    "{} {operator} ({})",
                    quote("joined_table.uid"),
                    uids.iter()
                        .map(i64::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        }
        let mut sql = format!(
            "SELECT {}.* FROM ({inner}) {} INNER JOIN {} {} ON {} = {}",
            quote("joined_table"),
            quote("inner_table_alias"),
            quote(&foreign),
            quote("joined_table"),
            quote("joined_table.uid"),
            quote("inner_table_alias.uid"),
        );
        if !outer_conditions.is_empty() {
            sql.push_str(&format!(" WHERE {}", outer_conditions.join(" AND ")));
        }
        let mut outer_order = Vec::new();
        for (name, order) in &order_by {
            let name = match name.split_once('.') {
                Some((_, rest)) => rest.to_string(),
                None => name.clone(),
            };
            outer_order.push(order_sql(&quote(&format!("joined_table.{name}")), order));
        }
        if limit.is_some() {
            outer_order.push(format!("{} ASC", quote("joined_table.uid")));
        }
        if !outer_order.is_empty() {
            sql.push_str(&format!(" ORDER BY {}", outer_order.join(", ")));
        }
        if let Some(limit) = limit {
            sql.push_str(&format!(" LIMIT {limit} OFFSET {offset}"));
        }
        parameters.retain(|_| true);
        let rows = connection
            .fetch_all(&sql, &parameters)
            .map_err(typo3_backend_utility::database_error)?;
        Ok(rows
            .iter()
            .map(typo3_authentication::row_to_array)
            .collect())
    }

    /// `processForeignTableClause()`.
    fn process_foreign_table_clause(
        &self,
        r: &FormData,
        foreign: &str,
        field: &str,
    ) -> Result<ForeignTableClause, Error> {
        let connection = &self.shell.scope.instance.connection;
        let mut clause = String::new();
        if let Some(Value::String(where_clause)) = r
            .at(&[
                "processedTca",
                "columns",
                field,
                "config",
                "foreign_table_where",
            ])
            .cloned()
            && !where_clause.is_empty()
        {
            clause =
                quote_database_identifiers(connection, &String::from_utf8_lossy(&where_clause));
            if clause.contains("###REC_FIELD_") {
                let parts: Vec<String> =
                    clause.split("###REC_FIELD_").map(str::to_string).collect();
                let mut result: Vec<String> = vec![parts[0].clone()];
                for part in parts.iter().skip(1) {
                    let (name, rest) = part.split_once("###").unwrap_or((part.as_str(), ""));
                    let row_key = if r.filled(&["flexParentDatabaseRow"]) {
                        "flexParentDatabaseRow"
                    } else {
                        "databaseRow"
                    };
                    let mut value = r
                        .at(&[row_key, name])
                        .cloned()
                        .unwrap_or_else(|| Value::from(""));
                    if let Value::Array(values) = &value {
                        value = match values.get(&Key::Int(0)) {
                            Some(Value::Array(first)) => first
                                .get(&Key::from("uid"))
                                .cloned()
                                .unwrap_or_else(|| Value::from("")),
                            Some(first) => first.clone(),
                            None => Value::from(""),
                        };
                    }
                    let mut rest = rest.to_string();
                    let last = result.last_mut().expect("first part");
                    if last.ends_with('\'') && rest.starts_with('\'') {
                        last.pop();
                        rest.remove(0);
                    }
                    result.push(format!("{}{rest}", connection.quote(&to_string(&value))));
                }
                clause = result.concat();
            }
            let mut effective_pid = r.int(&["effectivePid"]);
            if clause.contains("###CURRENT_PID###") {
                if r.filled(&["flexParentDatabaseRow", "pid"]) {
                    effective_pid = r.int(&["flexParentDatabaseRow", "pid"]);
                } else if effective_pid == 0 && r.filled(&["databaseRow", "pid"]) {
                    effective_pid = r.int(&["databaseRow", "pid"]);
                }
            }
            let mut site_root = 0;
            for page in r.array(&["rootline"]).values() {
                if let Value::Array(page) = page
                    && filled(page, "is_siteroot")
                {
                    site_root = typo3_backend_utility::php::get_int(page, "uid");
                    break;
                }
            }
            let ts = Self::field_ts_config(r, field);
            let page_ts_config_id = if filled(&ts, "PAGE_TSCONFIG_ID") {
                typo3_backend_utility::php::get_int(&ts, "PAGE_TSCONFIG_ID")
            } else {
                0
            };
            let id_list: Vec<String> = if filled(&ts, "PAGE_TSCONFIG_IDLIST") {
                trim_explode(",", &string_of(&ts, "PAGE_TSCONFIG_IDLIST"), true)
                    .into_iter()
                    .filter(|id| can_be_interpreted_as_integer(&Value::from(id.as_str())))
                    .map(|id| to_int(&Value::from(id.as_str())).to_string())
                    .collect()
            } else {
                Vec::new()
            };
            let ts_string = if filled(&ts, "PAGE_TSCONFIG_STR") {
                connection.quote(&string_of(&ts, "PAGE_TSCONFIG_STR"))
            } else {
                String::new()
            };
            let uid = to_int(r.at(&["databaseRow", "uid"]).unwrap_or(&Value::Null));
            for (search, replace) in [
                ("###CURRENT_PID###", effective_pid.to_string()),
                ("###THIS_UID###", uid.to_string()),
                ("###SITEROOT###", site_root.to_string()),
                ("###PAGE_TSCONFIG_ID###", page_ts_config_id.to_string()),
                ("###PAGE_TSCONFIG_IDLIST###", id_list.join(",")),
                ("'###PAGE_TSCONFIG_STR###'", ts_string.clone()),
                ("###PAGE_TSCONFIG_STR###", ts_string.clone()),
            ] {
                clause = clause.replace(search, &replace);
            }
            if clause.contains("###SITE:") {
                return Err(Error::unsupported(
                    "###SITE:...### markers in foreign_table_where",
                ));
            }
        }
        let mut clause = format!(" {clause}");
        let mut result = ForeignTableClause::default();
        let captures = |expression: &str, subject: &str| -> Result<Option<Vec<String>>, Error> {
            let found = typo3_php::pcre::preg_match(expression.as_bytes(), subject.as_bytes())
                .map_err(|e| Error::engine(format!("{e:?}")))?;
            Ok(found.map(|groups| {
                (0..groups.len())
                    .map(|i| String::from_utf8_lossy(groups.get(i).unwrap_or(b"")).into_owned())
                    .collect()
            }))
        };
        if let Some(groups) = captures(
            "/^(.*)[[:space:]]+LIMIT[[:space:]]+([[:alnum:][:space:],._]+)$/is",
            &clause,
        )? {
            result.limit = Some(typo3_backend_utility::php::int_explode(
                groups[2].trim(),
                true,
            ));
            clause = groups[1].clone();
        }
        if let Some(groups) = captures(
            "/^(.*)[[:space:]]+ORDER[[:space:]]+BY[[:space:]]+([[:alnum:][:space:],._()\"]+)$/is",
            &clause,
        )? {
            result.order_by = typo3_datahandler::relation::parse_order_by_raw(groups[2].trim())
                .into_iter()
                .map(|(name, order)| (name, order.unwrap_or_default()))
                .collect();
            clause = groups[1].clone();
        }
        if captures(
            "/^(.*)[[:space:]]+GROUP[[:space:]]+BY[[:space:]]+([[:alnum:][:space:],._()\"]+)$/is",
            &clause,
        )?
        .is_some()
        {
            return Err(Error::unsupported("GROUP BY in foreign_table_where"));
        }
        let _ = foreign;
        result.where_clause = typo3_backend_utility::record::strip_logical_operator_prefix(&clause);
        Ok(result)
    }

    /// `removeItemsByKeepItemsPageTsConfig()`.
    fn remove_items_by_keep_items(&self, r: &FormData, field: &str, mut items: Array) -> Array {
        let ts = Self::field_ts_config(r, field);
        let Some(Value::String(keep)) = ts.get(&Key::from("keepItems")) else {
            return items;
        };
        if keep.is_empty() {
            return Array::new();
        }
        // ArrayUtility::keepItemsInArray(): items added later must not get the keys of removed ones
        let keep: Vec<String> = trim_explode(",", &String::from_utf8_lossy(keep), false);
        let keep: Vec<Key> = keep.iter().map(|k| Key::from(k.as_str())).collect();
        let keys: Vec<Key> = items.keys().cloned().collect();
        for key in keys {
            if !keep.contains(&value_key(&item_value(items.get(&key).unwrap()))) {
                items.remove(&key);
            }
        }
        items
    }

    /// `removeItemsByRemoveItemsPageTsConfig()`.
    fn remove_items_by_remove_items(&self, r: &FormData, field: &str, mut items: Array) -> Array {
        let ts = Self::field_ts_config(r, field);
        let Some(Value::String(remove)) = ts.get(&Key::from("removeItems")) else {
            return items;
        };
        if remove.is_empty() {
            return items;
        }
        let remove: Vec<Key> = trim_explode(",", &String::from_utf8_lossy(remove), true)
            .iter()
            .map(|k| Key::from(k.as_str()))
            .collect();
        let keys: Vec<Key> = items.keys().cloned().collect();
        for key in keys {
            let value = item_value(items.get(&key).unwrap());
            if remove.contains(&value_key(&value)) {
                items.remove(&key);
            }
        }
        items
    }

    /// `removeItemsByUserLanguageFieldRestriction()`.
    fn remove_items_by_user_language(&self, r: &FormData, field: &str, mut items: Array) -> Array {
        let language_field = r.string(&["processedTca", "ctrl", "languageField"]);
        if language_field.is_empty() || language_field != field {
            return items;
        }
        let keys: Vec<Key> = items.keys().cloned().collect();
        for key in keys {
            let value = to_int(&item_value(items.get(&key).unwrap()));
            if !self.user(|user| user.check_language_access(value)) {
                items.remove(&key);
            }
        }
        items
    }

    /// `removeItemsByUserAuthMode()`.
    fn remove_items_by_user_auth_mode(&self, r: &FormData, field: &str, mut items: Array) -> Array {
        if !matches!(
            r.at(&["processedTca", "columns", field, "config", "authMode"]),
            Some(Value::String(_))
        ) {
            return items;
        }
        let table = r.table();
        let keys: Vec<Key> = items.keys().cloned().collect();
        for key in keys {
            let value = to_string(&item_value(items.get(&key).unwrap()));
            if !typo3_backend_utility::access::check_auth_mode(&self.utility, &table, field, &value)
            {
                items.remove(&key);
            }
        }
        items
    }

    /// `removeItemsByDoktypeUserRestriction()`.
    fn remove_items_by_doktype_user_restriction(
        &self,
        r: &FormData,
        field: &str,
        mut items: Array,
    ) -> Array {
        if r.table() != "pages" || field != "doktype" || self.is_admin() {
            return items;
        }
        let allowed = self.user(|user| {
            user.group_data
                .get("pagetypes_select")
                .unwrap_or_default()
                .to_string()
        });
        let keys: Vec<Key> = items.keys().cloned().collect();
        for key in keys {
            let value = to_string(&item_value(items.get(&key).unwrap()));
            if !in_list(&allowed, &value) {
                items.remove(&key);
            }
        }
        items
    }

    /// `removeItemsByUserStorageRestriction()`.
    fn remove_items_by_user_storage_restriction(
        &self,
        r: &FormData,
        field: &str,
        items: Array,
    ) -> Result<Array, Error> {
        if r.string(&["processedTca", "columns", field, "config", "foreign_table"])
            == "sys_file_storage"
        {
            return Err(Error::unsupported("select fields of file storages"));
        }
        Ok(items)
    }

    /// `processDatabaseFieldValue()`.
    fn process_database_field_value(row: &Array, field: &str) -> Array {
        match row.get(&Key::from(field)) {
            None => Array::new(),
            Some(Value::Null) => Array::new(),
            Some(Value::Array(values)) => values.clone(),
            Some(value) => trim_explode(",", &to_string(value), true)
                .into_iter()
                .collect(),
        }
    }

    /// `getLiveUid()`.
    fn live_uid(&self, r: &FormData) -> Value {
        let uid = r
            .at(&["databaseRow", "uid"])
            .cloned()
            .unwrap_or(Value::Int(0));
        if self
            .utility
            .schema(&r.table())
            .is_some_and(|s| s.is_workspace_aware())
            && r.int(&["databaseRow", "t3ver_oid"]) > 0
        {
            return r.at(&["databaseRow", "t3ver_oid"]).cloned().unwrap_or(uid);
        }
        uid
    }

    /// A RelationHandler of the DataHandler port, run with the environment of the request.
    pub(super) fn with_relation_handler<R>(
        &self,
        f: impl FnOnce(
            &mut typo3_datahandler::relation::RelationHandler<'_, '_>,
        ) -> Result<R, typo3_datahandler::Error>,
    ) -> Result<R, Error> {
        crate::data_handler::with_environment(self.shell, |environment, user| {
            let ctx = typo3_datahandler::context::Ctx::new(environment, user);
            let mut handler =
                typo3_datahandler::relation::RelationHandler::new(&ctx, user.workspace.max(0));
            f(&mut handler).map_err(crate::data_handler::data_handler_error)
        })
    }

    /// `processSelectFieldValue()`.
    fn process_select_field_value(
        &self,
        r: &FormData,
        field: &str,
        static_values: &Array,
    ) -> Result<Array, Error> {
        let config = r.array(&["processedTca", "columns", field, "config"]);
        let current = match r.at(&["databaseRow", field]) {
            Some(Value::Array(values)) => values.clone(),
            _ => Array::new(),
        };
        if r.table() == "site"
            && let [Value::String(value)] = current.values().collect::<Vec<_>>()[..]
            && String::from_utf8_lossy(value).contains("%env(")
        {
            return Ok(current);
        }
        let mut new_values: Vec<Value> = Vec::new();
        for value in current.values() {
            if static_values.contains_key(&value_key(value)) {
                new_values.push(value.clone());
            }
        }
        let foreign = string_of(&config, "foreign_table");
        if !foreign.is_empty() {
            let list = current
                .values()
                .map(to_string)
                .collect::<Vec<_>>()
                .join(",");
            let non_id = filled(&config, "allowNonIdValues");
            if filled(&config, "MM") && r.command() != "new" {
                let mm = string_of(&config, "MM");
                let uid = r
                    .at(&["databaseRow", "uid"])
                    .cloned()
                    .unwrap_or(Value::Null);
                let table = r.table();
                let values = self.with_relation_handler(|handler| {
                    handler.register_non_table_values = non_id;
                    handler.start(&list, &foreign, &mm, &uid, &table, &config)?;
                    Ok(handler.value_array(false))
                })?;
                new_values.extend(values.into_iter().map(Value::from));
            } else {
                let uid = self.live_uid(r);
                let table = r.table();
                let values = self.with_relation_handler(|handler| {
                    handler.register_non_table_values = non_id;
                    handler.start(&list, &foreign, "", &uid, &table, &config)?;
                    Ok(handler.value_array(false))
                })?;
                let mut database_ids: Vec<String> = new_values.iter().map(to_string).collect();
                database_ids.extend(values);
                new_values = current
                    .values()
                    .filter(|value| database_ids.contains(&to_string(value)))
                    .cloned()
                    .collect();
            }
        }
        if filled(&config, "multiple") {
            return Ok(new_values.into_iter().collect());
        }
        // array_unique() keeps the first occurrence and its key
        let mut seen: Vec<String> = Vec::new();
        let mut result = Array::new();
        for (index, value) in new_values.into_iter().enumerate() {
            let string = to_string(&value);
            if !seen.contains(&string) {
                seen.push(string);
                result.insert(index as i64, value);
            }
        }
        Ok(result)
    }

    /// `translateLabels()`.
    fn translate_labels(&self, r: &FormData, items: Array, field: &str) -> Result<Array, Error> {
        let ts = Self::field_ts_config(r, field);
        let mut result = Array::new();
        for (key, item) in items.iter() {
            let item = match item {
                Value::Array(item) => item.clone(),
                _ => Array::new(),
            };
            let label_index = item
                .get(&Key::from("value"))
                .cloned()
                .unwrap_or_else(|| Value::from(""));
            let label = if matches!(&label_index, Value::String(s) if s.is_empty())
                && filled(&ts, "altLabels")
            {
                self.sl(&string_of(&ts, "altLabels"))?
            } else if let Some(alt) = ts
                .array_at(&["altLabels."])
                .and_then(|alt| alt.get(&value_key(&label_index)))
                .filter(|v| v.to_bool())
            {
                self.sl(&to_string(alt))?
            } else {
                self.sl(string_of(&item, "label").trim())?
            };
            let value = match item.get(&Key::from("value")) {
                Some(value) if !to_string(value).is_empty() => value.clone(),
                _ => Value::from(""),
            };
            let icon = match item.get(&Key::from("icon")) {
                Some(icon) if icon.to_bool() => icon.clone(),
                _ => Value::Null,
            };
            let group = item
                .get(&Key::from("group"))
                .cloned()
                .unwrap_or(Value::Null);
            let description = match item.get(&Key::from("description")) {
                Some(Value::String(text)) if !text.is_empty() && text != b"0" => {
                    Value::from(self.sl(&String::from_utf8_lossy(text))?)
                }
                Some(Value::Array(text)) if !text.is_empty() => {
                    let mut help = Array::new();
                    help.insert("title", self.sl(&string_of(text, "title"))?);
                    help.insert("description", self.sl(&string_of(text, "description"))?);
                    Value::Array(help)
                }
                Some(other) if other.to_bool() => other.clone(),
                _ => Value::Null,
            };
            let mut translated = Array::new();
            translated.insert("label", label);
            translated.insert("value", value);
            translated.insert("icon", icon);
            translated.insert("group", group);
            translated.insert("description", description);
            result.insert(key.clone(), translated);
        }
        Ok(result)
    }

    /// `addIconFromAltIcons()`.
    fn add_icon_from_alt_icons(&self, r: &FormData, mut items: Array, field: &str) -> Array {
        let ts = Self::field_ts_config(r, field);
        let Some(alt_icons) = ts.array_at(&["altIcons."]).cloned() else {
            return items;
        };
        let keys: Vec<Key> = items.keys().cloned().collect();
        for key in keys {
            if let Some(Value::Array(item)) = items.get_mut(&key)
                && let Some(icon) = alt_icons.get(&value_key(
                    &item
                        .get(&Key::from("value"))
                        .cloned()
                        .unwrap_or(Value::Null),
                ))
                && icon.to_bool()
            {
                item.insert("icon", icon.clone());
            }
        }
        items
    }

    /// `sanitizeItemArray()`.
    fn sanitize_item_array(
        &self,
        items: Option<&Value>,
        table: &str,
        field: &str,
    ) -> Result<Array, Error> {
        let items = match items {
            Some(Value::Array(items)) => items.clone(),
            _ => Array::new(),
        };
        for item in items.values() {
            if !matches!(item, Value::Array(_)) {
                return Err(Error::exception(
                    "UnexpectedValueException",
                    1439288036,
                    format!(
                        "An item in field {field} of table {table} is not an array as expected"
                    ),
                ));
            }
        }
        Ok(items)
    }

    /// `TcaSelectItems`.
    pub(super) fn tca_select_items(&self, r: &mut FormData) -> Result<(), Error> {
        let table = r.table();
        for (field, configuration) in r.array(&["processedTca", "columns"]).iter() {
            let Value::Array(configuration) = configuration else {
                continue;
            };
            let field = key_string(field);
            let mut field_config = configuration.clone();
            if string_of(&array_of(&field_config, "config"), "type") != "select"
                || string_of(&array_of(&field_config, "config"), "renderType") == "selectTree"
            {
                continue;
            }
            let items =
                self.sanitize_item_array(field_config.at(&["config", "items"]), &table, &field)?;
            field_config.set_at(&["config", "items"], items);
            let maxitems = typo3_datahandler::php::force_integer_in_range(
                field_config
                    .at(&["config", "maxitems"])
                    .unwrap_or(&Value::Int(0)),
                0,
                99999,
                0,
            );
            field_config.set_at(
                &["config", "maxitems"],
                if maxitems == 0 { 99999 } else { maxitems },
            );
            let items = self.add_items_from_folder(
                r,
                &field,
                field_config
                    .array_at(&["config", "items"])
                    .cloned()
                    .unwrap_or_default(),
            )?;
            field_config.set_at(&["config", "items"], items);
            let pointer_field = r.string(&["processedTca", "ctrl", "transOrigPointerField"]);
            let language_field = r.string(&["processedTca", "ctrl", "languageField"]);
            let for_default_language = field == pointer_field
                && !language_field.is_empty()
                && r.at(&["databaseRow", &language_field])
                    .map(to_int)
                    .unwrap_or(0)
                    <= 0;
            // the providers read the field configuration of the result, as upstream
            r.set(&["processedTca", "columns", &field], field_config.clone());
            if !for_default_language {
                let items = self.add_items_from_foreign_table(
                    r,
                    &field,
                    field_config
                        .array_at(&["config", "items"])
                        .cloned()
                        .unwrap_or_default(),
                )?;
                field_config.set_at(&["config", "items"], items);
            }
            if field_config
                .at(&["config", "itemsProcFunc"])
                .is_some_and(Value::to_bool)
                || field_config
                    .at(&["config", "itemsProcessors"])
                    .is_some_and(Value::to_bool)
            {
                let items = field_config
                    .array_at(&["config", "items"])
                    .cloned()
                    .unwrap_or_default();
                let items = self.resolve_items_processor_function(r, &field, items)?;
                field_config.set_at(&["config", "items"], items);
                field_config.unset_at(&["config", "itemsProcFunc"]);
                field_config.unset_at(&["config", "itemsProcessors"]);
            }
            let mut items = field_config
                .array_at(&["config", "items"])
                .cloned()
                .unwrap_or_default();
            items = self.remove_items_by_user_storage_restriction(r, &field, items)?;
            let removed_before = items.clone();
            items = self.remove_items_by_keep_items(r, &field, items);
            items = self.add_items_from_page_ts_config(r, &field, items);
            items = self.remove_items_by_remove_items(r, &field, items);
            items = self.remove_items_by_user_language(r, &field, items);
            items = self.remove_items_by_user_auth_mode(r, &field, items);
            items = self.remove_items_by_doktype_user_restriction(r, &field, items);
            let mut removed = Array::new();
            for (key, item) in removed_before.iter() {
                if !items.contains_key(key) {
                    removed.insert(key.clone(), item.clone());
                }
            }
            field_config.set_at(&["config", "items"], items.clone());
            let mut current =
                Self::process_database_field_value(&r.array(&["databaseRow"]), &field);
            if field_config
                .at(&["config", "MM"])
                .is_some_and(Value::to_bool)
                && r.command() != "new"
            {
                current = Array::new();
            }
            r.set(&["databaseRow", &field], current.clone());
            let mut static_values = Array::new();
            for item in items.values() {
                static_values.insert(value_key(&item_value(item)), Value::Array(items.clone()));
            }
            r.set(&["processedTca", "columns", &field], field_config.clone());
            let processed = self.process_select_field_value(r, &field, &static_values)?;
            r.set(&["databaseRow", &field], processed);
            let items = self.add_invalid_items_from_database(
                r,
                &table,
                &field,
                &field_config,
                &current,
                &removed,
            )?;
            field_config.set_at(&["config", "items"], items);
            if !(table == "sys_file_metadata" && field == "file") {
                let items = field_config
                    .array_at(&["config", "items"])
                    .cloned()
                    .unwrap_or_default();
                let items = self.translate_labels(r, items, &field)?;
                let items = self.add_icon_from_alt_icons(r, items, &field);
                field_config.set_at(&["config", "items"], items);
            }
            if table == "site"
                && let Some(Value::String(value)) = r.at(&["databaseRow", &field, "0"])
                && String::from_utf8_lossy(value).contains("%env(")
            {
                let value = Value::String(value.clone());
                let items = field_config
                    .array_at(&["config", "items"])
                    .cloned()
                    .unwrap_or_default();
                let items = self.label_env_placeholder(items, &value)?;
                field_config.set_at(&["config", "items"], items);
            }
            let items: Array = field_config
                .array_at(&["config", "items"])
                .cloned()
                .unwrap_or_default()
                .values()
                .cloned()
                .collect();
            let groups = field_config
                .array_at(&["config", "itemGroups"])
                .cloned()
                .unwrap_or_default();
            let sort = field_config
                .array_at(&["config", "sortItems"])
                .cloned()
                .unwrap_or_default();
            let items = self.group_and_sort_items(&items, &groups, &sort)?;
            field_config.set_at(&["config", "items"], items);
            r.set(&["processedTca", "columns", &field], field_config);
        }
        Ok(())
    }

    /// `TcaSelectItems::addInvalidItemsFromDatabase()`.
    fn add_invalid_items_from_database(
        &self,
        r: &FormData,
        _table: &str,
        field: &str,
        field_config: &Array,
        database_values: &Array,
        removed: &Array,
    ) -> Result<Array, Error> {
        let items = field_config
            .array_at(&["config", "items"])
            .cloned()
            .unwrap_or_default();
        let ts = Self::field_ts_config(r, field);
        if items.is_empty()
            || field_config
                .at(&["config", "renderType"])
                .map(to_string)
                .as_deref()
                != Some("selectSingle")
            || filled(&ts, "disableNoMatchingValueElement")
            || field_config
                .at(&["config", "disableNoMatchingValueElement"])
                .is_some_and(Value::to_bool)
        {
            return Ok(items);
        }
        let label = if ts.contains_key(&Key::from("noMatchingValue_label"))
            && !ts
                .get(&Key::from("noMatchingValue_label"))
                .unwrap()
                .is_null()
        {
            self.sl(string_of(&ts, "noMatchingValue_label").trim())?
        } else {
            format!(
                "[ {} ]",
                self.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.noMatchingLabel")?
            )
        };
        let known: Vec<String> = items
            .values()
            .chain(removed.values())
            .map(|item| to_string(&item_value(item)))
            .collect();
        let mut result = items;
        for value in database_values.values() {
            if known.contains(&to_string(value)) {
                continue;
            }
            let mut invalid = Array::new();
            invalid.insert(
                "label",
                crate::form_engine::sprintf_bytes(&label, std::slice::from_ref(value))
                    .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                    .unwrap_or_default(),
            );
            invalid.insert("value", value.clone());
            invalid.insert("icon", Value::Null);
            invalid.insert("group", "none");
            let mut unshifted = Array::new();
            unshifted.push(invalid);
            for item in result.values() {
                unshifted.push(item.clone());
            }
            // array_unshift() renumbers integer keys and keeps string keys
            let mut renumbered = Array::new();
            for (key, item) in unshifted.iter() {
                match key {
                    Key::Int(_) => renumbered.push(item.clone()),
                    Key::String(_) => renumbered.insert(key.clone(), item.clone()),
                }
            }
            result = renumbered;
        }
        Ok(result)
    }

    /// `SelectItemProcessor::groupAndSortItems()`.
    pub(crate) fn group_and_sort_items(
        &self,
        items: &Array,
        defined_groups: &Array,
        sort_orders: &Array,
    ) -> Result<Array, Error> {
        let all: Vec<Array> = items
            .values()
            .map(|item| match item {
                Value::Array(item) => select_item_to_array(item),
                _ => Array::new(),
            })
            .collect();
        let mut groups: Vec<(String, String)> = vec![("none".into(), String::new())];
        for (id, label) in defined_groups.iter() {
            let label = self.sl(&to_string(label))?;
            set_group(&mut groups, &key_string(id), label);
        }
        let mut grouped: Vec<(String, Vec<Array>)> = Vec::new();
        let mut current_group = "none".to_string();
        for item in &all {
            if is_divider(item) {
                match item.get(&Key::from("group")).filter(|g| !g.is_null()) {
                    Some(group) => {
                        current_group = to_string(group);
                        set_group(&mut groups, &current_group, string_of(item, "label"));
                    }
                    None => current_group = "none".into(),
                }
                continue;
            }
            let mut item = item.clone();
            if item.get(&Key::from("group")).is_none_or(Value::is_null) {
                item.insert("group", current_group.as_str());
            }
            let group = string_of(&item, "group");
            if !groups.iter().any(|(id, _)| *id == group) {
                groups.push((group.clone(), String::new()));
            }
            match grouped.iter_mut().find(|(id, _)| *id == group) {
                Some((_, list)) => list.push(item),
                None => grouped.push((group, vec![item])),
            }
        }
        if groups.len() == 1 {
            return Ok(self.sort_items(all, sort_orders)?.into_iter().collect());
        }
        let mut result = Array::new();
        for (id, label) in &groups {
            let Some((_, in_group)) = grouped.iter().find(|(group, _)| group == id) else {
                continue;
            };
            if in_group.is_empty() {
                continue;
            }
            if id != "none" {
                let mut divider = Array::new();
                divider.insert(
                    "label",
                    if label.is_empty() || label == "0" {
                        id.clone()
                    } else {
                        label.clone()
                    },
                );
                divider.insert("value", "--div--");
                divider.insert("group", id.as_str());
                result.push(divider);
            }
            for item in self.sort_items(in_group.clone(), sort_orders)? {
                result.push(item);
            }
        }
        Ok(result)
    }

    /// The first item is the one of the value an environment placeholder has.
    fn label_env_placeholder(&self, mut items: Array, value: &Value) -> Result<Array, Error> {
        let resolved = crate::site_writer::processed_placeholder(self.shell, value)?;
        let item = items.values().find_map(|item| match item {
            Value::Array(item) if string_of(item, "value") == resolved => Some(item.clone()),
            _ => None,
        });
        let Some(mut item) = item else {
            return Err(Error::exception(
                "RuntimeException",
                1764310149,
                format!(
                    "Invalid placeholder value \"{resolved}\" for \"{}\"",
                    to_string(value)
                ),
            ));
        };
        item.insert("value", value.clone());
        items.insert(0, item);
        Ok(items)
    }

    /// `SelectItemProcessor::sortItems()` by label or value in the collation of the user.
    fn sort_items(&self, mut items: Vec<Array>, orders: &Array) -> Result<Vec<Array>, Error> {
        for (order, direction) in orders.iter() {
            let order = key_string(order);
            if !["label", "value"].contains(&order.as_str())
                || !to_string(direction).eq_ignore_ascii_case("asc")
            {
                return Err(Error::unsupported(format!("sortItems by {order}")));
            }
            let collator = typo3_php::collator::Collator::new(self.shell.locale.name(), false);
            let supported = |item: &Array| collator.supports(&string_of(item, &order));
            if !items.iter().all(supported) {
                return Err(Error::unsupported(format!(
                    "sortItems in the collation of {}",
                    self.shell.locale.name()
                )));
            }
            items.sort_by(|a, b| collator.compare(&string_of(a, &order), &string_of(b, &order)));
        }
        Ok(items)
    }

    /// `TcaRadioItems`.
    pub(super) fn tca_radio_items(&self, r: &mut FormData) -> Result<(), Error> {
        let table = r.table();
        for (field, configuration) in r.array(&["processedTca", "columns"]).iter() {
            let Value::Array(configuration) = configuration else {
                continue;
            };
            let config = array_of(configuration, "config");
            if string_of(&config, "type") != "radio" {
                continue;
            }
            let field = key_string(field);
            let Some(Value::Array(items)) = config.get(&Key::from("items")) else {
                return Err(Error::exception(
                    "UnexpectedValueException",
                    1438594829,
                    format!(
                        "Radio field {field} of TCA table {table} must have 'config' 'items' definition"
                    ),
                ));
            };
            let mut new_items = Array::new();
            for (key, item) in items.iter() {
                let index = key_string(key);
                let Value::Array(item) = item else {
                    return Err(Error::exception(
                        "UnexpectedValueException",
                        1438607163,
                        format!(
                            "Item {index} of field {field} of TCA table {table} is not an array as expected"
                        ),
                    ));
                };
                if !item.contains_key(&Key::from("label")) {
                    return Err(Error::exception(
                        "UnexpectedValueException",
                        1438607164,
                        format!("Item {index} of field {field} of TCA table {table} has no label"),
                    ));
                }
                if !item.contains_key(&Key::from("value")) {
                    return Err(Error::exception(
                        "UnexpectedValueException",
                        1438607165,
                        format!("Item {index} of field {field} of TCA table {table} has no value"),
                    ));
                }
                let mut new_item = Array::new();
                new_item.insert("label", self.sl(string_of(item, "label").trim())?);
                new_item.insert(
                    "value",
                    item.get(&Key::from("value"))
                        .cloned()
                        .unwrap_or(Value::Null),
                );
                new_items.insert(key.clone(), new_item);
            }
            if filled(&config, "itemsProcFunc") || filled(&config, "itemsProcessors") {
                new_items = self.resolve_items_processor_function(r, &field, new_items)?;
                r.unset(&["processedTca", "columns", &field, "config", "itemsProcFunc"]);
                r.unset(&[
                    "processedTca",
                    "columns",
                    &field,
                    "config",
                    "itemsProcessors",
                ]);
            }
            let ts = Self::field_ts_config(r, &field);
            if let Some(Value::Array(alt)) = ts.get(&Key::from("altLabels.")) {
                for (key, label) in alt.iter() {
                    if let Some(Value::Array(item)) = new_items.get_mut(key)
                        && item.get(&Key::from("label")).is_some_and(|l| !l.is_null())
                    {
                        item.insert("label", self.sl(to_string(label).trim())?);
                    }
                }
            }
            r.set(
                &["processedTca", "columns", &field, "config", "items"],
                new_items,
            );
        }
        Ok(())
    }

    /// `TcaCheckboxItems`.
    pub(super) fn tca_checkbox_items(&self, r: &mut FormData) -> Result<(), Error> {
        let table = r.table();
        for (field, configuration) in r.array(&["processedTca", "columns"]).iter() {
            let Value::Array(configuration) = configuration else {
                continue;
            };
            let mut config = array_of(configuration, "config");
            if string_of(&config, "type") != "check" {
                continue;
            }
            let field = key_string(field);
            if !matches!(config.get(&Key::from("items")), Some(Value::Array(_))) {
                config.insert("items", Array::new());
            }
            let render_type = string_of(&config, "renderType");
            let mut new_items = Array::new();
            for (key, entry) in array_of(&config, "items").iter() {
                let index = key_string(key);
                let Value::Array(entry) = entry else {
                    return Err(Error::exception(
                        "UnexpectedValueException",
                        1440499337,
                        format!(
                            "Item {index} of field {field} of TCA table {table} is not an array as expected"
                        ),
                    ));
                };
                if !entry.contains_key(&Key::from("label")) {
                    return Err(Error::exception(
                        "UnexpectedValueException",
                        1440499338,
                        format!("Item {index} of field {field} of TCA table {table} has no label"),
                    ));
                }
                let mut item = Array::new();
                item.insert("label", self.sl(string_of(entry, "label").trim())?);
                if render_type == "checkboxToggle" {
                } else if render_type == "checkboxLabeledToggle" {
                    if entry.contains_key(&Key::from("labelChecked")) {
                        item.insert("labelChecked", self.sl(&string_of(entry, "labelChecked"))?);
                    }
                    if entry.contains_key(&Key::from("labelUnchecked")) {
                        item.insert(
                            "labelUnchecked",
                            self.sl(&string_of(entry, "labelUnchecked"))?,
                        );
                    }
                } else {
                    for name in ["iconIdentifierChecked", "iconIdentifierUnchecked"] {
                        if let Some(value) = entry.get(&Key::from(name)) {
                            item.insert(name, value.clone());
                        }
                    }
                }
                item.insert(
                    "invertStateDisplay",
                    entry
                        .get(&Key::from("invertStateDisplay"))
                        .is_some_and(Value::to_bool),
                );
                new_items.insert(key.clone(), item);
            }
            if filled(&config, "itemsProcFunc") || filled(&config, "itemsProcessors") {
                r.set(
                    &["processedTca", "columns", &field, "config"],
                    config.clone(),
                );
                new_items = self.resolve_items_processor_function(r, &field, new_items)?;
                r.unset(&["processedTca", "columns", &field, "config", "itemsProcFunc"]);
                r.unset(&[
                    "processedTca",
                    "columns",
                    &field,
                    "config",
                    "itemsProcessors",
                ]);
            }
            let ts = Self::field_ts_config(r, &field);
            if let Some(Value::Array(alt)) = ts.get(&Key::from("altLabels.")) {
                for (key, label) in alt.iter() {
                    if let Some(Value::Array(item)) = new_items.get_mut(key)
                        && item.get(&Key::from("label")).is_some_and(|l| !l.is_null())
                    {
                        item.insert("label", self.sl(&to_string(label))?);
                    }
                }
            }
            r.set(
                &["processedTca", "columns", &field, "config", "items"],
                new_items,
            );
        }
        Ok(())
    }

    /// `TcaSelectTreeItems`: the tree is only compiled when `selectTreeCompileItems` is set, by the
    /// AJAX request of the tree element.
    pub(super) fn tca_select_tree_items(&self, r: &mut FormData) -> Result<(), Error> {
        for (field, configuration) in r.array(&["processedTca", "columns"]).iter() {
            let Value::Array(configuration) = configuration else {
                continue;
            };
            let mut field_config = configuration.clone();
            let config = array_of(&field_config, "config");
            if string_of(&config, "type") != "select"
                || string_of(&config, "renderType") != "selectTree"
            {
                continue;
            }
            let field = key_string(field);
            let maxitems = typo3_datahandler::php::force_integer_in_range(
                config.get(&Key::from("maxitems")).unwrap_or(&Value::Int(0)),
                0,
                99999,
                0,
            );
            field_config.set_at(
                &["config", "maxitems"],
                if maxitems == 0 { 99999 } else { maxitems },
            );
            field_config = self.parse_starting_points_from_site_configuration(r, field_config)?;
            field_config = override_tree_config_from_page_ts_config(r, &field, field_config);
            let values = Self::process_database_field_value(&r.array(&["databaseRow"]), &field);
            r.set(&["databaseRow", &field], values);
            if !field_config
                .at(&["config", "treeConfig", "dataProvider"])
                .is_some_and(Value::to_bool)
                || field_config
                    .at(&["config", "foreign_table"])
                    .is_some_and(Value::to_bool)
            {
                r.set(&["processedTca", "columns", &field], field_config.clone());
                let values = self.process_select_field_value(r, &field, &Array::new())?;
                r.set(&["databaseRow", &field], values);
            }
            r.set(&["processedTca", "columns", &field], field_config.clone());
            if r.filled(&["selectTreeCompileItems"]) {
                let field_config = self.compile_select_tree_items(r, &field, field_config)?;
                r.set(&["processedTca", "columns", &field], field_config);
                continue;
            }
            let selectable = self.has_selectable_tree_items(r, &field)?;
            field_config.insert("_hasSelectableItems", selectable);
            r.set(&["processedTca", "columns", &field], field_config);
        }
        Ok(())
    }

    /// `TcaCategory`.
    pub(super) fn tca_category(&self, r: &mut FormData) -> Result<(), Error> {
        let table = r.table();
        for (field, configuration) in r.array(&["processedTca", "columns"]).iter() {
            let Value::Array(configuration) = configuration else {
                continue;
            };
            if configuration
                .at(&["config", "type"])
                .map(to_string)
                .as_deref()
                != Some("category")
                || configuration
                    .at(&["config", "renderType"])
                    .is_some_and(|v| !v.is_null())
            {
                continue;
            }
            let field = key_string(field);
            // initializeDefaultFieldConfig()
            let mut defaults = Array::new();
            defaults.set_at(&["config", "treeConfig", "parentField"], "parent");
            defaults.set_at(&["config", "treeConfig", "appearance", "expandAll"], true);
            defaults.set_at(&["config", "treeConfig", "appearance", "showHeader"], true);
            defaults.set_at(&["config", "treeConfig", "appearance", "maxLevels"], 99);
            let mut field_config =
                typo3_php::standard::array_replace_recursive(&defaults, configuration);
            let maxitems = typo3_datahandler::php::force_integer_in_range(
                field_config
                    .at(&["config", "maxitems"])
                    .unwrap_or(&Value::Int(0)),
                0,
                99999,
                0,
            );
            field_config.set_at(
                &["config", "maxitems"],
                if maxitems == 0 { 99999 } else { maxitems },
            );
            field_config = self.parse_starting_points_from_site_configuration(r, field_config)?;
            field_config = override_tree_config_from_page_ts_config(r, &field, field_config);
            let values = Self::process_database_field_value(&r.array(&["databaseRow"]), &field);
            r.set(&["databaseRow", &field], values.clone());
            // processCategoryFieldValue()
            let config = array_of(&field_config, "config");
            let row = r.array(&["databaseRow"]);
            let list = Value::from(values.values().map(to_string).collect::<Vec<_>>().join(","));
            let found = self.with_relation_handler(|handler| {
                handler.initialize_for_field_record(&table, &config, &row, &list)?;
                Ok(handler.value_array(false))
            })?;
            let mut new_values: Vec<String> = found;
            if !filled(&config, "MM") || r.command() == "new" {
                new_values = values
                    .values()
                    .map(to_string)
                    .filter(|value| new_values.contains(value))
                    .collect();
            }
            let mut unique = Array::new();
            let mut seen = Vec::new();
            for (index, value) in new_values.into_iter().enumerate() {
                if !seen.contains(&value) {
                    seen.push(value.clone());
                    unique.insert(index as i64, value);
                }
            }
            r.set(&["databaseRow", &field], unique);
            r.set(&["processedTca", "columns", &field], field_config.clone());
            let static_items =
                self.sanitize_item_array(field_config.at(&["config", "items"]), &table, &field)?;
            let ts_items = self.add_items_from_page_ts_config(r, &field, Array::new());
            if !static_items.is_empty() || !ts_items.is_empty() {
                return Err(Error::exception(
                    "RuntimeException",
                    1627336557,
                    format!(
                        "Static items are not supported for field {field} from table {table} with type category"
                    ),
                ));
            }
            if r.filled(&["selectTreeCompileItems"]) {
                let items = self.compile_category_tree_items(r, &field)?;
                r.set(
                    &["processedTca", "columns", &field, "config", "items"],
                    items,
                );
                continue;
            }
            let selectable = self.has_selectable_tree_items(r, &field)?;
            r.set(
                &["processedTca", "columns", &field, "_hasSelectableItems"],
                selectable,
            );
        }
        Ok(())
    }

    /// `hasSelectableTreeItems()`.
    fn has_selectable_tree_items(&self, r: &FormData, field: &str) -> Result<bool, Error> {
        let config = r.array(&["processedTca", "columns", field, "config"]);
        if filled(&config, "showIfEmpty") {
            return Ok(true);
        }
        let table = r.table();
        let mut items = self.sanitize_item_array(config.get(&Key::from("items")), &table, field)?;
        items = self.remove_items_by_keep_items(r, field, items);
        items = self.add_items_from_page_ts_config(r, field, items);
        items = self.remove_items_by_remove_items(r, field, items);
        items = self.remove_items_by_user_language(r, field, items);
        items = self.remove_items_by_user_auth_mode(r, field, items);
        items = self.remove_items_by_doktype_user_restriction(r, field, items);
        let has_foreign = filled(&config, "foreign_table");
        for item in items.values() {
            let value = to_string(&item_value(item));
            if !value.is_empty()
                && value != "--div--"
                && (!has_foreign || to_int(&Value::from(value.as_str())) > 0)
            {
                return Ok(true);
            }
        }
        let batch = if self.user(|user| user.workspace) != 0
            || config.contains_key(&Key::from("authMode"))
            || r.string(&["processedTca", "ctrl", "languageField"]) == field
            || (table == "pages" && field == "doktype")
        {
            100
        } else {
            1
        };
        let mut offset = 0;
        loop {
            let rows = self.fetch_foreign_table_rows(r, field, Some(batch), offset, true)?;
            for row in &rows {
                let uid = typo3_backend_utility::php::get_int(row, "uid");
                if uid <= 0 || typo3_backend_utility::php::get_int(row, "t3ver_state") == 2 {
                    continue;
                }
                let mut candidate = Array::new();
                let mut item = Array::new();
                item.insert(
                    "value",
                    row.get(&Key::from("uid")).cloned().unwrap_or(Value::Null),
                );
                candidate.push(item);
                candidate = self.remove_items_by_user_language(r, field, candidate);
                candidate = self.remove_items_by_user_auth_mode(r, field, candidate);
                candidate = self.remove_items_by_doktype_user_restriction(r, field, candidate);
                if !candidate.is_empty() {
                    return Ok(true);
                }
            }
            offset += batch;
            if rows.len() as i64 != batch {
                break;
            }
        }
        Ok(false)
    }

    /// `parseStartingPointsFromSiteConfiguration()`.
    fn parse_starting_points_from_site_configuration(
        &self,
        r: &FormData,
        field_config: Array,
    ) -> Result<Array, Error> {
        if let Some(points) = field_config.at(&["config", "treeConfig", "startingPoints"])
            && to_string(points).contains("###SITE:")
            && matches!(r.site.as_ref(), crate::page_context::BackendSite::Site(_))
        {
            return Err(Error::unsupported(
                "###SITE:...### starting points of trees",
            ));
        }
        Ok(field_config)
    }

    /// `TcaLanguage`.
    pub(super) fn tca_language(&self, r: &mut FormData) -> Result<(), Error> {
        let table = r.table();
        for (field, configuration) in r.array(&["processedTca", "columns"]).iter() {
            let Value::Array(configuration) = configuration else {
                continue;
            };
            if configuration
                .at(&["config", "type"])
                .map(to_string)
                .as_deref()
                != Some("language")
            {
                continue;
            }
            let field = key_string(field);
            let mut field_config = configuration.clone();
            let user_items =
                self.sanitize_item_array(field_config.at(&["config", "items"]), &table, &field)?;
            let mut site_languages: Vec<(i64, String, String)> = Vec::new();
            if r.int(&["effectivePid"]) == 0 {
                for site in self.shell.scope.instance.sites().sites.values() {
                    for language in site.languages.values() {
                        match site_languages
                            .iter_mut()
                            .find(|(id, _, _)| *id == language.language_id)
                        {
                            Some((_, title, _)) => {
                                title.push_str(&format!(
                                    ", {} [Site: {}]",
                                    language.title, site.identifier
                                ));
                            }
                            None => site_languages.push((
                                language.language_id,
                                format!("{} [Site: {}]", language.title, site.identifier),
                                language.flag_identifier.clone(),
                            )),
                        }
                    }
                }
                site_languages.sort_by_key(|(id, _, _)| *id);
            } else if r.filled(&["systemLanguageRows"]) {
                let is_language_field =
                    field == r.string(&["processedTca", "ctrl", "languageField"]);
                let current = r.at(&["databaseRow", &field]).map(to_int).unwrap_or(0);
                let mut page_languages = Vec::new();
                if is_language_field && table != "pages" && r.filled(&["pageLanguageOverlayRows"]) {
                    for translation in r.array(&["pageLanguageOverlayRows"]).values() {
                        if let Value::Array(translation) = translation {
                            page_languages.push(
                                translation
                                    .get(&Key::from("sys_language_uid"))
                                    .map(to_int)
                                    .unwrap_or(0),
                            );
                        }
                    }
                }
                for (id, language) in r.array(&["systemLanguageRows"]).iter() {
                    let Key::Int(id) = id else { continue };
                    let Value::Array(language) = language else {
                        continue;
                    };
                    if *id == LANGUAGE_ALL {
                        continue;
                    }
                    let entry = (
                        *id,
                        string_of(language, "title"),
                        string_of(language, "flagIconIdentifier"),
                    );
                    if is_language_field && table == "pages" {
                        if *id == current {
                            site_languages.push(entry);
                        }
                    } else if is_language_field && !page_languages.is_empty() {
                        if *id == 0 || page_languages.contains(id) {
                            site_languages.push(entry);
                        }
                    } else {
                        site_languages.push(entry);
                    }
                }
            }
            let mut items = Array::new();
            if !site_languages.is_empty() {
                let mut group = Array::new();
                group.insert("label", "LLL:EXT:core/Resources/Private/Language/locallang_general.xlf:LGL.siteLanguages");
                group.insert("value", "--div--");
                items.push(group);
                for (id, title, flag) in &site_languages {
                    let mut item = Array::new();
                    item.insert("label", title.as_str());
                    item.insert("value", *id);
                    item.insert("icon", flag.as_str());
                    items.push(item);
                }
            }
            let has_all = r.isset(&["systemLanguageRows", "-1"]);
            if (table != "pages" && has_all) || !user_items.is_empty() {
                let mut group = Array::new();
                group.insert("label", "LLL:EXT:core/Resources/Private/Language/locallang_general.xlf:LGL.specialLanguages");
                group.insert("value", "--div--");
                items.push(group);
            }
            if table != "pages" && has_all {
                let mut item = Array::new();
                item.insert("label", "LLL:EXT:core/Resources/Private/Language/locallang_general.xlf:LGL.allLanguages");
                item.insert("value", LANGUAGE_ALL);
                item.insert("icon", "flags-multiple");
                items.push(item);
            }
            for item in user_items.values() {
                items.push(item.clone());
            }
            items = self.remove_items_by_keep_items(r, &field, items);
            items = self.add_items_from_page_ts_config(r, &field, items);
            items = self.remove_items_by_remove_items(r, &field, items);
            if items.is_empty() {
                field_config.set_at(&["config", "items"], items);
                r.set(&["processedTca", "columns", &field], field_config);
                continue;
            }
            let current = r.at(&["databaseRow", &field]).map(to_int).unwrap_or(0);
            if !items
                .values()
                .any(|item| to_int(&item_value(item)) == current)
            {
                let ts = Self::field_ts_config(r, &field);
                if !(filled(&ts, "disableNoMatchingValueElement")
                    || field_config
                        .at(&["config", "disableNoMatchingValueElement"])
                        .is_some_and(Value::to_bool))
                {
                    let label = if ts
                        .get(&Key::from("noMatchingValue_label"))
                        .is_some_and(|v| !v.is_null())
                    {
                        self.sl(string_of(&ts, "noMatchingValue_label").trim())?
                    } else {
                        format!(
                            "[ {} ]",
                            self.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.noMatchingValue")?
                        )
                    };
                    let mut invalid = Array::new();
                    invalid.insert(
                        "label",
                        crate::form_engine::sprintf_bytes(&label, &[Value::Int(current)])
                            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                            .unwrap_or_default(),
                    );
                    invalid.insert("value", current);
                    invalid.insert("icon", Value::Null);
                    let mut unshifted = Array::new();
                    unshifted.push(invalid);
                    for item in items.values() {
                        unshifted.push(item.clone());
                    }
                    items = unshifted;
                }
            }
            let mut list: Array = items.values().cloned().collect();
            if let Some((key, Value::Array(last))) =
                list.last().map(|(k, v)| (k.clone(), v.clone()))
                && to_string(
                    &last
                        .get(&Key::from("value"))
                        .cloned()
                        .unwrap_or(Value::Null),
                ) == "--div--"
            {
                list.remove(&key);
            }
            let list = self.translate_labels(r, list, &field)?;
            let list = self.add_icon_from_alt_icons(r, list, &field);
            field_config.set_at(&["config", "items"], list);
            r.set(&["processedTca", "columns", &field], field_config);
        }
        Ok(())
    }

    /// `TcaCountry`.
    pub(super) fn tca_country(&self, r: &mut FormData) -> Result<(), Error> {
        for (_, configuration) in r.array(&["processedTca", "columns"]).iter() {
            if let Value::Array(configuration) = configuration
                && configuration
                    .at(&["config", "type"])
                    .map(to_string)
                    .as_deref()
                    == Some("country")
            {
                return Err(Error::unsupported("country fields"));
            }
        }
        Ok(())
    }

    /// `TcaTtContentCtypeItemsRestrictionByBackendLayout`.
    pub(super) fn tca_tt_content_ctype_items_restriction(
        &self,
        r: &mut FormData,
    ) -> Result<(), Error> {
        if r.table() != "tt_content"
            || !r.filled(&["databaseRow", "CType"])
            || r.filled(&["isInlineChild"])
            || !r.filled(&["processedTca", "columns", "CType", "config", "items"])
        {
            return Ok(());
        }
        let page_id = if r.filled(&["effectivePid"]) {
            r.int(&["effectivePid"])
        } else {
            r.int(&["databaseRow", "pid"])
        };
        let cache = crate::page_layout::backend_layout::BackendLayoutCache::default();
        let layout = crate::page_layout::backend_layout::backend_layout_for_page(
            self.shell, &cache, page_id,
        )?;
        let default_col_pos = r
            .at(&["processedTca", "columns", "colPos", "config", "default"])
            .cloned();
        let current_col_pos = match r.at(&["databaseRow", "colPos"]) {
            Some(Value::Array(values)) => values
                .get(&Key::Int(0))
                .cloned()
                .or(default_col_pos)
                .map(|v| to_int(&v))
                .unwrap_or(0),
            None | Some(Value::Null) => default_col_pos.map(|v| to_int(&v)).unwrap_or(0),
            Some(value) => to_int(value),
        };
        let mut has_restrictions = false;
        if let Some(Value::Array(items)) =
            r.at(&["processedTca", "columns", "colPos", "config", "items"])
        {
            for item in items.values() {
                let configuration = crate::page_layout::backend_layout::col_pos_configuration(
                    &layout,
                    to_int(&item_value(item)),
                );
                if filled(&configuration, "allowedContentTypes")
                    || filled(&configuration, "disallowedContentTypes")
                {
                    has_restrictions = true;
                    break;
                }
            }
        }
        if has_restrictions {
            r.set(&["processedTca", "columns", "colPos", "onChange"], "reload");
        }
        let configuration =
            crate::page_layout::backend_layout::col_pos_configuration(&layout, current_col_pos);
        let current_type = r
            .at(&["databaseRow", "CType", "0"])
            .cloned()
            .unwrap_or_else(|| Value::from(""));
        let no_matching = self.sl(
            "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.noMatchingValue",
        )?;
        let new_label =
            crate::form_engine::sprintf_bytes(&no_matching, std::slice::from_ref(&current_type))
                .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                .unwrap_or_default();
        let is_current = |value: &Value| typo3_php::compare::identical(value, &current_type);
        let in_list_strict = |list: &[String], value: &Value| matches!(value, Value::String(s) if list.iter().any(|l| l.as_bytes() == s.as_slice()));
        if filled(&configuration, "allowedContentTypes") {
            let allowed =
                trim_explode(",", &string_of(&configuration, "allowedContentTypes"), true);
            let items = r.array(&["processedTca", "columns", "CType", "config", "items"]);
            for (key, item) in items.iter() {
                let value = item_value(item);
                let divider = matches!(&value, Value::String(s) if s == b"--div--");
                if !in_list_strict(&allowed, &value) && !divider && !is_current(&value) {
                    r.unset(&[
                        "processedTca",
                        "columns",
                        "CType",
                        "config",
                        "items",
                        &key_string(key),
                    ]);
                }
                if !in_list_strict(&allowed, &value) && !divider && is_current(&value) {
                    r.set(
                        &[
                            "processedTca",
                            "columns",
                            "CType",
                            "config",
                            "items",
                            &key_string(key),
                            "label",
                        ],
                        new_label.as_str(),
                    );
                }
            }
        }
        if filled(&configuration, "disallowedContentTypes") {
            let disallowed = trim_explode(
                ",",
                &string_of(&configuration, "disallowedContentTypes"),
                true,
            );
            let items = r.array(&["processedTca", "columns", "CType", "config", "items"]);
            for (key, item) in items.iter() {
                let value = item_value(item);
                if in_list_strict(&disallowed, &value) && !is_current(&value) {
                    r.unset(&[
                        "processedTca",
                        "columns",
                        "CType",
                        "config",
                        "items",
                        &key_string(key),
                    ]);
                }
                if in_list_strict(&disallowed, &value) && is_current(&value) {
                    r.set(
                        &[
                            "processedTca",
                            "columns",
                            "CType",
                            "config",
                            "items",
                            &key_string(key),
                            "label",
                        ],
                        new_label.as_str(),
                    );
                }
            }
        }
        Ok(())
    }

    /// `TcaTtContentColPosItemsRestrictionByBackendLayout`.
    pub(super) fn tca_tt_content_col_pos_items_restriction(
        &self,
        r: &mut FormData,
    ) -> Result<(), Error> {
        if r.table() != "tt_content"
            || !r.filled(&["databaseRow", "CType"])
            || r.filled(&["isInlineChild"])
            || r.string(&["processedTca", "columns", "colPos", "config", "type"]) != "select"
            || !r.filled(&["processedTca", "columns", "colPos", "config", "items"])
        {
            return Ok(());
        }
        let page_id = if r.filled(&["effectivePid"]) {
            r.int(&["effectivePid"])
        } else {
            r.int(&["databaseRow", "pid"])
        };
        let cache = crate::page_layout::backend_layout::BackendLayoutCache::default();
        let layout = crate::page_layout::backend_layout::backend_layout_for_page(
            self.shell, &cache, page_id,
        )?;
        let record_type = r.string(&["databaseRow", "CType", "0"]);
        let current = r.int(&["databaseRow", "colPos", "0"]);
        let no_matching = self.sl(
            "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.noMatchingValue",
        )?;
        let new_label = crate::form_engine::sprintf_bytes(&no_matching, &[Value::Int(current)])
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default();
        let items = r.array(&["processedTca", "columns", "colPos", "config", "items"]);
        for (key, item) in items.iter() {
            let value = to_int(&item_value(item));
            let configuration =
                crate::page_layout::backend_layout::col_pos_configuration(&layout, value);
            if configuration.is_empty() {
                continue;
            }
            let key = key_string(key);
            for (name, allowed) in [
                ("allowedContentTypes", true),
                ("disallowedContentTypes", false),
            ] {
                if !filled(&configuration, name) {
                    continue;
                }
                let list = trim_explode(",", &string_of(&configuration, name), true);
                let contained = list.contains(&record_type);
                let mismatch = if allowed { !contained } else { contained };
                if mismatch && current != value {
                    r.unset(&["processedTca", "columns", "colPos", "config", "items", &key]);
                }
                if mismatch && current == value {
                    r.set(
                        &[
                            "processedTca",
                            "columns",
                            "colPos",
                            "config",
                            "items",
                            &key,
                            "label",
                        ],
                        new_label.as_str(),
                    );
                }
            }
        }
        Ok(())
    }

    /// `TcaColumnsRemoveEmptyRelations`.
    pub(super) fn tca_columns_remove_empty_relations(&self, r: &mut FormData) -> Result<(), Error> {
        for (field, configuration) in r.array(&["processedTca", "columns"]).iter() {
            let Value::Array(configuration) = configuration else {
                continue;
            };
            let config = array_of(configuration, "config");
            let kind = string_of(&config, "type");
            if !["select", "category", "language"].contains(&kind.as_str()) {
                continue;
            }
            if filled(&config, "showIfEmpty") {
                continue;
            }
            let items = array_of(&config, "items");
            if kind == "language" {
                let mut count = 0;
                let mut multiple = false;
                for item in items.values() {
                    let value = item_value(item);
                    if to_string(&value) == "--div--" || to_int(&value) == LANGUAGE_ALL {
                        continue;
                    }
                    count += 1;
                    if count > 1 {
                        multiple = true;
                        break;
                    }
                }
                if multiple {
                    continue;
                }
            } else {
                let has_selectable = match configuration.get(&Key::from("_hasSelectableItems")) {
                    Some(value) if !value.is_null() => value.to_bool(),
                    _ => {
                        let has_foreign = filled(&config, "foreign_table");
                        items.values().any(|item| {
                            let value = match item {
                                Value::Array(item) => item
                                    .get(&Key::from("value"))
                                    .filter(|v| !v.is_null())
                                    .or_else(|| item.get(&Key::Int(1)))
                                    .map(to_string)
                                    .unwrap_or_default(),
                                _ => String::new(),
                            };
                            if value.is_empty() || value == "--div--" {
                                return false;
                            }
                            !has_foreign || to_int(&Value::from(value.as_str())) > 0
                        })
                    }
                };
                let from_tree_provider = string_of(&config, "renderType") == "selectTree"
                    && config
                        .at(&["treeConfig", "dataProvider"])
                        .is_some_and(Value::to_bool)
                    && !filled(&config, "foreign_table");
                if has_selectable || from_tree_provider {
                    continue;
                }
            }
            let field = key_string(field);
            if self.utility.shall_display_debug_information() {
                r.set(
                    &["processedTca", "columns", &field, "config", "readOnly"],
                    true,
                );
                r.set(
                    &[
                        "processedTca",
                        "columns",
                        &field,
                        "config",
                        "fieldInformation",
                        "noSelectableItemsAvailable",
                        "renderType",
                    ],
                    "noSelectableItemsAvailable",
                );
            } else {
                r.unset(&["processedTca", "columns", &field]);
            }
        }
        Ok(())
    }

    /// `TcaTablePermission`.
    pub(super) fn tca_table_permission(&self, r: &mut FormData) -> Result<(), Error> {
        let table = r.table();
        for (field, configuration) in r.array(&["processedTca", "columns"]).iter() {
            let Value::Array(configuration) = configuration else {
                continue;
            };
            let config = array_of(configuration, "config");
            if string_of(&config, "type") != "select"
                || string_of(&config, "renderType") != "tablePermission"
            {
                continue;
            }
            let select_field = string_of(&config, "selectFieldName");
            if !self
                .utility
                .schema(&table)
                .is_some_and(|schema| schema.has_field(&select_field))
            {
                return Err(Error::exception(
                    "InvalidArgumentException",
                    1720028589,
                    format!(
                        "renderType=\"tablePermission\" requires option \"selectFieldName\" to be set to an existing column of table {table}"
                    ),
                ));
            }
            let field = key_string(field);
            let row = r.array(&["databaseRow"]);
            let mut permissions = Array::new();
            for (permission, field) in [("modify", &field), ("select", &select_field)] {
                let mut tables = Array::new();
                let mut seen: Vec<String> = Vec::new();
                for table in Self::process_database_field_value(&row, field).values() {
                    let name = to_string(table);
                    if !seen.contains(&name) {
                        seen.push(name);
                        tables.push(table.clone());
                    }
                }
                permissions.insert(permission, tables);
            }
            r.set(&["databaseRow", &field], permissions);
        }
        Ok(())
    }
}

/// The parts of a `foreign_table_where` clause.
#[derive(Default)]
struct ForeignTableClause {
    where_clause: String,
    order_by: Vec<(String, String)>,
    limit: Option<Vec<i64>>,
}

fn order_sql(field: &str, order: &str) -> String {
    let order = order.to_uppercase();
    if order == "DESC" {
        format!("{field} DESC")
    } else {
        format!("{field} ASC")
    }
}

/// `QueryHelper::quoteDatabaseIdentifiers()`: `{#name}` as quoted identifier.
fn quote_database_identifiers(connection: &typo3_database::Connection, sql: &str) -> String {
    let mut out = String::new();
    let mut rest = sql;
    while let Some(start) = rest.find("{#") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        match after.find('}') {
            Some(end) => {
                out.push_str(&connection.quote_identifier(&after[..end]));
                rest = &after[end + 1..];
            }
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// Sets the label of a group, adding it at the end when it is new.
fn set_group(groups: &mut Vec<(String, String)>, id: &str, label: String) {
    match groups.iter_mut().find(|(group, _)| group == id) {
        Some((_, existing)) => *existing = label,
        None => groups.push((id.to_string(), label)),
    }
}

/// `SelectItem::fromTcaItemArray($item)->toArray()`.
fn select_item_to_array(item: &Array) -> Array {
    let get = |name: &str, index: i64| {
        item.get(&Key::from(name))
            .filter(|v| !v.is_null())
            .or_else(|| item.get(&Key::Int(index)).filter(|v| !v.is_null()))
            .cloned()
    };
    let mut result = Array::new();
    result.insert(
        "label",
        get("label", 0).map(|v| to_string(&v)).unwrap_or_default(),
    );
    result.insert("value", get("value", 1).unwrap_or(Value::Null));
    result.insert(
        "icon",
        get("icon", 2)
            .map(|v| Value::from(to_string(&v)))
            .unwrap_or(Value::Null),
    );
    result.insert(
        "iconOverlay",
        item.get(&Key::from("iconOverlay"))
            .filter(|v| !v.is_null())
            .map(|v| Value::from(to_string(v)))
            .unwrap_or(Value::Null),
    );
    result.insert(
        "group",
        get("group", 3)
            .map(|v| Value::from(to_string(&v)))
            .unwrap_or(Value::Null),
    );
    result.insert("description", get("description", 4).unwrap_or(Value::Null));
    result
}

/// `overrideConfigFromPageTSconfig()` of the trees.
fn override_tree_config_from_page_ts_config(
    r: &FormData,
    field: &str,
    mut field_config: Array,
) -> Array {
    let table = format!("{}.", r.table());
    let Some(Value::Array(ts)) = r
        .at(&[
            "pageTsConfig",
            "TCEFORM.",
            &table,
            &format!("{field}."),
            "config.",
            "treeConfig.",
        ])
        .cloned()
    else {
        return field_config;
    };
    if ts.is_empty() {
        return field_config;
    }
    if let Some(points) = ts
        .get(&Key::from("startingPoints"))
        .filter(|v| !v.is_null())
    {
        let mut unique: Vec<i64> = Vec::new();
        for id in typo3_backend_utility::php::int_explode(&to_string(points), false) {
            if !unique.contains(&id) {
                unique.push(id);
            }
        }
        field_config.set_at(
            &["config", "treeConfig", "startingPoints"],
            unique
                .iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(","),
        );
    }
    if let Some(value) = ts
        .at(&["appearance.", "expandAll"])
        .filter(|v| !v.is_null())
    {
        field_config.set_at(
            &["config", "treeConfig", "appearance", "expandAll"],
            value.to_bool(),
        );
    }
    if let Some(value) = ts
        .at(&["appearance.", "maxLevels"])
        .filter(|v| !v.is_null())
    {
        field_config.set_at(
            &["config", "treeConfig", "appearance", "maxLevels"],
            to_int(value),
        );
    }
    if let Some(value) = ts
        .at(&["appearance.", "nonSelectableLevels"])
        .filter(|v| !v.is_null())
    {
        field_config.set_at(
            &["config", "treeConfig", "appearance", "nonSelectableLevels"],
            value.clone(),
        );
    }
    field_config
}

/// `BackendLayoutView::determinePageId()`.
fn determine_page_id(
    engine: &FormEngine<'_, '_, '_>,
    table: &str,
    row: &Array,
) -> Result<Option<i64>, Error> {
    if row.is_empty() {
        return Ok(None);
    }
    let uid = string_of(row, "uid");
    if uid.starts_with("NEW") {
        let pid = row.get(&Key::from("pid")).cloned().unwrap_or(Value::Null);
        if to_int(&pid) < 0 {
            let mut query = engine
                .utility
                .auth
                .database
                .query_builder(Restrictions::default());
            let parameter = query.create_named_parameter(to_int(&pid).abs());
            let condition = query.expr().eq("uid", &parameter);
            query
                .select(&["pid"])
                .from(table, None)
                .and_where(condition);
            let value = query
                .fetch_one_value()
                .map_err(typo3_backend_utility::database_error)?;
            return Ok(Some(value.map(|v| v.as_int()).unwrap_or(0)));
        }
        return Ok(Some(to_int(&pid)));
    }
    if table == "pages" {
        return Ok(Some(to_int(
            row.get(&Key::from("uid")).unwrap_or(&Value::Null),
        )));
    }
    Ok(Some(to_int(
        row.get(&Key::from("pid")).unwrap_or(&Value::Null),
    )))
}

/// `BackendLayoutView::colPosListItemProcFunc()`.
pub(crate) fn col_pos_list_items(
    engine: &FormEngine<'_, '_, '_>,
    context: &ItemsProcessorContext<'_>,
    items: Array,
) -> Result<Array, Error> {
    let Some(page_id) = determine_page_id(engine, context.table, context.row)? else {
        return Ok(items);
    };
    let cache = crate::page_layout::backend_layout::BackendLayoutCache::default();
    let layout =
        crate::page_layout::backend_layout::backend_layout_for_page(engine.shell, &cache, page_id)?;
    match layout.structure.get(&Key::from("__items")) {
        Some(Value::Array(layout_items)) if !layout_items.is_empty() => Ok(layout_items.clone()),
        _ => Ok(items),
    }
}

/// `BackendLayoutView::addBackendLayoutItems()`.
pub(crate) fn backend_layout_items(
    engine: &FormEngine<'_, '_, '_>,
    context: &ItemsProcessorContext<'_>,
    mut items: Array,
) -> Result<Array, Error> {
    let page_id = determine_page_id(engine, context.table, context.row)?.unwrap_or(0);
    for (label, value, icon) in crate::page_layout::backend_layout::backend_layout_items(
        engine.shell,
        page_id,
        context.field,
    )? {
        let mut item = Array::new();
        item.insert("label", label);
        item.insert("value", value);
        item.insert("icon", icon);
        items.push(item);
    }
    Ok(items)
}
