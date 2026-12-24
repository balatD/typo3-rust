//! `TYPO3_CONF_VARS` before `ext_localconf.php`, the cache identifiers of an instance and values
//! that depend on the machine.

use md5::{Digest, Md5};
use typo3_core::Package;
use typo3_php::standard::strnatcmp_ex;
use typo3_site::locale::Locale;
use typo3_site::value::merge_recursive_with_overrule;

use crate::packages::TYPO3_VERSION;
use crate::{Array, Error, Value, load};

/// In `GFX`: the one setting that is replaced as a whole.
pub(crate) const STRIP_PARAMETERS: &str = "processor_stripColorProfileParameters";

/// `ConfigurationManager::getMergedLocalConfiguration()`: the default configuration with the
/// settings of the instance.
pub fn configuration(core: &Package, settings: &Array) -> Result<Array, Error> {
    let Some(Value::Array(mut configuration)) = load(core, "Configuration/DefaultConfiguration")?
    else {
        return Err(Error::new("The default configuration is missing."));
    };
    // The parameters of the settings replace the default ones instead of extending them
    if let Some(parameters) = settings
        .get("GFX")
        .and_then(|graphics| graphics.get(STRIP_PARAMETERS))
        .filter(|parameters| !parameters.is_null())
        && let Some(Value::Array(graphics)) = configuration.get_mut("GFX")
    {
        graphics.insert(STRIP_PARAMETERS, parameters.clone());
    }
    merge_recursive_with_overrule(&mut configuration, settings);
    Ok(configuration)
}

/// `Environment::getLabelsPath()` of an instance without Composer.
pub fn labels_path(public_path: &str) -> String {
    format!("{public_path}/typo3conf/l10n")
}

/// Stands for `PackageManager::getCacheIdentifier()`: changes with the packages, their versions
/// and paths. PHP has a hash of the file that lists them.
pub fn packages_identifier<'p>(
    packages: impl IntoIterator<Item = (&'p str, &'p str, &'p str)>,
) -> String {
    let mut hash = Md5::new();
    for (key, version, path) in packages {
        hash.update(format!("{key}\0{version}\0{path}\0"));
    }
    hash.finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// `PackageDependentCacheIdentifier` for an instance.
pub struct CacheIdentifier<'i> {
    pub project_path: &'i str,
    /// `PackageManager::getCacheIdentifier()`, here [`packages_identifier()`].
    pub packages: &'i str,
}

impl CacheIdentifier<'_> {
    fn hash(&self, additional: &str) -> String {
        typo3_typoscript::xxh3(&format!(
            "{TYPO3_VERSION}{}{}{additional}",
            self.project_path, self.packages
        ))
    }

    /// `IconRegistry::getBackendIconsCacheIdentifier()`.
    pub fn backend_icons(&self) -> String {
        format!("BackendIcons_{}", self.hash(""))
    }

    pub fn javascript_language_domain(&self) -> String {
        self.hash("JavaScriptLanguageDomain")
    }
}

/// `Locales::getAllSystemLocales()` for the output of `locale -a`.
pub fn system_locales(output: &str) -> Vec<String> {
    let output = output.strip_suffix('\n').unwrap_or(output);
    let mut lines: Vec<&str> = output.split('\n').collect();
    lines.sort_by(|a, b| strnatcmp_ex(a.as_bytes(), b.as_bytes(), false).cmp(&0));
    let mut names = Vec::new();
    let mut locales = Vec::new();
    for line in lines {
        let locale = Locale::new(line);
        if matches!(locale.posix_code_set(), Some("C" | "POSIX"))
            || names.iter().any(|name| name == locale.name())
        {
            continue;
        }
        names.push(locale.name().to_string());
        locales.push(line.to_string());
    }
    locales
}
