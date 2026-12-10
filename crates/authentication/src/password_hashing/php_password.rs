//! PHP's `password_verify()`, `password_get_info()`, `password_needs_rehash()` and
//! `password_hash()` for Argon2 (`ext/standard/password.c` with libargon2).

use argon2::{Argon2, Params, Version};
use base64::Engine;
use base64::engine::general_purpose::STANDARD_NO_PAD;

use super::crypt::{constant_time_eq, crypt_verify};
use crate::php::random_bytes;

/// The algorithms PHP registers (`PASSWORD_BCRYPT`, `PASSWORD_ARGON2I`, `PASSWORD_ARGON2ID`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PhpAlgorithm {
    Bcrypt,
    Argon2i,
    Argon2id,
}

/// The `$options` of `password_hash()`/`password_needs_rehash()`.
#[derive(Debug, Clone, Default)]
pub(crate) struct Options {
    pub cost: Option<i64>,
    pub memory_cost: Option<i64>,
    pub time_cost: Option<i64>,
    pub threads: Option<i64>,
}

/// `php_password_algo_extract_ident()`: the text between the first character and the next `$`.
fn extract_ident(hash: &[u8]) -> Option<&[u8]> {
    if hash.len() < 3 {
        return None;
    }
    let rest = &hash[1..];
    let end = rest.iter().position(|&c| c == b'$')?;
    Some(&rest[..end])
}

fn bcrypt_valid(hash: &[u8]) -> bool {
    hash.len() == 60 && hash.starts_with(b"$2y")
}

/// `php_password_algo_identify_ex($hash, NULL)`.
fn identify(hash: &[u8]) -> Option<PhpAlgorithm> {
    match extract_ident(hash)? {
        b"2y" if bcrypt_valid(hash) => Some(PhpAlgorithm::Bcrypt),
        b"argon2i" => Some(PhpAlgorithm::Argon2i),
        b"argon2id" => Some(PhpAlgorithm::Argon2id),
        _ => None,
    }
}

/// `password_get_info($hash)['algo']`.
pub(crate) fn password_get_info_algo(hash: &[u8]) -> Option<PhpAlgorithm> {
    identify(hash)
}

/// `password_verify()`: unknown formats go through `crypt()` like bcrypt.
pub(crate) fn password_verify(password: &[u8], hash: &[u8]) -> bool {
    let algorithm = match extract_ident(hash) {
        Some(b"argon2i") => PhpAlgorithm::Argon2i,
        Some(b"argon2id") => PhpAlgorithm::Argon2id,
        _ => PhpAlgorithm::Bcrypt,
    };
    match algorithm {
        PhpAlgorithm::Bcrypt => crypt_verify(password, hash),
        argon2 => argon2_verify(password, hash, argon2),
    }
}

/// `sscanf()` of a decimal `zend_long` as `%ld` reads it.
fn scan_long(input: &[u8]) -> Option<(i64, &[u8])> {
    let trimmed_start = input
        .iter()
        .position(|c| !c.is_ascii_whitespace())
        .unwrap_or(input.len());
    let input = &input[trimmed_start..];
    let (negative, digits_start) = match input.first() {
        Some(b'-') => (true, 1),
        Some(b'+') => (false, 1),
        _ => (false, 0),
    };
    let digits_end = input[digits_start..]
        .iter()
        .position(|c| !c.is_ascii_digit())
        .map_or(input.len(), |end| digits_start + end);
    if digits_end == digits_start {
        return None;
    }
    let mut value: i64 = 0;
    for &digit in &input[digits_start..digits_end] {
        value = value
            .saturating_mul(10)
            .saturating_add(i64::from(digit - b'0'));
    }
    Some((if negative { -value } else { value }, &input[digits_end..]))
}

/// `password_needs_rehash()`.
pub(crate) fn password_needs_rehash(
    hash: &[u8],
    algorithm: PhpAlgorithm,
    options: &Options,
) -> bool {
    if identify(hash) != Some(algorithm) {
        return true;
    }
    match algorithm {
        PhpAlgorithm::Bcrypt => {
            let mut old_cost = 10;
            if hash[3] == b'$'
                && let Some((cost, _)) = scan_long(&hash[4..])
            {
                old_cost = cost;
            }
            old_cost != options.cost.unwrap_or(10)
        }
        _ => {
            let (mut version, mut memory, mut time, mut threads) = (0x13, 65536, 4, 1);
            if hash.len() >= 11 {
                let rest = hash
                    .strip_prefix(b"$argon2i$")
                    .or_else(|| hash.strip_prefix(b"$argon2id$"));
                if let Some(rest) = rest {
                    let mut targets = [&mut version, &mut memory, &mut time, &mut threads];
                    let literals: [&[u8]; 4] = [b"v=", b"$m=", b",t=", b",p="];
                    let mut input = rest;
                    for (literal, target) in literals.iter().zip(targets.iter_mut()) {
                        let Some(after) = input.strip_prefix(*literal) else {
                            break;
                        };
                        let Some((value, remaining)) = scan_long(after) else {
                            break;
                        };
                        **target = value;
                        input = remaining;
                    }
                }
            }
            version != 0x13
                || memory != options.memory_cost.unwrap_or(65536)
                || time != options.time_cost.unwrap_or(4)
                || threads != options.threads.unwrap_or(1)
        }
    }
}

