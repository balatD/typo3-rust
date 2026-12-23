//! `preg_match()`, `preg_match_all()`, `preg_split()`, `preg_replace()` and `preg_quote()` of
//! PHP 8.3 with captures, on top of PCRE2 (without JIT; PHP's limits apply to the interpreter).

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_int;
use std::ptr;
use std::rc::Rc;

use pcre2_sys::*;

use crate::regex::parse;

/// Why a `preg_*()` call returned `false`/`null`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PregError {
    /// The regex is invalid; PHP emits this warning (without the function prefix).
    Warning(Vec<u8>),
    /// Matching failed (`preg_last_error()` is set, no warning), e.g. the backtrack limit.
    Execution(i32),
}

/// A compiled regex, cached like PHP's PCRE cache.
pub struct Regex {
    code: *mut pcre2_code_8,
    utf: bool,
    groups: usize,
    names: Rc<Vec<Option<Vec<u8>>>>,
}

impl Drop for Regex {
    fn drop(&mut self) {
        // SAFETY: the code was created by pcre2_compile and is freed once.
        unsafe { pcre2_code_free_8(self.code) }
    }
}

thread_local! {
    static CACHE: RefCell<HashMap<Vec<u8>, Rc<Regex>>> = RefCell::new(HashMap::new());
}

