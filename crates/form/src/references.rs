//! `DatabaseService::getReferencesByPersistenceIdentifier()`: what refers to a form.

use typo3_authentication::row_to_array;
use typo3_database::{QueryBuilder, Restrictions};
use typo3_extbase::{Error, Extbase, Result};
use typo3_fluid_typo3::php::to_int;
use typo3_php::Array;
use typo3_resource::class as fal_class;
use typo3_resource::factory::{FileOrFolder, retrieve_file_or_folder_object};

use crate::storage::is_integer;

/// The rows of `sys_refindex`. A form that no file has any more is looked up by its name.
pub(crate) fn references_to(extbase: &Extbase, identifier: &str) -> Result<Vec<Array>> {
    if typo3_fluid_typo3::php::php_empty(identifier) {
        return Err(Error::new(
            "InvalidArgumentException",
            1472238493,
            "$persistenceIdentifier must not be empty.",
        ));
    }
    let services = extbase.services();
    let file = if identifier.starts_with("EXT:") || is_integer(identifier) {
        None
    } else {
        let files = services.files()?;
        match retrieve_file_or_folder_object(&files.fal(), identifier) {
            Ok(Some(FileOrFolder::File(file))) => Some(file.uid()),
            Ok(_) => None,
            Err(error) if error.is(fal_class::RESOURCE_DOES_NOT_EXIST) => None,
            Err(error) => return Err(error.into()),
        }
    };
    let (connection, tca) = (services.connection(), services.tca());
    let restrictions = Restrictions::default_container(services.globals().sim_access_time);
    let mut query = QueryBuilder::new(&connection, &tca, restrictions);
    let key = query.create_named_parameter("formPersistenceIdentifier");
    let mut targets = Vec::new();
    if file.is_none() {
        let string = query.create_named_parameter(identifier);
        targets.push(query.expr().eq("ref_string", string));
    }
    if let Some(uid) = file.or_else(|| is_integer(identifier).then(|| to_int(&identifier.into()))) {
        let uid = query.create_named_parameter(uid);
        targets.push(query.expr().eq("ref_uid", uid));
    }
    let expr = query.expr();
    let condition = expr.and(vec![expr.eq("softref_key", key), expr.or(targets)]);
    query
        .select(&["*"])
        .from("sys_refindex", None)
        .and_where(condition);
    Ok(query.fetch_all()?.iter().map(row_to_array).collect())
}
