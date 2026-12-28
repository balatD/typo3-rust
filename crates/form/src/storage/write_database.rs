//! Writing form definitions to the database.

use typo3_extbase::{Error, Result};

use super::DatabaseStorage;
use crate::data::FormData;

pub(super) fn write(
    _: &DatabaseStorage<'_>,
    _: &str,
    _: &FormData,
    _: Option<i64>,
) -> Result<String> {
    Err(Error::unsupported("saving forms in the database"))
}

pub(super) fn delete(_: &DatabaseStorage<'_>, _: &str) -> Result<()> {
    Err(Error::unsupported("deleting forms in the database"))
}

pub(super) fn unique_persistence_identifier(
    _: &DatabaseStorage<'_>,
    _: &str,
    _: &str,
) -> Result<String> {
    Err(Error::unsupported("new forms in the database"))
}
