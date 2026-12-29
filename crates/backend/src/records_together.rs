//! Extensions such as b13/container keep records together in hooks of the command map. Without their
//! Rust code a command would leave the records behind that belong to another, so it is refused. The
//! column in which a record names the other one is enough to know, also when no hook was found.

use std::rc::Rc;

use serde_json::Value as Json;
use typo3_datahandler::log::{action, error};
use typo3_datahandler::{DataHandlerHook, Error, HookContext, State};
use typo3_extbase::Registry;
use typo3_php::{Array, Key, Value};

/// A column in which a record names the one it belongs to.
struct Holder {
    extension: String,
    table: String,
    column: String,
}

struct Guard(Vec<Holder>);

/// In every refusal.
const REASON: &str = "which keeps them together, has no Rust code.";

/// Whether the guard has refused a command of this run.
pub(crate) fn has_refused(state: &State) -> bool {
    state.error_log.iter().any(|error| error.contains(REASON))
}

/// The guard for the extensions of a snapshot, `None` when it has nothing to do. An extension keeps its
/// records together itself when its hooks for commands are Rust code. One whose hooks are not known
/// does when it has any Rust code.
pub(crate) fn guard(environment: &Json, registry: &Registry) -> Option<Rc<dyn DataHandlerHook>> {
    let registrations = crate::snapshot::uncalled(environment).unwrap_or_default();
    let mut holders = Vec::new();
    for (extension, columns) in crate::snapshot::holders(environment) {
        let hooks = registrations.iter().filter(|entry| entry.may_hold());
        let mut hooks = hooks
            .filter(|entry| entry.extension == extension)
            .peekable();
        let has_code = match hooks.peek() {
            Some(_) => hooks.all(|hook| registry.data_handler_hook(&hook.class).is_some()),
            None => registry.extension_keys().contains(&extension),
        };
        if !has_code {
            holders.extend(columns.into_iter().map(|(table, column)| Holder {
                extension: extension.clone(),
                table,
                column,
            }));
        }
    }
    (!holders.is_empty()).then(|| Rc::new(Guard(holders)) as Rc<dyn DataHandlerHook>)
}

impl DataHandlerHook for Guard {
    fn before_cmdmap(&self, context: &mut HookContext) -> Result<(), Error> {
        for holder in &self.0 {
            let Some(records) = commands(context.state, &holder.table).cloned() else {
                continue;
            };
            for (uid, record_commands) in records.iter() {
                let uid = int(&uid.to_value());
                let Value::Array(record_commands) = record_commands else {
                    continue;
                };
                for (command, value) in record_commands.iter() {
                    let command = typo3_datahandler::php::key_string(command);
                    let Some(reason) = holder.refusal(context, uid, &command, value)? else {
                        continue;
                    };
                    let (verb, kind) = match command.as_str() {
                        "copy" => ("copied", action::INSERT),
                        "move" => ("moved", action::MOVE),
                        "delete" => ("deleted", action::DELETE),
                        "discard" => ("discarded", action::DISCARD),
                        "undelete" => ("restored", action::INSERT),
                        _ => ("translated", action::LOCALIZE),
                    };
                    let extension = &holder.extension;
                    let message = format!(
                        "Not {verb}: {reason}, and the extension {extension}, {REASON}{}",
                        match command.as_str() {
                            "delete" | "discard" => " Delete those first.",
                            "undelete" => " Restore those first.",
                            _ => "",
                        }
                    );
                    let table = &holder.table;
                    context.log(
                        table,
                        uid,
                        kind,
                        error::USER_ERROR,
                        &message,
                        Array::new(),
                        -1,
                    );
                    remove(context.state, table, uid, &command);
                }
            }
        }
        Ok(())
    }
}

