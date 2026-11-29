//! How a method's request becomes its route, and core's answer a message again: the .proto files' doors (doors.rs)
//! applied to one request in protobuf's standard JSON. The node's CLI (cli/typed.rs) and the Mac app's client share it.

use anyhow::{bail, Context, Result};
use buffa_descriptor::{DescriptorPool, DynamicMessage, FieldKind, MessageIndex, SingularKind};
use serde_json::{Map, Value};

use crate::doors::{kebab, Door, Field};

/// Where core serves the routes from the .proto files: at their own paths since the switch (TYPES-12), /next before.
pub const BASE: &str = "";

/// `?a=1&b=two%20words`: a query, each value percent-encoded (none when there are no pairs).
pub fn query(pairs: &[(&str, &str)]) -> String {
    let enc = |s: &str| -> String {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
                _ => format!("%{b:02X}"),
            })
            .collect()
    };
    if pairs.is_empty() {
        return String::new();
    }
    let joined: Vec<String> = pairs.iter().map(|(k, v)| format!("{k}={}", enc(v))).collect();
    format!("?{}", joined.join("&"))
}

/// A path's part (a handle, a session id), percent-encoded.
pub fn part(s: &str) -> String {
    query(&[("x", s)])[3..].to_string()
}

/// The field at `at` (its names from the request down): its JSON names on the way, and its kind.
pub fn leaf(pool: &DescriptorPool, input: &str, at: &[String]) -> Result<(Vec<String>, FieldKind)> {
    let mut msg = pool.message_by_name(input).with_context(|| format!("no {input} in the API's descriptors"))?;
    let mut names = vec![];
    for (i, n) in at.iter().enumerate() {
        let f = msg.field_by_name(n).with_context(|| format!("{} has no field {n}", msg.full_name()))?;
        names.push(f.json_name().to_string());
        if i + 1 == at.len() {
            return Ok((names, f.kind()));
        }
        let FieldKind::Singular(SingularKind::Message(idx)) = f.kind() else { bail!("{n} isn't a message") };
        msg = pool.message(idx);
    }
    bail!("no field to put it in")
}

/// The route's path under [`BASE`], each `{variable}` the request's value there (an id as its text), and the query
/// of what isn't in the path, when the request goes in the query (GET, DELETE): an id as its text, a reference by its
/// field's name (`task=MB-12`, `side_of=post_7`), the page's `after` and `limit` by their names. A named kind given by its
/// name alone, where the path wants its id, goes to the door's twin instead (`…/tasks:get?task=MB-12`; TYPES-20),
/// or, where it has none (`…/projects/{project.id}/file`), puts its name in the id's place.
pub fn route(d: &Door, req: &Value, args: &[(&Field, Vec<String>)]) -> Result<(String, String)> {
    let Some(pattern) = d.path.as_deref() else { bail!("{} has no route", d.method) };
    let pool = pointman_types::pool();
    let input = pool.message_by_name(&d.input).with_context(|| format!("no {}", d.input))?;
    let at = |var: &str| {
        let mut v = req;
        for n in var.split('.') {
            let json = input.field_by_name(n).map(|f| f.json_name().to_string()).unwrap_or_else(|| n.to_string());
            v = &v[json.as_str()];
        }
        plain(v)
    };
    // the reference the twin leaves out of the path (the last part's), when it has a name and no id
    let by_name = d.twin.as_deref().and_then(|_| {
        let last = pattern.rsplit('/').next().unwrap_or("");
        let var = last.strip_prefix('{')?.split_once(".id}")?.0;
        (at(&format!("{var}.id")).is_none()).then_some(var)
    });
    let mut path = String::from(BASE);
    for (i, part) in by_name.and(d.twin.as_deref()).unwrap_or(pattern).split('{').enumerate() {
        let Some((var, rest)) = part.split_once('}').filter(|_| i > 0) else {
            path.push_str(part);
            continue;
        };
        // (a named kind given by its name where the path has no twin: the name in its place, which core reads as one)
        let named = || var.strip_suffix(".id").and_then(|f| at(&format!("{f}.name")));
        let text = at(var).or_else(named).with_context(|| format!("{}: no {var} for its route", d.cli))?;
        path.push_str(&self::part(&text));
        path.push_str(rest);
    }
    let mut pairs: Vec<(String, String)> = vec![];
    if let (Some(var), "query") = (by_name, d.place.as_str()) {
        let name = at(&format!("{var}.name")).with_context(|| format!("{}: no {var} for its route", d.cli))?;
        pairs.push((var.to_string(), name));
    }
    if d.place == "query" {
        for (f, given) in args.iter().filter(|(f, g)| d.rest.contains(&f.name) && !g.is_empty()) {
            let (names, _) = leaf(pool, &d.input, &f.at)?;
            let mut v = req;
            for n in &names {
                v = &v[n.as_str()];
            }
            let values = match v {
                Value::Array(items) => items.iter().map(|v| plain(v).or_else(|| day(v))).collect::<Option<Vec<_>>>(),
                v => plain(v).or_else(|| day(v)).map(|t| vec![t]),
            };
            let values = values.with_context(|| format!("--{}: {given:?} doesn't go in a query", kebab(&f.name)))?;
            // a reference by its field's name, either half: core reads which by its shape (`task=MB-12`, `task=task_412`)
            let key = if f.half.is_some() { f.at[..f.at.len() - 1].join(".") } else { f.name.clone() };
            pairs.extend(values.into_iter().map(|t| (key.clone(), t)));
        }
    }
    let pairs: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    Ok((path, query(&pairs)))
}

