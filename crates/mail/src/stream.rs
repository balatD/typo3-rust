//! The connections to a mail server: symfony's `SocketStream` with TLS by rustls, and
//! `ProcessStream` for a local command.

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, aws_lc_rs};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::server::ParsedCertificate;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use rustls::{DigitallySignedStruct, SignatureScheme};
use typo3_fluid::Exception;

use crate::Result;

/// More than any reply of a mail server.
pub(crate) const MAX_REPLY: usize = 65536;

pub(crate) fn transport_error(message: impl Into<String>, code: i64) -> Exception {
    let class = "Symfony\\Component\\Mailer\\Exception\\TransportException";
    Exception::new(class, message, code)
}

/// How to connect to a server: the options of the stream context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TlsOptions {
    pub verify_peer: bool,
    pub verify_peer_name: bool,
    /// Another name than the one of the host.
    pub peer_name: Option<String>,
    /// A file with certificates to use instead of those of the system.
    pub authorities: Option<String>,
}

impl Default for TlsOptions {
    fn default() -> Self {
        Self {
            verify_peer: true,
            verify_peer_name: true,
            peer_name: None,
            authorities: None,
        }
    }
}

trait Transfer: Read + Write {
    fn limit(&self, timeout: Duration) -> std::io::Result<()>;
}

impl Transfer for TcpStream {
    fn limit(&self, timeout: Duration) -> std::io::Result<()> {
        self.set_read_timeout(Some(timeout))?;
        self.set_write_timeout(Some(timeout))
    }
}

impl Transfer for UnixStream {
    fn limit(&self, timeout: Duration) -> std::io::Result<()> {
        self.set_read_timeout(Some(timeout))?;
        self.set_write_timeout(Some(timeout))
    }
}

/// A connection that ends at a fixed time, however slowly the other side answers.
struct Limited<T> {
    inner: T,
    deadline: Instant,
}

impl<T: Transfer> Limited<T> {
    fn prepare(&self) -> std::io::Result<()> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(ErrorKind::TimedOut.into());
        }
        match self.inner.limit(left) {
            // macOS refuses it when the other side has closed the connection; nothing waits then.
            Err(error) if error.kind() == ErrorKind::InvalidInput => Ok(()),
            result => result,
        }
    }
}

impl<T: Transfer> Read for Limited<T> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        self.prepare()?;
        self.inner.read(buffer)
    }
}

impl<T: Transfer> Write for Limited<T> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.prepare()?;
        self.inner.write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

enum Channel {
    Plain(Limited<TcpStream>),
    Tls(Box<StreamOwned<ClientConnection, Limited<TcpStream>>>),
    Process(Limited<UnixStream>, Process),
}

/// Is killed when it is dropped before its end.
struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub(crate) struct Connection {
    /// `None` after a failed handshake.
    channel: Option<Channel>,
    /// What the server sent after the last line.
    pending: Vec<u8>,
    ended: bool,
    /// `getReadConnectionDescription()`.
    description: String,
}

/// `getaddrinfo()` has no timeout of its own.
fn resolve(host: &str, port: u16, timeout: Duration) -> std::io::Result<Vec<std::net::SocketAddr>> {
    let host = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(host)
        .to_owned();
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let addresses = (host.as_str(), port).to_socket_addrs();
        let _ = sender.send(addresses.map(Iterator::collect));
    });
    receiver
        .recv_timeout(timeout)
        .unwrap_or_else(|_| Err(ErrorKind::TimedOut.into()))
}

fn connect(host: &str, port: u16, timeout: Duration) -> std::io::Result<TcpStream> {
    let end = Instant::now() + timeout;
    let mut error = ErrorKind::NotFound.into();
    for address in resolve(host, port, timeout)? {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(ErrorKind::TimedOut.into());
        }
        match TcpStream::connect_timeout(&address, left) {
            Ok(stream) => return Ok(stream),
            Err(failure) => error = failure,
        }
    }
    Err(error)
}

impl Connection {
    /// `SocketStream::initialize()`.
    pub fn open(
        host: &str,
        port: u16,
        tls: Option<&TlsOptions>,
        connect_timeout: Duration,
        deadline: Instant,
    ) -> Result<Self> {
        let scheme = if tls.is_some() { "ssl://" } else { "" };
        let description = format!("{scheme}{host}:{port}");
        let failed = |error: String| {
            let message =
                format!("Connection could not be established with host \"{description}\": {error}");
            transport_error(message, 0)
        };
        let stream = connect(host, port, connect_timeout).map_err(|e| failed(e.to_string()))?;
        let stream = Limited {
            inner: stream,
            deadline,
        };
        let channel = match tls {
            Some(options) => handshake(stream, host, options).map_err(failed)?,
            None => Channel::Plain(stream),
        };
        Ok(Self {
            channel: Some(channel),
            pending: Vec::new(),
            ended: false,
            description,
        })
    }

