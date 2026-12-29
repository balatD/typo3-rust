//! `ImageVariantsUtility`: the widths of an image for the breakpoints.

use typo3_fluid_typo3::php::{to_float, to_int};
use typo3_php::operators::{Arithmetic, arithmetic};
use typo3_php::{Array, Key, Value, Warnings};

use crate::as_array;

const DEFAULT: [(&str, Option<i64>, i64); 6] = [
    ("default", Some(1400), 1280),
    ("xlarge", Some(1200), 1100),
    ("large", Some(992), 920),
    ("medium", Some(768), 680),
    ("small", Some(576), 500),
    ("extrasmall", None, 374),
];

#[derive(Default)]
pub struct Options {
    pub multiplier: Option<Array>,
    pub gutters: Option<Array>,
    pub corrections: Option<Array>,
    pub aspect_ratio: Option<f64>,
}

/// `getImageVariants()`.
pub fn image_variants(variants: Option<Array>, options: Options) -> Array {
    let variants = variants.filter(|variants| !variants.is_empty());
    let mut variants: Array = variants
        .unwrap_or_else(default)
        .iter()
        .filter_map(|(name, properties)| Some((name.clone(), variant(properties)?)))
        .collect();
    let width_of = |name: &Key, variants: &Array| {
        as_array(variants.get(name)?)?
            .get(&Key::from("width"))
            .cloned()
    };
    let set = |name: &Key, property: &str, value: Value, variants: &mut Array| {
        if let Some(Value::Array(variant)) = variants.get_mut(name) {
            variant.insert(property, value);
        }
    };
    for (name, value) in positive(options.gutters) {
        if let Some(width) = width_of(&name, &variants) {
            let width = (to_float(&width) - to_float(&value)).ceil();
            set(&name, "width", Value::Int(width as i64), &mut variants);
        }
    }
    for (name, value) in positive(options.multiplier) {
        if let Some(width) = width_of(&name, &variants) {
            let width = (to_float(&width) * to_float(&value)).ceil();
            set(&name, "width", Value::Int(width as i64), &mut variants);
        }
    }
    for (name, value) in positive(options.corrections) {
        if let Some(width) = width_of(&name, &variants)
            && let Ok(width) = arithmetic(
                Arithmetic::Sub,
                &width,
                &value,
                &mut Warnings(&mut Vec::new()),
            )
        {
            set(&name, "width", width, &mut variants);
        }
    }
    if let Some(ratio) = options.aspect_ratio.filter(|ratio| *ratio > 0.0) {
        let names: Vec<Key> = variants.keys().cloned().collect();
        for name in names {
            set(&name, "aspectRatio", Value::Float(ratio), &mut variants);
        }
    }
    variants
}

fn default() -> Array {
    let variants = DEFAULT.into_iter().map(|(name, breakpoint, width)| {
        let mut variant = Array::new();
        if let Some(breakpoint) = breakpoint {
            variant.insert("breakpoint", breakpoint);
        }
        variant.insert("width", width);
        (Key::from(name), Value::Array(variant))
    });
    variants.collect()
}

fn is_numeric(value: &Value) -> bool {
    match value {
        Value::Int(_) | Value::Float(_) => true,
        Value::String(text) => typo3_php::php::is_numeric(text).is_some(),
        _ => false,
    }
}

fn is_positive(value: &Value) -> bool {
    is_numeric(value) && to_float(value) > 0.0
}

fn positive(values: Option<Array>) -> Vec<(Key, Value)> {
    let values = values.unwrap_or_default();
    let values = values.iter().filter(|(_, value)| is_positive(value));
    values
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

/// `processVariants()` and `processResolutions()` of one variant, `None` without a width.
fn variant(properties: &Value) -> Option<Value> {
    let mut variant = Array::new();
    let mut sizes = None;
    for (name, value) in as_array(properties)?.iter() {
        let Key::String(name) = name else {
            continue;
        };
        match name.as_slice() {
            b"sizes" => {
                sizes = as_array(value).cloned();
                variant.insert("sizes", Value::Null);
            }
            b"aspectRatio" if is_positive(value) => {
                variant.insert("aspectRatio", Value::Float(to_float(value)));
            }
            b"breakpoint" | b"width" if is_positive(value) => {
                variant.insert(Key::String(name.clone()), Value::Int(to_int(value)));
            }
            _ => {}
        }
    }
    variant.get(&Key::from("width"))?;
    variant.insert("sizes", resolutions(&sizes.unwrap_or_default()));
    Some(Value::Array(variant))
}

/// `processSizes()`: the pixel densities in ascending order, always with "1x".
fn resolutions(sizes: &Array) -> Array {
    let mut found: Vec<(String, Value)> = Vec::new();
    for (name, settings) in sizes.iter() {
        let multiplier = as_array(settings).and_then(|settings| {
            let multiplier = settings.get(&Key::from("multiplier"))?;
            (is_numeric(multiplier) && to_float(multiplier) >= 1.0).then(|| number(multiplier))
        });
        let Some((multiplier, density)) = multiplier.zip(density(name)) else {
            continue;
        };
        match found.iter_mut().find(|(known, _)| *known == density) {
            Some((_, known)) => *known = multiplier,
            None => found.push((density, multiplier)),
        }
    }
    if !found.iter().any(|(density, _)| density == "1") {
        found.push(("1".into(), Value::Int(1)));
    }
    let as_number = |text: &str| to_float(&Value::from(text));
    found.sort_by(|(a, _), (b, _)| as_number(a).total_cmp(&as_number(b)));
    let sizes = found.into_iter().map(|(density, multiplier)| {
        let multiplier: Array = [("multiplier", multiplier)].into_iter().collect();
        (
            Key::from(format!("{density}x").as_str()),
            Value::Array(multiplier),
        )
    });
    sizes.collect()
}

/// `1 * $value`
fn number(value: &Value) -> Value {
    let mut problems = Vec::new();
    arithmetic(
        Arithmetic::Mul,
        &Value::Int(1),
        value,
        &mut Warnings(&mut problems),
    )
    .unwrap_or(Value::Int(1))
}

/// "1.5" of "1.5x" with at most one decimal, `None` for other names.
fn density(name: &Key) -> Option<String> {
    let Key::String(name) = name else {
        return None;
    };
    let density = std::str::from_utf8(name).ok()?.strip_suffix('x')?;
    let value = Value::from(density);
    let number = to_float(&value);
    let is_valid = is_numeric(&value) && number >= 1.0 && number == (number * 10.0).round() / 10.0;
    is_valid.then(|| density.to_string())
}
