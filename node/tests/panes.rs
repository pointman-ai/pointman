//! Panes on the Rust node (docs/dev/panes.md; MB-340), end to end against the mock core: a stand-in
//! extension (a small Python script speaking the pane RPC as the SDKs do) opens blocks, board and page
//! panes, takes inputs, and dies; the node checks what it sends and closes what it must.

mod mock;

use std::path::Path;
use std::time::Duration;

use mock::{Ctl, Event, Mock, Node, Opts, Scratch, TOKEN};
use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedSender;

const MANIFEST: &str = r#"
[extension]
id = "demo"
name = "Demo"
version = "0.3.0"

[run]
command = ["python", "demo.py"]
runtime = "python3.12"

[[panes]]
id = "counter"
title = "Counter"
format = "blocks"
opens = ["command"]

[[panes]]
id = "board"
title = "Spark"
format = "board"
opens = ["link"]

[[panes]]
id = "page"
title = "Page"
format = "page"
opens = ["link"]
"#;

const SCRIPT: &str = r#"
import json, os, sys, time

def send(o):
    sys.stdout.write(json.dumps(o) + "\n")
    sys.stdout.flush()

def note(method, **params):
    send({"jsonrpc": "2.0", "method": method, "params": params})

def stat(n, name="count"):
    return {"name": name, "chart": {"type": "TYPE_STAT", "title": "Taps", "data": {"columns": ["value"], "rows": [[n]]}}}

def text(name, markdown):
    return {"name": name, "text": {"markdown": markdown}}

def too_many_buttons(name):
    return {"name": name, "input": {"actions": {"buttons": [{"id": str(n), "title": "x"} for n in range(7)]}}}

def pane(pid):
    return {"id": pid}

state_dir, counts, board = ".", {}, {}
for line in sys.stdin:
    m = json.loads(line)
    meth, p, i = m.get("method"), m.get("params") or {}, m.get("id")
    ok = lambda r: send({"jsonrpc": "2.0", "id": i, "result": r})
    err = lambda why: send({"jsonrpc": "2.0", "id": i, "error": {"code": -32000, "message": why}})
    if meth == "initialize":
        state_dir = p["stateDir"]
        ok({"protocol": "PROTOCOL_TYPED", "id": "demo", "version": "0.3.0"})
    elif meth == "pane.open":
        pid, t = p["pane"]["id"], p.get("target") or {}
        if p["open"] == "counter":
            if t.get("fail"):
                err("no such counter")
                continue
            counts[pid] = 0
            channel = ((p.get("context") or {}).get("channel") or {}).get("id")
            blocks = [stat(0), text("seen", "Looking at " + str(channel)),
                      {"name": "plus", "input": {"actions": {"buttons": [{"id": "plus", "title": "+"}]}}}]
            if t.get("bad"):
                blocks.append(too_many_buttons("broken"))
            if t.get("slow"):
                time.sleep(t["slow"])
            answer = {"format": "PANE_FORMAT_" + t.get("format", "blocks").upper(), "title": "Counter",
                      "content": {"blocks": blocks}}
            if t.get("early"):
                # older than the answer: dropped, but for a title the answer doesn't give
                note("pane.set", pane=pane(pid), content={"blocks": [text("old", "old")]})
                note("pane.edit", pane=pane(pid), edits=[{"replace": {"block": stat(41)}}])
                note("pane.title", pane=pane(pid), title="Early")
                del answer["title"]
            ok(answer)
            note("pane.title", pane=pane(pid), title="Counter from 0")   # sent while opening: it follows the answer
        elif p["open"] == "board":
            board = {"lin_1": {"id": "lin_1", "ref": "ALA-1", "title": "One", "state": "In Progress", "category": "active"},
                     "lin_parent": {"id": "lin_parent", "ref": "ALA-2", "title": "Parent", "state": "In Progress",
                                    "category": "active"}}
            ok({"format": "PANE_FORMAT_BOARD", "title": "Spark", "content": {"board": {
                "project": {"key": "ALA", "title": "Spark", "leading_tool": "linear"},
                "states": [{"name": "In Progress", "category": "active"}, {"name": "Done", "category": "done"}],
                "items": list(board.values())}}})
        else:
            page = {"path": t.get("path", "pages/index.html")}
            if t.get("folder"):
                f = t["folder"]
                page["folder"] = state_dir + f[len("state"):] if f.startswith("state") else f
            ok({"format": "PANE_FORMAT_PAGE", "title": "A page", "page": page})
    elif meth == "pane.input":
        pid, ev = p["pane"]["id"], p["event"]
        fields = ev.get("fields") or {}
        block = fields.get("block")
        if ev.get("kind") == "move":
            if fields["item"] == "lin_parent" and fields["to"] == "Done":
                err("Linear decides when parents close")
            else:
                board[fields["item"]].update({"state": fields["to"], "category": "done"})
                note("pane.edit", pane=pane(pid), edits=[{"putItems": {"items": [{"board": board[fields["item"]]}]}}])
                ok({})
        elif block == "plus":
            counts[pid] += 1
            note("pane.edit", pane=pane(pid), edits=[{"replace": {"block": stat(counts[pid])}}])
            ok({})
        elif block == "flood":
            ok({})
            for n in range(fields.get("value") or 200):
                note("pane.set", pane=pane(pid), content={"blocks": [text("t", "%d %s" % (n, "x" * (900 << 10)))]})
            open(os.path.join(state_dir, "flooded.txt"), "w").write("done")
        elif block == "big":
            note("pane.set", pane=pane(pid), content={"blocks": [text("t", "x" * (1 << 20))]})
            ok({})
        elif block == "badblock":
            note("pane.set", pane=pane(pid), content={"blocks": [text("kept", "kept"), too_many_buttons("bad")]})
            ok({})
        elif block == "badedit":
            note("pane.edit", pane=pane(pid), edits=[{"replace": {"block": stat(99)}}, {"remove": "missing"}])
            ok({})
        elif block == "dupname":
            note("pane.edit", pane=pane(pid), edits=[{"insert": {"block": text("plus", "again")}}])
            ok({})
        elif block == "stop":
            ok({})
            note("pane.closed", pane=pane(pid), reason="stopped")
        elif block == "die":
            sys.exit(3)
        elif block in ("say", "saybig"):
            data = "x" * (950 << 10) if block == "saybig" else {"type": "scene", "elements": [{"id": "r1", "x": 1.5, "n": 2}]}
            note("pane.message", pane=pane(pid), data=data)
            ok({})
        else:
            err("only + works here")
    elif meth == "pane.context":
        channel = (p["context"].get("channel") or {}).get("id")
        note("pane.edit", pane=p["pane"], edits=[{"replace": {"block": text("seen", "Looking at " + str(channel))}}])
    elif meth == "pane.close":
        with open(os.path.join(state_dir, "closes.txt"), "a") as f:
            f.write("%s %s\n" % (p["pane"]["id"], p["reason"]))
    elif meth == "shutdown":
        ok({})
        break
    elif i is not None:
        err("no " + str(meth))
