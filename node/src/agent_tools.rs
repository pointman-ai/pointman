//! The `[[tools]]` of the extensions running on this node (EXT-108, docs/dev/extensions.md): every agent session served
//! through the node's relay lists them as tools of the board's own `pointman` server (so `--allowedTools mcp__pointman`
//! covers them, with no prompt), whatever its `tools` setting. A call makes the tool's command a job on this machine, as
//! the session's agent and through core's own `create_job`, so lanes, audit and job lists are as for any job.
//!
//! - **Listed** after core's and the node's own (socket.rs): name as declared, its description, the command's `params`
//!   as the input schema. A name core, the node or another extension has is left out (extensions/mod.rs, `agent_tools`).
//! - **Called:** `returns = "accepted"` answers with the job's id at once. `result` waits for the job, which this node
//!   itself does: [`ended`] (jobs.rs) tells it when the job is over, so there's nothing to poll.
//! - **On another machine** (EXT-238): a `machine = true` tool takes an optional `machine`, which the node takes out
//!   of the arguments and gives create_job. Core tells this node when such a job ends (stream.rs, a `job_ended` frame
//!   into the same [`ended`]). A frame can be missed, and an older core sends none: the call then asks GetJob as the
//!   session's agent, [`ASK_FIRST`] after it began waiting, at each reconnect, and every [`ASK_EVERY`] at the least.
//! - **No second word on it** (EXT-245): a `result` call tells create_job how long it waits (`waited_for`), and core
//!   posts the agent no notice for a job that ends within it. A call that stops waiting without handing its answer
//!   over (it gave up, or its session had gone) says so on the job ([`unheard`]), and core's notice comes after all.

use std::collections::{HashSet, VecDeque};
use std::sync::Mutex;
use std::time::Duration;

use serde_json::value::RawValue;
use serde_json::{json, Value};
use tokio::sync::{watch, Notify};

use crate::extensions::AgentTool;
use crate::socket::Ctx;

/// Marks a tool this node added to a list, so the relay's copy of core's list (relay.rs) is kept without it.
const MARK: &str = "pointman/served-by";

/// How long a `result` call waits for its job before it says where the job is and gives up waiting.
const WAIT: Duration = Duration::from_secs(600);
/// How long a call waits for another machine's job before it first asks GetJob, when no frame has said it ended.
const ASK_FIRST: Duration = Duration::from_secs(3);
/// The longest it then goes between asks: each wait is twice the last, up to this.
const ASK_EVERY: Duration = Duration::from_secs(15);
/// How many ended jobs are remembered, for a call that asks after its job has ended.
const KEPT: usize = 256;
/// The most of a result that goes to the agent as text.
const MAX_TEXT: usize = 100_000;

/// Core's tool names as the last list had them: what an extension's tool may not take.
static CORE: Mutex<Option<HashSet<String>>> = Mutex::new(None);

/// How a job ended, as its node reported it.
#[derive(Debug, Clone, PartialEq)]
struct Ended {
    status: String,
    message: String,
    result: Option<Value>,
}

#[derive(Default)]
struct Done {
    jobs: VecDeque<(i64, Ended)>,
}

static DONE: Mutex<Done> = Mutex::new(Done { jobs: VecDeque::new() });
static CHANGED: Notify = Notify::const_new();
/// The stream is back (stream.rs): a `job_ended` may have been missed while it was down.
static BACK: Notify = Notify::const_new();

/// The stream to core is up again: each call waiting on another machine's job asks GetJob now.
pub fn reconnected() {
    BACK.notify_waiters();
}

/// A job of this node's is over (jobs.rs): a call waiting on it hears. Not for one that goes back in the queue.
pub fn ended(id: i64, status: &str, message: &str, result: Option<&Value>) {
    if status == "queued" {
        return;
    }
    let mut done = DONE.lock().unwrap();
    if done.jobs.len() == KEPT {
        done.jobs.pop_front();
    }
    done.jobs.push_back((id, Ended { status: status.into(), message: message.into(), result: result.cloned() }));
    drop(done);
    CHANGED.notify_waiters();
}

