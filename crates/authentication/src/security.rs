//! `TYPO3\CMS\Core\Security` and `Crypto\HashService`: HMACs, the hash-signed JWTs of
//! firebase/php-jwt as `JwtTrait` uses them, nonces, the nonce pool and request tokens.

use hmac::{Hmac, Mac};
use indexmap::IndexMap;
use md5::{Digest, Md5};
use sha1::Sha1;
use sha2::Sha256;
use sha3::Sha3_256;
use typo3_php::format::{JSON_UNESCAPED_SLASHES, json_encode};
use typo3_php::{Array, Key, Value};

use crate::php::{base64url_decode, base64url_encode, random_bytes};

/// `HashAlgo`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HashAlgo {
    Sha1,
    Sha3_256,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `hash_hmac()` of the algorithms in use.
pub fn hash_hmac(algo: HashAlgo, data: &[u8], key: &[u8]) -> String {
    match algo {
        HashAlgo::Sha1 => {
            let mut mac = Hmac::<Sha1>::new_from_slice(key).expect("any key length");
            mac.update(data);
            hex(&mac.finalize().into_bytes())
        }
        HashAlgo::Sha3_256 => {
            let mut mac = Hmac::<Sha3_256>::new_from_slice(key).expect("any key length");
            mac.update(data);
            hex(&mac.finalize().into_bytes())
        }
    }
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("any key length");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

/// `HashService` with the instance's encryption key.
#[derive(Debug, Clone)]
pub struct HashService {
    pub encryption_key: String,
}

impl HashService {
    /// `hmac($input, $additionalSecret, $algo)`.
    pub fn hmac(&self, input: &str, additional_secret: &str, algo: HashAlgo) -> String {
        let secret = format!("{}{additional_secret}", self.encryption_key);
        hash_hmac(algo, input.as_bytes(), secret.as_bytes())
    }
}

/// `hash_hkdf('sha256', $key, 32, $info)`.
fn hkdf_sha256(key: &[u8], info: &[u8]) -> Vec<u8> {
    let prk = hmac_sha256(&[0u8; 32], key);
    let mut input = info.to_vec();
    input.push(1);
    hmac_sha256(&prk, &input)
}

/// `JwtTrait::deriveKey()` for HS256.
pub fn derive_key(base_key: &[u8], context: &str) -> Vec<u8> {
    hkdf_sha256(base_key, context.as_bytes())
}

fn json(value: &Value, flags: u32) -> String {
    json_encode(value, flags)
        .map(|json| String::from_utf8_lossy(&json).into_owned())
        .unwrap_or_default()
}

/// `JWT::encode($payload, $key, 'HS256', $keyId)`.
pub fn encode_jwt(payload: &Array, key: &[u8], key_id: Option<&str>) -> String {
    let mut header: Array = [("typ", "JWT"), ("alg", "HS256")].into_iter().collect();
    if let Some(key_id) = key_id {
        header.insert("kid", key_id);
    }
    let segments = [
        base64url_encode(json(&Value::Array(header), JSON_UNESCAPED_SLASHES).as_bytes()),
        base64url_encode(json(&Value::Array(payload.clone()), JSON_UNESCAPED_SLASHES).as_bytes()),
    ];
    let signing_input = segments.join(".");
    let signature = hmac_sha256(key, signing_input.as_bytes());
    format!("{signing_input}.{}", base64url_encode(&signature))
}

/// `JWT::decode()` with an HS256 key: the payload as JSON object, `None` where firebase/php-jwt
/// throws.
pub fn decode_jwt(jwt: &str, key: &[u8]) -> Option<serde_json::Map<String, serde_json::Value>> {
    let parts: Vec<&str> = jwt.split('.').collect();
    if parts.len() != 3 {
        return None;
    }
    let header: serde_json::Value = serde_json::from_slice(&base64url_decode(parts[0])).ok()?;
    let payload: serde_json::Value = serde_json::from_slice(&base64url_decode(parts[1])).ok()?;
    let header = header.as_object()?;
    if header.get("alg").and_then(serde_json::Value::as_str) != Some("HS256") {
        return None;
    }
    let signature = base64url_decode(parts[2]);
    let expected = hmac_sha256(key, format!("{}.{}", parts[0], parts[1]).as_bytes());
    if !crate::password_hashing::constant_time_eq(&expected, &signature) {
        return None;
    }
    payload.as_object().cloned()
}

/// The JWT header value `kid`.
pub fn decode_jwt_header(jwt: &str, property: &str) -> Option<serde_json::Value> {
    let parts: Vec<&str> = jwt.split('.').collect();
    if parts.len() != 3 {
        return None;
    }
    let header: serde_json::Value = serde_json::from_slice(&base64url_decode(parts[0])).ok()?;
    header.get(property).cloned()
}

/// A time as `DateTimeImmutable::RFC3339` formats it in UTC.
pub fn rfc3339(timestamp: i64) -> String {
    crate::php::date("Y-m-d\\TH:i:sP", timestamp)
}

/// Parses an RFC 3339 time like `DateTimeImmutable::createFromFormat(RFC3339)`.
pub fn parse_rfc3339(value: &str) -> Option<i64> {
    let bytes = value.as_bytes();
    if bytes.len() != 25
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return None;
    }
    let number = |range: std::ops::Range<usize>| value.get(range)?.parse::<i64>().ok();
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    let sign = match bytes[19] {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let offset = sign * (number(20..22)? * 3600 + number(23..25)? * 60);
    let days = days_from_civil(year, month, day);
    Some(days * 86400 + hour * 3600 + minute * 60 + second - offset)
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// `SecretIdentifier`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretIdentifier {
    pub type_: String,
    pub name: String,
}

impl SecretIdentifier {
    /// `json_encode($identifier)`.
    pub fn to_json(&self) -> String {
        let array: Array = [("type", self.type_.as_str()), ("name", self.name.as_str())]
            .into_iter()
            .collect();
        json(&Value::Array(array), 0)
    }

    /// `SecretIdentifier::fromJson()`.
    pub fn from_json(json: &str) -> Option<Self> {
        let value: serde_json::Value = serde_json::from_str(json).ok()?;
        Some(Self {
            type_: value.get("type")?.as_str()?.to_string(),
            name: value.get("name")?.as_str()?.to_string(),
        })
    }
}

/// `Nonce`: at least 40 random bytes and the second they were created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nonce {
    pub binary: Vec<u8>,
    pub time: i64,
}

