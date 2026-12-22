//! `Crypto\HashService` with SHA3-256, as the signed fields of Extbase forms use it.

use typo3_authentication::password_hashing::constant_time_eq;
use typo3_authentication::security::{HashAlgo, HashService};
use typo3_php::array::ArrayPath;

use crate::configuration::text;
use crate::{Error, Extbase, Result};

const LENGTH: usize = 64;

/// `HashScope::prefix()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HashScope {
    ReferringRequest,
    ReferringArguments,
}

impl HashScope {
    fn prefix(self) -> &'static str {
        match self {
            HashScope::ReferringRequest => "TYPO3\\CMS\\Extbase\\Security\\HashScope::@request",
            HashScope::ReferringArguments => "TYPO3\\CMS\\Extbase\\Security\\HashScope::arguments",
        }
    }
}

fn hmac(extbase: &Extbase, value: &str, scope: HashScope) -> String {
    let variables = extbase.services().configuration_variables();
    HashService {
        encryption_key: text(variables.at(&["SYS", "encryptionKey"])),
    }
    .hmac(value, scope.prefix(), HashAlgo::Sha3_256)
}

/// `appendHmac()`.
pub(crate) fn append_hmac(extbase: &Extbase, value: &str, scope: HashScope) -> String {
    format!("{value}{}", hmac(extbase, value, scope))
}

/// `validateAndStripHmac()`.
pub(crate) fn validate_and_strip_hmac<'a>(
    extbase: &Extbase,
    value: &'a str,
    scope: HashScope,
) -> Result<&'a str> {
    let invalid = |code, message: String| {
        Error::new(
            "TYPO3\\CMS\\Core\\Exception\\Crypto\\InvalidHashStringException",
            code,
            message,
        )
    };
    if value.len() < LENGTH {
        return Err(invalid(
            1704454152,
            format!(
                "A hashed string must contain at least {LENGTH} characters, the given string was only {} characters long.",
                value.len()
            ),
        ));
    }
    value
        .split_at_checked(value.len() - LENGTH)
        .filter(|(plain, signature)| {
            constant_time_eq(hmac(extbase, plain, scope).as_bytes(), signature.as_bytes())
        })
        .map(|(plain, _)| plain)
        .ok_or_else(|| {
            invalid(
                1704454157,
                "The given string was not appended with a valid HMAC.".into(),
            )
        })
}
