//! Writing form definitions to an extension.

use typo3_extbase::{Error, Result};

use super::ExtensionStorage;
use crate::data::FormData;

pub(super) fn write(
    _: &ExtensionStorage<'_>,
    _: &str,
    _: &FormData,
    _: Option<i64>,
) -> Result<String> {
    Err(Error::unsupported("saving forms in an extension"))
}

pub(super) fn delete(_: &ExtensionStorage<'_>, _: &str) -> Result<()> {
    Err(Error::unsupported("deleting forms in an extension"))
}

pub(super) fn unique_persistence_identifier(
    _: &ExtensionStorage<'_>,
    _: &str,
    _: &str,
) -> Result<String> {
    Err(Error::unsupported("new forms in an extension"))
}