const NONCE_CONTEXT: &str = "TYPO3\\CMS\\Core\\Security\\Nonce";

impl Nonce {
    /// `Nonce::create()`.
    pub fn create(now: i64) -> Self {
        Self {
            binary: random_bytes(40),
            time: now,
        }
    }

    pub fn b64(&self) -> String {
        base64url_encode(&self.binary)
    }

    /// `getSigningIdentifier()`.
    pub fn signing_identifier(&self) -> SecretIdentifier {
        SecretIdentifier {
            type_: "nonce".into(),
            name: base64url_encode(&Md5::digest(&self.binary)),
        }
    }

    /// `toHashSignedJwt()`.
    pub fn to_hash_signed_jwt(&self, encryption_key: &str) -> String {
        let payload: Array = [("nonce", self.b64()), ("time", rfc3339(self.time))]
            .into_iter()
            .collect();
        encode_jwt(
            &payload,
            &derive_key(encryption_key.as_bytes(), NONCE_CONTEXT),
            None,
        )
    }

    /// `Nonce::fromHashSignedJwt()`.
    pub fn from_hash_signed_jwt(jwt: &str, encryption_key: &str) -> Option<Self> {
        let payload = decode_jwt(jwt, &derive_key(encryption_key.as_bytes(), NONCE_CONTEXT))?;
        let nonce = payload
            .get("nonce")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let binary = strict_base64url_decode(nonce)?;
        let time = parse_rfc3339(payload.get("time")?.as_str()?)?;
        if binary.len() < 40 {
            return None;
        }
        Some(Self { binary, time })
    }
}

