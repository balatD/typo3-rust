//! `process_cmdmap()`: move, copy, localize, delete and undelete records, with the copying of
//! pages, translations and relations and the remapping of references afterwards.

use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::handler::{Instance, SortNumber, log_data};
use crate::hook::HookCommand;
use crate::log::{action, error as log_error, history_action};
use crate::permission::{PageContext, permission};
use crate::php::{self, array_at, get, int_at, string_at};
use crate::records::{Fields, version_state};
use crate::relation::Item;
use crate::schema::{RelationshipType, TranslationBehaviour};

impl<'c, 'a> Instance<'c, 'a> {
    /// `process_cmdmap()`.
    pub fn process_cmdmap(&mut self) -> Result<(), Error> {
        self.cmdmap_before_start_hooks()?;
        for hook in self.cmdmap_hooks() {
            self.run_hook(|context| hook.before_cmdmap(context))?;
        }
        let mut paste_datamap = Array::new();
        let cmdmap = self.s.cmdmap.clone();
        for (table, commands_by_id) in cmdmap.iter() {
            let table = php::key_string(table);
            if !self.check_modify_access_list(&table)? {
                self.log(
                    &table,
                    0,
                    action::UPDATE,
                    log_error::USER_ERROR,
                    "Attempt to modify table \"{table}\" without permission",
                    log_data(&[("table", Value::from(table.as_str()))]),
                    -1,
                )?;
                continue;
            }
            let Some(schema) = self.schema(&table) else {
                continue;
            };
            if schema.is_read_only() {
                continue;
            }
            let Value::Array(commands_by_id) = commands_by_id else {
                continue;
            };
            for (id, commands) in commands_by_id.iter() {
                let id = php::int(&id.to_value());
                let Value::Array(commands) = commands else {
                    continue;
                };
                if table == "pages" {
                    self.s.pagetree_needs_refresh = true;
                }
                for (command, value) in commands.iter() {
                    let command = php::key_string(command);
                    let mut value = value.clone();
                    let mut paste_update: Option<Array> = None;
                    let language_field = schema.language_field();
                    if let Value::Array(extended) = &value
                        && string_at(extended, "action") == "paste"
                    {
                        let mut update = array_at(extended, "update").cloned().unwrap_or_default();
                        if let Some(language_field) = &language_field {
                            let row = self.ctx.db.record(&table, id)?.unwrap_or_default();
                            let language_id = get(&update, language_field).cloned();
                            if let Some(language_id) = &language_id
                                && !language_id.is_null()
                                && php::identical(
                                    &Value::Int(php::int(language_id)),
                                    get(&row, language_field).unwrap_or(&Value::Null),
                                )
                            {
                                update.remove(&Key::from(language_field.as_str()));
                            }
                            if php::identical(
                                get(&row, language_field).unwrap_or(&Value::Null),
                                &Value::Int(-1),
                            ) && language_id.as_ref().map_or(0, php::int) == 0
                            {
                                update.insert(
                                    language_field.as_str(),
                                    get(&row, language_field).cloned().unwrap_or(Value::Null),
                                );
                            }
                        }
                        paste_update = Some(update);
                        value = get(extended, "target").cloned().unwrap_or(Value::Null);
                    }
                    let hook_command = HookCommand {
                        command: &command,
                        table: &table,
                        id,
                        paste_update: paste_update.as_ref(),
                    };
                    if command == "copy"
                        && !self.s.is_importing
                        && !self.s.bypass_access_check_for_records
                        && let Some(security) = self.ctx.env.security
                    {
                        security.before_copy(&table)?;
                    }
                    for hook in self.cmdmap_hooks() {
                        self.run_hook(|context| {
                            hook.pre_process_command(&hook_command, &mut value, context)
                        })?;
                    }
                    self.s.copy_mapping_array = Array::new();
                    let mut is_processed = false;
                    for hook in self.cmdmap_hooks() {
                        self.run_hook(|context| {
                            hook.process_command(
                                &hook_command,
                                &mut value,
                                &mut is_processed,
                                context,
                            )
                        })?;
                    }
                    match command.as_str() {
                        _ if is_processed => {}
                        "move" => {
                            self.move_record(&table, id, php::int(&value))?;
                            if let Some(update) = &paste_update
                                && id > 0
                            {
                                set_datamap(&mut paste_datamap, &table, id, update.clone());
                            }
                        }
                        "copy" => {
                            let target = match &value {
                                Value::Array(copy) => {
                                    get(copy, "target").cloned().unwrap_or(Value::Null)
                                }
                                other => other.clone(),
                            };
                            let ignore_localization = match &value {
                                Value::Array(copy) => php::bool_at(copy, "ignoreLocalization"),
                                _ => false,
                            };
                            if table == "pages" {
                                self.copy_pages(id, php::int(&target))?;
                            } else {
                                self.copy_record(
                                    &table,
                                    id,
                                    php::int(&target),
                                    true,
                                    &Array::new(),
                                    ignore_localization,
                                )?;
                            }
                            let proc_id =
                                php::path(&self.s.copy_mapping_array, &[&table, &id.to_string()])
                                    .map_or(0, php::int);
                            if let Some(update) = &paste_update
                                && proc_id > 0
                            {
                                set_datamap(&mut paste_datamap, &table, proc_id, update.clone());
                                for (proc_table, ids) in self.s.copy_mapping_array.clone().iter() {
                                    let proc_table = php::key_string(proc_table);
                                    let Value::Array(ids) = ids else {
                                        continue;
                                    };
                                    for copy_id in ids.values() {
                                        if php::int(copy_id) != proc_id
                                            && let Some(language_field) = &language_field
                                            && let Some(language) =
                                                get(update, language_field).filter(|v| !v.is_null())
                                        {
                                            let mut entry = php::array_path(
                                                &paste_datamap,
                                                &[&proc_table, &php::string(copy_id)],
                                            )
                                            .cloned()
                                            .unwrap_or_default();
                                            entry.insert(language_field.as_str(), language.clone());
                                            set_datamap(
                                                &mut paste_datamap,
                                                &proc_table,
                                                php::int(copy_id),
                                                entry,
                                            );
                                        }
                                    }
                                }
                            }
                        }
                        "localize" => {
                            let saved = self.s.use_trans_orig_pointer_field;
                            self.s.use_trans_orig_pointer_field = true;
                            self.localize(&table, id, php::int(&value))?;
                            self.s.use_trans_orig_pointer_field = saved;
                        }
                        "copyToLanguage" => {
                            let saved = self.s.use_trans_orig_pointer_field;
                            self.s.use_trans_orig_pointer_field = false;
                            self.localize(&table, id, php::int(&value))?;
                            self.s.use_trans_orig_pointer_field = saved;
                        }
                        "inlineLocalizeSynchronize" => {
                            if let Value::Array(command) = &value {
                                self.inline_localize_synchronize(&table, id, command)?;
                            }
                        }
                        "delete" => self.delete_action(&table, id, false, false)?,
                        "undelete" => self.undelete_record(&table, id)?,
                        "discard" | "version" => {
                            return Err(Error::unsupported(format!(
                                "the \"{command}\" command of workspaces"
                            )));
                        }
                        _ => {}
                    }
                    for hook in self.cmdmap_hooks() {
                        self.run_hook(|context| {
                            hook.post_process_command(
                                &hook_command,
                                &value,
                                &mut paste_datamap,
                                context,
                            )
                        })?;
                    }
                    let merged = php::merge_recursive_with_overrule(
                        &self.s.copy_mapping_array_merged,
                        &self.s.copy_mapping_array,
                    );
                    self.s.copy_mapping_array_merged = merged;
                }
            }
        }
        let mut copy = self.local_tce();
        copy.start_local(paste_datamap, Array::new());
        copy.process_datamap()?;
        self.s.error_log.extend(copy.s.error_log.clone());
        self.s.pagetree_needs_refresh |= copy.s.pagetree_needs_refresh;
        self.remap_listed_db_records()?;
        self.process_remap_stack()?;
        for hook in self.cmdmap_hooks() {
            self.run_hook(|context| hook.after_cmdmap(context))?;
        }
        if self.outermost {
            crate::refindex::update(self.ctx)?;
            self.ctx.process_clear_cache_queue()?;
            self.ctx.runtime.borrow_mut().nested_element_calls.clear();
        }
        Ok(())
    }

    /// Runs a data map in a local instance and returns it.
    fn run_local_datamap(&mut self, data: Array) -> Result<Instance<'c, 'a>, Error> {
        let mut copy = self.local_tce();
        copy.start_local(data, Array::new());
        copy.process_datamap()?;
        self.s.error_log.extend(copy.s.error_log.clone());
        self.s.pagetree_needs_refresh |= copy.s.pagetree_needs_refresh;
        Ok(copy)
    }

    /// The page a record is on, for the permission checks of commands.
    fn page_context_of(&self, table: &str, row: &Array) -> Result<Option<PageContext>, Error> {
        if table == "pages" {
            return Ok(Some(PageContext::Row(row.clone())));
        }
        let pid = int_at(row, "pid");
        if pid > 0 {
            return Ok(self.ctx.db.record("pages", pid)?.map(PageContext::Row));
        }
        Ok(Some(PageContext::RootPage))
    }

    /// `copyRecord()`.
    pub fn copy_record(
        &mut self,
        table: &str,
        uid: i64,
        dest_pid: i64,
        first: bool,
        override_values: &Array,
        ignore_localization: bool,
    ) -> Result<Option<i64>, Error> {
        let Some(schema) = self.schema(table) else {
            return Ok(None);
        };
        if uid == 0 || self.is_record_copied(table, uid) {
            return Ok(None);
        }
        let Some(row) = self.ctx.db.record(table, uid)? else {
            self.log(
                table,
                uid,
                action::INSERT,
                log_error::USER_ERROR,
                "Attempt to copy record \"{table}:{uid}\" which does not exist",
                log_data(&[("table", Value::from(table)), ("uid", Value::Int(uid))]),
                -1,
            )?;
            return Ok(None);
        };
        let Some(page) = self.page_context_of(table, &row)? else {
            self.log(
                table,
                uid,
                action::INSERT,
                log_error::USER_ERROR,
                "Attempt to copy record \"{table}:{uid}\" which is not assigned to a valid page",
                log_data(&[("table", Value::from(table)), ("uid", Value::Int(uid))]),
                -1,
            )?;
            return Ok(None);
        };
        if !self.has_page_context_permission(table, permission::PAGE_SHOW, &page, true)? {
            self.log(
                table,
                uid,
                action::INSERT,
                log_error::USER_ERROR,
                "Attempt to copy record \"{table}:{uid}\" without read permissions",
                log_data(&[("table", Value::from(table)), ("uid", Value::Int(uid))]),
                -1,
            )?;
            return Ok(None);
        }
        let tsc_pid =
            self.ctx
                .db
                .tsconfig_pid_value(table, &Value::Int(uid), &Value::Int(dest_pid))?;
        let destination = if tsc_pid > 0 {
            self.ctx.db.record("pages", tsc_pid)?.unwrap_or_default()
        } else {
            Array::new()
        };
        if !self.is_table_allowed_for_this_page(tsc_pid, table, &destination) {
            self.log(
                table,
                uid,
                action::INSERT,
                log_error::USER_ERROR,
                "Attempt to insert record \"{table}:{uid}\" on a page ({pid}) that can't store record type",
                log_data(&[("table", Value::from(table)), ("uid", Value::Int(uid)), ("pid", Value::Int(tsc_pid))]),
                -1,
            )?;
            return Ok(None);
        }
        let access = self.check_record_edit_access(table, &row, false, table != "pages")?;
        if !ignore_localization && !access.is_allowed {
            self.log(
                table,
                uid,
                action::INSERT,
                log_error::USER_ERROR,
                "Attempt to copy record \"{table}:{uid}\" without having permissions to do so [{reason}]",
                log_data(&[
                    ("table", Value::from(table)),
                    ("uid", Value::Int(uid)),
                    ("reason", Value::from(access.error_message)),
                ]),
                -1,
            )?;
            return Ok(None);
        }
        if self.workspace() > 0 {
            return Err(Error::unsupported("copying records in workspaces"));
        }
        let row = purge_computed_properties(&row);
        let new_id = self.ctx.unique_id("NEW");
        let disabled_field = schema.disabled_field();
        let label_field = schema.label_field().unwrap_or_default();
        let copy_after_fields = if dest_pid < 0 {
            self.fix_copy_after_dupl_fields(table, dest_pid.abs())?
        } else {
            Array::new()
        };
        let ts_config = self.ctx.tcemain(tsc_pid)?;
        let table_entries = self.table_entries(table, &ts_config);
        let record_language = schema
            .language_field()
            .map_or(0, |field| get(&row, &field).map_or(0, php::int));
        let mut row = php::without_keys(&row, &NON_FIELDS);
        if let Some(sort_by) = schema.sort_by_field() {
            row.remove(&Key::from(sort_by.as_str()));
        }
        let mut data = Array::new();
        for (field, value) in row.iter() {
            let field = php::key_string(field);
            let mut value = value.clone();
            if field == "pid" {
                value = Value::Int(dest_pid);
            } else if let Some(override_value) = override_values.get(&Key::from(field.as_str())) {
                value = override_value.clone();
            } else if let Some(after) = copy_after_fields.get(&Key::from(field.as_str())) {
                value = after.clone();
            } else {
                if first
                    && disabled_field.as_deref() == Some(field.as_str())
                    && schema.hide_at_copy()
                    && !php::bool_at(&self.ctx.user.uc, "neverHideAtCopy")
                    && !php::bool_at(&table_entries, "disableHideAtCopy")
                {
                    value = Value::Int(1);
                }
                if first
                    && field == label_field
                    && schema.prepend_at_copy().is_some()
                    && !php::bool_at(&table_entries, "disablePrependAtCopy")
                {
                    let pid = self.resolve_pid(table, dest_pid)?;
                    let cleared = self.clear_prefix_from_value(table, &php::string(&value));
                    value = Value::from(self.copy_header(table, pid, &field, &cleared, 0, "")?);
                }
                let config = self.field_config(table, &field, &row)?;
                value = self.copy_record_proc_based_on_field_type(
                    table,
                    uid,
                    &field,
                    value,
                    &row,
                    &config,
                    tsc_pid,
                    record_language,
                )?;
            }
            data.insert(field.as_str(), value);
        }
        if let Some(edit_lock) = schema.edit_lock_field() {
            data.insert(edit_lock.as_str(), 0);
        }
        if let Some(original) = schema.ancestor_reference_field() {
            data.insert(original.as_str(), uid);
        }
        let mut datamap = Array::new();
        let mut records = Array::new();
        records.insert(new_id.as_str(), data);
        datamap.insert(table, records);
        let copy = self.run_local_datamap(datamap)?;
        let new_uid = copy
            .subst_new(&new_id)
            .map(|v| php::int(&v))
            .filter(|v| *v != 0);
        if let Some(new_uid) = new_uid {
            self.set_copy_mapping(table, uid, new_uid);
        }
        if !ignore_localization
            && record_language == 0
            && let Some(language) = schema.language()
        {
            let mut override_values = override_values.clone();
            override_values.insert(
                language.translation_origin_pointer_field.as_str(),
                new_uid.map_or(Value::Null, Value::Int),
            );
            if let Some(source) = &language.translation_source_field {
                override_values.insert(source.as_str(), 0);
            }
            self.copy_l10n_overlay_records(table, uid, dest_pid, first, &override_values)?;
        }
        Ok(new_uid)
    }

    /// `copyPages()`.
    pub fn copy_pages(&mut self, uid: i64, dest_pid: i64) -> Result<(), Error> {
        let tables: Vec<String> = if self.is_admin() {
            self.ctx.db.schema.names()
        } else {
            php::unique(
                self.ctx
                    .user
                    .group_data
                    .get("tables_modify")
                    .unwrap_or_default()
                    .split(',')
                    .map(str::to_string)
                    .collect(),
            )
        };
        if self.is_admin() || tables.iter().any(|t| t == "pages") {
            let new_root = self.copy_specific_page(uid, dest_pid, &tables, true)?;
            let copy_levels = php::force_integer_in_range(
                get(&self.ctx.user.uc, "copyLevels").unwrap_or(&Value::Int(0)),
                0,
                100,
                0,
            );
            if let Some(new_root) = new_root
                && copy_levels > 0
            {
                let tree = self.page_tree_info(Vec::new(), uid, copy_levels, new_root)?;
                for (page_uid, page_pid) in tree {
                    match php::path(
                        &self.s.copy_mapping_array,
                        &["pages", &page_pid.to_string()],
                    ) {
                        Some(new_pid) => {
                            let new_pid = php::int(new_pid);
                            self.copy_specific_page(page_uid, new_pid, &tables, false)?;
                        }
                        None => {
                            self.log(
                                "pages",
                                uid,
                                action::CHECK,
                                log_error::USER_ERROR,
                                "Something went wrong during copying branch",
                                Array::new(),
                                -1,
                            )?;
                            break;
                        }
                    }
                }
            }
        } else {
            self.log(
                "pages",
                uid,
                action::CHECK,
                log_error::USER_ERROR,
                "Attempt to copy page {uid} without permission to this table",
                log_data(&[("uid", Value::Int(uid))]),
                -1,
            )?;
        }
        Ok(())
    }

