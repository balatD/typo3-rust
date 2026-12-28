//! FormEngine of `typo3/cms-backend`: the `FormDataCompiler` with the data providers of the
//! `tcaDatabaseRecord` group ([`data`]) and the rendering with the `NodeFactory`, containers and
//! elements ([`render`]), whose results the `FormResultHandler` hands to the page renderer
//! ([`result`]).
//!
//! The result array of upstream (`$result` of the data providers, `$this->data` of the nodes)
//! stays a PHP array here; the objects it holds upstream (request, site, schema collection, full
//! TCA) are explicit: the request and the TCA come from the [`FormEngine`], the site is a field
//! of [`FormData`].

pub(crate) mod data;
pub(crate) mod inline;
pub(crate) mod render;
pub(crate) mod result;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::authentication::BackendUser;
use crate::page_context::BackendSite;
use crate::php::{to_int, to_string};
use crate::shell::Shell;

/// The request scope of FormEngine: the shell of the request (labels, URIs, icons, the page
/// renderer) and the helpers of `BackendUtility` with their runtime caches.
pub(crate) struct FormEngine<'h, 's, 'a> {
    pub shell: &'h Shell<'s, 'a>,
    pub utility: typo3_backend_utility::Context<'h>,
    tca: RefCell<HashMap<String, Option<Array>>>,
    /// The tables of the site configuration, which only its forms know (`SiteTcaConfiguration`).
    site_tca: Option<&'h typo3_core::Tca>,
    /// How often `CodeEditor::registerConfiguration()` ran: the addon registry is a singleton
    /// each code editor element registers the addons with again.
    pub code_editor_registrations: std::cell::Cell<usize>,
    /// The `RteHtmlParser` of the request (a shared service upstream).
    pub rte_parser: RefCell<Option<typo3_html::RteHtmlParser>>,
    /// The FAL of the request (`ResourceFactory` and the processed files), created on first use.
    fal: std::cell::OnceCell<crate::fal::BackendFal<'h>>,
    /// The classes extensions register for render types, read on first use.
    node_types: std::cell::OnceCell<render::NodeTypes>,
}

impl<'h, 's, 'a> FormEngine<'h, 's, 'a> {
    pub fn new(shell: &'h Shell<'s, 'a>) -> Self {
        Self {
            shell,
            utility: shell.utility(),
            tca: RefCell::new(HashMap::new()),
            site_tca: None,
            code_editor_registrations: std::cell::Cell::new(0),
            rte_parser: RefCell::new(None),
            fal: std::cell::OnceCell::new(),
            node_types: std::cell::OnceCell::new(),
        }
    }

    /// FormEngine with the tables of the site configuration.
    pub fn for_sites(shell: &'h Shell<'s, 'a>) -> Result<Self, Error> {
        let site_tca = &shell.scope.backend.configuration.site_tca;
        if !site_tca.has("site") {
            return Err(Error::unsupported(
                "site configurations of a snapshot without `siteTca`, which has to be written again",
            ));
        }
        let engine = Self {
            site_tca: Some(site_tca),
            ..Self::new(shell)
        };
        engine.utility.add_schemas(site_tca);
        Ok(engine)
    }

    /// The TCA a table is defined in.
    fn tca_of(&self, table: &str) -> &typo3_core::Tca {
        self.site_tca
            .filter(|tca| tca.has(table))
            .unwrap_or(&self.shell.scope.instance.tca)
    }

    /// `IconFactory::getIconForRecord()` with the schema of the form.
    pub fn record_icon(
        &self,
        table: &str,
        row: &Array,
    ) -> Result<Rc<typo3_fluid_typo3::icon::Icon>, Error> {
        self.shell
            .scope
            .backend
            .icon_factory
            .get_icon_for_record_of(
                self.tca_of(table),
                table,
                row,
                typo3_fluid_typo3::icon::IconSize::Small,
            )
            .map_err(crate::view::fluid_error)
    }

