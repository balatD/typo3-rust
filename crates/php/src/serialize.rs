//! `serialize()` and `unserialize()` of scalars and arrays (`ext/standard/var.c`).

use crate::php::float_repr;
use crate::{Array, Key, Value};

/// `serialize()`; objects without `Object::serialized_properties()` serialize as `N;`.
pub fn serialize(value: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    write(&mut out, value);
    out
}

fn write(out: &mut Vec<u8>, value: &Value) {
    match value {
        Value::Object(object) => match object.serialized_properties() {
            Some(properties) => {
                let class = object.class_name().as_bytes();
                out.extend_from_slice(format!("O:{}:\"", class.len()).as_bytes());
                out.extend_from_slice(class);
                out.extend_from_slice(format!("\":{}:{{", properties.len()).as_bytes());
                write_entries(out, &properties);
                out.push(b'}');
            }
            None => out.extend_from_slice(b"N;"),
        },
        Value::Null => out.extend_from_slice(b"N;"),
        Value::Bool(b) => out.extend_from_slice(if *b { b"b:1;" } else { b"b:0;" }),
        Value::Int(i) => out.extend_from_slice(format!("i:{i};").as_bytes()),
        Value::Float(f) => {
            let repr = if f.is_nan() {
                "NAN".to_string()
            } else if f.is_infinite() {
                if *f > 0.0 { "INF" } else { "-INF" }.to_string()
            } else {
                float_repr(*f)
            };
            out.extend_from_slice(format!("d:{repr};").as_bytes());
        }
        Value::String(s) => write_string(out, s),
        Value::Array(array) => {
            out.extend_from_slice(format!("a:{}:{{", array.len()).as_bytes());
            write_entries(out, array);
            out.push(b'}');
        }
    }
}

fn write_entries(out: &mut Vec<u8>, array: &Array) {
    for (key, value) in array.iter() {
        match key {
            Key::Int(i) => out.extend_from_slice(format!("i:{i};").as_bytes()),
            Key::String(s) => write_string(out, s),
        }
        write(out, value);
    }
}

fn write_string(out: &mut Vec<u8>, s: &[u8]) {
    out.extend_from_slice(format!("s:{}:\"", s.len()).as_bytes());
    out.extend_from_slice(s);
    out.extend_from_slice(b"\";");
}

/// `unserialize($data, ['allowed_classes' => false])` for data without objects; `None` where
/// PHP returns `false` or would create an object.
pub fn unserialize(data: &[u8]) -> Option<Value> {
    let mut parser = Parser {
        data,
        position: 0,
        values: Vec::new(),
        object: None,
    };
    let value = parser.value()?;
    Some(value)
}

/// `unserialize()` of data with objects (`O:`): `object` gets the class name and the serialized
/// properties (mangled names as keys) and creates the object, like `allowed_classes` decides;
/// `None` from it makes the whole call `None`.
pub fn unserialize_with_objects(data: &[u8], object: &ObjectFactory) -> Option<Value> {
    let mut parser = Parser {
        data,
        position: 0,
        values: Vec::new(),
        object: Some(object),
    };
    parser.value()
}

/// Creates an object of `unserialize()` from its class name and serialized properties.
pub type ObjectFactory<'f> = dyn Fn(&[u8], Array) -> Option<Value> + 'f;

struct Parser<'a> {
    data: &'a [u8],
    position: usize,
    /// The values so far, `None` while one is being read; `r:<number>` refers to an object.
    values: Vec<Option<Value>>,
    object: Option<&'a ObjectFactory<'a>>,
}

impl Parser<'_> {
    fn expect(&mut self, byte: u8) -> Option<()> {
        (self.data.get(self.position) == Some(&byte)).then(|| self.position += 1)
    }

    fn integer(&mut self, terminator: u8) -> Option<i64> {
        let start = self.position;
        let end = start + self.data[start..].iter().position(|&b| b == terminator)?;
        let text = std::str::from_utf8(&self.data[start..end]).ok()?;
        let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        self.position = end + 1;
        text.parse().ok()
    }

    fn string(&mut self) -> Option<Vec<u8>> {
        let length = usize::try_from(self.integer(b':')?).ok()?;
        self.expect(b'"')?;
        let bytes = self
            .data
            .get(self.position..self.position + length)?
            .to_vec();
        self.position += length;
        self.expect(b'"')?;
        self.expect(b';')?;
        Some(bytes)
    }

    fn value(&mut self) -> Option<Value> {
        let index = self.values.len();
        self.values.push(None);
        let value = self.read_value()?;
        self.values[index] = Some(value.clone());
        Some(value)
    }

    fn read_value(&mut self) -> Option<Value> {
        let kind = *self.data.get(self.position)?;
        self.position += 1;
        if kind == b'N' {
            self.expect(b';')?;
            return Some(Value::Null);
        }
        self.expect(b':')?;
        match kind {
            b'b' => match self.integer(b';')? {
                0 => Some(Value::Bool(false)),
                1 => Some(Value::Bool(true)),
                _ => None,
            },
            b'i' => self.integer(b';').map(Value::Int),
            b'd' => {
                let start = self.position;
                let end = start + self.data[start..].iter().position(|&b| b == b';')?;
                let text = std::str::from_utf8(&self.data[start..end]).ok()?;
                self.position = end + 1;
                Some(Value::Float(match text {
                    "NAN" => f64::NAN,
                    "INF" => f64::INFINITY,
                    "-INF" => f64::NEG_INFINITY,
                    _ => text.parse().ok()?,
                }))
            }
            b's' => self.string().map(Value::String),
            b'r' => {
                let number = usize::try_from(self.integer(b';')?).ok()?;
                let value = self.values.get(number.checked_sub(1)?)?.clone()?;
                matches!(value, Value::Object(_)).then_some(value)
            }
            b'a' => {
                let array = self.entries()?;
                Some(Value::Array(array))
            }
            b'O' => {
                let object = self.object?;
                let length = usize::try_from(self.integer(b':')?).ok()?;
                self.expect(b'"')?;
                let class = self
                    .data
                    .get(self.position..self.position + length)?
                    .to_vec();
                self.position += length;
                self.expect(b'"')?;
                self.expect(b':')?;
                let properties = self.entries()?;
                object(&class, properties)
            }
            _ => None,
        }
    }

    /// `<count>:{<key><value>...}` of arrays and objects.
    fn entries(&mut self) -> Option<Array> {
        let count = usize::try_from(self.integer(b':')?).ok()?;
        self.expect(b'{')?;
        let mut array = Array::new();
        for _ in 0..count {
            let key = match *self.data.get(self.position)? {
                b'i' => {
                    self.position += 1;
                    self.expect(b':')?;
                    Key::Int(self.integer(b';')?)
                }
                b's' => {
                    self.position += 1;
                    self.expect(b':')?;
                    Key::from_bytes(&self.string()?)
                }
                _ => return None,
            };
            let value = self.value()?;
            array.insert(key, value);
        }
        self.expect(b'}')?;
        Some(array)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_session_data() {
        let data = br#"a:4:{s:10:"moduleData";a:0:{}s:14:"emailMeAtLogin";i:0;s:8:"titleLen";i:50;s:20:"edit_docModuleUpload";s:1:"1";}"#;
        let value = unserialize(data).unwrap();
        assert_eq!(serialize(&value), data.to_vec());
        assert!(unserialize(b"O:8:\"stdClass\":0:{}").is_none());
        assert_eq!(serialize(&Value::Float(0.1)), b"d:0.1;".to_vec());
    }
}