impl Regex {
    /// Compiles `/pattern/flags` with PHP's delimiter and modifier rules, cached per thread.
    pub fn new(regex: &[u8]) -> Result<Rc<Regex>, PregError> {
        if let Some(cached) = CACHE.with(|cache| cache.borrow().get(regex).cloned()) {
            return Ok(cached);
        }
        let compiled = Rc::new(Self::compile(regex)?);
        CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            if cache.len() >= 4096 {
                cache.clear();
            }
            cache.insert(regex.to_vec(), compiled.clone());
        });
        Ok(compiled)
    }

    fn compile(regex: &[u8]) -> Result<Regex, PregError> {
        let (pattern, options) = parse(regex).map_err(PregError::Warning)?;
        let mut error_code: c_int = 0;
        let mut error_offset: usize = 0;
        // SAFETY: plain FFI calls with valid buffers; the compile context is freed before returning.
        let code = unsafe {
            let context = pcre2_compile_context_create_8(ptr::null_mut());
            pcre2_set_compile_extra_options_8(context, PCRE2_EXTRA_ALLOW_LOOKAROUND_BSK);
            let code = pcre2_compile_8(
                pattern.as_ptr(),
                pattern.len(),
                options,
                &mut error_code,
                &mut error_offset,
                context,
            );
            pcre2_compile_context_free_8(context);
            code
        };
        if code.is_null() {
            let mut buffer = [0u8; 128];
            // SAFETY: the buffer length is passed along.
            let length =
                unsafe { pcre2_get_error_message_8(error_code, buffer.as_mut_ptr(), buffer.len()) };
            let length = usize::try_from(length).unwrap_or(0);
            let mut message = b"Compilation failed: ".to_vec();
            message.extend_from_slice(&buffer[..length]);
            message.extend_from_slice(format!(" at offset {error_offset}").as_bytes());
            return Err(PregError::Warning(message));
        }
        let mut capture_count: u32 = 0;
        let mut name_count: u32 = 0;
        let mut entry_size: u32 = 0;
        let mut table: *const u8 = ptr::null();
        // SAFETY: `code` is valid and each output pointer matches the documented type.
        unsafe {
            pcre2_pattern_info_8(
                code,
                PCRE2_INFO_CAPTURECOUNT,
                (&raw mut capture_count).cast(),
            );
            pcre2_pattern_info_8(code, PCRE2_INFO_NAMECOUNT, (&raw mut name_count).cast());
            pcre2_pattern_info_8(code, PCRE2_INFO_NAMEENTRYSIZE, (&raw mut entry_size).cast());
            pcre2_pattern_info_8(code, PCRE2_INFO_NAMETABLE, (&raw mut table).cast());
        }
        let groups = capture_count as usize + 1;
        let mut names = vec![None; groups];
        for i in 0..name_count as usize {
            // SAFETY: the name table holds `name_count` entries of `entry_size` bytes each:
            // a big-endian group number followed by a NUL-terminated name.
            let entry = unsafe {
                std::slice::from_raw_parts(table.add(i * entry_size as usize), entry_size as usize)
            };
            let group = (usize::from(entry[0]) << 8) | usize::from(entry[1]);
            let name = &entry[2..];
            let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
            names[group] = Some(name[..end].to_vec());
        }
        Ok(Regex {
            code,
            utf: options & PCRE2_UTF != 0,
            groups,
            names: Rc::new(names),
        })
    }

    /// Number of groups including the whole match.
    pub fn group_count(&self) -> usize {
        self.groups
    }

    fn exec(
        &self,
        subject: &[u8],
        offset: usize,
        options: u32,
    ) -> Result<Option<Captures>, PregError> {
        // SAFETY: the match data and context are created, used and freed here; the subject
        // outlives the call and the ovector has `groups` pairs.
        unsafe {
            let match_data = pcre2_match_data_create_from_pattern_8(self.code, ptr::null_mut());
            let context = pcre2_match_context_create_8(ptr::null_mut());
            pcre2_set_match_limit_8(context, 1_000_000);
            pcre2_set_depth_limit_8(context, 100_000);
            let count = pcre2_match_8(
                self.code,
                subject.as_ptr(),
                subject.len(),
                offset,
                options,
                match_data,
                context,
            );
            let result = if count >= 0 {
                let ovector = pcre2_get_ovector_pointer_8(match_data);
                let count = if count == 0 {
                    self.groups
                } else {
                    count as usize
                };
                let mut groups = Vec::with_capacity(self.groups);
                for i in 0..self.groups {
                    let start = *ovector.add(2 * i);
                    let end = *ovector.add(2 * i + 1);
                    groups.push((i < count && start != PCRE2_UNSET).then_some((start, end)));
                }
                Ok(Some(Captures {
                    subject: subject.to_vec().into(),
                    groups,
                    count,
                    names: self.names.clone(),
                }))
            } else if count == PCRE2_ERROR_NOMATCH {
                Ok(None)
            } else {
                Err(PregError::Execution(count))
            };
            pcre2_match_context_free_8(context);
            pcre2_match_data_free_8(match_data);
            result
        }
    }

    fn first_options(&self) -> u32 {
        // PHP lets PCRE2 validate UTF-8 subjects once and skips the check afterwards.
        if self.utf { 0 } else { PCRE2_NO_UTF_CHECK }
    }

    /// Length of the character at `offset`, as PHP advances after an empty match.
    fn unit_length(&self, subject: &[u8], offset: usize) -> usize {
        if !self.utf {
            return 1;
        }
        let mut length = 1;
        while offset + length < subject.len() && subject[offset + length] & 0xc0 == 0x80 {
            length += 1;
        }
        length
    }

    /// Successive matches as `preg_match_all()` finds them, including its empty-match handling.
    fn all(&self, subject: &[u8], mut limit: Option<usize>) -> Result<Vec<Captures>, PregError> {
        let mut matches = Vec::new();
        let mut offset = 0;
        let mut options = self.first_options();
        loop {
            if limit == Some(0) {
                break;
            }
            let Some(found) = self.exec(subject, offset, options)? else {
                break;
            };
            options = PCRE2_NO_UTF_CHECK;
            let mut found = found;
            loop {
                let (start, end) = found.groups[0].unwrap_or((offset, offset));
                matches.push(found);
                if let Some(remaining) = &mut limit {
                    *remaining -= 1;
                }
                offset = end;
                if offset != start {
                    break;
                }
                if limit == Some(0) {
                    return Ok(matches);
                }
                match self.exec(
                    subject,
                    offset,
                    PCRE2_NO_UTF_CHECK | PCRE2_NOTEMPTY_ATSTART | PCRE2_ANCHORED,
                )? {
                    Some(next) => found = next,
                    None if offset < subject.len() => {
                        offset += self.unit_length(subject, offset);
                        break;
                    }
                    None => return Ok(matches),
                }
            }
            if offset > subject.len() {
                break;
            }
        }
        Ok(matches)
    }
}

