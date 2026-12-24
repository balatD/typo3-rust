//! `TYPO3\CMS\Core\Site\Set`: set definitions read from `Configuration/Sets/*/config.yaml`
//! of active packages (`YamlSetDefinitionProvider`, `AbstractServiceProvider::configureSetCollector()`),
//! their dependency ordering (`SetRegistry`, `DependencyOrderingService`) and categories.

use indexmap::IndexMap;
use typo3_core::php::{basename, compare_regular, dirname};

use crate::settings::{
    Category, CategoryDefinition, Parameter, SettingDefinition, accumulate_categories,
    check_construction, validate_definition,
};
use crate::value::{Array, Key, Value, json_encode};
use crate::yaml_loader::{ALLOW_EMPTY_FILE, PROCESS_IMPORTS, YAML_PARSE_EXCEPTION, YamlFileLoader};
use crate::{Context, Error, yaml};

/// `SetError`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetError {
    NotFound,
    MissingDependency,
    CircularDependency,
    InvalidSettingsDefinitions,
    InvalidCategoryDefinitions,
    InvalidSettings,
    InvalidRouteEnhancers,
    InvalidSet,
}

impl SetError {
    /// The enum's backing value.
    pub fn value(self) -> &'static str {
        match self {
            SetError::NotFound => "not-found",
            SetError::MissingDependency => "missing-dependency",
            SetError::CircularDependency => "circular-dependency",
            SetError::InvalidSettingsDefinitions => "invalid-settings-definitions",
            SetError::InvalidCategoryDefinitions => "invalid-category-definitions",
            SetError::InvalidSettings => "invalid-settings",
            SetError::InvalidRouteEnhancers => "invalid-route-enhancers",
            SetError::InvalidSet => "invalid-set",
        }
    }
}

impl SetError {
    /// `getLabel()`.
    pub fn label(self) -> String {
        let key = match self {
            SetError::NotFound => "notFound",
            SetError::MissingDependency => "missingDependency",
            SetError::CircularDependency => "circularDependency",
            SetError::InvalidSettingsDefinitions => "invalidSettingsDefinitions",
            SetError::InvalidCategoryDefinitions => "invalidCategoryDefinitions",
            SetError::InvalidSettings => "invalidSettings",
            SetError::InvalidRouteEnhancers => "invalidRouteEnhancers",
            SetError::InvalidSet => "invalidSet",
        };
        format!("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:error.siteSet.{key}")
    }
}

/// An entry of `getInvalidSets()`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidSet {
    pub error: SetError,
    pub name: String,
    pub context: String,
}

/// `SetDefinition`.
#[derive(Debug, Clone, PartialEq)]
pub struct SetDefinition {
    pub name: String,
    pub label: String,
    pub dependencies: Vec<String>,
    pub optional_dependencies: Vec<String>,
    pub settings_definitions: Vec<SettingDefinition>,
    pub category_definitions: Vec<CategoryDefinition>,
    pub typoscript: Option<String>,
    pub pagets: Option<String>,
    pub settings: Array,
    pub hidden: bool,
    pub route_enhancers: Array,
}

const SET_DEFINITION_PARAMETERS: &[Parameter] = &[
    Parameter {
        name: "name",
        types: &["string"],
        nullable: false,
        optional: false,
    },
    Parameter {
        name: "label",
        types: &["string"],
        nullable: false,
        optional: false,
    },
    Parameter {
        name: "dependencies",
        types: &["array"],
        nullable: false,
        optional: true,
    },
    Parameter {
        name: "optionalDependencies",
        types: &["array"],
        nullable: false,
        optional: true,
    },
    Parameter {
        name: "settingsDefinitions",
        types: &["array"],
        nullable: false,
        optional: true,
    },
    Parameter {
        name: "categoryDefinitions",
        types: &["array"],
        nullable: false,
        optional: true,
    },
    Parameter {
        name: "typoscript",
        types: &["string"],
        nullable: true,
        optional: true,
    },
    Parameter {
        name: "pagets",
        types: &["string"],
        nullable: true,
        optional: true,
    },
    Parameter {
        name: "settings",
        types: &["array"],
        nullable: false,
        optional: true,
    },
    Parameter {
        name: "hidden",
        types: &["bool"],
        nullable: false,
        optional: true,
    },
    Parameter {
        name: "routeEnhancers",
        types: &["array"],
        nullable: false,
        optional: true,
    },
];

