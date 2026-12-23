//! The local socket: sessions' MCP servers reach core through the node (stream.md, "Sessions
//! reach core through the node"). One JSON line in, `{"id", "headers", "body"}`, goes up the
//! stream as a `call` to `POST /mcp`; one line back, `{"id", "status", "body"}`. A connection can
//! have many lines in flight; each is answered when it finishes. Lines with an `op` are for the node
//! itself: the resident sessions' ops, node health, `session.report`, what a Claude Code session's
//! hook says it's doing (hooks.rs, status.rs), and `ext.call` and `ext.wait`, an extension's commands and
//! events from this machine (extensions/local.rs).

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{bail, Context, Result};
use serde_json::value::RawValue;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, watch};
use tracing::{debug, info, warn};

use crate::ipc::{UnixListener, UnixStream};
use crate::proto::{allowed_headers, Offer, OfferChange};
use crate::secret_posts::Plan;
use crate::secrets::{is_secret_kind, Vault};
use crate::sessions::Sessions;
use crate::socketwire::{self, Line};
use crate::stream::{clean_kinds, Stream};
use crate::types::pointman::node::v1::{
    SocketCallAnswer, SocketCallRequest, SocketFailure, SocketHandleRequest, SocketNodeExtensionsAnswer,
    SocketNodeFixAnswer, SocketNodeGcRequest, SocketSessionKeysRequest, SocketSessionPromptRequest,
    SocketSessionReportRequest, SocketSessionScreenRequest, SocketSessionStartRequest, SocketSessionChannelAnswer,
    SocketSessionChannelRequest, SocketUpdateBody, SocketOfferChange,
};

/// What the socket's lines reach: the stream to core, the vault, and the resident sessions.
pub struct Ctx {
    pub stream: Arc<Stream>,
    pub vault: Arc<Vault>,
    pub sessions: Arc<Sessions>,
    /// The machine this node is on, as fixes say it.
    pub machine: String,
    /// The extensions it runs (MB-191): their parts go in node health too.
    pub extensions: Option<Arc<crate::extensions::Extensions>>,
    /// What its flags add to `--kinds` (`--reports`' health checks): an `update` keeps them, as it
    /// keeps the extensions'.
    pub added_kinds: Vec<String>,
    /// Sessions moved into the node (`pointman agents move`, MB-418).
    pub moves: Option<Arc<crate::moves::Moves>>,
    /// Sessions restarted when each is next idle (`pointman agents restart`).
    pub restarts: Option<Arc<crate::restarts::Restarts>>,
    /// What sessions' hooks say (`session.report`).
    pub status: Arc<crate::status::Status>,
    /// The node's reports, whose garbage collection `node.gc` runs now (`pointman gc`).
    pub reports: Option<Arc<crate::reports::Reports>>,
    /// What agents in calls see (VOICE-33): a live session's `look` tool, the node's own beside core's.
    pub sight: Option<Arc<crate::call_sight::Sight>>,
    /// `session.channel`: an agent's latest channel moves there (the waker's `note_channel`, EXT-131); whether it moved.
    pub note_channel: Option<NoteChannel>,
}

/// Moves an agent's latest channel (by handle) and says whether it moved.
pub type NoteChannel = Arc<dyn Fn(&str, u64) -> bool + Send + Sync>;

/// Binds the socket: its directory made if needed (0700), a stale file from an earlier run removed,
/// and the socket itself 0600, so only this user can open it.
#[cfg(unix)]
pub fn bind(path: &Path) -> Result<UnixListener> {
    if let Some(dir) = path.parent() {
        if !dir.exists() {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)
                .with_context(|| format!("making {}", dir.display()))?;
        }
    }
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_socket() => {
            if std::os::unix::net::UnixStream::connect(path).is_ok() {
                bail!("another node is already listening on {}", path.display());
            }
            std::fs::remove_file(path).with_context(|| format!("removing the stale {}", path.display()))?;
        }
        Ok(_) => bail!("{} exists and isn't a socket; not touching it", path.display()),
        Err(_) => {}
    }
    // bound in a folder only this user can enter, made 0600 there, then moved into place: no
    // moment where another user could connect (and no process-wide umask to change)
    let parent = path.parent().unwrap_or(Path::new("."));
    let private = parent.join(format!(".ns{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&private);
    std::fs::DirBuilder::new().mode(0o700).create(&private).with_context(|| format!("making {}", private.display()))?;
    let staged = private.join("s");
    let placed = (|| -> Result<UnixListener> {
        let listener = UnixListener::bind(&staged).with_context(|| format!("listening on {}", path.display()))?;
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o600))?;
        std::fs::rename(&staged, path).with_context(|| format!("placing {}", path.display()))?;
        Ok(listener)
    })();
    let _ = std::fs::remove_dir_all(&private);
    placed
}

