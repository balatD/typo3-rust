//! `TYPO3\CMS\Extbase\Configuration`: `ConfigurationManager` with `FrontendConfigurationManager`
//! and `BackendConfigurationManager` (TypoScript of the plugin, FlexForm settings, storage pages).
//! Not ported yet.

use std::rc::Weak;

use typo3_php::Array;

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
    #[allow(dead_code)]
    extbase: Weak<Extbase>,
}

impl ConfigurationManager {
    pub(crate) fn new(extbase: Weak<Extbase>) -> Self {
        Self { extbase }
    }

    /// `getConfiguration()`; without extension and plugin that of the current plugin.
    pub fn get_configuration(
        &self,
        configuration_type: ConfigurationType,
        extension_name: Option<&str>,
        plugin_name: Option<&str>,
    ) -> Result<Array> {
        let _ = (configuration_type, extension_name, plugin_name);
        Err(Error::unsupported("the Extbase configuration"))
    }

    /// `setConfiguration()`: the TypoScript of the plugin's content object and the record it
    /// renders (`currentContentObject`), whose FlexForm overrides the settings.
    pub fn set_configuration(&self, configuration: &Array, record: Option<&Array>) -> Result<()> {
        let _ = (configuration, record);
        Err(Error::unsupported("the Extbase configuration"))
    }
}
