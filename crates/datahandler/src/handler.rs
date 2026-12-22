//! The DataHandler: the public API, the state of an instance and the machinery shared by data
//! map and command map processing (database writes, logging, history, sorting, defaults,
//! record types, the remap stack).

use std::rc::Rc;

use indexmap::IndexMap;
use typo3_authentication::BackendUser;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::context::{Ctx, Environment};
use crate::log::{self, action, error as log_error, history_action, log_type};
use crate::php::{self, array_at, get, int_at, string_at};
use crate::records::{Fields, version_state};
use crate::relation::RelationHandler;
use crate::schema::{Field, Schema};

/// `Error` class names of exceptions thrown by the DataHandler.
pub(crate) const UNEXPECTED_VALUE: &str = "UnexpectedValueException";
pub(crate) const RUNTIME: &str = "RuntimeException";

/// The state of a DataHandler instance that lives across `start()`, `process_datamap()` and
/// `process_cmdmap()`.
#[derive(Debug, Clone)]
pub struct State {
    pub enable_logging: bool,
    pub reverse_order: bool,
    pub is_importing: bool,
    pub dont_process_transformations: bool,
    pub bypass_access_check_for_records: bool,
    pub use_trans_orig_pointer_field: bool,
    pub default_values: Array,
    pub suggested_insert_uids: Array,
    pub control: Array,
    pub datamap: Array,
    pub cmdmap: Array,
    pub correlation_scope: String,
    pub subst_new_with_ids: Array,
    pub subst_new_with_ids_table: Array,
    pub new_related_ids: Array,
    pub copy_mapping_array: Array,
    pub copy_mapping_array_merged: Array,
    pub auto_version_id_map: Array,
    /// `$registerDBList`: table → uid → field → list of the related records.
    pub register_db_list: Array,
    pub error_log: Vec<String>,
    pub pagetree_needs_refresh: bool,
    pub registered: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            enable_logging: true,
            reverse_order: false,
            is_importing: false,
            dont_process_transformations: false,
            bypass_access_check_for_records: false,
            use_trans_orig_pointer_field: true,
            default_values: Array::new(),
            suggested_insert_uids: Array::new(),
            control: Array::new(),
            datamap: Array::new(),
            cmdmap: Array::new(),
            correlation_scope: String::new(),
            subst_new_with_ids: Array::new(),
            subst_new_with_ids_table: Array::new(),
            new_related_ids: Array::new(),
            copy_mapping_array: Array::new(),
            copy_mapping_array_merged: Array::new(),
            auto_version_id_map: Array::new(),
            register_db_list: Array::new(),
            error_log: Vec::new(),
            pagetree_needs_refresh: false,
            registered: false,
        }
    }
}

/// `DataHandler`: create, update, copy, move, delete and localize records like the backend
/// does, with the permissions of a backend user.
///
/// ```ignore
/// let mut data_handler = DataHandler::new(&environment, &user);
/// data_handler.start(data_map, command_map)?;
/// data_handler.process_datamap()?;
/// data_handler.process_cmdmap()?;
/// let uid = data_handler.substituted_id("NEW1");
/// ```
pub struct DataHandler<'a> {
    env: &'a Environment<'a>,
    user: &'a BackendUser,
    log_ip: String,
    pub state: State,
}

impl<'a> DataHandler<'a> {
    /// A DataHandler acting for the user in the environment.
    pub fn new(env: &'a Environment<'a>, user: &'a BackendUser) -> Self {
        Self {
            env,
            user,
            log_ip: String::new(),
            state: State::default(),
        }
    }

    /// The IP `sys_log` entries record: the remote address of `$GLOBALS['TYPO3_REQUEST']`,
    /// empty outside of a request.
    pub fn set_log_ip(&mut self, ip: &str) {
        self.log_ip = ip.to_string();
    }

    fn ctx(&self) -> Ctx<'a> {
        let mut ctx = Ctx::new(self.env, self.user);
        ctx.log_ip = self.log_ip.clone();
        ctx
    }

    /// `setControl()`: the "active" flags of nullable fields as submitted by FormEngine.
    pub fn set_control(&mut self, control: Array) {
        self.state.control = control;
    }

    /// `start()`: checks the shape of the data map and command map and applies the
    /// `TCAdefaults.` of the user TSconfig.
    pub fn start(&mut self, data_map: Array, command_map: Array) -> Result<(), Error> {
        self.state.correlation_scope = random_scope();
        let user_defaults = self
            .user
            .cached_ts_config()
            .and_then(|ts| get(ts, "TCAdefaults."))
            .cloned();
        let ctx = Ctx::new(self.env, self.user);
        set_defaults_from_user_ts(&ctx, &mut self.state.default_values, user_defaults.as_ref());
        for (table, records) in data_map.iter() {
            if matches!(table, Key::Int(_)) || !matches!(records, Value::Array(_)) {
                return Err(Error::exception(
                    UNEXPECTED_VALUE,
                    1709035799,
                    "Data array must be shaped [\"tableName\" => [uid/\"NEW..\" => [\"fieldName\" => value]]]",
                ));
            }
        }
        for (_, records) in command_map.iter() {
            let Value::Array(records) = records else {
                return Err(Error::exception(
                    UNEXPECTED_VALUE,
                    1708586415,
                    "Command array must be shaped [\"table\" => [uid => [\"command\" => value]]]",
                ));
            };
            for (id, commands) in records.iter() {
                if !php::can_be_interpreted_as_integer(&id.to_value())
                    || !matches!(commands, Value::Array(_))
                {
                    return Err(Error::exception(
                        UNEXPECTED_VALUE,
                        1708586979,
                        "Single record commands must be shaped [uid => [\"command\" => value]]",
                    ));
                }
            }
        }
        self.state.datamap = data_map;
        self.state.cmdmap = command_map;
        Ok(())
    }

    /// `process_datamap()`: creates and updates the records of the data map.
    pub fn process_datamap(&mut self) -> Result<(), Error> {
        let ctx = self.ctx();
        let mut instance = Instance::new(&ctx, std::mem::take(&mut self.state), true);
        let result = instance.process_datamap();
        self.state = instance.into_state();
        result
    }

    /// `process_cmdmap()`: runs the commands of the command map.
    pub fn process_cmdmap(&mut self) -> Result<(), Error> {
        let ctx = self.ctx();
        let mut instance = Instance::new(&ctx, std::mem::take(&mut self.state), true);
        let result = instance.process_cmdmap();
        self.state = instance.into_state();
        result
    }

    /// `deleteAction()` called directly: deletes a record with its subpages, translations and
    /// children; the reference index and caches are not updated at the end.
    pub fn delete_action(
        &mut self,
        table: &str,
        uid: i64,
        no_record_check: bool,
        force_hard_delete: bool,
    ) -> Result<(), Error> {
        let ctx = self.ctx();
        let mut instance = Instance::new(&ctx, std::mem::take(&mut self.state), true);
        let result = instance.delete_action(table, uid, no_record_check, force_hard_delete);
        self.state = instance.into_state();
        result
    }

    /// `setMirror()`: copies the data of a record of the data map to the listed records
    /// (`$mirror[table][uid] = 'uid,uid'`).
    pub fn set_mirror(&mut self, mirror: &Array) {
        for (table, uids) in mirror.iter() {
            let table = php::key_string(table);
            let Value::Array(uids) = uids else {
                continue;
            };
            let Some(mut records) = php::array_at(&self.state.datamap, &table).cloned() else {
                continue;
            };
            for (id, list) in uids.iter() {
                let Some(data) = records.get(id).cloned() else {
                    continue;
                };
                for copy_to in php::trim_explode(",", &php::string(list), true) {
                    records.insert(Key::from(copy_to.as_str()), data.clone());
                }
            }
            self.state.datamap.insert(table.as_str(), records);
        }
    }

    /// `getCorrelationId()`: the scope of the history entries of this run, to be handed to
    /// [`DataHandler::set_correlation_scope()`] of follow-up instances.
    pub fn correlation_scope(&self) -> &str {
        &self.state.correlation_scope
    }

    /// The correlation id `start()` receives from an outer instance.
    pub fn set_correlation_scope(&mut self, scope: &str) {
        self.state.correlation_scope = scope.to_string();
    }

    /// `$substNEWwithIDs[$newId]`: the uid a `NEW...` id got.
    pub fn substituted_id(&self, new_id: &str) -> Option<i64> {
        get(&self.state.subst_new_with_ids, new_id).map(php::int)
    }

    /// `$errorLog`: the messages of the errors logged during processing.
    pub fn error_log(&self) -> &[String] {
        &self.state.error_log
    }
}

