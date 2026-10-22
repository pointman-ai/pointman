//! A command's params checked against its JSON Schema before `ext.call` hands them to the extension
//! (docs/dev/review.md, "The node's socket"; EXT-23), so a caller hears `invalid` from the node, as core's
//! `Draft202012Validator` says it for a job.
//!
//! The node checks the keywords extensions' `params` use: `type`, `enum`, `const`, `required`, `properties`,
//! `additionalProperties`, `items`, `minItems`/`maxItems`, `minLength`/`maxLength`, `pattern`, `minimum`/`maximum`
//! and their exclusive forms. Any other keyword (`format`, `oneOf`, …) is left to the extension: core checked the
//! schema itself when the extension was listed, so nothing here can be malformed in a way that matters.

use serde_json::Value;

/// The first way `v` breaks `schema`, as one sentence naming where (`params.line`), or Ok.
pub fn check(schema: &Value, v: &Value) -> Result<(), String> {
    at(schema, v, "params")
}

fn at(schema: &Value, v: &Value, path: &str) -> Result<(), String> {
    let Some(s) = schema.as_object() else {
        // `true`, or a schema that isn't an object: anything goes; `false`: nothing does
        return if schema == &Value::Bool(false) { Err(format!("{path} isn't allowed")) } else { Ok(()) };
    };
    if let Some(t) = s.get("type") {
        let types: Vec<&str> = match t {
            Value::String(one) => vec![one.as_str()],
            Value::Array(many) => many.iter().filter_map(Value::as_str).collect(),
            _ => vec![],
        };
        if !types.is_empty() && !types.iter().any(|t| is(t, v)) {
            return Err(format!("{path} is {}, not {}", kind(v), types.join(" or ")));
        }
    }
    if let Some(choices) = s.get("enum").and_then(Value::as_array) {
        if !choices.iter().any(|c| same(c, v)) {
            let list: Vec<String> = choices.iter().map(Value::to_string).collect();
            return Err(format!("{path} is {v}, not one of {}", list.join(", ")));
        }
    }
    if let Some(c) = s.get("const") {
        if !same(c, v) {
            return Err(format!("{path} is {v}, not {c}"));
        }
    }
    match v {
        Value::Object(o) => {
            for name in s.get("required").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                if !o.contains_key(name) {
                    return Err(format!("{path}.{name} is missing"));
                }
            }
            let props = s.get("properties").and_then(Value::as_object);
            for (name, value) in o {
                let here = format!("{path}.{name}");
                match (props.and_then(|p| p.get(name)), s.get("additionalProperties")) {
                    (Some(sub), _) => at(sub, value, &here)?,
                    (None, Some(Value::Bool(false))) => return Err(format!("{here} isn't one of its params")),
                    (None, Some(extra)) => at(extra, value, &here)?,
                    (None, None) => {}
                }
            }
        }
        Value::Array(a) => {
            if let Some(n) = s.get("minItems").and_then(Value::as_u64) {
                if (a.len() as u64) < n {
                    return Err(format!("{path} has {} items, fewer than {n}", a.len()));
                }
            }
            if let Some(n) = s.get("maxItems").and_then(Value::as_u64) {
                if a.len() as u64 > n {
                    return Err(format!("{path} has {} items, more than {n}", a.len()));
                }
            }
            if let Some(items) = s.get("items") {
                for (i, item) in a.iter().enumerate() {
                    at(items, item, &format!("{path}[{i}]"))?;
                }
            }
        }
        Value::String(text) => {
            let chars = text.chars().count() as u64;
            if let Some(n) = s.get("minLength").and_then(Value::as_u64) {
                if chars < n {
                    return Err(format!("{path} is {chars} characters, fewer than {n}"));
                }
            }
            if let Some(n) = s.get("maxLength").and_then(Value::as_u64) {
                if chars > n {
                    return Err(format!("{path} is {chars} characters, more than {n}"));
                }
            }
            if let Some(p) = s.get("pattern").and_then(Value::as_str) {
                // a pattern the regex crate can't read (look-arounds) is the extension's to check
                if let Ok(re) = regex::Regex::new(p) {
                    if !re.is_match(text) {
                        return Err(format!("{path} doesn't match {p}"));
                    }
                }
            }
        }
        Value::Number(n) => {
            let x = n.as_f64().unwrap_or(f64::NAN);
            let bound = |k: &str| s.get(k).and_then(Value::as_f64);
            if let Some(m) = bound("minimum").filter(|m| x < *m) {
                return Err(format!("{path} is {n}, below {m}"));
            }
            if let Some(m) = bound("maximum").filter(|m| x > *m) {
                return Err(format!("{path} is {n}, above {m}"));
            }
            if let Some(m) = bound("exclusiveMinimum").filter(|m| x <= *m) {
                return Err(format!("{path} is {n}, not above {m}"));
            }
            if let Some(m) = bound("exclusiveMaximum").filter(|m| x >= *m) {
                return Err(format!("{path} is {n}, not below {m}"));
            }
        }
        _ => {}
    }
    Ok(())
}

