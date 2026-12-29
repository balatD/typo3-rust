//! The page cache of the frontend: `CacheInstruction`, `CacheDataCollector`,
//! `CacheLifetimeCalculator`, the identifier `PrepareTypoScriptFrontendRendering` builds, and
//! the cache itself.
//!
//! The entries live in the memory of the [`Instance`](crate::Instance), which serves one request at a time:
//! upstream's lock against parallel generation of a page is not needed, and a restart starts
//! with an empty cache.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use indexmap::IndexMap;
use typo3_core::Tca;
use typo3_database::{Connection, QueryBuilder, Restriction, Restrictions, Value as DatabaseValue};
use typo3_page::{Field, Record};
use typo3_page_renderer::{AssetCollector, PageRendererState};
use typo3_php::{Array, Value};
use typo3_typoscript::{FrontendTypoScript, TypoScriptArray};

use crate::bridge::{site_to_php_array, ts_array, ts_string};
use crate::event::{BeforePageCacheIdentifierIsHashedEvent, listener_error};
use crate::pipeline::{FrontendRequest, PageInformation, Scope};
use crate::request::NotCachedElement;
use crate::{ContentObjectRenderer, Error};

/// `CacheLifetimeCalculator::defaultCacheTimeout`: one year.
const DEFAULT_CACHE_TIMEOUT: i64 = 365 * 86400;

/// `Typo3DatabaseBackend::FAKED_UNLIMITED_EXPIRE`.
const UNLIMITED_EXPIRE: i64 = 2145909600;

/// `CacheInstruction`: whether caches may be used, shared by the middlewares and content
/// rendering of a request.
#[derive(Debug, Clone)]
pub struct CacheInstruction(Rc<Cell<bool>>);

impl Default for CacheInstruction {
    fn default() -> Self {
        Self(Rc::new(Cell::new(true)))
    }
}

impl CacheInstruction {
    pub fn disable_cache(&self) {
        self.0.set(false);
    }

    pub fn is_caching_allowed(&self) -> bool {
        self.0.get()
    }
}

/// `CacheDataCollector`: the cache tags of the page with their lifetimes in seconds.
#[derive(Debug, Clone)]
pub struct CacheDataCollector {
    tags: IndexMap<String, i64>,
    lifetime: i64,
    /// `cache.runtime` of the lifetime calculator.
    calculated: Rc<RefCell<HashMap<String, i64>>>,
}

impl Default for CacheDataCollector {
    fn default() -> Self {
        Self {
            tags: IndexMap::new(),
            lifetime: i64::MAX,
            calculated: Rc::default(),
        }
    }
}

impl CacheDataCollector {
    /// `addCacheTags(new CacheTag($name, $lifetime))`.
    pub fn add_tag(&mut self, name: &str, lifetime: i64) {
        self.tags.insert(name.to_string(), lifetime);
    }

    /// `addCacheTags(new CacheTag($name))`.
    pub fn add_unlimited_tag(&mut self, name: &str) {
        self.add_tag(name, i64::MAX);
    }

    pub fn tag_names(&self) -> Vec<String> {
        self.tags.keys().cloned().collect()
    }

    /// `restrictMaximumLifetime()`.
    pub fn restrict_maximum_lifetime(&mut self, lifetime: i64) {
        self.lifetime = self.lifetime.min(lifetime);
    }

    /// `resolveLifetime()`.
    pub fn resolve_lifetime(&self) -> i64 {
        self.tags.values().copied().fold(self.lifetime, i64::min)
    }
}

/// The cached data of a page (`$cacheData` of the `RequestHandler`).
#[derive(Debug, Clone)]
pub(crate) struct CachedPage {
    /// The nonce in the content, to be replaced by that of the request.
    pub nonce: Option<String>,
    /// The hashes of its scripts and styles for the Content Security Policy.
    pub hashes: typo3_page_renderer::DirectiveHashCollection,
    pub policy_mutations: Vec<typo3_csp::Mutation>,
    pub content: String,
    pub content_type: String,
    /// `INTincScript`.
    pub not_cached: Vec<NotCachedElement>,
    pub substitution_hash: String,
    pub page_renderer: PageRendererState,
    pub asset_collector: AssetCollector,
    pub page_title_cache: IndexMap<String, String>,
}

