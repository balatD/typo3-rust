//! `TYPO3\CMS\Core\Crypto\PasswordHashing`: the hash classes, PHP's `password_*()` functions
//! they rely on, and `PasswordHashFactory`.

mod crypt;
mod php_password;

use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::php::{base64_decode, base64_encode, bytes_to_int, random_bytes, to_int};
pub use crypt::constant_time_eq;
use crypt::{bf_encode, php_crypt};
use php_password::{
    PhpAlgorithm, argon2_hash, password_get_info_algo, password_needs_rehash, password_verify,
};

const ITOA64: &[u8; 64] = b"./0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

/// One of the hash classes of `$GLOBALS['TYPO3_CONF_VARS']['SYS']['availablePasswordHashAlgorithms']`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Algorithm {
    Argon2i,
    Argon2id,
    Bcrypt,
    Pbkdf2,
    Phpass,
    Blowfish,
    Md5,
}

impl Algorithm {
    const ALL: [Algorithm; 7] = [
        Algorithm::Argon2i,
        Algorithm::Argon2id,
        Algorithm::Bcrypt,
        Algorithm::Pbkdf2,
        Algorithm::Phpass,
        Algorithm::Blowfish,
        Algorithm::Md5,
    ];

    /// The PHP class name.
    pub fn class_name(self) -> &'static str {
        match self {
            Algorithm::Argon2i => "TYPO3\\CMS\\Core\\Crypto\\PasswordHashing\\Argon2iPasswordHash",
            Algorithm::Argon2id => {
                "TYPO3\\CMS\\Core\\Crypto\\PasswordHashing\\Argon2idPasswordHash"
            }
            Algorithm::Bcrypt => "TYPO3\\CMS\\Core\\Crypto\\PasswordHashing\\BcryptPasswordHash",
            Algorithm::Pbkdf2 => "TYPO3\\CMS\\Core\\Crypto\\PasswordHashing\\Pbkdf2PasswordHash",
            Algorithm::Phpass => "TYPO3\\CMS\\Core\\Crypto\\PasswordHashing\\PhpassPasswordHash",
            Algorithm::Blowfish => {
                "TYPO3\\CMS\\Core\\Crypto\\PasswordHashing\\BlowfishPasswordHash"
            }
            Algorithm::Md5 => "TYPO3\\CMS\\Core\\Crypto\\PasswordHashing\\Md5PasswordHash",
        }
    }

    /// The algorithm of a class name (leading backslash and case ignored like PHP's class table).
    pub fn from_class_name(class: &str) -> Option<Self> {
        let class = class.trim_start_matches('\\');
        Self::ALL
            .into_iter()
            .find(|algorithm| algorithm.class_name().eq_ignore_ascii_case(class))
    }
}

/// An instance of a hash class with its options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasswordHash {
    algorithm: Algorithm,
    /// `memory_cost`, `cost` or `hash_count`.
    cost: i64,
    /// Argon2 `time_cost`.
    time_cost: i64,
    /// Argon2 `threads`, only set when given.
    threads: Option<i64>,
}

fn option(options: &Array, name: &str) -> Option<i64> {
    match options.get(&Key::from(name)) {
        None | Some(Value::Null) => None,
        Some(value) => Some(to_int(value)),
    }
}

fn invalid_argument(code: i64, message: &str) -> Error {
    Error::exception("InvalidArgumentException", code, message)
}

