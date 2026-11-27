//! The node end to end, against a mock core (tests/mock): the real binary, a real WebSocket, a real
//! Unix socket. Run against a real local core with scripts/local_core.py (README).

// Unix only for now: these drive the node through its Unix socket, signals and sh stand-ins (MB-359).
#![cfg(unix)]

mod mock;

use std::collections::HashSet;
use std::os::unix::fs::PermissionsExt;
use std::process::Stdio;
use std::time::{Duration, Instant};

use mock::{Ctl, Event, Mock, Node, Opts, Scratch, TOKEN};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

struct Client {
    lines: tokio::io::Lines<BufReader<tokio::net::unix::OwnedReadHalf>>,
    w: tokio::net::unix::OwnedWriteHalf,
}

impl Client {
    async fn connect(path: &std::path::Path) -> Client {
        let (r, w) = UnixStream::connect(path).await.unwrap().into_split();
        Client { lines: BufReader::new(r).lines(), w }
    }

    async fn send(&mut self, v: Value) {
        self.w.write_all(format!("{v}\n").as_bytes()).await.unwrap();
    }

    async fn recv(&mut self, secs: f64) -> Value {
        let line = tokio::time::timeout(Duration::from_secs_f64(secs), self.lines.next_line())
            .await
            .expect("an answer in time")
            .unwrap()
            .expect("a line");
        serde_json::from_str(&line).unwrap()
    }
}