fn argon2_algorithm(algorithm: PhpAlgorithm) -> argon2::Algorithm {
    match algorithm {
        PhpAlgorithm::Argon2i => argon2::Algorithm::Argon2i,
        _ => argon2::Algorithm::Argon2id,
    }
}

/// The encoded parameters libargon2's `decode_string()` accepts.
struct Decoded {
    version: u32,
    memory: u32,
    time: u32,
    lanes: u32,
    salt: Vec<u8>,
    hash: Vec<u8>,
}

fn decimal_u32(input: &[u8]) -> Option<(u32, &[u8])> {
    let end = input
        .iter()
        .position(|c| !c.is_ascii_digit())
        .unwrap_or(input.len());
    if end == 0 || (end > 1 && input[0] == b'0') {
        return None;
    }
    let value: u64 = std::str::from_utf8(&input[..end]).ok()?.parse().ok()?;
    Some((u32::try_from(value).ok()?, &input[end..]))
}

/// libargon2's `from_base64()`: no padding, unused bits must be zero.
fn from_base64(input: &[u8]) -> Option<(Vec<u8>, &[u8])> {
    let end = input
        .iter()
        .position(|c| !(c.is_ascii_alphanumeric() || *c == b'+' || *c == b'/'))
        .unwrap_or(input.len());
    let decoded = STANDARD_NO_PAD.decode(&input[..end]).ok()?;
    Some((decoded, &input[end..]))
}

fn decode(encoded: &[u8], algorithm: PhpAlgorithm) -> Option<Decoded> {
    let name: &[u8] = match algorithm {
        PhpAlgorithm::Argon2i => b"$argon2i",
        _ => b"$argon2id",
    };
    let mut rest = encoded.strip_prefix(name)?;
    let mut version = 0x10;
    if let Some(after) = rest.strip_prefix(b"$v=") {
        let (value, remaining) = decimal_u32(after)?;
        version = value;
        rest = remaining;
    }
    let (memory, rest) = decimal_u32(rest.strip_prefix(b"$m=")?)?;
    let (time, rest) = decimal_u32(rest.strip_prefix(b",t=")?)?;
    let (lanes, rest) = decimal_u32(rest.strip_prefix(b",p=")?)?;
    let (salt, rest) = from_base64(rest.strip_prefix(b"$")?)?;
    let (hash, rest) = from_base64(rest.strip_prefix(b"$")?)?;
    if !rest.is_empty() {
        return None;
    }
    Some(Decoded {
        version,
        memory,
        time,
        lanes,
        salt,
        hash,
    })
}

/// `php_password_argon2_verify()` (`argon2_verify()`).
fn argon2_verify(password: &[u8], encoded: &[u8], algorithm: PhpAlgorithm) -> bool {
    let Some(decoded) = decode(encoded, algorithm) else {
        return false;
    };
    let version = match decoded.version {
        0x10 => Version::V0x10,
        0x13 => Version::V0x13,
        _ => return false,
    };
    let Ok(params) = Params::new(
        decoded.memory,
        decoded.time,
        decoded.lanes,
        Some(decoded.hash.len()),
    ) else {
        return false;
    };
    let mut output = vec![0u8; decoded.hash.len()];
    if Argon2::new(argon2_algorithm(algorithm), version, params)
        .hash_password_into(password, &decoded.salt, &mut output)
        .is_err()
    {
        return false;
    }
    constant_time_eq(&output, &decoded.hash)
}

/// `password_hash()` for Argon2: 16 random salt bytes, a 32 byte hash.
pub(crate) fn argon2_hash(
    algorithm: PhpAlgorithm,
    password: &[u8],
    options: &Options,
) -> Option<String> {
    let memory = u32::try_from(options.memory_cost.unwrap_or(65536)).ok()?;
    let time = u32::try_from(options.time_cost.unwrap_or(4)).ok()?;
    let threads = u32::try_from(options.threads.unwrap_or(1)).ok()?;
    let params = Params::new(memory, time, threads, Some(32)).ok()?;
    let salt = random_bytes(16);
    let mut output = [0u8; 32];
    Argon2::new(argon2_algorithm(algorithm), Version::V0x13, params)
        .hash_password_into(password, &salt, &mut output)
        .ok()?;
    let name = match algorithm {
        PhpAlgorithm::Argon2i => "argon2i",
        _ => "argon2id",
    };
    Some(format!(
        "${name}$v=19$m={memory},t={time},p={threads}${}${}",
        STANDARD_NO_PAD.encode(salt),
        STANDARD_NO_PAD.encode(output)
    ))
}
