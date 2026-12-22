//! The summaries an answer carries beside its messages (common.proto's Linked), as typed/convert.py `linked` makes
//! them: every Ref the messages hold gets its card, once, unless the answer holds that resource whole, and only what
//! the reader may see. Members, channels, posts, files, items and the kinds refkinds.py loads (calls, jobs, approvals,
//! secrets, machines, extensions, runs) are here. A card this core can't make as Python does (`Python`: a pane's,
//! the github extension's) is never made differently: the call hands the request to
//! Python's core instead (lib.rs `to_python`).

use std::collections::{BTreeMap, BTreeSet};

use buffa_descriptor::{FieldKind, MessageIndex, SingularKind};
use serde_json::{json, Map, Value};

use crate::error::ApiError;
use crate::extensions;
use crate::workspace::{channel_seen, member_seen, Workspace};
use crate::{stamp_ns, Call};

/// The kind a Ref names, for its card (convert.py ID_KINDS): an item's of any level.
fn ref_kind(full: &str) -> Option<&'static str> {
    Some(match full.strip_prefix("pointman.v1.")? {
        "MemberRef" => "member",
        "ChannelRef" => "channel",
        "PostRef" => "post",
        "FileRef" => "file",
        "TaskRef" | "EpicRef" | "ProjectRef" | "InitiativeRef" | "ItemRef" => "item",
        "WorkflowRef" => "workflow",
        "WorkflowRunRef" => "workflow_run",
        "MilestoneRef" => "milestone",
        "SprintRef" => "sprint",
        "MachineRef" => "machine",
        "RunRef" => "run",
        "ExtensionRef" => "extension",
        "PaneRef" => "pane",
        "CallRef" => "call",
        "JobRef" => "job",
        "ApprovalRef" => "approval",
        "NeedRecordRef" => "need_record",
        "TerminalRef" => "terminal",
        "SecretRef" => "secret",
        "SignInRef" => "sign_in",
        _ => return None,
    })
}

/// Summarised by name, as core keeps them (convert.py BY_NAME).
fn by_name(kind: &str) -> bool {
    kind == "machine" || kind == "secret"
}

/// A message an answer holds whole, by its kind (convert.py WHOLE).
fn whole(full: &str) -> Option<&'static str> {
    Some(match full.strip_prefix("pointman.v1.")? {
        "Post" => "post",
        "Channel" => "channel",
        "Member" => "member",
        "Workflow" => "workflow",
        "WorkflowRun" => "workflow_run",
        _ => return None,
    })
}

/// A resource's own id (convert.py `own`): the field that names it, when its Ref is one Linked summarises: Job's
/// `id`, Machine's and Secret's `name`. (Checked against Python's for every message in proto/: they agree but for
/// Run, which has no IDENTIFIER, and Post and Channel, which are whole anyway.)
fn own(full: &str) -> Option<(&'static str, &'static str)> {
    let short = full.strip_prefix("pointman.v1.")?;
    let kind = ref_kind(&format!("pointman.v1.{short}Ref"))?;
    if kind == "item" || kind == "run" || short.contains('.') {
        return None;
    }
    let field = if by_name(kind) { "name" } else { "id" };
    let d = pointman_types::pool().message_by_name(full)?;
    d.fields()
        .iter()
        .any(|f| f.name() == field && matches!(f.kind(), FieldKind::Singular(SingularKind::Scalar(_))))
        .then_some((kind, field))
}

/// What the messages name and what they hold whole, by kind (convert.py `walk`).
#[derive(Default)]
pub struct Found {
    pub names: BTreeMap<&'static str, BTreeSet<String>>,
    pub held: BTreeMap<&'static str, BTreeSet<String>>,
    file_versions: BTreeSet<(String, String)>,
}

impl Found {
    fn add(&mut self, kind: &'static str, key: &str) {
        self.names.entry(kind).or_default().insert(key.to_string());
    }
    /// What's named and not held whole, of a kind.
    fn wanted(&self, kind: &str) -> Vec<String> {
        let held = self.held.get(kind);
        self.names.get(kind).into_iter().flatten().filter(|k| held.is_none_or(|h| !h.contains(*k))).cloned().collect()
    }
    /// The card kinds this core can't make as Python does, that these messages need (none: it can answer).
    pub fn python_only(&self) -> Option<&'static str> {
        ["pane", "need_record", "terminal", "sign_in"]
            .into_iter()
            .find(|k| !self.wanted(k).is_empty())
            .or_else(|| self.names.get("extension").is_some_and(|e| e.contains("github")).then_some("extension github"))
    }
}

