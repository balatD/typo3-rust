//! String functions of PHP 8.3 (`ext/standard`, `ext/mbstring`) as byte-exact ports.

use crate::Error;
use crate::error::Warnings;

/// `ENT_QUOTES` (`ENT_COMPAT` is 2, `ENT_NOQUOTES` 0).
pub const ENT_QUOTES: u32 = 3;
pub const ENT_COMPAT: u32 = 2;
pub const ENT_NOQUOTES: u32 = 0;
pub const ENT_IGNORE: u32 = 4;
pub const ENT_SUBSTITUTE: u32 = 8;
pub const ENT_XML1: u32 = 16;
pub const ENT_XHTML: u32 = 32;
pub const ENT_HTML5: u32 = 48;
pub const ENT_DISALLOWED: u32 = 128;

/// The flags `htmlspecialchars()` uses when none are passed.
pub const ENT_DEFAULT: u32 = ENT_QUOTES | ENT_SUBSTITUTE;

const HTML4_ENTITIES: &[&str] = &[
    "AElig", "Aacute", "Acirc", "Agrave", "Alpha", "Aring", "Atilde", "Auml", "Beta", "Ccedil",
    "Chi", "Dagger", "Delta", "ETH", "Eacute", "Ecirc", "Egrave", "Epsilon", "Eta", "Euml",
    "Gamma", "Iacute", "Icirc", "Igrave", "Iota", "Iuml", "Kappa", "Lambda", "Mu", "Ntilde", "Nu",
    "OElig", "Oacute", "Ocirc", "Ograve", "Omega", "Omicron", "Oslash", "Otilde", "Ouml", "Phi",
    "Pi", "Prime", "Psi", "Rho", "Scaron", "Sigma", "THORN", "Tau", "Theta", "Uacute", "Ucirc",
    "Ugrave", "Upsilon", "Uuml", "Xi", "Yacute", "Yuml", "Zeta", "aacute", "acirc", "acute",
    "aelig", "agrave", "alefsym", "alpha", "amp", "and", "ang", "aring", "asymp", "atilde", "auml",
    "bdquo", "beta", "brvbar", "bull", "cap", "ccedil", "cedil", "cent", "chi", "circ", "clubs",
    "cong", "copy", "crarr", "cup", "curren", "dArr", "dagger", "darr", "deg", "delta", "diams",
    "divide", "eacute", "ecirc", "egrave", "empty", "emsp", "ensp", "epsilon", "equiv", "eta",
    "eth", "euml", "euro", "exist", "fnof", "forall", "frac12", "frac14", "frac34", "frasl",
    "gamma", "ge", "gt", "hArr", "harr", "hearts", "hellip", "iacute", "icirc", "iexcl", "igrave",
    "image", "infin", "int", "iota", "iquest", "isin", "iuml", "kappa", "lArr", "lambda", "lang",
    "laquo", "larr", "lceil", "ldquo", "le", "lfloor", "lowast", "loz", "lrm", "lsaquo", "lsquo",
    "lt", "macr", "mdash", "micro", "middot", "minus", "mu", "nabla", "nbsp", "ndash", "ne", "ni",
    "not", "notin", "nsub", "ntilde", "nu", "oacute", "ocirc", "oelig", "ograve", "oline", "omega",
    "omicron", "oplus", "or", "ordf", "ordm", "oslash", "otilde", "otimes", "ouml", "para", "part",
    "permil", "perp", "phi", "pi", "piv", "plusmn", "pound", "prime", "prod", "prop", "psi",
    "quot", "rArr", "radic", "rang", "raquo", "rarr", "rceil", "rdquo", "real", "reg", "rfloor",
    "rho", "rlm", "rsaquo", "rsquo", "sbquo", "scaron", "sdot", "sect", "shy", "sigma", "sigmaf",
    "sim", "spades", "sub", "sube", "sum", "sup", "sup1", "sup2", "sup3", "supe", "szlig", "tau",
    "there4", "theta", "thetasym", "thinsp", "thorn", "tilde", "times", "trade", "uArr", "uacute",
    "uarr", "ucirc", "ugrave", "uml", "upsih", "upsilon", "uuml", "weierp", "xi", "yacute", "yen",
    "yuml", "zeta", "zwj", "zwnj",
];

fn utf8_lead(c: u8) -> bool {
    c < 0x80 || (0xc2..=0xf4).contains(&c)
}

fn utf8_trail(c: u8) -> bool {
    (0x80..=0xbf).contains(&c)
}

