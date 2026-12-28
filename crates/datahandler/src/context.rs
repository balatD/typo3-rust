//! What the DataHandler reads of the instance (the environment) and the state its instances
//! share during one run: the reference index updater, the runtime cache entries of nested
//! calls and the cache clearing queue.

use std::cell::RefCell;
use std::collections::HashMap;

use typo3_authentication::BackendUser;
use typo3_php::{Array, Value};

use crate::Error;
use crate::php::{self, get, int_at};
use crate::records::Db;
use crate::refindex::ReferenceIndexUpdater;

/// A language of a site.
#[derive(Debug, Clone, PartialEq)]
pub struct SiteLanguage {
    pub language_id: i64,
    pub title: String,
    pub enabled: bool,
}

/// A site: its root page and languages (`getAllLanguages()`, in configuration order).
#[derive(Debug, Clone, PartialEq)]
pub struct Site {
    pub identifier: String,
    pub root_page_id: i64,
    pub languages: Vec<SiteLanguage>,
}

impl Site {
    /// `getLanguageById()`.
    pub fn language(&self, language_id: i64) -> Option<&SiteLanguage> {
        self.languages
            .iter()
            .find(|language| language.language_id == language_id)
    }
}

/// The page TSconfig of a page (`BackendUtility::getPagesTSconfig()`); the DataHandler reads
/// `TCEMAIN.`, `TCAdefaults.` and `mod.SHARED.disableLanguages`.
pub trait PageTsConfigProvider {
    fn page_ts_config(&self, page_id: i64, db: &Db<'_>) -> Result<Array, Error>;
}

/// `LanguageService::sL()`: the label of an `LLL:` reference.
pub trait LabelProvider {
    fn label(&self, reference: &str) -> String;
}

/// Labels without translation: references are returned as they are, other strings too.
pub struct NoLabels;

impl LabelProvider for NoLabels {
    fn label(&self, reference: &str) -> String {
        reference.to_string()
    }
}

/// Resolves `EXT:` paths of files the TCA refers to (flex form data structures).
pub trait FileResolver {
    /// `GeneralUtility::getFileAbsFileName()`: the absolute path, `None` if not resolvable.
    fn resolve(&self, path: &str) -> Option<std::path::PathBuf>;

    /// FAL of the instance; without it the DataHandler fails loudly where upstream needs a
    /// storage.
    fn storages(&self) -> Option<&dyn FileStorages> {
        None
    }

    /// The site configurations of the host; without them, new root pages get none.
    fn site_configurations(&self) -> Option<&dyn SiteConfigurations> {
        None
    }

    /// `LinkService::resolve()`; `None` without it, where the type is told by the form of the link.
    fn resolve_link(&self, link: &str) -> Result<Option<ResolvedLink>, Error> {
        let _ = link;
        Ok(None)
    }

    /// `AfterFlexFormDataStructureIdentifierInitializedEvent`: the identifier after the listeners.
    fn modify_data_structure_identifier(
        &self,
        table: &str,
        field: &str,
        row: &Array,
        identifier: Array,
    ) -> Result<Array, Error> {
        let _ = (table, field, row);
        Ok(identifier)
    }

    /// `AfterFlexFormDataStructureParsedEvent`: the data structure after the listeners.
    fn modify_data_structure(
        &self,
        data_structure: Array,
        identifier: &Array,
    ) -> Result<Array, Error> {
        let _ = identifier;
        Ok(data_structure)
    }
}

/// What a link leads to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedLink {
    Known {
        kind: String,
        /// The configuration of a link to a record.
        identifier: String,
    },
    /// `UnknownLinkHandlerException`.
    Unknown,
}

/// `SiteWriter` for the hook `CreateSiteConfiguration`.
pub trait SiteConfigurations {
    /// `createNewBasicSite()` below the base of the request: all sites afterwards, `None` if the
    /// configuration could not be written, which the host reports to the user.
    fn create_basic_site(
        &self,
        identifier: &str,
        root_page_id: i64,
        entry_point: &str,
    ) -> Result<Option<Vec<Site>>, Error>;
}

