//! The operations, conditions and dynamic values of `docs/Configuration.md`.

use typo3_php::datetime::DateTime;

use crate::array::{self, entry, get, replace_recursive, unset, writable};
use crate::extension_management as management;
use crate::localconf::Localconf;
use crate::{Array, Error, Instance, Key, Value};

/// What operations read and change.
pub struct Context<'a> {
    pub instance: Instance<'a>,
    pub tca: Array,
    /// Set before there is a TCA: the operations change `TYPO3_CONF_VARS` then, which is used
    /// instead of that of the instance.
    pub localconf: Option<Localconf>,
}

impl Context<'_> {
    fn conf(&self) -> &Array {
        self.localconf
            .as_ref()
            .map_or(self.instance.conf, |localconf| &localconf.conf)
    }

    /// The value a reference such as `{conf: [BE, passwordPolicy]}` points to, `None` if it is
    /// missing or null.
    fn reference(&self, reference: &Value) -> Result<Option<Value>, Error> {
        let (kind, argument) = single(reference, "a reference")?;
        match kind {
            "conf" => Ok(get(self.conf(), &path(argument)?).cloned()),
            "env" => {
                let name = argument
                    .as_str()
                    .ok_or_else(|| Error::new("\"env\" needs the name of a variable"))?;
                Ok(self
                    .instance
                    .env
                    .get(name)
                    .map(|value| value.as_str().into()))
            }
            "tca" if self.localconf.is_some() => Err(Error::new(
                "there is no TCA in ext_localconf and in the settings",
            )),
            "tca" => Ok(get(&self.tca, &path(argument)?).cloned()),
            "extensionConfiguration" => {
                let mut keys = vec![Key::from("EXTENSIONS")];
                keys.extend(path(argument)?);
                get(self.conf(), &keys).cloned().map(Some).ok_or_else(|| {
                    Error::new(format!(
                        "extension configuration {} does not exist",
                        show(&keys[1..])
                    ))
                })
            }
            "rust" => function(self, argument.as_str().unwrap_or_default()).map(Some),
            kind => Err(Error::new(format!("unknown reference \"{kind}\""))),
        }
    }

    fn condition(&self, condition: &Value) -> Result<bool, Error> {
        let (kind, argument) = single(condition, "a condition")?;
        let list = || {
            argument
                .as_array()
                .filter(|list| list.is_list())
                .ok_or_else(|| Error::new(format!("\"{kind}\" needs a list of conditions")))
        };
        match kind {
            "extension" => argument
                .as_str()
                .map(|key| self.instance.packages.is_active(key))
                .ok_or_else(|| Error::new("\"extension\" needs an extension key")),
            "context" => argument
                .as_str()
                .filter(|context| {
                    let root = context.split('/').next().unwrap_or_default();
                    ["Development", "Production", "Testing"].contains(&root)
                })
                .map(|context| {
                    let rest = self.instance.context.strip_prefix(context);
                    rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
                })
                .ok_or_else(|| {
                    Error::new(
                        "\"context\" needs Development, Production or Testing, or a sub-context",
                    )
                }),
            "isset" => Ok(self.reference(argument)?.is_some()),
            "isArray" => Ok(matches!(self.reference(argument)?, Some(Value::Array(_)))),
            "enabled" => Ok(self
                .reference(argument)?
                .is_some_and(|value| value.truthy())),
            "not" => Ok(!self.condition(argument)?),
            "all" => {
                for condition in list()?.values() {
                    if !self.condition(condition)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            "any" => {
                for condition in list()?.values() {
                    if self.condition(condition)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            kind => Err(Error::new(format!("unknown condition \"{kind}\""))),
        }
    }
}

/// The functions of PHP for lists with parts that are only known when the operation runs.
const LISTS: [&str; 3] = ["$arrayMerge", "$arrayReplace", "$arrayAdd"];

/// `array_merge()`, `array_replace()` and `+`; `None` for any other key.
pub(crate) fn join(name: &str, lists: &[Array]) -> Option<Array> {
    let mut result = Array::new();
    for list in lists {
        match name {
            "$arrayMerge" => result = array::merge(&result, list),
            "$arrayReplace" => {
                for (key, value) in list.iter() {
                    result.insert(key.clone(), value.clone());
                }
            }
            "$arrayAdd" => {
                for (key, value) in list.iter() {
                    if !result.contains_key(key.clone()) {
                        result.insert(key.clone(), value.clone());
                    }
                }
            }
            _ => return None,
        }
    }
    LISTS.contains(&name).then_some(result)
}

/// References, and `mktime()` with its six numbers, which depends on the time zone.
const FUNCTIONS: [&str; 3] = ["$get", "$if", "$mktime"];

/// Whether a value is only known when the operation runs.
pub fn is_computed(value: &Array) -> bool {
    let is_key = |key: &&str| value.contains_key(*key);
    value.len() == 1 && FUNCTIONS.iter().chain(&LISTS).any(is_key)
}

/// Replaces `$get`, `$if` and the functions in a value.
pub fn evaluate(context: &Context, value: &Value) -> Result<Value, Error> {
    let Value::Array(array) = value else {
        return Ok(value.clone());
    };
    if array.len() == 1 {
        if let Some(get) = array.get("$get") {
            return get_value(context, get);
        }
        if let Some(choice) = array.get("$if") {
            let arguments = Arguments::new("$if", choice, &["when", "then", "else"])?;
            let key = if context.condition(arguments.required("when")?)? {
                "then"
            } else {
                "else"
            };
            return evaluate(context, arguments.required(key)?);
        }
        if let Some(Value::Array(numbers)) = array.get("$mktime") {
            let numbers = numbers.values().map(|number| match number {
                Value::Int(number) if number.abs() < 1_000_000 => Some(*number),
                _ => None,
            });
            let numbers = numbers.collect::<Option<Vec<_>>>();
            let numbers = numbers.and_then(|numbers| <[i64; 6]>::try_from(numbers).ok());
            let numbers = numbers.ok_or_else(|| {
                Error::new("\"$mktime\" takes hour, minute, second, month, day and year")
            })?;
            return Ok(Value::Int(context.instance.timezone.mktime(numbers)));
        }
        if let Some((name, Value::Array(lists))) = LISTS
            .iter()
            .find_map(|name| Some((*name, array.get(*name)?)))
        {
            let lists = lists.values().map(|list| match evaluate(context, list)? {
                Value::Array(list) => Ok(list),
                _ => Err(Error::new(format!("\"{name}\" takes a list of lists"))),
            });
            let result = join(name, &lists.collect::<Result<Vec<_>, _>>()?);
            return Ok(result.unwrap_or_default().into());
        }
    }
    if let Some(key) = FUNCTIONS
        .iter()
        .chain(&LISTS)
        .find(|key| array.contains_key(**key))
    {
        return Err(Error::new(format!("\"{key}\" must be the only key")));
    }
    let mut result = Array::new();
    for (key, value) in array.iter() {
        result.insert(key.clone(), evaluate(context, value)?);
    }
    Ok(Value::Array(result))
}

fn get_value(context: &Context, argument: &Value) -> Result<Value, Error> {
    let mut reference = argument.as_array().cloned().unwrap_or_default();
    let default = reference.remove("default");
    let reference = Value::Array(reference);
    if let Some(value) = context.reference(&reference)? {
        return Ok(value);
    }
    match default {
        Some(default) => evaluate(context, &default),
        None => {
            let (kind, argument) = single(&reference, "a reference")?;
            if let Some(name) = argument.as_str() {
                return Err(Error::new(format!(
                    "{kind} {name} is missing and has no default"
                )));
            }
            Err(Error::new(format!(
                "{kind} {} is missing and has no default",
                show(&path(argument)?)
            )))
        }
    }
}

/// Values only code can provide.
fn function(context: &Context, name: &str) -> Result<Value, Error> {
    match name {
        "time" => Ok(Value::Int(context.instance.now)),
        "systemLocales" => {
            let items = context.instance.locales.iter().map(|locale| {
                let item = ["label", "value"].map(|key| (Key::from(key), locale.as_str().into()));
                Value::Array(item.into_iter().collect())
            });
            Ok(Value::Array(Array::list(items)))
        }
        name => Err(Error::new(format!("unknown Rust function \"{name}\""))),
    }
}

/// `mktime($hour, 0, 0, $month, $day, $year)` for midnight in the time zone of the instance.
pub(crate) fn midnight(instance: Instance, days_since_1970: i64) -> i64 {
    DateTime::from_local(days_since_1970 * 86_400, instance.timezone).timestamp
}

/// Runs the operations of a file, `None` for a file without any.
pub fn run(context: &mut Context, operations: &Value) -> Result<(), Error> {
    if operations.is_null() {
        return Ok(());
    }
    let list = operations
        .as_array()
        .filter(|list| list.is_list())
        .ok_or_else(|| Error::new("expected a list of operations"))?;
    for (index, operation) in list.values().enumerate() {
        run_one(context, operation).map_err(|error| error.at(format!("entry {}", index + 1)))?;
    }
    Ok(())
}

fn run_one(context: &mut Context, entry: &Value) -> Result<(), Error> {
    let mut operation = entry.as_array().cloned().unwrap_or_default();
    let otherwise = operation.remove("else");
    match operation.remove("when") {
        Some(condition) => {
            if !context
                .condition(&condition)
                .map_err(|error| error.at("when"))?
            {
                let otherwise = otherwise.unwrap_or(Value::Null);
                return run(context, &otherwise).map_err(|error| error.at("else"));
            }
        }
        None if otherwise.is_some() => return Err(Error::new("\"else\" needs \"when\"")),
        None => {}
    }
    let operation = Value::Array(operation);
    let (name, argument) = single(&operation, "an operation")?;
    if name == "operations" {
        return run(context, argument);
    }
    let argument = evaluate(context, argument).map_err(|error| error.at(name))?;
    apply(context, name, &argument).map_err(|error| error.at(name))
}

fn apply(context: &mut Context, name: &str, argument: &Value) -> Result<(), Error> {
    let root = match &mut context.localconf {
        Some(localconf) => &mut localconf.conf,
        None => &mut context.tca,
    };
    let arguments = |names| Arguments::new(name, argument, names);
    match name {
        "set" => {
            let arguments = arguments(&["path", "value"])?;
            *entry(root, &path(arguments.required("path")?)?)? =
                arguments.required("value")?.clone();
        }
        "setIfEmpty" => {
            let arguments = arguments(&["path", "value"])?;
            let path = path(arguments.required("path")?)?;
            if !get(root, &path).is_some_and(Value::truthy) {
                *entry(root, &path)? = arguments.required("value")?.clone();
            }
        }
        "unset" => {
            let path = path(arguments(&["path"])?.required("path")?)?;
            if path.is_empty() {
                return Err(Error::new("the path is empty"));
            }
            unset(root, &path);
        }
        "append" => {
            let arguments = arguments(&["path", "value"])?;
            let list = entry(root, &path(arguments.required("path")?)?)?;
            writable(list)?.push(arguments.required("value")?.clone());
        }
        "concat" => {
            let arguments = arguments(&["path", "value"])?;
            let value = arguments.string("value")?;
            let path = path(arguments.required("path")?)?;
            match entry(root, &path)? {
                Value::String(text) => text.push_str(&value),
                text @ Value::Null => *text = value.into(),
                other => {
                    let message = format!("{} is of type {}", show(&path), other.gettype());
                    return Err(Error::new(message));
                }
            }
        }
        "merge" => {
            let arguments = arguments(&["path", "value"])?;
            let path = path(arguments.required("path")?)?;
            let value = arguments.array("value")?;
            if path.is_empty() {
                replace_recursive(root, &value);
                return Ok(());
            }
            // A missing value is a TypeError in PHP
            if get(root, &path).is_none() {
                return Err(Error::new(format!("{} does not exist", show(&path))));
            }
            match entry(root, &path)? {
                Value::Array(array) => replace_recursive(array, &value),
                _ => return Err(Error::new(format!("{} is not an array", show(&path)))),
            }
        }
        _ => match &mut context.localconf {
            Some(localconf) => return apply_to_localconf(localconf, name, argument),
            None => return apply_to_tca(context, name, argument),
        },
    }
    Ok(())
}

fn apply_to_localconf(
    localconf: &mut Localconf,
    name: &str,
    argument: &Value,
) -> Result<(), Error> {
    let arguments = |names| Arguments::new(name, argument, names);
    match name {
        "addTypoScript" => {
            let arguments = arguments(&[
                "key",
                "type",
                "content",
                "afterStaticUid",
                "includeInSiteSets",
            ])?;
            let after_static_uid = match arguments.values.get("afterStaticUid") {
                None => Value::Int(0),
                Some(uid @ (Value::Int(_) | Value::String(_))) => uid.clone(),
                Some(_) => {
                    return Err(Error::new(
                        "parameter \"afterStaticUid\" must be a number or a string",
                    ));
                }
            };
            management::add_typo_script(
                &mut localconf.conf,
                &arguments.string("key")?,
                &arguments.string("type")?,
                &arguments.string("content")?,
                &after_static_uid,
                arguments.bool_or("includeInSiteSets", true)?,
            )?;
        }
        "addTypoScriptSetup" | "addTypoScriptConstants" => {
            let arguments = arguments(&["content", "includeInSiteSets"])?;
            let kind = if name == "addTypoScriptSetup" {
                "setup"
            } else {
                "constants"
            };
            management::add_default_typo_script(
                &mut localconf.conf,
                kind,
                &arguments.string("content")?,
                arguments.bool_or("includeInSiteSets", true)?,
            )?;
        }
        "addService" => {
            let arguments = arguments(&["extKey", "serviceType", "serviceKey", "info"])?;
            management::add_service(
                localconf,
                &arguments.string("extKey")?,
                &arguments.string("serviceType")?,
                &arguments.string("serviceKey")?,
                arguments.array("info")?,
            )?;
        }
        "configurePlugin" => {
            let arguments = arguments(&[
                "extensionName",
                "pluginName",
                "controllerActions",
                "nonCacheableControllerActions",
                "pluginType",
            ])?;
            management::configure_plugin(
                &mut localconf.conf,
                &arguments.string("extensionName")?,
                &arguments.string("pluginName")?,
                &arguments.array("controllerActions")?,
                &arguments.array_or_empty("nonCacheableControllerActions")?,
                arguments
                    .nullable_string_or("pluginType", "CType")?
                    .as_deref()
                    .unwrap_or("CType"),
            )?;
        }
        _ => return Err(Error::new("unknown operation for TYPO3_CONF_VARS")),
    }
    Ok(())
}

fn apply_to_tca(context: &mut Context, name: &str, argument: &Value) -> Result<(), Error> {
    let tca = &mut context.tca;
    let arguments = |names| Arguments::new(name, argument, names);
    match name {
        "addTCAcolumns" => {
            let arguments = arguments(&["table", "columnArray"])?;
            management::add_tca_columns(
                tca,
                &arguments.string("table")?,
                &arguments.array("columnArray")?,
            );
        }
        "addToAllTCAtypes" => {
            let arguments = arguments(&["table", "newFieldsString", "typeList", "position"])?;
            management::add_to_all_tca_types(
                tca,
                &arguments.string("table")?,
                &arguments.string("newFieldsString")?,
                &arguments.string_or("typeList", "")?,
                &arguments.string_or("position", "")?,
            )?;
        }
        "addFieldsToPalette" => {
            let arguments = arguments(&["table", "palette", "addFields", "insertionPosition"])?;
            management::add_fields_to_palette(
                tca,
                &arguments.string("table")?,
                &arguments.string("palette")?,
                &arguments.string("addFields")?,
                &arguments.string_or("insertionPosition", "")?,
            )?;
        }
        "addTcaSelectItem" => {
            let arguments = arguments(&[
                "table",
                "field",
                "item",
                "relativeToField",
                "relativePosition",
            ])?;
            management::add_tca_select_item(
                tca,
                &arguments.string("table")?,
                &arguments.string("field")?,
                arguments.array("item")?,
                &arguments.string_or("relativeToField", "")?,
                &arguments.string_or("relativePosition", "")?,
            )?;
        }
        "addTcaSelectItemGroup" => {
            let arguments = arguments(&["table", "field", "groupId", "groupLabel", "position"])?;
            management::add_tca_select_item_group(
                tca,
                &arguments.string("table")?,
                &arguments.string("field")?,
                &arguments.string("groupId")?,
                &arguments.string("groupLabel")?,
                &arguments
                    .nullable_string_or("position", "bottom")?
                    .unwrap_or_default(),
            )?;
        }
        "addRecordType" => {
            let arguments = arguments(&[
                "item",
                "showItemList",
                "additionalTypeInformation",
                "position",
                "table",
            ])?;
            management::add_record_type(
                tca,
                &arguments.array("item")?,
                &arguments.string("showItemList")?,
                arguments.array_or_empty("additionalTypeInformation")?,
                &arguments.string_or("position", "")?,
                &arguments.string_or("table", "tt_content")?,
            )?;
        }
        "addUserSetting" => {
            let arguments = arguments(&["fieldName", "fieldConfiguration", "insertionPosition"])?;
            management::add_user_setting(
                tca,
                &arguments.string("fieldName")?,
                arguments.array("fieldConfiguration")?,
                &arguments.string_or("insertionPosition", "")?,
            )?;
        }
        "addStaticFile" => {
            let arguments = arguments(&["extKey", "path", "title"])?;
            management::add_static_file(
                tca,
                &arguments.string("extKey")?,
                &arguments.string("path")?,
                &arguments.string("title")?,
            )?;
        }
        "addPlugin" => {
            let arguments = arguments(&["itemArray", "flexForm"])?;
            management::add_plugin(
                tca,
                &arguments.array("itemArray")?,
                &arguments.string_or("flexForm", "")?,
            )?;
        }
        "registerPageTSConfigFile" => {
            let arguments = arguments(&["extKey", "filePath", "title"])?;
            management::register_page_ts_config_file(
                tca,
                &arguments.string("extKey")?,
                &arguments.string("filePath")?,
                &arguments.string("title")?,
            )?;
        }
        "registerPlugin" => {
            let arguments = arguments(&[
                "extensionName",
                "pluginName",
                "pluginTitle",
                "pluginIcon",
                "group",
                "pluginDescription",
                "flexForm",
            ])?;
            management::register_plugin(
                tca,
                &arguments.string("extensionName")?,
                &arguments.string("pluginName")?,
                &arguments.string("pluginTitle")?,
                arguments
                    .nullable_string_or("pluginIcon", "content-plugin")?
                    .as_deref(),
                arguments.nullable_string_or("group", "plugins")?.as_deref(),
                &arguments.string_or("pluginDescription", "")?,
                &arguments.string_or("flexForm", "")?,
            )?;
        }
        "rust" => match argument.as_str().unwrap_or_default() {
            "addFileStorageDrivers" => {
                management::add_file_storage_drivers(tca, context.instance.conf)?
            }
            name => return Err(Error::new(format!("unknown Rust function \"{name}\""))),
        },
        _ => return Err(Error::new("unknown operation for the TCA")),
    }
    Ok(())
}

/// The only key of a mapping with its value.
fn single<'a>(value: &'a Value, what: &str) -> Result<(&'a str, &'a Value), Error> {
    let entries = value.as_array().filter(|array| array.len() == 1);
    match entries.and_then(|array| array.iter().next()) {
        Some((Key::String(name), value)) => Ok((name, value)),
        _ => Err(Error::new(format!("{what} needs exactly one name"))),
    }
}

/// A path is a list of keys.
fn path(value: &Value) -> Result<Vec<Key>, Error> {
    value
        .as_array()
        .filter(|list| list.is_list())
        .and_then(|list| {
            list.values()
                .map(|key| match key {
                    Value::Int(key) => Some(Key::Int(*key)),
                    Value::String(key) => Some(Key::from(key.as_str())),
                    _ => None,
                })
                .collect()
        })
        .ok_or_else(|| Error::new("a path is a list of strings and integers"))
}

fn show(path: &[Key]) -> String {
    let keys: Vec<String> = path.iter().map(Key::to_php_string).collect();
    format!("[{}]", keys.join(", "))
}

/// The named parameters of an operation.
struct Arguments<'a> {
    values: &'a Array,
}

impl<'a> Arguments<'a> {
    fn new(operation: &str, values: &'a Value, names: &[&str]) -> Result<Self, Error> {
        let values = values
            .as_array()
            .ok_or_else(|| Error::new(format!("\"{operation}\" needs parameters by name")))?;
        match values
            .keys()
            .find(|key| !key.as_str().is_some_and(|key| names.contains(&key)))
        {
            Some(key) => Err(Error::new(format!(
                "unknown parameter \"{}\"",
                key.to_php_string()
            ))),
            None => Ok(Self { values }),
        }
    }

    fn required(&self, name: &str) -> Result<&'a Value, Error> {
        self.values
            .get(name)
            .ok_or_else(|| Error::new(format!("parameter \"{name}\" is missing")))
    }

    fn string(&self, name: &str) -> Result<String, Error> {
        self.required(name)?
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| Error::new(format!("parameter \"{name}\" must be a string")))
    }

    fn string_or(&self, name: &str, default: &str) -> Result<String, Error> {
        if self.values.contains_key(name) {
            self.string(name)
        } else {
            Ok(default.to_string())
        }
    }

    fn bool_or(&self, name: &str, default: bool) -> Result<bool, Error> {
        match self.values.get(name) {
            None => Ok(default),
            Some(Value::Bool(value)) => Ok(*value),
            Some(_) => Err(Error::new(format!(
                "parameter \"{name}\" must be true or false"
            ))),
        }
    }

    fn nullable_string_or(&self, name: &str, default: &str) -> Result<Option<String>, Error> {
        match self.values.get(name) {
            Some(Value::Null) => Ok(None),
            _ => self.string_or(name, default).map(Some),
        }
    }

    fn array(&self, name: &str) -> Result<Array, Error> {
        self.required(name)?
            .as_array()
            .cloned()
            .ok_or_else(|| Error::new(format!("parameter \"{name}\" must be a mapping or a list")))
    }

    fn array_or_empty(&self, name: &str) -> Result<Array, Error> {
        if self.values.contains_key(name) {
            self.array(name)
        } else {
            Ok(Array::new())
        }
    }
}
