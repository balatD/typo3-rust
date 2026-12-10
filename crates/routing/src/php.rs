//! PHP functions and TYPO3 utilities (`ArrayUtility`, `MathUtility`) the routing code relies
//! on, for the PHP values of `typo3-site`.

use std::cmp::Ordering;

use typo3_php::php::{Number, is_numeric};
use typo3_site::value::{Array, Key, Value, float_to_string};

/// `rawurlencode()`.
pub fn rawurlencode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for &byte in bytes {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn hex_value(byte: u8) -> Option<u8> {
    (byte as char).to_digit(16).map(|digit| digit as u8)
}

fn url_decode(bytes: &[u8], plus_as_space: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'+' && plus_as_space {
            out.push(b' ');
        } else if byte == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) =
                (hex_value(bytes[index + 1]), hex_value(bytes[index + 2]))
        {
            out.push(high * 16 + low);
            index += 2;
        } else {
            out.push(byte);
        }
        index += 1;
    }
    out
}

/// `rawurldecode()`.
pub fn rawurldecode(bytes: &[u8]) -> Vec<u8> {
    url_decode(bytes, false)
}

/// `urldecode()`.
pub fn urldecode(bytes: &[u8]) -> Vec<u8> {
    url_decode(bytes, true)
}

/// A PHP byte string as `String`, invalid UTF-8 replaced.
pub fn lossy(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes)
        .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned())
}

/// `(string)` of a scalar, as `http_build_query()` and string casts produce it.
pub fn scalar_string(value: &Value) -> String {
    match value {
        Value::Bool(false) => "0".to_string(),
        value => value.to_php_string(),
    }
}

/// `http_build_query($array, '', '&', PHP_QUERY_RFC3986)`.
pub fn http_build_query(array: &Array) -> String {
    let mut parts = Vec::new();
    build_query(&mut parts, array, None);
    parts.join("&")
}

fn build_query(parts: &mut Vec<String>, array: &Array, prefix: Option<&str>) {
    for (key, value) in array.iter() {
        let encoded = match key {
            Key::Int(int) => int.to_string(),
            Key::String(string) => rawurlencode(string.as_bytes()),
        };
        let name = match prefix {
            Some(prefix) => format!("{prefix}%5B{encoded}%5D"),
            None => encoded,
        };
        match value {
            Value::Array(nested) | Value::Object(nested) => build_query(parts, nested, Some(&name)),
            Value::Null => {}
            value => parts.push(format!(
                "{name}={}",
                rawurlencode(scalar_string(value).as_bytes())
            )),
        }
    }
}

/// `parse_str()`: `php_default_treat_data()` with `php_register_variable_ex()`.
pub fn parse_str(query: &str) -> Array {
    let mut result = Array::new();
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        let mut name = urldecode(name.as_bytes());
        if let Some(nul) = name.iter().position(|byte| *byte == 0) {
            name.truncate(nul);
        }
        register_variable(
            &mut result,
            &name,
            Value::String(lossy(urldecode(value.as_bytes()))),
        );
    }
    result
}

fn symtable_key(bytes: &[u8]) -> Key {
    Key::from(lossy(bytes.to_vec()))
}

fn container<'a>(root: &'a mut Array, path: &[Key]) -> &'a mut Array {
    let mut current = root;
    for key in path {
        current = current
            .get_mut(key.clone())
            .and_then(Value::as_array_mut)
            .expect("container created before");
    }
    current
}

