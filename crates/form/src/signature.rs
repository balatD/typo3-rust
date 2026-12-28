//! `HashService` with the scopes of `Security\HashScope`: what a form gives to the browser and
//! takes back.

use typo3_authentication::password_hashing::constant_time_eq;
use typo3_authentication::security::{HashAlgo, HashService};
use typo3_extbase::{Error, Extbase, Result};
use typo3_fluid_typo3::php::value_to_string;
use typo3_php::array::ArrayPath;

use crate::class;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scope {
    FormState,
    FormSession,
    ResourcePointer,
    DeleteFile,
}

impl Scope {
    fn prefix(self) -> &'static str {
        match self {
            Scope::FormState => class!("Security\\HashScope::__state"),
            Scope::FormSession => class!("Security\\HashScope::__session"),
            Scope::ResourcePointer => class!("Security\\HashScope::resourcePointer"),
            Scope::DeleteFile => class!("Security\\HashScope::__deleteFile"),
        }
    }

    fn algorithm(self) -> (HashAlgo, usize) {
        match self {
            Scope::FormState | Scope::FormSession => (HashAlgo::Sha3_256, 64),
            Scope::ResourcePointer | Scope::DeleteFile => (HashAlgo::Sha1, 40),
        }
    }
}

pub(crate) fn hash_service(extbase: &Extbase) -> Result<HashService> {
    let variables = extbase.services().configuration_variables();
    let key = variables.at(&["SYS", "encryptionKey"]).map(value_to_string);
    Ok(HashService {
        encryption_key: key.transpose()?.unwrap_or_default(),
    })
}

/// `appendHmac()`.
pub(crate) fn sign(extbase: &Extbase, text: &str, scope: Scope) -> Result<String> {
    let hash = hash_service(extbase)?.hmac(text, scope.prefix(), scope.algorithm().0);
    Ok(format!("{text}{hash}"))
}

/// `validateAndStripHmac()`: the text without its signature.
pub(crate) fn verify<'t>(extbase: &Extbase, signed: &'t str, scope: Scope) -> Result<&'t str> {
    let invalid = |code, message: String| {
        Error::new(
            "TYPO3\\CMS\\Core\\Exception\\Crypto\\InvalidHashStringException",
            code,
            message,
        )
    };
    let (algorithm, length) = scope.algorithm();
    if signed.len() < length {
        return Err(invalid(
            1704454152,
            format!(
                "A hashed string must contain at least {length} characters, the given string was only {} characters long.",
                signed.len()
            ),
        ));
    }
    let service = hash_service(extbase)?;
    signed
        .split_at_checked(signed.len() - length)
        .filter(|(text, signature)| {
            let expected = service.hmac(text, scope.prefix(), algorithm);
            constant_time_eq(expected.as_bytes(), signature.as_bytes())
        })
        .map(|(text, _)| text)
        .ok_or_else(|| {
            invalid(
                1704454157,
                "The given string was not appended with a valid HMAC.".into(),
            )
        })
}
