//! What a command from the .proto files prints for people (TYPES-8; shipwright, 5918 [19887]): core's answer as
//! text, from its response message alone, as core's MCP tools give it to agents (src/messageboard/typed/text.py, whose
//! docstring has the rules; typesmcp, 5918 [19966]): a reference as Linked's summary of it, else its name and id
//! (`@scene (mem_7)`; TYPES-20), an item as `field: value` lines, a list of flat items as a table, enums as the words
//! inputs take, a block as its id and words. The differences are the paging line, `more: --after <next>`, and an empty
//! list, `Nothing to list.` A test holds the rest equal to proto/tools/text.py over sample answers.

use std::collections::HashMap;

use anyhow::{Context, Result};
use base64::Engine;
use buffa_descriptor::{DescriptorPool, FieldDescriptor, FieldKind, MessageDescriptor, ScalarType, SingularKind};
use serde_json::Value;

use super::doors::snake;
use crate::types;

const INDENT: &str = "  ";

/// The answer `out` (standard JSON) to a call whose response message is `response`, as text: its fields but `linked`
/// and `page`, then where the next page starts (`--after <next>`).
pub fn readable(response: &str, out: &Value) -> Result<String> {
    let text = view(response, out, &|next| format!("more: --after {next}"))?;
    Ok(if text == "None." { "Nothing to list.".into() } else { text })
}

/// The answer as text, its paging line as `more` says it (the CLI's `--after <next>`, the MCP tools' `after=<next>`).
fn view(response: &str, out: &Value, more: &dyn Fn(&str) -> String) -> Result<String> {
    let pool = types::pool();
    let msg = pool.message_by_name(response).with_context(|| format!("no {response} in the API's descriptors"))?;
    let has = |name: &str| msg.field_by_name(name).is_some();
    let p = Printer { pool, names: if has("linked") { names(&out["linked"]) } else { HashMap::new() } };
    let mut lines = match p.unwrapped(msg, out) {
        // the one resource (a post) or list (posts) it answers: no header for it
        Some((f, m)) => {
            let v = &out[f.json_name()];
            if is_list(f) {
                p.listing(m, v.as_array().map(Vec::as_slice).unwrap_or(&[]))
            } else {
                p.item(m, v, 0, &[])
            }
        }
        None => p.item(msg, out, 0, &["linked", "page"]),
    };
    if has("page") {
        if let Some(next) = out["page"]["next"].as_str().filter(|n| !n.is_empty()) {
            lines.push(more(next));
        }
    }
    if lines.is_empty() {
        // nothing in it: an empty list, or a call that answers with nothing
        let list = msg.fields().iter().any(|f| f.name() != "linked" && is_list(f));
        return Ok(if list { "None." } else { "Done." }.to_string());
    }
    Ok(lines.join("\n"))
}

/// One part of an answer with pictures: its words (none when there are none) and its pictures, as (media type, base64).
pub type Part = (Option<String>, Vec<(String, String)>);

/// The words and pictures of an MCP tool's answer: its text, with each picture (a `media` field, options.proto) left
/// out of the words and sent right after the words of the message that holds it (TYPES-14, node_tools.rs). An answer
/// shown as its one list's items (LookResponse's `shown`) goes item by item, each item's `field: value` lines and then
/// its pictures; any other, its text and then its pictures.
pub fn with_pictures(response: &str, out: &Value) -> Result<Vec<Part>> {
    let pool = types::pool();
    let msg = pool.message_by_name(response).with_context(|| format!("no {response} in the API's descriptors"))?;
    let mcp = |next: &str| format!("more: after={next}");
    if !has_media(pool, msg, &mut vec![]) {
        return Ok(vec![(Some(view(response, out, &mcp)?), vec![])]);
    }
    let names = if msg.field_by_name("linked").is_some() { names(&out["linked"]) } else { HashMap::new() };
    let p = Printer { pool, names };
    if let Some((f, m)) = p.unwrapped(msg, out).filter(|(f, _)| is_list(f)) {
        let items = out[f.json_name()].as_array().cloned().unwrap_or_default();
        return Ok(items
            .iter()
            .map(|x| {
                let words = p.item(m, &without_media(pool, m, x), 0, &[]).join("\n");
                (Some(words).filter(|w| !w.is_empty()), pictures(pool, m, x))
            })
            .collect());
    }
    Ok(vec![(Some(view(response, &without_media(pool, msg, out), &mcp)?), pictures(pool, msg, out))])
}