/// The exceptions `YamlSetDefinitionProvider::get()` throws for a set, by the `SetError`
/// `configureSetCollector()` maps them to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetException {
    pub error: SetError,
    pub code: i64,
    pub message: String,
    pub set_name: String,
}

impl SetException {
    fn new(error: SetError, code: i64, message: impl Into<String>, set_name: &str) -> Self {
        Self {
            error,
            code,
            message: message.into(),
            set_name: set_name.to_string(),
        }
    }
}

/// A failure upstream does not catch while collecting sets (a PHP `Error` or an uncaught
/// exception), which aborts the container build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetFailure {
    Invalid(SetException),
    Fatal(Error),
}

impl From<SetException> for SetFailure {
    fn from(exception: SetException) -> Self {
        SetFailure::Invalid(exception)
    }
}

/// `YamlSetDefinitionProvider`.
pub struct YamlSetDefinitionProvider<'a> {
    pub context: &'a Context,
}

impl YamlSetDefinitionProvider<'_> {
    /// `get()`: `file_name` is the path of a `config.yaml`, `virtual_set_path` the
    /// "EXT:…/" path reported in messages and used for labels and TypoScript.
    pub fn get(
        &self,
        file_name: &str,
        virtual_set_path: Option<&str>,
    ) -> Result<SetDefinition, SetFailure> {
        let environment = &self.context.environment;
        let path = dirname(file_name);
        let virtual_set_path = virtual_set_path.map_or_else(|| format!("{path}/"), str::to_string);
        let source = format!("{virtual_set_path}{}", basename(file_name));
        let parsed = parse_file(self.context, file_name, false).map_err(|message| {
            SetException::new(
                SetError::InvalidSet,
                1711024370,
                format!("Failed to parse set definition from \"{source}\": {message}"),
                "",
            )
        })?;
        let mut set = match parsed {
            Value::Array(set) if !set.is_list() => set,
            _ => {
                return Err(SetException::new(
                    SetError::InvalidSet,
                    1792484344,
                    format!("Invalid set definition in \"{source}\": Expected a mapping"),
                    "",
                )
                .into());
            }
        };
        if !matches!(set.get("name"), None | Some(Value::Null | Value::String(_))) {
            return Err(SetException::new(
                SetError::InvalidSet,
                1792484345,
                format!("Invalid set definition in \"{source}\": \"name\" must be a string"),
                "",
            )
            .into());
        }
        let set_name = set
            .get("name")
            .map(Value::to_php_string)
            .unwrap_or_default();

        let definitions_file = format!("{path}/settings.definitions.yaml");
        if environment.is_file(&definitions_file) {
            let source = format!("{virtual_set_path}settings.definitions.yaml");
            let parsed = parse_file(self.context, &definitions_file, true).map_err(|_| {
                SetException::new(
                    SetError::InvalidSettingsDefinitions,
                    1711024374,
                    format!("Invalid settings definition. Source: {source}"),
                    &set_name,
                )
            })?;
            let property = |name: &str| match &parsed {
                Value::Object(object) => object.get(name).cloned(),
                _ => None,
            };
            let Some(Value::Object(settings)) = property("settings") else {
                return Err(SetException::new(
                    SetError::InvalidSettingsDefinitions,
                    1711024378,
                    format!("Missing \"settings\" key in settings definitions. Source: {source}"),
                    &set_name,
                )
                .into());
            };
            set.insert(
                "settingsDefinitions",
                Value::Array(objects_to_arrays(settings)?),
            );
            let mut categories = Array::new();
            if let Some(Value::Object(definitions)) = property("categories") {
                categories = objects_to_arrays(definitions)?;
            } else if let Some(value) = property("categories").filter(|value| !value.is_null()) {
                return Err(SetFailure::Fatal(Error::type_error(format!(
                    "get_object_vars(): Argument #1 ($object) must be of type object, {} given",
                    value.gettype()
                ))));
            }
            set.insert("categoryDefinitions", Value::Array(categories));
        }

        let loader = YamlFileLoader {
            context: self.context,
        };
        let settings_file = format!("{path}/settings.yaml");
        if environment.is_file(&settings_file) {
            let settings = loader
                .load(&settings_file, PROCESS_IMPORTS | ALLOW_EMPTY_FILE)
                .map_err(|error| {
                    if error.class == YAML_PARSE_EXCEPTION {
                        SetFailure::Invalid(SetException::new(
                            SetError::InvalidSettings,
                            1711024380,
                            format!(
                                "Invalid settings format. Source: {virtual_set_path}settings.yaml"
                            ),
                            &set_name,
                        ))
                    } else {
                        SetFailure::Fatal(error)
                    }
                })?;
            set.insert("settings", Value::Array(settings));
        }

        let route_enhancers_file = format!("{path}/route-enhancers.yaml");
        if environment.is_file(&route_enhancers_file) {
            let source = format!("{virtual_set_path}route-enhancers.yaml");
            let invalid = |code: i64, message: String| {
                SetFailure::Invalid(SetException::new(
                    SetError::InvalidRouteEnhancers,
                    code,
                    message,
                    &set_name,
                ))
            };
            let route_enhancers = loader
                .load(&route_enhancers_file, PROCESS_IMPORTS | ALLOW_EMPTY_FILE)
                .map_err(|error| {
                    if error.class == YAML_PARSE_EXCEPTION {
                        invalid(
                            1764749081,
                            format!("Invalid route enhancers format. Source: {source}"),
                        )
                    } else {
                        SetFailure::Fatal(error)
                    }
                })?;
            if !route_enhancers.is_empty()
                && !matches!(route_enhancers.get("routeEnhancers"), Some(Value::Array(_)))
            {
                return Err(invalid(
                    1764749082,
                    format!(
                        "Missing \"routeEnhancers\" key in route enhancers file. Source: {source}"
                    ),
                ));
            }
            if !route_enhancers.is_empty() && route_enhancers.len() != 1 {
                return Err(invalid(
                    1764749083,
                    format!(
                        "Superfluous keys in route enhancers file. Use \"routeEnhancers\" as root level key. Source: {source}"
                    ),
                ));
            }
            let value = route_enhancers
                .get("routeEnhancers")
                .cloned()
                .unwrap_or(Value::Array(Array::new()));
            set.insert("routeEnhancers", value);
        }

        if set
            .get("labels")
            .is_none_or(|labels| labels == &Value::String(String::new()) || labels.is_null())
            && environment.is_file(&format!("{path}/labels.xlf"))
        {
            set.insert(
                "labels",
                Value::String(format!("{virtual_set_path}labels.xlf")),
            );
        }

        create_definition(set, &virtual_set_path)
    }
}