    /// `copySpecificPage()`.
    pub fn copy_specific_page(
        &mut self,
        uid: i64,
        dest_pid: i64,
        tables: &[String],
        first: bool,
    ) -> Result<Option<i64>, Error> {
        let Some(new_root) =
            self.copy_record("pages", uid, dest_pid, first, &Array::new(), false)?
        else {
            return Ok(None);
        };
        let workspace = self.workspace();
        for table in tables {
            if table.is_empty() || table == "pages" {
                continue;
            }
            let Some(schema) = self.schema(table) else {
                continue;
            };
            let mut fields = vec!["uid".to_string()];
            let language = schema.language();
            if let Some(language) = &language {
                fields.push(language.language_field.clone());
                fields.push(language.translation_origin_pointer_field.clone());
                if let Some(source) = &language.translation_source_field {
                    fields.push(source.clone());
                }
            }
            if schema.is_workspace_aware() {
                fields.extend([
                    "t3ver_oid".into(),
                    "t3ver_state".into(),
                    "t3ver_wsid".into(),
                ]);
            }
            let mut query = self.ctx.db.query_deleted_workspace(workspace);
            let parameter = query.create_named_parameter(uid);
            let condition = query.expr().eq("pid", &parameter);
            let field_refs: Vec<&str> = fields.iter().map(String::as_str).collect();
            query
                .select(&field_refs)
                .from(table, None)
                .and_where(condition);
            if let Some(sort_by) = schema.sort_by_field() {
                query.order_by(&sort_by, typo3_database::Order::Desc);
            }
            query.order_by("uid", typo3_database::Order::Asc);
            let rows = match self.ctx.db.fetch_all(&query) {
                Ok(rows) => rows,
                Err(error) => {
                    self.log(
                        table,
                        uid,
                        action::CHECK,
                        log_error::USER_ERROR,
                        "An SQL error occurred: {reason}",
                        log_data(&[("reason", Value::from(error.to_string()))]),
                        -1,
                    )?;
                    continue;
                }
            };
            let mut by_uid: Vec<(i64, Array)> = Vec::new();
            for row in rows {
                let row_uid = int_at(&row, "uid");
                match by_uid.iter_mut().find(|(u, _)| *u == row_uid) {
                    Some(entry) => entry.1 = row,
                    None => by_uid.push((row_uid, row)),
                }
            }
            if by_uid.is_empty() {
                continue;
            }
            let mut language_source_map: Vec<(i64, Option<i64>)> = Vec::new();
            let mut override_values = Array::new();
            if let Some(source) = language
                .as_ref()
                .and_then(|l| l.translation_source_field.clone())
            {
                override_values.insert(source.as_str(), 0);
            }
            let mut do_remap = false;
            for (row_uid, row) in &by_uid {
                if let Some(language) = &language {
                    let pointer = get(row, &language.translation_origin_pointer_field)
                        .cloned()
                        .unwrap_or(Value::Int(0));
                    if php::compare(
                        get(row, &language.language_field).unwrap_or(&Value::Null),
                        &Value::Int(0),
                    ) > 0
                        && php::compare(&pointer, &Value::Int(0)) > 0
                        && by_uid.iter().any(|(u, _)| *u == php::int(&pointer))
                    {
                        continue;
                    }
                }
                let new_uid =
                    self.copy_record(table, *row_uid, new_root, false, &override_values, false)?;
                if let Some(language) = &language
                    && language.translation_source_field.is_some()
                {
                    language_source_map.push((*row_uid, new_uid));
                    if php::compare(
                        get(row, &language.language_field).unwrap_or(&Value::Null),
                        &Value::Int(0),
                    ) > 0
                    {
                        do_remap = true;
                    }
                }
            }
            if do_remap {
                let rows: Vec<Array> = by_uid.iter().map(|(_, row)| row.clone()).collect();
                self.copy_remap_translation_source_field(table, &rows, &language_source_map)?;
            }
        }
        self.process_remap_stack()?;
        Ok(Some(new_root))
    }

    /// `copyRecord_procBasedOnFieldType()`.
    #[allow(clippy::too_many_arguments)]
    pub fn copy_record_proc_based_on_field_type(
        &mut self,
        table: &str,
        uid: i64,
        field: &str,
        value: Value,
        row: &Array,
        config: &Array,
        real_dest_pid: i64,
        language: i64,
    ) -> Result<Value, Error> {
        let relation_type = Self::relation_field_type(config);
        let mut value = value;
        if Self::is_reference_field(config) || relation_type == Some("mm") {
            value =
                self.copy_record_process_many_to_many(table, uid, field, value, config, language)?;
        } else if relation_type.is_some() {
            value = self.copy_record_process_relation(
                table,
                uid,
                field,
                value,
                row,
                config,
                real_dest_pid,
                language,
            )?;
        }
        if string_at(config, "type") == "flex" {
            let current = match &value {
                Value::String(_) => crate::flexform::xml2array(&php::string(&value)).ok(),
                _ => None,
            };
            if let Some(mut current) = current {
                let structure =
                    crate::flexform::data_structure(self.ctx, table, field, config, row)?;
                if let Some(structure) = structure {
                    let data = array_at(&current, "data").cloned().unwrap_or_default();
                    let data = self.copy_flex_form_data(
                        data,
                        &structure,
                        table,
                        uid,
                        field,
                        real_dest_pid,
                        language,
                    )?;
                    current.insert("data", data);
                }
                value = Value::Array(current);
            }
        }
        if string_at(config, "type") == "uuid" && !php::string(&value).is_empty() {
            value = Value::from(crate::check_value::new_uuid(config));
        }
        Ok(value)
    }

    /// `copyFlexFormData()`.
    #[allow(clippy::too_many_arguments)]
    fn copy_flex_form_data(
        &mut self,
        mut data: Array,
        structure: &Array,
        table: &str,
        uid: i64,
        field: &str,
        real_dest_pid: i64,
        language: i64,
    ) -> Result<Array, Error> {
        let sheets = array_at(structure, "sheets").cloned().unwrap_or_default();
        for (sheet_key, sheet) in sheets.iter() {
            let sheet_key = php::key_string(sheet_key);
            let Some(Value::Array(elements)) = php::item(sheet, "ROOT")
                .and_then(|root| php::item(root, "el"))
                .cloned()
            else {
                continue;
            };
            for (element_key, element) in elements.iter() {
                let element_key = php::key_string(element_key);
                if php::item(element, "type").map(php::string).as_deref() == Some("array") {
                    let Some(Value::Array(section_elements)) = php::item(element, "el").cloned()
                    else {
                        continue;
                    };
                    let Some(containers) =
                        php::array_path(&data, &[&sheet_key, "lDEF", &element_key, "el"]).cloned()
                    else {
                        continue;
                    };
                    for (container_key, container) in containers.iter() {
                        let container_key = php::key_string(container_key);
                        let Value::Array(container) = container else {
                            continue;
                        };
                        for (container_type, _) in container.iter() {
                            let container_type = php::key_string(container_type);
                            let Some(Value::Array(type_elements)) =
                                php::path(&section_elements, &[&container_type, "el"]).cloned()
                            else {
                                continue;
                            };
                            for (child_key, child) in type_elements.iter() {
                                let child_key = php::key_string(child_key);
                                let path = [
                                    sheet_key.as_str(),
                                    "lDEF",
                                    element_key.as_str(),
                                    "el",
                                    container_key.as_str(),
                                    container_type.as_str(),
                                    "el",
                                    child_key.as_str(),
                                    "vDEF",
                                ];
                                let Some(field_value) =
                                    php::path(&data, &path).filter(|v| !v.is_null()).cloned()
                                else {
                                    continue;
                                };
                                let child_config = match php::item(child, "config") {
                                    Some(Value::Array(config)) => config.clone(),
                                    _ => Array::new(),
                                };
                                if (Self::is_reference_field(&child_config)
                                    || Self::relation_field_type(&child_config).is_some())
                                    && !php::string(&field_value).is_empty()
                                {
                                    let new_value = self.copy_record_proc_based_on_field_type(
                                        table,
                                        uid,
                                        field,
                                        field_value,
                                        &Array::new(),
                                        &child_config,
                                        real_dest_pid,
                                        language,
                                    )?;
                                    data = crate::check_value::set_path(&data, &path, new_value);
                                    self.register_db_list_value(
                                        table,
                                        uid,
                                        field,
                                        Value::from("FlexForm_reference"),
                                    );
                                }
                            }
                        }
                    }
                } else {
                    let path = [sheet_key.as_str(), "lDEF", element_key.as_str(), "vDEF"];
                    let Some(field_value) =
                        php::path(&data, &path).filter(|v| !v.is_null()).cloned()
                    else {
                        continue;
                    };
                    let child_config = match php::item(element, "config") {
                        Some(Value::Array(config)) => config.clone(),
                        _ => Array::new(),
                    };
                    if (Self::is_reference_field(&child_config)
                        || Self::relation_field_type(&child_config).is_some())
                        && !php::string(&field_value).is_empty()
                    {
                        let new_value = self.copy_record_proc_based_on_field_type(
                            table,
                            uid,
                            field,
                            field_value,
                            &Array::new(),
                            &child_config,
                            real_dest_pid,
                            language,
                        )?;
                        data = crate::check_value::set_path(&data, &path, new_value);
                        self.register_db_list_value(
                            table,
                            uid,
                            field,
                            Value::from("FlexForm_reference"),
                        );
                    }
                }
            }
        }
        Ok(data)
    }

    fn register_db_list_value(&mut self, table: &str, uid: i64, field: &str, value: Value) {
        let mut tables = self.s.register_db_list.clone();
        let mut records = array_at(&tables, table).cloned().unwrap_or_default();
        let mut fields = array_at(&records, &uid.to_string())
            .cloned()
            .unwrap_or_default();
        fields.insert(field, value);
        records.insert(uid, fields);
        tables.insert(table, records);
        self.s.register_db_list = tables;
    }

    /// `copyRecord_processManyToMany()`.
    fn copy_record_process_many_to_many(
        &mut self,
        table: &str,
        uid: i64,
        field: &str,
        value: Value,
        config: &Array,
        language: i64,
    ) -> Result<Value, Error> {
        let allowed = if string_at(config, "type") == "group" {
            string_at(config, "allowed")
        } else {
            string_at(config, "foreign_table")
        };
        let allowed_tables = php::trim_explode(",", &allowed, true);
        let prepend = string_at(config, "type") == "group" && php::bool_at(config, "prepend_tname");
        let mm_table = string_at(config, "MM");
        let mut handler = self.relation_handler();
        handler.start(
            &php::string(&value),
            &allowed,
            &mm_table,
            &Value::Int(uid),
            table,
            config,
        )?;
        let mut purge_items = false;
        let mut value = value;
        if language > 0
            && mm_table.is_empty()
            && !php::empty(get(config, "localizeReferencesAtParentLocalization"))
        {
            let mut localize_tables: Vec<(String, String)> = Vec::new();
            for allowed_table in &allowed_tables {
                if let Some(language_field) = self
                    .schema(allowed_table)
                    .and_then(|schema| schema.language_field())
                {
                    localize_tables.push((allowed_table.clone(), language_field));
                }
            }
            for index in 0..handler.item_array.len() {
                let item = handler.item_array[index].clone();
                let Some((_, language_field)) =
                    localize_tables.iter().find(|(t, _)| *t == item.table)
                else {
                    continue;
                };
                let referenced = self.ctx.db.record_fields(
                    &item.table,
                    item.id_int(),
                    &[language_field.as_str()],
                )?;
                if referenced.as_ref().map_or(0, |r| int_at(r, language_field)) == language {
                    continue;
                }
                if let Some(localization) = self.ctx.db.record_translation(
                    &item.table,
                    item.id_int(),
                    None,
                    language,
                    self.workspace(),
                )? {
                    handler.item_array[index].id = Value::Int(int_at(&localization, "uid"));
                } else if !self.is_nested_element_call_registered(
                    &item.table,
                    item.id_int(),
                    &format!("localize-{language}"),
                ) {
                    let localized = self.localize(&item.table, item.id_int(), language)?;
                    handler.item_array[index].id = localized.map_or(Value::Bool(false), Value::Int);
                }
            }
            purge_items = true;
        }
        if purge_items || !mm_table.is_empty() {
            handler.purge_item_array(None)?;
            value = Value::from(handler.value_array(prepend).join(","));
        }
        if value.to_bool() {
            self.register_db_list_value(table, uid, field, value.clone());
        }
        Ok(value)
    }

    /// `copyRecord_processRelation()`.
    #[allow(clippy::too_many_arguments)]
    fn copy_record_process_relation(
        &mut self,
        table: &str,
        uid: i64,
        field: &str,
        value: Value,
        row: &Array,
        config: &Array,
        real_dest_pid: i64,
        language: i64,
    ) -> Result<Value, Error> {
        let schema = self.schema(table).expect("schema exists");
        let mut handler = self.relation_handler();
        handler.initialize_for_field(table, config, &Value::Int(uid), &value)?;
        let mut kept: Vec<Item> = Vec::new();
        for item in handler.item_array.clone() {
            let child_schema = self.schema(&item.table);
            let child_language_aware = child_schema.as_ref().is_some_and(|s| s.is_language_aware());
            let new_id;
            let record_language = schema
                .language_field()
                .map_or(0, |f| get(row, &f).map_or(0, php::int));
            if language > 0 && schema.is_language_aware() && language != record_language {
                if !child_language_aware {
                    continue;
                }
                new_id = self
                    .localize(&item.table, item.id_int(), language)?
                    .map_or(Value::Bool(false), Value::Int);
            } else if self.workspace() > 0 {
                return Err(Error::unsupported("copying inline children in workspaces"));
            } else if let Some(existing) = php::path(
                &self.s.copy_mapping_array,
                &[&item.table, &item.id_int().to_string()],
            ) {
                new_id = existing.clone();
            } else {
                new_id = self
                    .copy_record_raw(&item.table, item.id_int(), real_dest_pid, &Array::new())?
                    .map_or(Value::Null, Value::Int);
            }
            if table == "pages" {
                self.set_register_db_pid(&item.table, item.id_int(), Value::Int(uid));
            } else if let Some(page) =
                php::path(&self.register_db_pids, &[table, &uid.to_string()]).cloned()
            {
                self.set_register_db_pid(&item.table, item.id_int(), page);
            }
            let mut item = item;
            item.id = new_id;
            kept.push(item);
        }
        handler.item_array = kept;
        let value = Value::from(handler.value_array(false).join(","));
        self.register_db_list_value(table, uid, field, value.clone());
        Ok(value)
    }

    fn set_register_db_pid(&mut self, table: &str, uid: i64, page: Value) {
        let mut records = array_at(&self.register_db_pids, table)
            .cloned()
            .unwrap_or_default();
        records.insert(uid, page);
        self.register_db_pids.insert(table, records);
    }

