//! `Core\Authentication\Mfa`: the providers of the core (`TotpProvider` and `RecoveryCodesProvider`),
//! `MfaProviderPropertyManager` with their properties in the field `mfa` of a user, and `Totp`.
//! Providers of extensions are not supported.

use hmac::{Hmac, Mac};
use sha1::Sha1;
use typo3_database::{Row, Value as DbValue};
use typo3_php::{Array, Key, Value};

use crate::password_hashing::constant_time_eq;
use crate::php::{path, random_bytes, to_int, to_string};
use crate::security::HashAlgo;
use crate::user::{field, php_trim};
use crate::{Context, Error};

/// `MAX_ATTEMPTS` of both providers.
const MAX_ATTEMPTS: i64 = 3;
const LABELS: &str = "LLL:EXT:core/Resources/Private/Language/locallang_mfa_provider.xlf:";

/// `MfaRequiredException`.
const REQUIRED_CLASS: &str = "TYPO3\\CMS\\Core\\Authentication\\Mfa\\MfaRequiredException";

/// What a login ends with until the second step is done. It is an error, so that the user counts
/// as signed in nowhere by mistake.
pub(crate) fn required() -> Error {
    Error::exception(REQUIRED_CLASS, 1613687097, "")
}

impl Error {
    /// Whether the user has to pass the second step of the login first.
    pub fn is_mfa_required(&self) -> bool {
        matches!(self, Error::Exception { class, .. } if class == REQUIRED_CLASS)
    }
}

/// A provider with its manifest (`MfaProviderManifest`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    Totp,
    RecoveryCodes,
}

impl Provider {
    /// `MfaProviderRegistry::getProviders()`.
    pub const ALL: [Self; 2] = [Self::Totp, Self::RecoveryCodes];

    pub fn from_identifier(identifier: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|provider| provider.identifier() == identifier)
    }

    pub fn identifier(self) -> &'static str {
        match self {
            Self::Totp => "totp",
            Self::RecoveryCodes => "recovery-codes",
        }
    }

    /// The label `title`, `description` or `setupInstructions`.
    pub fn label(self, name: &str) -> String {
        let prefix = match self {
            Self::Totp => "totp",
            Self::RecoveryCodes => "recoveryCodes",
        };
        format!("{LABELS}{prefix}.{name}")
    }

    pub fn icon_identifier(self) -> &'static str {
        match self {
            Self::Totp => "actions-qrcode",
            Self::RecoveryCodes => "content-text-columns",
        }
    }

    pub fn is_default_provider_allowed(self) -> bool {
        self == Self::Totp
    }

    /// `isActive()`; recovery codes need another active provider.
    pub fn is_active(self, properties: &Properties) -> bool {
        let is_active = properties
            .get(self, "active")
            .is_some_and(|value| value.to_bool());
        match self {
            Self::Totp => {
                let secret = properties.get(self, "secret");
                is_active && secret.is_some_and(|secret| secret.as_str() != Some(""))
            }
            Self::RecoveryCodes => is_active && Self::Totp.is_active(properties),
        }
    }

    /// `isLocked()`: after three wrong codes, or without recovery codes left.
    pub fn is_locked(self, properties: &Properties) -> bool {
        properties.has_entry(self)
            && (properties.attempts(self) >= MAX_ATTEMPTS
                || (self == Self::RecoveryCodes && properties.recovery_codes().is_empty()))
    }

    /// `getActiveProviders()`.
    pub fn active(properties: &Properties) -> Vec<Self> {
        Self::ALL
            .into_iter()
            .filter(|provider| provider.is_active(properties))
            .collect()
    }

    /// `getFirstAuthenticationAwareProvider()`: the one the user prefers or the first active one.
    pub fn first_authentication_aware(properties: &Properties, uc: &Array) -> Option<Self> {
        let active = Self::active(properties);
        let preferred = path(uc, &["mfa", "defaultProvider"]).map(to_string);
        let preferred = preferred.and_then(|preferred| Self::from_identifier(&preferred));
        preferred
            .filter(|provider| active.contains(provider))
            .or_else(|| active.first().copied())
    }
}

/// The properties of all providers of a user.
#[derive(Debug, Clone, Default)]
pub struct Properties(Array);

