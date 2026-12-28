//! `EvaluateDisplayConditions` for the columns of a record and the sheets, fields and section
//! containers of flex forms (`displayCond`).

use typo3_backend_utility::php::can_be_interpreted_as_integer;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value, Warnings};

use super::flex::is_section;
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
        let is_flex = |configuration: &Array| {
            configuration
                .at(&["config", "type"])
                .map(to_string)
                .as_deref()
                == Some("flex")
        };
        let find = |field: &str| Ok(row.get(&Key::from(field)).cloned().unwrap_or(Value::Null));
        let mut parsed: Vec<(Vec<String>, Array)> = Vec::new();
        for (name, configuration) in columns.iter() {
            if let Value::Array(configuration) = configuration
                && let Some(condition) = configuration
                    .get(&Key::from("displayCond"))
                    .filter(|v| !v.is_null())
            {
                parsed.push((
                    vec![key_string(name)],
                    parse_condition_recursive(condition, &row, &find)?,
                ));
            }
        }
        for (name, configuration) in columns.iter() {
            if let Value::Array(configuration) = configuration
                && is_flex(configuration)
            {
                let name = key_string(name);
                let sheets = configuration
                    .array_at(&["config", "ds", "sheets"])
                    .cloned()
                    .unwrap_or_default();
                parse_flex_conditions(&name, &sheets, &row, &mut parsed)?;
            }
        }
        // the parents come first: what is below a removed field or sheet is gone
        for (path, condition) in parsed {
            let mut keys = vec!["processedTca", "columns"];
            keys.extend(path.iter().map(String::as_str));
            if r.at(&keys).is_none() {
                continue;
            }
            // the condition of a sheet is part of its root element
            let condition_key: &[&str] = if path.len() == SHEET_PATH_LENGTH {
                &["ROOT", "displayCond"]
            } else {
                &["displayCond"]
            };
            if self.evaluate_condition_recursive(&condition)? {
                keys.extend(condition_key);
            }
            r.unset(&keys);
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
                let parameter = condition
                    .at(&["parameters", "0"])
                    .map(to_string)
                    .unwrap_or_default();
                match string_of(condition, "function").trim_start_matches('\\') {
                    "TYPO3\\CMS\\Core\\Hooks\\TcaDisplayConditions->isExtensionInstalled" => {
                        self.shell.scope.instance.packages.is_active(&parameter)
                    }
                    "TYPO3\\CMS\\Core\\Hooks\\TcaDisplayConditions->isRecordCurrentUser" => {
                        let uid = condition.at(&["record", "uid"]).map(to_int).unwrap_or(0);
                        let is_current = uid == self.user(|user| user.user_id().unwrap_or(0));
                        is_current == (parameter.is_empty() || parameter.to_lowercase() == "true")
                    }
                    function => {
                        let registry = &self.shell.scope.instance.extbase().registry;
                        let is_shown = registry.display_condition(function);
                        let is_shown = is_shown.map_err(crate::extbase::from_extbase_error)?;
                        let array = |name: &str| match condition.get(&Key::from(name)) {
                            Some(Value::Array(array)) => array.clone(),
                            _ => Array::new(),
                        };
                        let arguments = array("parameters");
                        let arguments: Vec<String> = arguments.values().map(to_string).collect();
                        crate::extbase::with_extbase(self.shell, |extbase| {
                            is_shown(extbase, &array("record"), &arguments)
                        })?
                    }
                }
            }
            _ => false,
        })
    }
}

/// The path of a flex form sheet: field, `config`, `ds`, `sheets` and its name.
const SHEET_PATH_LENGTH: usize = 5;

/// The field value a condition refers to (`findFieldValue()`).
type FindFieldValue<'f> = &'f dyn Fn(&str) -> Result<Value, Error>;