fn random_scope() -> String {
    let mut bytes = [0u8; 24];
    if getrandom::fill(&mut bytes).is_err() {
        return "scope".to_string();
    }
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16) | (u32::from(chunk[1]) << 8) | u32::from(chunk[2]);
        for shift in [18, 12, 6, 0] {
            out.push(ALPHABET[((n >> shift) & 63) as usize] as char);
        }
    }
    out
}

/// `setDefaultsFromUserTS()`.
pub(crate) fn set_defaults_from_user_ts(
    ctx: &Ctx<'_>,
    default_values: &mut Array,
    user_ts: Option<&Value>,
) {
    let Some(Value::Array(user_ts)) = user_ts else {
        return;
    };
    for (key, value) in user_ts.iter() {
        let key = php::key_string(key);
        let table: String = {
            let chars: Vec<char> = key.chars().collect();
            chars[..chars.len().saturating_sub(1)].iter().collect()
        };
        let Value::Array(value) = value else {
            continue;
        };
        if table.is_empty() || table == "0" || !ctx.db.schema.has(&table) {
            continue;
        }
        let mut value = value.clone();
        if ctx
            .db
            .schema(&table)
            .is_some_and(|schema| schema.supports_sub_schema())
        {
            value = process_type_specific_tca_defaults(&value);
        }
        let merged = match get(default_values, &table) {
            Some(Value::Array(existing)) => php::array_merge(existing, &value),
            _ => value,
        };
        default_values.insert(table.as_str(), merged);
    }
}

/// `processTypeSpecificTcaDefaults()`.
fn process_type_specific_tca_defaults(defaults: &Array) -> Array {
    let mut processed = Array::new();
    for (key, configuration) in defaults.iter() {
        let field_key = php::key_string(key);
        if let Some(field_name) = field_key.strip_suffix('.') {
            let field_name = field_name.trim_end_matches('.');
            let Value::Array(configuration) = configuration else {
                continue;
            };
            let mut type_specific = array_at(&processed, "__typeSpecific")
                .cloned()
                .unwrap_or_default();
            type_specific.insert(field_name, Value::Array(configuration.clone()));
            processed.insert("__typeSpecific", type_specific);
            for (sub_key, sub_value) in configuration.iter() {
                if !php::key_string(sub_key).ends_with('.') && !matches!(sub_value, Value::Array(_))
                {
                    processed.insert(field_name, sub_value.clone());
                    break;
                }
            }
        } else {
            processed.insert(key.clone(), configuration.clone());
        }
    }
    processed
}

/// An entry of `$remapStack`.
#[derive(Debug, Clone)]
pub(crate) struct RemapAction {
    pub func: RemapFunc,
    pub value_array: Vec<String>,
    pub config: Array,
    pub id: Value,
    pub status: String,
    pub table: String,
    pub field: String,
    pub additional_data: Array,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum RemapFunc {
    None,
    Category,
    GroupSelect(String),
    Inline,
    File,
}

/// An entry of `$dbAnalysisStore`: MM relations written once the record exists.
pub(crate) struct DbAnalysisStore<'c, 'a> {
    pub handler: RelationHandler<'c, 'a>,
    pub mm_table: String,
    pub id: Value,
    pub prepend: bool,
    pub table: String,
}

/// A DataHandler instance while it processes: the outermost one or one of the local instances
/// it creates (`getLocalTCE()`).
pub(crate) struct Instance<'c, 'a> {
    pub ctx: &'c Ctx<'a>,
    pub s: State,
    pub outermost: bool,
    pub check_value_current_record: Array,
    pub remap_stack: Vec<RemapAction>,
    pub db_analysis_store: Vec<DbAnalysisStore<'c, 'a>>,
    pub register_db_pids: Array,
    /// `$historyRecords`: "table:uid" → `['oldRecord' => [...], 'newRecord' => [...]]`.
    pub history_records: IndexMap<String, Array>,
    /// `$mmHistoryRecords`, shaped like `$historyRecords`.
    pub mm_history_records: IndexMap<String, Array>,
    pub deleted_records: IndexMap<(String, i64), bool>,
    pub discards_dependent_versions: bool,
}

impl<'c, 'a> Instance<'c, 'a> {
    /// An instance with its state; `outermost` instances finish the run.
    pub fn new(ctx: &'c Ctx<'a>, state: State, outermost: bool) -> Self {
        Self {
            ctx,
            s: state,
            outermost,
            check_value_current_record: Array::new(),
            remap_stack: Vec::new(),
            db_analysis_store: Vec::new(),
            register_db_pids: Array::new(),
            history_records: IndexMap::new(),
            mm_history_records: IndexMap::new(),
            deleted_records: IndexMap::new(),
            discards_dependent_versions: false,
        }
    }

