//! Port of `AbstractAstBuilder::evaluateValueModifier()`: the `:=` functions.

use crate::Error;
use typo3_core::php::{compare_regular, numeric, str_replace, trim, trim_explode};

/// PHP raises a `TypeError` when `str_replace()` gets a null subject under strict types.
const ERR_NULL_SUBJECT: Error = Error::new(
    0,
    "str_replace(): Argument #3 ($subject) must be of type array|string, null given",
);
const ERR_SORT_NON_NUMERIC: Error = Error::new(
    1650893781,
    "The list should be sorted numerically but contains a non-numeric value",
);

pub(crate) fn evaluate(
    name: &str,
    argument: &str,
    original: Option<&str>,
) -> Result<Option<String>, Error> {
    let list = || trim_explode(",", original.unwrap_or(""), false);
    let value = match name {
        "prependString" => format!("{argument}{}", original.unwrap_or("")),
        "appendString" => format!("{}{argument}", original.unwrap_or("")),
        "removeString" => str_replace(argument, "", original.ok_or(ERR_NULL_SUBJECT)?),
        "replaceString" => {
            let (from, to) = argument.split_once('|').unwrap_or((argument, ""));
            str_replace(from, to, original.ok_or(ERR_NULL_SUBJECT)?)
        }
        "addToList" => match original {
            Some(original) => format!("{original},{argument}"),
            None => argument.to_string(),
        },
        "removeFromList" => {
            let remove = trim_explode(",", argument, false);
            list()
                .into_iter()
                .filter(|element| !remove.contains(element))
                .collect::<Vec<_>>()
                .join(",")
        }
        "uniqueList" => {
            let mut unique: Vec<&str> = Vec::new();
            for element in list() {
                if !unique.contains(&element) {
                    unique.push(element);
                }
            }
            unique.join(",")
        }
        "reverseList" => list().into_iter().rev().collect::<Vec<_>>().join(","),
        "sortList" => {
            let mut elements = list();
            let arguments: Vec<String> = trim_explode(",", argument, false)
                .iter()
                .map(|a| a.to_ascii_lowercase())
                .collect();
            if arguments.iter().any(|a| a == "numeric") {
                if !elements.iter().all(|element| numeric(element).is_some()) {
                    return Err(ERR_SORT_NON_NUMERIC);
                }
                elements.sort_by(|a, b| {
                    numeric(a)
                        .partial_cmp(&numeric(b))
                        .expect("checked numeric above")
                });
            } else {
                elements.sort_by(|a, b| compare_regular(a, b));
            }
            if arguments.iter().any(|a| a == "descending") {
                elements.reverse();
            }
            elements.join(",")
        }
        "getEnv" => match std::env::var(trim(argument)) {
            Ok(value) => value,
            Err(_) => return Ok(original.map(str::to_string)),
        },
        // Upstream dispatches EvaluateModifierFunctionEvent here; without listeners the value stays.
        _ => return Ok(original.map(str::to_string)),
    };
    Ok(Some(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn get_env_reads_the_process_environment() {
        // SAFETY: no other test reads or writes this variable.
        unsafe { std::env::set_var("TYPO3_RUST_TYPOSCRIPT_TEST", "fromEnv") };
        assert_eq!(
            evaluate("getEnv", " TYPO3_RUST_TYPOSCRIPT_TEST ", Some("x")),
            Ok(Some("fromEnv".into()))
        );
        assert_eq!(
            evaluate("getEnv", "TYPO3_RUST_TYPOSCRIPT_UNSET", Some("x")),
            Ok(Some("x".into()))
        );
        assert_eq!(
            evaluate("getEnv", "TYPO3_RUST_TYPOSCRIPT_UNSET", None),
            Ok(None)
        );
    }
}
