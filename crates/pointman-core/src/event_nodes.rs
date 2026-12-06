//! A node.updated's payload in ListEvents (typed/events.py `node_updated`): each node as v1/people.py `nodes_out` has
//! it in the workspace's list, made a Node as typed/nodes.py `node_pb` makes one, with its machine's node.toml as last
//! reported (node_settings.kept). A node no longer in the list is gone: its event has no `now`.
//!
//! Which nodes are on the stream is in Python's memory: Rust reads `node_streams` (node_streams.py), each row trusted
//! while its node's heartbeat is fresh, as extensions.rs and today.rs do, or its hello is (a node that has just joined
//! has sent no heartbeat yet). A stream node's version is its hello's, else its heartbeat's, and its last_seen_at the
//! newer of its heartbeat and its hello: Python's moves with every frame, which isn't kept anywhere.

use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;

use pointman_types::pb;
use regex::Regex;
use serde_json::{json, Map, Value};

use crate::error::ApiError;
use crate::extensions::{truthy, version_key};
use crate::linked::enum_word;
use crate::workspace::Workspace;
use crate::{now, stamp, Call};

const ONLINE_SECONDS: f64 = 90.0; // v1/people.py: a node heard from this recently is online
const USAGE_SEEN: f64 = 300.0; // v1/people.py: a session's usage shows while its node reported it this recently
const FRESH: f64 = 120.0; // a node_streams row counts while its node's heartbeat is this fresh (extensions.rs)
const CREDENTIAL_KEYS: [(&str, usize); 6] =
    [("id", 64), ("title", 120), ("help", 500), ("item", 128), ("value", 300), ("placeholder", 120)];
const FIELD_KEYS: [(&str, usize); 4] = [("name", 64), ("title", 120), ("value", 300), ("placeholder", 120)];

static MACHINE_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_-]{1,32}$").unwrap());
static KEY_LABEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9-]{0,31}$").unwrap());
static LABEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_.-]+$").unwrap());

fn odd(what: &str) -> ApiError {
    ApiError::to_python(&format!("a node's {what} that Rust doesn't read as Python does"))
}

/// Python's `str(x)[:n]`, for text.
fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// A value Python's pydantic takes as `str | None`: text or nothing, else it's Python's to answer.
fn text_or_none<'a>(v: &'a Value, what: &str) -> Result<Option<&'a str>, ApiError> {
    match v {
        Value::Null => Ok(None),
        Value::String(s) => Ok(Some(s)),
        _ => Err(odd(what)),
    }
}

/// `float | None`.
fn float_or_none(v: &Value, what: &str) -> Result<Option<f64>, ApiError> {
    match v {
        Value::Null => Ok(None),
        Value::Number(n) => n.as_f64().map(Some).ok_or_else(|| odd(what)),
        _ => Err(odd(what)),
    }
}

/// `int | None` that fits an int32.
fn int_or_none(v: &Value, what: &str) -> Result<Option<i64>, ApiError> {
    match v {
        Value::Null => Ok(None),
        Value::Number(n) => n.as_i64().filter(|i| i32::try_from(*i).is_ok()).map(Some).ok_or_else(|| odd(what)),
        _ => Err(odd(what)),
    }
}

/// people.py `_fields`: a form's fields, every key there.
fn fields(raw: &Value) -> Vec<Value> {
    let mut out = vec![];
    for f in raw.as_array().into_iter().flatten().take(12) {
        if !f["name"].as_str().is_some_and(|n| !n.is_empty()) {
            continue;
        }
        let mut field = Map::new();
        for (k, n) in FIELD_KEYS {
            field.insert(k.into(), f[k].as_str().map_or(String::new(), |s| cut(s, n)).into());
        }
        field.insert("plain".into(), (f["plain"] == true).into());
        field.insert("optional".into(), (f["optional"] == true).into());
        out.push(Value::Object(field));
    }
    out
}