/// Everything a message (`v`, of type `m`, as JSON) names, into `found`. Maps and well-known types aren't walked.
pub fn walk(v: &Value, m: MessageIndex, found: &mut Found) {
    let pool = pointman_types::pool();
    let d = pool.message(m);
    let Value::Object(o) = v else { return };
    let full = d.full_name();
    if let Some(kind) = whole(full) {
        if let Some(id) = o.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            found.held.entry(kind).or_default().insert(id.into());
        }
    }
    if let Some((kind, field)) = own(full) {
        found.held.entry(kind).or_default().insert(o.get(field).and_then(Value::as_str).unwrap_or("").into());
    }
    let has = |n: &str| d.fields().iter().any(|f| f.name() == n);
    if has("file") && has("version") {
        let file = o.get("file").and_then(|f| f.get("id")).and_then(Value::as_str);
        let version = o.get("version").and_then(|f| f.get("id")).and_then(Value::as_str);
        if let (Some(f), Some(v)) = (file, version) {
            if d.fields().iter().any(|f| f.name() == "file" && type_of(f) == Some("pointman.v1.FileRef")) {
                found.file_versions.insert((f.into(), v.into()));
            }
        }
    }
    for f in d.fields() {
        let Some(held) = o.get(f.json_name()) else { continue };
        let (sub, many) = match f.kind() {
            FieldKind::Singular(SingularKind::Message(sub)) => (sub, false),
            FieldKind::List(SingularKind::Message(sub)) => (sub, true),
            _ => continue, // a map, or a scalar
        };
        let t = pool.message(sub).full_name();
        if t.starts_with("google.") {
            continue;
        }
        let items: Vec<&Value> = if many { held.as_array().into_iter().flatten().collect() } else { vec![held] };
        for item in items {
            match ref_kind(t) {
                Some(kind) => {
                    let text = |k: &str| item.get(k).and_then(Value::as_str).filter(|s| !s.is_empty());
                    let key = if by_name(kind) { text("name").or(text("id")) } else { text("id") };
                    if let Some(key) = key {
                        found.add(kind, key);
                    }
                }
                None => walk(item, sub, found),
            }
        }
    }
}

fn type_of(f: &buffa_descriptor::FieldDescriptor) -> Option<&'static str> {
    match f.kind() {
        FieldKind::Singular(SingularKind::Message(m)) => Some(pointman_types::pool().message(m).full_name()),
        _ => None,
    }
}

fn number(id: &str) -> Option<i64> {
    let n = id.rsplit_once('_').map_or(id, |(_, n)| n);
    (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).then(|| n.parse().ok()).flatten()
}

fn numbers<'a>(ids: impl IntoIterator<Item = &'a String>) -> Vec<i64> {
    let set: BTreeSet<i64> = ids.into_iter().filter_map(|i| number(i)).collect();
    set.into_iter().collect()
}

/// An enum's value name (`STATE_RUNNING`) for a word core keeps (`running`), when the enum has it (convert.py
/// `state_of`); None reads as unspecified, which the answer leaves out.
pub fn enum_word(full: &str, prefix: &str, word: Option<&str>) -> Option<String> {
    let e = pointman_types::pool().enum_by_name(full)?;
    let name = format!("{prefix}{}", word.unwrap_or("").to_uppercase());
    e.values().iter().any(|v| v.name() == name).then_some(name)
}

/// A post's words as a card's preview (conversations.py `preview`): marks out, one line, at most 140 characters.
pub fn preview(text: &str) -> String {
    static MARKS: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"[*_`>#]+").unwrap());
    let t = MARKS.replace_all(text, "").replace('\n', " ");
    let t = t.trim();
    if t.chars().count() <= 140 {
        t.to_string()
    } else {
        format!("{}…", t.chars().take(139).collect::<String>())
    }
}

/// Seconds as a Duration's JSON (`1.500s`), as protobuf writes it: 0, 3, 6 or 9 decimals.
pub fn duration(seconds: f64) -> String {
    duration_nanos((seconds * 1e9) as i64)
}

/// Nanoseconds as a Duration's JSON (Python's FromNanoseconds).
pub fn duration_nanos(nanos: i64) -> String {
    let (s, n) = (nanos.div_euclid(1_000_000_000), nanos.rem_euclid(1_000_000_000));
    let frac = if n == 0 {
        String::new()
    } else if n % 1_000_000 == 0 {
        format!(".{:03}", n / 1_000_000)
    } else if n % 1000 == 0 {
        format!(".{:06}", n / 1000)
    } else {
        format!(".{n:09}")
    };
    format!("{s}{frac}s")
}

