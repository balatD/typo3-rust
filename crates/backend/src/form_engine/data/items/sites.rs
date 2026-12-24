//! The items processors of the site configuration: `ItemsProcessorFunctions` of EXT:backend and
//! `TcaSiteSetCollector`.

use std::collections::BTreeMap;

use typo3_extbase::domain::Country;
use typo3_fluid_typo3::messaging::{FlashMessage, Severity};
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};
use typo3_site::set::{InvalidSet, SetError};

use super::processors::item;
use crate::Error;
use crate::form_engine::data::trim_explode;
use crate::form_engine::{FormEngine, sprintf, string_of};
use crate::items_processor::ItemsProcessorContext;
use crate::php::{to_int, to_string};

/// The languages of all sites by id with their first title, their flag and the other titles.
fn languages(
    engine: &FormEngine<'_, '_, '_>,
    skip: Option<i64>,
) -> BTreeMap<i64, (String, String, Vec<String>)> {
    let mut languages: BTreeMap<i64, (String, String, Vec<String>)> = BTreeMap::new();
    for site in engine.shell.scope.instance.sites().sites.values() {
        for language in site.languages.values() {
            if skip == Some(language.language_id) {
                continue;
            }
            let title = &language.title;
            let (first, _, others) = languages
                .entry(language.language_id)
                .or_insert_with(|| (title.clone(), language.flag_identifier.clone(), Vec::new()));
            if first != title && !others.contains(title) {
                others.push(title.clone());
            }
        }
    }
    languages
}

fn language_item(id: i64, mut label: String, flag: String, others: &[String]) -> Array {
    if !others.is_empty() {
        label.push_str(&format!(" ({})", others.join(",")));
    }
    item(&[
        ("label", Value::from(label)),
        ("value", Value::Int(id)),
        ("icon", Value::from(flag)),
    ])
}

/// `populateAvailableLanguagesFromSites()`, with the placeholder of new languages.
pub(super) fn available_languages(
    engine: &FormEngine<'_, '_, '_>,
    _context: &ItemsProcessorContext<'_>,
    _items: Array,
) -> Result<Array, Error> {
    let mut languages = languages(engine, None);
    languages
        .entry(0)
        .or_insert_with(|| ("Default".into(), String::new(), Vec::new()));
    let mut items: Array = languages
        .into_iter()
        .map(|(id, (title, flag, others))| {
            Value::Array(language_item(id, format!("{title} [{id}]"), flag, &others))
        })
        .collect();
    items.push(item(&[
        ("label", Value::from("Placeholder")),
        ("value", Value::Int(i64::MAX)),
    ]));
    Ok(items)
}

/// `populateFallbackLanguages()`: the languages except the one of the row.
pub(super) fn fallback_languages(
    engine: &FormEngine<'_, '_, '_>,
    context: &ItemsProcessorContext<'_>,
    _items: Array,
) -> Result<Array, Error> {
    let own = context
        .row
        .at(&["languageId", "0"])
        .filter(|id| !id.is_null())
        .map(to_int);
    Ok(languages(engine, own)
        .into_iter()
        .map(|(id, (title, flag, others))| Value::Array(language_item(id, title, flag, &others)))
        .collect())
}

