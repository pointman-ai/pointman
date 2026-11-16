//! VEL-145: who's in a thread and who's at work in it, kept current (ThreadView.swift's `present`, `status` and `runs`).
//!
//! A thread's first read asks core once (GetThread {include_runs}): its `present`, its `status` and its runs. After
//! that the stream keeps them (a thread not read yet is left alone: its first read brings all three as they are then): `thread.present` and `thread.status` bring each list as it is now, and `run.updated` a run
//! as it is now (one that's ended goes, LiveRuns.merged). A reconnect reads every kept thread again.

use std::sync::Arc;

use next_board::at_work;
use next_board::pb;
use serde_json::json;

use pointman_client::Client;

use crate::writes::{Job, send, words};
use crate::{Shared, State, Want, call, ws};

/// What's kept of one thread.
#[derive(Clone, Debug, Default)]
pub(crate) struct Kept {
    pub present: Vec<pb::Presence>,
    pub status: Vec<pb::StatusLine>,
    pub runs: Vec<pb::Run>,
}

/// GetThread {include_runs}: the three lists as core has them now.
pub(crate) fn load(shared: &Shared, client: &Client, thread: &str) -> Result<(), String> {
    let got: pb::GetThreadResponse = call(client, "GetThread", json!({"thread": ws(thread), "includeRuns": true}))?;
    let runs = at_work::merged(&[], &got.runs);
    shared.state.lock().unwrap().at_work.insert(thread.to_string(), Kept { present: got.present, status: got.status, runs });
    Ok(())
}

/// A thread's kept lists; the first time, read from core (meanwhile: none).
pub(crate) fn kept(shared: &Shared, thread: &str) -> Kept {
    if thread.is_empty() {
        return Kept::default();
    }
    let st = shared.state.lock().unwrap();
    match st.at_work.get(thread) {
        Some(k) => k.clone(),
        None => {
            drop(st);
            shared.want_once(Want::AtWork(thread.to_string()));
            Kept::default()
        }
    }
}

/// The threads read so far, to read again after a reconnect.
pub(crate) fn threads(st: &State) -> Vec<String> {
    st.at_work.keys().cloned().collect()
}

/// thread.present: who's in it now.
pub(crate) fn present(shared: &Shared, thread: &str, present: Vec<pb::Presence>) {
    if thread.is_empty() {
        return;
    }
    if let Some(k) = shared.state.lock().unwrap().at_work.get_mut(thread) {
        // only a thread read already: one opened later reads all three as core has them then
        k.present = present;
    } else {
        return;
    }
    shared.changed();
}

/// thread.status: one line per member at work in it now.
pub(crate) fn status(shared: &Shared, thread: &str, status: Vec<pb::StatusLine>) {
    if thread.is_empty() {
        return;
    }
    if let Some(k) = shared.state.lock().unwrap().at_work.get_mut(thread) {
        k.status = status;
    } else {
        return;
    }
    shared.changed();
}

/// run.updated: the run as it is now, in its thread's runs while it's running or stopping, gone once it's ended.
pub(crate) fn run(shared: &Shared, run: pb::Run) {
    let Some(thread) = at_work::run_thread(&run) else { return };
    let mut st = shared.state.lock().unwrap();
    let Some(kept) = st.at_work.get_mut(&thread) else { return };
    let now = at_work::merged(&kept.runs, std::slice::from_ref(&run));
    if now != kept.runs {
        kept.runs = now;
        drop(st);
        shared.changed();
    }
}