/// A file of FAL (`File`) as the soft reference parsers see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredFile {
    pub uid: i64,
    pub storage: i64,
    pub identifier: String,
    pub name: String,
}

/// FAL as the core hooks and soft reference parsers use it, for the user of the DataHandler.
pub trait FileStorages {
    /// `ResourceFactory::retrieveFileOrFolderObject()`: the file, `None` for folders and
    /// resources that do not exist.
    fn retrieve_file_or_folder(&self, input: &str) -> Result<Option<StoredFile>, Error>;
    /// `ResourceFactory::getFileObjectFromCombinedIdentifier()`.
    fn file_by_combined_identifier(&self, identifier: &str) -> Result<Option<StoredFile>, Error>;
    /// `FilePermissionAspect::usesDisallowedFileMount()`.
    fn uses_disallowed_file_mount(&self, file_uid: i64, action: &str) -> Result<bool, Error>;
    /// `ResourceFactory::getFileObject($uid)->checkActionPermission($action)`.
    fn check_file_action_permission(&self, file_uid: i64, action: &str) -> Result<bool, Error>;
    /// `Indexer::updateIndexEntry()` of a file (`UpdateFileIndexEntry`).
    fn update_index_entry(&self, file_uid: i64) -> Result<(), Error>;
}

/// No files can be resolved.
pub struct NoFiles;

impl FileResolver for NoFiles {
    fn resolve(&self, _path: &str) -> Option<std::path::PathBuf> {
        None
    }
}

/// What an items processor of a field gets (`ItemsProcessorContext`).
pub struct ItemsContext<'r> {
    pub table: &'r str,
    pub field: &'r str,
    /// The record being checked (`$this->checkValue_currentRecord`).
    pub row: &'r Array,
    pub config: &'r Array,
    pub real_pid: i64,
}

/// Runs the `itemsProcFunc` and `itemsProcessors` of check and radio fields
/// (`ItemProcessingService::processItems()`), which are PHP code upstream.
pub trait ItemsProcessor {
    /// The items (TCA item arrays with `label` and `value`) after processing; `Some(Err(message))`
    /// where upstream throws `ItemsProcessorExecutionFailedException`, `None` for processors the
    /// host does not provide.
    fn process_items(
        &self,
        items: &Array,
        context: &ItemsContext<'_>,
    ) -> Option<Result<Array, String>>;
}

/// No items processors: fields that need one end in [`Error::Unsupported`].
pub struct NoItemsProcessors;

impl ItemsProcessor for NoItemsProcessors {
    fn process_items(
        &self,
        _items: &Array,
        _context: &ItemsContext<'_>,
    ) -> Option<Result<Array, String>> {
        None
    }
}

/// The content element restrictions of backend layout columns
/// (`BackendLayoutView::getColPosConfigurationForPage()`).
pub trait ContentElementRestrictions {
    /// The configuration of a column of the backend layout of a page, with
    /// `allowedContentTypes` and `disallowedContentTypes`.
    fn column_configuration(
        &self,
        page_id: i64,
        col_pos: i64,
        db: &Db<'_>,
    ) -> Result<Option<Array>, Error>;
}

/// No restrictions.
pub struct NoContentRestrictions;

impl ContentElementRestrictions for NoContentRestrictions {
    fn column_configuration(
        &self,
        _page_id: i64,
        _col_pos: i64,
        _db: &Db<'_>,
    ) -> Result<Option<Array>, Error> {
        Ok(None)
    }
}

/// The rich text processing of `checkValueForText()`: `Richtext::getConfiguration()` and
/// `RteHtmlParser::transformTextForPersistence()` with its HTML sanitizer.
pub trait RichtextProcessor {
    /// The value to store, `None` where the host does not provide the transformation.
    fn transform_for_persistence(
        &self,
        context: &RichtextContext<'_>,
        value: &str,
    ) -> Option<Result<String, Error>>;
}

/// The field a rich text value is processed for.
pub struct RichtextContext<'r> {
    pub table: &'r str,
    pub field: &'r str,
    pub record_type: &'r str,
    pub real_pid: i64,
    pub config: &'r Array,
}

