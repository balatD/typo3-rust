//! PostgreSQL: a small client on the messages of `postgres-protocol`, blocking like the worker
//! thread it serves. Values are bound on the server and results arrive as text, as libpq hands
//! them to pdo_pgsql, which turns integers and booleans into PHP values and leaves the rest.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::time::Duration;

use bytes::{BufMut, BytesMut};
use fallible_iterator::FallibleIterator;
use postgres_protocol::IsNull;
use postgres_protocol::authentication::sasl::{ChannelBinding, SCRAM_SHA_256, ScramSha256};
use postgres_protocol::message::backend::{ErrorFields, Message};
use postgres_protocol::message::frontend;
use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, aws_lc_rs};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::{
    ClientConfig, ClientConnection, DigitallySignedStruct, RootCertStore, SignatureScheme,
};
use rustls::{StreamOwned, crypto};

use super::{Backend, hide};
use crate::{ConnectionParameters, Error, ErrorKind, Row, Tls, TlsMode, Value};

enum Stream {
    Tcp(TcpStream),
    Unix(UnixStream),
    Tls(Box<StreamOwned<ClientConnection, TcpStream>>),
}

impl Stream {
    fn set_read_timeout(&self, timeout: Option<Duration>) {
        let _ = match self {
            Stream::Tcp(stream) => stream.set_read_timeout(timeout),
            Stream::Unix(stream) => stream.set_read_timeout(timeout),
            Stream::Tls(stream) => stream.sock.set_read_timeout(timeout),
        };
    }
}

impl Stream {
    /// Whether nobody on the way can read along: TLS, a socket of this machine or its own
    /// address.
    fn is_private(&self) -> bool {
        match self {
            Stream::Tls(_) | Stream::Unix(_) => true,
            Stream::Tcp(stream) => stream.peer_addr().is_ok_and(|peer| peer.ip().is_loopback()),
        }
    }
}

impl Read for Stream {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Stream::Tcp(stream) => stream.read(buffer),
            Stream::Unix(stream) => stream.read(buffer),
            Stream::Tls(stream) => stream.read(buffer),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        match self {
            Stream::Tcp(stream) => stream.write(buffer),
            Stream::Unix(stream) => stream.write(buffer),
            Stream::Tls(stream) => stream.write(buffer),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Stream::Tcp(stream) => stream.flush(),
            Stream::Unix(stream) => stream.flush(),
            Stream::Tls(stream) => stream.flush(),
        }
    }
}

pub(crate) struct Postgres {
    stream: Stream,
    incoming: BytesMut,
    pub(crate) server_version: String,
    /// The password, to keep it out of messages.
    secret: String,
    /// `standard_conforming_strings` is off.
    backslashes: bool,
    /// After an error of the connection itself nothing more can be said on it.
    broken: bool,
    /// The longest message the server may send.
    limit: usize,
}

/// Before the login a server has little to say; afterwards a value has up to 1 GiB.
const LIMIT_BEFORE_LOGIN: usize = 64 * 1024;
const LIMIT: usize = (1 << 30) + 64 * 1024;

/// What a statement left: the names and types of its columns, its rows as text, and the tag
/// of the command.
#[derive(Default)]
struct Answer {
    columns: Vec<(String, u32)>,
    tag: String,
}

fn lost(error: impl std::fmt::Display) -> Error {
    Error {
        kind: ErrorKind::ConnectionLost,
        ..Error::new(
            7,
            format!("server closed the connection unexpectedly: {error}"),
        )
    }
}

fn refused(message: impl Into<String>) -> Error {
    Error {
        kind: ErrorKind::Connection,
        sqlstate: Some("08006".into()),
        ..Error::new(7, message)
    }
}

