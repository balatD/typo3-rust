//! MariaDB and MySQL through the crate `mysql`. Statements with placeholders are prepared on
//! the server, as mysqli does it, so values never become part of the SQL text.

use mysql::consts::{ColumnFlags, ColumnType};
use mysql::prelude::Queryable;

use super::{Backend, hide};
use crate::{ConnectionParameters, Error, ErrorKind, Row, TlsMode, Value};

pub(crate) struct Mysql {
    connection: mysql::Conn,
    /// The password, to keep it out of messages.
    secret: String,
    last_insert_id: u64,
}

impl Mysql {
    pub(crate) fn connect(parameters: &ConnectionParameters) -> Result<Self, Error> {
        let host = match parameters.host.as_str() {
            "" => "localhost",
            host => host,
        };
        let mut options = mysql::OptsBuilder::new()
            .ip_or_hostname(Some(host))
            .user(Some(&parameters.user))
            .pass(Some(&parameters.password))
            .db_name(Some(&parameters.dbname).filter(|name| !name.is_empty()))
            .tcp_connect_timeout(Some(parameters.connect_timeout))
            .prefer_socket(false)
            .stmt_cache_size(0);
        if let Some(port) = parameters.port {
            options = options.tcp_port(port);
        }
        if let Some(socket) = &parameters.unix_socket {
            options = options.socket(Some(socket.to_string_lossy()));
        }
        let tls = &parameters.tls;
        if tls.mode != TlsMode::Disable {
            let mut ssl = mysql::SslOpts::default()
                .with_danger_accept_invalid_certs(tls.mode != TlsMode::VerifyFull)
                .with_danger_skip_domain_validation(tls.mode != TlsMode::VerifyFull);
            if let Some(ca) = &tls.ca {
                ssl = ssl.with_root_cert_path(Some(ca.clone()));
            }
            match (&tls.cert, &tls.key) {
                (Some(cert), Some(key)) => {
                    let identity = mysql::ClientIdentity::new(cert.clone(), key.clone());
                    ssl = ssl.with_client_identity(Some(identity));
                }
                (None, None) => {}
                _ => return Err(Error::new(0, "ssl_cert and ssl_key belong together")),
            }
            options = options.ssl_opts(Some(ssl));
        }
        let secret = parameters.password.clone();
        let connection = mysql::Conn::new(options).map_err(|error| {
            let mut error = convert(error, &secret);
            if matches!(error.kind, ErrorKind::Other | ErrorKind::ConnectionLost) {
                error.kind = ErrorKind::Connection;
            }
            error
        })?;
        let mut driver = Self {
            connection,
            secret,
            last_insert_id: 0,
        };
        // `mysqli::set_charset()`
        let charset = &parameters.charset;
        if !charset
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        {
            return Err(Error::new(
                0,
                "DB.Connections.Default.charset is not a character set",
            ));
        }
        // PDO names the character set when it logs in, with the collation its library has
        // for it, where MySQL 8 would take its own.
        match parameters.pdo_mysql && charset == "utf8mb4" {
            true => driver.batch("SET NAMES utf8mb4 COLLATE utf8mb4_general_ci")?,
            false => driver.batch(&format!("SET NAMES {charset}"))?,
        }
        Ok(driver)
    }

    fn run(
        &mut self,
        sql: &str,
        parameters: &[Value],
        mut each: Option<&mut dyn FnMut(Row)>,
    ) -> Result<u64, Error> {
        let parameters = if parameters.is_empty() {
            mysql::Params::Empty
        } else {
            mysql::Params::Positional(parameters.iter().map(parameter).collect())
        };
        // A statement stays open on the server until it is closed, and the server has one
        // limit for those of all connections: each is closed when it has answered.
        let secret = self.secret.clone();
        let secret = &secret;
        let statement = self.connection.prep(sql).map_err(|e| convert(e, secret))?;
        let answer = (|| -> Result<(u64, Option<u64>), Error> {
            let mut result = self
                .connection
                .exec_iter(&statement, parameters)
                .map_err(|e| convert(e, secret))?;
            let affected = result.affected_rows();
            let generated = result.last_insert_id();
            let mut count = 0;
            if let Some(set) = result.iter() {
                let columns = set.columns();
                let columns = columns.as_ref().to_vec();
                for row in set {
                    let row = row.map_err(|e| convert(e, secret))?;
                    count += 1;
                    let Some(each) = each.as_mut() else {
                        continue;
                    };
                    let mut values = Row::with_capacity(columns.len());
                    for (column, value) in columns.iter().zip(row.unwrap()) {
                        values.insert(column.name_str().into_owned(), result_value(column, value));
                    }
                    each(values);
                }
            }
            drop(result);
            Ok((if count == 0 { affected } else { count }, generated))
        })();
        let _ = self.connection.close(statement);
        let (count, generated) = answer?;
        self.last_insert_id = generated.unwrap_or(0);
        Ok(count)
    }
}