/// The cards of everything `messages` (each its value and message's full name) name, as the reader may see them: a
/// Linked as JSON. Err(kind) when one needs a card only Python makes.
pub async fn linked(call: &Call, w: &Workspace, messages: &[(&Value, &str)]) -> Result<Value, ApiError> {
    let mut found = Found::default();
    for (v, m) in messages {
        if let Some(i) = pointman_types::pool().message_index(m) {
            walk(v, i, &mut found);
        }
    }
    if let Some(kind) = found.python_only() {
        return Err(ApiError::to_python(kind));
    }
    let (db, me) = (&call.db, call.p.member_id);
    let mut out = Map::new();
    let mut push = |k: &str, v: Value| match out.entry(k.to_string()).or_insert_with(|| json!([])) {
        Value::Array(a) => a.push(v),
        _ => unreachable!(),
    };
    // posts first: their authors and channels are named too
    let posts = numbers(&found.wanted("post"));
    if !posts.is_empty() {
        let sql = format!(
            "SELECT m.id, m.channel_id, m.author_id, m.body, m.created_at FROM messages m \
             JOIN channels ch ON ch.id = m.channel_id WHERE m.id = ANY($1) AND m.deleted = 0 AND {} ORDER BY m.id",
            channel_seen("$2", "$3")
        );
        for r in db.query(&sql, &[&posts, &w.id, &me]).await? {
            let (id, ch, author, body, at): (i64, i64, i64, String, f64) =
                (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4));
            push(
                "posts",
                json!({"id": format!("post_{id}"), "channel": {"id": format!("ch_{ch}")},
                       "author": {"id": format!("mem_{author}")}, "preview": preview(&body), "createdAt": stamp_ns(at)}),
            );
            found.add("member", &format!("mem_{author}"));
            found.add("channel", &format!("ch_{ch}"));
        }
    }
    let channels = numbers(&found.wanted("channel"));
    if !channels.is_empty() {
        let sql = format!(
            "SELECT ch.id, ch.kind, ch.name FROM channels ch WHERE ch.id = ANY($1) AND {} ORDER BY ch.id",
            channel_seen("$2", "$3")
        );
        for r in db.query(&sql, &[&channels, &w.id, &me]).await? {
            let (id, kind, name): (i64, String, Option<String>) = (r.get(0), r.get(1), r.get(2));
            let mut c = json!({"id": format!("ch_{id}"),
                               "kind": if kind == "dm" { "KIND_DM" } else { "KIND_CHANNEL" }});
            if let Some(name) = name.filter(|n| !n.is_empty()) {
                c["name"] = name.into();
            }
            push("channels", c);
        }
    }
    let people = numbers(&found.wanted("member"));
    if !people.is_empty() {
        let sql = format!(
            "SELECT m.id, m.kind, m.handle, m.name, m.avatar_sha, CASE WHEN m.kind = 'agent' THEN \
             COALESCE(cs.harness, cps.harness, CASE WHEN cs.member_id IS NOT NULL OR cps.member_id IS NOT NULL \
             THEN 'claude' END) END AS harness FROM members m \
             LEFT JOIN agent_settings cs ON cs.member_id = m.id LEFT JOIN agent_settings cps ON cps.member_id = m.parent_id \
             WHERE m.id = ANY($1) AND {} ORDER BY m.id",
            member_seen("$2", "$3")
        );
        for r in db.query(&sql, &[&people, &w.id, &me]).await? {
            let (id, kind, handle, name, avatar, harness): (
                i64,
                String,
                String,
                String,
                Option<String>,
                Option<String>,
            ) = (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4), r.get(5));
            let mut s = json!({"id": format!("mem_{id}"), "handle": handle, "name": name,
                               "kind": enum_word("pointman.v1.Member.Kind", "KIND_",
                                                 Some(match kind.as_str() { "human" => "person", k => k }))});
            if let Some(sha) = avatar.filter(|a| !a.is_empty()) {
                s["avatarUrl"] = call.core.media_url(&sha, "avatar.webp").into();
            }
            if let Some(h) = harness.filter(|h| kind == "agent" && !h.is_empty()) {
                s["harness"] = json!({"id": h});
                found.add("extension", &h);
            }
            push("members", s);
        }
    }
    for f in
        crate::files::summaries(call, w, &found.names.get("file").cloned().unwrap_or_default(), &found.file_versions)
            .await?
    {
        push("files", f);
    }
    for card in items(call, w, &found.wanted("item")).await? {
        push(card.0, card.1);
    }
    for kind in ["milestone", "sprint", "machine", "run", "extension", "call", "job", "approval", "secret"] {
        let keys = found.wanted(kind);
        if keys.is_empty() {
            continue;
        }
        for card in match kind {
            "milestone" | "sprint" => planned(call, w, kind, &keys).await?,
            "machine" => machines(call, w, &keys).await?,
            "run" => runs(call, w, &keys).await?,
            "extension" => extensions::cards(call, w, &keys).await?,
            "call" => calls(call, w, &keys).await?,
            "job" => jobs(call, w, &keys).await?,
            "approval" => approvals(call, w, &keys).await?,
            _ => secrets(call, w, &keys).await?,
        } {
            push(&format!("{kind}s"), card);
        }
    }
    for card in workflows(call, w, &found.wanted("workflow")).await? {
        push("workflows", card);
    }
    for card in workflow_runs(call, w, &found.wanted("workflow_run")).await? {
        push("workflowRuns", card);
    }
    Ok(Value::Object(out))
}