    /// `ProcessStream::initialize()` for a command that is asked and answers.
    pub fn start(command: &str, deadline: Instant) -> Result<Self> {
        let failed =
            |e: std::io::Error| transport_error(format!("Process could not be started: {e}"), 0);
        let (own, other) = UnixStream::pair().map_err(failed)?;
        let input: OwnedFd = other.try_clone().map_err(failed)?.into();
        let output: OwnedFd = other.into();
        let child = shell(command)
            .stdin(input)
            .stdout(output)
            .stderr(Stdio::null())
            .spawn()
            .map_err(failed)?;
        let stream = Limited {
            inner: own,
            deadline,
        };
        Ok(Self {
            channel: Some(Channel::Process(stream, Process(child))),
            pending: Vec::new(),
            ended: false,
            description: format!("process {command}"),
        })
    }

    pub fn is_tls(&self) -> bool {
        matches!(self.channel, Some(Channel::Tls(_)))
    }

    /// `hasPendingData()`.
    pub fn has_pending_data(&self) -> bool {
        !self.pending.is_empty()
    }

    /// `startTLS()`.
    pub fn start_tls(&mut self, host: &str, options: &TlsOptions) -> Result<()> {
        let Some(Channel::Plain(stream)) = self.channel.take() else {
            return Err(transport_error("Unable to connect with STARTTLS.", 0));
        };
        let channel = handshake(stream, host, options).map_err(|error| {
            transport_error(format!("Unable to connect with STARTTLS: {error}"), 0)
        })?;
        self.channel = Some(channel);
        Ok(())
    }

    pub fn write(&mut self, bytes: &[u8]) -> Result<()> {
        let written = match &mut self.channel {
            Some(Channel::Plain(stream)) => stream.write_all(bytes),
            Some(Channel::Tls(stream)) => stream.write_all(bytes).and_then(|()| stream.flush()),
            Some(Channel::Process(stream, _)) => stream.write_all(bytes),
            None => Err(ErrorKind::NotConnected.into()),
        };
        written.map_err(|_| transport_error("Unable to write bytes on the wire.", 0))
    }

    /// `readLine()`; empty at the end, which is an error the first time.
    pub fn read_line(&mut self) -> Result<Vec<u8>> {
        loop {
            if let Some(end) = self.pending.iter().position(|c| *c == b'\n') {
                return Ok(self.pending.drain(..=end).collect());
            }
            if self.ended {
                return Ok(std::mem::take(&mut self.pending));
            }
            if self.pending.len() > MAX_REPLY {
                let message = format!("The reply of \"{}\" is too long.", self.description);
                return Err(transport_error(message, 0));
            }
            let mut buffer = [0; 4096];
            let read = match &mut self.channel {
                Some(Channel::Plain(stream)) => stream.read(&mut buffer),
                Some(Channel::Tls(stream)) => stream.read(&mut buffer),
                Some(Channel::Process(stream, _)) => stream.read(&mut buffer),
                None => Ok(0),
            };
            let problem = match read {
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error)
                    if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
                {
                    "timed out"
                }
                Ok(length) if length > 0 => {
                    self.pending.extend(&buffer[..length]);
                    continue;
                }
                _ => {
                    self.ended = true;
                    if !self.pending.is_empty() {
                        continue;
                    }
                    "has been closed unexpectedly"
                }
            };
            let message = format!("Connection to \"{}\" {problem}.", self.description);
            return Err(transport_error(message, 0));
        }
    }

    /// Leaves at most this time for what follows.
    pub fn hurry(&mut self, time: Duration) {
        let end = Instant::now() + time;
        let deadline = match &mut self.channel {
            Some(Channel::Plain(stream)) => &mut stream.deadline,
            Some(Channel::Tls(stream)) => &mut stream.sock.deadline,
            Some(Channel::Process(stream, _)) => &mut stream.deadline,
            None => return,
        };
        *deadline = end.min(*deadline);
    }

    /// `terminate()`: a process gets the rest of its time to end by itself.
    pub fn close(self) {
        if let Some(Channel::Process(stream, mut process)) = self.channel {
            let deadline = stream.deadline;
            drop(stream);
            wait(&mut process.0, deadline);
        }
    }
}

fn shell(command: &str) -> Command {
    let mut shell = Command::new("/bin/sh");
    shell.arg("-c").arg(command);
    shell
}

/// The exit code; `None` when the process still runs at the deadline or was killed.
fn wait(child: &mut Child, deadline: Instant) -> Option<i32> {
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.code(),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            _ => return None,
        }
    }
}

