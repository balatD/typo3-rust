//! Array functions of PHP 8.3 (`ext/standard/array.c`).

use crate::{Array, Key, Value};

/// `array_merge($a, $b, ...)`: string keys are overwritten in place, integer keys are
/// appended and renumbered.
pub fn array_merge(arrays: &[&Array]) -> Array {
    let mut result = Array::new();
    for array in arrays {
        for (key, value) in array.iter() {
            match key {
                Key::Int(_) => result.push(value.clone()),
                Key::String(_) => result.insert(key.clone(), value.clone()),
            }
        }
    }
    result
}

/// `array_merge_recursive($a, $b)`: values of string keys present in both arrays are
/// collected into an array (merged recursively when both are arrays).
pub fn array_merge_recursive(a: &Array, b: &Array) -> Array {
    let mut result = a.clone();
    for (key, value) in b.iter() {
        match key {
            Key::Int(_) => result.push(value.clone()),
            Key::String(_) => match result.get(key) {
                Some(existing) => {
                    let mut target = match existing {
                        Value::Array(array) => array.clone(),
                        other => [other.clone()].into_iter().collect(),
                    };
                    match value {
                        Value::Array(array) => target = array_merge_recursive(&target, array),
                        other => target.push(other.clone()),
                    }
                    result.insert(key.clone(), Value::Array(target));
                }
                None => result.insert(key.clone(), value.clone()),
            },
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn array(pairs: &[(&str, Value)]) -> Array {
        pairs.iter().map(|(k, v)| (*k, v.clone())).collect()
    }

    #[test]
    fn merges_like_php() {
        let a = array(&[("x", 1.into()), ("5", "five".into())]);
        let b = array(&[("x", 2.into()), ("7", "seven".into())]);
        let merged = array_merge(&[&a, &b]);
        let keys: Vec<Key> = merged.iter().map(|(k, _)| k.clone()).collect();
        assert_eq!(keys, vec![Key::from("x"), Key::Int(0), Key::Int(1)]);
        let recursive = array_merge_recursive(&a, &b);
        let Some(Value::Array(x)) = recursive.get(&Key::from("x")) else {
            panic!()
        };
        assert_eq!(x.len(), 2);
    }
}