fn ended_of(id: i64) -> Option<Ended> {
    DONE.lock().unwrap().jobs.iter().rev().find(|(i, _)| *i == id).map(|(_, e)| e.clone())
}

/// The job, waited for up to `limit`.
async fn wait_for(id: i64, limit: Duration) -> Option<Ended> {
    let until = tokio::time::Instant::now() + limit;
    loop {
        let changed = CHANGED.notified();
        tokio::pin!(changed);
        changed.as_mut().enable();
        if let Some(e) = ended_of(id) {
            return Some(e);
        }
        if tokio::time::timeout_at(until, changed).await.is_err() {
            return ended_of(id);
        }
    }
}

/// Another machine's job, waited for up to `limit`: a `job_ended` frame into [`ended`], else what GetJob says, asked
/// [`ASK_FIRST`] after the wait began, when the stream comes back, and then at twice the last wait, [`ASK_EVERY`] at most.
async fn wait_remote(
    ctx: &Ctx,
    headers: &std::collections::BTreeMap<String, String>,
    id: i64,
    limit: Duration,
) -> Option<Ended> {
    let until = tokio::time::Instant::now() + limit;
    let (mut pause, mut workspace) = (ASK_FIRST, None);
    loop {
        let left = until.saturating_duration_since(tokio::time::Instant::now());
        let told = tokio::select! {
            e = wait_for(id, pause.min(left)) => e,
            _ = BACK.notified() => None,
        };
        if told.is_some() {
            return told;
        }
        if let Some(e) = asked(ctx, headers, id, &mut workspace).await {
            return Some(e);
        }
        if tokio::time::Instant::now() >= until {
            return ended_of(id);
        }
        pause = (pause * 2).min(ASK_EVERY);
    }
}

/// GetJob as the session's agent: how the job ended, or None while it hasn't (or core can't say now). Its workspace
/// is the one of the agent's that has the job, found once and kept in `workspace`.
async fn asked(
    ctx: &Ctx,
    headers: &std::collections::BTreeMap<String, String>,
    id: i64,
    workspace: &mut Option<String>,
) -> Option<Ended> {
    let get = |path: String| async move {
        let reply = ctx.stream.call("GET", &path, &serde_json::Map::new(), headers, None).await.ok()?;
        (reply.status == 200).then_some(())?;
        serde_json::from_str::<Value>(reply.body.as_deref()?.get()).ok()
    };
    let known: Vec<String> = match workspace {
        Some(w) => vec![w.clone()],
        None => get("/v1/me".into()).await?["me"]["workspaces"]
            .as_array()?
            .iter()
            .filter_map(|w| w["id"].as_str().map(str::to_string))
            .collect(),
    };
    for w in known {
        let Some(got) = get(format!("/v1/workspaces/{w}/jobs/job_{id}")).await else { continue };
        *workspace = Some(w);
        return ended_as(&got["job"]);
    }
    None
}

/// A Job, as GetJob's JSON has it, once it's over: its state's word, its message, and what its result's one member
/// holds (an extension's command's own answer).
fn ended_as(job: &Value) -> Option<Ended> {
    let status = match job["state"].as_str()? {
        "STATE_DONE" => "done",
        "STATE_FAILED" => "failed",
        "STATE_CANCELLED" => "cancelled",
        _ => return None,
    };
    let result = job["result"].as_object().and_then(|r| r.values().next()).cloned();
    Some(Ended { status: status.into(), message: job["message"].as_str().unwrap_or_default().into(), result })
}

/// The tools of the extensions running here that a list of core's gains, given the names that list has.
fn open(ctx: &Ctx, taken: &[String]) -> Vec<AgentTool> {
    ctx.extensions.as_ref().map(|x| x.agent_tools(taken)).unwrap_or_default()
}

fn node_names(core: &HashSet<String>) -> Vec<String> {
    core.iter().cloned().chain(crate::node_tools::NAMES.iter().map(|n| n.to_string())).collect()
}