/// people.py `_credentials`: an extension's forms as its node reported them, only those keys, sizes capped.
fn credentials(raw: &Value) -> Vec<Value> {
    let mut out = vec![];
    for c in raw.as_array().into_iter().flatten().take(10) {
        if !c["id"].is_string() {
            continue;
        }
        let mut form = Map::new();
        for (k, n) in CREDENTIAL_KEYS {
            if let Some(s) = c[k].as_str() {
                form.insert(k.into(), cut(s, n).into());
            }
        }
        for k in ["needed", "have"] {
            // Python's isinstance(x, int) takes a bool as 0 or 1
            let n = match &c[k] {
                Value::Bool(b) => i64::from(*b),
                Value::Number(n) => n.as_i64().filter(|n| (0..=1000).contains(n)).unwrap_or(0),
                _ => 0,
            };
            form.insert(k.into(), n.into());
        }
        form.insert("sign_in".into(), (c["sign_in"] == true).into());
        form.insert("open".into(), (c["open"] == true).into());
        let fs = fields(&c["fields"]);
        if !fs.is_empty() {
            form.insert("fields".into(), fs.into());
        }
        out.push(Value::Object(form));
    }
    out
}

/// A harness's forms from its extension.toml as manifest.py's Credential dumps them (model_dump: every field, its
/// defaults filled in).
fn manifest_credentials(text: &str) -> Option<(bool, Vec<Value>)> {
    let t: toml::Table = text.parse().ok()?;
    let e = t.get("extension")?.as_table()?;
    for k in ["id", "name", "version"] {
        e.get(k)?.as_str()?;
    }
    let mut out = vec![];
    for c in t.get("credentials").and_then(|c| c.as_array()).into_iter().flatten() {
        let c = serde_json::to_value(c).ok()?;
        let word = |k: &str, d: &str| c.get(k).and_then(Value::as_str).unwrap_or(d).to_string();
        let flag = |k: &str| c.get(k).and_then(Value::as_bool).unwrap_or(false);
        let fs: Vec<Value> = c["fields"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|f| {
                let word = |k: &str, d: &str| f.get(k).and_then(Value::as_str).unwrap_or(d).to_string();
                json!({"name": word("name", ""), "title": word("title", ""), "value": word("value", ".+"),
                       "placeholder": word("placeholder", ""), "plain": f["plain"] == true,
                       "optional": f["optional"] == true})
            })
            .collect();
        out.push(json!({"id": word("id", ""), "title": word("title", ""), "help": word("help", ""),
                        "item": word("item", ""), "value": word("value", ".+"),
                        "placeholder": word("placeholder", ""), "needed": c["needed"].as_i64().unwrap_or(1),
                        "sign_in": flag("sign_in"), "shared_client": c.get("shared_client").cloned(),
                        "fields": fs, "open": flag("open")}));
    }
    Some((t.contains_key("harness"), out))
}

/// manifest.py Credential.matches: whether a vault item's name is one of a form's.
fn matches(item: &str, name: &str) -> bool {
    match item.strip_suffix("{label}") {
        None => {
            name == item
                || name.strip_prefix(item).and_then(|r| r.strip_prefix('.')).is_some_and(|r| KEY_LABEL.is_match(r))
        }
        Some(prefix) => name.strip_prefix(prefix).is_some_and(|r| LABEL.is_match(r)),
    }
}