/// `get_next_char()` for UTF-8: the code point and the next position, or the bytes to skip.
fn next_utf8(s: &[u8], pos: usize) -> Result<(u32, usize), usize> {
    let at = |i: usize| s.get(pos + i).copied();
    let avail = s.len() - pos;
    let c = s[pos];
    if c < 0x80 {
        return Ok((u32::from(c), pos + 1));
    }
    if c < 0xc2 {
        return Err(pos + 1);
    }
    if c < 0xe0 {
        if avail < 2 {
            return Err(pos + 1);
        }
        let c1 = s[pos + 1];
        if !utf8_trail(c1) {
            return Err(pos + if utf8_lead(c1) { 1 } else { 2 });
        }
        let cp = (u32::from(c & 0x1f) << 6) | u32::from(c1 & 0x3f);
        if cp < 0x80 {
            return Err(pos + 2);
        }
        return Ok((cp, pos + 2));
    }
    if c < 0xf0 {
        if avail < 3 || !utf8_trail(s[pos + 1]) || !utf8_trail(s[pos + 2]) {
            if avail < 2 || utf8_lead(s[pos + 1]) {
                return Err(pos + 1);
            } else if avail < 3 || utf8_lead(s[pos + 2]) {
                return Err(pos + 2);
            }
            return Err(pos + 3);
        }
        let cp = (u32::from(c & 0x0f) << 12)
            | (u32::from(s[pos + 1] & 0x3f) << 6)
            | u32::from(s[pos + 2] & 0x3f);
        if cp < 0x800 || (0xd800..=0xdfff).contains(&cp) {
            return Err(pos + 3);
        }
        return Ok((cp, pos + 3));
    }
    if c < 0xf5 {
        let bad = |i: usize| at(i).is_none_or(|b| !utf8_trail(b));
        if avail < 4 || bad(1) || bad(2) || bad(3) {
            if avail < 2 || utf8_lead(s[pos + 1]) {
                return Err(pos + 1);
            } else if avail < 3 || utf8_lead(s[pos + 2]) {
                return Err(pos + 2);
            } else if avail < 4 || utf8_lead(s[pos + 3]) {
                return Err(pos + 3);
            }
            return Err(pos + 4);
        }
        let cp = (u32::from(c & 0x07) << 18)
            | (u32::from(s[pos + 1] & 0x3f) << 12)
            | (u32::from(s[pos + 2] & 0x3f) << 6)
            | u32::from(s[pos + 3] & 0x3f);
        if !(0x10000..=0x10ffff).contains(&cp) {
            return Err(pos + 4);
        }
        return Ok((cp, pos + 4));
    }
    Err(pos + 1)
}

fn numeric_entity_allowed(cp: u32, doctype: u32) -> bool {
    match doctype {
        ENT_XHTML | ENT_XML1 => {
            matches!(cp, 0x9 | 0xa | 0xd)
                || (0x20..=0xd7ff).contains(&cp)
                || (0xe000..=0x10ffff).contains(&cp) && cp != 0xfffe && cp != 0xffff
        }
        ENT_HTML5 => {
            (0x20..=0x7e).contains(&cp)
                || matches!(cp, 0x09..=0x0c)
                || (0xa0..=0xd7ff).contains(&cp)
                || (0xe000..=0x10ffff).contains(&cp)
                    && (cp & 0xffff) < 0xfffe
                    && !(0xfdd0..=0xfdef).contains(&cp)
        }
        _ => {
            (0x20..=0x7e).contains(&cp)
                || matches!(cp, 0x0a | 0x09 | 0x0d)
                || (0xa0..=0xd7ff).contains(&cp)
                || (0xe000..=0x10ffff).contains(&cp)
                    && (cp & 0xffff) < 0xfffe
                    && !(0xfdd0..=0xfdef).contains(&cp)
        }
    }
}

/// The length of a valid entity after `&` that `double_encode = false` keeps, if any.
fn existing_entity(s: &[u8], doctype: u32) -> Option<usize> {
    if s.first() == Some(&b'#') {
        let hex = matches!(s.get(1), Some(b'x' | b'X'));
        let start = if hex { 2 } else { 1 };
        let digits = s[start..]
            .iter()
            .take_while(|c| {
                if hex {
                    c.is_ascii_hexdigit()
                } else {
                    c.is_ascii_digit()
                }
            })
            .count();
        if digits == 0 || s.get(start + digits) != Some(&b';') {
            return None;
        }
        let text = std::str::from_utf8(&s[start..start + digits]).ok()?;
        let code = i64::from_str_radix(text, if hex { 16 } else { 10 }).unwrap_or(i64::MAX);
        if code > 0x10ffff
            || (doctype & ENT_DISALLOWED != 0 && !numeric_entity_allowed(code as u32, doctype & 48))
        {
            return None;
        }
        return Some(start + digits + 1);
    }
    let name = s.iter().take_while(|c| c.is_ascii_alphanumeric()).count();
    if name == 0 || s.get(name) != Some(&b';') {
        return None;
    }
    let text = std::str::from_utf8(&s[..name]).ok()?;
    let known = match doctype & 48 {
        ENT_XML1 => matches!(text, "quot" | "amp" | "lt" | "gt" | "apos"),
        ENT_XHTML => HTML4_ENTITIES.contains(&text) || text == "apos",
        ENT_HTML5 => HTML4_ENTITIES.contains(&text) || text == "apos",
        _ => HTML4_ENTITIES.contains(&text),
    };
    known.then_some(name + 1)
}

