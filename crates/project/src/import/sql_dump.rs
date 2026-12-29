//! Reads the output of `mysqldump`, `mariadb-dump` and `ddev export-db`. No statement of the file
//! ever reaches a database: tables and rows are read from the few forms these programs write, and
//! anything else is an error.

use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;

use flate2::read::MultiGzDecoder;
use typo3_database::Value;
use typo3_schema::{Type, table_from_statement};

use super::database::Sink;
use crate::files::failed;

/// The largest statement besides `INSERT`, whose rows are read one after another.
const LARGEST_STATEMENT: usize = 4 << 20;
/// The largest row.
const LARGEST_ROW: usize = 256 << 20;

/// What the dump has besides tables.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Rest {
    pub views: Vec<String>,
    /// Triggers, procedures, functions and events, which are left out.
    pub programs: usize,
    /// Whether the program that wrote it came to its end.
    pub is_complete: bool,
}

/// Hands over all tables of a dump.
pub fn read(file: &Path, sink: &mut dyn Sink) -> Result<Rest, String> {
    let opened = File::open(file).map_err(failed(file))?;
    let mut reader = BufReader::new(opened);
    let is_compressed = reader
        .fill_buf()
        .map_err(failed(file))?
        .starts_with(&[0x1f, 0x8b]);
    let input: Box<dyn Read> = match is_compressed {
        true => Box::new(MultiGzDecoder::new(reader)),
        false => Box::new(reader),
    };
    let mut dump = Dump {
        input: Input::new(input),
        sink,
        table: None,
        database: None,
        delimiter: b";".to_vec(),
        rest: Rest::default(),
    };
    dump.run()
        .map_err(|message| format!("{}:{}: {message}", file.display(), dump.input.line))?;
    Ok(dump.rest)
}

struct Input {
    reader: BufReader<Box<dyn Read>>,
    line: usize,
}

impl Input {
    fn new(reader: Box<dyn Read>) -> Self {
        Self {
            reader: BufReader::with_capacity(1 << 16, reader),
            line: 1,
        }
    }

    fn peek(&mut self) -> Result<Option<u8>, String> {
        let buffer = self.reader.fill_buf().map_err(|error| error.to_string())?;
        Ok(buffer.first().copied())
    }

    fn next(&mut self) -> Result<Option<u8>, String> {
        let byte = self.peek()?;
        if let Some(byte) = byte {
            self.reader.consume(1);
            if byte == b'\n' {
                self.line += 1;
            }
        }
        Ok(byte)
    }

    fn need(&mut self) -> Result<u8, String> {
        self.next()?
            .ok_or_else(|| "The file ends in the middle of a statement.".into())
    }

    fn skip_space(&mut self) -> Result<(), String> {
        while self.peek()?.is_some_and(|byte| byte.is_ascii_whitespace()) {
            self.next()?;
        }
        Ok(())
    }

    fn expect(&mut self, wanted: u8) -> Result<(), String> {
        self.skip_space()?;
        match self.need()? {
            byte if byte == wanted => Ok(()),
            byte => Err(format!(
                "\"{}\" instead of \"{}\" in an INSERT.",
                char::from(byte).escape_default(),
                char::from(wanted)
            )),
        }
    }

    fn word(&mut self) -> Result<String, String> {
        self.skip_space()?;
        let mut word = String::new();
        while let Some(byte) = self.peek()?
            && (byte.is_ascii_alphanumeric() || b"_.+-".contains(&byte))
            && word.len() < 400
        {
            word.push(char::from(byte));
            self.next()?;
        }
        Ok(word)
    }

    /// A name in backticks.
    fn name(&mut self) -> Result<String, String> {
        self.expect(b'`')?;
        let mut name = Vec::new();
        loop {
            match self.need()? {
                b'`' if self.peek()? == Some(b'`') => {
                    self.next()?;
                    name.push(b'`');
                }
                b'`' => break,
                byte => name.push(byte),
            }
            if name.len() > 256 {
                return Err("A name is too long.".into());
            }
        }
        String::from_utf8(name).map_err(|_| "A name is no UTF-8.".into())
    }

