//! The hooks of extensions (`processDatamapClass`, `processCmdmapClass` and
//! `checkModifyAccessList` of `SC_OPTIONS`). They run after those of the core, which are in
//! [`crate::core_hooks`], in the order the extensions register them in.

use std::any::Any;
use std::rc::Rc;

use typo3_authentication::BackendUser;
use typo3_core::Tca;
use typo3_database::Connection;
use typo3_php::datetime::TimeZone;
use typo3_php::{Array, Value};

use crate::Error;
use crate::context::LabelProvider;
use crate::handler::{Instance, State};
use crate::php;

/// A message for `sys_log` and the user.
struct LogEntry {
    table: String,
    uid: i64,
    action: i64,
    error: i64,
    details: String,
    data: Array,
    event_pid: i64,
}

/// The running DataHandler as a hook sees it.
pub struct HookContext<'h> {
    pub user: &'h BackendUser,
    pub connection: &'h Connection,
    pub tca: &'h Tca,
    /// The data map, the command map and the uids of new records. Changes take effect.
    pub state: &'h mut State,
    /// `$GLOBALS['EXEC_TIME']`.
    pub exec_time: i64,
    pub instance: &'h HookInstance,
    labels: &'h dyn LabelProvider,
    log: Vec<LogEntry>,
}

impl HookContext<'_> {
    /// `$GLOBALS['LANG']->sL()`.
    pub fn label(&self, reference: &str) -> String {
        self.labels.label(reference)
    }

    /// `date_default_timezone_get()`.
    pub fn timezone(&self) -> TimeZone {
        typo3_php::datetime::default_timezone()
    }

    /// `$dataHandler->log()`: `action` is a value of [`crate::log::action`], `error` of
    /// [`crate::log::error`]. An error is also a message for the user.
    #[allow(clippy::too_many_arguments)]
    pub fn log(
        &mut self,
        table: &str,
        uid: i64,
        action: i64,
        error: i64,
        details: &str,
        data: Array,
        event_pid: i64,
    ) {
        self.log.push(LogEntry {
            table: table.to_string(),
            uid,
            action,
            error,
            details: details.to_string(),
            data,
            event_pid,
        });
    }

    /// `$dataHandler->substNEWwithIDs`: the uid of a record that was created as "NEW...".
    pub fn substituted_id(&self, id: &str) -> Option<i64> {
        php::get(&self.state.subst_new_with_ids, id).map(php::int)
    }
}

/// The running DataHandler while it checks the access to a table.
pub struct AccessListContext<'h> {
    pub user: &'h BackendUser,
    pub connection: &'h Connection,
    pub tca: &'h Tca,
    pub state: &'h State,
}

/// A command of the command map.
pub struct HookCommand<'h> {
    /// "delete", "move", "copy", "localize", ...
    pub command: &'h str,
    pub table: &'h str,
    pub id: i64,
    /// The fields the extended "paste" command changes.
    pub paste_update: Option<&'h Array>,
}

/// A hook class of an extension. A method that is not implemented does nothing.
///
/// An error of a hook ends the operation, like an exception of a hook in PHP. What was written
/// before stays: refuse a record in [`pre_process_field_array`](Self::pre_process_field_array) or
/// [`check_record_update_access`](Self::check_record_update_access), and a command in
/// [`pre_process_command`](Self::pre_process_command).
#[allow(unused_variables)]
pub trait DataHandlerHook {
    /// `processDatamap_beforeStart()`.
    fn before_datamap(&self, context: &mut HookContext) -> Result<(), Error> {
        Ok(())
    }

    /// `processDatamap_preProcessFieldArray()`: before the permissions are checked. False skips the
    /// record, as a field array that is no array does in PHP.
    fn pre_process_field_array(
        &self,
        fields: &mut Array,
        table: &str,
        id: &Value,
        context: &mut HookContext,
    ) -> Result<bool, Error> {
        Ok(true)
    }