/// Core's tool list (already with the node's own) with the running extensions' tools after it; as it is when it isn't
/// a list or nothing is to be added.
pub fn with_agent_tools(ctx: &Ctx, body: Option<Box<RawValue>>) -> Option<Box<RawValue>> {
    let Some(mut v) = body.as_deref().and_then(|b| serde_json::from_str::<Value>(b.get()).ok()) else { return body };
    let Some(tools) = v.pointer_mut("/result/tools").and_then(Value::as_array_mut) else { return body };
    let core: HashSet<String> =
        tools.iter().filter(|t| t[MARK].is_null()).filter_map(|t| t["name"].as_str().map(str::to_string)).collect();
    *CORE.lock().unwrap() = Some(core.clone());
    let ours = open(ctx, &node_names(&core));
    if ours.is_empty() {
        return body;
    }
    tools.extend(ours.iter().map(
        |t| json!({"name": t.name, "description": t.description, "inputSchema": t.schema, "_meta": {MARK: "node"}}),
    ));
    serde_json::value::to_raw_value(&v).ok().or(body)
}

/// Whether a relay's list entry is one this node added.
pub fn is_served(tool: &Value) -> bool {
    !tool["_meta"][MARK].is_null()
}

/// A session's tools/call: the MCP result when `name` is a tool of a running extension, else None (core's).
/// `headers` are the session's own, so core takes the job as its agent's.
pub async fn call(
    ctx: &Ctx,
    headers: &std::collections::BTreeMap<String, String>,
    name: &str,
    arguments: &Value,
    gone: &watch::Receiver<bool>,
) -> Option<Value> {
    // POINTMAN_TOOL_WAIT_MS (tests): a wait short enough to see a call give up
    let wait = std::env::var("POINTMAN_TOOL_WAIT_MS").ok().and_then(|v| v.parse().ok()).map(Duration::from_millis);
    call_within(ctx, headers, name, arguments, wait.unwrap_or(WAIT), gone).await
}

async fn call_within(
    ctx: &Ctx,
    headers: &std::collections::BTreeMap<String, String>,
    name: &str,
    arguments: &Value,
    limit: Duration,
    gone: &watch::Receiver<bool>,
) -> Option<Value> {
    let known = CORE.lock().unwrap().clone();
    let core = match known {
        Some(c) => c,
        // no list has passed through since this node started: core's names first, so a tool named like one of
        // core's is core's. If core can't say, core answers the call.
        None => core_names(ctx, headers).await?,
    };
    let tool = open(ctx, &node_names(&core)).into_iter().find(|t| t.name == name)?;
    let mut args = match arguments {
        Value::Null => json!({}),
        a if a.is_object() => a.clone(),
        _ => return Some(said("the tool's arguments are an object", true)),
    };
    // a `machine = true` tool's `machine` is the node's, never the command's: this machine when it's left out
    let machine = match tool.machine.then(|| args.as_object_mut().and_then(|a| a.remove("machine"))).flatten() {
        None | Some(Value::Null) => ctx.machine.clone(),
        Some(Value::String(m)) if !m.trim().is_empty() => m.trim().to_string(),
        Some(_) => return Some(said(&format!("{name}: machine is a machine's name"), true)),
    };
    let remote = !machine.eq_ignore_ascii_case(&ctx.machine);
    // the board's create_job, as this session's agent, for that machine
    let mut ask = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "create_job",
        "arguments": {"kind": tool.kind, "params": {"extension": args}, "machine": machine}}});
    if tool.waits {
        // this call hands the job's answer over itself: core posts no notice of an end within the wait (EXT-245)
        ask["params"]["arguments"]["waited_for"] = format!("{}s", limit.as_secs_f64()).into();
    }
    let ask = serde_json::value::to_raw_value(&ask).expect("always encodes");
    let reply = match ctx.stream.call("POST", "/mcp", &serde_json::Map::new(), headers, Some(&ask)).await {
        Ok(r) => r,
        Err(e) => return Some(said(&format!("{name}: {}", e.message()), true)),
    };
    let answered: Option<Value> =
        reply.body.as_deref().and_then(|b| serde_json::from_str::<Value>(b.get()).ok()).and_then(|v| {
            v.get("result").cloned().or_else(|| v.pointer("/error/message").map(|m| said(&text_of(m), true)))
        });
    let Some(answered) = answered else {
        return Some(said(&format!("{name}: the board answered {} without a job", reply.status), true));
    };
    // what core says of a request it refused (the command's params, a machine not running it): as it says it
    if answered["isError"] == true {
        return Some(answered);
    }
    let words = answered["content"][0]["text"].as_str().unwrap_or_default();
    let Some(id) = job_id(words) else {
        return Some(said(&format!("{name}: the board gave no job id: {words}"), true));
    };
    if !tool.waits {
        return Some(said(
            &format!("{name} accepted: job_{id} on {machine}. get_job(job_{id}) says how it goes."),
            false,
        ));
    }
    let over = if remote { wait_remote(ctx, headers, id, limit).await } else { wait_for(id, limit).await };
    if over.is_none() || *gone.borrow() {
        // on its own, so a core that can't be reached now never holds up the call's answer
        let stream = ctx.stream.clone();
        tokio::spawn(async move { unheard(&stream, id).await });
    }
    Some(match over {
        None => {
            said(&format!("{name}: job_{id} is still going on {machine}. get_job(job_{id}) says how it ends."), false)
        }
        Some(e) if e.status == "done" => said(&result_text(&e), false),
        Some(e) => said(&format!("{name}: job_{id} {}: {}", e.status, e.message), true),
    })
}

