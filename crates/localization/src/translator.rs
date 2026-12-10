//! The parts of `Symfony\Component\Translation\Translator` (7.4, without cache directory)
//! and `MessageCatalogue` that `LocalizationFactory` relies on: resources per locale, lazily
//! loaded catalogues that are dropped when resources are added, and fallback catalogues
//! computed from parent locales (`locale_parse()` of ext/intl) plus the fallback locales.

use std::collections::HashMap;
use std::rc::Rc;

use indexmap::IndexMap;
use typo3_core::Environment;
use typo3_php::{Warning, pcre};

use crate::Error;
use crate::xliff::{self, Messages};

/// A PHP list that may have gaps in its keys, like the result of `array_unique()`.
pub type KeyedList = Vec<(i64, String)>;

/// Messages per domain.
type Domains = IndexMap<String, Messages>;

#[derive(Clone, Default)]
pub(crate) struct Catalogue {
    messages: Rc<Domains>,
    /// The fallback catalogues: their locale and own messages, nearest first.
    fallbacks: Vec<(String, Rc<Domains>)>,
}

impl Catalogue {
    /// The messages of a domain, the deepest fallback first and the catalogue's own last.
    pub(crate) fn chain(&self, domain: &str) -> Vec<&Messages> {
        let own = std::iter::once(&self.messages);
        own.chain(self.fallbacks.iter().map(|(_, messages)| messages))
            .rev()
            .filter_map(|domains| domains.get(domain))
            .collect()
    }
}

#[derive(Default)]
pub(crate) struct Translator {
    fallback_locales: KeyedList,
    resources: HashMap<String, Vec<(String, String, String)>>,
    catalogues: HashMap<String, Catalogue>,
    /// Parsed files, so that rebuilding a catalogue does not parse them again.
    loaded: HashMap<String, (Result<Messages, Error>, Vec<Warning>)>,
}

fn invalid_locale(locale: &str) -> Error {
    Error::exception(
        "Symfony\\Component\\Translation\\Exception\\InvalidArgumentException",
        0,
        format!("Invalid \"{locale}\" locale."),
    )
}

fn assert_valid_locale(locale: &str) -> Result<(), Error> {
    match pcre::preg_match(br"/^[a-z0-9@_\.\-]*$/i", locale.as_bytes()) {
        Ok(Some(_)) => Ok(()),
        _ => Err(invalid_locale(locale)),
    }
}

/// `locale_parse()`: language, script, region and variants of an ICU locale id.
fn locale_parse(locale: &str) -> Vec<String> {
    let mut parts = locale.split(['-', '_']).peekable();
    let mut subtags = Vec::new();
    if let Some(language) = parts.next().filter(|language| !language.is_empty()) {
        subtags.push(language.to_ascii_lowercase());
    }
    if let Some(script) =
        parts.next_if(|part| part.len() == 4 && part.chars().all(|c| c.is_ascii_alphabetic()))
    {
        subtags.push(script[..1].to_ascii_uppercase() + &script[1..].to_ascii_lowercase());
    }
    if let Some(region) = parts.next_if(|part| {
        (part.len() == 2 && part.chars().all(|c| c.is_ascii_alphabetic()))
            || (part.len() == 3 && part.chars().all(|c| c.is_ascii_digit()))
    }) {
        subtags.push(region.to_ascii_uppercase());
    }
    subtags.extend(
        parts
            .filter(|part| !part.is_empty())
            .map(str::to_ascii_uppercase),
    );
    subtags
}