/// `StringUtility::base64urlDecode($value, true)`.
fn strict_base64url_decode(value: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    let standard = value.replace('-', "+").replace('_', "/");
    let padded = match standard.len() % 4 {
        2 => format!("{standard}=="),
        3 => format!("{standard}="),
        _ => standard,
    };
    base64::engine::general_purpose::STANDARD
        .decode(padded)
        .ok()
}

/// `NoncePool` with the default options (5 nonces, 900 seconds).
#[derive(Debug, Clone, Default)]
pub struct NoncePool {
    items: IndexMap<String, Nonce>,
    /// `null` values are nonces to revoke.
    change_items: IndexMap<String, Option<Nonce>>,
}

const NONCE_POOL_SIZE: usize = 5;
const NONCE_EXPIRATION: i64 = 900;

impl NoncePool {
    /// `new NoncePool($nonces)`: invalid names and expired nonces are revoked.
    pub fn new(nonces: IndexMap<String, Option<Nonce>>, now: i64) -> Self {
        let mut pool = Self::default();
        for (name, nonce) in nonces {
            match nonce {
                Some(nonce)
                    if nonce.signing_identifier().name == name
                        && nonce.time + NONCE_EXPIRATION > now =>
                {
                    pool.items.insert(name, nonce);
                }
                _ => {
                    pool.change_items.insert(name, None);
                }
            }
        }
        pool
    }

    pub fn find_signing_secret(&self, name: &str) -> Option<&Nonce> {
        self.items.get(name)
    }

    /// `provideSigningSecret()`: the nonce emitted in this request, or a new one.
    pub fn provide_signing_secret(&mut self, now: i64) -> Nonce {
        if let Some(nonce) = self.change_items.values().flatten().next() {
            return nonce.clone();
        }
        let nonce = Nonce::create(now);
        self.emit(nonce.clone());
        nonce
    }

    /// `merge()`.
    pub fn merge(&mut self, other: NoncePool) -> &mut Self {
        for (name, nonce) in other.items {
            self.items.insert(name, nonce);
        }
        for (name, nonce) in other.change_items {
            self.change_items.insert(name, nonce);
        }
        self
    }

    /// `purge()`: revokes the oldest nonces beyond the pool size.
    pub fn purge(&mut self) -> &mut Self {
        if self.items.len() <= NONCE_POOL_SIZE {
            return self;
        }
        let mut items: Vec<(&String, &Nonce)> = self.items.iter().collect();
        items.sort_by_key(|item| std::cmp::Reverse(item.1.time));
        let exceeding: Vec<String> = items[NONCE_POOL_SIZE..]
            .iter()
            .map(|(name, _)| (*name).clone())
            .collect();
        for name in exceeding {
            self.change_items.insert(name, None);
        }
        self
    }

    pub fn emit(&mut self, nonce: Nonce) {
        self.change_items
            .insert(nonce.signing_identifier().name, Some(nonce));
    }

    /// `revokeSigningSecret()`.
    pub fn revoke_signing_secret(&mut self, name: &str) {
        if self.items.contains_key(name) {
            self.change_items.insert(name.to_string(), None);
        }
    }

    /// `getEmittableNonces()`.
    pub fn emittable_nonces(&self) -> Vec<(&String, &Nonce)> {
        self.change_items
            .iter()
            .filter_map(|(name, nonce)| nonce.as_ref().map(|nonce| (name, nonce)))
            .collect()
    }

    /// `getRevocableNames()`.
    pub fn revocable_names(&self) -> Vec<&String> {
        self.change_items
            .iter()
            .filter(|(_, nonce)| nonce.is_none())
            .map(|(name, _)| name)
            .collect()
    }
}

const REQUEST_TOKEN_CONTEXT: &str = "TYPO3\\CMS\\Core\\Security\\RequestToken";

