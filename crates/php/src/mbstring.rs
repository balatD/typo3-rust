//! UTF-8 conversions of PHP 8.3's mbstring (`mb_convert_encoding()` from and to UTF-8,
//! `mb_decode_numericentity()`), with the decoder and encoder of libmbfl.

/// libmbfl's marker for a byte sequence that is invalid in the source encoding.
const BAD_INPUT: u32 = 0xffff_fffe;

/// `mb_utf8_to_wchar()`: code points, invalid sequences as [`BAD_INPUT`]. Surrogates and
/// overlong forms are invalid; the number of bytes an invalid sequence consumes follows
/// libmbfl exactly.
fn utf8_to_wchar(s: &[u8]) -> Vec<u32> {
    let mut out = Vec::with_capacity(s.len());
    let e = s.len();
    let mut p = 0;
    while p < e {
        let c = s[p];
        p += 1;
        if c < 0x80 {
            out.push(u32::from(c));
        } else if c < 0xc2 {
            out.push(BAD_INPUT);
        } else if c <= 0xdf {
            if p < e {
                let c2 = s[p];
                p += 1;
                if c2 & 0xc0 != 0x80 {
                    out.push(BAD_INPUT);
                    p -= 1;
                } else {
                    out.push((u32::from(c & 0x1f) << 6) | u32::from(c2 & 0x3f));
                }
            } else {
                out.push(BAD_INPUT);
            }
        } else if c <= 0xef {
            if e - p >= 2 {
                let c2 = s[p];
                let c3 = s[p + 1];
                p += 2;
                if c2 & 0xc0 != 0x80 || (c == 0xe0 && c2 < 0xa0) || (c == 0xed && c2 >= 0xa0) {
                    out.push(BAD_INPUT);
                    p -= 2;
                } else if c3 & 0xc0 != 0x80 {
                    out.push(BAD_INPUT);
                    p -= 1;
                } else {
                    out.push(
                        (u32::from(c & 0xf) << 12)
                            | (u32::from(c2 & 0x3f) << 6)
                            | u32::from(c3 & 0x3f),
                    );
                }
            } else {
                out.push(BAD_INPUT);
                if p < e
                    && (c != 0xe0 || s[p] >= 0xa0)
                    && (c != 0xed || s[p] < 0xa0)
                    && s[p] & 0xc0 == 0x80
                {
                    p += 1;
                    if p < e && s[p] & 0xc0 == 0x80 {
                        p += 1;
                    }
                }
            }
        } else if c <= 0xf4 {
            if e - p >= 3 {
                let c2 = s[p];
                let c3 = s[p + 1];
                let c4 = s[p + 2];
                p += 3;
                if c2 & 0xc0 != 0x80 || (c == 0xf0 && c2 < 0x90) || (c == 0xf4 && c2 >= 0x90) {
                    out.push(BAD_INPUT);
                    p -= 3;
                } else if c3 & 0xc0 != 0x80 {
                    out.push(BAD_INPUT);
                    p -= 2;
                } else if c4 & 0xc0 != 0x80 {
                    out.push(BAD_INPUT);
                    p -= 1;
                } else {
                    out.push(
                        (u32::from(c & 0x7) << 18)
                            | (u32::from(c2 & 0x3f) << 12)
                            | (u32::from(c3 & 0x3f) << 6)
                            | u32::from(c4 & 0x3f),
                    );
                }
            } else {
                out.push(BAD_INPUT);
                if p < e {
                    let c2 = s[p];
                    if (c == 0xf0 && c2 >= 0x90)
                        || (c == 0xf4 && c2 < 0x90)
                        || (0xf1..=0xf3).contains(&c)
                    {
                        while p < e && s[p] & 0xc0 == 0x80 {
                            p += 1;
                        }
                    }
                }
            }
        } else {
            out.push(BAD_INPUT);
        }
    }
    out
}