impl Properties {
    pub fn of(user: &Array) -> Self {
        let json = field(user, "mfa").map(to_string).unwrap_or_default();
        Self::from_json(&json)
    }

    pub fn from_json(json: &str) -> Self {
        let decoded = serde_json::from_str(json).unwrap_or(serde_json::Value::Null);
        match crate::security::json_to_php(&decoded) {
            Value::Array(properties) => Self(properties),
            _ => Self::default(),
        }
    }

    /// `hasProviderEntry()`.
    pub fn has_entry(&self, provider: Provider) -> bool {
        let entry = self.0.get(&Key::from(provider.identifier()));
        entry.is_some_and(|entry| !entry.is_null())
    }

    /// `getProperty()`.
    pub fn get(&self, provider: Provider, name: &str) -> Option<&Value> {
        path(&self.0, &[provider.identifier(), name]).filter(|value| !value.is_null())
    }

    fn attempts(&self, provider: Provider) -> i64 {
        self.get(provider, "attempts").map_or(0, to_int)
    }

    /// The hashes of the codes that are left.
    pub fn recovery_codes(&self) -> Array {
        match self.get(Provider::RecoveryCodes, "codes") {
            None => Array::new(),
            Some(Value::Array(codes)) => codes.clone(),
            Some(code) => [code.clone()].into_iter().collect(),
        }
    }
}

/// The parameters of a request the providers read.
#[derive(Clone, Copy)]
pub struct Submission<'r> {
    pub query: &'r Array,
    pub body: Option<&'r Array>,
}

impl Submission<'_> {
    fn submitted(&self, name: &str) -> String {
        let value = self.body.and_then(|body| body.get(&Key::from(name)));
        value.map(to_string).unwrap_or_default()
    }

    /// `getTotp()` or `getRecoveryCode()`.
    fn code(&self, provider: Provider) -> String {
        let name = match provider {
            Provider::Totp => "totp",
            Provider::RecoveryCodes => "rc",
        };
        let in_url = self.query.get(&Key::from(name)).filter(|v| !v.is_null());
        php_trim(&in_url.map_or_else(|| self.submitted(name), to_string))
    }

    /// `canProcess()`.
    pub fn has_code(&self, provider: Provider) -> bool {
        !self.code(provider).is_empty()
    }
}

/// What the setup form of a provider shows; the checksum keeps the user from sending other values.
pub enum Setup {
    Totp { secret: String, url: String },
    RecoveryCodes(Vec<String>),
}

/// The outcome of a change with the recovery codes to show, which are not stored readable.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Change {
    pub is_done: bool,
    pub new_codes: Vec<String>,
}

impl From<bool> for Change {
    fn from(is_done: bool) -> Self {
        Self {
            is_done,
            new_codes: Vec::new(),
        }
    }
}

/// The providers of one user of `be_users` or `fe_users`.
pub struct UserProviders<'u, 'a> {
    pub ctx: &'u Context<'a>,
    /// `$user->user`, which gets every change, too.
    pub user: &'u mut Array,
    pub table: &'static str,
}

impl UserProviders<'_, '_> {
    pub fn properties(&self) -> Properties {
        Properties::of(self.user)
    }

