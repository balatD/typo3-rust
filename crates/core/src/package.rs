//! The parts of `TYPO3\CMS\Core\Package\PackageManager` that resolve active packages.

#[derive(Debug, Clone)]
pub struct Package {
    pub key: String,
    pub composer_name: Option<String>,
    /// Absolute package path ending with "/".
    pub path: String,
}

#[derive(Debug, Clone, Default)]
pub struct PackageManager {
    /// Active packages in loading order.
    pub active: Vec<Package>,
}

impl PackageManager {
    fn key_from_composer_name<'a>(&'a self, name: &'a str) -> &'a str {
        self.active
            .iter()
            .find(|package| package.composer_name.as_deref() == Some(name))
            .map_or(name, |package| package.key.as_str())
    }

    /// `getPackage()` by extension key or composer name.
    pub fn get(&self, key: &str) -> Option<&Package> {
        let key = self.key_from_composer_name(key);
        self.active.iter().find(|package| package.key == key)
    }

    /// `isPackageActive()`, which is what `ExtensionManagementUtility::isLoaded()` asks.
    pub fn is_active(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    /// `extractPackageKeyFromPackagePath()`: the key or composer name in "EXT:<key>/…".
    pub fn extract_package_key_from_package_path(&self, path: &str) -> Option<&str> {
        let rest = path.strip_prefix("EXT:")?;
        self.active
            .iter()
            .map(|package| package.key.as_str())
            .chain(self.active.iter().filter_map(|package| package.composer_name.as_deref()))
            .find(|key| !key.is_empty() && rest.strip_prefix(key).is_some_and(|tail| tail.starts_with('/')))
    }
}