impl PasswordHash {
    /// `new <Class>($options)`, validating the options like the constructors.
    pub fn new(algorithm: Algorithm, options: &Array) -> Result<Self, Error> {
        let mut hash = PasswordHash {
            algorithm,
            cost: match algorithm {
                Algorithm::Argon2i | Algorithm::Argon2id => 65536,
                Algorithm::Bcrypt => 12,
                Algorithm::Pbkdf2 => 25000,
                Algorithm::Phpass => 14,
                Algorithm::Blowfish => 7,
                Algorithm::Md5 => 0,
            },
            time_cost: 16,
            threads: None,
        };
        match algorithm {
            Algorithm::Argon2i | Algorithm::Argon2id => {
                if let Some(memory) = option(options, "memory_cost") {
                    if memory < 65536 {
                        return Err(invalid_argument(
                            1533899612,
                            "memory_cost must not be lower than 65536",
                        ));
                    }
                    hash.cost = memory;
                }
                if let Some(time) = option(options, "time_cost") {
                    if time < 4 {
                        return Err(invalid_argument(
                            1533899613,
                            "time_cost must not be lower than 4",
                        ));
                    }
                    hash.time_cost = time;
                }
                if let Some(threads) = option(options, "threads") {
                    if threads < 1 {
                        return Err(invalid_argument(
                            1533899614,
                            "threads must not be lower than 1",
                        ));
                    }
                    hash.threads = Some(threads);
                }
            }
            Algorithm::Bcrypt => {
                if let Some(cost) = option(options, "cost") {
                    if !(10..=31).contains(&cost) {
                        return Err(invalid_argument(
                            1533902002,
                            "cost must not be lower than 10 or higher than 31",
                        ));
                    }
                    hash.cost = cost;
                }
            }
            Algorithm::Pbkdf2 => {
                if let Some(count) = option(options, "hash_count") {
                    if !(1000..=10_000_000).contains(&count) {
                        return Err(invalid_argument(
                            1533903544,
                            "hash_count must not be lower than 1000 or bigger than 10000000",
                        ));
                    }
                    hash.cost = count;
                }
            }
            Algorithm::Phpass => {
                if let Some(count) = option(options, "hash_count") {
                    if !(7..=24).contains(&count) {
                        return Err(invalid_argument(
                            1533940454,
                            "hash_count must not be lower than 7 or bigger than 24",
                        ));
                    }
                    hash.cost = count;
                }
            }
            Algorithm::Blowfish => {
                if let Some(count) = option(options, "hash_count") {
                    if !(4..=17).contains(&count) {
                        return Err(invalid_argument(
                            1533903545,
                            "hash_count must not be lower than 4 or bigger than 17",
                        ));
                    }
                    hash.cost = count;
                }
            }
            Algorithm::Md5 => {}
        }
        Ok(hash)
    }

    pub fn algorithm(&self) -> Algorithm {
        self.algorithm
    }

    /// `isAvailable()`: all algorithms are compiled in.
    pub fn is_available(&self) -> bool {
        true
    }

    fn php_algorithm(&self) -> PhpAlgorithm {
        match self.algorithm {
            Algorithm::Argon2i => PhpAlgorithm::Argon2i,
            Algorithm::Argon2id => PhpAlgorithm::Argon2id,
            _ => PhpAlgorithm::Bcrypt,
        }
    }

    fn php_options(&self) -> php_password::Options {
        match self.algorithm {
            Algorithm::Argon2i | Algorithm::Argon2id => php_password::Options {
                memory_cost: Some(self.cost),
                time_cost: Some(self.time_cost),
                threads: self.threads,
                cost: None,
            },
            _ => php_password::Options {
                cost: Some(self.cost),
                ..Default::default()
            },
        }
    }

    /// `checkPassword()`.
    pub fn check_password(&self, plain: &[u8], hash: &str) -> Result<bool, Error> {
        Ok(match self.algorithm {
            Algorithm::Argon2i | Algorithm::Argon2id => password_verify(plain, hash.as_bytes()),
            Algorithm::Bcrypt => password_verify(bcrypt_plain(plain).as_bytes(), hash.as_bytes()),
            Algorithm::Pbkdf2 => {
                is_valid_salt(hash.as_bytes(), 16, Algorithm::Pbkdf2)
                    && constant_time_eq(
                        self.pbkdf2_hash(plain, Some(hash))?
                            .unwrap_or_default()
                            .as_bytes(),
                        hash.as_bytes(),
                    )
            }
            Algorithm::Phpass => match phpass_crypt(plain, hash.as_bytes())? {
                Some(result) => constant_time_eq(&result, hash.as_bytes()),
                None => false,
            },
            Algorithm::Blowfish => {
                is_valid_salt(hash.as_bytes(), 16, Algorithm::Blowfish)
                    && password_verify(plain, hash.as_bytes())
            }
            Algorithm::Md5 => {
                is_valid_salt(hash.as_bytes(), 6, Algorithm::Md5)
                    && password_verify(plain, hash.as_bytes())
            }
        })
    }