/// No rich text processing: rich text values end in [`Error::Unsupported`].
pub struct NoRichtextProcessor;

impl RichtextProcessor for NoRichtextProcessor {
    fn transform_for_persistence(
        &self,
        _context: &RichtextContext<'_>,
        _value: &str,
    ) -> Option<Result<String, Error>> {
        None
    }
}

/// The hooks of the core and backend that need the request and the session of the user.
pub trait SecurityHooks {
    /// `DestroySessionHook`: a user gets a new password.
    fn password_changed(&self, table: &str, id: i64) -> Result<(), Error>;

    /// `DataHandlerAuthenticationContext` before the fields of a record are written.
    fn before_write(&self, table: &str, id: &str, fields: &Array) -> Result<(), Error>;

    /// `DataHandlerAuthenticationContext` before a record is copied.
    fn before_copy(&self, table: &str) -> Result<(), Error>;
}

/// What the DataHandler reads of the instance.
pub struct Environment<'a> {
    pub connection: &'a typo3_database::Connection,
    pub tca: &'a typo3_core::Tca,
    /// `$GLOBALS['EXEC_TIME']`.
    pub exec_time: i64,
    /// `ExtensionManagementUtility::isLoaded('workspaces')`.
    pub workspaces_loaded: bool,
    pub page_ts_config: &'a dyn PageTsConfigProvider,
    pub labels: &'a dyn LabelProvider,
    pub files: &'a dyn FileResolver,
    pub items_processor: &'a dyn ItemsProcessor,
    pub content_restrictions: &'a dyn ContentElementRestrictions,
    pub richtext: &'a dyn RichtextProcessor,
    /// `$GLOBALS['TYPO3_CONF_VARS'][BE|FE]['passwordHashing']` by mode (`BE`, `FE`); missing modes
    /// use the default (Argon2id).
    pub password_hashing: Array,
    /// `$GLOBALS['TYPO3_CONF_VARS']['SYS']['passwordPolicies']`.
    pub password_policies: Array,
    /// `$GLOBALS['TYPO3_CONF_VARS']['SYS']['systemMaintainers']`.
    pub system_maintainers: Vec<i64>,
    /// The sites; creating a root page adds one.
    pub sites: RefCell<Vec<Site>>,
    /// `$GLOBALS['TYPO3_CONF_VARS']['BE']['defaultPermissions']`.
    pub default_permissions: Array,
    /// The time zone of dates (`date_default_timezone_get()`).
    pub timezone: String,
    /// The page caches changed records flush; `None` without a frontend.
    pub page_caches: Option<&'a dyn typo3_core::PageCaches>,
    /// `None` outside of backend requests.
    pub security: Option<&'a dyn SecurityHooks>,
    /// The hooks of the extensions.
    pub hooks: Option<&'a crate::hook::Hooks>,
    /// What these hooks get of the request, `None` outside of backend requests.
    pub hook_host: Option<&'a dyn crate::hook::HookHost>,
    /// The event listeners of the extensions.
    pub events: typo3_core::Events,
}

/// `cache.runtime` entries of the DataHandler: nested element calls and elements to be deleted.
#[derive(Debug, Default)]
pub struct RuntimeCache {
    /// identifier → table → uids
    pub nested_element_calls: HashMap<String, HashMap<String, Vec<String>>>,
    /// table → ids
    pub elements_to_be_deleted: Vec<(String, String)>,
}

/// The clear cache queue (`$recordsToClearCacheFor`, `$recordPidsForDeletedRecords`).
#[derive(Debug, Default)]
pub struct ClearCacheQueue {
    pub records: Vec<(String, Vec<i64>)>,
    pub pids_of_deleted_records: Vec<(String, i64, Vec<i64>)>,
}

/// The state shared by all DataHandler instances of one run.
pub struct Ctx<'a> {
    pub env: &'a Environment<'a>,
    pub db: Db<'a>,
    pub user: &'a BackendUser,
    pub exec_time: i64,
    pub refindex: RefCell<ReferenceIndexUpdater>,
    pub runtime: RefCell<RuntimeCache>,
    pub clear_cache: RefCell<ClearCacheQueue>,
    /// The IP of `sys_log` entries.
    pub log_ip: String,
    page_ts_config: RefCell<HashMap<i64, Array>>,
}

