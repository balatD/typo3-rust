//! `PageTsConfigFactory`: page TSconfig of the sources `TsConfigTreeBuilder` collects from
//! packages, site sets, the site and the root line, for the current page in the frontend
//! (`DatabaseRecordLinkBuilder::getPageTsConfig()`) and for `BackendUtility::getPagesTSconfig()`.

use std::rc::Rc;

use typo3_condition::objects::record;
use typo3_core::path::{DEFAULT_FILE_DENY_PATTERN, FileNameValidator, get_file_abs_file_name};
use typo3_core::php::{trim, trim_explode};
use typo3_core::{Environment, Events, PackageManager};
use typo3_page::{Field, Record};
use typo3_php::Array;
use typo3_site::site::Sites;
use typo3_site::{SetRegistry, Site};
use typo3_typoscript::include_tree::{Context, IncludeKind, IncludeTree, ts_config_tree};
use typo3_typoscript::{TypoScriptArray, lossless, page_ts_config};

use crate::bridge::{php_path, php_string, typoscript_to_php};
use crate::event::{BeforeLoadedPageTsConfigEvent, ModifyLoadedPageTsConfigEvent, listener_error};
use crate::services::{Services, page_error};
use crate::{Error, Instance, conditions};

/// Name, path and content of a source.
type Source = (String, String, String);

fn string(record: &Array, field: &str) -> String {
    php_path(record, &[field])
        .map(php_string)
        .unwrap_or_default()
}

fn uid(page: &Array) -> i64 {
    php_path(page, &["uid"]).map_or(0, |uid| php_string(uid).parse().unwrap_or(0))
}

fn is_empty(content: &str) -> bool {
    content.is_empty() || content == "0"
}

impl Services {
    pub(crate) fn page_ts_config(&self) -> Result<Rc<TypoScriptArray>, Error> {
        if let Some(page_ts_config) = self.page_ts_config.get() {
            return Ok(page_ts_config.clone());
        }
        let page_ts_config = self.page_ts_config_of(&self.page.root_line)?;
        let _ = self.page_ts_config.set(page_ts_config.clone());
        Ok(page_ts_config)
    }

    /// The page TSconfig of the first page of a root line.
    pub(crate) fn page_ts_config_of(
        &self,
        root_line: &[Record],
    ) -> Result<Rc<TypoScriptArray>, Error> {
        self.page_ts_config_with_site(root_line, self.site.as_deref())
    }

    pub(crate) fn page_ts_config_with_site(
        &self,
        root_line: &[Record],
        site: Option<&typo3_site::Site>,
    ) -> Result<Rc<TypoScriptArray>, Error> {
        let page_id = root_line
            .first()
            .and_then(|page| page.get("uid"))
            .map_or(0, Field::as_int);
        let page = self
            .page_repository()
            .get_raw_record("pages", page_id, &["*"])
            .map_err(page_error)?
            .unwrap_or_default();
        let root_line: Vec<Array> = root_line.iter().rev().map(record).collect();
        let factory = Factory {
            environment: &self.environment,
            packages: &self.packages,
            sites: &self.sites,
            set_registry: &self.set_registry,
            events: &self.context.events,
        };
        factory
            .create(&self.conditions, site, &root_line, &record(&page), "")
            .map(Rc::new)
    }
}

/// `BackendUtility::getPagesTSconfig()`: `root_line` runs from the tree root down to the page,
/// `page` is its full record, `overrides` are the `page.` settings of the user TSconfig.
pub fn backend_page_ts_config(
    instance: &Instance,
    context: &typo3_page::Context,
    backend_user: Option<&typo3_authentication::BackendUser>,
    page_id: i64,
    root_line: &[Array],
    page: &Array,
    overrides: &str,
) -> Result<Array, Error> {
    let uids: Vec<i64> = root_line.iter().rev().map(uid).collect();
    let factory = Factory {
        environment: &instance.environment,
        packages: &instance.packages,
        sites: instance.sites(),
        set_registry: &instance.set_registry,
        events: &instance.events,
    };
    factory
        .create(
            &conditions::request_environment(instance, context, backend_user, None),
            instance.sites().by_page_id(page_id, &uids).ok(),
            root_line,
            page,
            overrides,
        )
        .map(|page_ts_config| typoscript_to_php(&page_ts_config))
}

/// `TsConfigTreeBuilder::getPagesTsConfigTree()` with the lossless tokenizer for the backend
/// modules, followed by the `page.` settings of the user TSconfig.
pub fn backend_page_ts_config_tree(
    instance: &Instance,
    root_line: &[Array],
    overrides: &str,
) -> Result<IncludeTree, Error> {
    let factory = Factory {
        environment: &instance.environment,
        packages: &instance.packages,
        sites: instance.sites(),
        set_registry: &instance.set_registry,
        events: &instance.events,
    };
    let sources = factory.page_ts_config_sources(root_line)?;
    ts_config_tree(&factory.context(), &sources, lossless::tokenize)
        .and_then(|mut tree| {
            if !overrides.is_empty() {
                tree.add_source(IncludeKind::TsConfig, USER_OVERRIDES, overrides)?;
            }
            Ok(tree)
        })
        .map_err(|error| Error::exception(error.code, error.message))
}

const USER_OVERRIDES: &str = "pageTsConfig-overrides-by-userTsConfig";

struct Factory<'a> {
    events: &'a Events,
    environment: &'a Environment,
    packages: &'a PackageManager,
    sites: &'a Sites,
    set_registry: &'a SetRegistry,
}

