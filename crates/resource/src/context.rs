//! The state FAL shares in a request: database, environment, configuration, the backend user
//! and the request (`$GLOBALS`), the context aspects and the caches of the singletons
//! (`StorageRepository`, `ResourceFactory`, the `hash` and `runtime` caches).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use typo3_core::{Environment, Tca};
use typo3_database::{Connection, QueryBuilder, Restriction, Restrictions};
use typo3_php::Array;

use crate::config::Configuration;
use crate::file::File;
use crate::file_reference::FileReference;
use crate::fs::Fs;
use crate::storage::ResourceStorage;
use crate::storage_repository::LocalPath;
use crate::{Error, values};

/// `ApplicationType` of `$GLOBALS['TYPO3_REQUEST']`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplicationType {
    Backend,
    Frontend,
}

/// `$GLOBALS['TYPO3_REQUEST']` as FAL reads it.
#[derive(Debug, Clone)]
pub struct Request {
    pub application: ApplicationType,
    /// `GeneralUtility::locationHeaderUrl(PathUtility::getAbsoluteWebPath(Environment::getPublicPath()
    /// . '/index.php'), $request)`: the absolute URL of the entry script.
    pub entry_script_url: String,
    /// `isset($_REQUEST['eID'])`.
    pub eid: bool,
}

/// `$GLOBALS['BE_USER']` as FAL reads it.
#[derive(Debug, Clone, Default)]
pub struct User {
    pub uid: i64,
    pub admin: bool,
    pub workspace: i64,
    /// `getFilePermissions()`.
    pub file_permissions: Vec<(String, bool)>,
    /// `getFileMountRecords()`.
    pub file_mounts: Vec<Array>,
    /// `getTSConfig()['permissions.']['file.']['storage.']` by storage uid.
    pub storage_permissions: Vec<(i64, Vec<(String, String)>)>,
    /// `isExportEnabled()`.
    pub export_enabled: bool,
}

/// The `workspace` and `language` aspects of `Context`.
#[derive(Debug, Clone)]
pub struct Aspects {
    pub workspace: i64,
    pub language_content_id: i64,
    pub language_overlay_type: String,
    pub language_fallback_chain: Vec<String>,
    /// `deferProcessing` of the `fileProcessing` aspect, `None` without the aspect.
    pub defer_file_processing: Option<bool>,
    /// The `visibility` aspect, as `FrontendRestrictionContainer` reads it.
    pub visibility: typo3_database::Visibility,
}

impl Default for Aspects {
    fn default() -> Self {
        Self {
            workspace: 0,
            language_content_id: 0,
            language_overlay_type: "includeFloating".into(),
            language_fallback_chain: Vec::new(),
            defer_file_processing: None,
            visibility: typo3_database::Visibility::default(),
        }
    }
}

/// The overlay of `FileMetadataOverlayAspect` in frontend requests (`versionOL()` and
/// `getLanguageOverlay()` of `PageRepository`), provided by the frontend.
pub type MetadataOverlay<'a> = Box<dyn Fn(&Array) -> Result<Option<Array>, Error> + 'a>;

/// Receives a cache tag.
pub type AddCacheTag<'a> = Box<dyn Fn(&str) + 'a>;

/// `LanguageService::sL()` of the host.
pub type Translate<'a> = Box<dyn Fn(&str) -> String + 'a>;

/// `GeneralUtility::locationHeaderUrl((string)UriBuilder::buildUriFromRoute($route, $parameters),
/// $request)` of the backend (with the route token of the user's session).
pub type BackendUriBuilder<'a> = Box<dyn Fn(&str, &[(&str, String)]) -> Result<String, Error> + 'a>;

#[derive(Default)]
pub(crate) struct State {
    pub storage_rows: Option<Vec<(i64, Array)>>,
    pub storage_instances: HashMap<i64, Rc<ResourceStorage>>,
    pub local_storage_paths: Option<Vec<(i64, LocalPath)>>,
    pub files: HashMap<i64, Rc<File>>,
    pub file_references: HashMap<i64, Rc<FileReference>>,
    /// The `hash` cache: identifier → expiry (`EXEC_TIME` + lifetime).
    pub hash_cache: HashMap<String, i64>,
    pub show_hidden_files_and_folders: bool,
    pub unique_id: u64,
    /// `ResourceConsistencyService::$exceptionItems`.
    pub consistency_exceptions: Vec<(String, crate::mime::ExceptionItem)>,
    /// The `runtime` cache of `ProcessedFileRepository::getAllByOriginal()`: identifier → rows and
    /// tags.
    pub processed_file_rows: HashMap<String, (Vec<Array>, Vec<String>)>,
}