    pub fn into_state(self) -> State {
        self.s
    }

    /// `getLocalTCE()`: a local instance sharing the run, with the flags of this one.
    pub fn local_tce(&self) -> Instance<'c, 'a> {
        let state = State {
            enable_logging: self.s.enable_logging,
            dont_process_transformations: true,
            is_importing: self.s.is_importing,
            bypass_access_check_for_records: self.s.bypass_access_check_for_records,
            correlation_scope: self.s.correlation_scope.clone(),
            ..State::default()
        };
        Instance::new(self.ctx, state, false)
    }

    /// A local instance created with `GeneralUtility::makeInstance(self::class)`: only logging is
    /// taken over.
    pub fn plain_local(&self) -> Instance<'c, 'a> {
        let state = State {
            enable_logging: self.s.enable_logging,
            correlation_scope: self.s.correlation_scope.clone(),
            ..State::default()
        };
        Instance::new(self.ctx, state, false)
    }

    /// `start()` of a local instance: data and command maps without checks, defaults of the user.
    pub fn start_local(&mut self, data_map: Array, command_map: Array) {
        let user_defaults = self
            .ctx
            .user
            .cached_ts_config()
            .and_then(|ts| get(ts, "TCAdefaults."))
            .cloned();
        set_defaults_from_user_ts(self.ctx, &mut self.s.default_values, user_defaults.as_ref());
        self.s.datamap = data_map;
        self.s.cmdmap = command_map;
    }

    pub fn workspace(&self) -> i64 {
        self.ctx.user.workspace
    }

    pub fn is_admin(&self) -> bool {
        self.ctx.user.is_admin()
    }

    pub fn schema(&self, table: &str) -> Option<Rc<Schema>> {
        self.ctx.db.schema(table).cloned()
    }

    /// `DataHandler::log()`.
    #[allow(clippy::too_many_arguments)]
    pub fn log(
        &mut self,
        table: &str,
        recuid: i64,
        action: i64,
        error: i64,
        details: &str,
        data: Array,
        event_pid: i64,
    ) -> Result<i64, Error> {
        if !self.s.enable_logging {
            return Ok(0);
        }
        if error > 0 {
            let message = log::format_log_details(details, &data);
            self.s
                .error_log
                .push(format!("[{}.{action}]: {message}", log_type::DB));
        }
        log::write_log_entry(
            self.ctx,
            log_type::DB,
            action,
            error,
            details,
            &data,
            table,
            recuid.abs(),
            event_pid,
        )
    }

    /// Records with a `NEW...` id: its uid if it was created in this instance.
    pub fn subst_new(&self, id: &str) -> Option<Value> {
        get(&self.s.subst_new_with_ids, id).cloned()
    }

    /// `registerRecordIdForPageCacheClearing()`.
    pub fn register_record_id_for_page_cache_clearing(
        &self,
        table: &str,
        uid: i64,
        pid: Option<i64>,
    ) {
        let mut queue = self.ctx.clear_cache.borrow_mut();
        match queue.records.iter_mut().find(|(t, _)| t == table) {
            Some((_, uids)) => uids.push(uid),
            None => queue.records.push((table.to_string(), vec![uid])),
        }
        if let Some(pid) = pid {
            match queue
                .pids_of_deleted_records
                .iter_mut()
                .find(|(t, u, _)| t == table && *u == uid)
            {
                Some((_, _, pids)) => pids.push(pid),
                None => queue
                    .pids_of_deleted_records
                    .push((table.to_string(), uid, vec![pid])),
            }
        }
    }

    /// `updateRefIndex()`.
    pub fn update_ref_index(&self, table: &str, uid: i64, workspace: Option<i64>) {
        let workspace = workspace.unwrap_or_else(|| self.workspace());
        let mut updater = self.ctx.refindex.borrow_mut();
        if let Some(schema) = self.ctx.db.schema(table) {
            updater.set_workspace_aware(table, schema.is_workspace_aware());
        }
        updater.register_for_update(table, uid, workspace);
    }

    /// `registerUpdateForReferencesToItem()` of the reference index updater.
    pub fn register_references_to_item(&self, table: &str, uid: i64, workspace: i64) {
        let mut updater = self.ctx.refindex.borrow_mut();
        if let Some(schema) = self.ctx.db.schema(table) {
            updater.set_workspace_aware(table, schema.is_workspace_aware());
        }
        updater.register_update_for_references_to_item(table, uid, workspace, None);
    }

    /// `createRelationHandlerInstance()`.
    pub fn relation_handler(&self) -> RelationHandler<'c, 'a> {
        RelationHandler::new(self.ctx, self.workspace())
    }

    /// `RecordTypeResolver::getRecordType()`.
    pub fn record_type(&self, table: &str, row: &Array) -> Result<Option<String>, Error> {
        let Some(schema) = self.schema(table) else {
            return Ok(None);
        };
        let Some(type_information) = schema.type_information() else {
            return Ok(None);
        };
        let type_value = if type_information.is_pointer_to_foreign_field_in_foreign_schema() {
            self.type_value_from_foreign_record(&type_information, row)?
        } else {
            match get(row, &type_information.field_name) {
                None | Some(Value::Null) => None,
                Some(Value::Array(values)) => {
                    if values.len() == 1 {
                        values.values().next().map(php::string)
                    } else {
                        None
                    }
                }
                Some(value) => Some(php::string(value)),
            }
        };
        Ok(type_value.filter(|value| schema.has_sub_schema(value)))
    }

    fn type_value_from_foreign_record(
        &self,
        type_information: &crate::schema::TypeInformation,
        row: &Array,
    ) -> Result<Option<String>, Error> {
        let pointer_field = &type_information.field_name;
        let foreign_uid = if let Some(value) = get(row, pointer_field) {
            value.clone()
        } else if php::can_be_interpreted_as_integer(get(row, "uid").unwrap_or(&Value::Null)) {
            let table = self.schema_name_of_type(type_information);
            match self.field_value(&table, int_at(row, "uid"), pointer_field)? {
                Some(value) => Value::from(value),
                None => return Ok(None),
            }
        } else {
            return Ok(None);
        };
        if !php::can_be_interpreted_as_integer(&foreign_uid) || php::int(&foreign_uid) <= 0 {
            return Ok(None);
        }
        let foreign_table = type_information
            .foreign_schema_name
            .clone()
            .unwrap_or_default();
        let foreign_field = type_information
            .foreign_field_name
            .clone()
            .unwrap_or_default();
        if !self
            .ctx
            .db
            .schema(&foreign_table)
            .is_some_and(|schema| schema.has_field(&foreign_field))
        {
            return Ok(None);
        }
        if self
            .ctx
            .db
            .schema(&foreign_table)
            .is_some_and(|schema| schema.is_workspace_aware())
            && self.workspace() != 0
        {
            return Err(Error::unsupported(
                "record types of foreign records in workspaces",
            ));
        }
        self.field_value(&foreign_table, php::int(&foreign_uid), &foreign_field)
    }

