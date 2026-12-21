//! `\Collator::compare()` of ext-intl (ICU) for printable ASCII: the root collation of CLDR at
//! tertiary strength with `\Collator::NUMERIC_COLLATION` switched on or off. Strings with other
//! characters are not supported (`None`), ICU's tables for them are not ported.

use std::cmp::Ordering;

/// The variable characters of printable ASCII in their CLDR root order.
const VARIABLE: &[u8] = b" _-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";

/// A collation element: the primary weight (with the digits of a number for numeric
/// collation) and the tertiary weight.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Primary {
    Variable(usize),
    /// Digits of a number without leading zeros (numeric collation) or a single digit.
    Number(Vec<u8>),
    Letter(u8),
}

impl Primary {
    fn rank(&self) -> u8 {
        match self {
            Primary::Variable(_) => 0,
            Primary::Number(_) => 1,
            Primary::Letter(_) => 2,
        }
    }
}

impl Ord for Primary {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Primary::Variable(a), Primary::Variable(b)) => a.cmp(b),
            (Primary::Letter(a), Primary::Letter(b)) => a.cmp(b),
            (Primary::Number(a), Primary::Number(b)) => {
                a.len().cmp(&b.len()).then_with(|| a.cmp(b))
            }
            _ => self.rank().cmp(&other.rank()),
        }
    }
}

impl PartialOrd for Primary {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// The collation elements of a string: primary weights and tertiary weights (upper case after
/// lower case); `None` for characters outside printable ASCII.
fn elements(text: &str, numeric: bool) -> Option<(Vec<Primary>, Vec<u8>)> {
    let bytes = text.as_bytes();
    let mut primaries = Vec::new();
    let mut tertiaries = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte.is_ascii_digit() {
            if numeric {
                let start = index;
                while index < bytes.len() && bytes[index].is_ascii_digit() {
                    index += 1;
                }
                let digits = &bytes[start..index];
                let first = digits
                    .iter()
                    .position(|digit| *digit != b'0')
                    .unwrap_or(digits.len());
                let mut value = digits[first..].to_vec();
                if value.is_empty() {
                    value.push(b'0');
                }
                primaries.push(Primary::Number(value));
                tertiaries.push(0);
                continue;
            }
            primaries.push(Primary::Number(vec![byte]));
            tertiaries.push(0);
        } else if byte.is_ascii_alphabetic() {
            primaries.push(Primary::Letter(byte.to_ascii_lowercase()));
            tertiaries.push(u8::from(byte.is_ascii_uppercase()));
        } else if let Some(position) = VARIABLE.iter().position(|variable| *variable == byte) {
            primaries.push(Primary::Variable(position));
            tertiaries.push(0);
        } else {
            return None;
        }
        index += 1;
    }
    Some((primaries, tertiaries))
}

/// `$collator->compare($a, $b)` of a root collator; `None` when a string has characters outside
/// printable ASCII.
pub fn compare(a: &str, b: &str, numeric: bool) -> Option<Ordering> {
    let (primary_a, tertiary_a) = elements(a, numeric)?;
    let (primary_b, tertiary_b) = elements(b, numeric)?;
    Some(
        primary_a
            .cmp(&primary_b)
            .then_with(|| tertiary_a.cmp(&tertiary_b)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders_like_icu_root() {
        let mut names = vec![
            "report 10.txt",
            "Readme.md",
            "_temp_",
            "report 2.txt",
            "data.csv",
            "notes.txt",
            "a",
            "A",
            "B",
        ];
        names.sort_by(|a, b| compare(a, b, true).unwrap());
        assert_eq!(
            names,
            [
                "_temp_",
                "a",
                "A",
                "B",
                "data.csv",
                "notes.txt",
                "Readme.md",
                "report 2.txt",
                "report 10.txt"
            ]
        );
        assert_eq!(compare("38s", "100s", true), Some(Ordering::Less));
        assert_eq!(compare("38s", "100s", false), Some(Ordering::Greater));
        assert_eq!(compare("a01", "a1", true), Some(Ordering::Equal));
        assert_eq!(compare("ä", "a", true), None);
    }
}
