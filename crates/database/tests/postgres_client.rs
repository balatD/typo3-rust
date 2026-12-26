//! The PostgreSQL client against servers that misbehave: nothing here needs a database.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use typo3_database::{Connection, ConnectionParameters, ErrorKind};

/// A server on a local port that answers the startup message with `answer`.
fn server(answer: impl FnOnce(&mut TcpStream) + Send + 'static) -> ConnectionParameters {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut startup = [0; 512];
        let _ = stream.read(&mut startup);
        answer(&mut stream);
        // keep the connection until the client gives up
        let _ = stream.read(&mut startup);
    });
    let url = format!("postgres://user:secret-password@127.0.0.1:{port}/db?sslmode=disable");
    let mut parameters = ConnectionParameters::from_url(&url).unwrap();
    parameters.connect_timeout = Duration::from_secs(2);
    parameters
}

fn message(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut message = vec![tag];
    message.extend(((body.len() + 4) as u32).to_be_bytes());
    message.extend(body);
    message
}

fn failure(parameters: &ConnectionParameters) -> typo3_database::Error {
    match Connection::connect(parameters) {
        Ok(_) => panic!("connected"),
        Err(error) => error,
    }
}

#[test]
fn gives_up_on_a_server_that_does_not_answer() {
    let parameters = server(|_| {});
    let start = Instant::now();
    let error = failure(&parameters);
    assert!(
        start.elapsed() < Duration::from_secs(10),
        "{:?}",
        start.elapsed()
    );
    assert!(
        matches!(
            error.kind,
            ErrorKind::Connection | ErrorKind::ConnectionLost
        ),
        "{error:?}"
    );
}

#[test]
fn refuses_answers_that_are_no_messages() {
    for garbage in [
        b"HTTP/1.1 400 Bad Request\r\n\r\n".to_vec(),
        vec![0; 64],
        // a message that claims 2 GiB
        vec![b'R', 0x7f, 0xff, 0xff, 0xff, 0, 0, 0, 0],
        // a negative length
        vec![b'R', 0xff, 0xff, 0xff, 0xff],
        // an authentication request that is cut off
        message(b'R', &[0, 0]),
        // a data row before anything was asked
        message(b'D', &[0, 5, 0, 0, 0, 100]),
        // an error without fields, and one that is not text
        message(b'E', &[]),
        message(b'E', &[b'M', 0xff, 0xfe, 0, 0]),
    ] {
        let sent = garbage.clone();
        let parameters = server(move |stream| {
            let _ = stream.write_all(&sent);
        });
        let start = Instant::now();
        let error = failure(&parameters);
        // at once, not when the time for the login is over
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "{garbage:?}: {error:?}"
        );
        assert!(
            !format!("{error:?}").contains("secret-password"),
            "{garbage:?}"
        );
    }
}

/// An address of this machine that is not the local one, when it has a network.
fn network_address() -> Option<std::net::IpAddr> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    let address = socket.local_addr().ok()?.ip();
    (!address.is_loopback() && !address.is_unspecified()).then_some(address)
}

#[test]
fn sends_the_password_in_clear_text_only_where_nobody_reads_along() {
    let request = message(b'R', &[0, 0, 0, 3]);
    // To the local address the password is sent, as the server asks.
    let asked = request.clone();
    let parameters = server(move |stream| {
        let _ = stream.write_all(&asked);
        let mut answer = [0; 64];
        let read = stream.read(&mut answer).unwrap_or(0);
        assert_eq!((answer[0], read > 5), (b'p', true));
    });
    let error = failure(&parameters);
    assert!(!error.message.contains("secret-password"));

    // To another address without TLS it is not.
    let Some(address) = network_address() else {
        return;
    };
    let listener = TcpListener::bind((address, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let received = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut startup = [0; 512];
        let _ = stream.read(&mut startup);
        let _ = stream.write_all(&request);
        let mut answer = Vec::new();
        let _ = stream.read_to_end(&mut answer);
        answer
    });
    let url = format!("postgres://user:secret-password@{address}:{port}/db?sslmode=disable");
    let error = failure(&ConnectionParameters::from_url(&url).unwrap());
    assert_eq!(error.kind, ErrorKind::Connection);
    assert!(error.message.contains("clear text"), "{error:?}");
    // only the message that ends the connection
    assert_eq!(received.join().unwrap(), [b'X', 0, 0, 0, 4]);
}

#[test]
fn accepts_no_login_without_the_proof_of_the_server() {
    // SCRAM is offered, and then the server claims success without its signature.
    let parameters = server(|stream| {
        let mut mechanisms = vec![0, 0, 0, 10];
        mechanisms.extend(b"SCRAM-SHA-256\0\0");
        let _ = stream.write_all(&message(b'R', &mechanisms));
        let mut answer = [0; 256];
        let _ = stream.read(&mut answer);
        let mut ok = message(b'R', &[0, 0, 0, 0]);
        ok.extend(message(b'Z', b"I"));
        let _ = stream.write_all(&ok);
    });
    let error = failure(&parameters);
    assert_eq!(error.kind, ErrorKind::Connection, "{error:?}");
}