    /// `checkRecordUpdateAccess()`: `Some(false)` refuses the change of a record, `Some(true)`
    /// replaces the check of the page permissions, `None` leaves it. `access` is what the hooks
    /// before have decided.
    fn check_record_update_access(
        &self,
        table: &str,
        id: i64,
        fields: &Array,
        access: Option<bool>,
        context: &mut HookContext,
    ) -> Result<Option<bool>, Error> {
        Ok(access)
    }

    /// `processDatamap_postProcessFieldArray()`: before the fields are written. `status` is "new"
    /// or "update".
    fn post_process_field_array(
        &self,
        status: &str,
        table: &str,
        id: &Value,
        fields: &mut Array,
        context: &mut HookContext,
    ) -> Result<(), Error> {
        Ok(())
    }

    /// `processDatamap_afterDatabaseOperations()`.
    fn after_database_operations(
        &self,
        status: &str,
        table: &str,
        id: &Value,
        fields: &Array,
        context: &mut HookContext,
    ) -> Result<(), Error> {
        Ok(())
    }

    /// `processDatamap_afterAllOperations()`.
    fn after_datamap(&self, context: &mut HookContext) -> Result<(), Error> {
        Ok(())
    }

    /// `processCmdmap_beforeStart()`.
    fn before_cmdmap(&self, context: &mut HookContext) -> Result<(), Error> {
        Ok(())
    }

    /// `processCmdmap_preProcess()`.
    fn pre_process_command(
        &self,
        command: &HookCommand,
        value: &mut Value,
        context: &mut HookContext,
    ) -> Result<(), Error> {
        Ok(())
    }

    /// `processCmdmap()`: with `is_processed` the DataHandler does not run the command itself.
    fn process_command(
        &self,
        command: &HookCommand,
        value: &mut Value,
        is_processed: &mut bool,
        context: &mut HookContext,
    ) -> Result<(), Error> {
        Ok(())
    }

    /// `processCmdmap_deleteAction()`: with `was_deleted` the DataHandler does not delete the record.
    fn delete_record(
        &self,
        table: &str,
        uid: i64,
        record: &Array,
        was_deleted: &mut bool,
        context: &mut HookContext,
    ) -> Result<(), Error> {
        Ok(())
    }

    /// `processCmdmap_postProcess()`.
    fn post_process_command(
        &self,
        command: &HookCommand,
        value: &Value,
        paste_datamap: &mut Array,
        context: &mut HookContext,
    ) -> Result<(), Error> {
        Ok(())
    }

    /// `processCmdmap_afterFinish()`.
    fn after_cmdmap(&self, context: &mut HookContext) -> Result<(), Error> {
        Ok(())
    }

    /// `checkModifyAccessList()`: whether the user may change records of a table.
    fn check_modify_access_list(
        &self,
        access_allowed: &mut bool,
        table: &str,
        context: &AccessListContext,
    ) -> Result<(), Error> {
        Ok(())
    }
}

/// `evaluateFieldValue()` of a class: the value that is stored.
pub type Evaluation = Rc<dyn Fn(&str) -> String>;

/// The hooks of an instance by the list of `SC_OPTIONS` they are registered in.
#[derive(Clone, Default)]
pub struct Hooks {
    /// `processDatamapClass`.
    pub datamap: Vec<Rc<dyn DataHandlerHook>>,
    /// `processCmdmapClass`.
    pub cmdmap: Vec<Rc<dyn DataHandlerHook>>,
    /// `checkModifyAccessList`.
    pub access_list: Vec<Rc<dyn DataHandlerHook>>,
    /// The classes in `SC_OPTIONS/tce/formevals`, which `eval` of a field names.
    pub evaluations: Vec<(String, Evaluation)>,
    pub instance: HookInstance,
}

/// What hooks know of the instance besides the records.
#[derive(Clone, Default)]
pub struct HookInstance {
    /// `$GLOBALS['TYPO3_CONF_VARS']['SC_OPTIONS']` as far as extensions get it.
    pub options: Array,
    /// `$GLOBALS['TYPO3_CONF_VARS']['EXTENSIONS']`.
    pub extensions: Array,
    /// The classes and commands of all extensions, `typo3_extbase::Registry`.
    pub registry: Option<Rc<dyn Any>>,
}

