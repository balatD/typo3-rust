//! Only the storages of the forms write form definitions: `FormDefinitionPersistenceGuard` and
//! `FormDefinitionDataHandlerHook` for the records, `Slot\FilePersistenceSlot` for the files.

use std::cell::RefCell;
use std::rc::Rc;

use typo3_datahandler::log::{action, error as log_error};
use typo3_datahandler::{DataHandlerHook, Error, HookCommand, HookContext, php};
use typo3_extbase::{CoreServices, Extension, Result};
use typo3_php::{Array, Value};
use typo3_resource::event::{
    BeforeFileAddedEvent, BeforeFileContentsSetEvent, BeforeFileCreatedEvent, BeforeFileMovedEvent,
    BeforeFileRenamedEvent, BeforeFileReplacedEvent,
};
use typo3_resource::{AnyFile, Folder, folder_role};

use crate::storage::{FORM_DEFINITION_FILE_EXTENSION, TABLE};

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

fn sorted_json(fields: &Array) -> std::result::Result<Vec<u8>, Error> {
    let fields = Value::Array(typo3_php::sort::ksort(fields));
    typo3_php::format::json_encode(&fields, 0).ok_or_else(|| {
        let message = "Malformed UTF-8 characters, possibly incorrectly encoded";
        Error::exception("JsonException", 5, message)
    })
}

impl FormDefinitionPersistenceGuard {
    /// `allowInvocation()`: one write with exactly these fields.
    pub fn allow(
        &self,
        command: Command,
        fields: Option<&Array>,
    ) -> std::result::Result<Permit<'_>, Error> {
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
    fn take(&self, command: &Command, fields: Option<&Array>) -> std::result::Result<bool, Error> {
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
    ) -> std::result::Result<bool, Error> {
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
    ) -> std::result::Result<(), Error> {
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

/// The commands of `FilePersistenceSlot` with the contents, where they count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileCommand {
    Add(Vec<u8>),
    Create,
    Move,
    Rename,
    Replace,
    SetContents(Vec<u8>),
}

/// The changes of files the storage has announced, by combined identifier.
#[derive(Default)]
pub struct FilePersistenceSlot(RefCell<Vec<(FileCommand, String)>>);

/// Takes the grant back when the change is over, however it ends.
pub struct FilePermit<'s> {
    slot: &'s FilePersistenceSlot,
    grant: (FileCommand, String),
}

impl Drop for FilePermit<'_> {
    fn drop(&mut self) {
        self.slot.take(&self.grant);
    }
}

/// `isFormDefinition()`.
fn is_form_definition(identifier: &str) -> bool {
    typo3_php::string::mb_strtolower(identifier.as_bytes())
        .ends_with(FORM_DEFINITION_FILE_EXTENSION.as_bytes())
}

impl FilePersistenceSlot {
    /// `allowInvocation()`: one change of this file.
    pub fn allow(&self, command: FileCommand, identifier: &str) -> FilePermit<'_> {
        let grant = (command, identifier.to_owned());
        self.0.borrow_mut().push(grant.clone());
        FilePermit { slot: self, grant }
    }

    fn take(&self, grant: &(FileCommand, String)) -> bool {
        let mut grants = self.0.borrow_mut();
        let index = grants.iter().position(|known| known == grant);
        index.map(|index| grants.remove(index)).is_some()
    }

    /// `assertFileName()`.
    fn check(&self, command: FileCommand, identifier: String) -> Result<()> {
        if !is_form_definition(&identifier) {
            return Ok(());
        }
        let grant = (command, identifier);
        if self.take(&grant) {
            return Ok(());
        }
        Err(typo3_extbase::Error::new(
            typo3_resource::class::FORM_DEFINITION_PERSISTENCE,
            1530281202,
            format!("Persisting form definition \"{}\" is denied", grant.1),
        ))
    }
}

impl FilePersistenceSlot {
    /// `onPreFileMove()`: a file that was a form before may move, and any file into a recycler.
    fn check_move(&self, source: &str, target: String, into_recycler: bool) -> Result<()> {
        if into_recycler || is_form_definition(source) && is_form_definition(&target) {
            return Ok(());
        }
        self.check(FileCommand::Move, target)
    }
}

fn in_folder(folder: &Folder, name: &str) -> String {
    format!("{}:{}{name}", folder.storage().uid(), folder.identifier())
}

