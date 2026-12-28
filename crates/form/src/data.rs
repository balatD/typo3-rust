//! `Domain\DTO`: a form definition as it is stored, and what lists of forms show of it.

use typo3_extbase::{Error, Result};
use typo3_php::{Array, Value};

use crate::array::isset;
use crate::class;

/// `FormData`.
#[derive(Debug, Clone)]
pub struct FormData {
    pub identifier: String,
    pub r#type: String,
    /// The "label" of the definition.
    pub name: String,
    pub prototype_name: String,
    pub rendering_options: Array,
    pub finishers: Array,
    pub renderables: Array,
    pub variants: Array,
}

fn type_error(position: usize, name: &str, expected: &str, value: &Value) -> Error {
    let given = match value {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Int(_) => "int",
        Value::Float(_) => "float",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    };
    Error::new(
        typo3_php::Error::TYPE_ERROR,
        0,
        format!(
            "{}: Argument #{position} (${name}) must be of type {expected}, {given} given",
            class!("Domain\\DTO\\FormData::__construct()")
        ),
    )
}

impl FormData {
    /// `fromArray()`.
    pub fn from_array(data: &Array) -> Result<Self> {
        let text = |position, name: &str, argument, default: &str| match isset(data, name) {
            None => Ok(default.to_owned()),
            Some(Value::String(text)) => Ok(String::from_utf8_lossy(text).into_owned()),
            Some(value) => Err(type_error(position, argument, "string", value)),
        };
        let array = |position, name: &str| match isset(data, name) {
            None => Ok(Array::new()),
            Some(Value::Array(array)) => Ok(array.clone()),
            Some(value) => Err(type_error(position, name, "array", value)),
        };
        let name = match isset(data, "label") {
            Some(_) => "label",
            None => "identifier",
        };
        Ok(Self {
            identifier: text(1, "identifier", "identifier", "")?,
            r#type: text(2, "type", "type", "Form")?,
            name: text(3, name, "name", "")?,
            prototype_name: text(4, "prototypeName", "prototypeName", "standard")?,
            rendering_options: array(5, "renderingOptions")?,
            finishers: array(6, "finishers")?,
            renderables: array(7, "renderables")?,
            variants: array(8, "variants")?,
        })
    }

    /// `toArray()`.
    pub fn to_array(&self) -> Array {
        let mut data = Array::new();
        data.insert("identifier", self.identifier.as_str());
        data.insert("type", self.r#type.as_str());
        data.insert("label", self.name.as_str());
        data.insert("prototypeName", self.prototype_name.as_str());
        data.insert("renderingOptions", self.rendering_options.clone());
        data.insert("finishers", self.finishers.clone());
        data.insert("renderables", self.renderables.clone());
        data.insert("variants", self.variants.clone());
        data
    }
}

/// `FormMetadata`.
#[derive(Debug, Clone)]
pub struct FormMetadata {
    pub identifier: String,
    pub r#type: String,
    pub name: String,
    pub prototype_name: String,
    pub persistence_identifier: Option<String>,
    pub invalid: bool,
    pub read_only: bool,
    pub removable: bool,
    pub storage_type: Option<String>,
    pub duplicate_identifier: bool,
    pub file_uid: Option<i64>,
    pub reference_count: i64,
    pub edit_url: Option<String>,
    pub storage_location: Option<String>,
    pub actions: Array,
}

impl FormMetadata {
    /// The defaults of the constructor.
    pub fn new(identifier: &str, name: &str, persistence_identifier: &str) -> Self {
        Self {
            identifier: identifier.to_owned(),
            r#type: "Form".into(),
            name: name.to_owned(),
            prototype_name: "standard".into(),
            persistence_identifier: Some(persistence_identifier.to_owned()),
            invalid: false,
            read_only: false,
            removable: true,
            storage_type: None,
            duplicate_identifier: false,
            file_uid: None,
            reference_count: 0,
            edit_url: None,
            storage_location: None,
            actions: Array::new(),
        }
    }

    /// `createInvalid()`.
    pub(crate) fn invalid(persistence_identifier: &str, message: &str) -> Self {
        Self {
            invalid: true,
            ..Self::new(persistence_identifier, message, persistence_identifier)
        }
    }