impl Backend for Mysql {
    fn query_each(
        &mut self,
        sql: &str,
        parameters: &[Value],
        each: &mut dyn FnMut(Row),
    ) -> Result<(), Error> {
        self.run(sql, parameters, Some(each)).map(|_| ())
    }

    fn execute(&mut self, sql: &str, parameters: &[Value]) -> Result<u64, Error> {
        self.run(sql, parameters, None)
    }

    fn batch(&mut self, sql: &str) -> Result<(), Error> {
        let secret = &self.secret;
        let mut result = self
            .connection
            .query_iter(sql)
            .map_err(|e| convert(e, secret))?;
        while let Some(set) = result.iter() {
            for row in set {
                row.map_err(|e| convert(e, secret))?;
            }
        }
        Ok(())
    }

    fn last_insert_id(&mut self) -> Result<i64, Error> {
        Ok(self.last_insert_id as i64)
    }

    fn backslash_escapes(&self) -> bool {
        !self.connection.no_backslash_escape()
    }
}

/// Integers as integers and everything else as text, as PHP sends a float with `ParameterType::STRING`.
fn parameter(value: &Value) -> mysql::Value {
    match value {
        Value::Null => mysql::Value::NULL,
        Value::Int(integer) => mysql::Value::Int(*integer),
        Value::Bool(value) => mysql::Value::Int(i64::from(*value)),
        Value::Float(_) => mysql::Value::Bytes(value.as_string().into_bytes()),
        Value::Text(text) => mysql::Value::Bytes(text.clone().into_bytes()),
        Value::Blob(bytes) => mysql::Value::Bytes(bytes.clone()),
    }
}

/// The value as mysqlnd returns it for the type of the column: integers and floats as numbers,
/// integers above PHP's as text, decimals, dates and times as text.
fn result_value(column: &mysql::Column, value: mysql::Value) -> Value {
    let decimals = column.decimals() as usize;
    let fraction = |micros: u32| match decimals {
        1..=6 => format!(".{:06}", micros)[..=decimals].to_string(),
        _ => String::new(),
    };
    let is_year = column.column_type() == ColumnType::MYSQL_TYPE_YEAR;
    match value {
        mysql::Value::NULL => Value::Null,
        // mysqlnd hands a `YEAR` over as text.
        mysql::Value::Int(year) if is_year => Value::Text(year.to_string()),
        mysql::Value::UInt(year) if is_year => Value::Text(year.to_string()),
        mysql::Value::Int(integer) => Value::Int(integer),
        mysql::Value::UInt(integer) => match i64::try_from(integer) {
            Ok(integer) => Value::Int(integer),
            Err(_) => Value::Text(integer.to_string()),
        },
        // The shortest text of the 32 bit number, not its binary neighbour.
        mysql::Value::Float(float) => {
            Value::Float(float.to_string().parse().unwrap_or(float as f64))
        }
        mysql::Value::Double(float) => Value::Float(float),
        mysql::Value::Date(year, month, day, hour, minute, second, micros) => {
            let date = format!("{year:04}-{month:02}-{day:02}");
            Value::Text(match column.column_type() {
                ColumnType::MYSQL_TYPE_DATE | ColumnType::MYSQL_TYPE_NEWDATE => date,
                _ => format!(
                    "{date} {hour:02}:{minute:02}:{second:02}{}",
                    fraction(micros)
                ),
            })
        }
        mysql::Value::Time(negative, days, hours, minutes, seconds, micros) => {
            let sign = if negative { "-" } else { "" };
            let hours = days * 24 + u32::from(hours);
            Value::Text(format!(
                "{sign}{hours:02}:{minutes:02}:{seconds:02}{}",
                fraction(micros)
            ))
        }
        mysql::Value::Bytes(bytes) => {
            let binary =
                column.flags().contains(ColumnFlags::BINARY_FLAG) && column.character_set() == 63;
            let text = matches!(
                column.column_type(),
                ColumnType::MYSQL_TYPE_TINY_BLOB
                    | ColumnType::MYSQL_TYPE_MEDIUM_BLOB
                    | ColumnType::MYSQL_TYPE_LONG_BLOB
                    | ColumnType::MYSQL_TYPE_BLOB
                    | ColumnType::MYSQL_TYPE_VARCHAR
                    | ColumnType::MYSQL_TYPE_VAR_STRING
                    | ColumnType::MYSQL_TYPE_STRING
                    | ColumnType::MYSQL_TYPE_GEOMETRY
            );
            if binary && text {
                Value::Blob(bytes)
            } else {
                Value::Text(
                    String::from_utf8(bytes)
                        .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()),
                )
            }
        }
    }
}