/// A workflow's title (workflows.py `title`): its file's `name`, or its own name where the file doesn't parse. Of
/// what makes a file not parse (workflow_graph.py `read`), this checks its size, its TOML, a step list kept as one
/// and its top-level fields; a file whose nodes or edges have errors but whose top is right still shows its `name`,
/// where Python shows the workflow's own name (none of the 23 live files, 3 Dec).
pub(crate) fn workflow_title(name: &str, text: &str) -> String {
    const MAX_BYTES: usize = 64 * 1024;
    let parsed = (text.len() <= MAX_BYTES).then(|| text.parse::<toml::Table>().ok()).flatten();
    let title = parsed.and_then(|d| {
        let graph =
            d.contains_key("node") || d.contains_key("edge") || !(d.contains_key("step") || d.contains_key("trigger"));
        let known = |k: &String| ["name", "on", "node", "edge", "run_as"].contains(&k.as_str());
        let run_as_ok = d.get("run_as").is_none_or(|r| {
            r.as_str().is_some_and(|r| {
                let r = r.strip_prefix('@').unwrap_or(r);
                let mut c = r.chars();
                c.next().is_some_and(|f| f.is_ascii_alphanumeric())
                    && r.len() <= 64
                    && c.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
            })
        });
        let on_ok = d.get("on").is_none_or(|o| o.is_bool());
        // parse() reads its trigger node: a graph with none doesn't parse
        let triggered = d.get("node").and_then(|n| n.as_array()).is_some_and(|ns| {
            ns.iter().any(|n| n.get("kind").and_then(|k| k.as_str()).is_some_and(|k| k.starts_with("trigger.")))
        });
        let name = d.get("name")?.as_str()?.trim();
        (graph && triggered && d.keys().all(known) && run_as_ok && on_ok && (1..=80).contains(&name.chars().count()))
            .then(|| name.to_string())
    });
    title.unwrap_or_else(|| name.to_string())
}

/// The workspace's workflows (convert.py `workflow_summaries`): title, on, an agent's draft waiting (on, and its
/// newest revision is neither the live one nor one turned down), and its last run.
async fn workflows(call: &Call, w: &Workspace, keys: &[String]) -> Result<Vec<Value>, ApiError> {
    if keys.is_empty() {
        return Ok(vec![]);
    }
    let rows = call
        .db
        .query(
            "SELECT w.id, w.name, w.text, w.enabled, w.revision, w.live_revision, w.rejected_revision, l.state, \
             l.started_at FROM workflows w LEFT JOIN LATERAL (SELECT state, started_at FROM workflow_runs \
             WHERE workflow_id = w.id ORDER BY id DESC LIMIT 1) l ON true WHERE w.id = ANY($1) AND w.workspace_id = $2 ORDER BY w.id",
            &[&numbers(keys), &w.id],
        )
        .await?;
    let mut out = vec![];
    for r in rows {
        let (id, name, text, enabled): (i64, String, String, i32) = (r.get(0), r.get(1), r.get(2), r.get(3));
        let (revision, live, rejected): (i64, Option<i64>, Option<i64>) = (r.get(4), r.get(5), r.get(6));
        let (last, last_at): (Option<String>, Option<f64>) = (r.get(7), r.get(8));
        let mut s = json!({"id": format!("flow_{id}"), "name": name, "title": workflow_title(&name, &text)});
        if enabled != 0 {
            s["on"] = true.into();
        }
        if enabled != 0 && live.is_some() && Some(revision) != live && Some(revision) != rejected {
            s["draft"] = true.into();
        }
        if let Some(state) = last.filter(|l| !l.is_empty()) {
            s["lastRun"] = enum_word("pointman.v1.WorkflowRun.State", "STATE_", Some(&state))
                .unwrap_or_else(|| "STATE_UNSPECIFIED".into())
                .into();
            if let Some(t) = last_at {
                s["lastRunAt"] = stamp_ns(t).into();
            }
        }
        out.push(s);
    }
    Ok(out)
}

