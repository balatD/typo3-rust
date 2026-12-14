//! The `preg_*()` functions of `ext/pcre` on top of PCRE2, as PHP uses it: delimiters and
//! modifiers in the pattern string, Perl-like iteration over empty matches, `$1`/`\1`
//! replacement references.

use std::ptr;

use pcre2_sys as ffi;

/// A compiled pattern. `None` from [`Regex::new`] corresponds to PHP's compile warning,
/// after which `preg_replace()` returns null and `preg_match()` false.
pub struct Regex {
    code: *mut ffi::pcre2_code_8,
    match_context: *mut ffi::pcre2_match_context_8,
    utf: bool,
}

// SAFETY: a compiled PCRE2 pattern and its match context are only read after creation,
// which PCRE2 allows from several threads; every match allocates its own match data.
unsafe impl Sync for Regex {}
unsafe impl Send for Regex {}

/// A pattern compiled once, for the fixed patterns of the ported code.
pub fn cached(cell: &'static std::sync::OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("valid pattern"))
}

impl Drop for Regex {
    fn drop(&mut self) {
        // SAFETY: both pointers were created by PCRE2 in `new()` and are freed only here.
        unsafe {
            ffi::pcre2_match_context_free_8(self.match_context);
            ffi::pcre2_code_free_8(self.code);
        }
    }
}

/// A failed match run (backtrack limit and the like): PHP returns null/false.
#[derive(Debug)]
pub struct MatchError;

/// Capture groups of one match as byte ranges; unset groups are `None`.
pub type Captures = Vec<Option<(usize, usize)>>;

impl Regex {
    /// Parses "/pattern/flags" like `pcre_get_compiled_regex_cache()`.
    pub fn new(regex: &str) -> Option<Regex> {
        let b = regex.as_bytes();
        let mut p = 0;
        while p < b.len() && b[p].is_ascii_whitespace() || b.get(p) == Some(&0x0B) {
            p += 1;
        }
        let delimiter = *b.get(p)?;
        if delimiter.is_ascii_alphanumeric() || delimiter == b'\\' || delimiter == 0 {
            return None;
        }
        p += 1;
        let start = p;
        let end_delimiter = match delimiter {
            b'(' => b')',
            b'[' => b']',
            b'{' => b'}',
            b'<' => b'>',
            d => d,
        };
        if end_delimiter == delimiter {
            while p < b.len() {
                if b[p] == b'\\' && p + 1 < b.len() {
                    p += 1;
                } else if b[p] == delimiter {
                    break;
                }
                p += 1;
            }
        } else {
            let mut nesting = 1;
            while p < b.len() {
                if b[p] == b'\\' && p + 1 < b.len() {
                    p += 1;
                } else if b[p] == end_delimiter {
                    nesting -= 1;
                    if nesting == 0 {
                        break;
                    }
                } else if b[p] == delimiter {
                    nesting += 1;
                }
                p += 1;
            }
        }
        if p >= b.len() {
            return None;
        }
        let pattern = &b[start..p];
        let mut options = 0;
        for &modifier in &b[p + 1..] {
            match modifier {
                b'i' => options |= ffi::PCRE2_CASELESS,
                b'm' => options |= ffi::PCRE2_MULTILINE,
                b's' => options |= ffi::PCRE2_DOTALL,
                b'x' => options |= ffi::PCRE2_EXTENDED,
                b'A' => options |= ffi::PCRE2_ANCHORED,
                b'D' => options |= ffi::PCRE2_DOLLAR_ENDONLY,
                b'U' => options |= ffi::PCRE2_UNGREEDY,
                b'u' => options |= ffi::PCRE2_UTF | ffi::PCRE2_UCP,
                b'J' => options |= ffi::PCRE2_DUPNAMES,
                b'n' => options |= ffi::PCRE2_NO_AUTO_CAPTURE,
                b'S' | b'X' | b'\n' | b'\r' | b' ' => {}
                _ => return None,
            }
        }
        // SAFETY: plain PCRE2 API calls; every returned pointer is checked before use.
        unsafe {
            let compile_context = ffi::pcre2_compile_context_create_8(ptr::null_mut());
            ffi::pcre2_set_compile_extra_options_8(
                compile_context,
                ffi::PCRE2_EXTRA_ALLOW_LOOKAROUND_BSK,
            );
            let mut error_code = 0;
            let mut error_offset = 0;
            let code = ffi::pcre2_compile_8(
                pattern.as_ptr(),
                pattern.len(),
                options,
                &mut error_code,
                &mut error_offset,
                compile_context,
            );
            ffi::pcre2_compile_context_free_8(compile_context);
            if code.is_null() {
                return None;
            }
            let match_context = ffi::pcre2_match_context_create_8(ptr::null_mut());
            ffi::pcre2_set_match_limit_8(match_context, 1_000_000);
            ffi::pcre2_set_depth_limit_8(match_context, 100_000);
            Some(Regex {
                code,
                match_context,
                utf: options & ffi::PCRE2_UTF != 0,
            })
        }
    }

