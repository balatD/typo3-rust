//! `CharsetConverter::utf8_char_mapping()` with the table of `CharsetProvider`.

use std::collections::HashMap;
use std::sync::OnceLock;

/// `CharsetConverter::utf8_char_mapping()`: characters to ASCII by the table of
/// `CharsetProvider`. Bytes of a sequence are counted by its first byte; stray continuation bytes
/// are dropped.
pub fn utf8_char_mapping(value: &[u8]) -> Vec<u8> {
    let mapping = char_mapping();
    let mut out = Vec::with_capacity(value.len());
    let mut i = 0;
    while i < value.len() {
        let c = value[i];
        let character: &[u8] = if c & 0x80 == 0 {
            &value[i..=i]
        } else if c & 0xC0 == 0xC0 {
            let length = c.leading_ones() as usize;
            let character = &value[i..(i + length).min(value.len())];
            i += length - 1;
            character
        } else {
            &[]
        };
        match mapping.get(character) {
            Some(replacement) => out.extend_from_slice(replacement),
            None => out.extend_from_slice(character),
        }
        i += 1;
    }
    out
}

/// The `utf-8` table of `CharsetProvider::RAW_DATA`, read from the upstream class.
fn char_mapping() -> &'static HashMap<Vec<u8>, Vec<u8>> {
    static MAPPING: OnceLock<HashMap<Vec<u8>, Vec<u8>>> = OnceLock::new();
    MAPPING.get_or_init(|| {
        let source = include_str!("../../../typo3/sysext/core/Classes/Charset/CharsetProvider.php");
        let start = source.find("'utf-8' => [").unwrap_or(source.len());
        let mut mapping = HashMap::new();
        for line in source[start..].lines().skip(1) {
            let line = line.trim().as_bytes();
            if line == b"]," {
                break;
            }
            let Some((key, rest)) = single_quoted(line) else {
                continue;
            };
            let Some((value, _)) = rest.strip_prefix(b" => ").and_then(single_quoted) else {
                continue;
            };
            mapping.insert(key, value);
        }
        mapping
    })
}

/// A PHP single-quoted string literal at the start of the input, and the input after it.
fn single_quoted(input: &[u8]) -> Option<(Vec<u8>, &[u8])> {
    let mut rest = input.strip_prefix(b"'")?;
    let mut value = Vec::new();
    loop {
        match rest {
            [b'\\', escaped @ (b'\'' | b'\\'), tail @ ..] => {
                value.push(*escaped);
                rest = tail;
            }
            [b'\'', tail @ ..] => return Some((value, tail)),
            [c, tail @ ..] => {
                value.push(*c);
                rest = tail;
            }
            [] => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_umlauts_to_ascii() {
        assert_eq!(utf8_char_mapping("Grüße".as_bytes()), b"Gruesse");
    }
}
