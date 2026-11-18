//! Commands from core: jobs from its request log, done here and reported with
//! `PATCH /v1/node/requests/{id}` (stream.md, "command: jobs from core"); and cancels, which stop them.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, value::to_raw_value, Value};
use tokio::sync::mpsc;
use tokio::task::AbortHandle;
use tokio::time::Instant;
use tracing::{info, warn};

use crate::extensions::Extensions;
use crate::jobparams;
use crate::permissions::{is_permission_kind, Permissions};
use crate::proto::{Command, Order, VERSION};
use crate::questions::{is_question_kind, Questions};
use crate::secrets::{is_secret_kind, Vault};
use crate::spawns::{is_spawn_kind, Spawns};
use crate::stream::Stream;
use crate::terminals::{is_terminal_kind, Terminals};
use crate::types::pointman::v1::{NodePingParams, NodePingResult};
use crate::wakes::{is_wake_kind, Waker};

/// How many reports a job tries before giving up (a report waits up to 30 s for the stream each
/// time, then 1, 2, 4 ... 30 s between tries: over half an hour in all).
const REPORT_TRIES: u32 = 40;

/// The longest `node_ping` will wait when asked to (`params.delay_ms`).
const MAX_PING_DELAY: Duration = Duration::from_secs(600);

/// Command ids already taken. Core sends every command still running under this node's name again
/// after a reconnect; an id seen before is the same job, never a new one.
pub struct Seen {
    ids: HashSet<i64>,
    order: VecDeque<i64>,
    cap: usize,
}

impl Seen {
    pub fn new(cap: usize) -> Self {
        Seen { ids: HashSet::new(), order: VecDeque::new(), cap }
    }

    /// True the first time an id is seen.
    pub fn insert(&mut self, id: i64) -> bool {
        if !self.ids.insert(id) {
            return false;
        }
        self.order.push_back(id);
        if self.order.len() > self.cap {
            if let Some(old) = self.order.pop_front() {
                self.ids.remove(&old);
            }
        }
        true
    }

    /// Takes an id out, so it's taken again when core sends it again: a job back in core's queue.
    pub fn forget(&mut self, id: i64) {
        if self.ids.remove(&id) {
            self.order.retain(|x| *x != id);
        }
    }
}

/// A report's message is cut to this many characters (as the Python node's `_finish`).
const MAX_MESSAGE: usize = 500;

/// The status of a job core has closed itself (a spawn's `ready` does): its end isn't reported, so
/// nothing is written over what core wrote.
pub const FINISHED_IN_CORE: &str = "finished in core";

/// What jobs need: the node's name, its stream to core, and the vault.
#[derive(Clone)]
pub struct Ctx {
    pub name: Arc<str>,
    pub stream: Arc<Stream>,
    pub vault: Arc<Vault>,
    /// Core waking resident agents (`agent.*`).
    pub waker: Option<Arc<Waker>>,
    /// Terminals from the apps (`terminal.open`).
    pub terminals: Option<Arc<Terminals>>,
    /// Agents' questions answered from the apps (`session.answer`).
    pub questions: Option<Arc<Questions>>,
    /// Extensions' commands (`rota.status`, `opendesign.make`, …) and core's `publish`/`rescan`.
    pub extensions: Option<Arc<Extensions>>,
    /// Permission rules approved from the apps (`permission.add`), into ~/.claude/settings.json.
    pub permissions: Option<Arc<Permissions>>,
    /// Agents spawned, renamed and despawned on the board (`spawn`, `rename_agent`, `despawn`).
    pub spawns: Option<Arc<Spawns>>,
    /// Node health's `health.check` and `health.fix`, once this node reports for its machine (`--reports`).
    pub health: Option<Arc<crate::health::report::Health>>,
    /// Agents registered where they run, for a person's tap (`agents.register`).
    pub register: Option<Arc<crate::register::Register>>,
    /// Moves of agents into this node that a person asked for from another machine (`agents.move`).
    pub moves: Option<Arc<crate::moves::Moves>>,
    /// The workspace's MCP servers changing (`mcp.changed`).
    pub mcp_servers: Option<Arc<crate::mcp_records::McpServers>>,
    /// Files sent node to node (`file.offer`, `file.fetch`, `file.upload`).
    pub deliveries: Option<Arc<crate::deliveries::Deliveries>>,
    /// A secret shown on a person's device, signed there (`secret.reveal`).
    pub reveals: Option<Arc<crate::reveal::Reveals>>,
    /// A workflow's `run` step: a script as its robot, with only its granted secrets (`workflow.run`).
    pub run_steps: Option<Arc<crate::workflow_run::RunSteps>>,
    /// node.toml changed from the apps (`node.settings.update`, MB-782).
    pub settings: Option<Arc<crate::nodesettings::Settings>>,
}

