//! Python's own words for values, where core's messages and stored rows carry them: `repr` (a refusal's `{x!r}`) and
//! `json.dumps` (db.dumps' rows, and the sizes core checks), so both cores write and say the same.

use serde_json::Value;
use std::fmt::Write;

/// A float as Python's repr writes it: the shortest digits, positional from 1e-4 to 1e16, else `1e+16`, `1.5e-07`.
pub fn float(f: f64) -> String {
    if !f.is_finite() {
        return if f.is_nan() {
            "NaN".into()
        } else if f > 0.0 {
            "Infinity".into()
        } else {
            "-Infinity".into()
        };
    }
    let sci = format!("{f:e}"); // the shortest digits: -1.5e-7
    let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let (sign, mantissa) = mantissa.strip_prefix('-').map_or(("", mantissa), |m| ("-", m));
    let digits = mantissa.replace('.', "");
    if !(-4..16).contains(&exp) {
        let (first, rest) = digits.split_at(1);
        let rest = if rest.is_empty() { String::new() } else { format!(".{rest}") };
        return format!("{sign}{first}{rest}e{}{:02}", if exp < 0 { '-' } else { '+' }, exp.abs());
    }
    if exp < 0 {
        return format!("{sign}0.{}{digits}", "0".repeat((-exp - 1) as usize));
    }
    let whole = exp as usize + 1;
    let (int, frac) = if digits.len() > whole {
        (digits[..whole].to_string(), digits[whole..].to_string())
    } else {
        (format!("{digits}{}", "0".repeat(whole - digits.len())), "0".into())
    };
    format!("{sign}{int}.{frac}")
}

/// Python's `str.isprintable`, for the characters a name is likely to hold: no control, format or separator.
fn printable(c: char) -> bool {
    let n = c as u32;
    !(n < 0x20
        || (0x7f..=0xa0).contains(&n)
        || n == 0xad
        || (0x2000..=0x200f).contains(&n)
        || (0x2028..=0x202f).contains(&n)
        || (0x205f..=0x206f).contains(&n)
        || n == 0x3000
        || n == 0xfeff)
}

/// A string as Python's repr writes it: 'x', or "it's" when it holds a ' and no ".
pub fn repr(s: &str) -> String {
    let q = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut out = String::from(q);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == q => {
                out.push('\\');
                out.push(c)
            }
            c if printable(c) => out.push(c),
            c if (c as u32) < 0x100 => _ = write!(out, "\\x{:02x}", c as u32),
            c => _ = write!(out, "\\u{:04x}", c as u32),
        }
    }
    out.push(q);
    out
}

/// Any JSON value as Python's repr writes what json.loads makes of it: None, True, 5, 'x', [1, 2], {'a': 1}.
pub fn repr_value(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::Number(n) => n.as_f64().filter(|_| n.is_f64()).map_or(n.to_string(), float),
        Value::String(s) => repr(s),
        Value::Array(a) => format!("[{}]", a.iter().map(repr_value).collect::<Vec<_>>().join(", ")),
        Value::Object(o) => {
            format!(
                "{{{}}}",
                o.iter().map(|(k, v)| format!("{}: {}", repr(k), repr_value(v))).collect::<Vec<_>>().join(", ")
            )
        }
    }
}

/// `json.dumps(v)` as Python writes it, ASCII only: `compact` is db.dumps' separators (`,` `:`), else `, ` `: `.
pub fn dumps(v: &Value, compact: bool) -> String {
    let mut out = String::new();
    dump(v, if compact { (",", ":") } else { (", ", ": ") }, true, &mut out);
    out
}

/// `json.dumps(v, sort_keys=True, separators=(",", ":"), ensure_ascii=False)`: canonical JSON, as approvals.py
/// `canonical_sha256` hashes it (keys in code point order, which is UTF-8's byte order).
pub fn canonical(v: &Value) -> String {
    fn sorted(v: &Value) -> Value {
        match v {
            Value::Array(a) => Value::Array(a.iter().map(sorted).collect()),
            Value::Object(o) => {
                let mut keys: Vec<_> = o.keys().collect();
                keys.sort();
                Value::Object(keys.into_iter().map(|k| (k.clone(), sorted(&o[k]))).collect())
            }
            v => v.clone(),
        }
    }
    let mut out = String::new();
    dump(&sorted(v), (",", ":"), false, &mut out);
    out
}

fn dump(v: &Value, (item, key): (&str, &str), ascii: bool, out: &mut String) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&n.as_f64().filter(|_| n.is_f64()).map_or(n.to_string(), float)),
        Value::String(s) => string(s, ascii, out),
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push_str(item);
                }
                dump(x, (item, key), ascii, out);
            }
            out.push(']');
        }
        Value::Object(o) => {
            out.push('{');
            for (i, (k, x)) in o.iter().enumerate() {
                if i > 0 {
                    out.push_str(item);
                }
                string(k, ascii, out);
                out.push_str(key);
                dump(x, (item, key), ascii, out);
            }
            out.push('}');
        }
    }
}

fn string(s: &str, ascii: bool, out: &mut String) {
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
            ' '..='~' => out.push(c),
            c if !ascii && c >= ' ' => out.push(c),
            c => {
                let mut units = [0u16; 2];
                for u in c.encode_utf16(&mut units) {
                    _ = write!(out, "\\u{u:04x}");
                }
            }
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn floats_as_python_writes_them() {
        for (f, said) in [
            (0.7, "0.7"),
            (1e16, "1e+16"),
            (1.5e-7, "1.5e-07"),
            (0.0001, "0.0001"),
            (123456.25, "123456.25"),
            (1e15, "1000000000000000.0"),
            (-2.5, "-2.5"),
        ] {
            assert_eq!(float(f), said);
        }
    }

    #[test]
    fn reprs_and_dumps_as_python_writes_them() {
        assert_eq!(repr("it's"), "\"it's\"");
        assert_eq!(repr("a'\"\n"), "'a\\'\"\\n'");
        assert_eq!(repr_value(&json!([null, true, 5, "x", {"a": 1.5}])), "[None, True, 5, 'x', {'a': 1.5}]");
        let v = json!({"layers": {"None": {"app.x": "é😀\u{7f}"}}, "groups": [1, 0.5]});
        assert_eq!(dumps(&v, true), r#"{"layers":{"None":{"app.x":"\u00e9\ud83d\ude00\u007f"}},"groups":[1,0.5]}"#);
        assert_eq!(dumps(&json!({"a": [1, 2]}), false), r#"{"a": [1, 2]}"#);
        let card = json!({"z": "é\u{7f}\u{1}", "a": {"y": 1.0, "b": [true]}});
        assert_eq!(canonical(&card), "{\"a\":{\"b\":[true],\"y\":1.0},\"z\":\"é\u{7f}\\u0001\"}");
    }
}
