//! Extension cards (extensions.proto's ExtensionSummary), as typed/convert.py `_extension` makes them over
//! refkinds.py `load` and v1/extensions.py `workspace_extensions`: each extension in the workspace's catalogue (its
//! newest approved release, extension_releases.py `catalogue`) or among the services core runs, with its name, and the
//! state and version its entry in the workspace's list has.
//!
//! Its state comes from the workspace's nodes: their heartbeats (`agents`), and the stream, which Python's process
//! copies to `node_streams` (node_streams.py), each row trusted only while its node's heartbeat is fresh.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::LazyLock;

use serde_json::{json, Value};

use crate::error::ApiError;
use crate::linked::enum_word;
use crate::workspace::Workspace;
use crate::{now, Call};

/// What a card needs of an extension.toml: its name and version, and which kind of extension it is.
#[derive(Clone, Debug, Default)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    harness: bool,
    agent: bool,
    behavior: bool,
    run: bool,
    mcp: bool,
    settings_page: bool,
    /// Its commands' kinds and their params' JSON Schemas (manifest.py Command).
    pub commands: Vec<(String, Value)>,
    /// Those that are a harness's own, run as `harness.command` (manifest.py Command.harnessed, AGC-99).
    pub harness_commands: Vec<String>,
}

impl Manifest {
    pub fn parse(text: &str) -> Option<Manifest> {
        let t: toml::Table = text.parse().ok()?;
        let e = t.get("extension")?.as_table()?;
        let word = |k: &str| e.get(k).and_then(|v| v.as_str()).map(String::from);
        Some(Manifest {
            id: word("id")?,
            name: word("name")?,
            version: word("version")?,
            harness: t.contains_key("harness"),
            agent: t.contains_key("agent"),
            behavior: t.contains_key("behavior"),
            run: t.contains_key("run"),
            mcp: t.contains_key("mcp"),
            settings_page: t.contains_key("settings_page"),
            commands: t
                .get("commands")
                .and_then(|c| c.as_array())
                .into_iter()
                .flatten()
                .filter_map(|c| Some((c.get("kind")?.as_str()?.into(), serde_json::to_value(c.get("params")?).ok()?)))
                .collect(),
            harness_commands: t
                .get("commands")
                .and_then(|c| c.as_array())
                .into_iter()
                .flatten()
                .filter(|c| c.get("args").is_some() || c.get("makes").is_some())
                .filter_map(|c| Some(c.get("kind")?.as_str()?.to_string()))
                .collect(),
        })
    }
    /// Runs in core, not on a node (manifest.py `service`).
    fn service(&self) -> bool {
        !self.run && !self.behavior && !self.harness && !self.agent && !self.settings_page
    }
    /// Only settings and a Settings page (manifest.py `configuration`): ready once a node has it.
    fn configuration(&self) -> bool {
        self.settings_page && !self.run && !self.harness && !self.agent && !self.mcp
    }
    /// A behaviour: guidance and no process (manifest.py `guidance_only`).
    fn guidance_only(&self) -> bool {
        self.behavior && !self.run
    }
}

/// manifest.py `_version_tuple`: x.y.z before any `-` or `+`, short ones padded; one that isn't numbers sorts first.
pub(crate) fn version_key(v: &str) -> (i64, i64, i64) {
    let core = v.split('-').next().unwrap_or("").split('+').next().unwrap_or("");
    let nums: Option<Vec<i64>> = core.split('.').map(|x| x.trim().parse().ok()).collect();
    match nums {
        Some(n) => (n.first().copied().unwrap_or(0), n.get(1).copied().unwrap_or(0), n.get(2).copied().unwrap_or(0)),
        None => (-1, -1, -1),
    }
}

/// The services core runs (registry.py): extension.toml files under MB_EXTENSIONS, else ./extensions, that run in
/// core. Read once.
fn services() -> &'static BTreeMap<String, Manifest> {
    static SERVICES: LazyLock<BTreeMap<String, Manifest>> = LazyLock::new(|| {
        let folder =
            std::env::var("MB_EXTENSIONS").ok().map(PathBuf::from).unwrap_or_else(|| PathBuf::from("extensions"));
        let mut out = BTreeMap::new();
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let text = std::fs::read_to_string(entry.path().join("extension.toml")).unwrap_or_default();
            if let Some(m) = Manifest::parse(&text).filter(Manifest::service) {
                out.insert(m.id.clone(), m);
            }
        }
        out
    });
    &SERVICES
}

/// A service whose part on machines comes from its own repo (extension_releases.py NODE_HALVES): its card is
/// Python's alone (lib.rs `to_python`).
pub const NODE_HALVES: [&str; 1] = ["github"];