/// The groups of one match. Groups after the last one that participated are absent, earlier
/// unset groups read as empty strings, like the arrays `preg_match()` fills.
#[derive(Clone, Debug)]
pub struct Captures {
    subject: Rc<[u8]>,
    groups: Vec<Option<(usize, usize)>>,
    count: usize,
    names: Rc<Vec<Option<Vec<u8>>>>,
}

impl Captures {
    /// Group `i` as PHP would put it into the array: `None` when the key would be missing.
    pub fn get(&self, i: usize) -> Option<&[u8]> {
        if i >= self.count {
            return None;
        }
        Some(match self.groups.get(i).copied().flatten() {
            Some((start, end)) => &self.subject[start..end],
            None => b"",
        })
    }

    /// A named group, `None` when the key would be missing.
    pub fn name(&self, name: &str) -> Option<&[u8]> {
        let index = self
            .names
            .iter()
            .position(|n| n.as_deref() == Some(name.as_bytes()))?;
        self.get(index)
    }

    /// A named group or the empty string, like `$matches['Name'] ?? ''`.
    pub fn name_or_empty(&self, name: &str) -> &[u8] {
        self.name(name).unwrap_or_default()
    }

    /// Byte offsets of group `i` when it participated.
    pub fn span(&self, i: usize) -> Option<(usize, usize)> {
        self.groups.get(i).copied().flatten()
    }

    /// The number of keys PHP would create (highest participating group + 1).
    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Group names by index, `None` for unnamed groups.
    pub fn names(&self) -> &[Option<Vec<u8>>] {
        &self.names
    }
}

/// `preg_match($regex, $subject, $matches)`.
pub fn preg_match(regex: &[u8], subject: &[u8]) -> Result<Option<Captures>, PregError> {
    let regex = Regex::new(regex)?;
    regex.exec(subject, 0, regex.first_options())
}

/// `preg_match_all($regex, $subject, $matches, PREG_SET_ORDER)`; the default pattern order is
/// a transposition of the same matches, padded with empty strings.
pub fn preg_match_all(regex: &[u8], subject: &[u8]) -> Result<Vec<Captures>, PregError> {
    Regex::new(regex)?.all(subject, None)
}

/// `PREG_SPLIT_NO_EMPTY`.
pub const SPLIT_NO_EMPTY: u32 = 1;
/// `PREG_SPLIT_DELIM_CAPTURE`.
pub const SPLIT_DELIM_CAPTURE: u32 = 2;

/// `preg_split($regex, $subject, $limit, $flags)` without `PREG_SPLIT_OFFSET_CAPTURE`.
pub fn preg_split(
    regex: &[u8],
    subject: &[u8],
    limit: i64,
    flags: u32,
) -> Result<Vec<Vec<u8>>, PregError> {
    let regex = Regex::new(regex)?;
    let no_empty = flags & SPLIT_NO_EMPTY != 0;
    let delim_capture = flags & SPLIT_DELIM_CAPTURE != 0;
    let mut limit = if limit == 0 { -1 } else { limit };
    let mut pieces = Vec::new();
    let mut last = 0;
    let mut offset = 0;
    let mut options = regex.first_options();
    'outer: while limit == -1 || limit > 1 {
        let Some(mut found) = regex.exec(subject, offset, options)? else {
            break;
        };
        options = PCRE2_NO_UTF_CHECK;
        loop {
            let (start, end) = found.groups[0].unwrap_or((offset, offset));
            if !no_empty || start != last {
                pieces.push(subject[last..start].to_vec());
                if limit != -1 {
                    limit -= 1;
                }
            }
            if delim_capture {
                for group in &found.groups[1..found.count] {
                    let group = group.unwrap_or((0, 0));
                    if !no_empty || group.0 != group.1 {
                        pieces.push(subject[group.0..group.1].to_vec());
                    }
                }
            }
            last = end;
            offset = end;
            if offset != start {
                break;
            }
            if limit != -1 && limit <= 1 {
                break 'outer;
            }
            match regex.exec(
                subject,
                offset,
                PCRE2_NO_UTF_CHECK | PCRE2_NOTEMPTY_ATSTART | PCRE2_ANCHORED,
            )? {
                Some(next) => found = next,
                None if offset < subject.len() => {
                    offset += regex.unit_length(subject, offset);
                    break;
                }
                None => break 'outer,
            }
        }
    }
    if !no_empty || last < subject.len() {
        pieces.push(subject[last..].to_vec());
    }
    Ok(pieces)
}