/// `php_register_variable_ex()`; the C string handling is kept: brackets are parsed in
/// place, terminated parts end at the first NUL byte.
fn register_variable(track: &mut Array, name: &[u8], value: Value) {
    let start = name.iter().take_while(|byte| **byte == b' ').count();
    let mut buffer = name[start..].to_vec();
    let at = |buffer: &[u8], index: usize| buffer.get(index).copied().unwrap_or(0);
    let c_length = |buffer: &[u8], from: usize| {
        buffer[from.min(buffer.len())..]
            .iter()
            .take_while(|b| **b != 0)
            .count()
    };
    let mut is_array = false;
    let mut ip = 0;
    let mut p = 0;
    while p < buffer.len() && buffer[p] != 0 {
        match buffer[p] {
            b' ' | b'.' => buffer[p] = b'_',
            b'[' => {
                is_array = true;
                ip = p;
                buffer[p] = 0;
                break;
            }
            _ => {}
        }
        p += 1;
    }
    let variable_length = p;
    if variable_length == 0 {
        return;
    }
    let mut index: Option<(usize, usize)> = Some((0, variable_length));
    let mut path: Vec<Key> = Vec::new();
    if is_array {
        let mut nest_level = 0;
        loop {
            nest_level += 1;
            if nest_level > 64 {
                track.remove(symtable_key(&buffer[..variable_length]));
                return;
            }
            ip += 1;
            let mut index_start = Some(ip);
            if at(&buffer, ip) == b' ' {
                ip += 1;
            }
            let mut new_index_length = 0;
            if at(&buffer, ip) == b']' {
                index_start = None;
            } else {
                let end = ip + c_length(&buffer, ip);
                match buffer[ip.min(buffer.len())..end]
                    .iter()
                    .position(|b| *b == b']')
                {
                    None => {
                        let begin = index_start.expect("set above");
                        buffer[begin - 1] = b'_';
                        let end = begin + c_length(&buffer, begin);
                        for byte in &mut buffer[begin..end] {
                            if matches!(*byte, b' ' | b'.' | b'[') {
                                *byte = b'_';
                            }
                        }
                        index = index.map(|(from, _)| (from, c_length(&buffer, from)));
                        break;
                    }
                    Some(offset) => {
                        ip += offset;
                        buffer[ip] = 0;
                        new_index_length = c_length(&buffer, index_start.expect("set above"));
                    }
                }
            }
            let table = container(track, &path);
            let key = match index {
                None => {
                    table.push(Value::Array(Array::new()));
                    table.keys().last().cloned().expect("pushed")
                }
                Some((from, length)) => {
                    let key = symtable_key(&buffer[from..from + length]);
                    if !matches!(table.get(key.clone()), Some(Value::Array(_))) {
                        table.insert(key.clone(), Value::Array(Array::new()));
                    }
                    key
                }
            };
            path.push(key);
            index = index_start.map(|from| (from, new_index_length));
            ip += 1;
            if at(&buffer, ip) == b'[' {
                buffer[ip] = 0;
            } else {
                break;
            }
        }
    }
    let table = container(track, &path);
    match index {
        None => table.push(value),
        Some((from, length)) => table.insert(symtable_key(&buffer[from..from + length]), value),
    }
}

/// `serialize()`.
pub fn serialize(value: &Value) -> String {
    let mut out = String::new();
    serialize_into(&mut out, value);
    out
}

fn serialize_into(out: &mut String, value: &Value) {
    match value {
        Value::Null => out.push_str("N;"),
        Value::Bool(bool) => out.push_str(if *bool { "b:1;" } else { "b:0;" }),
        Value::Int(int) => out.push_str(&format!("i:{int};")),
        Value::Float(float) => {
            let repr = if float.is_nan() {
                "NAN".to_string()
            } else if float.is_infinite() {
                if *float > 0.0 { "INF" } else { "-INF" }.to_string()
            } else {
                float_to_string(*float)
            };
            out.push_str(&format!("d:{repr};"));
        }
        Value::String(string) => out.push_str(&format!("s:{}:\"{string}\";", string.len())),
        Value::Array(array) | Value::Object(array) => {
            out.push_str(&format!("a:{}:{{", array.len()));
            for (key, value) in array.iter() {
                match key {
                    Key::Int(int) => out.push_str(&format!("i:{int};")),
                    Key::String(string) => {
                        out.push_str(&format!("s:{}:\"{string}\";", string.len()))
                    }
                }
                serialize_into(out, value);
            }
            out.push('}');
        }
    }
}