/// The workspace's catalogue: each extension's newest approved release (by version, then by when it came).
async fn catalogue(call: &Call, ws: i64) -> Result<BTreeMap<String, Manifest>, ApiError> {
    let rows = call
        .db
        .query(
            "SELECT ext, version, created_at, manifest FROM extension_releases r WHERE workspace_id = $1 \
             AND NOT EXISTS (SELECT 1 FROM extension_holds h WHERE h.workspace_id = r.workspace_id \
                             AND h.ext = r.ext AND h.version = r.version) ORDER BY id",
            &[&ws],
        )
        .await?;
    // ext -> (its version's key, when it came, its manifest)
    type Newest = ((i64, i64, i64), f64, String);
    let mut newest: BTreeMap<String, Newest> = BTreeMap::new();
    for r in rows {
        let (ext, version, at, text): (String, String, f64, String) = (r.get(0), r.get(1), r.get(2), r.get(3));
        let key = version_key(&version);
        // a newer one wins; of two the same, the first that came (Python's stable sort, newest first)
        if newest.get(&ext).is_none_or(|(k, a, _)| (key, at) > (*k, *a)) {
            newest.insert(ext, (key, at, text));
        }
    }
    Ok(newest.into_iter().filter_map(|(ext, (_, _, text))| Manifest::parse(&text).map(|m| (ext, m))).collect())
}

/// The extensions the workspace can have from their own repos (ext_commands.py `manifests`): its catalogue, less the
/// services core runs (a service's part on machines aside).
pub async fn manifests(call: &Call, ws: i64) -> Result<BTreeMap<String, Manifest>, ApiError> {
    let mut found = catalogue(call, ws).await?;
    found.retain(|id, _| !services().contains_key(id) || NODE_HALVES.contains(&id.as_str()));
    Ok(found)
}

/// The extensions a reference names that are there (refkinds.py `load` "extension"): the workspace's catalogue
/// and the services core runs.
pub async fn known(call: &Call, ws: i64) -> Result<BTreeSet<String>, ApiError> {
    Ok(catalogue(call, ws).await?.into_keys().chain(services().keys().cloned()).collect())
}

/// The machines whose node says this extension is running now (ext_commands.py `machines_running` over `states`):
/// its heartbeat in the last two minutes, then its stream, which hears first. Running on either is running.
pub async fn machines_running(call: &Call, ext: &str) -> Result<Vec<String>, ApiError> {
    let since = now() - 120.0;
    let mut states: Vec<(String, String)> = vec![];
    for r in call.db.query("SELECT info FROM agents WHERE last_seen > $1", &[&since]).await? {
        let info: Value = r.get::<_, Option<String>>(0).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let mut said = info["extensions"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|e| e["id"] == ext)
            .map(|e| e["state"].as_str().unwrap_or_default().to_string());
        if ext == "resolve" && truthy(&info["resolve"]["connected"]) {
            said = Some("running".into());
        }
        if let Some(state) = said {
            let machine = info["hostname"].as_str().filter(|h| !h.is_empty()).unwrap_or("?").to_string();
            match states.iter_mut().find(|(m, _)| *m == machine) {
                Some(at) => at.1 = state,
                None => states.push((machine, state)),
            }
        }
    }
    let rows = call
        .db
        .query(
            "SELECT DISTINCT ON (s.machine) s.machine, s.extensions FROM node_streams s \
             JOIN agents a ON a.name = s.token_name AND a.last_seen > $1 ORDER BY s.machine, s.since DESC",
            &[&since],
        )
        .await?;
    for r in rows {
        let (machine, exts): (Option<String>, String) = (r.get(0), r.get(1));
        let Some(machine) = machine.filter(|m| !m.is_empty()) else { continue };
        let exts = serde_json::from_str::<Vec<Value>>(&exts).unwrap_or_default();
        let Some(e) = exts.iter().rev().find(|e| e["id"] == ext) else { continue };
        let state = e["state"].as_str().unwrap_or_default().to_string();
        match states.iter_mut().find(|(m, _)| *m == machine) {
            Some(at) if at.1 != "running" => at.1 = state,
            Some(_) => {}
            None => states.push((machine, state)),
        }
    }
    Ok(states.into_iter().filter(|(_, s)| s == "running").map(|(m, _)| m).collect())
}

