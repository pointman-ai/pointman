//! Resolve on the Rust node (MB-354), end to end against the mock core: the real extension (its copy in
//! tests/fixtures/extensions/resolve; pointman-ai/pointman-resolve releases it) with the SDK, Resolve itself stood
//! in for by tests/fake_resolve (the Python node's tests' stand-in for its scripting module). The node runs it like any extension, offers its
//! kinds and the apps' old ones while Resolve is open, and what it renders is published as the
//! Python node did. Needs ffmpeg and a Python with tomllib; skipped (with a line saying so) without.

mod mock;

use std::path::{Path, PathBuf};
use std::time::Duration;

use mock::{Ctl, Event, Mock, Node, Opts, Scratch, TOKEN};
use serde_json::{json, Value};

/// Starts the extension with the stand-in's settings in its environment (the node gives extensions
/// only a short list of its own), then runs it as `python -m pointman_resolve` would.
const WRAPPER: &str = r#"
import json, os, runpy
from pathlib import Path
os.environ.update(json.loads(Path(__file__).with_name("fake.json").read_text()))
runpy.run_module("pointman_resolve", run_name="__main__", alter_sys=True)
"#;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

/// A Python the SDK runs on (3.11+, for tomllib), and ffmpeg for the previews; None without them.
fn tools() -> Option<&'static str> {
    let ok = |cmd: &str, args: &[&str]| {
        std::process::Command::new(cmd).args(args).output().is_ok_and(|o| o.status.success())
    };
    if !ok("ffmpeg", &["-version"]) {
        return None;
    }
    ["/nix/store/xahxrjs30p3mw0a42bqg9ikgkikskw8m-python3-3.14.8/bin/python3", "/opt/homebrew/bin/python3", "/usr/local/bin/python3", "/usr/bin/python3"]
        .into_iter()
        .find(|p| Path::new(p).exists() && ok(p, &["-c", "import tomllib"]))
}