    /// `copyRecord_raw()`.
    pub fn copy_record_raw(
        &mut self,
        table: &str,
        uid: i64,
        pid: i64,
        override_array: &Array,
    ) -> Result<Option<i64>, Error> {
        if self.is_element_to_be_deleted(table, uid) {
            return Ok(None);
        }
        let Some(schema) = self.schema(table) else {
            return Ok(None);
        };
        if uid == 0 || self.is_record_copied(table, uid) {
            return Ok(None);
        }
        let Some(row) = self.ctx.db.record(table, uid)? else {
            self.log(
                table,
                uid,
                action::INSERT,
                log_error::USER_ERROR,
                "Attempt to create workspace version of a not existing record",
                Array::new(),
                -1,
            )?;
            return Ok(None);
        };
        let row = php::array_merge(&row, override_array);
        let preserved: Array = row
            .iter()
            .filter(|(key, _)| {
                let key = php::key_string(key);
                NON_FIELDS.contains(&key.as_str()) && key != "uid"
            })
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let mut row = php::without_keys(&row, &NON_FIELDS);
        let fields: Vec<(Key, Value)> = row.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        for (key, value) in fields {
            let field = php::key_string(&key);
            let value = if field == "pid" {
                Value::Int(pid)
            } else {
                let config = self.field_config(table, &field, &row)?;
                if config.is_empty() {
                    value
                } else {
                    self.copy_record_proc_based_on_field_type(
                        table, uid, &field, value, &row, &config, pid, 0,
                    )?
                }
            };
            row.insert(key, value);
        }
        let mut row = php::array_merge(&row, &preserved);
        if let Some(original) = schema.ancestor_reference_field() {
            row.insert(original.as_str(), uid);
        }
        let new_uid = self.insert_new_copy_version(table, &row, pid)?;
        if let Some(new_uid) = new_uid {
            self.db_analysis_store_exec()?;
            self.set_copy_mapping(table, uid, new_uid);
            return Ok(Some(new_uid));
        }
        Ok(None)
    }

    /// `insertNewCopyVersion()`.
    fn insert_new_copy_version(
        &mut self,
        table: &str,
        field_array: &Array,
        real_pid: i64,
    ) -> Result<Option<i64>, Error> {
        let schema = self.schema(table).expect("schema exists");
        let id = self.ctx.unique_id("NEW");
        self.check_value_current_record = field_array.clone();
        let saved = self.s.dont_process_transformations;
        self.s.dont_process_transformations = true;
        let mut field_array = field_array.clone();
        let entries: Vec<(Key, Value)> = field_array
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let original = field_array.clone();
        for (key, value) in entries {
            let field = php::key_string(&key);
            if schema.has_field(&field) {
                let result = self.check_value(
                    table,
                    &field,
                    &value,
                    &Value::from(id.as_str()),
                    "new",
                    real_pid,
                    0,
                    &original,
                )?;
                if let Some(result) = result.filter(|v| !v.is_null()) {
                    field_array.insert(key, result);
                }
            }
        }
        if let Some(crdate) = schema.created_at_field() {
            field_array.insert(crdate.as_str(), self.ctx.exec_time);
        }
        if let Some(tstamp) = schema.updated_at_field() {
            field_array.insert(tstamp.as_str(), self.ctx.exec_time);
        }
        self.insert_db(table, &id, &field_array, 0)?;
        self.s.dont_process_transformations = saved;
        Ok(self.subst_new(&id).map(|v| php::int(&v)))
    }

    /// `copyL10nOverlayRecords()`.
    fn copy_l10n_overlay_records(
        &mut self,
        table: &str,
        uid: i64,
        dest_pid: i64,
        first: bool,
        override_values: &Array,
    ) -> Result<(), Error> {
        let Some(schema) = self.schema(table) else {
            return Ok(());
        };
        let Some(language) = schema.language() else {
            return Ok(());
        };
        let localizations = |instance: &Self, pointer: i64| -> Result<Vec<Array>, Error> {
            let mut query = instance
                .ctx
                .db
                .query_deleted_workspace(instance.workspace());
            let parameter = query.create_named_parameter(pointer);
            let condition = query
                .expr()
                .eq(&language.translation_origin_pointer_field, &parameter);
            query.select(&["*"]).from(table, None).and_where(condition);
            if schema.is_workspace_aware() {
                let condition = query
                    .expr()
                    .neq("t3ver_state", version_state::DELETE_PLACEHOLDER);
                query.and_where(condition);
            }
            instance.ctx.db.fetch_all(&query)
        };
        let tsc_pid =
            self.ctx
                .db
                .tsconfig_pid_value(table, &Value::Int(uid), &Value::Int(dest_pid))?;
        let mut records = localizations(self, uid)?;
        if records.is_empty() {
            return Ok(());
        }
        let target_page_id = if dest_pid < 0 { tsc_pid } else { dest_pid };
        let Some(site) = self.ctx.site_by_page_id(target_page_id)? else {
            return Ok(());
        };
        let mut kept = Vec::new();
        for record in records {
            let record_language = get(&record, &language.language_field)
                .cloned()
                .unwrap_or(Value::Null);
            if !site
                .languages
                .iter()
                .any(|l| php::identical(&Value::Int(l.language_id), &record_language))
            {
                self.log(
                    table,
                    uid,
                    action::INSERT,
                    log_error::WARNING,
                    "Attempt to copy translation of record {table}:{uid} into a site, but the site does not support the language {language}",
                    log_data(&[("table", Value::from(table)), ("uid", Value::Int(uid)), ("language", record_language.clone())]),
                    -1,
                )?;
            } else {
                kept.push(record);
            }
        }
        records = kept;
        if records.is_empty() {
            return Ok(());
        }
        let mut localized_dest_pids: Vec<(i64, i64)> = Vec::new();
        if dest_pid < 0 {
            for record in localizations(self, dest_pid.abs())? {
                let language_id = int_at(&record, &language.language_field);
                let target = -int_at(&record, "uid");
                match localized_dest_pids
                    .iter_mut()
                    .find(|(l, _)| *l == language_id)
                {
                    Some(entry) => entry.1 = target,
                    None => localized_dest_pids.push((language_id, target)),
                }
            }
        }
        let mut source_map: Vec<(i64, Option<i64>)> = vec![(
            uid,
            get(override_values, &language.translation_origin_pointer_field)
                .filter(|v| !v.is_null())
                .map(php::int),
        )];
        if table != "pages" {
            let page_id = if dest_pid < 0 { tsc_pid } else { dest_pid };
            let available: Vec<i64> = self
                .ctx
                .db
                .page_translations(page_id, self.workspace())?
                .into_iter()
                .map(|(language_id, _)| language_id)
                .collect();
            let mut kept = Vec::new();
            for record in records {
                let record_language = get(&record, &language.language_field)
                    .cloned()
                    .unwrap_or(Value::Null);
                if !available
                    .iter()
                    .any(|l| php::identical(&Value::Int(*l), &record_language))
                {
                    self.log(
                        table,
                        uid,
                        action::INSERT,
                        log_error::WARNING,
                        "Attempt to copy translation of record {table}:{uid} into a page, but the page does not support the language {language}",
                        log_data(&[("table", Value::from(table)), ("uid", Value::Int(uid)), ("language", record_language.clone())]),
                        -1,
                    )?;
                } else {
                    kept.push(record);
                }
            }
            records = kept;
            if records.is_empty() {
                return Ok(());
            }
        }
        for record in &records {
            let language_id = int_at(record, &language.language_field);
            let localized_dest = localized_dest_pids
                .iter()
                .find(|(l, _)| *l == language_id)
                .map_or(0, |(_, pid)| *pid);
            let new_uid = if localized_dest < 0 {
                self.copy_record(
                    table,
                    int_at(record, "uid"),
                    localized_dest,
                    first,
                    override_values,
                    false,
                )?
            } else {
                let target = if dest_pid < 0 { tsc_pid } else { dest_pid };
                self.copy_record(
                    table,
                    int_at(record, "uid"),
                    target,
                    first,
                    override_values,
                    false,
                )?
            };
            source_map.push((int_at(record, "uid"), new_uid));
        }
        self.copy_remap_translation_source_field(table, &records, &source_map)
    }

    /// `copy_remapTranslationSourceField()`.
    fn copy_remap_translation_source_field(
        &mut self,
        table: &str,
        records: &[Array],
        source_map: &[(i64, Option<i64>)],
    ) -> Result<(), Error> {
        let Some(language) = self.schema(table).and_then(|schema| schema.language()) else {
            return Ok(());
        };
        let Some(source_field) = language.translation_source_field.clone() else {
            return Ok(());
        };
        let lookup = |uid: i64| {
            source_map
                .iter()
                .rev()
                .find(|(u, _)| *u == uid)
                .and_then(|(_, new)| *new)
        };
        for record in records {
            let mut old_source = int_at(record, &source_field);
            if old_source <= 0 && int_at(record, &language.translation_origin_pointer_field) > 0 {
                old_source = int_at(record, &language.translation_origin_pointer_field);
            }
            if old_source > 0 {
                let Some(new_value) = lookup(old_source).filter(|v| *v != 0) else {
                    continue;
                };
                if let Some(target) = source_map
                    .iter()
                    .rev()
                    .find(|(u, _)| *u == int_at(record, "uid"))
                {
                    let mut values = Array::new();
                    values.insert(source_field.as_str(), new_value);
                    self.raw_update(table, &values, target.1.unwrap_or(0))?;
                }
            }
        }
        Ok(())
    }

    /// `fixCopyAfterDuplFields()`.
    fn fix_copy_after_dupl_fields(&self, table: &str, previous_uid: i64) -> Result<Array, Error> {
        let schema = self.schema(table).expect("schema exists");
        let Some(fields) = get(&schema.ctrl, "copyAfterDuplFields").map(php::string) else {
            return Ok(Array::new());
        };
        let Some(previous) = self.ctx.db.record_raw(table, previous_uid)? else {
            return Ok(Array::new());
        };
        let mut data = Array::new();
        for field in php::trim_explode(",", &fields, true) {
            if schema.has_field(&field) && get(&data, &field).is_none() {
                data.insert(
                    field.as_str(),
                    get(&previous, &field).cloned().unwrap_or(Value::Null),
                );
            }
        }
        Ok(data)
    }

    /// `int_pageTreeInfo()`: page uid → pid of the pages below, depth first.
    fn page_tree_info(
        &self,
        mut tree: Vec<(i64, i64)>,
        pid: i64,
        counter: i64,
        root_id: i64,
    ) -> Result<Vec<(i64, i64)>, Error> {
        if counter == 0 {
            return Ok(tree);
        }
        let mut query = self.ctx.db.query_deleted();
        let pid_parameter = query.create_named_parameter(pid);
        let language_parameter = query.create_named_parameter(0);
        let expr = query.expr();
        let condition = expr.and(vec![
            expr.eq("pid", &pid_parameter),
            expr.eq("sys_language_uid", &language_parameter),
        ]);
        query
            .select(&["uid"])
            .from("pages", None)
            .and_where(condition)
            .order_by("sorting", typo3_database::Order::Desc);
        if !self.is_admin() {
            query.and_where(
                self.ctx
                    .user
                    .page_perms_clause(permission::PAGE_SHOW)
                    .trim()
                    .to_string(),
            );
        }
        if self.workspace() == 0 {
            let parameter = query.create_named_parameter(0);
            let condition = query.expr().eq("t3ver_wsid", &parameter);
            query.and_where(condition);
        } else {
            return Err(Error::unsupported("page trees in workspaces"));
        }
        for row in self.ctx.db.fetch_all(&query)? {
            let uid = int_at(&row, "uid");
            if uid != root_id {
                match tree.iter_mut().find(|(u, _)| *u == uid) {
                    Some(entry) => entry.1 = pid,
                    None => tree.push((uid, pid)),
                }
                if counter - 1 != 0 {
                    tree = self.page_tree_info(tree, uid, counter - 1, root_id)?;
                }
            }
        }
        Ok(tree)
    }