impl Postgres {
    pub(crate) fn connect(parameters: &ConnectionParameters) -> Result<Self, Error> {
        let port = parameters.port.unwrap_or(5432);
        let timeout = parameters.connect_timeout;
        let host = match parameters.host.as_str() {
            "" => "localhost",
            host => host,
        };
        // libpq takes a host that starts with a slash as the directory of the socket.
        let socket = match &parameters.unix_socket {
            Some(socket) => Some(socket.clone()),
            None if host.starts_with('/') => Some(format!("{host}/.s.PGSQL.{port}").into()),
            None => None,
        };
        let stream = match socket {
            Some(socket) => {
                let stream = UnixStream::connect(&socket).map_err(|error| {
                    refused(format!(
                        "connection to \"{}\" failed: {error}",
                        socket.display()
                    ))
                })?;
                Stream::Unix(stream)
            }
            None => {
                let failed = |error: std::io::Error| {
                    refused(format!(
                        "connection to \"{host}\", port {port} failed: {error}"
                    ))
                };
                let mut last = None;
                let mut connected = None;
                for address in (host, port).to_socket_addrs().map_err(failed)? {
                    match TcpStream::connect_timeout(&address, timeout) {
                        Ok(stream) => {
                            connected = Some(stream);
                            break;
                        }
                        Err(error) => last = Some(error),
                    }
                }
                let stream = match (connected, last) {
                    (Some(stream), _) => stream,
                    (None, Some(error)) => return Err(failed(error)),
                    (None, None) => return Err(refused(format!("\"{host}\" has no address"))),
                };
                let _ = stream.set_nodelay(true);
                let _ = stream.set_read_timeout(Some(timeout));
                let _ = stream.set_write_timeout(Some(timeout));
                encrypted(stream, host, &parameters.tls)?
            }
        };
        stream.set_read_timeout(Some(timeout));
        let mut connection = Self {
            stream,
            incoming: BytesMut::new(),
            server_version: String::new(),
            secret: parameters.password.clone(),
            backslashes: false,
            broken: false,
            limit: LIMIT_BEFORE_LOGIN,
        };
        connection.start(parameters).map_err(|mut error| {
            if error.kind == ErrorKind::ConnectionLost {
                error.kind = ErrorKind::Connection;
            }
            error
        })?;
        connection.limit = LIMIT;
        connection.stream.set_read_timeout(None);
        // As `Doctrine\DBAL\Driver\PDO\PgSQL\Driver::connect()` sets the encoding.
        let charset = &parameters.charset;
        if !charset
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
        {
            return Err(Error::new(
                0,
                "DB.Connections.Default.charset is not a character set",
            ));
        }
        connection.batch(&format!("SET NAMES '{charset}'"))?;
        Ok(connection)
    }

    fn start(&mut self, parameters: &ConnectionParameters) -> Result<(), Error> {
        let mut message = BytesMut::new();
        let mut options = vec![("user", parameters.user.as_str())];
        if !parameters.dbname.is_empty() {
            options.push(("database", &parameters.dbname));
        }
        frontend::startup_message(options, &mut message).map_err(lost)?;
        self.send(&message)?;
        let mut scram = None;
        let mut proven = true;
        loop {
            let mut answer = BytesMut::new();
            match self.receive()? {
                Message::AuthenticationOk if proven => {}
                Message::AuthenticationOk => {
                    return Err(refused(
                        "the server did not prove that it knows the password",
                    ));
                }
                Message::AuthenticationCleartextPassword if !self.stream.is_private() => {
                    return Err(refused(
                        "the server asks for the password in clear text over a connection without TLS",
                    ));
                }
                Message::AuthenticationCleartextPassword => {
                    frontend::password_message(self.secret.as_bytes(), &mut answer)
                        .map_err(lost)?;
                }
                Message::AuthenticationMd5Password(body) => {
                    let user = parameters.user.as_bytes();
                    let hash = postgres_protocol::authentication::md5_hash(
                        user,
                        self.secret.as_bytes(),
                        body.salt(),
                    );
                    frontend::password_message(hash.as_bytes(), &mut answer).map_err(lost)?;
                }
                Message::AuthenticationSasl(body) => {
                    if !body
                        .mechanisms()
                        .any(|name| Ok(name == SCRAM_SHA_256))
                        .map_err(lost)?
                    {
                        return Err(Error::unsupported(
                            "authentication mechanisms of PostgreSQL other than SCRAM-SHA-256",
                        ));
                    }
                    let client =
                        ScramSha256::new(self.secret.as_bytes(), ChannelBinding::unsupported());
                    frontend::sasl_initial_response(SCRAM_SHA_256, client.message(), &mut answer)
                        .map_err(lost)?;
                    scram = Some(client);
                    proven = false;
                }
                Message::AuthenticationSaslContinue(body) => {
                    let client = scram.as_mut().ok_or_else(|| lost("unexpected message"))?;
                    client.update(body.data()).map_err(refused_by)?;
                    frontend::sasl_response(client.message(), &mut answer).map_err(lost)?;
                }
                Message::AuthenticationSaslFinal(body) => {
                    let client = scram.as_mut().ok_or_else(|| lost("unexpected message"))?;
                    client.finish(body.data()).map_err(refused_by)?;
                    proven = true;
                }
                Message::ParameterStatus(body) => {
                    let value = body.value().map_err(lost)?;
                    match body.name().map_err(lost)? {
                        "server_version" => self.server_version = value.to_string(),
                        "standard_conforming_strings" => self.backslashes = value == "off",
                        _ => {}
                    }
                }
                Message::ReadyForQuery(_) => return Ok(()),
                Message::ErrorResponse(body) => {
                    let mut error = self.server_error(body.fields());
                    if error.kind == ErrorKind::Other {
                        error.kind = ErrorKind::Connection;
                    }
                    return Err(error);
                }
                Message::BackendKeyData(_) | Message::NoticeResponse(_) => {}
                _ => return Err(Error::unsupported("this authentication of PostgreSQL")),
            }
            if !answer.is_empty() {
                self.send(&answer)?;
            }
        }
    }

