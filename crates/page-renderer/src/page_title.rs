//! `core/Classes/PageTitle`: `PageTitleProviderManager` with the core providers and seo's
//! `SeoTitlePageTitleProvider`.

use indexmap::IndexMap;
use typo3_php::{Array, Key, Value};

use crate::error::{Error, Result};
use crate::ordering::order_by_dependencies;
use crate::util::{key_string, to_string, trim_explode};

pub const RECORD_PAGE_TITLE_PROVIDER: &str = "TYPO3\\CMS\\Core\\PageTitle\\RecordPageTitleProvider";
pub const RECORD_TITLE_PROVIDER: &str = "TYPO3\\CMS\\Core\\PageTitle\\RecordTitleProvider";
pub const SEO_TITLE_PAGE_TITLE_PROVIDER: &str =
    "TYPO3\\CMS\\Seo\\PageTitle\\SeoTitlePageTitleProvider";

/// A page title provider of an extension (`PageTitleProviderInterface`).
pub trait PageTitleProvider {
    /// `getTitle()` for the page record of the request.
    fn title(&self, page_record: &Array) -> String;
}

/// The page title providers (container services in PHP) and the cache of titles found.
pub struct PageTitleProviderManager {
    /// The title of the `RecordTitleProvider` singleton, set by plugins.
    pub record_title: String,
    /// Whether seo's provider class exists.
    pub seo: bool,
    custom: IndexMap<String, Box<dyn PageTitleProvider>>,
    page_title_cache: IndexMap<String, String>,
}

/// `TypoScriptService::convertTypoScriptArrayToPlainArray()`.
pub fn convert_typoscript_array_to_plain_array(typoscript: &Array) -> Array {
    let mut result = typoscript.clone();
    for (key, value) in typoscript.iter() {
        let key_text = key_string(key);
        let Some(without_dot) = key_text.strip_suffix('.') else {
            continue;
        };
        let without_dot = Key::from(without_dot);
        let node_value = result
            .get(&without_dot)
            .filter(|value| !value.is_null())
            .cloned();
        if let Value::Array(nested) = value {
            let mut converted = convert_typoscript_array_to_plain_array(nested);
            if let Some(node_value) = node_value {
                converted.insert("_typoScriptNodeValue", node_value);
            }
            result.insert(without_dot, converted);
            result.remove(key);
        } else {
            result.insert(without_dot, Value::Null);
        }
    }
    result
}

fn page_record_string(page_record: &Array, field: &str) -> String {
    page_record
        .get(&Key::from(field))
        .map(to_string)
        .unwrap_or_default()
}

impl Default for PageTitleProviderManager {
    fn default() -> Self {
        Self::new(false)
    }
}

impl PageTitleProviderManager {
    pub fn new(seo: bool) -> Self {
        Self {
            record_title: String::new(),
            seo,
            custom: IndexMap::new(),
            page_title_cache: IndexMap::new(),
        }
    }

    /// Registers the provider service of an extension under its class name.
    pub fn add_provider(&mut self, class: &str, provider: Box<dyn PageTitleProvider>) {
        self.custom.insert(class.into(), provider);
    }

    fn known_class(&self, class: &str) -> Option<String> {
        let builtin = [RECORD_PAGE_TITLE_PROVIDER, RECORD_TITLE_PROVIDER]
            .into_iter()
            .chain(self.seo.then_some(SEO_TITLE_PAGE_TITLE_PROVIDER))
            .map(str::to_string);
        builtin
            .chain(self.custom.keys().cloned())
            .find(|known| known.eq_ignore_ascii_case(class))
    }

    fn provider_title(&self, class: &str, page_record: &Array) -> String {
        match class {
            RECORD_PAGE_TITLE_PROVIDER => page_record_string(page_record, "title"),
            RECORD_TITLE_PROVIDER => self.record_title.clone(),
            SEO_TITLE_PAGE_TITLE_PROVIDER => page_record_string(page_record, "seo_title"),
            _ => self
                .custom
                .get(class)
                .map(|provider| provider.title(page_record))
                .unwrap_or_default(),
        }
    }

    /// `getTitle()` with the TypoScript config array and the page record of the request.
    pub fn title(&mut self, typoscript_config: &Array, page_record: &Array) -> Result<String> {
        self.title_with(typoscript_config, page_record, |_| Ok(None))
    }

    /// `title()` with the titles of the classes the manager does not know: `None` skips a class,
    /// as PHP skips one that is no provider.
    pub fn title_with<E: From<Error>>(
        &mut self,
        typoscript_config: &Array,
        page_record: &Array,
        mut provided: impl FnMut(&str) -> std::result::Result<Option<String>, E>,
    ) -> std::result::Result<String, E> {
        let config = convert_typoscript_array_to_plain_array(typoscript_config);
        let providers = match config.get(&Key::from("pageTitleProviders")) {
            Some(Value::Array(providers)) => providers.clone(),
            _ => Array::new(),
        };
        let providers = set_provider_order(&providers)?;
        let mut page_title = String::new();
        for id in order_by_dependencies(&providers)? {
            let Some(Value::Array(configuration)) = providers.get(&id) else {
                continue;
            };
            let Some(Value::String(class)) = configuration.get(&Key::from("provider")) else {
                continue;
            };
            let class = String::from_utf8_lossy(class).into_owned();
            page_title = match self.known_class(&class) {
                Some(known) if known == class => self.provider_title(&class, page_record),
                Some(_) => {
                    // `is_subclass_of()` ignores case, the container does not.
                    return Err(Error::new(
                        "ServiceNotFoundException",
                        0,
                        format!("You have requested a non-existent service \"{class}\"."),
                    )
                    .into());
                }
                None => match provided(&class)? {
                    Some(title) => title,
                    None => continue,
                },
            };
            if crate::util::truthy(&page_title) {
                self.page_title_cache.insert(class, page_title.clone());
                break;
            }
            page_title = self
                .page_title_cache
                .get(&class)
                .cloned()
                .unwrap_or_default();
            if !page_title.is_empty() {
                self.page_title_cache.insert(class, page_title.clone());
                break;
            }
        }
        Ok(page_title)
    }

    /// `getPageTitleCache()`: provider class => title.
    pub fn page_title_cache(&self) -> &IndexMap<String, String> {
        &self.page_title_cache
    }

    /// `setPageTitleCache()`, restored from the page cache.
    pub fn set_page_title_cache(&mut self, cache: IndexMap<String, String>) {
        self.page_title_cache = cache;
    }
}

/// `setProviderOrder()`: comma separated "before"/"after" values become lists.
fn set_provider_order(providers: &Array) -> Result<Array> {
    let mut result = Array::new();
    for (provider, configuration) in providers.iter() {
        let Value::Array(configuration) = configuration else {
            result.insert(provider.clone(), configuration.clone());
            continue;
        };
        let mut configuration = configuration.clone();
        for (relation, code) in [("before", 1535803185), ("after", 1535803186)] {
            match configuration.get(&Key::from(relation)) {
                None | Some(Value::Null) | Some(Value::Array(_)) => {}
                Some(Value::String(value)) => {
                    let list: Array = trim_explode(",", &String::from_utf8_lossy(value), true)
                        .into_iter()
                        .map(Value::from)
                        .collect();
                    configuration.insert(relation, list);
                }
                Some(_) => {
                    return Err(Error::new(
                        "UnexpectedValueException",
                        code,
                        format!(
                            "The specified \"{relation}\" order configuration for provider \"{}\" is invalid.",
                            key_string(provider)
                        ),
                    ));
                }
            }
        }
        result.insert(provider.clone(), configuration);
    }
    Ok(result)
}