/// `Doctrine\DBAL\Driver\API\MySQL\ExceptionConverter`
fn kind(code: u16, message: &str) -> ErrorKind {
    match code {
        1524 if message.contains("Plugin 'mysql_native_password' is not loaded") => {
            ErrorKind::Connection
        }
        1008 => ErrorKind::DatabaseDoesNotExist,
        1213 => ErrorKind::Deadlock,
        1205 => ErrorKind::LockWaitTimeout,
        1050 => ErrorKind::TableExists,
        1051 | 1146 => ErrorKind::TableNotFound,
        1216 | 1217 | 1451 | 1452 | 1701 => ErrorKind::ForeignKeyConstraintViolation,
        1062 | 1557 | 1569 | 1586 => ErrorKind::UniqueConstraintViolation,
        1054 | 1166 | 1611 => ErrorKind::InvalidFieldName,
        1052 | 1060 | 1110 => ErrorKind::NonUniqueFieldName,
        1064 | 1149 | 1287 | 1341 | 1342 | 1343 | 1344 | 1382 | 1479 | 1541 | 1554 | 1626 => {
            ErrorKind::SyntaxError
        }
        1044 | 1045 | 1046 | 1049 | 1095 | 1142 | 1143 | 1227 | 1370 | 1429 | 2002 | 2005
        | 2054 => ErrorKind::Connection,
        // Doctrine knows 2006 and 4031; a connection that lives longer than a request also
        // meets the kill, the lost connection during a statement and the shutdown.
        2006 | 4031 | 1927 | 2013 | 1053 => ErrorKind::ConnectionLost,
        1048 | 1121 | 1138 | 1171 | 1252 | 1263 | 1364 | 1566 => {
            ErrorKind::NotNullConstraintViolation
        }
        _ => ErrorKind::Other,
    }
}

/// An error of the server keeps its number and SQLSTATE. Placeholders without values are the
/// syntax error the server has for them, 1064. A broken connection is 2006, "MySQL server has
/// gone away", and the rest has no number.
fn convert(error: mysql::Error, secret: &str) -> Error {
    use mysql::DriverError;
    let (code, sqlstate, message) = match error {
        mysql::Error::MySqlError(error) => (error.code, Some(error.state), error.message),
        mysql::Error::DriverError(
            error @ (DriverError::Params(_)
            | DriverError::MixedParams
            | DriverError::MismatchedStmtParams(..)),
        ) => (1064, Some("42000".to_string()), error.to_string()),
        mysql::Error::IoError(error) => (2006, None, error.to_string()),
        mysql::Error::CodecError(error) => (2006, None, error.to_string()),
        mysql::Error::DriverError(
            error @ (DriverError::PacketOutOfSync
            | DriverError::UnexpectedPacket
            | DriverError::Timeout
            | DriverError::ConnectTimeout
            | DriverError::CouldNotConnect(_)),
        ) => (2006, None, error.to_string()),
        other => (0, None, other.to_string()),
    };
    // "near 'UPDATE t SET password = …'", "Duplicate entry 'a' for key", "value: 'a' for column"
    let message = hide(&message, " near ", " at line ");
    let message = hide(&message, "Duplicate entry ", " for key ");
    let message = hide(&message, " value: ", " for column ");
    let message = match secret {
        "" => message,
        secret => message.replace(secret, "***"),
    };
    Error {
        kind: kind(code, &message),
        sqlstate,
        ..Error::new(u64::from(code), message)
    }
}
