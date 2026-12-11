//! `EvaluateDisplayConditions` for the columns of a record (`displayCond`). Conditions of flex
//! form sheets, fields and section containers are not ported: records with flex fields fail
//! earlier in `TcaFlexPrepare`.

use typo3_backend_utility::php::can_be_interpreted_as_integer;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value, Warnings};

use super::{trim_explode, trim_explode_limit};
use crate::Error;
use crate::form_engine::{FormData, FormEngine, key_string, string_of};
use crate::php::{to_int, to_string};

fn runtime(code: i64, message: String) -> Error {
    Error::exception("RuntimeException", code, message)
}

fn compare(a: &Value, b: &Value) -> i32 {
    typo3_php::compare::compare(a, b, &mut Warnings(&mut Vec::new()))
}

fn loose_equals(a: &Value, b: &Value) -> bool {
    typo3_php::compare::equals(a, b, &mut Warnings(&mut Vec::new()))
}

impl FormEngine<'_, '_, '_> {
    /// `EvaluateDisplayConditions`.
    pub(super) fn evaluate_display_conditions(&self, r: &mut FormData) -> Result<(), Error> {
        let row = r.array(&["databaseRow"]);
        let columns = r.array(&["processedTca", "columns"]);
        for (name, configuration) in columns.iter() {
            let Value::Array(configuration) = configuration else {
                continue;
            };
            if configuration
                .at(&["config", "type"])
                .map(to_string)
                .as_deref()
                == Some("flex")
            {
                return Err(Error::unsupported("display conditions of flex form fields"));
            }
            let Some(condition) = configuration.get(&Key::from("displayCond")) else {
                continue;
            };
            if condition.is_null() {
                continue;
            }
            let parsed = parse_condition_recursive(condition, &row)?;
            r.set(
                &["processedTca", "columns", &key_string(name), "displayCond"],
                parsed,
            );
        }
        for (name, configuration) in r.array(&["processedTca", "columns"]).iter() {
            let Value::Array(configuration) = configuration else {
                continue;
            };
            let Some(Value::Array(condition)) = configuration.get(&Key::from("displayCond")) else {
                continue;
            };
            let name = key_string(name);
            if !self.evaluate_condition_recursive(condition)? {
                r.unset(&["processedTca", "columns", &name]);
            } else {
                r.unset(&["processedTca", "columns", &name, "displayCond"]);
            }
        }
        Ok(())
    }

    fn evaluate_condition_recursive(&self, condition: &Array) -> Result<bool, Error> {
        let sub_conditions = || -> Vec<Array> {
            condition
                .array_at(&["subConditions"])
                .map(|subs| {
                    subs.values()
                        .filter_map(|v| match v {
                            Value::Array(a) => Some(a.clone()),
                            _ => None,
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        Ok(match string_of(condition, "type").as_str() {
            "AND" => {
                let mut result = true;
                for sub in sub_conditions() {
                    result = result && self.evaluate_condition_recursive(&sub)?;
                }
                result
            }
            "OR" => {
                let mut result = false;
                for sub in sub_conditions() {
                    result = result || self.evaluate_condition_recursive(&sub)?;
                }
                result
            }
            "FIELD" => match_field_condition(condition),
            "HIDE_FOR_NON_ADMINS" => self.is_admin(),
            "REC" => {
                let is_new = condition
                    .get(&Key::from("isNew"))
                    .is_some_and(Value::to_bool);
                let exists = condition.get(&Key::from("uid")).map(to_int).unwrap_or(0) > 0;
                if is_new { !exists } else { exists }
            }
            "VERSION" => {
                let is_new = condition.get(&Key::from("uid")).map(to_int).unwrap_or(0) <= 0;
                let in_workspace = self.user(|user| user.workspace) > 0;
                let is_version = condition
                    .get(&Key::from("t3ver_oid"))
                    .map(to_int)
                    .unwrap_or(0)
                    > 0;
                let result = (in_workspace || is_version) && !is_new;
                if condition
                    .get(&Key::from("isVersion"))
                    .is_some_and(Value::to_bool)
                {
                    result
                } else {
                    !result
                }
            }
            "USER" => {
                return Err(Error::unsupported(format!(
                    "the display condition user function {}",
                    string_of(condition, "function")
                )));
            }
            _ => false,
        })
    }
}

/// `parseConditionRecursive()` without flex form context.
fn parse_condition_recursive(condition: &Value, row: &Array) -> Result<Array, Error> {
    match condition {
        Value::String(_) => parse_single_condition_string(&to_string(condition), row),
        Value::Array(groups) => {
            let mut condition_array = Array::new();
            for (operator, grouped) in groups.iter() {
                let operator = match operator {
                    Key::String(s) => String::from_utf8_lossy(s).to_uppercase(),
                    Key::Int(_) => String::new(),
                };
                let Value::Array(grouped) = grouped else {
                    return Err(runtime(
                        1481380393,
                        format!(
                            "Multiple conditions must have boolean operator \"OR\" or \"AND\", \"{operator}\" given."
                        ),
                    ));
                };
                if operator != "AND" && operator != "OR" {
                    return Err(runtime(
                        1481380393,
                        format!(
                            "Multiple conditions must have boolean operator \"OR\" or \"AND\", \"{operator}\" given."
                        ),
                    ));
                }
                let mut subs = Array::new();
                for (key, single) in grouped.iter() {
                    let key = key_string(key).to_uppercase();
                    if (key == "AND" || key == "OR") && matches!(single, Value::Array(_)) {
                        let mut wrapped = Array::new();
                        wrapped.insert(key.as_str(), single.clone());
                        subs.push(parse_condition_recursive(&Value::Array(wrapped), row)?);
                    } else {
                        subs.push(parse_condition_recursive(single, row)?);
                    }
                }
                condition_array = Array::new();
                condition_array.insert("type", operator.as_str());
                condition_array.insert("subConditions", subs);
            }
            Ok(condition_array)
        }
        other => Err(runtime(
            1481381058,
            format!(
                "Condition must be either an array with sub conditions or a single condition string, type {} given.",
                typo3_php::php::type_name(other)
            ),
        )),
    }
}

/// `parseSingleConditionString()` without flex form context.
fn parse_single_condition_string(condition: &str, row: &Array) -> Result<Array, Error> {
    let parts = trim_explode_limit(":", condition, false, 4);
    let part = |index: usize| parts.get(index).cloned();
    let empty = |index: usize| part(index).is_none_or(|p| p.is_empty() || p == "0");
    let mut named = Array::new();
    let kind = part(0).unwrap_or_default();
    named.insert("type", kind.as_str());
    match kind.as_str() {
        "FIELD" => {
            if empty(1) {
                return Err(runtime(
                    1481385695,
                    format!(
                        "Field condition \"{condition}\" must have a field name as second part, none given.Example: \"FIELD:myField:=:myValue\""
                    ),
                ));
            }
            let field = part(1).unwrap_or_default();
            if empty(2) {
                return Err(runtime(
                    1481386239,
                    format!(
                        "Field condition \"{condition}\" must have a valid operator as third part, none given."
                    ),
                ));
            }
            let operator = part(2).unwrap_or_default();
            named.insert("operator", operator.as_str());
            let Some(operand) = part(3) else {
                return Err(runtime(
                    1481401543,
                    format!(
                        "Field condition \"{condition}\" must have an operand as fourth part, none given. Example: \"FIELD:myField:=:4\""
                    ),
                ));
            };
            match operator.as_str() {
                "REQ" => match operand.to_lowercase().as_str() {
                    "true" => named.insert("operand", true),
                    "false" => named.insert("operand", false),
                    _ => {
                        return Err(runtime(
                            1481401892,
                            format!(
                                "Field condition \"{condition}\" must have \"true\" or \"false\" as fourth part. Example: \"FIELD:myField:REQ:true"
                            ),
                        ));
                    }
                },
                ">" | "<" | ">=" | "<=" | "BIT" | "!BIT" => {
                    if !can_be_interpreted_as_integer(&Value::from(operand.as_str())) {
                        return Err(runtime(
                            1481456806,
                            format!(
                                "Field condition \"{condition}\" with comparison operator {operator} must have a number as fourth part, {operand} given. Example: \"FIELD:myField:>:42\""
                            ),
                        ));
                    }
                    named.insert("operand", to_int(&Value::from(operand.as_str())));
                }
                "-" | "!-" => {
                    let bounds = trim_explode("-", &operand, false);
                    let minimum = bounds.first().cloned().unwrap_or_default();
                    let maximum = bounds.get(1).cloned().unwrap_or_default();
                    if !can_be_interpreted_as_integer(&Value::from(minimum.as_str()))
                        || !can_be_interpreted_as_integer(&Value::from(maximum.as_str()))
                    {
                        return Err(runtime(
                            1481457277,
                            format!(
                                "Field condition \"{condition}\" with comparison operator {operator} must have two numbers as fourth part, separated by dash, {operand} given. Example: \"FIELD:myField:-:1-3\""
                            ),
                        ));
                    }
                    named.insert("operand", "");
                    named.insert("min", to_int(&Value::from(minimum.as_str())));
                    named.insert("max", to_int(&Value::from(maximum.as_str())));
                }
                "IN" | "!IN" | "=" | "!=" => named.insert("operand", operand.as_str()),
                _ => {
                    return Err(runtime(
                        1745918372,
                        format!(
                            "Field condition \"{condition}\" must have a valid operator as third part, invalid one given. Valid operators are: \"REQ\", \">\", \"<\", \">=\", \"<=\", \"-\", \"!-\", \"=\", \"!=\", \"IN\", \"!IN\", \"BIT\", \"!BIT\". Example: \"FIELD:myField:=:4\""
                        ),
                    ));
                }
            }
            named.insert(
                "fieldValue",
                row.get(&Key::from(field.as_str()))
                    .cloned()
                    .unwrap_or(Value::Null),
            );
        }
        "HIDE_FOR_NON_ADMINS" => {}
        "REC" => {
            if empty(1) || part(1).as_deref() != Some("NEW") {
                return Err(runtime(
                    1481384784,
                    format!(
                        "Record condition \"{condition}\" must contain \"NEW\" keyword: either \"REC:NEW:true\" or \"REC:NEW:false\""
                    ),
                ));
            }
            if empty(2) {
                return Err(runtime(
                    1481384947,
                    format!(
                        "Record condition \"{condition}\" must have an operand \"true\" or \"false\", none given. Example: \"REC:NEW:true\""
                    ),
                ));
            }
            match part(2).unwrap_or_default().to_lowercase().as_str() {
                "true" => named.insert("isNew", true),
                "false" => named.insert("isNew", false),
                operand => {
                    return Err(runtime(
                        1481385173,
                        format!(
                            "Record condition \"{condition}\" must have an operand \"true\" or \"false, example \"REC:NEW:true\", given: {operand}"
                        ),
                    ));
                }
            }
            let Some(uid) = row.get(&Key::from("uid")) else {
                return Err(runtime(
                    1481467208,
                    "Required ['databaseRow']['uid'] not found in data array".into(),
                ));
            };
            named.insert("uid", uid.clone());
        }
        "VERSION" => {
            if empty(1) || part(1).as_deref() != Some("IS") {
                return Err(runtime(
                    1481383660,
                    format!(
                        "Version condition \"{condition}\" must contain \"IS\" keyword: either \"VERSION:IS:false\" or \"VERSION:IS:true\""
                    ),
                ));
            }
            if empty(2) {
                return Err(runtime(
                    1481383888,
                    format!(
                        "Version condition \"{condition}\" must have an operand \"true\" or \"false\", none given. Example: \"VERSION:IS:true"
                    ),
                ));
            }
            match part(2).unwrap_or_default().to_lowercase().as_str() {
                "true" => named.insert("isVersion", true),
                "false" => named.insert("isVersion", false),
                operand => {
                    return Err(runtime(
                        1481384123,
                        format!(
                            "Version condition \"{condition}\" must have a \"true\" or \"false\" operand, example \"VERSION:IS:true\", given: {operand}"
                        ),
                    ));
                }
            }
            let Some(uid) = row.get(&Key::from("uid")) else {
                return Err(runtime(
                    1481469854,
                    "Required ['databaseRow']['uid'] not found in data array".into(),
                ));
            };
            named.insert("uid", uid.clone());
            for field in ["t3ver_oid", "pid", "_ORIG_pid"] {
                if let Some(value) = row.get(&Key::from(field)) {
                    named.insert(field, value.clone());
                }
            }
        }
        "USER" => {
            if empty(1) {
                return Err(runtime(
                    1481382954,
                    format!(
                        "User function condition \"{condition}\" must have a user function defined a second part, none given. Correct format is USER:\\My\\User\\Func->match:more:arguments, given: {condition}"
                    ),
                ));
            }
            named.insert("function", part(1).unwrap_or_default());
        }
        _ => {
            return Err(runtime(
                1481381950,
                format!(
                    "Unknown condition rule type \"{kind}\" with display condition \"{condition}\"."
                ),
            ));
        }
    }
    Ok(named)
}

/// `array_shift()` of single-valued arrays, as the comparisons do.
fn single_value(value: &Value) -> Value {
    match value {
        Value::Array(array) if array.len() <= 1 => {
            array.values().next().cloned().unwrap_or(Value::Null)
        }
        other => other.clone(),
    }
}

/// `matchFieldCondition()`.
fn match_field_condition(condition: &Array) -> bool {
    let operator = string_of(condition, "operator");
    let operand = condition
        .get(&Key::from("operand"))
        .cloned()
        .unwrap_or(Value::Null);
    let field_value = condition
        .get(&Key::from("fieldValue"))
        .cloned()
        .unwrap_or(Value::Null);
    let negate = operator.starts_with('!');
    match operator.as_str() {
        "REQ" => {
            let value = single_value(&field_value);
            if operand.to_bool() {
                value.to_bool()
            } else {
                !value.to_bool()
            }
        }
        ">" => compare(&single_value(&field_value), &operand) > 0,
        "<" => compare(&single_value(&field_value), &operand) < 0,
        ">=" => {
            let value = single_value(&field_value);
            !value.is_null() && compare(&value, &operand) >= 0
        }
        "<=" => compare(&single_value(&field_value), &operand) <= 0,
        "-" | "!-" => {
            let value = single_value(&field_value);
            let min = condition
                .get(&Key::from("min"))
                .cloned()
                .unwrap_or(Value::Null);
            let max = condition
                .get(&Key::from("max"))
                .cloned()
                .unwrap_or(Value::Null);
            let result = compare(&value, &min) >= 0 && compare(&value, &max) <= 0;
            result != negate
        }
        "=" | "!=" => loose_equals(&single_value(&field_value), &operand) != negate,
        "IN" | "!IN" => {
            let operand = to_string(&operand);
            let result = match &field_value {
                Value::Array(values) => {
                    let list = trim_explode(",", &operand, false);
                    values
                        .values()
                        .any(|value| list.contains(&to_string(value)))
                }
                other => typo3_backend_utility::php::in_list(&operand, &to_string(other)),
            };
            result != negate
        }
        "BIT" | "!BIT" => ((to_int(&field_value) & to_int(&operand)) != 0) != negate,
        _ => false,
    }
}