/// `Resources/data/parents.json` of symfony/translation 7.4 (MIT): parent locales that differ from
/// the truncation rule.
const PARENT_LOCALES: [(&str, &str); 157] = [
    ("az_Cyrl", "root"),
    ("bs_Cyrl", "root"),
    ("en_150", "en_001"),
    ("en_AG", "en_001"),
    ("en_AI", "en_001"),
    ("en_AT", "en_150"),
    ("en_AU", "en_001"),
    ("en_BB", "en_001"),
    ("en_BE", "en_150"),
    ("en_BM", "en_001"),
    ("en_BS", "en_001"),
    ("en_BW", "en_001"),
    ("en_BZ", "en_001"),
    ("en_CC", "en_001"),
    ("en_CH", "en_150"),
    ("en_CK", "en_001"),
    ("en_CM", "en_001"),
    ("en_CX", "en_001"),
    ("en_CY", "en_001"),
    ("en_CZ", "en_150"),
    ("en_DE", "en_150"),
    ("en_DG", "en_001"),
    ("en_DK", "en_150"),
    ("en_DM", "en_001"),
    ("en_EE", "en_150"),
    ("en_ER", "en_001"),
    ("en_ES", "en_150"),
    ("en_FI", "en_150"),
    ("en_FJ", "en_001"),
    ("en_FK", "en_001"),
    ("en_FM", "en_001"),
    ("en_FR", "en_150"),
    ("en_GB", "en_001"),
    ("en_GD", "en_001"),
    ("en_GE", "en_150"),
    ("en_GG", "en_001"),
    ("en_GH", "en_001"),
    ("en_GI", "en_001"),
    ("en_GM", "en_001"),
    ("en_GS", "en_001"),
    ("en_GY", "en_001"),
    ("en_HK", "en_001"),
    ("en_HU", "en_150"),
    ("en_ID", "en_001"),
    ("en_IE", "en_001"),
    ("en_IL", "en_001"),
    ("en_IM", "en_001"),
    ("en_IN", "en_001"),
    ("en_IO", "en_001"),
    ("en_IT", "en_150"),
    ("en_JE", "en_001"),
    ("en_JM", "en_001"),
    ("en_KE", "en_001"),
    ("en_KI", "en_001"),
    ("en_KN", "en_001"),
    ("en_KY", "en_001"),
    ("en_LC", "en_001"),
    ("en_LR", "en_001"),
    ("en_LS", "en_001"),
    ("en_LT", "en_150"),
    ("en_LV", "en_150"),
    ("en_MG", "en_001"),
    ("en_MO", "en_001"),
    ("en_MS", "en_001"),
    ("en_MT", "en_001"),
    ("en_MU", "en_001"),
    ("en_MV", "en_001"),
    ("en_MW", "en_001"),
    ("en_MY", "en_001"),
    ("en_NA", "en_001"),
    ("en_NF", "en_001"),
    ("en_NG", "en_001"),
    ("en_NL", "en_150"),
    ("en_NO", "en_150"),
    ("en_NR", "en_001"),
    ("en_NU", "en_001"),
    ("en_NZ", "en_001"),
    ("en_PG", "en_001"),
    ("en_PK", "en_001"),
    ("en_PL", "en_150"),
    ("en_PN", "en_001"),
    ("en_PT", "en_150"),
    ("en_PW", "en_001"),
    ("en_RO", "en_150"),
    ("en_RW", "en_001"),
    ("en_SB", "en_001"),
    ("en_SC", "en_001"),
    ("en_SD", "en_001"),
    ("en_SE", "en_150"),
    ("en_SG", "en_001"),
    ("en_SH", "en_001"),
    ("en_SI", "en_150"),
    ("en_SK", "en_150"),
    ("en_SL", "en_001"),
    ("en_SS", "en_001"),
    ("en_SX", "en_001"),
    ("en_SZ", "en_001"),
    ("en_TC", "en_001"),
    ("en_TK", "en_001"),
    ("en_TO", "en_001"),
    ("en_TT", "en_001"),
    ("en_TV", "en_001"),
    ("en_TZ", "en_001"),
    ("en_UA", "en_150"),
    ("en_UG", "en_001"),
    ("en_VC", "en_001"),
    ("en_VG", "en_001"),
    ("en_VU", "en_001"),
    ("en_WS", "en_001"),
    ("en_ZA", "en_001"),
    ("en_ZM", "en_001"),
    ("en_ZW", "en_001"),
    ("es_AR", "es_419"),
    ("es_BO", "es_419"),
    ("es_BR", "es_419"),
    ("es_BZ", "es_419"),
    ("es_CL", "es_419"),
    ("es_CO", "es_419"),
    ("es_CR", "es_419"),
    ("es_CU", "es_419"),
    ("es_DO", "es_419"),
    ("es_EC", "es_419"),
    ("es_GT", "es_419"),
    ("es_HN", "es_419"),
    ("es_MX", "es_419"),
    ("es_NI", "es_419"),
    ("es_PA", "es_419"),
    ("es_PE", "es_419"),
    ("es_PR", "es_419"),
    ("es_PY", "es_419"),
    ("es_SV", "es_419"),
    ("es_US", "es_419"),
    ("es_UY", "es_419"),
    ("es_VE", "es_419"),
    ("ff_Adlm", "root"),
    ("hi_Latn", "en_IN"),
    ("kk_Arab", "root"),
    ("ks_Deva", "root"),
    ("nb", "no"),
    ("nn", "no"),
    ("pa_Arab", "root"),
    ("pt_AO", "pt_PT"),
    ("pt_CH", "pt_PT"),
    ("pt_CV", "pt_PT"),
    ("pt_GQ", "pt_PT"),
    ("pt_GW", "pt_PT"),
    ("pt_LU", "pt_PT"),
    ("pt_MO", "pt_PT"),
    ("pt_MZ", "pt_PT"),
    ("pt_ST", "pt_PT"),
    ("pt_TL", "pt_PT"),
    ("sd_Deva", "root"),
    ("sr_Latn", "root"),
    ("uz_Arab", "root"),
    ("uz_Cyrl", "root"),
    ("zh_Hant", "root"),
    ("zh_Hant_MO", "zh_Hant_HK"),
];