    /// `moveRecord()`.
    pub fn move_record(&mut self, table: &str, uid: i64, destination: i64) -> Result<(), Error> {
        let Some(schema) = self.schema(table) else {
            return Ok(());
        };
        if uid <= 0 {
            return Ok(());
        }
        let sort_by = schema.sort_by_field();
        if sort_by.is_none() && destination < 0 {
            self.log(
                table,
                uid,
                action::MOVE,
                log_error::USER_ERROR,
                "Attempt to move record {table}:{uid} after another record, but the table does not support sorting",
                log_data(&[("table", Value::from(table)), ("uid", Value::Int(uid))]),
                -1,
            )?;
            return Ok(());
        }
        let pages_pointer = self
            .schema("pages")
            .and_then(|pages| pages.trans_orig_pointer_field())
            .unwrap_or_else(|| "l10n_parent".into());
        let language_field = schema.language_field();
        let Some(record) = self.ctx.db.record_raw(table, uid)? else {
            return Ok(());
        };
        if self.workspace() > 0 {
            return Err(Error::unsupported("moving records in workspaces"));
        }
        if !schema.is_workspace_aware() && int_at(&record, "t3ver_wsid") > 0 {
            self.log(
                table,
                uid,
                action::MOVE,
                log_error::SYSTEM_ERROR,
                "Attempt to move workspace record {table}:{uid} in not workspace aware table",
                log_data(&[("table", Value::from(table)), ("uid", Value::Int(uid))]),
                int_at(&record, "pid"),
            )?;
            return Ok(());
        }
        if int_at(&record, "t3ver_wsid") > 0 {
            self.log(
                table,
                uid,
                action::MOVE,
                log_error::SYSTEM_ERROR,
                "Attempt to move workspace record {table}:{uid} and user is not in this workspace",
                log_data(&[("table", Value::from(table)), ("uid", Value::Int(uid))]),
                int_at(&record, "pid"),
            )?;
            return Ok(());
        }
        if int_at(&record, "t3ver_wsid") == 0 && int_at(&record, "t3ver_oid") > 0 {
            self.log(
                table,
                uid,
                action::MOVE,
                log_error::WARNING,
                "Moving live record {table}:{uid} while it has non zero t3ver_oid=\"{t3verOid}\"",
                log_data(&[
                    ("table", Value::from(table)),
                    ("uid", Value::Int(uid)),
                    (
                        "t3verOid",
                        get(&record, "t3ver_oid").cloned().unwrap_or(Value::Null),
                    ),
                ]),
                int_at(&record, "pid"),
            )?;
        }
        let live = record;
        let source_uid = int_at(&live, "uid");
        let source_pid = int_at(&live, "pid");
        let source_page = if table == "pages" {
            self.ctx.db.record("pages", source_uid)?.unwrap_or_default()
        } else {
            self.ctx.db.record("pages", source_pid)?.unwrap_or_default()
        };
        let mut update_fields = Array::new();
        let mut old_data = Array::new();
        old_data.insert("pid", get(&live, "pid").cloned().unwrap_or(Value::Null));
        if let Some(tstamp) = schema.updated_at_field() {
            update_fields.insert(tstamp.as_str(), self.ctx.exec_time);
            old_data.insert(
                tstamp.as_str(),
                get(&live, &tstamp).cloned().unwrap_or(Value::Null),
            );
        }
        if let Some(sort_by) = &sort_by {
            old_data.insert(
                sort_by.as_str(),
                get(&live, sort_by).cloned().unwrap_or(Value::Null),
            );
        }
        if table == "pages" && int_at(&live, &pages_pointer) > 0 {
            let default_page = self.ctx.db.record("pages", int_at(&live, &pages_pointer))?;
            if let Some(default_page) = default_page {
                let sort_by = sort_by.clone().unwrap_or_default();
                update_fields.insert(
                    sort_by.as_str(),
                    get(&default_page, &sort_by).cloned().unwrap_or(Value::Null),
                );
                update_fields.insert(
                    "pid",
                    get(&default_page, "pid").cloned().unwrap_or(Value::Null),
                );
            }
        } else if let Some(sort_by) = &sort_by {
            match self.get_sort_number(table, source_uid, destination)? {
                SortNumber::Failed | SortNumber::None => return Ok(()),
                SortNumber::OnPage(number) => {
                    update_fields.insert(sort_by.as_str(), number);
                    update_fields.insert("pid", destination);
                }
                SortNumber::After { pid, sort_number } => {
                    update_fields.insert(sort_by.as_str(), sort_number);
                    update_fields.insert("pid", pid);
                }
            }
        } else {
            update_fields.insert("pid", destination);
        }
        let target_pid = get(&update_fields, "pid").cloned().unwrap_or(Value::Null);
        let moving_to_different_pid = !php::identical(&target_pid, &Value::Int(source_pid));
        let target_page = if moving_to_different_pid {
            self.ctx
                .db
                .get_record("pages", &target_pid, Fields::All, true)?
                .unwrap_or_default()
        } else {
            source_page.clone()
        };
        let target = php::int(&target_pid);
        let source_context = PageContext::Row(source_page.clone());
        if table == "pages" {
            if moving_to_different_pid {
                if target == source_uid || !self.dest_not_inside_self(target, source_uid)? {
                    self.log(
                        table,
                        source_uid,
                        action::MOVE,
                        log_error::USER_ERROR,
                        "Attempt to move pages:{uid} to inside of its own rootline",
                        log_data(&[("uid", Value::Int(source_uid))]),
                        -1,
                    )?;
                    return Ok(());
                }
                if !self.has_page_context_permission(
                    table,
                    permission::PAGE_DELETE,
                    &source_context,
                    true,
                )? {
                    self.log(
                        table,
                        source_uid,
                        action::MOVE,
                        log_error::USER_ERROR,
                        "Attempt to move page {table}:{uid} without having permissions to do so",
                        log_data(&[
                            ("table", Value::from(table)),
                            ("uid", Value::Int(source_uid)),
                        ]),
                        source_pid,
                    )?;
                    return Ok(());
                }
                if !self.has_permission_to_insert(table, target, &target_page, 0)? {
                    self.log(
                        table,
                        source_uid,
                        action::MOVE,
                        log_error::USER_ERROR,
                        "Attempt to move record {table}:{uid} to pid \"{targetPid}\" without having permissions to insert",
                        log_data(&[("table", Value::from(table)), ("uid", Value::Int(source_uid)), ("targetPid", target_pid.clone())]),
                        target,
                    )?;
                    return Ok(());
                }
            } else if !self.has_permission_to_update(table, &source_context)? {
                self.log(
                    table,
                    source_uid,
                    action::MOVE,
                    log_error::USER_ERROR,
                    "Attempt to move record {table}:{uid} without having permissions to update",
                    log_data(&[
                        ("table", Value::from(table)),
                        ("uid", Value::Int(source_uid)),
                    ]),
                    source_pid,
                )?;
                return Ok(());
            }
        } else if moving_to_different_pid {
            if !self.has_permission_to_update(table, &source_context)? {
                self.log(
                    table,
                    source_uid,
                    action::MOVE,
                    log_error::USER_ERROR,
                    "Attempt to move record {table}:{uid} to pid \"{targetPid}\" without having permissions to update the source page (uid={sourcePid})",
                    log_data(&[
                        ("table", Value::from(table)),
                        ("uid", Value::Int(source_uid)),
                        ("targetPid", target_pid.clone()),
                        ("sourcePid", Value::Int(source_pid)),
                    ]),
                    source_pid,
                )?;
                return Ok(());
            }
            if !self.has_permission_to_insert(table, target, &target_page, 0)? {
                self.log(
                    table,
                    source_uid,
                    action::MOVE,
                    log_error::USER_ERROR,
                    "Attempt to move record {table}:{uid} to pid \"{targetPid}\" without having permissions to insert",
                    log_data(&[("table", Value::from(table)), ("uid", Value::Int(source_uid)), ("targetPid", target_pid.clone())]),
                    target,
                )?;
                return Ok(());
            }
        } else if !self.has_permission_to_update(table, &source_context)? {
            self.log(
                table,
                source_uid,
                action::MOVE,
                log_error::USER_ERROR,
                "Attempt to move record {table}:{uid} without having permissions to update",
                log_data(&[
                    ("table", Value::from(table)),
                    ("uid", Value::Int(source_uid)),
                ]),
                source_pid,
            )?;
            return Ok(());
        }
        let access = self.check_record_edit_access(table, &live, false, table != "pages")?;
        if !access.is_allowed {
            self.log(
                table,
                source_uid,
                action::MOVE,
                log_error::USER_ERROR,
                "Attempt to move record {table}:{uid} without having permissions to do so [{reason}]",
                log_data(&[
                    ("table", Value::from(table)),
                    ("uid", Value::Int(source_uid)),
                    ("reason", Value::from(access.error_message)),
                ]),
                source_pid,
            )?;
            return Ok(());
        }
        if table != "pages" && moving_to_different_pid {
            for (field, value) in live.iter() {
                let field = php::key_string(field);
                let Some(field_type) = self.field_for_record(table, &field, &live)? else {
                    continue;
                };
                let config = field_type.config.clone();
                if !php::path(&config, &["behaviour", "disableMovingChildrenWithParent"])
                    .is_some_and(Value::to_bool)
                    && matches!(
                        Self::relation_field_type(&config),
                        Some("list") | Some("field")
                    )
                {
                    let mut handler = self.relation_handler();
                    handler.initialize_for_field(table, &config, &Value::Int(source_uid), value)?;
                    for item in handler.item_array.iter().rev() {
                        self.move_record(&item.table, item.id_int(), target)?;
                    }
                    continue;
                }
                if field_type.field_type() == "flex" && value.to_bool() {
                    for (sheet_field, sheet_value) in crate::flexform::sheet_field_values(
                        self.ctx, table, &field, &config, &live, value,
                    )? {
                        let sheet_config = &sheet_field.config;
                        if !php::path(
                            sheet_config,
                            &["behaviour", "disableMovingChildrenWithParent"],
                        )
                        .is_some_and(Value::to_bool)
                            && matches!(
                                Self::relation_field_type(sheet_config),
                                Some("list") | Some("field")
                            )
                        {
                            let mut handler = self.relation_handler();
                            handler.initialize_for_field(
                                table,
                                sheet_config,
                                &Value::Int(source_uid),
                                &sheet_value,
                            )?;
                            for item in handler.item_array.iter().rev() {
                                self.move_record(&item.table, item.id_int(), target)?;
                            }
                        }
                    }
                }
            }
        }
        self.register_record_id_for_page_cache_clearing(
            table,
            source_uid,
            Some(if table == "pages" {
                source_uid
            } else {
                source_pid
            }),
        );
        self.raw_update(table, &update_fields, source_uid)?;
        if let Some(language_field) = &language_field
            && int_at(&live, language_field) == 0
        {
            self.move_l10n_overlay_records(table, source_uid, target, destination)?;
        }
        let mut payload = Array::new();
        payload.insert("oldData", old_data);
        payload.insert("newData", update_fields.clone());
        crate::log::write_history(
            self.ctx,
            history_action::MOVE,
            table,
            source_uid,
            Some(payload),
            &self.s.correlation_scope,
        )?;
        if moving_to_different_pid {
            self.log(
                table,
                source_uid,
                action::MOVE,
                log_error::MESSAGE,
                "Moved record {table}:{uid} to page {pid}",
                log_data(&[
                    ("table", Value::from(table)),
                    ("uid", Value::Int(source_uid)),
                    ("pid", target_pid.clone()),
                ]),
                source_pid,
            )?;
            self.log(
                table,
                source_uid,
                action::MOVE,
                log_error::MESSAGE,
                "Moved record {table}:{uid} from page {pid}",
                log_data(&[
                    ("table", Value::from(table)),
                    ("uid", Value::Int(source_uid)),
                    ("pid", Value::Int(source_pid)),
                ]),
                target,
            )?;
        } else {
            self.log(
                table,
                source_uid,
                action::MOVE,
                log_error::MESSAGE,
                "Moved record {table}:{uid} on page {pid}",
                log_data(&[
                    ("table", Value::from(table)),
                    ("uid", Value::Int(source_uid)),
                    ("pid", target_pid.clone()),
                ]),
                target,
            )?;
        }
        self.fix_unique_in_pid(table, &live)?;
        self.fix_unique_in_site(table, Some(&live), source_uid)?;
        if table == "pages" {
            for (page_uid, _) in self.page_tree_info(Vec::new(), source_uid, 99, source_uid)? {
                self.fix_unique_in_site("pages", None, page_uid)?;
            }
        }
        Ok(())
    }

    /// `moveL10nOverlayRecords()`.
    fn move_l10n_overlay_records(
        &mut self,
        table: &str,
        uid: i64,
        dest_pid: i64,
        original_destination: i64,
    ) -> Result<(), Error> {
        let Some(language) = self.schema(table).and_then(|schema| schema.language()) else {
            return Ok(());
        };
        let localizations = |instance: &Self, pointer: i64| -> Result<Vec<Array>, Error> {
            let mut query = instance
                .ctx
                .db
                .query_deleted_workspace(instance.workspace());
            let parameter = query.create_named_parameter(pointer);
            let condition = query
                .expr()
                .eq(&language.translation_origin_pointer_field, &parameter);
            query
                .select(&["uid", language.language_field.as_str()])
                .from(table, None)
                .and_where(condition);
            instance.ctx.db.fetch_all(&query)
        };
        let records = localizations(self, uid)?;
        let mut localized_dest_pids: Vec<(i64, i64)> = Vec::new();
        if original_destination < 0 {
            for record in localizations(self, original_destination.abs())? {
                let language_id = int_at(&record, &language.language_field);
                match localized_dest_pids
                    .iter_mut()
                    .find(|(l, _)| *l == language_id)
                {
                    Some(entry) => entry.1 = -int_at(&record, "uid"),
                    None => localized_dest_pids.push((language_id, -int_at(&record, "uid"))),
                }
            }
        }
        for record in records {
            let language_id = int_at(&record, &language.language_field);
            let localized = localized_dest_pids
                .iter()
                .find(|(l, _)| *l == language_id)
                .map_or(0, |(_, p)| *p);
            if localized < 0 {
                self.move_record(table, int_at(&record, "uid"), localized)?;
            } else {
                self.move_record(table, int_at(&record, "uid"), dest_pid)?;
            }
        }
        Ok(())
    }

    /// `destNotInsideSelf()`.
    fn dest_not_inside_self(&self, destination: i64, id: i64) -> Result<bool, Error> {
        let mut destination = destination;
        if destination == id {
            return Ok(false);
        }
        let mut loop_check = 100;
        while destination != 0 && loop_check > 0 {
            loop_check -= 1;
            let mut query = self.ctx.db.query_deleted();
            let parameter = query.create_named_parameter(destination);
            let condition = query.expr().eq("uid", &parameter);
            query
                .select(&["pid", "uid", "t3ver_oid", "t3ver_wsid"])
                .from("pages", None)
                .and_where(condition);
            match self.ctx.db.fetch_one(&query)? {
                Some(row) => {
                    if php::loose_equals(get(&row, "pid").unwrap_or(&Value::Null), &Value::Int(id))
                    {
                        return Ok(false);
                    }
                    destination = int_at(&row, "pid");
                }
                None => return Ok(false),
            }
        }
        Ok(true)
    }

    /// `fixUniqueInPid()`.
    fn fix_unique_in_pid(&mut self, table: &str, row: &Array) -> Result<(), Error> {
        self.check_value_current_record = row.clone();
        let mut new_data = Array::new();
        for field in self.fields_for_record(table, row)? {
            if field.is_type(&["input", "email"]) && !string_at(row, &field.name).is_empty() {
                let eval = php::trim_explode(",", &string_at(&field.config, "eval"), true);
                if eval.iter().any(|e| e == "uniqueInPid") {
                    let current = string_at(row, &field.name);
                    let new_value = self.get_unique(
                        table,
                        &field.name,
                        &current,
                        &Value::Int(int_at(row, "uid")),
                        int_at(row, "pid"),
                    )?;
                    if new_value != current {
                        new_data.insert(field.name.as_str(), new_value);
                    }
                }
            }
        }
        if !new_data.is_empty() {
            self.update_fixed_fields(table, row, &new_data)?;
        }
        Ok(())
    }

    /// `fixUniqueInSite()`.
    fn fix_unique_in_site(
        &mut self,
        table: &str,
        row: Option<&Array>,
        uid: i64,
    ) -> Result<bool, Error> {
        let row = match row {
            Some(row) => row.clone(),
            None => match self.ctx.db.record_raw(table, uid)? {
                Some(row) => row,
                None => return Ok(false),
            },
        };
        let mut new_data = Array::new();
        for field in self.fields_for_record(table, &row)? {
            if !field.is_type(&["slug"]) {
                continue;
            }
            let eval = php::trim_explode(",", &string_at(&field.config, "eval"), true);
            if !eval.iter().any(|e| e == "uniqueInSite") || string_at(&row, &field.name).is_empty()
            {
                continue;
            }
            let helper = crate::slug::SlugHelper::new(
                self.ctx,
                table,
                &field.name,
                &field.config,
                self.workspace(),
            );
            let state = crate::slug::RecordState::from_array(self.ctx, table, &row, None, None);
            let current = string_at(&row, &field.name);
            let new_value = helper.build_slug_for_unique_in_site(&current, &state)?;
            if new_value != current {
                new_data.insert(field.name.as_str(), new_value);
            }
        }
        if !new_data.is_empty() {
            self.update_fixed_fields(table, &row, &new_data)?;
            return Ok(true);
        }
        Ok(false)
    }

    /// `localize()`: the uid of the new translation, `None` where upstream returns false.
    pub fn localize(&mut self, table: &str, uid: i64, language: i64) -> Result<Option<i64>, Error> {
        let identifier = format!("localize-{language}");
        let Some(schema) = self.schema(table) else {
            return Ok(None);
        };
        if uid == 0 || self.is_nested_element_call_registered(table, uid, &identifier) {
            return Ok(None);
        }
        self.register_nested_element_call(table, uid, &identifier);
        let Some(language_capability) = schema.language() else {
            self.log(
                table,
                uid,
                action::LOCALIZE,
                log_error::USER_ERROR,
                "Localization failed; \"languageField\" and \"transOrigPointerField\" must be defined for the table {table}",
                log_data(&[("table", Value::from(table))]),
                -1,
            )?;
            return Ok(None);
        };
        let language_field = language_capability.language_field.clone();
        let pointer_field = language_capability.translation_origin_pointer_field.clone();
        let mut row = self.ctx.db.record(table, uid)?;
        self.ctx
            .db
            .workspace_ol(table, &mut row, self.workspace())?;
        let Some(row) = row else {
            self.log(
                table,
                uid,
                action::LOCALIZE,
                log_error::USER_ERROR,
                "Attempt to localize record {table}:{uid} that did not exist",
                log_data(&[("table", Value::from(table)), ("uid", Value::Int(uid))]),
                -1,
            )?;
            return Ok(None);
        };
        let Some(page) = self.page_context_of(table, &row)? else {
            self.log(
                table,
                uid,
                action::LOCALIZE,
                log_error::USER_ERROR,
                "Attempt to localize record \"{table}:{uid}\" which is not assigned to a valid page",
                log_data(&[("table", Value::from(table)), ("uid", Value::Int(uid))]),
                -1,
            )?;
            return Ok(None);
        };
        if !self.has_page_context_permission(table, permission::PAGE_SHOW, &page, true)? {
            self.log(
                table,
                uid,
                action::LOCALIZE,
                log_error::USER_ERROR,
                "Attempt to localize record {table}:{uid} without permission",
                log_data(&[("table", Value::from(table)), ("uid", Value::Int(uid))]),
                -1,
            )?;
            return Ok(None);
        }
        let page_id = self
            .ctx
            .db
            .real_page_id(table, &Value::Int(uid), &Value::Null)?
            .unwrap_or(0);
        let Some(site_language) = self.site_language_for_page(page_id, language)? else {
            self.log(
                table,
                uid,
                action::LOCALIZE,
                log_error::USER_ERROR,
                "Language ID \"{languageId}\" not found for page {pageId}",
                log_data(&[
                    ("languageId", Value::Int(language)),
                    ("pageId", Value::Int(page_id)),
                ]),
                -1,
            )?;
            return Ok(None);
        };
        if int_at(&row, &pointer_field) != 0
            && php::compare(
                get(&row, &language_field).unwrap_or(&Value::Null),
                &Value::Int(0),
            ) > 0
        {
            let parent = self
                .ctx
                .db
                .get_record(
                    table,
                    get(&row, &pointer_field).unwrap_or(&Value::Null),
                    Fields::All,
                    true,
                )?
                .unwrap_or_default();
            if int_at(&parent, &language_field) != 0 {
                self.log(
                    table,
                    int_at(&parent, "uid"),
                    action::LOCALIZE,
                    log_error::USER_ERROR,
                    "Localization failed: Source record {table}:{originalRecordId} contained a reference to an original record that is not a default record (which is strange)",
                    log_data(&[("table", Value::from(table)), ("originalRecordId", get(&parent, "uid").cloned().unwrap_or(Value::Null))]),
                    -1,
                )?;
                return Ok(None);
            }
        }
        if int_at(&row, &pointer_field) != 0 && int_at(&row, &language_field) == 0 {
            self.log(
                table,
                int_at(&row, "uid"),
                action::LOCALIZE,
                log_error::USER_ERROR,
                "Localization failed: Source record {table}:{uid} contained a reference to an original default record but is a default record itself (which is strange)",
                log_data(&[("table", Value::from(table)), ("uid", Value::Int(int_at(&row, "uid")))]),
                -1,
            )?;
            return Ok(None);
        }
        if let Some(existing) = self.ctx.db.record_translation(
            table,
            int_at(&row, "uid"),
            Some(int_at(&row, "pid")),
            language,
            self.workspace(),
        )? {
            self.log(
                table,
                uid,
                action::LOCALIZE,
                log_error::USER_ERROR,
                "Localization failed: The record {uid} of type \"{table}\" has already been localized in language {language} (Localized UID: {localizedUid})",
                log_data(&[
                    ("localizedUid", Value::Int(int_at(&existing, "uid"))),
                    ("language", Value::Int(language)),
                    ("table", Value::from(table)),
                    ("uid", Value::Int(uid)),
                ]),
                -1,
            )?;
            return Ok(None);
        }
        let mut override_values = Array::new();
        override_values.insert(language_field.as_str(), language);
        if (self.s.use_trans_orig_pointer_field || table == "pages")
            && int_at(&row, &language_field) == 0
        {
            override_values.insert(pointer_field.as_str(), uid);
        } else if !self.s.use_trans_orig_pointer_field {
            override_values.insert(pointer_field.as_str(), 0);
        }
        if let Some(source) = &language_capability.translation_source_field {
            override_values.insert(source.as_str(), uid);
        }
        if let Some(type_information) = schema.type_information() {
            override_values.insert(
                type_information.field_name.as_str(),
                get(&row, &type_information.field_name)
                    .cloned()
                    .unwrap_or(Value::Null),
            );
        }
        for field in self.fields_for_record(table, &row)? {
            if field.translation_behaviour() == TranslationBehaviour::PrefixLanguageTitle
                && field.is_type(&["text", "input", "email", "link"])
                && !string_at(&row, &field.name).is_empty()
            {
                let ts_config = self.ctx.tcemain(page_id)?;
                let table_entries = self.table_entries(table, &ts_config);
                let mut translate_to_message = String::new();
                if !php::empty(get(&ts_config, "translateToMessage"))
                    && !php::bool_at(&table_entries, "disablePrependAtCopy")
                {
                    let label = self.ctx.label(&string_at(&ts_config, "translateToMessage"));
                    translate_to_message =
                        php::sprintf(&label, &[Value::from(site_language.title.as_str())])
                            .unwrap_or_default();
                }
                if !translate_to_message.is_empty() {
                    let prefix = format!("[{translate_to_message}] ");
                    let content = string_at(&row, &field.name);
                    let value = if field.is_type(&["text"]) && content.starts_with('<') {
                        let replacement =
                            format!("$1{}", prefix.replace('\\', "\\\\").replace('$', "\\$"));
                        typo3_php::pcre::preg_replace(
                            b"/(<[^>]+>)/",
                            replacement.as_bytes(),
                            content.as_bytes(),
                            1,
                        )
                        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                        .unwrap_or(content)
                    } else {
                        format!("{prefix}{content}")
                    };
                    override_values.insert(field.name.as_str(), value);
                } else {
                    override_values.insert(
                        field.name.as_str(),
                        get(&row, &field.name).cloned().unwrap_or(Value::Null),
                    );
                }
            }
            if self.is_local_side_of_bidirectional_many_to_many_relation(table, &field) {
                override_values.insert(field.name.as_str(), 0);
            }
        }
        if table == "pages" {
            self.localize_page(uid, &row, &override_values)
        } else {
            self.localize_record(table, uid, &row, language, &override_values)
        }
    }