    fn schema_name_of_type(&self, _type_information: &crate::schema::TypeInformation) -> String {
        String::new()
    }

    fn field_value(&self, table: &str, uid: i64, field: &str) -> Result<Option<String>, Error> {
        if table.is_empty() {
            return Ok(None);
        }
        let mut query = self.ctx.db.query_deleted();
        let parameter = query.create_named_parameter(uid);
        let condition = query.expr().eq("uid", &parameter);
        query
            .select(&[field])
            .from(table, None)
            .and_where(condition);
        Ok(self
            .ctx
            .db
            .fetch_value(&query)?
            .filter(|value| !value.is_null())
            .map(|value| php::string(&value)))
    }

    /// `RecordTypeResolver::getRecordTypeWithFallback()`.
    pub fn record_type_with_fallback(&self, table: &str, row: &Array) -> Result<String, Error> {
        if let Some(record_type) = self.record_type(table, row)? {
            return Ok(record_type);
        }
        Ok(
            if self
                .ctx
                .db
                .schema(table)
                .is_some_and(|schema| schema.has_sub_schema("0"))
            {
                "0".into()
            } else {
                "1".into()
            },
        )
    }

    /// `RecordFieldResolver::getField()`: the field of the record type if it defines one.
    pub fn field_for_record(
        &self,
        table: &str,
        field: &str,
        row: &Array,
    ) -> Result<Option<Rc<Field>>, Error> {
        let Some(schema) = self.schema(table) else {
            return Ok(None);
        };
        if !schema.has_field(field) {
            return Ok(None);
        }
        if let Some(record_type) = self.record_type(table, row)?
            && let Some(sub) = schema.sub_schema(&record_type)
            && let Some(sub_field) = sub.field(field)
        {
            return Ok(Some(sub_field.clone()));
        }
        Ok(schema.field(field).cloned())
    }

    /// `RecordFieldResolver::getFields()`: all fields of the table, those of the record type
    /// where it defines them.
    pub fn fields_for_record(&self, table: &str, row: &Array) -> Result<Vec<Rc<Field>>, Error> {
        let Some(schema) = self.schema(table) else {
            return Ok(Vec::new());
        };
        let sub = match self.record_type(table, row)? {
            Some(record_type) => schema.sub_schema(&record_type).cloned(),
            None => None,
        };
        Ok(schema
            .fields()
            .map(|field| {
                sub.as_ref()
                    .and_then(|sub| sub.field(&field.name).cloned())
                    .unwrap_or_else(|| field.clone())
            })
            .collect())
    }

    /// `resolveFieldConfigurationAndRespectColumnsOverrides()`.
    pub fn field_config(&self, table: &str, field: &str, row: &Array) -> Result<Array, Error> {
        Ok(self
            .field_for_record(table, field, row)?
            .map(|field| field.config.clone())
            .unwrap_or_default())
    }

    /// `getDefaultLanguagePageId()`.
    pub fn default_language_page_id(&self, page_id: i64) -> Result<i64, Error> {
        let pointer = self
            .schema("pages")
            .and_then(|schema| schema.trans_orig_pointer_field())
            .unwrap_or_else(|| "l10n_parent".into());
        let row = self.ctx.db.record_raw("pages", page_id)?;
        let parent = row.map_or(0, |row| int_at(&row, &pointer));
        Ok(if parent > 0 { parent } else { page_id })
    }

    /// `getTableEntries()`.
    pub fn table_entries(&self, table: &str, ts_config: &Array) -> Array {
        let table_entries = php::array_path(ts_config, &["table.", &format!("{table}.")])
            .cloned()
            .unwrap_or_default();
        let defaults = array_at(ts_config, "default.").cloned().unwrap_or_default();
        php::merge_recursive_with_overrule(&defaults, &table_entries)
    }

    /// `isReferenceField()`.
    pub fn is_reference_field(config: &Array) -> bool {
        let field_type = string_at(config, "type");
        field_type == "group"
            || ((field_type == "select" || field_type == "category")
                && !php::empty(get(config, "foreign_table")))
    }

    /// `getRelationFieldType()`: "field", "mm" or "list" for inline and file fields.
    pub fn relation_field_type(config: &Array) -> Option<&'static str> {
        let field_type = string_at(config, "type");
        if php::empty(get(config, "foreign_table"))
            || !(field_type == "inline" || field_type == "file")
            || (field_type == "file" && !php::bool_at(config, "foreign_field"))
        {
            return None;
        }
        if php::bool_at(config, "foreign_field") {
            return Some("field");
        }
        if php::bool_at(config, "MM") {
            return Some("mm");
        }
        Some("list")
    }

    /// `castReferenceValue()`.
    pub fn cast_reference_value(value: Value, config: &Array, is_new: bool) -> Value {
        if !php::string(&value).is_empty() {
            return value;
        }
        if !php::empty(get(config, "MM")) || !php::empty(get(config, "foreign_field")) {
            return Value::Int(0);
        }
        if !is_new && string_at(config, "renderType") == "selectCheckBox" {
            return Value::from("");
        }
        if let Some(Value::Array(items)) = get(config, "items") {
            for item in items.values() {
                if let Some(item_value) = php::item(item, "value")
                    && php::identical(item_value, &value)
                {
                    return value;
                }
            }
        }
        if let Some(default) = get(config, "default") {
            return default.clone();
        }
        value
    }

    /// `insertUpdateDB_preprocessBasedOnFieldType()`.
    pub fn preprocess_field_array(&self, table: &str, field_array: &Array) -> Result<Array, Error> {
        let mut result = field_array.clone();
        let Some(schema) = self.schema(table) else {
            return Ok(result);
        };
        let table_info = self.ctx.db.connection.table_info(table)?;
        for (key, value) in field_array.iter() {
            let field = php::key_string(key);
            if matches!(value, Value::String(s) if s.is_empty())
                && table_info
                    .column_type(&field)
                    .is_some_and(|t| t.is_integer())
            {
                result.insert(key.clone(), Value::Int(0));
                continue;
            }
            if php::can_be_interpreted_as_integer(value) {
                continue;
            }
            let Some(field_type) = schema.field(&field) else {
                continue;
            };
            if field_type.is_type(&["inline", "file"])
                && php::bool_at(&field_type.config, "foreign_field")
            {
                result.insert(
                    key.clone(),
                    Value::Int(php::trim_explode(",", &php::string(value), true).len() as i64),
                );
            }
        }
        Ok(result)
    }