/// A field's media type, when it's a picture (`(pointman.v1.media) = "image/jpeg"`).
fn media(f: &FieldDescriptor) -> Option<String> {
    use buffa::ExtensionSet;
    f.options().and_then(|o| o.extension(&types::pointman::v1::__buffa::ext::MEDIA)).filter(|m| !m.is_empty())
}

/// Whether a message holds a picture, itself or in a message it holds.
fn has_media(pool: &DescriptorPool, m: &MessageDescriptor, seen: &mut Vec<String>) -> bool {
    if seen.iter().any(|s| s == m.full_name()) {
        return false;
    }
    seen.push(m.full_name().to_string());
    m.fields().iter().any(|f| media(f).is_some() || message_of(pool, f).is_some_and(|i| has_media(pool, i, seen)))
}

/// `v` without its pictures, at any depth.
fn without_media(pool: &DescriptorPool, m: &MessageDescriptor, v: &Value) -> Value {
    let mut v = v.clone();
    if let Value::Object(o) = &mut v {
        for f in m.fields() {
            if media(f).is_some() {
                o.remove(f.json_name());
            } else if let (Some(inner), Some(at)) = (message_of(pool, f), o.get_mut(f.json_name())) {
                let kept = match &*at {
                    Value::Array(items) => items.iter().map(|x| without_media(pool, inner, x)).collect(),
                    one => without_media(pool, inner, one),
                };
                *at = kept;
            }
        }
    }
    v
}

/// `v`'s pictures, in its fields' order and at any depth: (media type, base64 as the standard JSON has it).
fn pictures(pool: &DescriptorPool, m: &MessageDescriptor, v: &Value) -> Vec<(String, String)> {
    let mut out = vec![];
    for f in m.fields() {
        let at = &v[f.json_name()];
        if let Some(kind) = media(f) {
            let each = if let Value::Array(items) = at { items.clone() } else { vec![at.clone()] };
            out.extend(each.into_iter().filter_map(|b| b.as_str().map(|b| (kind.clone(), b.to_string()))));
        } else if let Some(inner) = message_of(pool, f) {
            let each = if let Value::Array(items) = at { items.clone() } else { vec![at.clone()] };
            for x in each.iter().filter(|x| x.is_object()) {
                out.extend(pictures(pool, inner, x));
            }
        }
    }
    out
}

/// Whether a field is in the item: a list (a map too) with something in it, else whatever standard JSON gives,
/// which leaves out what's unset.
fn present(v: &Value, f: &FieldDescriptor) -> bool {
    match &v[f.json_name()] {
        Value::Null => false,
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) if matches!(f.kind(), FieldKind::Map { .. }) => !o.is_empty(),
        _ => true,
    }
}

/// A repeated field, not a map.
fn is_list(f: &FieldDescriptor) -> bool {
    matches!(f.kind(), FieldKind::List(_))
}

/// The message a field holds, one or a list of.
fn message_of<'a>(pool: &'a DescriptorPool, f: &FieldDescriptor) -> Option<&'a MessageDescriptor> {
    match f.kind() {
        FieldKind::Singular(SingularKind::Message(i)) | FieldKind::List(SingularKind::Message(i)) => {
            Some(pool.message(i))
        }
        _ => None,
    }
}

/// A reference (TYPES-20): one kind's Ref, its `id` and, for a kind with a name, its `name`.
fn is_ref(m: &MessageDescriptor) -> bool {
    short(m.full_name()).ends_with("Ref") && m.fields().first().is_some_and(|f| f.name() == "id")
}

/// A ref's members (ObjectRef: one kind's Ref, or a link), not the oneof proto3 makes for each `optional` field.
fn ref_members(m: &MessageDescriptor) -> Vec<&FieldDescriptor> {
    m.oneofs()
        .iter()
        .filter(|o| !o.is_synthetic())
        .flat_map(|o| o.field_indices().iter().map(|&i| &m.fields()[usize::from(i)]))
        .collect()
}

/// Its short name: Task for pointman.v1.Task, Priority for pointman.v1.Task.Priority.
fn short(full: &str) -> &str {
    full.rsplit('.').next().unwrap_or(full)
}