/// The arguments of `processDatamap_afterDatabaseOperations()` that wait for the relations of the
/// record (`$remapStackRecords`).
pub(crate) struct DelayedHook {
    pub status: String,
    pub table: String,
    pub id: Value,
    pub fields: Array,
    /// Whether a relation of the record was processed.
    pub is_due: bool,
}

impl<'a> Instance<'_, 'a> {
    pub(crate) fn datamap_hooks(&self) -> &'a [Rc<dyn DataHandlerHook>] {
        self.ctx.env.hooks.map_or(&[], |hooks| &hooks.datamap)
    }

    pub(crate) fn cmdmap_hooks(&self) -> &'a [Rc<dyn DataHandlerHook>] {
        self.ctx.env.hooks.map_or(&[], |hooks| &hooks.cmdmap)
    }

    pub(crate) fn evaluations(&self) -> &'a [(String, Evaluation)] {
        self.ctx
            .env
            .hooks
            .map_or(&[], |hooks| hooks.evaluations.as_slice())
    }

    /// Runs a method of a hook and writes what it has logged.
    pub(crate) fn run_hook<T>(
        &mut self,
        run: impl FnOnce(&mut HookContext) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let no_instance = HookInstance::default();
        let mut context = HookContext {
            user: self.ctx.user,
            connection: self.ctx.env.connection,
            tca: self.ctx.env.tca,
            state: &mut self.s,
            exec_time: self.ctx.exec_time,
            instance: self
                .ctx
                .env
                .hooks
                .map_or(&no_instance, |hooks| &hooks.instance),
            labels: self.ctx.env.labels,
            log: Vec::new(),
        };
        let result = run(&mut context);
        for entry in std::mem::take(&mut context.log) {
            self.log(
                &entry.table,
                entry.uid,
                entry.action,
                entry.error,
                &entry.details,
                entry.data,
                entry.event_pid,
            )?;
        }
        result
    }

    /// `hook_processDatamap_afterDatabaseOperations()`.
    pub(crate) fn extension_hooks_after_database_operations(
        &mut self,
        status: &str,
        table: &str,
        id: &Value,
        fields: &Array,
    ) -> Result<(), Error> {
        if self.datamap_hooks().is_empty() {
            return Ok(());
        }
        let has_relations = |remap: &crate::handler::RemapAction| {
            remap.table == table && php::string(&remap.id) == php::string(id)
        };
        if self.remap_stack.iter().any(has_relations) {
            self.delayed_hooks.push(DelayedHook {
                status: status.to_string(),
                table: table.to_string(),
                id: id.clone(),
                fields: fields.clone(),
                is_due: false,
            });
            return Ok(());
        }
        for hook in self.datamap_hooks() {
            self.run_hook(|context| {
                hook.after_database_operations(status, table, id, fields, context)
            })?;
        }
        Ok(())
    }

    /// Notes the value of a relation for the hook that waits for it.
    pub(crate) fn update_delayed_hooks(
        &mut self,
        table: &str,
        raw_id: &Value,
        field: &str,
        value: &Value,
    ) {
        for hook in &mut self.delayed_hooks {
            if hook.table == table && php::string(&hook.id) == php::string(raw_id) {
                hook.fields.insert(field, value.clone());
                hook.is_due = true;
            }
        }
    }

    pub(crate) fn run_delayed_hooks(&mut self) -> Result<(), Error> {
        for delayed in std::mem::take(&mut self.delayed_hooks) {
            if !delayed.is_due {
                continue;
            }
            for hook in self.datamap_hooks() {
                let DelayedHook {
                    status,
                    table,
                    id,
                    fields,
                    ..
                } = &delayed;
                self.run_hook(|context| {
                    hook.after_database_operations(status, table, id, fields, context)
                })?;
            }
        }
        Ok(())
    }
}