/// `RequestToken`.
#[derive(Debug, Clone)]
pub struct RequestToken {
    pub scope: String,
    pub time: i64,
    pub params: Array,
    /// The identifier of the secret it was signed with, set when decoding.
    pub signing_secret_identifier: Option<SecretIdentifier>,
}

/// The object as `f:form` takes it from a view.
impl typo3_php::Object for RequestToken {
    fn class_name(&self) -> &str {
        REQUEST_TOKEN_CONTEXT
    }

    fn property(&self, name: &str) -> Option<Value> {
        match name {
            "scope" => Some(self.scope.as_str().into()),
            "params" => Some(self.params.clone().into()),
            _ => None,
        }
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}

impl RequestToken {
    pub const PARAM_NAME: &'static str = "__RequestToken";
    pub const HEADER_NAME: &'static str = "X-TYPO3-RequestToken";

    pub fn create(scope: &str, now: i64) -> Self {
        Self {
            scope: scope.into(),
            time: now,
            params: Array::new(),
            signing_secret_identifier: None,
        }
    }

    /// `toHashSignedJwt($nonce)`.
    pub fn to_hash_signed_jwt(&self, secret: &Nonce) -> String {
        let payload: Array = [
            ("scope", Value::from(self.scope.as_str())),
            ("time", Value::from(rfc3339(self.time))),
            ("params", Value::Array(self.params.clone())),
        ]
        .into_iter()
        .collect();
        encode_jwt(
            &payload,
            &derive_key(&secret.binary, REQUEST_TOKEN_CONTEXT),
            Some(&secret.signing_identifier().to_json()),
        )
    }

    /// `RequestToken::fromHashSignedJwt($jwt, $resolver)` with the nonce pool as the only
    /// signing provider; `None` where upstream throws `RequestTokenException`.
    pub fn from_hash_signed_jwt(jwt: &str, pool: &NoncePool) -> Option<Self> {
        let kid = decode_jwt_header(jwt, "kid")?;
        let kid = match kid {
            serde_json::Value::String(kid) => kid,
            other => other.to_string(),
        };
        let identifier = SecretIdentifier::from_json(&kid)?;
        if identifier.type_ != "nonce" {
            return None;
        }
        let secret = pool.find_signing_secret(&identifier.name)?;
        let payload = decode_jwt(jwt, &derive_key(&secret.binary, REQUEST_TOKEN_CONTEXT))?;
        let time = parse_rfc3339(payload.get("time").and_then(serde_json::Value::as_str)?)?;
        let params = match payload.get("params") {
            Some(params) => json_to_php(params),
            None => Value::Array(Array::new()),
        };
        Some(Self {
            scope: payload
                .get("scope")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .to_string(),
            time,
            params: match params {
                Value::Array(params) => params,
                _ => Array::new(),
            },
            signing_secret_identifier: Some(secret.signing_identifier()),
        })
    }
}

/// `json_decode($json, true)` of a parsed JSON value.
pub fn json_to_php(value: &serde_json::Value) -> Value {
    match value {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(b) => Value::Bool(*b),
        serde_json::Value::Number(n) => n
            .as_i64()
            .map_or_else(|| Value::Float(n.as_f64().unwrap_or(0.0)), Value::Int),
        serde_json::Value::String(s) => Value::from(s.as_str()),
        serde_json::Value::Array(list) => Value::Array(list.iter().map(json_to_php).collect()),
        serde_json::Value::Object(object) => Value::Array(
            object
                .iter()
                .map(|(key, value)| (Key::from_bytes(key.as_bytes()), json_to_php(value)))
                .collect(),
        ),
    }
}

/// `SecurityAspect`: the received request token and the nonce pool of a request.
#[derive(Debug, Clone, Default)]
pub struct SecurityAspect {
    /// `null` (none received), `false` (invalid) or the token.
    pub received_request_token: ReceivedRequestToken,
    pub nonce_pool: NoncePool,
}

/// The states of `SecurityAspect::getReceivedRequestToken()`.
#[derive(Debug, Clone, Default)]
pub enum ReceivedRequestToken {
    #[default]
    None,
    Invalid,
    Token(RequestToken),
}
