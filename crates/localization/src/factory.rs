//! `LocalizationFactory` and the instance state it shares with the other services: the
//! Symfony translator, the `l10n` cache and the runtime cache.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;
use typo3_core::{Environment, PackageManager};
use typo3_php::{Array, Value, Warning, Warnings, pcre};

use crate::translator::{KeyedList, Translator};
use crate::{Configuration, Error, Locale, Locales, domain};

/// A label: a text or plural forms by index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Label {
    Text(String),
    Plural(IndexMap<i64, String>),
}

/// The labels of one file or domain in one locale (`TranslationLabel`).
pub type Labels = IndexMap<String, Label>;

/// The locale argument of `getParsedData()` and the factories.
#[derive(Debug, Clone, Copy)]
pub enum LocaleArgument<'a> {
    /// `null`: "en" with the fallback "default".
    None,
    /// A language key, used without dependencies.
    Key(&'a str),
    Locale(&'a Locale),
}

/// `BeforeLabelResourceResolvedEvent`: listeners may change the domains of a package.
pub struct BeforeLabelResourceResolvedEvent {
    pub package_key: String,
    pub domains: IndexMap<String, String>,
}

type Listener = Box<dyn Fn(&mut BeforeLabelResourceResolvedEvent)>;

const MOVED_FILES: [(&str, &str); 8] = [
    (
        "EXT:core/Resources/Private/Language/locallang_t3lib_fullsearch.xlf",
        "EXT:lowlevel/Resources/Private/Language/Modules/database_integrity.xlf",
    ),
    (
        "EXT:dashboard/Resources/Private/Language/locallang_tca.xlf",
        "EXT:dashboard/Resources/Private/Language/db.xlf",
    ),
    (
        "EXT:filemetadata/Resources/Private/Language/locallang_tca.xlf",
        "EXT:filemetadata/Resources/Private/Language/db.xlf",
    ),
    (
        "EXT:impexp/Resources/Private/Language/locallang_tca.xlf",
        "EXT:impexp/Resources/Private/Language/db.xlf",
    ),
    (
        "EXT:linkvalidator/Resources/Private/Language/locallang.xlf",
        "EXT:linkvalidator/Resources/Private/Language/db.xlf",
    ),
    (
        "EXT:seo/Resources/Private/Language/locallang_tca.xlf",
        "EXT:seo/Resources/Private/Language/db.xlf",
    ),
    (
        "EXT:webhooks/Resources/Private/Language/Modules/webhooks.xlf",
        "EXT:webhooks/Resources/Private/Language/module.xlf",
    ),
    (
        "EXT:reactions/Resources/Private/Language/Modules/webhooks.xlf",
        "EXT:reactions/Resources/Private/Language/module.xlf",
    ),
];

const DEPRECATED_FILES: [&str; 25] = [
    "EXT:backend/Resources/Private/Language/locallang_view_help.xlf",
    "EXT:backend/Resources/Private/Language/locallang_sitesettings_module.xlf",
    "EXT:backend/Resources/Private/Language/locallang_siteconfiguration_module.xlf",
    "EXT:backend/Resources/Private/Language/locallang_mod.xlf",
    "EXT:belog/Resources/Private/Language/locallang_mod.xlf",
    "EXT:beuser/Resources/Private/Language/locallang_mod.xlf",
    "EXT:core/Resources/Private/Language/locallang_mod_usertools.xlf",
    "EXT:core/Resources/Private/Language/locallang_mod_system.xlf",
    "EXT:core/Resources/Private/Language/locallang_mod_site.xlf",
    "EXT:core/Resources/Private/Language/locallang_mod_file.xlf",
    "EXT:core/Resources/Private/Language/locallang_mod_help.xlf",
    "EXT:core/Resources/Private/Language/locallang_mod_admintools.xlf",
    "EXT:core/Resources/Private/Language/locallang_tsfe.xlf",
    "EXT:dashboard/Resources/Private/Language/locallang_mod.xlf",
    "EXT:extensionmanager/Resources/Private/Language/locallang_mod.xlf",
    "EXT:form/Resources/Private/Language/locallang_module.xlf",
    "EXT:indexed_search/Resources/Private/Language/locallang_mod.xlf",
    "EXT:install/Resources/Private/Language/ModuleInstallUpgrade.xlf",
    "EXT:install/Resources/Private/Language/ModuleInstallSettings.xlf",
    "EXT:install/Resources/Private/Language/ModuleInstallMaintenance.xlf",
    "EXT:install/Resources/Private/Language/ModuleInstallEnvironment.xlf",
    "EXT:install/Resources/Private/Language/BackendModule.xlf",
    "EXT:info/Resources/Private/Language/locallang_mod_web_info.xlf",
    "EXT:linkvalidator/Resources/Private/Language/Module/locallang_mod.xlf",
    "EXT:recycler/Resources/Private/Language/locallang_mod.xlf",
];

#[derive(Default)]
pub(crate) struct State {
    pub(crate) translator: Translator,
    /// `cache.l10n`: parsed labels and the domains of packages.
    pub(crate) labels_cache: HashMap<String, Labels>,
    pub(crate) domains_cache: HashMap<String, IndexMap<String, String>>,
    /// `cache.runtime` entries of `LocalizationFactory`.
    pub(crate) loaded_files: HashSet<String>,
    pub(crate) added_resources: HashSet<String>,
    /// `cache.runtime` entries of `LanguageService`, shared by all instances.
    pub(crate) label_files: HashMap<String, Array>,
    /// Resolved labels; `null` results are not cached, as `TransientMemoryBackend::get()`
    /// cannot tell a stored `null` from a miss.
    pub(crate) labels: HashMap<String, String>,
    pub(crate) diagnostics: Vec<Warning>,
}

/// One TYPO3 instance as the localization sees it: environment, active packages,
/// configuration, and the state of the services the DI container shares.
pub struct Localization {
    pub environment: Environment,
    pub packages: PackageManager,
    /// `Environment::getLabelsPath()`.
    pub labels_path: String,
    pub configuration: Configuration,
    pub locales: Locales,
    listeners: Vec<Listener>,
    pub(crate) state: RefCell<State>,
}

/// PHP's `serialize()` of a list of strings.
fn serialize(list: &KeyedList) -> String {
    let mut out = format!("a:{}:{{", list.len());
    for (key, value) in list {
        out.push_str(&format!("i:{key};s:{}:\"{value}\";", value.len()));
    }
    out + "}"
}

/// `parseIcuPlural()`: the forms of "{0, plural, one {…} other {…}}".
pub fn parse_icu_plural(icu: &str) -> IndexMap<i64, String> {
    let mut plurals = IndexMap::new();
    let Ok(Some(captures)) = pcre::preg_match(br"/\{0, plural,(.+)\}$/", icu.as_bytes()) else {
        return plurals;
    };
    let content = typo3_php::string::trim(captures.get(1).unwrap_or_default()).to_vec();
    for form in pcre::preg_match_all(br"/(\w+)\s*\{([^}]+)\}/", &content).unwrap_or_default() {
        let index = match form.get(1).unwrap_or_default() {
            b"one" => 0,
            b"other" => 1,
            _ => plurals.len() as i64,
        };
        plurals.insert(
            index,
            String::from_utf8_lossy(form.get(2).unwrap_or_default()).into_owned(),
        );
    }
    plurals
}

impl Localization {
    pub fn new(
        environment: Environment,
        packages: PackageManager,
        labels_path: String,
        configuration: Configuration,
    ) -> Self {
        let locales = Locales::new(&configuration);
        let state = State {
            translator: {
                let mut translator = Translator::default();
                translator
                    .set_fallback_locales(vec![(0, "default".into())])
                    .expect("valid locale");
                translator
            },
            ..State::default()
        };
        Self {
            environment,
            packages,
            labels_path,
            configuration,
            locales,
            listeners: Vec::new(),
            state: RefCell::new(state),
        }
    }

    /// Registers a `BeforeLabelResourceResolvedEvent` listener.
    pub fn add_listener(
        &mut self,
        listener: impl Fn(&mut BeforeLabelResourceResolvedEvent) + 'static,
    ) {
        self.listeners.push(Box::new(listener));
    }

    pub(crate) fn dispatch(&self, event: &mut BeforeLabelResourceResolvedEvent) {
        for listener in &self.listeners {
            listener(event);
        }
    }

    /// Takes the PHP warnings and deprecations (`E_USER_DEPRECATED`) raised so far.
    pub fn take_diagnostics(&self) -> Vec<Warning> {
        std::mem::take(&mut self.state.borrow_mut().diagnostics)
    }

    pub(crate) fn warn(&self, message: impl Into<String>) {
        Warnings(&mut self.state.borrow_mut().diagnostics).warning(message);
    }

    pub(crate) fn deprecate(&self, message: impl Into<String>) {
        Warnings(&mut self.state.borrow_mut().diagnostics).deprecated(message);
    }

    /// `isLanguageFileDeprecated()`.
    pub fn is_language_file_deprecated(&self, file_reference: &str) -> bool {
        DEPRECATED_FILES.contains(&file_reference)
            || MOVED_FILES
                .iter()
                .any(|(moved, _)| *moved == file_reference)
    }

    /// `getParsedData()`: the labels of a file or domain in a locale, with its fallbacks merged in.
    pub fn get_parsed_data(
        &self,
        file_reference: &str,
        locale: LocaleArgument,
        renew_cache: bool,
    ) -> Result<Labels, Error> {
        let locale = match locale {
            LocaleArgument::None => Locale::new("en", Some(vec!["default".into()])),
            LocaleArgument::Key(key) => Locale::new(key, None),
            LocaleArgument::Locale(locale) => locale.clone(),
        };
        let language_key = locale.name();
        let (file_reference, domain_name, fallbacks) =
            self.compute_file_domain_and_fallbacks(file_reference, &locale);
        let cache_identifier = format!("{domain_name}{language_key}{}", serialize(&fallbacks));
        if !renew_cache
            && let Some(labels) = self.state.borrow().labels_cache.get(&cache_identifier)
        {
            return Ok(labels.clone());
        }
        for (_, language) in &fallbacks {
            self.load_files_into_translator(&file_reference, language, &domain_name)?;
        }
        let labels = {
            let mut state = self.state.borrow_mut();
            let state = &mut *state;
            if state.translator.fallback_locales() != &fallbacks {
                state.translator.set_fallback_locales(fallbacks)?;
            }
            let require_approved = self.configuration.require_approved_localizations;
            let catalogue = state.translator.catalogue(
                &self.environment,
                require_approved,
                language_key,
                &mut state.diagnostics,
            )?;
            let mut labels = Labels::new();
            for messages in catalogue.chain(&domain_name) {
                for (key, value) in messages {
                    let label = if value.contains("{0, plural,") {
                        Label::Plural(parse_icu_plural(value))
                    } else {
                        Label::Text(value.clone())
                    };
                    labels.insert(key.clone(), label);
                }
            }
            labels
        };
        self.state
            .borrow_mut()
            .labels_cache
            .insert(cache_identifier, labels.clone());
        Ok(labels)
    }

    fn compute_file_domain_and_fallbacks(
        &self,
        file_reference: &str,
        locale: &Locale,
    ) -> (String, String, KeyedList) {
        if DEPRECATED_FILES.contains(&file_reference) {
            self.deprecate(format!(
                "The file \"{file_reference}\" is deprecated. Please use a label from a different language file instead."
            ));
        }
        let mut file_reference = file_reference.to_string();
        if let Some((_, moved)) = MOVED_FILES.iter().find(|(old, _)| *old == file_reference) {
            self.deprecate(format!("The file {file_reference} has been moved to {moved}. Please update your code accordingly."));
            file_reference = moved.to_string();
        }
        let file_reference = self.map_domain_to_file_name(&file_reference);
        let domain_name = domain::map_file_name_to_domain(&file_reference);
        (
            file_reference,
            domain_name,
            compute_all_language_keys(locale),
        )
    }

    fn load_files_into_translator(
        &self,
        file_reference: &str,
        language_key: &str,
        domain_name: &str,
    ) -> Result<(), Error> {
        let loaded = format!("{file_reference}-{language_key}-{domain_name}");
        if self.state.borrow().loaded_files.contains(&loaded) {
            return Ok(());
        }
        ignore_file_not_found(self.add_file_reference_to_translator(
            file_reference,
            language_key,
            domain_name,
        ))?;
        for override_file in self.override_file_paths(file_reference, language_key) {
            ignore_file_not_found(self.add_file_reference_to_translator(
                &override_file,
                language_key,
                domain_name,
            ))?;
        }
        self.state.borrow_mut().loaded_files.insert(loaded);
        Ok(())
    }

    fn add_file_reference_to_translator(
        &self,
        file_reference: &str,
        locale: &str,
        domain_name: &str,
    ) -> Result<(), Error> {
        let Some(source_path) = self.resolve_file_reference(file_reference, locale)? else {
            return Ok(());
        };
        let identifier = format!("{source_path}-{locale}-{domain_name}");
        let mut state = self.state.borrow_mut();
        if !state.added_resources.contains(&identifier) {
            let file_name = typo3_php::standard::basename(&source_path);
            let extension = file_name.rfind('.').map_or("", |dot| &file_name[dot + 1..]);
            state.translator.add_resource(
                if extension.is_empty() {
                    "xlf"
                } else {
                    extension
                },
                &source_path,
                locale,
                domain_name,
            )?;
            state.added_resources.insert(identifier);
        }
        Ok(())
    }
}

pub(crate) const FILE_NOT_FOUND: &str =
    "TYPO3\\CMS\\Core\\Localization\\Exception\\FileNotFoundException";

fn ignore_file_not_found(result: Result<(), Error>) -> Result<(), Error> {
    match result {
        Err(Error::Exception { class, .. }) if class == FILE_NOT_FOUND => Ok(()),
        other => other,
    }
}

/// `computeAllLanguageKeys()`: the locale, its dependencies, "en" and "default", with the keys
/// `array_unique()` leaves.
fn compute_all_language_keys(locale: &Locale) -> KeyedList {
    if locale.name() == "default" {
        return vec![(0, "default".into())];
    }
    let mut dependencies: Vec<&str> = locale.dependencies().iter().map(String::as_str).collect();
    if let Some(position) = dependencies.iter().position(|d| *d == "default") {
        dependencies.remove(position);
    }
    let all = std::iter::once(locale.name())
        .chain(dependencies)
        .chain(["en", "default"]);
    let mut unique: KeyedList = Vec::new();
    for (index, language) in all.enumerate() {
        if !unique.iter().any(|(_, known)| known == language) {
            unique.push((index as i64, language.to_string()));
        }
    }
    unique
}

/// Labels as the PHP array `LanguageService` works on.
pub(crate) fn labels_to_array(labels: &Labels) -> Array {
    labels
        .iter()
        .map(|(key, label)| {
            let value = match label {
                Label::Text(text) => Value::String(text.as_bytes().to_vec()),
                Label::Plural(forms) => Value::Array(
                    forms
                        .iter()
                        .map(|(index, text)| {
                            (
                                typo3_php::Key::Int(*index),
                                Value::String(text.as_bytes().to_vec()),
                            )
                        })
                        .collect(),
                ),
            };
            (key.as_str(), value)
        })
        .collect()
}