    /// `createFromYaml()` with the texts of the metadata extractor.
    pub(crate) fn from_yaml(data: &Array, persistence_identifier: &str) -> Self {
        let text = |name: &str| isset(data, name).and_then(Value::as_str);
        let identifier = text("identifier").unwrap_or_default();
        let name = text("label").unwrap_or(identifier);
        Self {
            r#type: text("type").unwrap_or("Form").to_owned(),
            prototype_name: text("prototypeName").unwrap_or("standard").to_owned(),
            ..Self::new(identifier, name, persistence_identifier)
        }
    }

    /// `toArray()`.
    pub fn to_array(&self) -> Array {
        let persistence_identifier = self.persistence_identifier.as_ref();
        let location = self
            .storage_location
            .as_ref()
            .or(self.storage_type.as_ref());
        let entries: [(&str, Value); 16] = [
            ("identifier", self.identifier.as_str().into()),
            ("type", self.r#type.as_str().into()),
            ("label", self.name.as_str().into()),
            ("name", self.name.as_str().into()),
            ("prototypeName", self.prototype_name.as_str().into()),
            (
                "persistenceIdentifier",
                persistence_identifier
                    .unwrap_or(&self.identifier)
                    .as_str()
                    .into(),
            ),
            ("invalid", self.invalid.into()),
            ("readOnly", self.read_only.into()),
            ("removable", self.removable.into()),
            ("storageType", self.storage_type.clone().into()),
            ("storageLocation", location.cloned().into()),
            ("duplicateIdentifier", self.duplicate_identifier.into()),
            ("fileUid", self.file_uid.into()),
            ("referenceCount", self.reference_count.into()),
            ("editUrl", self.edit_url.clone().into()),
            ("actions", self.actions.clone().into()),
        ];
        entries.into_iter().collect()
    }

    /// `getSortableValue()` of the [`ORDER_FIELDS`].
    fn sortable_value(&self, field: &str) -> Value {
        match field {
            "identifier" => self.identifier.as_str().into(),
            "name" => self.name.as_str().into(),
            "prototypeName" => self.prototype_name.as_str().into(),
            "persistenceIdentifier" => self.persistence_identifier.clone().into(),
            "duplicateIdentifier" => i64::from(self.duplicate_identifier).into(),
            "referenceCount" => self.reference_count.into(),
            "storageLocation" => self.storage_location.clone().into(),
            _ => Value::Null,
        }
    }

    /// The comparison of `FormPersistenceManager::sortForms()`.
    pub(crate) fn compare(&self, other: &Self, field: &str) -> i32 {
        let order = match (self.sortable_value(field), other.sortable_value(field)) {
            (Value::Null, _) | (_, Value::Null) => return 0,
            (Value::Int(a), Value::Int(b)) => a.cmp(&b),
            (a, b) => lowercase(&a).cmp(&lowercase(&b)),
        };
        order as i32
    }
}

fn lowercase(value: &Value) -> Vec<u8> {
    let text = typo3_fluid_typo3::php::value_to_bytes(value).unwrap_or_default();
    text.to_ascii_lowercase()
}

const ORDER_FIELDS: [&str; 7] = [
    "name",
    "identifier",
    "persistenceIdentifier",
    "prototypeName",
    "storageLocation",
    "duplicateIdentifier",
    "referenceCount",
];

/// `SearchCriteria`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchCriteria {
    pub search_term: Option<String>,
    order_field: String,
    order_direction: String,
    pub limit: Option<i64>,
}

impl Default for SearchCriteria {
    fn default() -> Self {
        Self::new(None, None, None, None)
    }
}

impl SearchCriteria {
    /// Unknown fields and directions become "name" and "asc".
    pub fn new(
        search_term: Option<&str>,
        order_field: Option<&str>,
        order_direction: Option<&str>,
        limit: Option<i64>,
    ) -> Self {
        let field = order_field.filter(|field| ORDER_FIELDS.contains(field));
        let direction = order_direction.filter(|direction| ["asc", "desc"].contains(direction));
        Self {
            search_term: search_term.map(str::to_owned),
            order_field: field.unwrap_or("name").to_owned(),
            order_direction: direction.unwrap_or("asc").to_owned(),
            limit,
        }
    }

    pub fn order_field(&self) -> &str {
        &self.order_field
    }

    pub fn order_direction(&self) -> &str {
        &self.order_direction
    }

    /// The search term, `None` for one that is empty in PHP.
    pub(crate) fn term(&self) -> Option<&str> {
        let term = self.search_term.as_deref();
        term.filter(|term| !typo3_fluid_typo3::php::php_empty(term))
    }
}
