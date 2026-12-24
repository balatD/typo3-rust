//! `SiteLanguagePresets`: the languages the site configuration offers for a new row.

use typo3_php::{Array, Value};

/// Language, title, navigation title, locale, base and flag.
type Preset = [&'static str; 6];

/// `getPresetDetailsForLanguage()`.
pub(crate) fn details(language: &str) -> Option<Array> {
    let preset = PRESETS.iter().find(|preset| preset[0] == language)?;
    Some(
        ["title", "navigationTitle", "locale", "base", "flag"]
            .into_iter()
            .zip(&preset[1..])
            .map(|(name, value)| (name, Value::from(*value)))
            .collect(),
    )
}

/// `getAllForSelector()`: by title.
pub(crate) fn options() -> Array {
    let mut presets: Vec<&Preset> = PRESETS.iter().collect();
    presets.sort_by_key(|preset| preset[1]);
    presets
        .into_iter()
        .map(|preset| {
            let option: Array = [
                ("value", Value::from(preset[0])),
                ("label", Value::from(preset[1])),
            ]
            .into_iter()
            .collect();
            (preset[1], Value::Array(option))
        })
        .collect()
}

#[rustfmt::skip]
static PRESETS: [Preset; 55] = [
    ["af-ZA", "Afrikaans", "Afrikaans", "af_ZA", "/af/", "af"],
    ["ar-SA", "Arabic", "العربية", "ar_SA", "/ar/", "sa"],
    ["bs-BA", "Bosnian", "Bosanski", "bs_BA", "/ba/", "ba"],
    ["bg-BG", "Bulgarian", "Български", "bg_BG", "/bg/", "bg"],
    ["ca-ES", "Catalan", "Català", "ca_ES", "/ca/", "catalonia"],
    ["zh-CN", "Chinese (Simplified)", "汉语", "zh_CN", "/cn/", "cn"],
    ["cs-CZ", "Czech", "Čeština", "cs_CZ", "/cz/", "cz"],
    ["cy-GB", "Welsh", "Cymraeg", "cy_GB", "/cy/", "cy"],
    ["da-DK", "Danish", "Dansk", "da_DK", "/da/", "dk"],
    ["de-DE", "German", "Deutsch", "de_DE", "/de/", "de"],
    ["el-GR", "Greek", "Ελληνικά", "el_GR", "/gr/", "gr"],
    ["en-US", "English", "English", "en_US", "/en/", "en-us-gb"],
    ["eo-XX", "Esperanto", "Esperanto", "eo_XX", "/eo/", "eo"],
    ["es-ES", "Spanish", "Español", "es_ES", "/es/", "es"],
    ["et-EE", "Estonian", "Eesti", "et_EE", "/et/", "ee"],
    ["eu-ES", "Basque", "Euskara", "eu_ES", "/eu/", "eu"],
    ["fa-IR", "Persian", "فارسی", "fa_IR", "/fa/", "ir"],
    ["fi-FI", "Finnish", "Suomi", "fi_FI", "/fi/", "fi"],
    ["fo-FO", "Faeroese", "Føroyskt", "fo_FO", "/fo/", "fo"],
    ["fr-FR", "French", "Français", "fr_FR", "/fr/", "fr"],
    ["fr-CA", "Canadian French", "Français canadien", "fr_CA", "/qc/", "qc"],
    ["gl-ES", "Galician", "Galego", "gl_ES", "/ga/", "gl"],
    ["kl-DK", "Greenlandic", "Kalaallisut", "kl_DK", "/gl/", "kl"],
    ["he-IL", "Hebrew", "עברית", "he_IL", "/he/", "il"],
    ["hi-IN", "Hindi", "हिन्दी", "hi_IN", "/hi/", "in"],
    ["hr-HR", "Croatian", "Hrvatski", "hr_HR", "/hr/", "hr"],
    ["hu-HU", "Hungarian", "Magyar", "hu_HU", "/hu/", "hu"],
    ["is-IS", "Icelandic", "Íslenska", "is_IS", "/is/", "is"],
    ["it-IT", "Italian", "Italiano", "it_IT", "/it/", "it"],
    ["ja-JP", "Japanese", "日本語", "ja_JP", "/jp/", "jp"],
    ["ka-GE", "Georgian", "ქართული", "ka_GE", "/ge/", "ge"],
    ["km-KH", "Khmer", "ភាសាខ្មែរ", "km_KH", "/km/", "km"],
    ["ko-KR", "Korean", "한국말", "ko_KR", "/kr/", "kr"],
    ["lt-LT", "Lithuanian", "Lietuvių", "lt_LT", "/lt/", "lt"],
    ["lv-LV", "Latvian", "Latviešu", "lv_LV", "/lv/", "lv"],
    ["mi-NZ", "Maori", "Māori", "mi_NZ", "/mi/", "mi"],
    ["ms-MY", "Malay", "Bahasa Melayu", "ms_MY", "/ms/", "my"],
    ["nl-NL", "Dutch", "Nederlands", "nl_NL", "/nl/", "nl"],
    ["no-NO", "Norwegian", "Norsk", "no_NO", "/no/", "no"],
    ["pl-PL", "Polish", "Polski", "pl_PL", "/pl/", "pl"],
    ["pt-PT", "Portuguese", "Português", "pt_PT", "/pt/", "pt"],
    ["pt-BR", "Brazilian Portuguese", "Português brasileiro", "pt_BR", "/br/", "br"],
    ["ro-RO", "Romanian", "Română", "ro_RO", "/ro/", "ro"],
    ["ru-RU", "Russian", "Русский", "ru_RU", "/ru/", "ru"],
    ["sl-SI", "Slovenian", "Slovenščina", "sl_SI", "/si/", "si"],
    ["sk-SK", "Slovak", "Slovenčina", "sk_SK", "/sk/", "sk"],
    ["sn_ZW", "Shona (Bantu)", "chiShona", "sn_ZW", "/sn/", "zw"],
    ["sv-SE", "Swedish", "Svenska", "sv_SE", "/se/", "se"],
    ["sq-AL", "Albanian", "Gjuha shqipe", "sq_AL", "/sq/", "al"],
    ["sr-YO", "Serbian", "Српски / Srpski", "sr_YO", "/sr/", "rs"],
    ["th-TH", "Thai", "ภาษาไทย", "th_TH", "/th/", "th"],
    ["tr-TR", "Turkish", "Türkçe", "tr_TR", "/tr/", "tr"],
    ["uk-UA", "Ukrainian", "Українська", "uk_UA", "/ua/", "ua"],
    ["vi-VN", "Vietnamese", "Tiếng Việt", "vi_VN", "/vn/", "vn"],
    ["zh-HK", "Chinese (Traditional)", "漢語", "zh_HK", "/hk/", "hk"],
];
