//! `\Collator` of ext-intl with the CLDR collations of ICU4X.

use std::cmp::Ordering;

use icu_collator::options::CollatorOptions;
use icu_collator::preferences::CollationNumericOrdering;
use icu_collator::{CollatorBorrowed, CollatorPreferences};
use icu_locale_core::Locale;

/// `new \Collator($locale)`.
pub struct Collator {
    collator: CollatorBorrowed<'static>,
    /// ICU4X has no collation for the language, although ICU has.
    missing: bool,
}

impl Collator {
    /// The collator of a locale, the root collation for unknown ones; `numeric` is the attribute
    /// `\Collator::NUMERIC_COLLATION`.
    pub fn new(locale: &str, numeric: bool) -> Self {
        let locale = Locale::try_from_str(&locale.replace('_', "-")).unwrap_or(Locale::UNKNOWN);
        let mut preferences = CollatorPreferences::from(&locale);
        if numeric {
            preferences.numeric_ordering = Some(CollationNumericOrdering::True);
        }
        let collator = icu_collator::Collator::try_new(preferences, CollatorOptions::default())
            .expect("the compiled data has the root collation");
        Self {
            collator,
            missing: locale.id.language.as_str() == "kl",
        }
    }

    /// Whether `compare()` orders the text like ICU: the Greenlandic order of letters outside
    /// ASCII is missing.
    pub fn supports(&self, text: &str) -> bool {
        !self.missing || text.is_ascii()
    }

    /// `compare()`.
    pub fn compare(&self, a: &str, b: &str) -> Ordering {
        self.collator.compare(a, b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_like_icu() {
        let root = Collator::new("en", true);
        assert_eq!(root.compare("report 2", "Report 10"), Ordering::Less);
        assert_eq!(root.compare("a01", "a1"), Ordering::Equal);
        assert_eq!(root.compare("Äpfel", "Zebra"), Ordering::Less);
        assert_eq!(
            Collator::new("en", false).compare("38s", "100s"),
            Ordering::Greater
        );
        assert_eq!(
            Collator::new("sv", true).compare("Äpfel", "Zebra"),
            Ordering::Greater
        );
    }
}
