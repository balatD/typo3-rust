//! `LanguageMenuProcessor`.

use typo3_php::{Array as PhpArray, Key, Value as PhpValue};
use typo3_typoscript::{ArrayValue, TypoScriptArray};

use super::{applies, wrapped};
use crate::menu::Menu;
use crate::renderer::{ContentObjectRenderer, conf_array, conf_string};
use crate::{Error, Value};

const ALLOWED_KEYS: [&str; 7] = [
    "if",
    "if.",
    "languages",
    "languages.",
    "as",
    "addQueryString",
    "addQueryString.",
];

/// `CanonicalizationUtility::getParamsToExcludeForCanonicalizedUrl()`.
pub(crate) fn params_to_exclude(
    renderer: &ContentObjectRenderer<'_>,
    services: &crate::Services,
) -> Result<Vec<String>, Error> {
    let mut query = crate::bridge::site_array_from(&renderer.request.query_params);
    query.insert("id", typo3_site::Value::Int(renderer.request.page.id));
    let query_string = typo3_routing::php::http_build_query(&query);
    let query_string = if query_string.is_empty() {
        query_string
    } else {
        format!("&{query_string}")
    };
    let calculator = typo3_routing::CacheHashCalculator::new(&services.routing)
        .map_err(crate::routing::error)?;
    let relevant = calculator
        .relevant_parameters(&query_string)
        .map_err(crate::routing::error)?;
    let mut url: indexmap::IndexMap<String, String> = indexmap::IndexMap::new();
    for part in query_string.split('&').filter(|part| !part.is_empty()) {
        let (name, value) = match part.split_once('=') {
            Some((name, value)) => (name, value),
            None => (part, ""),
        };
        let decode = |s: &str| {
            String::from_utf8_lossy(&typo3_routing::php::rawurldecode(s.as_bytes())).into_owned()
        };
        url.insert(decode(name), decode(value));
    }
    let additional: Vec<String> = match services.fe(&["additionalCanonicalizedUrlParameters"]) {
        Some(typo3_php::Value::Array(list)) => {
            list.values().map(crate::bridge::php_string).collect()
        }
        _ => Vec::new(),
    };
    Ok(url
        .into_iter()
        .filter(|(name, value)| {
            relevant
                .get(name.as_str())
                .is_none_or(|relevant| relevant.to_php_string() != *value)
        })
        .map(|(name, _)| name)
        .filter(|name| !additional.contains(name))
        .collect())
}

/// `LanguageMenuProcessor::process()`.
pub(crate) fn process(
    renderer: &mut ContentObjectRenderer<'_>,
    configuration: &TypoScriptArray,
    mut data: PhpArray,
) -> Result<PhpArray, Error> {
    if !applies(renderer, configuration)? {
        return Ok(data);
    }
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
            1522959188,
            format!(
                "LanguageMenuProcessor configuration contains invalid arguments: {}",
                names.values().cloned().collect::<Vec<_>>().join(", ")
            ),
        ));
    }
    let services = renderer.services()?;
    let mut menu_config = TypoScriptArray::new();
    menu_config.insert("special".into(), ArrayValue::Value("language".into()));
    menu_config.insert("addQueryString".into(), ArrayValue::Value("1".into()));
    for (key, value) in configuration {
        menu_config.insert(key.clone(), value.clone());
    }
    let languages = renderer.std_wrap_value("languages", &menu_config, Value::from("auto"))?;
    let mut special = conf_array(&menu_config, "special.")
        .cloned()
        .unwrap_or_default();
    special.insert("value".into(), ArrayValue::Value(languages.to_php_string()));
    menu_config.insert("special.".into(), ArrayValue::Array(special));
    for key in ["languages", "languages.", "as"] {
        menu_config.shift_remove(key);
    }
    let excluded = params_to_exclude(renderer, &services)?;
    let mut add_query_string = conf_array(&menu_config, "addQueryString.")
        .cloned()
        .unwrap_or_default();
    let mut exclude: Vec<String> =
        typo3_core::php::trim_explode(",", &conf_string(&add_query_string, "exclude"), true)
            .into_iter()
            .map(str::to_string)
            .collect();
    exclude.extend(excluded);
    add_query_string.insert("exclude".into(), ArrayValue::Value(exclude.join(",")));
    menu_config.insert(
        "addQueryString.".into(),
        ArrayValue::Array(add_query_string),
    );
    menu_config.insert("1".into(), ArrayValue::Value("TMENU".into()));
    let mut level = conf_array(&menu_config, "1.").cloned().unwrap_or_default();
    level.insert("NO".into(), ArrayValue::Value("1".into()));
    menu_config.insert("1.".into(), ArrayValue::Array(level));
    let mut menu = Menu::new();
    if !menu.start(renderer, &services, 0, &menu_config, 1, "")? {
        return Ok(data);
    }
    menu.make_menu(renderer, &services)?;
    let items = menu.menu_items(renderer, &services)?;
    if items.is_empty() {
        return Ok(data);
    }
    let site = services.site.clone();
    let mut processed = PhpArray::new();
    for (key, item) in items.iter().enumerate() {
        let language_id = item
            .data
            .get("_REQUESTED_OVERLAY_LANGUAGE")
            .map_or(0, typo3_page::Field::as_int);
        let Some(language) = site
            .as_ref()
            .and_then(|site| site.language_by_id(language_id).ok())
        else {
            continue;
        };
        let mut array = item.to_php();
        let state = item
            .data
            .get("ITEM_STATE")
            .map(typo3_page::Field::as_string)
            .unwrap_or_default();
        array.insert("languageId", language_id);
        array.insert("locale", language.locale.name());
        array.insert("title", language.title.as_str());
        array.insert("navigationTitle", language.navigation_title());
        array.insert("twoLetterIsoCode", language.locale.language_code());
        array.insert("hreflang", language.hreflang());
        array.insert(
            "direction",
            if typo3_php::Object::call_method(
                &typo3_condition::objects::LocaleObject::new(language.locale.clone()),
                "isRightToLeftLanguageDirection",
                Vec::new(),
            )
            .is_ok_and(|value| value.to_bool())
            {
                "rtl"
            } else {
                "ltr"
            },
        );
        array.insert("flag", language.flag_identifier.as_str());
        array.insert(
            "active",
            i64::from(matches!(state.as_str(), "ACT" | "ACTIFSUB" | "USERDEF2")),
        );
        array.insert(
            "current",
            i64::from(matches!(state.as_str(), "CUR" | "CURIFSUB")),
        );
        array.insert(
            "available",
            i64::from(!matches!(state.as_str(), "USERDEF1" | "USERDEF2")),
        );
        processed.insert(Key::Int(key as i64), PhpValue::Array(array));
    }
    let name = wrapped(renderer, "as", configuration, Value::from("languagemenu"))?.to_php_string();
    data.insert(name.as_str(), PhpValue::Array(processed));
    Ok(data)
}
