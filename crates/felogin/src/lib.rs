//! `typo3/cms-felogin`: the plugin "Login" with its password recovery. Templates, labels,
//! TypoScript, the FlexForm and the TCA come from the files of the extension.
//!
//! What belongs to the authentication itself is not here: the request token, the sessions, the rate
//! limit of logins and the listener that takes the storage pages from the request token
//! (`ProcessRequestTokenListener`) are part of `typo3-authentication`.

pub mod event;
mod login;
mod recovery;
mod redirect;
mod repository;

use typo3_extbase::mvc::ActionContext;
use typo3_extbase::{Error, Extension, Result};
use typo3_fluid_typo3::context::Request;
use typo3_fluid_typo3::php::{to_int, value_to_string};
use typo3_page::PageRepository;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

/// Prefixes a class with the namespace of the extension.
macro_rules! class {
    ($name:literal) => {
        concat!("TYPO3\\CMS\\FrontendLogin\\", $name)
    };
}
use class;

/// The classes of the extension.
pub fn extension() -> Extension {
    Extension::new("felogin")
        .controller(login::LoginController)
        .controller(recovery::PasswordRecoveryController)
}

/// `(string)($array[...$path] ?? '')`.
fn text(array: &Array, path: &[&str]) -> Result<String> {
    Ok(array.at(path).map_or(Ok(String::new()), value_to_string)?)
}

/// `(int)($array[$name] ?? 0)`.
fn int(array: &Array, name: &str) -> i64 {
    array.at(&[name]).map_or(0, to_int)
}

/// `$request->getParsedBody()[$name] ?? $request->getQueryParams()[$name] ?? null`.
fn parameter(request: &Request, name: &str) -> Option<Value> {
    let get = |array: &Array| array.at(&[name]).filter(|value| !value.is_null()).cloned();
    let body = request.parsed_body.as_ref().and_then(get);
    body.or_else(|| get(&request.query_params))
}

fn is_logged_in(context: &ActionContext) -> bool {
    context.extbase.services().frontend_user_id() > 0
}

/// The pages users have to be stored on; empty for all pages.
fn storage_page_ids(context: &ActionContext) -> Result<Vec<i64>> {
    let services = context.extbase.services();
    let check = services
        .configuration_variables()
        .at(&["FE", "checkFeUserPid"])
        .is_some_and(Value::to_bool);
    if !check {
        return Ok(Vec::new());
    }
    let pages: Vec<i64> = text(&context.settings, &["pages"])?
        .split(',')
        .filter(|page| !typo3_fluid_typo3::php::php_trim(page).is_empty())
        .map(|page| to_int(&page.into()))
        .collect();
    let (connection, tca) = (services.connection(), services.tca());
    let repository = PageRepository::new(&connection, &tca, services.context(), services.globals());
    let pages = repository
        .get_page_ids_recursive(&pages, int(&context.settings, "recursive"))
        .map_err(|error| Error::new("Exception", error.code as i64, error.message))?;
    Ok(pages.into_values().collect())
}