/// `Yaml::parseFile()`; the error is the parser message.
fn parse_file(context: &Context, file_name: &str, object_for_map: bool) -> Result<Value, String> {
    let Some(content) = context.environment.read(file_name) else {
        return Err(format!("File \"{file_name}\" does not exist."));
    };
    yaml::parse(&content, object_for_map).map_err(|error| error.message)
}

/// `array_map(static fn(?object $value): ?array => …, get_object_vars($object))`.
fn objects_to_arrays(object: Array) -> Result<Array, SetFailure> {
    let mut result = Array::new();
    for (key, value) in object {
        let value = match value {
            Value::Null => Value::Null,
            Value::Object(array) => Value::Array(array),
            value => {
                return Err(SetFailure::Fatal(Error::type_error(format!(
                    "{{closure}}(): Argument #1 ($value) must be of type ?object, {} given",
                    value.gettype()
                ))));
            }
        };
        result.insert(key, value);
    }
    Ok(result)
}

fn key_value(key: &Key) -> Value {
    match key {
        Key::Int(int) => Value::Int(*int),
        Key::String(string) => Value::String(string.clone()),
    }
}

/// `sprintf('%s', $value)` of an enum value.
fn enum_label_value(value: &Value) -> String {
    match value {
        Value::Bool(true) => "true".to_string(),
        Value::Bool(false) => "false".to_string(),
        value => value.to_php_string(),
    }
}

/// The array key `array_combine()` derives from a value.
fn value_key(value: &Value) -> Key {
    match value {
        Value::Int(int) => Key::Int(*int),
        Value::Bool(bool) => Key::Int(i64::from(*bool)),
        Value::Float(float) => Key::Int(crate::value::float_to_int(*float)),
        value => Key::from(value.to_php_string()),
    }
}