impl Factory<'_> {
    /// `PageTsConfigFactory::create()`.
    fn create(
        &self,
        environment: &typo3_condition::Environment,
        site: Option<&Site>,
        root_line: &[Array],
        page: &Array,
        overrides: &str,
    ) -> Result<TypoScriptArray, Error> {
        let page_id = root_line.last().map_or(0, uid);
        let matcher =
            conditions::page_ts_config_matcher(environment, site, page_id, page, root_line)?;
        let settings = site
            .map(|site| site.typoscript_site(self.set_registry).settings)
            .unwrap_or_default();
        let mut sources = self.page_ts_config_sources(root_line)?;
        if !overrides.is_empty() {
            sources.push((USER_OVERRIDES.into(), String::new(), overrides.into()));
        }
        page_ts_config::create(
            &self.context(),
            &sources,
            &settings,
            &mut matcher.evaluator(),
        )
        .map_err(|error| Error::exception(error.code, error.message))
    }

    fn context(&self) -> Context {
        Context {
            environment: self.environment.clone(),
            packages: self.packages.clone(),
            file_name_validator: FileNameValidator::new(DEFAULT_FILE_DENY_PATTERN),
            ..Context::default()
        }
    }

    /// `getPagesTsConfigTree()`.
    fn page_ts_config_sources(&self, root_line: &[Array]) -> Result<Vec<Source>, Error> {
        let event = self.events.dispatch(|| BeforeLoadedPageTsConfigEvent {
            ts_config: Vec::new(),
        });
        let mut sources: Vec<Source> = event
            .map_err(listener_error)?
            .into_iter()
            .flat_map(|event| event.ts_config)
            .enumerate()
            .map(|(key, content)| (key.to_string(), String::new(), content))
            .collect();
        for package in &self.packages.active {
            let file = ["page.tsconfig", "Page.tsconfig"]
                .map(|name| format!("{}Configuration/{name}", package.path))
                .into_iter()
                .find(|file| self.environment.file_exists(file));
            if let Some(file) = file {
                let content = self.environment.read(&file).unwrap_or_default();
                if !is_empty(&content) {
                    sources.push((
                        format!("pagesTsConfig-package-{}", package.key),
                        file,
                        content,
                    ));
                }
            }
        }
        let site_root = root_line
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, page)| {
                let uid = uid(page);
                let site = self.sites.by_root_page_id(uid).ok()?;
                (uid != 0 && site.is_typoscript_root()).then_some((index, site))
            });
        let mut root_line = root_line;
        if let Some((index, site)) = site_root {
            root_line = &root_line[index..];
            self.add_site_sources(site, &mut sources);
        }
        for page in root_line {
            let uid = uid(page);
            if uid == 0 {
                continue;
            }
            let includes = string(page, "tsconfig_includes");
            for (key, include) in trim_explode(",", &includes, true).into_iter().enumerate() {
                let content = self.included_ts_config(include);
                if !is_empty(&content) {
                    let name = format!("pagesTsConfig-page-{uid}-includes-{key}");
                    sources.push((name, String::new(), content));
                }
            }
            let ts_config = string(page, "TSconfig");
            if !is_empty(&ts_config) {
                let name = format!("pagesTsConfig-page-{uid}-tsConfig");
                sources.push((name, String::new(), ts_config));
            }
        }
        let event = self.events.dispatch(|| ModifyLoadedPageTsConfigEvent {
            ts_config: sources
                .iter()
                .map(|(name, _, content)| (name.clone(), content.clone()))
                .collect(),
            root_line: root_line.to_vec(),
        });
        // As upstream, what the listener leaves out stays
        let changed = event.map_err(listener_error)?;
        for (name, content) in changed.into_iter().flat_map(|event| event.ts_config) {
            match sources.iter_mut().find(|(other, ..)| *other == name) {
                Some(source) => source.2 = content,
                None => sources.push((name, String::new(), content)),
            }
        }
        Ok(sources)
    }

    /// `getSitePageTsConfigTree()`.
    fn add_site_sources(&self, site: &Site, sources: &mut Vec<Source>) {
        for set in self.set_registry.get_sets(&site.sets) {
            let Some(file) = &set.pagets else {
                continue;
            };
            let file = get_file_abs_file_name(self.environment, self.packages, file);
            if !self.environment.file_exists(&file) {
                continue;
            }
            let content = self.environment.read(&file).unwrap_or_default();
            if !is_empty(&content) {
                let name = format!("pageTsConfig-set-{}", set.name.replace('/', "-"));
                sources.push((name, file, content));
            }
        }
        let file = format!(
            "{}/sites/{}/page.tsconfig",
            crate::instance::config_path(self.environment),
            site.identifier
        );
        sources.push((
            format!("pageTsConfig-site-{}", site.identifier),
            get_file_abs_file_name(self.environment, self.packages, &file),
            site.page_tsconfig.clone().unwrap_or_default(),
        ));
    }

    /// `getContentOfTsconfigFile()`.
    fn included_ts_config(&self, path: &str) -> String {
        let Some((key, name)) = path
            .strip_prefix("EXT:")
            .and_then(|path| path.split_once('/'))
            .filter(|(_, name)| !trim(name).is_empty())
        else {
            return String::new();
        };
        let Some(package) = self
            .packages
            .active
            .iter()
            .find(|package| package.key == key)
        else {
            return String::new();
        };
        let file = typo3_core::path::canonical_path(&format!("{}{name}", package.path));
        if !file.starts_with(&package.path) || !self.environment.file_exists(&file) {
            return String::new();
        }
        self.environment.read(&file).unwrap_or_default()
    }
}