    /// A field array as database row, with JSON columns encoded like `JsonType` does.
    pub fn to_row(&self, table: &str, field_array: &Array) -> Result<typo3_database::Row, Error> {
        let table_info = self.ctx.db.connection.table_info(table)?;
        let mut row = typo3_database::Row::new();
        for (key, value) in field_array.iter() {
            let column = php::key_string(key);
            let value = if table_info.column_type(&column) == Some(typo3_database::ColumnType::Json)
                && !value.is_null()
            {
                Value::from(
                    typo3_php::format::json_encode(value, 1024)
                        .map(|json| String::from_utf8_lossy(&json).into_owned())
                        .unwrap_or_default(),
                )
            } else {
                value.clone()
            };
            row.insert(column, php::to_db(&value));
        }
        Ok(row)
    }

    /// `updateDB()`.
    pub fn update_db(
        &mut self,
        table: &str,
        uid: i64,
        field_array: &Array,
        record_pid: i64,
    ) -> Result<(), Error> {
        self.update_db_as(table, &Value::Int(uid), field_array, record_pid)
    }

    /// `updateDB()` with the uid as given (a string uid is logged as string).
    pub fn update_db_as(
        &mut self,
        table: &str,
        uid_value: &Value,
        field_array: &Array,
        record_pid: i64,
    ) -> Result<(), Error> {
        let uid = php::int(uid_value);
        if !self.ctx.db.schema.has(table) || uid == 0 {
            return Ok(());
        }
        let mut field_array = field_array.clone();
        field_array.remove(&Key::from("uid"));
        if field_array.is_empty() {
            return Ok(());
        }
        let field_array = self.preprocess_field_array(table, &field_array)?;
        let row = self.to_row(table, &field_array)?;
        let mut identifiers = typo3_database::Row::new();
        identifiers.insert("uid".into(), typo3_database::Value::Int(uid));
        if let Err(error) = self.ctx.db.connection.update(table, &row, &identifiers) {
            let data = log_data(&[
                ("reason", Value::from(error.to_string())),
                ("table", Value::from(table)),
                ("uid", uid_value.clone()),
            ]);
            self.log(
                table,
                uid,
                action::UPDATE,
                log_error::SYSTEM_ERROR,
                "SQL error: \"{reason}\" ({table}:{uid})",
                data,
                -1,
            )?;
            return Ok(());
        }
        self.update_ref_index(table, uid, None);
        let mut history_id = Value::Int(0);
        if let Some(payload) = self.history_records.get(&format!("{table}:{uid}")).cloned() {
            history_id = Value::from(self.write_modify_history(table, uid, &payload)?.to_string());
        }
        let data = log_data(&[
            ("table", Value::from(table)),
            ("uid", uid_value.clone()),
            ("history", history_id),
        ]);
        self.log(
            table,
            uid,
            action::UPDATE,
            log_error::MESSAGE,
            "Record {table}:{uid} was updated",
            data,
            record_pid,
        )?;
        self.register_record_id_for_page_cache_clearing(table, uid, None);
        Ok(())
    }

    /// `RecordHistoryStore::modifyRecord()` of the recorded old and new values.
    pub fn write_modify_history(
        &self,
        table: &str,
        uid: i64,
        payload: &Array,
    ) -> Result<i64, Error> {
        log::write_history(
            self.ctx,
            history_action::MODIFY,
            table,
            uid,
            Some(payload.clone()),
            &self.s.correlation_scope,
        )
    }

    /// `$this->historyRecords[$key][$part][$column] = $value`.
    pub fn set_history_value(&mut self, key: &str, part: &str, column: &str, value: Value) {
        let mut entry = self.history_records.get(key).cloned().unwrap_or_default();
        let mut inner = array_at(&entry, part).cloned().unwrap_or_default();
        inner.insert(column, value);
        entry.insert(part, inner);
        self.history_records.insert(key.to_string(), entry);
    }

    /// `insertDB()`: the uid of the new record, `None` on failure.
    pub fn insert_db(
        &mut self,
        table: &str,
        id: &str,
        field_array: &Array,
        suggested_uid: i64,
    ) -> Result<Option<i64>, Error> {
        if !self.ctx.db.schema.has(table) || get(field_array, "pid").is_none() {
            return Ok(None);
        }
        let mut field_array = field_array.clone();
        field_array.remove(&Key::from("uid"));
        if self.is_admin() && suggested_uid != 0 {
            let key = format!("{table}:{suggested_uid}");
            if let Some(suggestion) =
                get(&self.s.suggested_insert_uids, &key).filter(|value| value.to_bool())
            {
                if suggestion.as_str() == Some("DELETE") {
                    self.hard_delete_single_record(table, suggested_uid)?;
                }
                field_array.insert("uid", suggested_uid);
            }
        }
        let field_array = self.preprocess_field_array(table, &field_array)?;
        let row = self.to_row(table, &field_array)?;
        if let Err(error) = self.ctx.db.connection.insert_typed(table, &row) {
            let data = log_data(&[
                ("reason", Value::from(error.to_string())),
                ("table", Value::from(table)),
                ("uid", Value::from(id)),
            ]);
            self.log(
                table,
                0,
                action::INSERT,
                log_error::SYSTEM_ERROR,
                "SQL error: \"{reason}\" ({table}:{uid})",
                data,
                -1,
            )?;
            return Ok(None);
        }
        let uid = self.ctx.db.connection.last_insert_id();
        self.s.subst_new_with_ids.insert(id, uid);
        self.s.subst_new_with_ids_table.insert(id, table);
        let mut new_row = field_array.clone();
        new_row.insert("uid", uid);
        self.update_ref_index(table, uid, None);
        log::write_history(
            self.ctx,
            history_action::ADD,
            table,
            uid,
            Some(new_row.clone()),
            &self.s.correlation_scope,
        )?;
        let pid = get(&new_row, "pid").cloned().unwrap_or(Value::Null);
        if self
            .schema(table)
            .is_some_and(|schema| schema.is_workspace_aware())
            && int_at(&new_row, "t3ver_wsid") > 0
        {
            let event_pid = if table == "pages" {
                uid
            } else {
                php::int(&pid)
            };
            let data = log_data(&[
                ("table", Value::from(table)),
                ("uid", Value::Int(uid)),
                ("offlineUid", Value::Int(uid)),
            ]);
            self.log(
                table,
                uid,
                action::INSERT,
                log_error::MESSAGE,
                "New version created \"{table}:{uid}\". UID of new version is \"{offlineUid}\"",
                data,
                event_pid,
            )?;
        } else {
            let data = log_data(&[
                ("table", Value::from(table)),
                ("uid", Value::Int(uid)),
                ("pid", pid.clone()),
            ]);
            self.log(
                table,
                uid,
                action::INSERT,
                log_error::MESSAGE,
                "Record {table}:{uid} was inserted on page {pid}",
                data,
                php::int(&pid),
            )?;
            self.register_record_id_for_page_cache_clearing(table, uid, None);
        }
        Ok(Some(uid))
    }

