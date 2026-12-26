//! `Doctrine\DBAL\SQL\Parser`: finds the placeholders of a statement, skipping string literals,
//! quoted names and comments.

#[derive(Debug, PartialEq)]
pub(crate) enum Token<'a> {
    /// `:name`, with the colon.
    Named(&'a str),
    /// `?`
    Positional,
    Other(&'a str),
}

/// `mysql_escaping`: a backslash escapes the next character in string literals.
pub(crate) fn tokens(sql: &str, mysql_escaping: bool) -> Vec<Token<'_>> {
    let bytes = sql.as_bytes();
    let mut tokens = Vec::new();
    let mut offset = 0;
    while offset < bytes.len() {
        let rest = &bytes[offset..];
        let name = rest[1..]
            .iter()
            .take_while(|byte| byte.is_ascii_alphanumeric() || **byte == b'_')
            .count();
        let (length, named) = match rest[0] {
            b':' if name > 0 => (name + 1, true),
            b'?' if rest.get(1) != Some(&b'?') && (offset == 0 || bytes[offset - 1] != b'?') => {
                tokens.push(Token::Positional);
                offset += 1;
                continue;
            }
            b'\'' | b'"' => (literal(rest, mysql_escaping).unwrap_or(1), false),
            b'`' => (closed(rest, b'`').unwrap_or(1), false),
            b'[' if !after_array(&bytes[..offset]) => (closed(rest, b']').unwrap_or(1), false),
            b':' => (rest.iter().take_while(|byte| **byte == b':').count(), false),
            b'-' if rest.get(1) == Some(&b'-') => {
                let end = rest.iter().position(|byte| matches!(byte, b'\r' | b'\n'));
                (end.unwrap_or(rest.len()), false)
            }
            b'/' if rest.get(1) == Some(&b'*') => {
                let end = sql[offset + 2..].find("*/").map(|end| end + 4);
                (end.unwrap_or(1), false)
            }
            b'?' | b'[' | b'-' | b'/' => (1, false),
            _ => {
                let end = rest.iter().position(|byte| b":?'\"`[-/".contains(byte));
                (end.unwrap_or(rest.len()), false)
            }
        };
        let text = &sql[offset..offset + length];
        tokens.push(if named {
            Token::Named(text)
        } else {
            Token::Other(text)
        });
        offset += length;
    }
    tokens
}

/// The length of a string literal or a name in double quotes, with its quotes.
fn literal(rest: &[u8], mysql_escaping: bool) -> Option<usize> {
    let quote = rest[0];
    let mut index = 1;
    while index < rest.len() {
        match rest[index] {
            b'\\' if mysql_escaping => index += 1,
            byte if byte == quote => return Some(index + 1),
            _ => {}
        }
        index += 1;
    }
    None
}

fn closed(rest: &[u8], end: u8) -> Option<usize> {
    rest[1..]
        .iter()
        .position(|byte| *byte == end)
        .map(|index| index + 2)
}

/// `(?<!\b(?i:ARRAY))`
fn after_array(before: &[u8]) -> bool {
    let Some(start) = before.len().checked_sub(5) else {
        return false;
    };
    let boundary =
        start == 0 || !(before[start - 1].is_ascii_alphanumeric() || before[start - 1] == b'_');
    before[start..].eq_ignore_ascii_case(b"array") && boundary
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placeholders(sql: &str, mysql: bool) -> Vec<String> {
        let tokens = tokens(sql, mysql);
        let text: String = tokens
            .iter()
            .map(|token| match token {
                Token::Named(name) => name,
                Token::Positional => "?",
                Token::Other(text) => text,
            })
            .collect();
        assert_eq!(text, sql);
        tokens
            .into_iter()
            .filter_map(|token| match token {
                Token::Named(name) => Some(name.to_string()),
                Token::Positional => Some("?".to_string()),
                Token::Other(_) => None,
            })
            .collect()
    }

    #[test]
    fn finds_placeholders_only_outside_of_literals() {
        assert_eq!(
            placeholders("SELECT :a, ? FROM t WHERE x = :b_1", false),
            [":a", "?", ":b_1"]
        );
        assert_eq!(
            placeholders(
                "SELECT ':a' , \":b\", `:c`, [:d], x::int, a ?? b, ARRAY[:e]",
                false
            ),
            [":e"]
        );
        assert_eq!(
            placeholders("SELECT 1 -- :a ?\n, :b /* :c ? */ - :d / :e", false),
            [":b", ":d", ":e"]
        );
        assert_eq!(placeholders("SELECT 'it''s :a', :b", false), [":b"]);
        // The backslash ends nothing in ANSI SQL, and escapes the quote on MySQL.
        assert_eq!(placeholders(r"SELECT '\', :a, '\'", false), [":a"]);
        assert_eq!(placeholders(r"SELECT '\' :a', :b", true), [":b"]);
        assert_eq!(placeholders("SELECT ' :a", false), [":a"]);
        assert_eq!(placeholders("ä :ü ? ö", false), ["?"]);
    }
}
