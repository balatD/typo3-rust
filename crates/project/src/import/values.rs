//! Values of one database for the columns of another: what the new one cannot hold is replaced
//! by the nearest value, and the reason is counted.

use serde::de::IgnoredAny;
use typo3_database::{Platform, Value};
use typo3_schema::{Column, Type};

/// Why a value is not the same afterwards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Problem {
    /// A number beyond the range of the column.
    Range,
    /// A text that is no number for a column of numbers.
    NoNumber,
    /// A date or time the system does not have, such as 0000-00-00 on PostgreSQL.
    NoDate,
    /// Fractions of a second.
    Fraction,
    /// No value for a column that needs one.
    Missing,
    /// Bytes that are no UTF-8.
    NoUtf8,
    /// NUL characters, which PostgreSQL has not in texts.
    Nul,
    NoJson,
    NoUuid,
}

impl Problem {
    /// What the user reads after "3 values".
    pub fn text(self) -> &'static str {
        match self {
            Problem::Range => "beyond the range of the column became the nearest possible number",
            Problem::NoNumber => "that are no numbers became the number they begin with, or 0",
            Problem::NoDate => "that are no dates or times for this database became empty",
            Problem::Fraction => "lost their fractions of a second",
            Problem::Missing => "that were missing became the default of the column",
            Problem::NoUtf8 => {
                "have characters that cannot be read as UTF-8, now shown as \u{FFFD}"
            }
            Problem::Nul => "lost their NUL characters",
            Problem::NoJson => "that are no JSON became empty",
            Problem::NoUuid => "that are no UUID became empty",
        }
    }
}

/// The value for a column of the new database, and what is different.
pub fn convert(value: Value, column: &Column, platform: Platform) -> (Value, Option<Problem>) {
    if value.is_null() {
        return empty(column, None);
    }
    match column.column_type {
        Type::SmallInt | Type::Integer | Type::BigInt => integer(value, column, platform),
        Type::Boolean => {
            let truth = number(&value).0 != 0;
            match platform {
                Platform::PostgreSql => (Value::Bool(truth), None),
                _ => (value_or_int(value), None),
            }
        }
        Type::Float | Type::SmallFloat | Type::Decimal => decimal(value),
        Type::Date | Type::DateTime | Type::Time => date(value, column, platform),
        Type::Blob | Type::Binary => (
            match value {
                Value::Blob(_) => value,
                other => Value::Blob(other.as_string().into_bytes()),
            },
            None,
        ),
        Type::Json => {
            let (text, problem) = text(value, platform);
            match serde_json::from_str::<IgnoredAny>(&text) {
                Ok(_) => (Value::Text(text), problem),
                Err(_) if text.is_empty() => empty(column, None),
                Err(_) => empty(column, Some(Problem::NoJson)),
            }
        }
        Type::Guid if platform == Platform::PostgreSql && !is_uuid(&value.as_string()) => {
            empty(column, Some(Problem::NoUuid))
        }
        Type::String | Type::Text | Type::Enum | Type::Set | Type::Guid => {
            let (text, problem) = text(value, platform);
            (Value::Text(text), problem)
        }
    }
}

/// NULL, or what a column has that takes none.
fn empty(column: &Column, problem: Option<Problem>) -> (Value, Option<Problem>) {
    if !column.not_null || column.auto_increment {
        return (Value::Null, problem);
    }
    let default = match &column.default {
        typo3_php::Value::Null => match column.column_type {
            Type::SmallInt | Type::Integer | Type::BigInt | Type::Boolean => Value::Int(0),
            Type::Float | Type::SmallFloat | Type::Decimal => Value::Int(0),
            Type::Date => Value::from("1970-01-01"),
            Type::DateTime => Value::from("1970-01-01 00:00:00"),
            Type::Time => Value::from("00:00:00"),
            Type::Guid => Value::from("00000000-0000-0000-0000-000000000000"),
            Type::Json => Value::from("null"),
            Type::Blob | Type::Binary => Value::Blob(Vec::new()),
            Type::Enum => Value::from(column.values.first().map_or("", String::as_str)),
            Type::String | Type::Text | Type::Set => Value::from(""),
        },
        typo3_php::Value::Int(int) => Value::Int(*int),
        typo3_php::Value::Float(float) => Value::Float(*float),
        other => Value::from(other.as_str().unwrap_or_default()),
    };
    (default, problem.or(Some(Problem::Missing)))
}

