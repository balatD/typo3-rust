//! `f:translate`.

use typo3_fluid::error::MISSING_ARGUMENT_EXCEPTION;
use typo3_fluid::view_helper::ArgumentDefinitions;
use typo3_fluid::{Exception, Invocation, ViewHelper};
use typo3_localization::extbase::TypoScriptRequest;
use typo3_localization::{LocaleArgument, domain};
use typo3_php::format::{FormatArguments, sprintf};
use typo3_php::{Array, Value, Warnings};

use super::{arg, class, request, services, string};
use crate::Result;
use crate::context::{Request, extbase_of};

/// The request parts the localization reads (`frontend.typoscript` and the Extbase plugin).
pub(crate) fn typoscript_request<'a>(
    request: Option<&'a Request>,
    plugin_name: &'a str,
) -> Option<TypoScriptRequest<'a>> {
    request.map(|request| TypoScriptRequest {
        setup: request
            .typoscript
            .as_ref()
            .map(|typoscript| &*typoscript.setup),
        plugin_name,
    })
}

/// A localization error as exception.
pub(crate) fn localization_error(error: typo3_localization::Error) -> Exception {
    match error {
        typo3_localization::Error::Exception {
            class,
            code,
            message,
        } => Exception::new(class, message, code),
        typo3_localization::Error::Php(error) => Exception::from(error),
        typo3_localization::Error::Unsupported(what) => crate::unsupported(what),
    }
}

/// `f:translate`.
#[derive(Default)]
pub struct Translate;