/// Whether `v` is of JSON Schema type `t`: an integer is a number with nothing after the point (2.0 is one).
fn is(t: &str, v: &Value) -> bool {
    match t {
        "object" => v.is_object(),
        "array" => v.is_array(),
        "string" => v.is_string(),
        "boolean" => v.is_boolean(),
        "null" => v.is_null(),
        "number" => v.is_number(),
        "integer" => v.as_i64().is_some() || v.as_u64().is_some() || v.as_f64().is_some_and(|f| f.fract() == 0.0),
        _ => true,
    }
}

fn kind(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(n) if n.is_f64() && n.as_f64().is_some_and(|f| f.fract() != 0.0) => "a number",
        Value::Number(_) => "an integer",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

/// JSON equality, with 1 and 1.0 the same number, as JSON Schema has it.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// review.comment's params, as docs/dev/review.md's manifest has them
    fn comment() -> Value {
        json!({"type": "object", "required": ["review", "rev", "path", "side", "line", "body"],
               "additionalProperties": false,
               "properties": {"review": {"type": "string", "minLength": 1}, "rev": {"type": "integer", "minimum": 0},
                              "path": {"type": "string"}, "side": {"type": "string", "enum": ["old", "new"]},
                              "line": {"type": "integer", "minimum": 1}, "end": {"type": "integer", "minimum": 1},
                              "body": {"type": "string", "minLength": 1, "maxLength": 4000},
                              "key": {"type": "string", "pattern": "^k_[a-z0-9_]+$"},
                              "tags": {"type": "array", "items": {"type": "string"}, "maxItems": 2}}})
    }

    fn ok() -> Value {
        json!({"review": "rv_7", "rev": 9, "path": "node/src/gc.rs", "side": "new", "line": 503, "end": 503, "body": "x"})
    }

    fn with(k: &str, v: Value) -> Value {
        let mut p = ok();
        p[k] = v;
        p
    }

    #[test]
    fn params_that_check() {
        assert_eq!(check(&comment(), &ok()), Ok(()));
        assert_eq!(check(&comment(), &with("rev", json!(9.0))), Ok(()), "9.0 is an integer");
        assert_eq!(check(&comment(), &with("key", json!("k_81f2"))), Ok(()));
        assert_eq!(check(&json!({"type": "object"}), &json!({"anything": [1, 2]})), Ok(()));
        assert_eq!(check(&json!(true), &json!(5)), Ok(()));
    }

    #[test]
    fn the_first_problem_says_where() {
        let mut p = ok();
        p.as_object_mut().unwrap().remove("rev");
        assert_eq!(check(&comment(), &p), Err("params.rev is missing".into()));
        assert_eq!(check(&comment(), &with("rev", json!("9"))), Err("params.rev is a string, not integer".into()));
        assert_eq!(check(&comment(), &with("rev", json!(9.5))), Err("params.rev is a number, not integer".into()));
        assert_eq!(check(&comment(), &with("line", json!(0))), Err("params.line is 0, below 1".into()));
        assert_eq!(
            check(&comment(), &with("side", json!("left"))),
            Err(r#"params.side is "left", not one of "old", "new""#.into())
        );
        assert_eq!(
            check(&comment(), &with("body", json!(""))),
            Err("params.body is 0 characters, fewer than 1".into())
        );
        assert_eq!(check(&comment(), &with("key", json!("K!"))), Err("params.key doesn't match ^k_[a-z0-9_]+$".into()));
        assert_eq!(check(&comment(), &with("colour", json!(1))), Err("params.colour isn't one of its params".into()));
        assert_eq!(
            check(&comment(), &with("tags", json!(["a", 2]))),
            Err("params.tags[1] is an integer, not string".into())
        );
        assert_eq!(
            check(&comment(), &with("tags", json!(["a", "b", "c"]))),
            Err("params.tags has 3 items, more than 2".into())
        );
        assert_eq!(check(&comment(), &json!([])), Err("params is an array, not object".into()));
    }

    #[test]
    fn keywords_it_doesnt_know_are_the_extensions() {
        let s = json!({"type": "object", "properties": {"at": {"type": "string", "format": "date-time"},
                                                        "x": {"oneOf": [{"type": "string"}]}}});
        assert_eq!(check(&s, &json!({"at": "not a date", "x": 3})), Ok(()));
        // a pattern the regex crate can't compile (a look-ahead) isn't held against the caller
        assert_eq!(check(&json!({"type": "string", "pattern": "^(?=a)"}), &json!("b")), Ok(()));
    }

    #[test]
    fn exclusive_bounds_and_types_lists() {
        let s = json!({"type": ["integer", "null"], "exclusiveMinimum": 0, "exclusiveMaximum": 10});
        assert_eq!(check(&s, &json!(null)), Ok(()));
        assert_eq!(check(&s, &json!(5)), Ok(()));
        assert_eq!(check(&s, &json!(0)), Err("params is 0, not above 0".into()));
        assert_eq!(check(&s, &json!(10)), Err("params is 10, not below 10".into()));
        assert_eq!(check(&s, &json!("5")), Err("params is a string, not integer or null".into()));
    }
}