"#;

fn python() -> &'static str {
    ["/nix/store/xahxrjs30p3mw0a42bqg9ikgkikskw8m-python3-3.14.8/bin/python3", "/usr/bin/python3", "/opt/homebrew/bin/python3", "/usr/local/bin/python3"]
        .into_iter()
        .find(|p| Path::new(p).exists())
        .expect("a python3 for the stand-in extension")
}

fn setup(dir: &Scratch) {
    let root = dir.path("ext/demo/0.3.0");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("extension.toml"), MANIFEST).unwrap();
    std::fs::write(root.join("demo.py"), SCRIPT).unwrap();
    std::fs::create_dir_all(root.join("pages")).unwrap();
    std::fs::write(root.join("pages/index.html"), "<h1>Hi</h1>").unwrap();
    std::fs::write(
        dir.path("agent.toml"),
        format!("extensions = [\"demo\"]\nextensions_dir = \"{}\"\n", dir.path("ext").display()),
    )
    .unwrap();
    std::fs::write(dir.path("allow.toml"), "").unwrap();
    std::fs::create_dir_all(dir.path("state")).unwrap();
    std::fs::create_dir_all(dir.path("sdk")).unwrap();
}

fn start(dir: &Scratch, core: &Mock) -> Node {
    let (config, allow, state, sdk) =
        (dir.path("agent.toml"), dir.path("allow.toml"), dir.path("state"), dir.path("sdk"));
    Node::start_with_env(
        dir,
        &core.url(),
        TOKEN,
        &["--extensions", "--config", config.to_str().unwrap(), "--allow-file", allow.to_str().unwrap()],
        &[
            ("POINTMAN_AGENT_STATE", &state),
            ("POINTMAN_EXTENSIONS_PYTHON", Path::new(python())),
            ("POINTMAN_EXTENSIONS_SDK", &sdk),
        ],
    )
}

/// The node up, the stand-in running, and `pane.open` among what it takes.
async fn ready(dir: &Scratch) -> (Mock, Node, UnboundedSender<Ctl>) {
    ready_with(dir, Opts::default()).await
}

