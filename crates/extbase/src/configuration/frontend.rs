//! `FrontendConfigurationManager`.

use typo3_page::PageRepository;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

use super::{
    Plugin, array_at, extbase_configuration, implode, int, merge, resolve_storage_pid, text,
    to_plain_array,
};
use crate::{Error, Extbase, Result};

pub(super) fn configuration(extbase: &Extbase, plugin: &Plugin<'_>) -> Result<Array> {
    let services = extbase.services();
    let setup = services.typoscript_setup()?;
    let mut framework = extbase_configuration(&setup);
    if !isset(&framework, &["persistence", "storagePid"]) {
        framework.set_at(&["persistence", "storagePid"], 0);
    }
    let (mut configuration, extension_name, plugin_name) = plugin.typoscript(&setup, "plugin.");
    let controllers = array_at(
        &services.configuration_variables(),
        &[
            "EXTCONF",
            "extbase",
            "extensions",
            &extension_name,
            "plugins",
            &plugin_name,
            "controllers",
        ],
    );
    configuration.insert("controllerConfiguration", controllers);
    merge(&mut framework, &configuration);
    if plugin.is_current() {
        override_storage_pid(extbase, &mut framework, plugin.record)?;
        override_from_plugin(&mut framework, &setup);
        override_from_flex_form(extbase, &mut framework, plugin.record)?;
    }
    resolve_storage_pid(extbase, &mut framework, |pids, depth| {
        recursive_pids(extbase, pids, depth)
    })?;
    Ok(framework)
}

fn isset(array: &Array, path: &[&str]) -> bool {
    array.at(path).is_some_and(|value| !value.is_null())
}

fn recursive_pids(extbase: &Extbase, pids: &[i64], depth: i64) -> Result<Vec<i64>> {
    let services = extbase.services();
    let (connection, tca) = (services.connection(), services.tca());
    let pages = PageRepository::new(&connection, &tca, services.context(), services.globals())
        .get_page_ids_recursive(pids, depth)
        .map_err(|error| Error::new("Exception", error.code as i64, error.message))?;
    Ok(pages.into_values().collect())
}

/// `overrideStoragePidIfStartingPointIsSet()`.
fn override_storage_pid(extbase: &Extbase, framework: &mut Array, record: &Array) -> Result<()> {
    let pages = text(record.at(&["pages"]));
    if pages.is_empty() {
        return Ok(());
    }
    let pids: Vec<i64> = pages
        .split(',')
        .filter(|pid| !typo3_fluid_typo3::php::php_trim(pid).is_empty())
        .map(int)
        .collect();
    let depth = int(&text(record.at(&["recursive"])));
    let pids = recursive_pids(extbase, &pids, depth)?;
    let mut overrule = Array::new();
    overrule.set_at(&["persistence", "storagePid"], implode(pids));
    merge(framework, &overrule);
    Ok(())
}

/// `overrideConfigurationFromPlugin()`.
fn override_from_plugin(framework: &mut Array, setup: &Array) {
    if !isset(framework, &["extensionName"]) || !isset(framework, &["pluginName"]) {
        return;
    }
    let signature = format!(
        "tx_{}_{}.",
        text(framework.at(&["extensionName"])),
        text(framework.at(&["pluginName"]))
    )
    .to_ascii_lowercase();
    if let Some(Value::Array(configuration)) = setup.at(&["plugin.", &signature]) {
        merge_parts(framework, &to_plain_array(configuration));
    }
}

/// `overrideConfigurationFromFlexForm()`.
fn override_from_flex_form(extbase: &Extbase, framework: &mut Array, record: &Array) -> Result<()> {
    let mut flex_form = match record.at(&["pi_flexform"]) {
        Some(Value::Array(flex_form)) => flex_form.clone(),
        Some(Value::String(xml)) if !xml.is_empty() => extbase
            .services()
            .flex_form(&String::from_utf8_lossy(xml))?,
        _ => return Ok(()),
    };
    if flex_form.is_empty() {
        return Ok(());
    }
    let original = flex_form.clone();
    let ignored = text(framework.at(&["ignoreFlexFormSettingsIfEmpty"]));
    for setting in typo3_fluid_typo3::php::trim_explode(",", &ignored, true) {
        let path: Vec<&str> = std::iter::once("settings")
            .chain(setting.split('.'))
            .collect();
        if matches!(flex_form.at(&path), Some(Value::String(value)) if value.is_empty() || value == b"0")
        {
            flex_form.unset_at(&path);
        }
    }
    let event = extbase.dispatch(|| crate::event::BeforeFlexFormConfigurationOverrideEvent {
        framework_configuration: framework.clone(),
        original_flex_form_configuration: original,
        flex_form_configuration: flex_form.clone(),
    })?;
    let flex_form = event.map_or(flex_form, |event| event.flex_form_configuration);
    merge_parts(framework, &flex_form);
    Ok(())
}

/// `mergeConfigurationIntoFrameworkConfiguration()` for the parts that may be overridden.
fn merge_parts(framework: &mut Array, configuration: &Array) {
    for part in ["settings", "persistence", "view"] {
        let Some(Value::Array(overrule)) = configuration.at(&[part]) else {
            continue;
        };
        let mut merged = array_at(framework, &[part]);
        merge(&mut merged, overrule);
        framework.insert(part, merged);
    }
}