struct Entry {
    page: Rc<CachedPage>,
    generated: i64,
    /// The end of the lifetime, which the backend of the cache limits in `expires`.
    end: i64,
    tags: Vec<String>,
    expires: i64,
}

/// `cache.pages` of an instance.
#[derive(Default, Clone)]
pub struct PageCache {
    entries: Rc<RefCell<IndexMap<String, Entry>>>,
    data: Rc<RefCell<HashMap<String, Array>>>,
    was_flushed: Rc<Cell<bool>>,
}

/// How many entries of extensions are kept: a visitor can ask for any number of hosts.
const MAX_DATA: usize = 1000;

/// An entry of the page cache without its content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageCacheEntry {
    pub identifier: String,
    pub expires: i64,
    pub tags: Vec<String>,
}

impl PageCache {
    /// Whether something removed entries, or would have. Another process that has the same instance
    /// also has a cache.
    pub fn was_flushed(&self) -> bool {
        self.was_flushed.get()
    }

    /// The page, its tags and the seconds it is still valid.
    pub(crate) fn get(
        &self,
        identifier: &str,
        exec_time: i64,
    ) -> Option<(Rc<CachedPage>, Vec<String>, i64)> {
        let entries = self.entries.borrow();
        let entry = entries
            .get(identifier)
            .filter(|entry| entry.expires >= exec_time)?;
        Some((
            entry.page.clone(),
            entry.tags.clone(),
            entry.expires - exec_time,
        ))
    }

    /// When the page was generated and when its lifetime ends.
    pub(crate) fn times(&self, identifier: &str) -> Option<(i64, i64)> {
        let entries = self.entries.borrow();
        let entry = entries.get(identifier)?;
        Some((entry.generated, entry.end))
    }

    /// `set()` with the expiry of `Typo3DatabaseBackend`.
    pub(crate) fn set(
        &self,
        identifier: String,
        page: CachedPage,
        collector: &CacheDataCollector,
        exec_time: i64,
    ) {
        let expires = match collector.resolve_lifetime() {
            0 => UNLIMITED_EXPIRE,
            lifetime => exec_time.saturating_add(lifetime).min(UNLIMITED_EXPIRE),
        };
        self.entries.borrow_mut().insert(
            identifier,
            Entry {
                page: Rc::new(page),
                generated: exec_time,
                end: exec_time.saturating_add(collector.resolve_lifetime()),
                tags: collector.tag_names(),
                expires,
            },
        );
    }

    /// `get()` for data of an extension.
    pub fn data(&self, identifier: &str) -> Option<Array> {
        self.data.borrow().get(identifier).cloned()
    }

    /// `set()` for data of an extension, without tags.
    pub fn set_data(&self, identifier: &str, data: Array) {
        let mut entries = self.data.borrow_mut();
        if entries.len() >= MAX_DATA && !entries.contains_key(identifier) {
            entries.clear();
        }
        entries.insert(identifier.to_string(), data);
    }

    /// The entries, for diagnosis and tests.
    pub fn entries(&self) -> Vec<PageCacheEntry> {
        self.entries
            .borrow()
            .iter()
            .map(|(identifier, entry)| PageCacheEntry {
                identifier: identifier.clone(),
                expires: entry.expires,
                tags: entry.tags.clone(),
            })
            .collect()
    }
}

impl typo3_core::PageCaches for PageCache {
    fn flush(&self) {
        self.data.borrow_mut().clear();
        self.was_flushed.set(true);
        self.entries.borrow_mut().clear();
    }