/// A call stopped waiting for job `id` without handing its answer over: it gave up, or its session had gone by then.
/// Core is told, so the notice it held back for the call is posted to the agent: now if the job has ended, else
/// when it does (EXT-245).
async fn unheard(stream: &crate::stream::Stream, id: i64) {
    let path = format!("/v1/node/requests/{id}");
    crate::jobs::patch(stream, &path, &json!({"unheard": true}), &format!("job {id}'s answer unheard")).await;
}

/// Core's tool names, from one `tools/list` over `/mcp` with the session's headers (and kept as the last list's are).
async fn core_names(
    ctx: &Ctx,
    headers: &std::collections::BTreeMap<String, String>,
) -> Option<HashSet<String>> {
    let ask = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
    let ask = serde_json::value::to_raw_value(&ask).ok()?;
    let reply = ctx.stream.call("POST", "/mcp", &serde_json::Map::new(), headers, Some(&ask)).await.ok()?;
    let v: Value = serde_json::from_str(reply.body.as_deref()?.get()).ok()?;
    let core: HashSet<String> = v
        .pointer("/result/tools")?
        .as_array()?
        .iter()
        .filter(|t| t[MARK].is_null())
        .filter_map(|t| t["name"].as_str().map(str::to_string))
        .collect();
    if core.is_empty() {
        return None;
    }
    *CORE.lock().unwrap() = Some(core.clone());
    Some(core)
}

/// The job's number in create_job's words (`id: job_812`).
fn job_id(words: &str) -> Option<i64> {
    words.lines().find_map(|l| l.trim().strip_prefix("id:")?.trim().strip_prefix("job_")?.trim().parse().ok())
}

fn text_of(v: &Value) -> String {
    v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())
}

/// What a finished job gave: its `text`, else its result as JSON, else its message.
fn result_text(e: &Ended) -> String {
    let text = match &e.result {
        Some(Value::Object(o)) if o.get("text").is_some_and(Value::is_string) => text_of(&o["text"]),
        Some(Value::Null) | None => e.message.clone(),
        Some(r) => serde_json::to_string_pretty(r).unwrap_or_else(|_| r.to_string()),
    };
    if text.chars().count() > MAX_TEXT {
        let cut: String = text.chars().take(MAX_TEXT).collect();
        return format!("{cut}\n… (cut at {MAX_TEXT} characters)");
    }
    text
}

fn said(text: &str, error: bool) -> Value {
    json!({"content": [{"type": "text", "text": text}], "isError": error})
}

#[cfg(test)]
mod tests;