    /// The bytes of a text after its first quote.
    fn text(&mut self) -> Result<Vec<u8>, String> {
        let mut text = Vec::new();
        loop {
            match self.need()? {
                b'\'' if self.peek()? == Some(b'\'') => {
                    self.next()?;
                    text.push(b'\'');
                }
                b'\'' => return Ok(text),
                b'\\' => match self.need()? {
                    b'0' => text.push(0),
                    b'n' => text.push(b'\n'),
                    b'r' => text.push(b'\r'),
                    b't' => text.push(b'\t'),
                    b'b' => text.push(8),
                    b'Z' => text.push(0x1a),
                    byte @ (b'%' | b'_') => text.extend([b'\\', byte]),
                    byte => text.push(byte),
                },
                byte => text.push(byte),
            }
            if text.len() > LARGEST_ROW {
                return Err(format!("A value has more than {} MB.", LARGEST_ROW >> 20));
            }
        }
    }

    /// The rest of the line.
    fn line(&mut self) -> Result<Vec<u8>, String> {
        let mut line = Vec::new();
        while let Some(byte) = self.next()? {
            if byte == b'\n' {
                break;
            }
            if line.len() < 200 {
                line.push(byte);
            }
        }
        Ok(line)
    }
}

/// The table whose rows follow.
struct Open {
    name: String,
    /// All columns of the statement; `None` for one that is left out.
    columns: Vec<(String, Option<Type>)>,
    is_wanted: bool,
}

struct Dump<'a> {
    input: Input,
    sink: &'a mut dyn Sink,
    table: Option<Open>,
    database: Option<String>,
    delimiter: Vec<u8>,
    rest: Rest,
}