/// The workspace's workflow runs (convert.py `workflow_summaries`): their workflow, its title, state and last move.
async fn workflow_runs(call: &Call, w: &Workspace, keys: &[String]) -> Result<Vec<Value>, ApiError> {
    if keys.is_empty() {
        return Ok(vec![]);
    }
    let rows = call
        .db
        .query(
            "SELECT r.id, r.workflow_id, r.state, r.updated_at, w.name, w.text FROM workflow_runs r \
             JOIN workflows w ON w.id = r.workflow_id WHERE r.id = ANY($1) AND w.workspace_id = $2 ORDER BY r.id",
            &[&numbers(keys), &w.id],
        )
        .await?;
    let mut out = vec![];
    for r in rows {
        let (id, flow, state, at, name, text): (i64, i64, String, f64, String, String) =
            (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4), r.get(5));
        let mut s = json!({"id": format!("flowrun_{id}"), "workflow": {"id": format!("flow_{flow}")},
                           "title": workflow_title(&name, &text), "at": stamp_ns(at)});
        if let Some(st) = enum_word("pointman.v1.WorkflowRun.State", "STATE_", Some(&state)) {
            s["state"] = st.into();
        }
        out.push(s);
    }
    Ok(out)
}

/// Milestones and sprints of the workspace (refkinds.py `load`, convert.py `_milestone` and `_sprint`), with their
/// days.
async fn planned(call: &Call, w: &Workspace, kind: &str, keys: &[String]) -> Result<Vec<Value>, ApiError> {
    let sql = if kind == "milestone" {
        "SELECT id, title, project_id, target, deadline FROM milestones WHERE id = ANY($1) AND workspace_id = $2 \
         ORDER BY id::text"
    } else {
        "SELECT id, name, NULL::bigint, start, finish FROM sprints WHERE id = ANY($1) AND workspace_id = $2 \
         ORDER BY id::text"
    };
    let mut out = vec![];
    for r in call.db.query(sql, &[&numbers(keys), &w.id]).await? {
        let (id, title, project): (i64, String, Option<i64>) = (r.get(0), r.get(1), r.get(2));
        let mut s = match project {
            Some(p) => json!({"id": format!("ms_{id}"), "title": title, "project": {"id": format!("project_{p}")}}),
            None => json!({"id": format!("sprint_{id}"), "name": title}),
        };
        let fields = if kind == "milestone" { ["target", "deadline"] } else { ["start", "finish"] };
        for (i, f) in fields.into_iter().enumerate() {
            let Some(text) = r.get::<_, Option<String>>(3 + i).filter(|t| !t.is_empty()) else { continue };
            let Some((y, m, d)) = crate::day(&text) else {
                return Err(ApiError::to_python("a day fromisoformat reads"));
            };
            s[f] = json!({"year": y, "month": m, "day": d});
        }
        out.push(s);
    }
    Ok(out)
}

