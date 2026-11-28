//! Runs' traces in core (MB-669; James, thread 23172 [23222]): each run's events reach core as it works, in order and
//! masked, in batches, past a core that's down and a node that restarts, then its log; and `pointman traces backfill`
//! sends the logs already on disk (traces.rs). A stand-in `claude` plays the session, echoing each prompt as Claude
//! Code's `--replay-user-messages` does.

// Unix only for now: these drive the node through its Unix socket, signals and sh stand-ins (MB-359).
#![cfg(unix)]

mod mock;

use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use mock::{Ctl, Mock, MockTraces, Node, Opts, Scratch, TOKEN};
use serde_json::{json, Value};

/// What a run's env holds that the node takes for a secret (by its name), and a key in the prompt (by its shape).
const SERVICE_TOKEN: &str = "svc-0123456789abcdef";
const GH_KEY: &str = "ghp_abcdefghijklmnopqrstuvwxyz0123";
const SECRET: &str = "«secret»";

/// Echoes each prompt, runs one tool whose result says the run's token, and answers after its second prompt.
const STANDIN: &str = r#"#!/bin/sh
here="$(dirname "$0")"
printf '%s\n' "$@" > "$here/args"
echo '{"type":"system","subtype":"hook_started","hook_name":"SessionStart:startup","session_id":"s1"}'
echo '{"type":"system","subtype":"init","session_id":"s1","model":"claude-opus-5-5","tools":["Bash"]}'
n=0
while IFS= read -r line; do
  n=$((n + 1))
  printf '%s\n' "$line"
  echo '{"type":"assistant","message":{"model":"claude-opus-5-5","id":"msg_'$n'","content":[{"type":"tool_use","id":"toolu_'$n'","name":"Bash","input":{"command":"env"}}],"usage":{"input_tokens":3,"output_tokens":2}},"parent_tool_use_id":null,"session_id":"s1"}'
  printf '{"type":"user","message":{"role":"user","content":[{"tool_use_id":"toolu_%s","type":"tool_result","content":"SERVICE_TOKEN is %s"}]},"parent_tool_use_id":null,"session_id":"s1"}\n' "$n" "$SERVICE_TOKEN"
  if [ "$n" -ge 2 ]; then
    echo '{"type":"result","subtype":"success","is_error":false,"result":"Answered both.","total_cost_usd":0.25,"usage":{"input_tokens":10,"output_tokens":5},"session_id":"s1"}'
  fi
done
"#;

/// After its prompt, 250 lines of words at once, then its answer.
const CHATTY: &str = r#"#!/bin/sh
IFS= read -r line
printf '%s\n' "$line"
i=0
while [ "$i" -lt 250 ]; do
  i=$((i + 1))
  echo '{"type":"assistant","message":{"model":"claude-opus-5-5","id":"msg_'$i'","content":[{"type":"text","text":"line '$i'"}]},"parent_tool_use_id":null}'
done
echo '{"type":"result","subtype":"success","is_error":false,"result":"Said it all.","total_cost_usd":0.5}'
while IFS= read -r l; do :; done
"#;

struct Setup {
    folder: PathBuf,
    bin: PathBuf,
    args: Vec<String>,
}

impl Setup {
    fn new(dir: &Scratch, script: &str) -> Setup {
        let folder = dir.path("scene");
        std::fs::create_dir_all(&folder).unwrap();
        let claude = dir.path("bin/claude");
        std::fs::create_dir_all(claude.parent().unwrap()).unwrap();
        std::fs::write(&claude, script).unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        let allow = dir.path("node-allow.toml");
        std::fs::write(&allow, "").unwrap();
        let agents = dir.path("agents");
        std::fs::create_dir_all(&agents).unwrap();
        std::fs::write(agents.join("scene.token"), "scene-token\n").unwrap();
        let claude_json = dir.path("claude.json");
        std::fs::write(&claude_json, "{}").unwrap();
        let args = [
            "--kinds",
            "agent.wake,agent.prompt,agent.stop,agent.run",
            "--allow-file",
            allow.to_str().unwrap(),
            "--claude-bin",
            claude.to_str().unwrap(),
            "--claude-json",
            claude_json.to_str().unwrap(),
            "--agents-dir",
            agents.to_str().unwrap(),
        ]
        .map(String::from)
        .to_vec();
        Setup { folder, bin: claude.parent().unwrap().to_path_buf(), args }
    }

