//! `Parser\Lexer` with the scanner of `Doctrine\Common\Lexer\AbstractLexer`.

use typo3_php::pcre::preg_match_all;
use typo3_php::php::is_numeric;

use crate::Error;

/// The catchable patterns of the lexer, then the white space it skips.
const PATTERN: &str = concat!(
    r"/((?:-?[0-9]+(?:[\.][0-9]+)*)(?:e[+-]?[0-9]+)?)",
    r"|(`(?:[^`]|``)*`)",
    r"|('(?:[^']|'')*')",
    r"|(\))",
    r"|([a-z0-9$_][\w$]*)",
    r"|\s+/iu"
);

const KEYWORDS: &[&str] = &[
    "BIT",
    "TINYINT",
    "SMALLINT",
    "MEDIUMINT",
    "INT",
    "INTEGER",
    "BIGINT",
    "REAL",
    "DOUBLE",
    "FLOAT",
    "DECIMAL",
    "NUMERIC",
    "DATE",
    "TIME",
    "TIMESTAMP",
    "DATETIME",
    "YEAR",
    "CHAR",
    "VARCHAR",
    "BINARY",
    "VARBINARY",
    "TINYBLOB",
    "BLOB",
    "MEDIUMBLOB",
    "LONGBLOB",
    "TINYTEXT",
    "TEXT",
    "MEDIUMTEXT",
    "LONGTEXT",
    "ENUM",
    "SET",
    "JSON",
    "UUID",
    "CREATE",
    "TEMPORARY",
    "TABLE",
    "IF",
    "NOT",
    "EXISTS",
    "CONSTRAINT",
    "INDEX",
    "KEY",
    "FULLTEXT",
    "SPATIAL",
    "PRIMARY",
    "UNIQUE",
    "CHECK",
    "DEFAULT",
    "AUTO_INCREMENT",
    "COMMENT",
    "COLUMN_FORMAT",
    "STORAGE",
    "REFERENCES",
    "NULL",
    "FIXED",
    "DYNAMIC",
    "MEMORY",
    "DISK",
    "UNSIGNED",
    "ZEROFILL",
    "CURRENT_TIMESTAMP",
    "CHARACTER",
    "COLLATE",
    "ASC",
    "DESC",
    "MATCH",
    "FULL",
    "PARTIAL",
    "SIMPLE",
    "ON",
    "UPDATE",
    "DELETE",
    "RESTRICT",
    "CASCADE",
    "NO",
    "ACTION",
    "USING",
    "BTREE",
    "HASH",
    "KEY_BLOCK_SIZE",
    "WITH",
    "PARSER",
    "FOREIGN",
    "ENGINE",
    "AVG_ROW_LENGTH",
    "CHECKSUM",
    "COMPRESSION",
    "CONNECTION",
    "DATA",
    "DIRECTORY",
    "DELAY_KEY_WRITE",
    "ENCRYPTION",
    "INSERT_METHOD",
    "MAX_ROWS",
    "MIN_ROWS",
    "PACK_KEYS",
    "PASSWORD",
    "ROW_FORMAT",
    "STATS_AUTO_RECALC",
    "STATS_PERSISTENT",
    "STATS_SAMPLE_PAGES",
    "TABLESPACE",
    "UNION",
    "PRECISION",
];

#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    /// The name of the lexer constant without `T_`. Numbers have the kinds of the data types
    /// `INTEGER` and `FLOAT`.
    pub kind: &'static str,
    pub value: String,
    /// The offset in bytes.
    pub position: usize,
}

pub fn tokens(statement: &str) -> Result<Vec<Token>, Error> {
    let matches = preg_match_all(PATTERN.as_bytes(), statement.as_bytes())
        .map_err(|error| Error::new(0, format!("{error:?}")))?;
    let mut tokens = Vec::new();
    let mut end = 0;
    for found in matches {
        let (start, next) = found.span(0).unwrap_or((end, end));
        if start > end {
            tokens.push(token(&statement[end..start], end));
        }
        if !statement[start..].starts_with(char::is_whitespace) {
            tokens.push(token(&statement[start..next], start));
        }
        end = next;
    }
    if end < statement.len() {
        tokens.push(token(&statement[end..], end));
    }
    Ok(tokens)
}

/// `getType()`.
fn token(text: &str, position: usize) -> Token {
    let inner = |quote: &str| {
        let inner = text.get(1..text.len() - 1).unwrap_or_default();
        inner.replace(&format!("{quote}{quote}"), quote)
    };
    let (kind, value) = if is_numeric(text.as_bytes()).is_some() {
        let float = text.contains(['.', 'e', 'E']);
        (if float { "FLOAT" } else { "INTEGER" }, text.to_string())
    } else if text.starts_with('\'') {
        ("STRING", inner("'"))
    } else if text.starts_with('`') {
        ("IDENTIFIER", inner("`"))
    } else if text.starts_with(|c: char| c.is_ascii_alphabetic()) {
        let upper = text.to_ascii_uppercase();
        let keyword = KEYWORDS.iter().find(|keyword| **keyword == upper);
        (keyword.copied().unwrap_or("STRING"), text.to_string())
    } else {
        let kind = match text {
            "." => "DOT",
            ";" => "SEMICOLON",
            "," => "COMMA",
            "(" => "OPEN_PARENTHESIS",
            ")" => "CLOSE_PARENTHESIS",
            "=" => "EQUALS",
            ">" => "GREATER_THAN",
            "<" => "LOWER_THAN",
            "+" => "PLUS",
            "-" => "MINUS",
            "*" => "MULTIPLY",
            "/" => "DIVIDE",
            "!" => "NEGATE",
            "{" => "OPEN_CURLY_BRACE",
            "}" => "CLOSE_CURLY_BRACE",
            _ => "NONE",
        };
        (kind, text.to_string())
    };
    Token {
        kind,
        value,
        position,
    }
}