/// The workspace's harnesses with forms (extension_releases.py `catalogue`, newest first by version then by when it
/// came, its order kept), each with its forms.
async fn harnesses(call: &Call, ws: i64) -> Result<Vec<(String, Vec<Value>)>, ApiError> {
    let rows = call
        .db
        .query(
            "SELECT ext, version, created_at, manifest FROM extension_releases r WHERE workspace_id = $1 \
             AND NOT EXISTS (SELECT 1 FROM extension_holds h WHERE h.workspace_id = r.workspace_id \
                             AND h.ext = r.ext AND h.version = r.version) ORDER BY id",
            &[&ws],
        )
        .await?;
    let mut rows: Vec<(String, String, f64, String)> =
        rows.iter().map(|r| (r.get(0), r.get(1), r.get(2), r.get(3))).collect();
    // sorted(reverse=True) keeps ties as they came, as a stable sort on the reversed order does
    rows.sort_by(|a, b| {
        (version_key(&b.1), b.2).partial_cmp(&(version_key(&a.1), a.2)).unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut seen: BTreeMap<String, ()> = BTreeMap::new();
    let mut out = vec![];
    for (ext, _, _, text) in rows {
        if seen.contains_key(&ext) {
            continue;
        }
        let Some((harness, forms)) = manifest_credentials(&text) else { continue };
        seen.insert(ext.clone(), ());
        if harness && !forms.is_empty() {
            out.push((ext, forms));
        }
    }
    Ok(out)
}

/// people.py `harness_extensions`: an installed harness's forms, each with how many of its items are sealed to the
/// machine.
async fn harness_forms(
    call: &Call,
    ws: i64,
    machine: Option<&str>,
    catalogue: &[(String, Vec<Value>)],
    parts: &[Value],
) -> Result<Vec<Map<String, Value>>, ApiError> {
    let Some(machine) = machine.filter(|m| !m.is_empty()) else { return Ok(vec![]) };
    if catalogue.is_empty() {
        return Ok(vec![]);
    }
    let mut installed: HashMap<&str, &Value> = HashMap::new();
    for p in parts {
        if let Some(id) = p.get("id").and_then(Value::as_str).and_then(|i| i.strip_prefix("harness/")) {
            installed.insert(id, p);
        }
    }
    if !catalogue.iter().any(|(i, _)| installed.contains_key(i.as_str())) {
        return Ok(vec![]);
    }
    let items: Vec<String> = call
        .db
        .query(
            "SELECT DISTINCT i.name FROM vault_items i \
             JOIN secrets s ON s.item_id = i.id AND s.status = 'ready' \
                  AND (s.expires_at IS NULL OR s.expires_at > $1) \
                  AND s.version = (SELECT MAX(v.version) FROM secrets v WHERE v.item_id = i.id AND v.status = 'ready') \
             JOIN secret_seals x ON x.secret_id = s.id \
             JOIN machines mc ON mc.id = x.machine_id AND mc.name = $2 \
             WHERE i.workspace_id = $3 AND i.revoked_at IS NULL",
            &[&now(), &machine, &ws],
        )
        .await?
        .iter()
        .map(|r| r.get(0))
        .collect();
    let mut out = vec![];
    for (id, forms) in catalogue {
        let Some(part) = installed.get(id.as_str()) else { continue };
        let creds: Vec<Value> = forms
            .iter()
            .map(|f| {
                let mut f = f.clone();
                let item = f["item"].as_str().unwrap_or_default().to_string();
                f["have"] = items.iter().filter(|n| matches(&item, n)).count().into();
                f
            })
            .collect();
        let mut e = Map::new();
        e.insert("id".into(), id.clone().into());
        e.insert("version".into(), part.get("version").cloned().unwrap_or(Value::Null));
        e.insert("state".into(), "installed".into());
        e.insert("credentials".into(), creds.into());
        out.push(e);
    }
    Ok(out)
}

/// people.py `node_extensions`: the stream's extensions, then the heartbeat's, then the installed harnesses' forms.
fn node_extensions(
    stream: Option<&Value>,
    info: &Map<String, Value>,
    forms: Vec<Map<String, Value>>,
) -> Result<Vec<Value>, ApiError> {
    let mut out: Vec<Map<String, Value>> = stream
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|e| e.as_object().cloned().ok_or_else(|| odd("stream extension")))
        .collect::<Result<_, _>>()?;
    // `have` by id, as Python's dict: a later one with the same id is the one it finds
    let find =
        |out: &[Map<String, Value>], id: &Value| out.iter().rposition(|e| e.get("id").unwrap_or(&Value::Null) == id);
    for e in info.get("extensions").and_then(Value::as_array).into_iter().flatten() {
        let Some(e) = e.as_object().filter(|e| e.get("id").is_some_and(truthy)) else { continue };
        let fs = credentials(e.get("credentials").unwrap_or(&Value::Null));
        if let Some(at) = find(&out, &e["id"]) {
            if !fs.is_empty() {
                out[at].entry("credentials").or_insert(fs.into());
            }
            continue;
        }
        let mut ext = Map::new();
        ext.insert("id".into(), e["id"].clone());
        ext.insert("version".into(), e.get("version").cloned().unwrap_or(Value::Null));
        ext.insert("state".into(), e.get("state").cloned().unwrap_or(Value::Null));
        if !fs.is_empty() {
            ext.insert("credentials".into(), fs.into());
        }
        out.push(ext);
    }
    for e in forms {
        // catalogue forms win for harnesses, even where an old heartbeat still lists an extension host
        match find(&out, &e["id"]) {
            Some(at) => {
                out[at].insert("credentials".into(), credentials(&e["credentials"]).into());
            }
            None => out.push(e),
        }
    }
    Ok(out.into_iter().map(Value::Object).collect())
}

/// nodes.py `node_pb`'s extension: Node.Extension.
fn extension_pb(e: &Value) -> Result<Value, ApiError> {
    let id = match &e["id"] {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        _ => return Err(odd("extension id")),
    };
    let mut out = json!({"id": id});
    for k in ["version", "state"] {
        if let Some(s) = text_or_none(&e[k], "extension")? {
            out[k] = s.into();
        }
    }
    let mut creds = vec![];
    for f in e["credentials"].as_array().into_iter().flatten() {
        let Some(fid) = f["id"].as_str() else { return Err(odd("form")) };
        let count = |k: &str| match &f[k] {
            Value::Null => Ok(0),
            Value::Bool(b) => Ok(i64::from(*b)),
            v => int_or_none(v, "form").map(Option::unwrap_or_default),
        };
        let mut c = json!({"id": fid, "needed": count("needed")?, "have": count("have")?,
                           "signIn": truthy(&f["sign_in"]), "open": f["open"] == true});
        for k in ["title", "help", "value", "placeholder"] {
            if let Some(s) = text_or_none(&f[k], "form")? {
                c[k] = s.into();
            }
        }
        if truthy(&f["item"]) {
            c["secret"] = json!({"name": text_or_none(&f["item"], "form")?});
        }
        let mut fs = vec![];
        for v in f["fields"].as_array().into_iter().flatten() {
            let Some(name) = v["name"].as_str() else { return Err(odd("form field")) };
            let mut field = json!({"name": name, "plain": v["plain"] == true, "optional": v["optional"] == true});
            for k in ["title", "value", "placeholder"] {
                if let Some(s) = text_or_none(&v[k], "form field")? {
                    field[k] = s.into();
                }
            }
            fs.push(field);
        }
        if !fs.is_empty() {
            c["fields"] = fs.into();
        }
        creds.push(c);
    }
    if !creds.is_empty() {
        out["credentials"] = creds.into();
    }
    Ok(out)
}

/// people.py `publishing_out`, as nodes.py `node_pb` copies it: the Python node's folder-watching, from its
/// heartbeat.
fn publishing(info: &Map<String, Value>) -> Result<Option<Value>, ApiError> {
    let none = Value::Null;
    let q = info.get("queue").unwrap_or(&none);
    let root = info.get("root").unwrap_or(&none);
    if !q.is_object() && !truthy(root) {
        return Ok(None);
    }
    let q = q.as_object().cloned().unwrap_or_default();
    let mut out = json!({});
    if let Some(r) = text_or_none(root, "publishing")? {
        out["root"] = r.into();
    }
    for k in ["waiting", "queued", "published", "failed"] {
        if let Some(n) = int_or_none(q.get(k).unwrap_or(&none), "publishing")? {
            out[k] = n.into();
        }
    }
    let mut active = vec![];
    for j in q
        .get("active")
        .filter(|a| truthy(a))
        .map(|a| a.as_array().ok_or_else(|| odd("publishing")))
        .transpose()?
        .into_iter()
        .flatten()
    {
        if !j.is_object() {
            continue;
        }
        let mut a = json!({});
        for k in ["path", "stage"] {
            if let Some(s) = text_or_none(&j[k], "publishing")? {
                a[k] = s.into();
            }
        }
        if let Some(p) = float_or_none(&j["progress"], "publishing")? {
            a["progress"] = p.into();
        }
        if let Some(t) = float_or_none(&j["started"], "publishing")? {
            a["startedAt"] = stamp(t).into();
        }
        active.push(a);
    }
    if !active.is_empty() {
        out["active"] = active.into();
    }
    let mut failures = vec![];
    let fails = info.get("failures").filter(|f| truthy(f));
    for f in fails.map(|f| f.as_array().ok_or_else(|| odd("publishing"))).transpose()?.into_iter().flatten() {
        if !f.is_object() || !truthy(&f["path"]) {
            continue;
        }
        let Some(path) = f["path"].as_str() else { return Err(odd("publishing")) };
        let mut x = json!({"path": path});
        if let Some(s) = text_or_none(&f["error"], "publishing")? {
            x["error"] = s.into();
        }
        if let Some(n) = int_or_none(&f["attempts"], "publishing")? {
            x["attempts"] = n.into();
        }
        failures.push(x);
    }
    if !failures.is_empty() {
        out["failures"] = failures.into();
    }
    Ok(Some(out))
}

/// A machine's node.toml as node_settings.kept has it: its settings, version and awake, as kept.
type Kept = (Option<String>, Option<String>, Option<String>);

/// One node of `nodes_out`'s query, with what the stream says of it.
struct Row {
    id: i64,
    name: String,
    last_seen: Option<f64>,
    info: Option<String>,
    key_machine: Option<String>,
    opens: Option<String>,
    health_parts: Option<String>,
    health_machine: Option<String>,
}

/// The node.updated payload of each of `ids` (their tokens' ids): `{"node": {"id"}, "now": Node}`, `now` left out
/// for a node the workspace's list no longer has.
pub(crate) async fn nodes(call: &Call, w: &Workspace, ids: &[i64]) -> Result<HashMap<i64, Value>, ApiError> {
    let mut out: HashMap<i64, Value> = ids.iter().map(|i| (*i, json!({"node": {"id": format!("node_{i}")}}))).collect();
    if ids.is_empty() {
        return Ok(out);
    }
    let t = now();
    let ids: Vec<i64> = ids.to_vec();
    let rows: Vec<Row> = call
        .db
        .query(
            "SELECT t.id, t.name, a.last_seen, a.info, mc.name, k.opens, h.parts, host.name \
             FROM tokens t JOIN workspace_members m ON m.member_id = t.member_id AND m.workspace_id = $1 \
             LEFT JOIN agents a ON a.name = t.name \
             LEFT JOIN machine_keys k ON k.token_name = t.name LEFT JOIN machines mc ON mc.id = k.machine_id \
             LEFT JOIN node_machines nm ON nm.token_id = t.id \
             LEFT JOIN machines host ON host.id = COALESCE(nm.machine_id, k.machine_id) \
             LEFT JOIN node_health h ON h.machine_id = host.id AND h.workspace_id = $1 \
             WHERE t.kind = 'node' AND t.id = ANY($2)",
            &[&w.id, &ids],
        )
        .await?
        .iter()
        .map(|r| Row {
            id: r.get(0),
            name: r.get(1),
            last_seen: r.get(2),
            info: r.get(3),
            key_machine: r.get(4),
            opens: r.get(5),
            health_parts: r.get(6),
            health_machine: r.get(7),
        })
        .collect();
    if rows.is_empty() {
        return Ok(out);
    }
    // the stream: each token's newest connection, while its hello or its node's heartbeat is fresh
    let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
    let mut stream: HashMap<String, (Option<String>, String, String, f64, String)> = HashMap::new();
    for r in call
        .db
        .query(
            "SELECT DISTINCT ON (s.token_name) s.token_name, s.machine, s.extensions, s.kinds, s.since, s.version \
             FROM node_streams s LEFT JOIN agents a ON a.name = s.token_name \
             WHERE s.token_name = ANY($1) AND (s.since > $2 OR a.last_seen > $2) \
             ORDER BY s.token_name, s.since DESC",
            &[&names, &(t - FRESH)],
        )
        .await?
    {
        stream.insert(r.get(0), (r.get(1), r.get(2), r.get(3), r.get(4), r.get(5)));
    }
    let mut catalogue: Option<Vec<(String, Vec<Value>)>> = None; // read only for a node with a harness
    let mut made: Vec<(i64, Value, Option<String>)> = vec![];
    for r in &rows {
        let info: Map<String, Value> = match r.info.as_deref().filter(|s| !s.is_empty()) {
            None => Map::new(),
            Some(s) => match serde_json::from_str::<Value>(s) {
                Ok(Value::Object(o)) => o,
                _ => return Err(odd("heartbeat")),
            },
        };
        let none = Value::Null;
        let s = stream.get(&r.name);
        let seen = [r.last_seen, s.map(|s| s.3)].into_iter().flatten().filter(|x| *x != 0.0).reduce(f64::max);
        let hostname = text_or_none(info.get("hostname").unwrap_or(&none), "hostname")?;
        let machine = s
            .and_then(|s| s.0.as_deref())
            .filter(|m| !m.is_empty())
            .or(r.key_machine.as_deref().filter(|m| !m.is_empty()))
            .or(hostname.filter(|h| !h.is_empty()))
            .map(String::from);
        // its machine's short name (`--node`), else its token's
        let name = machine.clone().filter(|m| MACHINE_NAME.is_match(m)).unwrap_or_else(|| r.name.clone());
        let parts: Vec<Value> = if machine.is_some() && machine == r.health_machine {
            r.health_parts.as_deref().and_then(|p| serde_json::from_str::<Value>(p).ok()).and_then(|p| match p {
                Value::Array(a) => Some(a),
                _ => None,
            })
        } else {
            None
        }
        .unwrap_or_default();
        let mut forms = vec![];
        if parts.iter().any(|p| p.get("id").and_then(Value::as_str).is_some_and(|i| i.starts_with("harness/"))) {
            if catalogue.is_none() {
                catalogue = Some(harnesses(call, w.id).await?);
            }
            forms = harness_forms(call, w.id, machine.as_deref(), catalogue.as_deref().unwrap_or(&[]), &parts).await?;
        }
        let stream_exts = s.map(|s| serde_json::from_str::<Value>(&s.1).unwrap_or(Value::Null));
        let exts = node_extensions(stream_exts.as_ref(), &info, forms)?;
        let online = s.is_some() || r.last_seen.is_some_and(|l| l != 0.0 && t - l < ONLINE_SECONDS);
        let opens: Vec<String> = if r.key_machine.as_deref().is_some_and(|m| !m.is_empty()) {
            r.opens
                .as_deref()
                .filter(|o| !o.is_empty())
                .unwrap_or("v1")
                .split(',')
                .filter(|x| !x.is_empty())
                .map(String::from)
                .collect()
        } else {
            vec![]
        };
        let kinds: Vec<Value> =
            s.map(|s| serde_json::from_str::<Vec<Value>>(&s.2).unwrap_or_default()).unwrap_or_default();
        let mut node = json!({"id": format!("node_{}", r.id), "name": name, "online": online, "opens": opens,
                              "via": if s.is_some() { "VIA_STREAM" } else { "VIA_HTTP" }, "kinds": kinds});
        if let Some(m) = &machine {
            node["machine"] = json!({"name": m});
        }
        if let Some(p) = text_or_none(info.get("platform").unwrap_or(&none), "platform")? {
            node["platform"] = p.into();
        }
        if let Some(v) = s.map(|s| s.4.as_str()).filter(|v| !v.is_empty()) {
            node["version"] = v.into();
        } else if let Some(v) = text_or_none(info.get("version").unwrap_or(&none), "version")? {
            node["version"] = v.into();
        }
        if let Some(g) = float_or_none(info.get("disk_free_gb").unwrap_or(&none), "disk_free_gb")? {
            node["diskFreeGb"] = g.into();
        }
        if let Some(at) = seen {
            node["lastSeenAt"] = stamp(at).into();
        }
        let exts: Vec<Value> = exts.iter().map(extension_pb).collect::<Result<_, _>>()?;
        if !exts.is_empty() {
            node["extensions"] = exts.into();
        }
        if let Some(p) = publishing(&info)? {
            node["publishing"] = p;
        }
        made.push((r.id, node, machine));
    }
    // the machines' resident sessions, usage and node.toml, for every node at once
    let machines: Vec<String> = made.iter().filter_map(|(_, _, m)| m.clone()).collect();
    let mut resident: HashMap<String, Vec<Value>> = HashMap::new();
    for r in call
        .db
        .query(
            "SELECT mc.name, m.handle, m.id, r.state, r.state_since FROM resident_sessions r \
             JOIN machines mc ON mc.id = r.machine_id JOIN members m ON m.id = r.member_id \
             WHERE mc.name = ANY($1) ORDER BY m.handle",
            &[&machines],
        )
        .await?
    {
        let (machine, handle, id, state, since): (String, String, i64, String, Option<f64>) =
            (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4));
        let mut s = json!({});
        // nodes.py: by member_ids, which looks a handle up lowercased
        if handle == handle.to_lowercase() {
            s["agent"] = json!({"id": format!("mem_{id}")});
        }
        if let Some(st) = enum_word("pointman.v1.Node.ResidentSession.State", "STATE_", Some(&state)) {
            s["state"] = st.into();
        }
        if let Some(at) = since {
            s["stateSince"] = stamp(at).into();
        }
        resident.entry(machine).or_default().push(s);
    }
    let mut usage: HashMap<String, Vec<Value>> = HashMap::new();
    for r in call
        .db
        .query(
            "SELECT mc.name, m.handle, s.name, s.session_id, s.ram_mb, s.procs, s.top, s.scratch_mb, \
                    s.scratch_partial, s.seen_at FROM machine_sessions s \
             JOIN machines mc ON mc.id = s.machine_id LEFT JOIN members m ON m.id = s.member_id \
             WHERE s.seen_at > $1 AND s.ram_mb IS NOT NULL AND mc.name = ANY($2) ORDER BY s.ram_mb DESC",
            &[&(t - USAGE_SEEN), &machines],
        )
        .await?
    {
        let machine: String = r.get(0);
        let (handle, name, session): (Option<String>, Option<String>, String) = (r.get(1), r.get(2), r.get(3));
        let handle = handle.filter(|h| !h.is_empty());
        let who = handle.clone().or(name.filter(|n| !n.is_empty())).unwrap_or_else(|| cut(&session, 8));
        let mut u = json!({"who": who, "agent": handle.is_some(), "ramMb": r.get::<_, f64>(4),
                           "scratchPartial": r.get::<_, Option<bool>>(8).unwrap_or(false),
                           "seenAt": stamp(r.get::<_, f64>(9))});
        if let Some(n) = r.get::<_, Option<i32>>(5) {
            u["procs"] = n.into();
        }
        if let Some(mb) = r.get::<_, Option<f64>>(7) {
            u["scratchMb"] = mb.into();
        }
        let top: Value = r
            .get::<_, Option<String>>(6)
            .filter(|t| !t.is_empty())
            .map_or(Ok(json!([])), |t| serde_json::from_str(&t))
            .map_err(|_| odd("usage"))?;
        let mut procs = vec![];
        for p in top.as_array().ok_or_else(|| odd("usage"))? {
            match p.as_array().map(Vec::as_slice) {
                Some([Value::String(n), Value::Number(mb)]) => {
                    procs.push(json!({"name": n, "mb": mb.as_f64().unwrap_or_default()}))
                }
                _ => return Err(odd("usage")),
            }
        }
        if !procs.is_empty() {
            u["top"] = procs.into();
        }
        usage.entry(machine).or_default().push(u);
    }
    let mut kept: HashMap<String, Kept> = HashMap::new();
    for r in call
        .db
        .query(
            "SELECT mc.name, s.settings, s.version, s.awake FROM node_settings s \
             JOIN machines mc ON mc.id = s.machine_id WHERE s.workspace_id = $1 AND mc.name = ANY($2)",
            &[&w.id, &machines],
        )
        .await?
    {
        kept.insert(r.get(0), (r.get(1), r.get(2), r.get(3)));
    }
    for (id, mut node, machine) in made {
        if let Some(m) = &machine {
            if let Some((settings, version, awake)) = kept.get(m) {
                settings_into(&mut node, settings.as_deref(), version.as_deref(), awake.as_deref())?;
            }
            if let Some(s) = resident.remove(m) {
                node["sessions"] = s.into();
            }
            if let Some(u) = usage.remove(m) {
                node["usage"] = u.into();
            }
        }
        let node = call.typed::<pb::Node>(node)?;
        out.insert(id, json!({"node": {"id": format!("node_{id}")}, "now": node}));
    }
    Ok(out)
}