    fn flush_by_tags(&self, tags: &[String]) {
        self.was_flushed.set(true);
        self.entries
            .borrow_mut()
            .retain(|_, entry| !entry.tags.iter().any(|tag| tags.contains(tag)));
    }
}

/// `createPageCacheIdentifier()`: everything the cached part of a page depends on, first of
/// all the groups of the frontend user.
pub(crate) fn identifier(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    information: &PageInformation,
    typoscript: &FrontendTypoScript,
) -> Result<String, Error> {
    let (Some(arguments), Some(site)) = (&request.page_arguments, request.site) else {
        return Err(Error::unsupported("page cache without site or routing"));
    };
    let dynamic = arguments.dynamic_arguments();
    let has_cache_hash = arguments.arguments().get("cHash").is_some_and(|hash| {
        !matches!(hash, typo3_site::Value::Null | typo3_site::Value::Array(_))
            && !hash.to_php_string().is_empty()
    });
    let dynamic_arguments = if dynamic.is_empty() || !has_cache_hash {
        Array::new()
    } else {
        let mut parameters = dynamic.clone();
        parameters.insert("id", typo3_site::Value::Int(arguments.page_id()));
        site_to_php_array(
            &typo3_routing::CacheHashCalculator::new(&scope.instance.routing)
                .and_then(|calculator| {
                    calculator
                        .relevant_parameters(&typo3_routing::php::http_build_query(&parameters))
                })
                .map_err(crate::routing::error)?,
        )
    };
    let group_ids: Vec<String> = scope
        .context
        .borrow()
        .frontend_user
        .group_ids
        .iter()
        .map(i64::to_string)
        .collect();
    let base = request
        .language_or_default()
        .map(|language| language.base.to_string())
        .unwrap_or_default();
    let conditions = |list: &IndexMap<String, bool>| -> Array {
        list.iter()
            .map(|(condition, verdict)| (condition.as_str(), Value::Bool(*verdict)))
            .collect()
    };
    let rows: Array = information
        .sys_template_rows
        .iter()
        .map(|row| Value::Array(typo3_authentication::row_to_array(row)))
        .collect();
    let parameters: Array = [
        (
            "projectPath",
            Value::from(scope.instance.environment.project_path.as_str()),
        ),
        ("id", Value::Int(information.id)),
        ("type", Value::from(arguments.page_type())),
        ("groupIds", Value::from(group_ids.join(","))),
        ("MP", Value::from(information.mount_point.as_str())),
        ("site", Value::from(site.identifier.as_str())),
        ("siteBase", Value::from(base)),
        (
            "staticRouteArguments",
            Value::Array(site_to_php_array(arguments.static_arguments())),
        ),
        ("dynamicArguments", Value::Array(dynamic_arguments)),
        ("sysTemplateRows", Value::Array(rows)),
        (
            "constantConditionList",
            Value::Array(conditions(&typoscript.settings_conditions)),
        ),
        (
            "setupConditionList",
            Value::Array(conditions(&typoscript.setup_conditions)),
        ),
    ]
    .into_iter()
    .collect();
    let events = &scope.instance.events;
    let event = events.dispatch(|| BeforePageCacheIdentifierIsHashedEvent {
        request: request.server.clone(),
        page_cache_identifier_parameters: parameters.clone(),
    });
    let parameters = match event.map_err(listener_error)? {
        Some(event) => event.page_cache_identifier_parameters,
        None => parameters,
    };
    let serialized = typo3_php::serialize::serialize(&Value::Array(parameters));
    Ok(format!(
        "{}_{}",
        information.id,
        typo3_fluid::template_paths::xxh3(&serialized)
    ))
}

/// `CacheLifetimeCalculator`; a lifetime is calculated once per request and record.
pub(crate) struct CacheLifetimeCalculator<'a> {
    pub connection: &'a Connection,
    pub tca: &'a Tca,
    /// `$GLOBALS['ACCESS_TIME']`.
    pub now: i64,
    calculated: Rc<RefCell<HashMap<String, i64>>>,
}