/// Whether `htmlspecialchars()` treats `charset` as UTF-8 (the default) or as a single-byte
/// charset; unknown charsets warn and fall back to UTF-8.
fn is_utf8_charset(charset: &[u8], function: &str, w: &mut Warnings) -> bool {
    if charset.is_empty() {
        return true;
    }
    let lower = charset.to_ascii_lowercase();
    match lower.as_slice() {
        b"utf-8" | b"utf8" => true,
        b"iso-8859-1" | b"iso8859-1" | b"iso-8859-15" | b"iso8859-15" | b"iso-8859-5"
        | b"iso8859-5" | b"cp1252" | b"windows-1252" | b"1252" | b"cp1251" | b"windows-1251"
        | b"win-1251" | b"cp866" | b"866" | b"ibm866" | b"koi8-r" | b"koi8-ru" | b"koi8r"
        | b"macroman" => false,
        _ => {
            w.warning(format!(
                "{function}(): Charset \"{}\" is not supported, assuming UTF-8",
                String::from_utf8_lossy(charset)
            ));
            true
        }
    }
}

/// `htmlspecialchars($string, $flags, $charset, $double_encode)`.
pub fn htmlspecialchars(
    s: &[u8],
    flags: u32,
    charset: &[u8],
    double_encode: bool,
    w: &mut Warnings,
) -> Vec<u8> {
    let utf8 = is_utf8_charset(charset, "htmlspecialchars", w);
    let doctype = flags & (48 | ENT_DISALLOWED);
    let mut out = Vec::with_capacity(s.len() + s.len() / 8);
    let mut pos = 0;
    while pos < s.len() {
        let c = s[pos];
        if utf8 && c >= 0x80 {
            match next_utf8(s, pos) {
                Ok((_, next)) => {
                    out.extend_from_slice(&s[pos..next]);
                    pos = next;
                }
                Err(next) => {
                    if flags & ENT_IGNORE != 0 {
                    } else if flags & ENT_SUBSTITUTE != 0 {
                        out.extend_from_slice("\u{fffd}".as_bytes());
                    } else {
                        return Vec::new();
                    }
                    pos = next;
                }
            }
            continue;
        }
        pos += 1;
        match c {
            b'&' => {
                if !double_encode && let Some(length) = existing_entity(&s[pos..], doctype) {
                    out.push(b'&');
                    out.extend_from_slice(&s[pos..pos + length]);
                    pos += length;
                } else {
                    out.extend_from_slice(b"&amp;");
                }
            }
            b'"' if flags & 2 != 0 => out.extend_from_slice(b"&quot;"),
            b'\'' if flags & 1 != 0 => out.extend_from_slice(if doctype & 48 == 0 {
                b"&#039;"
            } else {
                b"&apos;"
            }),
            b'<' => out.extend_from_slice(b"&lt;"),
            b'>' => out.extend_from_slice(b"&gt;"),
            _ => out.push(c),
        }
    }
    out
}

/// `htmlspecialchars_decode($string, $flags)` (`traverse_for_entities()` with `all = 0`):
/// decodes `&amp;`, `&quot;`, `&lt;`, `&gt;`, `&apos;` (not with `ENT_HTML401`) and the
/// numeric entities of these characters, quotes only with the matching quote flag.
pub fn htmlspecialchars_decode(s: &[u8], flags: u32) -> Vec<u8> {
    let doctype = flags & 48;
    let mut out = Vec::with_capacity(s.len());
    let mut p = 0;
    while p < s.len() {
        if s[p] != b'&' || p + 3 >= s.len() {
            out.push(s[p]);
            p += 1;
            continue;
        }
        let (code, next) = if s[p + 1] == b'#' {
            let mut next = p + 2;
            let hex = matches!(s[next], b'x' | b'X');
            if hex {
                next += 1;
            }
            let start = next;
            while next < s.len()
                && if hex {
                    s[next].is_ascii_hexdigit()
                } else {
                    s[next].is_ascii_digit()
                }
            {
                next += 1;
            }
            let code = if next == start || s.get(next) != Some(&b';') {
                None
            } else {
                let digits = std::str::from_utf8(&s[start..next]).unwrap_or("");
                i64::from_str_radix(digits, if hex { 16 } else { 10 })
                    .ok()
                    .filter(|code| matches!(code, 34 | 38 | 39 | 60 | 62))
                    .map(|code| code as u8)
            };
            (code, next)
        } else {
            let mut next = p + 1;
            while next < s.len() && s[next].is_ascii_alphanumeric() {
                next += 1;
            }
            let code = if next == p + 1 || s.get(next) != Some(&b';') {
                None
            } else {
                match &s[p + 1..next] {
                    b"amp" => Some(b'&'),
                    b"quot" => Some(b'"'),
                    b"lt" => Some(b'<'),
                    b"gt" => Some(b'>'),
                    b"apos" if doctype != 0 => Some(b'\''),
                    _ => None,
                }
            };
            (code, next)
        };
        match code {
            Some(b'\'') if flags & 1 == 0 => {}
            Some(b'"') if flags & 2 == 0 => {}
            Some(c) => {
                out.push(c);
                p = next + 1;
                continue;
            }
            None => {}
        }
        let end = next.min(s.len());
        out.extend_from_slice(&s[p..end]);
        p = end;
    }
    out
}