impl Holder {
    /// Why the command would tear records apart.
    fn refusal(
        &self,
        context: &HookContext,
        uid: i64,
        command: &str,
        value: &Value,
    ) -> Result<Option<String>, Error> {
        let is_deleted = match command {
            "copy" | "move" | "localize" | "copyToLanguage" | "delete" | "discard" => false,
            "undelete" => true,
            _ => return Ok(None),
        };
        // Those the same command takes along
        let is_alone = !matches!(command, "delete" | "discard" | "undelete");
        let count = self.children(context, uid, is_deleted)?.into_iter();
        let count = count
            .filter(|child| is_alone || !has_command(context.state, &self.table, *child, command))
            .count();
        match count {
            0 => {}
            1 => return Ok(Some("1 other record belongs to this one".into())),
            count => return Ok(Some(format!("{count} other records belong to this one"))),
        }
        if !is_alone {
            return Ok(None);
        }
        if let Some(parent) = self.parent(context, uid)? {
            return Ok(Some(format!("this record belongs to the record {parent}")));
        }
        let target = match value {
            Value::Array(paste) => paste.get(&Key::from("target")).map_or(0, int),
            value => int(value),
        };
        if matches!(command, "copy" | "move")
            && target < 0
            && let Some(parent) = self.parent(context, -target)?
        {
            let reason = format!("the record before the new place belongs to the record {parent}");
            return Ok(Some(reason));
        }
        Ok(None)
    }

    fn parent(&self, context: &HookContext, uid: i64) -> Result<Option<i64>, Error> {
        let connection = context.connection;
        let quote = |name: &str| connection.quote_identifier(name);
        let (table, column) = (quote(&self.table), quote(&self.column));
        let sql = format!("SELECT {column} AS parent FROM {table} WHERE uid = :uid");
        let rows = connection.fetch_all(&sql, &[(":uid".into(), uid.into())])?;
        let parent = rows.first().map_or(0, |row| row["parent"].as_int());
        Ok((parent > 0).then_some(parent))
    }

    /// The records that belong to this one. Those of a translation name the original record.
    fn children(
        &self,
        context: &HookContext,
        uid: i64,
        is_deleted: bool,
    ) -> Result<Vec<i64>, Error> {
        let connection = context.connection;
        let quote = |name: &str| connection.quote_identifier(name);
        let (table, column) = (quote(&self.table), quote(&self.column));
        let mut condition = format!("child.{column} = :uid");
        let language = context.tca.language_field(&self.table);
        let original = context.tca.trans_orig_pointer_field(&self.table);
        if let (Some(language), Some(original)) = (language, original) {
            let (language, original) = (quote(&language), quote(&original));
            condition = format!(
                "({condition} OR EXISTS (SELECT 1 FROM {table} holder WHERE holder.uid = :uid \
                 AND holder.{original} > 0 AND holder.{original} = child.{column} \
                 AND holder.{language} = child.{language}))"
            );
        }
        match context.tca.soft_delete_field(&self.table) {
            Some(field) => {
                let deleted = i64::from(is_deleted);
                condition += &format!(" AND child.{} = {deleted}", quote(&field));
            }
            None if is_deleted => return Ok(Vec::new()),
            None => {}
        }
        let sql = format!("SELECT child.uid FROM {table} child WHERE {condition}");
        let rows = connection.fetch_all(&sql, &[(":uid".into(), uid.into())])?;
        Ok(rows.iter().map(|row| row["uid"].as_int()).collect())
    }
}

fn int(value: &Value) -> i64 {
    typo3_authentication::php::to_int(value)
}

fn commands<'s>(state: &'s State, table: &str) -> Option<&'s Array> {
    match state.cmdmap.get(&Key::from(table)) {
        Some(Value::Array(records)) => Some(records),
        _ => None,
    }
}

fn has_command(state: &State, table: &str, uid: i64, command: &str) -> bool {
    let record = commands(state, table).and_then(|records| records.get(&Key::from(uid)));
    matches!(record, Some(Value::Array(record)) if record.contains_key(&Key::from(command)))
}

fn remove(state: &mut State, table: &str, uid: i64, command: &str) {
    if let Some(Value::Array(records)) = state.cmdmap.get_mut(&Key::from(table))
        && let Some(Value::Array(record)) = records.get_mut(&Key::from(uid))
    {
        record.remove(&Key::from(command));
    }
}