/// `YamlSetDefinitionProvider::createDefinition()`.
fn create_definition(mut set: Array, base_path: &str) -> Result<SetDefinition, SetFailure> {
    let set_name = set
        .get("name")
        .map(Value::to_php_string)
        .unwrap_or_default();
    let labels = set
        .remove("labels")
        .filter(Value::truthy)
        .map(|labels| labels.to_php_string());
    if let Some(labels) = &labels
        && !set.isset("label")
    {
        set.insert("label", Value::String(format!("LLL:{labels}:label")));
    }

    let mut settings_definitions = Vec::new();
    let definitions = set
        .get("settingsDefinitions")
        .filter(|value| !value.is_null())
        .cloned();
    for (setting_key, options) in definitions
        .as_ref()
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
    {
        let setting = setting_key.to_php_string();
        let mut options = match options {
            Value::Null => None,
            Value::Array(options) => Some(options),
            value => {
                return Err(SetFailure::Fatal(Error::new(
                    "Error",
                    0,
                    format!(
                        "Cannot use a scalar value as an array ({})",
                        value.gettype()
                    ),
                )));
            }
        };
        if let Some(options) = options.as_mut() {
            if let Some(Value::Object(object)) = options.get("options").cloned() {
                options.insert("options", Value::Array(object));
            }
            match options.get("enum").cloned() {
                Some(Value::Array(values)) => {
                    let mut combined = Array::new();
                    for value in values.values() {
                        if !value.is_scalar() {
                            return Err(SetFailure::Fatal(Error::type_error(
                                "enum values must be scalars",
                            )));
                        }
                        combined.insert(
                            value_key(value),
                            Value::String(format!(
                                "{{label}}:settings.{setting}.enum.{}",
                                enum_label_value(value)
                            )),
                        );
                    }
                    options.insert("enum", Value::Array(combined));
                }
                Some(Value::Object(object)) => options.insert("enum", Value::Array(object)),
                _ => {}
            }
            if let Some(Value::Array(enum_values)) = options.get_mut("enum") {
                let keys: Vec<Key> = enum_values.keys().cloned().collect();
                for key in keys {
                    if enum_values.get(key.clone()).is_some_and(Value::is_null) {
                        enum_values.insert(key.clone(), Value::String(key.to_php_string()));
                    }
                }
            }
            if let Some(Value::Object(object)) = options.get("tags").cloned() {
                options.insert("tags", Value::Array(object.to_list()));
            }
        }
        if let Some(labels) = &labels {
            let options = options.get_or_insert_with(Array::new);
            let domain = format!("LLL:{labels}:");
            if !options.isset("label") {
                options.insert(
                    "label",
                    Value::String(format!("{domain}settings.{setting}")),
                );
            }
            if !options.isset("description") {
                options.insert(
                    "description",
                    Value::String(format!("{domain}settings.description.{setting}")),
                );
            }
            if let Some(Value::Array(enum_values)) = options.get_mut("enum") {
                let keys: Vec<Key> = enum_values.keys().cloned().collect();
                for key in keys {
                    if let Some(Value::String(label)) = enum_values.get(key.clone())
                        && let Some(rest) = label.strip_prefix("{label}:")
                    {
                        let label = format!("{domain}{rest}");
                        enum_values.insert(key, Value::String(label));
                    }
                }
            }
        }
        let Some(options) = options else {
            return Err(SetFailure::Fatal(Error::new(
                "Error",
                0,
                "Only arrays and Traversables can be unpacked",
            )));
        };
        let mut arguments = Array::new();
        arguments.insert("key", key_value(&setting_key));
        for (key, value) in options.iter() {
            match key {
                Key::Int(_) => arguments.push(value.clone()),
                Key::String(_) => arguments.insert(key.clone(), value.clone()),
            }
        }
        let definition = SettingDefinition::from_arguments(&arguments).map_err(|errors| {
            SetException::new(
                SetError::InvalidSettingsDefinitions,
                1702623312,
                format!(
                    "Invalid setting definition \"{setting}\": {} – {errors}",
                    json_encode(&Value::Array(options.clone())).unwrap_or_default()
                ),
                &set_name,
            )
        })?;
        validate_definition(&definition).map_err(|error| {
            SetException::new(
                SetError::InvalidSettingsDefinitions,
                1752483401,
                error.message,
                &set_name,
            )
        })?;
        settings_definitions.push(definition);
    }

    let mut category_definitions = Vec::new();
    let categories = set
        .get("categoryDefinitions")
        .filter(|value| !value.is_null())
        .cloned();
    for (category_key, options) in categories
        .as_ref()
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
    {
        let category = category_key.to_php_string();
        let mut options = match options {
            Value::Null => None,
            Value::Array(options) => Some(options),
            value => {
                return Err(SetFailure::Fatal(Error::new(
                    "Error",
                    0,
                    format!(
                        "Cannot use a scalar value as an array ({})",
                        value.gettype()
                    ),
                )));
            }
        };
        if let Some(labels) = &labels {
            let options = options.get_or_insert_with(Array::new);
            if !options.isset("label") {
                options.insert(
                    "label",
                    Value::String(format!("LLL:{labels}:categories.{category}")),
                );
            }
            if !options.isset("description") {
                options.insert(
                    "description",
                    Value::String(format!("LLL:{labels}:categories.description.{category}")),
                );
            }
        }
        let invalid = |options: &Option<Array>| {
            let json = options
                .as_ref()
                .map_or(Some("null".to_string()), |options| {
                    json_encode(&Value::Array(options.clone()))
                });
            SetException::new(
                SetError::InvalidCategoryDefinitions,
                1702623313,
                format!(
                    "Invalid category definition \"{category}\": {}",
                    json.unwrap_or_default()
                ),
                &set_name,
            )
        };
        let Some(arguments_options) = &options else {
            return Err(invalid(&options).into());
        };
        let mut arguments = Array::new();
        arguments.insert("key", key_value(&category_key));
        for (key, value) in arguments_options.iter() {
            match key {
                Key::Int(_) => arguments.push(value.clone()),
                Key::String(_) => arguments.insert(key.clone(), value.clone()),
            }
        }
        let definition =
            CategoryDefinition::from_arguments(&arguments).map_err(|_| invalid(&options))?;
        category_definitions.push(definition);
    }

    if let Some(Value::Array(route_enhancers)) = set.get("routeEnhancers") {
        for (identifier, config) in route_enhancers.iter() {
            if !matches!(config, Value::Array(_)) {
                return Err(SetException::new(
                    SetError::InvalidRouteEnhancers,
                    1732800002,
                    format!(
                        "Invalid route enhancer definition \"{}\": expected array, got {}",
                        identifier.to_php_string(),
                        config.gettype()
                    ),
                    &set_name,
                )
                .into());
            }
        }
    }

    let mut data = Array::new();
    for (key, value) in set.iter() {
        match key {
            Key::Int(_) => data.push(value.clone()),
            Key::String(_) => data.insert(key.clone(), value.clone()),
        }
    }
    let placeholder = |count: usize| Value::Array(Array::list((0..count).map(|_| Value::Null)));
    data.insert(
        "settingsDefinitions",
        placeholder(settings_definitions.len()),
    );
    data.insert(
        "categoryDefinitions",
        placeholder(category_definitions.len()),
    );
    if !data.isset("typoscript") {
        data.insert("typoscript", Value::String(base_path.to_string()));
    }
    if !data.isset("pagets") {
        data.insert("pagets", Value::String(format!("{base_path}page.tsconfig")));
    }
    if let Err(errors) = check_construction(&data, SET_DEFINITION_PARAMETERS) {
        return Err(SetException::new(
            SetError::InvalidSet,
            1170859526,
            format!(
                "Invalid set definition: {} – {errors}",
                json_encode(&Value::Array(set)).unwrap_or_default()
            ),
            &set_name,
        )
        .into());
    }
    let strings = |name: &str| -> Vec<String> {
        data.get(name)
            .and_then(Value::as_array)
            .map(|array| array.values().map(Value::to_php_string).collect())
            .unwrap_or_default()
    };
    let array = |name: &str| {
        data.get(name)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let string = |name: &str| data.get(name).and_then(Value::as_str).map(str::to_string);
    Ok(SetDefinition {
        name: set_name,
        label: string("label").unwrap_or_default(),
        dependencies: strings("dependencies"),
        optional_dependencies: strings("optionalDependencies"),
        settings_definitions,
        category_definitions,
        typoscript: string("typoscript"),
        pagets: string("pagets"),
        settings: array("settings"),
        hidden: matches!(data.get("hidden"), Some(Value::Bool(true))),
        route_enhancers: array("routeEnhancers"),
    })
}

/// `SetCollector`.
#[derive(Debug, Clone, Default)]
pub struct SetCollector {
    pub sets: IndexMap<String, SetDefinition>,
    pub invalid_sets: IndexMap<String, InvalidSet>,
}

impl SetCollector {
    /// `configureSetCollector()` of every active package, in package order.
    pub fn collect(context: &Context) -> Result<Self, Error> {
        let mut collector = Self::default();
        let provider = YamlSetDefinitionProvider { context };
        for package in &context.packages.active {
            let set_path = format!("{}Configuration/Sets", package.path);
            if !context.environment.is_dir(&set_path) {
                continue;
            }
            let mut files: Vec<String> = context
                .environment
                .scandir(&set_path)
                .into_iter()
                .filter(|entry| !entry.starts_with('.'))
                .map(|entry| format!("{entry}/config.yaml"))
                .filter(|file| context.environment.is_file(&format!("{set_path}/{file}")))
                .collect();
            files.sort();
            for file in files {
                let directory = file.trim_end_matches("/config.yaml");
                let virtual_set_path =
                    format!("EXT:{}/Configuration/Sets/{directory}/", package.key);
                match provider.get(&format!("{set_path}/{file}"), Some(&virtual_set_path)) {
                    Ok(set) => {
                        collector.sets.insert(set.name.clone(), set);
                    }
                    Err(SetFailure::Invalid(exception)) => {
                        let name = if exception.set_name.is_empty() {
                            format!(
                                "{:08x}",
                                xxh32(format!("{virtual_set_path}config.yaml").as_bytes(), 0)
                            )
                        } else {
                            exception.set_name.clone()
                        };
                        collector.invalid_sets.insert(
                            name.clone(),
                            InvalidSet {
                                error: exception.error,
                                name,
                                context: exception.message,
                            },
                        );
                    }
                    Err(SetFailure::Fatal(error)) => return Err(error),
                }
            }
        }
        Ok(collector)
    }
}

/// `hash('xxh32', $data)` with seed 0.
pub fn xxh32(input: &[u8], seed: u32) -> u32 {
    const P1: u32 = 2_654_435_761;
    const P2: u32 = 2_246_822_519;
    const P3: u32 = 3_266_489_917;
    const P4: u32 = 668_265_263;
    const P5: u32 = 374_761_393;
    let read =
        |index: usize| u32::from_le_bytes(input[index..index + 4].try_into().expect("four bytes"));
    let round = |accumulator: u32, lane: u32| {
        accumulator
            .wrapping_add(lane.wrapping_mul(P2))
            .rotate_left(13)
            .wrapping_mul(P1)
    };
    let mut index = 0;
    let mut hash = if input.len() >= 16 {
        let mut lanes = [
            seed.wrapping_add(P1).wrapping_add(P2),
            seed.wrapping_add(P2),
            seed,
            seed.wrapping_sub(P1),
        ];
        while index + 16 <= input.len() {
            for (offset, lane) in lanes.iter_mut().enumerate() {
                *lane = round(*lane, read(index + offset * 4));
            }
            index += 16;
        }
        lanes[0]
            .rotate_left(1)
            .wrapping_add(lanes[1].rotate_left(7))
            .wrapping_add(lanes[2].rotate_left(12))
            .wrapping_add(lanes[3].rotate_left(18))
    } else {
        seed.wrapping_add(P5)
    };
    hash = hash.wrapping_add(input.len() as u32);
    while index + 4 <= input.len() {
        hash = hash
            .wrapping_add(read(index).wrapping_mul(P3))
            .rotate_left(17)
            .wrapping_mul(P4);
        index += 4;
    }
    for byte in &input[index..] {
        hash = hash
            .wrapping_add(u32::from(*byte).wrapping_mul(P5))
            .rotate_left(11)
            .wrapping_mul(P1);
    }
    hash ^= hash >> 15;
    hash = hash.wrapping_mul(P2);
    hash ^= hash >> 13;
    hash = hash.wrapping_mul(P3);
    hash ^ (hash >> 16)
}

/// `SetRegistry`: valid sets in dependency order plus the invalid ones.
#[derive(Debug, Clone, Default)]
pub struct SetRegistry {
    ordered: IndexMap<String, SetDefinition>,
    invalid: IndexMap<String, InvalidSet>,
}

impl SetRegistry {
    /// Collects the sets of all active packages and orders them (`computeOrderedSets()`).
    pub fn new(context: &Context) -> Result<Self, Error> {
        Ok(Self::from_collector(SetCollector::collect(context)?))
    }

    /// `computeOrderedSets()`.
    pub fn from_collector(collector: SetCollector) -> Self {
        let SetCollector {
            sets,
            invalid_sets: mut invalid,
        } = collector;
        let mut available: IndexMap<String, &SetDefinition> = IndexMap::new();
        for set in sets.values() {
            if let Some(missing) = missing_dependency(&sets, set, &mut Vec::new()) {
                invalid.insert(
                    set.name.clone(),
                    InvalidSet {
                        error: SetError::MissingDependency,
                        name: set.name.clone(),
                        context: missing,
                    },
                );
                continue;
            }
            available.insert(set.name.clone(), set);
        }
        let mut checked = Vec::new();
        let mut items: IndexMap<String, (Vec<String>, Vec<String>)> = IndexMap::new();
        for set in available.values() {
            if let Some(circular) =
                circular_dependency(&available, set, &mut Vec::new(), &mut checked)
            {
                invalid.insert(
                    set.name.clone(),
                    InvalidSet {
                        error: SetError::CircularDependency,
                        name: set.name.clone(),
                        context: circular,
                    },
                );
                continue;
            }
            let resilient = set
                .optional_dependencies
                .iter()
                .filter(|name| available.contains_key(*name))
                .cloned()
                .collect();
            items.insert(set.name.clone(), (set.dependencies.clone(), resilient));
        }
        let ordered = order_by_dependencies(&items)
            .into_iter()
            .map(|name| (name.clone(), sets[&name].clone()))
            .collect();
        Self { ordered, invalid }
    }

    /// `getSets()`: the given sets and their (optional) dependencies, in loading order.
    pub fn get_sets(&self, names: &[String]) -> Vec<&SetDefinition> {
        self.ordered
            .values()
            .filter(|set| names.contains(&set.name) || self.has_dependency(names, &set.name))
            .collect()
    }

    fn has_dependency(&self, names: &[String], dependency: &str) -> bool {
        names.iter().any(|name| {
            let Some(set) = self.get_set(name) else {
                return false;
            };
            set.dependencies.iter().any(|name| name == dependency)
                || set
                    .optional_dependencies
                    .iter()
                    .any(|name| name == dependency)
                || self.has_dependency(&set.dependencies, dependency)
                || self.has_dependency(&set.optional_dependencies, dependency)
        })
    }

    pub fn has_set(&self, name: &str) -> bool {
        self.ordered.contains_key(name)
    }

    pub fn get_set(&self, name: &str) -> Option<&SetDefinition> {
        self.ordered.get(name)
    }

    /// `getAllSets()`.
    pub fn all_sets(&self) -> &IndexMap<String, SetDefinition> {
        &self.ordered
    }

    /// `getInvalidSets()`.
    pub fn invalid_sets(&self) -> &IndexMap<String, InvalidSet> {
        &self.invalid
    }

    /// `CategoryRegistry::getCategories()`.
    pub fn categories(&self, names: &[String]) -> Result<Vec<Category<'_>>, Error> {
        let sets = self.get_sets(names);
        let mut category_definitions: IndexMap<&str, &CategoryDefinition> = IndexMap::new();
        let mut settings_definitions: IndexMap<&str, &SettingDefinition> = IndexMap::new();
        for set in &sets {
            for definition in &set.category_definitions {
                category_definitions.insert(&definition.key, definition);
            }
        }
        for set in &sets {
            for definition in &set.settings_definitions {
                settings_definitions.insert(&definition.key, definition);
            }
        }
        let categories: Vec<&CategoryDefinition> = category_definitions.into_values().collect();
        let settings: Vec<&SettingDefinition> = settings_definitions.into_values().collect();
        accumulate_categories(&categories, &settings)
    }
}

