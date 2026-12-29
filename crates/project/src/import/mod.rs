//! `typo3-rust import`: a project of TYPO3 (PHP) becomes a project of TYPO3 Rust. The original is
//! only read.
//!
//! The order is `find`, settings, database, files, sites, `extensions`, `pages`, `report`. Each
//! part gets what was found, the target, and the list of findings. Without a target
//! (`--check`) it reports the same and writes nothing.

use std::fmt;
use std::path::PathBuf;

use serde::Serialize;
use typo3_configuration::Array;

pub mod database;
pub mod extensions;
pub mod files;
pub mod find;
pub mod pages;
pub mod report;
pub mod run;
pub mod settings;
pub mod sql_dump;
mod values;

/// How TYPO3 was installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    /// `config/`, `vendor/` and a web directory.
    Composer,
    /// `typo3conf/` and `typo3/` in the web directory.
    Classic,
}

/// The project that was found. All paths are canonical and inside of `root`. It has no `Debug`,
/// because the settings have passwords.
#[derive(Clone)]
pub struct Found {
    pub root: PathBuf,
    pub mode: Mode,
    /// Such as "14.3.13".
    pub version: String,
    /// The directory the web server publishes; `root` in classic mode.
    pub web: PathBuf,
    /// `None` in classic mode.
    pub vendor: Option<PathBuf>,
    /// The directory with `system/` and `sites/`: `config/` or `typo3conf/`.
    pub config: PathBuf,
    /// In loading order.
    pub packages: Vec<FoundPackage>,
    pub sites: Vec<FoundSite>,
    /// `settings.php`. It has passwords: only `Finding`s without values may name it.
    pub settings: Array,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PackageKind {
    /// Part of TYPO3.
    System,
    Extension,
    /// A library of Composer without a TYPO3 extension.
    Library,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FoundPackage {
    /// The extension key; empty for a library.
    pub key: String,
    pub composer_name: Option<String>,
    pub version: Option<String>,
    /// `None` when it lies outside of the project, which a finding names.
    pub path: Option<PathBuf>,
    pub kind: PackageKind,
    pub is_active: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FoundSite {
    pub identifier: String,
    pub directory: PathBuf,
    pub base: String,
    pub root_page: i64,
    pub languages: Vec<FoundLanguage>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FoundLanguage {
    pub id: i64,
    pub title: String,
    pub base: String,
    pub is_enabled: bool,
}

/// Where the import writes.
#[derive(Debug, Clone)]
pub struct Target {
    /// The new project, with `typo3-rust.json`.
    pub directory: PathBuf,
    pub instance: PathBuf,
    /// For the extensions of the project.
    pub packages: PathBuf,
    /// The checkout of TYPO3 Rust.
    pub repository: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Area {
    Project,
    Settings,
    Database,
    Files,
    Sites,
    Extensions,
    Pages,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Severity {
    /// What counts for a person, before the details.
    Summary,
    /// Does not work in the new project.
    Unsupported,
    /// Somebody has to decide or to do something.
    Decision,
    /// Good to know.
    Note,
    /// Taken over.
    Taken,
}

/// Something the user learns about the import. No text has a password or another secret value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub area: Area,
    pub severity: Severity,
    /// What it is about: a setting, a table, an extension, a URL.
    pub subject: String,
    pub detail: String,
    /// What to do, as a sentence. Commands are in backticks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    /// Something that protected the original does not do so here.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_protection: bool,
    /// The file below the original project, with its line: `config/system/additional.php:12`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
}

impl Finding {
    pub fn new(
        area: Area,
        severity: Severity,
        subject: impl Into<String>,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            area,
            severity,
            subject: subject.into(),
            detail: detail.into(),
            action: None,
            place: None,
            is_protection: false,
        }
    }

    /// Marks something that protected the original.
    pub fn protection(mut self) -> Self {
        self.is_protection = true;
        self
    }

    pub fn action(mut self, action: impl Into<String>) -> Self {
        self.action = Some(action.into());
        self
    }

    pub fn place(mut self, file: impl fmt::Display, line: usize) -> Self {
        self.place = Some(format!("{file}:{line}"));
        self
    }
}

/// All findings, in the order they were made.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Findings(pub Vec<Finding>);

impl Findings {
    pub fn push(&mut self, finding: Finding) {
        self.0.push(finding);
    }

    pub fn has(&self, severity: Severity) -> bool {
        self.0.iter().any(|finding| finding.severity == severity)
    }
}
