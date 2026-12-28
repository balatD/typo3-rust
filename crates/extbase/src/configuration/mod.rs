//! `TYPO3\CMS\Extbase\Configuration`: `ConfigurationManager` with `FrontendConfigurationManager`
//! and `BackendConfigurationManager` (TypoScript of the plugin, FlexForm settings, storage pages).

mod backend;
mod frontend;

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use indexmap::IndexMap;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

pub use backend::current_page_id;

use crate::mvc::PluginContent;
use crate::{Error, Extbase, Result};

/// `ConfigurationManagerInterface::CONFIGURATION_TYPE_*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigurationType {
    /// `persistence`, `view`, `mvc` and `controllerConfiguration` of the plugin, without dots.
    Framework,
    Settings,
    /// The whole setup, with dots.
    FullTypoScript,
}

/// The configuration of the plugin that currently runs.
pub struct ConfigurationManager {
    extbase: Weak<Extbase>,
    current: RefCell<Current>,
    content: RefCell<Option<Rc<PluginContent>>>,
    cache: RefCell<IndexMap<String, Array>>,
}

#[derive(Default)]
struct Current {
    configuration: Array,
    record: Array,
}

impl ConfigurationManager {
    pub(crate) fn new(extbase: Weak<Extbase>) -> Self {
        Self {
            extbase,
            current: RefCell::default(),
            content: RefCell::default(),
            cache: RefCell::default(),
        }
    }

    /// `getConfiguration()`; without extension and plugin that of the current plugin.
    pub fn get_configuration(
        &self,
        configuration_type: ConfigurationType,
        extension_name: Option<&str>,
        plugin_name: Option<&str>,
    ) -> Result<Array> {
        let extbase = self
            .extbase
            .upgrade()
            .ok_or_else(|| Error::unsupported("configuration after the end of the request"))?;
        if configuration_type == ConfigurationType::FullTypoScript {
            return Ok((*extbase.services().typoscript_setup()?).clone());
        }
        let framework = self.framework(&extbase, extension_name, plugin_name)?;
        Ok(match configuration_type {
            ConfigurationType::Settings => array_at(&framework, &["settings"]),
            _ => framework,
        })
    }

    fn framework(
        &self,
        extbase: &Rc<Extbase>,
        extension_name: Option<&str>,
        plugin_name: Option<&str>,
    ) -> Result<Array> {
        let current = self.current.borrow();
        let is_frontend = extbase.services().request().is_frontend();
        let key = if is_frontend {
            // Upstream does not tell the names of the current plugin from explicit ones.
            let name = |given: Option<&str>, name: &str| {
                given.map_or_else(|| text(current.configuration.at(&[name])), str::to_owned)
            };
            format!(
                "{}_{}",
                name(extension_name, "extensionName"),
                name(plugin_name, "pluginName")
            )
            .to_ascii_lowercase()
        } else {
            format!("{extension_name:?} {plugin_name:?}")
        };
        if let Some(cached) = self.cache.borrow().get(&key) {
            return Ok(cached.clone());
        }
        let plugin = Plugin {
            configuration: &current.configuration,
            record: &current.record,
            extension_name,
            plugin_name,
        };
        let configuration = if is_frontend {
            frontend::configuration(extbase, &plugin)?
        } else {
            backend::configuration(extbase, &plugin)?
        };
        self.cache.borrow_mut().insert(key, configuration.clone());
        Ok(configuration)
    }

    /// The `currentContentObject` attribute: the content object the current plugin runs in, `None`
    /// in modules.
    pub fn plugin_content(&self) -> Option<Rc<PluginContent>> {
        self.content.borrow().clone()
    }

    pub(crate) fn set_plugin_content(&self, content: &PluginContent) {
        *self.content.borrow_mut() = Some(Rc::new(content.clone()));
    }

    /// `setConfiguration()`: the TypoScript of the plugin's content object and the record it
    /// renders (`currentContentObject`), whose FlexForm overrides the settings.
    pub fn set_configuration(&self, configuration: &Array, record: Option<&Array>) -> Result<()> {
        *self.current.borrow_mut() = Current {
            configuration: configuration.clone(),
            record: record.cloned().unwrap_or_default(),
        };
        self.cache.borrow_mut().clear();
        Ok(())
    }
}

/// The current plugin and the plugin whose configuration is asked for.
struct Plugin<'a> {
    configuration: &'a Array,
    record: &'a Array,
    extension_name: Option<&'a str>,
    plugin_name: Option<&'a str>,
}