/// `php_charmask()`: the characters of a `trim()` character list with `a..z` ranges.
fn charmask(input: &[u8], function: &str, w: &mut Warnings) -> [bool; 256] {
    let mut mask = [false; 256];
    let len = input.len();
    let mut i = 0;
    while i < len {
        let c = input[i];
        if i + 3 < len && input[i + 1] == b'.' && input[i + 2] == b'.' && input[i + 3] >= c {
            for m in c..=input[i + 3] {
                mask[usize::from(m)] = true;
            }
            i += 4;
            continue;
        }
        if i + 1 < len && input[i] == b'.' && input[i + 1] == b'.' {
            let message = if i == 0 {
                "Invalid '..'-range, no character to the left of '..'"
            } else if i + 2 >= len {
                "Invalid '..'-range, no character to the right of '..'"
            } else if input[i - 1] > input[i + 2] {
                "Invalid '..'-range, '..'-range needs to be incrementing"
            } else {
                "Invalid '..'-range"
            };
            w.warning(format!("{function}(): {message}"));
            i += 1;
            continue;
        }
        mask[usize::from(c)] = true;
        i += 1;
    }
    mask
}

/// The default character list of `trim()`.
pub const TRIM_CHARACTERS: &[u8] = b" \t\n\r\0\x0B";

/// `trim()` (`mode` 3), `ltrim()` (1) and `rtrim()` (2) with a character list.
pub fn trim_with(s: &[u8], characters: &[u8], mode: u8, w: &mut Warnings) -> Vec<u8> {
    let function = match mode {
        1 => "ltrim",
        2 => "rtrim",
        _ => "trim",
    };
    let mask = charmask(characters, function, w);
    let mut start = 0;
    let mut end = s.len();
    if mode & 1 != 0 {
        while start < end && mask[usize::from(s[start])] {
            start += 1;
        }
    }
    if mode & 2 != 0 {
        while end > start && mask[usize::from(s[end - 1])] {
            end -= 1;
        }
    }
    s[start..end].to_vec()
}

/// `trim($s)` with the default character list.
pub fn trim(s: &[u8]) -> &[u8] {
    let is_trimmed = |c: &u8| TRIM_CHARACTERS.contains(c);
    let start = s.iter().take_while(|c| is_trimmed(c)).count();
    let end = s.len()
        - s[start..]
            .iter()
            .rev()
            .take_while(|c| is_trimmed(c))
            .count();
    &s[start..end]
}

/// `nl2br($s)` with XHTML line breaks.
pub fn nl2br(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        let c = s[i];
        if c == b'\r' || c == b'\n' {
            out.extend_from_slice(b"<br />");
            let next = s.get(i + 1).copied();
            if (c == b'\r' && next == Some(b'\n')) || (c == b'\n' && next == Some(b'\r')) {
                out.push(c);
                i += 1;
            }
            out.push(s[i]);
        } else {
            out.push(c);
        }
        i += 1;
    }
    out
}

/// `rawurlencode($s)`.
pub fn rawurlencode(s: &[u8]) -> Vec<u8> {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = Vec::with_capacity(s.len());
    for &c in s {
        if c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.' | b'~') {
            out.push(c);
        } else {
            out.extend_from_slice(&[b'%', HEX[usize::from(c >> 4)], HEX[usize::from(c & 15)]]);
        }
    }
    out
}

/// `ucfirst($s)`.
pub fn ucfirst(s: &[u8]) -> Vec<u8> {
    let mut out = s.to_vec();
    if let Some(first) = out.first_mut() {
        first.make_ascii_uppercase();
    }
    out
}

/// `lcfirst($s)`.
pub fn lcfirst(s: &[u8]) -> Vec<u8> {
    let mut out = s.to_vec();
    if let Some(first) = out.first_mut() {
        first.make_ascii_lowercase();
    }
    out
}

/// `str_replace($search, $replace, $subject)` for string arrays: each pair in order, a missing
/// replacement is the empty string, empty search strings are skipped.
pub fn str_replace(search: &[Vec<u8>], replace: &[Vec<u8>], subject: &[u8]) -> Vec<u8> {
    let mut subject = subject.to_vec();
    for (i, needle) in search.iter().enumerate() {
        if needle.is_empty() || subject.is_empty() {
            continue;
        }
        let replacement = replace.get(i).map(Vec::as_slice).unwrap_or_default();
        subject = replace_all(&subject, needle, replacement);
    }
    subject
}

