//! VEL-105 step 7 (dd-machines): the machines' parts and their fixes on a live board, as the Swift app's UpkeepModel
//! (ios/MessageBoard/Support/MachineParts.swift). Every machine's parts are `ListHealth {all: true}`, every page, read
//! when first asked for and again once 30 s old (Swift reads them every 30 s while Machines shows). A fix is one
//! FixHealth on a thread of its own, then each job it made followed with GetJob every 2 s for up to 5 min, so what its
//! row says outlives the panel; then the parts are read again. Check now is CheckHealth, then the parts are read again
//! 8 s later. What each row says, and a sign-in's page to open, are next_board::health_fix's.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use next_board::health_fix::{self as hf, Fix, JobNow};
use next_board::pb;
use pointman_client::Client;
use serde_json::{Value, json};

use crate::writes::words;
use crate::{Shared, Want, call};

/// the parts are read again when asked for this long after the last read was asked for
const READ_AGAIN: Duration = Duration::from_secs(30);
/// at most this many pages of ListHealth (100 machines each)
const PAGES: usize = 20;

/// What the live board keeps of the machines' parts and their fixes.
#[derive(Default)]
pub(crate) struct Health {
    /// every machine's parts, by machine name; None until read
    pub(crate) parts: Option<Vec<pb::Health>>,
    /// when they were last asked for
    pub(crate) asked: Option<Instant>,
    /// each row's words, the sign-in pages to open, Check now under way
    pub(crate) fixes: hf::Fixes,
}

/// The machines' parts as last read, asked for again when they never were or the last ask is 30 s old.
pub(crate) fn parts(shared: &Shared) -> Option<Vec<pb::Health>> {
    let (out, due) = {
        let mut st = shared.state.lock().unwrap();
        let due = st.health.asked.is_none_or(|t| t.elapsed() >= READ_AGAIN);
        if due {
            st.health.asked = Some(Instant::now());
        }
        (st.health.parts.clone(), due)
    };
    if due {
        shared.want(Want::Health);
    }
    out
}

fn machine_name(h: &pb::Health) -> String {
    h.machine.as_option().map(|m| if m.name.is_empty() { m.id.clone() } else { m.name.clone() }).unwrap_or_default()
}

/// Every machine's parts (ListHealth {all: true}), every page, by machine name.
pub(crate) fn health_of(shared: &Shared, client: &Client) -> Result<(), String> {
    let mut all: Vec<pb::Health> = vec![];
    let mut after: Option<String> = None;
    for _ in 0..PAGES {
        let mut req = json!({"all": true, "page": {"limit": 100}});
        if let Some(a) = &after {
            req["page"]["after"] = json!(a);
        }
        let got: pb::ListHealthResponse = call(client, "ListHealth", req)?;
        after = got.page.as_option().and_then(|p| p.next.clone()).filter(|n| !n.is_empty());
        all.extend(got.health.iter().cloned());
        if after.is_none() {
            break;
        }
    }
    all.sort_by_key(machine_name);
    shared.state.lock().unwrap().health.parts = Some(all);
    shared.changed();
    Ok(())
}

/// Fixes these (FixHealth: a job for each thing each needs), each row saying what it's doing at once; then each job
/// followed until it's over, on a thread of its own; then the parts read again. A fix under way isn't asked again.
pub(crate) fn fix(shared: &Arc<Shared>, client: &Client, fixes: Vec<Fix>) {
    let todo = shared.state.lock().unwrap().health.fixes.start(fixes);
    if todo.is_empty() {
        return;
    }
    shared.changed();
    let (s, c) = (shared.clone(), client.clone());
    let spawned = std::thread::Builder::new().name("live-fix".into()).spawn(move || follow(&s, &c, todo));
    if let Err(e) = spawned {
        eprintln!("pointman-next: a fix's thread didn't start: {e}");
    }
}