    /// `hardDeleteSingleRecord()`.
    pub fn hard_delete_single_record(&self, table: &str, uid: i64) -> Result<(), Error> {
        let mut identifiers = typo3_database::Row::new();
        identifiers.insert("uid".into(), typo3_database::Value::Int(uid));
        self.ctx.db.connection.delete(table, &identifiers)?;
        Ok(())
    }

    /// `Connection::update()` of a table by uid, outside of `updateDB()`.
    pub fn raw_update(&self, table: &str, values: &Array, uid: i64) -> Result<(), Error> {
        let row = self.to_row(table, values)?;
        let mut identifiers = typo3_database::Row::new();
        identifiers.insert("uid".into(), typo3_database::Value::Int(uid));
        self.ctx.db.connection.update(table, &row, &identifiers)?;
        Ok(())
    }

    /// `newFieldArray()`: the default values of a new record.
    pub fn new_field_array(&self, table: &str, record_context: &Array) -> Result<Array, Error> {
        let mut field_array = Array::new();
        let Some(schema) = self.schema(table) else {
            return Ok(field_array);
        };
        let record_type = self.record_type(table, record_context)?;
        let sub = record_type
            .as_ref()
            .and_then(|record_type| schema.sub_schema(record_type).cloned());
        let table_defaults = array_at(&self.s.default_values, table)
            .cloned()
            .unwrap_or_default();
        for field in schema.fields() {
            let field = sub
                .as_ref()
                .and_then(|sub| sub.field(&field.name).cloned())
                .unwrap_or_else(|| field.clone());
            if let Some(value) =
                self.type_specific_default(table, &field.name, record_context, &schema)
            {
                field_array.insert(field.name.as_str(), value);
            } else if php::isset(get(&table_defaults, &field.name)) {
                field_array.insert(
                    field.name.as_str(),
                    get(&table_defaults, &field.name)
                        .cloned()
                        .unwrap_or(Value::Null),
                );
            } else if field.has_default_value()
                && (!field.default_value().is_null() || field.is_nullable())
            {
                field_array.insert(field.name.as_str(), field.default_value());
            }
        }
        Ok(field_array)
    }

    /// `getTypeSpecificDefault()`.
    fn type_specific_default(
        &self,
        table: &str,
        field: &str,
        record_context: &Array,
        schema: &Schema,
    ) -> Option<Value> {
        let configuration =
            php::array_path(&self.s.default_values, &[table, "__typeSpecific", field])?;
        let type_field = schema.type_information()?.field_name;
        let record_type = get(record_context, &type_field)
            .map(php::string)
            .unwrap_or_default();
        if !schema.supports_sub_schema() || record_type.is_empty() {
            return None;
        }
        php::path(configuration, &["types.", &record_type]).cloned()
    }

    /// `applyDefaultsForFieldArray()`.
    pub fn apply_defaults_for_field_array(
        &mut self,
        table: &str,
        page_id: i64,
        prepopulated: &Array,
        incoming: &Array,
    ) -> Result<Array, Error> {
        let tca_defaults = get(&self.ctx.page_ts_config(page_id)?, "TCAdefaults.").cloned();
        let saved = self.s.default_values.clone();
        set_defaults_from_user_ts(self.ctx, &mut self.s.default_values, tca_defaults.as_ref());
        let record_context = php::array_merge(prepopulated, incoming);
        let mut clean = self.new_field_array(table, &record_context)?;
        self.s.default_values = saved;
        if let Some(pid) = get(prepopulated, "pid") {
            clean.insert("pid", pid.clone());
        }
        let Some(schema) = self.schema(table) else {
            return Ok(clean);
        };
        if let Some(sort_by) = schema.sort_by_field()
            && let Some(value) = get(prepopulated, &sort_by)
        {
            clean.insert(sort_by.as_str(), value.clone());
        }
        Ok(clean)
    }

