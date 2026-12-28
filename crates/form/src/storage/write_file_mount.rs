//! Writing form definitions to a file mount.

use typo3_extbase::{Error, Result};

use super::FileMountStorage;
use crate::data::FormData;

pub(super) fn write(
    _: &FileMountStorage<'_>,
    _: &str,
    _: &FormData,
    _: Option<i64>,
) -> Result<String> {
    Err(Error::unsupported("saving forms in a file mount"))
}

pub(super) fn delete(_: &FileMountStorage<'_>, _: &str) -> Result<()> {
    Err(Error::unsupported("deleting forms in a file mount"))
}

pub(super) fn unique_persistence_identifier(
    _: &FileMountStorage<'_>,
    _: &str,
    _: &str,
) -> Result<String> {
    Err(Error::unsupported("new forms in a file mount"))
}