/// Python's truth of a JSON value.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// Each extension id the workspace's nodes have, and the state each says (v1/extensions.py `nodes_running`): its
/// stream nodes' (the newest row of each machine, while its heartbeat is fresh), then its heartbeats', one a machine's
/// stream already says left out.
async fn nodes_running(call: &Call, ws: i64) -> Result<HashMap<String, Vec<(Option<String>, String, bool)>>, ApiError> {
    let since = now() - 120.0;
    let mut on: HashMap<String, Vec<(Option<String>, String, bool)>> = HashMap::new(); // id -> (machine, state, stream)
    let rows = call
        .db
        .query(
            "SELECT DISTINCT ON (s.machine) s.machine, s.extensions, s.harnesses FROM node_streams s \
             JOIN tokens t ON t.name = s.token_name AND t.kind = 'node' \
             JOIN workspace_members m ON m.member_id = t.member_id AND m.workspace_id = $1 \
             JOIN agents a ON a.name = s.token_name AND a.last_seen > $2 \
             ORDER BY s.machine, s.since DESC",
            &[&ws, &since],
        )
        .await?;
    for r in rows {
        let (machine, exts, harnesses): (Option<String>, String, String) = (r.get(0), r.get(1), r.get(2));
        let list = |t: &str| serde_json::from_str::<Vec<Value>>(t).unwrap_or_default();
        for e in list(&exts) {
            let state = e["state"].as_str().unwrap_or("").to_string();
            on.entry(e["id"].as_str().unwrap_or("").into()).or_default().push((machine.clone(), state, true));
        }
        for h in list(&harnesses) {
            on.entry(h["id"].as_str().unwrap_or("").into()).or_default().push((
                machine.clone(),
                "installed".into(),
                true,
            ));
        }
    }
    let rows = call
        .db
        .query(
            "SELECT a.info FROM agents a JOIN tokens t ON t.name = a.name \
             JOIN workspace_members m ON m.member_id = t.member_id AND m.workspace_id = $1 WHERE a.last_seen > $2",
            &[&ws, &since],
        )
        .await?;
    for r in rows {
        let info: Value = r.get::<_, Option<String>>(0).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let machine = info["hostname"].as_str().map(String::from);
        for e in info["extensions"].as_array().into_iter().flatten() {
            let Some(id) = e["id"].as_str().filter(|i| !i.is_empty()) else { continue };
            let here = on.entry(id.into()).or_default();
            if !here.iter().any(|(m, _, stream)| *stream && *m == machine) {
                here.push((machine.clone(), e["state"].as_str().unwrap_or("").into(), false));
            }
        }
        let resolve = &info["resolve"];
        if !resolve["connected"].is_null() && resolve["reason"] != "off" {
            let here = on.entry("resolve".into()).or_default();
            if !here.iter().any(|(m, _, stream)| !*stream && *m == machine) {
                here.push((machine.clone(), "running".into(), false));
            }
        }
    }
    Ok(on)
}

/// The person an agent acts for (oauth.py `person_of`): whoever spawned it, else the board's owner.
pub(crate) async fn person_of(call: &Call, member: i64) -> Result<Option<i64>, ApiError> {
    let (mut at, mut seen) = (Some(member), BTreeSet::new());
    while let Some(id) = at.filter(|id| seen.insert(*id)) {
        let Some(r) =
            call.db.query_opt("SELECT kind, spawned_by, parent_id FROM members WHERE id = $1", &[&id]).await?
        else {
            break;
        };
        let (kind, spawned, parent): (String, Option<i64>, Option<i64>) = (r.get(0), r.get(1), r.get(2));
        if kind == "human" {
            return Ok(Some(id));
        }
        at = spawned.or(parent);
    }
    // db.owner_member: MB_OWNER's handle, else the first person
    if let Some(h) =
        std::env::var("MB_OWNER").ok().map(|h| h.trim_start_matches('@').to_lowercase()).filter(|h| !h.is_empty())
    {
        return Ok(call.db.query_opt("SELECT id FROM members WHERE handle = $1", &[&h]).await?.map(|r| r.get(0)));
    }
    Ok(call
        .db
        .query_opt("SELECT id FROM members WHERE kind = 'human' ORDER BY id LIMIT 1", &[])
        .await?
        .map(|r| r.get(0)))
}

/// The machines where the person's sign-in to the extension works (oauth.py `signed_in_on`).
async fn signed_in_on(call: &Call, ext: &str, person: Option<i64>) -> Result<BTreeSet<String>, ApiError> {
    static EXTENSION: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"^[a-z0-9][a-z0-9_-]{0,31}$").unwrap());
    let Some(person) = person.filter(|_| EXTENSION.is_match(ext)) else { return Ok(BTreeSet::new()) };
    let rows = call
        .db
        .query(
            "SELECT DISTINCT mc.name FROM vault_items i JOIN members p ON p.id = $2 \
             JOIN secrets s ON s.item_id = i.id AND s.status = 'ready' JOIN secret_seals x ON x.secret_id = s.id \
             JOIN machines mc ON mc.id = x.machine_id \
             WHERE i.name = 'oauth.' || $1 || '.' || p.handle AND i.revoked_at IS NULL",
            &[&ext, &person],
        )
        .await?;
    Ok(rows.iter().map(|r| r.get(0)).collect())
}

