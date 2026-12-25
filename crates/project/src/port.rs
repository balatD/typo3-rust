//! Ports on 127.0.0.1.

use std::net::{TcpListener, TcpStream};
use std::process::Command;

use crate::Error;

/// The first port the tool tries.
pub const FIRST: u16 = 8080;

/// Whether nothing answers at the port. Binding alone is not enough, as macOS allows it next to a
/// program that listens on all addresses.
pub fn is_free(port: u16) -> bool {
    TcpStream::connect(("127.0.0.1", port)).is_err()
        && TcpListener::bind(("127.0.0.1", port)).is_ok()
}

/// The next free port that is not in `reserved`.
pub fn next_free(from: u16, reserved: &[u16]) -> Option<u16> {
    (from..=u16::MAX).find(|port| !reserved.contains(port) && is_free(*port))
}

/// The program that listens on the port, if `lsof` knows it: "node (process 71)".
fn program(port: u16) -> Option<String> {
    let output = Command::new("lsof")
        .args(["-nP", &format!("-iTCP:{port}"), "-sTCP:LISTEN", "-Fpc"])
        .output()
        .ok()?;
    let output = String::from_utf8_lossy(&output.stdout).into_owned();
    let field = |name: char| output.lines().find_map(|line| line.strip_prefix(name));
    Some(format!("{} (process {})", field('c')?, field('p')?))
}

/// An error if the port is taken, which says by whom. `command` is what takes another port.
pub fn require_free(port: u16, command: &str) -> Result<(), Error> {
    if is_free(port) {
        return Ok(());
    }
    let message = match program(port) {
        Some(program) => format!("Port {port} is used by `{program}`."),
        None => format!("Port {port} is used by another program."),
    };
    let next = next_free(port, &[]).map_or_else(
        || "Stop it.".to_string(),
        |free| format!("Stop it, or take a free port: `{command} --port {free}`"),
    );
    Err(Error::new(message).next(next))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_taken_port_is_named_and_the_next_one_is_free() {
        for address in ["127.0.0.1:0", "0.0.0.0:0"] {
            let listener = TcpListener::bind(address).unwrap();
            let port = listener.local_addr().unwrap().port();
            assert!(!is_free(port), "{address}");
            let error = require_free(port, "typo3-rust dev").unwrap_err();
            assert!(
                error
                    .message
                    .starts_with(&format!("Port {port} is used by"))
            );
            let next = next_free(port, &[]).unwrap();
            assert!(next > port);
            assert!(error.next.unwrap().contains("typo3-rust dev --port "));
            assert!(next_free(port, &[next]).unwrap() > next);
        }
    }
}
