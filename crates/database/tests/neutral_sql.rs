//! SQL outside of `typo3-database` and `typo3-schema` has to be SQL every system understands
//! in the same way. This test reads the string literals of the other crates and fails on what
//! belongs to one system or means something else on another one; such SQL goes through the
//! query and expression builders.

use std::path::{Path, PathBuf};

use regex::Regex;

/// Functions and keywords of one system, wherever they stand in a string.
const EVERYWHERE: &[&str] = &[
    // SQLite
    r"\binstr\(",
    r"\bIIF\(",
    r"\bPRAGMA\b",
    r"sqlite_(master|sequence|schema)",
    r"\bVACUUM\b",
    r"\bAUTOINCREMENT\b",
    r"\bINSERT OR\b",
    r"\btypeof\(",
    r"\b[Aa][Ss] TEXT\b",
    r"\blast_insert_rowid\b",
    r"COLLATE NOCASE",
    r"\bBEGIN (IMMEDIATE|EXCLUSIVE|DEFERRED)\b",
    // MariaDB and MySQL
    r"\bFIND_IN_SET\(",
    r"\bIFNULL\(",
    r"\bGROUP_CONCAT\(",
    r"\bREPLACE INTO\b",
    r"ON DUPLICATE KEY",
    r"\bUNIX_TIMESTAMP\(",
    r"\bSIGNED\b",
    r"\bSTRAIGHT_JOIN\b",
    r"information_schema",
    // PostgreSQL
    r"\bILIKE\b",
    r"string_to_array",
    r"\bON CONFLICT\b",
    r"\bpg_[a-z]+",
    r"\bLASTVAL\b",
    r"\bRETURNING\b",
    // by hand what the platform has to do
    r"ESCAPE '",
];

/// Transactions go through `begin_transaction()` and `transactional()`, which know how each
/// system starts one and count the nesting.
const TRANSACTIONS: &str = r"^\s*(BEGIN|START TRANSACTION|COMMIT|ROLLBACK|SAVEPOINT|RELEASE)\b";

/// Names quoted by hand in a piece of a statement. MySQL reads them as texts, and a text is
/// equal to 0 there. Not looked for in markup, where attributes look the same.
const QUOTED_NAMES: &[&str] = &[
    r#""[\w{}]+"\s+(=|<>|!=|<=|>=|<|>|IN|IS|NOT|LIKE|BETWEEN|ASC|DESC)(\s|$)"#,
    r#""\w+"\."\w+"|"\w+"\.\*"#,
];

/// What is no neutral SQL inside of a statement: quoting by hand, operators and functions
/// that differ (`||` is OR on MySQL, `LIKE` and `LENGTH()` compare and count differently,
/// `CAST` has other type names, `LIMIT` without a number or with two), and words only some
/// systems know.
const IN_STATEMENTS: &[&str] = &[
    r"\|\|",
    r"::[a-zA-Z]",
    r"`",
    r#""[A-Za-z_{]"#,
    r"\bLIKE\b",
    r"\bCAST\(",
    r"\bCONCAT\(",
    r"\bSUBSTR(ING)?\(",
    r"\bLENGTH\(",
    r"\bTRIM\(",
    r"\b(UPPER|LOWER)\(",
    r"\bIF\(",
    r"\b(LPAD|RPAD|LEFT|RIGHT|REPEAT|SPACE)\(",
    r"\browid\b",
    r"\bLIMIT -1\b",
    r"\bLIMIT \d+\s*,",
    r"\bstrftime\(",
    r"\bGLOB\b",
    r"\bprintf\(",
    r"\bTRUNCATE\b",
    r"\bNOW\(\)",
    r"\bRAND(OM)?\(\)",
    r"\bREGEXP\b",
    r"\bDATABASE\(\)",
    r"\bNULLS (FIRST|LAST)\b",
    r"\b(TRUE|FALSE)\b",
    r"\bjson_[a-z_]+\(",
    r"\bdatetime\(",
    r"\bunixepoch\(",
];