/// `checkMissingDependencies()`.
fn missing_dependency(
    sets: &IndexMap<String, SetDefinition>,
    set: &SetDefinition,
    path: &mut Vec<String>,
) -> Option<String> {
    path.push(set.name.clone());
    let result = set.dependencies.iter().find_map(|name| {
        if path.contains(name) {
            return None;
        }
        let Some(dependency) = sets.get(name) else {
            return Some(name.clone());
        };
        missing_dependency(sets, dependency, &mut path.clone())
            .map(|missing| format!("{name}[{missing}]"))
    });
    path.pop();
    result
}

/// `checkCircularDependencies()`, following optional dependencies as well.
fn circular_dependency(
    sets: &IndexMap<String, &SetDefinition>,
    set: &SetDefinition,
    path: &mut Vec<String>,
    checked: &mut Vec<String>,
) -> Option<String> {
    if checked.contains(&set.name) {
        return None;
    }
    path.push(set.name.clone());
    for name in set.dependencies.iter().chain(&set.optional_dependencies) {
        let Some(dependency) = sets.get(name) else {
            continue;
        };
        if path.contains(name) {
            return Some(name.clone());
        }
        if let Some(circular) = circular_dependency(sets, dependency, &mut path.clone(), checked) {
            return Some(format!("{name}[{circular}]"));
        }
    }
    checked.push(set.name.clone());
    None
}