    fn send(&mut self, message: &[u8]) -> Result<(), Error> {
        let sent = self
            .stream
            .write_all(message)
            .and_then(|()| self.stream.flush());
        sent.map_err(|error| {
            self.broken = true;
            lost(error)
        })
    }

    fn receive(&mut self) -> Result<Message, Error> {
        loop {
            // The length counts itself: less than 4 is no message, and more than the limit
            // is nothing to wait for.
            if let Some(length) = self.incoming.get(1..5) {
                let length = i32::from_be_bytes([length[0], length[1], length[2], length[3]]);
                if length < 4 || length as usize > self.limit {
                    self.broken = true;
                    return Err(lost("a message of the server has an impossible length"));
                }
            }
            match Message::parse(&mut self.incoming) {
                Ok(Some(message)) => return Ok(message),
                Ok(None) => {}
                Err(error) => {
                    self.broken = true;
                    return Err(lost(error));
                }
            }
            let mut buffer = [0; 16384];
            match self.stream.read(&mut buffer) {
                Ok(0) => {
                    self.broken = true;
                    return Err(lost("end of data"));
                }
                Ok(read) => self.incoming.put_slice(&buffer[..read]),
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(error) => {
                    self.broken = true;
                    return Err(lost(error));
                }
            }
        }
    }

    /// The error of the server with the message pdo_pgsql builds of it. `code` is 7, the
    /// status of libpq that PDO takes as the code.
    fn server_error(&self, fields: ErrorFields<'_>) -> Error {
        let (mut severity, mut sqlstate, mut message) = (String::new(), None, String::new());
        let (mut detail, mut hint) = (None, None);
        let mut fields = fields;
        while let Ok(Some(field)) = fields.next() {
            let value = String::from_utf8_lossy(field.value_bytes()).into_owned();
            match field.type_() {
                b'S' => severity = value,
                b'C' => sqlstate = Some(value),
                b'M' => message = value,
                b'D' => detail = Some(value),
                b'H' => hint = Some(value),
                _ => {}
            }
        }
        // Values of rows and pieces of statements stay with the server: "Key (a)=(value)
        // already exists.", "Failing row contains (…)", `at or near "…"`, `integer: "value"`.
        let state = sqlstate.as_deref().unwrap_or_default();
        let message = match state {
            state if state.starts_with("22") => hide(&message, ": \"", ""),
            _ => hide(&message, " at or near ", ""),
        };
        let detail = detail
            .filter(|detail| !detail.starts_with("Failing row contains"))
            .map(|detail| match detail.find(")=(") {
                Some(index) => format!(
                    "{}{}",
                    &detail[..=index],
                    hide(&detail[index + 1..], "=", ") ").replacen("=(not shown)", "", 1)
                ),
                None => detail,
            });
        let mut text = format!("{severity}:  {message}");
        for (label, part) in [("DETAIL", detail), ("HINT", hint)] {
            if let Some(part) = part {
                text += &format!("\n{label}:  {part}");
            }
        }
        if !self.secret.is_empty() {
            text = text.replace(&self.secret, "***");
        }
        let kind = kind(state, &text);
        let message = format!("SQLSTATE[{state}]: 7 {text}");
        Error {
            kind,
            sqlstate,
            ..Error::new(7, message)
        }
    }

