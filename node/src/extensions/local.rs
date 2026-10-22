//! Something on this machine reaching an extension through the node's socket (docs/dev/review.md, "The node's
//! socket"; EXT-23): the Neovim plugin, `pm review` or a script. Two ops, for any extension, since the node names
//! none:
//!
//! - **`ext.call {extension, kind, params}`** runs one of its `[[commands]]`, its params checked against the command's
//!   schema first ([`super::schema`]), and answers `{ok: true, result}` with what `done` gave, or `{error, code}`
//!   with what `failed` said. It waits [`CALL_WAIT`] (the command goes on after). The node's log has a line for each
//!   call that runs: which command, and how it went. Nothing goes to core: the socket is
//!   this machine's user's alone, so it runs as the machine, as `pointman` there does. Its outputs aren't published.
//! - **`ext.wait {extension, event, key?, since, timeout?}`** answers `{ok: true, data}` once the latest of that event
//!   (by `key`'s value, for one its `[[events]]` keys) has `data.rev` above `since`, at once if it already has. Else,
//!   at its timeout (60 s, or `timeout` seconds from 1 to 60), the latest with `timeout: true`, or `data: null` when
//!   there's none yet. The caller asks again, so it survives a restart of the node or the extension.
//!
//! The codes are review.md's: `not_found` (no such extension running, command or event), `invalid` (params that
//! don't check, or a line that doesn't say what it needs), `timeout`, and whatever word the extension's `failed` gave.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use tokio::sync::watch;
use tracing::{debug, info};

use super::{schema, Extensions};

/// How long `ext.call` waits for a command's answer.
pub const CALL_WAIT: Duration = Duration::from_secs(60);
/// How long `ext.wait` waits, unless it asks for less.
pub const EVENT_WAIT: Duration = Duration::from_secs(60);
/// How long a call waits for an extension that's starting (just restarted, or moved to a new version).
const START_WAIT: Duration = Duration::from_secs(5);

/// The socket's ops this module answers.
pub const OPS: &[&str] = &["ext.call", "ext.wait"];

static CALLS: AtomicU64 = AtomicU64::new(0);

fn fail(code: &str, error: impl Into<String>) -> Value {
    json!({"error": error.into(), "code": code})
}

fn text<'a>(line: &'a Value, field: &str) -> Result<&'a str, Value> {
    line.get(field)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| fail("invalid", format!("say which {field}")))
}

impl Extensions {
    /// One socket line with `op` `ext.call` or `ext.wait`: the fields of its answer (the socket adds `id`).
    pub async fn local(&self, op: &str, line: &str) -> Value {
        let line: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => return fail("invalid", format!("not a JSON line: {e}")),
        };
        let out = match op {
            "ext.call" => self.call_local(&line).await,
            _ => self.wait_local(&line).await,
        };
        out.unwrap_or_else(|e| e)
    }

    async fn call_local(&self, line: &Value) -> Result<Value, Value> {
        let extension = text(line, "extension")?;
        let kind = text(line, "kind")?;
        let params = line.get("params").cloned().unwrap_or_else(|| json!({}));
        let host =
            self.host(extension).ok_or_else(|| fail("not_found", format!("no extension {extension} runs here")))?;
        let command = host
            .manifest
            .command(kind)
            .ok_or_else(|| fail("not_found", format!("{kind} isn't a command of {extension}")))?;
        if let Some(s) = command.params_schema() {
            schema::check(&s, &params).map_err(|why| fail("invalid", why))?;
        }
        if !host.wait_ready(START_WAIT).await {
            let why = host.error().unwrap_or_else(|| "it's starting".into());
            return Err(fail("not_found", format!("{extension} isn't running: {why}")));
        }
        let at = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or_default();
        let cid = format!("local-{at}-{}", CALLS.fetch_add(1, Ordering::Relaxed));
        let (what, began) = (format!("{extension} {kind}"), std::time::Instant::now());
        let kind = kind.to_string();
        // its own task, so a call that outlasts the wait still finishes (and tidies up) in the extension; the
        // sender is kept with it, since a dropped one reads as "cancel"
        let run = tokio::spawn(async move {
            let (_keep, cancel) = watch::channel(false);
            host.run(&kind, params, &cid, &|_, _, _| {}, cancel, START_WAIT).await
        });
        let out = match tokio::time::timeout(CALL_WAIT, run).await {
            Ok(Ok(Ok(done))) => Ok(json!({"ok": true, "result": done.result})),
            Ok(Ok(Err(e))) => {
                let mut out = json!({"error": e.message});
                if let Some(code) = e.code {
                    out["code"] = json!(code);
                }
                Err(out)
            }
            Ok(Err(e)) => Err(json!({"error": format!("the call stopped: {e}")})),
            Err(_) => Err(fail("timeout", format!("no answer in {} s: it goes on", CALL_WAIT.as_secs()))),
        };
        // core's request log never sees a local call, so the node's log is the record of what ran here: what and
        // how it went, never its params (patchbay, thread 17734 [17777])
        let how = match &out {
            Ok(_) => "ok",
            Err(e) => e.get("code").and_then(Value::as_str).unwrap_or("failed"),
        };
        info!("ext.call {what}: {how} in {} ms", began.elapsed().as_millis());
        out
    }

    async fn wait_local(&self, line: &Value) -> Result<Value, Value> {
        let extension = text(line, "extension")?;
        let event = text(line, "event")?;
        let key = line.get("key").and_then(Value::as_str).filter(|k| !k.is_empty());
        let since = line.get("since").and_then(Value::as_f64).ok_or_else(|| fail("invalid", "say since which rev"))?;
        let wait = match line.get("timeout").and_then(Value::as_f64) {
            Some(s) if (1.0..=EVENT_WAIT.as_secs_f64()).contains(&s) => Duration::from_secs_f64(s),
            Some(_) => return Err(fail("invalid", format!("timeout is 1 to {} seconds", EVENT_WAIT.as_secs()))),
            None => EVENT_WAIT,
        };
        let host =
            self.host(extension).ok_or_else(|| fail("not_found", format!("no extension {extension} runs here")))?;
        let declared =
            host.manifest.event(event).ok_or_else(|| fail("not_found", format!("{extension} has no event {event}")))?;
        match (declared.key.as_deref(), key) {
            (Some(field), None) => {
                return Err(fail("invalid", format!("{event} is kept by its {field}: say which key")))
            }
            (None, Some(_)) => return Err(fail("invalid", format!("{event} has no key"))),
            _ => {}
        }
        // subscribed before the first look, so an event between the look and the wait isn't missed
        let mut seen = host.events_seen();
        let until = tokio::time::Instant::now() + wait;
        loop {
            let latest = host.latest_event(event, key);
            if latest.as_ref().and_then(|d| d.get("rev")).and_then(Value::as_f64).is_some_and(|rev| rev > since) {
                debug!("ext.wait {extension} {event}: answered past {since}");
                return Ok(json!({"ok": true, "data": latest}));
            }
            match tokio::time::timeout_at(until, seen.changed()).await {
                Ok(Ok(())) => continue,
                // its host went (the extension stopped for good): what it last said, as a timeout
                Ok(Err(_)) | Err(_) => {
                    debug!("ext.wait {extension} {event}: timed out at {since}");
                    return Ok(json!({"ok": true, "data": latest, "timeout": true}));
                }
            }
        }
    }
}
