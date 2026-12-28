//! `Storage`: where form definitions come from. Each storage is a [`StorageAdapter`]; the
//! identifier of a form says which one it belongs to.

mod database;
mod extension;
mod file_mount;
mod key_order;
mod metadata;
mod permission;
mod write_database;
mod write_extension;
mod write_file_mount;
mod yaml;

pub(crate) use database::is_integer;
pub use database::{DatabaseStorage, TABLE};
pub use extension::ExtensionStorage;
pub use file_mount::FileMountStorage;
pub use key_order::{protect, restore};
pub use metadata::extract as extract_metadata;
pub use permission::DatabasePermissionChecker;

use typo3_extbase::{Error, Result};
use typo3_fluid_typo3::context::Request;
use typo3_php::{Array, Value};

use crate::array::isset;
use crate::class;
use crate::data::{FormData, FormMetadata, SearchCriteria};

pub const FORM_DEFINITION_FILE_EXTENSION: &str = ".form.yaml";

/// `StorageAdapterInterface`.
pub trait StorageAdapter {
    fn type_identifier(&self) -> &str;
    /// The key of a label, as are the descriptions.
    fn label(&self) -> &str;
    fn description(&self) -> &str;
    fn icon_identifier(&self) -> &str;
    /// Storages with a higher priority are asked first.
    fn priority(&self) -> i64;
    fn supports(&self, identifier: &str) -> bool;
    fn form_manager_options(&self) -> Result<Array>;
    fn is_accessible(&self) -> Result<bool>;
    /// The permissions of the backend user count unless `request` is one of the frontend.
    fn read(&self, identifier: &str, request: Option<&Request>) -> Result<FormData>;
    /// The identifier of the stored form.
    fn write(
        &self,
        identifier: &str,
        data: &FormData,
        storage_location: Option<i64>,
    ) -> Result<String>;
    fn delete(&self, identifier: &str) -> Result<()>;
    fn exists(&self, identifier: &str) -> Result<bool>;
    fn exists_by_form_identifier(&self, form_identifier: &str) -> Result<bool>;
    fn find_all(&self, criteria: &SearchCriteria) -> Result<Vec<FormMetadata>>;
    fn unique_persistence_identifier(
        &self,
        form_identifier: &str,
        storage_location: &str,
    ) -> Result<String>;
    fn is_allowed_storage_location(&self, location: &str) -> Result<bool>;
    fn is_allowed_persistence_identifier(&self, identifier: &str) -> Result<bool>;
}

/// `PersistenceManagerException`.
pub fn persistence_error(code: i64, message: impl Into<String>) -> Error {
    Error::new(
        class!("Mvc\\Persistence\\Exception\\PersistenceManagerException"),
        code,
        message,
    )
}

pub(crate) fn no_such_file(code: i64, identifier: &str) -> Error {
    Error::new(
        class!("Mvc\\Configuration\\Exception\\NoSuchFileException"),
        code,
        format!("YAML file \"{identifier}\" could not be loaded"),
    )
}

/// The message of an exception `catch (\Exception)` catches; everything else is an error.
pub(crate) fn caught(error: Error) -> Result<String> {
    match error {
        Error::Exception(exception) if !typo3_extbase::is_php_error(&exception.class) => {
            Ok(exception.message)
        }
        error => Err(error),
    }
}

pub fn has_valid_file_extension(identifier: &str) -> bool {
    identifier.ends_with(FORM_DEFINITION_FILE_EXTENSION)
}

/// `AbstractFileStorageAdapter::getUniquePersistenceIdentifier()`: a file that does not exist yet.
fn unique_file(
    storage: &dyn StorageAdapter,
    form_identifier: &str,
    location: &str,
    now: i64,
) -> Result<String> {
    let location = location.trim_end_matches('/');
    let numbers = (1..100).chain([now]).map(|number| format!("_{number}"));
    for number in std::iter::once(String::new()).chain(numbers) {
        let file = format!("{location}/{form_identifier}{number}{FORM_DEFINITION_FILE_EXTENSION}");
        if !storage.exists(&file)? {
            return Ok(file);
        }
    }
    Err(Error::new(
        class!("Mvc\\Persistence\\Exception\\NoUniquePersistenceIdentifierException"),
        1764879439,
        format!(
            "Could not find a unique persistence identifier for form identifier \"{form_identifier}\" after 100 attempts"
        ),
    ))
}

/// `pathinfo($identifier, PATHINFO_EXTENSION) === 'yaml'`.
fn is_yaml(identifier: &str) -> bool {
    let name = typo3_php::standard::basename(identifier);
    name.rsplit_once('.')
        .is_some_and(|(_, extension)| extension == "yaml")
}

/// `pathinfo($identifier, PATHINFO_DIRNAME)` with one slash at the end.
fn directory(identifier: &str) -> String {
    let directory = typo3_php::standard::dirname(identifier);
    format!("{}/", directory.trim_end_matches('/'))
}

/// `generateErrorsIfFormDefinitionIsInvalidOrHasInvalidFileExtension()`.
fn check_definition(definition: &Array, identifier: &str) -> Result<()> {
    let has_identifier = isset(definition, "identifier").is_some_and(Value::to_bool);
    let r#type = match isset(definition, "type") {
        None => "",
        Some(Value::String(name)) => std::str::from_utf8(name).unwrap_or_default(),
        Some(_) if !has_identifier => "",
        Some(_) => {
            return Err(Error::new(
                typo3_php::Error::TYPE_ERROR,
                0,
                "trim(): Argument #1 ($string) must be of type string",
            ));
        }
    };
    let is_form = has_identifier && typo3_fluid_typo3::php::php_trim(r#type) == "Form";
    if is_form && has_valid_file_extension(identifier) {
        return Ok(());
    }
    Err(persistence_error(
        1531160649,
        format!("Form definition \"{identifier}\" does not end with \".form.yaml\"."),
    ))
}

/// `looksLikeAFormDefinition()`.
fn is_form(form: &FormMetadata) -> bool {
    !typo3_fluid_typo3::php::php_empty(&form.identifier)
        && typo3_fluid_typo3::php::php_trim(&form.r#type) == "Form"
}

/// `matchesCriteria()`.
fn matches(form: &FormMetadata, criteria: &SearchCriteria) -> bool {
    let Some(term) = criteria.term() else {
        return true;
    };
    let texts = [
        &form.name,
        &form.identifier,
        &form.prototype_name,
        form.persistence_identifier.as_deref().unwrap_or_default(),
    ];
    let texts = texts.join(" ").to_ascii_lowercase();
    texts.contains(&term.to_ascii_lowercase())
}

/// `['allowedStorageLocations' => [['label' => …, 'value' => …], …]]`.
fn storage_locations(names: &[&str], locations: Vec<[String; 2]>) -> Array {
    let locations: Array = locations
        .into_iter()
        .map(|values| {
            let entry = names.iter().copied().zip(values);
            Value::Array(entry.collect())
        })
        .collect();
    [("allowedStorageLocations", locations)]
        .into_iter()
        .collect()
}