fn value_or_int(value: Value) -> Value {
    match value {
        Value::Int(_) => value,
        other => Value::Int(number(&other).0 as i64),
    }
}

/// The number PHP and the databases read at the beginning, and whether it is the whole text.
fn number(value: &Value) -> (i128, bool) {
    match value {
        Value::Null => (0, true),
        Value::Int(int) => (i128::from(*int), true),
        Value::Bool(value) => (i128::from(*value), true),
        Value::Float(float) => (*float as i128, float.fract() == 0.0),
        other => {
            let text = other.as_string();
            let text = text.trim();
            let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
            let end = digits
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(digits.len());
            let sign = if text.starts_with('-') { -1 } else { 1 };
            let number: i128 = match digits[..end].parse() {
                Ok(number) => number,
                Err(_) if end > 0 => i128::MAX,
                Err(_) => 0,
            };
            (sign * number, end > 0 && end == digits.len())
        }
    }
}

fn integer(value: Value, column: &Column, platform: Platform) -> (Value, Option<Problem>) {
    let (number, is_whole) = number(&value);
    // The range of the type the system creates: PostgreSQL has no unsigned numbers, and SQLite
    // stores all with 64 bits.
    let bits = match (platform, column.column_type) {
        (Platform::Sqlite, _) | (_, Type::BigInt) => 64,
        (_, Type::SmallInt) => 16,
        _ => 32,
    };
    let is_unsigned = column.unsigned && platform.is_mysql_like();
    let (lowest, highest) = match is_unsigned {
        true => (0, (1_i128 << bits) - 1),
        false => (-(1_i128 << (bits - 1)), (1_i128 << (bits - 1)) - 1),
    };
    let stored = number.clamp(lowest, highest);
    let result = match i64::try_from(stored) {
        Ok(stored) => Value::Int(stored),
        Err(_) => Value::Text(stored.to_string()),
    };
    let problem = match (stored == number, is_whole) {
        (false, _) => Some(Problem::Range),
        (true, false) => Some(Problem::NoNumber),
        (true, true) => None,
    };
    (result, problem)
}

fn decimal(value: Value) -> (Value, Option<Problem>) {
    match &value {
        Value::Bool(truth) => (Value::Int(i64::from(*truth)), None),
        Value::Text(text) => match text.trim().parse::<f64>() {
            Ok(number) if number.is_finite() => (value, None),
            _ => {
                let start = text.trim();
                let end = start
                    .char_indices()
                    .take_while(|(i, c)| c.is_ascii_digit() || *c == '.' || (*i == 0 && *c == '-'))
                    .map(|(i, _)| i + 1)
                    .last()
                    .unwrap_or(0);
                let number = start[..end].parse::<f64>().unwrap_or(0.0);
                (Value::Float(number), Some(Problem::NoNumber))
            }
        },
        Value::Float(number) if !number.is_finite() => (Value::Int(0), Some(Problem::NoNumber)),
        Value::Blob(_) => decimal(Value::Text(value.as_string())),
        _ => (value, None),
    }
}

/// SQLite stores every text as a date; the servers check it.
fn date(value: Value, column: &Column, platform: Platform) -> (Value, Option<Problem>) {
    if platform == Platform::Sqlite {
        return (value, None);
    }
    let text = value.as_string();
    let (text, fraction) = match text.split_once('.') {
        Some((text, fraction)) if fraction.bytes().all(|byte| byte.is_ascii_digit()) => {
            (text.to_string(), fraction.bytes().any(|byte| byte != b'0'))
        }
        _ => (text, false),
    };
    let numbers = |text: &str, separator: char| -> Option<Vec<u32>> {
        text.split(separator)
            .map(
                |part| match part.bytes().all(|byte| byte.is_ascii_digit()) {
                    true => part.parse().ok(),
                    false => None,
                },
            )
            .collect()
    };
    let is_mysql_like = platform.is_mysql_like();
    let is_date = |text: &str| {
        numbers(text, '-').is_some_and(|date| match date[..] {
            [0, 0, 0] => is_mysql_like,
            [year, month, day] => {
                let days = match month {
                    4 | 6 | 9 | 11 => 30,
                    2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
                    2 => 28,
                    1..=12 => 31,
                    _ => 0,
                };
                year > 0 && year <= 9999 && day > 0 && day <= days
            }
            _ => false,
        })
    };
    let is_time = |text: &str, highest: u32| {
        numbers(text, ':').is_some_and(|time| match time[..] {
            [hour, minute, second] => hour <= highest && minute < 60 && second < 60,
            _ => false,
        })
    };
    let is_valid = match column.column_type {
        Type::Date => is_date(text.split(' ').next().unwrap_or_default()),
        Type::DateTime => match text.split_once(' ') {
            Some((date, time)) => is_date(date) && is_time(time, 23),
            None => is_date(&text),
        },
        _ if is_mysql_like => is_time(text.strip_prefix('-').unwrap_or(&text), 838),
        _ => is_time(&text, 23),
    };
    match is_valid {
        true => {
            let text = match column.column_type {
                Type::Date => text.split(' ').next().unwrap_or_default().to_string(),
                _ => text,
            };
            (Value::Text(text), fraction.then_some(Problem::Fraction))
        }
        false if text.is_empty() => empty(column, None),
        false => empty(column, Some(Problem::NoDate)),
    }
}