/// `ProcessStream` for a command that only reads: `initialize()`, `write()` and `terminate()`.
pub(crate) fn pipe(command: &str, input: &[u8], deadline: Instant) -> Result<()> {
    let failed =
        |e: std::io::Error| transport_error(format!("Process could not be started: {e}"), 0);
    let (own_input, child_input) = UnixStream::pair().map_err(failed)?;
    let (own_output, child_output) = UnixStream::pair().map_err(failed)?;
    let (own_errors, child_errors) = UnixStream::pair().map_err(failed)?;
    // The command and with it the other ends of the streams are dropped at the end of the statement.
    let mut process = shell(command)
        .stdin(OwnedFd::from(child_input))
        .stdout(OwnedFd::from(child_output))
        .stderr(OwnedFd::from(child_errors))
        .spawn()
        .map(Process)
        .map_err(failed)?;
    let limited = |inner| Limited { inner, deadline };
    let written = limited(own_input).write_all(input);
    let mut text = Vec::new();
    for stream in [own_output, own_errors] {
        // What is there counts, also when the time is over.
        let _ = limited(stream)
            .take(MAX_REPLY as u64)
            .read_to_end(&mut text);
    }
    let Some(code) = wait(&mut process.0, deadline) else {
        return Err(transport_error("The process did not end in time.", 0));
    };
    if code != 0 {
        let text = String::from_utf8_lossy(&text);
        let message = format!("Process failed with exit code {code}: {text}");
        return Err(transport_error(message, 0));
    }
    written.map_err(|_| transport_error("Unable to write bytes on the wire.", 0))
}

fn handshake(
    stream: Limited<TcpStream>,
    host: &str,
    options: &TlsOptions,
) -> std::result::Result<Channel, String> {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let name = options.peer_name.as_deref().unwrap_or(host);
    let name = ServerName::try_from(name.to_owned()).map_err(|e| e.to_string())?;
    let config = configuration(options)?;
    let connection = ClientConnection::new(Arc::new(config), name).map_err(|e| e.to_string())?;
    let mut stream = StreamOwned::new(connection, stream);
    while stream.conn.is_handshaking() {
        let (read, _) = stream
            .conn
            .complete_io(&mut stream.sock)
            .map_err(|e| e.to_string())?;
        if read == 0 && stream.conn.is_handshaking() {
            return Err("the connection was closed during the handshake".into());
        }
    }
    Ok(Channel::Tls(Box::new(stream)))
}

fn configuration(options: &TlsOptions) -> std::result::Result<ClientConfig, String> {
    let provider = Arc::new(aws_lc_rs::default_provider());
    let builder = ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?;
    let mut roots = RootCertStore::empty();
    if options.verify_peer {
        let certificates = match &options.authorities {
            Some(file) => CertificateDer::pem_file_iter(file)
                .and_then(Iterator::collect)
                .map_err(|e| format!("the certificates in \"{file}\" cannot be read: {e}"))?,
            None => rustls_native_certs::load_native_certs().certs,
        };
        roots.add_parsable_certificates(certificates);
    }
    if options.verify_peer && options.verify_peer_name {
        return Ok(builder.with_root_certificates(roots).with_no_client_auth());
    }
    let chain = if options.verify_peer {
        let verifier = WebPkiServerVerifier::builder_with_provider(roots.into(), provider.clone())
            .build()
            .map_err(|e| e.to_string())?;
        Some(verifier)
    } else {
        None
    };
    let verifier = ReducedVerifier {
        chain,
        name: options.verify_peer_name,
        provider,
    };
    Ok(builder
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_no_client_auth())
}

/// The checks that `verify_peer` and `verify_peer_name` leave.
#[derive(Debug)]
struct ReducedVerifier {
    chain: Option<Arc<WebPkiServerVerifier>>,
    name: bool,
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
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        use rustls::CertificateError::{NotValidForName, NotValidForNameContext};
        if let Some(chain) = &self.chain {
            // The name is what this check looks at last.
            match chain.verify_server_cert(certificate, intermediates, name, ocsp, now) {
                Ok(_)
                | Err(rustls::Error::InvalidCertificate(
                    NotValidForName | NotValidForNameContext { .. },
                )) => {}
                Err(error) => return Err(error),
            }
        }
        if self.name {
            let certificate = ParsedCertificate::try_from(certificate)?;
            rustls::client::verify_server_name(&certificate, name)?;
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        let algorithms = &self.provider.signature_verification_algorithms;
        rustls::crypto::verify_tls12_signature(message, certificate, signature, algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        let algorithms = &self.provider.signature_verification_algorithms;
        rustls::crypto::verify_tls13_signature(message, certificate, signature, algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}
