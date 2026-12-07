//! What core pushes a node on its stream when deploy/caddy/rust-stream says `node pushes` (stream.py's `push_vault`,
//! `push_changes` and `watch_settings`, which leave such a stream alone): a `vault` frame when its workspace's vault
//! changes, `notes` when a note on a file in one of its workspaces does (or it joins one), `syncs` when the syncs do,
//! and `config` or `themes` when the settings or themes of the person whose machine it is change. Each is woken by
//! the feed (feed.rs), so a change any core or process wrote reaches the node; after the feed reconnects every clock
//! moves, and the node is told to look at all of them again.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use tokio::sync::{mpsc, watch};

use crate::feed::Channel;
use crate::stream::Reply;
use crate::{auth, workspace, Core};

/// A node's workspaces are read again at least this often, for its `notes` frames (stream.py WORKSPACES_RECHECK):
/// MB_STREAM_RECHECK seconds, 300 unless set.
fn recheck() -> Duration {
    let said = std::env::var("MB_STREAM_RECHECK").ok().and_then(|s| s.parse::<f64>().ok()).filter(|s| *s > 0.0);
    Duration::from_secs_f64(said.unwrap_or(300.0))
}

/// Whether the node with this token on `$1` (a machine's name) keeps the settings and themes of the person `$3`
/// (person_config.py `nodes_of`): its token (`$2`) is the one whose key was approved for the machine, and the
/// machine's person is this one: who added it from a device of theirs, else who approved its key, else its
/// workspace's first owner (`owner_of`).
fn keeps() -> String {
    format!(
        "SELECT (SELECT k.approved_token_name FROM machine_keys k WHERE k.machine_id = m.id) = $2 AND COALESCE(
            (SELECT o.member_id FROM owned_machines o WHERE o.machine_id = m.id AND o.token_id IS NOT NULL),
            (SELECT p.id FROM machine_keys k JOIN members p ON p.handle = k.approved_by
             WHERE k.machine_id = m.id AND p.kind = 'human'),
            (SELECT o.member_id FROM workspace_members o JOIN members h ON h.id = o.member_id
             WHERE o.workspace_id = {} AND o.role = 'owner' AND h.kind = 'human' ORDER BY o.joined_at LIMIT 1)) = $3
         FROM machines m WHERE m.name = $1",
        workspace::WORKSPACE_OF.replace("$1", "m.id")
    )
}

/// A node's pushes for as long as its stream is open: each frame's text given to `out`. It ends when the stream
/// drops `out`'s other end, or core stops. False when they failed instead: the stream then closes (stream.rs `pipe`),
/// as nothing else would send it these frames.
pub(crate) async fn push(
    core: Arc<Core>,
    token: String,
    machine: Option<String>,
    out: mpsc::UnboundedSender<Reply>,
) -> bool {
    let sent = pushed(&core, &token, machine.as_deref(), &out).await;
    if let Err(e) = &sent {
        eprintln!("stream: a node's pushes failed, closing its stream: {e}");
    }
    sent.is_ok()
}

async fn workspaces(core: &Core, member: i64) -> anyhow::Result<HashSet<i64>> {
    let db = core.pool.get().await?;
    let rows = db.query("SELECT workspace_id FROM workspace_members WHERE member_id = $1", &[&member]).await?;
    // 0: a note whose file's workspace is gone
    Ok(rows.iter().map(|r| r.get(0)).chain([0]).collect())
}

async fn pushed(
    core: &Core,
    token: &str,
    machine: Option<&str>,
    out: &mpsc::UnboundedSender<Reply>,
) -> anyhow::Result<()> {
    let feed = &core.feed;
    // (watched before anything is read, so a change while this starts is seen)
    let (mut any_note, mut syncs, mut events) =
        (feed.watch(Channel::Notes), feed.watch(Channel::Syncs), feed.watch(Channel::Events));
    let (name, member, mut last): (String, i64, i64) = {
        let db = core.pool.get().await?;
        let sql = "SELECT name, member_id, (SELECT COALESCE(MAX(id), 0) FROM events) FROM tokens WHERE token_hash = $1";
        let row = db.query_one(sql, &[&auth::hash_token(token)]).await?;
        (row.get(0), row.get(1), row.get(2))
    };
    let mut mine = workspaces(core, member).await?;
    // its own workspace (audit.py `workspace_of`): its first, the first's with none
    let own = mine.iter().copied().filter(|w| *w != 0).min().unwrap_or(1);
    let mut vault = feed.watch_in(Channel::Vault, own);
    let mut notes: HashMap<i64, watch::Receiver<u64>> =
        mine.iter().map(|w| (*w, feed.watch_in(Channel::Notes, *w))).collect();
    let mut synced = *syncs.borrow();
    let mut again = tokio::time::interval_at(tokio::time::Instant::now() + recheck(), recheck());
    let send = |frame: serde_json::Value| out.send((frame.to_string(), None)).is_ok();
    loop {
        let mut look = false; // at its workspaces and their notes
        tokio::select! {
            _ = out.closed() => return Ok(()),
            Ok(()) = vault.changed() => {
                send(json!({"vault": {"version": *vault.borrow_and_update()}}));
            }
            Ok(()) = any_note.changed() => look = true,
            Ok(()) = syncs.changed() => look = true,
            Ok(()) = events.changed() => {
                // each person's settings and themes versions since the last look, once each, oldest first
                let db = core.pool.get().await?;
                let newest: i64 = db.query_one("SELECT COALESCE(MAX(id), 0) FROM events", &[]).await?.get(0);
                let sql = "SELECT member_id, kind, subject FROM events WHERE id > $1 AND id <= $2 \
                           AND kind IN ('config.updated', 'themes.updated') GROUP BY member_id, kind, subject ORDER BY MIN(id)";
                for row in db.query(sql, &[&last, &newest]).await? {
                    let (whose, kind, version): (Option<i64>, String, i64) = (row.get(0), row.get(1), row.get(2));
                    let theirs = match machine {
                        Some(m) => db.query_opt(&keeps(), &[&m, &name, &whose]).await?.and_then(|r| r.get(0)),
                        None => None,
                    };
                    if theirs == Some(true) {
                        send(json!({kind.trim_end_matches(".updated"): {"version": version}}));
                    }
                }
                last = newest;
            }
            _ = again.tick() => look = true,
        }
        if feed.closing() {
            return Ok(());
        }
        if look {
            let now = workspaces(core, member).await?;
            let joined = now.difference(&mine).count() > 0;
            notes.retain(|w, _| now.contains(w));
            for w in &now {
                notes.entry(*w).or_insert_with(|| feed.watch_in(Channel::Notes, *w));
            }
            mine = now;
            let mut noted = false;
            for clock in notes.values_mut() {
                noted |= clock.has_changed().unwrap_or(false);
                clock.borrow_and_update();
            }
            if joined || noted {
                send(json!({"notes": {}}));
            }
            // (after the notes of the same burst, as stream.py sends them)
            if *syncs.borrow() != synced {
                synced = *syncs.borrow();
                send(json!({"syncs": {}}));
            }
        }
    }
}
