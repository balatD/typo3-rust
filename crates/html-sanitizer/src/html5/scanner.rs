//! `Masterminds\HTML5\Parser\Scanner` with `UTF8Utils::convertToUTF8()`.

/// The input as UTF-8 bytes and the read position. `None` stands for PHP's `false` at EOF.
pub struct Scanner {
    data: Vec<u8>,
    position: usize,
}

const CHARS_HEX: &[u8] = b"abcdefABCDEF01234567890";
const CHARS_ALNUM: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ01234567890";
const CHARS_ALPHA: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";

impl Scanner {
    pub fn new(input: &[u8]) -> Self {
        let mut data = typo3_php::mbstring::mb_convert_encoding_utf8(input, 0xfffd);
        if data.starts_with(b"\xef\xbb\xbf") {
            data.drain(..3);
        }
        Self {
            data: replace_linefeeds(&data),
            position: 0,
        }
    }

    /// `sequenceMatches($sequence, $caseSensitive)`.
    pub fn sequence_matches(&self, sequence: &[u8], case_sensitive: bool) -> bool {
        let start = self.position.min(self.data.len());
        let end = (start + sequence.len()).min(self.data.len());
        let portion = &self.data[start..end];
        if case_sensitive {
            portion == sequence
        } else {
            portion.eq_ignore_ascii_case(sequence)
        }
    }

    pub fn position(&self) -> usize {
        self.position
    }

    pub fn peek(&self) -> Option<u8> {
        self.data.get(self.position + 1).copied()
    }

    /// `next()`.
    pub fn next_char(&mut self) -> Option<u8> {
        self.position += 1;
        self.data.get(self.position).copied()
    }

    pub fn current(&self) -> Option<u8> {
        self.data.get(self.position).copied()
    }

    pub fn consume(&mut self, count: usize) {
        self.position += count;
    }

    pub fn unconsume(&mut self, count: usize) {
        if self.position >= count {
            self.position -= count;
        }
    }

    pub fn get_hex(&mut self) -> Option<Vec<u8>> {
        self.chars_while(CHARS_HEX)
    }

    pub fn get_ascii_alpha(&mut self) -> Option<Vec<u8>> {
        self.chars_while(CHARS_ALPHA)
    }

    pub fn get_ascii_alpha_num(&mut self) -> Option<Vec<u8>> {
        self.chars_while(CHARS_ALNUM)
    }

    pub fn get_numeric(&mut self) -> Option<Vec<u8>> {
        self.chars_while(b"0123456789")
    }

    /// `whitespace()`: the number of skipped characters, `None` at EOF.
    pub fn whitespace(&mut self) -> Option<usize> {
        if self.position >= self.data.len() {
            return None;
        }
        let length = self.data[self.position..]
            .iter()
            .take_while(|c| matches!(c, b'\n' | b'\t' | b'\x0c' | b' '))
            .count();
        self.position += length;
        Some(length)
    }

    /// `charsUntil($mask)`: `None` at EOF.
    pub fn chars_until(&mut self, mask: &[u8]) -> Option<Vec<u8>> {
        if self.position >= self.data.len() {
            return None;
        }
        let length = self.data[self.position..]
            .iter()
            .take_while(|c| !mask.contains(c))
            .count();
        let string = self.data[self.position..self.position + length].to_vec();
        self.position += length;
        Some(string)
    }

    /// `charsWhile($mask)`: `None` at EOF.
    pub fn chars_while(&mut self, mask: &[u8]) -> Option<Vec<u8>> {
        if self.position >= self.data.len() {
            return None;
        }
        let length = self.data[self.position..]
            .iter()
            .take_while(|c| mask.contains(c))
            .count();
        let string = self.data[self.position..self.position + length].to_vec();
        self.position += length;
        Some(string)
    }
}

/// `replaceLinefeeds()`: `strtr()` of NUL to U+FFFD and CR LF or CR to LF.
fn replace_linefeeds(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0;
    while i < data.len() {
        match data[i] {
            0 => out.extend_from_slice("\u{fffd}".as_bytes()),
            b'\r' => {
                out.push(b'\n');
                if data.get(i + 1) == Some(&b'\n') {
                    i += 1;
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    out
}