    /// `isLocalSideOfBidirectionalManyToManyRelation()`.
    fn is_local_side_of_bidirectional_many_to_many_relation(
        &self,
        table: &str,
        field: &crate::schema::Field,
    ) -> bool {
        if !field.is_relational() || field.relationship_type() != RelationshipType::ManyToMany {
            return false;
        }
        if !php::empty(get(&field.config, "MM_oppositeUsage")) {
            return true;
        }
        let mm_table = string_at(&field.config, "MM");
        for (other_table, other_field) in self.ctx.db.schema.passive_many_to_many(table) {
            if let Some(other) = self
                .schema(other_table)
                .and_then(|schema| schema.field(other_field).cloned())
                && string_at(&other.config, "MM") == mm_table
                && string_at(&other.config, "MM_opposite_field") == field.name
            {
                return true;
            }
        }
        false
    }

    /// `getSiteLanguageForPage()`.
    fn site_language_for_page(
        &self,
        page_id: i64,
        language_id: i64,
    ) -> Result<Option<crate::context::SiteLanguage>, Error> {
        if let Some(site) = self.ctx.site_by_page_id(page_id)?
            && let Some(language) = site.language(language_id)
        {
            return Ok(Some(language.clone()));
        }
        for site in self.ctx.env.sites.borrow().iter() {
            if let Some(language) = site.language(language_id) {
                return Ok(Some(language.clone()));
            }
        }
        Ok(None)
    }

    /// `localizeRecord()`.
    fn localize_record(
        &mut self,
        table: &str,
        uid: i64,
        row: &Array,
        language: i64,
        override_values: &Array,
    ) -> Result<Option<i64>, Error> {
        let schema = self.schema(table).expect("schema exists");
        let row = purge_computed_properties(row);
        let previous =
            self.previous_localized_record_uid(table, uid, int_at(&row, "pid"), language)?;
        let dest_pid = -previous;
        let tsc_pid =
            self.ctx
                .db
                .tsconfig_pid_value(table, &Value::Int(uid), &Value::Int(dest_pid))?;
        let ts_config = self.ctx.tcemain(tsc_pid)?;
        let table_entries = self.table_entries(table, &ts_config);
        let new_id = self.ctx.unique_id("NEW");
        let disabled_field = schema.disabled_field();
        let row = php::without_keys(&row, &NON_FIELDS);
        if !self.check_modify_access_list(table)? {
            self.log(
                table,
                uid,
                action::LOCALIZE,
                log_error::USER_ERROR,
                "Attempt to localize record \"{table}:{uid}\" without permission to modify table \"{table}\"",
                log_data(&[("table", Value::from(table)), ("uid", Value::Int(uid))]),
                -1,
            )?;
            return Ok(None);
        }
        let page = self.ctx.db.record("pages", tsc_pid)?.unwrap_or_default();
        if !self.has_permission_to_insert(table, tsc_pid, &page, 0)? {
            self.log(
                table,
                uid,
                action::LOCALIZE,
                log_error::USER_ERROR,
                "Attempt to localize record \"{table}:{uid}\" on pages:{pid} where table \"{table}\" is not allowed",
                log_data(&[("table", Value::from(table)), ("uid", Value::Int(uid)), ("pid", Value::Int(tsc_pid))]),
                -1,
            )?;
            return Ok(None);
        }
        let mut access_row = php::array_replace_recursive(&row, override_values);
        access_row.insert("pid", dest_pid);
        let access = self.check_record_edit_access(table, &access_row, true, false)?;
        if !access.is_allowed {
            self.log(
                table,
                uid,
                action::LOCALIZE,
                log_error::USER_ERROR,
                "Attempt to localize record \"{table}:{uid}\" without having permissions to do so [{reason}]",
                log_data(&[("table", Value::from(table)), ("uid", Value::Int(uid)), ("reason", Value::from(access.error_message))]),
                -1,
            )?;
            return Ok(None);
        }
        let mut data = Array::new();
        for (key, value) in row.iter() {
            let field = php::key_string(key);
            let mut value = value.clone();
            if field == "pid" {
                value = Value::Int(dest_pid);
            } else if let Some(override_value) = override_values.get(key) {
                value = override_value.clone();
            } else {
                if disabled_field.as_deref() == Some(field.as_str())
                    && !value.to_bool()
                    && schema.hide_at_copy()
                    && !php::bool_at(&self.ctx.user.uc, "neverHideAtCopy")
                    && !php::bool_at(&table_entries, "disableHideAtCopy")
                {
                    value = Value::Int(1);
                }
                let config = self.field_config(table, &field, &row)?;
                value = self.copy_record_proc_based_on_field_type(
                    table, uid, &field, value, &row, &config, tsc_pid, language,
                )?;
            }
            data.insert(key.clone(), value);
        }
        if let Some(edit_lock) = schema.edit_lock_field() {
            data.insert(edit_lock.as_str(), 0);
        }
        if let Some(original) = schema.ancestor_reference_field() {
            data.insert(original.as_str(), uid);
        }
        let mut datamap = Array::new();
        let mut records = Array::new();
        records.insert(new_id.as_str(), data);
        datamap.insert(table, records);
        let copy = self.run_local_datamap(datamap)?;
        let new_uid = copy
            .subst_new(&new_id)
            .map(|v| php::int(&v))
            .filter(|v| *v != 0);
        if let Some(new_uid) = new_uid {
            self.set_copy_mapping(table, uid, new_uid);
        }
        Ok(new_uid)
    }

    /// `localizePage()`.
    fn localize_page(
        &mut self,
        uid: i64,
        row: &Array,
        override_values: &Array,
    ) -> Result<Option<i64>, Error> {
        let schema = self.schema("pages").expect("pages schema exists");
        let mut override_values = override_values.clone();
        override_values.insert("pid", get(row, "pid").cloned().unwrap_or(Value::Null));
        if let Some(hidden) = schema.disabled_field() {
            let default = schema
                .field(&hidden)
                .map_or(Value::Null, |f| f.default_value());
            let value = get(row, &hidden)
                .filter(|v| !v.is_null())
                .cloned()
                .unwrap_or(default);
            override_values.insert(hidden.as_str(), value.clone());
            if !value.to_bool() {
                let ts_config = self.ctx.tcemain(uid)?;
                let table_entries = self.table_entries("pages", &ts_config);
                if schema.hide_at_copy()
                    && !php::bool_at(&self.ctx.user.uc, "neverHideAtCopy")
                    && !php::bool_at(&table_entries, "disableHideAtCopy")
                {
                    override_values.insert(hidden.as_str(), 1);
                }
            }
        }
        let temporary = self.ctx.unique_id("NEW");
        let mut datamap = Array::new();
        let mut records = Array::new();
        records.insert(temporary.as_str(), override_values);
        datamap.insert("pages", records);
        let copy = self.run_local_datamap(datamap)?;
        let new_uid = copy
            .subst_new(&temporary)
            .map(|v| php::int(&v))
            .filter(|v| *v != 0);
        if let Some(new_uid) = new_uid {
            self.set_copy_mapping("pages", uid, new_uid);
        }
        Ok(new_uid)
    }

    /// `getPreviousLocalizedRecordUid()`.
    fn previous_localized_record_uid(
        &self,
        table: &str,
        uid: i64,
        pid: i64,
        language: i64,
    ) -> Result<i64, Error> {
        let schema = self.schema(table).expect("schema exists");
        let Some(sort_column) = schema.sort_by_field() else {
            return Ok(uid);
        };
        let language_capability = schema.language().expect("language aware");
        let mut select = vec![
            sort_column.clone(),
            language_capability.language_field.clone(),
            language_capability.translation_origin_pointer_field.clone(),
            "pid".into(),
            "uid".into(),
        ];
        if table == "tt_content" {
            select.push("colPos".into());
        }
        let select_refs: Vec<&str> = select.iter().map(String::as_str).collect();
        let Some(row) = self.ctx.db.record_fields(table, uid, &select_refs)? else {
            return Ok(uid);
        };
        let mut query = self.ctx.db.query_deleted();
        let pid_parameter = query.create_named_parameter(pid);
        let language_parameter =
            query.create_named_parameter(int_at(&row, &language_capability.language_field));
        let sort_parameter = query.create_named_parameter(int_at(&row, &sort_column));
        let expr = query.expr();
        let condition = expr.and(vec![
            expr.eq("pid", &pid_parameter),
            expr.eq(&language_capability.language_field, &language_parameter),
            expr.lt(&sort_column, &sort_parameter),
        ]);
        query
            .select(&select_refs)
            .from(table, None)
            .and_where(condition)
            .order_by(&sort_column, typo3_database::Order::Desc)
            .order_by("uid", typo3_database::Order::Desc)
            .set_max_results(1);
        if table == "tt_content" {
            let parameter = query.create_named_parameter(int_at(&row, "colPos"));
            let condition = query.expr().eq("colPos", &parameter);
            query.and_where(condition);
        }
        if let Some(previous) = self.ctx.db.fetch_one(&query)?
            && let Some(localized) = self.ctx.db.record_translation(
                table,
                int_at(&previous, "uid"),
                Some(pid),
                language,
                self.workspace(),
            )?
        {
            return Ok(int_at(&localized, "uid"));
        }
        Ok(uid)
    }

    /// `inlineLocalizeSynchronize()`.
    fn inline_localize_synchronize(
        &mut self,
        table: &str,
        id: i64,
        command: &Array,
    ) -> Result<(), Error> {
        let schema = self.schema(table).expect("schema exists");
        let field = string_at(command, "field");
        let language = get(command, "language").map_or(0, php::int);
        let action_name = string_at(command, "action");
        let ids: Vec<Value> = match get(command, "ids") {
            Some(Value::Array(ids)) => ids.values().cloned().collect(),
            _ => Vec::new(),
        };
        if field.is_empty()
            || (!(action_name == "localize" || action_name == "synchronize") && ids.is_empty())
            || !schema.has_field(&field)
        {
            return Ok(());
        }
        if language <= 0 {
            return Ok(());
        }
        let mut parent = self.ctx.db.record(table, id)?;
        self.ctx
            .db
            .workspace_ol(table, &mut parent, self.workspace())?;
        let language_capability = schema.language().expect("language aware");
        let mut id = id;
        let mut parent = parent.unwrap_or_default();
        if php::empty(get(&parent, &language_capability.language_field)) {
            match self.ctx.db.record_translation(
                table,
                int_at(&parent, "uid"),
                Some(int_at(&parent, "pid")),
                language,
                self.workspace(),
            )? {
                Some(localization) => {
                    id = int_at(&localization, "uid");
                    parent = localization;
                }
                None => {
                    let event_pid = if table == "pages" {
                        id
                    } else {
                        int_at(&parent, "pid")
                    };
                    self.log(
                        table,
                        id,
                        action::LOCALIZE,
                        log_error::MESSAGE,
                        "Localization for parent record {table}:{uid} cannot be fetched",
                        log_data(&[("table", Value::from(table)), ("uid", Value::Int(id))]),
                        event_pid,
                    )?;
                    return Ok(());
                }
            }
        }
        if parent.is_empty() {
            return Ok(());
        }
        let field_definition = self
            .field_for_record(table, &field, &parent)?
            .or_else(|| schema.field(&field).cloned())
            .expect("field exists");
        let config = field_definition.config.clone();
        let foreign_table = string_at(&config, "foreign_table");
        let foreign_schema = self.schema(&foreign_table).expect("foreign schema exists");
        let trans_orig_pointer = int_at(
            &parent,
            &language_capability.translation_origin_pointer_field,
        );
        let child_pointer_field = foreign_schema
            .trans_orig_pointer_field()
            .unwrap_or_default();
        if trans_orig_pointer == 0 {
            return Ok(());
        }
        let Some(relation_type) = Self::relation_field_type(&config) else {
            return Ok(());
        };
        let mut original = self.ctx.db.record(table, trans_orig_pointer)?;
        self.ctx
            .db
            .workspace_ol(table, &mut original, self.workspace())?;
        let original = original.unwrap_or_default();
        let mut remove = Array::new();
        let mut handler_original = self.relation_handler();
        handler_original.initialize_for_field(
            table,
            &config,
            &Value::Int(int_at(&original, "uid")),
            get(&original, &field).unwrap_or(&Value::Null),
        )?;
        let elements_original = handler_original.item_array.clone();
        let original_uids: Vec<i64> = elements_original.iter().map(Item::id_int).collect();
        let mut handler_current = self.relation_handler();
        handler_current.initialize_for_field(
            table,
            &config,
            &Value::Int(id),
            get(&parent, &field).unwrap_or(&Value::Null),
        )?;
        let mut translated: Vec<(i64, Value)> = Vec::new();
        let mut translation_only: Vec<(i64, Vec<Item>)> = Vec::new();
        let mut anchor = 0;
        for item in handler_current.item_array.clone() {
            let mut child = self
                .ctx
                .db
                .get_record(&item.table, &item.id, Fields::All, true)?;
            self.ctx
                .db
                .workspace_ol(&item.table, &mut child, self.workspace())?;
            let child_pointer = child
                .as_ref()
                .map_or(0, |c| int_at(c, &child_pointer_field));
            if child_pointer > 0 && original_uids.contains(&child_pointer) {
                translated.push((child_pointer, item.id.clone()));
                anchor = child_pointer;
            } else if child_pointer > 0 && action_name == "synchronize" {
                let mut records = array_at(&remove, &item.table).cloned().unwrap_or_default();
                let mut commands = Array::new();
                commands.insert("delete", 1);
                records.insert(item.id_int(), commands);
                remove.insert(item.table.as_str(), records);
            } else {
                match translation_only.iter_mut().find(|(a, _)| *a == anchor) {
                    Some(entry) => entry.1.push(item.clone()),
                    None => translation_only.push((anchor, vec![item.clone()])),
                }
            }
        }
        let requested: Vec<i64> = ids
            .iter()
            .filter(|id| php::can_be_interpreted_as_integer(id))
            .map(php::int)
            .collect();
        let mut item_array: Vec<Item> = translation_only
            .iter()
            .find(|(a, _)| *a == 0)
            .map(|(_, items)| items.clone())
            .unwrap_or_default();
        for item in elements_original {
            let original_id = item.id_int();
            let mut item = item;
            if let Some((_, translated_id)) =
                translated.iter().rev().find(|(o, _)| *o == original_id)
            {
                item.id = translated_id.clone();
            } else if action_name == "localize"
                || action_name == "synchronize"
                || requested.contains(&original_id)
            {
                if self.is_record_localized(&item.table, original_id, language)? {
                    continue;
                }
                let Some(localized) = self.localize(&item.table, original_id, language)? else {
                    continue;
                };
                item.id = Value::Int(
                    self.auto_version_id(&item.table, &Value::Int(localized))
                        .unwrap_or(localized),
                );
            } else {
                continue;
            }
            item_array.push(item);
            if let Some((_, items)) = translation_only.iter().find(|(a, _)| *a == original_id) {
                item_array.extend(items.iter().cloned());
            }
        }
        handler_current.item_array = item_array;
        let value = handler_current.value_array(false).join(",");
        self.register_db_list_value(table, id, &field, Value::from(value.as_str()));
        if !remove.is_empty() {
            let mut local = self.plain_local();
            local.start_local(Array::new(), remove);
            local.process_cmdmap()?;
            self.s.error_log.extend(local.s.error_log.clone());
            self.s.pagetree_needs_refresh |= local.s.pagetree_needs_refresh;
        }
        let mut update_fields = Array::new();
        match relation_type {
            "list" => update_fields.insert(field.as_str(), value),
            "field" => {
                handler_current.write_foreign_field(&config, &Value::Int(id), 0)?;
                update_fields.insert(field.as_str(), handler_current.count_items());
            }
            _ => {
                handler_current.write_mm(&string_at(&config, "MM"), &Value::Int(id), false)?;
                update_fields.insert(field.as_str(), handler_current.count_items());
            }
        }
        if !update_fields.is_empty() {
            self.update_db(table, id, &update_fields, int_at(&parent, "pid"))?;
        }
        Ok(())
    }