impl<'a> CacheLifetimeCalculator<'a> {
    pub fn new(
        connection: &'a Connection,
        tca: &'a Tca,
        now: i64,
        collector: &CacheDataCollector,
    ) -> Self {
        Self {
            connection,
            tca,
            now,
            calculated: collector.calculated.clone(),
        }
    }

    fn calculated(
        &self,
        key: String,
        calculate: impl FnOnce() -> Result<i64, Error>,
    ) -> Result<i64, Error> {
        if let Some(lifetime) = self.calculated.borrow().get(&key) {
            return Ok(*lifetime);
        }
        let lifetime = calculate()?;
        self.calculated.borrow_mut().insert(key, lifetime);
        Ok(lifetime)
    }

    /// `calculateLifetimeForPage()`: `config` is the `config` array of the TypoScript.
    pub fn lifetime_for_page(
        &self,
        page_id: i64,
        record: &Record,
        config: &TypoScriptArray,
    ) -> Result<i64, Error> {
        self.calculated(format!("page_{page_id}"), || {
            let configured = record.get("cache_timeout").map_or(0, Field::as_int);
            let timeout = if configured != 0 {
                configured
            } else {
                ts_string(config, "cache_period")
                    .map_or(DEFAULT_CACHE_TIMEOUT, crate::php::string_to_int)
            };
            let value = |field: &str| record.get(field).map(Field::as_int);
            let mut lifetime = self.lifetime_for_row("pages", value, timeout)?;
            for definition in tables_to_consider(page_id, config) {
                if let Some(time) = self.first_time_value(&definition)? {
                    // one second more ensures that the page is generated again
                    lifetime = lifetime.min(time - self.now + 1);
                }
            }
            Ok(lifetime)
        })
    }

    /// `calculateLifetimeForRow()`: `value` reads integers of the record.
    pub fn lifetime_for_row(
        &self,
        table: &str,
        value: impl Fn(&str) -> Option<i64>,
        default_timeout: i64,
    ) -> Result<i64, Error> {
        let key = format!("{table}:{}", value("uid").unwrap_or(0));
        self.calculated(key, || {
            let timeout = if default_timeout != 0 {
                default_timeout
            } else {
                DEFAULT_CACHE_TIMEOUT
            };
            Ok(self
                .time_fields(table)
                .iter()
                .filter_map(|field| value(field))
                .filter(|time| *time > self.now)
                .fold(timeout, |timeout, time| timeout.min(time - self.now))
                .min(self.now))
        })
    }