/// `preg_replace($regex, $replacement, $subject, $limit)` for one pattern; the replacement
/// may reference groups as `$n`, `${n}` or `\n`.
pub fn preg_replace(
    regex: &[u8],
    replacement: &[u8],
    subject: &[u8],
    limit: i64,
) -> Result<Vec<u8>, PregError> {
    let regex = Regex::new(regex)?;
    let limit = usize::try_from(limit).ok();
    let matches = regex.all(subject, limit)?;
    let mut out = Vec::with_capacity(subject.len());
    let mut last = 0;
    for found in &matches {
        let Some((start, end)) = found.groups[0] else {
            continue;
        };
        out.extend_from_slice(&subject[last..start]);
        expand_replacement(replacement, found, &mut out);
        last = end;
    }
    out.extend_from_slice(&subject[last..]);
    Ok(out)
}

fn expand_replacement(replacement: &[u8], found: &Captures, out: &mut Vec<u8>) {
    let mut i = 0;
    while i < replacement.len() {
        let c = replacement[i];
        if (c == b'\\' || c == b'$') && i + 1 < replacement.len() {
            if c == b'\\' && replacement[i + 1] == b'\\' {
                out.push(b'\\');
                i += 2;
                continue;
            }
            let mut j = i + 1;
            let braced = c == b'$' && replacement[j] == b'{';
            if braced {
                j += 1;
            }
            let digits_start = j;
            while j < replacement.len() && j - digits_start < 2 && replacement[j].is_ascii_digit() {
                j += 1;
            }
            let has_digits = j > digits_start;
            if has_digits && (!braced || replacement.get(j) == Some(&b'}')) {
                let group: usize = std::str::from_utf8(&replacement[digits_start..j])
                    .unwrap_or("0")
                    .parse()
                    .unwrap_or(0);
                if let Some(text) = found.get(group) {
                    out.extend_from_slice(text);
                }
                i = if braced { j + 1 } else { j };
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
}

/// `preg_quote($string, $delimiter)`.
pub fn preg_quote(string: &[u8], delimiter: Option<u8>) -> Vec<u8> {
    let mut out = Vec::with_capacity(string.len());
    for &c in string {
        match c {
            b'.' | b'\\' | b'+' | b'*' | b'?' | b'[' | b'^' | b']' | b'$' | b'(' | b')' | b'{'
            | b'}' | b'=' | b'!' | b'>' | b'<' | b'|' | b':' | b'-' | b'#' => {
                out.push(b'\\');
                out.push(c);
            }
            0 => out.extend_from_slice(b"\\000"),
            _ if Some(c) == delimiter => {
                out.push(b'\\');
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_and_match_like_php() {
        let parts =
            preg_split(b"/(,)/", b"a,,b", -1, SPLIT_DELIM_CAPTURE | SPLIT_NO_EMPTY).unwrap();
        assert_eq!(
            parts,
            vec![b"a".to_vec(), b",".to_vec(), b",".to_vec(), b"b".to_vec()]
        );
        let all = preg_match_all(b"/x*/", b"axb").unwrap();
        let found: Vec<_> = all.iter().map(|m| m.get(0).unwrap().to_vec()).collect();
        assert_eq!(
            found,
            vec![b"".to_vec(), b"x".to_vec(), b"".to_vec(), b"".to_vec()]
        );
        let m = preg_match(b"/(?P<a>x)(y)?/", b"x").unwrap().unwrap();
        assert_eq!(m.name("a"), Some(&b"x"[..]));
        assert_eq!(m.get(2), None);
        assert_eq!(
            preg_replace(b"/(a)/", b"<$1>", b"bab", -1).unwrap(),
            b"b<a>b"
        );
    }
}