    /// `isRecordLocalized()`.
    fn is_record_localized(&self, table: &str, uid: i64, language: i64) -> Result<bool, Error> {
        let mut row = self.ctx.db.record(table, uid)?;
        self.ctx
            .db
            .workspace_ol(table, &mut row, self.workspace())?;
        let Some(row) = row else {
            return Ok(false);
        };
        Ok(self
            .ctx
            .db
            .record_translation(
                table,
                int_at(&row, "uid"),
                Some(int_at(&row, "pid")),
                language,
                self.workspace(),
            )?
            .is_some())
    }

    /// `remapListedDBRecords()`.
    pub fn remap_listed_db_records(&mut self) -> Result<(), Error> {
        let list = self.s.register_db_list.clone();
        for (table, records) in list.iter() {
            let table = php::key_string(table);
            let Value::Array(records) = records else {
                continue;
            };
            let Some(schema) = self.schema(&table) else {
                continue;
            };
            for (uid, fields) in records.iter() {
                let uid_value = uid.to_value();
                let Value::Array(fields) = fields else {
                    continue;
                };
                let to_update = php::path(
                    &self.s.copy_mapping_array_merged,
                    &[&table, &php::string(&uid_value)],
                )
                .cloned();
                let save_to = match &to_update {
                    Some(value) => {
                        self.ctx
                            .db
                            .ws_map_id(self.workspace(), &table, php::int(value))?
                    }
                    None => 0,
                };
                let mut new_record = Array::new();
                if to_update.as_ref().is_some_and(|v| v.to_bool())
                    && (schema.supports_sub_schema()
                        || fields
                            .values()
                            .any(|v| v.as_str() == Some("FlexForm_reference")))
                {
                    new_record = self
                        .ctx
                        .db
                        .get_record(
                            &table,
                            to_update.as_ref().unwrap_or(&Value::Null),
                            Fields::All,
                            false,
                        )?
                        .unwrap_or_default();
                }
                let mut new_data = Array::new();
                for (field_name, value) in fields.iter() {
                    let field_name = php::key_string(field_name);
                    let Some(field_type) =
                        self.field_for_record(&table, &field_name, &new_record)?
                    else {
                        continue;
                    };
                    let config = field_type.config.clone();
                    match field_type.field_type().as_str() {
                        "group" | "select" | "category" => {
                            let local_uid = to_update.clone().unwrap_or(Value::Null);
                            if let Some(values) =
                                self.remap_db_refs(&config, value, &local_uid, &table)?
                            {
                                new_data.insert(field_name.as_str(), values.join(","));
                            }
                        }
                        "flex" => {
                            if value.as_str() == Some("FlexForm_reference")
                                && !new_record.is_empty()
                            {
                                let mut original = Some(new_record.clone());
                                self.ctx.db.workspace_ol(
                                    &table,
                                    &mut original,
                                    self.workspace(),
                                )?;
                                let original = original.unwrap_or_default();
                                if let Some(structure) = crate::flexform::data_structure(
                                    self.ctx,
                                    &table,
                                    &field_name,
                                    &config,
                                    &original,
                                )? {
                                    let mut current = crate::flexform::xml2array(&string_at(
                                        &original,
                                        &field_name,
                                    ))
                                    .unwrap_or_default();
                                    let data =
                                        array_at(&current, "data").cloned().unwrap_or_default();
                                    let local_uid = to_update.clone().unwrap_or(Value::Null);
                                    let data = self.remap_flex_form_db_relations(
                                        data, &structure, &table, &local_uid,
                                    )?;
                                    current.insert("data", data);
                                    new_data.insert(
                                        field_name.as_str(),
                                        crate::flexform::flex_array_to_xml(&current),
                                    );
                                }
                            }
                        }
                        "inline" => self.remap_listed_db_records_proc_inline(
                            &config,
                            value,
                            php::int(&uid_value),
                            &table,
                        )?,
                        "file" => self.remap_listed_db_records_proc_file(
                            &config,
                            value,
                            php::int(&uid_value),
                            &table,
                        )?,
                        _ => {}
                    }
                }
                if !new_data.is_empty()
                    && let Some(current) = self.ctx.db.get_record(
                        &table,
                        &Value::Int(save_to),
                        Fields::List(&["pid"]),
                        false,
                    )?
                {
                    self.update_db(&table, save_to, &new_data, int_at(&current, "pid"))?;
                }
            }
        }
        Ok(())
    }

    /// `remapFlexFormDBRelations()`.
    fn remap_flex_form_db_relations(
        &mut self,
        mut data: Array,
        structure: &Array,
        table: &str,
        uid: &Value,
    ) -> Result<Array, Error> {
        let sheets = array_at(structure, "sheets").cloned().unwrap_or_default();
        for (sheet_key, sheet) in sheets.iter() {
            let sheet_key = php::key_string(sheet_key);
            let Some(Value::Array(elements)) = php::item(sheet, "ROOT")
                .and_then(|root| php::item(root, "el"))
                .cloned()
            else {
                continue;
            };
            for (element_key, element) in elements.iter() {
                let element_key = php::key_string(element_key);
                if php::item(element, "type").map(php::string).as_deref() == Some("array") {
                    let Some(Value::Array(section_elements)) = php::item(element, "el").cloned()
                    else {
                        continue;
                    };
                    let Some(containers) =
                        php::array_path(&data, &[&sheet_key, "lDEF", &element_key, "el"]).cloned()
                    else {
                        continue;
                    };
                    for (container_key, container) in containers.iter() {
                        let container_key = php::key_string(container_key);
                        let Value::Array(container) = container else {
                            continue;
                        };
                        for (container_type, _) in container.iter() {
                            let container_type = php::key_string(container_type);
                            let Some(Value::Array(type_elements)) =
                                php::path(&section_elements, &[&container_type, "el"]).cloned()
                            else {
                                continue;
                            };
                            for (child_key, child) in type_elements.iter() {
                                let child_key = php::key_string(child_key);
                                let path = [
                                    sheet_key.as_str(),
                                    "lDEF",
                                    element_key.as_str(),
                                    "el",
                                    container_key.as_str(),
                                    container_type.as_str(),
                                    "el",
                                    child_key.as_str(),
                                    "vDEF",
                                ];
                                let Some(value) =
                                    php::path(&data, &path).filter(|v| !v.is_null()).cloned()
                                else {
                                    continue;
                                };
                                let config = match php::item(child, "config") {
                                    Some(Value::Array(config)) => config.clone(),
                                    _ => Array::new(),
                                };
                                if Self::is_reference_field(&config)
                                    && !php::string(&value).is_empty()
                                    && let Some(values) =
                                        self.remap_db_refs(&config, &value, uid, table)?
                                {
                                    data = crate::check_value::set_path(
                                        &data,
                                        &path,
                                        Value::from(values.join(",")),
                                    );
                                }
                            }
                        }
                    }
                } else {
                    let path = [sheet_key.as_str(), "lDEF", element_key.as_str(), "vDEF"];
                    let Some(value) = php::path(&data, &path).filter(|v| !v.is_null()).cloned()
                    else {
                        continue;
                    };
                    let config = match php::item(element, "config") {
                        Some(Value::Array(config)) => config.clone(),
                        _ => Array::new(),
                    };
                    if Self::is_reference_field(&config)
                        && !php::string(&value).is_empty()
                        && let Some(values) = self.remap_db_refs(&config, &value, uid, table)?
                    {
                        data = crate::check_value::set_path(
                            &data,
                            &path,
                            Value::from(values.join(",")),
                        );
                    }
                }
            }
        }
        Ok(data)
    }

    /// `remapDBRefs()` with copied uids remapped: the new list, `None` if unchanged.
    fn remap_db_refs(
        &mut self,
        config: &Array,
        value: &Value,
        local_uid: &Value,
        table: &str,
    ) -> Result<Option<Vec<String>>, Error> {
        let mut set = false;
        let prepend = string_at(config, "type") == "group" && php::bool_at(config, "prepend_tname");
        let dont_remap = php::trim_explode(",", &string_at(config, "dontRemapTablesOnCopy"), true);
        let mut handler = self.relation_handler();
        handler.initialize_for_field(table, config, local_uid, value)?;
        let existing: Vec<(String, i64)> = handler
            .item_array
            .iter()
            .map(|item| (item.table.clone(), item.id_int()))
            .collect();
        let mut stale_removed = false;
        let mut items = Vec::new();
        for item in handler.item_array.clone() {
            let map_id = php::path(
                &self.s.copy_mapping_array_merged,
                &[&item.table, &item.id_int().to_string()],
            )
            .map_or(0, php::int);
            if map_id != 0 && !dont_remap.contains(&item.table) {
                set = true;
                if !php::empty(get(config, "MM"))
                    && !php::bool_at(config, "multiple")
                    && existing.contains(&(item.table.clone(), map_id))
                {
                    stale_removed = true;
                    continue;
                }
                let mut item = item;
                item.id = Value::Int(map_id);
                items.push(item);
            } else {
                items.push(item);
            }
        }
        handler.item_array = items;
        if !php::empty(get(config, "MM")) {
            handler.purge_item_array(None)?;
            if handler.is_purged() {
                set = true;
            }
            if self.workspace() != 0 {
                return Err(Error::unsupported("MM relations of copies in workspaces"));
            }
        }
        if set {
            if php::bool_at(config, "MM") {
                handler.write_mm(&string_at(config, "MM"), local_uid, prepend)?;
                if stale_removed {
                    return Ok(Some(vec![handler.count_items().to_string()]));
                }
            } else {
                return Ok(Some(handler.value_array(prepend)));
            }
        }
        Ok(None)
    }

    /// `remapListedDBRecords_procInline()`.
    fn remap_listed_db_records_proc_inline(
        &mut self,
        config: &Array,
        value: &Value,
        uid: i64,
        table: &str,
    ) -> Result<(), Error> {
        let to_update = php::path(
            &self.s.copy_mapping_array_merged,
            &[table, &uid.to_string()],
        )
        .cloned();
        if !php::bool_at(config, "foreign_table") {
            return Ok(());
        }
        let Some(relation_type) = Self::relation_field_type(config) else {
            return Ok(());
        };
        if relation_type == "mm" {
            self.remap_db_refs(
                config,
                value,
                to_update.as_ref().unwrap_or(&Value::Null),
                table,
            )?;
            return Ok(());
        }
        let mut handler = self.relation_handler();
        handler.initialize_for_field(table, config, &Value::Int(0), value)?;
        let mut update_pids: Vec<(String, Vec<i64>)> = Vec::new();
        for item in handler.item_array.iter_mut() {
            let entry = match update_pids.iter_mut().find(|(t, _)| *t == item.table) {
                Some(entry) => entry,
                None => {
                    update_pids.push((item.table.clone(), Vec::new()));
                    update_pids.last_mut().expect("just pushed")
                }
            };
            entry.1.push(item.id_int());
            if let Some(version) = php::path(
                &self.s.auto_version_id_map,
                &[&item.table, &item.id_int().to_string()],
            ) {
                let version = php::int(version);
                entry.1.push(version);
                item.id = Value::Int(version);
            }
        }
        if relation_type == "field" {
            handler.write_foreign_field(
                config,
                &Value::Int(uid),
                to_update.as_ref().map_or(0, php::int),
            )?;
        }
        let pid_to_update = if table == "pages" {
            to_update.as_ref().map(php::int)
        } else {
            php::path(&self.register_db_pids, &[table, &uid.to_string()])
                .and_then(|page| {
                    php::path(
                        &self.s.copy_mapping_array_merged,
                        &["pages", &php::string(page)],
                    )
                })
                .map(php::int)
        };
        self.update_pids_of_children(pid_to_update, &update_pids)
    }

    /// `remapListedDBRecords_procFile()`.
    fn remap_listed_db_records_proc_file(
        &mut self,
        config: &Array,
        value: &Value,
        uid: i64,
        table: &str,
    ) -> Result<(), Error> {
        let to_update = php::path(
            &self.s.copy_mapping_array_merged,
            &[table, &uid.to_string()],
        )
        .cloned();
        let mut handler = self.relation_handler();
        handler.initialize_for_field(table, config, &Value::Int(0), value)?;
        let mut update_pids: Vec<(String, Vec<i64>)> = Vec::new();
        for item in handler.item_array.iter_mut() {
            let entry = match update_pids.iter_mut().find(|(t, _)| *t == item.table) {
                Some(entry) => entry,
                None => {
                    update_pids.push((item.table.clone(), Vec::new()));
                    update_pids.last_mut().expect("just pushed")
                }
            };
            entry.1.push(item.id_int());
            if let Some(version) = php::path(
                &self.s.auto_version_id_map,
                &[&item.table, &item.id_int().to_string()],
            ) {
                let version = php::int(version);
                entry.1.push(version);
                item.id = Value::Int(version);
            }
        }
        handler.write_foreign_field(
            config,
            &Value::Int(uid),
            to_update.as_ref().map_or(0, php::int),
        )?;
        let pid_to_update = if table == "pages" {
            to_update.as_ref().map(php::int)
        } else {
            php::path(&self.register_db_pids, &[table, &uid.to_string()])
                .and_then(|page| {
                    php::path(
                        &self.s.copy_mapping_array_merged,
                        &["pages", &php::string(page)],
                    )
                })
                .map(php::int)
        };
        self.update_pids_of_children(pid_to_update, &update_pids)
    }

