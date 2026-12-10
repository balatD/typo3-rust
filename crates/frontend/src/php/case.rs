//! `mb_strtoupper()`, `mb_strtolower()` and `mb_convert_case(MB_CASE_TITLE)` of PHP 8.2:
//! full case mapping per character, without the conditional final sigma (PHP 8.3).

use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};

pub fn upper(s: &str) -> String {
    s.chars().flat_map(char::to_uppercase).collect()
}

pub fn lower(s: &str) -> String {
    s.chars().flat_map(char::to_lowercase).collect()
}

/// `MB_CASE_TITLE`: title case after an uncased character, lower case inside words.
pub fn title(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_word = false;
    for c in s.chars() {
        if in_word {
            out.extend(c.to_lowercase());
        } else {
            push_titlecase(&mut out, c);
        }
        if !is_case_ignorable(c) {
            in_word = is_cased(c);
        }
    }
    out
}

fn is_cased(c: char) -> bool {
    c.is_lowercase() || c.is_uppercase() || c.general_category() == GeneralCategory::TitlecaseLetter
}

fn is_case_ignorable(c: char) -> bool {
    matches!(
        c,
        '\'' | '.'
            | ':'
            | '^'
            | '`'
            | '\u{00A8}'
            | '\u{00AD}'
            | '\u{00AF}'
            | '\u{00B4}'
            | '\u{00B7}'
            | '\u{00B8}'
            | '\u{0387}'
            | '\u{055F}'
            | '\u{05F4}'
            | '\u{2018}'
            | '\u{2019}'
            | '\u{2024}'
            | '\u{2027}'
            | '\u{FE13}'
            | '\u{FE52}'
            | '\u{FE55}'
            | '\u{FF07}'
            | '\u{FF0E}'
            | '\u{FF1A}'
    ) || matches!(
        c.general_category(),
        GeneralCategory::NonspacingMark
            | GeneralCategory::EnclosingMark
            | GeneralCategory::Format
            | GeneralCategory::ModifierLetter
            | GeneralCategory::ModifierSymbol
    )
}

/// Full title case mapping (UnicodeData titlecase plus the unconditional SpecialCasing rules).
fn push_titlecase(out: &mut String, c: char) {
    let special: Option<&str> = match c {
        '\u{00DF}' => Some("Ss"),
        '\u{FB00}' => Some("Ff"),
        '\u{FB01}' => Some("Fi"),
        '\u{FB02}' => Some("Fl"),
        '\u{FB03}' => Some("Ffi"),
        '\u{FB04}' => Some("Ffl"),
        '\u{FB05}' | '\u{FB06}' => Some("St"),
        '\u{0587}' => Some("\u{0535}\u{0582}"),
        '\u{FB13}' => Some("\u{0544}\u{0576}"),
        '\u{FB14}' => Some("\u{0544}\u{0565}"),
        '\u{FB15}' => Some("\u{0544}\u{056B}"),
        '\u{FB16}' => Some("\u{054E}\u{0576}"),
        '\u{FB17}' => Some("\u{0544}\u{056D}"),
        '\u{01C4}' | '\u{01C5}' | '\u{01C6}' => Some("\u{01C5}"),
        '\u{01C7}' | '\u{01C8}' | '\u{01C9}' => Some("\u{01C8}"),
        '\u{01CA}' | '\u{01CB}' | '\u{01CC}' => Some("\u{01CB}"),
        '\u{01F1}' | '\u{01F2}' | '\u{01F3}' => Some("\u{01F2}"),
        '\u{1FB2}' => Some("\u{1FBA}\u{0345}"),
        '\u{1FB4}' => Some("\u{0386}\u{0345}"),
        '\u{1FC2}' => Some("\u{1FCA}\u{0345}"),
        '\u{1FC4}' => Some("\u{0389}\u{0345}"),
        '\u{1FF2}' => Some("\u{1FFA}\u{0345}"),
        '\u{1FF4}' => Some("\u{038F}\u{0345}"),
        '\u{1FB7}' => Some("\u{0391}\u{0342}\u{0345}"),
        '\u{1FC7}' => Some("\u{0397}\u{0342}\u{0345}"),
        '\u{1FF7}' => Some("\u{03A9}\u{0342}\u{0345}"),
        '\u{1FB3}' | '\u{1FBC}' => Some("\u{1FBC}"),
        '\u{1FC3}' | '\u{1FCC}' => Some("\u{1FCC}"),
        '\u{1FF3}' | '\u{1FFC}' => Some("\u{1FFC}"),
        _ => None,
    };
    if let Some(mapped) = special {
        out.push_str(mapped);
        return;
    }
    if let '\u{1F80}'..='\u{1FAF}' = c {
        // Greek with ypogegrammeni: the title case form is the prosgegrammeni capital.
        out.push(char::from_u32((c as u32) | 0x08).unwrap_or(c));
        return;
    }
    if let '\u{10D0}'..='\u{10FA}' | '\u{10FD}'..='\u{10FF}' = c {
        // Georgian Mkhedruli has an uppercase (Mtavruli) but no title case mapping.
        out.push(c);
        return;
    }
    out.extend(c.to_uppercase());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_like_mbstring() {
        assert_eq!(upper("ßtraße ǆ"), "SSTRASSE Ǆ");
        assert_eq!(
            title("hello wORLD o'neil ǆemal 1st-class ŉ"),
            "Hello World O'neil ǅemal 1St-Class ʼN"
        );
        assert_eq!(lower("ΣΑΣ"), "σασ");
    }
}