/// A name in the folder of a file.
fn beside(file: &AnyFile, name: &str) -> Result<String> {
    let storage = file.storage();
    let folder = storage.folder_identifier_from_file_identifier(&file.identifier())?;
    Ok(format!("{}:{folder}{name}", storage.uid()))
}

/// `isRecycleFolder()`; a mount is none, whatever its name.
fn is_recycler(folder: &Folder) -> bool {
    let storage = folder.storage();
    let role = storage.driver().role(folder.identifier());
    role.as_deref() == Some(folder_role::RECYCLER) && !storage.is_file_mount_folder(folder)
}

/// Refuses the changes of files the slot does not know.
pub(crate) fn listen_to_files(extension: Extension, slot: &Rc<FilePersistenceSlot>) -> Extension {
    fn listener<E>(
        slot: &Rc<FilePersistenceSlot>,
        check: impl Fn(&FilePersistenceSlot, &E) -> Result<()> + 'static,
    ) -> impl Fn(&mut E, &CoreServices) -> Result<()> + 'static {
        let slot = slot.clone();
        move |event, _| check(&slot, event)
    }
    let add = |slot: &FilePersistenceSlot, event: &BeforeFileAddedEvent| {
        let identifier = in_folder(&event.target_folder, &event.file_name);
        if !is_form_definition(&identifier) {
            return Ok(());
        }
        let content = std::fs::read(&event.source_file_path).unwrap_or_default();
        slot.check(FileCommand::Add(content), identifier)
    };
    let create = |slot: &FilePersistenceSlot, event: &BeforeFileCreatedEvent| {
        slot.check(
            FileCommand::Create,
            in_folder(&event.folder, &event.file_name),
        )
    };
    let rename = |slot: &FilePersistenceSlot, event: &BeforeFileRenamedEvent| {
        slot.check(
            FileCommand::Rename,
            beside(&event.file, &event.target_file_name)?,
        )
    };
    let replace = |slot: &FilePersistenceSlot, event: &BeforeFileReplacedEvent| {
        slot.check(
            FileCommand::Replace,
            beside(&event.file, &event.file.name())?,
        )
    };
    let r#move = |slot: &FilePersistenceSlot, event: &BeforeFileMovedEvent| {
        slot.check_move(
            &event.file.identifier(),
            in_folder(&event.folder, &event.target_file_name),
            is_recycler(&event.folder),
        )
    };
    let contents = |slot: &FilePersistenceSlot, event: &BeforeFileContentsSetEvent| {
        let command = FileCommand::SetContents(event.content.clone());
        slot.check(command, beside(&event.file, &event.file.name())?)
    };
    extension
        .listen_to_core(listener(slot, create))
        .listen_to_core(listener(slot, add))
        .listen_to_core(listener(slot, rename))
        .listen_to_core(listener(slot, replace))
        .listen_to_core(listener(slot, r#move))
        .listen_to_core(listener(slot, contents))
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

    #[test]
    fn a_file_does_not_become_a_form_by_moving() {
        let slot = FilePersistenceSlot::default();
        let moved = |source, target: &str, into_recycler| {
            slot.check_move(source, target.to_owned(), into_recycler)
                .is_ok()
        };
        assert!(moved("/a.form.yaml", "1:/b/a.form.yaml", false));
        assert!(moved("/a.yaml", "1:/b/a.yaml", false));
        assert!(!moved("/a.yaml", "1:/b/a.form.yaml", false));
        assert!(moved("/a.yaml", "1:/_recycler_/a.form.yaml", true));
        let _permit = slot.allow(FileCommand::Move, "1:/b/a.form.yaml");
        assert!(moved("/a.yaml", "1:/b/a.form.yaml", false));
        assert!(!moved("/a.yaml", "1:/b/a.form.yaml", false));
    }

    #[test]
    fn a_change_of_a_file_is_allowed_once_with_the_same_contents() {
        let slot = FilePersistenceSlot::default();
        let file = "1:/a.form.yaml";
        let check = |command| slot.check(command, file.to_owned()).is_ok();
        let permit = slot.allow(FileCommand::SetContents(b"a".to_vec()), file);
        assert!(!check(FileCommand::SetContents(b"b".to_vec())));
        assert!(!check(FileCommand::Add(b"a".to_vec())));
        assert!(check(FileCommand::SetContents(b"a".to_vec())));
        assert!(!check(FileCommand::SetContents(b"a".to_vec())));
        drop(permit);
        drop(slot.allow(FileCommand::Create, file));
        assert!(!check(FileCommand::Create));
    }
}