/// Each linked id's text, as it's shown: what it is, then its id.
fn names(linked: &Value) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let each = |kind: &str| linked[kind].as_array().cloned().unwrap_or_default();
    let id = |v: &Value| v["id"].as_str().unwrap_or("").to_string();
    let s = |v: &Value, k: &str| v[k].as_str().unwrap_or("").to_string();
    for m in each("members") {
        out.insert(id(&m), format!("@{} ({})", s(&m, "handle"), id(&m)));
    }
    // a channel's name in quotes, since names repeat; a DM is named by its members, so it's just a DM
    for c in each("channels") {
        if c["kind"] == "KIND_DM" {
            out.insert(id(&c), format!("a DM ({})", id(&c)));
        } else if !s(&c, "name").is_empty() {
            let name = s(&c, "name").split_whitespace().collect::<Vec<_>>().join(" ");
            out.insert(id(&c), format!("“{name}” ({})", id(&c)));
        }
    }
    for f in each("files") {
        out.insert(id(&f), format!("{} ({})", s(&f, "name"), id(&f)));
    }
    for p in each("projects") {
        out.insert(id(&p), format!("{} ({})", s(&p, "key"), id(&p)));
    }
    for x in each("epics").into_iter().chain(each("tasks")) {
        let state = s(&x["state"], "name");
        let state = if state.is_empty() { String::new() } else { format!(" · {state}") };
        out.insert(id(&x), format!("{} “{}”{state} ({})", s(&x, "ref"), s(&x, "title"), id(&x)));
    }
    out
}

/// JSON as Python's `json.dumps(…, ensure_ascii=False, separators=(",", ":"))` writes it.
fn compact(v: &Value) -> String {
    serde_json::to_string(v).unwrap_or_default()
}

struct Printer<'a> {
    pool: &'a DescriptorPool,
    names: HashMap<String, String>,
}