/// Machines of the workspace by name (refkinds.py `load` "machine", convert.py `_machine`): online when its node was
/// heard in the last 120 s (needs.OFFLINE), as a node on the stream always is (its heartbeat comes every 30 s).
async fn machines(call: &Call, w: &Workspace, keys: &[String]) -> Result<Vec<Value>, ApiError> {
    let rows = call
        .db
        .query(
            "SELECT m.id, m.name, COALESCE(
                (SELECT w.workspace_id FROM node_machines n JOIN tokens t ON t.id = n.token_id
                 JOIN workspace_members w ON w.member_id = t.member_id WHERE n.machine_id = m.id
                 ORDER BY n.bound_at, w.workspace_id LIMIT 1),
                (SELECT w.workspace_id FROM machine_keys k2 JOIN tokens t ON t.name = k2.token_name
                 JOIN workspace_members w ON w.member_id = t.member_id WHERE k2.machine_id = m.id
                 ORDER BY w.workspace_id LIMIT 1), 1) AS workspace_id,
                k.public_key, k.approved_key, k.token_name, k.approved_token_name,
                (SELECT MAX(a.last_seen) FROM node_machines n JOIN tokens t ON t.id = n.token_id
                 JOIN agents a ON a.name = t.name WHERE n.machine_id = m.id) AS last_seen,
                (SELECT MAX(s.updated_at) FROM needs_sources s WHERE s.prefix = m.name) AS reported_at,
                k.machine_id IS NOT NULL OR EXISTS (SELECT 1 FROM node_machines n WHERE n.machine_id = m.id) AS listed
             FROM machines m LEFT JOIN machine_keys k ON k.machine_id = m.id
             WHERE m.name = ANY($1) ORDER BY m.name COLLATE \"C\"",
            &[&keys],
        )
        .await?;
    let since = crate::now() - 120.0;
    let mut out = vec![];
    for r in rows {
        let (id, name, ws): (i64, String, i64) = (r.get(0), r.get(1), r.get(2));
        let (public, approved, token, approved_token): (
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
        ) = (r.get(3), r.get(4), r.get(5), r.get(6));
        let (last_seen, reported, listed): (Option<f64>, Option<f64>, bool) = (r.get(7), r.get(8), r.get(9));
        if !listed || ws != w.id {
            continue;
        }
        let online = [last_seen, reported].iter().any(|t| t.is_some_and(|t| t > since));
        let mut s = json!({"id": format!("machine_{id}"), "name": name, "online": online});
        if public.is_some() {
            // vault.key_status: approved, pending (never approved) or changed (a new key, or another token)
            let status = match &approved {
                None => "pending",
                Some(a)
                    if Some(a) == public.as_ref()
                        && approved_token.as_ref().is_none_or(|t| Some(t) == token.as_ref()) =>
                {
                    "approved"
                }
                Some(_) => "changed",
            };
            if let Some(state) = enum_word("pointman.v1.Machine.State", "STATE_", Some(status)) {
                s["state"] = state.into();
            }
        }
        if let Some(t) = last_seen {
            s["lastSeenAt"] = stamp_ns(t).into();
        }
        out.push(s);
    }
    Ok(out)
}

/// The workspace's items by number, whatever their ref's kind (convert.py `linked`'s items): each in its level's
/// list, as (that list, its card).
async fn items(call: &Call, w: &Workspace, keys: &[String]) -> Result<Vec<(&'static str, Value)>, ApiError> {
    let ids = numbers(keys);
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let rows = call
        .db
        .query(
            "SELECT id, level, kind, ref, title, state, category, archived_at FROM items \
             WHERE id = ANY($1) AND workspace_id = $2 ORDER BY id",
            &[&ids, &w.id],
        )
        .await?;
    let mut out = vec![];
    for r in rows {
        let (id, level, kind, rf, title, state, category, archived): (
            i64,
            String,
            String,
            Option<String>,
            String,
            String,
            String,
            Option<f64>,
        ) = (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4), r.get(5), r.get(6), r.get(7));
        let Some(category) = enum_word("pointman.v1.Category", "CATEGORY_", Some(&category)) else {
            return Err(ApiError::to_python("item category")); // Python's Category.Value refuses it
        };
        let state = json!({"kind": kind, "name": state, "category": category});
        let rf = rf.unwrap_or_default();
        out.push(match level.as_str() {
            "task" => ("tasks", json!({"id": format!("task_{id}"), "ref": rf, "title": title, "state": state})),
            "epic" => ("epics", json!({"id": format!("epic_{id}"), "ref": rf, "title": title, "state": state})),
            "project" => (
                "projects",
                json!({"id": format!("project_{id}"), "key": rf, "title": title, "archived": archived.is_some()}),
            ),
            "initiative" => {
                ("initiatives", json!({"id": format!("init_{id}"), "ref": rf, "title": title, "state": state}))
            }
            _ => continue,
        });
    }
    Ok(out)
}

/// Agents' runs whose channel the reader reads (refkinds.py "run", convert.py `_run`).
async fn runs(call: &Call, w: &Workspace, keys: &[String]) -> Result<Vec<Value>, ApiError> {
    let ids = numbers(keys);
    let rows = call
        .db
        .query(
            "SELECT r.id, r.member_id, r.status, r.activity, r.started_at, r.finished_at FROM agent_runs r \
             JOIN channels ch ON ch.id = r.channel_id WHERE r.id = ANY($1) AND ch.workspace_id = $2 \
             AND (ch.kind = 'channel' OR EXISTS (SELECT 1 FROM channel_members cm \
                  WHERE cm.channel_id = ch.id AND cm.member_id = $3)) ORDER BY r.id::text",
            &[&ids, &w.id, &call.p.member_id],
        )
        .await?;
    let mut out = vec![];
    for r in rows {
        let (id, member, status, activity, started, finished): (i64, i64, String, Option<String>, f64, Option<f64>) =
            (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4), r.get(5));
        let mut s = json!({"id": format!("run_{id}"), "agent": {"id": format!("mem_{member}")},
                           "state": enum_word("pointman.v1.Run.State", "STATE_", Some(&status)),
                           "startedAt": stamp_ns(started)});
        if let Some(a) = activity.filter(|a| !a.is_empty()) {
            s["activity"] = a.into();
        }
        if let Some(t) = finished {
            s["finishedAt"] = stamp_ns(t).into();
        }
        out.push(s);
    }
    Ok(out)
}