/// Replaces every occurrence of `needle` (non-empty).
pub fn replace_all(subject: &[u8], needle: &[u8], replacement: &[u8]) -> Vec<u8> {
    if needle.is_empty() {
        return subject.to_vec();
    }
    let mut out = Vec::with_capacity(subject.len());
    let mut i = 0;
    while i < subject.len() {
        if subject[i..].starts_with(needle) {
            out.extend_from_slice(replacement);
            i += needle.len();
        } else {
            out.push(subject[i]);
            i += 1;
        }
    }
    out
}

/// `strpos()`-like search.
pub fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() {
        return (from <= haystack.len()).then_some(from);
    }
    haystack
        .get(from..)?
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|p| p + from)
}

/// `strrpos()`-like search.
pub fn rfind(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(haystack.len());
    }
    haystack
        .windows(needle.len())
        .rposition(|window| window == needle)
}

/// `substr_count($haystack, $needle)` for a non-empty needle.
pub fn substr_count(haystack: &[u8], needle: &[u8]) -> usize {
    let mut count = 0;
    let mut i = 0;
    while let Some(p) = find(haystack, needle, i) {
        count += 1;
        i = p + needle.len();
    }
    count
}

/// `dirname($path)` (`zend_dirname()`) on a system with "/" as separator.
pub fn dirname(path: &[u8]) -> Vec<u8> {
    if path.is_empty() {
        return Vec::new();
    }
    let mut end = path.len();
    while end > 0 && path[end - 1] == b'/' {
        end -= 1;
    }
    if end == 0 {
        return b"/".to_vec();
    }
    while end > 0 && path[end - 1] != b'/' {
        end -= 1;
    }
    if end == 0 {
        return b".".to_vec();
    }
    while end > 0 && path[end - 1] == b'/' {
        end -= 1;
    }
    if end == 0 {
        return b"/".to_vec();
    }
    path[..end].to_vec()
}

/// `explode($separator, $string, $limit)`.
pub fn explode(separator: &[u8], s: &[u8], limit: i64) -> Result<Vec<Vec<u8>>, Error> {
    if separator.is_empty() {
        return Err(Error::new(
            Error::VALUE_ERROR,
            "explode(): Argument #1 ($separator) cannot be empty",
        ));
    }
    if s.is_empty() {
        return Ok(if limit >= 0 {
            vec![Vec::new()]
        } else {
            Vec::new()
        });
    }
    let mut parts = Vec::new();
    let mut start = 0;
    while let Some(p) = find(s, separator, start) {
        parts.push(s[start..p].to_vec());
        start = p + separator.len();
    }
    parts.push(s[start..].to_vec());
    if limit >= 0 {
        let limit = limit.max(1) as usize;
        if parts.len() > limit {
            let mut offset = 0;
            for part in &parts[..limit - 1] {
                offset += part.len() + separator.len();
            }
            parts.truncate(limit - 1);
            parts.push(s[offset..].to_vec());
        }
        return Ok(parts);
    }
    let keep = parts.len() as i64 + limit;
    if keep <= 0 {
        return Ok(Vec::new());
    }
    parts.truncate(keep as usize);
    Ok(parts)
}

/// `str_repeat()`.
pub fn repeat(s: &[u8], times: usize) -> Vec<u8> {
    s.repeat(times)
}

/// `php_tag_find()`: whether the normalized tag `<name>` occurs in the allowed set.
fn tag_find(tag: &[u8], set: &[u8]) -> bool {
    if tag.is_empty() {
        return false;
    }
    let mut norm = Vec::with_capacity(tag.len() + 1);
    let mut state = 0;
    let at = |i: usize| tag.get(i).copied().unwrap_or(0).to_ascii_lowercase();
    let mut t = 0;
    loop {
        let c = at(t);
        match c {
            b'<' => norm.push(c),
            b'>' => break,
            0 => break,
            _ => {
                if !c.is_ascii_whitespace() && c != 0x0b {
                    if state == 0 {
                        state = 1;
                    }
                    let previous = if t == 0 { 0 } else { at(t - 1) };
                    if c != b'/' || (previous != b'<' && at(t + 1) != b'>') {
                        norm.push(c);
                    }
                } else if state == 1 {
                    break;
                }
            }
        }
        t += 1;
    }
    norm.push(b'>');
    find(set, &norm, 0).is_some()
}

fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