/// Windows: the local socket isn't there yet (MB-360 makes it a named pipe).
#[cfg(windows)]
pub fn bind(path: &Path) -> Result<UnixListener> {
    Ok(UnixListener::bind(path)?)
}

pub async fn serve(listener: UnixListener, path: PathBuf, ctx: Arc<Ctx>) {
    tracing::info!("sessions reach core on {}", path.display());
    loop {
        match listener.accept().await {
            Ok((conn, _)) => {
                tokio::spawn(connection(conn, ctx.clone()));
            }
            Err(e) => {
                warn!("accepting on {}: {e}", path.display());
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
        }
    }
}

async fn connection(conn: UnixStream, ctx: Arc<Ctx>) {
    // who connected, for a read card (approvals.rs, asker.rs)
    let peer = conn.peer_cred().ok().and_then(|c| c.pid());
    let (r, mut w) = conn.into_split();
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    let writer = tokio::spawn(async move {
        while let Some(line) = rx.recv().await {
            if w.write_all(line.as_bytes()).await.is_err() {
                break;
            }
        }
    });
    let mut lines = BufReader::new(r).lines();
    let mut n = 0u64;
    // the card a command that acts as you asked for on this connection, and only on it (approvals.rs)
    let person = Arc::new(crate::approvals::Conn::from(peer).telling(tx.clone()));
    // true once the session has gone (its run stopped, MB-1140): its calls waiting to be sent again end then
    let (gone_tx, gone) = watch::channel(false);
    loop {
        match lines.next_line().await {
            Ok(Some(line)) if line.trim().is_empty() => {}
            Ok(Some(line)) => {
                n += 1;
                let ctx = ctx.clone();
                let tx = tx.clone();
                let person = person.clone();
                let gone = gone.clone();
                tokio::spawn(async move {
                    let mut out = match person.answer(&line, &ctx.stream, &ctx.machine).await {
                        Some(out) => out,
                        None => answer_while(&line, &ctx, gone).await,
                    };
                    out.push('\n');
                    let _ = tx.send(out);
                });
            }
            Ok(None) => break,
            Err(e) => {
                debug!("socket connection: {e}");
                break;
            }
        }
    }
    debug!("socket connection closed after {n} request(s)");
    gone_tx.send_replace(true);
    // a card it asked for ends with it
    person.close(&ctx.stream, &ctx.machine).await;
    drop(person); // it holds a sender for its `pending` lines: the writer ends once every sender's gone
    // answers still in flight finish (and are written if the session is still reading)
    drop(tx);
    let _ = writer.await;
}

/// One socket line in, one out (for tests: a connection's lines go to [`answer_while`]).
#[cfg(test)]
pub async fn answer(line: &str, ctx: &Ctx) -> String {
    answer_while(line, ctx, watch::channel(false).1).await
}

/// [`answer`], for a line on a connection that's closed when `gone` turns true.
async fn answer_while(line: &str, ctx: &Ctx, gone: watch::Receiver<bool>) -> String {
    let (stream, vault) = (&ctx.stream, &ctx.vault);
    #[derive(serde::Deserialize)]
    struct Op {
        #[serde(default)]
        id: Option<Box<RawValue>>,
        #[serde(default)]
        op: Option<String>,
        #[serde(default)]
        update: Option<serde::de::IgnoredAny>,
    }
    if let Ok(Op { id, op: Some(op), .. }) = serde_json::from_str::<Op>(line) {
        // a request to the node itself (docs/dev/sessions.md): {…fields, id} or {error, id}
        let id: serde_json::Value = id.and_then(|i| serde_json::from_str(i.get()).ok()).unwrap_or_default();
        let out = op_line(&op, line, ctx).await;
        let said = out.unwrap_or_else(|error| socketwire::answer(&SocketFailure { error, ..Default::default() }, &[]));
        return said.with_id(id).to_json();
    }
    let req = match serde_json::from_str::<Op>(line) {
        Ok(Op { update: Some(_), .. }) => {
            return match socketwire::read_update(line) {
                Ok((id, change)) => update_line(id, change, ctx),
                Err(e) => encode(&Value::Null, 400, None, Some(format!("not a request line: {e}"))),
            }
        }
        _ => match socketwire::read::<SocketCallRequest>(line) {
            Ok(r) => Call::of(r),
            Err(e) => return encode(&Value::Null, 400, None, Some(format!("not a request line: {e}"))),
        },
    };
    let headers = allowed_headers(req.headers.clone());
    if !headers.contains_key("authorization") {
        // a session calls as itself: without its own token, core would take the call as the node's
        return refused(&req);
    }
    // an agent's `/secrets add NAME <value>`: the value into the vault from here, and the post with its pointer
    // (secret_posts.rs)
    let (body, stored) = match crate::secret_posts::plan(req.body.as_deref()) {
        Plan::Untouched => (req.body.clone(), None),
        Plan::Refuse(why) => {
            let answer = crate::secret_posts::refused(req.body.as_deref(), &why);
            return encode(&req.id, 200, Some(&answer), None);
        }
        Plan::Store(found) => {
            let dir = crate::secret_posts::default_dir();
            match crate::secret_posts::store(stream, &headers, &found, &dir).await {
                Ok(_) => (Some(found.without_value()), Some(found.name.clone())),
                Err(why) => {
                    let answer = crate::secret_posts::refused(req.body.as_deref(), &why);
                    return encode(&req.id, 200, Some(&answer), None);
                }
            }
        }
    };
    let _ = vault;
    // the node's own tools (TYPES-14, node_tools.rs; a call's `look`, VOICE-33): a session's call to one open to it is
    // answered here, never sent to core, and its tool list gains them after core's. So are the tools of the extensions
    // running here ([[tools]], EXT-108, agent_tools.rs), for every session
    let session = headers.get("x-mb-session").filter(|s| crate::node_tools::any_open(ctx, s));
    let rpc = body
        .as_deref()
        .filter(|b| b.get().contains("\"tools/") || b.get().contains("\"initialize\""))
        .and_then(|b| serde_json::from_str::<Rpc>(b.get()).ok());
    if let Some(rpc) = &rpc {
        if rpc.method.as_deref() == Some("tools/call") {
            let name = rpc.params["name"].as_str().unwrap_or_default();
            let arguments = &rpc.params["arguments"];
            let mut result = match session {
                Some(session) => crate::node_tools::call(ctx, session, name, arguments).await,
                None => None,
            };
            if result.is_none() {
                result = crate::agent_tools::call(ctx, &headers, name, arguments, &gone).await;
            }
            if let Some(result) = result {
                let answer = serde_json::json!({"jsonrpc": "2.0", "id": rpc.id, "result": result});
                let answer = serde_json::value::to_raw_value(&answer).expect("always encodes");
                return encode(&req.id, 200, Some(&answer), None);
            }
        }
    }
    // a call safe to make twice is sent again when the stream drops before its answer (MB-1125); a keyed write
    // without its own request_id is given one first, so core answers the resend with the first call's answer
    let (resend, keyed) = match &rpc {
        Some(rpc) => resend_plan(rpc, body.as_deref()),
        None => (false, None),
    };
    let body = keyed.or(body);
    let q = serde_json::Map::new();
    let sent = match resend {
        true => stream.call_resending("POST", "/mcp", &q, &headers, body.as_deref(), gone).await,
        false => stream.call("POST", "/mcp", &q, &headers, body.as_deref()).await,
    };
    match sent {
        Ok(reply) => {
            let said = match &stored {
                Some(name) => crate::secret_posts::told(reply.body, name),
                None => reply.body,
            };
            let said = match &rpc {
                Some(rpc) if rpc.method.as_deref() == Some("tools/list") => {
                    let said = match session {
                        Some(session) => {
                            crate::node_tools::with_node_tools(said, crate::node_tools::listed(ctx, session))
                        }
                        None => said,
                    };
                    crate::agent_tools::with_agent_tools(ctx, said)
                }
                _ => said,
            };
            encode(&req.id, reply.status, said.as_deref(), None)
        }
        Err(e) => encode(&req.id, e.status(), None, Some(e.message().to_string())),
    }
}

/// Tools core makes once per `request_id` (conversations.py `once`, workflows.py `start`): a resend with the same
/// one gets the first call's answer, never a second write.
const KEYED: &[&str] =
    &["create_post", "create_channel", "create_job", "create_file", "create_file_version", "start_workflow"];

/// Whether a session's call may be sent again after a drop, and the body to send when the node gave it a request_id:
/// MCP's handshake and tool list, tools that only read (not `take_inbox`: taking marks what it gave), and [`KEYED`]
/// writes. Any other call fails on a drop, as it always has.
fn resend_plan(rpc: &Rpc, body: Option<&RawValue>) -> (bool, Option<Box<RawValue>>) {
    let name = rpc.params["name"].as_str().unwrap_or_default();
    match rpc.method.as_deref() {
        Some("initialize" | "tools/list") => (true, None),
        Some("tools/call") if KEYED.contains(&name) => match body.and_then(with_request_id) {
            Some(keyed) => (true, keyed),
            None => (false, None),
        },
        Some("tools/call") => {
            let reads = ["get_", "list_", "search_", "recall_"].iter().any(|p| name.starts_with(p));
            (reads && name != "take_inbox", None)
        }
        _ => (false, None),
    }
}

/// A keyed tool call's body with a request_id the node made (`node-` and 128 random bits) when it has none of its
/// own (Some(None) when it has); None when its arguments aren't an object.
fn with_request_id(body: &RawValue) -> Option<Option<Box<RawValue>>> {
    let mut v: Value = serde_json::from_str(body.get()).ok()?;
    let args = v.get_mut("params")?.get_mut("arguments")?.as_object_mut()?;
    if args.get("request_id").is_some_and(|k| !k.is_null()) {
        return Some(None);
    }
    let mut raw = [0u8; 16];
    rand_core::RngCore::fill_bytes(&mut rand_core::OsRng, &mut raw);
    let key: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    args.insert("request_id".into(), format!("node-{key}").into());
    Some(Some(serde_json::value::to_raw_value(&v).expect("always encodes")))
}

/// The JSON-RPC request in a session's call, as far as the node's own tools need it.
#[derive(serde::Deserialize)]
struct Rpc {
    #[serde(default)]
    id: Value,
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    params: Value,
}

/// A call line, as the node works on it: its id and body as JSON text.
struct Call {
    id: Value,
    headers: std::collections::BTreeMap<String, String>,
    body: Option<Box<RawValue>>,
}

impl Call {
    fn of(r: SocketCallRequest) -> Call {
        let json =
            |v: Option<&buffa_types::google::protobuf::Value>| v.map(socketwire::json_of).filter(|v| !v.is_null());
        Call {
            id: json(r.id.as_option()).unwrap_or_default(),
            headers: r.headers.into_iter().collect(),
            body: r.body.filter(|b| b.trim() != "null").and_then(|b| RawValue::from_string(b).ok()),
        }
    }
}

/// An `update`: not a call, what the node takes changed (`pointman-node update`), sent to core.
fn update_line(id: Value, change: SocketOfferChange, ctx: &Ctx) -> String {
    let change = OfferChange {
        kinds: change.kinds.into_option().map(|k| k.kinds),
        extensions: change
            .extensions
            .into_option()
            .and_then(|e| serde_json::from_value(crate::frames::extensions_out(&e.extensions).into()).ok()),
        harnesses: None,
    };
    let (offer, sent) = change_kinds(change, ctx);
    if offer.kinds.iter().any(|k| is_secret_kind(k)) {
        ctx.vault.announce(ctx.stream.clone()); // once: core needs this machine's key before any secret
    }
    let extensions = crate::frames::offer_of(&serde_json::json!({"extensions": offer.extensions}))
        .map(|o| o.extensions)
        .unwrap_or_default();
    let body =
        socketwire::update_body(&SocketUpdateBody { kinds: offer.kinds, extensions, sent, ..Default::default() });
    let body = RawValue::from_string(body).expect("an offer is JSON");
    encode(&id, 200, Some(&body), None)
}

/// One op of the node's own, its answer.
async fn op_line(op: &str, line: &str, ctx: &Ctx) -> Result<Line, String> {
    let bad = |what: &str, e: String| format!("{what}: {e}");
    match op {
        // node health (MB-50): the Python node adds these parts to its report, and passes their fixes
        "node.health" => {
            let mut got = crate::health::parts(&ctx.sessions).await;
            if let Some(x) = &ctx.extensions {
                got.parts.extend(x.health_parts().await.iter().filter_map(crate::health::part_of));
            }
            Ok(socketwire::answer(&got, &crate::health::PART_NULLS))
        }
        // the Python node's heartbeat carries the status of the extensions moved here (MB-191)
        "node.extensions" => {
            let status = ctx.extensions.as_ref().map(|x| x.status()).unwrap_or_else(|| serde_json::json!([]));
            let a = SocketNodeExtensionsAnswer {
                extensions: Some(socketwire::pb_list(&status)).into(),
                ..Default::default()
            };
            Ok(socketwire::answer(&a, &[]))
        }
        "node.fix" => {
            let done = match (&ctx.extensions, crate::health::fix_part(line)) {
                (Some(x), Some((part, action))) if part.starts_with("extension/") => {
                    let v = x.fix(&part, &action).await?;
                    socketwire::read::<SocketNodeFixAnswer>(&v.to_string()).map_err(|e| bad("not a fix", e))?
                }
                _ => crate::health::fix(line, &ctx.machine)?,
            };
            Ok(socketwire::answer(&done, &[]))
        }
        // a session moved into the node (MB-418): only from this socket, never from core
        op if crate::moves::OPS.contains(&op) => match &ctx.moves {
            Some(m) => m.answer(op, line).await,
            None => Err("this node doesn't move sessions in".into()),
        },
        // sessions restarted when each is next idle: only from this socket, never from core
        op if crate::restarts::OPS.contains(&op) => match &ctx.restarts {
            Some(r) => r.answer(op, line).await,
            None => Err("this node doesn't restart sessions".into()),
        },
        // garbage collection now, as the 6-hourly one (`pointman gc`): only from this socket
        "node.gc" => match &ctx.reports {
            Some(r) => {
                let dry_run = socketwire::read::<SocketNodeGcRequest>(line).is_ok_and(|g| g.dry_run == Some(true));
                let (r, said) = (r.clone(), r.roster().await);
                let done = tokio::task::spawn_blocking(move || r.gc(dry_run, said)).await.map_err(|e| e.to_string())?;
                Ok(done.line())
            }
            None => Err("this node doesn't collect what agents leave (it runs without --reports)".into()),
        },
        // an extension's command, or a wait on its events, from this machine (EXT-23): only from this socket
        op if crate::extensions::local::OPS.contains(&op) => match &ctx.extensions {
            Some(x) => Ok(x.local(op, line).await),
            None => Ok(socketwire::answer(
                &SocketFailure {
                    error: "this node runs no extensions".into(),
                    code: Some("not_found".into()),
                    ..Default::default()
                },
                &[],
            )),
        },
        // a Claude Code session's hook: what it's doing now (status.rs)
        "session.report" => {
            let req = socketwire::read::<SocketSessionReportRequest>(line).map_err(|e| bad("not a report", e))?;
            let report = req.report.into_option().ok_or("not a report: missing field `report`")?;
            Ok(socketwire::answer(&ctx.status.report(report)?, &[]))
        }
        // the board's channel put a post into an agent's session: that post's channel is its latest (EXT-131)
        "session.channel" => {
            let req = socketwire::read::<SocketSessionChannelRequest>(line).map_err(|e| bad("not an op line", e))?;
            let channel = req.channel.as_option().and_then(|c| crate::jobs::id_number(&c.id));
            let channel = channel.and_then(|c| u64::try_from(c).ok()).filter(|c| *c != 0).ok_or("no channel")?;
            let moved = ctx.note_channel.as_ref().is_some_and(|note| note(&req.agent.name, channel));
            if moved {
                info!("session.channel: @{}'s latest channel is {channel} now (the board's channel)", req.agent.name);
            }
            Ok(socketwire::answer(&SocketSessionChannelAnswer { ok: true, moved, ..Default::default() }, &[]))
        }
        "session.list" => Ok(socketwire::answer(&ctx.sessions.list_sessions().await?, &[])),
        "session.start" => {
            let req = socketwire::read::<SocketSessionStartRequest>(line).map_err(|e| bad("not an op line", e))?;
            Ok(socketwire::answer(&ctx.sessions.start_session(&req).await?, &[]))
        }
        "session.status" | "session.stop" | "session.prompt" => {
            let handle = |e| bad("not an op line", e);
            match op {
                "session.status" => {
                    let req = socketwire::read::<SocketHandleRequest>(line).map_err(handle)?;
                    Ok(socketwire::answer(&ctx.sessions.session_status(&req.agent.name)?, &["pane"]))
                }
                "session.stop" => {
                    let req = socketwire::read::<SocketHandleRequest>(line).map_err(handle)?;
                    Ok(socketwire::answer(&ctx.sessions.stop_session(&req.agent.name).await?, &[]))
                }
                _ => {
                    let req = socketwire::read::<SocketSessionPromptRequest>(line).map_err(handle)?;
                    Ok(socketwire::answer(&ctx.sessions.prompt_session(&req.agent.name, &req.text).await?, &[]))
                }
            }
        }
        // a person's `pm` on this machine, in an agent's session: its screen and their keys (PT-12)
        "session.screen" => {
            let req = socketwire::read::<SocketSessionScreenRequest>(line).map_err(|e| bad("not an op line", e))?;
            Ok(socketwire::answer(&ctx.sessions.screen_session(&req.pane)?, &[]))
        }
        "session.keys" => {
            let req = socketwire::read::<SocketSessionKeysRequest>(line).map_err(|e| bad("not an op line", e))?;
            Ok(socketwire::answer(&ctx.sessions.keys_session(&req.pane, &req.keys).await?, &[]))
        }
        other => Err(format!("no op {other:?}")),
    }
}

/// An `update`'s kinds are the node's own, in place of `--kinds`: what its flags and its extensions add
/// stays (ttydirect, thread 6653 [7869]: an update on mac-m4 dropped rota's, github's and `pane.open`).
fn change_kinds(change: OfferChange, ctx: &Ctx) -> (Offer, bool) {
    let Some(kinds) = change.kinds else { return ctx.stream.change_offer(change) };
    let own = clean_kinds(kinds.into_iter().chain(ctx.added_kinds.iter().cloned()));
    match &ctx.extensions {
        Some(x) => x.set_base_kinds(own),
        None => {
            ctx.stream.change_offer(OfferChange { kinds: Some(own), extensions: change.extensions, harnesses: None })
        }
    }
}

/// 401 for an MCP call with no `authorization`: as a JSON-RPC error when it's a request (so the
/// session sees why), nothing more for a notification.
fn refused(req: &Call) -> String {
    const WHY: &str = "no authorization: a session calls the board with its own token (MB_TOKEN), never as the node";
    let rpc_id = req.body.as_deref().and_then(|b| {
        let v: serde_json::Value = serde_json::from_str(b.get()).ok()?;
        v.get("method")?;
        v.get("id").cloned()
    });
    let body = rpc_id.map(|id| {
        let e = serde_json::json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32001, "message": WHY}});
        serde_json::value::to_raw_value(&e).expect("always encodes")
    });
    encode(&req.id, 401, body.as_deref(), Some(WHY.into()))
}