    /// Reads the answers up to `ReadyForQuery`. The first error counts; the server skips the
    /// rest of the messages itself.
    fn answers(&mut self, each: &mut dyn FnMut(Row)) -> Result<Answer, Error> {
        let mut answer = Answer::default();
        let mut failure = None;
        loop {
            match self.receive()? {
                Message::RowDescription(body) => {
                    let mut fields = body.fields();
                    answer.columns.clear();
                    while let Some(field) = fields.next().map_err(lost)? {
                        answer
                            .columns
                            .push((field.name().to_string(), field.type_oid()));
                    }
                }
                Message::DataRow(body) => {
                    let buffer = body.buffer();
                    let mut ranges = body.ranges();
                    let mut row = Row::with_capacity(answer.columns.len());
                    let mut columns = answer.columns.iter();
                    while let Some(range) = ranges.next().map_err(lost)? {
                        let Some((name, oid)) = columns.next() else {
                            break;
                        };
                        let value = range.map(|range| buffer[range].to_vec());
                        row.insert(name.clone(), result_value(*oid, value));
                    }
                    each(row);
                }
                Message::CommandComplete(body) => {
                    answer.tag = body.tag().map_err(lost)?.to_string()
                }
                Message::ErrorResponse(body) => {
                    let error = self.server_error(body.fields());
                    failure.get_or_insert(error);
                }
                Message::ReadyForQuery(_) => {
                    return match failure {
                        Some(error) => Err(error),
                        None => Ok(answer),
                    };
                }
                Message::CopyInResponse(_) | Message::CopyOutResponse(_) => {
                    self.broken = true;
                    return Err(Error::unsupported("COPY"));
                }
                _ => {}
            }
        }
    }

    /// `PQexecParams()`: the unnamed statement with parameters as text, large objects as bytes.
    fn run(
        &mut self,
        sql: &str,
        parameters: &[Value],
        each: &mut dyn FnMut(Row),
    ) -> Result<Answer, Error> {
        if self.broken {
            return Err(lost("the connection is closed"));
        }
        // pdo_pgsql names no types, and sends large objects as they are.
        let is_binary = |value: &Value| matches!(value, Value::Blob(_));
        let types = parameters.iter().map(|_| 0);
        let formats = parameters.iter().map(|value| i16::from(is_binary(value)));
        let mut message = BytesMut::new();
        frontend::parse("", sql, types, &mut message)
            .map_err(|_| Error::new(7, "The statement contains a NUL character."))?;
        let bound = frontend::bind(
            "",
            "",
            formats,
            parameters,
            |value, buffer| {
                match value {
                    Value::Null => return Ok(IsNull::Yes),
                    Value::Blob(bytes) => buffer.put_slice(bytes),
                    Value::Bool(value) => buffer.put_slice(if *value { b"t" } else { b"f" }),
                    other => buffer.put_slice(c_string(&other.as_string()).as_bytes()),
                }
                Ok(IsNull::No)
            },
            [0],
            &mut message,
        );
        if bound.is_err() {
            return Err(Error::new(7, "The parameters cannot be sent."));
        }
        frontend::describe(b'P', "", &mut message).map_err(lost)?;
        frontend::execute("", 0, &mut message).map_err(lost)?;
        frontend::sync(&mut message);
        self.send(&message)?;
        self.answers(each)
    }
}

impl Backend for Postgres {
    fn query_each(
        &mut self,
        sql: &str,
        parameters: &[Value],
        each: &mut dyn FnMut(Row),
    ) -> Result<(), Error> {
        self.run(sql, parameters, each).map(|_| ())
    }

