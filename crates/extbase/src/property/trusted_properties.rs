//! `MvcPropertyMappingConfigurationService`: the signed list of the form fields a form was
//! rendered with (`__trustedProperties`). It decides which properties of the action arguments a
//! request may map, and whether objects may be created or changed.

use indexmap::IndexMap;
use typo3_authentication::security::{HashAlgo, HashService};
use typo3_fluid_typo3::php::json_to_value;
use typo3_php::format::json_encode;
use typo3_php::{Array, Key, Value};

use super::{
    CREATION_ALLOWED, MODIFICATION_ALLOWED, PERSISTENT_OBJECT_CONVERTER,
    PropertyMappingConfiguration,
};
use crate::domain_object;
use crate::mvc::Argument;
use crate::{Error, Extbase, Result};

/// `HashScope::TrustedProperties->prefix()`.
const SCOPE: &str = "TYPO3\\CMS\\Extbase\\Security\\HashScope::__trustedProperties";

/// `HashService::validateAndStripHmac()`: the text in front of its HMAC.
pub(super) fn validate_and_strip_hmac(
    extbase: &Extbase,
    signed: &[u8],
    secret: &str,
    algorithm: HashAlgo,
) -> Result<String> {
    let invalid = |code, message: String| {
        Error::new(
            "TYPO3\\CMS\\Core\\Exception\\Crypto\\InvalidHashStringException",
            code,
            message,
        )
    };
    let length = match algorithm {
        HashAlgo::Sha1 => 40,
        HashAlgo::Sha3_256 => 64,
    };
    if signed.len() < length {
        return Err(invalid(
            1704454152,
            format!(
                "A hashed string must contain at least {length} characters, the given string was only {} characters long.",
                signed.len()
            ),
        ));
    }
    let (text, hmac) = signed.split_at(signed.len() - length);
    let wrong = || {
        invalid(
            1704454157,
            "The given string was not appended with a valid HMAC.".into(),
        )
    };
    let text = std::str::from_utf8(text).map_err(|_| wrong())?;
    let expected = hash_service(extbase)?.hmac(text, secret, algorithm);
    // hash_equals()
    let difference = expected
        .bytes()
        .zip(hmac)
        .fold(expected.len() ^ hmac.len(), |difference, (a, b)| {
            difference | usize::from(a ^ b)
        });
    if difference != 0 {
        return Err(wrong());
    }
    Ok(text.to_owned())
}

/// `Crypto\HashService`, `$this->hashService` of a controller.
pub fn hash_service(extbase: &Extbase) -> Result<HashService> {
    let variables = extbase.services().configuration_variables();
    let key = match variables.get(&Key::from("SYS")) {
        Some(Value::Array(sys)) => sys.get(&Key::from("encryptionKey")).cloned(),
        _ => None,
    };
    let key = domain_object::string(&key.unwrap_or(Value::Null))?;
    if key.is_empty() {
        return Err(Error::unsupported("signatures without SYS/encryptionKey"));
    }
    Ok(HashService {
        encryption_key: String::from_utf8_lossy(&key).into_owned(),
    })
}

fn collision(code: i64, message: String) -> Error {
    Error::new(
        "TYPO3\\CMS\\Extbase\\Security\\Exception\\InvalidArgumentForHashGenerationException",
        code,
        message,
    )
}

/// Adds the field `name`, split at "[" into `parts`.
fn add_field(fields: &mut Array, name: &str, parts: &[&str]) -> Result<()> {
    let [part, rest @ ..] = parts else {
        return Ok(());
    };
    let part = part.trim_end_matches(']');
    let key = Key::from(part);
    if rest.is_empty() {
        if part.is_empty() {
            fields.push(1);
        } else if matches!(fields.get(&key), Some(Value::Array(_))) {
            return Err(collision(
                1255072587,
                format!(
                    "The form field \"{name}\" is declared as string, but it collides with a previous form field of the same name which declared the field as array. This is an inconsistency you need to fix inside your Fluid form. (Array overridden by String)"
                ),
            ));
        } else {
            fields.insert(key, 1);
        }
        return Ok(());
    }
    if part.is_empty() {
        return Err(collision(
            1255072832,
            format!(
                "The form field \"{name}\" is invalid. Reason: \"[]\" used not as last argument, but somewhere in the middle (like foo[][bar])."
            ),
        ));
    }
    if !fields.contains_key(&key) {
        fields.insert(key.clone(), Array::new());
    }
    match fields.get_mut(&key) {
        Some(Value::Array(children)) => add_field(children, name, rest),
        _ => Err(collision(
            1255072196,
            format!(
                "The form field \"{name}\" is declared as array, but it collides with a previous form field of the same name which declared the field as string. This is an inconsistency you need to fix inside your Fluid form. (String overridden by Array)"
            ),
        )),
    }
}

