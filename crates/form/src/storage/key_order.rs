//! `JsonObjectKeyOrderPreserver`: MySQL does not keep the order of the keys in a JSON object, so
//! that of "options" is stored next to it.

use typo3_php::{Array, Key, Value};

use crate::array::isset;

const MARKER: &str = "__jsonKeyOrderProtected";

/// Applies `change` to every "options" it answers for, however deep.
fn walk(definition: &Array, change: &dyn Fn(&Array) -> Option<Array>) -> Array {
    let options = Key::from("options");
    let entries = definition.iter().map(|(key, value)| {
        let value = match value {
            Value::Array(nested) => {
                let changed = (*key == options).then(|| change(nested)).flatten();
                changed.unwrap_or_else(|| walk(nested, change)).into()
            }
            value => value.clone(),
        };
        (key.clone(), value)
    });
    entries.collect()
}

/// `protect()`, before a definition is encoded.
pub fn protect(definition: &Array) -> Array {
    walk(definition, &|options| {
        if typo3_php::standard::array_is_list(options) {
            return None;
        }
        let order: Array = options.keys().map(Key::to_value).collect();
        let mut protected = Array::new();
        protected.insert(MARKER, true);
        protected.insert("order", order);
        protected.insert("values", options.clone());
        Some(protected)
    })
}

/// `restore()`, after a definition was decoded.
pub fn restore(definition: &Array) -> Array {
    walk(definition, &|options| {
        if !matches!(options.get(&MARKER.into()), Some(Value::Bool(true))) {
            return None;
        }
        let array = |name| match isset(options, name) {
            Some(Value::Array(array)) => array.clone(),
            _ => Array::new(),
        };
        let mut values = array("values");
        let mut restored = Array::new();
        for key in array("order").values() {
            let key = match key {
                Value::Int(key) => Key::Int(*key),
                Value::String(key) => Key::from_bytes(key),
                _ => continue,
            };
            if let Some(value) = values.remove(&key) {
                restored.insert(key, value);
            }
        }
        for (key, value) in values.iter() {
            restored.insert(key.clone(), value.clone());
        }
        Some(restored)
    })
}