/// `strnatcasecmp()` (`strnatcmp_ex()` case-insensitive).
pub fn strnatcasecmp(a: &[u8], b: &[u8]) -> Ordering {
    if a.is_empty() || b.is_empty() {
        return a.len().cmp(&b.len());
    }
    let at = |s: &[u8], i: usize| s.get(i).copied().unwrap_or(0);
    let (mut ai, mut bi) = (0, 0);
    let mut leading = true;
    loop {
        let mut ca = at(a, ai);
        let mut cb = at(b, bi);
        while leading && ca == b'0' && ai + 1 < a.len() && a[ai + 1].is_ascii_digit() {
            ai += 1;
            ca = at(a, ai);
        }
        while leading && cb == b'0' && bi + 1 < b.len() && b[bi + 1].is_ascii_digit() {
            bi += 1;
            cb = at(b, bi);
        }
        leading = false;
        while is_c_space(ca) {
            ai += 1;
            ca = at(a, ai);
        }
        while is_c_space(cb) {
            bi += 1;
            cb = at(b, bi);
        }
        if ca.is_ascii_digit() && cb.is_ascii_digit() {
            let fractional = ca == b'0' || cb == b'0';
            let result = if fractional {
                compare_left(a, &mut ai, b, &mut bi)
            } else {
                compare_right(a, &mut ai, b, &mut bi)
            };
            if result != Ordering::Equal {
                return result;
            } else if ai >= a.len() && bi >= b.len() {
                return Ordering::Equal;
            } else if ai >= a.len() {
                return Ordering::Less;
            } else if bi >= b.len() {
                return Ordering::Greater;
            }
            ca = at(a, ai);
            cb = at(b, bi);
        }
        let ca = ca.to_ascii_uppercase();
        let cb = cb.to_ascii_uppercase();
        match ca.cmp(&cb) {
            Ordering::Equal => {}
            other => return other,
        }
        ai += 1;
        bi += 1;
        if ai >= a.len() && bi >= b.len() {
            return Ordering::Equal;
        } else if ai >= a.len() {
            return Ordering::Less;
        } else if bi >= b.len() {
            return Ordering::Greater;
        }
    }
}

fn is_c_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

fn digit_at(s: &[u8], i: usize) -> bool {
    s.get(i).is_some_and(u8::is_ascii_digit)
}

fn compare_right(a: &[u8], ai: &mut usize, b: &[u8], bi: &mut usize) -> Ordering {
    let mut bias = Ordering::Equal;
    loop {
        let (da, db) = (digit_at(a, *ai), digit_at(b, *bi));
        if !da && !db {
            return bias;
        } else if !da {
            return Ordering::Less;
        } else if !db {
            return Ordering::Greater;
        } else if bias == Ordering::Equal {
            bias = a[*ai].cmp(&b[*bi]);
        }
        *ai += 1;
        *bi += 1;
    }
}

fn compare_left(a: &[u8], ai: &mut usize, b: &[u8], bi: &mut usize) -> Ordering {
    loop {
        let (da, db) = (digit_at(a, *ai), digit_at(b, *bi));
        if !da && !db {
            return Ordering::Equal;
        } else if !da {
            return Ordering::Less;
        } else if !db {
            return Ordering::Greater;
        }
        match a[*ai].cmp(&b[*bi]) {
            Ordering::Equal => {}
            other => return other,
        }
        *ai += 1;
        *bi += 1;
    }
}

/// `ArrayUtility::naturalKeySortRecursive()`.
pub fn natural_key_sort_recursive(array: &Array) -> Array {
    let mut entries: Vec<(Key, Value)> = array.clone().into_iter().collect();
    entries.sort_by(|(a, _), (b, _)| {
        strnatcasecmp(a.to_php_string().as_bytes(), b.to_php_string().as_bytes())
    });
    entries
        .into_iter()
        .map(|(key, value)| match value {
            Value::Array(nested) => (key, Value::Array(natural_key_sort_recursive(&nested))),
            value => (key, value),
        })
        .collect()
}

/// `ArrayUtility::arrayDiffKeyRecursive()`.
pub fn array_diff_key_recursive(array1: &Array, array2: &Array) -> Array {
    let mut difference = Array::new();
    for (key, value) in array1.iter() {
        match array2.get(key.clone()) {
            None => difference.insert(key.clone(), value.clone()),
            Some(other) => {
                if let (Value::Array(value), Value::Array(other)) = (value, other) {
                    let nested = array_diff_key_recursive(value, other);
                    if !nested.is_empty() {
                        difference.insert(key.clone(), Value::Array(nested));
                    }
                }
            }
        }
    }
    difference
}