/// A string is a statement when it has one of these.
const STATEMENT: &str = r"\b(SELECT|INSERT INTO|UPDATE|DELETE FROM|WHERE|ORDER BY|GROUP BY|LEFT JOIN|INNER JOIN|CREATE TABLE|ALTER TABLE|DROP TABLE|CREATE INDEX)\b";

/// The string literals of Rust source with their lines, without comments.
fn literals(source: &str) -> Vec<(usize, String)> {
    let bytes = source.as_bytes();
    let mut found = Vec::new();
    let (mut index, mut line) = (0, 1);
    let lines = |text: &[u8]| text.iter().filter(|byte| **byte == b'\n').count();
    while index < bytes.len() {
        let rest = &bytes[index..];
        let find =
            |text: &[u8], part: &[u8]| text.windows(part.len()).position(|window| window == part);
        if rest.starts_with(b"//") {
            index += find(rest, b"\n").unwrap_or(rest.len());
        } else if rest.starts_with(b"/*") {
            let end = find(rest, b"*/").map_or(rest.len(), |end| end + 2);
            line += lines(&rest[..end]);
            index += end;
        } else if let Some(hashes) = raw_string_start(bytes, index) {
            let start = index + find(rest, b"\"").unwrap() + 1;
            let terminator = format!("\"{}", "#".repeat(hashes));
            let end =
                find(&bytes[start..], terminator.as_bytes()).map_or(bytes.len(), |end| start + end);
            found.push((
                line,
                String::from_utf8_lossy(&bytes[start..end]).into_owned(),
            ));
            line += lines(&bytes[index..end]);
            index = end + terminator.len();
        } else if bytes[index] == b'"' {
            let start_line = line;
            let mut text = Vec::new();
            index += 1;
            while index < bytes.len() && bytes[index] != b'"' {
                if bytes[index] == b'\\' && index + 1 < bytes.len() {
                    index += 1;
                    match bytes[index] {
                        b'\n' => {
                            line += 1;
                            while bytes.get(index + 1).is_some_and(u8::is_ascii_whitespace) {
                                index += 1;
                                line += usize::from(bytes[index] == b'\n');
                            }
                        }
                        b'n' => text.push(b'\n'),
                        b't' => text.push(b'\t'),
                        other => text.push(other),
                    }
                } else {
                    line += usize::from(bytes[index] == b'\n');
                    text.push(bytes[index]);
                }
                index += 1;
            }
            found.push((start_line, String::from_utf8_lossy(&text).into_owned()));
            index += 1;
        } else if bytes[index] == b'\'' {
            // a character like '"' or '\'', or a lifetime
            let length = match bytes.get(index + 1..index + 4) {
                Some([b'\\', _, b'\'']) => 4,
                Some([_, b'\'', _]) => 3,
                _ => 1,
            };
            index += length;
        } else {
            line += usize::from(bytes[index] == b'\n');
            index += 1;
        }
    }
    found
}

/// The number of `#` of a raw string that starts here.
fn raw_string_start(bytes: &[u8], index: usize) -> Option<usize> {
    let word = |byte: &u8| byte.is_ascii_alphanumeric() || *byte == b'_';
    if index > 0 && word(&bytes[index - 1]) {
        return None;
    }
    let rest = bytes[index..].strip_prefix(b"b").unwrap_or(&bytes[index..]);
    let rest = rest.strip_prefix(b"r")?;
    let hashes = rest.iter().take_while(|byte| **byte == b'#').count();
    (rest.get(hashes) == Some(&b'"')).then_some(hashes)
}

fn sources(directory: &Path, files: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(directory).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            sources(&path, files);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            files.push(path);
        }
    }
}

struct Rules {
    everywhere: Vec<Regex>,
    quoted_names: Vec<Regex>,
    in_statements: Vec<Regex>,
    statement: Regex,
    transactions: Regex,
}