/// The conditions in the data structure of a flex form field: first those of the sheets, then
/// those of their fields, then those of the fields in section containers.
fn parse_flex_conditions(
    name: &str,
    sheets: &Array,
    row: &Array,
    parsed: &mut Vec<(Vec<String>, Array)>,
) -> Result<(), Error> {
    let values = row.array_at(&[name, "data"]).cloned().unwrap_or_default();
    let elements_of = |sheet: &Value| match sheet {
        Value::Array(sheet) => sheet.array_at(&["ROOT", "el"]).cloned().unwrap_or_default(),
        _ => Array::new(),
    };
    // "sheet.field" with the names it consists of
    let mut sheet_fields: Vec<(String, String, String)> = Vec::new();
    for (sheet, configuration) in sheets.iter() {
        let sheet = key_string(sheet);
        for (field, element) in elements_of(configuration).iter() {
            if matches!(element, Value::Array(element) if is_section(element)) {
                continue;
            }
            let field = key_string(field);
            let combined = format!("{sheet}.{field}");
            if let Some((_, other_sheet, other_field)) =
                sheet_fields.iter().find(|(key, _, _)| *key == combined)
            {
                return Err(runtime(
                    1481483061,
                    format!(
                        "Ambiguous sheet name and field name combination: Sheet \"{other_sheet}\" with field name \"{other_field}\" overlaps with sheet \"{sheet}\" and field name \"{field}\". Do not do that."
                    ),
                ));
            }
            sheet_fields.push((combined, sheet.clone(), field));
        }
    }
    let field_value = |sheet: &str, field: &str| {
        values
            .at(&[sheet, "lDEF", field, "vDEF"])
            .filter(|v| !v.is_null())
            .cloned()
    };
    let parent_value = |field: &str| {
        field
            .strip_prefix("parentRec.")
            .map(|field| row.get(&Key::from(field)).cloned().unwrap_or(Value::Null))
    };
    let sheet_field = |given: &str| sheet_fields.iter().find(|(key, _, _)| key == given);
    let base: Vec<String> = [name, "config", "ds", "sheets"].map(str::to_string).into();
    let path = |parts: &[&str]| -> Vec<String> {
        base.iter()
            .cloned()
            .chain(parts.iter().map(|part| part.to_string()))
            .collect()
    };
    let condition_of = |element: &Array| {
        element
            .get(&Key::from("displayCond"))
            .filter(|v| !v.is_null())
            .cloned()
    };
    let mut of_fields = Vec::new();
    let mut of_containers = Vec::new();
    for (sheet, configuration) in sheets.iter() {
        let sheet = key_string(sheet);
        if let Value::Array(configuration) = configuration
            && let Some(root) = configuration.array_at(&["ROOT"])
            && let Some(condition) = condition_of(root)
        {
            let find = |given: &str| {
                if let Some(value) = parent_value(given) {
                    return Ok(value);
                }
                let (other_sheet, field) = sheet_field(given)
                    .map(|(_, sheet, field)| (sheet.as_str(), field.as_str()))
                    .unwrap_or_default();
                if other_sheet == sheet {
                    return Err(runtime(
                        1481485705,
                        format!(
                            "Configuring displayCond to \"{given}\" on flex form sheet \"{sheet}\" referencing a value from the same sheet does not make sense."
                        ),
                    ));
                }
                field_value(other_sheet, field).ok_or_else(|| {
                    runtime(
                        1481488492,
                        format!(
                            "Flex form displayCond on sheet \"{sheet}\" references field \"{field}\" of sheet \"{other_sheet}\", but that field does not exist in current data structure"
                        ),
                    )
                })
            };
            parsed.push((
                path(&[&sheet]),
                parse_condition_recursive(&condition, row, &find)?,
            ));
        }
        let elements = elements_of(configuration);
        for (field, element) in elements.iter() {
            let Value::Array(element) = element else {
                continue;
            };
            let field = key_string(field);
            if let Some(condition) = condition_of(element) {
                let find = |given: &str| {
                    if let Some(value) = parent_value(given) {
                        return Ok(value);
                    }
                    if elements.contains_key(&Key::from(given)) {
                        return field_value(&sheet, given).ok_or_else(|| {
                            runtime(
                                1481492953,
                                format!(
                                    "Flex form displayCond on field \"{field}\" on flex form sheet \"{sheet}\" references field \"{given}\", but a field value does not exist in this sheet"
                                ),
                            )
                        });
                    }
                    match sheet_field(given) {
                        Some((_, sheet, field)) => {
                            Ok(field_value(sheet, field).unwrap_or(Value::Null))
                        }
                        None => Err(runtime(
                            1481496170,
                            format!(
                                "Flex form displayCond on field \"{field}\" on flex form sheet \"{sheet}\" references a field or field / sheet combination \"{given}\" that might be defined in given data structure but is not found in data values."
                            ),
                        )),
                    }
                };
                of_fields.push((
                    path(&[&sheet, "ROOT", "el", &field]),
                    parse_condition_recursive(&condition, row, &find)?,
                ));
            }
            if !is_section(element) {
                continue;
            }
            let children = element.array_at(&["children"]).cloned().unwrap_or_default();
            for (identifier, container) in children.iter() {
                let identifier = key_string(identifier);
                let Value::Array(container) = container else {
                    continue;
                };
                let container_elements = container.array_at(&["el"]).cloned().unwrap_or_default();
                let container_values = values
                    .array_at(&[&sheet, "lDEF", &field, "el", &identifier])
                    .cloned()
                    .unwrap_or_default();
                let container_type = container_values
                    .keys()
                    .next()
                    .map(key_string)
                    .unwrap_or_default();
                for (element_name, element) in container_elements.iter() {
                    let Value::Array(element) = element else {
                        continue;
                    };
                    let Some(condition) = condition_of(element) else {
                        continue;
                    };
                    let element_name = key_string(element_name);
                    let find = |given: &str| {
                        if let Some(value) = parent_value(given) {
                            return Ok(value);
                        }
                        let local = given
                            .strip_prefix(&format!("{sheet}."))
                            .filter(|local| container_elements.contains_key(&Key::from(*local)))
                            .unwrap_or(given);
                        if container_elements.contains_key(&Key::from(local)) {
                            return Ok(container_values
                                .at(&[&container_type, "el", local, "vDEF"])
                                .cloned()
                                .unwrap_or(Value::Null));
                        }
                        if elements.contains_key(&Key::from(given)) {
                            return Ok(field_value(&sheet, given).unwrap_or(Value::Null));
                        }
                        match sheet_field(given) {
                            Some((_, sheet, field)) => {
                                Ok(field_value(sheet, field).unwrap_or(Value::Null))
                            }
                            None => Err(runtime(
                                1481634649,
                                format!(
                                    "Flex form displayCond on section container field \"{element_name}\" of container type \"{container_type}\" on flex form sheet \"{sheet}\" references a field or field / sheet combination \"{given}\" that might be defined in given data structure but is not found in data values."
                                ),
                            )),
                        }
                    };
                    of_containers.push((
                        path(&[
                            &sheet,
                            "ROOT",
                            "el",
                            &field,
                            "children",
                            &identifier,
                            "el",
                            &element_name,
                        ]),
                        parse_condition_recursive(&condition, row, &find)?,
                    ));
                }
            }
        }
    }
    parsed.extend(of_fields);
    parsed.extend(of_containers);
    Ok(())
}

/// `parseConditionRecursive()`.
fn parse_condition_recursive(
    condition: &Value,
    row: &Array,
    find: FindFieldValue<'_>,
) -> Result<Array, Error> {
    match condition {
        Value::String(_) => parse_single_condition_string(&to_string(condition), row, find),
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
                        subs.push(parse_condition_recursive(
                            &Value::Array(wrapped),
                            row,
                            find,
                        )?);
                    } else {
                        subs.push(parse_condition_recursive(single, row, find)?);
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

/// `parseSingleConditionString()`.
fn parse_single_condition_string(
    condition: &str,
    row: &Array,
    find: FindFieldValue<'_>,
) -> Result<Array, Error> {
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
            named.insert("fieldValue", find(&field)?);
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
            let mut parameters: Vec<String> = part(2).into_iter().collect();
            if let Some(more) = part(3) {
                parameters.extend(trim_explode(":", &more, false));
            }
            let parameters: Array = parameters.into_iter().map(Value::from).collect();
            named.insert("parameters", parameters);
            named.insert("record", row.clone());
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