/// FixHealth, then GetJob on each job it made every 2 s until each is over, for up to 5 min (UpkeepModel.fix, follow).
fn follow(s: &Arc<Shared>, c: &Client, todo: Vec<Fix>) {
    let made: Result<Value, String> = call(c, "FixHealth", hf::fix_request(&todo));
    let mut going = match made {
        Err(e) => {
            // core refuses the lot if any isn't yours to do: each row says why
            s.state.lock().unwrap().health.fixes.refused(&todo, &words(&e));
            s.changed();
            return;
        }
        Ok(v) => {
            let jobs = hf::jobs_of(&v);
            let followed = s.state.lock().unwrap().health.fixes.made(&todo, &jobs);
            s.changed();
            followed
        }
    };
    for _ in 0..hf::FOLLOW_TRIES {
        if going.is_empty() || s.stopped.load(Ordering::Relaxed) {
            break;
        }
        going.retain(|(job, key)| {
            // a GetJob that fails is asked again next time, as Swift's
            let Ok(v) = call::<Value>(c, "GetJob", json!({"job": {"id": job}})) else { return true };
            let over = s.state.lock().unwrap().health.fixes.heard(key, &JobNow::of(&v["job"]));
            !over
        });
        s.changed();
        if going.is_empty() {
            break;
        }
        std::thread::sleep(hf::FOLLOW_EVERY);
    }
    if !going.is_empty() {
        let mut st = s.state.lock().unwrap();
        for (_, key) in &going {
            st.health.fixes.gave_up(key);
        }
    }
    s.changed();
    s.want(Want::Health);
}