/// `strip_tags($string, $allowed_tags)` (`php_strip_tags_ex()`), allowed tags as a string.
pub fn strip_tags(s: &[u8], allowed: Option<&[u8]>) -> Vec<u8> {
    let allow = allowed.map(|a| a.to_ascii_lowercase());
    let at = |i: usize| s.get(i).copied().unwrap_or(0);
    let mut out = Vec::with_capacity(s.len());
    let mut tbuf: Vec<u8> = Vec::new();
    let mut depth = 0usize;
    let mut in_q = 0u8;
    let mut lc = 0u8;
    let mut br = 0i64;
    let mut is_xml = false;
    let mut state = 0;
    let mut p = 0;
    let push_tag = |tbuf: &mut Vec<u8>, c: u8| {
        if allow.is_some() {
            tbuf.push(c);
        }
    };
    while p < s.len() {
        let c = s[p];
        match state {
            0 => match c {
                0 => {}
                b'<' => {
                    if in_q != 0 {
                    } else if is_space(at(p + 1)) {
                        out.push(c);
                    } else {
                        lc = b'<';
                        state = 1;
                        push_tag(&mut tbuf, b'<');
                    }
                }
                b'>' => {
                    if depth > 0 {
                        depth -= 1;
                    } else if in_q == 0 {
                        out.push(c);
                    }
                }
                _ => out.push(c),
            },
            1 => match c {
                0 => {}
                b'<' => {
                    if in_q != 0 {
                    } else if is_space(at(p + 1)) {
                        push_tag(&mut tbuf, c);
                    } else {
                        depth += 1;
                    }
                }
                b'>' => {
                    if depth > 0 {
                        depth -= 1;
                    } else if in_q != 0 {
                    } else {
                        lc = b'>';
                        if is_xml && p >= 1 && s[p - 1] == b'-' {
                        } else {
                            in_q = 0;
                            state = 0;
                            is_xml = false;
                            if let Some(allow) = &allow {
                                tbuf.push(b'>');
                                if tag_find(&tbuf, allow) {
                                    out.extend_from_slice(&tbuf);
                                }
                                tbuf.clear();
                            }
                        }
                    }
                }
                b'"' | b'\'' => {
                    if p != 0 && (in_q == 0 || c == in_q) {
                        in_q = if in_q != 0 { 0 } else { c };
                    }
                    push_tag(&mut tbuf, c);
                }
                b'!' if p >= 1 && s[p - 1] == b'<' => {
                    state = 3;
                    lc = c;
                }
                b'?' if p >= 1 && s[p - 1] == b'<' => {
                    br = 0;
                    state = 2;
                }
                _ => push_tag(&mut tbuf, c),
            },
            2 => match c {
                b'(' => {
                    if lc != b'"' && lc != b'\'' {
                        lc = b'(';
                        br += 1;
                    }
                }
                b')' => {
                    if lc != b'"' && lc != b'\'' {
                        lc = b')';
                        br -= 1;
                    }
                }
                b'>' => {
                    if depth > 0 {
                        depth -= 1;
                    } else if in_q != 0 {
                    } else if br == 0 && p >= 1 && lc != b'"' && s[p - 1] == b'?' {
                        in_q = 0;
                        state = 0;
                        tbuf.clear();
                    }
                }
                b'"' | b'\'' => {
                    if p >= 1 && s[p - 1] != b'\\' {
                        if lc == c {
                            lc = 0;
                        } else if lc != b'\\' {
                            lc = c;
                        }
                        if p != 0 && (in_q == 0 || c == in_q) {
                            in_q = if in_q != 0 { 0 } else { c };
                        }
                    }
                }
                b'l' | b'L'
                    if p > 4
                        && matches!(s[p - 1], b'm' | b'M')
                        && matches!(s[p - 2], b'x' | b'X')
                        && s[p - 3] == b'?'
                        && s[p - 4] == b'<' =>
                {
                    state = 1;
                    is_xml = true;
                }
                _ => {}
            },
            3 => match c {
                b'>' => {
                    if depth > 0 {
                        depth -= 1;
                    } else if in_q == 0 {
                        in_q = 0;
                        state = 0;
                        tbuf.clear();
                    }
                }
                b'"' | b'\'' => {
                    if p != 0 && s[p - 1] != b'\\' && (in_q == 0 || c == in_q) {
                        in_q = if in_q != 0 { 0 } else { c };
                    }
                }
                b'-' => {
                    if p >= 2 && s[p - 1] == b'-' && s[p - 2] == b'!' {
                        state = 4;
                    }
                }
                b'E' | b'e' if p > 6 && s[p - 6..p].eq_ignore_ascii_case(b"doctyp") => {
                    state = 1;
                }
                _ => {}
            },
            _ => {
                if c == b'>' && in_q == 0 && p >= 2 && s[p - 1] == b'-' && s[p - 2] == b'-' {
                    in_q = 0;
                    state = 0;
                    tbuf.clear();
                }
            }
        }
        p += 1;
    }
    out
}