    /// The number at the end of the tag: `INSERT 0 2`, `UPDATE 3`, `SELECT 1`.
    fn execute(&mut self, sql: &str, parameters: &[Value]) -> Result<u64, Error> {
        let answer = self.run(sql, parameters, &mut |_| {})?;
        let count = answer
            .tag
            .rsplit(' ')
            .next()
            .and_then(|count| count.parse().ok());
        Ok(count.unwrap_or(0))
    }

    /// `PQexec()`: the simple protocol takes several statements.
    fn batch(&mut self, sql: &str) -> Result<(), Error> {
        if self.broken {
            return Err(lost("the connection is closed"));
        }
        let mut message = BytesMut::new();
        frontend::query(sql, &mut message)
            .map_err(|_| Error::new(7, "The statement contains a NUL character."))?;
        self.send(&message)?;
        self.answers(&mut |_| {}).map(|_| ())
    }

    /// As pdo_pgsql answers `lastInsertId()` without the name of a sequence.
    fn last_insert_id(&mut self) -> Result<i64, Error> {
        let rows = self.query("SELECT LASTVAL()", &[])?;
        Ok(rows
            .first()
            .and_then(|row| row.values().next())
            .map_or(0, Value::as_int))
    }

    fn backslash_escapes(&self) -> bool {
        self.backslashes
    }
}

impl Drop for Postgres {
    fn drop(&mut self) {
        if !self.broken {
            let mut message = BytesMut::new();
            frontend::terminate(&mut message);
            let _ = self.send(&message);
        }
    }
}

/// libpq takes text values as C strings: they end at a NUL character.
fn c_string(text: &str) -> &str {
    text.split('\0').next().unwrap_or_default()
}

/// pdo_pgsql: `bool` becomes a boolean, `int2`, `int4`, `int8` and `oid` integers, `bytea`
/// the bytes behind its hex text, and everything else stays the text of the server.
fn result_value(oid: u32, value: Option<Vec<u8>>) -> Value {
    let Some(bytes) = value else {
        return Value::Null;
    };
    let text = |bytes: Vec<u8>| {
        String::from_utf8(bytes)
            .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned())
    };
    match oid {
        16 => Value::Bool(bytes == b"t"),
        20 | 21 | 23 | 26 => {
            let text = text(bytes);
            text.parse().map_or(Value::Text(text), Value::Int)
        }
        17 => match bytes.strip_prefix(b"\\x") {
            Some(hex) => Value::Blob(
                hex.chunks(2)
                    .filter_map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
                    .collect(),
            ),
            None => Value::Blob(bytes),
        },
        _ => Value::Text(text(bytes)),
    }
}

/// `Doctrine\DBAL\Driver\API\PostgreSQL\ExceptionConverter`
fn kind(sqlstate: &str, message: &str) -> ErrorKind {
    match sqlstate {
        "40001" | "40P01" => ErrorKind::Deadlock,
        "0A000" if message.contains("truncate") => ErrorKind::ForeignKeyConstraintViolation,
        "23502" => ErrorKind::NotNullConstraintViolation,
        "23503" => ErrorKind::ForeignKeyConstraintViolation,
        "23505" => ErrorKind::UniqueConstraintViolation,
        "3D000" => ErrorKind::DatabaseDoesNotExist,
        "42601" => ErrorKind::SyntaxError,
        "42702" => ErrorKind::NonUniqueFieldName,
        "42703" => ErrorKind::InvalidFieldName,
        "42P01" => ErrorKind::TableNotFound,
        "42P07" => ErrorKind::TableExists,
        "08006" => ErrorKind::Connection,
        _ if message.contains("terminating connection")
            || message.contains("server closed the connection") =>
        {
            ErrorKind::ConnectionLost
        }
        _ => ErrorKind::Other,
    }
}

fn refused_by(error: std::io::Error) -> Error {
    refused(format!("the server did not accept the password: {error}"))
}

