//! An extension command's params checked against its JSON Schema (Draft 2020-12, formats not checked), and refused in
//! the words Python's jsonschema (4.26, `_keywords.py`) gives the first problem, which typed/jobs.py `checked` sends.

use jsonschema::error::{TypeKind, ValidationErrorKind as K};
use serde_json::Value;

/// Ok(None): the params are fine. Ok(Some(words)): the one problem, as Python words it. Err: one this core can't word
/// as Python does, or more than one (Python sends the first in its own order), or a schema it can't build: Python's
/// core answers.
pub fn problem(schema: &Value, params: &Value) -> Result<Option<String>, ()> {
    let checker = jsonschema::options()
        .with_draft(jsonschema::Draft::Draft202012)
        .should_validate_formats(false)
        .build(schema)
        .map_err(|_| ())?;
    let found: Vec<_> = checker.iter_errors(params).take(2).collect();
    let [e] = found.as_slice() else { return if found.is_empty() { Ok(None) } else { Err(()) } };
    let it = || repr(e.instance());
    let words = match e.kind() {
        K::Required { property } => format!("{} is a required property", repr(property)?),
        K::Type { kind: TypeKind::Single(t) } => format!("{} is not of type '{t}'", it()?),
        K::AdditionalProperties { unexpected } if !has_key(schema, "patternProperties") => {
            let mut extra = unexpected.clone();
            extra.sort();
            let names: Result<Vec<String>, ()> = extra.iter().map(|x| py_quote(x)).collect();
            let verb = if extra.len() == 1 { "was" } else { "were" };
            format!("Additional properties are not allowed ({} {verb} unexpected)", names?.join(", "))
        }
        K::Enum { options } => format!("{} is not one of {}", it()?, repr(options)?),
        K::Constant { expected_value } => format!("{} was expected", repr(expected_value)?),
        K::Minimum { limit } => format!("{} is less than the minimum of {}", it()?, repr(limit)?),
        K::Maximum { limit } => format!("{} is greater than the maximum of {}", it()?, repr(limit)?),
        K::ExclusiveMinimum { limit } => format!("{} is less than or equal to the minimum of {}", it()?, repr(limit)?),
        K::ExclusiveMaximum { limit } => {
            format!("{} is greater than or equal to the maximum of {}", it()?, repr(limit)?)
        }
        K::MinLength { limit } | K::MinItems { limit } => {
            format!("{} {}", it()?, if *limit == 1 { "should be non-empty" } else { "is too short" })
        }
        K::MaxLength { limit } | K::MaxItems { limit } => {
            format!("{} {}", it()?, if *limit == 0 { "is expected to be empty" } else { "is too long" })
        }
        K::MinProperties { limit } => {
            format!("{} {}", it()?, if *limit == 1 { "should be non-empty" } else { "does not have enough properties" })
        }
        K::MaxProperties { limit } => {
            format!("{} {}", it()?, if *limit == 0 { "is expected to be empty" } else { "has too many properties" })
        }
        K::Pattern { pattern } => format!("{} does not match {}", it()?, py_quote(pattern)?),
        K::UniqueItems => format!("{} has non-unique elements", it()?),
        K::FalseSchema => format!("False schema does not allow {}", it()?),
        _ => return Err(()),
    };
    Ok(Some(words))
}

/// Whether a key appears anywhere in the schema.
fn has_key(v: &Value, key: &str) -> bool {
    match v {
        Value::Object(o) => o.contains_key(key) || o.values().any(|x| has_key(x, key)),
        Value::Array(a) => a.iter().any(|x| has_key(x, key)),
        _ => false,
    }
}

/// Python's repr() of a JSON value (py.rs), when its words are surely Python's: every string in it ASCII, as py.rs
/// knows which of those Python prints as they are. Err sends the refusal to Python.
fn repr(v: &Value) -> Result<String, ()> {
    fn ascii(v: &Value) -> bool {
        match v {
            Value::String(s) => s.is_ascii(),
            Value::Array(a) => a.iter().all(ascii),
            Value::Object(o) => o.iter().all(|(k, x)| k.is_ascii() && ascii(x)),
            _ => true,
        }
    }
    if ascii(v) {
        Ok(crate::py::repr_value(v))
    } else {
        Err(())
    }
}

/// Python's repr() of an ASCII string; Err for one past ASCII.
pub fn py_quote(s: &str) -> Result<String, ()> {
    if s.is_ascii() {
        Ok(crate::py::repr(s))
    } else {
        Err(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn words_a_problem_as_pythons_jsonschema_does() {
        let schema = json!({"type": "object", "properties": {"file": {"type": "string"}, "n": {"enum": [1, "two"]},
                            "s": {"minLength": 1}}, "required": ["file"], "additionalProperties": false});
        let words = |p: Value| problem(&schema, &p);
        assert_eq!(words(json!({"file": "a"})), Ok(None));
        assert_eq!(words(json!({})), Ok(Some("'file' is a required property".into())));
        assert_eq!(words(json!({"file": 3})), Ok(Some("3 is not of type 'string'".into())));
        assert_eq!(
            words(json!({"file": "a", "x": 1})),
            Ok(Some("Additional properties are not allowed ('x' was unexpected)".into()))
        );
        assert_eq!(
            words(json!({"file": "a", "n": [true, null]})),
            Ok(Some("[True, None] is not one of [1, 'two']".into()))
        );
        assert_eq!(words(json!({"file": "a", "s": ""})), Ok(Some("'' should be non-empty".into())));
        assert_eq!(words(json!({"file": "it's"})), Ok(None));
        assert_eq!(words(json!({"file": 1, "x": 1})), Err(()), "two problems: Python picks the first");
        assert_eq!(words(json!({"file": {"a": "it's"}})), Ok(Some("{'a': \"it's\"} is not of type 'string'".into())));
        assert_eq!(words(json!({"file": 1e300})), Ok(Some("1e+300 is not of type 'string'".into())));
        assert_eq!(words(json!({"file": ["é"]})), Err(()), "past ASCII: Python's words");
    }
}
