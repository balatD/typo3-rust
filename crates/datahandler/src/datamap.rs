//! `process_datamap()`: creating and updating records, filling in the field array, comparing it
//! with the stored record, the remap stack and the language of inline children.

use indexmap::IndexMap;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::handler::{Instance, RemapFunc, SortNumber, log_data};
use crate::localization::LocalResult;
use crate::log::{action, error as log_error};
use crate::permission::PageContext;
use crate::php::{self, array_at, get, int_at, string_at};
use crate::records::Fields;
use crate::schema::TranslationBehaviour;

impl<'c, 'a> Instance<'c, 'a> {
    /// `process_datamap()`.
    pub fn process_datamap(&mut self) -> Result<(), Error> {
        self.control_active_elements();
        self.register_elements_to_be_deleted();
        self.s.datamap = self.unset_elements_to_be_deleted(&self.s.datamap.clone());

        for hook in self.datamap_hooks() {
            self.run_hook(|context| hook.before_datamap(context))?;
        }
        let datamap = self.s.datamap.clone();
        let ctx = self.ctx;
        let enable_logging = self.s.enable_logging;
        let correlation_id = self.s.correlation_id.clone();
        let mut run_local = |command_map: Array| -> Result<LocalResult, Error> {
            let mut local = Instance::new(
                ctx,
                crate::handler::State {
                    enable_logging,
                    correlation_id: correlation_id.clone(),
                    ..crate::handler::State::default()
                },
                false,
            );
            local.start_local(Array::new(), command_map);
            local.process_cmdmap()?;
            Ok(LocalResult {
                copy_mapping_array_merged: local.s.copy_mapping_array_merged.clone(),
                error_log: local.s.error_log.clone(),
                auto_version_id_map: local.s.auto_version_id_map.clone(),
            })
        };
        self.s.datamap = crate::localization::process(self.ctx, &datamap, &mut run_local)?;

        let mut inline_parents: IndexMap<String, Vec<i64>> = IndexMap::new();
        let mut order_of_tables: Vec<String> = Vec::new();
        if get(&self.s.datamap, "pages").is_some() {
            order_of_tables.push("pages".into());
        }
        for table in self.s.datamap.iter().map(|(key, _)| php::key_string(key)) {
            if !order_of_tables.contains(&table) {
                order_of_tables.push(table);
            }
        }
        for table in order_of_tables {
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
            let mut records = array_at(&self.s.datamap, &table)
                .cloned()
                .unwrap_or_default();
            if self.s.reverse_order {
                let mut reversed: Vec<(Key, Value)> = records
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                reversed.reverse();
                records = reversed.into_iter().collect();
                self.s.datamap.insert(table.as_str(), records.clone());
            }
            'records: for (id_key, incoming) in records.iter() {
                let Value::Array(incoming) = incoming else {
                    continue;
                };
                let id_value = id_key.to_value();
                let Some(mut incoming) =
                    self.pre_process_field_array_hooks(incoming.clone(), &table, &id_value)?
                else {
                    continue;
                };
                for hook in self.datamap_hooks() {
                    let proceed = self.run_hook(|context| {
                        hook.pre_process_field_array(&mut incoming, &table, &id_value, context)
                    })?;
                    if !proceed {
                        continue 'records;
                    }
                }
                if !php::can_be_interpreted_as_integer(&id_value) {
                    self.process_new_record(
                        &table,
                        &php::string(&id_value),
                        incoming,
                        &mut inline_parents,
                    )?;
                } else {
                    self.process_update_record(
                        &table,
                        php::int(&id_value),
                        incoming,
                        &mut inline_parents,
                    )?;
                }
            }
        }
        self.process_remap_stack()?;
        self.db_analysis_store_exec()?;
        self.align_language_of_inline_children(inline_parents)?;
        for hook in self.datamap_hooks() {
            self.run_hook(|context| hook.after_datamap(context))?;
        }
        if self.outermost {
            crate::refindex::update(self.ctx)?;
            self.process_clear_cache_queue()?;
            self.ctx.runtime.borrow_mut().elements_to_be_deleted.clear();
        }
        Ok(())
    }

    fn process_new_record(
        &mut self,
        table: &str,
        id: &str,
        incoming: Array,
        inline_parents: &mut IndexMap<String, Vec<i64>>,
    ) -> Result<(), Error> {
        let schema = self.schema(table).expect("schema exists");
        let mut incoming = incoming;
        let mut field_array = self.new_field_array(table, &incoming)?;
        let mut old_pid_value: Option<Value> = None;
        if let Some(pid_value) = get(&incoming, "pid")
            .filter(|value| !value.is_null())
            .cloned()
        {
            let mut can_proceed = true;
            let mut pid = pid_value.clone();
            let pid_string = php::string(&pid_value);
            if pid_string.contains("NEW") {
                let (negative, reference) = match pid_string.strip_prefix('-') {
                    Some(rest) => (true, rest.to_string()),
                    None => (false, pid_string.clone()),
                };
                match self.subst_new(&reference) {
                    Some(uid) => {
                        if !negative {
                            old_pid_value = Some(uid.clone());
                        }
                        pid = Value::Int(if negative {
                            -php::int(&uid)
                        } else {
                            php::int(&uid)
                        });
                    }
                    None => can_proceed = false,
                }
            }
            let pid = php::int(&pid);
            if can_proceed {
                field_array =
                    self.resolve_sorting_and_pid_for_new_record(table, pid, field_array)?;
            }
        }
        if get(&field_array, "pid").is_none() {
            self.log(
                table,
                0,
                action::INSERT,
                log_error::USER_ERROR,
                "Attempt to insert record \"{table}:{id}\" failed: the page to store it on could not be resolved",
                log_data(&[("table", Value::from(table)), ("id", Value::from(id))]),
                -1,
            )?;
            return Ok(());
        }
        let the_real_pid = int_at(&field_array, "pid");
        let language = schema.language();
        let language_field = language.as_ref().map(|l| l.language_field.clone());
        let pointer_field = language
            .as_ref()
            .map(|l| l.translation_origin_pointer_field.clone());
        let incoming_language = language_field
            .as_ref()
            .and_then(|f| get(&incoming, f))
            .cloned();
        let incoming_pointer = pointer_field
            .as_ref()
            .and_then(|f| get(&incoming, f))
            .cloned();
        if table == "pages"
            && incoming_language
                .as_ref()
                .is_some_and(|v| !v.is_null() && php::compare(v, &Value::Int(0)) > 0)
            && incoming_pointer
                .as_ref()
                .is_some_and(|v| !v.is_null() && php::compare(v, &Value::Int(0)) > 0)
        {
            let pointer = incoming_pointer.clone().unwrap_or(Value::Null);
            let page_record = self
                .ctx
                .db
                .get_record("pages", &pointer, Fields::All, true)?
                .unwrap_or_default();
            let language_id = php::int(incoming_language.as_ref().unwrap_or(&Value::Null));
            if !self.has_permission_to_insert(
                table,
                php::int(&pointer),
                &page_record,
                language_id,
            )? {
                self.log(
                    table,
                    php::int(&pointer),
                    action::INSERT,
                    log_error::USER_ERROR,
                    "Attempt to insert record on pages:{pid} where table \"{table}\" is not allowed",
                    log_data(&[("pid", pointer.clone()), ("table", Value::from(table))]),
                    php::int(&pointer),
                )?;
                return Ok(());
            }
        } else {
            let page_record = self
                .ctx
                .db
                .record("pages", the_real_pid)?
                .unwrap_or_default();
            if !self.has_permission_to_insert(table, the_real_pid, &page_record, 0)? {
                self.log(
                    table,
                    the_real_pid,
                    action::INSERT,
                    log_error::USER_ERROR,
                    "Attempt to insert record on pages:{pid} where table \"{table}\" is not allowed",
                    log_data(&[("pid", Value::Int(the_real_pid)), ("table", Value::from(table))]),
                    the_real_pid,
                )?;
                return Ok(());
            }
        }
        incoming = self.add_default_permitted_language_if_not_set(table, incoming, the_real_pid)?;
        let access_row = self.add_default_language_for_access_check(
            table,
            the_real_pid,
            &field_array,
            &incoming,
        )?;
        let access = self.check_record_edit_access(table, &access_row, true, false)?;
        if !access.is_allowed {
            self.log(
                table,
                0,
                action::INSERT,
                log_error::USER_ERROR,
                "checkRecordEditAccess() check failed [{reason}]",
                log_data(&[("reason", Value::from(access.error_message))]),
                -1,
            )?;
            return Ok(());
        }
        if !self.workspace_allows_live_editing_in_table(table) {
            return Err(Error::unsupported("creating records in workspaces"));
        }
        let tsc_pid_reference = match &old_pid_value {
            Some(value) if value.to_bool() => value.clone(),
            _ => get(&field_array, "pid").cloned().unwrap_or(Value::Int(0)),
        };
        let tsc_pid = self
            .ctx
            .db
            .real_page_id(table, &Value::from(id), &tsc_pid_reference)?
            .unwrap_or(0);
        field_array =
            self.apply_defaults_for_field_array(table, tsc_pid, &field_array, &incoming)?;
        if table == "pages" {
            field_array = self.apply_page_permission_defaults(field_array, tsc_pid)?;
        }
        incoming = php::array_replace_recursive(&field_array, &incoming);
        field_array = self.fill_in_field_array(
            table,
            &Value::from(id),
            field_array,
            &incoming,
            the_real_pid,
            "new",
            tsc_pid,
        )?;
        if let Some(crdate) = schema.created_at_field() {
            field_array.insert(crdate.as_str(), self.ctx.exec_time);
        }
        if schema.is_workspace_aware() {
            field_array.insert("t3ver_stage", 0);
        }
        if let Some(tstamp) = schema.updated_at_field()
            && !field_array.is_empty()
        {
            field_array.insert(tstamp.as_str(), self.ctx.exec_time);
        }
        if table == "pages" {
            self.s.pagetree_needs_refresh = true;
        }
        let id_value = Value::from(id);
        self.post_process_field_array_hooks("new", table, &id_value, &mut field_array)?;
        for hook in self.datamap_hooks() {
            self.run_hook(|context| {
                hook.post_process_field_array("new", table, &id_value, &mut field_array, context)
            })?;
        }
        let suggested = int_at(&incoming, "uid");
        self.insert_db(table, id, &field_array, suggested)?;
        let new_uid = self.subst_new(id).map_or(0, |v| php::int(&v));
        self.register_inline_parent(inline_parents, table, new_uid);
        self.after_database_operations_hooks("new", table, id, &field_array)?;
        self.extension_hooks_after_database_operations("new", table, &id_value, &field_array)
    }

    fn process_update_record(
        &mut self,
        table: &str,
        id: i64,
        incoming: Array,
        inline_parents: &mut IndexMap<String, Vec<i64>>,
    ) -> Result<(), Error> {
        let schema = self.schema(table).expect("schema exists");
        let Some(current_record) = self.ctx.db.record_raw(table, id)? else {
            return Ok(());
        };
        if get(&current_record, "pid").is_none_or(Value::is_null) {
            return Ok(());
        }
        let current_pid = int_at(&current_record, "pid");
        let page = if table == "pages" {
            PageContext::Row(current_record.clone())
        } else if current_pid > 0 {
            PageContext::Row(
                self.ctx
                    .db
                    .record("pages", current_pid)?
                    .unwrap_or_default(),
            )
        } else {
            PageContext::RootPage
        };
        let mut record_access = self.check_record_update_access_hooks(table, id, &incoming)?;
        for hook in self.datamap_hooks() {
            record_access = self.run_hook(|context| {
                hook.check_record_update_access(table, id, &incoming, record_access, context)
            })?;
        }
        if record_access == Some(false) {
            self.log(
                table,
                id,
                action::UPDATE,
                log_error::USER_ERROR,
                "Attempt to modify record {table}:{uid} denied by checkRecordUpdateAccess hook",
                log_data(&[("table", Value::from(table)), ("uid", Value::Int(id))]),
                current_pid,
            )?;
            return Ok(());
        }
        if record_access.is_none() && !self.has_permission_to_update(table, &page)? {
            self.log(
                table,
                id,
                action::UPDATE,
                log_error::USER_ERROR,
                "Attempt to modify record {table}:{uid} without permission or non-existing page",
                log_data(&[("table", Value::from(table)), ("uid", Value::Int(id))]),
                current_pid,
            )?;
            return Ok(());
        }
        let access = self.check_record_edit_access(table, &current_record, false, false)?;
        if !access.is_allowed {
            self.log(
                table,
                id,
                action::UPDATE,
                log_error::USER_ERROR,
                "Attempt to modify record {table}:{uid} failed with: {reason}",
                log_data(&[
                    ("table", Value::from(table)),
                    ("uid", Value::Int(id)),
                    ("reason", Value::from(access.error_message)),
                ]),
                -1,
            )?;
            return Ok(());
        }
        if self
            .workspace_cannot_edit_record(table, &current_record)?
            .is_some()
        {
            return Err(Error::unsupported("versioning records in workspaces"));
        }
        let tsc_pid = self
            .ctx
            .db
            .real_page_id(table, &Value::Int(id), &Value::Int(0))?
            .unwrap_or(0);
        let mut field_array = self.fill_in_field_array(
            table,
            &Value::Int(id),
            Array::new(),
            &incoming,
            current_pid,
            "update",
            tsc_pid,
        )?;
        if schema.is_workspace_aware() {
            field_array.insert("t3ver_stage", 0);
        }
        field_array = self.compare_field_array_with_current_and_unset(table, id, &field_array)?;
        if let Some(tstamp) = schema.updated_at_field()
            && !field_array.is_empty()
        {
            field_array.insert(tstamp.as_str(), self.ctx.exec_time);
        }
        let id_value = Value::Int(id);
        self.post_process_field_array_hooks("update", table, &id_value, &mut field_array)?;
        for hook in self.datamap_hooks() {
            self.run_hook(|context| {
                hook.post_process_field_array("update", table, &id_value, &mut field_array, context)
            })?;
        }
        if !field_array.is_empty() {
            if table == "pages" {
                const REFRESH: [&str; 15] = [
                    "pid",
                    "sorting",
                    "deleted",
                    "hidden",
                    "title",
                    "doktype",
                    "is_siteroot",
                    "fe_group",
                    "nav_hide",
                    "nav_title",
                    "module",
                    "starttime",
                    "endtime",
                    "content_from_pid",
                    "extendToSubpages",
                ];
                if field_array
                    .iter()
                    .any(|(k, _)| REFRESH.contains(&php::key_string(k).as_str()))
                {
                    self.s.pagetree_needs_refresh = true;
                }
            }
            self.update_db(table, id, &field_array, current_pid)?;
        }
        if self.is_inline_child_language_alignment_required(
            table,
            &field_array,
            &incoming,
            &current_record,
        )? {
            self.register_inline_parent(inline_parents, table, id);
        }
        self.extension_hooks_after_database_operations("update", table, &id_value, &field_array)
    }

    /// `resolveSortingAndPidForNewRecord()`.
    fn resolve_sorting_and_pid_for_new_record(
        &mut self,
        table: &str,
        pid: i64,
        mut field_array: Array,
    ) -> Result<Array, Error> {
        let schema = self.schema(table).expect("schema exists");
        if pid >= 0 {
            let pid = self.default_language_page_id(pid)?;
            field_array.insert("pid", pid);
            if let Some(sort_by) = schema.sort_by_field()
                && let SortNumber::OnPage(number) = self.get_sort_number(table, 0, pid)?
            {
                field_array.insert(sort_by.as_str(), number);
            }
        } else if let Some(sort_by) = schema.sort_by_field() {
            let SortNumber::After { pid, sort_number } = self.get_sort_number(table, 0, pid)?
            else {
                return Ok(field_array);
            };
            field_array.insert("pid", pid);
            field_array.insert(sort_by.as_str(), sort_number);
        } else {
            let Some(record) = self.ctx.db.record_raw(table, pid.abs())? else {
                return Ok(field_array);
            };
            let pid = self.default_language_page_id(int_at(&record, "pid"))?;
            field_array.insert("pid", pid);
        }
        Ok(field_array)
    }

    /// `PagePermissionAssembler::applyDefaults()`.
    fn apply_page_permission_defaults(
        &self,
        mut field_array: Array,
        pid: i64,
    ) -> Result<Array, Error> {
        let defaults = &self.ctx.env.default_permissions;
        let setting = |key: &str, fallback: &str| -> Value {
            get(defaults, key).cloned().unwrap_or(Value::from(fallback))
        };
        field_array.insert("perms_userid", self.ctx.user.user_id().unwrap_or(0));
        field_array.insert("perms_groupid", self.ctx.user.first_main_group);
        field_array.insert(
            "perms_user",
            assemble_permissions(&setting("user", "show,edit,delete,new,editcontent")),
        );
        field_array.insert(
            "perms_group",
            assemble_permissions(&setting("group", "show,edit,new,editcontent")),
        );
        field_array.insert(
            "perms_everybody",
            assemble_permissions(&setting("everybody", "")),
        );
        let ts_config = self.ctx.tcemain(pid)?;
        let Some(permissions) = array_at(&ts_config, "permissions.").cloned() else {
            return Ok(field_array);
        };
        let mut parent = Array::new();
        if permissions
            .values()
            .any(|value| value.as_str() == Some("copyFromParent"))
        {
            let mut row = self.ctx.db.get_record(
                "pages",
                get(&field_array, "pid").unwrap_or(&Value::Null),
                Fields::List(&[
                    "uid",
                    "pid",
                    "perms_userid",
                    "perms_groupid",
                    "perms_user",
                    "perms_group",
                    "perms_everybody",
                ]),
                true,
            )?;
            self.ctx
                .db
                .workspace_ol("pages", &mut row, self.workspace())?;
            parent = row.unwrap_or_default();
        }
        for (key, field, is_bits) in [
            ("userid", "perms_userid", false),
            ("groupid", "perms_groupid", false),
            ("user", "perms_user", true),
            ("group", "perms_group", true),
            ("everybody", "perms_everybody", true),
        ] {
            let value = string_at(&permissions, key);
            if value.is_empty() || (value == "copyFromParent" && !php::isset(get(&parent, field))) {
                continue;
            }
            let new_value = if value == "copyFromParent" {
                int_at(&parent, field)
            } else if is_bits {
                assemble_permissions(&Value::from(value))
            } else {
                php::int(&Value::from(value))
            };
            field_array.insert(field, new_value);
        }
        Ok(field_array)
    }

    /// `addDefaultPermittedLanguageIfNotSet()`.
    fn add_default_permitted_language_if_not_set(
        &mut self,
        table: &str,
        mut incoming: Array,
        page_id: i64,
    ) -> Result<Array, Error> {
        let Some(language) = self.schema(table).and_then(|schema| schema.language()) else {
            return Ok(incoming);
        };
        if php::isset(get(&incoming, &language.language_field)) {
            return Ok(incoming);
        }
        let Some(site) = self.ctx.site_by_page_id(page_id)? else {
            return Ok(incoming);
        };
        let disabled = php::int_explode(
            ",",
            &php::path(
                &self.ctx.page_ts_config(page_id)?,
                &["mod.", "SHARED.", "disableLanguages"],
            )
            .map(php::string)
            .unwrap_or_default(),
            true,
        );
        for site_language in &site.languages {
            if self
                .ctx
                .check_language_access(&Value::Int(site_language.language_id))
                && !disabled.contains(&site_language.language_id)
            {
                incoming.insert(language.language_field.as_str(), site_language.language_id);
                break;
            }
        }
        Ok(incoming)
    }

    /// `addDefaultLanguageForAccessCheck()`.
    fn add_default_language_for_access_check(
        &mut self,
        table: &str,
        page_id: i64,
        prepopulated: &Array,
        incoming: &Array,
    ) -> Result<Array, Error> {
        let Some(language) = self.schema(table).and_then(|schema| schema.language()) else {
            return Ok(incoming.clone());
        };
        if php::isset(get(incoming, &language.language_field)) {
            return Ok(incoming.clone());
        }
        let defaults =
            self.apply_defaults_for_field_array(table, page_id, prepopulated, incoming)?;
        let mut incoming = incoming.clone();
        incoming.insert(
            language.language_field.as_str(),
            get(&defaults, &language.language_field)
                .filter(|v| !v.is_null())
                .cloned()
                .unwrap_or(Value::Int(0)),
        );
        Ok(incoming)
    }

    /// `fillInFieldArray()`.
    #[allow(clippy::too_many_arguments)]
    pub fn fill_in_field_array(
        &mut self,
        table: &str,
        id: &Value,
        mut field_array: Array,
        incoming: &Array,
        real_pid: i64,
        status: &str,
        tsc_pid: i64,
    ) -> Result<Array, Error> {
        let schema = self.schema(table).expect("schema exists");
        let is_new = php::string(id).contains("NEW");
        let mut original_language_record: Option<Array> = None;
        let mut diff_storage: Option<Array> = None;
        let mut diff_storage_flag = false;
        let current_record;
        let mut check_value_record;
        if is_new {
            check_value_record = php::merge_recursive_with_overrule(&field_array, incoming);
            current_record = check_value_record.clone();
        } else {
            let record = self
                .ctx
                .db
                .record_raw(table, php::int(id))?
                // An id that is neither a number nor "NEW..."
                .ok_or_else(|| {
                    let message =
                        "array_replace(): Argument #1 ($array) must be of type array, null given";
                    Error::exception("TypeError", 0, message)
                })?;
            current_record = record.clone();
            check_value_record = record.clone();
            let test_record = php::array_replace_recursive(&record, incoming);
            if schema.supports_sub_schema()
                && let Some(type_information) = schema.type_information()
                && !type_information.is_pointer_to_foreign_field_in_foreign_schema()
            {
                let new_type = self.record_type_with_fallback(table, &test_record)?;
                if new_type != self.record_type_with_fallback(table, &record)? {
                    check_value_record.insert(type_information.field_name.as_str(), new_type);
                }
            }
        }
        let language = schema.language();
        if let Some(language) = &language
            && let Some(diff_field) = &language.diff_source_field
            && php::compare(
                &Value::Int(get(&current_record, &language.language_field).map_or(0, php::int)),
                &Value::Int(0),
            ) > 0
            && get(&current_record, &language.translation_origin_pointer_field).map_or(0, php::int)
                > 0
        {
            let pointer = get(&current_record, &language.translation_origin_pointer_field)
                .cloned()
                .unwrap_or(Value::Null);
            let mut original = self
                .ctx
                .db
                .get_record(table, &pointer, Fields::All, false)?;
            self.ctx
                .db
                .workspace_ol(table, &mut original, self.workspace())?;
            original_language_record = original;
            diff_storage =
                php::json_decode(&string_at(&current_record, diff_field)).and_then(|value| {
                    match value {
                        Value::Array(array) => Some(array),
                        _ => None,
                    }
                });
        }
        self.check_value_current_record = check_value_record;
        for (key, value) in incoming.iter() {
            let field = php::key_string(key);
            if !self.is_admin()
                && schema
                    .field(&field)
                    .is_some_and(|f| f.is_hidden_for_non_admins())
            {
                continue;
            }
            if schema
                .field(&field)
                .is_some_and(|f| f.supports_access_control())
                && !self
                    .ctx
                    .user
                    .check("non_exclude_fields", &format!("{table}:{field}"))
            {
                continue;
            }
            if let Some(language) = &language
                && language.language_field == field
                && !self.ctx.check_language_access(value)
            {
                continue;
            }
            match field.as_str() {
                "uid" | "pid" => {}
                "perms_userid" | "perms_groupid" | "perms_user" | "perms_group"
                | "perms_everybody" => {
                    if table == "pages"
                        && (self.is_admin()
                            || status == "new"
                            || int_at(&current_record, "perms_userid")
                                == self.ctx.user.user_id().unwrap_or(0))
                    {
                        let number = php::int(value);
                        match field.as_str() {
                            "perms_userid" | "perms_groupid" => {
                                field_array.insert(field.as_str(), number)
                            }
                            _ => {
                                if (0..32).contains(&number) {
                                    field_array.insert(field.as_str(), number);
                                }
                            }
                        }
                    }
                }
                "t3ver_oid" | "t3ver_wsid" | "t3ver_state" | "t3ver_stage" => {}
                "l10n_state" => field_array.insert("l10n_state", value.clone()),
                _ => {
                    if schema.has_field(&field) {
                        let result = self.check_value(
                            table, &field, value, id, status, real_pid, tsc_pid, incoming,
                        )?;
                        if let Some(result) = result {
                            field_array.insert(field.as_str(), result);
                        }
                        if let Some(language) = &language
                            && let Some(diff_field) = &language.diff_source_field
                            && language.language_field != field
                            && *diff_field != field
                            && language.translation_origin_pointer_field != field
                            && language.translation_source_field.as_deref() != Some(field.as_str())
                        {
                            let storage = diff_storage.get_or_insert_with(Array::new);
                            let original_value = original_language_record
                                .as_ref()
                                .and_then(|record| get(record, &field))
                                .map(php::string)
                                .unwrap_or_default();
                            storage.insert(field.as_str(), original_value);
                            diff_storage_flag = true;
                        }
                    } else if schema.ancestor_reference_field().as_deref() == Some(field.as_str()) {
                        let mut value = value.clone();
                        if php::string(&value).contains("NEW") {
                            value = self
                                .subst_new(&php::string(&value))
                                .unwrap_or(Value::Int(0));
                        }
                        field_array.insert(field.as_str(), value);
                    }
                }
            }
        }
        if table == "pages"
            && let Some(original) = &original_language_record
        {
            for field in [
                "sorting",
                "perms_userid",
                "perms_groupid",
                "perms_user",
                "perms_group",
                "perms_everybody",
            ] {
                field_array.insert(field, get(original, field).cloned().unwrap_or(Value::Null));
            }
        }
        if diff_storage_flag
            && let Some(language) = &language
            && let Some(diff_field) = &language.diff_source_field
            && (get(&field_array, diff_field).is_none()
                || (is_new && original_language_record.is_some()))
        {
            let storage = typo3_php::sort::ksort(&diff_storage.unwrap_or_default());
            field_array.insert(
                diff_field.as_str(),
                php::json_encode(&Value::Array(storage)).unwrap_or_default(),
            );
        }
        Ok(field_array)
    }

    /// `compareFieldArrayWithCurrentAndUnset()`.
    pub fn compare_field_array_with_current_and_unset(
        &mut self,
        table: &str,
        id: i64,
        field_array: &Array,
    ) -> Result<Array, Error> {
        let Some(current) = self
            .ctx
            .db
            .get_record(table, &Value::Int(id), Fields::All, false)?
        else {
            return Ok(Array::new());
        };
        let current = self.convert_database_row_values_to_php(table, current);
        let table_info = self.ctx.db.connection.table_info(table)?;
        let schema = self.schema(table).expect("schema exists");
        let mut placeholder_diff_source_field = None;
        if let Some(language) = schema.language()
            && let Some(diff) = language.diff_source_field
            && get(&current, &language.language_field).map_or(0, php::int) <= 0
        {
            placeholder_diff_source_field = Some(diff);
        }
        let fields =
            self.fields_for_record(table, &php::array_replace_recursive(&current, field_array))?;
        let key = format!("{table}:{id}");
        let mut result = field_array.clone();
        for (column, value) in field_array.iter() {
            let column = php::key_string(column);
            let field = fields.iter().find(|field| field.name == column);
            let is_mm = field.is_some_and(|f| {
                f.relationship_type() == crate::schema::RelationshipType::ManyToMany
            });
            let is_null_field = field.is_some_and(|f| f.is_nullable());
            let column_type = match table_info.column_type(&column) {
                Some(t) if t.is_integer() => "int",
                Some(typo3_database::ColumnType::Json) => "json",
                _ => "",
            };
            let mm_history = self
                .mm_history_records
                .get(&key)
                .cloned()
                .unwrap_or_default();
            let mm_old = php::path(&mm_history, &["oldRecord", &column])
                .filter(|v| !v.is_null())
                .cloned();
            let mm_new = php::path(&mm_history, &["newRecord", &column])
                .filter(|v| !v.is_null())
                .cloned();
            let unchanged_mm = is_mm
                && mm_old.is_some()
                && mm_new.is_some()
                && php::string(mm_old.as_ref().unwrap_or(&Value::Null))
                    == php::string(mm_new.as_ref().unwrap_or(&Value::Null));
            let stored = get(&current, &column).cloned().unwrap_or(Value::Null);
            if (!is_mm || unchanged_mm)
                && is_submitted_value_equal_to_stored_value(
                    value,
                    &stored,
                    column_type,
                    is_null_field,
                )
            {
                result.remove(&Key::from(column.as_str()));
            } else if placeholder_diff_source_field.as_deref() != Some(column.as_str()) {
                match &mm_old {
                    None => self.set_history_value(&key, "oldRecord", &column, stored.clone()),
                    Some(old) => {
                        if !php::loose_equals(old, mm_new.as_ref().unwrap_or(&Value::Null)) {
                            self.set_history_value(&key, "oldRecord", &column, old.clone());
                        }
                    }
                }
                match &mm_new {
                    None => self.set_history_value(&key, "newRecord", &column, value.clone()),
                    Some(new) => {
                        if !php::loose_equals(new, mm_old.as_ref().unwrap_or(&Value::Null)) {
                            self.set_history_value(&key, "newRecord", &column, new.clone());
                        }
                    }
                }
            }
        }
        Ok(result)
    }

    /// `BackendUtility::convertDatabaseRowValuesToPhp()`: JSON fields are decoded.
    pub fn convert_database_row_values_to_php(&self, table: &str, mut row: Array) -> Array {
        let Some(schema) = self.schema(table) else {
            return row;
        };
        for field in schema.fields() {
            if field.field_type() == "json"
                && let Some(value) = get(&row, &field.name).cloned()
            {
                let decoded = match &value {
                    Value::Null => Value::Null,
                    other => {
                        let text = php::string(other);
                        if text.is_empty() {
                            Value::Null
                        } else {
                            php::json_decode(&text).unwrap_or(Value::Null)
                        }
                    }
                };
                row.insert(field.name.as_str(), decoded);
            }
        }
        row
    }

    /// `processRemapStack()`.
    pub fn process_remap_stack(&mut self) -> Result<(), Error> {
        let stack = std::mem::take(&mut self.remap_stack);
        let mut remap_flex_forms: IndexMap<String, Vec<(String, Value)>> = IndexMap::new();
        for mut remap in stack {
            let mut is_new = false;
            let raw_id = remap.id.clone();
            let mut id = remap.id.clone();
            if php::string(&id).contains("NEW") {
                is_new = true;
                id = self.subst_new(&php::string(&id)).unwrap_or(Value::from(""));
                if let Some(version) = self.auto_version_id(&remap.table, &id) {
                    id = Value::Int(version);
                }
                remap.id = id.clone();
            }
            let mut value_array = remap.value_array.clone();
            for value in value_array.iter_mut() {
                if !value.contains("NEW") {
                    continue;
                }
                let (affected_table, reference, prepend_table) = if !value.contains('_') {
                    (
                        string_at(&remap.config, "foreign_table"),
                        value.clone(),
                        false,
                    )
                } else {
                    let mut parts: Vec<&str> = value.split('_').collect();
                    let last = parts.pop().unwrap_or_default().to_string();
                    (parts.join("_"), last, true)
                };
                let mut substituted = self
                    .subst_new(&reference)
                    .unwrap_or_else(|| Value::from(""));
                if let Some(version) = self.auto_version_id(&affected_table, &substituted) {
                    substituted = Value::Int(version);
                }
                if prepend_table {
                    substituted =
                        Value::from(format!("{affected_table}_{}", php::string(&substituted)));
                }
                let mut related = array_at(&self.s.new_related_ids, &affected_table)
                    .cloned()
                    .unwrap_or_default();
                related.push(substituted.clone());
                self.s
                    .new_related_ids
                    .insert(affected_table.as_str(), related);
                *value = php::string(&substituted);
            }
            remap.value_array = value_array.clone();
            let new_value: Option<Value> = match &remap.func {
                RemapFunc::Category => Some(Value::Array(
                    self.process_category_db_data(
                        &value_array,
                        &remap.config,
                        &id,
                        &remap.status,
                        &remap.table,
                        &remap.field,
                    )?
                    .into_iter()
                    .map(Value::from)
                    .collect(),
                )),
                RemapFunc::GroupSelect(field_type) => Some(Value::Array(
                    self.process_group_select_db_data(
                        &value_array,
                        &remap.config,
                        &id,
                        &remap.status,
                        field_type,
                        &remap.table,
                        &remap.field,
                    )?
                    .into_iter()
                    .map(Value::from)
                    .collect(),
                )),
                RemapFunc::Inline => Some(self.process_inline_db_data(
                    &value_array,
                    &remap.config,
                    &id,
                    &remap.status,
                    &remap.table,
                    &remap.field,
                )?),
                RemapFunc::File => Some(self.process_file_db_data(
                    &value_array,
                    &remap.config,
                    &id,
                    &remap.table,
                )?),
                RemapFunc::None => Some(Value::from(value_array.join(","))),
            };
            let mut new_value = new_value.unwrap_or(Value::Null);
            if let Value::Array(values) = &new_value {
                let values: Vec<String> = values.values().map(php::string).collect();
                let max = self.check_max(&remap.config, values);
                new_value =
                    Self::cast_reference_value(Value::from(max.join(",")), &remap.config, is_new);
            }
            self.update_delayed_hooks(&remap.table, &raw_id, &remap.field, &new_value);
            if !remap.field.is_empty() {
                let mut field_array = Array::new();
                field_array.insert(remap.field.as_str(), new_value.clone());
                if let Some(tstamp) = self
                    .schema(&remap.table)
                    .and_then(|schema| schema.updated_at_field())
                {
                    field_array.insert(tstamp.as_str(), self.ctx.exec_time);
                }
                if let Some(current) =
                    self.ctx
                        .db
                        .get_record(&remap.table, &id, Fields::All, false)?
                {
                    self.update_db(
                        &remap.table,
                        php::int(&id),
                        &field_array,
                        int_at(&current, "pid"),
                    )?;
                }
            } else if let (Some(flex_id), Some(path)) = (
                get(&remap.additional_data, "flexFormId").filter(|v| v.to_bool()),
                get(&remap.additional_data, "flexFormPath").filter(|v| v.to_bool()),
            ) {
                remap_flex_forms
                    .entry(php::string(flex_id))
                    .or_default()
                    .push((php::string(path), new_value));
            }
        }
        for (flex_id, modifications) in remap_flex_forms {
            self.update_flex_form_data(&flex_id, &modifications)?;
        }
        self.run_delayed_hooks()
    }

    /// `updateFlexFormData()`.
    fn update_flex_form_data(
        &mut self,
        flex_id: &str,
        modifications: &[(String, Value)],
    ) -> Result<(), Error> {
        let parts: Vec<&str> = flex_id.splitn(3, ':').collect();
        let (table, uid, field) = (
            parts[0],
            parts.get(1).copied().unwrap_or_default(),
            parts.get(2).copied().unwrap_or_default(),
        );
        let mut uid_value = Value::from(uid);
        if !php::can_be_interpreted_as_integer(&uid_value)
            && let Some(new) = self.subst_new(uid).filter(|v| v.to_bool())
        {
            uid_value = new;
        }
        let mut record = self
            .ctx
            .db
            .get_record(table, &uid_value, Fields::All, false)?;
        if table.is_empty() || !uid_value.to_bool() || field.is_empty() || record.is_none() {
            return Ok(());
        }
        self.ctx
            .db
            .workspace_ol(table, &mut record, self.workspace())?;
        let record = record.unwrap_or_default();
        let mut structure =
            crate::flexform::xml2array(&string_at(&record, field)).unwrap_or_default();
        let mut data = array_at(&structure, "data").cloned().unwrap_or_default();
        for (path, value) in modifications {
            data = set_value_by_path(&data, path, value.clone());
        }
        structure.insert("data", data);
        let mut values = Array::new();
        values.insert(field, crate::flexform::flex_array_to_xml(&structure));
        self.update_db_as(table, &uid_value, &values, int_at(&record, "pid"))
    }

    /// `controlActiveElements()`.
    fn control_active_elements(&mut self) {
        if let Some(Value::Array(active)) = get(&self.s.control, "active").cloned()
            && !active.is_empty()
        {
            let mut datamap = self.s.datamap.clone();
            set_null_values(&active, &mut datamap);
            self.s.datamap = datamap;
        }
    }

    /// `registerElementsToBeDeleted()`.
    fn register_elements_to_be_deleted(&mut self) {
        let elements = self.command_map_elements("delete");
        let mut runtime = self.ctx.runtime.borrow_mut();
        for element in elements {
            if !runtime.elements_to_be_deleted.contains(&element) {
                runtime.elements_to_be_deleted.push(element);
            }
        }
    }

    /// `unsetElementsToBeDeleted()`.
    fn unset_elements_to_be_deleted(&self, elements: &Array) -> Array {
        let to_delete = self.command_map_elements("delete");
        let mut result = Array::new();
        for (table, records) in elements.iter() {
            let table_name = php::key_string(table);
            let value = match records {
                Value::Array(records) => {
                    let mut kept = Array::new();
                    for (id, record) in records.iter() {
                        if !to_delete.contains(&(table_name.clone(), php::key_string(id))) {
                            kept.insert(id.clone(), record.clone());
                        }
                    }
                    Value::Array(kept)
                }
                other => other.clone(),
            };
            if value.to_bool() {
                result.insert(table.clone(), value);
            }
        }
        result
    }

    /// `registerInlineParent()`.
    fn register_inline_parent(
        &self,
        parents: &mut IndexMap<String, Vec<i64>>,
        table: &str,
        id: i64,
    ) {
        if id > 0
            && self
                .schema(table)
                .is_some_and(|schema| schema.is_language_aware())
        {
            let ids = parents.entry(table.to_string()).or_default();
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }

    /// `isInlineChildLanguageAlignmentRequired()`.
    fn is_inline_child_language_alignment_required(
        &self,
        table: &str,
        field_array: &Array,
        incoming: &Array,
        current: &Array,
    ) -> Result<bool, Error> {
        let Some(schema) = self.schema(table) else {
            return Ok(false);
        };
        let Some(language) = schema.language() else {
            return Ok(false);
        };
        if php::isset(get(field_array, &language.language_field)) {
            return Ok(true);
        }
        let updated = php::array_replace_recursive(current, field_array);
        for field in schema.fields() {
            let value = get(incoming, &field.name).cloned().unwrap_or(Value::Null);
            if field.field_type() == "flex" && matches!(value, Value::Array(_)) {
                for (sheet_field, sheet_value) in crate::flexform::sheet_field_values(
                    self.ctx,
                    table,
                    &field.name,
                    &field.config,
                    &updated,
                    &value,
                )? {
                    if has_new_inline_children(&sheet_field, &sheet_value) {
                        return Ok(true);
                    }
                }
            } else if has_new_inline_children(field, &value) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// `alignLanguageOfInlineChildren()`.
    fn align_language_of_inline_children(
        &mut self,
        inline_parents: IndexMap<String, Vec<i64>>,
    ) -> Result<(), Error> {
        let mut aligned: Vec<(String, i64, i64)> = Vec::new();
        let mut parents = inline_parents;
        while !parents.is_empty() {
            let current = std::mem::take(&mut parents);
            for (table, ids) in current {
                let schema = self.schema(&table).expect("schema exists");
                let language_field = schema.language_field().unwrap_or_default();
                let has_flex = schema.fields().any(|field| field.field_type() == "flex");
                let mut parent_fields = vec!["uid".to_string(), language_field.clone()];
                if let Some(type_information) = schema.type_information() {
                    parent_fields.push(type_information.field_name);
                }
                for id in ids {
                    let parent = if has_flex {
                        self.ctx.db.record(&table, id)?
                    } else {
                        let fields: Vec<&str> = parent_fields.iter().map(String::as_str).collect();
                        self.ctx.db.record_fields(&table, id, &fields)?
                    };
                    let Some(parent) = parent else {
                        continue;
                    };
                    let language = int_at(&parent, &language_field);
                    for field in self.fields_for_record(&table, &parent)? {
                        if field.field_type() == "flex" {
                            let flex_value = string_at(&parent, &field.name);
                            if flex_value.is_empty() {
                                continue;
                            }
                            for (sheet_field, sheet_value) in crate::flexform::sheet_field_values(
                                self.ctx,
                                &table,
                                &field.name,
                                &field.config,
                                &parent,
                                &Value::from(flex_value),
                            )? {
                                self.align_language_of_children_of_field(
                                    &table,
                                    &sheet_field,
                                    id,
                                    language,
                                    &php::string(&sheet_value),
                                    &mut aligned,
                                    &mut parents,
                                )?;
                            }
                            continue;
                        }
                        if !field.is_type(&["inline", "file"]) {
                            continue;
                        }
                        let mut item_list = String::new();
                        if php::empty(get(&field.config, "foreign_field")) {
                            item_list = self
                                .ctx
                                .db
                                .record_fields(&table, id, &[field.name.as_str()])?
                                .map(|row| string_at(&row, &field.name))
                                .unwrap_or_default();
                        }
                        self.align_language_of_children_of_field(
                            &table,
                            &field,
                            id,
                            language,
                            &item_list,
                            &mut aligned,
                            &mut parents,
                        )?;
                    }
                }
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn align_language_of_children_of_field(
        &mut self,
        table: &str,
        field: &crate::schema::Field,
        id: i64,
        language: i64,
        item_list: &str,
        aligned: &mut Vec<(String, i64, i64)>,
        parents: &mut IndexMap<String, Vec<i64>>,
    ) -> Result<(), Error> {
        if !field.is_type(&["inline", "file"]) {
            return Ok(());
        }
        let config = &field.config;
        let foreign_table = string_at(config, "foreign_table");
        if field.relationship_type() == crate::schema::RelationshipType::ManyToMany {
            return Ok(());
        }
        let Some(foreign_schema) = self.schema(&foreign_table) else {
            return Ok(());
        };
        let Some(foreign_language) = foreign_schema.language() else {
            return Ok(());
        };
        let mut translation_fields =
            vec![foreign_language.translation_origin_pointer_field.clone()];
        if let Some(source) = &foreign_language.translation_source_field {
            translation_fields.push(source.clone());
        }
        let foreign_field = string_at(config, "foreign_field");
        let parent_pointer_field = if !foreign_field.is_empty() {
            foreign_schema.field(&foreign_field).cloned()
        } else {
            None
        };
        let mut child_fields = vec![foreign_language.language_field.clone()];
        child_fields.extend(translation_fields.iter().cloned());
        if parent_pointer_field.as_ref().is_some_and(|f| {
            !php::empty(php::path(
                &f.config,
                &["behaviour", "allowLanguageSynchronization"],
            ))
        }) {
            child_fields.push("l10n_state".into());
        }
        let mut handler = self.relation_handler();
        handler.initialize_for_field(table, config, &Value::Int(id), &Value::from(item_list))?;
        for item in handler.item_array.clone() {
            if self.workspace() != 0 {
                return Err(Error::unsupported("aligning inline children in workspaces"));
            }
            let mut fields = vec!["uid", "pid"];
            fields.extend(child_fields.iter().map(String::as_str));
            let Some(child) = self
                .ctx
                .db
                .record_fields(&foreign_table, item.id_int(), &fields)?
            else {
                continue;
            };
            let child_uid = int_at(&child, "uid");
            if aligned.contains(&(foreign_table.clone(), child_uid, language))
                || int_at(&child, &foreign_language.language_field) == language
                || self.is_parent_pointer_of_translation_synchronized(
                    &foreign_table,
                    parent_pointer_field.as_deref(),
                    &child,
                    &translation_fields[0],
                )
            {
                continue;
            }
            let mut new_data = Array::new();
            new_data.insert(foreign_language.language_field.as_str(), language);
            if language <= 0 {
                for translation_field in &translation_fields {
                    if int_at(&child, translation_field) != 0 {
                        new_data.insert(translation_field.as_str(), 0);
                    }
                }
            }
            self.update_fixed_fields(&foreign_table, &child, &new_data)?;
            aligned.push((foreign_table.clone(), child_uid, language));
            let ids = parents.entry(foreign_table.clone()).or_default();
            if !ids.contains(&child_uid) {
                ids.push(child_uid);
            }
        }
        Ok(())
    }

    /// `isParentPointerOfTranslationSynchronized()`.
    fn is_parent_pointer_of_translation_synchronized(
        &self,
        table: &str,
        parent_pointer_field: Option<&crate::schema::Field>,
        child: &Array,
        trans_orig_pointer_field: &str,
    ) -> bool {
        let Some(field) = parent_pointer_field else {
            return false;
        };
        if int_at(child, trans_orig_pointer_field) == 0 {
            return false;
        }
        if field.translation_behaviour() == TranslationBehaviour::Excluded {
            return true;
        }
        if php::empty(php::path(
            &field.config,
            &["behaviour", "allowLanguageSynchronization"],
        )) {
            return false;
        }
        let state_json = get(child, "l10n_state")
            .filter(|v| !v.is_null())
            .map(php::string);
        match crate::localization::State::from_json(self.ctx, table, state_json.as_deref()) {
            Some(state) => !state.is_custom_state(&field.name),
            None => false,
        }
    }

    /// `updateFixedFields()`.
    pub fn update_fixed_fields(
        &mut self,
        table: &str,
        row: &Array,
        new_data: &Array,
    ) -> Result<(), Error> {
        let key = format!(
            "{table}:{}",
            php::string(get(row, "uid").unwrap_or(&Value::Null))
        );
        let datamap_history = self.history_records.get(&key).cloned();
        let old: Array = row
            .iter()
            .filter(|(field, _)| new_data.get(field).is_some())
            .map(|(field, value)| (field.clone(), value.clone()))
            .collect();
        let mut entry = Array::new();
        entry.insert("oldRecord", old);
        entry.insert("newRecord", new_data.clone());
        self.history_records.insert(key.clone(), entry);
        self.update_db(table, int_at(row, "uid"), new_data, int_at(row, "pid"))?;
        match datamap_history {
            None => {
                self.history_records.shift_remove(&key);
            }
            Some(history) => {
                self.history_records.insert(key, history);
            }
        }
        Ok(())
    }
}

/// `hasNewInlineChildren()`.
fn has_new_inline_children(field: &crate::schema::Field, value: &Value) -> bool {
    field.is_type(&["inline", "file"])
        && matches!(value, Value::String(_))
        && php::string(value).contains("NEW")
}

/// `PagePermissionAssembler::assemblePermissions()`.
fn assemble_permissions(list: &Value) -> i64 {
    if php::can_be_interpreted_as_integer(list) {
        return php::int(list);
    }
    let mut value = 0;
    for key in php::trim_explode(",", &php::string(list), true) {
        value |= match key.as_str() {
            "show" => 1,
            "edit" => 2,
            "delete" => 4,
            "new" => 8,
            "editcontent" => 16,
            _ => 0,
        };
    }
    value
}

/// `isSubmittedValueEqualToStoredValue()`.
fn is_submitted_value_equal_to_stored_value(
    submitted: &Value,
    stored: &Value,
    stored_type: &str,
    allow_null: bool,
) -> bool {
    if !allow_null {
        return match stored_type {
            "json" => php::identical(submitted, stored),
            "int" => php::int(stored) == php::int(submitted),
            _ => php::bytes(submitted) == php::bytes(stored),
        };
    }
    if !stored.is_null() {
        return !submitted.is_null()
            && is_submitted_value_equal_to_stored_value(submitted, stored, stored_type, false);
    }
    submitted.is_null()
}

/// `setNullValues()`.
fn set_null_values(active: &Array, haystack: &mut Array) {
    for (key, value) in active.iter() {
        match value {
            Value::Array(nested) => {
                let mut inner = match haystack.get(key) {
                    Some(Value::Array(inner)) => inner.clone(),
                    _ => Array::new(),
                };
                set_null_values(nested, &mut inner);
                haystack.insert(key.clone(), Value::Array(inner));
            }
            other => {
                if php::loose_equals(other, &Value::Int(0)) {
                    haystack.insert(key.clone(), Value::Null);
                }
            }
        }
    }
}

/// `ArrayUtility::setValueByPath()` with "/" as delimiter.
fn set_value_by_path(array: &Array, path: &str, value: Value) -> Array {
    let parts: Vec<&str> = path.split('/').collect();
    fn set(array: &Array, parts: &[&str], value: Value) -> Array {
        let mut result = array.clone();
        let Some((first, rest)) = parts.split_first() else {
            return result;
        };
        if rest.is_empty() {
            result.insert(*first, value);
        } else {
            let inner = match get(array, first) {
                Some(Value::Array(inner)) => inner.clone(),
                _ => Array::new(),
            };
            result.insert(*first, Value::Array(set(&inner, rest, value)));
        }
        result
    }
    set(array, &parts, value)
}