    /// `getHashedPassword()`: `None` for an empty password.
    pub fn hashed_password(&self, password: &[u8]) -> Result<Option<String>, Error> {
        if password.is_empty()
            || (matches!(
                self.algorithm,
                Algorithm::Phpass | Algorithm::Blowfish | Algorithm::Md5
            ) && password == b"0")
        {
            return Ok(None);
        }
        Ok(Some(match self.algorithm {
            Algorithm::Argon2i | Algorithm::Argon2id => argon2_hash(
                self.php_algorithm(),
                password,
                &self.php_options(),
            )
            .ok_or_else(|| {
                Error::exception(
                    "TYPO3\\CMS\\Core\\Crypto\\PasswordHashing\\InvalidPasswordHashException",
                    1526052118,
                    "Cannot generate password, probably invalid options",
                )
            })?,
            Algorithm::Bcrypt => {
                let salt = bf_encode(&random_bytes(16));
                let setting = format!(
                    "$2y${:02}${}",
                    self.cost,
                    String::from_utf8_lossy(&salt[..22])
                );
                bytes_string(php_crypt(
                    bcrypt_plain(password).as_bytes(),
                    setting.as_bytes(),
                ))?
            }
            Algorithm::Pbkdf2 => return self.pbkdf2_hash(password, None),
            Algorithm::Phpass => {
                let salt = itoa64_encode(&random_bytes(6), 6);
                let setting = format!("$P${}{}", ITOA64[self.cost as usize] as char, salt);
                return Ok(phpass_crypt(password, setting.as_bytes())?
                    .map(|bytes| String::from_utf8_lossy(&bytes).into_owned()));
            }
            Algorithm::Blowfish => {
                let salt = itoa64_encode(&random_bytes(16), 16);
                let setting = format!("$2a${:02}${salt}", self.cost);
                bytes_string(php_crypt(password, setting.as_bytes()))?
            }
            Algorithm::Md5 => {
                let salt = itoa64_encode(&random_bytes(6), 6);
                bytes_string(php_crypt(password, format!("$1${salt}$").as_bytes()))?
            }
        }))
    }

    /// `isHashUpdateNeeded()`.
    pub fn is_hash_update_needed(&self, hash: &str) -> Result<bool, Error> {
        let bytes = hash.as_bytes();
        Ok(match self.algorithm {
            Algorithm::Argon2i | Algorithm::Argon2id | Algorithm::Bcrypt => {
                password_needs_rehash(bytes, self.php_algorithm(), &self.php_options())
            }
            Algorithm::Pbkdf2 => {
                if !bytes.starts_with(b"$pbkdf2-sha256$")
                    || !is_valid_salt(bytes, 16, Algorithm::Pbkdf2)
                {
                    return Ok(true);
                }
                pbkdf2_iteration_count(bytes).is_some_and(|count| count < self.cost)
            }
            Algorithm::Phpass => {
                if !bytes.starts_with(b"$P$") || bytes.len() != 34 {
                    return Ok(true);
                }
                phpass_count_log2(bytes)? < self.cost
            }
            Algorithm::Blowfish => {
                blowfish_count_log2(bytes).is_some_and(|count| count < self.cost)
            }
            Algorithm::Md5 => false,
        })
    }

