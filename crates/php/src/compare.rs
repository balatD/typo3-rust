//! `zend_compare()` and `zend_is_identical()` of PHP 8.3.

use std::cmp::Ordering;
use std::rc::Rc;

use crate::error::Warnings;
use crate::php::{self, Number};
use crate::{Array, Object, Value};

/// `ZEND_UNCOMPARABLE`, which every relational operator treats as "greater".
const UNCOMPARABLE: i32 = 1;

fn three_way(a: f64, b: f64) -> i32 {
    if a == b {
        0
    } else if a < b {
        -1
    } else {
        1
    }
}

fn ordering(o: Ordering) -> i32 {
    match o {
        Ordering::Less => -1,
        Ordering::Equal => 0,
        Ordering::Greater => 1,
    }
}

fn normalize(d: f64) -> i32 {
    if d > 0.0 {
        1
    } else if d < 0.0 {
        -1
    } else {
        0
    }
}

/// `zendi_smart_strcmp()`: numeric strings compare as numbers.
fn smart_strcmp(s1: &[u8], s2: &[u8]) -> i32 {
    if let (Some(n1), Some(n2)) = (php::numeric(s1, false), php::numeric(s2, false)) {
        let (o1, o2) = (n1.overflow, n2.overflow);
        let to_f = |n: Number| match n {
            Number::Int(i) => i as f64,
            Number::Float(f) => f,
        };
        let (d1, d2) = (to_f(n1.number), to_f(n2.number));
        if o1 != 0 && o1 == o2 && d1 - d2 == 0.0 {
            return ordering(s1.cmp(s2));
        }
        return match (n1.number, n2.number) {
            (Number::Int(a), Number::Int(b)) => ordering(a.cmp(&b)),
            (Number::Int(_), Number::Float(_)) if o2 != 0 => -i32::from(o2),
            (Number::Float(_), Number::Int(_)) if o1 != 0 => i32::from(o1),
            (Number::Float(a), Number::Float(b)) if a == b && !a.is_finite() => {
                ordering(s1.cmp(s2))
            }
            _ => normalize(d1 - d2),
        };
    }
    ordering(s1.cmp(s2))
}

fn compare_int_to_string(i: i64, s: &[u8]) -> i32 {
    match php::is_numeric(s) {
        Some(Number::Int(j)) => ordering(i.cmp(&j)),
        Some(Number::Float(f)) => three_way(i as f64, f),
        None => ordering(php::int_to_string(i).as_slice().cmp(s)),
    }
}

fn compare_float_to_string(d: f64, s: &[u8]) -> i32 {
    match php::is_numeric(s) {
        Some(Number::Int(j)) => three_way(d, j as f64),
        Some(Number::Float(f)) => three_way(d, f),
        None => ordering(php::float_to_string(d).as_bytes().cmp(s)),
    }
}

/// `zend_hash_compare()` without key order, as `==` and `<` use for arrays.
fn compare_arrays(a: &Array, b: &Array, w: &mut Warnings) -> i32 {
    if a.ptr_eq(b) {
        return 0;
    }
    if a.len() != b.len() {
        return if a.len() > b.len() { 1 } else { -1 };
    }
    for (key, value) in a.iter() {
        let Some(other) = b.get(key) else {
            return 1;
        };
        let result = compare(value, other, w);
        if result != 0 {
            return result;
        }
    }
    0
}

/// `zend_std_compare_objects()` for an object and a non-object.
fn compare_object_to_value(
    object: &Rc<dyn Object>,
    value: &Value,
    object_left: bool,
    w: &mut Warnings,
) -> i32 {
    let casted = match value {
        Value::Bool(_) => Some(Value::Bool(true)),
        Value::String(_) => object.to_php_string().map(Value::String),
        Value::Int(_) | Value::Float(_) => {
            let int = matches!(value, Value::Int(_));
            w.notice(format!(
                "Object of class {} could not be converted to {}",
                object.class_name(),
                if int { "int" } else { "float" }
            ));
            Some(if int {
                Value::Int(1)
            } else {
                Value::Float(1.0)
            })
        }
        _ => None,
    };
    match casted {
        Some(casted) if object_left => compare(&casted, value, w),
        Some(casted) => compare(value, &casted, w),
        None if object_left => 1,
        None => -1,
    }
}

/// `zend_compare()`: -1, 0 or 1. Uncomparable operands yield 1.
pub fn compare(a: &Value, b: &Value, w: &mut Warnings) -> i32 {
    use Value::*;
    match (a, b) {
        (Int(x), Int(y)) => ordering(x.cmp(y)),
        (Float(x), Int(y)) => three_way(*x, *y as f64),
        (Int(x), Float(y)) => three_way(*x as f64, *y),
        (Float(x), Float(y)) => three_way(*x, *y),
        (Array(x), Array(y)) => compare_arrays(x, y, w),
        (Null | Bool(false), Null | Bool(false)) | (Bool(true), Bool(true)) => 0,
        (Null, Bool(true)) => -1,
        (Bool(true), Null) => 1,
        (String(x), String(y)) => smart_strcmp(x, y),
        (Null, String(y)) => {
            if y.is_empty() {
                0
            } else {
                -1
            }
        }
        (String(x), Null) => {
            if x.is_empty() {
                0
            } else {
                1
            }
        }
        (Int(x), String(y)) => compare_int_to_string(*x, y),
        (String(x), Int(y)) => -compare_int_to_string(*y, x),
        (Float(x), String(y)) => {
            if x.is_nan() {
                1
            } else {
                compare_float_to_string(*x, y)
            }
        }
        (String(x), Float(y)) => {
            if y.is_nan() {
                1
            } else {
                -compare_float_to_string(*y, x)
            }
        }
        (Object(_), Null) => 1,
        (Null, Object(_)) => -1,
        (Object(x), Object(y)) => {
            if Rc::ptr_eq(x, y) {
                0
            } else if x.class_name() != y.class_name() {
                UNCOMPARABLE
            } else {
                compare_arrays(&x.properties(), &y.properties(), w)
            }
        }
        (Object(x), _) => compare_object_to_value(x, b, true, w),
        (_, Object(y)) => compare_object_to_value(y, a, false, w),
        (Null | Bool(false), _) => -i32::from(b.to_bool()),
        (Bool(true), _) => i32::from(!b.to_bool()),
        (_, Null | Bool(false)) => i32::from(a.to_bool()),
        (_, Bool(true)) => -i32::from(!a.to_bool()),
        (Array(_), _) => 1,
        (_, Array(_)) => -1,
    }
}

/// `==`.
pub fn equals(a: &Value, b: &Value, w: &mut Warnings) -> bool {
    compare(a, b, w) == 0
}

/// `===`.
pub fn identical(a: &Value, b: &Value) -> bool {
    use Value::*;
    match (a, b) {
        (Null, Null) => true,
        (Bool(x), Bool(y)) => x == y,
        (Int(x), Int(y)) => x == y,
        (Float(x), Float(y)) => x == y,
        (String(x), String(y)) => x == y,
        (Array(x), Array(y)) => {
            x.ptr_eq(y)
                || (x.len() == y.len()
                    && x.iter()
                        .zip(y.iter())
                        .all(|((k1, v1), (k2, v2))| k1 == k2 && identical(v1, v2)))
        }
        (Object(x), Object(y)) => Rc::ptr_eq(x, y),
        _ => false,
    }
}