impl Plugin<'_> {
    /// Whether the current plugin is meant.
    fn is_current(&self) -> bool {
        let same = |given: Option<&str>, name: &str| match self.configuration.at(&[name]) {
            None | Some(Value::Null) => given.is_none(),
            Some(value) => given.is_some() && value.as_str() == given,
        };
        self.extension_name.is_none()
            || same(self.extension_name, "extensionName") && same(self.plugin_name, "pluginName")
    }

    /// `getPluginConfiguration()` below "plugin." or "module.", merged with the configuration of
    /// the content object for the current plugin; the extension and plugin name.
    fn typoscript(&self, setup: &Array, scope: &str) -> (Array, String, String) {
        let is_current = self.is_current();
        let (extension, plugin) = if is_current {
            (
                text(self.configuration.at(&["extensionName"])),
                text(self.configuration.at(&["pluginName"])),
            )
        } else {
            (
                self.extension_name.unwrap_or_default().to_owned(),
                self.plugin_name.unwrap_or_default().to_owned(),
            )
        };
        let part = |name: String| match setup.at(&[scope, &format!("tx_{name}.")]) {
            Some(Value::Array(part)) => to_plain_array(part),
            _ => Array::new(),
        };
        let mut configuration = part(extension.to_ascii_lowercase());
        merge(
            &mut configuration,
            &part(format!("{extension}_{plugin}").to_ascii_lowercase()),
        );
        if is_current {
            merge(&mut configuration, &to_plain_array(self.configuration));
        }
        (configuration, extension, plugin)
    }
}

/// `config.tx_extbase`.
fn extbase_configuration(setup: &Array) -> Array {
    match setup.at(&["config.", "tx_extbase."]) {
        Some(Value::Array(configuration)) => to_plain_array(configuration),
        _ => Array::new(),
    }
}

/// `persistence.storagePid` with `stdWrap`, and the pages below with `persistence.recursive`.
fn resolve_storage_pid(
    extbase: &Extbase,
    configuration: &mut Array,
    recursive_pids: impl Fn(&[i64], i64) -> Result<Vec<i64>>,
) -> Result<()> {
    let persistence = array_at(configuration, &["persistence"]);
    let storage_pid = persistence.at(&["storagePid"]).cloned();
    if storage_pid.as_ref().is_none_or(|pid| !pid.to_bool()) {
        return Ok(());
    }
    if let Some(Value::Array(_)) = storage_pid {
        let typoscript = to_typoscript_array(&persistence);
        let value = typoscript.at(&["storagePid"]).cloned();
        let wrapped = extbase.services().std_wrap_value(
            &value.unwrap_or(Value::Null),
            &array_at(&typoscript, &["storagePid."]),
        )?;
        configuration.set_at(&["persistence", "storagePid"], wrapped);
    }
    let recursive = persistence.at(&["recursive"]);
    if let Some(depth) = recursive.filter(|depth| depth.to_bool()) {
        let pids = text(configuration.at(&["persistence", "storagePid"]));
        let pids: Vec<i64> = pids.split(',').map(int).collect();
        let pids = recursive_pids(&pids, typo3_fluid_typo3::php::to_int(depth))?;
        configuration.set_at(&["persistence", "storagePid"], implode(pids));
    }
    Ok(())
}

fn implode(pids: impl IntoIterator<Item = i64>) -> String {
    let pids: Vec<String> = pids.into_iter().map(|pid| pid.to_string()).collect();
    pids.join(",")
}

fn int(value: &str) -> i64 {
    typo3_fluid_typo3::php::to_int(&value.into())
}

/// `(string)($value ?? '')`.
pub(crate) fn text(value: Option<&Value>) -> String {
    value
        .and_then(|value| typo3_fluid_typo3::php::value_to_string(value).ok())
        .unwrap_or_default()
}

/// The array at a path, empty if there is none.
pub(crate) fn array_at(array: &Array, path: &[&str]) -> Array {
    match array.at(path) {
        Some(Value::Array(array)) => array.clone(),
        _ => Array::new(),
    }
}

fn merge(original: &mut Array, overrule: &Array) {
    typo3_page_renderer::util::merge_recursive_with_overrule(original, overrule);
}

fn to_plain_array(typoscript: &Array) -> Array {
    typo3_page_renderer::page_title::convert_typoscript_array_to_plain_array(typoscript)
}

/// `TypoScriptService::convertPlainArrayToTypoScriptArray()`.
pub fn to_typoscript_array(plain: &Array) -> Array {
    let mut typoscript = Array::new();
    for (key, value) in plain.iter() {
        match value {
            Value::Array(nested) => {
                let mut nested = nested.clone();
                let node_value = nested.remove(&"_typoScriptNodeValue".into());
                if let Some(node_value) = node_value.filter(|value| !value.is_null()) {
                    typoscript.insert(key.clone(), node_value);
                }
                let mut dotted = match key {
                    Key::Int(int) => int.to_string().into_bytes(),
                    Key::String(name) => name.to_vec(),
                };
                dotted.push(b'.');
                typoscript.insert(Key::from_bytes(&dotted), to_typoscript_array(&nested));
            }
            Value::Null => typoscript.insert(key.clone(), ""),
            value => typoscript.insert(key.clone(), value.clone()),
        }
    }
    typoscript
}
