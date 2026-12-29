//! Shared helpers of the TYPO3 backend, ported from `BackendUtility` (`typo3/cms-backend`) and
//! the schema API of `typo3/cms-core` (`TcaSchema`, `SchemaLabelResolver`, `RecordTypeResolver`):
//! records with titles and processed values, page access and record paths, page TSconfig, dates
//! and the attributes of the context menu trigger. The Page and List module build on them;
//! FormEngine is meant to.
//!
//! Upstream reads the backend user, the language service and the runtime cache from globals;
//! here they are the explicit [`Context`].

pub mod access;
pub mod date;
pub mod diff;
pub mod php;
pub mod processed_value;
pub mod record;
pub mod schema;
pub mod tsconfig;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use typo3_authentication::BackendUser;
use typo3_localization::LanguageService;
use typo3_php::Array;

pub use schema::{Field, TcaSchema};
pub use typo3_authentication::Error;

/// The request scope of the helpers: `$GLOBALS['BE_USER']`, `$GLOBALS['LANG']`, the
/// configuration, the database and the runtime cache.
pub struct Context<'a> {
    pub auth: typo3_authentication::Context<'a>,
    /// `$GLOBALS['BE_USER']`, borrowed only while a helper runs.
    pub user: &'a RefCell<Option<BackendUser>>,
    /// `$GLOBALS['LANG']`.
    pub language: LanguageService<'a>,
    /// `date_default_timezone_get()`.
    pub timezone: typo3_php::datetime::TimeZone,
    /// What the helpers need from services this crate does not port.
    pub hooks: Hooks<'a>,
    cache: RefCell<Cache>,
}

/// `itemsProcFunc` of a field: table, field, row and the items, the processed items or `None`
/// when the function is not supported.
pub type ItemsProcessor<'a> =
    Box<dyn Fn(&str, &str, &Array, &Array) -> Result<Option<Array>, Error> + 'a>;

/// `label_userFunc`: its name, table and row.
pub type RecordLabel<'a> =
    Box<dyn Fn(&str, &str, &Array) -> Result<Option<String>, Error> + 'a>;

/// The title of a site language of a page (`TranslationConfigurationProvider`).
pub type SystemLanguageTitle<'a> = Box<dyn Fn(i64, i64) -> Result<Option<String>, Error> + 'a>;

/// `PageTsConfigFactory::create()`: the page id, its root line from the tree root down, the full
/// page record and the overrides of the user TSconfig.
pub type PageTsConfigFactory<'a> =
    Box<dyn Fn(i64, &[Array], &Array, &str) -> Result<Array, Error> + 'a>;

/// Services of other subsystems the helpers call.
#[derive(Default)]
pub struct Hooks<'a> {
    pub items_processor: Option<ItemsProcessor<'a>>,
    pub system_language_title: Option<SystemLanguageTitle<'a>>,
    pub page_ts_config: Option<PageTsConfigFactory<'a>>,
    /// The label with the name of a country by its ISO code.
    pub country_label: Option<fn(&str) -> Option<String>>,
    /// The title of a record by the name of its `label_userFunc`, its table and row; `None` for unknown
    /// functions.
    pub record_label: Option<RecordLabel<'a>>,
}

#[derive(Default)]
struct Cache {
    schemas: HashMap<String, Option<Rc<TcaSchema>>>,
    page_ts_config: HashMap<i64, Rc<Array>>,
}

impl<'a> Context<'a> {
    pub fn new(
        auth: typo3_authentication::Context<'a>,
        user: &'a RefCell<Option<BackendUser>>,
        language: LanguageService<'a>,
        timezone: &str,
    ) -> Self {
        Self {
            auth,
            user,
            language,
            timezone: typo3_php::datetime::TimeZone::parse(timezone)
                .unwrap_or(typo3_php::datetime::TimeZone::Utc),
            hooks: Hooks::default(),
            cache: RefCell::new(Cache::default()),
        }
    }