/// `mb_wchar_to_utf8()`: surrogates are encoded like any other code point; code points beyond
/// U+10FFFF and [`BAD_INPUT`] become `substitute` (`MBFL_OUTPUTFILTER_ILLEGAL_MODE_CHAR`).
fn wchar_to_utf8(wchars: &[u32], substitute: u32, out: &mut Vec<u8>) {
    for &w in wchars {
        encode_code_point(w, substitute, out);
    }
}

fn encode_code_point(w: u32, substitute: u32, out: &mut Vec<u8>) {
    if w < 0x80 {
        out.push(w as u8);
    } else if w < 0x800 {
        out.extend_from_slice(&[((w >> 6) & 0x1f) as u8 | 0xc0, (w & 0x3f) as u8 | 0x80]);
    } else if w < 0x10000 {
        out.extend_from_slice(&[
            ((w >> 12) & 0xf) as u8 | 0xe0,
            ((w >> 6) & 0x3f) as u8 | 0x80,
            (w & 0x3f) as u8 | 0x80,
        ]);
    } else if w < 0x110000 {
        out.extend_from_slice(&[
            ((w >> 18) & 0x7) as u8 | 0xf0,
            ((w >> 12) & 0x3f) as u8 | 0x80,
            ((w >> 6) & 0x3f) as u8 | 0x80,
            (w & 0x3f) as u8 | 0x80,
        ]);
    } else if substitute < 0x110000 {
        // mb_illegal_output() falls back to '?' should the replacement not be encodable
        encode_code_point(substitute, u32::from(b'?'), out);
    } else {
        out.push(b'?');
    }
}

/// `mb_convert_encoding($s, 'UTF-8', 'UTF-8')` after `mb_substitute_character($substitute)`:
/// every invalid byte sequence becomes the substitute character.
pub fn mb_convert_encoding_utf8(s: &[u8], substitute: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    wchar_to_utf8(&utf8_to_wchar(s), substitute, &mut out);
    out
}

/// `mb_decode_numericentity($s, $map, 'UTF-8')` (`html_numeric_entity_decode()` of PHP 8.3)
/// with the default substitute character `?`. `map` holds `[low, high, offset, mask]` entries;
/// decimal entities take 1 to 10 digits, hexadecimal ones (`&#x`, lowercase only) 1 to 8, the
/// trailing `;` is optional.
pub fn mb_decode_numericentity(s: &[u8], map: &[[u32; 4]]) -> Vec<u8> {
    const DEC_MIN: usize = 3;
    const HEX_MIN: usize = 4;
    const DEC_MAX: usize = 12;
    const HEX_MAX: usize = 11;
    let deconvert = |number: u32| {
        map.iter().find_map(|[low, high, offset, _]| {
            let code_point = number.wrapping_sub(*offset);
            (code_point >= *low && code_point <= *high).then_some(code_point)
        })
    };
    let w = utf8_to_wchar(s);
    let at = |i: usize| w.get(i).copied().unwrap_or(u32::from(b'&'));
    let is_digit = |c: u32| (u32::from(b'0')..=u32::from(b'9')).contains(&c);
    let is_hex = |c: u32| {
        is_digit(c)
            || (u32::from(b'A')..=u32::from(b'F')).contains(&c)
            || (u32::from(b'a')..=u32::from(b'f')).contains(&c)
    };
    let mut converted = Vec::with_capacity(w.len());
    let mut p = 0;
    while p < w.len() {
        if w[p] != u32::from(b'&') {
            converted.push(w[p]);
            p += 1;
            continue;
        }
        let mut p2 = p + 1;
        if at(p2) != u32::from(b'#') {
            converted.push(u32::from(b'&'));
            p = p2;
            continue;
        }
        p2 += 1;
        let hex = at(p2) == u32::from(b'x');
        let (min, max, radix, digits_start) = if hex {
            p2 += 1;
            (HEX_MIN, HEX_MAX, 16, p + 3)
        } else {
            (DEC_MIN, DEC_MAX, 10, p + 2)
        };
        while p2 < w.len() && if hex { is_hex(w[p2]) } else { is_digit(w[p2]) } {
            p2 += 1;
        }
        let length = p2 - p;
        let mut decoded = None;
        if (min..=max).contains(&length) {
            let mut value: u32 = 0;
            let mut too_big = false;
            for &c in &w[digits_start..p2] {
                if radix == 10 && value > 0x1999_9999 {
                    too_big = true;
                    break;
                }
                let digit = char::from_u32(c)
                    .and_then(|c| c.to_digit(radix))
                    .unwrap_or(0);
                value = value.wrapping_mul(radix).wrapping_add(digit);
            }
            if !too_big {
                decoded = deconvert(value);
            }
        }
        match decoded {
            Some(code_point) => {
                converted.push(code_point);
                if at(p2) == u32::from(b';') && p2 < w.len() {
                    p2 += 1;
                }
            }
            None => converted.extend_from_slice(&w[p..p2]),
        }
        p = p2;
    }
    let mut out = Vec::with_capacity(s.len());
    wchar_to_utf8(&converted, u32::from(b'?'), &mut out);
    out
}