/// What a job ended as: PATCHed to core as is.
#[derive(Debug, PartialEq)]
pub struct Outcome {
    pub status: &'static str,
    pub message: String,
    pub result: Option<Value>,
}

/// Does one job. The kinds this node takes are the ones it says in `hello` (`--kinds`); core sends
/// no others, and anything else that arrives fails with a message.
///
/// `node_ping` answers with the node's name and version. It waits `params.delay_ms` first when
/// asked (at most ten minutes), so a job can be seen running and cancelled end to end. The vault's
/// kinds are pointman-vault's (secrets.rs).
pub async fn perform(ctx: &Ctx, cmd: &Command) -> Outcome {
    if let Some(x) = ctx.extensions.as_ref().filter(|x| x.takes(&cmd.kind)) {
        return x.perform(cmd).await;
    }
    if is_secret_kind(&cmd.kind) {
        let out = ctx.vault.run(&ctx.stream, cmd).await;
        // a secret saved for an agent: its run's trace hides it when it's read back (MB-669)
        let saved = out.result.as_ref().and_then(|r| r["path"].as_str()).filter(|_| out.status == "done");
        if let (Some(w), Some(by), Some(path), "secret_save") =
            (&ctx.waker, cmd.created_by.as_deref(), saved, cmd.kind.as_str())
        {
            w.runs.note_saved(by.trim_start_matches('@'), std::path::Path::new(path));
        }
        return out;
    }
    let missing =
        || Outcome { status: "failed", message: format!("this node doesn't do {} jobs", cmd.kind), result: None };
    if is_wake_kind(&cmd.kind) {
        return match &ctx.waker {
            Some(w) => w.perform(cmd).await,
            None => missing(),
        };
    }
    if is_terminal_kind(&cmd.kind) {
        return match &ctx.terminals {
            Some(t) => t.perform(cmd).await,
            None => missing(),
        };
    }
    if is_question_kind(&cmd.kind) {
        return match &ctx.questions {
            Some(q) => q.answer(cmd).await,
            None => missing(),
        };
    }
    if is_permission_kind(&cmd.kind) {
        return match &ctx.permissions {
            Some(p) => p.perform(cmd).await,
            None => missing(),
        };
    }
    if is_spawn_kind(&cmd.kind) {
        return match &ctx.spawns {
            Some(s) => s.perform(cmd).await,
            None => missing(),
        };
    }
    if crate::health::report::is_health_kind(&cmd.kind) {
        return match &ctx.health {
            Some(h) => h.perform(cmd).await,
            None => missing(),
        };
    }
    if crate::moves::is_move_kind(&cmd.kind) {
        return match &ctx.moves {
            Some(m) => m.perform(cmd).await,
            None => missing(),
        };
    }
    if crate::mcp_records::is_mcp_kind(&cmd.kind) {
        return match &ctx.mcp_servers {
            Some(m) => m.perform(cmd).await,
            None => missing(),
        };
    }
    if crate::deliveries::is_delivery_kind(&cmd.kind) {
        return match &ctx.deliveries {
            Some(d) => d.perform(cmd).await,
            None => missing(),
        };
    }
    if crate::reveal::is_reveal_kind(&cmd.kind) {
        return match &ctx.reveals {
            Some(r) => r.perform(cmd).await,
            None => missing(),
        };
    }
    if crate::workflow_run::is_run_step_kind(&cmd.kind) {
        return match &ctx.run_steps {
            Some(r) => r.perform(cmd).await,
            None => missing(),
        };
    }
    if crate::register::is_register_kind(&cmd.kind) {
        return match &ctx.register {
            Some(r) => r.perform(cmd).await,
            None => missing(),
        };
    }
    if crate::nodesettings::is_settings_kind(&cmd.kind) {
        return match &ctx.settings {
            Some(s) => s.perform(cmd).await,
            None => missing(),
        };
    }
    let name = &*ctx.name;
    match cmd.kind.as_str() {
        "node_ping" => {
            // read as it always was: a delay that isn't a number is no delay
            let p: NodePingParams = jobparams::lenient(&cmd.params);
            // today's milliseconds: a wait below none is none
            let ms = p.delay_ms.as_option().map(|d| d.seconds.saturating_mul(1000) + i64::from(d.nanos) / 1_000_000);
            if let Some(ms) = ms.and_then(|ms| u64::try_from(ms).ok()) {
                tokio::time::sleep(Duration::from_millis(ms).min(MAX_PING_DELAY)).await;
            }
            let pong = NodePingResult { node: name.to_string(), version: VERSION.to_string(), ..Default::default() };
            Outcome { status: "done", message: format!("pong from {name}"), result: Some(jobparams::value(&pong)) }
        }
        other => {
            Outcome { status: "failed", message: format!("the node {name} doesn't do {other} jobs"), result: None }
        }
    }
}