/// Calls whose channel the reader reads (refkinds.py "call", convert.py `_call`).
async fn calls(call: &Call, w: &Workspace, keys: &[String]) -> Result<Vec<Value>, ApiError> {
    let ids = numbers(keys);
    let rows = call
        .db
        .query(
            "SELECT k.id, k.state, k.end_reason, k.started_at, k.ended_at FROM calls k \
             JOIN channels ch ON ch.id = k.channel_id WHERE k.id = ANY($1) AND k.workspace_id = $2 \
             AND (ch.kind = 'channel' OR EXISTS (SELECT 1 FROM channel_members cm \
                  WHERE cm.channel_id = ch.id AND cm.member_id = $3)) ORDER BY k.id::text",
            &[&ids, &w.id, &call.p.member_id],
        )
        .await?;
    let mut out = vec![];
    for r in rows {
        let (id, state, reason, started, ended): (i64, String, Option<String>, f64, Option<f64>) =
            (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4));
        let who = if state != "ended" {
            "SELECT member_id FROM call_members WHERE call_id = $1 ORDER BY joined_at"
        } else {
            "SELECT member_id FROM call_joined WHERE call_id = $1 ORDER BY id"
        };
        let members: Vec<Value> = call
            .db
            .query(who, &[&id])
            .await?
            .iter()
            .map(|m| json!({"id": format!("mem_{}", m.get::<_, i64>(0))}))
            .collect();
        let mut s = json!({"id": format!("call_{id}"), "members": members, "startedAt": stamp_ns(started),
                           "state": enum_word("pointman.v1.Call.State", "STATE_", Some(&state))});
        if let Some(why) = reason.filter(|r| !r.is_empty()) {
            s["endReason"] = enum_word("pointman.v1.Call.EndReason", "END_REASON_", Some(&why)).into();
        }
        if let Some(t) = ended {
            s["endedAt"] = stamp_ns(t).into();
        }
        out.push(s);
    }
    Ok(out)
}

/// Jobs a listing shows (refkinds.py "job" and `sees`, convert.py `_job`).
async fn jobs(call: &Call, w: &Workspace, keys: &[String]) -> Result<Vec<Value>, ApiError> {
    let ids = numbers(keys);
    let sql = format!(
        "SELECT id, kind, status, progress, message, (SELECT name FROM machines WHERE id = requests.machine_id), \
         updated_at FROM requests WHERE id = ANY($1) AND workspace_id = $2 AND {} ORDER BY id::text",
        crate::jobs::SHOWN
    );
    let mut out = vec![];
    for r in call.db.query(&sql, &[&ids, &w.id]).await? {
        let (id, kind, status, progress, message, machine, at): (
            i64,
            String,
            String,
            Option<f64>,
            Option<String>,
            Option<String>,
            f64,
        ) = (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4), r.get(5), r.get(6));
        let mut s = json!({"id": format!("job_{id}"), "kind": kind, "updatedAt": stamp_ns(at),
                           "state": enum_word("pointman.v1.Job.State", "STATE_", Some(&status))});
        if let Some(p) = progress {
            s["progress"] = p.into();
        }
        if let Some(m) = message.filter(|m| !m.is_empty()) {
            s["message"] = m.into();
        }
        if let Some(m) = machine.filter(|m| !m.is_empty()) {
            s["machine"] = json!({"name": m});
        }
        out.push(s);
    }
    Ok(out)
}