/// A scratch node home with the extension as a development copy (`<ext>/resolve/extension.toml`),
/// turned on in agent.toml, and a dailies folder with the Resolve project's folder in it.
fn setup(dir: &Scratch, polls: u32) {
    let ext = dir.path("ext/resolve");
    std::fs::create_dir_all(dir.path("ext")).unwrap();
    let copied = std::process::Command::new("cp").arg("-R").arg(repo().join("tests/fixtures/extensions/resolve")).arg(&ext).status();
    assert!(copied.unwrap().success());
    let manifest = std::fs::read_to_string(ext.join("extension.toml")).unwrap();
    let wrapped = manifest.replace(r#"["python", "-m", "pointman_resolve"]"#, r#"["python", "fake_env.py"]"#);
    assert_ne!(manifest, wrapped);
    std::fs::write(ext.join("extension.toml"), wrapped).unwrap();
    std::fs::write(ext.join("fake_env.py"), WRAPPER).unwrap();
    std::fs::write(dir.path("fusionscript.so"), b"").unwrap();
    let fake = json!({
        "RESOLVE_SCRIPT_API": repo().join("tests/fake_resolve"),
        "RESOLVE_SCRIPT_LIB": dir.path("fusionscript.so"),
        "RESOLVE_APP": dir.path("ext"),
        "MB_RESOLVE_FAKE": "1",
        "FAKE_RESOLVE_VIDEO": "1",
        "FAKE_RESOLVE_CLOSED": dir.path("closed"),
        "FAKE_RESOLVE_RENDER_POLLS": polls.to_string(),
    });
    std::fs::write(ext.join("fake.json"), fake.to_string()).unwrap();
    std::fs::create_dir_all(dir.path("youtube/loft-video")).unwrap();
    std::fs::write(
        dir.path("agent.toml"),
        format!(
            "extensions = [\"resolve\"]\nextensions_dir = \"{}\"\nroot = \"{}\"\n",
            dir.path("ext").display(),
            dir.path("youtube").display()
        ),
    )
    .unwrap();
    std::fs::write(dir.path("allow.toml"), "").unwrap();
    std::fs::create_dir_all(dir.path("state")).unwrap();
}

/// With no $POINTMAN_EXTENSIONS_SDK: the extension imports the SDK the node's binary carries, written into
/// its state folder (MB-379).
fn start(dir: &Scratch, core: &Mock, python: &str) -> Node {
    let (config, allow, state) = (dir.path("agent.toml"), dir.path("allow.toml"), dir.path("state"));
    Node::start_with_env(
        dir,
        &core.url(),
        TOKEN,
        &["--extensions", "--config", config.to_str().unwrap(), "--allow-file", allow.to_str().unwrap()],
        &[("POINTMAN_AGENT_STATE", &state), ("POINTMAN_EXTENSIONS_PYTHON", Path::new(python))],
    )
}

/// The kinds of the next update that `want` takes.
async fn update(core: &mut Mock, secs: f64, want: impl Fn(&[&str]) -> bool) -> Option<Vec<String>> {
    core.wait(secs, |e| match e {
        Event::Frame { frame, .. } if frame["t"] == "update" => {
            let kinds: Vec<&str> = frame["kinds"].as_array()?.iter().filter_map(Value::as_str).collect();
            want(&kinds).then(|| kinds.iter().map(|k| k.to_string()).collect())
        }
        _ => None,
    })
    .await
}

/// The job's end as the node reported it.
async fn ended(core: &Mock, id: i64, secs: f64) -> Option<Value> {
    let path = format!("/v1/node/requests/{id}");
    core.seen(0, secs, |f| f["path"] == path.as_str() && f["body"]["status"].as_str().is_some_and(|s| s != "queued"))
        .await
        .map(|f| f["body"].clone())
}

/// What the node published for the request `id`.
async fn published(core: &Mock, id: i64) -> Value {
    let f = core.seen(0, 1.0, |f| f["path"] == "/v1/node/publish" && f["body"]["post"]["request_id"] == id).await;
    f.unwrap_or_else(|| panic!("nothing published for request {id}"))["body"].clone()
}

fn roles(body: &Value) -> Vec<&str> {
    body["files"].as_array().unwrap().iter().map(|f| f["role"].as_str().unwrap()).collect()
}

fn note(id: i64, updated_at: f64, synced_at: Option<f64>, kind: &str) -> Value {
    json!({"id": id, "body": "Tighten this cut\nand the next", "timecode": 2.0, "author": "james", "resolved": false,
           "deleted": false, "updated_at": updated_at, "synced_at": synced_at,
           "asset": {"kind": kind, "path": "resolve/Loft Video/Edit v3", "project": {"slug": "loft-video"}}})
}

#[tokio::test]
async fn resolve_renders_stills_and_markers_and_waits_while_closed() {
    let Some(python) = tools() else {
        eprintln!("skipped: needs ffmpeg and a Python 3.11+");
        return;
    };
    let dir = Scratch::new("resolve");
    setup(&dir, 2);
    let opts = Opts::default();
    // a note on the preview to mirror, one placed before the switch, and one on a plain video
    *opts.notes.lock().unwrap() = json!([
        note(7, 1000.0, None, "timeline"),
        note(8, 1000.0, Some(1001.0), "timeline"),
        note(9, 1000.0, None, "video")
    ]);
    let mut core = Mock::start(opts).await;
    let node = start(&dir, &core, python);
    let (_, _, _, ctl) = core.hello(5.0).await.expect("hello");

    // once Resolve says it's connected, core hears its kinds, and the apps' older names for them
    let kinds = update(&mut core, 40.0, |k| k.contains(&"resolve.render")).await;
    let kinds = kinds.unwrap_or_else(|| panic!("resolve's kinds never offered:\n{}", node.log_text()));
    // it runs on the SDK the node wrote: one folder, named by its content
    let sdks: Vec<_> = std::fs::read_dir(dir.path("state/sdk")).unwrap().flatten().map(|e| e.path()).collect();
    assert!(sdks.len() == 1 && sdks[0].join("mb_extension.py").is_file(), "{sdks:?}");
    for k in ["resolve.render", "resolve.still", "resolve.marker", "resolve_render", "resolve_still"] {
        assert!(kinds.iter().any(|x| x == k), "{k} missing from {kinds:?}");
    }

    // a render from the apps: a `timeline` asset with its layout, in the project named like Resolve's
    ctl.send(Ctl::Send(json!({"t": "command", "id": 801, "kind": "resolve_render", "params": {"height": 480},
                              "created_by": "james"})))
        .unwrap();
    let done = ended(&core, 801, 60.0).await.unwrap_or_else(|| panic!("no render:\n{}", node.log_text()));
    assert_eq!((done["status"].as_str(), done["message"].as_str()), (Some("done"), Some("Rendered Edit v3")), "{done}");
    assert_eq!(done["result"]["asset_id"], 41);
    assert_eq!(
        (done["result"]["timeline"].as_str(), done["result"]["project"].as_str()),
        (Some("Edit v3"), Some("Loft Video"))
    );
    let body = published(&core, 801).await;
    assert_eq!(body["asset"], json!({"path": "resolve/Loft Video/Edit v3", "title": "Edit v3", "kind": "timeline"}));
    assert_eq!(body["project"], json!({"slug": "loft-video", "name": "loft-video"}));
    assert_eq!((body["by"].as_str(), body["caption"].as_str()), (Some("resolve"), Some("Preview render of Edit v3")));
    assert_eq!(roles(&body), ["video", "poster", "thumb"]);
    assert!(body["files"].as_array().unwrap().iter().all(|f| f["sha256"].as_str().is_some_and(|s| s.len() == 64)));
    assert_eq!(body["meta"]["timeline"]["name"], "Edit v3");
    assert_eq!(body["meta"]["timeline"]["tracks"].as_array().map(Vec::len), Some(2));
    assert_eq!(body["meta"]["resolve_project"], "Loft Video");
    // what it made is gone once it's up
    let work = dir.path("state/extensions/resolve/work/req-801");
    assert_eq!(std::fs::read_dir(&work).map(|d| d.count()).unwrap_or(0), 0, "{work:?} kept files");

    // a still, as its own command
    ctl.send(Ctl::Send(json!({"t": "command", "id": 802, "kind": "resolve.still", "params": {}}))).unwrap();
    let done = ended(&core, 802, 30.0).await.unwrap_or_else(|| panic!("no still:\n{}", node.log_text()));
    assert_eq!(
        (done["status"].as_str(), done["message"].as_str()),
        (Some("done"), Some("Frame at 01:00:02:00")),
        "{done}"
    );
    let body = published(&core, 802).await;
    assert_eq!(
        body["asset"],
        json!({"path": "resolve/Loft Video/Edit v3/frame", "title": "Edit v3 frame", "kind": "image"})
    );
    assert_eq!(roles(&body), ["image", "thumb"]);
    assert_eq!(body["caption"], "Frame at 01:00:02:00");

    // the note on the preview became a marker, and core heard so; the others were left alone
    let synced = core.seen(0, 20.0, |f| f["path"] == "/v1/node/notes/7/synced").await;
    let synced = synced.unwrap_or_else(|| panic!("note 7 never synced:\n{}", node.log_text()));
    assert_eq!(
        synced["body"]["info"],
        json!({"marker": "added", "frame": 50, "timeline": "Edit v3", "project": "Loft Video"})
    );
    for other in ["/v1/node/notes/8/synced", "/v1/node/notes/9/synced"] {
        assert!(core.seen(0, 0.1, |f| f["path"] == other).await.is_none(), "{other}");
    }

    // Resolve closes just as a render is sent: the job waits, saying why, and Resolve's kinds are
    // taken back until it's open again; then the render goes ahead
    std::fs::write(dir.path("closed"), b"").unwrap();
    ctl.send(Ctl::Send(json!({"t": "command", "id": 803, "kind": "resolve.render", "params": {}}))).unwrap();
    let waiting = core
        .seen(0, 20.0, |f| {
            f["path"] == "/v1/node/requests/803"
                && f["body"]["message"].as_str().is_some_and(|m| m.starts_with("waiting for DaVinci Resolve"))
        })
        .await;
    let waiting = waiting.unwrap_or_else(|| panic!("the job didn't wait:\n{}", node.log_text()));
    assert_eq!(waiting["body"]["message"], "waiting for DaVinci Resolve: Resolve isn't open");
    let gone = update(&mut core, 15.0, |k| !k.contains(&"resolve.render") && !k.contains(&"resolve_render")).await;
    assert!(gone.is_some(), "kinds still offered while Resolve is closed:\n{}", node.log_text());
    assert!(ended(&core, 803, 0.1).await.is_none(), "803 ended while Resolve was closed");
    std::fs::remove_file(dir.path("closed")).unwrap();
    update(&mut core, 20.0, |k| k.contains(&"resolve.render")).await.expect("kinds back once Resolve is open");
    let done = ended(&core, 803, 40.0).await.unwrap_or_else(|| panic!("803 never ran:\n{}", node.log_text()));
    assert_eq!(done["status"], "done", "{done}");
    // posted where its request asked: the request id came from the command's own
    assert_eq!(published(&core, 803).await["post"], json!({"request_id": 803}));
}

#[tokio::test]
async fn a_cancelled_render_stops_resolve() {
    let Some(python) = tools() else {
        eprintln!("skipped: needs ffmpeg and a Python 3.11+");
        return;
    };
    let dir = Scratch::new("resolvecancel");
    setup(&dir, 120); // a render that would take two minutes
    let mut core = Mock::start(Opts::default()).await;
    let node = start(&dir, &core, python);
    let (_, _, _, ctl) = core.hello(5.0).await.expect("hello");
    update(&mut core, 40.0, |k| k.contains(&"resolve.render"))
        .await
        .unwrap_or_else(|| panic!("resolve's kinds never offered:\n{}", node.log_text()));
    ctl.send(Ctl::Send(json!({"t": "command", "id": 901, "kind": "resolve.render", "params": {}}))).unwrap();
    let rendering =
        core.seen(0, 20.0, |f| f["path"] == "/v1/node/requests/901" && f["body"]["message"] == "render").await;
    rendering.unwrap_or_else(|| panic!("no render progress:\n{}", node.log_text()));
    ctl.send(Ctl::Send(json!({"t": "cancel", "id": 901}))).unwrap();
    let done = ended(&core, 901, 10.0).await.expect("the cancel reported");
    assert_eq!(done["status"], "cancelled", "{done}");
    // Resolve stopped: the next job on its lane isn't held up behind the render
    let t0 = std::time::Instant::now();
    ctl.send(Ctl::Send(json!({"t": "command", "id": 902, "kind": "resolve.still", "params": {}}))).unwrap();
    let done = ended(&core, 902, 20.0).await.unwrap_or_else(|| panic!("the still never ran:\n{}", node.log_text()));
    assert_eq!(done["status"], "done", "{done}");
    assert!(t0.elapsed() < Duration::from_secs(15), "the still waited {:?}", t0.elapsed());
    assert!(core
        .seen(0, 0.1, |f| f["path"] == "/v1/node/publish" && f["body"]["post"]["request_id"] == 901)
        .await
        .is_none());
}
