//! `MenuProcessor`.

use typo3_php::{Array as PhpArray, Key, Value as PhpValue};
use typo3_typoscript::{ArrayValue, TypoScriptArray};

use super::{applies, wrapped};
use crate::menu::{Menu, MenuItem};
use crate::renderer::{ContentObjectRenderer, conf_array};
use crate::{Error, Value};

const ALLOWED_KEYS: [&str; 40] = [
    "cache",
    "cache.",
    "cache_period",
    "entryLevel",
    "entryLevel.",
    "special",
    "special.",
    "minItems",
    "minItems.",
    "maxItems",
    "maxItems.",
    "begin",
    "begin.",
    "alternativeSortingField",
    "alternativeSortingField.",
    "showAccessRestrictedPages",
    "showAccessRestrictedPages.",
    "excludeUidList",
    "excludeUidList.",
    "excludeDoktypes",
    "includeNotInMenu",
    "includeNotInMenu.",
    "alwaysActivePIDlist",
    "alwaysActivePIDlist.",
    "protectLvar",
    "addQueryString",
    "addQueryString.",
    "if",
    "if.",
    "levels",
    "levels.",
    "expandAll",
    "expandAll.",
    "includeSpacer",
    "includeSpacer.",
    "as",
    "titleField",
    "titleField.",
    "dataProcessing",
    "dataProcessing.",
];

const REMOVED_FOR_HMENU: [&str; 11] = [
    "levels",
    "levels.",
    "expandAll",
    "expandAll.",
    "includeSpacer",
    "includeSpacer.",
    "as",
    "titleField",
    "titleField.",
    "dataProcessing",
    "dataProcessing.",
];

/// `MenuProcessor::process()`.
pub(crate) fn process(
    renderer: &mut ContentObjectRenderer<'_>,
    configuration: &TypoScriptArray,
    mut data: PhpArray,
) -> Result<PhpArray, Error> {
    if !applies(renderer, configuration)? {
        return Ok(data);
    }
    let value = |renderer: &mut ContentObjectRenderer<'_>, key: &str, default: &str| {
        wrapped(renderer, key, configuration, Value::from(default))
    };
    let levels = match value(renderer, "levels", "1")?.to_int() {
        0 => 1,
        levels => levels,
    };
    let expand_all = value(renderer, "expandAll", "1")?.to_int();
    let include_spacer = value(renderer, "includeSpacer", "0")?.to_int();
    let target = value(renderer, "as", "menu")?.to_php_string();
    let title_field = value(renderer, "titleField", "nav_title // title")?.to_php_string();
    let alternative_sorting = value(renderer, "alternativeSortingField", "")?.to_php_string();
    let invalid: Vec<&String> = configuration
        .keys()
        .filter(|key| !ALLOWED_KEYS.contains(&key.as_str()))
        .collect();
    if !invalid.is_empty() {
        let mut names: indexmap::IndexMap<String, String> = indexmap::IndexMap::new();
        for key in invalid {
            names.insert(key.replace('.', ""), key.clone());
        }
        return Err(Error::exception(
            1478806566,
            format!(
                "MenuProcessor Configuration contains invalid Arguments: {}",
                names.values().cloned().collect::<Vec<_>>().join(", ")
            ),
        ));
    }
    let mut menu_config: TypoScriptArray = configuration
        .iter()
        .filter(|(key, _)| !REMOVED_FOR_HMENU.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    if let Some(special) = conf_array(&menu_config, "special.").cloned()
        && special.contains_key("value.")
    {
        let resolved = renderer.std_wrap_value("value", &special, Value::from(""))?;
        let mut special = special;
        special.insert("value".into(), ArrayValue::Value(resolved.to_php_string()));
        special.shift_remove("value.");
        menu_config.insert("special.".into(), ArrayValue::Array(special));
    }
    for level in 1..=levels {
        menu_config.insert(level.to_string(), ArrayValue::Value("TMENU".into()));
        let mut level_conf = conf_array(&menu_config, &format!("{level}."))
            .cloned()
            .unwrap_or_default();
        if let Some(show) = menu_config.get("showAccessRestrictedPages").cloned() {
            level_conf.insert("showAccessRestrictedPages".into(), show);
            if let Some(ArrayValue::Array(properties)) =
                menu_config.get("showAccessRestrictedPages.").cloned()
            {
                level_conf.insert(
                    "showAccessRestrictedPages.".into(),
                    ArrayValue::Array(properties),
                );
            }
        }
        level_conf.insert("expAll".into(), ArrayValue::Value(expand_all.to_string()));
        level_conf.insert(
            "alternativeSortingField".into(),
            ArrayValue::Value(alternative_sorting.clone()),
        );
        level_conf.insert("NO".into(), ArrayValue::Value("1".into()));
        if include_spacer != 0 {
            level_conf.insert("SPC".into(), ArrayValue::Value("1".into()));
        }
        menu_config.insert(format!("{level}."), ArrayValue::Array(level_conf));
    }
    let services = renderer.services()?;
    let mut menu = Menu::new();
    if !menu.start(renderer, &services, 0, &menu_config, 1, "")? {
        return Ok(data);
    }
    menu.make_menu(renderer, &services)?;
    let items = menu.menu_items(renderer, &services)?;
    if items.is_empty() {
        return Ok(data);
    }
    let mut processed = PhpArray::new();
    for (key, item) in items.iter().enumerate() {
        processed.insert(
            Key::Int(key as i64),
            PhpValue::Array(process_item(renderer, item, &title_field, configuration)?),
        );
    }
    data.insert(target.as_str(), PhpValue::Array(processed));
    Ok(data)
}

/// `processAdditionalDataProcessors()`.
fn process_item(
    renderer: &mut ContentObjectRenderer<'_>,
    item: &MenuItem,
    title_field: &str,
    configuration: &TypoScriptArray,
) -> Result<PhpArray, Error> {
    let mut page = item.to_php();
    if !item.children.is_empty() {
        let mut children = PhpArray::new();
        for (key, child) in item.children.iter().enumerate() {
            children.insert(
                Key::Int(key as i64),
                PhpValue::Array(process_item(renderer, child, title_field, configuration)?),
            );
        }
        page.insert("children", PhpValue::Array(children));
    }
    let mut child = ContentObjectRenderer::new(&mut *renderer.request);
    child.start(crate::bridge::record_to_array(&item.data), "pages");
    let mut title_conf = TypoScriptArray::new();
    title_conf.insert("field".into(), ArrayValue::Value(title_field.to_string()));
    let title = child
        .std_wrap_internal(String::new(), Some(&title_conf))?
        .unwrap_or_default();
    page.insert("title", title.as_str());
    child.process_data(configuration, page)
}