/// The reader's own approval cards (refkinds.py "approval", convert.py `_approval`), in their state as of now.
async fn approvals(call: &Call, w: &Workspace, keys: &[String]) -> Result<Vec<Value>, ApiError> {
    let ids = numbers(keys);
    let rows = call
        .db
        .query(
            "SELECT id, person_id, kind, summary, state, expires_at, ends_at FROM approvals \
             WHERE id = ANY($1) AND workspace_id = $2 AND person_id = $3 ORDER BY id::text",
            &[&ids, &w.id, &call.p.member_id],
        )
        .await?;
    let now = crate::now();
    Ok(rows
        .iter()
        .map(|r| {
            let (id, person, kind, summary, state, expires, ends): (
                i64,
                i64,
                String,
                String,
                String,
                f64,
                Option<f64>,
            ) = (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4), r.get(5), r.get(6));
            let state = match state.as_str() {
                "pending" if expires > 0.0 && expires < now => "expired".to_string(),
                "approved" if ends.is_some_and(|e| e > 0.0 && e < now) => "done".to_string(),
                _ => state,
            };
            json!({"id": format!("apr_{id}"), "kind": enum_word("pointman.v1.Approval.Kind", "KIND_", Some(&kind)),
                   "state": enum_word("pointman.v1.Approval.State", "STATE_", Some(&state)), "summary": summary,
                   "person": {"id": format!("mem_{person}")}, "expiresAt": stamp_ns(expires)})
        })
        .collect())
}

/// The workspace's vault items by name, not revoked (refkinds.py "secret", convert.py `_secret`).
async fn secrets(call: &Call, w: &Workspace, keys: &[String]) -> Result<Vec<Value>, ApiError> {
    let rows = call
        .db
        .query(
            "SELECT i.id, i.name, (i.created_by = $3 OR i.id IN (SELECT item_id FROM vault_access WHERE member_id = $3)), \
                    c.version, c.status, c.expires_at FROM vault_items i \
             LEFT JOIN LATERAL (SELECT s.version, s.status, s.expires_at FROM secrets s WHERE s.item_id = i.id \
                                ORDER BY (s.status = 'ready') DESC, s.version DESC LIMIT 1) c ON true \
             WHERE i.workspace_id = $1 AND i.name = ANY($2) AND i.revoked_at IS NULL ORDER BY i.name COLLATE \"C\"",
            &[&w.id, &keys, &call.p.member_id],
        )
        .await?;
    let now = crate::now();
    Ok(rows
        .iter()
        .map(|r| {
            let (id, name, shared, version, status, expires): (
                i64,
                String,
                bool,
                Option<i64>,
                Option<String>,
                Option<f64>,
            ) = (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4), r.get(5));
            let mut s = json!({"id": format!("secret_{id}"), "name": name, "shared": shared,
                               "status": enum_word("pointman.v1.SecretVersion.Status", "STATUS_", status.as_deref()),
                               "expired": expires.is_some_and(|e| e > 0.0 && e < now)});
            if let Some(v) = version {
                s["version"] = v.into();
            }
            s
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_previews_words_as_python_cuts_them() {
        assert_eq!(preview("**Too** _blue_?\nyes"), "Too blue? yes");
        let long = "é".repeat(150);
        assert_eq!(preview(&long).chars().count(), 140);
        assert!(preview(&long).ends_with('…'));
    }

    #[test]
    fn durations_as_protobuf_writes_them() {
        assert_eq!(duration(1.5), "1.500s");
        assert_eq!(duration(3.0), "3s");
        assert_eq!(duration(0.000_001), "0.000001s");
    }

    #[test]
    fn a_job_names_its_requester_and_machine_and_holds_itself() {
        let job = json!({"id": "job_5", "kind": "publish", "machine": {"name": "studio"},
                         "requestedBy": {"id": "mem_3"},
                         "params": {"publish": {"channel": {"id": "ch_9"}, "job": {"id": "job_4"}}}});
        let mut found = Found::default();
        walk(&job, pointman_types::pool().message_index("pointman.v1.Job").unwrap(), &mut found);
        assert_eq!(found.wanted("member"), ["mem_3"]);
        assert_eq!(found.wanted("machine"), ["studio"]);
        assert_eq!(found.wanted("channel"), ["ch_9"]);
        assert_eq!(found.wanted("job"), ["job_4"]); // job_5 is held whole
        assert_eq!(found.python_only(), None);
    }

    #[test]
    fn a_command_card_naming_its_sign_in_is_pythons() {
        let answer = json!({"extension": {"id": "linear"}, "state": "STATE_RUNNING", "signIn": {"id": "sgn_4"}});
        let mut found = Found::default();
        walk(&answer, pointman_types::pool().message_index("pointman.v1.ExtensionAnswer").unwrap(), &mut found);
        assert_eq!(found.wanted("sign_in"), ["sgn_4"]);
        assert_eq!(found.python_only(), Some("sign_in"));
    }
}