    /// The start and end time fields of a table.
    fn time_fields(&self, table: &str) -> Vec<String> {
        [
            self.tca.start_time_field(table),
            self.tca.end_time_field(table),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// `getFirstTimeValueForRecord()`: the next start or end time of the records on a page.
    fn first_time_value(&self, definition: &str) -> Result<Option<i64>, Error> {
        let mut parts = typo3_core::php::trim_explode(":", definition, false).into_iter();
        let table = parts.next().unwrap_or_default();
        let Some(pid) = parts.next().filter(|_| !table.is_empty()) else {
            return Err(Error::exception(
                1307190365,
                format!(
                    "Unexpected value for parameter $tableDef. Expected <tablename>:<pid>, got '{}'.",
                    crate::php::html::htmlspecialchars(definition, true, true)
                ),
            ));
        };
        let fields = self.time_fields(table);
        if fields.is_empty() {
            return Ok(None);
        }
        let mut restrictions = Restrictions::default_container(self.now);
        restrictions.restrictions.retain(|restriction| {
            !matches!(
                restriction,
                Restriction::StartTime { .. } | Restriction::EndTime { .. }
            )
        });
        let mut query = QueryBuilder::new(self.connection, self.tca, restrictions);
        let parameter = query.create_named_parameter(crate::php::string_to_int(pid));
        let condition = query.expr().eq("pid", &parameter);
        let columns: Vec<&str> = fields.iter().map(String::as_str).collect();
        query
            .select(&columns)
            .from(table, None)
            .and_where(condition);
        let rows = query
            .fetch_all()
            .map_err(|error| Error::exception(error.code, error.message))?;
        Ok(rows
            .iter()
            .flat_map(|row| row.values().map(DatabaseValue::as_int))
            .filter(|time| *time > self.now)
            .min())
    }
}

/// `getCurrentPageCacheConfiguration()`: "table:pid" pairs of the page and `config.cache`.
fn tables_to_consider(page_id: i64, config: &TypoScriptArray) -> Vec<String> {
    let mut tables = vec![format!("tt_content:{page_id}")];
    if let Some(cache) = ts_array(config, "cache.") {
        for key in [page_id.to_string().as_str(), "all"] {
            if let Some(list) = ts_string(cache, key) {
                let list = list.replace(":current", &format!(":{page_id}"));
                tables.extend(
                    typo3_core::php::trim_explode(",", &list, false)
                        .into_iter()
                        .map(str::to_string),
                );
            }
        }
    }
    tables
}

/// `frontend.cache.autoTagging`: pages are tagged with the records they show.
impl ContentObjectRenderer<'_> {
    /// Runs `f` with the services and the calculator of the request if the feature is enabled.
    fn with_auto_tagging<R>(
        &self,
        f: impl FnOnce(&CacheLifetimeCalculator<'_>) -> Result<R, Error>,
    ) -> Result<Option<R>, Error> {
        let Some(services) = self.request().services.clone().filter(|services| {
            services
                .sys(&["features", "frontend.cache.autoTagging"])
                .is_some_and(Value::to_bool)
        }) else {
            return Ok(None);
        };
        let calculator = CacheLifetimeCalculator::new(
            &services.connection,
            &services.tca,
            services.globals.sim_access_time,
            &self.request().cache_collector.borrow(),
        );
        f(&calculator).map(Some)
    }

    /// The tag of a record with its lifetime.
    fn record_tag(&self, table: &str, record: &crate::Array) -> Option<i64> {
        self.with_auto_tagging(|calculator| {
            calculator.lifetime_for_row(
                table,
                |field| record.get(field).map(crate::Value::to_int),
                0,
            )
        })
        .ok()
        .flatten()
    }

    /// The tags of the current record (`start()`).
    pub(crate) fn tag_current_record(&self) {
        let table = self.current_table();
        if table.is_empty() || table == "pages" {
            return;
        }
        if let Some(lifetime) = self.record_tag(table, &self.data) {
            let uid = |field: &str| self.data.get(field).map_or(0, crate::Value::to_int);
            let mut collector = self.request().cache_collector.borrow_mut();
            collector.add_tag(&format!("{table}_{}", uid("uid")), lifetime);
            if uid("_LOCALIZED_UID") > 0 {
                collector.add_tag(&format!("{table}_{}", uid("_LOCALIZED_UID")), lifetime);
            }
        }
    }

    /// The tags of fetched records (`getRecords()`).
    pub(crate) fn tag_records(&self, table: &str, records: &[crate::Array]) {
        for record in records {
            if let Some(lifetime) = self.record_tag(table, record) {
                let uid = record.get("uid").map_or(0, crate::Value::to_int);
                self.request()
                    .cache_collector
                    .borrow_mut()
                    .add_tag(&format!("{table}_{uid}"), lifetime);
            }
        }
    }

    /// `PageLinkBuilder::addPageCacheTag()`.
    pub(crate) fn tag_linked_page(&self, page: &Record) -> Result<(), Error> {
        let uid = page.get("uid").map_or(0, Field::as_int);
        let config = &self.request().config;
        if let Some(lifetime) =
            self.with_auto_tagging(|calculator| calculator.lifetime_for_page(uid, page, config))?
        {
            self.request()
                .cache_collector
                .borrow_mut()
                .add_tag(&format!("pages_{uid}"), lifetime);
        }
        Ok(())
    }
}