impl Rules {
    fn new() -> Self {
        let compile = |patterns: &[&str]| patterns.iter().map(|p| Regex::new(p).unwrap()).collect();
        Self {
            everywhere: compile(EVERYWHERE),
            quoted_names: compile(QUOTED_NAMES),
            in_statements: compile(IN_STATEMENTS),
            statement: Regex::new(STATEMENT).unwrap(),
            transactions: Regex::new(TRANSACTIONS).unwrap(),
        }
    }
}

fn violations(rules: &Rules, source: &str) -> Vec<(usize, String, String)> {
    let Rules {
        everywhere,
        quoted_names,
        in_statements,
        statement,
        transactions,
    } = rules;
    let mut found = Vec::new();
    for (line, literal) in literals(source) {
        let markup = literal.contains("</") || literal.contains("/>");
        let patterns = everywhere.iter().chain(std::iter::once(transactions));
        let patterns = patterns.chain(quoted_names.iter().filter(|_| !markup));
        let patterns = patterns.chain(
            in_statements
                .iter()
                .filter(|_| statement.is_match(&literal)),
        );
        for pattern in patterns {
            if pattern.is_match(&literal) {
                found.push((line, pattern.to_string(), literal.clone()));
            }
        }
    }
    found
}

#[test]
fn finds_sql_of_one_system() {
    let source = r##"
        // "SELECT a || b FROM t" in a comment
        let a = "SELECT uid FROM pages WHERE pid = :pid ORDER BY sorting";
        let b = format!("SELECT {} FROM \"pages\" WHERE title LIKE 'a%'", 1);
        let c = "instr(a, b)";
        let d = r#"SELECT `uid` FROM pages LIMIT 1"#;
        let e = "a || b";
        let f = '"'; let g = "DELETE FROM t WHERE \
            x::text = 'a'";
        let h = "\"deleted\" = 0"; let i = "<a class=\"deleted\" > 0</a>";
        let j = "SELECT a FROM t ORDER BY a LIMIT 5"; let k = "SELECT a FROM t LIMIT 5, 2";
        let l = "BEGIN IMMEDIATE; UPDATE t SET a = 1; COMMIT"; let m = "ROLLBACK"; let n = "Begin with a title";
    "##;
    let found: Vec<(usize, String)> = violations(&Rules::new(), source)
        .into_iter()
        .map(|(line, pattern, _)| (line, pattern))
        .collect();
    let expected = [
        (4, r#""[A-Za-z_{]"#),
        (4, r"\bLIKE\b"),
        (5, r"\binstr\("),
        (6, "`"),
        (8, "::[a-zA-Z]"),
        (10, QUOTED_NAMES[0]),
        (11, r"\bLIMIT \d+\s*,"),
        (12, r"\bBEGIN (IMMEDIATE|EXCLUSIVE|DEFERRED)\b"),
        (12, TRANSACTIONS),
        (12, TRANSACTIONS),
    ];
    let expected: Vec<(usize, String)> = expected
        .iter()
        .map(|(line, pattern)| (*line, pattern.to_string()))
        .collect();
    assert_eq!(found, expected);
}

#[test]
fn other_crates_have_neutral_sql() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = Vec::new();
    for entry in std::fs::read_dir(crates).unwrap().flatten() {
        let name = entry.file_name();
        if name != "database" && name != "schema" && entry.path().join("src").is_dir() {
            sources(&entry.path().join("src"), &mut files);
        }
    }
    files.sort();
    assert!(
        files.len() > 500,
        "the sources of the other crates are missing"
    );
    let rules = Rules::new();
    let mut found = Vec::new();
    for file in files {
        let source = std::fs::read_to_string(&file).unwrap();
        for (line, pattern, literal) in violations(&rules, &source) {
            let file = file.strip_prefix(crates).unwrap().display();
            let literal: String = literal.chars().take(100).collect();
            found.push(format!("{file}:{line} [{pattern}] {literal:?}"));
        }
    }
    assert!(
        found.is_empty(),
        "{} places with SQL of one system:\n{}",
        found.len(),
        found.join("\n")
    );
}