/// `generateTrustedPropertiesToken()`: the names of the form fields as JSON with their HMAC.
/// With a prefix (the plugin namespace) only the fields below it count.
pub fn generate_token(extbase: &Extbase, field_names: &[&str], prefix: &str) -> Result<String> {
    let mut fields = Array::new();
    for name in field_names {
        add_field(&mut fields, name, &name.split('[').collect::<Vec<_>>())?;
    }
    if !prefix.is_empty() {
        fields = match fields.get(&Key::from(prefix)) {
            Some(Value::Array(fields)) => fields.clone(),
            None => Array::new(),
            Some(_) => {
                return Err(Error::new(
                    typo3_php::Error::TYPE_ERROR,
                    0,
                    "TYPO3\\CMS\\Extbase\\Mvc\\Controller\\MvcPropertyMappingConfigurationService::encodeAndHashFormFieldArray(): Argument #1 ($formFieldArray) must be of type array, int given",
                ));
            }
        };
    }
    let json = json_encode(&fields.into(), 0)
        .and_then(|json| String::from_utf8(json).ok())
        .ok_or_else(|| Error::unsupported("form fields that are no valid UTF-8"))?;
    let hmac = hash_service(extbase)?.hmac(&json, SCOPE, HashAlgo::Sha3_256);
    Ok(json + &hmac)
}

/// `initializePropertyMappingConfigurationFromRequest()` for the internal argument
/// `__trustedProperties` of the request. Without the token nothing gets allowed.
pub fn initialize_property_mapping(
    extbase: &Extbase,
    token: &Value,
    arguments: &mut IndexMap<String, Argument>,
) -> Result<()> {
    let bad_request = |code, message: &str| {
        Error::new(
            "TYPO3\\CMS\\Core\\Error\\Http\\BadRequestException",
            code,
            message,
        )
    };
    let Value::String(token) = token else {
        return Ok(());
    };
    let json =
        validate_and_strip_hmac(extbase, token, SCOPE, HashAlgo::Sha3_256).map_err(|error| {
            match error {
                Error::Exception(_) => {
                    bad_request(1581862822, "The HMAC of the form could not be validated.")
                }
                unsupported => unsupported,
            }
        })?;
    let decoded = serde_json::from_str(&json).map(|json| json_to_value(&json));
    let Ok(Value::Array(trusted)) = decoded else {
        if json.starts_with("a:") {
            return Err(bad_request(
                1699604555,
                "Trusted properties used outdated serialization format instead json.",
            ));
        }
        return Err(bad_request(
            1691267306,
            "The HMAC of the form could not be utilized.",
        ));
    };
    for (name, properties) in trusted.iter() {
        if let Some(argument) = arguments.get_mut(&property_name(name))
            && let Value::Array(properties) = properties
        {
            modify(properties, &mut argument.property_mapping_configuration)?;
        }
    }
    Ok(())
}

fn property_name(key: &Key) -> String {
    match key {
        Key::Int(int) => int.to_string(),
        Key::String(name) => String::from_utf8_lossy(name).into_owned(),
    }
}

/// `modifyPropertyMappingConfiguration()`: an object with identity may be changed, one without
/// may be created.
fn modify(properties: &Array, configuration: &mut PropertyMappingConfiguration) -> Result<()> {
    let identity = Key::from("__identity");
    let has_identity = properties.get(&identity).is_some_and(|v| !v.is_null());
    let option = if has_identity {
        MODIFICATION_ALLOWED
    } else {
        CREATION_ALLOWED
    };
    configuration.set_type_converter_option(PERSISTENT_OBJECT_CONVERTER, option, true.into())?;
    for (key, value) in properties.iter() {
        if has_identity && *key == identity {
            continue;
        }
        let name = property_name(key);
        if let Value::Array(children) = value {
            modify(children, configuration.for_property(&name)?)?;
        }
        configuration.allow_properties(&[&name])?;
    }
    Ok(())
}
