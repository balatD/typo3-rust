//! The seam for `itemsProcFunc` handlers written in Rust: PHP functions the TCA refers to are
//! replaced by functions registered under the same reference in
//! [`crate::BackendConfiguration::items_processors`]. FormEngine uses them for the items of
//! select, check and radio fields, the DataHandler for the values of check and radio fields.

use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::php::to_string;

/// What an `itemsProcFunc` handler gets besides the items.
pub struct ItemsProcessorContext<'r> {
    pub table: &'r str,
    pub field: &'r str,
    pub row: &'r Array,
    /// The `config` of the field.
    pub config: &'r Array,
}

/// A handler: returns the items of the field from those defined so far. The message of an
/// [`Error::Exception`] is shown to the user, the items stay as they were.
pub type ItemsProcessor = fn(&ItemsProcessorContext<'_>, Array) -> Result<Array, Error>;

/// `SelectItemCollection::createFromArray($items, $type)->toArray()`: a list of items with the
/// keys of the field type; items may be positional (`[label, value, icon, group, description]`).
pub(crate) fn normalize_items(items: &Array, field_type: &str) -> Array {
    items
        .values()
        .filter_map(|item| match item {
            Value::Array(item) => Some(normalize_item(item, field_type)),
            _ => None,
        })
        .collect()
}

fn normalize_item(item: &Array, field_type: &str) -> Value {
    let named = |name: &str| item.get(&Key::from(name)).filter(|v| !v.is_null());
    let value_or_position = |name: &str, position: i64| {
        named(name)
            .or_else(|| item.get(&Key::Int(position)))
            .cloned()
            .unwrap_or(Value::Null)
    };
    let label = Value::from(to_string(&value_or_position("label", 0)));
    let mut normalized = Array::new();
    normalized.insert("label", label);
    match field_type {
        "radio" => normalized.insert("value", value_or_position("value", 1)),
        "check" => {
            normalized.insert(
                "invertStateDisplay",
                named("invertStateDisplay").is_some_and(Value::to_bool),
            );
            for name in [
                "iconIdentifierChecked",
                "iconIdentifierUnchecked",
                "labelChecked",
                "labelUnchecked",
            ] {
                normalized.insert(name, named(name).cloned().unwrap_or(Value::Null));
            }
        }
        _ => {
            normalized.insert("value", value_or_position("value", 1));
            normalized.insert("icon", value_or_position("icon", 2));
            normalized.insert(
                "iconOverlay",
                named("iconOverlay").cloned().unwrap_or(Value::Null),
            );
            normalized.insert(
                "group",
                match value_or_position("group", 3) {
                    Value::Null => Value::Null,
                    group => Value::from(to_string(&group)),
                },
            );
            normalized.insert("description", value_or_position("description", 4));
        }
    }
    Value::Array(normalized)
}