/// Asks for TLS as `sslmode` says and wraps the connection when the server agrees.
fn encrypted(mut stream: TcpStream, host: &str, tls: &Tls) -> Result<Stream, Error> {
    if tls.mode == TlsMode::Disable {
        return Ok(Stream::Tcp(stream));
    }
    let mut request = BytesMut::new();
    frontend::ssl_request(&mut request);
    let mut answer = [0];
    stream
        .write_all(&request)
        .and_then(|()| stream.read_exact(&mut answer))
        .map_err(|error| refused(format!("the server did not answer: {error}")))?;
    if answer[0] != b'S' {
        return match tls.mode {
            TlsMode::Prefer => Ok(Stream::Tcp(stream)),
            _ => Err(refused("server does not support SSL, but SSL was required")),
        };
    }
    let failed = |error: String| refused(format!("SSL error: {error}"));
    let config = configuration(tls).map_err(failed)?;
    let name = ServerName::try_from(host.to_string()).map_err(|error| failed(error.to_string()))?;
    let connection =
        ClientConnection::new(Arc::new(config), name).map_err(|error| failed(error.to_string()))?;
    let mut stream = StreamOwned::new(connection, stream);
    while stream.conn.is_handshaking() {
        let (read, _) = stream
            .conn
            .complete_io(&mut stream.sock)
            .map_err(|error| failed(error.to_string()))?;
        if read == 0 && stream.conn.is_handshaking() {
            return Err(failed(
                "the connection was closed during the handshake".into(),
            ));
        }
    }
    Ok(Stream::Tls(Box::new(stream)))
}

fn configuration(tls: &Tls) -> Result<ClientConfig, String> {
    let provider = Arc::new(aws_lc_rs::default_provider());
    let builder = ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|error| error.to_string())?;
    let verified = matches!(tls.mode, TlsMode::VerifyCa | TlsMode::VerifyFull);
    let mut roots = RootCertStore::empty();
    if verified {
        let certificates = match &tls.ca {
            Some(file) => CertificateDer::pem_file_iter(file)
                .and_then(Iterator::collect)
                .map_err(|error| {
                    format!(
                        "the certificates in \"{}\" cannot be read: {error}",
                        file.display()
                    )
                })?,
            None => rustls_native_certs::load_native_certs().certs,
        };
        roots.add_parsable_certificates(certificates);
    }
    let builder = if tls.mode == TlsMode::VerifyFull {
        builder.with_root_certificates(roots)
    } else {
        let chain = match verified {
            true => Some(
                WebPkiServerVerifier::builder_with_provider(roots.into(), provider.clone())
                    .build()
                    .map_err(|error| error.to_string())?,
            ),
            false => None,
        };
        let verifier = ReducedVerifier { chain, provider };
        builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(verifier))
    };
    match (&tls.cert, &tls.key) {
        (Some(cert), Some(key)) => {
            let unreadable = |file: &std::path::Path, error| {
                format!("\"{}\" cannot be read: {error}", file.display())
            };
            let chain = CertificateDer::pem_file_iter(cert)
                .and_then(Iterator::collect)
                .map_err(|error| unreadable(cert, error))?;
            let key = PrivateKeyDer::from_pem_file(key).map_err(|error| unreadable(key, error))?;
            builder
                .with_client_auth_cert(chain, key)
                .map_err(|error| error.to_string())
        }
        (None, None) => Ok(builder.with_no_client_auth()),
        _ => Err("sslcert and sslkey belong together".into()),
    }
}

/// `require` and `prefer` check nothing, `verify-ca` the authority but not the name.
#[derive(Debug)]
struct ReducedVerifier {
    chain: Option<Arc<WebPkiServerVerifier>>,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for ReducedVerifier {
    fn verify_server_cert(
        &self,
        certificate: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        use rustls::CertificateError::{NotValidForName, NotValidForNameContext};
        if let Some(chain) = &self.chain {
            match chain.verify_server_cert(certificate, intermediates, name, ocsp, now) {
                Ok(_)
                | Err(rustls::Error::InvalidCertificate(
                    NotValidForName | NotValidForNameContext { .. },
                )) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let algorithms = &self.provider.signature_verification_algorithms;
        crypto::verify_tls12_signature(message, certificate, signature, algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let algorithms = &self.provider.signature_verification_algorithms;
        crypto::verify_tls13_signature(message, certificate, signature, algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}