    fn match_at(
        &self,
        subject: &[u8],
        start: usize,
        options: u32,
    ) -> Result<Option<Captures>, MatchError> {
        if self.utf && std::str::from_utf8(subject).is_err() {
            return Err(MatchError);
        }
        // SAFETY: the match data is created for this code and freed before returning; the
        // ovector holds 2 * count entries as documented.
        unsafe {
            let data = ffi::pcre2_match_data_create_from_pattern_8(self.code, ptr::null_mut());
            let rc = ffi::pcre2_match_8(
                self.code,
                subject.as_ptr(),
                subject.len(),
                start,
                options | ffi::PCRE2_NO_UTF_CHECK,
                data,
                self.match_context,
            );
            let result = if rc == ffi::PCRE2_ERROR_NOMATCH {
                Ok(None)
            } else if rc < 0 {
                Err(MatchError)
            } else {
                let count = if rc == 0 {
                    ffi::pcre2_get_ovector_count_8(data) as usize
                } else {
                    rc as usize
                };
                let ovector = ffi::pcre2_get_ovector_pointer_8(data);
                let mut captures = Vec::with_capacity(count);
                for i in 0..count {
                    let (s, e) = (*ovector.add(2 * i), *ovector.add(2 * i + 1));
                    captures.push((s != usize::MAX).then_some((s, e)));
                }
                Ok(Some(captures))
            };
            ffi::pcre2_match_data_free_8(data);
            result
        }
    }

    fn unit_length(&self, subject: &[u8], at: usize) -> usize {
        if !self.utf {
            return 1;
        }
        match subject[at] {
            b if b < 0x80 => 1,
            b if b >= 0xF0 => 4,
            b if b >= 0xE0 => 3,
            b if b >= 0xC0 => 2,
            _ => 1,
        }
    }

    /// All matches as PHP's global matching finds them (empty matches handled like Perl).
    pub fn find_all(
        &self,
        subject: &[u8],
        limit: Option<usize>,
    ) -> Result<Vec<Captures>, MatchError> {
        let mut matches = Vec::new();
        let mut start = 0;
        let mut options = 0;
        loop {
            if limit.is_some_and(|l| matches.len() >= l) {
                break;
            }
            match self.match_at(subject, start, options)? {
                Some(captures) => {
                    let (s, e) = captures[0].expect("group 0 is always set");
                    matches.push(captures);
                    start = e;
                    options = if s == e {
                        ffi::PCRE2_NOTEMPTY_ATSTART | ffi::PCRE2_ANCHORED
                    } else {
                        0
                    };
                }
                None if options != 0 => {
                    if start >= subject.len() {
                        break;
                    }
                    start += self.unit_length(subject, start);
                    options = 0;
                }
                None => break,
            }
        }
        Ok(matches)
    }

    /// `preg_match()`: the first match.
    pub fn captures(&self, subject: &[u8]) -> Result<Option<Captures>, MatchError> {
        self.match_at(subject, 0, 0)
    }

    /// `preg_match_all()`: the number of matches.
    /// `preg_match() === 1`; a failing match counts as no match.
    pub fn is_match(&self, subject: &str) -> bool {
        matches!(self.captures(subject.as_bytes()), Ok(Some(_)))
    }

    pub fn count(&self, subject: &[u8]) -> Result<usize, MatchError> {
        Ok(self.find_all(subject, None)?.len())
    }

    /// `preg_replace()` with PHP's replacement syntax; `limit` of `None` is -1.
    pub fn replace(
        &self,
        subject: &[u8],
        replacement: &[u8],
        limit: Option<usize>,
    ) -> Result<Vec<u8>, MatchError> {
        self.replace_with(subject, limit, |captures| {
            expand(replacement, subject, captures)
        })
    }

    /// `preg_replace_callback()`.
    pub fn replace_with(
        &self,
        b: &[u8],
        limit: Option<usize>,
        mut replacement: impl FnMut(&Captures) -> Vec<u8>,
    ) -> Result<Vec<u8>, MatchError> {
        let mut out = Vec::with_capacity(b.len());
        let mut last = 0;
        for captures in self.find_all(b, limit)? {
            let (s, e) = captures[0].expect("group 0 is always set");
            out.extend_from_slice(&b[last..s]);
            out.extend(replacement(&captures));
            last = e;
        }
        out.extend_from_slice(&b[last..]);
        Ok(out)
    }

