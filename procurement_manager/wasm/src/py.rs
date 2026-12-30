//! Python value semantics the Python blueprint's outputs depend on: float `repr`,
//! `%g` and `round`, `str()` of JSON values, truthiness, and `json.dumps` text.
use serde_json::{Map, Number, Value};
use sha2::{Digest, Sha256};

pub type Obj = Map<String, Value>;

pub fn sha256(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

/// Shortest round-trip digits and the decimal-point position of a finite, non-zero float.
fn shortest(x: f64) -> (String, i32) {
    let text = format!("{:e}", x.abs());
    let (mantissa, exponent) = text.split_once('e').expect("exponent form");
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let digits = digits.trim_end_matches('0').to_string();
    let digits = if digits.is_empty() { "0".into() } else { digits };
    (digits, exponent.parse::<i32>().expect("exponent") + 1)
}

/// Python's `repr(float)`.
pub fn float_repr(x: f64) -> String {
    if x.is_nan() {
        return "nan".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf" } else { "-inf" }.into();
    }
    let sign = if x.is_sign_negative() { "-" } else { "" };
    if x == 0.0 {
        return format!("{sign}0.0");
    }
    let (digits, point) = shortest(x);
    let body = if point <= -4 || point > 16 {
        let exponent = point - 1;
        let mantissa = if digits.len() == 1 {
            digits.clone()
        } else {
            format!("{}.{}", &digits[..1], &digits[1..])
        };
        let sign = if exponent < 0 { '-' } else { '+' };
        format!("{mantissa}e{sign}{:02}", exponent.abs())
    } else if point <= 0 {
        format!("0.{}{digits}", "0".repeat((-point) as usize))
    } else if point as usize >= digits.len() {
        format!("{digits}{}.0", "0".repeat(point as usize - digits.len()))
    } else {
        format!("{}.{}", &digits[..point as usize], &digits[point as usize..])
    };
    format!("{sign}{body}")
}

/// Python's `format(x, ".{precision}g")`.
pub fn format_g(x: f64, precision: usize) -> String {
    let precision = precision.max(1);
    if x == 0.0 {
        return if x.is_sign_negative() { "-0" } else { "0" }.into();
    }
    if !x.is_finite() {
        return float_repr(x);
    }
    let scientific = format!("{:.*e}", precision - 1, x);
    let (mantissa, exponent) = scientific.split_once('e').expect("exponent form");
    let exponent: i32 = exponent.parse().expect("exponent");
    let strip = |s: &str| -> String {
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            s.to_string()
        }
    };
    if exponent < -4 || exponent >= precision as i32 {
        let sign = if exponent < 0 { '-' } else { '+' };
        format!("{}e{sign}{:02}", strip(mantissa), exponent.abs())
    } else {
        let decimals = (precision as i32 - 1 - exponent).max(0) as usize;
        strip(&format!("{x:.decimals$}"))
    }
}

/// Python's `round(x, digits)` for a float: the nearest float to the correctly
/// rounded decimal.
pub fn round_to(x: f64, digits: usize) -> f64 {
    if !x.is_finite() {
        return x;
    }
    format!("{x:.digits$}").parse().expect("formatted float")
}

pub fn round2(x: f64) -> f64 {
    round_to(x, 2)
}

/// `format(x, ",.{decimals}f")`.
pub fn grouped(x: f64, decimals: usize) -> String {
    let text = format!("{x:.decimals$}");
    let (sign, rest) = match text.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", text.as_str()),
    };
    let (whole, fraction) = match rest.split_once('.') {
        Some((w, f)) => (w, Some(f)),
        None => (rest, None),
    };
    let mut out = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    match fraction {
        Some(f) => format!("{sign}{out}.{f}"),
        None => format!("{sign}{out}"),
    }
}

pub fn number_repr(n: &Number) -> String {
    if n.is_f64() {
        float_repr(n.as_f64().expect("float"))
    } else {
        n.to_string()
    }
}

pub fn float(x: f64) -> Value {
    Number::from_f64(x).map(Value::Number).unwrap_or(Value::Null)
}

/// Python truthiness of a JSON value.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// `value or fallback`.
pub fn or<'a>(value: &'a Value, fallback: &'a Value) -> &'a Value {
    if truthy(value) { value } else { fallback }
}