impl Dump<'_> {
    fn run(&mut self) -> Result<(), String> {
        loop {
            self.input.skip_space()?;
            let Some(byte) = self.input.peek()? else {
                self.close()?;
                return Ok(());
            };
            match byte {
                b'#' => {
                    self.input.line()?;
                }
                b'-' => {
                    let line = self.input.line()?;
                    if !line.starts_with(b"--") {
                        return Err("A line starts with \"-\".".into());
                    }
                    if line.starts_with(b"-- Dump completed") {
                        self.rest.is_complete = true;
                    }
                }
                byte if self.delimiter.first() == Some(&byte) => {
                    self.input.next()?;
                }
                b'/' => {
                    let statement = self.statement(String::new())?;
                    self.interpret(&statement)?;
                }
                _ => {
                    let word = self.input.word()?.to_ascii_uppercase();
                    if word == "INSERT" {
                        self.insert()?;
                    } else if word == "DELIMITER" {
                        let line = self.input.line()?;
                        let delimiter = line.trim_ascii();
                        if ![&b";"[..], b";;", b"$$", b"//"].contains(&delimiter) {
                            return Err("An unknown delimiter.".into());
                        }
                        self.delimiter = delimiter.to_vec();
                    } else {
                        let statement = self.statement(word)?;
                        self.interpret(&statement)?;
                    }
                }
            }
        }
    }

    /// The rest of a statement. Comments are gone, and so are the marks around `/*!40101 … */`,
    /// whose content belongs to the statement.
    fn statement(&mut self, start: String) -> Result<String, String> {
        let mut text = start.into_bytes();
        let mut is_conditional = false;
        loop {
            let byte = match self.input.next()? {
                Some(byte) => byte,
                // The last one may have no delimiter
                None if text.trim_ascii().is_empty() => break,
                None => return Err("The file ends in the middle of a statement.".into()),
            };
            match byte {
                b'\'' | b'"' | b'`' => {
                    text.push(byte);
                    loop {
                        let next = self.input.need()?;
                        text.push(next);
                        if next == b'\\' && byte != b'`' {
                            text.push(self.input.need()?);
                        } else if next == byte {
                            break;
                        }
                        self.check_size(&text)?;
                    }
                }
                b'/' if self.input.peek()? == Some(b'*') => {
                    self.input.next()?;
                    if self.input.peek()? == Some(b'M') {
                        self.input.next()?;
                    }
                    if self.input.peek()? == Some(b'!') && !is_conditional {
                        self.input.next()?;
                        while self.input.peek()?.is_some_and(|b| b.is_ascii_digit()) {
                            self.input.next()?;
                        }
                        // `/*M!999999\- enable the sandbox mode */`
                        if self.input.peek()? == Some(b'\\') {
                            self.comment()?;
                            return Ok(String::new());
                        }
                        is_conditional = true;
                        text.push(b' ');
                    } else {
                        self.comment()?;
                    }
                }
                b'*' if is_conditional && self.input.peek()? == Some(b'/') => {
                    self.input.next()?;
                    is_conditional = false;
                    text.push(b' ');
                    // A comment alone needs no delimiter
                }
                byte if !is_conditional && self.delimiter.first() == Some(&byte) => {
                    if self.delimiter.len() == 1 {
                        break;
                    }
                    if self.input.peek()? == self.delimiter.get(1).copied() {
                        self.input.next()?;
                        break;
                    }
                    text.push(byte);
                }
                byte => text.push(byte),
            }
            self.check_size(&text)?;
        }
        String::from_utf8(text).map_err(|_| "A statement is no UTF-8.".into())
    }

    fn check_size(&self, text: &[u8]) -> Result<(), String> {
        match text.len() > LARGEST_STATEMENT {
            true => Err("A statement is too long.".into()),
            false => Ok(()),
        }
    }

    /// After `/*`.
    fn comment(&mut self) -> Result<(), String> {
        let mut last = 0;
        loop {
            let byte = self.input.need()?;
            if last == b'*' && byte == b'/' {
                return Ok(());
            }
            last = byte;
        }
    }

    /// A statement besides `INSERT`: a table is created, a few forms mean nothing here, and all
    /// others are refused.
    fn interpret(&mut self, statement: &str) -> Result<(), String> {
        let words: Vec<String> = statement
            .split_whitespace()
            .take(12)
            .map(str::to_ascii_uppercase)
            .collect();
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        match words[..] {
            [] => Ok(()),
            ["CREATE", "TABLE", ..] => self.create_table(statement),
            ["SET", ..] => self.set(statement),
            ["DROP", "TABLE" | "VIEW" | "TRIGGER", "IF", "EXISTS", ..]
            | ["LOCK", "TABLES", ..]
            | ["UNLOCK", "TABLES"]
            | ["START", "TRANSACTION"]
            | ["BEGIN"]
            | ["COMMIT"]
            | ["CREATE", "DATABASE", ..] => Ok(()),
            ["ALTER", "TABLE", _, "DISABLE" | "ENABLE", "KEYS"] => Ok(()),
            ["USE", name] => match &self.database {
                Some(database) if database != name => Err(
                    "The dump has several databases. Export only the one of the project.".into(),
                ),
                _ => {
                    self.database = Some(name.to_string());
                    Ok(())
                }
            },
            ["CREATE", ..] | ["ALTER", "DATABASE", ..] => {
                let has = |word: &str| words.contains(&word);
                if has("VIEW") {
                    let name = statement
                        .split_once("VIEW")
                        .and_then(|(_, rest)| rest.trim_start().strip_prefix('`'))
                        .and_then(|rest| rest.split('`').next());
                    let name = name.unwrap_or("a view").to_string();
                    if !self.rest.views.contains(&name) {
                        self.rest.views.push(name);
                    }
                    Ok(())
                } else if ["TRIGGER", "PROCEDURE", "FUNCTION", "EVENT"]
                    .into_iter()
                    .any(has)
                {
                    self.rest.programs += 1;
                    Ok(())
                } else if words[0] == "ALTER" {
                    Ok(())
                } else {
                    Err(refused(&words))
                }
            }
            _ => Err(refused(&words)),
        }
    }

    /// Settings of the session are not made, but two change how the dump has to be read.
    fn set(&mut self, statement: &str) -> Result<(), String> {
        let upper = statement.to_ascii_uppercase();
        if upper.contains("NO_BACKSLASH_ESCAPES") {
            return Err("The dump was written with NO_BACKSLASH_ESCAPES, which is not read. Export it again without this SQL mode.".into());
        }
        if let Some((_, charset)) = upper.split_once("SET NAMES ") {
            let charset = charset.trim().trim_matches('\'');
            let charset = charset.split_whitespace().next().unwrap_or_default();
            if !["UTF8MB4", "UTF8", "UTF8MB3", "BINARY"].contains(&charset) {
                return Err(format!(
                    "The dump has the character set {}. Export it with `--default-character-set=utf8mb4`.",
                    charset.to_lowercase()
                ));
            }
        }
        Ok(())
    }

    fn create_table(&mut self, statement: &str) -> Result<(), String> {
        self.close()?;
        let (stored, columns, next) =
            table_from_statement(statement).map_err(|error| error.message)?;
        let known: Vec<String> = stored.table.columns().map(|c| c.name.clone()).collect();
        let is_wanted = !known.is_empty() && self.sink.table(&stored, &known, next)?;
        self.table = Some(Open {
            name: stored.table.name.clone(),
            columns: columns
                .into_iter()
                .map(|name| {
                    let column_type = stored.table.column(&name).map(|column| column.column_type);
                    (name, column_type)
                })
                .collect(),
            is_wanted,
        });
        Ok(())
    }

    fn close(&mut self) -> Result<(), String> {
        match self.table.take() {
            Some(table) if table.is_wanted => self.sink.end(),
            _ => Ok(()),
        }
    }

    /// `INSERT INTO`, after its first word.
    fn insert(&mut self) -> Result<(), String> {
        let mut word = self.input.word()?.to_ascii_uppercase();
        if word == "IGNORE" {
            word = self.input.word()?.to_ascii_uppercase();
        }
        if word != "INTO" {
            return Err("An INSERT that no dump has.".into());
        }
        let name = self.input.name()?;
        let Some(table) = self.table.as_ref().filter(|table| table.name == name) else {
            return Err(format!(
                "Rows of {name} without its CREATE TABLE before them. Export the database with its structure."
            ));
        };
        self.input.skip_space()?;
        // The columns of the statement by their position in the table
        let mut positions: Vec<usize> = (0..table.columns.len()).collect();
        if self.input.peek()? == Some(b'(') {
            self.input.next()?;
            positions.clear();
            loop {
                let column = self.input.name()?;
                let position = table.columns.iter().position(|(name, _)| *name == column);
                let position = position
                    .filter(|position| !positions.contains(position))
                    .ok_or_else(|| format!("{name} has no column {column}, or names it twice."))?;
                positions.push(position);
                self.input.skip_space()?;
                match self.input.need()? {
                    b',' => {}
                    b')' => break,
                    _ => return Err("A list of columns that no dump has.".into()),
                }
            }
        }
        let word = self.input.word()?.to_ascii_uppercase();
        if word != "VALUES" && word != "VALUE" {
            return Err("An INSERT without VALUES, which no dump has.".into());
        }
        loop {
            self.input.expect(b'(')?;
            let mut row: Vec<Value> = vec![Value::Null; table.columns.len()];
            let mut size = 0;
            for (index, position) in positions.iter().enumerate() {
                if index > 0 {
                    self.input.expect(b',')?;
                }
                let value = value(&mut self.input, table.columns[*position].1)?;
                size += match &value {
                    Value::Text(text) => text.len(),
                    Value::Blob(bytes) => bytes.len(),
                    _ => 16,
                };
                if size > LARGEST_ROW {
                    return Err(format!("A row has more than {} MB.", LARGEST_ROW >> 20));
                }
                row[*position] = value;
            }
            self.input.expect(b')')?;
            if table.is_wanted {
                let kept = row.into_iter().zip(&table.columns);
                let kept = kept.filter(|(_, (_, column_type))| column_type.is_some());
                self.sink.row(kept.map(|(value, _)| value).collect())?;
            }
            self.input.skip_space()?;
            match self.input.need()? {
                b',' => {}
                b';' => return Ok(()),
                _ => return Err("Something after the rows of an INSERT.".into()),
            }
        }
    }
}

