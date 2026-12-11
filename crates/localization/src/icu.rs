//! `MessageFormatter::formatMessage()` of PHP's intl extension (ICU MessageFormat) for the
//! patterns of the labels: simple arguments and `plural` with `=n`, `one` and `other`, for
//! languages whose cardinal rules are known here. Anything else fails as unsupported instead of
//! formatting differently.

use typo3_php::{Array, Key, Value};

use crate::Error;

/// The CLDR cardinal plural category of an integer.
fn plural_category(language: &str, n: i64) -> Result<&'static str, Error> {
    match language {
        // one: i = 1 and v = 0
        "en" | "de" | "nl" | "sv" | "da" | "nb" | "no" | "it" | "fi" | "et" => {
            Ok(if n == 1 { "one" } else { "other" })
        }
        // one: i = 0,1
        "fr" => Ok(if n == 0 || n == 1 { "one" } else { "other" }),
        other => Err(Error::Unsupported(format!(
            "ICU plural rules of the language \"{other}\""
        ))),
    }
}

/// An integer as the ICU number format of the language writes it.
fn format_number(language: &str, n: i64) -> Result<String, Error> {
    let separator = match language {
        "en" => ",",
        "de" | "it" | "nl" | "da" => ".",
        _ if n.abs() < 1000 => "",
        other => {
            return Err(Error::Unsupported(format!(
                "ICU number formats of the language \"{other}\""
            )));
        }
    };
    let digits = n.abs().to_string();
    let mut grouped = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push_str(separator);
        }
        grouped.push(digit);
    }
    Ok(if n < 0 {
        format!("-{grouped}")
    } else {
        grouped
    })
}

/// The position after the brace that closes the one at `start`.
fn closing_brace(chars: &[char], start: usize) -> Option<usize> {
    let mut depth = 0;
    for (index, c) in chars.iter().enumerate().skip(start) {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(index + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// `MessageFormatter::formatMessage($locale, $message, $arguments)`; `None` where the pattern
/// is invalid (PHP returns false).
pub(crate) fn format_message(
    language: &str,
    message: &str,
    arguments: &Array,
) -> Result<Option<String>, Error> {
    format_part(language, message, arguments, None)
}

fn format_part(
    language: &str,
    message: &str,
    arguments: &Array,
    number: Option<i64>,
) -> Result<Option<String>, Error> {
    if message.contains('\'') {
        return Err(Error::Unsupported("quoting in ICU messages".into()));
    }
    let chars: Vec<char> = message.chars().collect();
    let mut out = String::new();
    let mut index = 0;
    while index < chars.len() {
        match chars[index] {
            '{' => {
                let Some(end) = closing_brace(&chars, index) else {
                    return Ok(None);
                };
                let inner: String = chars[index + 1..end - 1].iter().collect();
                match format_argument(language, &inner, arguments)? {
                    Some(formatted) => out.push_str(&formatted),
                    None => return Ok(None),
                }
                index = end;
            }
            '}' => return Ok(None),
            '#' if number.is_some() => {
                out.push_str(&format_number(language, number.unwrap_or(0))?);
                index += 1;
            }
            c => {
                out.push(c);
                index += 1;
            }
        }
    }
    Ok(Some(out))
}

fn format_argument(
    language: &str,
    inner: &str,
    arguments: &Array,
) -> Result<Option<String>, Error> {
    let mut parts = inner.splitn(3, ',');
    let name = parts.next().unwrap_or_default().trim();
    let kind = parts.next().map(str::trim);
    let value = arguments.get(&Key::from(name)).cloned();
    match kind {
        None => Ok(Some(match value {
            None => format!("{{{name}}}"),
            Some(Value::Int(n)) => format_number(language, n)?,
            Some(Value::Float(_)) => {
                return Err(Error::Unsupported("ICU formats of floats".into()));
            }
            Some(other) => String::from_utf8_lossy(
                &typo3_php::php::to_string(&other, &mut typo3_php::Warnings(&mut Vec::new()))
                    .map_err(|error| Error::Unsupported(error.message))?,
            )
            .into_owned(),
        })),
        Some("plural") => {
            let n = match value {
                Some(Value::Int(n)) => n,
                Some(Value::String(s)) => match std::str::from_utf8(&s)
                    .ok()
                    .and_then(|s| s.parse::<i64>().ok())
                {
                    Some(n) => n,
                    None => return Err(Error::Unsupported("ICU plurals of non-integers".into())),
                },
                _ => return Err(Error::Unsupported("ICU plurals of non-integers".into())),
            };
            let rest = parts.next().unwrap_or_default();
            if rest.trim_start().starts_with("offset:") {
                return Err(Error::Unsupported("offsets of ICU plurals".into()));
            }
            let chars: Vec<char> = rest.chars().collect();
            let mut options: Vec<(String, String)> = Vec::new();
            let mut index = 0;
            while index < chars.len() {
                if chars[index].is_whitespace() {
                    index += 1;
                    continue;
                }
                let start = index;
                while index < chars.len() && chars[index] != '{' && !chars[index].is_whitespace() {
                    index += 1;
                }
                let selector: String = chars[start..index].iter().collect();
                while index < chars.len() && chars[index].is_whitespace() {
                    index += 1;
                }
                if index >= chars.len() || chars[index] != '{' {
                    return Ok(None);
                }
                let Some(end) = closing_brace(&chars, index) else {
                    return Ok(None);
                };
                options.push((selector, chars[index + 1..end - 1].iter().collect()));
                index = end;
            }
            let category = plural_category(language, n)?;
            let exact = format!("={n}");
            let chosen = options
                .iter()
                .find(|(selector, _)| *selector == exact)
                .or_else(|| options.iter().find(|(selector, _)| selector == category))
                .or_else(|| options.iter().find(|(selector, _)| selector == "other"));
            match chosen {
                Some((_, sub)) => format_part(language, sub, arguments, Some(n)),
                None => Ok(None),
            }
        }
        Some(other) => Err(Error::Unsupported(format!(
            "the ICU argument type \"{other}\""
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(n: i64) -> Array {
        [("count", Value::Int(n))].into_iter().collect()
    }

    #[test]
    fn formats_english_plurals() {
        let pattern = "{count, plural, one {# record} other {# records}}";
        assert_eq!(
            format_message("en", pattern, &count(1)).unwrap().unwrap(),
            "1 record"
        );
        assert_eq!(
            format_message("en", pattern, &count(2)).unwrap().unwrap(),
            "2 records"
        );
        assert_eq!(
            format_message("en", pattern, &count(1234))
                .unwrap()
                .unwrap(),
            "1,234 records"
        );
        assert_eq!(
            format_message("en", "{count, plural, =0 {none} other {# x}}", &count(0))
                .unwrap()
                .unwrap(),
            "none"
        );
    }

    #[test]
    fn fails_for_unknown_rules() {
        assert!(format_message("pl", "{count, plural, one {#} other {#}}", &count(2)).is_err());
    }
}