    /// `isValidSaltedPW()`: whether this class handles the hash.
    pub fn is_valid_salted_pw(&self, hash: &str) -> bool {
        let bytes = hash.as_bytes();
        match self.algorithm {
            Algorithm::Argon2i | Algorithm::Argon2id => {
                let prefix: &[u8] = if self.algorithm == Algorithm::Argon2i {
                    b"$argon2i$"
                } else {
                    b"$argon2id$"
                };
                password_get_info_algo(bytes) == Some(self.php_algorithm())
                    && bytes.starts_with(prefix)
            }
            Algorithm::Bcrypt => {
                let cost = bytes_to_int(bytes.get(4..6.min(bytes.len())).unwrap_or(b""));
                password_get_info_algo(bytes) == Some(PhpAlgorithm::Bcrypt)
                    && bytes.starts_with(b"$2y$")
                    && (10..=31).contains(&cost)
            }
            Algorithm::Pbkdf2 => {
                bytes.starts_with(b"$pbkdf2-sha256$") && is_valid_salt(bytes, 16, Algorithm::Pbkdf2)
            }
            Algorithm::Phpass => {
                bytes.starts_with(b"$P$") && is_valid_salt(bytes, 6, Algorithm::Phpass)
            }
            Algorithm::Blowfish => {
                bytes.starts_with(b"$2a$") && is_valid_salt(bytes, 16, Algorithm::Blowfish)
            }
            Algorithm::Md5 => bytes.starts_with(b"$1$") && is_valid_salt(bytes, 6, Algorithm::Md5),
        }
    }

    /// `Pbkdf2PasswordHash::getHashedPasswordInternal()`.
    fn pbkdf2_hash(&self, password: &[u8], stored: Option<&str>) -> Result<Option<String>, Error> {
        if password.is_empty() {
            return Ok(None);
        }
        let (count, salt) = match stored {
            Some(stored)
                if !stored.is_empty()
                    && is_valid_salt(stored.as_bytes(), 16, Algorithm::Pbkdf2) =>
            {
                let Some(count) = pbkdf2_iteration_count(stored.as_bytes()) else {
                    return Err(Error::engine(
                        "TypeError: hash_pbkdf2(): Argument #4 ($iterations) must be of type int, null given",
                    ));
                };
                (count, pbkdf2_stored_salt(stored))
            }
            _ => (self.cost, random_bytes(16)),
        };
        if count <= 0 {
            return Err(Error::engine(
                "ValueError: hash_pbkdf2(): Argument #4 ($iterations) must be greater than 0",
            ));
        }
        let mut hash = [0u8; 32];
        pbkdf2::pbkdf2_hmac::<sha2::Sha256>(password, &salt, count as u32, &mut hash);
        let mut salted = String::from_utf8_lossy(&salt).into_owned();
        if salt.len() == 16 {
            salted = format!("$pbkdf2-sha256${count:02}${}", pbkdf2_base64(&salt));
        }
        Ok(Some(format!("{salted}${}", pbkdf2_base64(&hash))))
    }
}

fn bytes_string(bytes: Option<Vec<u8>>) -> Result<String, Error> {
    bytes
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .ok_or_else(|| {
            Error::exception(
                "TYPO3\\CMS\\Core\\Crypto\\PasswordHashing\\InvalidPasswordHashException",
                1517174114,
                "Cannot generate password, probably invalid options",
            )
        })
}

/// `BcryptPasswordHash::processPlainPassword()`.
fn bcrypt_plain(password: &[u8]) -> String {
    use sha2::Digest;
    base64_encode(&sha2::Sha384::digest(password))
}

/// `base64Encode()` of the Phpass, Blowfish and Md5 classes.
fn itoa64_encode(input: &[u8], count: usize) -> String {
    let mut output = String::new();
    let mut i = 0;
    loop {
        let mut value = u32::from(input[i]);
        i += 1;
        output.push(ITOA64[(value & 63) as usize] as char);
        if i < count {
            value |= u32::from(input[i]) << 8;
        }
        output.push(ITOA64[((value >> 6) & 63) as usize] as char);
        if i >= count {
            break;
        }
        i += 1;
        if i < count {
            value |= u32::from(input[i]) << 16;
        }
        output.push(ITOA64[((value >> 12) & 63) as usize] as char);
        if i >= count {
            break;
        }
        i += 1;
        output.push(ITOA64[((value >> 18) & 63) as usize] as char);
        if i >= count {
            break;
        }
    }
    output
}

/// `Pbkdf2PasswordHash::base64Encode()`.
fn pbkdf2_base64(input: &[u8]) -> String {
    base64_encode(input)
        .replace('+', ".")
        .trim_end_matches([' ', '=', '\r', '\n', '\t', '\0', '\x0B'])
        .to_string()
}