impl<'a> Printer<'a> {
    /// The one field an answer's text is (a post, or a list of posts), with no header for it: its only field set but
    /// `linked` and `page`, when that's a message not shown as one value.
    fn unwrapped<'m>(
        &self,
        msg: &'m MessageDescriptor,
        out: &Value,
    ) -> Option<(&'m FieldDescriptor, &'a MessageDescriptor)> {
        let shown: Vec<&FieldDescriptor> =
            msg.fields().iter().filter(|f| !["linked", "page"].contains(&f.name()) && present(out, f)).collect();
        match shown[..] {
            [f] => message_of(self.pool, f).filter(|m| !self.special(m)).map(|m| (f, m)),
            _ => None,
        }
    }

    /// A message shown as one value: a reference, a link to any object, a time, a date, any of Google's.
    fn special(&self, m: &MessageDescriptor) -> bool {
        is_ref(m)
            || (short(m.full_name()).ends_with("Ref") && !ref_members(m).is_empty())
            || m.full_name().starts_with("google.")
    }

    /// A message whose every field is one value, none of them Markdown: a list of them is a table.
    fn flat(&self, m: &MessageDescriptor) -> bool {
        m.fields().len() <= 6
            && m.fields().iter().all(|f| match message_of(self.pool, f) {
                None => !matches!(f.kind(), FieldKind::Map { .. }) && !markdown(f),
                Some(inner) => !matches!(f.kind(), FieldKind::Map { .. }) && self.special(inner),
            })
    }

    /// A list: a table when its items are flat, else each item, a blank line between.
    fn listing(&self, m: &MessageDescriptor, items: &[Value]) -> Vec<String> {
        if items.is_empty() {
            return vec![];
        }
        if self.flat(m) {
            let cols: Vec<&FieldDescriptor> =
                m.fields().iter().filter(|f| items.iter().any(|x| present(x, f))).collect();
            let mut out = vec![
                format!("| {} |", cols.iter().map(|f| f.name()).collect::<Vec<_>>().join(" | ")),
                format!("|{}", "---|".repeat(cols.len())),
            ];
            for x in items {
                let cells: Vec<String> = cols
                    .iter()
                    .map(|f| {
                        if present(x, f) {
                            self.one_line(x, f, f.name() == "id").replace('|', "\\|")
                        } else {
                            String::new()
                        }
                    })
                    .collect();
                out.push(format!("| {} |", cells.join(" | ")));
            }
            return out;
        }
        let mut out = vec![];
        for (i, x) in items.iter().enumerate() {
            if i > 0 {
                out.push(String::new());
            }
            out.extend(self.item(m, x, 0, &[]));
        }
        out
    }

    /// An item's `field: value` lines at `depth`: a message it holds indented under its name, each of a list's
    /// messages starting `- `, a value of several lines under its name.
    fn item(&self, m: &MessageDescriptor, v: &Value, depth: usize, skip: &[&str]) -> Vec<String> {
        if m.full_name() == "pointman.v1.Block" {
            return self.block(v, depth);
        }
        let pad = INDENT.repeat(depth);
        let mut out = vec![];
        for f in m.fields().iter().filter(|f| !skip.contains(&f.name()) && present(v, f)) {
            let at = &v[f.json_name()];
            let inner = message_of(self.pool, f).filter(|i| !self.special(i));
            match f.kind() {
                FieldKind::Map { .. } => out.push(format!("{pad}{}: {}", f.name(), compact(at))),
                FieldKind::List(_) if inner.is_some() => {
                    out.push(format!("{pad}{}:", f.name()));
                    for x in at.as_array().map(Vec::as_slice).unwrap_or(&[]) {
                        let lines = self.item(inner.expect("a message"), x, depth + 2, &[]);
                        if let Some((first, rest)) = lines.split_first() {
                            out.push(format!("{}- {}", INDENT.repeat(depth + 1), first.trim_start()));
                            out.extend(rest.iter().cloned());
                        }
                    }
                }
                FieldKind::Singular(_) if inner.is_some() => {
                    out.push(format!("{pad}{}:", f.name()));
                    out.extend(self.item(inner.expect("a message"), at, depth + 1, &[]));
                }
                _ => {
                    let text = self.one_line(v, f, f.name() == "id");
                    if text.contains('\n') {
                        out.push(format!("{pad}{}:", f.name()));
                        let under = INDENT.repeat(depth + 1);
                        out.extend(text.split('\n').map(|l| {
                            if l.is_empty() {
                                String::new()
                            } else {
                                format!("{under}{l}")
                            }
                        }));
                    } else {
                        out.push(format!("{pad}{}: {text}", f.name()));
                    }
                }
            }
        }
        out
    }

    /// A post's block: its id and words (a text block; a heading's starting `#`), or its family as compact JSON.
    fn block(&self, b: &Value, depth: usize) -> Vec<String> {
        let pad = INDENT.repeat(depth);
        let head = b["id"].as_str().filter(|id| !id.is_empty()).map(|id| format!("[{id}]")).unwrap_or_default();
        let block = self.pool.message_by_name("pointman.v1.Block").expect("Block");
        let family = ref_members(block).into_iter().map(|f| f.json_name()).find(|k| !b[*k].is_null());
        match family {
            Some("text") => {
                let t = &b["text"];
                let level = t["heading"]["level"].as_i64().unwrap_or(0).max(1) as usize;
                let heading = if t["heading"].is_null() { String::new() } else { format!("{} ", "#".repeat(level)) };
                let words = format!("{heading}{}", t["markdown"].as_str().unwrap_or(""));
                let mut lines = words.split('\n');
                let first = format!("{pad}{head} {}", lines.next().unwrap_or("")).trim_end().to_string();
                std::iter::once(first)
                    .chain(lines.map(|l| if l.is_empty() { String::new() } else { format!("{pad}{l}") }))
                    .collect()
            }
            None => vec![format!("{pad}{head}").trim_end().to_string()],
            Some(k) => {
                let name = ref_members(block).into_iter().find(|f| f.json_name() == k).map(|f| f.name()).unwrap_or(k);
                vec![format!("{pad}{head} {name}: {}", compact(&b[k])).trim().to_string()]
            }
        }
    }

    /// A field's value as text: each of a list's, joined by ", ".
    fn one_line(&self, v: &Value, f: &FieldDescriptor, own_id: bool) -> String {
        let at = &v[f.json_name()];
        match (f.kind(), at) {
            (FieldKind::List(k), Value::Array(items)) => {
                items.iter().map(|x| self.value(k, x, false)).collect::<Vec<_>>().join(", ")
            }
            (FieldKind::Singular(k), _) => self.value(k, at, own_id),
            _ => compact(at),
        }
    }

    /// One value: a reference as Linked's summary of it (`“Planning” (ch_2800)`, `a DM (ch_30210)`), else its name and
    /// id (`@scene (mem_7)`, `MB-12 (task_412)`), else its id; a link to any object as its member's; a date as YYYY-MM-DD, a time or duration
    /// as its JSON, an enum as the word inputs take, a number as the shortest that reads back.
    fn value(&self, k: SingularKind, v: &Value, own_id: bool) -> String {
        match k {
            SingularKind::Message(i) => {
                let m = self.pool.message(i);
                if is_ref(m) {
                    let id = v["id"].as_str().unwrap_or("").to_string();
                    if own_id {
                        return id;
                    }
                    if let Some(linked) = self.names.get(&id) {
                        return linked.clone();
                    }
                    let name = v["name"].as_str().unwrap_or("");
                    let mark = if short(m.full_name()) == "MemberRef" { "@" } else { "" };
                    return match (name, id.as_str()) {
                        ("", _) => id,
                        (name, "") => format!("{mark}{name}"),
                        (name, id) => format!("{mark}{name} ({id})"),
                    };
                }
                if short(m.full_name()).ends_with("Ref") && !ref_members(m).is_empty() {
                    return ref_members(m)
                        .into_iter()
                        .find(|g| !v[g.json_name()].is_null())
                        .map(|g| match g.kind() {
                            FieldKind::Singular(gk) => self.value(gk, &v[g.json_name()], false),
                            _ => compact(&v[g.json_name()]),
                        })
                        .unwrap_or_default();
                }
                match m.full_name() {
                    "google.type.Date" => format!(
                        "{:04}-{:02}-{:02}",
                        v["year"].as_i64().unwrap_or(0),
                        v["month"].as_i64().unwrap_or(0),
                        v["day"].as_i64().unwrap_or(0)
                    ),
                    "google.protobuf.Timestamp" | "google.protobuf.Duration" => plain(v),
                    _ => compact(v),
                }
            }
            SingularKind::Enum(i) => {
                let e = self.pool.enumeration(i);
                let prefix = format!("{}_", snake(short(e.full_name())).to_uppercase());
                let name = plain(v);
                name.strip_prefix(&prefix).unwrap_or(&name).to_lowercase()
            }
            SingularKind::Scalar(ScalarType::Bool) => if v == &Value::Bool(true) { "true" } else { "false" }.into(),
            SingularKind::Scalar(ScalarType::Double | ScalarType::Float) => number(v),
            SingularKind::Scalar(ScalarType::Bytes) => {
                let n = base64::engine::general_purpose::STANDARD.decode(plain(v)).map(|b| b.len()).unwrap_or(0);
                format!("({n} bytes)")
            }
            SingularKind::Scalar(_) => plain(v),
        }
    }
}