type Running = Arc<Mutex<HashMap<i64, AbortHandle>>>;

/// A command of a kind this node didn't declare: failed, never run.
pub fn undeclared(kind: &str) -> Outcome {
    Outcome {
        status: "failed",
        message: format!("this node doesn't take {kind} jobs: it runs only the kinds it said it takes (--kinds)"),
        result: None,
    }
}

/// Takes what core asks as it arrives: each new job runs as its own task; a cancel stops one.
pub async fn run(ctx: Ctx, mut orders: mpsc::UnboundedReceiver<Order>) {
    let seen = Arc::new(Mutex::new(Seen::new(10_000)));
    let (stream, name) = (ctx.stream.clone(), ctx.name.clone());
    // jobs still being done (not yet reporting), so a cancel can stop them
    let running: Running = Arc::default();
    while let Some(order) = orders.recv().await {
        match order {
            Order::Run(cmd) => {
                if !seen.lock().unwrap().insert(cmd.id) {
                    info!("command {} ({}) again: already taken, not run twice", cmd.id, cmd.kind);
                    continue;
                }
                // only what this node said it takes (--kinds, or its last update), whatever core sends
                if !ctx.stream.takes(&cmd.kind) {
                    warn!("command {} ({}) refused: this node doesn't take {} jobs", cmd.id, cmd.kind, cmd.kind);
                    let out = undeclared(&cmd.kind);
                    let stream = ctx.stream.clone();
                    tokio::spawn(async move { report(&stream, cmd.id, &out).await });
                    continue;
                }
                info!("command {} ({}) for machine {}", cmd.id, cmd.kind, cmd.machine.as_deref().unwrap_or("any"));
                start(&ctx, &running, &seen, cmd);
            }
            Order::Cancel(id) => {
                let job = running.lock().unwrap().remove(&id);
                match job {
                    Some(job) => {
                        job.abort();
                        info!("command {id} cancelled: stopped");
                        let out = Outcome {
                            status: "cancelled",
                            message: format!("cancelled; stopped on {name}"),
                            result: None,
                        };
                        crate::agent_tools::ended(id, out.status, &out.message, None);
                        let stream = stream.clone();
                        tokio::spawn(async move { report(&stream, id, &out).await });
                    }
                    None => info!("command {id} cancelled, but it isn't running here (finished, or never mine)"),
                }
            }
        }
    }
}

