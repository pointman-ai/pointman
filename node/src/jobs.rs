//! Commands from core: jobs from its request log, done here and reported with
//! `PATCH /api/requests/{id}` (stream.md, "command: jobs from core"); and cancels, which stop them.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, value::to_raw_value, Value};
use tokio::sync::mpsc;
use tokio::task::AbortHandle;
use tokio::time::Instant;
use tracing::{info, warn};

use crate::proto::{Command, Order, VERSION};
use crate::stream::Stream;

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
/// asked (at most ten minutes), so a job can be seen running and cancelled end to end.
pub async fn perform(name: &str, cmd: &Command) -> Outcome {
    match cmd.kind.as_str() {
        "node_ping" => {
            if let Some(ms) = cmd.params.get("delay_ms").and_then(Value::as_u64) {
                tokio::time::sleep(Duration::from_millis(ms).min(MAX_PING_DELAY)).await;
            }
            Outcome {
                status: "done",
                message: format!("pong from {name}"),
                result: Some(json!({"node": name, "version": VERSION})),
            }
        }
        other => {
            Outcome { status: "failed", message: format!("the node {name} doesn't do {other} jobs"), result: None }
        }
    }
}

type Running = Arc<Mutex<HashMap<i64, AbortHandle>>>;

/// Takes what core asks as it arrives: each new job runs as its own task; a cancel stops one.
pub async fn run(stream: Arc<Stream>, name: String, mut orders: mpsc::UnboundedReceiver<Order>) {
    let mut seen = Seen::new(10_000);
    let name: Arc<str> = name.into();
    // jobs still being done (not yet reporting), so a cancel can stop them
    let running: Running = Arc::default();
    while let Some(order) = orders.recv().await {
        match order {
            Order::Run(cmd) => {
                if !seen.insert(cmd.id) {
                    info!("command {} ({}) again: already taken, not run twice", cmd.id, cmd.kind);
                    continue;
                }
                info!("command {} ({}) for machine {}", cmd.id, cmd.kind, cmd.machine.as_deref().unwrap_or("any"));
                start(&stream, &name, &running, cmd);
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
                        let stream = stream.clone();
                        tokio::spawn(async move { report(&stream, id, &out).await });
                    }
                    None => info!("command {id} cancelled, but it isn't running here (finished, or never mine)"),
                }
            }
        }
    }
}

fn start(stream: &Arc<Stream>, name: &Arc<str>, running: &Running, cmd: Command) {
    let started = Instant::now();
    let (id, kind) = (cmd.id, cmd.kind.clone());
    let job = {
        let name = name.clone();
        tokio::spawn(async move { perform(&name, &cmd).await })
    };
    // in `running` before the job can take itself out: its supervisor only starts after this
    running.lock().unwrap().insert(id, job.abort_handle());
    let stream = stream.clone();
    let running = running.clone();
    tokio::spawn(async move {
        let out = match job.await {
            Ok(out) => out,
            Err(e) if e.is_cancelled() => return, // the cancel reports it
            Err(_) => Outcome { status: "failed", message: format!("{kind} crashed on this node"), result: None },
        };
        if running.lock().unwrap().remove(&id).is_none() {
            return; // cancelled just as it finished: the cancel reports it
        }
        info!("command {id} ({kind}) {} in {:.1} ms", out.status, started.elapsed().as_secs_f64() * 1000.0);
        report(&stream, id, &out).await;
    });
}

/// PATCHes a job's end to core, trying again until it lands: the job isn't done twice (its id is
/// seen), so its report has to get there. Setting the same status twice changes nothing in core.
async fn report(stream: &Stream, id: i64, out: &Outcome) {
    let mut body = json!({"status": out.status, "message": out.message});
    if let Some(r) = &out.result {
        body["result"] = r.clone();
    }
    let body = to_raw_value(&body).expect("a report always encodes");
    let path = format!("/api/requests/{id}");
    let headers = BTreeMap::new();
    for attempt in 0..REPORT_TRIES {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_secs(1u64 << (attempt - 1).min(5)).min(Duration::from_secs(30))).await;
        }
        match stream.call("PATCH", &path, &headers, Some(&body)).await {
            Ok(r) if r.status < 300 => return,
            Ok(r) if r.status < 500 => {
                warn!("reporting command {id}: core answered {}; not trying again", r.status);
                return;
            }
            Ok(r) => warn!("reporting command {id}: core answered {}", r.status),
            Err(e) => warn!("reporting command {id}: {e}"),
        }
    }
    warn!("gave up reporting command {id} after {REPORT_TRIES} tries");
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
    }

    #[tokio::test]
    async fn ping_and_unknown_kinds() {
        let ping = Command { id: 1, kind: "node_ping".into(), params: json!({}), machine: None };
        let out = perform("studio", &ping).await;
        assert_eq!(out.status, "done");
        assert_eq!(out.message, "pong from studio");
        assert_eq!(out.result, Some(json!({"node": "studio", "version": VERSION})));
        let other = Command { id: 2, kind: "render".into(), params: json!({}), machine: None };
        let out = perform("studio", &other).await;
        assert_eq!((out.status, out.result), ("failed", None));
    }

    #[tokio::test]
    async fn ping_waits_when_asked() {
        let ping = Command { id: 1, kind: "node_ping".into(), params: json!({"delay_ms": 120}), machine: None };
        let t = Instant::now();
        assert_eq!(perform("studio", &ping).await.status, "done");
        assert!(t.elapsed() >= Duration::from_millis(120));
    }
}