    async fn node(&self, dir: &Scratch, core: &mut Mock) -> (Node, tokio::sync::mpsc::UnboundedSender<Ctl>) {
        let args: Vec<&str> = self.args.iter().map(String::as_str).collect();
        let node = Node::start_with_env(dir, &core.url(), TOKEN, &args, &[("SERVICE_TOKEN", Path::new(SERVICE_TOKEN))]);
        let (_, _, _, ctl) = core.hello(5.0).await.expect("hello");
        (node, ctl)
    }

    fn wake(&self, ctl: &tokio::sync::mpsc::UnboundedSender<Ctl>, run: i64, prompt: &str) {
        let wake = json!({"run_id": run, "handle": "scene", "channel": 9, "folder": self.folder.to_string_lossy(),
                          "harness": "claude", "mcp": "board", "permission_mode": "auto",
                          "session": {"id": "3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c", "how": "new"},
                          "prompt": prompt, "resident": false});
        ctl.send(Ctl::Send(
            json!({"t": "command", "id": 70 + run, "kind": "agent.wake", "params": wake, "machine": null}),
        ))
        .unwrap();
    }
}

fn say(ctl: &tokio::sync::mpsc::UnboundedSender<Ctl>, id: i64, run: i64, text: &str) {
    ctl.send(Ctl::Send(json!({"t": "command", "id": id, "kind": "agent.prompt",
                              "params": {"run_id": run, "handle": "scene", "channel": 9, "text": text}})))
        .unwrap();
}