/// The cards of these extension ids: their name, and the state and version the workspace's list gives them.
pub async fn cards(call: &Call, w: &Workspace, keys: &[String]) -> Result<Vec<Value>, ApiError> {
    let found = catalogue(call, w.id).await?;
    let known: Vec<&String> = keys.iter().filter(|k| found.contains_key(*k) || services().contains_key(*k)).collect();
    if known.is_empty() {
        return Ok(vec![]);
    }
    let on = nodes_running(call, w.id).await?;
    let mut with_agents: Option<BTreeSet<String>> = None;
    let mut out = vec![];
    for k in known {
        let mut s = json!({"id": k, "name": found.get(k).or(services().get(k)).map_or(k.as_str(), |m| &m.name)});
        // workspace_extensions: a catalogue entry (one a service takes is the service's), else a service
        let entry = match (found.get(k).filter(|_| !services().contains_key(k)), services().get(k)) {
            (Some(m), _) => {
                let nodes = on.get(k.as_str()).map_or(&[][..], |n| n.as_slice());
                let running: BTreeSet<&Option<String>> =
                    nodes.iter().filter(|(_, state, _)| state == "running").map(|(m, _, _)| m).collect();
                let state = if m.configuration() {
                    if nodes.is_empty() {
                        "available"
                    } else {
                        "ready"
                    }
                } else if m.guidance_only() || m.agent {
                    if with_agents.is_none() {
                        with_agents = Some(agents_with(call, w.id).await?);
                    }
                    if with_agents.as_ref().is_some_and(|a| a.contains(k)) {
                        "ready"
                    } else {
                        "available"
                    }
                } else if m.harness {
                    if nodes.is_empty() {
                        "available"
                    } else {
                        "ready"
                    }
                } else if running.is_empty() {
                    "available"
                } else if m.mcp {
                    let signed = signed_in_on(call, k, person_of(call, call.p.member_id).await?).await?;
                    if running.iter().any(|m| m.as_ref().is_some_and(|m| signed.contains(m))) {
                        "ready"
                    } else {
                        "needs_sign_in"
                    }
                } else {
                    "ready"
                };
                Some((state, if m.harness { String::new() } else { m.version.clone() }))
            }
            (None, Some(m)) => Some(("ready", m.version.clone())),
            (None, None) => None,
        };
        if let Some((state, version)) = entry {
            if let Some(state) = enum_word("pointman.v1.Extension.State", "STATE_", Some(state)) {
                s["state"] = state.into();
            }
            if !version.is_empty() {
                s["version"] = version.into();
            }
        }
        out.push(s);
    }
    Ok(out)
}

/// Each behaviour and profile some agent of the workspace has (v1/extensions.py `_agents_with`).
async fn agents_with(call: &Call, ws: i64) -> Result<BTreeSet<String>, ApiError> {
    let rows = call
        .db
        .query(
            "SELECT s.behaviors, s.profile FROM agent_settings s JOIN members m ON m.id = s.member_id \
             WHERE s.workspace_id = $1 AND (s.behaviors IS NOT NULL OR s.profile IS NOT NULL) \
             AND m.despawned_at IS NULL",
            &[&ws],
        )
        .await?;
    let mut out = BTreeSet::new();
    for r in rows {
        let (behaviors, profile): (Option<String>, Option<String>) = (r.get(0), r.get(1));
        let list: Vec<String> = behaviors.and_then(|b| serde_json::from_str(&b).ok()).unwrap_or_default();
        out.extend(list.into_iter().chain(profile));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_sort_as_manifest_py_sorts_them() {
        assert_eq!(version_key("1.2.3-beta+x"), (1, 2, 3));
        assert_eq!(version_key("0.4"), (0, 4, 0));
        assert_eq!(version_key("v1"), (-1, -1, -1));
    }

    #[test]
    fn a_manifest_says_its_kind() {
        let m = Manifest::parse(
            "[extension]\nid = \"claude\"\nname = \"Claude Code\"\nversion = \"0.3.0\"\n[harness]\nnpm = \"x\"\n",
        )
        .unwrap();
        assert!(m.harness && !m.service() && !m.guidance_only());
        let ambient =
            "[extension]\nid = \"ambient\"\nname = \"Ambient\"\nversion = \"0.1.3\"\n[behavior]\nskill = \"S.md\"\n";
        let m = Manifest::parse(&format!("{ambient}[settings_page]\nkeys = [\"app.panes.opacity\"]\n")).unwrap();
        assert!(m.configuration() && !m.service() && !Manifest::parse(ambient).unwrap().configuration());
        assert!(Manifest::parse("[extension]\nid = \"github\"\nname = \"GitHub\"\nversion = \"1.0.0\"\n")
            .unwrap()
            .service());
    }
}
