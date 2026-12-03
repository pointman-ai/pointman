//! ConfigService (config_service.proto) as Python's core answers it: typed/config.py over server/person_config.py.
//! A person's settings are layers of dotted keys (app.toml, a kind's group, their own groups, one device); a device
//! reads them in that order, a later layer winning key by key.

use deadpool_postgres::GenericClient;
use pointman_types::pb;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::sync::LazyLock;

use crate::error::ApiError;
use crate::refs::{devices_of, Device};
use crate::{audit, ints, members, now, py, stamp, Call};

const BUILT_IN: [&str; 2] = ["mobile", "desktop"];
// what core keeps (person_config.py): a key's characters, a string's, a list's items and each item's characters, a
// table's keys, a person's settings and all of them as JSON, and their groups
const MOST_KEY: usize = 128;
const MOST_STRING: usize = 2000;
const MOST_LIST: usize = 64;
const MOST_ITEM: usize = 200;
const MOST_FIELDS: usize = 16;
const MOST_KEYS: usize = 1000;
const MOST_BYTES: usize = 64 << 10;
const MOST_GROUPS: usize = 32;

/// A person's kept layers, app.toml's (None) first: {on: {key: value}}.
type Layers = Vec<(Option<String>, Map<String, Value>)>;

/// A device's short name in addresses (pane_agents.slug): its name's words, less an owner's ("James's") and the
/// apps' own ("Pointman on this"): "James's iPhone" is `iphone`.
pub fn slug(name: &str) -> String {
    static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[a-z0-9]+(?:['’][a-z]+)?").unwrap());
    static PLACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[wtp]\d{1,3}$").unwrap());
    let lower = name.to_lowercase();
    let words: Vec<String> = WORD
        .find_iter(&lower)
        .map(|m| m.as_str())
        .filter(|w| !["pointman", "on", "this", "the", "my"].contains(w) && !w.ends_with("'s") && !w.ends_with("’s"))
        .map(|w| w.replace(['\'', '’'], ""))
        .collect();
    let joined: String = words.join("-").chars().take(24).collect();
    let s = joined.trim_matches('-');
    let s = if s.is_empty() { "device" } else { s };
    if PLACE.is_match(s) {
        format!("d-{s}")
    } else {
        s.to_string()
    }
}

/// The layers a device or group reads, first to last (person_config.chain); None is app.toml.
fn chain(on: Option<&str>, groups: &[Value], known: &[Device]) -> Vec<Option<String>> {
    let Some(on) = on else { return vec![None] };
    let Some(device) = known.iter().find(|d| d.name == on) else {
        return vec![None, Some(on.into())];
    };
    let holding = groups.iter().filter(|g| g["devices"].as_array().is_some_and(|d| d.iter().any(|x| x == on)));
    [None, device.kind.clone()]
        .into_iter()
        .chain(holding.map(|g| g["name"].as_str().map(String::from)))
        .chain([Some(on.to_string())])
        .collect()
}

fn file_of(on: &Option<String>) -> String {
    on.as_ref().map_or("app.toml".into(), |on| format!("app.{on}.toml"))
}

/// A person's settings row (person_config._row, _layers): its layers, app.toml's first; groups; and when, and by whom
/// (a handle), they last changed. `lock`: FOR UPDATE, for a write.
struct Kept {
    found: bool,
    version: i64,
    layers: Layers,
    groups: Vec<Value>,
    updated_at: Option<f64>,
    by: Option<String>,
}

async fn kept(db: &crate::Timed<impl GenericClient>, me: i64, lock: bool) -> Result<Kept, ApiError> {
    let sql = "SELECT version, config, layers, groups, updated_at, \
               (SELECT handle FROM members WHERE id = updated_by) FROM person_config WHERE member_id = $1";
    let row = db.query_opt(&format!("{sql}{}", if lock { " FOR UPDATE" } else { "" }), &[&me]).await?;
    let loads = |text: Option<String>| text.and_then(|t| serde_json::from_str::<Value>(&t).ok());
    let Some(r) = row else {
        return Ok(Kept {
            found: false,
            version: 0,
            layers: vec![(None, Map::new())],
            groups: vec![],
            updated_at: None,
            by: None,
        });
    };
    let app = loads(r.get(1)).and_then(|v| v.as_object().cloned()).unwrap_or_default();
    let mut layers = vec![(None, app)];
    if let Some(Value::Object(more)) = loads(r.get(2)) {
        layers.extend(more.into_iter().map(|(k, v)| (Some(k), v.as_object().cloned().unwrap_or_default())));
    }
    let groups = loads(r.get(3)).and_then(|v| v.as_array().cloned()).unwrap_or_default();
    Ok(Kept { found: true, version: r.get(0), layers, groups, updated_at: Some(r.get(4)), by: r.get(5) })
}

/// The device a token is (an app's), or None (the CLI's, a node's): person_config.device_of.
fn device_of(known: &[Device], token_id: i64) -> Option<String> {
    known.iter().rev().find(|d| d.token_id == Some(token_id)).map(|d| d.name.clone())
}

/// `on`'s protovalidate rule: 1 to 64 characters.
fn on_rule(on: Option<&str>) -> Option<(&'static str, String)> {
    let n = on?.chars().count();
    let word = if n < 1 { "at least 1" } else { "at most 64" };
    (!(1..=64).contains(&n)).then(|| ("on", format!("must be {word} characters")))
}

/// The settings as `device` (or the group or device `on`) ends up with them (person_config.get): Config's JSON, and
/// the summary of who changed them last.
async fn read(
    call: &Call,
    known: &[Device],
    device: Option<String>,
    on: Option<&str>,
    layers: bool,
) -> Result<(Value, Vec<Value>), ApiError> {
    let Kept { version, layers: mut stored, groups, updated_at, by, .. } =
        kept(&call.db, call.p.member_id, false).await?;
    let view = match on {
        Some(on) => Some(check_on(on, &groups, known)?),
        None => device.clone(),
    };
    let (mut values, mut sources) = (Map::new(), Map::new());
    for layer in chain(view.as_deref(), &groups, known) {
        if let Some((_, kept)) = stored.iter().find(|(on, _)| *on == layer) {
            for (k, v) in kept {
                values.insert(k.clone(), v.clone());
                sources.insert(k.clone(), file_of(&layer).into());
            }
        }
    }
    let (ids, summaries) = members(call, by.iter().map(String::as_str)).await?;
    let mut config = json!({
        "version": version,
        "values": values,
        "sources": sources,
        "groups": groups.iter().map(|g| json!({
            "name": g["name"],
            "devices": g["devices"].as_array().into_iter().flatten().map(|d| json!({"name": d})).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    });
    if layers {
        stored.retain(|(on, v)| on.is_none() || !v.is_empty());
        config["layers"] =
            stored.into_iter().map(|(on, values)| json!({"on": on, "values": values})).collect::<Vec<_>>().into();
        config["devices"] = known
            .iter()
            .map(|d| {
                let kind =
                    d.kind.as_deref().filter(|k| BUILT_IN.contains(k)).map(|k| format!("KIND_{}", k.to_uppercase()));
                json!({"name": d.name, "kind": kind})
            })
            .collect::<Vec<_>>()
            .into();
    }
    if let Some(device) = device {
        config["device"] = json!({"name": device});
    }
    if let Some(at) = updated_at {
        config["updatedAt"] = stamp(at).into();
    }
    if let Some(id) = by.and_then(|h| ids.get(&h).cloned()) {
        config["updatedBy"] = json!({"id": id});
    }
    Ok((config, summaries))
}

/// GetConfig: the caller's settings as their device (or the group or device `on`) ends up with them.
pub async fn get_config(call: Call, req: Value) -> Result<Value, ApiError> {
    let req: pb::GetConfigRequest = call.parse(req)?;
    if let Some(broken) = on_rule(req.on.as_deref()) {
        return Err(call.violations(&[broken]));
    }
    let known = devices_of(&call.db, call.p.member_id).await?;
    let device = device_of(&known, call.p.token_id);
    let (config, members) = read(&call, &known, device, req.on.as_deref(), req.layers).await?;
    call.answer::<pb::GetConfigResponse>(json!({"config": config, "linked": {"members": members}}))
}

/// UpdateConfig: some of the caller's settings changed on one layer, if `version` is the one they read; a conflict
/// carries what's there now (`current`), as their device ends up with it.
pub async fn update_config(mut call: Call, given: Value) -> Result<Value, ApiError> {
    // in the order sent: the first key refused is the one named
    let values: Vec<(String, Value)> =
        given["values"].as_object().into_iter().flatten().map(|(k, v)| (k.clone(), plain(v))).collect();
    let req: pb::UpdateConfigRequest = call.parse(given)?;
    let mut broken = vec![];
    if req.version < 0 {
        broken.push(("version", "must be greater than or equal to 0".to_string()));
    }
    match values.len() {
        0 => broken.push(("values", "map must be at least 1 entries".into())),
        n if n > MOST_KEYS => broken.push(("values", format!("map must be at most {MOST_KEYS} entries"))),
        _ => {}
    }
    broken.extend(on_rule(req.on.as_deref()));
    if !broken.is_empty() {
        return Err(call.violations(&broken));
    }
    let known = devices_of(&call.db, call.p.member_id).await?;
    let device = device_of(&known, call.p.token_id);
    if let Err(mut e) = save(&mut call, &known, req.version.into(), values, req.on).await {
        if e.status == 409 {
            let (current, _) = read(&call, &known, device, None, false).await?;
            e.more.insert("current".into(), call.typed::<pb::Config>(current)?);
        }
        return Err(e);
    }
    let (config, members) = read(&call, &known, device, None, false).await?;
    call.answer::<pb::UpdateConfigResponse>(json!({"config": config, "linked": {"members": members}}))
}

/// person_config.save: `changes` set on the layer `on` (a null takes a key off it; `groups` is app.toml's [groups])
/// in one transaction, its version moved on and an audit row saying what changed.
async fn save(
    call: &mut Call,
    known: &[Device],
    version: i64,
    changes: Vec<(String, Value)>,
    on: Option<String>,
) -> Result<(), ApiError> {
    let me = call.p.member_id;
    let tx = call.write().await?;
    let Kept { found, version: now_at, layers: mut stored, mut groups, .. } = kept(&tx, me, true).await?;
    if now_at != version {
        let said = format!("your settings are at version {now_at} now: read them again");
        return Err(ApiError::new(409, "conflict", said));
    }
    let grouped = changes.iter().find(|(k, _)| k == "groups").map(|(_, v)| v.clone());
    if let Some(given) = &grouped {
        if on.is_some() {
            return Err(ApiError::bad("groups are listed in app.toml only: leave out `on`"));
        }
        groups = check_groups(given, known)?;
    }
    let on = on.map(|on| check_on(&on, &groups, known)).transpose()?;
    let mut checked = Map::new();
    for (k, v) in changes.into_iter().filter(|(k, _)| k != "groups") {
        check(&k, &v)?;
        checked.insert(k, v);
    }
    let at = stored.iter().position(|(o, _)| *o == on).unwrap_or_else(|| {
        stored.push((on.clone(), Map::new()));
        stored.len() - 1
    });
    for (k, v) in &checked {
        match v {
            Value::Null => _ = stored[at].1.shift_remove(k),
            v => _ = stored[at].1.insert(k.clone(), v.clone()),
        }
    }
    // Python's dict of layers, app.toml's as str(None)
    let named = stored.iter().map(|(o, v)| (o.clone().unwrap_or("None".into()), Value::Object(v.clone())));
    let everything = json!({"layers": named.collect::<Map<_, _>>(), "groups": groups});
    if stored.iter().map(|(_, v)| v.len()).sum::<usize>() > MOST_KEYS
        || py::dumps(&everything, false).len() > MOST_BYTES
    {
        return Err(ApiError::bad(format!(
            "your settings would be more than core keeps ({MOST_KEYS} settings, {} KiB): unset some first",
            MOST_BYTES >> 10
        )));
    }
    // a layer no device reads any more (its group out of [groups], its device removed) goes with it
    let base = Value::Object(stored.remove(0).1);
    let alive: Vec<&str> = BUILT_IN
        .into_iter()
        .chain(groups.iter().filter_map(|g| g["name"].as_str()))
        .chain(known.iter().map(|d| d.name.as_str()))
        .collect();
    let others: Map<String, Value> = stored
        .into_iter()
        .filter_map(|(o, v)| o.filter(|o| !v.is_empty() && alive.contains(&o.as_str())).map(|o| (o, Value::Object(v))))
        .collect();
    let groups = Value::Array(groups);
    let (config, layers, kept_groups) =
        (py::dumps(&base, true), py::dumps(&Value::Object(others), true), py::dumps(&groups, true));
    let sql = if found {
        "UPDATE person_config SET version = version + 1, config = $2, layers = $3, groups = $4, updated_at = $5, \
         updated_by = $6 WHERE member_id = $1"
    } else {
        "INSERT INTO person_config (member_id, version, config, layers, groups, updated_at, updated_by) \
         VALUES ($1, 1, $2, $3, $4, $5, $6)"
    };
    tx.execute(sql, &[&me, &config, &layers, &kept_groups, &now(), &me]).await?;
    let mut detail = json!({"changed": checked});
    if let Some(on) = on.filter(|o| !o.is_empty()) {
        detail["on"] = on.into();
    }
    if grouped.is_some() {
        detail["groups"] = groups;
    }
    audit(&tx, me, "config.set", &format!("member:{me}"), detail).await?;
    tx.commit().await?;
    Ok(())
}

/// A request's JSON value as Python reads it from a google.protobuf.Value (v1bits.plain): every number a double, a
/// whole one an int.
fn plain(v: &Value) -> Value {
    match v {
        Value::Number(n) => ints(json!(n.as_f64().unwrap_or(0.0))),
        Value::Array(a) => a.iter().map(plain).collect(),
        Value::Object(o) => Value::Object(o.iter().map(|(k, v)| (k.clone(), plain(v))).collect()),
        v => v.clone(),
    }
}

/// A key and value core keeps (person_config.check): an `app.*` name, and true or false, a number, a string, or a
/// list of strings or of tables, each within core's sizes. Core doesn't know the settings: the clients check values.
fn check(key: &str, v: &Value) -> Result<(), ApiError> {
    static KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^app(\.[a-z][a-z0-9_]{0,31}){1,6}$").unwrap());
    if key.chars().count() > MOST_KEY || !KEY.is_match(key) {
        let name = py::repr(key);
        return Err(ApiError::bad(format!(
            "{name} isn't an app setting's name: app. then lowercase parts, like app.panes.bar"
        )));
    }
    let list = |a: &Vec<Value>| a.iter().all(|x| short(x).is_some()) || a.iter().all(table);
    let said = match v {
        Value::String(s) if s.chars().count() > MOST_STRING => {
            format!("{key}: a string of at most {MOST_STRING} characters")
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => return Ok(()),
        Value::Array(a) if a.len() <= MOST_LIST && list(a) => return Ok(()),
        Value::Array(_) => format!(
            "{key}: a list of at most {MOST_LIST} strings, each at most {MOST_ITEM} characters, or of at most \
             {MOST_LIST} tables (at most {MOST_FIELDS} keys, each shaped like a part of a setting's name, and each \
             true or false, a number, a string of at most {MOST_ITEM} characters or a list of at most {MOST_LIST} of \
             those)"
        ),
        Value::Object(_) => {
            format!("{key}: a setting is true or false, a number, a string, a list of strings or a list of tables")
        }
    };
    Err(ApiError::bad(said))
}

/// A string of at most MOST_ITEM characters.
fn short(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| s.chars().count() <= MOST_ITEM)
}

/// One table of a list of them, like a sidebar group (person_config._table): at most MOST_FIELDS keys shaped like a
/// part of a setting's name, each true or false, a number, a short string, or a list of at most MOST_LIST of those.
fn table(v: &Value) -> bool {
    static FIELD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z][a-z0-9_]{0,31}$").unwrap());
    let scalar = |x: &Value| x.is_boolean() || x.is_number() || short(x).is_some();
    v.as_object().is_some_and(|o| {
        o.len() <= MOST_FIELDS
            && o.keys().all(|k| FIELD.is_match(k))
            && o.values()
                .all(|x| scalar(x) || x.as_array().is_some_and(|l| l.len() <= MOST_LIST && l.iter().all(scalar)))
    })
}

/// [groups] as app.toml lists them (person_config.check_groups): [{name, devices}], in order, each a new name.
fn check_groups(value: &Value, known: &[Device]) -> Result<Vec<Value>, ApiError> {
    static GROUP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z0-9-]{1,32}$").unwrap());
    let list = match value {
        Value::Null => &vec![],
        Value::Array(a) if a.len() <= MOST_GROUPS => a,
        _ => {
            let like = r#"[{"name": "work", "devices": ["ipad"]}]"#;
            return Err(ApiError::bad(format!("groups: a list of at most {MOST_GROUPS}, like {like}")));
        }
    };
    let mut taken: Vec<String> = known.iter().map(|d| d.name.clone()).collect();
    let mut out = vec![];
    for g in list {
        let Some(g) = g.as_object().filter(|g| g.len() == 2 && g.contains_key("name") && g.contains_key("devices"))
        else {
            return Err(ApiError::bad("groups: each one is {name, devices}"));
        };
        let Some(name) = g["name"].as_str().filter(|n| GROUP.is_match(n)) else {
            let said = py::repr_value(&g["name"]);
            return Err(ApiError::bad(format!(
                "groups: {said} isn't a group's name (1–32 lowercase letters, digits and -)"
            )));
        };
        if BUILT_IN.contains(&name) || taken.iter().any(|t| t == name) {
            let what = if BUILT_IN.contains(&name) { "a built-in group" } else { "a device or another group" };
            return Err(ApiError::bad(format!("groups: {name} is {what} already")));
        }
        let devices: Option<Vec<&str>> = g["devices"]
            .as_array()
            .filter(|d| d.len() <= MOST_LIST)
            .and_then(|d| d.iter().map(|d| d.as_str().filter(|d| GROUP.is_match(d))).collect());
        let Some(devices) = devices else {
            return Err(ApiError::bad(format!("groups: {name}'s devices are a list of device names, like [\"ipad\"]")));
        };
        let mut once: Vec<&str> = vec![];
        for d in devices {
            if !once.contains(&d) {
                once.push(d);
            }
        }
        taken.push(name.to_string());
        out.push(json!({"name": name, "devices": once}));
    }
    Ok(out)
}

/// `on` as a layer the person has: a built-in group, one of theirs, or a device of theirs (person_config.check_on).
fn check_on(on: &str, groups: &[Value], known: &[Device]) -> Result<String, ApiError> {
    let theirs: Vec<&str> = BUILT_IN
        .into_iter()
        .chain(groups.iter().filter_map(|g| g["name"].as_str()))
        .chain(known.iter().map(|d| d.name.as_str()))
        .collect();
    if theirs.contains(&on) {
        return Ok(on.to_string());
    }
    let (on, theirs) = (py::repr(on), theirs.join(", "));
    Err(ApiError::bad(format!("on: there's no group or device called {on} (yours: {theirs})")))
}

/// One setting as the caller's device ends up with it (person_config.get's `values` for person_config.device_of), or
/// None when no layer sets it.
pub async fn value_of(call: &Call, key: &str) -> Result<Option<Value>, ApiError> {
    let known = devices_of(&call.db, call.p.member_id).await?;
    let device = device_of(&known, call.p.token_id);
    let Kept { layers, groups, .. } = kept(&call.db, call.p.member_id, false).await?;
    Ok(chain(device.as_deref(), &groups, &known)
        .into_iter()
        .rev()
        .find_map(|layer| layers.iter().find(|(on, _)| *on == layer).and_then(|(_, kept)| kept.get(key)))
        .cloned())
}

#[cfg(test)]
mod tests {
    use super::slug;

    #[test]
    fn slugs_as_python_makes_them() {
        assert_eq!(slug("James's iPhone"), "iphone");
        assert_eq!(slug("Pointman on this iPad"), "ipad");
        assert_eq!(slug("The"), "device");
        assert_eq!(slug("w1"), "d-w1");
        assert_eq!(slug("James’s MacBook Air"), "macbook-air");
    }
}