/// `array_diff_key()`.
pub fn array_diff_key(array1: &Array, array2: &Array) -> Array {
    array1
        .iter()
        .filter(|(key, _)| !array2.contains_key((*key).clone()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// `array_intersect_key()` with the keys of a list of names.
pub fn intersect_names(array: &Array, names: &[String]) -> Array {
    array
        .iter()
        .filter(|(key, _)| names.iter().any(|name| Key::from(name.as_str()) == **key))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// `array_replace()`.
pub fn array_replace(array1: &Array, array2: &Array) -> Array {
    let mut result = array1.clone();
    for (key, value) in array2.iter() {
        result.insert(key.clone(), value.clone());
    }
    result
}

/// `array_replace_recursive()`.
pub fn array_replace_recursive(array1: &Array, array2: &Array) -> Array {
    let mut result = array1.clone();
    for (key, value) in array2.iter() {
        let replaced = match (result.get(key.clone()), value) {
            (Some(Value::Array(current)), Value::Array(value)) => {
                Value::Array(array_replace_recursive(current, value))
            }
            _ => value.clone(),
        };
        result.insert(key.clone(), replaced);
    }
    result
}

/// `array_merge()`: integer keys are renumbered.
pub fn array_merge(array1: &Array, array2: &Array) -> Array {
    typo3_site::value::array_merge(array1, array2)
}

/// `MathUtility::canBeInterpretedAsInteger()`.
pub fn can_be_interpreted_as_integer(value: &Value) -> bool {
    match value {
        Value::Int(_) => true,
        Value::Bool(bool) => *bool,
        Value::String(string) => string_to_int(string).to_string() == *string,
        Value::Float(float) => {
            !float.is_nan()
                && Value::Int(Value::Float(*float).to_int()).to_php_string()
                    == float_to_string(*float)
        }
        _ => false,
    }
}

/// `(int)$string`.
pub fn string_to_int(string: &str) -> i64 {
    typo3_site::value::string_to_int(string)
}

/// `is_numeric()` of a string.
pub fn numeric(string: &str) -> Option<Number> {
    is_numeric(string.as_bytes())
}

fn number_value(number: Number) -> f64 {
    match number {
        Number::Int(int) => int as f64,
        Number::Float(float) => float,
    }
}

fn compare_numbers(a: Number, b: Number) -> Ordering {
    match (a, b) {
        (Number::Int(a), Number::Int(b)) => a.cmp(&b),
        (a, b) => number_value(a)
            .partial_cmp(&number_value(b))
            .unwrap_or(Ordering::Equal),
    }
}

/// `zendi_smart_strcmp()`: numeric strings compare as numbers.
pub fn smart_strcmp(a: &str, b: &str) -> Ordering {
    match (numeric(a), numeric(b)) {
        (Some(a), Some(b)) => compare_numbers(a, b),
        _ => a.as_bytes().cmp(b.as_bytes()),
    }
}

/// `$a <=> $b` of array keys (`ksort()` with `SORT_REGULAR`).
pub fn compare_keys(a: &Key, b: &Key) -> Ordering {
    match (a, b) {
        (Key::Int(a), Key::Int(b)) => a.cmp(b),
        (Key::String(a), Key::String(b)) => smart_strcmp(a, b),
        (Key::Int(a), Key::String(b)) => compare_int_string(*a, b),
        (Key::String(a), Key::Int(b)) => compare_int_string(*b, a).reverse(),
    }
}

fn compare_int_string(int: i64, string: &str) -> Ordering {
    match numeric(string) {
        Some(number) => compare_numbers(Number::Int(int), number),
        None => int.to_string().as_bytes().cmp(string.as_bytes()),
    }
}

/// `ksort()`.
pub fn ksort(array: &Array) -> Array {
    let mut entries: Vec<(Key, Value)> = array.clone().into_iter().collect();
    entries.sort_by(|(a, _), (b, _)| compare_keys(a, b));
    entries.into_iter().collect()
}

/// `$a == $b`.
pub fn loose_equals(a: &Value, b: &Value) -> bool {
    use Value::*;
    match (a, b) {
        (Null, Null) => true,
        (Bool(a), b) | (b, Bool(a)) => *a == b.truthy(),
        (Null, String(s)) | (String(s), Null) => s.is_empty(),
        (Null, b) | (b, Null) => !b.truthy(),
        (Int(a), Int(b)) => a == b,
        (Int(_) | Float(_), Int(_) | Float(_)) => a.to_float() == b.to_float(),
        (String(a), String(b)) => match (numeric(a), numeric(b)) {
            (Some(x), Some(y)) => compare_numbers(x, y) == Ordering::Equal,
            _ => a == b,
        },
        (Int(_) | Float(_), String(s)) | (String(s), Int(_) | Float(_)) => {
            let number = if matches!(a, String(_)) { b } else { a };
            match numeric(s) {
                Some(parsed) => number.to_float() == number_value(parsed),
                None => number.to_php_string() == *s,
            }
        }
        (Array(a) | Object(a), Array(b) | Object(b)) => {
            a.len() == b.len()
                && a.iter().all(|(key, value)| {
                    b.get(key.clone())
                        .is_some_and(|other| loose_equals(value, other))
                })
        }
        _ => false,
    }
}

/// `strtr($string, $pairs)`: longest keys first, replaced text is not searched again.
pub fn strtr(string: &str, pairs: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(string.len());
    let mut rest = string;
    'outer: while !rest.is_empty() {
        let mut best: Option<(&str, &str)> = None;
        for (from, to) in pairs {
            if !from.is_empty()
                && rest.starts_with(from)
                && best.is_none_or(|(current, _)| from.len() > current.len())
            {
                best = Some((from, to));
            }
        }
        if let Some((from, to)) = best {
            out.push_str(to);
            rest = &rest[from.len()..];
            continue 'outer;
        }
        let next = rest.chars().next().expect("not empty");
        out.push(next);
        rest = &rest[next.len_utf8()..];
    }
    out
}

/// PHP `trim()` with the default characters.
pub fn trim(string: &str) -> &str {
    string.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
}

/// `trim($string, $characters)` for ASCII characters.
pub fn trim_chars<'a>(string: &'a str, characters: &[char]) -> &'a str {
    string.trim_matches(characters)
}

/// `idn_to_ascii()` as far as hosts are concerned: lowercased labels, non-ASCII labels
/// Punycode encoded; `None` where PHP returns false.
pub fn idn_to_ascii(host: &str) -> Option<String> {
    let labels: Option<Vec<String>> = host
        .split('.')
        .map(|label| {
            let label = label.to_lowercase();
            if label.is_ascii() {
                Some(label)
            } else {
                punycode(&label).map(|encoded| format!("xn--{encoded}"))
            }
        })
        .collect();
    labels.map(|labels| labels.join("."))
}

/// RFC 3492 Punycode encoding.
fn punycode(input: &str) -> Option<String> {
    const BASE: u32 = 36;
    let adapt = |mut delta: u32, points: u32, first: bool| -> u32 {
        delta = if first { delta / 700 } else { delta / 2 };
        delta += delta / points;
        let mut k = 0;
        while delta > ((BASE - 1) * 26) / 2 {
            delta /= BASE - 1;
            k += BASE;
        }
        k + (BASE * delta) / (delta + 38)
    };
    let digit = |d: u32| -> char {
        (if d < 26 {
            b'a' + d as u8
        } else {
            b'0' + (d - 26) as u8
        }) as char
    };
    let code_points: Vec<u32> = input.chars().map(u32::from).collect();
    let mut output: String = input.chars().filter(char::is_ascii).collect();
    let basic = output.len() as u32;
    if basic > 0 {
        output.push('-');
    }
    let (mut n, mut delta, mut bias, mut handled) = (128u32, 0u32, 72u32, basic);
    while (handled as usize) < code_points.len() {
        let m = *code_points.iter().filter(|c| **c >= n).min()?;
        delta = delta.checked_add((m - n).checked_mul(handled + 1)?)?;
        n = m;
        for c in &code_points {
            if *c < n {
                delta = delta.checked_add(1)?;
            }
            if *c == n {
                let mut q = delta;
                let mut k = BASE;
                loop {
                    let t = if k <= bias {
                        1
                    } else if k >= bias + 26 {
                        26
                    } else {
                        k - bias
                    };
                    if q < t {
                        break;
                    }
                    output.push(digit(t + (q - t) % (BASE - t)));
                    q = (q - t) / (BASE - t);
                    k += BASE;
                }
                output.push(digit(q));
                bias = adapt(delta, handled + 1, handled == basic);
                delta = 0;
                handled += 1;
            }
        }
        delta += 1;
        n += 1;
    }
    Some(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_str_follows_php() {
        let parsed = parse_str("a[b][]=1&a[b][]=2&c.d=3&e[f=4&g[h]i]=5& j=6&k[ l]=7");
        assert_eq!(
            http_build_query(&parsed),
            "a%5Bb%5D%5B0%5D=1&a%5Bb%5D%5B1%5D=2&c_d=3&e_f=4&g%5Bh%5D=5&j=6&k%5B%20l%5D=7"
        );
    }

    #[test]
    fn natural_order_follows_php() {
        assert_eq!(strnatcasecmp(b"img12", b"img10"), Ordering::Greater);
        assert_eq!(strnatcasecmp(b"A", b"a"), Ordering::Equal);
        assert_eq!(strnatcasecmp(b"x2", b"x10"), Ordering::Less);
        assert_eq!(strnatcasecmp(b"", b"a"), Ordering::Less);
    }
}