/// A value as one word: text, a number, true or false.
pub fn plain(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// A google.type.Date as a query has it (`2026-11-17`): the request holds it as its JSON object (`{year, month, day}`),
/// and core reads a day in a query as its ISO text.
pub fn day(v: &Value) -> Option<String> {
    let o = v.as_object()?;
    if o.is_empty() || o.keys().any(|k| !matches!(k.as_str(), "year" | "month" | "day")) {
        return None;
    }
    let n = |k: &str| o.get(k).map_or(Some(0), Value::as_u64);
    Some(format!("{:04}-{:02}-{:02}", n("year")?, n("month")?, n("day")?))
}

/// Core's answer read as the method's response (fields and enum values a later core added skipped), in standard JSON.
pub fn answer(d: &Door, out: &Value) -> Result<Value> {
    let pool = pointman_types::pool();
    let idx = pool.message_index(&d.output).with_context(|| format!("no {} in the API's descriptors", d.output))?;
    let mut out = if out.is_null() { Value::Object(Map::new()) } else { out.clone() };
    drop_unknown_enums(pool, idx, &mut out);
    let msg = DynamicMessage::from_json_ignoring_unknown(pool.clone(), idx, &out.to_string())
        .with_context(|| format!("core's answer isn't a {}", d.output))?;
    Ok(serde_json::from_str(&msg.to_json()?)?)
}

/// A later core's enum values this build doesn't know, dropped as its unknown fields are (protobuf's JSON rule when
/// unknown fields are ignored): a field naming none of its enum's values, and such items of a list or a map
/// (TYPES-22: 0.2.0's CLI couldn't read ListJobs once core's members could be KIND_ROBOT).
pub fn drop_unknown_enums(pool: &DescriptorPool, idx: MessageIndex, v: &mut Value) {
    let Value::Object(map) = v else { return };
    let md = pool.message(idx);
    if md.full_name().starts_with("google.protobuf.") {
        return; // Struct, Value, Any and the rest: their JSON isn't fields
    }
    map.retain(|key, val| {
        let Some(fd) = md.field_by_name(key) else { return true };
        match fd.kind() {
            FieldKind::Singular(k) => known(pool, k, val),
            FieldKind::List(k) => {
                if let Value::Array(items) = val {
                    items.retain_mut(|i| known(pool, k, i));
                }
                true
            }
            FieldKind::Map { value: k, .. } => {
                if let Value::Object(m) = val {
                    m.retain(|_, i| known(pool, k, i));
                }
                true
            }
        }
    });
}

/// Whether `v` stays: false for an enum's name this build hasn't got; a message is cleaned of its own on the way.
pub fn known(pool: &DescriptorPool, k: SingularKind, v: &mut Value) -> bool {
    match k {
        SingularKind::Enum(e) => !matches!(v, Value::String(s) if pool.enumeration(e).value_by_name(s).is_none()),
        SingularKind::Message(m) => {
            drop_unknown_enums(pool, m, v);
            true
        }
        SingularKind::Scalar(_) => true,
    }
}

/// Whether the method acts in a workspace (its request has one: the caller's), or outside one (`me`'s own).
pub fn in_workspace(d: &Door) -> Result<bool> {
    let msg = pointman_types::pool()
        .message_by_name(&d.input)
        .with_context(|| format!("no {} in the API's descriptors", d.input))?;
    Ok(msg.field_by_name("workspace").is_some())
}

/// The door's fields that `req` has, as [`route`] reads them (a page's, its query).
pub fn given<'a>(d: &'a Door, req: &Value) -> Vec<(&'a Field, Vec<String>)> {
    let pool = pointman_types::pool();
    d.fields
        .iter()
        .map(|f| {
            let has = leaf(pool, &d.input, &f.at).is_ok_and(|(names, _)| {
                let mut v = req;
                names.iter().all(|n| {
                    v = &v[n.as_str()];
                    !v.is_null()
                })
            });
            (f, if has { vec![String::new()] } else { vec![] })
        })
        .collect()
}