fn rpc(id: Value, method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

#[tokio::test]
async fn hello_then_ping_jobs_are_done_and_reported() {
    let dir = Scratch::new("ping");
    let mut core = Mock::start(Opts::default()).await;
    let node = Node::start(&dir, &core.url(), TOKEN, &[]);

    let (_, hello, auth, ctl) = core.hello(5.0).await.expect("hello");
    assert_eq!(auth.as_deref(), Some(format!("Bearer {TOKEN}").as_str()));
    assert_eq!(hello["t"], "hello");
    assert_eq!(hello["protocol"], 2);
    assert_eq!(hello["node"], "testnode");
    assert_eq!(hello["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(hello["kinds"], json!(["node_ping"]));
    assert_eq!(hello["extensions"], json!([]));
    assert!(hello["machine"].as_str().is_some_and(|m| !m.is_empty()));

    ctl.send(Ctl::Send(json!({"t": "command", "id": 412, "kind": "node_ping", "params": {}, "machine": "studio"})))
        .unwrap();
    let patch = core.call(5.0, |f| f["path"] == "/v1/node/requests/412").await.expect("a report");
    assert_eq!(patch["method"], "PATCH");
    assert_eq!(patch["body"]["status"], "done");
    assert_eq!(patch["body"]["message"], "pong from testnode");
    assert_eq!(patch["body"]["result"], json!({"node": "testnode", "version": env!("CARGO_PKG_VERSION")}));
    assert_eq!(patch["query"], json!({}));
    assert_eq!(patch["headers"], json!({}), "a report uses the stream's own token");

    ctl.send(Ctl::Send(json!({"t": "command", "id": 413, "kind": "resolve_render", "params": {}}))).unwrap();
    let patch = core.call(5.0, |f| f["path"] == "/v1/node/requests/413").await.expect("a report");
    assert_eq!(patch["body"]["status"], "failed");
    assert!(patch["body"]["message"].as_str().unwrap().contains("resolve_render"));

    // the token is never in the log
    tokio::time::sleep(Duration::from_millis(100)).await;
    let log = node.log_text();
    assert!(!log.contains(TOKEN), "the token leaked into the log:\n{log}");
    assert!(log.contains("PATCH /v1/node/requests/412 200"), "{log}");
}

/// What the node writes on the stream is stream.proto's Frames in the standard JSON (protocol 2, TYPES-12), read
/// here off the raw wire rather than through the stand-in's converter: its hello, and a job's report as a call
/// whose body is JSON text.
#[tokio::test]
async fn the_nodes_wire_is_frames() {
    let dir = Scratch::new("wire");
    let mut core = Mock::start(Opts::default()).await;
    let _node = Node::start(&dir, &core.url(), TOKEN, &[]);
    let (_, _, _, ctl) = core.hello(5.0).await.expect("hello");
    ctl.send(Ctl::Send(json!({"t": "command", "id": 412, "kind": "node_ping", "params": {}}))).unwrap();
    core.call(5.0, |f| f["path"] == "/v1/node/requests/412").await.expect("a report");
    let wire: Vec<Value> = core.wire.lock().unwrap().iter().map(|t| serde_json::from_str(t).unwrap()).collect();
    for f in &wire {
        let kinds: Vec<&String> = f.as_object().expect("a Frame is an object").keys().collect();
        assert_eq!(kinds.len(), 1, "one of Frame's kinds: {f}");
        assert!(f.get("t").is_none(), "no protocol 1: {f}");
    }
    let hello = &wire[0]["nodeHello"];
    assert_eq!((hello["protocol"].clone(), hello["node"].clone()), (json!(2), json!("testnode")));
    assert_eq!(hello["offer"]["kinds"], json!(["node_ping"]));
    // its machine by name, as a node names itself (TYPES-20: core's welcome gives it back with its id)
    assert!(hello["machine"]["name"].as_str().is_some_and(|m| !m.is_empty()), "{hello}");
    let report = wire.iter().map(|f| &f["call"]).find(|c| c["path"] == "/v1/node/requests/412").expect("its report");
    assert_eq!(report["method"], "PATCH");
    assert!(report["id"].as_str().is_some_and(|id| id.parse::<u64>().is_ok()), "a uint64 is a string: {report}");
    let body: Value = serde_json::from_str(report["body"].as_str().expect("the body is JSON text")).unwrap();
    assert_eq!((body["status"].clone(), body["message"].clone()), (json!("done"), json!("pong from testnode")));
}

/// Only the kinds the node said it takes run: a node started with node_ping alone never runs a
/// secret job (or a wake) because core asked.
#[tokio::test]
async fn undeclared_kinds_are_refused_and_never_run() {
    let dir = Scratch::new("kinds2");
    let mut core = Mock::start(Opts::default()).await;
    let node = Node::start(&dir, &core.url(), TOKEN, &[]);
    let (_, hello, _, ctl) = core.hello(5.0).await.unwrap();
    assert_eq!(hello["kinds"], json!(["node_ping"]));
    let share = json!({"secret_id": 5, "path": "~/.ssh/id_ed25519", "machines": ["x"]});
    ctl.send(Ctl::Send(json!({"t": "command", "id": 61, "kind": "secret_read", "params": share}))).unwrap();
    ctl.send(Ctl::Send(json!({"t": "command", "id": 62, "kind": "agent.wake", "params": {"run_id": 1}}))).unwrap();
    // both refused, reported in whichever order (the node's runtime has several threads)
    let mut reports = std::collections::BTreeMap::new();
    while reports.len() < 2 {
        let patch = core
            .call(10.0, |f| {
                ["/v1/node/requests/61", "/v1/node/requests/62"].contains(&f["path"].as_str().unwrap_or(""))
            })
            .await
            .expect("a report");
        reports.insert(patch["path"].as_str().unwrap().to_string(), patch);
    }
    for (id, kind) in [(61, "secret_read"), (62, "agent.wake")] {
        let patch = &reports[&format!("/v1/node/requests/{id}")];
        assert_eq!(patch["body"]["status"], "failed");
        assert!(patch["body"]["message"].as_str().unwrap().contains(&format!("doesn't take {kind} jobs")), "{patch}");
    }
    // nothing of the job ran: no machine keys asked for, no run touched
    let more = core
        .call(1.0, |f| {
            f["path"].as_str().is_some_and(|p| p.starts_with("/v1/node/agent") || p.starts_with("/v1/node/runs"))
        })
        .await;
    assert!(more.is_none(), "{more:?}");
    // what it does take still runs
    ctl.send(Ctl::Send(json!({"t": "command", "id": 63, "kind": "node_ping", "params": {}}))).unwrap();
    let patch = core.call(5.0, |f| f["path"] == "/v1/node/requests/63").await.unwrap();
    assert_eq!(patch["body"]["status"], "done");
    assert!(node.log_text().contains("refused: this node doesn't take secret_read jobs"));
}

#[tokio::test]
async fn kinds_flag_is_sent() {
    let dir = Scratch::new("kinds");
    let mut core = Mock::start(Opts::default()).await;
    let _node = Node::start(&dir, &core.url(), TOKEN, &["--kinds", "node_ping,rescan"]);
    let (_, hello, _, _) = core.hello(5.0).await.expect("hello");
    assert_eq!(hello["kinds"], json!(["node_ping", "rescan"]));
}

#[tokio::test]
async fn a_command_sent_again_after_a_reconnect_is_not_run_twice() {
    let dir = Scratch::new("again");
    let mut core = Mock::start(Opts::default()).await;
    let node = Node::start(&dir, &core.url(), TOKEN, &[]);
    let (c1, _, _, ctl) = core.hello(5.0).await.unwrap();
    let cmd = json!({"t": "command", "id": 7, "kind": "node_ping", "params": {}, "machine": null});
    ctl.send(Ctl::Send(cmd.clone())).unwrap();
    core.call(5.0, |f| f["path"] == "/v1/node/requests/7").await.expect("the first report");
    tokio::time::sleep(Duration::from_millis(200)).await; // its reply lands before core goes

    // core restarts: the node reconnects and says hello again, and core sends the command again
    ctl.send(Ctl::Close).unwrap();
    let (c2, hello, _, ctl) = core.hello(5.0).await.expect("hello again");
    assert_ne!(c1, c2);
    assert_eq!(hello["node"], "testnode");
    ctl.send(Ctl::Send(cmd)).unwrap();
    ctl.send(Ctl::Send(json!({"t": "command", "id": 8, "kind": "node_ping", "params": {}}))).unwrap();
    let mut paths = Vec::new();
    core.wait(1.5, |e| {
        if let Event::Frame { frame, .. } = e {
            // the jobs' reports (a reconnect also asks for app settings, MB-366)
            let path = frame["path"].as_str().unwrap_or("");
            if path.starts_with("/v1/node/requests/") {
                paths.push(path.to_string());
            }
        }
        None::<()>
    })
    .await;
    assert_eq!(paths, ["/v1/node/requests/8"], "command 7 must not run again");
    let log = node.log_text();
    assert!(log.contains("command 7 (node_ping) again"), "{log}");
    assert_eq!(log.matches("command 7 (node_ping) done").count(), 1, "{log}");
}

#[tokio::test]
async fn a_cancelled_job_is_stopped_and_reported() {
    let dir = Scratch::new("cancel");
    let mut core = Mock::start(Opts::default()).await;
    let node = Node::start(&dir, &core.url(), TOKEN, &[]);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    ctl.send(Ctl::Send(json!({"t": "command", "id": 31, "kind": "node_ping", "params": {"delay_ms": 1500}}))).unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    ctl.send(Ctl::Send(json!({"t": "cancel", "id": 31}))).unwrap();
    let patch = core.call(2.0, |f| f["path"] == "/v1/node/requests/31").await.expect("a report");
    assert_eq!(patch["body"]["status"], "cancelled");
    assert_eq!(patch["body"]["message"], "cancelled; stopped on testnode");
    // stopped: it never reports done
    assert!(core.call(2.0, |f| f["path"] == "/v1/node/requests/31").await.is_none());

    // a cancel for a job that already finished sends nothing
    ctl.send(Ctl::Send(json!({"t": "command", "id": 32, "kind": "node_ping", "params": {}}))).unwrap();
    let done = core.call(2.0, |f| f["path"] == "/v1/node/requests/32").await.unwrap();
    assert_eq!(done["body"]["status"], "done");
    ctl.send(Ctl::Send(json!({"t": "cancel", "id": 32}))).unwrap();
    assert!(core.call(1.0, |f| f["path"] == "/v1/node/requests/32").await.is_none());
    let log = node.log_text();
    assert!(log.contains("command 31 cancelled: stopped"), "{log}");
    assert!(log.contains("command 32 cancelled, but it isn't running here"), "{log}");
    assert!(!log.contains("command 31 (node_ping) done"), "{log}");
}

#[tokio::test]
async fn update_changes_kinds_without_reconnecting() {
    let dir = Scratch::new("update");
    let mut core = Mock::start(Opts::default()).await;
    // harnesses only from an empty folder and a home of its own (the node's own harnesses' folder is in it), so the
    // update says none whatever this computer has
    let (none, home) = (dir.path("none"), dir.path("home"));
    std::fs::create_dir_all(&home).unwrap();
    let node = Node::start_with_env(&dir, &core.url(), TOKEN, &[], &[("POINTMAN_HARNESSES_IN", &none), ("HOME", &home)]);
    let (c1, hello, _, ctl) = core.hello(5.0).await.unwrap();
    assert_eq!(hello["kinds"], json!(["node_ping"]));
    node.socket_ready().await;
    let update = |kinds: &str| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_pointman"))
            .args(["update", "--kinds", kinds, "--socket"])
            .arg(&node.socket)
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    };
    let said = update("node_ping,rescan");
    assert!(said.contains(r#"["node_ping","rescan"]"#) && said.contains("core has been told"), "{said}");
    let frame = core
        .wait(2.0, |e| match e {
            Event::Frame { conn, frame } if frame["t"] == "update" => Some((conn, frame)),
            _ => None,
        })
        .await
        .expect("an update frame");
    assert_eq!(frame, (c1, json!({"t": "update", "kinds": ["node_ping", "rescan"], "extensions": [], "harnesses": []})));

    // the next hello says the new kinds
    ctl.send(Ctl::Close).unwrap();
    let (_, hello, _, _) = core.hello(5.0).await.unwrap();
    assert_eq!(hello["kinds"], json!(["node_ping", "rescan"]));

    // and none at all
    update("");
    let frame = core
        .wait(2.0, |e| match e {
            Event::Frame { frame, .. } if frame["t"] == "update" => Some(frame),
            _ => None,
        })
        .await
        .unwrap();
    assert_eq!(frame["kinds"], json!([]));
}

/// The vault's jobs through the stream: the key goes to core, a share is sealed, a save opens it and
/// writes it, a bad path fails, and no value is in any report or the log.
#[tokio::test]
async fn vault_jobs_share_and_save_without_saying_a_value() {
    const VALUE: &str = "sk-live-0123456789abcdef";
    let dir = Scratch::new("vault");
    let home = dir.path("home");
    std::fs::create_dir_all(home.join("a")).unwrap();
    std::fs::create_dir_all(home.join("b")).unwrap();
    std::fs::write(home.join("a/.env"), format!("OPENAI_API_KEY={VALUE}\nOTHER=1\n")).unwrap();
    std::fs::write(home.join("b/.env"), "EXISTING=1\n").unwrap();
    let key_file = dir.path("state/secret.key");
    let opts = Opts::default();
    let vault = opts.vault.clone();
    let mut core = Mock::start(opts).await;
    let key_arg = key_file.to_string_lossy().to_string();
    let node = Node::start_with_env(
        &dir,
        &core.url(),
        TOKEN,
        &["--machine", "studio", "--kinds", "node_ping,secret_read,secret_save,secret_reseal", "--key-file", &key_arg],
        &[("HOME", home.as_path())],
    );
    let (_, hello, _, ctl) = core.hello(5.0).await.unwrap();
    assert_eq!(hello["machine"], "studio");
    // the key goes to core first, as the Python node sends it
    let put = core.call(5.0, |f| f["path"] == "/v1/node/agent/machine-key").await.expect("the machine key");
    assert_eq!(put["method"], "PUT");
    assert_eq!(put["body"]["machine"], "studio");
    assert_eq!(put["body"]["opens"], json!(["v1", "age"]));
    assert_eq!(std::fs::metadata(&key_file).unwrap().permissions().mode() & 0o777, 0o600);

    let share = json!({"secret_id": 5, "path": "~/a/.env", "keys": ["OPENAI_API_KEY"], "machines": ["studio"]});
    ctl.send(Ctl::Send(json!({"t": "command", "id": 51, "kind": "secret_read", "params": share}))).unwrap();
    let done = core.call(5.0, |f| f["path"] == "/v1/node/requests/51").await.expect("a report");
    assert_eq!(
        done["body"],
        json!({"status": "done", "message": "Shared OPENAI_API_KEY", "progress": 100, "result": {"message_id": 99}})
    );
    assert!(!vault.lock().unwrap().seals[&(5, "studio".to_string())].contains(VALUE));

    let save = json!({"secret_id": 5, "path": "~/b"});
    ctl.send(Ctl::Send(json!({"t": "command", "id": 52, "kind": "secret_save", "params": save}))).unwrap();
    let done = core.call(5.0, |f| f["path"] == "/v1/node/requests/52").await.expect("a report");
    assert_eq!(done["body"]["status"], "done", "{done}");
    assert!(done["body"]["message"].as_str().unwrap().contains("added OPENAI_API_KEY"));
    assert_eq!(std::fs::read_to_string(home.join("b/.env")).unwrap(), format!("EXISTING=1\nOPENAI_API_KEY={VALUE}\n"));
    assert_eq!(std::fs::metadata(home.join("b/.env")).unwrap().permissions().mode() & 0o777, 0o600);

    // nothing leaves home; and a secret not sealed for this machine fails, saying why
    let out = json!({"secret_id": 5, "path": "/etc/stolen"});
    ctl.send(Ctl::Send(json!({"t": "command", "id": 53, "kind": "secret_save", "params": out}))).unwrap();
    let failed = core.call(5.0, |f| f["path"] == "/v1/node/requests/53").await.unwrap();
    assert_eq!(failed["body"]["status"], "failed");
    assert!(failed["body"]["message"].as_str().unwrap().contains("isn't under"), "{failed}");
    assert!(failed["body"].get("progress").is_none());
    let other = json!({"secret_id": 6, "path": "~/b"});
    ctl.send(Ctl::Send(json!({"t": "command", "id": 54, "kind": "secret_save", "params": other}))).unwrap();
    let failed = core.call(5.0, |f| f["path"] == "/v1/node/requests/54").await.unwrap();
    assert!(failed["body"]["message"].as_str().unwrap().contains("404"), "{failed}");

    tokio::time::sleep(Duration::from_millis(100)).await;
    let log = node.log_text();
    let private = std::fs::read_to_string(&key_file).unwrap();
    assert!(!log.contains(VALUE) && !log.contains(private.trim()), "a secret in the log:\n{log}");
    assert!(log.contains("secrets: this machine's key ") && log.contains("is approved"), "{log}");
}

#[tokio::test]
async fn a_lost_report_is_sent_again_but_the_job_is_not_redone() {
    let dir = Scratch::new("lost");
    let opts = Opts::default();
    opts.hang_first_patch.store(true, std::sync::atomic::Ordering::SeqCst);
    let mut core = Mock::start(opts).await;
    let node = Node::start(&dir, &core.url(), TOKEN, &[]);
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let cmd = json!({"t": "command", "id": 21, "kind": "node_ping", "params": {}});
    ctl.send(Ctl::Send(cmd.clone())).unwrap();
    core.call(5.0, |f| f["path"] == "/v1/node/requests/21").await.expect("the report (never answered)");
    // the stream drops before core answers it; core still has the job as running, so sends it again
    ctl.send(Ctl::Close).unwrap();
    let (_, _, _, ctl) = core.hello(5.0).await.expect("hello again");
    ctl.send(Ctl::Send(cmd)).unwrap();
    let again = core.call(5.0, |f| f["path"] == "/v1/node/requests/21").await.expect("the report, sent again");
    assert_eq!(again["body"]["status"], "done");
    tokio::time::sleep(Duration::from_millis(200)).await;
    let log = node.log_text();
    assert_eq!(log.matches("command 21 (node_ping) done").count(), 1, "{log}");
    assert!(log.contains("command 21 (node_ping) again"), "{log}");
    assert!(log.contains("PATCH /v1/node/requests/21 200"), "{log}");
}

/// A command that acts as you (thread 10562 [11215]): its card is asked on its own connection, its calls go on that
/// connection alone, and core hears it's done when the connection closes.
#[tokio::test]
async fn a_card_is_asked_used_and_ended_on_its_own_connection() {
    let dir = Scratch::new("card");
    let mut core = Mock::start(Opts::default()).await;
    let node = Node::start(&dir, &core.url(), TOKEN, &[]);
    core.hello(5.0).await.unwrap();
    node.socket_ready().await;
    let mut c = Client::connect(&node.socket).await;
    c.send(json!({"id": 1, "op": "person.ask", "command": "pointman secrets list", "summary": "List the secrets",
                  "routes": [{"method": "GET", "path": "/v1/workspaces/ws_1/secrets"}], "limit": 1}))
        .await;
    let a = c.recv(10.0).await;
    assert_eq!(
        (a["id"].clone(), a["state"].clone(), a["approval"].clone()),
        (json!(1), json!("approved"), json!("apr_1"))
    );
    // another connection has no card
    let mut other = Client::connect(&node.socket).await;
    other.send(json!({"id": 7, "op": "person.call", "method": "GET", "path": "/v1/workspaces/ws_1/secrets"})).await;
    assert_eq!(other.recv(5.0).await["error"], "nothing approved on this connection: person.ask first");
    c.send(json!({"id": 2, "op": "person.call", "method": "GET", "path": "/v1/workspaces/ws_1/secrets"})).await;
    let a = c.recv(5.0).await;
    assert_eq!(
        (a["id"].clone(), a["status"].clone(), a["body"].clone()),
        (json!(2), json!(200), json!({"made": "/v1/workspaces/ws_1/secrets"}))
    );
    drop(c);
    let done = core.seen(0, 5.0, |f| f["path"] == "/v1/node/approvals/apr_1/done").await.expect("done once it closed");
    let asked = core.seen(0, 1.0, |f| f["path"] == "/v1/node/approvals").await.unwrap();
    let machine = asked["body"]["machine"].as_str().unwrap().to_string();
    assert!(!machine.is_empty());
    assert_eq!(asked["body"]["command"], "pointman secrets list");
    assert_eq!(done["query"]["machine"], json!(machine), "as core's other node routes take it");
    let made = core.seen(0, 1.0, |f| f["path"] == "/v1/node/approvals/apr_1/calls").await.unwrap();
    assert_eq!(made["body"], json!({"machine": machine, "method": "GET", "path": "/v1/workspaces/ws_1/secrets"}));
    // the other connection closing asks core nothing
    drop(other);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let dones =
        core.history.lock().unwrap().iter().filter(|f| f["path"].as_str().unwrap_or("").ends_with("/done")).count();
    assert_eq!(dones, 1);
}

/// A read card (PT-5) goes only to `pm` in a terminal that isn't an agent's. This test's process has no terminal of
/// its own when an agent or CI runs it, so the node refuses the ask before core hears of it.
#[tokio::test]
async fn a_read_card_isnt_asked_for_a_process_with_no_terminal() {
    if std::fs::File::open("/dev/tty").is_ok() {
        eprintln!("skipped: this test's process has a terminal of its own");
        return;
    }
    let dir = Scratch::new("readcard");
    let mut core = Mock::start(Opts::default()).await;
    let node = Node::start(&dir, &core.url(), TOKEN, &[]);
    core.hello(5.0).await.unwrap();
    node.socket_ready().await;
    let mut c = Client::connect(&node.socket).await;
    c.send(json!({"id": 1, "op": "person.ask", "kind": "read", "command": "pm", "summary": "Read your Needs you",
                  "routes": [{"method": "GET", "path": "/v1/workspaces/ws_1/needs-you"}]}))
        .await;
    let a = c.recv(10.0).await;
    let error = a["error"].as_str().unwrap_or_default();
    assert!(error.contains("in a terminal") || error.contains("agent's session"), "{a}");
    assert!(core.seen(0, 0.5, |f| f["path"] == "/v1/node/approvals").await.is_none(), "core heard no ask");
}

/// An agent's `/secrets add NAME <value>` (James, thread 7431 [13773]): the value goes into the vault from this
/// machine, by the agent's own store_secret, and the post goes on with `pointman://secret/NAME` in its place. No
/// frame to core carries the value, and the file the vault read is gone. One whose value can't be told or stored is
/// never sent.
#[tokio::test]
async fn an_agents_secret_in_a_post_goes_into_the_vault_from_here() {
    const VALUE: &str = "glc_typed-in-a-post-0123";
    let dir = Scratch::new("secpost");
    let home = dir.path("home");
    std::fs::create_dir_all(&home).unwrap();
    let opts = Opts::default();
    let vault = opts.vault.clone();
    let mut core = Mock::start(opts).await;
    let node = Node::start_with_env(&dir, &core.url(), TOKEN, &[], &[("HOME", &home)]);
    core.hello(5.0).await.unwrap();
    node.socket_ready().await;
    let mut c = Client::connect(&node.socket).await;
    let headers = json!({"Authorization": "Bearer agent-token", "X-MB-Session": "sess-1", "Mcp-Session-Id": "m-1"});
    let post = |id: i64, text: &str| {
        let args = json!({"channel": "ch_812", "blocks": [text]});
        json!({"id": id, "headers": headers, "body": rpc(json!(id), "tools/call", json!({"name": "create_post", "arguments": args}))})
    };
    c.send(post(1, &format!("/secrets add GRAFANA_API_KEY {VALUE} --access @scene\nFor the dashboards."))).await;
    let a = c.recv(15.0).await;
    assert_eq!(a["status"], 200, "{a}");
    let said = &a["body"]["result"]["content"];
    assert!(said[0]["text"].as_str().unwrap().contains("went into the vault as GRAFANA_API_KEY"), "{a}");
    // the mock echoes what was posted
    assert_eq!(
        said[1]["text"],
        "/secrets add GRAFANA_API_KEY pointman://secret/GRAFANA_API_KEY --access @scene\nFor the dashboards."
    );
    let stored = vault.lock().unwrap().stored.clone();
    assert_eq!(stored.len(), 1);
    assert_eq!((stored[0]["name"].clone(), stored[0]["access"].clone()), (json!("GRAFANA_API_KEY"), json!(["@scene"])));
    assert_eq!(stored[0]["headers"]["authorization"], "Bearer agent-token", "as the agent, never the node");
    assert_eq!(stored[0]["headers"]["mcp-session-id"], "m-1", "in its own session");
    let payload = stored[0]["payload"].as_str().unwrap().as_bytes().to_vec();
    assert_eq!(pointman_vault::environment(&payload).unwrap(), [("GRAFANA_API_KEY".to_string(), VALUE.to_string())]);
    let calls: Vec<Value> = core.history.lock().unwrap().iter().filter(|f| f["path"] == "/mcp").cloned().collect();
    assert_eq!(calls.len(), 2, "store_secret, then the post");
    assert_eq!(calls[0]["body"]["params"]["name"], "store_secret");
    assert!(core.history.lock().unwrap().iter().all(|f| !f.to_string().contains(VALUE)), "the value went to core");
    let posts = home.join(".cache/pointman/secret-posts");
    assert_eq!(std::fs::read_dir(&posts).map(|d| d.count()).unwrap_or(0), 0, "the file the vault read is gone");
    // refused, and nothing sent: a quote that doesn't close, a value no .env line can hold
    for (id, text, why) in [
        (2, format!("/secrets add K '{VALUE}"), "unclosed quote"),
        (3, format!("/secrets add K \"'{VALUE}\""), "can't go in a .env line"),
    ] {
        c.send(post(id, &text)).await;
        let a = c.recv(10.0).await;
        assert_eq!(a["body"]["result"]["isError"], true, "{a}");
        let told = a["body"]["result"]["content"][0]["text"].as_str().unwrap().to_string();
        assert!(told.contains("Not posted") && told.contains(why) && !told.contains(VALUE), "{told}");
    }
    let n = core.history.lock().unwrap().iter().filter(|f| f["path"] == "/mcp").count();
    assert_eq!(n, 2, "neither went to core");
    assert!(core.history.lock().unwrap().iter().all(|f| !f.to_string().contains(VALUE)));
}

#[tokio::test]
async fn socket_calls_run_side_by_side_and_answer_by_id() {
    let dir = Scratch::new("sock");
    let mut core = Mock::start(Opts::default()).await;
    let node = Node::start(&dir, &core.url(), TOKEN, &[]);
    core.hello(5.0).await.unwrap();
    node.socket_ready().await;
    let mode = std::fs::metadata(&node.socket).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);

    let mut c = Client::connect(&node.socket).await;
    let headers = json!({"Authorization": "Bearer session-token", "X-MB-Session": "sess-1", "Cookie": "c",
                         "x-evil": "no", "Accept": "application/json, text/event-stream"});
    c.send(json!({"id": "slow", "headers": headers, "body": rpc(json!(1), "sleep", json!({"ms": 600}))})).await;
    c.send(json!({"id": 2, "headers": headers, "body": rpc(json!(2), "sleep", json!({"ms": 10}))})).await;
    c.send(json!({"id": 3, "headers": headers, "body": rpc(json!(3), "sleep", json!({"ms": 300}))})).await;
    let mut order = Vec::new();
    for _ in 0..3 {
        let a = c.recv(5.0).await;
        assert_eq!(a["status"], 200);
        // each answer is its own call's: the JSON-RPC id matches the line's
        let want = match &a["id"] {
            Value::String(s) if s == "slow" => 1,
            Value::Number(n) => n.as_u64().unwrap(),
            other => panic!("{other}"),
        };
        assert_eq!(a["body"]["id"], want);
        let h = &a["body"]["result"]["headers"];
        assert_eq!(
            h,
            &json!({"authorization": "Bearer session-token", "x-mb-session": "sess-1",
                              "accept": "application/json, text/event-stream"})
        );
        order.push(a["id"].clone());
    }
    // side by side: each answered when its own sleep was over; one at a time, "slow" (sent first) would answer first.
    // Not a time: with the binary's other tests running, the three took 2 s on mac-m4, side by side all the same
    // (MB-643).
    assert_eq!(order, [json!(2), json!(3), json!("slow")]);

    // a notification: core answers 202 with nothing
    c.send(json!({"id": 4, "headers": {"authorization": "Bearer session-token"},
                  "body": {"jsonrpc": "2.0", "method": "notifications/initialized"}}))
        .await;
    let a = c.recv(5.0).await;
    assert_eq!((a["id"].clone(), a["status"].clone(), a["body"].clone()), (json!(4), json!(202), Value::Null));

    // a line that isn't one
    c.send(json!("nonsense")).await;
    let a = c.recv(5.0).await;
    assert_eq!(a["status"], 400);

    // and the call frames carried what the doc says
    let f = core.call(1.0, |f| f["body"]["method"] == "sleep").await.unwrap();
    assert_eq!((f["method"].as_str(), f["path"].as_str()), (Some("POST"), Some("/mcp")));
    assert!(f["id"].is_u64());

    let log = node.log_text();
    assert!(!log.contains("session-token") && !log.contains("sess-1"), "secrets in the log:\n{log}");
}

#[tokio::test]
async fn socket_requests_wait_for_the_stream() {
    let dir = Scratch::new("wait");
    // a port with nothing on it yet
    let addr = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let node = Node::start(&dir, &format!("http://{addr}"), TOKEN, &[]);
    node.socket_ready().await;
    let mut c = Client::connect(&node.socket).await;
    let t = Instant::now();
    c.send(json!({"id": 1, "headers": {"authorization": "Bearer s"}, "body": rpc(json!(1), "tools/list", json!({}))}))
        .await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let mut core = Mock::start_on(addr, Opts::default()).await;
    core.hello(10.0).await.expect("the node connects once core is up");
    let a = c.recv(10.0).await;
    assert_eq!(a["status"], 200);
    assert_eq!(a["body"]["result"]["tools"][0]["name"], "echo");
    assert!(t.elapsed() >= Duration::from_millis(1500));
}

#[tokio::test]
async fn a_silent_core_is_dead_after_three_pings() {
    let dir = Scratch::new("dead");
    // welcome asks for a ping every 0.5 s: the node keeps to 5 s at least, so silence is death
    // after 15 s (never sooner than 5 s pings allow, whatever core says)
    let mut core = Mock::start(Opts { ping: 0.5, ..Opts::default() }).await;
    let node = Node::start(&dir, &core.url(), TOKEN, &[]);
    let (c1, _, _, ctl) = core.hello(5.0).await.unwrap();
    let t = Instant::now();
    assert!(core.wait(3.5, |e| matches!(e, Event::Ping { .. }).then_some(())).await.is_none(), "pinged too soon");
    core.wait(4.0, |e| matches!(e, Event::Ping { .. }).then_some(())).await.expect("a ping at 5 s");
    assert!(t.elapsed() >= Duration::from_millis(4500), "{:?}", t.elapsed());
    assert!(node.log_text().contains("ping 5s"), "{}", node.log_text());
    node.socket_ready().await;

    // a call in flight when core goes silent fails, saying it may or may not have been done
    let mut c = Client::connect(&node.socket).await;
    c.send(json!({"id": 1, "headers": {"authorization": "Bearer s"}, "body": rpc(json!(1), "hang", json!({}))})).await;
    core.call(2.0, |f| f["body"]["method"] == "hang").await.unwrap();
    let t = Instant::now();
    ctl.send(Ctl::Silence).unwrap();
    let a = c.recv(25.0).await;
    let dead_after = t.elapsed();
    assert_eq!(a["status"], 502);
    assert!(a["error"].as_str().unwrap().contains("may or may not"));
    assert!(dead_after >= Duration::from_secs(9) && dead_after < Duration::from_secs(18), "{dead_after:?}");

    // and the node reconnects by itself
    let (c2, _, _, _) = core.hello(5.0).await.expect("a reconnect");
    assert_ne!(c1, c2);
    assert!(node.log_text().contains("the stream is dead"));
}

#[tokio::test]
async fn a_refused_token_or_protocol_is_retried_with_backoff() {
    let dir = Scratch::new("refused");
    let mut core = Mock::start(Opts::default()).await;
    let node = Node::start(&dir, &core.url(), "wrong-token", &[]);
    let t = Instant::now();
    for _ in 0..3 {
        core.wait(5.0, |e| matches!(e, Event::Rejected).then_some(())).await.expect("a try");
    }
    // 0.25-0.5 s, then 0.5-1 s between tries
    assert!(t.elapsed() >= Duration::from_millis(700), "{:?}", t.elapsed());
    assert!(node.log_text().contains("core refused the stream: HTTP 403"));
    drop(node);

    let dir = Scratch::new("proto");
    let mut core = Mock::start(Opts { refuse_hello: true, ..Opts::default() }).await;
    let node = Node::start(&dir, &core.url(), TOKEN, &[]);
    core.hello(5.0).await.unwrap();
    core.hello(5.0).await.expect("tries again");
    assert!(node.log_text().contains("core refused hello: core speaks protocol [3]"), "{}", node.log_text());
    drop(node);

    // a core from before the switch says so in protocol 1's JSON, which the node tells apart
    let dir = Scratch::new("oldcore");
    let mut core = Mock::start(Opts { old_core: true, ..Opts::default() }).await;
    let node = Node::start(&dir, &core.url(), TOKEN, &[]);
    core.hello(5.0).await.unwrap();
    core.hello(5.0).await.expect("tries again");
    let log = node.log_text();
    assert!(
        log.contains("core speaks the old stream protocol; update core (it said: core speaks protocol [1]"),
        "{log}"
    );
}

/// `pointman-node mcp` relays a session's JSON-RPC to the node and back.
#[tokio::test]
async fn mcp_relay_end_to_end() {
    let dir = Scratch::new("mcp");
    let mut core = Mock::start(Opts::default()).await;
    let node = Node::start(&dir, &core.url(), TOKEN, &[]);
    core.hello(5.0).await.unwrap();
    node.socket_ready().await;

    let mut relay = tokio::process::Command::new(env!("CARGO_BIN_EXE_pointman"))
        .arg("mcp")
        .env("MB_CACHE", dir.path("cache"))
        .env("MB_TOKEN", "session-token-relay")
        .arg("--socket")
        .arg(&node.socket)
        .env("MB_TOKEN", "session-token-xyz")
        .env("MB_SESSION", "sess-9")
        .env("MB_MACHINE", "studio")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut stdin = relay.stdin.take().unwrap();
    let mut out = BufReader::new(relay.stdout.take().unwrap()).lines();
    let mut send = async |v: Value| stdin.write_all(format!("{v}\n").as_bytes()).await.unwrap();

    send(rpc(
        json!(1),
        "initialize",
        json!({"protocolVersion": "2025-06-18", "capabilities": {},
                                            "clientInfo": {"name": "test", "version": "0"}}),
    ))
    .await;
    let line = tokio::time::timeout(Duration::from_secs(5), out.next_line()).await.unwrap().unwrap().unwrap();
    let v: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(v["id"], 1);
    assert_eq!(v["result"]["protocolVersion"], "2025-06-18");

    send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).await;
    send(rpc(json!("two"), "tools/list", json!({}))).await;
    send(rpc(json!(3), "refuse", json!({}))).await;
    let mut got = HashSet::new();
    for _ in 0..2 {
        let line = tokio::time::timeout(Duration::from_secs(5), out.next_line()).await.unwrap().unwrap().unwrap();
        let v: Value = serde_json::from_str(&line).unwrap();
        if v["id"] == "two" {
            assert_eq!(v["result"]["tools"][0]["name"], "echo");
            assert_eq!(
                v["result"]["headers"],
                json!({"authorization": "Bearer session-token-xyz", "x-mb-session": "sess-9", "x-mb-machine": "studio",
                       "accept": "application/json, text/event-stream", "content-type": "application/json",
                       "mcp-protocol-version": "2025-06-18"})
            );
        } else {
            // core refused without a JSON-RPC answer: the session still gets one
            assert_eq!(v["id"], 3);
            assert_eq!(v["error"]["message"], "the board answered 401: Not authenticated");
        }
        got.insert(v["id"].to_string());
    }
    assert_eq!(got.len(), 2);
    // the notification went to core, and nothing came back for it
    core.call(1.0, |f| f["body"]["method"] == "notifications/initialized").await.expect("relayed");

    // stdin closes: the relay ends, having written nothing more
    drop(stdin);
    let status = tokio::time::timeout(Duration::from_secs(5), relay.wait()).await.unwrap().unwrap();
    assert!(status.success());
    assert_eq!(out.next_line().await.unwrap(), None);
}

/// The node restarts under a running session: the relay reconnects to its socket on the next request.
#[tokio::test]
async fn mcp_relay_survives_a_node_restart() {
    let dir = Scratch::new("restart");
    let mut core = Mock::start(Opts::default()).await;
    let mut node = Node::start(&dir, &core.url(), TOKEN, &[]);
    core.hello(5.0).await.unwrap();
    node.socket_ready().await;
    let mut relay = tokio::process::Command::new(env!("CARGO_BIN_EXE_pointman"))
        .arg("mcp")
        .env("MB_CACHE", dir.path("cache"))
        .env("MB_TOKEN", "session-token-relay")
        .arg("--socket")
        .arg(&node.socket)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut stdin = relay.stdin.take().unwrap();
    let mut out = BufReader::new(relay.stdout.take().unwrap()).lines();
    let line = |id: u64| format!("{}\n", rpc(json!(id), "tools/list", json!({})));
    stdin.write_all(line(1).as_bytes()).await.unwrap();
    let v: Value = serde_json::from_str(&out.next_line().await.unwrap().unwrap()).unwrap();
    assert_eq!(v["id"], 1);

    unsafe { libc::kill(node.child.id() as i32, libc::SIGTERM) };
    node.exited(5.0).await;
    let node = Node::start(&dir, &core.url(), TOKEN, &[]);
    core.hello(5.0).await.expect("the new node connects");
    stdin.write_all(line(2).as_bytes()).await.unwrap();
    let v: Value = serde_json::from_str(
        &tokio::time::timeout(Duration::from_secs(10), out.next_line()).await.unwrap().unwrap().unwrap(),
    )
    .unwrap();
    assert_eq!(v["id"], 2);
    assert_eq!(v["result"]["tools"][0]["name"], "echo");
    drop(node);
}

/// As `mb mcp` does: core's last tool list and instructions stay on disk, and a session started
/// while the node or core is away gets them from there (its calls still wait for core).
#[tokio::test]
async fn mcp_relay_keeps_tools_for_when_core_is_away() {
    let dir = Scratch::new("cache");
    let spawn = |socket: &std::path::Path, extra: &[&str]| {
        tokio::process::Command::new(env!("CARGO_BIN_EXE_pointman"))
            .arg("mcp")
            .arg("--socket")
            .arg(socket)
            .args(extra)
            .env("MB_CACHE", dir.path("cache"))
            .env("MB_TOKEN", "session-token-relay")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .unwrap()
    };
    async fn ask(relay: &mut tokio::process::Child, lines: &[Value], answers: usize) -> (Vec<Value>, Duration) {
        let t = Instant::now();
        let stdin = relay.stdin.as_mut().unwrap();
        for l in lines {
            stdin.write_all(format!("{l}\n").as_bytes()).await.unwrap();
        }
        let mut out = BufReader::new(relay.stdout.as_mut().unwrap()).lines();
        let mut got = Vec::new();
        for _ in 0..answers {
            let line = tokio::time::timeout(Duration::from_secs(10), out.next_line()).await.unwrap().unwrap().unwrap();
            got.push(serde_json::from_str(&line).unwrap());
        }
        (got, t.elapsed())
    }
    let init = rpc(json!(1), "initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}}));
    let list = rpc(json!(2), "tools/list", json!({}));
    // the mock core's one tool, as its tools/list has it
    let tools = json!([{"name": "echo", "description": "Echo a test message",
                        "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"]}}]);

    // 1. with core there: answers are core's, and kept
    let mut core = Mock::start(Opts::default()).await;
    let mut node = Node::start(&dir, &core.url(), TOKEN, &[]);
    core.hello(5.0).await.unwrap();
    node.socket_ready().await;
    let mut relay = spawn(&node.socket, &[]);
    let (got, _) = ask(&mut relay, &[init.clone(), list.clone()], 2).await;
    assert!(got.iter().any(|v| v["result"]["instructions"] == "Mock instructions."));
    drop(relay);
    let cached: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.path("cache/mcp-tools.json")).unwrap()).unwrap();
    assert_eq!(cached, tools);
    assert_eq!(std::fs::read_to_string(dir.path("cache/mcp-instructions.json")).unwrap(), r#""Mock instructions.""#);

    // 2. no node at all: initialize, tools/list and ping at once, from the cache; a tool call says why it can't
    unsafe { libc::kill(node.child.id() as i32, libc::SIGTERM) };
    node.exited(5.0).await;
    let mut relay = spawn(&node.socket, &["--wait", "0.2"]);
    let (got, took) = ask(&mut relay, &[init.clone(), list.clone(), rpc(json!(3), "ping", json!({}))], 3).await;
    assert!(took < Duration::from_millis(500), "{took:?}");
    assert_eq!(got[0]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(got[0]["result"]["instructions"], "Mock instructions.");
    assert_eq!(got[1]["result"]["tools"], tools);
    assert_eq!(got[2], json!({"jsonrpc": "2.0", "id": 3, "result": {}}));
    let (got, _) = ask(&mut relay, &[rpc(json!(4), "tools/call", json!({"name": "get_me"}))], 1).await;
    assert!(got[0]["error"]["message"].as_str().unwrap().contains("isn't running"));
    drop(relay);

    // 3. the node is up but core isn't: after --cache-after, from the cache
    let gone = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let node = Node::start(&dir, &format!("http://{gone}"), TOKEN, &[]);
    node.socket_ready().await;
    let mut relay = spawn(&node.socket, &["--cache-after", "0.5"]);
    let (got, took) = ask(&mut relay, &[init, list], 2).await;
    assert!(took >= Duration::from_millis(450) && took < Duration::from_secs(3), "{took:?}");
    assert!(got.iter().any(|v| v["result"]["instructions"] == "Mock instructions."));
    assert!(got.iter().any(|v| v["result"]["tools"] == tools));
}

#[tokio::test]
async fn mcp_relay_without_a_node_answers_with_an_error() {
    let dir = Scratch::new("nonode");
    let mut relay = tokio::process::Command::new(env!("CARGO_BIN_EXE_pointman"))
        .args(["mcp", "--wait", "2", "--socket"])
        .env("MB_CACHE", dir.path("cache"))
        .env("MB_TOKEN", "session-token-relay")
        .arg(dir.path("none.sock"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut stdin = relay.stdin.take().unwrap();
    let t = Instant::now();
    stdin.write_all(format!("{}\n", rpc(json!(1), "tools/list", json!({}))).as_bytes()).await.unwrap();
    stdin.write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n").await.unwrap();
    for i in 2..6 {
        stdin
            .write_all(format!("{}\n", rpc(json!(i), "tools/call", json!({"name": "get_me"}))).as_bytes())
            .await
            .unwrap();
    }
    drop(stdin);
    let out = tokio::time::timeout(Duration::from_secs(30), relay.wait_with_output()).await.unwrap().unwrap();
    // the first waited (2 s); the rest didn't wait again, one after another: waiting each time would
    // take 10 s, so a ceiling well under that holds however busy the machine is (MB-187)
    assert!(t.elapsed() < Duration::from_secs(6), "{:?}", t.elapsed());
    let text = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 5, "{text}");
    for (n, line) in lines.iter().enumerate() {
        let v: Value = serde_json::from_str(line).unwrap();
        assert_eq!(v["id"], if n == 0 { 1 } else { n as u64 + 1 });
        assert!(v["error"]["message"].as_str().unwrap().contains("isn't running"));
    }
}

#[tokio::test]
async fn node_stops_cleanly_and_removes_its_socket() {
    let dir = Scratch::new("stop");
    let mut core = Mock::start(Opts::default()).await;
    let mut node = Node::start(&dir, &core.url(), TOKEN, &[]);
    core.hello(5.0).await.unwrap();
    node.socket_ready().await;
    unsafe { libc::kill(node.child.id() as i32, libc::SIGTERM) };
    // 10 s: at a load of 14 the node took longer than 3 to say goodbye (9 and 10 Oct)
    let gone = core.wait(10.0, |e| matches!(e, Event::Gone { .. }).then_some(())).await;
    assert!(gone.is_some(), "core sees the node leave");
    let status = node.exited(5.0).await;
    assert!(status.success());
    assert!(!mock::exists(&node.socket));
}

/// A SIGTERM as soon as the socket is there still stops the node cleanly: the signals were taken only after
/// the rest of the start-up, so one in between killed it (node_stops_cleanly_and_removes_its_socket failed
/// so under load, MB-382).
#[tokio::test]
async fn a_sigterm_as_the_socket_appears_still_stops_cleanly() {
    for round in 0..5 {
        let dir = Scratch::new(&format!("stop-early-{round}"));
        let core = Mock::start(Opts::default()).await;
        let mut node = Node::start(&dir, &core.url(), TOKEN, &[]);
        let until = std::time::Instant::now() + Duration::from_secs(10);
        while !mock::exists(&node.socket) {
            assert!(std::time::Instant::now() < until, "the socket never came");
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        unsafe { libc::kill(node.child.id() as i32, libc::SIGTERM) };
        let status = node.exited(10.0).await;
        assert!(status.success(), "round {round}: {status}");
    }
}