type Graph = IndexMap<String, IndexMap<String, bool>>;

/// `DependencyOrderingService::orderByDependencies()` for items with "after" and
/// "after-resilient" relations.
fn order_by_dependencies(items: &IndexMap<String, (Vec<String>, Vec<String>)>) -> Vec<String> {
    let mut prepared: IndexMap<String, (Vec<String>, Vec<String>)> = IndexMap::new();
    for (id, (after, resilient)) in items {
        for depending in after {
            if !items.contains_key(depending) && !prepared.contains_key(depending) {
                prepared.insert(depending.clone(), (Vec::new(), Vec::new()));
            }
        }
        prepared.insert(id.clone(), (after.clone(), resilient.clone()));
    }
    let mut identifiers: Vec<String> = prepared.keys().cloned().collect();
    identifiers.sort_by(|a, b| compare_regular(a, b));
    let mut graph: Graph = identifiers
        .iter()
        .map(|id| {
            (
                id.clone(),
                identifiers
                    .iter()
                    .map(|other| (other.clone(), false))
                    .collect(),
            )
        })
        .collect();
    for id in &identifiers {
        for after in &prepared[id].0 {
            graph[id].insert(after.clone(), true);
        }
    }
    for id in &identifiers {
        for after in &prepared[id].1 {
            if !has_path(&graph, after, id) {
                graph[id].insert(after.clone(), true);
            }
        }
    }
    calculate_order(graph)
        .into_iter()
        .filter(|id| items.contains_key(id))
        .collect()
}

