//! The page TSconfig of the current page in the frontend
//! (`DatabaseRecordLinkBuilder::getPageTsConfig()`): the sources `TsConfigTreeBuilder`
//! collects from packages, site sets, the site and the root line.

use std::rc::Rc;

use typo3_core::path::{DEFAULT_FILE_DENY_PATTERN, FileNameValidator, get_file_abs_file_name};
use typo3_core::php::{trim, trim_explode};
use typo3_page::{Field, Record};
use typo3_site::Site;
use typo3_typoscript::include_tree::Context;
use typo3_typoscript::{TypoScriptArray, page_ts_config};

use crate::Error;
use crate::services::{Services, page_error};

/// Name, path and content of a source.
type Source = (String, String, String);

fn string(record: &Record, field: &str) -> String {
    record.get(field).map(Field::as_string).unwrap_or_default()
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
        let root_line: Vec<&Record> = root_line.iter().rev().collect();
        let page_id = root_line
            .last()
            .and_then(|page| page.get("uid"))
            .map_or(0, Field::as_int);
        let page = self
            .page_repository()
            .get_raw_record("pages", page_id, &["*"])
            .map_err(page_error)?
            .unwrap_or_default();
        let matcher = crate::conditions::page_ts_config_matcher(
            &self.conditions,
            self.site.as_deref(),
            page_id,
            &page,
            &root_line,
        )?;
        let settings = self
            .site
            .as_ref()
            .map(|site| site.typoscript_site(&self.set_registry).settings)
            .unwrap_or_default();
        let context = Context {
            environment: self.environment.clone(),
            packages: self.packages.clone(),
            file_name_validator: FileNameValidator::new(DEFAULT_FILE_DENY_PATTERN),
            ..Context::default()
        };
        let page_ts_config = page_ts_config::create(
            &context,
            &self.page_ts_config_sources(&root_line),
            &settings,
            &mut matcher.evaluator(),
        )
        .map_err(|error| Error::exception(error.code, error.message))?;
        Ok(Rc::new(page_ts_config))
    }

    /// `getPagesTsConfigTree()`.
    fn page_ts_config_sources(&self, root_line: &[&Record]) -> Vec<Source> {
        let mut sources = Vec::new();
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
                let uid = page.get("uid").map_or(0, Field::as_int);
                let site = self.sites.by_root_page_id(uid).ok()?;
                (uid != 0 && site.is_typoscript_root()).then_some((index, site))
            });
        let mut root_line = root_line;
        if let Some((index, site)) = site_root {
            root_line = &root_line[index..];
            self.add_site_sources(site, &mut sources);
        }
        for page in root_line {
            let uid = page.get("uid").map_or(0, Field::as_int);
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
        sources
    }

    /// `getSitePageTsConfigTree()`.
    fn add_site_sources(&self, site: &Site, sources: &mut Vec<Source>) {
        for set in self.set_registry.get_sets(&site.sets) {
            let Some(file) = &set.pagets else {
                continue;
            };
            let file = get_file_abs_file_name(&self.environment, &self.packages, file);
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
            crate::instance::config_path(&self.environment),
            site.identifier
        );
        sources.push((
            format!("pageTsConfig-site-{}", site.identifier),
            get_file_abs_file_name(&self.environment, &self.packages, &file),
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