/// Waits until core's traces say `done`, up to `secs`.
async fn until(traces: &std::sync::Mutex<MockTraces>, secs: f64, what: &str, done: impl Fn(&MockTraces) -> bool) {
    let end = std::time::Instant::now() + Duration::from_secs_f64(secs);
    while std::time::Instant::now() < end {
        if done(&traces.lock().unwrap()) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let t = traces.lock().unwrap();
    panic!("{what}: never, in {secs} s (appends {:?}, logs {:?})", t.appends, t.logs);
}

fn gunzip(bytes: &[u8]) -> String {
    let mut text = String::new();
    flate2::read::GzDecoder::new(bytes).read_to_string(&mut text).unwrap();
    text
}

/// The events core kept for a run are seq 0, 1, 2… with none missing or twice (seq 0 has none in the JSON).
fn whole(events: &[Value]) {
    for (i, e) in events.iter().enumerate() {
        let seq = match &e["seq"] {
            Value::Null => "0".to_string(),
            Value::String(s) => s.clone(),
            n => n.to_string(),
        };
        assert_eq!(seq, i.to_string(), "{e}");
    }
}

#[tokio::test]
async fn a_runs_events_reach_core_in_order_and_masked_then_its_log() {
    let dir = Scratch::new("traces-run");
    let setup = Setup::new(&dir, STANDIN);
    let opts = Opts::default();
    let (traces, blobs) = (opts.traces.clone(), opts.blobs.clone());
    let mut core = Mock::start(opts).await;
    let (_node, ctl) = setup.node(&dir, &mut core).await;
    setup.wake(&ctl, 5, &format!("You are @scene. Relight the loft with {GH_KEY}."));
    core.call(10.0, |f| f["path"] == "/v1/node/runs/5" && f["body"]["activity"].is_string()).await.expect("working");
    say(&ctl, 72, 5, "Also the sky.");
    let end =
        core.call(10.0, |f| f["path"] == "/v1/node/runs/5" && f["body"]["status"].is_string()).await.expect("its end");
    assert_eq!(end["body"]["status"], "done", "{end}");
    until(&traces, 15.0, "its log attached", |t| t.logs.contains_key("run_5")).await;

    {
        let t = traces.lock().unwrap();
        assert_eq!(
            t.kinds("run_5"),
            [
                "KIND_SYSTEM",
                "KIND_SYSTEM",
                "KIND_PROMPT",
                "KIND_TOOL_CALL",
                "KIND_TOOL_RESULT",
                "KIND_PROMPT",
                "KIND_TOOL_CALL",
                "KIND_TOOL_RESULT",
                "KIND_TURN_END"
            ]
        );
        let events = &t.events["run_5"];
        whole(events);
        // masked before it left: the key in the prompt by its shape, the run's token by its name in the node's env
        assert_eq!(events[2]["text"], format!("You are @scene. Relight the loft with {SECRET}."));
        assert_eq!(events[4]["text"], format!("SERVICE_TOKEN is {SECRET}"));
        assert_eq!(events[5]["text"], "Also the sky.");
        assert_eq!(events[3]["tool"], "Bash");
        assert_eq!(events[4]["call"], events[3]["call"]);
        // a new session (--session-id): all of its total is this turn's
        assert_eq!(events[8]["costUsd"].as_f64(), Some(0.25), "{}", events[8]);
        let all = Value::Array(events.clone()).to_string();
        assert!(!all.contains(SERVICE_TOKEN) && !all.contains(GH_KEY), "{all}");

        // its whole log, masked and gzipped, in the workspace's bytes
        let sha = &t.logs["run_5"];
        let log = gunzip(&blobs.lock().unwrap()[sha]);
        assert_eq!(log.lines().count(), 9, "{log}");
        assert!(log.contains(SECRET) && !log.contains(SERVICE_TOKEN) && !log.contains(GH_KEY), "{log}");
        assert!(t.uploads.values().any(|s| s == sha), "through /v1's uploads, which grant the workspace its bytes");

        // what it's doing (VEL-9): its first step in a PATCH, at once; its second with its events, which go anyway
        let patched: Vec<Value> = core
            .history
            .lock()
            .unwrap()
            .iter()
            .filter(|f| f["method"] == "PATCH" && f["path"] == "/v1/node/runs/5" && f["body"]["activity"].is_string())
            .map(|f| f["body"].clone())
            .collect();
        assert_eq!(patched, [json!({"activity": "Bash", "steps": 1})]);
        let doing: Vec<&Value> = t.doing.iter().filter(|(r, _)| r == "run_5").map(|(_, d)| d).collect();
        assert_eq!(doing.last(), Some(&&json!({"activity": "Bash", "steps": 2})), "{doing:?}");
        assert!(doing.windows(2).all(|w| w[0] != w[1]), "once each, when it changed: {doing:?}");
    }

    let args = std::fs::read_to_string(setup.bin.join("args")).unwrap();
    assert!(args.lines().any(|a| a == "--replay-user-messages"), "{args}");
    // done: nothing of the trace is left to do
    tokio::time::sleep(Duration::from_millis(200)).await;
    for name in ["run-5.trace", "run-5.masks", "run-5.log.gz"] {
        assert!(!dir.path(&format!("runs/{name}")).exists(), "{name} left behind");
    }
    assert_eq!(std::fs::read_to_string(dir.path("runs/traces-done")).unwrap(), "5\n");
}

#[tokio::test]
async fn events_go_in_batches_and_again_once_core_is_back() {
    let dir = Scratch::new("traces-batches");
    let setup = Setup::new(&dir, CHATTY);
    let opts = Opts::default();
    opts.traces.lock().unwrap().fail_appends = 1;
    opts.traces.lock().unwrap().fail_attaches = 1;
    let traces = opts.traces.clone();
    let mut core = Mock::start(opts).await;
    let (_node, ctl) = setup.node(&dir, &mut core).await;
    setup.wake(&ctl, 7, "Say it all.");
    core.call(10.0, |f| f["path"] == "/v1/node/runs/7" && f["body"]["status"].is_string()).await.expect("its end");
    until(&traces, 30.0, "its log attached past the store's refusal", |t| t.logs.contains_key("run_7")).await;

    let t = traces.lock().unwrap();
    let events = &t.events["run_7"];
    assert_eq!(events.len(), 252, "its prompt, 250 lines and its turn's end");
    whole(events);
    // the first alone (its answer says core's last), then batches of at most 100, each from where the last ended
    let appends: Vec<(i64, usize)> =
        t.appends.iter().filter(|(r, ..)| r == "run_7").map(|(_, f, n)| (*f, *n)).collect();
    assert_eq!(appends[0], (0, 1), "{appends:?}");
    assert!(appends.iter().all(|(_, n)| *n <= 100), "{appends:?}");
    for w in appends.windows(2) {
        assert_eq!(w[1].0, w[0].0 + w[0].1 as i64, "each batch follows on: {appends:?}");
    }
    assert!(appends.len() <= 6, "batches, not an event a call: {appends:?}");
}

#[tokio::test]
async fn a_node_started_later_goes_on_from_cores_last() {
    let dir = Scratch::new("traces-restart");
    let setup = Setup::new(&dir, STANDIN);
    let opts = Opts::default();
    let traces = opts.traces.clone();
    let mut core = Mock::start(opts).await;
    let (first, ctl) = setup.node(&dir, &mut core).await;
    setup.wake(&ctl, 6, "You are @scene. Relight the loft.");
    until(&traces, 10.0, "its first events", |t| t.events.get("run_6").is_some_and(|e| e.len() >= 5)).await;
    let before = traces.lock().unwrap().events["run_6"].len();

    // the node goes (an update): the run's keeper and session don't
    drop(first);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let sent_before = traces.lock().unwrap().appends.len();
    let (_second, ctl) = setup.node(&dir, &mut core).await;
    say(&ctl, 82, 6, "Also the sky.");
    core.call(10.0, |f| f["path"] == "/v1/node/runs/6" && f["body"]["status"].is_string()).await.expect("its end");
    until(&traces, 15.0, "its log attached", |t| t.logs.contains_key("run_6")).await;

    let t = traces.lock().unwrap();
    let events = &t.events["run_6"];
    assert_eq!(events.len(), 9, "{:?}", t.kinds("run_6"));
    whole(events);
    // the next node sent the run's first event again, heard core's last, and went on from there
    let after: Vec<(i64, usize)> =
        t.appends[sent_before..].iter().filter(|(r, ..)| r == "run_6").map(|(_, f, n)| (*f, *n)).collect();
    assert_eq!(after[0], (0, 1), "{after:?}");
    assert_eq!(after[1].0, before as i64, "from core's last + 1: {after:?}");
}

/// A Claude Code log on disk: a session's prompt, a tool call and its result, and its turn's end at `total`.
fn log(session: &str, startup: bool, total: f64, words: &str) -> String {
    let mut lines = vec![];
    if startup {
        lines.push(json!({"type": "system", "subtype": "hook_started", "hook_name": "SessionStart:startup", "session_id": session}));
    }
    lines.extend([
        json!({"type": "user", "message": {"role": "user", "content": words}, "session_id": session, "isReplay": true,
               "timestamp": "2026-10-20T10:00:00.000Z"}),
        json!({"type": "assistant", "message": {"model": "claude-opus-5-5", "id": "msg_1",
               "content": [{"type": "tool_use", "id": "toolu_1", "name": "Bash", "input": {"command": "ls"}}]},
               "session_id": session, "timestamp": "2026-10-20T10:00:01.000Z"}),
        json!({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_1",
               "content": format!("token={GH_KEY}")}]}, "session_id": session, "timestamp": "2026-10-20T10:00:02.000Z"}),
        json!({"type": "result", "subtype": "success", "is_error": false, "total_cost_usd": total, "session_id": session}),
    ]);
    lines.iter().map(|l| format!("{l}\n")).collect()
}