    /// `$user->loginType`.
    fn login_type(&self) -> &'static str {
        if self.table == "fe_users" { "FE" } else { "BE" }
    }

    /// `updateProperties()` or, for a new entry, `createProviderEntry()`.
    fn write(&mut self, provider: Provider, values: Vec<(&str, Value)>) -> Result<(), Error> {
        let mut properties = self.properties();
        let is_new = !properties.has_entry(provider);
        let key = Key::from(provider.identifier());
        let mut entry = match properties.0.get(&key) {
            Some(Value::Array(entry)) => entry.clone(),
            _ => Array::new(),
        };
        for (name, value) in values {
            entry.insert(name, value);
        }
        if is_new {
            entry.insert("created", self.ctx.exec_time);
        }
        entry.insert("updated", self.ctx.exec_time);
        properties.0.insert(key, entry);
        self.store(properties)
    }

    /// `storeProperties()`.
    fn store(&mut self, properties: Properties) -> Result<(), Error> {
        let json = typo3_php::format::json_encode(&Value::Array(properties.0), 0)
            .ok_or_else(|| Error::exception("JsonException", 0, "the MFA properties"))?;
        let uid = field(self.user, "uid").map(to_int).unwrap_or(0);
        self.user.insert("mfa", Value::String(json.clone()));
        let values: Row = [("mfa".to_owned(), DbValue::Blob(json))].into();
        let user = [("uid", DbValue::Int(uid))];
        self.ctx.database.update(self.table, &values, &user)
    }

    /// `verify()`: a wrong code counts as an attempt, a recovery code is used up.
    pub fn verify(&mut self, provider: Provider, request: Submission<'_>) -> Result<bool, Error> {
        let properties = self.properties();
        if !provider.is_active(&properties) || provider.is_locked(&properties) {
            return Ok(false);
        }
        let code = request.code(provider);
        let mut codes = properties.recovery_codes();
        let is_valid = match provider {
            Provider::Totp => {
                let secret = properties.get(provider, "secret").map(to_string);
                Totp::new(&secret.unwrap_or_default()).verify(&code, self.ctx.exec_time)?
            }
            Provider::RecoveryCodes => self.take_recovery_code(&code, &mut codes)?,
        };
        if !is_valid {
            let attempts = properties.attempts(provider) + 1;
            self.write(provider, vec![("attempts", attempts.into())])?;
            return Ok(false);
        }
        let mut values = vec![
            ("attempts", 0.into()),
            ("lastUsed", self.ctx.exec_time.into()),
        ];
        if provider == Provider::RecoveryCodes {
            values.insert(0, ("codes", codes.into()));
        }
        self.write(provider, values)?;
        Ok(true)
    }

    /// `RecoveryCodes::verifyRecoveryCode()`: the matching code is removed.
    fn take_recovery_code(&self, code: &str, codes: &mut Array) -> Result<bool, Error> {
        let Some(first) = codes.values().next() else {
            return Ok(false);
        };
        let factory = self.ctx.password_hash_factory();
        let instance = factory.get(&to_string(first), self.login_type())?;
        for (key, hash) in codes.clone().iter() {
            if instance.check_password(code.as_bytes(), &to_string(hash))? {
                codes.remove(key);
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// What `handleRequest()` generates for `MfaViewType::SETUP`; `None` for recovery codes
    /// without another active provider.
    pub fn setup(&self, provider: Provider) -> Option<Setup> {
        let user = |name: &str| field(self.user, name).map(to_string).unwrap_or_default();
        match provider {
            Provider::Totp => {
                let secret = generate_secret(&format!("{}{}", user("uid"), user("username")));
                let issuer = path(self.ctx.system, &["sitename"]).map(to_string);
                let account = match user("email") {
                    email if email.is_empty() || email == "0" => user("username"),
                    email => email,
                };
                let issuer = issuer.unwrap_or_else(|| "TYPO3".into());
                let url = Totp::new(&secret).auth_url(&issuer, &account);
                Some(Setup::Totp { secret, url })
            }
            Provider::RecoveryCodes => Provider::Totp
                .is_active(&self.properties())
                .then(|| Setup::RecoveryCodes(generate_recovery_codes())),
        }
    }

    /// The checksum of what [`UserProviders::setup`] generated.
    pub fn checksum(&self, setup: &Setup) -> String {
        match setup {
            Setup::Totp { secret, .. } => self.secret_checksum(secret),
            Setup::RecoveryCodes(codes) => self.codes_checksum(codes),
        }
    }

    fn secret_checksum(&self, secret: &str) -> String {
        let hash = self.ctx.hash;
        hash.hmac(secret, "totp-setup", HashAlgo::Sha3_256)
    }

    fn codes_checksum(&self, codes: &[String]) -> String {
        let codes: Array = codes
            .iter()
            .map(|code| Value::from(code.as_str()))
            .collect();
        let json = typo3_php::format::json_encode(&Value::Array(codes), 0).unwrap_or_default();
        let json = String::from_utf8_lossy(&json);
        let hash = self.ctx.hash;
        hash.hmac(&json, "recovery-codes-setup", HashAlgo::Sha3_256)
    }

    /// `activate()` with what the setup form showed, for TOTP also with a valid code.
    pub fn activate(&mut self, provider: Provider, request: Submission<'_>) -> Result<bool, Error> {
        let properties = self.properties();
        if provider.is_active(&properties) {
            return Ok(false);
        }
        let checksum = request.submitted("checksum");
        let is_signed =
            |expected: String| constant_time_eq(expected.as_bytes(), checksum.as_bytes());
        let (name, value) = match provider {
            Provider::Totp => {
                let secret = request.submitted("secret");
                let code = request.code(provider);
                if code.is_empty()
                    || secret.is_empty()
                    || !is_signed(self.secret_checksum(&secret))
                    || !Totp::new(&secret).verify(&code, self.ctx.exec_time)?
                {
                    return Ok(false);
                }
                ("secret", secret.into())
            }
            Provider::RecoveryCodes => {
                let codes = request.submitted("recoveryCodes");
                let codes: Vec<String> = codes.split('\n').map(php_trim).collect();
                if !Provider::Totp.is_active(&properties) || !is_signed(self.codes_checksum(&codes))
                {
                    return Ok(false);
                }
                ("codes", self.hashed_codes(&codes)?)
            }
        };
        let mut values = vec![(name, value), ("active", true.into())];
        let custom_name = request.submitted("name");
        if !custom_name.is_empty() {
            values.push(("name", custom_name.into()));
        }
        self.write(provider, values)?;
        Ok(true)
    }

    fn hashed_codes(&self, codes: &[String]) -> Result<Value, Error> {
        let factory = self.ctx.password_hash_factory();
        let instance = factory.default_hash_instance(self.login_type())?;
        let mut hashes = Array::new();
        for code in codes {
            let hash = instance.hashed_password(code.as_bytes())?;
            hashes.push(hash.ok_or_else(|| Error::unsupported("a code that cannot be hashed"))?);
        }
        Ok(hashes.into())
    }

    /// `deactivate()`: removes everything about the provider.
    pub fn deactivate(&mut self, provider: Provider) -> Result<bool, Error> {
        let mut properties = self.properties();
        let is_active = match provider {
            Provider::Totp => provider.is_active(&properties),
            // Also when the other provider is gone already
            Provider::RecoveryCodes => properties
                .get(provider, "active")
                .is_some_and(|active| active.to_bool()),
        };
        if is_active {
            properties.0.remove(&Key::from(provider.identifier()));
            self.store(properties)?;
        }
        Ok(is_active)
    }

    /// `unlock()`: new attempts, and new recovery codes when none is left.
    pub fn unlock(&mut self, provider: Provider) -> Result<Change, Error> {
        let properties = self.properties();
        if !provider.is_active(&properties) || !provider.is_locked(&properties) {
            return Ok(false.into());
        }
        if provider == Provider::Totp || properties.attempts(provider) != 0 {
            self.write(provider, vec![("attempts", 0.into())])?;
        }
        if provider == Provider::RecoveryCodes && properties.recovery_codes().is_empty() {
            return self.renew_codes();
        }
        Ok(true.into())
    }

    /// `update()`: the name of the provider, new recovery codes on request.
    pub fn update(&mut self, provider: Provider, request: Submission<'_>) -> Result<Change, Error> {
        let properties = self.properties();
        if !provider.is_active(&properties) || provider.is_locked(&properties) {
            return Ok(false.into());
        }
        let name = request.submitted("name");
        if !name.is_empty() {
            self.write(provider, vec![("name", name.into())])?;
        }
        let body = request.body;
        let renew = body.and_then(|body| body.get(&Key::from("regenerateCodes")));
        if provider == Provider::RecoveryCodes && renew.is_some_and(Value::to_bool) {
            return self.renew_codes();
        }
        Ok(true.into())
    }

    fn renew_codes(&mut self) -> Result<Change, Error> {
        let new_codes = generate_recovery_codes();
        let hashes = self.hashed_codes(&new_codes)?;
        self.write(Provider::RecoveryCodes, vec![("codes", hashes)])?;
        Ok(Change {
            is_done: true,
            new_codes,
        })
    }
}

/// `generatePlainRecoveryCodes()`: eight different codes of eight digits.
fn generate_recovery_codes() -> Vec<String> {
    let mut codes: Vec<String> = Vec::new();
    while codes.len() < 8 {
        // Bytes from 250 on would make some digits more likely.
        let digits = random_bytes(64).into_iter().filter(|byte| *byte < 250);
        let code: String = digits
            .take(8)
            .map(|byte| char::from(b'0' + byte % 10))
            .collect();
        if code.len() == 8 && !codes.contains(&code) {
            codes.push(code);
        }
    }
    codes
}

/// `Totp::generateEncodedSecret()`: 160 random bits in Base32.
fn generate_secret(factors: &str) -> String {
    let mut mac = Hmac::<Sha1>::new_from_slice(&random_bytes(20)).expect("any key length");
    mac.update(factors.as_bytes());
    base32_encode(&mac.finalize().into_bytes())
}

const BASE32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// `Base32::encode()` of 20 bytes, which needs no padding.
fn base32_encode(bytes: &[u8]) -> String {
    let mut text = String::new();
    let (mut bits, mut buffer) = (0, 0u32);
    for byte in bytes {
        buffer = buffer << 8 | u32::from(*byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            text.push(BASE32[(buffer >> bits & 31) as usize].into());
        }
    }
    text
}

/// `Base32::decode()`, which refuses everything that is not canonical.
fn base32_decode(text: &str) -> Result<Vec<u8>, Error> {
    let error = |message: String| {
        Error::exception("InvalidArgumentException", 0, format!("Base32: {message}"))
    };
    if !text.len().is_multiple_of(8) {
        return Err(error("input length must be a multiple of 8.".into()));
    }
    let data = text.trim_end_matches('=');
    if ![0, 1, 3, 4, 6].contains(&(text.len() - data.len())) {
        return Err(error("invalid padding.".into()));
    }
    let mut bytes = Vec::new();
    let (mut bits, mut buffer) = (0, 0u32);
    for (offset, byte) in data.bytes().enumerate() {
        let Some(value) = BASE32.iter().position(|c| *c == byte) else {
            let character = char::from(byte);
            return Err(error(format!(
                "invalid character \"{character}\" at offset {offset}."
            )));
        };
        buffer = buffer << 5 | value as u32;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            bytes.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    if buffer != 0 {
        return Err(error("non-zero trailing bits.".into()));
    }
    Ok(bytes)
}

/// `Totp` with SHA-1, six digits and 30 seconds.
pub struct Totp<'s> {
    secret: &'s str,
}

const STEP: i64 = 30;

impl<'s> Totp<'s> {
    pub fn new(secret: &'s str) -> Self {
        Self { secret }
    }

    /// `generateTotp()`.
    pub fn code(&self, counter: i64) -> Result<String, Error> {
        let secret = base32_decode(self.secret)?;
        let mut mac = Hmac::<Sha1>::new_from_slice(&secret).expect("any key length");
        mac.update(&counter.to_be_bytes());
        let hash = mac.finalize().into_bytes();
        let offset = usize::from(hash[19] & 15);
        let bits = [0, 1, 2, 3].map(|i| hash[offset + i]);
        let number = (u32::from_be_bytes(bits) & 0x7fff_ffff) % 1_000_000;
        Ok(format!("{number:06}"))
    }

    /// `verifyTotp($totp, 2)`: the code of now, of the period before and of the next one. As
    /// upstream, a code that was used already is valid again.
    pub fn verify(&self, code: &str, now: i64) -> Result<bool, Error> {
        for time in [now, now + STEP, now - STEP] {
            let expected = self.code(time.div_euclid(STEP))?;
            if constant_time_eq(expected.as_bytes(), code.as_bytes()) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// `getTotpAuthUrl()`.
    pub fn auth_url(&self, issuer: &str, account: &str) -> String {
        let label = if account.is_empty() {
            issuer.to_owned()
        } else {
            format!("{issuer}:{account}")
        };
        let encode = crate::php::rawurlencode;
        format!(
            "otpauth://totp/{}?secret={}&issuer={}",
            encode(&label),
            encode(self.secret),
            encode(issuer)
        )
    }
}