    /// The FAL of the request.
    pub fn fal(&self) -> Result<&crate::fal::BackendFal<'h>, Error> {
        if let Some(fal) = self.fal.get() {
            return Ok(fal);
        }
        let fal = crate::fal::fal(self.shell)?;
        Ok(self.fal.get_or_init(|| fal))
    }

    /// `$GLOBALS['TCA'][$table]` as PHP array.
    pub fn tca(&self, table: &str) -> Option<Array> {
        if let Some(cached) = self.tca.borrow().get(table) {
            return cached.clone();
        }
        let definition = self
            .tca_of(table)
            .table(table)
            .map(typo3_backend_utility::php::json_to_php)
            .and_then(|value| match value {
                Value::Array(array) => Some(array),
                _ => None,
            });
        self.tca
            .borrow_mut()
            .insert(table.to_string(), definition.clone());
        definition
    }

    /// Adds a table that only exists for a form.
    pub fn define_table(&self, table: &str, tca: Array) {
        self.tca.borrow_mut().insert(table.to_string(), Some(tca));
    }

    /// Whether the TCA has the table (`TcaSchemaFactory::has()`).
    pub fn has_table(&self, table: &str) -> bool {
        self.tca_of(table).has(table)
    }

    /// `$GLOBALS['BE_USER']`; panics without a logged-in user, which the routes require.
    pub fn user<R>(&self, f: impl FnOnce(&BackendUser) -> R) -> R {
        let user = self.shell.scope.user.borrow();
        f(user.as_ref().expect("a backend user is logged in"))
    }

    pub fn is_admin(&self) -> bool {
        self.user(BackendUser::is_admin)
    }

    /// `$GLOBALS['LANG']->sL()`.
    pub fn sl(&self, label: &str) -> Result<String, Error> {
        self.shell.sl(label)
    }

    /// `IconFactory::getIcon($identifier, $size)`.
    pub fn icon(
        &self,
        identifier: &str,
        size: typo3_fluid_typo3::icon::IconSize,
    ) -> Result<Rc<typo3_fluid_typo3::icon::Icon>, Error> {
        self.shell
            .scope
            .backend
            .icon_factory
            .get_icon(identifier, size, None, None)
            .map_err(crate::view::fluid_error)
    }

    /// `IconFactory::getIcon($identifier, IconSize::SMALL)->render()`.
    pub fn icon_html(&self, identifier: &str) -> Result<String, Error> {
        self.icon(identifier, typo3_fluid_typo3::icon::IconSize::Small)?
            .render(None)
            .map_err(crate::view::fluid_error)
    }

    /// `UriBuilder::buildUriFromRoute()`.
    pub fn uri(&self, route: &str, parameters: &Array) -> Result<String, Error> {
        self.shell.uri(route, parameters)
    }

    /// The UTC offset of the server time zone in seconds.
    pub fn timezone_offset(&self) -> i64 {
        render::datetime::server_zone(&self.timezone())
            .map(|zone| i64::from(zone.offset()))
            .unwrap_or(0)
    }

    /// `$GLOBALS['TYPO3_CONF_VARS']['SYS'][...]`.
    pub fn sys(&self, keys: &[&str]) -> Option<&Value> {
        self.shell.scope.sys(keys)
    }
}

/// The result array of the data providers with the site, which upstream is an object in it.
#[derive(Clone)]
pub(crate) struct FormData {
    pub data: Array,
    pub site: Rc<BackendSite>,
}

impl FormData {
    pub fn at(&self, keys: &[&str]) -> Option<&Value> {
        self.data.at(keys)
    }

    pub fn array(&self, keys: &[&str]) -> Array {
        self.data.array_at(keys).cloned().unwrap_or_default()
    }

    pub fn string(&self, keys: &[&str]) -> String {
        self.data.at(keys).map(to_string).unwrap_or_default()
    }

    pub fn int(&self, keys: &[&str]) -> i64 {
        self.data.at(keys).map(to_int).unwrap_or(0)
    }