/// Decodes UTF-8 like mbstring: each maximal invalid subpart becomes `?`.
fn decode_mb(s: &[u8]) -> String {
    let mut out = String::with_capacity(s.len());
    for chunk in s.utf8_chunks() {
        out.push_str(chunk.valid());
        if !chunk.invalid().is_empty() {
            out.push('?');
        }
    }
    out
}

/// `mb_strtolower($s, 'UTF-8')`.
pub fn mb_strtolower(s: &[u8]) -> Vec<u8> {
    decode_mb(s).to_lowercase().into_bytes()
}

/// `mb_strtoupper($s, 'UTF-8')`.
pub fn mb_strtoupper(s: &[u8]) -> Vec<u8> {
    decode_mb(s).to_uppercase().into_bytes()
}

fn is_cased(c: char) -> bool {
    c.is_lowercase() || c.is_uppercase() || is_titlecase_letter(c)
}

fn is_titlecase_letter(c: char) -> bool {
    matches!(c, 'ǅ' | 'ǈ' | 'ǋ' | 'ǲ' | 'ᾼ' | 'ῌ' | 'ῼ')
        || ('\u{1f88}'..='\u{1f8f}').contains(&c)
        || ('\u{1f98}'..='\u{1f9f}').contains(&c)
        || ('\u{1fa8}'..='\u{1faf}').contains(&c)
}

/// Unicode `Case_Ignorable` for the scripts templates contain.
fn is_case_ignorable(c: char) -> bool {
    matches!(
        c,
        '\'' | '.' | ':' | '^' | '`' | '\u{a8}' | '\u{ad}' | '\u{af}' | '\u{b4}' | '\u{b7}' | '\u{b8}'
            | '\u{2018}' | '\u{2019}' | '\u{2024}' | '\u{2027}' | '\u{fe13}' | '\u{fe52}'
            | '\u{fe55}' | '\u{ff07}' | '\u{ff0e}' | '\u{ff1a}' | '\u{ff3e}' | '\u{ff40}'
            | '\u{ffe3}' | '\u{37a}' | '\u{384}' | '\u{385}' | '\u{387}' | '\u{559}'
            | '\u{55f}' | '\u{5f4}' | '\u{640}' | '\u{7fa}' | '\u{e46}' | '\u{ec6}'
            | '\u{10fc}' | '\u{17d7}' | '\u{1843}' | '\u{1aa7}' | '\u{2c7c}' | '\u{2c7d}'
            | '\u{2e2f}' | '\u{3005}' | '\u{303b}' | '\u{a015}' | '\u{a4f8}'..='\u{a4fd}'
            | '\u{a60c}' | '\u{a67f}' | '\u{a69c}' | '\u{a69d}' | '\u{a717}'..='\u{a721}'
            | '\u{a770}' | '\u{a788}'..='\u{a78a}' | '\u{ff70}' | '\u{ff9e}' | '\u{ff9f}'
    ) || ('\u{2b0}'..='\u{36f}').contains(&c)
        || ('\u{483}'..='\u{489}').contains(&c)
        || ('\u{591}'..='\u{5bd}').contains(&c)
        || ('\u{610}'..='\u{61a}').contains(&c)
        || ('\u{64b}'..='\u{65f}').contains(&c)
        || ('\u{1ab0}'..='\u{1aff}').contains(&c)
        || ('\u{1d2c}'..='\u{1d6a}').contains(&c)
        || ('\u{1dc0}'..='\u{1dff}').contains(&c)
        || ('\u{1fbd}'..='\u{1fc1}').contains(&c)
        || ('\u{1fcd}'..='\u{1fcf}').contains(&c)
        || ('\u{1fdd}'..='\u{1fdf}').contains(&c)
        || ('\u{1fed}'..='\u{1fef}').contains(&c)
        || ('\u{1ffd}'..='\u{1ffe}').contains(&c)
        || ('\u{200b}'..='\u{200f}').contains(&c)
        || ('\u{202a}'..='\u{202e}').contains(&c)
        || ('\u{2060}'..='\u{2064}').contains(&c)
        || ('\u{2066}'..='\u{206f}').contains(&c)
        || ('\u{2071}'..='\u{207f}').contains(&c) && matches!(c, '\u{2071}' | '\u{207f}')
        || ('\u{2090}'..='\u{209c}').contains(&c)
        || ('\u{20d0}'..='\u{20f0}').contains(&c)
        || ('\u{fe00}'..='\u{fe0f}').contains(&c)
        || ('\u{fe20}'..='\u{fe2f}').contains(&c)
        || c == '\u{feff}'
        || ('\u{fff9}'..='\u{fffb}').contains(&c)
        || ('\u{e0001}'..='\u{e007f}').contains(&c)
        || ('\u{e0100}'..='\u{e01ef}').contains(&c)
}