    /// `getSortNumber()`.
    pub fn get_sort_number(
        &mut self,
        table: &str,
        uid: i64,
        pid: i64,
    ) -> Result<SortNumber, Error> {
        let Some(schema) = self.schema(table) else {
            return Ok(SortNumber::None);
        };
        let Some(sort_column) = schema.sort_by_field() else {
            return Ok(SortNumber::None);
        };
        let consider_workspaces = schema.is_workspace_aware();
        let mut query = self.ctx.db.query_deleted();
        query
            .select(&[sort_column.as_str(), "pid", "uid"])
            .from(table, None);
        if consider_workspaces {
            query.add_select(&["t3ver_state"]);
        }
        if pid >= 0 {
            let parameter = query.create_named_parameter(pid);
            let condition = query.expr().eq("pid", &parameter);
            query.and_where(condition);
            if consider_workspaces {
                let expr = query.expr();
                let condition = expr.or(vec![
                    expr.eq("t3ver_oid", 0),
                    expr.eq("t3ver_state", version_state::MOVE_POINTER),
                ]);
                query.and_where(condition);
            }
            query
                .order_by(&sort_column, typo3_database::Order::Asc)
                .order_by("uid", typo3_database::Order::Asc)
                .set_max_results(1);
            if let Some(row) = self.ctx.db.fetch_one(&query)? {
                if php::loose_equals(get(&row, "uid").unwrap_or(&Value::Null), &Value::Int(uid)) {
                    return Ok(SortNumber::OnPage(int_at(&row, &sort_column)));
                }
                let sorting = get(&row, &sort_column).cloned().unwrap_or(Value::Null);
                if php::compare(&sorting, &Value::Int(1)) < 0 {
                    self.increase_sorting_of_following_records(table, pid, None)?;
                    return Ok(SortNumber::OnPage(256));
                }
                return Ok(SortNumber::OnPage(
                    (php::float(&sorting) / 2.0).floor() as i64
                ));
            }
            return Ok(SortNumber::OnPage(256));
        }
        let parameter = query.create_named_parameter(pid.abs());
        let condition = query.expr().eq("uid", &parameter);
        query.and_where(condition);
        if let Some(mut row) = self.ctx.db.fetch_one(&query)? {
            if int_at(&row, "t3ver_state") != version_state::MOVE_POINTER
                && let Some(live) = self.live_version_of_record(
                    table,
                    int_at(&row, "uid"),
                    &[sort_column.as_str(), "pid", "uid"],
                )?
            {
                row = live;
            } else if consider_workspaces && self.workspace() > 0 {
                return Err(Error::unsupported("sorting after records in workspaces"));
            }
            let sort_number;
            if int_at(&row, "uid") == uid {
                sort_number = int_at(&row, &sort_column);
            } else {
                let mut next = self.ctx.db.query_deleted();
                let pid_parameter = next.create_named_parameter(int_at(&row, "pid"));
                let sorting_parameter = next.create_named_parameter(int_at(&row, &sort_column));
                let expr = next.expr();
                let condition = expr.and(vec![
                    expr.eq("pid", &pid_parameter),
                    expr.gte(&sort_column, &sorting_parameter),
                ]);
                next.select(&[sort_column.as_str(), "pid", "uid"])
                    .from(table, None)
                    .and_where(condition)
                    .order_by(&sort_column, typo3_database::Order::Asc)
                    .order_by("uid", typo3_database::Order::Desc)
                    .set_max_results(2);
                if consider_workspaces {
                    let expr = next.expr();
                    let condition = expr.or(vec![
                        expr.eq("t3ver_oid", 0),
                        expr.eq("t3ver_state", version_state::MOVE_POINTER),
                    ]);
                    next.and_where(condition);
                }
                let rows = self.ctx.db.fetch_all(&next)?;
                let current = int_at(&row, &sort_column);
                if rows.len() == 2 {
                    let following = int_at(&rows[1], &sort_column);
                    let mut number = current + ((following - current) as f64 / 2.0).floor() as i64;
                    if number <= current || number >= following {
                        self.increase_sorting_of_following_records(
                            table,
                            int_at(&row, "pid"),
                            Some(current),
                        )?;
                        number = current + 256;
                    }
                    sort_number = number;
                } else {
                    sort_number = current + 256;
                }
            }
            return Ok(SortNumber::After {
                pid: int_at(&row, "pid"),
                sort_number,
            });
        }
        let data = log_data(&[
            ("table", Value::from(table)),
            ("uid", Value::Int(uid)),
            ("target", Value::Int(pid.abs())),
        ]);
        self.log(
            table,
            uid,
            action::MOVE,
            log_error::USER_ERROR,
            "Attempt to move record {table}:{uid} after a non-existing record ({target})",
            data,
            pid,
        )?;
        Ok(SortNumber::Failed)
    }

    /// `BackendUtility::getLiveVersionOfRecord()`.
    pub fn live_version_of_record(
        &self,
        table: &str,
        uid: i64,
        fields: &[&str],
    ) -> Result<Option<Array>, Error> {
        match self
            .ctx
            .db
            .live_version_id_of_record(table, &Value::Int(uid))?
        {
            Some(live) => {
                self.ctx
                    .db
                    .get_record(table, &Value::Int(live), Fields::List(fields), true)
            }
            None => Ok(None),
        }
    }

    /// `increaseSortingOfFollowingRecords()`.
    pub fn increase_sorting_of_following_records(
        &self,
        table: &str,
        pid: i64,
        sorting_value: Option<i64>,
    ) -> Result<(), Error> {
        let Some(schema) = self.schema(table) else {
            return Ok(());
        };
        let Some(sort_by) = schema.sort_by_field() else {
            return Ok(());
        };
        let mut query = self.ctx.db.query_unrestricted();
        let parameter = query.create_named_parameter(pid);
        let condition = query.expr().eq("pid", &parameter);
        let expression = format!(
            "{} + 256 + 256",
            self.ctx.db.connection.quote_identifier(&sort_by)
        );
        query
            .update(table)
            .and_where(condition)
            .set_literal(&sort_by, &expression);
        if let Some(value) = sorting_value {
            let condition = query.expr().gt(&sort_by, value);
            query.and_where(condition);
        }
        if schema.is_workspace_aware() {
            let condition = query.expr().eq("t3ver_oid", 0);
            query.and_where(condition);
        }
        if let Some(deleted) = schema.soft_delete_field() {
            let condition = query.expr().eq(&deleted, 0);
            query.and_where(condition);
        }
        query.execute_statement()?;
        Ok(())
    }

    /// `dbAnalysisStoreExec()`.
    pub fn db_analysis_store_exec(&mut self) -> Result<(), Error> {
        let store = std::mem::take(&mut self.db_analysis_store);
        for mut action in store {
            let id_is_integer = php::can_be_interpreted_as_integer(&action.id);
            if !id_is_integer && self.subst_new(&php::string(&action.id)).is_none() {
                continue;
            }
            let id = if id_is_integer {
                php::int(&action.id)
            } else {
                self.subst_new(&php::string(&action.id))
                    .map_or(0, |v| php::int(&v))
            };
            let id = self.ctx.db.ws_map_id(self.workspace(), &action.table, id)?;
            if id != 0 {
                action
                    .handler
                    .write_mm(&action.mm_table, &Value::Int(id), action.prepend)?;
            }
        }
        Ok(())
    }

    /// `getAutoVersionId()`.
    pub fn auto_version_id(&self, table: &str, id: &Value) -> Option<i64> {
        php::path(&self.s.auto_version_id_map, &[table, &php::string(id)])
            .map(|value| php::int(&Value::from(php::trim(&php::string(value)))))
    }

