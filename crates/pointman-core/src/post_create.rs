//! CreatePost for a post of words and files (typed/posts.py CreatePost over v1/conversations.py `post_in` and
//! board.py `post`): its rows written in one transaction under Python's writer lock, and everything it sets off after
//! (wakes, stream events, search, Needs you) from the tables' triggers and the change feed, as a Python commit does.
//! What this file doesn't write goes to Python, decided before the write opens: a `request_id`, an extension's or a
//! node's post, words starting with `/`, display blocks, an Ask, `needs`, `expect`, `waiting_on`, `tasks` and `links`,
//! files or words outside what's checked here, a reply that would settle a decision Python settles, and words naming
//! what only Python resolves (text_refs.rs `python_only`).

use serde_json::{json, Value};

use pointman_types::pb::block::Family;
use pointman_types::pb::create_post_request::Where;

use crate::engage::{by_ref, visible};
use crate::error::ApiError;
use crate::linked::linked;
use crate::post_thread::{after_post, decide_on_reply, decision_python_only, on_reply, place};
use crate::post_words::{linked_assets, member_sees_file, mentioned};
use crate::post_writes::writable;
use crate::posts::render;
use crate::text_refs::{python_only, store_refs};
use crate::workspace::{decode, Workspace};
use crate::{now, py, Call, Timed};

/// A post's words, as board.post takes them (PostBody's `text`): at most this many characters.
const TEXT_MAX: usize = 40_000;
/// A post's files (blockrows.MAX_FILES), and the ones its words' links attach on top (board.post).
const FILES_MAX: usize = 12;

/// A post's block as its row keeps it (blockrows.py `stored`): protobuf JSON, Python's `json.dumps`, compact and ASCII.
fn stored(family: &Value) -> String {
    py::dumps(family, true)
}

/// What a request carries that this file doesn't write, or None. Checked before anything is read.
fn python_only_request(call: &Call, req: &pointman_types::pb::CreatePostRequest) -> Option<&'static str> {
    if call.p.is_node() || req.as_extension.is_set() {
        return Some("an extension's post");
    }
    if req.request_id.is_some() {
        return Some("a post with a request_id (idempotency)");
    }
    if !req.needs.is_empty() || req.expect.is_set() || !req.waiting_on.is_empty() {
        return Some("a post's needs, expect or waiting_on");
    }
    if !req.tasks.is_empty() || !req.links.is_empty() {
        return Some("a post's other tasks or links");
    }
    None
}

/// A post's words and its rows' JSON (blockrows.py `check`, `words` and `stored`) when every block is a text block of
/// words or a files block of file ids; None for anything else, which Python checks (display blocks, headings, ids,
/// names, an image's size). Its files, each (asset, pinned version), in order, once.
type Checked = (String, Vec<Value>, Vec<(i64, Option<i64>)>);

fn checked(blocks: &[pointman_types::pb::Block]) -> Result<Option<Checked>, ApiError> {
    let (mut words, mut rows, mut files) = (vec![], vec![], vec![]);
    for b in blocks {
        if !b.id.is_empty() || b.name.is_some() {
            return Ok(None);
        }
        match &b.family {
            Some(Family::Text(t)) if !t.heading.is_set() && !t.markdown.trim_matches(crate::today::py_space).is_empty() => {
                words.push(t.markdown.trim_matches(crate::today::py_space).to_string());
                rows.push(json!({"text": {"markdown": t.markdown}}));
            }
            Some(Family::Files(f)) if !f.files.is_empty() => {
                let mut refs = vec![];
                for r in &f.files {
                    let (Some(file), version) = (r.file.as_option(), r.version.as_option()) else { return Ok(None) };
                    if r.width.is_some() || r.height.is_some() {
                        return Ok(None);
                    }
                    let Ok(asset) = decode("file", "file", &file.id) else { return Ok(None) };
                    let Ok(ver) = version.map(|v| decode("ver", "version", &v.id)).transpose() else { return Ok(None) };
                    let mut one = json!({"file": {"id": file.id}});
                    if let Some(v) = version {
                        one["version"] = json!({"id": v.id});
                    }
                    if let Some(alt) = &r.alt {
                        one["alt"] = alt.clone().into();
                    }
                    refs.push(one);
                    if !files.contains(&(asset, ver)) {
                        files.push((asset, ver));
                    }
                }
                rows.push(json!({"files": {"files": refs}}));
            }
            _ => return Ok(None),
        }
    }
    Ok(Some((words.join("\n\n"), rows, files)))
}