/// Text as it is, anything else as its JSON.
fn plain(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        v => compact(v),
    }
}

/// A float as Python prints it: a whole one with no point (3), else the shortest digits that read back.
fn number(v: &Value) -> String {
    let Some(x) = v.as_f64() else { return plain(v) };
    if x.fract() == 0.0 && x.abs() < 9_007_199_254_740_992.0 {
        format!("{}", x as i64)
    } else {
        format!("{x}")
    }
}

/// Whether a field's words are Markdown (`(pointman.v1.text) = TEXT_KIND_MARKDOWN`).
fn markdown(f: &FieldDescriptor) -> bool {
    use buffa::ExtensionSet;
    f.options().and_then(|o| o.extension(&types::pointman::v1::__buffa::ext::TEXT)) == Some(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Sample answers, each as core's text.py and this print it: the same, but for the paging line, which both
    /// give as the CLI's.
    fn samples() -> Vec<(&'static str, Value)> {
        vec![
            (
                "pointman.v1.ListTasksResponse",
                json!({
                    "tasks": [
                        {"id": "task_12", "ref": "MB-12", "project": {"id": "project_3"},
                         "work": {"title": "Voice picker", "body": "Line one.\n\nLine two.",
                                  "state": {"kind": "in_review", "name": "In review"}, "owner": {"id": "mem_7"},
                                  "doneWhen": ["it rings", "it answers"]}},
                        {"id": "task_13", "ref": "MB-13", "work": {"title": "Calls"}}
                    ],
                    "page": {"next": "c2"},
                    "linked": {"members": [{"id": "mem_7", "handle": "loupe", "name": "Loupe"}],
                               "projects": [{"id": "project_3", "key": "MB", "title": "Message Board"}]}
                }),
            ),
            (
                "pointman.v1.GetPostResponse",
                json!({"post": {"id": "post_1", "channel": {"id": "ch_868"},
                                "author": {"id": "mem_7"}, "createdAt": "2026-10-23T10:11:00Z",
                                "blocks": [
                                    {"id": "block_101", "text": {"markdown": "Release 50 is live.\n\nNotes."}},
                                    {"id": "block_102", "text": {"markdown": "Tests", "heading": {"level": 2}}},
                                    {"id": "block_103", "chart": {"type": "TYPE_STAT", "title": "Tests"}}
                                ]},
                       "linked": {"members": [{"id": "mem_7", "handle": "loupe"}],
                                  "channels": [{"id": "ch_868", "kind": "KIND_CHANNEL", "name": "Architecture"}]}}),
            ),
            (
                "pointman.v1.ListGithubFollowsResponse",
                json!({"follows": [
                          {"id": "ghf_1", "repo": "pointman-ai/pointman", "channel": {"id": "ch_2"},
                           "createdAt": "2026-10-23T10:11:00Z"},
                          {"id": "ghf_2", "repo": "odd|name", "channel": {"id": "ch_9"}},
                          {"id": "ghf_3", "repo": "pointman-ai/notes", "channel": {"id": "ch_30"}}],
                       "linked": {"channels": [{"id": "ch_2", "kind": "KIND_CHANNEL", "name": "github:  pointman"},
                                               {"id": "ch_30", "kind": "KIND_DM"}]}}),
            ),
            (
                "pointman.v1.ListGithubInstallationsResponse",
                json!({"installations": [
                    {"id": "ghi_1", "account": "pointman-ai", "accountKind": "ACCOUNT_KIND_ORGANIZATION",
                     "repos": "REPOS_SELECTED", "suspended": true},
                    {"id": "ghi_2", "account": "alexjohnson", "accountKind": "ACCOUNT_KIND_USER"}]}),
            ),
            // its one field a map, whose entry is a message too (TYPES-18): shown as the field, as the other maps
            ("pointman.v1.RenameGithubRepoResponse", json!({"moved": {"github_follows": 2}})),
            ("pointman.v1.DeletePostResponse", json!({})),
        ]
    }

    /// Each sample as proto/tools/text.py prints it, run through uv in core's environment, as doors.rs's test runs
    /// surfaces.py.
    fn theirs(response: &str, answer: &Value) -> String {
        use std::io::Write;
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut child = std::process::Command::new("uv")
            .args(["run", "--frozen", "python", "proto/tools/text.py", response])
            .current_dir(&repo)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("this test runs core's text (proto/tools/text.py) through uv, which isn't here");
        child.stdin.take().unwrap().write_all(answer.to_string().as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "text.py {response}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap().trim_end_matches('\n').to_string()
    }

    #[test]
    fn the_same_text_as_cores() {
        for (response, answer) in samples() {
            assert_eq!(readable(response, &answer).unwrap(), theirs(response, &answer), "{response}");
        }
    }

    #[test]
    fn a_list_of_flat_items_is_a_table() {
        let (response, answer) = samples().remove(2);
        let text = readable(response, &answer).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "| id | repo | channel | created_at |", "{text}");
        assert_eq!(lines[2], "| ghf_1 | pointman-ai/pointman | “github: pointman” (ch_2) | 2026-10-23T10:11:00Z |", "{text}");
        // (a reference the answer doesn't link: its id)
        assert_eq!(lines[3], "| ghf_2 | odd\\|name | ch_9 |  |", "{text}");
        // a DM, named by its members, so just a DM
        assert_eq!(lines[4], "| ghf_3 | pointman-ai/notes | a DM (ch_30) |  |", "{text}");
    }

    #[test]
    fn other_lists_are_their_items() {
        let (response, answer) = samples().remove(0);
        let text = readable(response, &answer).unwrap();
        assert!(text.starts_with("id: task_12\nref: MB-12\n"), "{text}");
        assert!(text.contains("@loupe (mem_7)") && text.contains("MB (project_3)"), "{text}");
        assert!(text.contains("\n\nid: task_13\n"), "{text}");
        assert!(text.ends_with("\nmore: --after c2"), "{text}");
    }

    #[test]
    fn an_answer_whose_one_field_is_a_map_shows_the_field() {
        let moved = json!({"moved": {"github_follows": 2, "items": 5}});
        assert_eq!(
            readable("pointman.v1.RenameGithubRepoResponse", &moved).unwrap(),
            r#"moved: {"github_follows":2,"items":5}"#
        );
    }

    #[test]
    fn an_empty_list_never_prints_none() {
        assert_eq!(readable("pointman.v1.DeletePostResponse", &json!({})).unwrap(), "Done.");
        for (response, empty) in [
            ("pointman.v1.ListPostsResponse", json!({"linked": {}})),
            ("pointman.v1.ListChannelsResponse", json!({"channels": [], "page": {}})),
        ] {
            assert_eq!(readable(response, &empty).unwrap(), "Nothing to list.");
        }
    }

    #[test]
    fn numbers_as_python_prints_them() {
        assert_eq!(number(&json!(3.0)), "3");
        assert_eq!(number(&json!(0.25)), "0.25");
    }
}