/// As [`ready`], with a core of these `opts`.
async fn ready_with(dir: &Scratch, opts: Opts) -> (Mock, Node, UnboundedSender<Ctl>) {
    setup(dir);
    let mut core = Mock::start(opts).await;
    let node = start(dir, &core);
    let (_, _, _, ctl) = core.hello(5.0).await.expect("hello");
    let update = frame(&mut core, 15.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running").await;
    let update = update.unwrap_or_else(|| panic!("demo isn't running:\n{}", node.log_text()));
    assert!(update["kinds"].as_array().unwrap().iter().any(|k| k == "pane.open"), "{update}");
    (core, node, ctl)
}

/// The next frame the node sends matching `want`.
async fn frame(core: &mut Mock, secs: f64, want: impl Fn(&Value) -> bool) -> Option<Value> {
    core.wait(secs, |e| match e {
        Event::Frame { frame, .. } if want(&frame) => Some(frame),
        _ => None,
    })
    .await
}

/// The next `pane` or `pane_ctl` frame for this pane.
async fn next(core: &mut Mock, node: &Node, pane: &str) -> Value {
    let f = frame(core, 10.0, |f| (f["t"] == "pane" || f["t"] == "pane_ctl") && f["id"] == pane).await;
    f.unwrap_or_else(|| panic!("nothing more for {pane}:\n{}", node.log_text()))
}

/// A job's report, whenever it came: from core's history, so frames waited for before it don't hide it
/// (the node's threads send a job's end and its pane's frames in either order).
async fn report(core: &Mock, job: i64) -> Option<Value> {
    let path = format!("/v1/node/requests/{job}");
    core.seen(0, 10.0, |f| f["path"] == path.as_str() && f["body"]["status"].is_string()).await
}

/// Nothing for this pane for a moment.
async fn quiet(core: &mut Mock, pane: &str) {
    let f = frame(core, 0.6, |f| (f["t"] == "pane" || f["t"] == "pane_ctl") && f["id"] == pane).await;
    assert!(f.is_none(), "{f:?}");
}

fn open(ctl: &UnboundedSender<Ctl>, job: i64, pane: &str, which: &str, target: Value) {
    let params = json!({"pane": pane, "extension": "demo", "open": which, "target": target,
                        "context": {"channel": "ch_1"}, "viewer": {"person": "james"}});
    ctl.send(Ctl::Send(json!({"t": "command", "id": job, "kind": "pane.open", "params": params}))).unwrap();
}

fn input(ctl: &UnboundedSender<Ctl>, pane: &str, seq: u64, event: Value) {
    ctl.send(Ctl::Send(json!({"t": "pane", "id": pane, "seq": seq, "op": "input", "event": event}))).unwrap();
}

fn pane_ctl(ctl: &UnboundedSender<Ctl>, pane: &str, op: &str, extra: Value) {
    let mut f = json!({"t": "pane_ctl", "id": pane, "op": op});
    f.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    ctl.send(Ctl::Send(f)).unwrap();
}

fn tap(block: &str) -> Value {
    json!({"kind": "tap", "block": block, "value": null})
}

async fn closes(dir: &Scratch, line: &str) -> bool {
    for _ in 0..100 {
        let text = std::fs::read_to_string(dir.path("state/extensions/demo/closes.txt")).unwrap_or_default();
        if text.lines().any(|l| l == line) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

#[tokio::test]
async fn a_blocks_pane_opens_takes_inputs_and_closes() {
    let dir = Scratch::new("pane");
    let (mut core, node, ctl) = ready(&dir).await;
    let p = "pane_1";
    open(&ctl, 801, p, "counter", json!({}));

    // opened, then the content as seq 0, then what it sent while opening
    let opened = next(&mut core, &node, p).await;
    assert_eq!(opened, json!({"t": "pane_ctl", "id": p, "op": "opened", "format": "blocks", "title": "Counter"}));
    let set = next(&mut core, &node, p).await;
    assert_eq!((set["op"].as_str(), set["seq"].as_u64()), (Some("set"), Some(0)), "{set}");
    assert_eq!(set["blocks"][1]["text"]["markdown"], "Looking at ch_1");
    let title = next(&mut core, &node, p).await;
    assert_eq!(title, json!({"t": "pane_ctl", "id": p, "op": "title", "title": "Counter from 0"}));

    // an input that applies: its edit is the answer
    input(&ctl, p, 0, tap("plus"));
    let edit = next(&mut core, &node, p).await;
    assert_eq!((edit["op"].as_str(), edit["seq"].as_u64()), (Some("edit"), Some(1)), "{edit}");
    assert_eq!(edit["edits"][0]["replace"]["block"]["name"], "count");
    assert_eq!(edit["edits"][0]["replace"]["block"]["chart"]["data"]["rows"][0][0].as_f64(), Some(1.0), "{edit}");
    // the same seq again is dropped, never reaching the extension; one it refuses says why
    input(&ctl, p, 0, tap("plus"));
    input(&ctl, p, 1, tap("minus"));
    let refused = next(&mut core, &node, p).await;
    assert_eq!(
        refused,
        json!({"t": "pane", "id": p, "seq": 2, "op": "refused", "input": 1, "reason": "only + works here"})
    );

    // context goes to the extension, whose edit comes back
    pane_ctl(&ctl, p, "context", json!({"context": {"channel": "ch_9"}}));
    let edit = next(&mut core, &node, p).await;
    assert_eq!(edit["seq"].as_u64(), Some(3));
    assert_eq!(edit["edits"][0]["replace"]["block"]["text"]["markdown"], "Looking at ch_9");

    // edits that don't apply, or name a block the pane has, are dropped whole
    input(&ctl, p, 2, tap("badedit"));
    input(&ctl, p, 3, tap("dupname"));
    // a set over the limit is dropped too
    input(&ctl, p, 4, tap("big"));
    quiet(&mut core, p).await;
    // resend: the content the node keeps, none of the dropped changes in it
    pane_ctl(&ctl, p, "resend", json!({}));
    let again = next(&mut core, &node, p).await;
    assert_eq!((again["op"].as_str(), again["seq"].as_u64()), (Some("set"), Some(4)), "{again}");
    assert_eq!(again["blocks"][0]["chart"]["data"]["rows"][0][0].as_f64(), Some(1.0));
    assert_eq!(again["blocks"][1]["text"]["markdown"], "Looking at ch_9");
    assert_eq!(again["blocks"].as_array().unwrap().len(), 3);
    // the first is logged; the next few seconds' are only counted (shipwright, 5179 [5294])
    let log = node.log_text();
    assert!(log.contains("demo's edit dropped: edit 2: no block \"missing\""), "{log}");
    assert!(!log.contains("demo's edit dropped: edit 1: there's a block") && !log.contains("demo's set dropped"), "{log}");

    // a block that doesn't check is left out of a set, and the rest goes
    input(&ctl, p, 5, tap("badblock"));
    let set = next(&mut core, &node, p).await;
    assert_eq!(set["blocks"], json!([{"name": "kept", "text": {"markdown": "kept"}}]));
    assert_eq!(set["seq"], 5);

    // closed in the app: the extension hears it, and the job ends
    pane_ctl(&ctl, p, "close", json!({"reason": "closed in the app"}));
    let done = report(&core, 801).await;
    let done = done.unwrap_or_else(|| panic!("no report:\n{}", node.log_text()));
    assert_eq!(done["body"]["status"], "done", "{done}");
    assert!(done["body"]["message"].as_str().unwrap().ends_with("closed in the app"), "{done}");
    assert_eq!((&done["body"]["result"]["inputs"], &done["body"]["result"]["dropped"]), (&json!(6), &json!(3)));
    assert!(closes(&dir, "pane_1 closed in the app").await);
    // an input for it now goes nowhere
    input(&ctl, p, 6, tap("plus"));
    quiet(&mut core, p).await;
    // and nothing it shows is logged
    assert!(!node.log_text().contains("Looking at"));
}

#[tokio::test]
async fn a_board_pane_moves_and_refuses() {
    let dir = Scratch::new("paneb");
    let (mut core, node, ctl) = ready(&dir).await;
    let p = "pane_2";
    open(&ctl, 802, p, "board", json!({"project": "ALA"}));
    assert_eq!(next(&mut core, &node, p).await["format"], "board");
    let set = next(&mut core, &node, p).await;
    assert_eq!(set["board"]["items"].as_array().unwrap().len(), 2, "{set}");

    input(&ctl, p, 0, json!({"kind": "move", "item": "lin_1", "to": "Done"}));
    let edit = next(&mut core, &node, p).await;
    assert_eq!(edit["edits"][0]["putItems"]["items"][0]["board"]["state"], "Done", "{edit}");
    input(&ctl, p, 1, json!({"kind": "move", "item": "lin_parent", "to": "Done"}));
    let refused = next(&mut core, &node, p).await;
    assert_eq!((refused["op"].as_str(), refused["input"].as_u64()), (Some("refused"), Some(1)));
    assert_eq!(refused["reason"], "Linear decides when parents close");

    // the extension closes it itself
    input(&ctl, p, 2, tap("stop"));
    let closed = next(&mut core, &node, p).await;
    assert_eq!(closed, json!({"t": "pane_ctl", "id": p, "op": "closed", "reason": "stopped"}));
    let done = report(&core, 802).await;
    assert_eq!(done.unwrap()["body"]["status"], "done");
    // it said so itself: it isn't told again
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!closes(&dir, "pane_2 stopped").await);
}

#[tokio::test]
async fn opens_that_fail_say_why() {
    let dir = Scratch::new("panef");
    let (mut core, node, ctl) = ready(&dir).await;

    // the extension can't open it: the apps hear why, and the job fails
    open(&ctl, 803, "pane_3", "counter", json!({"fail": true}));
    let closed = next(&mut core, &node, "pane_3").await;
    assert_eq!(closed, json!({"t": "pane_ctl", "id": "pane_3", "op": "closed", "reason": "no such counter"}));
    let failed = report(&core, 803).await;
    assert_eq!(failed.unwrap()["body"]["status"], "failed");

    // not one of its panes, or an extension that isn't here
    open(&ctl, 804, "pane_4", "nope", json!({}));
    let closed = next(&mut core, &node, "pane_4").await;
    assert!(closed["reason"].as_str().unwrap().contains("isn't one of demo's panes"), "{closed}");
    let mut other = json!({"pane": "pane_5", "extension": "github", "open": "view", "target": {}});
    other["context"] = json!({});
    ctl.send(Ctl::Send(json!({"t": "command", "id": 805, "kind": "pane.open", "params": other}))).unwrap();
    let closed = next(&mut core, &node, "pane_5").await;
    assert!(closed["reason"].as_str().unwrap().contains("github doesn't run on"), "{closed}");

    // a bad block in its first content is left out; it opens with the rest
    open(&ctl, 806, "pane_6", "counter", json!({"bad": true}));
    next(&mut core, &node, "pane_6").await;
    let set = next(&mut core, &node, "pane_6").await;
    assert_eq!(set["blocks"].as_array().unwrap().len(), 3, "{set}");
    assert!(node.log_text().contains("demo sent actions block \"broken\": buttons must be at most 6; left out"));

    // a page opens with its file
    open(&ctl, 807, "pane_7", "page", json!({}));
    let opened = next(&mut core, &node, "pane_7").await;
    assert_eq!(
        opened,
        json!({"t": "pane_ctl", "id": "pane_7", "op": "opened", "format": "page", "title": "A page",
               "path": "pages/index.html"})
    );

    // a page whose file is outside it, or hidden
    for (job, pane, path) in
        [(810, "pane_10", "../demo.py"), (811, "pane_11", "pages/../../x.html"), (812, "pane_12", ".env")]
    {
        open(&ctl, job, pane, "page", json!({"path": path}));
        let closed = next(&mut core, &node, pane).await;
        assert!(closed["reason"].as_str().unwrap().contains("a file under the pane, never .."), "{closed}");
    }

    // an answer in another format than its manifest says
    open(&ctl, 813, "pane_13", "counter", json!({"format": "board"}));
    let closed = next(&mut core, &node, "pane_13").await;
    assert_eq!(closed["reason"], "demo opened it as board, and its manifest says blocks", "{closed}");
    let failed = report(&core, 813).await;
    assert_eq!(failed.unwrap()["body"]["status"], "failed");
}

/// What the extension sends before its open answer is older than the answer's content (shipwright,
/// 5179 [5294]); inputs while it opens wait their turn.
#[tokio::test]
async fn opening_keeps_the_answers_content() {
    let dir = Scratch::new("paneo");
    let (mut core, node, ctl) = ready(&dir).await;
    // a set, a patch and a title before the answer: only the title stands, as the answer gives none
    open(&ctl, 840, "pane_40", "counter", json!({"early": true}));
    let opened = next(&mut core, &node, "pane_40").await;
    assert_eq!(opened["title"], "Early", "{opened}");
    let set = next(&mut core, &node, "pane_40").await;
    assert_eq!((set["op"].as_str(), set["seq"].as_u64()), (Some("set"), Some(0)), "{set}");
    assert_eq!(set["blocks"][0]["name"], "count", "{set}");
    assert_eq!(set["blocks"][0]["chart"]["data"]["rows"][0][0].as_f64(), Some(0.0), "{set}");
    assert_eq!(next(&mut core, &node, "pane_40").await["title"], "Counter from 0");
    quiet(&mut core, "pane_40").await;

    // an input while it opens: taken after the answer, its patch after the content
    open(&ctl, 841, "pane_41", "counter", json!({"slow": 0.5}));
    tokio::time::sleep(Duration::from_millis(150)).await;
    input(&ctl, "pane_41", 0, tap("plus"));
    assert_eq!(next(&mut core, &node, "pane_41").await["op"], "opened");
    assert_eq!(next(&mut core, &node, "pane_41").await["seq"], 0);
    assert_eq!(next(&mut core, &node, "pane_41").await["op"], "title");
    let edit = next(&mut core, &node, "pane_41").await;
    assert_eq!(edit["seq"].as_u64(), Some(1), "{edit}");
    assert_eq!(edit["edits"][0]["replace"]["block"]["chart"]["data"]["rows"][0][0].as_f64(), Some(1.0), "{edit}");
}

/// Closed while it opens, cancelled, and no more than MAX_OPEN at once.
#[tokio::test]
async fn panes_close_when_cancelled_or_closed_while_opening() {
    let dir = Scratch::new("panec");
    let (mut core, node, ctl) = ready(&dir).await;
    // core's close while the extension's still opening it: never `opened`, and the extension hears it
    open(&ctl, 850, "pane_50", "counter", json!({"slow": 1.0}));
    tokio::time::sleep(Duration::from_millis(200)).await;
    pane_ctl(&ctl, "pane_50", "close", json!({"reason": "closed in the app"}));
    let done = report(&core, 850).await;
    assert_eq!(done.unwrap()["body"]["status"], "done");
    assert!(closes(&dir, "pane_50 closed in the app").await, "{}", node.log_text());
    // its answer came after: it goes nowhere
    quiet(&mut core, "pane_50").await;

    // the job cancelled: the apps and the extension hear it
    open(&ctl, 851, "pane_51", "counter", json!({}));
    assert_eq!(next(&mut core, &node, "pane_51").await["op"], "opened");
    ctl.send(Ctl::Send(json!({"t": "cancel", "id": 851}))).unwrap();
    let closed = frame(&mut core, 10.0, |f| f["t"] == "pane_ctl" && f["id"] == "pane_51" && f["op"] == "closed").await;
    assert_eq!(closed.unwrap_or_else(|| panic!("not closed:\n{}", node.log_text()))["reason"], "cancelled");
    let done = report(&core, 851).await;
    assert_eq!(done.unwrap()["body"]["status"], "cancelled");
    assert!(closes(&dir, "pane_51 cancelled").await, "{}", node.log_text());

    // 64 open at once, and no more
    for n in 0..64 {
        open(&ctl, 900 + n, &format!("pane_{}", 100 + n), "counter", json!({}));
    }
    let mut opened = 0;
    while opened < 64 {
        let f = frame(&mut core, 10.0, |f| f["t"] == "pane_ctl" && f["op"] == "opened").await;
        f.unwrap_or_else(|| panic!("{opened} opened:\n{}", node.log_text()));
        opened += 1;
    }
    open(&ctl, 999, "pane_999", "counter", json!({}));
    let closed = next(&mut core, &node, "pane_999").await;
    assert_eq!(closed["reason"], "this node has 64 panes open already: close one first", "{closed}");
    // one closes: there's room again
    pane_ctl(&ctl, "pane_100", "close", json!({}));
    tokio::time::sleep(Duration::from_millis(200)).await;
    open(&ctl, 998, "pane_998", "counter", json!({}));
    assert_eq!(next(&mut core, &node, "pane_998").await["op"], "opened");
}

/// The node's memory, in KB.
fn rss(node: &Node) -> u64 {
    let out =
        std::process::Command::new("ps").args(["-o", "rss=", "-p", &node.child.id().to_string()]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().parse().unwrap()
}

/// An extension that floods a pane while core isn't reading: the node keeps the latest content, not
/// every set (shipwright, 5179 [5294]: 900 KB sets every 10 ms grew it by GBs).
#[tokio::test]
async fn a_flood_while_core_is_behind_doesnt_pile_up() {
    let dir = Scratch::new("panefl");
    let (mut core, node, ctl) = ready(&dir).await;
    open(&ctl, 860, "pane_60", "counter", json!({}));
    assert_eq!(next(&mut core, &node, "pane_60").await["op"], "opened");
    next(&mut core, &node, "pane_60").await;
    next(&mut core, &node, "pane_60").await;
    let before = rss(&node);
    // 200 sets of 900 KB: 180 MB if each were queued
    input(&ctl, "pane_60", 0, json!({"kind": "tap", "block": "flood", "value": 200}));
    tokio::time::sleep(Duration::from_millis(100)).await;
    ctl.send(Ctl::Silence).unwrap();
    let flooded = dir.path("state/extensions/demo/flooded.txt");
    for _ in 0..600 {
        if flooded.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(flooded.exists(), "the flood didn't finish:\n{}", node.log_text());
    tokio::time::sleep(Duration::from_millis(500)).await;
    let grew = rss(&node).saturating_sub(before);
    assert!(grew < 64 << 10, "the node grew {} MB", grew >> 10);
}

/// A core that doesn't take panes back (no `pane_resume` in its welcome): a pane closes as soon as the
/// stream drops, as one held past the time core gives does.
#[tokio::test]
async fn panes_close_when_the_extension_dies_or_the_stream_drops_from_a_core_that_doesnt_resume() {
    let dir = Scratch::new("paned");
    let (mut core, node, ctl) = ready(&dir).await;
    open(&ctl, 808, "pane_8", "counter", json!({}));
    next(&mut core, &node, "pane_8").await;
    input(&ctl, "pane_8", 0, tap("die"));
    let closed = frame(&mut core, 10.0, |f| f["t"] == "pane_ctl" && f["id"] == "pane_8" && f["op"] == "closed").await;
    let closed = closed.unwrap_or_else(|| panic!("not closed:\n{}", node.log_text()));
    assert!(closed["reason"].as_str().unwrap().starts_with("demo stopped"), "{closed}");
    let done = report(&core, 808).await;
    assert_eq!(done.unwrap()["body"]["status"], "done");

    // it's started again; a pane on it then closes when the stream drops, and the extension hears why
    frame(&mut core, 15.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running")
        .await
        .unwrap_or_else(|| panic!("not started again:\n{}", node.log_text()));
    open(&ctl, 809, "pane_9", "counter", json!({}));
    assert_eq!(next(&mut core, &node, "pane_9").await["op"], "opened");
    ctl.send(Ctl::Close).unwrap();
    assert!(closes(&dir, "pane_9 the node lost its connection to core").await, "{}", node.log_text());
    // the job's end reaches core once the node is back
    let (_, _, _, _ctl) = core.hello(10.0).await.expect("the node comes back");
    let done = report(&core, 809).await;
    assert_eq!(done.unwrap()["body"]["status"], "done");
}

/// A stream that drops and comes back within the hold (a core restart, 1–6 s): the pane stays open on
/// the node, which claims it straight after its hello, before any of its frames, with the last input it
/// took; core asks for all of it again and gets it; the extension never hears it close, and it goes on
/// (pane resume, thread 6216 [6278]).
#[tokio::test]
async fn a_pane_held_through_a_short_drop_is_resumed_with_its_content() {
    let dir = Scratch::new("resumed");
    let (mut core, node, ctl) = ready_with(&dir, Opts { pane_resume: Some(60.0), ..Opts::default() }).await;
    open(&ctl, 820, "pane_20", "counter", json!({}));
    assert_eq!(next(&mut core, &node, "pane_20").await["op"], "opened");
    assert_eq!(next(&mut core, &node, "pane_20").await["op"], "set");
    assert_eq!(next(&mut core, &node, "pane_20").await["op"], "title");
    input(&ctl, "pane_20", 0, tap("plus"));
    assert_eq!(next(&mut core, &node, "pane_20").await["op"], "edit");

    ctl.send(Ctl::Close).unwrap();
    let (_, _, _, ctl) = core.hello(10.0).await.expect("the node comes back");
    let first = frame(&mut core, 10.0, |f| f["t"] == "pane_ctl" || (f["t"] == "pane" && f["id"] == "pane_20")).await;
    let first = first.unwrap_or_else(|| panic!("nothing after the hello:\n{}", node.log_text()));
    assert_eq!(
        first,
        json!({"t": "pane_ctl", "op": "resume",
               "panes": [{"id": "pane_20", "extension": "demo", "open": "counter", "target": {}, "person": "james",
                          "up": 0}]})
    );
    // core takes it back and asks for all of it, which comes with the count kept
    pane_ctl(&ctl, "pane_20", "resend", json!({}));
    let set = next(&mut core, &node, "pane_20").await;
    assert_eq!(set["op"], "set", "{set}");
    assert_eq!(set["blocks"][0]["chart"]["data"]["rows"][0][0].as_f64(), Some(1.0), "{set}");
    // still open: the next tap counts on
    input(&ctl, "pane_20", 1, tap("plus"));
    let edit = next(&mut core, &node, "pane_20").await;
    assert_eq!(edit["edits"][0]["replace"]["block"]["chart"]["data"]["rows"][0][0].as_f64(), Some(2.0), "{edit}");
    let closed = std::fs::read_to_string(dir.path("state/extensions/demo/closes.txt")).unwrap_or_default();
    assert!(!closed.contains("pane_20"), "{closed}");
}

/// The Rust SDK's own example (pointman-extension's examples/panes, MB-341) on this node: its counter,
/// board, clock and page. Run with `PANES_EXAMPLE=<pointman-extension> cargo test --test panes --
/// --ignored`, after `cargo build --example panes` there.
#[tokio::test]
#[ignore]
async fn the_sdk_example_runs_here() {
    let Some(repo) = std::env::var_os("PANES_EXAMPLE").map(std::path::PathBuf::from) else { return };
    let dir = Scratch::new("panesx");
    setup(&dir);
    let root = dir.path("ext/panes/0.1.0");
    std::fs::create_dir_all(root.join("bin")).unwrap();
    std::fs::copy(repo.join("examples/panes/extension.toml"), root.join("extension.toml")).unwrap();
    std::fs::copy(repo.join("target/debug/examples/panes"), root.join("bin/panes")).unwrap();
    std::fs::write(
        dir.path("agent.toml"),
        format!("extensions = [\"panes\"]\nextensions_dir = \"{}\"\n", dir.path("ext").display()),
    )
    .unwrap();
    let mut core = Mock::start(Opts::default()).await;
    let node = start(&dir, &core);
    let (_, _, _, ctl) = core.hello(5.0).await.expect("hello");
    frame(&mut core, 15.0, |f| f["t"] == "update" && f["extensions"][0]["state"] == "running")
        .await
        .unwrap_or_else(|| panic!("the example isn't running:\n{}", node.log_text()));
    let open = |job: i64, pane: &str, which: &str, target: Value| {
        let params = json!({"pane": pane, "extension": "panes", "open": which, "target": target,
                            "context": {"channel": "ch_1"}, "viewer": {"person": "james"}});
        ctl.send(Ctl::Send(json!({"t": "command", "id": job, "kind": "pane.open", "params": params}))).unwrap();
    };

    // the counter: opened, its content, the title it set while opening
    open(901, "pane_11", "counter", json!({"start": 2}));
    let p = "pane_11";
    assert_eq!(next(&mut core, &node, p).await["format"], "blocks");
    let set = next(&mut core, &node, p).await;
    assert_eq!(set["blocks"][0]["children"][0]["id"], 2, "{set}");
    assert_eq!(next(&mut core, &node, p).await["title"], "Counter from 2");
    input(&ctl, p, 0, tap("plus"));
    let patch = next(&mut core, &node, p).await;
    assert_eq!(patch["op"], "patch", "{patch}");
    assert!(patch["patch"].as_array().unwrap().contains(&json!({"op": "add", "path": "/b/count/value", "value": 3})));
    input(&ctl, p, 1, tap("minus"));
    let refused = next(&mut core, &node, p).await;
    assert_eq!((refused["input"].as_u64(), refused["reason"].as_str()), (Some(1), Some("only + works here")));
    pane_ctl(&ctl, p, "context", json!({"context": {"channel": "ch_4159"}}));
    let patch = next(&mut core, &node, p).await;
    assert_eq!(patch["patch"][0]["id"], "Looking at ch_4159", "{patch}");
    input(&ctl, p, 2, tap("broken"));
    quiet(&mut core, p).await;
    assert!(node.log_text().contains("panes's patch dropped: replace /b/missing/value: no block"));

    // the board: a move settles, a refused one says why
    open(902, "pane_12", "board", json!({}));
    assert_eq!(next(&mut core, &node, "pane_12").await["format"], "board");
    let board = next(&mut core, &node, "pane_12").await;
    assert_eq!(board["board"]["items"].as_array().unwrap().len(), 2, "{board}");
    input(&ctl, "pane_12", 0, json!({"kind": "move", "item": "lin_parent", "to": "Done"}));
    let refused = next(&mut core, &node, "pane_12").await;
    assert_eq!(refused["reason"], "Linear decides when parents close", "{refused}");
    input(&ctl, "pane_12", 1, json!({"kind": "move", "item": "lin_1", "to": "Done"}));
    let settled = next(&mut core, &node, "pane_12").await;
    assert_eq!((settled["op"].as_str(), settled["seq"].as_u64()), (Some("patch"), Some(2)), "{settled}");

    // the clock: its task keeps it current
    open(903, "pane_13", "clock", json!({}));
    next(&mut core, &node, "pane_13").await;
    next(&mut core, &node, "pane_13").await;
    let tick = next(&mut core, &node, "pane_13").await;
    assert_eq!(
        (tick["op"].as_str(), tick["patch"][0]["path"].as_str()),
        (Some("patch"), Some("/b/ticks/value")),
        "{tick}"
    );

    // the page: opened with its file
    open(904, "pane_14", "page", json!({}));
    let opened = next(&mut core, &node, "pane_14").await;
    assert_eq!((opened["format"].as_str(), opened["path"].as_str()), (Some("page"), Some("pages/index.html")));

    // closing the counter from the app ends its job
    pane_ctl(&ctl, p, "close", json!({"reason": "closed in the app"}));
    let done = report(&core, 901).await;
    assert_eq!(done.unwrap()["body"]["status"], "done");
}

/// A page's files over the stream: `get` → `file` frames, in parts, only from the pane's folder.
#[cfg(unix)]
#[tokio::test]
async fn a_page_serves_its_files_in_parts() {
    use base64::Engine;
    let dir = Scratch::new("panep");
    let (mut core, node, ctl) = ready(&dir).await;
    let root = dir.path("ext/demo/0.3.0");
    let big: Vec<u8> = (0..(2u32 << 20) + 7).map(|i| (i * 31 % 251) as u8).collect();
    std::fs::write(root.join("pages/big.bin"), &big).unwrap();
    std::fs::write(root.join("pages/.env"), "TOKEN=x").unwrap();
    std::os::unix::fs::symlink(dir.path("agent.toml"), root.join("pages/out")).unwrap();
    std::fs::File::create(root.join("pages/huge.bin")).unwrap().set_len((64 << 20) + 1).unwrap();
    let p = "pane_20";
    open(&ctl, 820, p, "page", json!({}));
    assert_eq!(next(&mut core, &node, p).await["path"], "pages/index.html");

    let get = |req: u64, path: &str| pane_ctl(&ctl, p, "get", json!({"req": req, "path": path}));
    get(1, "pages/index.html");
    let f = next(&mut core, &node, p).await;
    assert_eq!(
        (f["op"].as_str(), f["req"].as_u64(), f["status"].as_u64(), f["type"].as_str(), f["part"].as_u64()),
        (Some("file"), Some(1), Some(200), Some("text/html; charset=utf-8"), Some(0)),
        "{f}"
    );
    assert_eq!(f["last"], true);
    assert_eq!(base64::engine::general_purpose::STANDARD.decode(f["data"].as_str().unwrap()).unwrap(), b"<h1>Hi</h1>");

    // a big one in parts, each under the frame limit, that make the file again
    get(2, "pages/big.bin");
    let mut got = vec![];
    for part in 0..3u64 {
        let f = next(&mut core, &node, p).await;
        assert_eq!(
            (f["req"].as_u64(), f["part"].as_u64(), f["last"].as_bool()),
            (Some(2), Some(part), Some(part == 2))
        );
        assert!(f.to_string().len() < 1 << 20);
        got.extend(base64::engine::general_purpose::STANDARD.decode(f["data"].as_str().unwrap()).unwrap());
    }
    assert_eq!(got, big);

    // nothing outside the folder, through .. or a symlink; nothing that isn't a file; nothing too big
    for (req, path, status) in [
        (3, "../../../agent.toml", 404),
        (4, "pages/out", 404),
        (5, "pages/nope.html", 404),
        (6, "pages", 404),
        (7, "pages/huge.bin", 413),
        (8, "/pages/index.html", 404),
        (9, "pages/.env", 404),
    ] {
        get(req, path);
        let f = next(&mut core, &node, p).await;
        assert_eq!((f["req"].as_u64(), f["status"].as_u64()), (Some(req), Some(status)), "{path}: {f}");
        assert_eq!((f["last"].as_bool(), f["data"].as_str()), (Some(true), Some("")));
    }

    // many at once: each comes whole, its parts in order, and the pane's seq counts every frame;
    // inputs refused meanwhile take their turn in it
    for req in 10..30 {
        get(req, "pages/big.bin");
    }
    for seq in 0..5 {
        input(&ctl, p, seq, tap("nothing"));
    }
    let (mut files, mut refused, mut seqs) = (std::collections::HashMap::<u64, Vec<u8>>::new(), 0, vec![]);
    while files.values().filter(|f| f.len() == big.len()).count() < 20 || refused < 5 {
        let f = next(&mut core, &node, p).await;
        seqs.push(f["seq"].as_u64().unwrap());
        if f["op"] == "refused" {
            refused += 1;
            continue;
        }
        let got = files.entry(f["req"].as_u64().unwrap()).or_default();
        assert_eq!(f["part"].as_u64(), Some((got.len() / (704 << 10)) as u64), "{}", f["req"]);
        got.extend(base64::engine::general_purpose::STANDARD.decode(f["data"].as_str().unwrap()).unwrap());
    }
    assert!(files.values().all(|f| *f == big));
    assert!(seqs.windows(2).all(|w| w[1] == w[0] + 1), "{seqs:?}");

    // a folder inside its state folder is fine; that folder itself (its log) or one that isn't its own isn't
    std::fs::create_dir_all(dir.path("state/extensions/demo/pages")).unwrap();
    std::fs::write(dir.path("state/extensions/demo/pages/live.html"), "live").unwrap();
    open(&ctl, 821, "pane_21", "page", json!({"folder": "state/pages", "path": "live.html"}));
    assert_eq!(next(&mut core, &node, "pane_21").await["op"], "opened");
    pane_ctl(&ctl, "pane_21", "get", json!({"req": 1, "path": "live.html"}));
    assert_eq!(next(&mut core, &node, "pane_21").await["status"], 200);
    for (job, pane, folder) in [(822, "pane_22", "/etc"), (823, "pane_23", "state")] {
        open(&ctl, job, pane, "page", json!({"folder": folder, "path": "extension.log"}));
        let closed = next(&mut core, &node, pane).await;
        assert!(closed["reason"].as_str().unwrap().contains("isn't one of its own"), "{closed}");
    }

    // closed: a get goes nowhere
    pane_ctl(&ctl, "pane_21", "close", json!({}));
    tokio::time::sleep(Duration::from_millis(200)).await;
    pane_ctl(&ctl, "pane_21", "get", json!({"req": 2, "path": "live.html"}));
    quiet(&mut core, "pane_21").await;
    // a blocks pane has no files
    open(&ctl, 824, "pane_24", "counter", json!({}));
    for _ in 0..3 {
        next(&mut core, &node, "pane_24").await;
    }
    pane_ctl(&ctl, "pane_24", "get", json!({"req": 1, "path": "pages/index.html"}));
    assert_eq!(next(&mut core, &node, "pane_24").await["status"], 404);
}

/// EXT-220: the extension's `pane.message` goes to a page pane's apps as a `message` frame; one over 900 KiB, or for
/// a pane that isn't a page, is dropped and logged.
#[tokio::test]
async fn a_page_pane_passes_its_messages_on_and_refuses_the_rest() {
    let dir = Scratch::new("panemsg");
    let (mut core, node, ctl) = ready(&dir).await;
    let (page, blocks) = ("pane_30", "pane_31");
    open(&ctl, 830, page, "page", json!({}));
    assert_eq!(next(&mut core, &node, page).await["op"], "opened");
    input(&ctl, page, 0, tap("say"));
    let got = next(&mut core, &node, page).await;
    assert_eq!(
        got,
        json!({"t": "pane", "id": page, "seq": 0, "op": "message",
               "data": {"type": "scene", "elements": [{"id": "r1", "x": 1.5, "n": 2}]}})
    );
    input(&ctl, page, 1, tap("saybig"));
    quiet(&mut core, page).await;

    open(&ctl, 831, blocks, "counter", json!({}));
    for _ in 0..3 {
        next(&mut core, &node, blocks).await; // opened, its set, its title
    }
    input(&ctl, blocks, 0, tap("say"));
    quiet(&mut core, blocks).await;
    let log = node.log_text();
    assert!(log.contains("pane.message dropped: 972802 bytes, over the 900 KiB a message"), "{log}");
    assert!(log.contains("pane.message dropped: a blocks pane takes no pane.message"), "{log}");
}