fn pbkdf2_stored_salt(stored: &str) -> Vec<u8> {
    let mut salt = stored;
    if stored.starts_with('$') && stored.starts_with("$pbkdf2-sha256$") {
        let parts: Vec<&str> = stored
            .split('$')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .collect();
        salt = parts.get(2).copied().unwrap_or("");
    }
    base64_decode(&salt.replace('.', "+"))
}

/// `getLengthBase64FromBytes()`.
fn base64_length(bytes: usize) -> usize {
    (bytes * 8).div_ceil(6)
}

/// `isValidSalt()` of the Pbkdf2, Phpass, Blowfish and Md5 classes.
fn is_valid_salt(salt: &[u8], bytes: usize, algorithm: Algorithm) -> bool {
    let required = base64_length(bytes);
    if salt.len() < required {
        return false;
    }
    type Offset = fn(&[u8]) -> usize;
    let (prefix, offset): (&[u8], Offset) = match algorithm {
        Algorithm::Pbkdf2 => (b"$pbkdf2-sha256$", |s| last_dollar(s) + 1),
        Algorithm::Phpass => (b"$P$", |s| last_dollar(s) + 2),
        Algorithm::Blowfish => (b"$2a$", |s| last_dollar(s) + 1),
        _ => (b"$1$", |_| 3),
    };
    let mut valid = false;
    let mut salt = salt;
    if salt.first() == Some(&b'$') {
        if !salt.starts_with(prefix) {
            return false;
        }
        valid = true;
        salt = salt.get(offset(salt)..).unwrap_or(b"");
    }
    if salt.len() >= required && salt[..required].iter().all(|c| ITOA64.contains(c)) {
        valid = true;
    }
    valid
}

fn last_dollar(s: &[u8]) -> usize {
    s.iter().rposition(|&c| c == b'$').unwrap_or(0)
}

/// `Pbkdf2PasswordHash::getIterationCount()`.
fn pbkdf2_iteration_count(setting: &[u8]) -> Option<i64> {
    let setting = setting.get(b"$pbkdf2-sha256$".len()..).unwrap_or(b"");
    let split = setting.iter().position(|&c| c == b'$')?;
    let count = &setting[..split];
    if split <= 8 && typo3_php::php::is_numeric(count).is_some() {
        return Some(bytes_to_int(count));
    }
    None
}

/// `BlowfishPasswordHash::getCountLog2()`.
fn blowfish_count_log2(setting: &[u8]) -> Option<i64> {
    let setting = setting.get(4..).unwrap_or(b"");
    let split = setting.iter().position(|&c| c == b'$')?;
    let count = &setting[..split];
    if split <= 2 && typo3_php::php::is_numeric(count).is_some() {
        return Some(bytes_to_int(count));
    }
    None
}

/// `PhpassPasswordHash::getCountLog2()`; a character outside the alphabet makes PHP's `int`
/// return type fail.
fn phpass_count_log2(setting: &[u8]) -> Result<i64, Error> {
    let Some(&character) = setting.get(3) else {
        return Ok(0);
    };
    ITOA64
        .iter()
        .position(|&c| c == character)
        .map(|position| position as i64)
        .ok_or_else(|| Error::engine("TypeError: TYPO3\\CMS\\Core\\Crypto\\PasswordHashing\\PhpassPasswordHash::getCountLog2(): Return value must be of type int, bool returned"))
}

/// `PhpassPasswordHash::cryptPassword()`.
fn phpass_crypt(password: &[u8], setting: &[u8]) -> Result<Option<Vec<u8>>, Error> {
    use md5::{Digest, Md5};
    let setting = &setting[..setting.len().min(3 + 1 + 8)];
    let count_log2 = phpass_count_log2(setting)?;
    if !(7..=24).contains(&count_log2) {
        return Ok(None);
    }
    let salt = setting
        .get(4..12)
        .unwrap_or(&setting[setting.len().min(4)..]);
    let mut hash: [u8; 16] = Md5::new()
        .chain_update(salt)
        .chain_update(password)
        .finalize()
        .into();
    for _ in 0..(1u32 << count_log2) {
        hash = Md5::new()
            .chain_update(hash)
            .chain_update(password)
            .finalize()
            .into();
    }
    let mut result = setting.to_vec();
    result.extend_from_slice(itoa64_encode(&hash, 16).as_bytes());
    Ok(if result.len() == 34 {
        Some(result)
    } else {
        None
    })
}

