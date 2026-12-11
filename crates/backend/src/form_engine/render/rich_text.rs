//! `Richtext::getConfiguration()` of `typo3/cms-core`: the RTE preset of a field (YAML of
//! `$GLOBALS['TYPO3_CONF_VARS']['RTE']['Presets']`) overlaid with the `RTE.` page TSconfig.

use typo3_page_renderer::util::merge_recursive_with_overrule;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::form_engine::{FormEngine, array_of, key_string};
use crate::php::to_string;

impl FormEngine<'_, '_, '_> {
    /// `RichTextNodeResolver::resolve()`: whether a text field renders as rich text element.
    pub(crate) fn rich_text_resolved(
        &self,
        data: &crate::form_engine::FormData,
    ) -> Result<bool, Error> {
        let config = data.array(&["parameterArray", "fieldConf", "config"]);
        Ok(matches!(
            config.get(&Key::from("enableRichtext")),
            Some(Value::Bool(true))
        ) && matches!(
            config.get(&Key::from("richtextConfiguration")),
            Some(Value::Array(_))
        ) && !config
            .at(&["richtextConfiguration", "disabled"])
            .is_some_and(Value::to_bool))
    }

    /// `RichTextElement` of `rte_ckeditor`.
    pub(crate) fn render_rich_text(
        &self,
        _data: &crate::form_engine::FormData,
    ) -> Result<super::NodeResult, Error> {
        Err(Error::unsupported("the rich text element of rte_ckeditor"))
    }

    /// `Richtext::getConfiguration($table, $field, $pid, $recordType, $tcaFieldConf)`.
    pub(crate) fn richtext_configuration(
        &self,
        table: &str,
        field: &str,
        pid: i64,
        record_type: &str,
        tca_field_config: &Array,
    ) -> Result<Array, Error> {
        let mut page_ts = self.rte_page_ts_configuration(table, field, pid, record_type)?;
        let preset = page_ts
            .get(&Key::from("fieldSpecificPreset"))
            .filter(|v| !v.is_null())
            .or_else(|| {
                tca_field_config
                    .get(&Key::from("richtextConfiguration"))
                    .filter(|v| !v.is_null())
            })
            .or_else(|| {
                page_ts
                    .get(&Key::from("generalPreset"))
                    .filter(|v| !v.is_null())
            })
            .cloned()
            .unwrap_or_else(|| Value::from("default"));
        page_ts.insert("preset", preset.clone());
        page_ts.remove(&Key::from("fieldSpecificPreset"));
        page_ts.remove(&Key::from("generalPreset"));
        let mut configuration = self.rte_preset(&to_string(&preset))?;
        merge_recursive_with_overrule(&mut configuration, &add_flattened_page_ts_config(page_ts));
        if !configuration
            .at(&["proc.", "mode"])
            .is_some_and(|v| !v.is_null())
            && !configuration
                .at(&["proc.", "overruleMode"])
                .is_some_and(|v| !v.is_null())
        {
            configuration.set_at(&["proc.", "overruleMode"], "default");
        }
        Ok(configuration)
    }

    /// `loadConfigurationFromPreset()`.
    fn rte_preset(&self, name: &str) -> Result<Array, Error> {
        let Some(Value::String(file)) = self
            .shell
            .scope
            .backend
            .configuration
            .rte
            .at(&["Presets", name])
            .cloned()
        else {
            return Ok(Array::new());
        };
        if name.is_empty() {
            return Ok(Array::new());
        }
        let instance = self.shell.scope.instance;
        let context = typo3_site::Context {
            environment: instance.environment.clone(),
            packages: instance.packages.clone(),
            sites_path: String::new(),
            env: Default::default(),
        };
        let loader = typo3_site::yaml_loader::YamlFileLoader { context: &context };
        let loaded = loader
            .load(
                &String::from_utf8_lossy(&file),
                typo3_site::yaml_loader::PROCESS_PLACEHOLDERS
                    | typo3_site::yaml_loader::PROCESS_IMPORTS,
            )
            .map_err(|error| Error::exception(&error.class, error.code, error.message))?;
        let mut configuration = crate::routing::site_to_php(&loaded);
        if let Some(Value::Array(processing)) = configuration.get(&Key::from("processing")).cloned()
        {
            configuration.insert(
                "proc.",
                convert_plain_array_to_typoscript_array(&processing),
            );
        }
        Ok(configuration)
    }

    /// `getPageTsConfiguration()`.
    fn rte_page_ts_configuration(
        &self,
        table: &str,
        field: &str,
        pid: i64,
        record_type: &str,
    ) -> Result<Array, Error> {
        let page_ts = typo3_backend_utility::tsconfig::pages_ts_config(&self.utility, pid)?;
        let mut full = array_of(&page_ts, "RTE.");
        let default_overrides = full.get(&Key::from("default.")).cloned();
        let general_preset = full
            .at(&["default.", "preset"])
            .cloned()
            .unwrap_or(Value::Null);
        let field_overrides = full
            .at(&["config.", &format!("{table}."), &format!("{field}.")])
            .cloned();
        full.remove(&Key::from("default."));
        full.remove(&Key::from("config."));
        let mut configuration = full;
        let mut default_overrides = match default_overrides {
            Some(Value::Array(array)) => array,
            _ => Array::new(),
        };
        default_overrides.insert("generalPreset", general_preset);
        merge_recursive_with_overrule(&mut configuration, &default_overrides);
        let field_preset = match &field_overrides {
            Some(Value::Array(overrides)) => overrides
                .at(&["types.", &format!("{record_type}."), "preset"])
                .filter(|v| !v.is_null())
                .or_else(|| overrides.get(&Key::from("preset")).filter(|v| !v.is_null()))
                .cloned()
                .unwrap_or(Value::Null),
            _ => Value::Null,
        };
        configuration.insert("fieldSpecificPreset", field_preset);
        if let Some(Value::Array(overrides)) = field_overrides {
            let mut without_types = overrides.clone();
            without_types.remove(&Key::from("types."));
            merge_recursive_with_overrule(&mut configuration, &without_types);
            if !record_type.is_empty()
                && let Some(Value::Array(specific)) =
                    overrides.at(&["types.", &format!("{record_type}.")])
            {
                merge_recursive_with_overrule(&mut configuration, specific);
            }
        }
        configuration.remove(&Key::from("preset"));
        Ok(configuration)
    }
}

/// `convertPlainArrayToTypoScriptArray()`.
fn convert_plain_array_to_typoscript_array(plain: &Array) -> Array {
    let mut result = Array::new();
    for (key, value) in plain.iter() {
        let name = key_string(key);
        match value {
            Value::Array(inner) => {
                if result.get(key).is_none() {
                    result.insert(key.clone(), 1);
                }
                result.insert(
                    format!("{name}.").as_str(),
                    convert_plain_array_to_typoscript_array(inner),
                );
            }
            Value::Null => result.insert(key.clone(), ""),
            other => result.insert(key.clone(), other.clone()),
        }
    }
    result
}

/// `addFlattenedPageTsConfig()`.
fn add_flattened_page_ts_config(mut typoscript: Array) -> Array {
    let keys: Vec<String> = typoscript.keys().map(key_string).collect();
    for key in keys {
        let Some(name) = key.strip_suffix('.') else {
            continue;
        };
        if let Some(Value::Array(inner)) = typoscript.get(&Key::from(key.as_str())).cloned() {
            typoscript.insert(
                name,
                typo3_backend_utility::php::remove_dots_from_ts(&inner),
            );
        }
    }
    typoscript
}
