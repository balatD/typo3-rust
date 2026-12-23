//! `LocalizationUtility::translate()` with the request of the host.

use typo3_localization::LocaleArgument;
use typo3_localization::extbase::{TypoScriptRequest, translate as translate_label};
use typo3_php::Array;

use crate::{Extbase, Result};

/// `LocalizationUtility::translate($key, $extensionName, $arguments)`.
pub(crate) fn translate(
    extbase: &Extbase,
    key: &str,
    extension_name: &str,
    arguments: &Array,
) -> Result<Option<String>> {
    let factory = extbase.services().fluid();
    let services = factory.services();
    let request = extbase.services().request();
    let typoscript = TypoScriptRequest {
        setup: request.typoscript.as_ref().map(|t| &*t.setup),
        plugin_name: "",
    };
    Ok(translate_label(
        &services.localization,
        key,
        Some(extension_name),
        Some(arguments),
        LocaleArgument::Locale(&services.locale_from_request(Some(&request))),
        Some(typoscript),
    )?)
}

/// `AbstractValidator::translateErrorMessage()`: a message that is no label reference is taken as
/// it is.
pub(crate) fn translate_error_message(
    extbase: &Extbase,
    key: &str,
    extension_name: &str,
    arguments: &Array,
) -> Result<String> {
    let factory = extbase.services().fluid();
    if extension_name.is_empty() && !factory.services().localization.is_label_reference(key) {
        return Ok(key.to_owned());
    }
    Ok(translate(extbase, key, extension_name, arguments)?.unwrap_or_else(|| key.to_owned()))
}