    fn update_pids_of_children(
        &self,
        pid_to_update: Option<i64>,
        update_pids: &[(String, Vec<i64>)],
    ) -> Result<(), Error> {
        let Some(mut pid) = pid_to_update.filter(|pid| *pid != 0) else {
            return Ok(());
        };
        if update_pids.is_empty() {
            return Ok(());
        }
        if let Some(live) = self
            .ctx
            .db
            .live_version_id_of_record("pages", &Value::Int(pid))?
        {
            pid = live;
        }
        pid = self.default_language_page_id(pid)?;
        let mut values = Array::new();
        values.insert("pid", pid);
        for (table, uids) in update_pids {
            if table.is_empty() {
                continue;
            }
            for uid in uids {
                self.raw_update(table, &values, *uid)?;
            }
        }
        Ok(())
    }

    /// `deleteAction()`.
    pub fn delete_action(
        &mut self,
        table: &str,
        uid: i64,
        no_record_check: bool,
        force_hard_delete: bool,
    ) -> Result<(), Error> {
        if uid <= 0 {
            self.log(
                table,
                uid,
                action::DELETE,
                log_error::SYSTEM_ERROR,
                "Can not delete \"{table}:{uid}\": uid must be a positive int larger than zero",
                log_data(&[("table", Value::from(table)), ("uid", Value::Int(uid))]),
                0,
            )?;
            return Ok(());
        }
        let Some(record) = self.ctx.db.record_raw(table, uid)? else {
            return Ok(());
        };
        self.delete_action_with_record(table, &record, no_record_check, force_hard_delete)
    }

    fn delete_action_with_record(
        &mut self,
        table: &str,
        record: &Array,
        no_record_check: bool,
        force_hard_delete: bool,
    ) -> Result<(), Error> {
        let uid = int_at(record, "uid");
        if !no_record_check && !self.check_modify_access_list(table)? {
            self.log(
                table,
                0,
                action::DELETE,
                log_error::USER_ERROR,
                "Cannot delete \"{table}:{uid}\" without permission",
                log_data(&[("table", Value::from(table)), ("uid", Value::Int(uid))]),
                -1,
            )?;
            return Ok(());
        }
        if int_at(record, "t3ver_wsid") != 0 {
            return Err(Error::unsupported("deleting workspace versions"));
        }
        let mut was_deleted = false;
        for hook in self.cmdmap_hooks() {
            self.run_hook(|context| {
                hook.delete_record(table, uid, record, &mut was_deleted, context)
            })?;
        }
        if was_deleted {
            return Ok(());
        }
        if self.workspace() != 0 {
            return Err(Error::unsupported("deleting records in workspaces"));
        }
        self.delete_el(table, record, no_record_check, force_hard_delete)
    }

    /// `deleteEl()`.
    fn delete_el(
        &mut self,
        table: &str,
        record: &Array,
        no_record_check: bool,
        force_hard_delete: bool,
    ) -> Result<(), Error> {
        let uid = int_at(record, "uid");
        if table == "pages" {
            let pointer_field = self
                .schema("pages")
                .and_then(|s| s.trans_orig_pointer_field())
                .unwrap_or_default();
            let parent = int_at(record, &pointer_field);
            let mut sub_pages = Vec::new();
            if parent == 0 {
                sub_pages = self.sub_pages_of_page(uid, !force_hard_delete)?;
            }
            let mut default_page = record.clone();
            if parent != 0 {
                match self.ctx.db.record_raw("pages", parent)? {
                    Some(page) => default_page = page,
                    None => {
                        self.log(
                            table,
                            uid,
                            action::DELETE,
                            log_error::SYSTEM_ERROR,
                            "Can not delete localized \"pages:{uid}\", default language page record \"pages:{localizationParent}\" not found",
                            log_data(&[("uid", Value::Int(uid)), ("localizationParent", Value::Int(parent))]),
                            0,
                        )?;
                        return Ok(());
                    }
                }
            }
            if !no_record_check
                && let Some(error) =
                    self.can_delete_page(record, &default_page, &sub_pages, !force_hard_delete)?
            {
                self.log(
                    "pages",
                    uid,
                    action::DELETE,
                    log_error::SYSTEM_ERROR,
                    &error,
                    Array::new(),
                    -1,
                )?;
                return Ok(());
            }
            let saved = self.discards_dependent_versions;
            self.discards_dependent_versions = true;
            for sub_page in &sub_pages {
                self.delete_specific_page(sub_page, force_hard_delete)?;
            }
            self.delete_specific_page(record, force_hard_delete)?;
            self.discards_dependent_versions = saved;
        } else {
            self.delete_record(table, record, no_record_check, force_hard_delete)?;
        }
        Ok(())
    }

    /// `deleteRecord()`.
    fn delete_record(
        &mut self,
        table: &str,
        record: &Array,
        no_record_check: bool,
        force_hard_delete: bool,
    ) -> Result<(), Error> {
        let workspace = self.workspace();
        let uid = int_at(record, "uid");
        if let Some(hard) = self.deleted_records.get(&(table.to_string(), uid))
            && (*hard || !force_hard_delete)
        {
            return Ok(());
        }
        let Some(schema) = self.schema(table).filter(|_| uid > 0) else {
            self.log(
                table,
                uid,
                action::DELETE,
                log_error::USER_ERROR,
                "Attempt to delete record without delete-permissions [Invalid table or UID]",
                Array::new(),
                -1,
            )?;
            return Ok(());
        };
        let access = self.check_record_edit_access(table, record, false, true)?;
        if !access.is_allowed {
            self.log(
                table,
                uid,
                action::DELETE,
                log_error::USER_ERROR,
                "Attempt to delete record without delete-permissions [{reason}]",
                log_data(&[("reason", Value::from(access.error_message))]),
                -1,
            )?;
            return Ok(());
        }
        let perms = if table == "sys_file_reference" && get(&self.s.datamap, "pages").is_some() {
            permission::PAGE_EDIT
        } else {
            permission::CONTENT_EDIT
        };
        if int_at(record, "t3ver_wsid") > 0 {
            return Ok(());
        }
        if !no_record_check {
            let page = if int_at(record, "pid") > 0 {
                match self.ctx.db.record_raw("pages", int_at(record, "pid"))? {
                    Some(page) => PageContext::Row(page),
                    None => {
                        self.log(
                            table,
                            uid,
                            action::DELETE,
                            log_error::USER_ERROR,
                            "Attempt to delete record \"{table}:{uid}\" which is not assigned to a valid page",
                            log_data(&[("table", Value::from(table)), ("uid", Value::Int(uid))]),
                            -1,
                        )?;
                        return Ok(());
                    }
                }
            } else {
                PageContext::RootPage
            };
            if !self.has_page_context_permission(table, perms, &page, true)? {
                self.log(
                    table,
                    uid,
                    action::DELETE,
                    log_error::USER_ERROR,
                    "Attempt to delete record \"{table}:{uid}\" without permission",
                    log_data(&[("table", Value::from(table)), ("uid", Value::Int(uid))]),
                    -1,
                )?;
                return Ok(());
            }
        }
        let parent = self
            .ctx
            .db
            .real_page_id(table, &Value::Int(uid), &Value::Null)?
            .unwrap_or(0);
        self.register_record_id_for_page_cache_clearing(table, uid, Some(parent));
        let pid = int_at(record, "pid");
        if let Some(deleted) = schema.soft_delete_field().filter(|_| !force_hard_delete) {
            let mut update = Array::new();
            update.insert(deleted.as_str(), 1);
            if let Some(tstamp) = schema.updated_at_field() {
                update.insert(tstamp.as_str(), self.ctx.exec_time);
            }
            self.delete_record_proc_fields(table, record, false, no_record_check)?;
            self.delete_l10n_overlay_records(table, uid, false, no_record_check)?;
            self.raw_update(table, &update, uid)?;
            self.log(
                table,
                uid,
                action::DELETE,
                log_error::MESSAGE,
                "Record {table}:{uid} was deleted from pages:{pid}",
                log_data(&[
                    ("table", Value::from(table)),
                    ("uid", Value::Int(uid)),
                    ("pid", Value::Int(pid)),
                ]),
                pid,
            )?;
        } else {
            self.delete_record_proc_fields(table, record, true, no_record_check)?;
            self.hard_delete_single_record(table, uid)?;
            self.delete_l10n_overlay_records(table, uid, false, no_record_check)?;
            self.log(
                table,
                uid,
                action::DELETE,
                log_error::MESSAGE,
                "Record {table}:{uid} was deleted unrecoverable from pages:{pid}",
                log_data(&[
                    ("table", Value::from(table)),
                    ("uid", Value::Int(uid)),
                    ("pid", Value::Int(pid)),
                ]),
                pid,
            )?;
        }
        self.deleted_records.insert(
            (table.to_string(), uid),
            schema.soft_delete_field().is_none() || force_hard_delete,
        );
        crate::log::write_history(
            self.ctx,
            history_action::DELETE,
            table,
            uid,
            None,
            &self.s.correlation_scope,
        )?;
        self.update_ref_index(table, uid, None);
        self.register_references_to_item(table, uid, workspace);
        Ok(())
    }

    /// `deleteSpecificPage()`.
    fn delete_specific_page(
        &mut self,
        record: &Array,
        force_hard_delete: bool,
    ) -> Result<(), Error> {
        let pages = self.schema("pages").expect("pages schema exists");
        let language = pages.language().expect("pages are language aware");
        let workspace = self.workspace();
        let uid = int_at(record, "uid");
        let mut page_in_default = uid;
        let mut is_translation = false;
        let parent = int_at(record, &language.translation_origin_pointer_field);
        let mut page_language = 0;
        if parent > 0 {
            page_in_default = parent;
            is_translation = true;
            page_language = get(record, &language.language_field).map_or(0, php::int);
        }
        let mut other_localization_exists = false;
        if is_translation && force_hard_delete {
            let mut query = self.ctx.db.query_deleted();
            let a = query.create_named_parameter(page_in_default);
            let b = query.create_named_parameter(page_language);
            let expr = query.expr();
            let condition = expr.and(vec![
                expr.eq(&language.translation_origin_pointer_field, &a),
                expr.eq(&language.language_field, &b),
            ]);
            query.count("uid").from("pages", None).and_where(condition);
            other_localization_exists = self
                .ctx
                .db
                .fetch_value(&query)?
                .is_some_and(|v| v.to_bool());
        }
        if !other_localization_exists {
            for schema in self.ctx.db.schema.all().cloned().collect::<Vec<_>>() {
                let table = schema.name.clone();
                if table == "pages" || (is_translation && !schema.is_language_aware()) {
                    continue;
                }
                let base = |instance: &Self| {
                    if force_hard_delete {
                        instance.ctx.db.query_unrestricted()
                    } else {
                        instance.ctx.db.query_deleted()
                    }
                };
                let mut query = base(self);
                query
                    .select(&["*"])
                    .from(&table, None)
                    .order_by("uid", typo3_database::Order::Asc);
                let mut conditions: Vec<(String, Value)> = Vec::new();
                if is_translation {
                    conditions.push(("pid".into(), Value::Int(page_in_default)));
                    conditions.push((
                        schema.language_field().unwrap_or_default(),
                        Value::Int(page_language),
                    ));
                } else {
                    conditions.push(("pid".into(), Value::Int(uid)));
                }
                for (field, value) in &conditions {
                    let parameter = query.create_named_parameter(php::to_db(value));
                    let condition = query.expr().eq(field, &parameter);
                    query.and_where(condition);
                }
                if schema.is_workspace_aware() {
                    let parameter = query.create_named_parameter(0);
                    let condition = query.expr().eq("t3ver_oid", &parameter);
                    query.and_where(condition);
                }
                let mut remaining_query = None;
                let mut pointer_field = None;
                if !is_translation && let Some(table_language) = schema.language() {
                    let pointer = table_language.translation_origin_pointer_field.clone();
                    let mut remaining = base(self);
                    remaining
                        .select(&["*"])
                        .from(&table, None)
                        .order_by("uid", typo3_database::Order::Asc);
                    for (field, value) in &conditions {
                        let parameter = remaining.create_named_parameter(php::to_db(value));
                        let condition = remaining.expr().eq(field, &parameter);
                        remaining.and_where(condition);
                    }
                    if schema.is_workspace_aware() {
                        let parameter = remaining.create_named_parameter(0);
                        let condition = remaining.expr().eq("t3ver_oid", &parameter);
                        remaining.and_where(condition);
                    }
                    let zero = remaining.create_named_parameter(0);
                    let condition = remaining.expr().gt(&pointer, &zero);
                    remaining.and_where(condition);
                    if schema.is_workspace_aware() {
                        let zero = remaining.create_named_parameter(0);
                        let condition = remaining.expr().eq("t3ver_wsid", &zero);
                        remaining.and_where(condition);
                    }
                    let zero = query.create_named_parameter(0);
                    let pointer_condition = query.expr().eq(&pointer, &zero);
                    let condition = if schema.is_workspace_aware() {
                        let ws_zero = query.create_named_parameter(0);
                        let expr = query.expr();
                        expr.or(vec![pointer_condition, expr.gt("t3ver_wsid", &ws_zero)])
                    } else {
                        pointer_condition
                    };
                    query.and_where(condition);
                    remaining_query = Some(remaining);
                    pointer_field = Some(pointer);
                }
                let mut processed: Vec<i64> = Vec::new();
                for row in self.ctx.db.fetch_all(&query)? {
                    processed.push(int_at(&row, "uid"));
                    if int_at(&row, "t3ver_wsid") > 0 {
                        return Err(Error::unsupported(
                            "discarding workspace records of deleted pages",
                        ));
                    }
                    self.discard_workspace_versions_of_record(&table, int_at(&row, "uid"))?;
                    self.delete_record(&table, &row, true, force_hard_delete)?;
                }
                if let (Some(remaining), Some(pointer)) = (remaining_query, pointer_field) {
                    for row in self.ctx.db.fetch_all(&remaining)? {
                        if processed.contains(&int_at(&row, &pointer)) {
                            continue;
                        }
                        self.discard_workspace_versions_of_record(&table, int_at(&row, "uid"))?;
                        self.delete_record(&table, &row, true, force_hard_delete)?;
                    }
                }
            }
        }
        self.discard_workspace_versions_of_record("pages", uid)?;
        if !self
            .check_record_edit_access("pages", record, false, !is_translation)?
            .is_allowed
        {
            self.log(
                "pages",
                uid,
                action::DELETE,
                log_error::USER_ERROR,
                "Attempt to delete record \"pages:{uid}\" without delete-permissions",
                log_data(&[("uid", Value::Int(uid))]),
                -1,
            )?;
            return Ok(());
        }
        let parent_uid = self
            .ctx
            .db
            .real_page_id("pages", &Value::Int(uid), &Value::Null)?
            .unwrap_or(0);
        self.register_record_id_for_page_cache_clearing("pages", uid, Some(parent_uid));
        let pid = int_at(record, "pid");
        if int_at(record, "t3ver_wsid") > 0 {
            return Err(Error::unsupported("discarding workspace pages"));
        } else if let Some(deleted) = pages.soft_delete_field().filter(|_| !force_hard_delete) {
            let mut update = Array::new();
            update.insert(deleted.as_str(), 1);
            if let Some(tstamp) = pages.updated_at_field() {
                update.insert(tstamp.as_str(), self.ctx.exec_time);
            }
            self.delete_record_proc_fields("pages", record, false, false)?;
            self.delete_l10n_overlay_records("pages", uid, false, false)?;
            self.raw_update("pages", &update, uid)?;
            self.log(
                "pages",
                uid,
                action::DELETE,
                log_error::MESSAGE,
                "Record pages:{uid} was deleted",
                log_data(&[("uid", Value::Int(uid))]),
                pid,
            )?;
        } else {
            self.delete_l10n_overlay_records("pages", uid, force_hard_delete, false)?;
            self.hard_delete_single_record("pages", uid)?;
            self.log(
                "pages",
                uid,
                action::DELETE,
                log_error::MESSAGE,
                "Record pages:{uid} was deleted unrecoverable",
                log_data(&[("uid", Value::Int(uid))]),
                pid,
            )?;
        }
        crate::log::write_history(
            self.ctx,
            history_action::DELETE,
            "pages",
            uid,
            None,
            &self.s.correlation_scope,
        )?;
        self.update_ref_index("pages", uid, None);
        self.register_references_to_item("pages", uid, workspace);
        Ok(())
    }

