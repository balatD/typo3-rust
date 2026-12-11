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

/// Nested access like `$array['a']['b']`; keys are normalized like PHP array keys.
pub trait ArrayPath {
    /// `$array[$k1][$k2]...`, `None` when a key is missing or a value on the way is no array.
    fn at(&self, keys: &[&str]) -> Option<&Value>;

    /// The array at a path, `None` when there is no array.
    fn array_at(&self, keys: &[&str]) -> Option<&Array> {
        match self.at(keys) {
            Some(Value::Array(array)) => Some(array),
            _ => None,
        }
    }

    /// `$array[$k1][$k2]... = $value`; missing or non-array values on the way become arrays.
    fn set_at(&mut self, keys: &[&str], value: impl Into<Value>);

    /// `unset($array[$k1][$k2]...)`.
    fn unset_at(&mut self, keys: &[&str]);
}

impl ArrayPath for Array {
    fn at(&self, keys: &[&str]) -> Option<&Value> {
        let (last, parents) = keys.split_last()?;
        let mut current = self;
        for key in parents {
            match current.get(&Key::from(*key)) {
                Some(Value::Array(array)) => current = array,
                _ => return None,
            }
        }
        current.get(&Key::from(*last))
    }

    fn set_at(&mut self, keys: &[&str], value: impl Into<Value>) {
        let Some((last, parents)) = keys.split_last() else {
            return;
        };
        let mut current = self;
        for key in parents {
            let key = Key::from(*key);
            if !matches!(current.get(&key), Some(Value::Array(_))) {
                current.insert(key.clone(), Value::Array(Array::new()));
            }
            let Some(Value::Array(next)) = current.get_mut(&key) else {
                unreachable!("inserted above");
            };
            current = next;
        }
        current.insert(Key::from(*last), value.into());
    }

    fn unset_at(&mut self, keys: &[&str]) {
        let Some((last, parents)) = keys.split_last() else {
            return;
        };
        let mut current = self;
        for key in parents {
            match current.get_mut(&Key::from(*key)) {
                Some(Value::Array(next)) => current = next,
                _ => return,
            }
        }
        current.remove(&Key::from(*last));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sets_and_unsets_nested_values() {
        let mut array = Array::new();
        array.set_at(&["a", "1", "b"], 5);
        assert!(matches!(array.at(&["a", "1", "b"]), Some(Value::Int(5))));
        assert!(array.array_at(&["a"]).unwrap().get(&Key::Int(1)).is_some());
        array.unset_at(&["a", "1", "b"]);
        assert!(array.at(&["a", "1", "b"]).is_none());
        assert!(array.at(&["a", "1"]).is_some());
    }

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