/// nodes.py `settings_into`: a machine's node.toml as core keeps it. One Rust's types won't read goes to Python, which
/// reads it with unknown fields ignored and leaves out one that still won't.
fn settings_into(
    node: &mut Value,
    settings: Option<&str>,
    version: Option<&str>,
    awake: Option<&str>,
) -> Result<(), ApiError> {
    fn read<T: serde::Serialize + serde::de::DeserializeOwned>(text: &str) -> Result<Value, ApiError> {
        let v: Value = serde_json::from_str(text).map_err(|_| odd("kept settings"))?;
        let typed: T = serde_json::from_value(v).map_err(|_| odd("kept settings"))?;
        Ok(serde_json::to_value(typed).unwrap_or(Value::Null))
    }
    // db.loads: a NULL or "null" is none
    if let Some(s) = settings.filter(|s| *s != "null") {
        node["settings"] = read::<pb::NodeSettings>(s)?;
    }
    if let Some(a) = awake.filter(|s| *s != "null") {
        node["awake"] = read::<pb::KeepAwakeStatus>(a)?;
    }
    if let Some(v) = version {
        node["settingsVersion"] = v.into();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_forms_items_as_manifest_py_matches_them() {
        assert!(matches("grok.key", "grok.key") && matches("grok.key", "grok.key.work"));
        assert!(!matches("grok.key", "grok.key.Work") && !matches("grok.key", "grok.keys"));
        assert!(
            matches("rota.{label}", "rota.work.2")
                && !matches("rota.{label}", "rota.")
                && !matches("rota.{label}", "rota.a b")
        );
    }

    #[test]
    fn credentials_keep_only_their_keys_capped() {
        let got = credentials(&json!([{"id": "key", "title": "x".repeat(200), "needed": true, "have": 2000,
            "sign_in": 1, "open": true, "extra": "no", "fields": [{"name": "URL", "plain": true}, {"name": ""}]}, {"id": 3}]));
        assert_eq!(
            got,
            vec![json!({"id": "key", "title": "x".repeat(120), "needed": 1, "have": 0, "sign_in": false,
            "open": true, "fields": [{"name": "URL", "title": "", "value": "", "placeholder": "", "plain": true,
            "optional": false}]})]
        );
    }

    #[test]
    fn kept_settings_drop_a_later_field_and_send_one_that_wont_read_to_python() {
        let mut node = json!({});
        settings_into(&mut node, Some(r#"{"later": 1}"#), Some("v1"), Some("null")).unwrap();
        assert_eq!(node, json!({"settings": {}, "settingsVersion": "v1"}));
        settings_into(&mut node, Some(r#"{"diskWarnGb": "lots"}"#), None, None).expect_err("a field of another type");
    }
}
