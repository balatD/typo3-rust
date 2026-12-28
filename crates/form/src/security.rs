//! `FormDefinitionPersistenceGuard` and `FormDefinitionDataHandlerHook`: only the storage of the forms writes
//! `form_definition`.

use std::cell::RefCell;
use std::rc::Rc;

use typo3_datahandler::log::{action, error as log_error};
use typo3_datahandler::{DataHandlerHook, Error, HookCommand, HookContext, php};
use typo3_php::{Array, Value};

pub const TABLE: &str = "form_definition";
pub const HOOK: &str = "TYPO3\\CMS\\Form\\Hooks\\FormDefinitionDataHandlerHook";

/// `FormDefinitionPersistenceCommand` with the identifier of the record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Create(String),
    Update(i64),
    Delete(i64),
}

struct Grant {
    command: Command,
    /// The sorted fields as JSON, `None` for a deletion. PHP keeps a hash of them.
    fields: Option<Vec<u8>>,
}

/// The writes the storage has announced. It lives as long as the server, so a grant ends with its [`Permit`].
#[derive(Default)]
pub struct FormDefinitionPersistenceGuard(RefCell<Vec<Grant>>);

/// Takes the grant back when the write is over, however it ends.
pub struct Permit<'g> {
    guard: &'g FormDefinitionPersistenceGuard,
    command: Command,
}

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        self.guard.consume(&self.command);
    }
}

fn sorted_json(fields: &Array) -> Result<Vec<u8>, Error> {
    let fields = Value::Array(typo3_php::sort::ksort(fields));
    typo3_php::format::json_encode(&fields, 0).ok_or_else(|| {
        let message = "Malformed UTF-8 characters, possibly incorrectly encoded";
        Error::exception("JsonException", 5, message)
    })
}

impl FormDefinitionPersistenceGuard {
    /// `allowInvocation()`: one write with exactly these fields.
    pub fn allow(&self, command: Command, fields: Option<&Array>) -> Result<Permit<'_>, Error> {
        let fields = fields.map(sorted_json).transpose()?;
        self.0.borrow_mut().push(Grant {
            command: command.clone(),
            fields,
        });
        Ok(Permit {
            guard: self,
            command,
        })
    }

    /// `isInvocationAllowed()` and `consumeInvocation()`.
    fn take(&self, command: &Command, fields: Option<&Array>) -> Result<bool, Error> {
        let fields = fields.map(sorted_json).transpose()?;
        let is_allowed = self
            .0
            .borrow()
            .iter()
            .any(|grant| grant.command == *command && grant.fields == fields);
        if is_allowed {
            self.consume(command);
        }
        Ok(is_allowed)
    }

    fn consume(&self, command: &Command) {
        self.0
            .borrow_mut()
            .retain(|grant| grant.command != *command);
    }
}

/// Refuses what the guard does not know.
pub struct FormDefinitionDataHandlerHook(pub Rc<FormDefinitionPersistenceGuard>);

impl DataHandlerHook for FormDefinitionDataHandlerHook {
    fn pre_process_field_array(
        &self,
        fields: &mut Array,
        table: &str,
        id: &Value,
        context: &mut HookContext,
    ) -> Result<bool, Error> {
        if table != TABLE {
            return Ok(true);
        }
        let name = php::string(id);
        let (command, uid, action) = if php::is_integer_string(&name) {
            let uid = php::int(id);
            (Command::Update(uid), uid, action::UPDATE)
        } else {
            (Command::Create(name), 0, action::INSERT)
        };
        if self.0.take(&command, Some(fields))? {
            return Ok(true);
        }
        let details = "Persisting form definition \"%s\" via DataHandler is denied";
        let data = Array::from_iter([id.clone()]);
        context.log(table, uid, action, log_error::USER_ERROR, details, data, -1);
        Ok(false)
    }

    fn process_command(
        &self,
        command: &HookCommand,
        _value: &mut Value,
        is_processed: &mut bool,
        context: &mut HookContext,
    ) -> Result<(), Error> {
        if command.table != TABLE || command.command != "delete" {
            return Ok(());
        }
        if self.0.take(&Command::Delete(command.id), None)? {
            return Ok(());
        }
        *is_processed = true;
        let details = "Deleting form definition \"%s\" via DataHandler is denied";
        let data = Array::from_iter([command.id]);
        let (action, error) = (action::DELETE, log_error::USER_ERROR);
        context.log(TABLE, command.id, action, error, details, data, -1);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(label: &str) -> Array {
        Array::from_iter([("pid", Value::Int(0)), ("label", Value::from(label))])
    }

    #[test]
    fn a_grant_is_for_one_write_with_the_same_fields() {
        let guard = FormDefinitionPersistenceGuard::default();
        let update = Command::Update(1);
        let _permit = guard.allow(update.clone(), Some(&fields("a"))).unwrap();
        assert!(!guard.take(&update, Some(&fields("b"))).unwrap());
        assert!(!guard.take(&Command::Update(2), Some(&fields("a"))).unwrap());
        let create = Command::Create("1".into());
        assert!(!guard.take(&create, Some(&fields("a"))).unwrap());
        assert!(!guard.take(&Command::Delete(1), None).unwrap());
        let sorted = typo3_php::sort::ksort(&fields("a"));
        assert!(guard.take(&update, Some(&sorted)).unwrap());
        assert!(!guard.take(&update, Some(&fields("a"))).unwrap());
    }

    #[test]
    fn a_grant_ends_with_its_permit() {
        let guard = FormDefinitionPersistenceGuard::default();
        drop(guard.allow(Command::Delete(1), None).unwrap());
        assert!(!guard.take(&Command::Delete(1), None).unwrap());
    }
}