fn backfill(dir: &Path, server: &str) -> std::process::Output {
    let config = dir.join("agent.toml");
    std::fs::write(&config, format!("server = {server:?}\ntoken = {TOKEN:?}\n")).unwrap();
    std::process::Command::new(env!("CARGO_BIN_EXE_pointman"))
        .args(["traces", "backfill", "--pause-ms", "0"])
        .env("HOME", dir.join("home"))
        .env("POINTMAN_AGENT_CONFIG", &config)
        .env("XDG_CONFIG_HOME", dir.join("xdg"))
        .env_remove("MB_RUN_ID")
        .env_remove("POINTMAN_RUN_ID")
        // a stalled run's ten tries in well under a second
        .env("POINTMAN_TRACE_RETRY_MS", "5")
        .output()
        .unwrap()
}

#[tokio::test]
async fn backfill_sends_the_logs_on_disk_once_oldest_first() {
    let dir = Scratch::new("traces-backfill");
    let runs = dir.path("home/.local/state/message-board/runs");
    std::fs::create_dir_all(&runs).unwrap();
    let write = |name: &str, text: &str| {
        std::fs::write(runs.join(name), text).unwrap();
        std::thread::sleep(Duration::from_millis(20)); // each part written after the one before
    };
    // a new session's run; then a run that resumed it, in two parts (it moved accounts)
    write("run-11.json", &log("s5", true, 1.0, "first"));
    write("run-12-1.json", &log("s5", false, 1.25, "second, before its move"));
    write("run-12.json", &log("s5", false, 1.5, "second, after it"));
    // Codex's log, which isn't Claude Code's, and a run still going (its trace is its node's)
    write("run-13.json", "{\"type\":\"thread.started\",\"thread_id\":\"t1\"}\n");
    write("run-14.json", &log("s6", true, 2.0, "going"));
    write("run-14.meta.json", "{}");

    let opts = Opts::default();
    let (traces, blobs) = (opts.traces.clone(), opts.blobs.clone());
    let core = Mock::start(opts).await;
    let out = tokio::task::spawn_blocking({
        let (dir, url) = (dir.0.clone(), core.url());
        move || backfill(&dir, &url)
    })
    .await
    .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{said}\n{}", String::from_utf8_lossy(&out.stderr));
    assert!(said.contains("2 runs sent (13 events), 2 skipped"), "{said}");

    let t = traces.lock().unwrap();
    assert_eq!(t.events.keys().collect::<Vec<_>>(), ["run_11", "run_12"]);
    assert_eq!(
        t.kinds("run_11"),
        ["KIND_SYSTEM", "KIND_PROMPT", "KIND_TOOL_CALL", "KIND_TOOL_RESULT", "KIND_TURN_END"]
    );
    let twelve = &t.events["run_12"];
    whole(twelve);
    assert_eq!(twelve.len(), 8, "both parts, as one run");
    assert_eq!(twelve[0]["text"], "second, before its move", "the part before first");
    assert_eq!(twelve[4]["text"], "second, after it");
    // costs follow the session across runs: run 11 left it at 1.0
    assert_eq!(t.events["run_11"][4]["costUsd"].as_f64(), Some(1.0));
    assert_eq!(twelve[3]["costUsd"].as_f64(), Some(0.25));
    assert_eq!(twelve[7]["costUsd"].as_f64(), Some(0.25));
    assert_eq!(t.events["run_11"][3]["text"], format!("token={SECRET}"), "masked the same way");
    let log12 = gunzip(&blobs.lock().unwrap()[&t.logs["run_12"]]);
    assert_eq!(log12.lines().count(), 8);
    assert!(!log12.contains(GH_KEY));
    let appended = t.appends.len();
    drop(t);

    // again: nothing more goes
    let out = tokio::task::spawn_blocking({
        let (dir, url) = (dir.0.clone(), core.url());
        move || backfill(&dir, &url)
    })
    .await
    .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("0 runs sent (0 events), 4 skipped"), "{said}");
    assert_eq!(traces.lock().unwrap().appends.len(), appended);
}