fn to_titlecase(c: char, out: &mut String) {
    match c {
        'ǆ' | 'ǅ' | 'Ǆ' => out.push('ǅ'),
        'ǉ' | 'ǈ' | 'Ǉ' => out.push('ǈ'),
        'ǌ' | 'ǋ' | 'Ǌ' => out.push('ǋ'),
        'ǳ' | 'ǲ' | 'Ǳ' => out.push('ǲ'),
        'ß' => out.push_str("Ss"),
        'ﬀ' => out.push_str("Ff"),
        'ﬁ' => out.push_str("Fi"),
        'ﬂ' => out.push_str("Fl"),
        'ﬃ' => out.push_str("Ffi"),
        'ﬄ' => out.push_str("Ffl"),
        'ﬅ' | 'ﬆ' => out.push_str("St"),
        'ŉ' => out.push_str("ʼN"),
        _ => out.extend(c.to_uppercase()),
    }
}

/// `mb_convert_case($s, MB_CASE_TITLE, 'UTF-8')`: a cased letter becomes title case unless a
/// cased letter precedes it, skipping case-ignorable characters.
pub fn mb_title_case(s: &[u8]) -> Vec<u8> {
    let text = decode_mb(s);
    let mut out = String::with_capacity(text.len());
    let mut title_mode = true;
    let chars: Vec<char> = text.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        if title_mode {
            to_titlecase(c, &mut out);
        } else if c == 'Σ' {
            let final_sigma = !chars[i + 1..]
                .iter()
                .find(|&&n| !is_case_ignorable(n))
                .is_some_and(|&n| is_cased(n));
            out.push(if final_sigma { 'ς' } else { 'σ' });
        } else {
            out.extend(c.to_lowercase());
        }
        if !is_case_ignorable(c) {
            title_mode = !is_cased(c);
        }
    }
    out.into_bytes()
}

/// `mb_strlen($s, 'UTF-8')`: the bytes that are not UTF-8 continuation bytes.
pub fn mb_strlen(s: &[u8]) -> usize {
    s.iter().filter(|&&c| !(0x80..0xc0).contains(&c)).count()
}

fn utf8_char_length(lead: u8) -> usize {
    match lead {
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf7 => 4,
        _ => 1,
    }
}

/// `mb_substr($s, $start, $length, 'UTF-8')` for a non-negative start.
pub fn mb_substr(s: &[u8], start: usize, length: Option<usize>) -> Vec<u8> {
    let mut boundaries = Vec::new();
    let mut i = 0;
    while i < s.len() {
        boundaries.push(i);
        i = (i + utf8_char_length(s[i])).min(s.len());
    }
    boundaries.push(s.len());
    let chars = boundaries.len() - 1;
    let from = start.min(chars);
    let to = length.map_or(chars, |l| from.saturating_add(l).min(chars));
    s[boundaries[from]..boundaries[to]].to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn esc(s: &str, flags: u32, double: bool) -> String {
        String::from_utf8(htmlspecialchars(
            s.as_bytes(),
            flags,
            b"UTF-8",
            double,
            &mut Warnings(&mut Vec::new()),
        ))
        .unwrap()
    }

    #[test]
    fn escapes_like_php() {
        assert_eq!(
            esc("<a href=\"x\">'&amp;", ENT_QUOTES, true),
            "&lt;a href=&quot;x&quot;&gt;&#039;&amp;amp;"
        );
        assert_eq!(
            esc("&amp; &foo; &#65; &#x110000; &#xFFFE;", ENT_QUOTES, false),
            "&amp; &amp;foo; &#65; &amp;#x110000; &#xFFFE;"
        );
        assert_eq!(
            htmlspecialchars(
                b"a\xffb",
                ENT_QUOTES,
                b"",
                true,
                &mut Warnings(&mut Vec::new())
            ),
            b""
        );
        assert_eq!(esc("x", ENT_DEFAULT, true), "x");
    }

    #[test]
    fn strips_tags_like_php() {
        assert_eq!(
            strip_tags(b"<b>bold</b> <i>it</i>", Some(b"<b>")),
            b"<b>bold</b> it"
        );
        assert_eq!(strip_tags(b"a < b <!-- c --> d", None), b"a < b  d");
        assert_eq!(nl2br(b"a\r\nb\nc"), b"a<br />\r\nb<br />\nc");
        assert_eq!(
            mb_title_case("1st o'neil ß".as_bytes()),
            "1St O'neil Ss".as_bytes()
        );
    }

    #[test]
    fn dirname_follows_php() {
        assert_eq!(
            dirname(b"PKG:a:Resources/Public/Css/main.css"),
            b"PKG:a:Resources/Public/Css"
        );
        assert_eq!(dirname(b"FAL:1:/inline.css"), b"FAL:1:");
        assert_eq!(dirname(b"/a//"), b"/");
        assert_eq!(dirname(b"file"), b".");
        assert_eq!(dirname(b"a/b//c/"), b"a/b");
        assert_eq!(dirname(b""), b"");
    }
}
