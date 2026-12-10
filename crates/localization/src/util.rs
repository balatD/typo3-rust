//! `GeneralUtility` helpers the localization uses.

/// `GeneralUtility::trimExplode($delimiter, $string)` without removing empty values.
pub fn trim_explode(delimiter: &str, string: &str) -> Vec<String> {
    string
        .split(delimiter)
        .map(|part| String::from_utf8_lossy(typo3_php::string::trim(part.as_bytes())).into_owned())
        .collect()
}

/// `GeneralUtility::revExplode($delimiter, $string, 2)`.
pub fn rev_explode_2<'a>(delimiter: &str, string: &'a str) -> Vec<&'a str> {
    match string.rfind(delimiter) {
        Some(position) => vec![&string[..position], &string[position + delimiter.len()..]],
        None => vec![string],
    }
}

/// `GeneralUtility::camelCaseToLowerCaseUnderscored()`.
pub fn camel_case_to_lower_case_underscored(string: &str) -> String {
    let replaced =
        typo3_php::pcre::preg_replace(br"/(?<=\w)([A-Z])/", br"_\1", string.as_bytes(), -1)
            .unwrap_or_default();
    String::from_utf8_lossy(&typo3_php::string::mb_strtolower(&replaced)).into_owned()
}