    /// `preg_split($regex, $subject, -1, $delimCapture ? PREG_SPLIT_DELIM_CAPTURE : 0)`.
    pub fn split<'a>(
        &self,
        b: &'a [u8],
        limit: Option<usize>,
        delim_capture: bool,
    ) -> Result<Vec<&'a [u8]>, MatchError> {
        let mut pieces = Vec::new();
        let mut last = 0;
        let matches = self.find_all(b, limit.map(|l| l.saturating_sub(1)))?;
        for captures in &matches {
            let (s, e) = captures[0].expect("group 0 is always set");
            pieces.push(&b[last..s]);
            if delim_capture {
                for group in &captures[1..] {
                    pieces.push(group.map_or(&b[0..0], |(gs, ge)| &b[gs..ge]));
                }
            }
            last = e;
        }
        pieces.push(&b[last..]);
        Ok(pieces)
    }
}

/// The text of a capture group, empty if unset.
pub fn group<'a>(subject: &'a [u8], captures: &Captures, index: usize) -> &'a [u8] {
    match captures.get(index).copied().flatten() {
        Some((s, e)) => &subject[s..e],
        None => &[],
    }
}

/// Expands `\n`, `$n` and `${n}` (n < 100) in a `preg_replace()` replacement.
fn expand(replacement: &[u8], subject: &[u8], captures: &Captures) -> Vec<u8> {
    let mut out = Vec::with_capacity(replacement.len());
    let mut i = 0;
    let mut last_was_backslash = false;
    while i < replacement.len() {
        let c = replacement[i];
        if c == b'\\' || c == b'$' {
            if last_was_backslash {
                *out.last_mut().expect("the backslash was pushed") = c;
                i += 1;
                last_was_backslash = false;
                continue;
            }
            if let Some((index, length)) = backref(&replacement[i..]) {
                out.extend_from_slice(group(subject, captures, index));
                i += length;
                last_was_backslash = false;
                continue;
            }
        }
        out.push(c);
        last_was_backslash = c == b'\\';
        i += 1;
    }
    out
}

/// `preg_get_backref()`: "\1", "$12", "${3}" → (group, consumed length).
fn backref(s: &[u8]) -> Option<(usize, usize)> {
    let mut i = 1;
    let braced = s[0] == b'$' && s.get(1) == Some(&b'{');
    if braced {
        i += 1;
    }
    let first = *s.get(i)?;
    if !first.is_ascii_digit() {
        return None;
    }
    let mut index = usize::from(first - b'0');
    i += 1;
    if let Some(&second) = s.get(i)
        && second.is_ascii_digit()
    {
        index = index * 10 + usize::from(second - b'0');
        i += 1;
    }
    if braced {
        if s.get(i) != Some(&b'}') {
            return None;
        }
        i += 1;
    }
    Some((index, i))
}

/// `preg_quote()`.
pub fn quote(s: &str, delimiter: Option<char>) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c == '\0' {
            out.push_str("\\000");
            continue;
        }
        if matches!(
            c,
            '.' | '\\'
                | '+'
                | '*'
                | '?'
                | '['
                | '^'
                | ']'
                | '$'
                | '('
                | ')'
                | '{'
                | '}'
                | '='
                | '!'
                | '<'
                | '>'
                | '|'
                | ':'
                | '-'
                | '#'
                | '/'
        ) && (c != '/' || delimiter == Some('/'))
            || Some(c) == delimiter
        {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn replace(regex: &str, replacement: &str, subject: &str) -> String {
        String::from_utf8(
            Regex::new(regex)
                .unwrap()
                .replace(subject.as_bytes(), replacement.as_bytes(), None)
                .unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn replaces_like_php() {
        assert_eq!(replace("/a*/", "-", "baac"), "-b--c-");
        assert_eq!(replace("/a*/u", "-", "bäac"), "-b-ä--c-");
        assert_eq!(
            replace("/(a)(b)?/", "[$1|\\2|${1}x|$3|\\\\1|\\$1]", "ab a"),
            "[a|b|ax||\\1|$1] [a||ax||\\1|$1]"
        );
        assert!(Regex::new("/a/e").is_none());
    }

    #[test]
    fn splits_with_delimiters() {
        let regex = Regex::new("/(x)|(y)/").unwrap();
        let pieces: Vec<&[u8]> = regex.split(b"axbyc", None, true).unwrap();
        assert_eq!(pieces, vec![&b"a"[..], b"x", b"b", b"", b"y", b"c"]);
    }
}