fn start(ctx: &Ctx, running: &Running, seen: &Arc<Mutex<Seen>>, cmd: Command) {
    let started = Instant::now();
    let (id, kind) = (cmd.id, cmd.kind.clone());
    // `mcp.changed` holds its agents' posts until their sessions have the new servers (mcp_records.rs): taken here,
    // as the job is taken, so a post core sent after it can't go in first; let go as the job ends, however it ends
    let held = ctx.mcp_servers.as_ref().filter(|_| crate::mcp_records::is_mcp_kind(&kind)).map(|m| m.hold(&cmd));
    // a run step is held until its end is reported, so a hello in between tells core it's still here (FLOW-37)
    let step = crate::workflow_run::is_run_step_kind(&kind).then(|| ctx.stream.hold_run_step(id));
    let job = {
        let ctx = ctx.clone();
        tokio::spawn(async move {
            let _held = held;
            perform(&ctx, &cmd).await
        })
    };
    // in `running` before the job can take itself out: its supervisor only starts after this
    running.lock().unwrap().insert(id, job.abort_handle());
    let stream = ctx.stream.clone();
    let (running, seen) = (running.clone(), seen.clone());
    tokio::spawn(async move {
        let _step = step;
        let out = match job.await {
            Ok(out) => out,
            Err(e) if e.is_cancelled() => return, // the cancel reports it
            Err(_) => Outcome { status: "failed", message: format!("{kind} crashed on this node"), result: None },
        };
        if running.lock().unwrap().remove(&id).is_none() {
            return; // cancelled just as it finished: the cancel reports it
        }
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        // an agent's call to an extension's tool, waiting on this job (agent_tools.rs)
        crate::agent_tools::ended(id, out.status, &out.message, out.result.as_ref());
        if out.status == FINISHED_IN_CORE {
            info!("command {id} ({kind}) done in {ms:.1} ms, closed by core: {}", out.message);
            return;
        }
        if out.status == "done" {
            info!("command {id} ({kind}) done in {ms:.1} ms");
        } else {
            // a failure's message says why (pointman-vault's never hold a value)
            warn!("command {id} ({kind}) {} in {ms:.1} ms: {}", out.status, out.message);
        }
        if out.status == "queued" {
            // back in core's queue (a resumable job its extension stopped mid-way): taken again when
            // core sends it again, here or elsewhere; forgotten first, since core may send it at once
            seen.lock().unwrap().forget(id);
        }
        report(&stream, id, &out).await;
    });
}

/// The PATCH a job's end is reported with: status, the message (at most 500 characters), progress
/// 100 when done, and the result.
pub fn report_body(out: &Outcome) -> Value {
    let mut body = json!({"status": out.status, "message": out.message.chars().take(MAX_MESSAGE).collect::<String>()});
    if out.status == "done" {
        body["progress"] = json!(100);
    }
    if let Some(r) = &out.result {
        body["result"] = r.clone();
    }
    body
}

/// PATCHes a job's end to core, trying again until it lands: the job isn't done twice (its id is
/// seen), so its report has to get there. Setting the same status twice changes nothing in core.
async fn report(stream: &Stream, id: i64, out: &Outcome) {
    patch(stream, &format!("/v1/node/requests/{id}"), &report_body(out), &format!("command {id}")).await;
}

/// A PATCH to core that has to land (a job's or a run's end): tried again until core answers, for
/// half an hour; a 4xx isn't tried again, but for 429 (the node's token over its rate: run 3315's end was lost
/// to one, thread 7940 [11767]). True when core took it.
pub async fn patch(stream: &Stream, path: &str, body: &Value, what: &str) -> bool {
    let body = to_raw_value(body).expect("a report always encodes");
    let headers = BTreeMap::new();
    for attempt in 0..REPORT_TRIES {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_secs(1u64 << (attempt - 1).min(5)).min(Duration::from_secs(30))).await;
        }
        match stream.call("PATCH", path, &serde_json::Map::new(), &headers, Some(&body)).await {
            Ok(r) if r.status < 300 => return true,
            Ok(r) if r.status < 500 && r.status != 429 => {
                warn!("reporting {what}: core answered {}; not trying again", r.status);
                return false;
            }
            Ok(r) => warn!("reporting {what}: core answered {}", r.status),
            Err(e) => warn!("reporting {what}: {e}"),
        }
    }
    warn!("gave up reporting {what} after {REPORT_TRIES} tries");
    false
}

