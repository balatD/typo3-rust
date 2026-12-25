//! `PasswordGeneratorController` with `PasswordGenerator` and `Random::generateRandomPassword()`.

use typo3_authentication::php::{base64url_encode, random_bytes, random_hex};
use typo3_frontend::Response;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::php::{to_int, to_string};

const GENERATOR: &str = "TYPO3\\CMS\\Core\\PasswordPolicy\\Generator\\PasswordGenerator";
const LOWER_CASE: &str = "abcdefghijklmnopqrstuvwxyz";
const UPPER_CASE: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const DIGITS: &str = "1234567890";
const SPECIAL: &str = "!\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~";

/// `generate()`.
pub(crate) fn generate_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let body = request.body.clone().unwrap_or_default();
    let policy = match body.at(&["passwordPolicy"]) {
        Some(Value::String(policy)) if **policy != *b"null" => {
            Some(String::from_utf8_lossy(policy).into_owned())
        }
        _ => None,
    };
    let password = match policy {
        Some(policy) => {
            let generator = scope.sys(&["passwordPolicies", &policy, "generator"]);
            let Some(Value::Array(generator)) = generator else {
                return Ok(response(None));
            };
            let class = generator.at(&["className"]).map(to_string);
            match (
                class.unwrap_or_default().trim_start_matches('\\'),
                generator.at(&["options"]),
            ) {
                ("" | "0", _) => None,
                (GENERATOR, Some(Value::Array(options))) => random_password(options),
                (GENERATOR, _) => None,
                (class, _) => {
                    return Err(Error::unsupported(format!(
                        "the password generator {class}"
                    )));
                }
            }
        }
        None => match body.at(&["passwordRules"]).filter(|rules| !rules.is_null()) {
            None => random_password(&Array::new()),
            Some(Value::Array(rules)) => random_password(rules),
            Some(_) => None,
        },
    };
    Ok(response(password))
}

fn response(password: Option<String>) -> Response {
    let mut data: Array = [("success", password.is_some())].into_iter().collect();
    if let Some(password) = password {
        data.insert("password", password);
    }
    let json = typo3_php::format::json_encode(&Value::Array(data), 0).unwrap_or_default();
    crate::controller::json_response(&String::from_utf8_lossy(&json), 200)
}

/// `Random::generateRandomPassword()`, `None` for invalid rules.
fn random_password(rules: &Array) -> Option<String> {
    let rule = |name: &str| rules.at(&[name]).filter(|value| !value.is_null());
    let length = rule("length").map_or(16, to_int);
    if length < 8 {
        return None;
    }
    // more than PHP's memory limit allows, too
    let length = length.min(1_000_000) as usize;
    if let Some(random) = rule("random").filter(|random| random.to_bool()) {
        return match to_string(random).as_str() {
            "hex" => Some(random_hex(length)),
            "base64" => {
                let mut password = base64url_encode(&random_bytes((length * 3).div_ceil(4)));
                password.truncate(length);
                Some(password)
            }
            _ => None,
        };
    }
    // filter_var($value, FILTER_VALIDATE_BOOLEAN)
    let is_allowed = |name: &str, default: bool| match rule(name) {
        None => default,
        Some(value) => ["1", "true", "on", "yes"]
            .contains(&to_string(value).trim().to_ascii_lowercase().as_str()),
    };
    let sets: Vec<&[u8]> = [
        ("lowerCaseCharacters", true, LOWER_CASE),
        ("upperCaseCharacters", true, UPPER_CASE),
        ("digitCharacters", true, DIGITS),
        ("specialCharacters", false, SPECIAL),
    ]
    .into_iter()
    .filter(|(name, default, _)| is_allowed(name, *default))
    .map(|(_, _, characters)| characters.as_bytes())
    .collect();
    if sets.is_empty() {
        return None;
    }
    // at least one character of each set
    let mut password: Vec<u8> = sets
        .iter()
        .map(|set| set[random_index(set.len())])
        .collect();
    let characters = sets.concat();
    while password.len() < length {
        password.push(characters[random_index(characters.len())]);
    }
    for index in (1..password.len()).rev() {
        password.swap(index, random_index(index + 1));
    }
    String::from_utf8(password).ok()
}

/// `random_int(0, $count - 1)`: every number is equally likely.
fn random_index(count: usize) -> usize {
    let count = count as u32;
    let limit = u32::MAX - u32::MAX % count;
    loop {
        let bytes = random_bytes(4);
        let number = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        if number < limit {
            return (number % count) as usize;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn password(rules: &[(&str, &str)]) -> Option<String> {
        random_password(&rules.iter().copied().collect())
    }

    #[test]
    fn passwords_have_a_character_of_each_allowed_set() {
        let has = |password: &str, set: &str| password.chars().any(|c| set.contains(c));
        for _ in 0..200 {
            let default = password(&[]).unwrap();
            assert_eq!(default.len(), 16);
            assert!(
                [LOWER_CASE, UPPER_CASE, DIGITS]
                    .iter()
                    .all(|set| has(&default, set))
            );
            assert!(!has(&default, SPECIAL));
            let all = password(&[("length", "8"), ("specialCharacters", "on")]).unwrap();
            assert_eq!(all.len(), 8);
            let sets = [LOWER_CASE, UPPER_CASE, DIGITS, SPECIAL];
            assert!(sets.iter().all(|set| has(&all, set)));
            let digits = [("lowerCaseCharacters", "0"), ("upperCaseCharacters", "no")];
            assert!(
                password(&digits)
                    .unwrap()
                    .chars()
                    .all(|c| c.is_ascii_digit())
            );
        }
    }

    #[test]
    fn passwords_do_not_follow_a_pattern() {
        // the first character is from every set, and all digits occur
        let passwords: Vec<String> = (0..500).map(|_| password(&[]).unwrap()).collect();
        for set in [LOWER_CASE, UPPER_CASE, DIGITS] {
            assert!(
                passwords
                    .iter()
                    .any(|password| set.contains(&password[..1]))
            );
        }
        let all = passwords.concat();
        assert!(
            (LOWER_CASE.to_string() + UPPER_CASE + DIGITS)
                .chars()
                .all(|c| all.contains(c))
        );
        let mut unique = passwords.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), passwords.len());
    }

    #[test]
    fn special_rules_and_invalid_ones() {
        let hex = password(&[("random", "hex"), ("length", "41")]).unwrap();
        assert!(hex.len() == 41 && hex.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(
            password(&[("random", "base64"), ("length", "33")])
                .unwrap()
                .len(),
            33
        );
        for rules in [
            &[("length", "7")][..],
            &[("random", "other")],
            &[
                ("lowerCaseCharacters", "0"),
                ("upperCaseCharacters", "0"),
                ("digitCharacters", "0"),
            ],
        ] {
            assert_eq!(password(rules), None);
        }
    }
}