impl ViewHelper for Translate {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\TranslateViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg(arguments, "key", "string", "Translation Key")?;
        arg(arguments, "id", "string", "Translation ID. Same as key.")?;
        arg(
            arguments,
            "default",
            "string",
            "If the given locallang key could not be found, this value is used. If this argument is not set, child nodes will be used to render the default",
        )?;
        arg(
            arguments,
            "arguments",
            "array",
            "Arguments to be replaced in the resulting string",
        )?;
        arg(
            arguments,
            "extensionName",
            "string",
            "UpperCamelCased extension key (for example BlogExample)",
        )?;
        arg(
            arguments,
            "domain",
            "string",
            "Translation Domain to be used for the ID/Key. Takes precedence over \"extensionName\". Should also be used over \"extensionName\".",
        )?;
        arg(
            arguments,
            "languageKey",
            "string",
            "Language key (\"da\" for example) or \"en\" to use. Also a Locale object is possible. If empty, use current locale from the request.",
        )
    }

    fn escape_children(&self) -> Option<bool> {
        Some(false)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let services = services(this)?;
        let mut default = this.argument("default");
        if default.is_null() {
            default = this.render_children()?;
        }
        let default = if default.is_null() {
            String::new()
        } else {
            string(&default)?
        };
        let domain_argument = this.argument("domain");
        let mut extension_name = this.argument("extensionName");
        let arguments = match this.argument("arguments") {
            Value::Array(arguments) => Some(arguments),
            _ => None,
        };
        let mut id = this.argument("id");
        if id.is_null() {
            id = this.argument("key");
        }
        let mut id = string(&id)?;
        if id.is_empty() {
            return Err(Exception::new(
                MISSING_ARGUMENT_EXCEPTION,
                "An argument \"key\" or \"id\" has to be provided",
                1351584844,
            ));
        }
        let request = request(this);
        let extbase = extbase_of(&this.rendering_context());
        if domain_argument.to_bool() {
            extension_name = domain_argument;
        } else if !extension_name.to_bool() {
            if let Some(rest) = id.strip_prefix("LLL:EXT:") {
                let name = match rest.find('/') {
                    Some(position) => rest[..position].to_string(),
                    // substr($id, 8, false - 8)
                    None => {
                        let bytes = rest.as_bytes();
                        String::from_utf8_lossy(&bytes[..bytes.len().saturating_sub(8)])
                            .into_owned()
                    }
                };
                extension_name = Value::from(name);
            } else if id.starts_with("LLL:") {
                let parts: Vec<&str> = id.splitn(3, ':').collect();
                extension_name = Value::from(parts.get(1).copied().unwrap_or_default());
                match parts.get(2) {
                    Some(part) => id = (*part).to_string(),
                    None => {
                        return Err(Exception::new(
                            "TypeError",
                            "TYPO3\\CMS\\Extbase\\Utility\\LocalizationUtility::translate(): Argument #1 ($key) must be of type string, null given",
                            0,
                        ));
                    }
                }
            } else if let Some((possible_domain, possible_id)) = id.split_once(':') {
                if domain::is_valid_domain_name(possible_domain)
                    && services
                        .localization
                        .map_domain_to_file_name(possible_domain)
                        != possible_domain
                {
                    extension_name = Value::from(possible_domain);
                    id = possible_id.to_string();
                }
            } else if let Some(extbase) = &extbase {
                extension_name = Value::from(extbase.extension_name.as_str());
            } else if !crate::php::php_empty(&default) {
                return handle_default_value(&default, arguments.as_ref());
            }
        }
        let extension_name = if extension_name.is_null() {
            None
        } else {
            Some(string(&extension_name)?)
        };
        let empty_extension = extension_name.as_deref().is_none_or(crate::php::php_empty);
        if empty_extension && crate::php::php_empty(&default) {
            return Err(Exception::view_helper(
                format!(
                    "ViewHelper f:translate in non-extbase context needs attribute \"domain\" or \"extensionName\" to resolve key=\"{id}\" without path. Either set attribute \"domain\" or \"extensionName\" together with the short key \"yourKey\" to result or (better) use a full LLL reference like key=\"LLL:your_extension.name:yourKey\". Alternatively, you can also define a default value."
                ),
                1639828178,
            ));
        }
        let language_key = this.argument("languageKey");
        let locale = match &language_key {
            Value::Null => services.locale_from_request(request.as_deref()),
            Value::String(key) if key.is_empty() => {
                services.locale_from_request(request.as_deref())
            }
            key => services
                .localization
                .locales
                .create_locale(&string(key)?, None),
        };
        let value = match typo3_localization::extbase::translate(
            &services.localization,
            &id,
            extension_name.as_deref(),
            arguments.as_ref(),
            LocaleArgument::Locale(&locale),
            typoscript_request(
                request.as_deref(),
                extbase.as_ref().map_or("", |extbase| &extbase.plugin_name),
            ),
        ) {
            Ok(value) => value,
            Err(typo3_localization::Error::Exception {
                class: "InvalidArgumentException",
                ..
            }) => None,
            Err(error) => return Err(localization_error(error)),
        };
        match value {
            Some(value) => Ok(Value::from(value)),
            None => handle_default_value(&default, arguments.as_ref()),
        }
    }
}

/// `LocalizationUtility::translate($key, $extensionName, $arguments, null, $request)`.
pub fn translate(
    services: &crate::Services,
    request: Option<&Request>,
    key: &str,
    extension_name: &str,
    plugin_name: &str,
    arguments: Option<&Array>,
) -> Result<Option<String>> {
    let locale = services.locale_from_request(request);
    typo3_localization::extbase::translate(
        &services.localization,
        key,
        Some(extension_name),
        arguments,
        LocaleArgument::Locale(&locale),
        typoscript_request(request, plugin_name),
    )
    .map_err(localization_error)
}

/// `handleDefaultValue()`.
fn handle_default_value(default: &str, arguments: Option<&Array>) -> Result<Value> {
    if let Some(arguments) = arguments.filter(|arguments| !arguments.is_empty()) {
        if !crate::php::array_is_list(arguments) {
            return Err(crate::unsupported(
                "ICU MessageFormat (named arguments of f:translate)",
            ));
        }
        let values: Vec<Value> = arguments.values().cloned().collect();
        let formatted = sprintf(
            default.as_bytes(),
            &values,
            FormatArguments::Array,
            &mut Warnings(&mut Vec::new()),
        )?;
        return Ok(Value::String(formatted));
    }
    Ok(Value::from(default))
}
