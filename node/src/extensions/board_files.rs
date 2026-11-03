//! A job's board files (MB-817): every board link (`pointman://asset/<id>`, `?v=` a version) in the params of an
//! extension's command that its manifest marks as a file. A mark is `format = "pointman-file"` on a string in the
//! command's `params` schema, written from the proto's `(pointman.v1.board_file)` by the SDK's `manifest write`; a
//! marked string may be a param, a list's items or a field of a nested object. A top-level `file` counts as marked,
//! as it did before marks. Each one is fetched with the access of the member who asked for the job (core's
//! `GET /v1/node/requests/{job}/assets/{id}`) and replaced by its path in the extension's folder (splits.rs).

use serde_json::Value;

use super::splits;

/// The schema's mark on a string that's a board file.
pub const FORMAT: &str = "pointman-file";

/// One board link in a job's params: where it is (a JSON pointer, `/attachments/0`) and what it says.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub pointer: String,
    pub link: String,
}

/// The board links in `params` that `schema` (the command's, when it has one) marks, and a top-level `file`, in the
/// order they're found, each place once.
pub fn links(schema: Option<&Value>, params: &Value) -> Vec<Link> {
    let mut out = Vec::new();
    if let Some(s) = schema {
        walk(s, params, "", &mut out);
    }
    if let Some(f) = params.get("file").and_then(Value::as_str).filter(|f| splits::asset_link(f).is_some()) {
        out.push(Link { pointer: "/file".into(), link: f.into() });
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|l| seen.insert(l.pointer.clone()));
    out
}

fn walk(schema: &Value, v: &Value, at: &str, out: &mut Vec<Link>) {
    let Some(s) = schema.as_object() else { return };
    match v {
        Value::String(text) => {
            if s.get("format").and_then(Value::as_str) == Some(FORMAT) && splits::asset_link(text).is_some() {
                out.push(Link { pointer: at.to_string(), link: text.clone() });
            }
        }
        Value::Array(items) => {
            if let Some(each) = s.get("items") {
                for (i, item) in items.iter().enumerate() {
                    walk(each, item, &format!("{at}/{i}"), out);
                }
            }
        }
        Value::Object(fields) => {
            let props = s.get("properties").and_then(Value::as_object);
            // a map's values (a proto map is additionalProperties' schema)
            let rest = s.get("additionalProperties").filter(|a| a.is_object());
            for (name, field) in fields {
                if let Some(fs) = props.and_then(|p| p.get(name)).or(rest) {
                    walk(fs, field, &format!("{at}/{}", name.replace('~', "~0").replace('/', "~1")), out);
                }
            }
        }
        _ => {}
    }
    // a oneof's branches may say more of the same value
    for k in ["oneOf", "anyOf", "allOf"] {
        for branch in s.get(k).and_then(Value::as_array).into_iter().flatten() {
            walk(branch, v, at, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn file() -> Value {
        json!({"type": "string", "format": FORMAT})
    }

    fn at(links: &[Link]) -> Vec<(&str, &str)> {
        links.iter().map(|l| (l.pointer.as_str(), l.link.as_str())).collect()
    }

    #[test]
    fn a_list_of_board_files_and_a_nested_one() {
        let schema = json!({"type": "object", "properties": {
            "attachments": {"type": "array", "items": file()},
            "cover": {"type": "object", "properties": {"image": file(), "alt": {"type": "string"}}},
            "notes": {"type": "array", "items": {"type": "string"}},
            "by_name": {"type": "object", "additionalProperties": file()},
        }});
        let params = json!({
            "attachments": ["pointman://asset/12?v=3", "pointman://asset/13"],
            "cover": {"image": "pointman://asset/14", "alt": "pointman://asset/99"},
            "notes": ["pointman://asset/98"],
            "by_name": {"a/b": "pointman://asset/15"},
        });
        assert_eq!(
            at(&links(Some(&schema), &params)),
            [
                ("/attachments/0", "pointman://asset/12?v=3"),
                ("/attachments/1", "pointman://asset/13"),
                ("/cover/image", "pointman://asset/14"),
                ("/by_name/a~1b", "pointman://asset/15"),
            ],
            "only the marked strings: alt and notes aren't files"
        );
    }

    #[test]
    fn file_counts_as_marked_and_a_path_is_left_alone() {
        let params = json!({"file": "pointman://asset/7", "other": "pointman://asset/8"});
        assert_eq!(at(&links(None, &params)), [("/file", "pointman://asset/7")]);
        let schema = json!({"type": "object", "properties": {"file": file()}});
        assert_eq!(at(&links(Some(&schema), &params)), [("/file", "pointman://asset/7")], "once");
        let paths = json!({"file": "/Users/me/scene.blend", "attachments": ["/tmp/a.pdf"]});
        let schema = json!({"type": "object", "properties": {"attachments": {"type": "array", "items": file()}}});
        assert!(links(Some(&schema), &paths).is_empty());
    }

    #[test]
    fn a_oneofs_branch_marks_too() {
        let schema = json!({"type": "object", "properties": {"draft": {"type": "string"}},
                            "oneOf": [{"properties": {"draft": file()}}, {"required": ["to"]}]});
        let params = json!({"draft": "pointman://asset/5"});
        assert_eq!(at(&links(Some(&schema), &params)), [("/draft", "pointman://asset/5")]);
    }
}