impl Translator {
    pub(crate) fn fallback_locales(&self) -> &KeyedList {
        &self.fallback_locales
    }

    /// `setFallbackLocales()`: drops all catalogues.
    pub(crate) fn set_fallback_locales(&mut self, locales: KeyedList) -> Result<(), Error> {
        self.catalogues.clear();
        for (_, locale) in &locales {
            assert_valid_locale(locale)?;
        }
        self.fallback_locales = locales;
        Ok(())
    }

    /// `addResource()`.
    pub(crate) fn add_resource(
        &mut self,
        format: &str,
        resource: &str,
        locale: &str,
        domain: &str,
    ) -> Result<(), Error> {
        assert_valid_locale(locale)?;
        self.resources.entry(locale.to_string()).or_default().push((
            format.into(),
            resource.into(),
            domain.into(),
        ));
        if self
            .fallback_locales
            .iter()
            .any(|(_, fallback)| fallback == locale)
        {
            self.catalogues.clear();
        } else {
            self.catalogues.remove(locale);
        }
        Ok(())
    }

    /// `getCatalogue()`.
    pub(crate) fn catalogue(
        &mut self,
        environment: &Environment,
        require_approved: bool,
        locale: &str,
        warnings: &mut Vec<Warning>,
    ) -> Result<Catalogue, Error> {
        assert_valid_locale(locale)?;
        if !self.catalogues.contains_key(locale) {
            self.initialize_catalogue(environment, require_approved, locale, warnings)?;
        }
        Ok(self.catalogues[locale].clone())
    }

