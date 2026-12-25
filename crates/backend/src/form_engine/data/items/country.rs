//! `TcaCountry`: the items of country fields.

use typo3_extbase::domain::Country;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::form_engine::{FormData, FormEngine};
use crate::php::to_string;

fn codes(config: &Array, path: &[&str]) -> Vec<String> {
    let list = config.array_at(path);
    list.into_iter()
        .flat_map(Array::values)
        .map(to_string)
        .collect()
}

/// `CountryProvider::getFiltered()`.
fn countries(config: &Array) -> Vec<Country> {
    let excluded = codes(config, &["filter", "excludeCountries"]);
    let only = codes(config, &["filter", "onlyCountries"]);
    let is_possible = |country: &Country| {
        !excluded
            .iter()
            .any(|code| code == country.alpha2_iso_code() || code == country.alpha3_iso_code())
    };
    if only.is_empty() {
        return Country::all().filter(is_possible).collect();
    }
    let mut countries: Vec<Country> = Vec::new();
    for country in only.iter().filter_map(|code| Country::by_iso_code(code)) {
        let code = country.alpha2_iso_code();
        let is_new = countries
            .iter()
            .all(|other| other.alpha2_iso_code() != code);
        if is_new && is_possible(&country) {
            countries.push(country);
        }
    }
    countries
}

fn item(label: &str, country: &Country, group: &str) -> Array {
    let code = country.alpha2_iso_code();
    let icon = format!("flags-{}", code.to_lowercase());
    let mut item: Array = [
        ("label", Value::from(label)),
        ("value", Value::from(code)),
        ("icon", Value::from(icon)),
    ]
    .into_iter()
    .collect();
    if !group.is_empty() {
        item.insert("group", group);
    }
    item
}

impl FormEngine<'_, '_, '_> {
    pub(in crate::form_engine::data) fn tca_country(&self, r: &mut FormData) -> Result<(), Error> {
        for (field, configuration) in r.array(&["processedTca", "columns"]).iter() {
            let field = crate::php::key_string(field);
            let Value::Array(mut configuration) = configuration.clone() else {
                continue;
            };
            let kind = configuration.at(&["config", "type"]).map(to_string);
            if kind.as_deref() == Some("country") {
                let items = self.country_items(r, &field, &configuration)?;
                configuration.set_at(&["config", "items"], items);
                r.set(&["processedTca", "columns", &field], configuration);
            }
        }
        Ok(())
    }

    /// The items of one field, also for its value in the title of a record.
    pub(in crate::form_engine::data) fn country_items(
        &self,
        r: &FormData,
        field: &str,
        configuration: &Array,
    ) -> Result<Array, Error> {
        const LABELS: &str =
            "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:countries.";
        let config = configuration.array_at(&["config"]).cloned();
        let config = config.unwrap_or_default();
        let label_field = config.get(&Key::from("labelField")).map(to_string);
        let label_field = label_field.as_deref().unwrap_or("name");
        let mut all: Vec<(String, Country)> = Vec::new();
        for country in countries(&config) {
            let label = match label_field {
                "localizedName" => self.sl(&country.localized_name_label())?,
                "name" => country.name().to_string(),
                "iso2" => country.alpha2_iso_code().to_string(),
                "iso3" => country.alpha3_iso_code().to_string(),
                "officialName" => country
                    .official_name()
                    .unwrap_or_else(|| country.name())
                    .to_string(),
                "localizedOfficialName" => {
                    match self.sl(&country.localized_official_name_label())? {
                        name if name.is_empty() => self.sl(&country.localized_name_label())?,
                        name => name,
                    }
                }
                _ => {
                    return Err(Error::exception(
                        "UnexpectedValueException",
                        1675895616,
                        "Setting \"labelField\" must either be set to \"localizedName\", \"name\", \"iso2\", \"iso3\", \"officialName\", or \"localizedOfficialName\".",
                    ));
                }
            };
            all.push((label, country));
        }
        let mut prioritized = Vec::new();
        for code in codes(&config, &["prioritizedCountries"]) {
            let found = all
                .iter()
                .position(|(_, country)| country.alpha2_iso_code() == code);
            prioritized.extend(found.map(|index| all.remove(index)));
        }
        let mut items = Array::new();
        if !config
            .get(&Key::from("required"))
            .is_some_and(Value::to_bool)
        {
            items.insert("", "");
        }
        let (first, others) = match prioritized.is_empty() {
            true => ("", ""),
            false => ("prioritized", "default"),
        };
        for (list, group) in [(&prioritized, first), (&all, others)] {
            for (label, country) in list {
                items.push(item(label, country, group));
            }
        }
        let items = self.remove_items_by_keep_items(r, field, items);
        let items = self.add_items_from_page_ts_config(r, field, items);
        let items = self.remove_items_by_remove_items(r, field, items);
        if items.is_empty() {
            return Ok(items);
        }
        let items = self.translate_labels(r, items, field)?;
        let groups: Array = [
            ("prioritized", format!("{LABELS}prioritized")),
            ("default", format!("{LABELS}default")),
        ]
        .into_iter()
        .collect();
        let sort = config.array_at(&["sortItems"]).cloned().unwrap_or_default();
        self.group_and_sort_items(&items, &groups, &sort)
    }
}