/// The public URL of a file of an extension ("EXT:…") without prefix and cache busting; the message of a
/// `SystemResourceException` if it is not public.
pub type ExtensionUrl = Rc<dyn Fn(&str) -> Result<String, String>>;

pub struct Fal<'a> {
    pub connection: &'a Connection,
    pub tca: &'a Tca,
    pub environment: &'a Environment,
    pub configuration: Configuration,
    /// `$GLOBALS['EXEC_TIME']`.
    pub exec_time: Cell<i64>,
    /// `time()`.
    pub clock: fn() -> i64,
    pub request: Option<Request>,
    pub user: Option<User>,
    pub aspects: RefCell<Aspects>,
    /// Treat the file system as case sensitive although the host's is not (the recordings come
    /// from Linux; macOS volumes usually are case insensitive).
    pub case_sensitive_file_system: bool,
    pub metadata_overlay: Option<MetadataOverlay<'a>>,
    /// The prefix the `PublicUrlPrefixer` of the request handler adds to public URLs of local
    /// storages without scheme: the site path in the backend, `absRefPrefix` in the frontend.
    pub url_prefix: Option<String>,
    pub(crate) url_prefix_active: Cell<bool>,
    pub translate: Option<Translate<'a>>,
    /// The backend `UriBuilder` of the host, for the processing URLs of deferred images.
    pub backend_uri_builder: Option<BackendUriBuilder<'a>>,
    /// The HTTP client of the host, for the lookups of online media.
    pub http_client: Option<Rc<dyn crate::online_media::HttpClient>>,
    /// The flash messages FAL adds to the queue (`FlashMessageService`).
    pub flash_messages: RefCell<Vec<crate::events::FlashMessage>>,
    /// `Environment::getVarPath()`.
    pub var_path: String,
    /// The `groupIds` of the `frontend.user` aspect (`FrontendRestrictionContainer`).
    pub frontend_user_groups: Vec<i64>,
    /// The page cache `frontend.cache.autoTagging` flushes when files change.
    pub page_caches: Option<&'a dyn typo3_core::PageCaches>,
    /// Receives the cache tags of the files whose public URL is used (`AddCacheTagEvent`).
    pub add_cache_tag: Option<AddCacheTag<'a>>,
    /// The files that are served by the script although their storage is public; a host that makes
    /// several `Fal` for a request shares them.
    pub streamed_files: Rc<RefCell<Vec<String>>>,
    /// The listeners of the extensions.
    pub events: typo3_core::Events,
    /// `SystemResourceFactory` and `SystemResourcePublisher` of the host.
    pub extension_url: Option<ExtensionUrl>,
    pub(crate) state: RefCell<State>,
}

impl Drop for Fal<'_> {
    fn drop(&mut self) {
        let storages: Vec<_> = self
            .state
            .borrow_mut()
            .storage_instances
            .drain()
            .map(|(_, storage)| storage)
            .collect();
        for storage in storages {
            storage.release();
        }
    }
}

pub fn system_time() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs() as i64)
}

impl<'a> Fal<'a> {
    pub fn new(
        connection: &'a Connection,
        tca: &'a Tca,
        environment: &'a Environment,
        configuration: Configuration,
        exec_time: i64,
    ) -> Self {
        Self {
            connection,
            tca,
            environment,
            configuration,
            exec_time: Cell::new(exec_time),
            clock: system_time,
            request: None,
            user: None,
            aspects: RefCell::new(Aspects::default()),
            case_sensitive_file_system: false,
            metadata_overlay: None,
            url_prefix: None,
            url_prefix_active: Cell::new(false),
            translate: None,
            backend_uri_builder: None,
            http_client: None,
            events: typo3_core::Events::default(),
            flash_messages: RefCell::new(Vec::new()),
            var_path: if environment.project_path == environment.public_path {
                format!("{}/typo3temp/var", environment.public_path)
            } else {
                format!("{}/var", environment.project_path)
            },
            frontend_user_groups: vec![0, -1],
            page_caches: None,
            add_cache_tag: None,
            streamed_files: Rc::default(),
            extension_url: None,
            state: RefCell::new(State::default()),
        }
    }

    /// `Environment::getVarPath()`.
    pub fn var_path(&self) -> String {
        self.var_path.clone()
    }

    pub fn exec_time(&self) -> i64 {
        self.exec_time.get()
    }

    /// `time()`.
    pub fn now(&self) -> i64 {
        (self.clock)()
    }