    fn initialize_catalogue(
        &mut self,
        environment: &Environment,
        require_approved: bool,
        locale: &str,
        warnings: &mut Vec<Warning>,
    ) -> Result<(), Error> {
        assert_valid_locale(locale)?;
        self.do_load_catalogue(environment, require_approved, locale, warnings)?;
        for fallback in self.compute_fallback_locales(locale) {
            if !self.catalogues.contains_key(&fallback) {
                self.initialize_catalogue(environment, require_approved, &fallback, warnings)?;
            }
            let messages = self.catalogues[&fallback].messages.clone();
            if let Some(catalogue) = self.catalogues.get_mut(locale) {
                catalogue.fallbacks.push((fallback, messages));
            }
        }
        Ok(())
    }

    /// A catalogue that fails to load stays registered with the messages loaded so far.
    fn do_load_catalogue(
        &mut self,
        environment: &Environment,
        require_approved: bool,
        locale: &str,
        warnings: &mut Vec<Warning>,
    ) -> Result<(), Error> {
        let mut domains = Domains::new();
        let mut result = Ok(());
        for (format, resource, domain) in self.resources.get(locale).cloned().unwrap_or_default() {
            if format != "xlf" {
                result = Err(Error::exception(
                    "Symfony\\Component\\Translation\\Exception\\RuntimeException",
                    0,
                    format!(
                        "No loader is registered for the \"{format}\" format when loading the \"{resource}\" resource."
                    ),
                ));
                break;
            }
            let key = format!("{require_approved}:{resource}");
            let (messages, file_warnings) = self
                .loaded
                .entry(key)
                .or_insert_with(|| {
                    let mut file_warnings = Vec::new();
                    (
                        xliff::load(environment, &resource, require_approved, &mut file_warnings),
                        file_warnings,
                    )
                })
                .clone();
            warnings.extend(file_warnings);
            match messages {
                Ok(messages) => {
                    let target = domains.entry(domain).or_default();
                    for (id, message) in messages {
                        target.insert(id, message);
                    }
                }
                Err(error) => {
                    result = Err(error);
                    break;
                }
            }
        }
        self.catalogues.insert(
            locale.to_string(),
            Catalogue {
                messages: Rc::new(domains),
                fallbacks: Vec::new(),
            },
        );
        result
    }

    fn compute_fallback_locales(&self, origin: &str) -> Vec<String> {
        let mut locales: Vec<String> = Vec::new();
        let mut locale = Some(origin.to_string());
        while let Some(current) = locale.filter(|l| !l.is_empty() && l != "0") {
            locale = match PARENT_LOCALES.iter().find(|(child, _)| *child == current) {
                Some((_, parent)) => (*parent != "root").then(|| parent.to_string()),
                None => {
                    let mut subtags = locale_parse(&current);
                    if subtags.len() > 1 {
                        subtags.pop();
                        Some(subtags.join("_")).filter(|composed| !composed.is_empty())
                    } else {
                        None
                    }
                }
            };
            if let Some(parent) = &locale {
                locales.push(parent.clone());
            }
        }
        for (_, fallback) in &self.fallback_locales {
            if fallback != origin {
                locales.push(fallback.clone());
            }
        }
        let mut unique: Vec<String> = Vec::new();
        for locale in locales {
            if !unique.contains(&locale) {
                unique.push(locale);
            }
        }
        unique
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_parent_locales_like_symfony_with_intl() {
        let mut translator = Translator::default();
        translator
            .set_fallback_locales(vec![
                (0, "de-CH".into()),
                (1, "de".into()),
                (2, "en".into()),
                (3, "default".into()),
            ])
            .unwrap();
        assert_eq!(
            translator.compute_fallback_locales("de-CH"),
            ["de", "en", "default"]
        );
        assert_eq!(
            translator.compute_fallback_locales("zh-Hans-CN"),
            ["zh_Hans", "zh", "de-CH", "de", "en", "default"]
        );
        assert_eq!(
            translator.compute_fallback_locales("sr-Latn-RS"),
            ["sr_Latn", "de-CH", "de", "en", "default"]
        );
        assert_eq!(
            translator.compute_fallback_locales("nb"),
            ["no", "de-CH", "de", "en", "default"]
        );
    }
}