/// `mb_strlen($s, 'UTF-8')` of PHP 8.3: the code points of the decoded string, every invalid
/// byte sequence counting as one.
pub fn mb_strlen_utf8(s: &[u8]) -> usize {
    utf8_to_wchar(s).len()
}

/// `mb_substr($s, $start, $length, 'UTF-8')` of PHP 8.3: negative start and length count from
/// the end; invalid byte sequences become `?` in the result.
pub fn mb_substr_utf8(s: &[u8], start: i64, length: Option<i64>) -> Vec<u8> {
    let wchars = utf8_to_wchar(s);
    let count = wchars.len() as i64;
    let from = if start >= 0 {
        start
    } else if -start < count {
        count + start
    } else {
        0
    };
    let length = match length {
        None => i64::MAX,
        Some(length) if length >= 0 => length,
        Some(length) if from < count && -length < count - from => count - from + length,
        Some(_) => 0,
    };
    if length == 0 || from >= s.len() as i64 || from >= count {
        return Vec::new();
    }
    let end = from.saturating_add(length).min(count);
    let mut out = Vec::new();
    wchar_to_utf8(
        &wchars[from as usize..end as usize],
        u32::from(b'?'),
        &mut out,
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_sequences_are_substituted_like_libmbfl() {
        let fffd = "\u{fffd}";
        assert_eq!(
            mb_convert_encoding_utf8(b"a\xffb\xc3", 0xfffd),
            format!("a{fffd}b{fffd}").into_bytes()
        );
        assert_eq!(
            mb_convert_encoding_utf8(b"\xe2\x82x", 0xfffd),
            format!("{fffd}x").into_bytes()
        );
        assert_eq!(
            mb_convert_encoding_utf8(b"\xed\xa0\x80", 0xfffd),
            format!("{fffd}{fffd}{fffd}").into_bytes()
        );
    }

    #[test]
    fn numeric_entities_are_decoded_like_php_8_3() {
        let map = [[0, 0x2ffff, 0, 0xffff]];
        assert_eq!(mb_decode_numericentity(b"&#65;", &map), b"A");
        assert_eq!(
            mb_decode_numericentity(b"&#128512;", &map),
            "\u{1f600}".as_bytes()
        );
        assert_eq!(mb_decode_numericentity(b"&#1114112;", &map), b"&#1114112;");
        assert_eq!(mb_decode_numericentity(b"&#;", &map), b"&#;");
        assert_eq!(mb_decode_numericentity(b"&#55296;", &map), b"\xed\xa0\x80");
        assert_eq!(
            mb_decode_numericentity(b"&#00000000065;", &map),
            b"&#00000000065;"
        );
        assert_eq!(mb_decode_numericentity(b"&#x41", &map), b"A");
    }
}