/// Each file one the author can see in this workspace, its pinned version one of its own (blockrows.check through
/// v1/files.py `file_row`): false for any that isn't, whose refusal is Python's to say.
async fn files_seen<C: deadpool_postgres::GenericClient>(
    db: &Timed<C>,
    ws: i64,
    author: i64,
    files: &[(i64, Option<i64>)],
) -> Result<bool, ApiError> {
    for &(asset, version) in files {
        let here = "SELECT 1 FROM assets a JOIN projects p ON p.id = a.project_id WHERE a.id = $1 AND p.workspace_id = $2";
        if db.query_opt(here, &[&asset, &ws]).await?.is_none() || !member_sees_file(db, author, asset).await? {
            return Ok(false);
        }
        if let Some(v) = version {
            let sql = "SELECT 1 FROM versions WHERE id = $1 AND asset_id = $2";
            if db.query_opt(sql, &[&v, &asset]).await?.is_none() {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// The task a post says it's about (`task`), as refs.resolve then v1 `task` find it: a ref, or a past one, in the
/// workspace (404 for none or another level's, 422 for an id beside it naming another), an id alone the workspace's
/// (400 in projects.task_id's words).
async fn task(call: &Call, w: &Workspace, t: &pointman_types::pb::TaskRef) -> Result<i64, ApiError> {
    if !t.name.is_empty() {
        let Some((n, level)) = by_ref(call, w.id, &t.name).await? else {
            return Err(ApiError::new(404, "not_found", format!("task: no task {}", t.name)));
        };
        let prefix = match level.as_str() {
            "initiative" => "init",
            "project" | "epic" => level.as_str(),
            _ => "task",
        };
        if prefix != "task" {
            return Err(ApiError::new(404, "not_found", format!("task: no task {} (it's {prefix}_{n})", t.name)));
        }
        if !t.id.is_empty() && t.id != format!("task_{n}") {
            crate::workspace::invalid(vec![("task".into(), format!("{} is task_{n}, not {}", t.name, t.id))])?;
        }
        return Ok(n);
    }
    let n = decode("task", "task", &t.id)?;
    let sql = "SELECT id FROM items WHERE id = $1 AND workspace_id = $2";
    call.db.query_opt(sql, &[&n, &w.id]).await?.map(|r| r.get(0)).ok_or_else(|| {
        let say = format!(
            "no task item_{n} in this workspace: give a ref like MB-12 (list_tasks(query=…) finds one by its words or \
             number)"
        );
        ApiError::new(400, "invalid_request", say)
    })
}

/// The request's own trace (W3C traceparent) when it's sampled, so the run the post wakes joins it (otel.py
/// `traceparent`); None otherwise, as with OTel off.
fn traceparent(call: &Call) -> Option<String> {
    let t = call.headers.get("traceparent")?.to_str().ok()?;
    (t.len() == 55 && t.ends_with("-01")).then(|| t.to_string())
}

/// CreatePost: a post of words and files in a channel, or a reply in a post's thread.
pub async fn create_post(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::CreatePostRequest = call.parse(given)?;
    let mut found = vec![];
    crate::workspace::rules(&mut found, "workspace", &req.workspace);
    if let Some(t) = req.task.as_option() {
        crate::engage::task_rules(&mut found, "task", t);
    }
    crate::workspace::invalid(found)?;
    // an id that isn't shaped as one is protovalidate's 422 in Python's words
    let shaped = |prefix: &str, id: &str| decode(prefix, "", id).is_ok() && !id[prefix.len() + 1..].starts_with('0');
    let where_ok = match &req.r#where {
        Some(Where::Channel(c)) => shaped("ch", &c.id),
        Some(Where::InThread(p)) => shaped("post", &p.id),
        None => false,
    };
    if !where_ok || req.reply_to.as_option().is_some_and(|r| !shaped("post", &r.id)) || req.blocks.is_empty() {
        return Err(ApiError::to_python("a request protovalidate refuses"));
    }
    if let Some(why) = python_only_request(&call, &req) {
        return Err(ApiError::to_python(why));
    }
    let Some((text, rows, files)) = checked(&req.blocks)? else {
        return Err(ApiError::to_python("blocks other than words and files"));
    };
    if text.is_empty() && files.is_empty() {
        return Err(ApiError::to_python("a post of no words or files (Python's 422)"));
    }
    if text.trim_start_matches(crate::today::py_space).starts_with('/') {
        return Err(ApiError::to_python("words that may be a command"));
    }
    if text.chars().count() > TEXT_MAX || files.len() > FILES_MAX {
        return Err(ApiError::to_python("words or files over a post's limits (Python's 422)"));
    }
    if let Some(why) = python_only(&text) {
        return Err(ApiError::to_python(why));
    }
    let w = call.workspace(&req.workspace).await?;
    let me = call.p.member_id;
    // Python's order: a task named by its ref (refs.resolve), the files (blockrows.check), where it goes, that it's
    // open (board.writable), then a task named by its id (v1 `task`)
    let named_task = req.task.as_option().filter(|t| !t.name.is_empty());
    let mut item = match named_task {
        Some(t) => Some(task(&call, &w, t).await?),
        None => None,
    };
    if !files_seen(&call.db, w.id, me, &files).await? {
        return Err(ApiError::to_python("a file the author may not attach (Python's 404 or 422)"));
    }
    // in a channel, or in a post's thread (the channel that post is in)
    let (channel, in_thread) = match &req.r#where {
        Some(Where::Channel(c)) => (visible(&call, &w, &c.id).await?, None),
        Some(Where::InThread(p)) => {
            let (n, _) = crate::post_reads::post_row(&call, &w, &p.id).await?;
            let ch: i64 = call.db.query_one("SELECT channel_id FROM messages WHERE id = $1", &[&n]).await?.get(0);
            (ch, Some(n))
        }
        None => return Err(ApiError::to_python("a post with no channel or thread (Python's 422)")),
    };
    let sql = "SELECT 1 FROM channels WHERE id = $1 AND archived_at IS NOT NULL";
    if call.db.query_opt(sql, &[&channel]).await?.is_some() {
        return Err(ApiError::to_python("an archived channel (Python's 409)"));
    }
    if let Some(t) = req.task.as_option().filter(|t| t.name.is_empty()) {
        item = Some(task(&call, &w, t).await?);
    }
    let reply_to = req.reply_to.as_option().map(|r| decode("post", "reply_to", &r.id)).transpose()?;   // (shaped above)
    if let Some(why) = decision_python_only(&call, channel, in_thread, me, &text).await? {
        return Err(ApiError::to_python(why));
    }
    let trace = traceparent(&call);

    let wrote = call.wrote.clone();
    let tx = call.write().await?;
    let ch = tx.query_one("SELECT kind, workspace_id FROM channels WHERE id = $1", &[&channel]).await?;
    let (kind, ws): (String, i64) = (ch.get(0), ch.get(1));
    writable(&tx, channel).await?;
    let in_thread = match in_thread {
        Some(t) => Some(crate::post_thread::thread_of(&tx, t).await?),
        None => None,
    };
    let (in_thread, reply_to, also) = place(&tx, channel, in_thread, reply_to, req.also_in_channel).await?;
    let item = match item {
        Some(i) => Some(i),
        None => tx
            .query_opt("SELECT id FROM items WHERE channel_id = $1 AND workspace_id = $2", &[&channel, &ws])
            .await?
            .map(|r| r.get::<_, i64>(0)),
    };
    // a pasted link to a file attaches it: one its author may see, in this workspace, up to a post's 12
    let mut attachments = files.clone();
    let mut linked_files = vec![];
    for (asset, version) in linked_assets(&tx, &text).await? {
        if attachments.len() >= FILES_MAX || attachments.iter().any(|(a, _)| *a == asset) {
            continue;
        }
        if files_seen(&tx, ws, me, &[(asset, None)]).await? {
            attachments.push((asset, version));
            linked_files.push((asset, version));
        }
    }
    let author = tx.query_one("SELECT kind, machine_id FROM members WHERE id = $1", &[&me]).await?;
    let (author_kind, machine): (String, Option<i64>) = (author.get(0), author.get(1));
    let t = now();
    let mid: i64 = tx
        .query_one(
            "INSERT INTO messages (channel_id, author_id, body, kind, meta, created_at, machine_id, traceparent, \
             reply_to, in_thread, also_in_channel, item_id) \
             VALUES ($1, $2, $3, 'message', NULL, $4, $5, $6, $7, $8, $9, $10) RETURNING id",
            &[&channel, &me, &text, &t, &machine, &trace, &reply_to, &in_thread, &also, &item],
        )
        .await?
        .get(0);
    for (i, (asset, version)) in attachments.iter().enumerate() {
        tx.execute(
            "INSERT INTO message_attachments (message_id, position, asset_id, version_id) VALUES ($1, $2, $3, $4)",
            &[&mid, &(i as i64), asset, version],
        )
        .await?;
    }
    // its blocks as rows (blockrows.made): as given, with a files block for the files its words' links attached
    let mut rows = rows;
    if !linked_files.is_empty() {
        let refs: Vec<Value> = linked_files
            .iter()
            .map(|(a, v)| match v {
                Some(v) => json!({"file": {"id": format!("file_{a}")}, "version": {"id": format!("ver_{v}")}}),
                None => json!({"file": {"id": format!("file_{a}")}}),
            })
            .collect();
        rows.push(json!({"files": {"files": refs}}));
    }
    for (i, row) in rows.iter().enumerate() {
        let family = row.as_object().and_then(|o| o.keys().next()).cloned().unwrap_or_default();
        tx.execute(
            "INSERT INTO post_blocks (message_id, parent_id, slot, position, family, body) \
             VALUES ($1, NULL, '', $2, $3, $4)",
            &[&mid, &(i as i32), &family, &stored(row)],
        )
        .await?;
    }
    let mut named = vec![];
    for m in mentioned(&tx, ws, &text).await? {
        if m != me && !named.contains(&m) {
            tx.execute(
                "INSERT INTO mentions (message_id, member_id) VALUES ($1, $2) ON CONFLICT DO NOTHING",
                &[&mid, &m],
            )
            .await?;
            named.push(m);
        }
    }
    store_refs(&tx, ws, "post", mid, &text).await?;
    if let Some(thread) = in_thread {
        on_reply(&tx, mid, thread, me, t, &named).await?;
    }
    after_post(&tx, mid, channel, me, in_thread, also, kind == "dm", author_kind == "robot").await?;
    // one that came after the check above, under the lock now: Python's, with nothing kept
    if let Some(why) = decide_on_reply(&tx, mid).await? {
        return Err(tx.hand_over(&wrote, why).await);
    }
    tx.commit().await?;

    let (mut posts, _) = render(&call, &w, &[mid]).await?;
    let mut out = json!({"post": posts.remove(0)});
    out["linked"] = linked(&call, &w, &[(&out, "pointman.v1.CreatePostResponse")]).await?;
    call.answer::<pointman_types::pb::CreatePostResponse>(out)
}
