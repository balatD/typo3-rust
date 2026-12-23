//! `CountryConverter` with `Country` and the data of `CountryProvider`.

use std::sync::OnceLock;

use typo3_php::{Array, Object, Value};

use super::COUNTRY_CONVERTER;
use crate::domain_object;
use crate::property::{Converted, PropertyMappingConfiguration, TypeConverter};
use crate::{Extbase, Result};

pub(crate) const COUNTRY: &str = "TYPO3\\CMS\\Core\\Country\\Country";

/// `TYPO3\CMS\Core\Country\Country`.
#[derive(Clone, Default)]
struct Country {
    alpha2: String,
    alpha3: String,
    name: String,
    numeric: String,
    flag: String,
    official_name: Option<String>,
}

/// `CountryProvider::$rawData`, read from the upstream class.
fn countries() -> &'static Vec<Country> {
    static COUNTRIES: OnceLock<Vec<Country>> = OnceLock::new();
    COUNTRIES.get_or_init(|| {
        let source =
            include_str!("../../../../../typo3/sysext/core/Classes/Country/CountryProvider.php");
        let start = source.find("$rawData = [").unwrap_or(source.len());
        let mut countries = Vec::new();
        let mut country = Country::default();
        for line in source[start..].lines().skip(1) {
            match line.trim() {
                "];" => break,
                "]," => countries.push(std::mem::take(&mut country)),
                line => {
                    let Some((key, value)) = line.split_once(" => ") else {
                        continue;
                    };
                    let key = key.trim_matches('\'');
                    let value = value
                        .trim_start_matches('\'')
                        .trim_end_matches("',")
                        .replace("\\'", "'");
                    match key {
                        "alpha_3" => country.alpha3 = value,
                        "flag" => country.flag = value,
                        "name" => country.name = value,
                        "numeric" => country.numeric = value,
                        "official_name" => country.official_name = Some(value),
                        alpha2 => country.alpha2 = alpha2.to_owned(),
                    }
                }
            }
        }
        countries
    })
}

impl Country {
    fn label(&self, name: &str) -> String {
        format!(
            "LLL:EXT:core/Resources/Private/Language/Iso/countries.xlf:{}.{name}",
            self.alpha2
        )
    }

    fn get(&self, method: &str) -> Option<Value> {
        Some(match method.to_ascii_lowercase().as_str() {
            "getname" => self.name.as_str().into(),
            "getlocalizednamelabel" | "__tostring" => self.label("name").into(),
            "getofficialname" => self
                .official_name
                .as_deref()
                .map_or(Value::Null, Value::from),
            "getlocalizedofficialnamelabel" => self.label("official_name").into(),
            "getalpha2isocode" => self.alpha2.as_str().into(),
            "getalpha3isocode" => self.alpha3.as_str().into(),
            "getnumericrepresentation" => self.numeric.as_str().into(),
            "getflag" => self.flag.as_str().into(),
            _ => return None,
        })
    }
}

impl Object for Country {
    fn class_name(&self) -> &str {
        COUNTRY
    }

    fn properties(&self) -> Array {
        [
            ("alpha2", Value::from(self.alpha2.as_str())),
            ("alpha3", self.alpha3.as_str().into()),
            ("name", self.name.as_str().into()),
            ("numeric", self.numeric.as_str().into()),
            ("flag", self.flag.as_str().into()),
            (
                "officialName",
                self.official_name
                    .as_deref()
                    .map_or(Value::Null, Value::from),
            ),
        ]
        .into_iter()
        .collect()
    }

    fn public_properties(&self) -> Array {
        Array::new()
    }

    fn has_method(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    fn call_method(&self, name: &str, _: Vec<Value>) -> Result<Value, typo3_php::Error> {
        self.get(name).ok_or_else(|| {
            typo3_php::Error::new(
                typo3_php::Error::ERROR,
                format!("Call to undefined method {COUNTRY}::{name}()"),
            )
        })
    }

    fn to_php_string(&self) -> Option<Vec<u8>> {
        Some(self.label("name").into_bytes())
    }

    fn instance_of(&self, class: &str) -> bool {
        class.eq_ignore_ascii_case(COUNTRY) || class.eq_ignore_ascii_case("Stringable")
    }
}

pub(super) struct CountryConverter;

impl TypeConverter for CountryConverter {
    fn source_types(&self) -> &[&str] {
        &["string"]
    }

    fn target_type(&self) -> &str {
        COUNTRY
    }

    fn priority(&self) -> i64 {
        10
    }

    fn convert_from(
        &self,
        source: &Value,
        _: &str,
        _: &Array,
        configuration: &PropertyMappingConfiguration,
        _: &Extbase,
    ) -> Result<Converted> {
        let code = domain_object::string(source)?.to_ascii_uppercase();
        let by = configuration.configuration_value(COUNTRY_CONVERTER, "alpha2IsoCode")?;
        let country = countries().iter().find(|country| {
            let own = match by.as_str() {
                Some("alpha3IsoCode") => &country.alpha3,
                _ => &country.alpha2,
            };
            own.as_bytes() == code
        });
        Ok(Converted::Value(
            country.cloned().map_or(Value::Null, Value::object),
        ))
    }
}