/// What the node answers a call line with: `{id, status, body, error?}`, `id` and `body` null when there's none.
fn encode(id: &Value, status: u16, body: Option<&RawValue>, error: Option<String>) -> String {
    let a = SocketCallAnswer {
        id: Some(socketwire::pb_value(id)).into(),
        status: status.into(),
        body: body.map(|b| b.get().to_string()),
        error,
        ..Default::default()
    };
    socketwire::answer(&a, &["body"]).to_json()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions;
    use crate::stream::Stream;
    use serde_json::Value;
    use std::time::Duration;

    /// A live session in a call (VOICE-33): its `look` is answered by the node, never sent to core, and its tool list
    /// gains `look` after core's tools. Any other session's call to `look` is core's, as any tool.
    #[tokio::test]
    async fn a_session_in_a_call_looks_on_its_node() {
        let s = Stream::with_wait(Duration::from_millis(50), crate::proto::Offer::default());
        let dir = std::env::temp_dir().join(format!("pointman-node-sock-look-{}", std::process::id()));
        let sessions = Sessions::new(sessions::Options {
            state_dir: dir.clone(),
            exe: "pointman-node".into(),
            node_exe: "pointman-node".into(),
            shell: "/bin/sh".into(),
            settle: Duration::from_secs(1),
            alone: Duration::from_secs(5),
            starts_within: crate::sessions::STARTS_WITHIN,
        });
        let sight = crate::call_sight::Sight::new();
        sight.set_sessions(Arc::new(|session: &str| (session == "sess-1").then_some(7)));
        sight.joined(7, "call_2");
        let ctx = Ctx {
            stream: s.clone(),
            vault: Vault::new(dir.join("k"), "studio".into(), dir.clone()),
            sessions,
            machine: "studio".into(),
            extensions: None,
            added_kinds: vec![],
            moves: None,
            restarts: None,
            status: crate::status::Status::new(None),
            reports: None,
            sight: Some(sight),
            note_channel: None,
        };
        let call = |session: &str| {
            let body = serde_json::json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call",
                                          "params": {"name": "look", "arguments": {}}});
            serde_json::json!({"id": 9, "headers": {"Authorization": "Bearer s", "X-MB-Session": session}, "body": body})
                .to_string()
        };
        let v: Value = serde_json::from_str(&answer(&call("sess-1"), &ctx).await).unwrap();
        assert_eq!((v["id"].clone(), v["status"].clone()), (serde_json::json!(9), serde_json::json!(200)));
        assert_eq!(
            v["body"],
            serde_json::json!({"jsonrpc": "2.0", "id": 4,
                               "result": {"content": [{"type": "text", "text": "nothing is shared"}], "isError": false}})
        );
        // not in a call: core's (which isn't connected here)
        let v: Value = serde_json::from_str(&answer(&call("sess-2"), &ctx).await).unwrap();
        assert_eq!(v["status"], 503);
    }

    #[tokio::test]
    async fn bad_lines_and_down_streams_get_answers() {
        let s = Stream::with_wait(Duration::from_millis(50), crate::proto::Offer::default());
        let dir = std::env::temp_dir().join(format!("pointman-node-sock-v-{}", std::process::id()));
        let vault = Vault::new(dir.join("k"), "studio".into(), dir.clone());
        let sessions = Sessions::new(sessions::Options {
            state_dir: dir.clone(),
            exe: "pointman-node".into(),
            node_exe: "pointman-node".into(),
            shell: "/bin/sh".into(),
            settle: Duration::from_secs(1),
            alone: Duration::from_secs(5),
            starts_within: crate::sessions::STARTS_WITHIN,
        });
        let status = crate::status::Status::new(None);
        let noted: Arc<std::sync::Mutex<Vec<(String, u64)>>> = Arc::default();
        let note: NoteChannel = {
            let noted = noted.clone();
            Arc::new(move |handle: &str, channel: u64| {
                noted.lock().unwrap().push((handle.to_string(), channel));
                handle == "scene"
            })
        };
        let ctx = Ctx {
            stream: s.clone(),
            vault,
            sessions,
            machine: "studio".into(),
            extensions: None,
            added_kinds: vec!["health.check".into()],
            moves: None,
            restarts: None,
            status,
            reports: None,
            sight: None,
            note_channel: Some(note),
        };
        let v: Value = serde_json::from_str(&answer("nope", &ctx).await).unwrap();
        assert_eq!((v["status"].as_u64(), v["id"].is_null()), (Some(400), true));
        let five = r#"{"id": 5, "headers": {"Authorization": "Bearer s"}, "body": {"jsonrpc": "2.0"}}"#;
        let v: Value = serde_json::from_str(&answer(five, &ctx).await).unwrap();
        assert_eq!(v["id"], 5);
        assert_eq!(v["status"], 503);
        assert!(v["error"].as_str().unwrap().contains("isn't connected"));
        let v: Value =
            serde_json::from_str(&answer(r#"{"id": 6, "update": {"kinds": ["node_ping", "rescan"]}}"#, &ctx).await)
                .unwrap();
        assert_eq!(
            v,
            serde_json::json!({"id": 6, "status": 200,
                                         "body": {"kinds": ["node_ping", "rescan", "health.check"], "extensions": [], "sent": false}})
        );
        // no authorization: refused here, never sent as the node
        let bare = r#"{"id": 11, "headers": {}, "body": {"jsonrpc": "2.0", "id": 4, "method": "tools/list"}}"#;
        let v: Value = serde_json::from_str(&answer(bare, &ctx).await).unwrap();
        assert_eq!((v["id"].clone(), v["status"].clone()), (serde_json::json!(11), serde_json::json!(401)));
        assert_eq!(
            (v["body"]["id"].clone(), v["body"]["error"]["code"].clone()),
            (serde_json::json!(4), serde_json::json!(-32001))
        );
        let note = r#"{"id": 12, "body": {"jsonrpc": "2.0", "method": "notifications/initialized"}}"#;
        let v: Value = serde_json::from_str(&answer(note, &ctx).await).unwrap();
        assert_eq!((v["status"].clone(), v["body"].clone()), (serde_json::json!(401), Value::Null));
        // ops: no session yet, so nothing is there (and nothing is started)
        let v: Value = serde_json::from_str(&answer(r#"{"id": 7, "op": "session.list"}"#, &ctx).await).unwrap();
        assert_eq!(v, serde_json::json!({"id": 7, "ok": true, "sessions": []}));
        let v: Value = serde_json::from_str(
            &answer(r#"{"id": 8, "op": "session.status", "agent": {"name": "scene"}, "thread": 3}"#, &ctx).await,
        )
        .unwrap();
        assert_eq!(v, serde_json::json!({"id": 8, "ok": true, "pane": null, "state": "missing"}));
        let v: Value = serde_json::from_str(
            &answer(r#"{"id": 9, "op": "session.status", "agent": {"name": "Bad"}, "thread": 3}"#, &ctx).await,
        )
        .unwrap();
        assert!(v["error"].as_str().unwrap().starts_with("handle"));
        let v: Value = serde_json::from_str(&answer(r#"{"id": 10, "op": "session.nope"}"#, &ctx).await).unwrap();
        assert_eq!(v["error"], "no op \"session.nope\"");
        // node health (MB-50): this node's parts, for the Python node's report; no sessions yet
        let v: Value = serde_json::from_str(&answer(r#"{"id": 13, "op": "node.health"}"#, &ctx).await).unwrap();
        let parts = v["parts"].as_array().unwrap();
        assert_eq!((v["id"].clone(), parts.len()), (serde_json::json!(13), 2));
        assert_eq!((parts[0]["id"].as_str(), parts[0]["parent"].as_str()), (Some("node/pointman-node"), Some("node")));
        assert_eq!(parts[0]["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!((parts[1]["id"].as_str(), parts[1]["state"].as_str()), (Some("node/sessions"), Some("ok")));
        assert!(parts[1]["why"].as_str().unwrap().starts_with("none yet"));
        let fix = r#"{"id": 14, "op": "node.fix", "part": "node/sessions", "action": "restart"}"#;
        let v: Value = serde_json::from_str(&answer(fix, &ctx).await).unwrap();
        assert!(v["error"].as_str().unwrap().contains("nothing to restart for node/sessions"));
        // a hook's report (status.rs takes it), and one that isn't
        let report = r#"{"id": 15, "op": "session.report", "report": {"event": "Stop", "session_id": "s1", "seq": 5}}"#;
        let v: Value = serde_json::from_str(&answer(report, &ctx).await).unwrap();
        assert_eq!(v, serde_json::json!({"id": 15, "ok": true, "applied": true}));
        let v: Value = serde_json::from_str(&answer(r#"{"id": 16, "op": "session.report"}"#, &ctx).await).unwrap();
        assert!(v["error"].as_str().unwrap().starts_with("not a report"));
        // the board's channel put a post into a session: the agent's latest channel moves (EXT-131), and an agent the
        // node didn't start stays as it is
        let moved = r#"{"id": 17, "op": "session.channel", "agent": {"name": "scene"}, "channel": {"id": "ch_77"}}"#;
        let v: Value = serde_json::from_str(&answer(moved, &ctx).await).unwrap();
        assert_eq!(v, serde_json::json!({"id": 17, "ok": true, "moved": true}));
        let other = r#"{"id": 18, "op": "session.channel", "agent": {"name": "james"}, "channel": {"id": "ch_78"}}"#;
        let v: Value = serde_json::from_str(&answer(other, &ctx).await).unwrap();
        assert_eq!(v, serde_json::json!({"id": 18, "ok": true, "moved": false}));
        let none = r#"{"id": 19, "op": "session.channel", "agent": {"name": "scene"}}"#;
        let v: Value = serde_json::from_str(&answer(none, &ctx).await).unwrap();
        assert_eq!(v["error"], "no channel");
        assert_eq!(*noted.lock().unwrap(), vec![("scene".to_string(), 77), ("james".to_string(), 78)]);
    }

    #[cfg(unix)]
    #[test]
    fn bind_is_private_and_replaces_stale_sockets() {
        let dir = std::env::temp_dir().join(format!("pointman-node-sock-{}", std::process::id()));
        let path = dir.join("sub/node.sock");
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let l = bind(&path).unwrap();
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
            // a live listener isn't replaced
            assert!(bind(&path).is_err());
            drop(l);
            // a stale one is
            let _l = bind(&path).unwrap();
        });
        std::fs::remove_dir_all(dir).ok();
    }

    /// Which session calls are sent again after a drop (MB-1125): reads and keyed writes; a keyed write without its
    /// own request_id gets one from the node, one with its own keeps it; anything else fails as before.
    #[test]
    fn resends_are_for_reads_and_writes_core_makes_once() {
        let rpc = |name: &str, args: &str| {
            let body = format!(
                r#"{{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{{"name":"{name}","arguments":{args}}}}}"#
            );
            let rpc: Rpc = serde_json::from_str(&body).unwrap();
            resend_plan(&rpc, Some(&RawValue::from_string(body).unwrap()))
        };
        let given = |name: &str, args: &str| {
            let (resend, keyed) = rpc(name, args);
            (resend, keyed.is_some())
        };
        let (resend, keyed) = rpc("create_post", r#"{"in_thread":"post_1"}"#);
        let keyed: Value = serde_json::from_str(keyed.expect("given a key").get()).unwrap();
        let key = keyed["params"]["arguments"]["request_id"].as_str().unwrap();
        assert!(resend && key.starts_with("node-") && key.len() == 37, "{key}");
        assert_eq!(keyed["params"]["arguments"]["in_thread"], "post_1");
        assert_eq!(given("create_job", r#"{"kind":"x","request_id":"mine"}"#), (true, false), "its own key kept");
        assert_eq!(given("get_post", "{}"), (true, false));
        assert_eq!(given("list_runs", "{}"), (true, false));
        assert_eq!(given("take_inbox", "{}"), (false, false), "taking marks what it gave");
        assert_eq!(given("create_task", "{}"), (false, false), "no request_id: fails as before");
        assert_eq!(given("update_task", "{}"), (false, false));
        let init: Rpc = serde_json::from_str(r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{}}"#).unwrap();
        assert!(resend_plan(&init, None).0);
    }
}