/// `PasswordHashFactory` for one configuration (`$GLOBALS['TYPO3_CONF_VARS']`).
pub struct PasswordHashFactory<'a> {
    /// `$GLOBALS['TYPO3_CONF_VARS']['SYS']['availablePasswordHashAlgorithms']`.
    pub available: &'a Value,
    /// `$GLOBALS['TYPO3_CONF_VARS'][$mode]['passwordHashing']` per mode.
    pub frontend: Option<&'a Value>,
    pub backend: Option<&'a Value>,
}

impl PasswordHashFactory<'_> {
    fn registered(&self) -> Result<Vec<String>, Error> {
        match self.available {
            Value::Array(methods) if !methods.is_empty() => {
                Ok(methods.values().map(crate::php::to_string).collect())
            }
            _ => Err(Error::exception(
                "RuntimeException",
                1533948733,
                "No password hash methods configured",
            )),
        }
    }

    fn configuration(&self, mode: &str, code: i64) -> Result<(String, Array), Error> {
        let configuration = match mode {
            "FE" => self.frontend,
            _ => self.backend,
        };
        let configuration = match configuration {
            Some(Value::Array(configuration)) => configuration,
            _ => {
                return Err(Error::exception(
                    "LogicException",
                    code,
                    format!("passwordHashing configuration of {mode} broken"),
                ));
            }
        };
        let class = configuration.get(&Key::from("className"));
        let options = configuration.get(&Key::from("options"));
        match (class, options) {
            (Some(class), Some(Value::Array(options))) if class.to_bool() => {
                Ok((crate::php::to_string(class), options.clone()))
            }
            _ => Err(Error::exception(
                "LogicException",
                code,
                format!("passwordHashing configuration of {mode} broken"),
            )),
        }
    }

    /// `get()`: the first registered class that handles the hash.
    pub fn get(&self, hash: &str, mode: &str) -> Result<PasswordHash, Error> {
        if mode != "FE" && mode != "BE" {
            return Err(invalid_argument(
                1533948312,
                &format!("Mode must be either 'FE' or 'BE', {mode} given."),
            ));
        }
        let registered = self.registered()?;
        let (default_class, default_options) = self.configuration(mode, 1533949053)?;
        for class in registered {
            let algorithm = Algorithm::from_class_name(&class)
                .ok_or_else(|| Error::unsupported(format!("password hash class {class}")))?;
            let options = if class == default_class {
                default_options.clone()
            } else {
                Array::new()
            };
            let instance = PasswordHash::new(algorithm, &options)?;
            if instance.is_available() && instance.is_valid_salted_pw(hash) {
                return Ok(instance);
            }
        }
        Err(Error::exception(
            "TYPO3\\CMS\\Core\\Crypto\\PasswordHashing\\InvalidPasswordHashException",
            1533818591,
            "No implementation found to handle given hash. This happens if the stored hash uses a mechanism not supported by current server. Follow the documentation link to fix this issue.",
        ))
    }

    /// `getDefaultHashInstance()`.
    pub fn default_hash_instance(&self, mode: &str) -> Result<PasswordHash, Error> {
        if mode != "FE" && mode != "BE" {
            return Err(invalid_argument(
                1533820041,
                &format!("Mode must be either 'FE' or 'BE', {mode} given."),
            ));
        }
        let (class, options) = self.configuration(mode, 1533950622)?;
        if !self.registered()?.contains(&class) {
            return Err(Error::exception(
                "TYPO3\\CMS\\Core\\Crypto\\PasswordHashing\\InvalidPasswordHashException",
                1533820194,
                format!("Configured default hash method {class} is not registered"),
            ));
        }
        let algorithm = Algorithm::from_class_name(&class)
            .ok_or_else(|| Error::unsupported(format!("password hash class {class}")))?;
        PasswordHash::new(algorithm, &options)
    }
}