/// `populateFlags()`.
pub(super) fn flags(
    _engine: &FormEngine<'_, '_, '_>,
    _context: &ItemsProcessorContext<'_>,
    mut items: Array,
) -> Result<Array, Error> {
    let mut flag = |label: String, value: &str, group: &str| {
        items.push(item(&[
            ("label", Value::from(label)),
            ("value", Value::from(value)),
            ("icon", Value::from(format!("flags-{value}"))),
            ("group", Value::from(group)),
        ]));
    };
    for country in Country::all().filter(|country| country.alpha2_iso_code() != "UM") {
        flag(
            country.name().to_string(),
            &country.alpha2_iso_code().to_lowercase(),
            "countries",
        );
    }
    for variant in [
        "ca-qc", "es-ct", "es-ga", "gb-eng", "gb-nir", "gb-sct", "gb-wls",
    ] {
        let (country, region) = variant.split_once('-').expect("variant of a country");
        let name = Country::by_alpha2_iso_code(country).map_or("", |country| country.name());
        flag(
            format!("{name} - {}", region.to_uppercase()),
            variant,
            "countries",
        );
    }
    for color in [
        "black", "white", "blue", "indigo", "purple", "pink", "orange", "yellow", "green", "teal",
        "cyan", "rainbow",
    ] {
        flag(color.to_string(), color, "colors");
    }
    Ok(items)
}

/// `TcaSiteSetCollector::populateSiteSets()`: hidden sets only when they are selected, sets that
/// cannot be used at the end with the reason.
pub(super) fn site_sets(
    engine: &FormEngine<'_, '_, '_>,
    context: &ItemsProcessorContext<'_>,
    mut items: Array,
) -> Result<Array, Error> {
    let current = string_of(context.row, context.field);
    let mut selected = if current.is_empty() {
        Vec::new()
    } else {
        trim_explode(",", &current, false)
    };
    let mut unique = Vec::new();
    selected.retain(|name| {
        let is_new = !unique.contains(name);
        unique.push(name.clone());
        is_new
    });
    let ts_config = engine.shell.ts_config()?;
    let hidden_sets = trim_explode(
        ",",
        &ts_config
            .at(&["options.", "sites.", "hideSets"])
            .map(to_string)
            .unwrap_or_default(),
        true,
    );
    let registry = &engine.shell.scope.instance.set_registry;
    for set in registry.all_sets().values() {
        let hidden = set.hidden || hidden_sets.contains(&set.name);
        if hidden && !selected.contains(&set.name) {
            continue;
        }
        let mut label = engine.sl(&set.label)?;
        if hidden {
            label.push_str(&format!(" ({})", engine.sl("core.core:labels.hidden")?));
        }
        items.push(item(&[
            ("label", Value::from(label)),
            ("value", Value::from(set.name.as_str())),
        ]));
        selected.retain(|name| *name != set.name);
    }
    let invalid_sets = registry.invalid_sets();
    let mut invalid_names = selected.clone();
    for name in invalid_sets.keys() {
        if !selected.contains(name) && !hidden_sets.contains(name) {
            invalid_names.push(name.clone());
        }
    }
    if invalid_names.is_empty() {
        return Ok(items);
    }
    items.push(item(&[
        (
            "label",
            Value::from(engine.sl("core.core:labels.invalidSiteSets")?),
        ),
        ("value", Value::from("--div--")),
    ]));
    for name in invalid_names {
        let reason = invalid_sets
            .get(&name)
            .cloned()
            .unwrap_or_else(|| InvalidSet {
                error: SetError::NotFound,
                name: name.clone(),
                context: format!(
                    "site:{}",
                    context
                        .row
                        .get(&Key::from("identifier"))
                        .map(to_string)
                        .unwrap_or_default()
                ),
            });
        let error = sprintf(
            &engine.sl(&reason.error.label())?,
            &[Value::from(reason.name), Value::from(reason.context)],
        );
        items.push(item(&[
            (
                "label",
                Value::from(sprintf(
                    &engine.sl("core.core:labels.noMatchingValue")?,
                    &[Value::from(error.as_str())],
                )),
            ),
            ("value", Value::from(name.as_str())),
        ]));
        if selected.contains(&name) {
            engine.shell.flash_messages.enqueue(
                crate::data_handler::FLASH_MESSAGES,
                FlashMessage {
                    message: error,
                    title: engine.sl("core.core:error.site.invalidSetDependencies")?,
                    severity: Severity::Error,
                    store_in_session: false,
                },
            );
        }
    }
    Ok(items)
}
