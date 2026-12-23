//! `Core\PasswordPolicy`: `PasswordPolicyValidator` with the validators of the core. Messages and
//! requirements come as label keys, since this crate has no translations.

use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::password_hashing::PasswordHashFactory;
use crate::php::{path, to_int, to_string};

const NAMESPACE: &str = "TYPO3\\CMS\\Core\\PasswordPolicy\\Validator\\";
const LABELS: &str = "LLL:EXT:core/Resources/Private/Language/locallang_password_policy.xlf:";

type CharacterCheck = (&'static str, fn(&u8) -> bool);

const CHARACTER_CHECKS: [CharacterCheck; 4] = [
    ("upperCaseCharacterRequired", u8::is_ascii_uppercase),
    ("lowerCaseCharacterRequired", u8::is_ascii_lowercase),
    ("digitCharacterRequired", u8::is_ascii_digit),
    ("specialCharacterRequired", |c| !c.is_ascii_alphanumeric()),
];

/// `Validator\Dto\ContextData`.
#[derive(Debug, Clone, Default)]
pub struct ContextData {
    /// "FE" or "BE".
    pub login_mode: String,
    pub current_password_hash: String,
    /// `getData()`.
    pub data: Array,
}

/// A requirement or a violation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicyMessage {
    /// E.g. "corePasswordValidator.minimumLength".
    pub identifier: String,
    /// The reference of the label.
    pub label: String,
    /// The argument of the label for `sprintf()`.
    pub minimum_length: Option<i64>,
}

enum Validator {
    Core(Array),
    NotCurrent,
}

pub struct PasswordPolicyValidator {
    validators: Vec<Validator>,
}

impl Validator {
    fn message(&self, kind: &str, name: &str, minimum_length: Option<i64>) -> PolicyMessage {
        let class = match self {
            Validator::Core(_) => "corePasswordValidator",
            Validator::NotCurrent => "notCurrentPasswordValidator",
        };
        PolicyMessage {
            identifier: format!("{class}.{name}"),
            label: format!("{LABELS}{kind}.{name}"),
            minimum_length,
        }
    }

    /// The names of the checks that `applies` accepts, by the bytes of a password it has to have.
    fn messages(
        &self,
        kind: &str,
        too_short: impl Fn(i64) -> bool,
        lacks: impl Fn(fn(&u8) -> bool) -> bool,
        is_current: impl Fn() -> Result<bool, Error>,
    ) -> Result<Vec<PolicyMessage>, Error> {
        let mut messages = Vec::new();
        match self {
            Validator::Core(options) => {
                let minimum = path(options, &["minimumLength"]).map_or(8, to_int);
                if too_short(minimum) {
                    messages.push(self.message(kind, "minimumLength", Some(minimum)));
                }
                for (name, check) in CHARACTER_CHECKS {
                    if path(options, &[name]).is_some_and(Value::to_bool) && lacks(check) {
                        messages.push(self.message(kind, name, None));
                    }
                }
            }
            Validator::NotCurrent if is_current()? => {
                messages.push(self.message(kind, "notCurrentPassword", None));
            }
            Validator::NotCurrent => {}
        }
        Ok(messages)
    }
}

impl PasswordPolicyValidator {
    /// `policies` is `SYS.passwordPolicies`, `action` a value of `PasswordPolicyAction`. An
    /// unknown policy accepts every password.
    pub fn new(policies: &Array, action: &str, policy: &str) -> Result<Self, Error> {
        let mut validators = Vec::new();
        let configured = match path(policies, &[policy, "validators"]) {
            Some(Value::Array(configured)) => configured.clone(),
            _ => Array::new(),
        };
        for (class, settings) in configured.iter() {
            let Value::Array(settings) = settings else {
                continue;
            };
            if let Some(Value::Array(excluded)) = path(settings, &["excludeActions"])
                && excluded
                    .values()
                    .any(|excluded| to_string(excluded) == action)
            {
                continue;
            }
            let class = match class {
                Key::String(class) => String::from_utf8_lossy(class).into_owned(),
                Key::Int(class) => class.to_string(),
            };
            validators.push(match class.strip_prefix(NAMESPACE) {
                Some("CorePasswordValidator") => {
                    Validator::Core(match path(settings, &["options"]) {
                        Some(Value::Array(options)) => options.clone(),
                        _ => Array::new(),
                    })
                }
                Some("NotCurrentPasswordValidator") => Validator::NotCurrent,
                _ => {
                    return Err(Error::unsupported(format!(
                        "the password validator {class}"
                    )));
                }
            });
        }
        Ok(Self { validators })
    }

    /// `getRequirements()`.
    pub fn requirements(&self) -> Result<Vec<PolicyMessage>, Error> {
        let mut requirements = Vec::new();
        for validator in &self.validators {
            requirements.extend(validator.messages(
                "requirement",
                |_| true,
                |_| true,
                || Ok(true),
            )?);
        }
        Ok(requirements)
    }

    /// `isValidPassword()` and `getValidationErrors()`: what the password violates.
    pub fn violations(
        &self,
        password: &[u8],
        context: &ContextData,
        factory: &PasswordHashFactory<'_>,
    ) -> Result<Vec<PolicyMessage>, Error> {
        let is_current = || {
            let hash = &context.current_password_hash;
            match factory.get(hash, &context.login_mode) {
                Ok(instance) => instance.check_password(password, hash),
                // A hash that cannot be checked is no reason to refuse.
                Err(Error::Exception { class, .. })
                    if class.ends_with("\\InvalidPasswordHashException") =>
                {
                    Ok(false)
                }
                Err(error) => Err(error),
            }
        };
        let mut violations = Vec::new();
        for validator in &self.validators {
            violations.extend(validator.messages(
                "error",
                |minimum| (password.len() as i64) < minimum,
                |check| !password.iter().any(check),
                is_current,
            )?);
        }
        Ok(violations)
    }
}
