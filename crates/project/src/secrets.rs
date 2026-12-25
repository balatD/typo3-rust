//! Which settings are secrets, by their names. Every command and tool that shows settings asks here.

pub const HIDDEN: &str = "(not shown)";

/// Whether a key names a secret, such as "apiKey" or "smtp_password".
pub fn is_secret(name: &str) -> bool {
    let name = name.to_ascii_lowercase().replace(['_', '-', '.', ' '], "");
    let parts = [
        "password",
        "passwd",
        "passphrase",
        "secret",
        "token",
        "credential",
        "apikey",
        "privatekey",
        "accesskey",
        "encryptionkey",
        "licensekey",
        "authkey",
        "dsn",
        "salt",
        "smtpuser",
        "bearer",
    ];
    let is_policy = name == "passwordpolicy";
    let is_short = ["pw", "pass", "pwd", "pin"].contains(&&*name);
    is_short || (!is_policy && parts.iter().any(|part| name.contains(part)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_secrets() {
        for name in [
            "encryptionKey",
            "password",
            "transport_smtp_password",
            "apiKey",
            "API_KEY",
            "client_secret",
            "accessToken",
            "pin",
            "transport_dsn",
            "smtp_user",
        ] {
            assert!(is_secret(name), "{name}");
        }
        for name in [
            "title",
            "sorting",
            "passage",
            "monkey",
            "spinner",
            "passwordPolicy",
        ] {
            assert!(!is_secret(name), "{name}");
        }
    }
}