/// Core's number in an id's text, as today's JSON has it (`run_3301` is 3301).
pub fn id_number(text: &str) -> Option<i64> {
    text.rsplit_once('_').and_then(|(_, n)| n.parse().ok())
}

/// One job of `kind` as proto/fixtures/jobs has it: its `params` and `result` in today's JSON (jobparams.rs).
#[cfg(test)]
pub fn fixture(kind: &str) -> Value {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../proto/fixtures/jobs/{kind}.json"));
    serde_json::from_slice(&std::fs::read(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()))).unwrap()
}

/// That job's params as the stream carries them to the node: its typed JobParams' member, in the standard JSON
/// (proto.rs's Command.params).
#[cfg(test)]
pub fn fixture_params(kind: &str) -> Value {
    crate::jobparams::params_of(&serde_json::from_value(fixture(kind)["typed"].clone()).unwrap())
}

/// A test's job params in today's JSON as the stream carries them, through core's mapping (jobparams::params_pb): what
/// isn't its type left out, as core never sends it.
#[cfg(test)]
pub fn wire(kind: &str, today: &Value) -> Value {
    crate::jobparams::params_of(&crate::jobparams::params_pb(kind, today).unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seen_ids_are_not_new_again() {
        let mut s = Seen::new(3);
        assert!(s.insert(1));
        assert!(!s.insert(1));
        assert!(s.insert(2) && s.insert(3) && s.insert(4)); // 1 falls out
        assert!(!s.insert(4));
        assert!(s.insert(1));
        // a job back in core's queue is taken again
        s.forget(4);
        assert!(s.insert(4));
        assert!(!s.insert(4));
        s.forget(99); // never seen: nothing changes
        assert!(!s.insert(1));
    }

    fn ctx() -> Ctx {
        let dir = std::env::temp_dir().join(format!("pointman-node-jobs-{}", std::process::id()));
        Ctx {
            name: "studio".into(),
            stream: Stream::with_wait(Duration::from_millis(50), Default::default()),
            vault: Vault::new(dir.join("k"), "studio".into(), dir),
            waker: None,
            terminals: None,
            questions: None,
            extensions: None,
            permissions: None,
            spawns: None,
            health: None,
            register: None,
            moves: None,
            mcp_servers: None,
            deliveries: None,
            reveals: None,
            run_steps: None,
            settings: None,
        }
    }

    #[test]
    fn reports_say_what_the_python_node_says() {
        let done = Outcome { status: "done", message: "x".repeat(600), result: Some(json!({"path": "/p"})) };
        let b = report_body(&done);
        assert_eq!((b["progress"].clone(), b["result"].clone()), (json!(100), json!({"path": "/p"})));
        assert_eq!(b["message"].as_str().unwrap().chars().count(), 500);
        let failed = report_body(&Outcome { status: "failed", message: "no".into(), result: None });
        assert_eq!(failed, json!({"status": "failed", "message": "no"}));
    }

    #[tokio::test]
    async fn ping_and_unknown_kinds() {
        let ctx = ctx();
        let ping = Command {
            id: 1,
            kind: "node_ping".into(),
            params: json!({}),
            machine: None,
            created_at: None,
            created_by: None,
        };
        let out = perform(&ctx, &ping).await;
        assert_eq!(out.status, "done");
        assert_eq!(out.message, "pong from studio");
        assert_eq!(out.result, Some(json!({"node": "studio", "version": VERSION})));
        let other = Command {
            id: 2,
            kind: "render".into(),
            params: json!({}),
            machine: None,
            created_at: None,
            created_by: None,
        };
        let out = perform(&ctx, &other).await;
        assert_eq!((out.status, out.result), ("failed", None));
        // a vault job with the stream down fails, saying why
        let save = Command {
            id: 3,
            kind: "secret_save".into(),
            params: wire("secret_save", &json!({"secret_id": 1, "path": "~/x"})),
            machine: None,
            created_at: None,
            created_by: None,
        };
        let out = perform(&ctx, &save).await;
        assert_eq!(out.status, "failed");
        assert!(out.message.starts_with("the board:"), "{}", out.message);
        std::fs::remove_dir_all(std::env::temp_dir().join(format!("pointman-node-jobs-{}", std::process::id()))).ok();
    }

    /// A run step is held from when it's taken until its end is reported, so a hello in between names it and core
    /// neither fails it nor sends it again (FLOW-37).
    #[tokio::test]
    async fn a_run_step_is_held_until_its_end_is_reported() {
        let ctx = ctx(); // no run steps here: it fails at once, and its report waits for the stream
        let held = |s: &Stream| -> Value {
            let hello: Value = serde_json::from_str(&s.hello("studio", "studio").0).unwrap();
            hello["nodeHello"].get("runSteps").cloned().unwrap_or(json!([]))
        };
        let step = Command {
            id: 812,
            kind: crate::workflow_run::KIND.into(),
            params: json!({}),
            machine: Some("studio".into()),
            created_at: None,
            created_by: None,
        };
        let (running, seen) = (Running::default(), Arc::new(Mutex::new(Seen::new(10))));
        start(&ctx, &running, &seen, step);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(held(&ctx.stream), json!([{"id": "job_812"}]), "ended, its report not in yet");
        // core takes its report: no longer held
        let mut frames = ctx.stream.connect_for_test();
        let s = ctx.stream.clone();
        let reported = tokio::spawn(async move {
            while let Some(frame) = frames.recv().await {
                let f = Stream::today_for_test(&frame);
                if f["t"] == "call" {
                    s.answer_for_test(f["id"].as_u64().unwrap(), 200, &json!({}));
                    return f;
                }
            }
            Value::Null
        });
        let f = tokio::time::timeout(Duration::from_secs(5), reported).await.unwrap().unwrap();
        assert_eq!((f["method"].as_str(), f["path"].as_str()), (Some("PATCH"), Some("/v1/node/requests/812")));
        for _ in 0..40 {
            if held(&ctx.stream) == json!([]) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert_eq!(held(&ctx.stream), json!([]));
        // a node_ping is never held
        let ping = Command {
            id: 9,
            kind: "node_ping".into(),
            params: json!({}),
            machine: None,
            created_at: None,
            created_by: None,
        };
        start(&ctx, &running, &seen, ping);
        assert_eq!(held(&ctx.stream), json!([]));
    }

    /// The fixture's ping, as core sends it: it waits its 1.5 s, and answers as the fixture's does.
    #[tokio::test]
    async fn the_fixtures_ping() {
        let job = fixture("node_ping");
        let ping = Command {
            id: 1,
            kind: "node_ping".into(),
            params: fixture_params("node_ping"),
            machine: None,
            created_at: None,
            created_by: None,
        };
        let t = Instant::now();
        let out = perform(&ctx(), &ping).await;
        assert!(t.elapsed() >= Duration::from_millis(1500));
        let mut want = job["result"].clone();
        want["node"] = json!("studio");
        want["version"] = json!(VERSION);
        assert_eq!(out.result, Some(want));
        // a delay that isn't a number is no delay, as before
        let bad = Command { params: json!({"delayMs": "soon"}), ..ping };
        let out = perform(&ctx(), &bad).await;
        assert_eq!(out.status, "done", "{}", out.message);
    }

    #[tokio::test]
    async fn ping_waits_when_asked() {
        let ping = Command {
            id: 1,
            kind: "node_ping".into(),
            params: wire("node_ping", &json!({"delay_ms": 120})),
            machine: None,
            created_at: None,
            created_by: None,
        };
        let t = Instant::now();
        assert_eq!(perform(&ctx(), &ping).await.status, "done");
        assert!(t.elapsed() >= Duration::from_millis(120));
    }
}
