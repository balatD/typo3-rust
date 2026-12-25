//! The arguments of a tool: its schema, and reading them. What the schema does not know is an error.

use serde_json::{Map, Value as Json, json};
use typo3_project::Error;

/// A parameter of a tool.
pub struct Parameter {
    pub name: &'static str,
    pub description: String,
    /// The JSON schema without the description.
    pub schema: Json,
    pub is_required: bool,
}

impl Parameter {
    fn new(name: &'static str, description: &str, schema: Json) -> Self {
        Self {
            name,
            description: description.into(),
            schema,
            is_required: false,
        }
    }

    pub fn text(name: &'static str, description: &str) -> Self {
        Self::new(name, description, json!({"type": "string"}))
    }

    pub fn integer(name: &'static str, description: &str, minimum: i64) -> Self {
        let schema = json!({"type": "integer", "minimum": minimum});
        Self::new(name, description, schema)
    }

    pub fn choice(name: &'static str, description: &str, values: &[&str]) -> Self {
        let schema = json!({"type": "string", "enum": values});
        Self::new(name, description, schema)
    }

    /// Fields of a record with their values.
    pub fn fields(name: &'static str, description: &str) -> Self {
        let value = json!({"type": ["string", "integer", "number", "boolean"]});
        let schema = json!({"type": "object", "additionalProperties": value});
        Self::new(name, description, schema)
    }

    pub fn required(mut self) -> Self {
        self.is_required = true;
        self
    }
}

pub fn schema(parameters: &[Parameter]) -> Map<String, Json> {
    let mut properties = Map::new();
    let mut required = Vec::new();
    for parameter in parameters {
        let mut schema = parameter.schema.clone();
        schema["description"] = parameter.description.as_str().into();
        properties.insert(parameter.name.into(), schema);
        if parameter.is_required {
            required.push(parameter.name);
        }
    }
    let schema = json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    });
    match schema {
        Json::Object(schema) => schema,
        _ => Map::new(),
    }
}

/// Checked arguments.
pub struct Arguments(Map<String, Json>);

impl Arguments {
    pub fn new(given: Map<String, Json>, parameters: &[Parameter]) -> Result<Self, Error> {
        for (name, value) in &given {
            let Some(parameter) = parameters.iter().find(|parameter| parameter.name == name) else {
                let names: Vec<&str> = parameters.iter().map(|parameter| parameter.name).collect();
                return Err(Error::new(format!(
                    "There is no parameter \"{name}\", only: {}.",
                    names.join(", ")
                )));
            };
            let schema = &parameter.schema;
            let is_valid = match schema["type"].as_str() {
                Some("string") => value.as_str().is_some_and(|text| {
                    let choices = schema["enum"].as_array();
                    choices.is_none_or(|choices| choices.iter().any(|choice| choice == text))
                }),
                Some("integer") => value
                    .as_i64()
                    .is_some_and(|value| value >= schema["minimum"].as_i64().unwrap_or(i64::MIN)),
                Some("object") => value.as_object().is_some_and(|fields| {
                    let mut values = fields.values();
                    values.all(|value| !value.is_null() && !value.is_array() && !value.is_object())
                }),
                _ => false,
            };
            if !is_valid {
                return Err(Error::new(format!(
                    "\"{name}\" has to be like this: {schema}."
                )));
            }
        }
        let missing =
            |parameter: &&Parameter| parameter.is_required && !given.contains_key(parameter.name);
        match parameters.iter().find(missing) {
            Some(parameter) => Err(Error::new(format!(
                "\"{}\" is missing: {}",
                parameter.name, parameter.description
            ))),
            None => Ok(Self(given)),
        }
    }

    pub fn text(&self, name: &str) -> Option<&str> {
        self.0.get(name)?.as_str().filter(|text| !text.is_empty())
    }

    /// A required text.
    pub fn required(&self, name: &str) -> &str {
        self.text(name).unwrap_or_default()
    }

    pub fn integer(&self, name: &str) -> Option<i64> {
        self.0.get(name)?.as_i64()
    }

    pub fn fields(&self, name: &str) -> Map<String, Json> {
        let fields = self.0.get(name).and_then(Json::as_object);
        fields.cloned().unwrap_or_default()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &Json)> {
        self.0.iter()
    }
}

/// A part of a list: "offset" and "limit" of the arguments, and where the next part starts.
pub fn page<T: Into<Json>>(items: Vec<T>, arguments: &Arguments, limit: usize) -> Json {
    let total = items.len();
    let offset = arguments.integer("offset").unwrap_or(0) as usize;
    let limit = arguments
        .integer("limit")
        .map_or(limit, |given| (given as usize).min(limit));
    let part: Vec<Json> = items
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(Into::into)
        .collect();
    let next = offset + part.len();
    let mut page = json!({"items": part, "total": total});
    if next < total {
        page["nextOffset"] = next.into();
    }
    page
}

/// The parameters `page()` reads.
pub fn paging() -> [Parameter; 2] {
    [
        Parameter::integer(
            "offset",
            "Skip so many entries, see nextOffset of the last answer",
            0,
        ),
        Parameter::integer("limit", "At most so many entries", 1),
    ]
}