/// shipwright's find ([23580]): a core whose `last` doesn't cover what was sent got the same batch again at once,
/// forever. Now that's no progress, waited out with the backoff: a handful of calls in 10 s, and the run's own end
/// is reported as ever.
#[tokio::test]
async fn a_core_whose_last_never_moves_gets_a_handful_of_calls() {
    let dir = Scratch::new("traces-stale");
    let setup = Setup::new(&dir, CHATTY);
    let opts = Opts::default();
    opts.traces.lock().unwrap().stale = true;
    let traces = opts.traces.clone();
    let mut core = Mock::start(opts).await;
    let (_node, ctl) = setup.node(&dir, &mut core).await;
    setup.wake(&ctl, 8, "Say it all.");
    let end =
        core.call(10.0, |f| f["path"] == "/v1/node/runs/8" && f["body"]["status"].is_string()).await.expect("its end");
    assert_eq!(end["body"]["status"], "done", "{end}");
    tokio::time::sleep(Duration::from_secs(10)).await;
    let t = traces.lock().unwrap();
    let calls = t.appends.iter().filter(|(r, ..)| r == "run_8").count();
    assert!((1..=10).contains(&calls), "{calls} appends in 10 s: {:?}", t.appends);
    assert!(!t.logs.contains_key("run_8"), "its log waits until core has its events");
    drop(t);
    assert!(dir.path("runs/run-8.trace").exists(), "its trace is left for the next pass, not dropped");
}

/// A backfill ends whatever core answers: a run core never takes is left for the next backfill after its ten tries.
#[tokio::test]
async fn backfill_ends_when_core_never_takes_a_run() {
    let dir = Scratch::new("traces-backfill-stale");
    let runs = dir.path("home/.local/state/message-board/runs");
    std::fs::create_dir_all(&runs).unwrap();
    std::fs::write(runs.join("run-21.json"), log("s7", true, 1.0, "first")).unwrap();
    let opts = Opts::default();
    opts.traces.lock().unwrap().stale = true;
    let traces = opts.traces.clone();
    let core = Mock::start(opts).await;
    let started = std::time::Instant::now();
    let out = tokio::task::spawn_blocking({
        let (dir, url) = (dir.0.clone(), core.url());
        move || backfill(&dir, &url)
    })
    .await
    .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(!out.status.success(), "a run not sent fails the backfill: {said}");
    assert!(said.contains("run 21: no progress in 10 tries") && said.contains("0 runs sent"), "{said}");
    assert!(started.elapsed() < Duration::from_secs(30), "it ended: {:?}", started.elapsed());
    let calls = traces.lock().unwrap().appends.len();
    assert!(calls <= 11, "{calls} appends");
    assert!(!runs.join("traces-done").exists(), "it isn't noted done: the next backfill tries it again");
}
