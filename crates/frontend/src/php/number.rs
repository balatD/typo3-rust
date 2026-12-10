//! `round()` and `number_format()` of PHP 8.2 (`ext/standard/math.c`), including the
//! pre-rounding that PHP 8.4 removed.

fn intlog10abs(value: f64) -> i32 {
    let value = value.abs();
    if !(1e-8..=1e22).contains(&value) {
        return value.log10().floor() as i32;
    }
    const VALUES: [f64; 31] = [
        1e-8, 1e-7, 1e-6, 1e-5, 1e-4, 1e-3, 1e-2, 1e-1, 1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7,
        1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16, 1e17, 1e18, 1e19, 1e20, 1e21, 1e22,
    ];
    let mut result: i32 = 15;
    for step in [8, 4, 2, 1] {
        if value < VALUES[result as usize] {
            result -= step;
        } else {
            result += step;
        }
    }
    if value < VALUES[result as usize] {
        result -= 1;
    }
    result - 8
}

fn intpow10(power: i32) -> f64 {
    if (0..=22).contains(&power) {
        10f64.powi(power)
    } else {
        10f64.powf(f64::from(power))
    }
}

/// `php_round_helper()` with `PHP_ROUND_HALF_UP`.
fn round_helper(value: f64) -> f64 {
    if value >= 0.0 {
        (value + 0.5).floor()
    } else {
        (value - 0.5).ceil()
    }
}

/// `round($value, $places)` (`_php_math_round()` with `PHP_ROUND_HALF_UP`).
pub fn round(value: f64, places: i64) -> f64 {
    if !value.is_finite() || value == 0.0 {
        return value;
    }
    let places = places.clamp(i64::from(i32::MIN) + 1, i64::from(i32::MAX)) as i32;
    let precision_places = 14 - intlog10abs(value);
    let f1 = intpow10(places.abs());
    let mut tmp;
    if precision_places > places && precision_places - 15 < places {
        let use_precision = precision_places;
        let f2 = intpow10(use_precision.abs());
        tmp = if use_precision >= 0 {
            value * f2
        } else {
            value / f2
        };
        tmp = round_helper(tmp);
        let use_precision = (places - precision_places).max(i32::MIN + 1);
        tmp /= intpow10(use_precision.abs());
    } else {
        tmp = if places >= 0 { value * f1 } else { value / f1 };
        if tmp.abs() >= 1e15 {
            return value;
        }
    }
    tmp = round_helper(tmp);
    if places.abs() < 23 {
        if places > 0 { tmp / f1 } else { tmp * f1 }
    } else {
        let rounded: f64 = format!("{tmp:15.6}e{}", -places)
            .trim()
            .parse()
            .unwrap_or(value);
        if rounded.is_finite() { rounded } else { value }
    }
}

/// `number_format()`.
pub fn number_format(value: f64, decimals: i64, dec_point: &str, thousands_sep: &str) -> String {
    let mut negative = value < 0.0;
    let decimals = decimals.clamp(0, i64::from(i32::MAX)) as i32;
    let d = round(value.abs(), i64::from(decimals));
    if d.is_nan() {
        return "nan".to_string();
    }
    if d.is_infinite() {
        return "inf".to_string();
    }
    let formatted = format!("{:.*}", decimals.min(318) as usize, d);
    if negative && d == 0.0 {
        negative = false;
    }
    let (integral, fraction) = match formatted.split_once('.') {
        Some((i, f)) if decimals > 0 => (i, Some(f)),
        _ => (formatted.as_str(), None),
    };
    let mut out = String::new();
    if negative {
        out.push('-');
    }
    let digits = integral.as_bytes();
    for (index, digit) in digits.iter().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push_str(thousands_sep);
        }
        out.push(*digit as char);
    }
    if decimals > 0 {
        out.push_str(dec_point);
        let fraction = fraction.unwrap_or("");
        out.push_str(fraction);
        for _ in fraction.len()..decimals as usize {
            out.push('0');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_like_php_8_2() {
        assert_eq!(round(1.955, 2), 1.96);
        assert_eq!(round(5.045, 2), 5.05);
        assert_eq!(round(5.055, 2), 5.06);
        assert_eq!(round(-0.4, 0).to_bits(), (-0.0f64).to_bits());
    }

    #[test]
    fn formats_numbers() {
        assert_eq!(number_format(-1234.567, 2, ".", ","), "-1,234.57");
        assert_eq!(number_format(0.5, 0, ".", ","), "1");
        assert_eq!(number_format(1.005, 2, ".", ","), "1.01");
        assert_eq!(number_format(f64::INFINITY, 0, ".", ","), "inf");
    }
}