/// `findPathInGraph()` returning whether a path exists.
fn has_path(graph: &Graph, from: &str, to: &str) -> bool {
    graph.get(from).is_some_and(|edges| {
        edges
            .iter()
            .filter(|(_, edge)| **edge)
            .any(|(node, _)| node == to || has_path(graph, node, to))
    })
}

fn incoming_edges(graph: &Graph, id: &str) -> usize {
    graph
        .values()
        .filter(|edges| edges.get(id).copied().unwrap_or(false))
        .count()
}

fn outgoing_edges(graph: &Graph, id: &str) -> usize {
    graph
        .get(id)
        .map_or(0, |edges| edges.values().filter(|edge| **edge).count())
}

/// `calculateOrder()`.
fn calculate_order(mut graph: Graph) -> Vec<String> {
    let mut roots: IndexMap<String, usize> = IndexMap::new();
    let ids: Vec<String> = graph.keys().cloned().collect();
    for id in &ids {
        if incoming_edges(&graph, id) == 0 {
            roots.insert(id.clone(), outgoing_edges(&graph, id));
        }
    }
    let mut sorted = Vec::new();
    while !roots.is_empty() {
        roots.sort_by(|a, _, b, _| compare_regular(a, b));
        let mut minimum = usize::MAX;
        let mut current = String::new();
        for (id, count) in &roots {
            if *count <= minimum {
                minimum = *count;
                current = id.clone();
            }
        }
        roots.shift_remove(&current);
        sorted.push(current.clone());
        let depending: Vec<String> = graph
            .get(&current)
            .map(|edges| {
                edges
                    .iter()
                    .filter(|(_, edge)| **edge)
                    .map(|(id, _)| id.clone())
                    .collect()
            })
            .unwrap_or_default();
        for id in depending {
            graph[&current].insert(id.clone(), false);
            if incoming_edges(&graph, &id) == 0 {
                let count = outgoing_edges(&graph, &id);
                roots.insert(id, count);
            }
        }
    }
    sorted.reverse();
    sorted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xxh32_matches_reference_vectors() {
        assert_eq!(xxh32(b"", 0), 0x02cc_5d05);
        assert_eq!(xxh32(b"a", 0), 0x550d_7456);
        assert_eq!(
            xxh32(b"Nobody inspects the spammish repetition", 0),
            0xe229_3b2f
        );
    }
}