    /// `TcaSchemaFactory::get()`, cached; `None` for tables without TCA.
    pub fn schema(&self, table: &str) -> Option<Rc<TcaSchema>> {
        if let Some(schema) = self.cache.borrow().schemas.get(table) {
            return schema.clone();
        }
        let schema = TcaSchema::get(self.auth.tca, table).map(Rc::new);
        self.cache
            .borrow_mut()
            .schemas
            .insert(table.to_string(), schema.clone());
        schema
    }

    /// Adds the schemas of tables that are not part of the TCA of the instance.
    pub fn add_schemas(&self, tca: &typo3_core::Tca) {
        for table in tca.table_names() {
            let schema = TcaSchema::get(tca, &table).map(Rc::new);
            self.cache.borrow_mut().schemas.insert(table, schema);
        }
    }

    /// `TcaSchemaFactory::all()`: the schemas, sorted by table.
    pub fn schemas(&self) -> Vec<Rc<TcaSchema>> {
        let mut tables = self.auth.tca.table_names();
        tables.sort();
        tables
            .iter()
            .filter_map(|table| self.schema(table))
            .collect()
    }

    /// Runs `f` with the backend user; `None` without a logged-in user.
    pub fn with_user<R>(&self, f: impl FnOnce(&BackendUser) -> R) -> Option<R> {
        self.user.borrow().as_ref().map(f)
    }

    /// `$GLOBALS['BE_USER']->isAdmin()`.
    pub fn is_admin(&self) -> bool {
        self.with_user(BackendUser::is_admin).unwrap_or(false)
    }

    /// `$GLOBALS['LANG']->sL()`.
    pub fn sl(&self, label: &str) -> Result<String, Error> {
        self.language.sl(label).map_err(localization_error)
    }

    /// `$GLOBALS['BE_USER']->uc[$key]`.
    pub fn uc(&self, key: &str) -> Option<typo3_php::Value> {
        self.with_user(|user| php::get(&user.uc, key).cloned())
            .flatten()
    }

    /// `$GLOBALS['BE_USER']->getTSConfig()`.
    pub fn user_ts_config(&self) -> Result<Array, Error> {
        // A computed configuration is read without a mutable borrow, so that the helpers work
        // while the user is borrowed elsewhere (the DataHandler holds it during a run).
        if let Some(cached) = self
            .user
            .borrow()
            .as_ref()
            .and_then(|user| user.cached_ts_config().cloned())
        {
            return Ok(cached);
        }
        let mut user = self.user.borrow_mut();
        match user.as_mut() {
            Some(user) => user.ts_config(&self.auth),
            None => Ok(Array::new()),
        }
    }

    /// `$GLOBALS['BE_USER']->shallDisplayDebugInformation()`.
    pub fn shall_display_debug_information(&self) -> bool {
        self.auth
            .be(&["debug"])
            .is_some_and(typo3_php::Value::to_bool)
            && self.is_admin()
    }

    /// The SQL condition of `getPagePermsClause()`.
    pub fn page_perms_clause(&self, perms: i64) -> String {
        self.with_user(|user| user.page_perms_clause(perms))
            .unwrap_or_else(|| " 1=0".into())
    }

    fn cached_page_ts_config(&self, page: i64) -> Option<Rc<Array>> {
        self.cache.borrow().page_ts_config.get(&page).cloned()
    }

    fn cache_page_ts_config(&self, page: i64, ts_config: Rc<Array>) {
        self.cache
            .borrow_mut()
            .page_ts_config
            .insert(page, ts_config);
    }
}

/// A localization failure as exception.
pub fn localization_error(error: typo3_localization::Error) -> Error {
    match error {
        typo3_localization::Error::Exception {
            class,
            code,
            message,
        } => Error::exception(class, code, message),
        typo3_localization::Error::Php(error) => {
            Error::engine(format!("{}: {}", error.class, error.message))
        }
        typo3_localization::Error::Unsupported(what) => Error::unsupported(what),
    }
}

/// A database failure as exception.
pub fn database_error(error: typo3_database::Error) -> Error {
    typo3_authentication::database::database_error(error)
}
