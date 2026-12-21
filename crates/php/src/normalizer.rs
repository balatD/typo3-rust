//! `\Normalizer::normalize($value)` (NFC) with the Unicode data of the ICU of the PHP images in
//! `nfc.txt`; Hangul syllables are composed algorithmically.

use std::collections::HashMap;
use std::sync::OnceLock;

const S_BASE: u32 = 0xAC00;
const L_BASE: u32 = 0x1100;
const V_BASE: u32 = 0x1161;
const T_BASE: u32 = 0x11A7;
const L_COUNT: u32 = 19;
const V_COUNT: u32 = 21;
const T_COUNT: u32 = 28;
const N_COUNT: u32 = V_COUNT * T_COUNT;
const S_COUNT: u32 = L_COUNT * N_COUNT;

struct Data {
    combining_class: HashMap<char, u8>,
    decomposition: HashMap<char, Vec<char>>,
    composition: HashMap<(char, char), char>,
}

fn data() -> &'static Data {
    static DATA: OnceLock<Data> = OnceLock::new();
    DATA.get_or_init(|| {
        let mut data = Data {
            combining_class: HashMap::new(),
            decomposition: HashMap::new(),
            composition: HashMap::new(),
        };
        let code_point = |hex: &str| u32::from_str_radix(hex, 16).ok().and_then(char::from_u32);
        for line in include_str!("nfc.txt").lines() {
            if line.starts_with('#') {
                continue;
            }
            let columns: Vec<&str> = line.split(';').collect();
            let [character, class, decomposition, exclusion] = columns[..] else {
                continue;
            };
            let Some(character) = code_point(character) else {
                continue;
            };
            let class: u8 = class.parse().unwrap_or(0);
            if class != 0 {
                data.combining_class.insert(character, class);
            }
            let decomposition: Vec<char> =
                decomposition.split(' ').filter_map(code_point).collect();
            if let [first, second] = decomposition[..]
                && exclusion != "x"
            {
                data.composition.insert((first, second), character);
            }
            if !decomposition.is_empty() {
                data.decomposition.insert(character, decomposition);
            }
        }
        data
    })
}

fn class(data: &Data, character: char) -> u8 {
    data.combining_class.get(&character).copied().unwrap_or(0)
}

fn decompose(data: &Data, character: char, out: &mut Vec<char>) {
    let code = u32::from(character);
    if (S_BASE..S_BASE + S_COUNT).contains(&code) {
        let index = code - S_BASE;
        out.push(jamo(L_BASE + index / N_COUNT));
        out.push(jamo(V_BASE + index % N_COUNT / T_COUNT));
        if !index.is_multiple_of(T_COUNT) {
            out.push(jamo(T_BASE + index % T_COUNT));
        }
        return;
    }
    match data.decomposition.get(&character) {
        Some(parts) => {
            for &part in parts {
                decompose(data, part, out);
            }
        }
        None => out.push(character),
    }
}

fn jamo(code: u32) -> char {
    char::from_u32(code).unwrap_or_default()
}

fn compose(data: &Data, first: char, second: char) -> Option<char> {
    let (a, b) = (u32::from(first), u32::from(second));
    if (L_BASE..L_BASE + L_COUNT).contains(&a) && (V_BASE..V_BASE + V_COUNT).contains(&b) {
        return char::from_u32(S_BASE + ((a - L_BASE) * V_COUNT + (b - V_BASE)) * T_COUNT);
    }
    if (S_BASE..S_BASE + S_COUNT).contains(&a)
        && (a - S_BASE).is_multiple_of(T_COUNT)
        && (T_BASE + 1..T_BASE + T_COUNT).contains(&b)
    {
        return char::from_u32(a + b - T_BASE);
    }
    data.composition.get(&(first, second)).copied()
}

/// The canonical composition of the canonical decomposition, with the combining marks in
/// canonical order.
pub fn normalize(value: &str) -> String {
    if value.is_ascii() {
        return value.to_string();
    }
    let data = data();
    let mut characters = Vec::with_capacity(value.len());
    for character in value.chars() {
        decompose(data, character, &mut characters);
    }
    let mut start = 0;
    while start < characters.len() {
        if class(data, characters[start]) == 0 {
            start += 1;
            continue;
        }
        let mut end = start;
        while end < characters.len() && class(data, characters[end]) != 0 {
            end += 1;
        }
        characters[start..end].sort_by_key(|&character| class(data, character));
        start = end;
    }
    let mut out: Vec<char> = Vec::with_capacity(characters.len());
    let mut starter: Option<usize> = None;
    let mut last_class = 0;
    for character in characters {
        let character_class = class(data, character);
        if let Some(position) = starter
            && (position + 1 == out.len() || last_class < character_class)
            && let Some(composite) = compose(data, out[position], character)
        {
            out[position] = composite;
            continue;
        }
        if character_class == 0 {
            starter = Some(out.len());
        }
        last_class = character_class;
        out.push(character);
    }
    out.into_iter().collect()
}

/// `\Normalizer::normalize($value)` on a byte string: invalid UTF-8 makes PHP return `false`.
pub fn normalize_bytes(value: &[u8]) -> Option<Vec<u8>> {
    std::str::from_utf8(value)
        .ok()
        .map(|text| normalize(text).into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composes_decomposed_characters() {
        assert_eq!(normalize("a\u{0308}"), "ä");
        assert_eq!(normalize("ä"), "ä");
        assert_eq!(normalize("\u{1100}\u{1161}"), "가");
        assert_eq!(normalize_bytes(b"\xff"), None);
    }
}