/// One run's Stop (StopRun {run}): its row says "Stopping…" at once; refused, it's as it was, and the line says why.
pub(crate) fn stop_run(shared: &Arc<Shared>, client: &Client, thread: &str, run: &str) -> Result<(), String> {
    use next_board::thread_writes::{NO_AGENT, STOP_REFUSED, stop_request};
    let was = {
        let mut st = shared.state.lock().unwrap();
        let Some(r) = st.at_work.get_mut(thread).and_then(|k| k.runs.iter_mut().find(|r| r.id == run)) else {
            return Err(NO_AGENT.into());
        };
        if !at_work::run_running(r) {
            return Err(NO_AGENT.into());
        }
        let was = r.clone();
        r.state = pb::run::State::STATE_CANCELLING.into();
        was
    };
    shared.changed();
    let (thread, run) = (thread.to_string(), run.to_string());
    send(shared, client, Job {
        method: "StopRun",
        req: stop_request(&run),
        late: None,
        back: Box::new(move |st, e| {
            // as it was, unless the stream has said something newer about it meanwhile
            if let Some(r) = st.at_work.get_mut(&thread).and_then(|k| k.runs.iter_mut().find(|r| r.id == run))
                && r.state.as_known() == Some(pb::run::State::STATE_CANCELLING)
            {
                *r = was.clone();
            }
            Some(format!("{STOP_REFUSED}: {}", words(e)))
        }),
        took: Box::new(|_, _| {}),
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use next_board::{Board, pb};
    use serde_json::{Value, json};

    use crate::LiveBoard;

    fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
        let end = std::time::Instant::now() + Duration::from_secs(30);
        while !ok() {
            assert!(std::time::Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    type Sent = Arc<Mutex<Vec<(String, Value)>>>;

    /// A stand-in core whose thread thr_3 has loupe in it, at work on run_9, and that notes every write (path, body),
    /// turning down a Stop of run_11.
    fn core() -> (String, Sent) {
        let sent: Sent = Arc::default();
        let seen = sent.clone();
        let (url, _) = next_device::stand_in::core(move |method, path, body| {
            let path = path.split('?').next().unwrap().to_string();
            match (method, path.as_str()) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", r) if r.ends_with("/threads/thr_3") => (200, json!({"thread": {"id": "thr_3"},
                    "present": [{"member": {"id": "mem_7", "name": "loupe"}, "state": "STATE_ACTIVE", "doing": "reading", "working": true}],
                    "status": [{"member": {"id": "mem_7", "name": "loupe"}, "state": "STATE_WORKING", "run": {"id": "run_9"}}],
                    "runs": [{"id": "run_9", "agent": {"id": "mem_7", "name": "loupe"}, "state": "STATE_RUNNING", "thread": {"id": "thr_3"},
                              "startedAt": "2026-11-16T01:00:00Z", "activity": "Reading the thread"},
                             {"id": "run_5", "agent": {"id": "mem_7", "name": "loupe"}, "state": "STATE_DONE", "thread": {"id": "thr_3"}}]})),
                ("GET", _) => (200, json!({})),
                (_, p) => {
                    seen.lock().unwrap().push((p.to_string(), body.clone()));
                    if body.to_string().contains("run_11") {
                        return (500, json!({"error": {"message": "core is down"}}));
                    }
                    (200, json!({}))
                }
            }
        });
        (url, sent)
    }

    fn event(v: Value) -> pb::Event {
        serde_json::from_value(v).unwrap()
    }

    fn run(id: &str, state: &str) -> Value {
        json!({"id": id, "agent": {"id": "mem_8", "name": "cairn"}, "state": state, "thread": {"id": "thr_3"}, "startedAt": "2026-11-16T01:05:00Z"})
    }

    /// The thread's first read brings who's here, its lines and its runs (a finished run not among them); the stream
    /// then keeps each: who's here now, a run that ends goes, a new one comes, and the view is told each time.
    #[test]
    fn a_threads_present_and_runs_come_with_its_read_and_the_stream_keeps_them() {
        let (url, _) = core();
        let b = LiveBoard::open(&url, "tok");
        // the stream speaking of a thread not read yet leaves it alone: its first read brings all three
        crate::apply(&b.shared, event(json!({"thread": {"id": "thr_3"}, "threadStatus": {"status": []}})));
        crate::apply(&b.shared, event(json!({"runUpdated": {"run": run("run_10", "STATE_RUNNING")}})));
        assert!(b.present("thr_3").is_empty(), "nothing until core answers");
        wait_for("the thread's read", || !b.thread_runs("thr_3").is_empty());
        assert_eq!(b.present("thr_3").len(), 1);
        assert_eq!(b.status("thr_3").len(), 1);
        assert_eq!(b.thread_runs("thr_3").iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["run_9"], "only the run going on, as core says");

        let v = b.version();
        crate::apply(&b.shared, event(json!({"thread": {"id": "thr_3"}, "threadPresent": {"present": [
            {"member": {"id": "mem_7", "name": "loupe"}, "state": "STATE_ACTIVE"}, {"member": {"id": "mem_8", "name": "cairn"}, "state": "STATE_WATCHING"}]}})));
        assert!(b.version() > v, "the view draws again");
        assert_eq!(b.present("thr_3").len(), 2, "who's here now");

        crate::apply(&b.shared, event(json!({"thread": {"id": "thr_3"}, "threadStatus": {"status": []}})));
        assert!(b.status("thr_3").is_empty(), "nothing going on, as core says now");

        crate::apply(&b.shared, event(json!({"runUpdated": {"run": run("run_10", "STATE_RUNNING")}})));
        assert_eq!(b.thread_runs("thr_3").len(), 2, "a run that starts comes");
        let mut ended = run("run_9", "STATE_DONE");
        ended["agent"] = json!({"id": "mem_7", "name": "loupe"});
        crate::apply(&b.shared, event(json!({"runUpdated": {"run": ended}})));
        assert_eq!(b.thread_runs("thr_3").iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["run_10"], "a run that ends goes");
    }

    /// A run's Stop says "Stopping…" at once and asks core to stop that run; one core turns down is as it was, and the
    /// line says why. A run that isn't running here has nothing to stop.
    #[test]
    fn stop_stops_that_run_at_once_and_a_refusal_puts_it_back() {
        let (url, sent) = core();
        let mut b = LiveBoard::open(&url, "tok");
        b.thread_runs("thr_3");
        wait_for("the thread's read", || !b.thread_runs("thr_3").is_empty());
        crate::apply(&b.shared, event(json!({"runUpdated": {"run": run("run_10", "STATE_RUNNING")}})));
        b.stop_run("thr_3", "run_10").unwrap();
        let state = |b: &LiveBoard, id: &str| b.thread_runs("thr_3").into_iter().find(|r| r.id == id).map(|r| r.state.as_known());
        assert_eq!(state(&b, "run_10"), Some(Some(pb::run::State::STATE_CANCELLING)), "stopping, at once");
        assert_eq!(next_board::at_work::headline(&b.thread_runs("thr_3")[1], "cairn"), "Stopping cairn…");
        wait_for("core told", || !sent.lock().unwrap().is_empty());
        let (path, body) = sent.lock().unwrap()[0].clone();
        assert!(body.to_string().contains("run_10"), "StopRun on that run: {path} {body}");
        assert_eq!(b.stop_run("thr_3", "run_10"), Err(next_board::thread_writes::NO_AGENT.into()), "stopping already");
        assert_eq!(b.stop_run("thr_3", "run_404"), Err(next_board::thread_writes::NO_AGENT.into()));

        crate::apply(&b.shared, event(json!({"runUpdated": {"run": run("run_11", "STATE_RUNNING")}})));
        b.stop_run("thr_3", "run_11").unwrap();
        let mut said = vec![];
        wait_for("the refusal", || {
            said.extend(b.take_refused());
            !said.is_empty()
        });
        assert!(said.iter().any(|l| l == "Couldn't stop it: core is down"), "{said:?}");
        assert_eq!(state(&b, "run_11"), Some(Some(pb::run::State::STATE_RUNNING)), "as it was");
    }

    /// ⌘. (Stop the Agent Working Here) stops the first run its rows show at work, "Stopping…" at once.
    #[test]
    fn the_stop_key_stops_the_first_run_the_rows_show() {
        let (url, sent) = core();
        let mut b = LiveBoard::open(&url, "tok");
        b.thread_runs("thr_3");
        wait_for("the thread's read", || !b.thread_runs("thr_3").is_empty());
        b.stop_agent("thr_3").unwrap();
        assert_eq!(b.thread_runs("thr_3")[0].state.as_known(), Some(pb::run::State::STATE_CANCELLING));
        wait_for("core told", || !sent.lock().unwrap().is_empty());
        assert!(sent.lock().unwrap()[0].1.to_string().contains("run_9"), "{:?}", sent.lock().unwrap()[0]);
    }
}