    pub fn fs(&self) -> Fs<'_> {
        Fs {
            environment: self.environment,
            case_sensitive: self.case_sensitive_file_system,
        }
    }

    pub fn is_backend_request(&self) -> bool {
        self.request
            .as_ref()
            .is_some_and(|request| request.application == ApplicationType::Backend)
    }

    pub fn is_frontend_request(&self) -> bool {
        self.request
            .as_ref()
            .is_some_and(|request| request.application == ApplicationType::Frontend)
    }

    pub fn public_path(&self) -> &str {
        &self.environment.public_path
    }

    /// A query builder with the `DefaultRestrictionContainer`.
    pub fn query(&self) -> QueryBuilder<'a> {
        QueryBuilder::new(
            self.connection,
            self.tca,
            Restrictions::default_container(self.access_time()),
        )
    }

    /// A query builder with the `DefaultRestrictionContainer` and further restrictions.
    pub fn query_default_with(&self, restrictions: &[Restriction]) -> QueryBuilder<'a> {
        let mut container = Restrictions::default_container(self.access_time());
        for restriction in restrictions {
            container.add(restriction.clone());
        }
        QueryBuilder::new(self.connection, self.tca, container)
    }

    /// A query builder with the given restrictions only.
    pub fn query_with(&self, restrictions: &[Restriction]) -> QueryBuilder<'a> {
        let mut container = Restrictions::default();
        for restriction in restrictions {
            container.add(restriction.clone());
        }
        QueryBuilder::new(self.connection, self.tca, container)
    }

    /// `$GLOBALS['ACCESS_TIME']`.
    pub fn access_time(&self) -> i64 {
        let exec_time = self.exec_time();
        exec_time - exec_time % 60
    }

    /// `StringUtility::getUniqueId($prefix)`: unique in the process, not reproducible.
    pub fn unique_id(&self, prefix: &str) -> String {
        let mut state = self.state.borrow_mut();
        state.unique_id += 1;
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.subsec_nanos());
        let hex = (self.now() as u64)
            .wrapping_mul(1_000_000_000)
            .wrapping_add(u64::from(nanos))
            & 0xF_FFFF_FFFF_FFFF;
        format!("{prefix}{hex:013x}{:09}", state.unique_id % 1_000_000_000)
    }

    /// `FileNameFilter::$showHiddenFilesAndFolders`.
    pub fn show_hidden_files_and_folders(&self) -> bool {
        self.state.borrow().show_hidden_files_and_folders
    }

    pub fn set_show_hidden_files_and_folders(&self, show: bool) {
        self.state.borrow_mut().show_hidden_files_and_folders = show;
    }

    /// Makes the public address of a file that of the script that checks the signature of the
    /// address, for the rest of the request (`ResourcePublicationSlot` of EXT:form).
    pub fn stream_public_url(&self, identifier: &str) {
        if !self.is_streamed(identifier) {
            let mut files = self.streamed_files.borrow_mut();
            files.push(identifier.to_owned());
        }
    }

    pub(crate) fn is_streamed(&self, identifier: &str) -> bool {
        let files = self.streamed_files.borrow();
        files.iter().any(|known| known == identifier)
    }

    /// `getCache('hash')->has()`.
    pub fn hash_cache_has(&self, identifier: &str) -> bool {
        self.state
            .borrow()
            .hash_cache
            .get(identifier)
            .is_some_and(|expires| *expires >= self.exec_time())
    }

    pub fn hash_cache_set(&self, identifier: &str, lifetime: i64) {
        let expires = self.exec_time() + lifetime;
        self.state
            .borrow_mut()
            .hash_cache
            .insert(identifier.to_string(), expires);
    }

    /// `getCache('hash')->flush()`.
    pub fn hash_cache_flush(&self) {
        self.state.borrow_mut().hash_cache.clear();
    }

    /// `getCache('runtime')->flush()` for the caches of `ResourceFactory`.
    pub fn runtime_cache_flush(&self) {
        let mut state = self.state.borrow_mut();
        state.files.clear();
        state.file_references.clear();
        state.processed_file_rows.clear();
    }

    /// The `MetaDataAspect` context identifier (language and workspace of the context).
    pub fn context_identifier(&self) -> String {
        let aspects = self.aspects.borrow();
        format!(
            "{}-{}-{}-{}",
            aspects.language_content_id,
            aspects.language_overlay_type,
            aspects.language_fallback_chain.join(","),
            aspects.workspace
        )
    }

    pub(crate) fn row(&self, row: &typo3_database::Row) -> Array {
        values::row_to_array(row)
    }
}
