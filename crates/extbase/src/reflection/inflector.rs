//! `EnglishInflector::singularize()` of symfony/string: how `PropertyAccessor` finds the adder and
//! remover of a plural property.

/// `PLURAL_MAP`: the plural suffix, whether a vowel and a consonant may precede it, and the
/// singular suffixes.
#[rustfmt::skip]
const PLURALS: &[(&str, bool, bool, &[&str])] = &[
    ("insignias", true, true, &["insigne"]),
    ("insignia", true, true, &["insigne"]),
    ("passersby", true, true, &["passerby"]),
    ("nodes", true, true, &["node"]),
    ("bacteria", true, true, &["bacterium"]),
    ("issues", true, true, &["issue"]),
    ("corpora", true, true, &["corpus"]),
    ("criteria", true, true, &["criterion"]),
    ("curricula", true, true, &["curriculum"]),
    ("quora", true, true, &["quorum"]),
    ("genera", true, true, &["genus"]),
    ("media", true, true, &["medium"]),
    ("memoranda", true, true, &["memorandum"]),
    ("phenomena", true, true, &["phenomenon"]),
    ("strata", true, true, &["stratum"]),
    ("ae", true, true, &["a"]),
    ("services", true, true, &["service"]),
    ("ice", false, true, &["ouse"]),
    ("eese", false, true, &["oose"]),
    ("i", true, true, &["us"]),
    ("men", true, true, &["man"]),
    ("children", true, true, &["child"]),
    ("oxen", false, false, &["ox"]),
    ("ices", false, true, &["ex", "ix", "ice"]),
    ("codes", false, true, &["code"]),
    ("selfies", true, true, &["selfie"]),
    ("zombies", true, true, &["zombie"]),
    ("movies", true, true, &["movie"]),
    ("names", true, false, &["name"]),
    ("pectuses", true, true, &["pectus"]),
    ("feet", true, true, &["foot"]),
    ("geese", true, true, &["goose"]),
    ("teeth", true, true, &["tooth"]),
    ("news", true, true, &["news"]),
    ("series", true, true, &["series"]),
    ("ies", false, true, &["y"]),
    ("sses", true, false, &["ss"]),
    ("statuses", true, true, &["status"]),
    ("les", true, true, &["le"]),
    ("ses", true, true, &["s", "se", "sis"]),
    ("tives", true, true, &["tive"]),
    ("drives", false, true, &["drive"]),
    ("knives", true, true, &["knife"]),
    ("wives", true, true, &["wife"]),
    ("lives", false, true, &["life"]),
    ("ives", true, true, &["ive"]),
    ("moves", true, true, &["move"]),
    ("ves", true, true, &["f", "ve", "ff"]),
    ("axes", false, false, &["ax", "axe", "axis"]),
    ("xes", true, false, &["x"]),
    ("zzes", true, false, &["z"]),
    ("eaus", false, true, &["eau"]),
    ("ees", true, true, &["ee"]),
    ("dges", true, true, &["dge"]),
    ("outages", true, true, &["outage"]),
    ("ces", true, true, &["ce"]),
    ("es", true, true, &["", "e"]),
    ("status", true, true, &["status"]),
    ("s", true, true, &[""]),
    ("eaux", false, true, &["eau"]),
    ("people", true, true, &["person"]),
];

/// `UNINFLECTED`.
#[rustfmt::skip]
const UNINFLECTED: &[&str] = &[
    "", "data", "deer", "equipment", "feedback", "fish", "health", "history", "info", "information", "money", "moose", "series", "sheep", "species", "traffic", "aircraft", "hardware",
];

/// The possible singular forms of a plural.
pub(super) fn singularize(plural: &str) -> Vec<String> {
    let lower = plural.to_ascii_lowercase();
    if UNINFLECTED.contains(&lower.as_str()) {
        return vec![plural.to_owned()];
    }
    for (suffix, after_vowel, after_consonant, singulars) in PLURALS {
        let Some(base) = lower.strip_suffix(suffix) else {
            continue;
        };
        if let Some(previous) = base.bytes().last() {
            let vowel = b"aeiou".contains(&previous);
            if (vowel && !after_vowel) || (!vowel && !after_consonant) {
                continue;
            }
        }
        let upper = plural.as_bytes()[base.len()].is_ascii_uppercase();
        return singulars
            .iter()
            .map(|singular| {
                let singular = if upper {
                    super::attributes::ucfirst(singular)
                } else {
                    (*singular).to_owned()
                };
                format!("{}{singular}", &plural[..base.len()])
            })
            .collect();
    }
    vec![plural.to_owned()]
}