fn text(value: Value, platform: Platform) -> (String, Option<Problem>) {
    let text = match value {
        Value::Text(text) => text,
        other => other.as_string(),
    };
    if platform == Platform::PostgreSql && text.contains('\0') {
        return (text.replace('\0', ""), Some(Problem::Nul));
    }
    let problem = text.contains('\u{FFFD}').then_some(Problem::NoUtf8);
    (text, problem)
}

fn is_uuid(text: &str) -> bool {
    let text = text.trim();
    text.len() == 36
        && text.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use Platform::{MariaDb, PostgreSql, Sqlite};

    fn column(column_type: Type) -> Column {
        let mut column = Column::new("a", column_type);
        column.not_null = false;
        column
    }

    #[test]
    fn values_of_other_systems() {
        let unsigned = |column_type| Column {
            unsigned: true,
            ..column(column_type)
        };
        let required = |column_type| Column {
            not_null: true,
            ..column(column_type)
        };
        let text = |text: &str| Value::from(text);
        for (value, column, platform, expected, problem) in [
            // Times beyond 2038
            (
                Value::Int(4102444800),
                column(Type::Integer),
                PostgreSql,
                Value::Int(2147483647),
                Some(Problem::Range),
            ),
            (
                Value::Int(4102444800),
                unsigned(Type::Integer),
                PostgreSql,
                Value::Int(2147483647),
                Some(Problem::Range),
            ),
            (
                Value::Int(4102444800),
                unsigned(Type::Integer),
                MariaDb,
                Value::Int(4102444800),
                None,
            ),
            (
                Value::Int(4102444800),
                column(Type::Integer),
                Sqlite,
                Value::Int(4102444800),
                None,
            ),
            (
                Value::Int(-1),
                unsigned(Type::Integer),
                MariaDb,
                Value::Int(0),
                Some(Problem::Range),
            ),
            (
                Value::Int(40000),
                column(Type::SmallInt),
                MariaDb,
                Value::Int(32767),
                Some(Problem::Range),
            ),
            (
                text("18446744073709551615"),
                unsigned(Type::BigInt),
                MariaDb,
                text("18446744073709551615"),
                None,
            ),
            (
                text("18446744073709551615"),
                unsigned(Type::BigInt),
                Sqlite,
                Value::Int(i64::MAX),
                Some(Problem::Range),
            ),
            (
                text("99999999999999999999999999999999999999999999"),
                column(Type::BigInt),
                MariaDb,
                Value::Int(i64::MAX),
                Some(Problem::Range),
            ),
            (
                text(""),
                column(Type::Integer),
                MariaDb,
                Value::Int(0),
                Some(Problem::NoNumber),
            ),
            (
                text("12abc"),
                column(Type::Integer),
                MariaDb,
                Value::Int(12),
                Some(Problem::NoNumber),
            ),
            (
                text("-7"),
                column(Type::Integer),
                PostgreSql,
                Value::Int(-7),
                None,
            ),
            (
                Value::Bool(true),
                column(Type::SmallInt),
                Sqlite,
                Value::Int(1),
                None,
            ),
            (
                Value::Int(5),
                column(Type::Boolean),
                PostgreSql,
                Value::Bool(true),
                None,
            ),
            (
                Value::Int(5),
                column(Type::Boolean),
                MariaDb,
                Value::Int(5),
                None,
            ),
            (text("0.5"), column(Type::Float), Sqlite, text("0.5"), None),
            (
                text("NaN"),
                column(Type::Float),
                MariaDb,
                Value::Float(0.0),
                Some(Problem::NoNumber),
            ),
            (
                text("1,5"),
                column(Type::Decimal),
                MariaDb,
                Value::Float(1.0),
                Some(Problem::NoNumber),
            ),
            // Dates
            (
                text("0000-00-00"),
                column(Type::Date),
                MariaDb,
                text("0000-00-00"),
                None,
            ),
            (
                text("0000-00-00"),
                column(Type::Date),
                Sqlite,
                text("0000-00-00"),
                None,
            ),
            (
                text("0000-00-00 00:00:00"),
                column(Type::DateTime),
                PostgreSql,
                Value::Null,
                Some(Problem::NoDate),
            ),
            (
                text("2024-02-30"),
                column(Type::Date),
                MariaDb,
                Value::Null,
                Some(Problem::NoDate),
            ),
            (
                text("2024-02-29"),
                column(Type::Date),
                PostgreSql,
                text("2024-02-29"),
                None,
            ),
            (
                text("2023-02-29"),
                column(Type::Date),
                PostgreSql,
                Value::Null,
                Some(Problem::NoDate),
            ),
            (
                text("2024-02-29 10:11:12.500000"),
                column(Type::DateTime),
                PostgreSql,
                text("2024-02-29 10:11:12"),
                Some(Problem::Fraction),
            ),
            (
                text("2024-02-29 10:11:12.000"),
                column(Type::DateTime),
                PostgreSql,
                text("2024-02-29 10:11:12"),
                None,
            ),
            (text(""), column(Type::DateTime), MariaDb, Value::Null, None),
            (
                text("26:30:00"),
                column(Type::Time),
                MariaDb,
                text("26:30:00"),
                None,
            ),
            (
                text("26:30:00"),
                column(Type::Time),
                PostgreSql,
                Value::Null,
                Some(Problem::NoDate),
            ),
            (
                text("-01:00:00"),
                column(Type::Time),
                MariaDb,
                text("-01:00:00"),
                None,
            ),
            // Texts and bytes
            (
                text("a\0b"),
                column(Type::Text),
                PostgreSql,
                text("ab"),
                Some(Problem::Nul),
            ),
            (
                text("a\0b"),
                column(Type::Text),
                MariaDb,
                text("a\0b"),
                None,
            ),
            (
                Value::Blob(vec![b'a', 0xff]),
                column(Type::Text),
                MariaDb,
                text("a\u{FFFD}"),
                Some(Problem::NoUtf8),
            ),
            (
                Value::Blob(vec![0xff, 0]),
                column(Type::Blob),
                PostgreSql,
                Value::Blob(vec![0xff, 0]),
                None,
            ),
            (
                text("ä"),
                column(Type::Blob),
                PostgreSql,
                Value::Blob(vec![0xc3, 0xa4]),
                None,
            ),
            (
                text("{\"a\": 1}"),
                column(Type::Json),
                MariaDb,
                text("{\"a\": 1}"),
                None,
            ),
            (text(""), column(Type::Json), MariaDb, Value::Null, None),
            (
                text("{a"),
                column(Type::Json),
                MariaDb,
                Value::Null,
                Some(Problem::NoJson),
            ),
            (
                text("no"),
                column(Type::Guid),
                PostgreSql,
                Value::Null,
                Some(Problem::NoUuid),
            ),
            (text("no"), column(Type::Guid), Sqlite, text("no"), None),
            // What a column requires
            (
                Value::Null,
                column(Type::Integer),
                MariaDb,
                Value::Null,
                None,
            ),
            (
                Value::Null,
                required(Type::Integer),
                MariaDb,
                Value::Int(0),
                Some(Problem::Missing),
            ),
            (
                Value::Null,
                required(Type::Text),
                MariaDb,
                text(""),
                Some(Problem::Missing),
            ),
            (
                text("0000-00-00"),
                required(Type::Date),
                PostgreSql,
                text("1970-01-01"),
                Some(Problem::NoDate),
            ),
        ] {
            let name = format!("{value:?} {:?} {platform:?}", column.column_type);
            assert_eq!(
                convert(value, &column, platform),
                (expected, problem),
                "{name}"
            );
        }
    }
}