fn repr_str(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut out = String::from(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => out.push_str(&format!("\\x{:02x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// Python's `repr()` of a JSON value.
pub fn repr(v: &Value) -> String {
    match v {
        Value::String(s) => repr_str(s),
        Value::Array(items) => format!("[{}]", items.iter().map(repr).collect::<Vec<_>>().join(", ")),
        Value::Object(map) => format!(
            "{{{}}}",
            map.iter().map(|(k, v)| format!("{}: {}", repr_str(k), repr(v))).collect::<Vec<_>>().join(", ")
        ),
        other => text(other),
    }
}

/// Python's `str()` of a JSON value.
pub fn text(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Number(n) => number_repr(n),
        Value::String(s) => s.clone(),
        other => repr(other),
    }
}

/// `str(value or "")`.
pub fn text_or_empty(v: &Value) -> String {
    if truthy(v) { text(v) } else { String::new() }
}

/// `str(value or "").strip()`.
pub fn clean(v: &Value) -> String {
    text_or_empty(v).trim().to_string()
}

/// `s[:n]` by code point.
pub fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

pub fn chars(s: &str) -> usize {
    s.chars().count()
}

#[derive(Clone, Copy)]
pub struct Dumps {
    pub sort_keys: bool,
    pub compact: bool,
    pub ensure_ascii: bool,
}

/// `json.dumps(sort_keys=True)`: the default separators and ASCII escapes.
pub const SORTED: Dumps = Dumps { sort_keys: true, compact: false, ensure_ascii: true };
/// `json.dumps(sort_keys=True, ensure_ascii=False, separators=(",", ":"))`.
pub const CANONICAL: Dumps = Dumps { sort_keys: true, compact: true, ensure_ascii: false };
/// `json.dumps(sort_keys=True, ensure_ascii=False)`: published JSON documents.
pub const PUBLISHED: Dumps = Dumps { sort_keys: true, compact: false, ensure_ascii: false };
/// `json.dumps(ensure_ascii=False)`: insertion order and default separators.
pub const ORDERED_UNICODE: Dumps = Dumps { sort_keys: false, compact: false, ensure_ascii: false };

fn escape(s: &str, ascii: bool, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c if ascii && (c as u32) > 0x7e => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{unit:04x}"));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

pub fn dumps(value: &Value, options: Dumps) -> String {
    fn write(value: &Value, o: Dumps, out: &mut String) {
        let (item, key) = if o.compact { (",", ":") } else { (", ", ": ") };
        match value {
            Value::Null => out.push_str("null"),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::Number(n) => out.push_str(&if n.is_f64() {
                let x = n.as_f64().expect("float");
                if x.is_finite() { float_repr(x) } else { "NaN".into() }
            } else {
                n.to_string()
            }),
            Value::String(s) => escape(s, o.ensure_ascii, out),
            Value::Array(items) => {
                out.push('[');
                for (i, v) in items.iter().enumerate() {
                    if i > 0 {
                        out.push_str(item);
                    }
                    write(v, o, out);
                }
                out.push(']');
            }
            Value::Object(map) => {
                let mut keys: Vec<&String> = map.keys().collect();
                if o.sort_keys {
                    keys.sort();
                }
                out.push('{');
                for (i, k) in keys.into_iter().enumerate() {
                    if i > 0 {
                        out.push_str(item);
                    }
                    escape(k, o.ensure_ascii, out);
                    out.push_str(key);
                    write(&map[k], o, out);
                }
                out.push('}');
            }
        }
    }
    let mut out = String::new();
    write(value, options, &mut out);
    out
}

/// `hashlib.sha256(json.dumps(value, sort_keys=True, ensure_ascii=False, separators=(",", ":")))`.
pub fn fingerprint(value: &Value) -> String {
    sha256(&dumps(value, CANONICAL))
}

/// `dict.fromkeys(values)`: first occurrence order, by JSON equality.
pub fn unique(values: impl IntoIterator<Item = Value>) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for v in values {
        if !out.contains(&v) {
            out.push(v);
        }
    }
    out
}

pub fn unique_strings(values: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for v in values {
        if !out.contains(&v) {
            out.push(v);
        }
    }
    out
}

pub fn list(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

/// `value if isinstance(value, dict) else {}`.
pub fn dict(value: &Value) -> Obj {
    value.as_object().cloned().unwrap_or_default()
}

/// Python's `float(value)` for a JSON number or numeric string.
pub fn to_float(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::String(s) => parse_float(s),
        _ => None,
    }
}

/// Python's `float(str)`: surrounding whitespace and underscores between digits.
pub fn parse_float(s: &str) -> Option<f64> {
    let s = s.trim();
    let lowered = s.to_ascii_lowercase();
    let body = lowered.trim_start_matches(['+', '-']);
    if matches!(body, "inf" | "infinity" | "nan") {
        return s.parse().ok().or(Some(if lowered.starts_with('-') { f64::NEG_INFINITY } else { f64::INFINITY }));
    }
    if s.is_empty() || !s.chars().all(|c| c.is_ascii_digit() || "+-.eE_".contains(c)) {
        return None;
    }
    s.replace('_', "").parse().ok()
}

/// A value as Python reads it back from a committed artifact: object keys sorted.
pub fn sorted_keys(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut entries: Vec<(String, Value)> = map.into_iter().collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(entries.into_iter().map(|(k, v)| (k, sorted_keys(v))).collect())
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sorted_keys).collect()),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn float_repr_matches_python() {
        for (x, want) in [
            (1.0, "1.0"), (0.1, "0.1"), (1e16, "1e+16"), (1e15, "1000000000000000.0"),
            (0.0001, "0.0001"), (0.00001, "1e-05"), (123.456, "123.456"), (-2.5, "-2.5"),
            (1.5e-7, "1.5e-07"), (12345678901234567890.0, "1.2345678901234567e+19"), (0.0, "0.0"),
        ] {
            assert_eq!(float_repr(x), want, "{x}");
        }
    }

    #[test]
    fn g_and_round_match_python() {
        assert_eq!(format_g(16.0, 6), "16");
        assert_eq!(format_g(2.5, 6), "2.5");
        assert_eq!(format_g(1234567.0, 6), "1.23457e+06");
        assert_eq!(format_g(0.0001, 12), "0.0001");
        assert_eq!(format_g(5299.99, 12), "5299.99");
        assert_eq!(format_g(0.1 + 0.2, 12), "0.3");
        assert_eq!(round2(2.675), 2.67);
        assert_eq!(round2(0.125), 0.12);
        assert_eq!(round2(1.005), 1.0);
        assert_eq!(grouped(1234567.891, 2), "1,234,567.89");
        assert_eq!(grouped(-999.5, 0), "-1,000");
    }

    #[test]
    fn dumps_matches_python() {
        let v = json!({"b": [1, 2.0, "é"], "a": null});
        assert_eq!(dumps(&v, SORTED), r#"{"a": null, "b": [1, 2.0, "\u00e9"]}"#);
        assert_eq!(dumps(&v, CANONICAL), r#"{"a":null,"b":[1,2.0,"é"]}"#);
        assert_eq!(text(&json!([1.0, "x", null])), "[1.0, 'x', None]");
    }
}
