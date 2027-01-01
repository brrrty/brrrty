//! What `JSON.stringify` gives of a value that holds no others.

use crate::{Value, js_number_to_string};

/// Writes `JSON.stringify(s)` to `out`.
pub fn json_quote(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// `JSON.stringify(v)` of a text, a number, a boolean or `null`. `None` for any other value.
pub fn json_of_bare(v: &Value) -> Option<String> {
    match v {
        Value::Null => Some("null".into()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Number(n) if n.is_finite() => Some(js_number_to_string(*n)),
        Value::Number(_) => Some("null".into()),
        Value::String(s) => {
            let mut out = String::with_capacity(s.len() + 2);
            json_quote(s, &mut out);
            Some(out)
        }
        Value::Undefined
        | Value::Array(_)
        | Value::Object(_)
        | Value::Date(_)
        | Value::Map(_)
        | Value::Function(_)
        | Value::Url(_)
        | Value::Printable(_)
        | Value::Refused(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_value_is_written_as_json_stringify_does() {
        let of = |v: Value| json_of_bare(&v);
        let text = of(Value::String(
            "a\"\\/\u{8}\u{c}\n\r\t\0\u{1f}\u{7f}\u{2028}é".into(),
        ));
        let wrote = "\"a\\\"\\\\/\\b\\f\\n\\r\\t\\u0000\\u001f\u{7f}\u{2028}é\"";
        assert_eq!(text.as_deref(), Some(wrote));
        for (n, wrote) in [
            (-0.0, "0"),
            (1.5, "1.5"),
            (1e21, "1e+21"),
            (f64::NAN, "null"),
            (f64::INFINITY, "null"),
            (f64::NEG_INFINITY, "null"),
        ] {
            assert_eq!(of(Value::Number(n)).as_deref(), Some(wrote));
        }
        assert_eq!(of(Value::Bool(true)).as_deref(), Some("true"));
        assert_eq!(of(Value::Null).as_deref(), Some("null"));
        assert_eq!(of(Value::Undefined), None);
    }
}