    /// `discardWorkspaceVersionsOfRecord()`: there are no versions of live records in the live
    /// workspace, other workspaces are not supported.
    fn discard_workspace_versions_of_record(&mut self, table: &str, uid: i64) -> Result<(), Error> {
        let Some(schema) = self.schema(table) else {
            return Ok(());
        };
        if !schema.is_workspace_aware() {
            return Ok(());
        }
        let mut query = self.ctx.db.query_unrestricted();
        let a = query.create_named_parameter(uid);
        let b = query.create_named_parameter(uid);
        let expr = query.expr();
        let condition = expr.and(vec![expr.neq("uid", &a), expr.eq("t3ver_oid", &b)]);
        query
            .select(&["uid"])
            .from(table, None)
            .and_where(condition);
        if !self.ctx.db.fetch_all(&query)?.is_empty() {
            return Err(Error::unsupported(
                "discarding workspace versions of deleted records",
            ));
        }
        Ok(())
    }

    /// `canDeletePage()`: the error message if the page cannot be deleted.
    fn can_delete_page(
        &self,
        page: &Array,
        default_page: &Array,
        sub_pages: &[Array],
        use_delete_clause: bool,
    ) -> Result<Option<String>, Error> {
        let pointer_field = self
            .schema("pages")
            .and_then(|s| s.trans_orig_pointer_field())
            .unwrap_or_default();
        let parent = int_at(page, &pointer_field);
        let to_check = if parent > 0 { default_page } else { page };
        if !self.has_page_context_permission(
            "pages",
            permission::PAGE_DELETE,
            &PageContext::Row(to_check.clone()),
            use_delete_clause,
        )? {
            return Ok(Some("Attempt to delete page without permissions".into()));
        }
        if !self
            .check_record_edit_access("pages", page, false, parent == 0)?
            .is_allowed
        {
            return Ok(Some(
                "Attempt to delete page which has prohibited localizations".into(),
            ));
        }
        for sub_page in sub_pages {
            if !self.is_admin()
                && !self.does_user_have_access(
                    sub_page,
                    permission::PAGE_DELETE,
                    use_delete_clause,
                )?
            {
                return Ok(Some(
                    "Attempt to delete pages in branch without permissions".into(),
                ));
            }
            if !self
                .check_record_edit_access("pages", sub_page, false, true)?
                .is_allowed
            {
                return Ok(Some(
                    "Attempt to delete page which has prohibited localizations".into(),
                ));
            }
        }
        if !self.is_admin() {
            let mut page_ids = vec![int_at(page, "uid")];
            page_ids.extend(sub_pages.iter().map(|p| int_at(p, "uid")));
            for schema in self.ctx.db.schema.all() {
                let mut query = self.ctx.db.query_deleted();
                let placeholders = query.create_named_parameter_array(page_ids.iter().copied());
                let condition = query.expr().in_list("pid", &placeholders);
                query
                    .count("uid")
                    .from(&schema.name, None)
                    .and_where(condition);
                let count = self.ctx.db.fetch_value(&query)?.map_or(0, |v| php::int(&v));
                if count != 0
                    && (schema.is_read_only() || !self.check_modify_access_list(&schema.name)?)
                {
                    return Ok(Some(format!(
                        "Attempt to delete records from disallowed table \"{}\"",
                        schema.name
                    )));
                }
            }
        }
        Ok(None)
    }

    /// `getSubPagesOfPage()`.
    fn sub_pages_of_page(
        &self,
        pid: i64,
        use_deleted_restriction: bool,
    ) -> Result<Vec<Array>, Error> {
        let language_field = self
            .schema("pages")
            .and_then(|s| s.language_field())
            .unwrap_or_default();
        let mut query = if use_deleted_restriction {
            self.ctx.db.query_deleted()
        } else {
            self.ctx.db.query_unrestricted()
        };
        let parameter = query.create_named_parameter(pid);
        let expr = query.expr();
        let condition = expr.and(vec![
            expr.eq("pid", &parameter),
            expr.eq(&language_field, 0),
            expr.or(vec![
                expr.eq("t3ver_wsid", 0),
                expr.and(vec![
                    expr.gt("t3ver_wsid", 0),
                    expr.eq("t3ver_state", version_state::NEW_PLACEHOLDER),
                ]),
            ]),
        ]);
        query
            .select(&["*"])
            .from("pages", None)
            .and_where(condition)
            .order_by("sorting", typo3_database::Order::Asc);
        let mut pages = Vec::new();
        for row in self.ctx.db.fetch_all(&query)? {
            pages.extend(self.sub_pages_of_page(int_at(&row, "uid"), use_deleted_restriction)?);
            pages.push(row);
        }
        Ok(pages)
    }

    /// `deleteRecord_procFields()`.
    fn delete_record_proc_fields(
        &mut self,
        table: &str,
        record: &Array,
        force_hard_delete: bool,
        no_record_check: bool,
    ) -> Result<(), Error> {
        let uid = int_at(record, "uid");
        for (field_name, value) in record.iter() {
            let field_name = php::key_string(field_name);
            let Some(field) = self.field_for_record(table, &field_name, record)? else {
                continue;
            };
            let config = field.config.clone();
            if get(&config, "type").is_none() {
                continue;
            }
            let field_type = string_at(&config, "type");
            if field_type == "inline" || field_type == "file" {
                if matches!(
                    Self::relation_field_type(&config),
                    Some("list") | Some("field")
                ) {
                    let mut handler = self.relation_handler();
                    if force_hard_delete {
                        handler.undelete_record = true;
                    }
                    handler.initialize_for_field(table, &config, &Value::Int(uid), value)?;
                    let cascade = php::path(&config, &["behaviour", "enableCascadingDelete"]);
                    if cascade.is_none()
                        || cascade.is_some_and(|v| !php::loose_equals(v, &Value::Bool(false)))
                    {
                        for item in handler.item_array.clone() {
                            self.delete_action(
                                &item.table,
                                item.id_int(),
                                no_record_check,
                                force_hard_delete,
                            )?;
                        }
                    }
                }
            } else if Self::is_reference_field(&config) {
                let items = if force_hard_delete && php::bool_at(&config, "MM") {
                    let mut handler = self.relation_handler();
                    handler.initialize_for_field(table, &config, &Value::Int(uid), &Value::Null)?;
                    let previous = handler.item_array.clone();
                    handler.item_array.clear();
                    handler.write_mm(&string_at(&config, "MM"), &Value::Int(uid), false)?;
                    previous
                } else {
                    let allowed = if field_type == "group" {
                        string_at(&config, "allowed")
                    } else {
                        string_at(&config, "foreign_table")
                    };
                    let mut handler = self.relation_handler();
                    handler.start(
                        &php::string(value),
                        &allowed,
                        &string_at(&config, "MM"),
                        &Value::Int(uid),
                        table,
                        &config,
                    )?;
                    handler.item_array.clone()
                };
                for item in items {
                    self.update_ref_index(&item.table, item.id_int(), None);
                }
            } else if field_type == "flex" && !php::string(value).is_empty() {
                for (sheet_field, sheet_value) in crate::flexform::sheet_field_values(
                    self.ctx,
                    table,
                    &field_name,
                    &config,
                    record,
                    value,
                )? {
                    let sheet_config = sheet_field.config.clone();
                    if sheet_field.is_type(&["inline", "file"]) {
                        if matches!(
                            Self::relation_field_type(&sheet_config),
                            Some("list") | Some("field")
                        ) {
                            let mut handler = self.relation_handler();
                            if force_hard_delete {
                                handler.undelete_record = true;
                            }
                            handler.initialize_for_field(
                                table,
                                &sheet_config,
                                &Value::Int(uid),
                                &sheet_value,
                            )?;
                            let cascade =
                                php::path(&sheet_config, &["behaviour", "enableCascadingDelete"]);
                            if cascade.is_none()
                                || cascade
                                    .is_some_and(|v| !php::loose_equals(v, &Value::Bool(false)))
                            {
                                for item in handler.item_array.clone() {
                                    self.delete_action(
                                        &item.table,
                                        item.id_int(),
                                        no_record_check,
                                        force_hard_delete,
                                    )?;
                                }
                            }
                        }
                    } else if Self::is_reference_field(&sheet_config) {
                        let allowed = if string_at(&sheet_config, "type") == "group" {
                            string_at(&sheet_config, "allowed")
                        } else {
                            string_at(&sheet_config, "foreign_table")
                        };
                        let mut handler = self.relation_handler();
                        handler.start(
                            &php::string(value),
                            &allowed,
                            &string_at(&sheet_config, "MM"),
                            &Value::Int(uid),
                            table,
                            &sheet_config,
                        )?;
                        for item in handler.item_array.clone() {
                            self.update_ref_index(&item.table, item.id_int(), None);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// `deleteL10nOverlayRecords()`.
    pub fn delete_l10n_overlay_records(
        &mut self,
        table: &str,
        uid: i64,
        force_hard_delete: bool,
        no_record_check: bool,
    ) -> Result<(), Error> {
        let Some(schema) = self.schema(table) else {
            return Ok(());
        };
        let Some(language) = schema.language() else {
            return Ok(());
        };
        let mut restrictions = typo3_database::Restrictions::default();
        restrictions.add(typo3_database::Restriction::Workspace {
            workspace_id: self.workspace(),
            include_all_versioned_records: false,
        });
        if !force_hard_delete {
            restrictions.add(typo3_database::Restriction::Deleted);
        }
        let mut query = self.ctx.db.query(restrictions);
        let parameter = query.create_named_parameter(uid);
        let condition = query
            .expr()
            .eq(&language.translation_origin_pointer_field, &parameter);
        query.select(&["*"]).from(table, None).and_where(condition);
        for record in self.ctx.db.fetch_all(&query)? {
            let target = if int_at(&record, "t3ver_oid") > 0 {
                int_at(&record, "t3ver_oid")
            } else {
                int_at(&record, "uid")
            };
            self.delete_action(table, target, no_record_check, force_hard_delete)?;
        }
        Ok(())
    }

    /// `undeleteRecord()`.
    fn undelete_record(&mut self, table: &str, uid: i64) -> Result<(), Error> {
        let schema = self.schema(table).expect("schema exists");
        let record = self.ctx.db.record_raw(table, uid)?;
        let delete_field = schema.soft_delete_field().unwrap_or_default();
        let timestamp_field = schema.updated_at_field().unwrap_or_default();
        if !self.check_modify_access_list(table)? {
            self.log(
                table,
                0,
                action::DELETE,
                log_error::USER_ERROR,
                "Cannot restore \"{table}:{uid}\" without permission",
                log_data(&[("table", Value::from(table)), ("uid", Value::Int(uid))]),
                -1,
            )?;
            return Ok(());
        }
        let Some(record) = record else {
            return Ok(());
        };
        if delete_field.is_empty()
            || !php::isset(get(&record, &delete_field))
            || !php::bool_at(&record, &delete_field)
            || (!timestamp_field.is_empty() && !php::isset(get(&record, &timestamp_field)))
            || self.workspace() > 0
            || (schema.is_workspace_aware() && int_at(&record, "t3ver_wsid") > 0)
        {
            return Ok(());
        }
        let record_pid = int_at(&record, "pid");
        if record_pid > 0 {
            let page = self.ctx.db.record_raw("pages", record_pid)?;
            let page_ok = page.as_ref().is_some_and(|page| {
                php::isset(get(page, "deleted")) && !php::bool_at(page, "deleted")
            });
            if !page_ok {
                self.log(
                    table,
                    uid,
                    action::DELETE,
                    log_error::USER_ERROR,
                    "Record \"{table}:{uid}\" can't be restored: The page \"{pid}\" containing it does not exist or is soft-deleted",
                    log_data(&[("table", Value::from(table)), ("uid", Value::Int(uid)), ("pid", Value::Int(record_pid))]),
                    record_pid,
                )?;
                return Ok(());
            }
            if !self.has_permission_to_insert(
                table,
                record_pid,
                page.as_ref().unwrap_or(&Array::new()),
                0,
            )? {
                self.log(
                    "pages",
                    record_pid,
                    action::DELETE,
                    log_error::USER_ERROR,
                    "Record \"{table}:{uid}\" can't be restored: Insufficient user permissions to target page {pid}",
                    log_data(&[("table", Value::from(table)), ("uid", Value::Int(uid)), ("pid", Value::Int(record_pid))]),
                    record_pid,
                )?;
                return Ok(());
            }
        }
        if !self
            .check_record_edit_access(table, &record, false, false)?
            .is_allowed
        {
            self.log(
                table,
                uid,
                action::DELETE,
                log_error::USER_ERROR,
                "Record \"{table}:{uid}\" can't be restored: Insufficient user permissions",
                log_data(&[("table", Value::from(table)), ("uid", Value::Int(uid))]),
                record_pid,
            )?;
            return Ok(());
        }
        self.undelete_record_relations(table, uid, &record)?;
        self.deleted_records.shift_remove(&(table.to_string(), uid));
        let mut update = Array::new();
        update.insert(delete_field.as_str(), 0);
        if !timestamp_field.is_empty() {
            update.insert(timestamp_field.as_str(), self.ctx.exec_time);
        }
        self.raw_update(table, &update, uid)?;
        self.log(
            table,
            uid,
            action::INSERT,
            log_error::MESSAGE,
            "Record \"{table}:{uid}\" was restored on page {pid}",
            log_data(&[
                ("table", Value::from(table)),
                ("uid", Value::Int(uid)),
                ("pid", Value::Int(record_pid)),
            ]),
            record_pid,
        )?;
        self.register_record_id_for_page_cache_clearing(table, uid, Some(record_pid));
        crate::log::write_history(
            self.ctx,
            history_action::UNDELETE,
            table,
            uid,
            None,
            &self.s.correlation_scope,
        )?;
        self.update_ref_index(table, uid, None);
        self.register_references_to_item(table, uid, 0);
        Ok(())
    }

    /// `undeleteRecordRelations()`.
    fn undelete_record_relations(
        &mut self,
        table: &str,
        uid: i64,
        record: &Array,
    ) -> Result<(), Error> {
        let fields = self.fields_for_record(table, record)?;
        for (field_name, value) in record.iter() {
            let field_name = php::key_string(field_name);
            let Some(field) = fields.iter().find(|f| f.name == field_name).cloned() else {
                continue;
            };
            let config = field.config.clone();
            let field_type = field.field_type();
            if field_type == "inline" || field_type == "file" {
                if !matches!(
                    Self::relation_field_type(&config),
                    Some("list") | Some("field")
                ) {
                    continue;
                }
                let mut handler = self.relation_handler();
                handler.undelete_record = true;
                handler.initialize_for_field(table, &config, &Value::Int(uid), value)?;
                for item in handler.item_array.clone() {
                    self.undelete_record(&item.table, item.id_int())?;
                }
            } else if Self::is_reference_field(&config) {
                let allowed = if field_type == "group" {
                    string_at(&config, "allowed")
                } else {
                    string_at(&config, "foreign_table")
                };
                let mut handler = self.relation_handler();
                handler.start(
                    &php::string(value),
                    &allowed,
                    &string_at(&config, "MM"),
                    &Value::Int(uid),
                    table,
                    &config,
                )?;
                for item in handler.item_array.clone() {
                    self.update_ref_index(&item.table, item.id_int(), None);
                }
            }
        }
        Ok(())
    }
}

/// `$nonFields`: copied fields that are not processed.
const NON_FIELDS: [&str; 10] = [
    "uid",
    "perms_userid",
    "perms_groupid",
    "perms_user",
    "perms_group",
    "perms_everybody",
    "t3ver_oid",
    "t3ver_wsid",
    "t3ver_state",
    "t3ver_stage",
];

/// `BackendUtility::purgeComputedPropertiesFromRecord()`.
fn purge_computed_properties(record: &Array) -> Array {
    record
        .iter()
        .filter(|(key, _)| !php::key_string(key).starts_with('_'))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// `$datamap[$table][$id] = $values`.
fn set_datamap(datamap: &mut Array, table: &str, id: i64, values: Array) {
    let mut records = array_at(datamap, table).cloned().unwrap_or_default();
    records.insert(id, values);
    datamap.insert(table, records);
}
