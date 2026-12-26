use super::{Backend, hide};
use crate::{Error, ErrorKind, Row, Value};

pub(crate) struct Sqlite(pub(crate) rusqlite::Connection);

impl Backend for Sqlite {
    fn query_each(
        &mut self,
        sql: &str,
        parameters: &[Value],
        each: &mut dyn FnMut(Row),
    ) -> Result<(), Error> {
        let mut statement = self.0.prepare(sql)?;
        let names: Vec<String> = statement
            .column_names()
            .into_iter()
            .map(str::to_string)
            .collect();
        // Without values pdo_sqlite leaves placeholders unbound, which is NULL.
        let mut rows = match parameters {
            [] => statement.raw_query(),
            parameters => statement.query(rusqlite::params_from_iter(parameters))?,
        };
        while let Some(row) = rows.next()? {
            let mut fetched = Row::with_capacity(names.len());
            for (index, name) in names.iter().enumerate() {
                fetched.insert(name.clone(), Value::from(row.get_ref(index)?));
            }
            each(fetched);
        }
        Ok(())
    }

    fn execute(&mut self, sql: &str, parameters: &[Value]) -> Result<u64, Error> {
        let mut statement = self.0.prepare(sql)?;
        Ok(match parameters {
            [] => statement.raw_execute()?,
            parameters => statement.execute(rusqlite::params_from_iter(parameters))?,
        } as u64)
    }

    fn batch(&mut self, sql: &str) -> Result<(), Error> {
        Ok(self.0.execute_batch(sql)?)
    }

    fn last_insert_id(&mut self) -> Result<i64, Error> {
        Ok(self.0.last_insert_rowid())
    }

    fn backslash_escapes(&self) -> bool {
        false
    }
}

impl rusqlite::ToSql for Value {
    fn to_sql(&self) -> rusqlite::Result<rusqlite::types::ToSqlOutput<'_>> {
        use rusqlite::types::{ToSqlOutput, ValueRef};
        Ok(ToSqlOutput::Borrowed(match self {
            Value::Null => ValueRef::Null,
            Value::Int(i) => ValueRef::Integer(*i),
            Value::Float(f) => ValueRef::Real(*f),
            Value::Bool(b) => ValueRef::Integer(i64::from(*b)),
            Value::Text(s) => ValueRef::Text(s.as_bytes()),
            Value::Blob(b) => ValueRef::Blob(b),
        }))
    }
}

impl From<rusqlite::types::ValueRef<'_>> for Value {
    fn from(value: rusqlite::types::ValueRef<'_>) -> Self {
        use rusqlite::types::ValueRef;
        match value {
            ValueRef::Null => Value::Null,
            ValueRef::Integer(i) => Value::Int(i),
            ValueRef::Real(f) => Value::Float(f),
            ValueRef::Text(t) => Value::Text(String::from_utf8_lossy(t).into_owned()),
            ValueRef::Blob(b) => Value::Blob(b.to_vec()),
        }
    }
}

/// `Doctrine\DBAL\Driver\API\SQLite\ExceptionConverter`
impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        // The code and SQLSTATE of pdo_sqlite: the result code without its extension.
        let (code, message) = match &error {
            rusqlite::Error::SqliteFailure(failure, message) => {
                let message = message.clone().unwrap_or_else(|| failure.to_string());
                (failure.extended_code & 0xff, message)
            }
            rusqlite::Error::SqlInputError { error, msg, .. } => {
                (error.extended_code & 0xff, msg.clone())
            }
            other => (1, other.to_string()),
        };
        // `near "…": syntax error`, `unrecognized token: "…"`
        let message = hide(&message, "near ", ": syntax error");
        let message = hide(&message, "unrecognized token: ", "");
        let sqlstate = match code {
            19 => "23000",
            12 => "42S02",
            9 => "01002",
            22 => "HYC00",
            18 => "22001",
            _ => "HY000",
        };
        let has = |part: &str| message.contains(part);
        let kind = if has("database is locked") {
            ErrorKind::LockWaitTimeout
        } else if has("must be unique")
            || has("is not unique")
            || has("are not unique")
            || has("UNIQUE constraint failed")
        {
            ErrorKind::UniqueConstraintViolation
        } else if has("may not be NULL") || has("NOT NULL constraint failed") {
            ErrorKind::NotNullConstraintViolation
        } else if has("no such table:") {
            ErrorKind::TableNotFound
        } else if has("already exists") {
            ErrorKind::TableExists
        } else if has("has no column named") {
            ErrorKind::InvalidFieldName
        } else if has("ambiguous column name") {
            ErrorKind::NonUniqueFieldName
        } else if has("syntax error") {
            ErrorKind::SyntaxError
        } else if has("attempt to write a readonly database") {
            ErrorKind::ReadOnly
        } else if has("unable to open database file") {
            ErrorKind::Connection
        } else if has("FOREIGN KEY constraint failed") {
            ErrorKind::ForeignKeyConstraintViolation
        } else {
            ErrorKind::Other
        };
        Error {
            kind,
            sqlstate: Some(sqlstate.to_string()),
            ..Error::new(code as u64, message)
        }
    }
}