    /// `processClearCacheQueue()`: there are no page caches; the cache commands of the page
    /// TSconfig are logged like upstream does it.
    pub fn process_clear_cache_queue(&mut self) -> Result<(), Error> {
        let queue = std::mem::take(&mut *self.ctx.clear_cache.borrow_mut());
        let mut commands: Vec<String> = Vec::new();
        for (table, uids) in &queue.records {
            for uid in php::unique(uids.iter().map(i64::to_string).collect()) {
                let uid: i64 = uid.parse().unwrap_or(0);
                if uid <= 0 || !self.ctx.db.schema.has(table) {
                    continue;
                }
                let pids = match queue
                    .pids_of_deleted_records
                    .iter()
                    .find(|(t, u, _)| t == table && *u == uid)
                {
                    Some((_, _, pids)) => pids.clone(),
                    None => vec![
                        self.ctx
                            .db
                            .real_page_id(table, &Value::Int(uid), &Value::Null)?
                            .unwrap_or(0),
                    ],
                };
                for pid in pids {
                    let ts_config = self.ctx.tcemain(pid)?;
                    if let Some(command) = get(&ts_config, "clearCacheCmd")
                        .map(php::string)
                        .filter(|c| !c.is_empty())
                    {
                        commands.extend(php::unique(php::trim_explode(",", &command, true)));
                    }
                }
            }
        }
        for command in php::unique(commands) {
            let username = self
                .ctx
                .user_field("username")
                .cloned()
                .unwrap_or(Value::Null);
            let data = log_data(&[
                ("username", username),
                ("command", Value::from(command.as_str())),
            ]);
            log::write_log_entry(
                self.ctx,
                log_type::CACHE,
                1,
                log_error::MESSAGE,
                "User {username} has cleared the cache (cacheCmd={command})",
                &data,
                "",
                0,
                -1,
            )?;
        }
        Ok(())
    }

    /// `getCopyHeader()`.
    pub fn copy_header(
        &self,
        table: &str,
        pid: i64,
        field: &str,
        value: &str,
        count: i64,
        previous: &str,
    ) -> Result<String, Error> {
        let label = self.prepend_label(table);
        let mut check_title = value.to_string();
        if count > 0 {
            let appended = php::sprintf(&label, &[Value::Int(count)]).unwrap_or_default();
            check_title = format!("{value}{}", format!(" {appended}").trim_end());
        }
        if previous != check_title || count < 100 {
            let mut query = self.ctx.db.query_deleted();
            let pid_parameter = query.create_named_parameter(pid);
            let title_parameter = query.create_named_parameter(check_title.as_str());
            let expr = query.expr();
            let condition = expr.and(vec![
                expr.eq("pid", &pid_parameter),
                expr.eq(field, &title_parameter),
            ]);
            query.count("uid").from(table, None).and_where(condition);
            let count_rows = self.ctx.db.fetch_value(&query)?.map_or(0, |v| php::int(&v));
            if count_rows != 0 && !label.is_empty() {
                return self.copy_header(table, pid, field, value, count + 1, &check_title);
            }
        }
        Ok(check_title)
    }

    /// `prependLabel()`.
    pub fn prepend_label(&self, table: &str) -> String {
        match self.schema(table) {
            Some(schema) => self
                .ctx
                .label(&schema.prepend_at_copy().unwrap_or_default()),
            None => String::new(),
        }
    }

    /// `clearPrefixFromValue()`.
    pub fn clear_prefix_from_value(&self, table: &str, value: &str) -> String {
        let quoted = typo3_php::pcre::preg_quote(self.prepend_label(table).as_bytes(), None);
        let pattern = php::sprintf(&String::from_utf8_lossy(&quoted), &[Value::from("[0-9]*")])
            .unwrap_or_default();
        let regex = format!("/\\s{pattern}$/");
        typo3_php::pcre::preg_replace(regex.as_bytes(), b"", value.as_bytes(), -1)
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_else(|_| value.to_string())
    }

    /// `resolvePid()`.
    pub fn resolve_pid(&self, table: &str, pid: i64) -> Result<i64, Error> {
        if pid >= 0 {
            return Ok(pid);
        }
        Ok(self
            .ctx
            .db
            .get_record(table, &Value::Int(pid.abs()), Fields::List(&["pid"]), false)?
            .map_or(0, |row| int_at(&row, "pid")))
    }

    /// `isRecordCopied()`.
    pub fn is_record_copied(&self, table: &str, uid: i64) -> bool {
        if php::path(&self.s.copy_mapping_array, &[table, &uid.to_string()]).is_some() {
            return true;
        }
        if let Some(mapping) = array_at(&self.s.copy_mapping_array, table) {
            return mapping
                .values()
                .any(|value| php::loose_equals(value, &Value::Int(uid)));
        }
        false
    }

    /// `$copyMappingArray[$table][$uid] = $newUid`.
    pub fn set_copy_mapping(&mut self, table: &str, uid: i64, new_uid: i64) {
        let mut mapping = array_at(&self.s.copy_mapping_array, table)
            .cloned()
            .unwrap_or_default();
        mapping.insert(uid, new_uid);
        self.s.copy_mapping_array.insert(table, mapping);
    }

    /// `isNestedElementCallRegistered()`.
    pub fn is_nested_element_call_registered(
        &self,
        table: &str,
        id: i64,
        identifier: &str,
    ) -> bool {
        self.ctx
            .runtime
            .borrow()
            .nested_element_calls
            .get(identifier)
            .and_then(|tables| tables.get(table))
            .is_some_and(|ids| ids.contains(&id.to_string()))
    }

    /// `registerNestedElementCall()`.
    pub fn register_nested_element_call(&self, table: &str, id: i64, identifier: &str) {
        self.ctx
            .runtime
            .borrow_mut()
            .nested_element_calls
            .entry(identifier.to_string())
            .or_default()
            .entry(table.to_string())
            .or_default()
            .push(id.to_string());
    }

    /// `isElementToBeDeleted()`.
    pub fn is_element_to_be_deleted(&self, table: &str, id: i64) -> bool {
        self.ctx
            .runtime
            .borrow()
            .elements_to_be_deleted
            .iter()
            .any(|(t, i)| t == table && *i == id.to_string())
    }

    /// The command map entries of a command, `getCommandMapElements()`.
    pub fn command_map_elements(&self, needle: &str) -> Vec<(String, String)> {
        let mut elements = Vec::new();
        for (table, ids) in self.s.cmdmap.iter() {
            let Value::Array(ids) = ids else {
                continue;
            };
            for (id, commands) in ids.iter() {
                let Value::Array(commands) = commands else {
                    continue;
                };
                for (command, value) in commands.iter() {
                    if value.to_bool() && php::key_string(command) == needle {
                        elements.push((php::key_string(table), php::key_string(id)));
                    }
                }
            }
        }
        elements
    }
}

/// The result of `getSortNumber()`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum SortNumber {
    None,
    Failed,
    OnPage(i64),
    After { pid: i64, sort_number: i64 },
}

/// The data array of a log entry.
pub(crate) fn log_data(pairs: &[(&str, Value)]) -> Array {
    pairs
        .iter()
        .map(|(key, value)| (Key::from(*key), value.clone()))
        .collect()
}
