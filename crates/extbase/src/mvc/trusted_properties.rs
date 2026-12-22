//! The calls of `MvcPropertyMappingConfigurationService`, which belongs to the property mapping.

use indexmap::IndexMap;

use super::{Argument, Request};
use crate::{Error, Extbase, Result};

/// `generateTrustedPropertiesToken()`.
pub(crate) fn token(extbase: &Extbase, field_names: &[String], prefix: &str) -> Result<String> {
    let _ = (extbase, field_names, prefix);
    Err(Error::unsupported(
        "the trusted properties of Extbase forms",
    ))
}

/// `initializePropertyMappingConfigurationFromRequest()`.
pub(super) fn initialize(
    extbase: &Extbase,
    request: &Request,
    arguments: &mut IndexMap<String, Argument>,
) -> Result<()> {
    let _ = (extbase, arguments);
    match request.internal_argument("__trustedProperties") {
        Some(typo3_php::Value::String(_)) => Err(Error::unsupported(
            "the trusted properties of Extbase forms",
        )),
        _ => Ok(()),
    }
}