    /// `!empty(...)`.
    pub fn filled(&self, keys: &[&str]) -> bool {
        self.data.at(keys).is_some_and(Value::to_bool)
    }

    /// `isset(...)`.
    pub fn isset(&self, keys: &[&str]) -> bool {
        self.data.at(keys).is_some_and(|value| !value.is_null())
    }

    pub fn set(&mut self, keys: &[&str], value: impl Into<Value>) {
        self.data.set_at(keys, value);
    }

    pub fn unset(&mut self, keys: &[&str]) {
        self.data.unset_at(keys);
    }

    pub fn table(&self) -> String {
        self.string(&["tableName"])
    }

    pub fn command(&self) -> String {
        self.string(&["command"])
    }
}

/// `StringUtility::getUniqueId($prefix)`: the prefix with 13 hexadecimal and 9 decimal digits,
/// like `uniqid('', true)` without the dot.
pub(crate) fn unique_id(prefix: &str) -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0x6b1b_0141_f000);
    let next = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{prefix}{next:013x}{:09}", next % 1_000_000_000)
}

/// `sprintf($format, ...$arguments)` as bytes, `None` when the arguments do not match.
pub(crate) fn sprintf_bytes(format: &str, arguments: &[Value]) -> Option<Vec<u8>> {
    typo3_datahandler::php::sprintf(format, arguments).map(String::into_bytes)
}

/// `sprintf($format, ...$arguments)`, empty when the arguments do not match.
pub(crate) fn sprintf(format: &str, arguments: &[Value]) -> String {
    typo3_datahandler::php::sprintf(format, arguments).unwrap_or_default()
}

/// The string of an array key.
pub(crate) fn key_string(key: &Key) -> String {
    crate::php::key_string(key)
}

/// `(string)` of a value inside an array, empty for missing values.
pub(crate) fn string_of(array: &Array, key: &str) -> String {
    array
        .get(&Key::from(key))
        .map(to_string)
        .unwrap_or_default()
}

/// `(int)` of a value inside an array, 0 for missing values.
pub(crate) fn int_of(array: &Array, key: &str) -> i64 {
    array.get(&Key::from(key)).map(to_int).unwrap_or(0)
}

/// `!empty($array[$key])`.
pub(crate) fn filled(array: &Array, key: &str) -> bool {
    array.get(&Key::from(key)).is_some_and(Value::to_bool)
}

/// `$array[$key] ?? []` when it is an array.
pub(crate) fn array_of(array: &Array, key: &str) -> Array {
    match array.get(&Key::from(key)) {
        Some(Value::Array(array)) => array.clone(),
        _ => Array::new(),
    }
}

/// A string list as PHP list.
pub(crate) fn list(items: impl IntoIterator<Item = impl Into<Value>>) -> Array {
    items.into_iter().map(Into::into).collect()
}

/// Whether an exception is one of the `AccessDeniedException`s of FormEngine.
pub(crate) fn is_access_denied(error: &Error) -> bool {
    matches!(error, Error::Exception { class, .. } if class.starts_with("TYPO3\\CMS\\Backend\\Form\\Exception\\AccessDenied"))
}

/// The class names of the FormEngine exceptions.
pub(crate) mod exception {
    pub const DATABASE_RECORD: &str =
        "TYPO3\\CMS\\Backend\\Form\\Exception\\DatabaseRecordException";
    pub const DATABASE_DEFAULT_LANGUAGE: &str =
        "TYPO3\\CMS\\Backend\\Form\\Exception\\DatabaseDefaultLanguageException";
    pub const NO_FIELDS_TO_RENDER: &str =
        "TYPO3\\CMS\\Backend\\Form\\Exception\\NoFieldsToRenderException";

    /// The class of an `AccessDenied*Exception`.
    pub fn access_denied(kind: &str) -> String {
        format!("TYPO3\\CMS\\Backend\\Form\\Exception\\AccessDenied{kind}Exception")
    }
}