/// Check now (CheckHealth for every machine), then the parts read again 8 s later (UpkeepModel.check).
pub(crate) fn check(shared: &Arc<Shared>, client: &Client) {
    {
        let mut st = shared.state.lock().unwrap();
        if st.health.fixes.checking {
            return;
        }
        st.health.fixes.checking = true;
    }
    shared.changed();
    let (s, c) = (shared.clone(), client.clone());
    let spawned = std::thread::Builder::new().name("live-check".into()).spawn(move || {
        // Swift doesn't say when core turns it down: the parts are read again either way
        let _: Result<Value, String> = call(&c, "CheckHealth", json!({}));
        std::thread::sleep(hf::CHECK_AFTER);
        if let Err(e) = health_of(&s, &c) {
            eprintln!("pointman-next: the machines' parts: {e}");
        }
        s.state.lock().unwrap().health.fixes.checking = false;
        s.changed();
    });
    if let Err(e) = spawned {
        shared.state.lock().unwrap().health.fixes.checking = false;
        eprintln!("pointman-next: Check now's thread didn't start: {e}");
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use next_board::Board;
    use next_board::health_fix::Fix;
    use pointman_client::Writes;
    use serde_json::{Value, json};

    use crate::LiveBoard;

    fn until(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn writes(seen: &next_device::stand_in::Seen) -> Vec<(String, String, Value)> {
        seen.lock().unwrap().iter().filter(|(m, _, _)| m != "GET").cloned().collect()
    }

    /// A stand-in core on this Mac (never a real board): mac-m4's Claude Code wants an update; FixHealth makes job_7,
    /// whose first GetJob is running with its own words and every one after is done; `refuse` turns FixHealth down;
    /// while `hold` is set, FixHealth's answer waits (up to 10 s), so a test sees the row before core has answered.
    fn core(refuse: Arc<AtomicBool>, hold: Arc<AtomicBool>) -> (String, next_device::stand_in::Seen) {
        let asked = Arc::new(AtomicUsize::new(0));
        next_device::stand_in::core_parallel(move |method, path, _| {
            let (route, _) = path.split_once('?').unwrap_or((path, ""));
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/health") => (200, json!({"health": [{"machine": {"id": "machine_1", "name": "mac-m4"}, "parts": [
                    {"id": "harness/claude", "kind": "harness", "name": "Claude Code", "version": "2.4.1", "latest": "2.4.3",
                     "state": "STATE_OK", "needs": ["ACTION_UPDATE"]}]}]})),
                ("POST", "/v1/workspaces/ws_1/health:fix") if refuse.load(Ordering::SeqCst) => {
                    (403, json!({"error": {"code": "forbidden_role", "message": "only owners and admins update machines"}}))
                }
                ("POST", "/v1/workspaces/ws_1/health:fix") => {
                    let end = Instant::now() + Duration::from_secs(10);
                    while hold.load(Ordering::SeqCst) && Instant::now() < end {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    (200, json!({"jobs": [{"job": {"id": "job_7"},
                        "machine": {"id": "machine_1", "name": "mac-m4"}, "part": "harness/claude", "action": "ACTION_UPDATE"}]}))
                }
                ("GET", "/v1/workspaces/ws_1/jobs/job_7") => {
                    let n = asked.fetch_add(1, Ordering::SeqCst);
                    let state = if n == 0 { json!({"id": "job_7", "state": "STATE_RUNNING", "message": "Installing 2.4.3"}) } else { json!({"id": "job_7", "state": "STATE_DONE"}) };
                    (200, json!({"job": state}))
                }
                _ => (200, json!({})),
            }
        })
    }

    fn claude() -> Fix {
        Fix { machine: "mac-m4".into(), part: "harness/claude".into(), actions: vec!["update".into()] }
    }

    #[test]
    fn a_fix_goes_as_fixhealth_and_its_job_is_followed_to_done() {
        let hold = Arc::new(AtomicBool::new(true));
        let (url, seen) = core(Arc::new(AtomicBool::new(false)), hold.clone());
        let mut b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded());
        until("the parts", || b.health().is_some_and(|h| h.len() == 1));
        b.fix_health(vec![claude()]).unwrap();
        // (core's answer is held: else the job's own words can be in already)
        assert_eq!(b.fix_progress()["mac-m4/harness/claude"].words, "Updating…", "at once");
        hold.store(false, Ordering::SeqCst);
        until("FixHealth", || !writes(&seen).is_empty());
        let (m, path, body) = writes(&seen)[0].clone();
        assert_eq!((m.as_str(), path.as_str()), ("POST", "/v1/workspaces/ws_1/health:fix"));
        assert_eq!(body["fixes"], json!([{"machine": {"name": "mac-m4"}, "part": "harness/claude", "action": "ACTION_UPDATE"}]));
        until("the job's own words", || b.fix_progress()["mac-m4/harness/claude"].words == "Installing 2.4.3");
        b.fix_health(vec![claude()]).unwrap();
        assert_eq!(writes(&seen).len(), 1, "under way: not asked again");
        until("Done", || b.fix_progress()["mac-m4/harness/claude"].words == "Done");
        assert!(!b.fix_progress()["mac-m4/harness/claude"].running);
    }

    #[test]
    fn a_fix_core_turns_down_says_why_on_its_row_and_a_read_only_board_sends_none() {
        let (url, seen) = core(Arc::new(AtomicBool::new(true)), Arc::new(AtomicBool::new(false)));
        let mut b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded());
        b.fix_health(vec![claude()]).unwrap();
        until("the refusal", || b.fix_progress()["mac-m4/harness/claude"].failed);
        assert_eq!(b.fix_progress()["mac-m4/harness/claude"].words, "only owners and admins update machines");
        let mut ro = LiveBoard::open(&url, "tok").with_writes(Writes::None);
        until("the first load", || ro.loaded());
        // the parts are a read: they load with writes held (James's own board)
        until("the parts on a read-only board", || ro.health().is_some_and(|h| h.len() == 1));
        let before = writes(&seen).len();
        assert_eq!(ro.fix_health(vec![claude()]), Err("Not sent: Next is read-only (fixing a machine's part)".into()));
        assert_eq!(ro.check_health(), Err("Not sent: Next is read-only (checking machines' parts)".into()));
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(writes(&seen).len(), before, "nothing sent");
    }
}