impl<'a> Ctx<'a> {
    /// The state of a new run.
    pub fn new(env: &'a Environment<'a>, user: &'a BackendUser) -> Self {
        let schema = std::rc::Rc::new(crate::schema::SchemaFactory::new(env.tca));
        Self::with_schema(env, user, schema)
    }

    /// The state of a new run with the schemata of `env.tca`, for callers that keep them.
    pub fn with_schema(
        env: &'a Environment<'a>,
        user: &'a BackendUser,
        schema: std::rc::Rc<crate::schema::SchemaFactory>,
    ) -> Self {
        Self {
            env,
            db: Db {
                connection: env.connection,
                tca: env.tca,
                schema,
                workspaces_loaded: env.workspaces_loaded,
            },
            user,
            exec_time: env.exec_time,
            refindex: RefCell::new(ReferenceIndexUpdater::default()),
            runtime: RefCell::new(RuntimeCache::default()),
            clear_cache: RefCell::new(ClearCacheQueue::default()),
            log_ip: String::new(),
            page_ts_config: RefCell::new(HashMap::new()),
        }
    }

    /// `StringUtility::getUniqueId($prefix)`: the prefix and 22 hex digits, unique in the process.
    pub fn unique_id(&self, prefix: &str) -> String {
        static UNIQUE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let next = UNIQUE.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        format!("{prefix}{next:013x}{next:09}")
    }

    /// `BackendUtility::getPagesTSconfig($pageId)`, cached per page for the run like the
    /// runtime cache of upstream.
    pub fn page_ts_config(&self, page_id: i64) -> Result<Array, Error> {
        if let Some(cached) = self.page_ts_config.borrow().get(&page_id) {
            return Ok(cached.clone());
        }
        let ts_config = self.env.page_ts_config.page_ts_config(page_id, &self.db)?;
        self.page_ts_config
            .borrow_mut()
            .insert(page_id, ts_config.clone());
        Ok(ts_config)
    }

    /// `getPagesTSconfig($pageId)['TCEMAIN.'] ?? []`.
    pub fn tcemain(&self, page_id: i64) -> Result<Array, Error> {
        Ok(php::array_at(&self.page_ts_config(page_id)?, "TCEMAIN.")
            .cloned()
            .unwrap_or_default())
    }

    /// `LanguageService::sL()`.
    pub fn label(&self, reference: &str) -> String {
        self.env.labels.label(reference)
    }

    /// `SiteFinder::getSiteByPageId()`: the site whose root page is in the root line of the
    /// page; `None` for page 0 and pages outside of sites.
    pub fn site_by_page_id(&self, page_id: i64) -> Result<Option<Site>, Error> {
        if page_id == 0 {
            return Ok(None);
        }
        let mut current = page_id;
        let mut seen = Vec::new();
        while current > 0 && !seen.contains(&current) {
            seen.push(current);
            let Some(page) = self.db.record_fields("pages", current, &["uid", "pid"])? else {
                return Ok(None);
            };
            if let Some(site) = self
                .env
                .sites
                .borrow()
                .iter()
                .find(|site| site.root_page_id == current)
                .cloned()
            {
                return Ok(Some(site));
            }
            current = int_at(&page, "pid");
        }
        Ok(None)
    }

    /// `BackendUserAuthentication::checkLanguageAccess()`.
    pub fn check_language_access(&self, language: &Value) -> bool {
        let allowed = self
            .user
            .group_data
            .get("allowed_languages")
            .unwrap_or_default();
        if php::trim(allowed).is_empty() {
            return true;
        }
        let language = php::int(language);
        language == -1 || self.user.check("allowed_languages", &language.to_string())
    }

    /// `$this->BE_USER->user[$field]`.
    pub fn user_field(&self, field: &str) -> Option<&Value> {
        self.user.user.as_ref().and_then(|user| get(user, field))
    }
}