/// Never the statement itself, which can have a password.
fn refused(words: &[&str]) -> String {
    let start: Vec<&str> = words
        .iter()
        .take(2)
        .copied()
        .take_while(|word| word.bytes().all(|byte| byte.is_ascii_alphabetic()))
        .collect();
    format!(
        "A statement that no dump of mysqldump has ({} …). Nothing of the file is run; export the database again with `mysqldump`, `mariadb-dump` or `ddev export-db`.",
        start.join(" ")
    )
}

/// A literal. A column that is left out has no type.
fn value(input: &mut Input, column_type: Option<Type>) -> Result<Value, String> {
    let is_bytes = matches!(column_type, Some(Type::Blob | Type::Binary));
    // MariaDB and MySQL read them as a number for a column of numbers
    let takes_digits = is_bytes
        || matches!(
            column_type,
            None | Some(Type::String | Type::Text | Type::Enum | Type::Set)
        );
    let typed = |bytes: Vec<u8>| match is_bytes {
        true => Value::Blob(bytes),
        false => match String::from_utf8(bytes) {
            Ok(text) => Value::Text(text),
            Err(error) => Value::Text(String::from_utf8_lossy(error.as_bytes()).into_owned()),
        },
    };
    input.skip_space()?;
    if input.peek()? == Some(b'\'') {
        input.next()?;
        return input.text().map(typed);
    }
    let unknown = || "A value that is no literal.".to_string();
    // A word can be as long as a value in hexadecimal digits
    let mut word = Vec::new();
    while let Some(byte) = input.peek()?
        && (byte.is_ascii_alphanumeric() || b"_.+-".contains(&byte))
    {
        word.push(byte);
        input.next()?;
        if word.len() > LARGEST_ROW {
            return Err(unknown());
        }
    }
    let has_text = input.peek()? == Some(b'\'');
    match word.as_slice() {
        b"NULL" => Ok(Value::Null),
        b"_binary" | b"_utf8mb4" => {
            input.skip_space()?;
            input.expect(b'\'')?;
            input.text().map(typed)
        }
        b"x" | b"X" if has_text && takes_digits => {
            input.next()?;
            let digits = input.text()?;
            hexadecimal(&digits).map(typed).ok_or_else(unknown)
        }
        [b'0', b'x' | b'X', digits @ ..] if takes_digits => {
            hexadecimal(digits).map(typed).ok_or_else(unknown)
        }
        number => {
            let text = std::str::from_utf8(number).map_err(|_| unknown())?;
            if let Ok(number) = text.parse::<i64>() {
                return Ok(Value::Int(number));
            }
            let is_number = text.bytes().any(|byte| byte.is_ascii_digit())
                && text
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || b".eE+-".contains(&byte))
                && text.parse::<f64>().is_ok();
            match is_number {
                true => Ok(Value::Text(text.to_string())),
                false => Err(unknown()),
            }
        }
    }
}

fn hexadecimal(digits: &[u8]) -> Option<Vec<u8>> {
    if !digits.len().is_multiple_of(2) {
        return None;
    }
    let digit = |byte: u8| char::from(byte).to_digit(16).map(|digit| digit as u8);
    digits
        .chunks(2)
        .map(|pair| Some(digit(pair[0])? << 4 | digit(pair[1])?))
        .collect()
}
