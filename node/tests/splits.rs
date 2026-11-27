//! Board files, split renders and resumable jobs on the Rust node (MB-356), end to end against the
//! mock core, with a stand-in Blender extension (a small Python script speaking the protocol): a job
//! given a board link gets the file, fetched and checked; a part of a split render renders into its
//! shared folder and answers with its frames as a short video; `render.join` joins parts as one
//! video and publishes it as the Python node did (checked against its own `_join` until it went in
//! MB-355); and a resumable job its extension stopped goes back in the queue. What needs ffmpeg says so and
//! passes without it.

#![cfg(unix)]

mod mock;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use mock::{Ctl, Event, Mock, Node, Opts, Scratch, TOKEN};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const SCRIPT: &str = r#"
import json, os, shutil, sys
from pathlib import Path

def send(o):
    sys.stdout.write(json.dumps(o) + "\n")
    sys.stdout.flush()

def frames(spec):
    out = []
    for part in spec.split(","):
        a, _, b = part.strip().partition("-")
        out += range(int(a), int(b or a) + 1)
    return out

for line in sys.stdin:
    m = json.loads(line)
    meth, p, i = m.get("method"), m.get("params") or {}, m.get("id")
    if meth == "initialize":
        send({"jsonrpc": "2.0", "id": i, "result": {"protocol": "PROTOCOL_TYPED", "id": "x", "version": "0.1.0"}})
    elif meth == "command.start":
        send({"jsonrpc": "2.0", "id": i, "result": {}})
        cid, params = p["command"], p["params"]
        crash = params.get("crash_once")
        if crash and not os.path.exists(crash):
            open(crash, "w").close()
            os._exit(3)                         # stopped mid-job, as a restart would
        result = {"got": params}
        if params.get("output") and params.get("template"):
            out, got = Path(params["output"]), frames(params["frames"])
            for n in got:
                shutil.copy(params["template"], out / f"Set-{n:04d}.png")
            send({"jsonrpc": "2.0", "method": "output", "params": {"command": cid, "path": str(out), "kind": "sequence",
                                                                   "meta": {"first_file": f"Set-{got[0]:04d}.png"}}})
            result = {"rendered": len(got), "seconds": 1, "output": params["output"], "file_was": params["file"]}
        send({"jsonrpc": "2.0", "method": "done", "params": {"command": cid, "result": result}})
    elif meth == "shutdown":
        send({"jsonrpc": "2.0", "id": i, "result": {}})
        break
    elif i is not None:
        send({"jsonrpc": "2.0", "id": i, "error": {"code": -32601, "message": "no " + str(meth)}})
"#;

const MANIFEST: &str = r#"
[extension]
id = "blender"
name = "Blender"
version = "0.1.0"
publisher = "aurelio"
summary = "A stand-in that renders"
platforms = ["macos-arm64", "macos-x86_64", "linux-x86_64", "linux-arm64"]

[run]
command = ["python", "render.py"]
runtime = "python3.12"

[[commands]]
kind = "blender.render"
title = "Render"
params = { type = "object" }
resumable = true
outputs = ["sequence"]

[[commands]]
kind = "blender.preview"
title = "Preview"
params = { type = "object" }

# a command that takes several board files (MB-817): a list, and a field of an object
[[commands]]
kind = "blender.mail"
title = "Mail"

[commands.params]
type = "object"

[commands.params.properties.attachments]
type = "array"
items = { type = "string", format = "pointman-file" }

[commands.params.properties.cover]
type = "object"
properties = { image = { type = "string", format = "pointman-file" }, alt = { type = "string" } }
"#;

fn which(tool: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(tool)).find(|p| p.is_file())
}

fn have_ffmpeg() -> bool {
    let ok = which("ffmpeg").is_some() && which("ffprobe").is_some();
    if !ok {
        eprintln!("no ffmpeg here: skipped");
    }
    ok
}

fn python() -> &'static str {
    ["/nix/store/xahxrjs30p3mw0a42bqg9ikgkikskw8m-python3-3.14.8/bin/python3", "/usr/bin/python3", "/opt/homebrew/bin/python3", "/usr/local/bin/python3"]
        .into_iter()
        .find(|p| Path::new(p).exists())
        .expect("a python3 for the stand-in extension")
}

fn ffmpeg(args: &[&str]) {
    let ok = Command::new("ffmpeg")
        .args(["-hide_banner", "-v", "error", "-y"])
        .args(args)
        .stdin(Stdio::null())
        .status()
        .unwrap()
        .success();
    assert!(ok, "ffmpeg {args:?}");
}

fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// The stand-in installed, the dailies at `dir/dailies`.
fn setup(dir: &Scratch) {
    let root = dir.path("ext/blender/0.1.0");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("extension.toml"), MANIFEST).unwrap();
    std::fs::write(root.join("render.py"), SCRIPT).unwrap();
    std::fs::create_dir_all(dir.path("dailies")).unwrap();
    std::fs::write(
        dir.path("agent.toml"),
        format!(
            "extensions = [\"blender\"]\nextensions_dir = \"{}\"\nroot = \"{}\"\n",
            dir.path("ext").display(),
            dir.path("dailies").display()
        ),
    )
    .unwrap();
    std::fs::write(dir.path("allow.toml"), "").unwrap();
    std::fs::create_dir_all(dir.path("sdk")).unwrap();
    std::fs::create_dir_all(dir.path("cache")).unwrap();
}

fn start(dir: &Scratch, core: &Mock) -> Node {
    let (config, allow) = (dir.path("agent.toml"), dir.path("allow.toml"));
    let (state, sdk, cache) = (dir.path("state"), dir.path("sdk"), dir.path("cache"));
    let env = [
        ("POINTMAN_AGENT_STATE", state.as_path()),
        ("POINTMAN_EXTENSIONS_PYTHON", Path::new(python())),
        ("POINTMAN_EXTENSIONS_SDK", sdk.as_path()),
        ("POINTMAN_AGENT_CACHE", cache.as_path()),
    ];
    Node::start_with_env(
        dir,
        &core.url(),
        TOKEN,
        &["--extensions", "--config", config.to_str().unwrap(), "--allow-file", allow.to_str().unwrap()],
        &env,
    )
}

/// The node's stream up and the extension running: core's handle on the connection, and the kinds
/// the node said it takes then.
async fn running(core: &mut Mock, node: &Node) -> (tokio::sync::mpsc::UnboundedSender<Ctl>, Vec<String>) {
    let (_, _, _, ctl) = core.hello(30.0).await.expect("hello");
    let kinds = core
        .wait(30.0, |e| match e {
            Event::Frame { frame, .. } if frame["t"] == "update" && frame["extensions"][0]["state"] == "running" => {
                Some(frame["kinds"].clone())
            }
            _ => None,
        })
        .await;
    let kinds = kinds.unwrap_or_else(|| panic!("the extension never ran:\n{}", node.log_text()));
    let kinds = kinds.as_array().into_iter().flatten().filter_map(|k| k.as_str().map(str::to_string)).collect();
    (ctl, kinds)
}

/// The extension running again after it stopped (as core would, the job is sent once it's offered).
async fn back(core: &mut Mock, node: &Node) {
    let up = core
        .wait(60.0, |e| match e {
            Event::Frame { frame, .. } if frame["t"] == "update" && frame["extensions"][0]["state"] == "running" => {
                Some(())
            }
            _ => None,
        })
        .await;
    up.unwrap_or_else(|| panic!("the extension never ran again:\n{}", node.log_text()));
}

/// Sends one job; the node's report of where it ended (done, failed, or back in the queue).
async fn job(
    core: &mut Mock,
    ctl: &tokio::sync::mpsc::UnboundedSender<Ctl>,
    node: &Node,
    id: i64,
    kind: &str,
    params: Value,
) -> Value {
    let cmd = json!({"t": "command", "id": id, "kind": kind, "params": params, "created_by": "james"});
    ctl.send(Ctl::Send(cmd)).unwrap();
    let path = format!("/v1/node/requests/{id}");
    let end = core
        .call(180.0, |f| {
            f["path"] == path && matches!(f["body"]["status"].as_str(), Some("done" | "failed" | "queued"))
        })
        .await;
    end.unwrap_or_else(|| panic!("job {id} never ended:\n{}", node.log_text()))
}

/// The messages a job was given on its way, in order.
fn messages(core: &Mock, id: i64) -> Vec<String> {
    let path = format!("/v1/node/requests/{id}");
    let history = core.history.lock().unwrap();
    history
        .iter()
        .filter(|f| f["path"] == path && f["method"] == "PATCH")
        .filter_map(|f| f["body"]["message"].as_str().map(str::to_string))
        .collect()
}

fn publishes(core: &Mock, id: i64) -> Vec<Value> {
    let history = core.history.lock().unwrap();
    history
        .iter()
        .filter(|f| f["path"] == "/v1/node/publish" && f["body"]["post"]["request_id"] == id)
        .map(|f| f["body"].clone())
        .collect()
}

/// A board file core holds: its bytes under their sha256 (unless `sha` says another) and the asset
/// `GET /v1/node/assets/{id}` gives, with a thumb before the original as core lists them.
fn board_file(opts: &Opts, id: i64, name: &str, bytes: &[u8], said: Option<&str>) -> String {
    let sum = said.map(str::to_string).unwrap_or_else(|| sha(bytes));
    opts.blobs.lock().unwrap().insert(sum.clone(), bytes.to_vec());
    put_asset(opts, id, name, &sum, "file", bytes.len());
    sum
}

/// A board file whose original has `role`, as an upload's type makes it (a PDF's is `document`): its sha256.
fn uploaded(opts: &Opts, id: i64, name: &str, bytes: &[u8], role: &str) -> String {
    let sum = sha(bytes);
    opts.blobs.lock().unwrap().insert(sum.clone(), bytes.to_vec());
    put_asset(opts, id, name, &sum, role, bytes.len());
    sum
}

fn put_asset(opts: &Opts, id: i64, name: &str, sum: &str, role: &str, size: usize) {
    let url = format!("/media/{sum}/{name}?e=1&s=sig");
    let asset = json!({"id": id, "versions": [
        {"id": id * 10, "number": 1, "files": [
            {"role": "thumb", "sha256": "0".repeat(64), "name": "thumb.jpg", "url": "/media/x/thumb.jpg"},
            {"role": role, "sha256": sum, "name": name, "url": url, "size": size},
        ]},
    ]});
    opts.assets.lock().unwrap().insert(id.to_string(), asset);
}

/// The board files the node asked core for through a job, in order (MB-817).
fn asked(core: &Mock, id: i64) -> Vec<String> {
    let at = format!("/v1/node/requests/{id}/assets/");
    let history = core.history.lock().unwrap();
    history
        .iter()
        .filter_map(|f| f["path"].as_str().filter(|p| p.starts_with(&at)).map(|p| p[at.len()..].to_string()))
        .collect()
}

/// A .zip of a .blend and its texture, as macOS's Finder makes one (with its `__MACOSX` copies).
fn zip_of_a_blend() -> Vec<u8> {
    use std::io::Write as _;
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, bytes) in [
        ("shot/shot.blend", &b"BLENDER-v400 the scene"[..]),
        ("shot/textures/wood.png", b"not really a png"),
        ("__MACOSX/shot/._shot.blend", b"resource fork"),
    ] {
        z.start_file(name, stored).unwrap();
        z.write_all(bytes).unwrap();
    }
    z.finish().unwrap().into_inner()
}

/// A .zip of a .blend beside a link out of its folder, which unpacking would write through (MB-607).
fn zip_with_a_link() -> Vec<u8> {
    use std::io::Write as _;
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    z.add_symlink("shot/out", "../../../../..", stored).unwrap();
    z.start_file("shot/shot.blend", stored).unwrap();
    z.write_all(b"BLENDER-v400 the scene").unwrap();
    z.finish().unwrap().into_inner()
}

#[tokio::test]
async fn a_board_file_is_fetched_checked_and_given_as_a_path() {
    let dir = Scratch::new("boardfile");
    setup(&dir);
    let opts = Opts::default();
    let blobs = opts.blobs.clone();
    let blend = b"BLENDER-v400 a scene".to_vec();
    let sum = board_file(&opts, 31, "scene.blend", &blend, None);
    board_file(&opts, 32, "shot-v2.zip", &zip_of_a_blend(), None);
    board_file(&opts, 33, "bad.blend", b"not what core said", Some(&"e".repeat(64)));
    let linked = board_file(&opts, 34, "linked.zip", &zip_with_a_link(), None);
    let mut core = Mock::start(opts).await;
    let node = start(&dir, &core);
    let (ctl, _) = running(&mut core, &node).await;
    let files = dir.path("state/extensions/blender/files");

    // a .blend: fetched into the extension's folder by its sha256, and given as its path
    let end = job(&mut core, &ctl, &node, 901, "blender.preview", json!({"file": "pointman://asset/31"})).await;
    assert_eq!(end["body"]["status"], "done", "{end}\n{}", node.log_text());
    let local = files.join(&sum).join("scene.blend");
    assert_eq!(end["body"]["result"]["got"]["file"], json!(local), "{end}");
    assert_eq!(std::fs::read(&local).unwrap(), blend);
    assert!(messages(&core, 901).contains(&"fetching the file from the board".to_string()));
    // fetched once per version: asked again, it's what's there (core no longer has the bytes)
    blobs.lock().unwrap().remove(&sum);
    let end = job(&mut core, &ctl, &node, 902, "blender.preview", json!({"file": "pointman://asset/31?v=1"})).await;
    assert_eq!(end["body"]["result"]["got"]["file"], json!(local), "{end}");

    // a .zip: unpacked once, its .blend given (macOS's ._ copy isn't one)
    let end = job(&mut core, &ctl, &node, 903, "blender.preview", json!({"file": "pointman://asset/32"})).await;
    assert_eq!(end["body"]["status"], "done", "{end}\n{}", node.log_text());
    let given = PathBuf::from(end["body"]["result"]["got"]["file"].as_str().unwrap());
    assert!(given.ends_with("unpacked/shot/shot.blend"), "{given:?}");
    assert!(given.starts_with(&files), "{given:?}");
    assert_eq!(std::fs::read(&given).unwrap(), b"BLENDER-v400 the scene");
    assert!(given.parent().unwrap().join("textures/wood.png").exists());

    // bytes that don't match their sha256 aren't used
    let end = job(&mut core, &ctl, &node, 904, "blender.preview", json!({"file": "pointman://asset/33"})).await;
    assert_eq!(end["body"]["status"], "failed", "{end}");
    assert_eq!(end["body"]["message"], "bad.blend didn't match its hash; not used");
    assert!(!files.join("e".repeat(64)).join("bad.blend").exists());
    assert!(!files.join("e".repeat(64)).join("bad.blend.part").exists());
    // and a file core doesn't have says so
    let end = job(&mut core, &ctl, &node, 905, "blender.preview", json!({"file": "pointman://asset/99"})).await;
    assert_eq!(end["body"]["status"], "failed", "{end}");
    let said = end["body"]["message"].as_str().unwrap();
    assert!(said.contains("couldn't get board file pointman://asset/99 (404)"), "which one: {end}");
    // a .zip holding a link isn't unpacked at all
    let end = job(&mut core, &ctl, &node, 906, "blender.preview", json!({"file": "pointman://asset/34"})).await;
    assert_eq!(end["body"]["status"], "failed", "{end}");
    assert!(end["body"]["message"].as_str().unwrap().contains("linked.zip holds a link, shot/out"), "{end}");
    assert!(!files.join(&linked).join("unpacked").exists());
}

/// MB-817: every board link in a command's marked params (a list, a field of an object) is fetched and given as its
/// path, each asked for through the job (core's job-scoped route: the access of whoever asked for it), a file the node
/// has already too; a PDF arrives as itself and a .zip as it is. A file the job's member can't see, or a job with no
/// member, fails the job before the extension runs, saying which; so do more than the disk has room for, and a `?v=`
/// that pins none of the file's versions.
#[tokio::test]
async fn a_commands_marked_params_get_every_board_file_with_the_requesters_access() {
    let dir = Scratch::new("markedfiles");
    setup(&dir);
    let opts = Opts::default();
    let (refusals, assets) = (opts.job_refusals.clone(), opts.assets.clone());
    let invoice = b"%PDF-1.7 the invoice".to_vec();
    let pdf = uploaded(&opts, 41, "invoice.pdf", &invoice, "document");
    let receipts = zip_of_a_blend();
    let zipped = uploaded(&opts, 42, "receipts.zip", &receipts, "file");
    let cover = b"a picture".to_vec();
    let picture = uploaded(&opts, 43, "cover.png", &cover, "image");
    let mut core = Mock::start(opts).await;
    let node = start(&dir, &core);
    let (ctl, _) = running(&mut core, &node).await;
    let files = dir.path("state/extensions/blender/files");

    let params = json!({"attachments": ["pointman://asset/41", "pointman://asset/42?v=1"],
                        "cover": {"image": "pointman://asset/43", "alt": "pointman://asset/41"}});
    let end = job(&mut core, &ctl, &node, 921, "blender.mail", params).await;
    assert_eq!(end["body"]["status"], "done", "{end}\n{}", node.log_text());
    let got = &end["body"]["result"]["got"];
    let (pdf_at, zip_at) = (files.join(&pdf).join("invoice.pdf"), files.join(&zipped).join("receipts.zip"));
    assert_eq!(got["attachments"], json!([pdf_at, zip_at]), "{end}");
    assert_eq!(got["cover"], json!({"image": files.join(&picture).join("cover.png"), "alt": "pointman://asset/41"}));
    assert_eq!(std::fs::read(&pdf_at).unwrap(), invoice, "a PDF, as itself");
    assert_eq!(std::fs::read(&zip_at).unwrap(), receipts, "a .zip as it is: not Blender's");
    assert!(!files.join(&zipped).join("unpacked").exists());
    assert_eq!(asked(&core, 921), ["41", "42", "43"], "each through the job");
    assert!(messages(&core, 921).contains(&"fetching 3 files from the board".to_string()));

    // a marked param takes board links only: any path is refused before anything is fetched or the extension runs,
    // the cached file's own path, one through `..` or a link, one elsewhere, and one to no file yet (which another job
    // could fetch before the extension opened it)
    let around = dir.path("around");
    std::fs::create_dir_all(&around).unwrap();
    std::os::unix::fs::symlink(&pdf_at, around.join("link.pdf")).unwrap();
    std::fs::write(around.join("mine.pdf"), b"%PDF").unwrap();
    let dotted = files.join(&pdf).join("..").join(&pdf).join("invoice.pdf");
    let absent = files.join("f".repeat(64)).join("later.pdf");
    let paths = [pdf_at.clone(), dotted, around.join("link.pdf"), around.join("mine.pdf"), absent];
    for (id, path) in (930..).zip(paths) {
        let params = json!({"attachments": ["pointman://asset/43", path]});
        let end = job(&mut core, &ctl, &node, id, "blender.mail", params).await;
        assert_eq!(end["body"]["status"], "failed", "{end}");
        let said = end["body"]["message"].as_str().unwrap();
        let refused = "isn't a board link: attachments/1 takes board files only (pointman://asset/<id>)";
        assert!(said.ends_with(refused), "{end}");
        assert!(end["body"]["result"].is_null(), "the extension never ran: {end}");
        assert!(asked(&core, id).is_empty(), "refused before anything is fetched");
    }
    // an unmarked `file` may be a path (a .blend on the machine), but not to a file fetched for another job
    let end = job(&mut core, &ctl, &node, 936, "blender.preview", json!({"file": around.join("mine.pdf")})).await;
    assert_eq!(end["body"]["result"]["got"]["file"], json!(around.join("mine.pdf")), "{end}");
    let end = job(&mut core, &ctl, &node, 937, "blender.preview", json!({"file": around.join("link.pdf")})).await;
    assert_eq!(end["body"]["status"], "failed", "{end}");
    assert!(end["body"]["message"].as_str().unwrap().contains("fetched for another job"), "{end}");

    // one its member can't see fails the job, saying which, though the node has it already
    refusals.lock().unwrap().insert("922/41".into(), (404, "no such asset that the job's member can see".into()));
    let params = json!({"attachments": ["pointman://asset/43", "pointman://asset/41"]});
    let end = job(&mut core, &ctl, &node, 922, "blender.mail", params).await;
    assert_eq!(end["body"]["status"], "failed", "{end}");
    let said = end["body"]["message"].as_str().unwrap();
    assert!(said.contains("pointman://asset/41 (404)") && said.contains("can see"), "{end}");
    assert!(end["body"]["result"].is_null(), "the extension never ran: {end}");
    assert_eq!(asked(&core, 922), ["43", "41"], "cached files are asked for too");

    // a job with no member (a panel's) gets none
    let none = "this job has no member who asked for it, so it can't use board files";
    refusals.lock().unwrap().insert("923/*".into(), (403, none.into()));
    let end = job(&mut core, &ctl, &node, 923, "blender.mail", json!({"attachments": ["pointman://asset/41"]})).await;
    assert_eq!(end["body"]["status"], "failed", "{end}");
    assert!(end["body"]["message"].as_str().unwrap().contains(&format!("(403): {none}")), "{end}");

    // more than the disk has room for: refused before anything is downloaded
    let big = "f".repeat(64);
    assets.lock().unwrap().insert("44".into(), json!({"id": 44, "versions": [{"id": 440, "number": 1, "files": [
        {"role": "video", "sha256": big, "name": "huge.mov", "url": format!("/media/{big}/huge.mov"), "size": 1u64 << 60},
    ]}]}));
    let end = job(&mut core, &ctl, &node, 924, "blender.mail", json!({"attachments": ["pointman://asset/44"]})).await;
    assert_eq!(end["body"]["status"], "failed", "{end}");
    assert!(end["body"]["message"].as_str().unwrap().contains("MB on this node's disk"), "{end}");
    assert!(!files.join(&big).exists(), "nothing fetched");

    // a ?v= that names none of its versions fails the job, saying which link, rather than taking the newest
    let params = json!({"attachments": ["pointman://asset/41?v=410", "pointman://asset/43?v=7"]});
    let end = job(&mut core, &ctl, &node, 925, "blender.mail", params).await;
    assert_eq!(end["body"]["status"], "failed", "{end}");
    let said = "couldn't get board file pointman://asset/43?v=7: it has no version 7 (v= is one of its versions' ids \
                or numbers)";
    assert_eq!(end["body"]["message"], said, "{end}");
    assert!(end["body"]["result"].is_null(), "the extension never ran: {end}");
}

#[tokio::test]
async fn parts_render_into_one_folder_and_answer_with_their_frames() {
    if !have_ffmpeg() {
        return;
    }
    let dir = Scratch::new("parts");
    setup(&dir);
    let template = dir.path("frame.png");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc=size=320x180", "-frames:v", "1", template.to_str().unwrap()]);
    let opts = Opts::default();
    let blobs = opts.blobs.clone();
    board_file(&opts, 31, "scene.blend", b"BLENDER-v400 a scene", None);
    let mut core = Mock::start(opts).await;
    let node = start(&dir, &core);
    let (ctl, kinds) = running(&mut core, &node).await;
    assert!(kinds.contains(&"render.join".to_string()), "a node that renders also joins: {kinds:?}");
    let part = |index: i64, frames: &str| {
        json!({"file": "pointman://asset/31", "frames": frames, "template": template,
               "part": {"of": 900, "index": index, "count": 2}})
    };
    let first = job(&mut core, &ctl, &node, 911, "blender.render", part(1, "1-2")).await;
    let second = job(&mut core, &ctl, &node, 912, "blender.render", part(2, "3-5")).await;
    for end in [&first, &second] {
        assert_eq!(end["body"]["status"], "done", "{end}\n{}", node.log_text());
    }
    let (a, b) = (&first["body"]["result"], &second["body"]["result"]);
    // one folder for the file and its settings, in the extension's renders, shared by its parts
    let folder = PathBuf::from(b["output"].as_str().unwrap());
    assert_eq!(a["output"], b["output"]);
    assert_eq!(folder.parent().unwrap(), dir.path("state/extensions/blender/renders"));
    assert_eq!(folder.file_name().unwrap().len(), 16);
    assert!(b["file_was"].as_str().unwrap().ends_with("/scene.blend"), "the part had the board file: {b}");
    // the extension's answer, with its frames as a short video for the join, the file and the machine
    assert_eq!(
        (b["rendered"].as_i64(), b["file"].as_str(), b["machine"].as_str()),
        (Some(3), Some("scene.blend"), Some("testnode"))
    );
    assert_eq!(b["segment"]["name"], "part-002.mp4");
    assert_eq!(second["body"]["message"], "Rendered 3 frames in 1 s");
    // only its own frames (not the first part's, in the same folder)
    let video = blobs.lock().unwrap().get(b["segment"]["sha256"].as_str().unwrap()).cloned().expect("uploaded");
    let at = dir.path("segment.mp4");
    std::fs::write(&at, video).unwrap();
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-count_frames", "-show_entries", "stream=width,height,nb_read_frames", "-of", "json"])
        .arg(&at)
        .output()
        .unwrap();
    let probe: Value = serde_json::from_slice(&out.stdout).unwrap();
    let s = &probe["streams"][0];
    assert_eq!((s["width"].as_u64(), s["height"].as_u64()), (Some(320), Some(180)), "{probe}");
    let n: u64 = s["nb_read_frames"].as_str().unwrap().parse().unwrap();
    assert!((3..=4).contains(&n), "{n} frames in the second part's video");
    // a part posts nothing of its own
    assert!(publishes(&core, 911).is_empty() && publishes(&core, 912).is_empty());
}

#[tokio::test]
async fn parts_arriving_together_fetch_their_file_once() {
    if !have_ffmpeg() {
        return;
    }
    // a split render starts with its parts at once, the file not here yet, over a slow line: the
    // second waits for the first's download and unpack instead of racing it
    let dir = Scratch::new("together");
    setup(&dir);
    let template = dir.path("frame.png");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc=size=320x180", "-frames:v", "1", template.to_str().unwrap()]);
    let opts = Opts { media_delay: std::time::Duration::from_secs(1), ..Default::default() };
    let sum = board_file(&opts, 41, "shot.zip", &zip_of_a_blend(), None);
    let mut core = Mock::start(opts).await;
    let node = start(&dir, &core);
    let (ctl, _) = running(&mut core, &node).await;
    for (id, index, frames) in [(941, 1, "1-2"), (942, 2, "3-4")] {
        let params = json!({"file": "pointman://asset/41", "frames": frames, "template": template,
                            "part": {"of": 940, "index": index, "count": 2}});
        let cmd = json!({"t": "command", "id": id, "kind": "blender.render", "params": params, "created_by": "james"});
        ctl.send(Ctl::Send(cmd)).unwrap();
    }
    let mut ends = std::collections::BTreeMap::new();
    while ends.len() < 2 {
        let end = core
            .call(180.0, |f| {
                f["path"].as_str().is_some_and(|p| p.starts_with("/v1/node/requests/94"))
                    && matches!(f["body"]["status"].as_str(), Some("done" | "failed" | "queued"))
            })
            .await
            .unwrap_or_else(|| panic!("the parts never ended:\n{}", node.log_text()));
        ends.insert(end["path"].as_str().unwrap().to_string(), end);
    }
    for end in ends.values() {
        assert_eq!(end["body"]["status"], "done", "{end}\n{}", node.log_text());
        let file = end["body"]["result"]["file_was"].as_str().unwrap();
        assert!(file.ends_with("unpacked/shot/shot.blend"), "{file}");
    }
    let asked = core
        .history
        .lock()
        .unwrap()
        .iter()
        .filter(|f| {
            f["t"] == "http" && f["line"].as_str().is_some_and(|l| l.starts_with(&format!("GET /media/{sum}/")))
        })
        .count();
    assert_eq!(asked, 1, "core was asked for the file {asked} times");
}

#[tokio::test]
async fn a_join_publishes_the_parts_as_one_video() {
    if !have_ffmpeg() {
        return;
    }
    let dir = Scratch::new("join");
    setup(&dir);
    let opts = Opts::default();
    let blobs = opts.blobs.clone();
    // each machine's part, as its node uploaded it (different sizes: they're joined at the first's)
    let mut parts = Vec::new();
    for (i, (size, machine, frames)) in
        [("320x180", "mac-m4", "1-12"), ("640x360", "nixos", "13-20"), ("320x180", "mac-m4", "21-24")]
            .iter()
            .enumerate()
    {
        let p = dir.path(&format!("seg-{i}.mp4"));
        let src = format!("testsrc=size={size}:rate=24");
        let secs = format!("{:.3}", count(frames) as f64 / 24.0);
        ffmpeg(&["-f", "lavfi", "-i", &src, "-t", &secs, "-pix_fmt", "yuv420p", p.to_str().unwrap()]);
        let bytes = std::fs::read(&p).unwrap();
        let sum = sha(&bytes);
        blobs.lock().unwrap().insert(sum.clone(), bytes);
        let url = format!("/media/{sum}/part-{:03}.mp4?e=1&s=sig", i + 1);
        parts.push(json!({"frames": frames, "machine": machine, "folder": format!("/renders/{i}"), "url": url}));
    }
    let params = json!({"render": 900, "kind": "blender.render", "file": "pointman://asset/31", "name": "scene.blend",
                        "channel_id": 5, "parts": parts});
    let mut core = Mock::start(opts).await;
    let node = start(&dir, &core);
    let (ctl, _) = running(&mut core, &node).await;
    let end = job(&mut core, &ctl, &node, 921, "render.join", params).await;
    assert_eq!(end["body"]["status"], "done", "{end}\n{}", node.log_text());
    let caption = "Rendered 24 frames on 2 machines: mac-m4 16, nixos 8";
    assert_eq!(end["body"]["message"], caption);
    assert_eq!(end["body"]["result"]["asset_id"], 41, "core's answer to the publish is the result: {end}");
    let says = messages(&core, 921);
    assert!(says.contains(&"fetching 3 parts".into()) && says.contains(&"joining 3 parts".into()), "{says:?}");
    let mut p = publishes(&core, 921);
    assert_eq!(p.len(), 1, "{p:?}");
    let p = p.remove(0);
    assert_eq!(p["project"], json!({"slug": "blender", "name": "Blender"}));
    assert_eq!(p["asset"], json!({"path": "blender/scene/scene.mp4", "title": "scene", "kind": "video"}));
    assert_eq!(p["caption"], caption);
    assert_eq!(p["source"], json!({"host": "testnode", "request": 921}));
    assert_eq!((p["by"].as_str(), &p["post"]), (Some("james"), &json!({"request_id": 921})));
    let m = &p["meta"];
    assert_eq!((m["sequence"].as_bool(), m["frames"].as_u64()), (Some(true), Some(24)));
    assert_eq!((m["first_frame"].as_u64(), m["last_frame"].as_u64()), (Some(1), Some(24)));
    assert_eq!(m["split"], json!({"parts": 3, "machines": {"mac-m4": 16, "nixos": 8}}));
    assert_eq!(m["frames_on"][1], json!({"machine": "nixos", "frames": "13-20", "folder": "/renders/1"}));
    let video = &p["files"][0];
    assert_eq!(
        (video["role"].as_str(), video["width"].as_u64(), video["height"].as_u64()),
        (Some("video"), Some(320), Some(180))
    );
    assert!((video["duration"].as_f64().unwrap() - 1.0).abs() < 0.1, "{video}");

}

/// How many frames a spec names ("13-20" is 8).
fn count(spec: &str) -> usize {
    spec.split(',')
        .map(|p| match p.split_once('-') {
            Some((a, b)) => b.parse::<usize>().unwrap() - a.parse::<usize>().unwrap() + 1,
            None => 1,
        })
        .sum()
}

#[tokio::test]
async fn a_resumable_job_its_extension_dropped_goes_back_in_the_queue() {
    let dir = Scratch::new("resume");
    setup(&dir);
    let mut core = Mock::start(Opts::default()).await;
    let node = start(&dir, &core);
    let (ctl, _) = running(&mut core, &node).await;
    // blender.render is resumable: stopped mid-job, it's queued again, saying why
    let params = json!({"crash_once": dir.path("crashed-render")});
    let end = job(&mut core, &ctl, &node, 931, "blender.render", params.clone()).await;
    assert_eq!(end["body"]["status"], "queued", "{end}\n{}", node.log_text());
    let msg = end["body"]["message"].as_str().unwrap();
    assert!(msg.starts_with("resuming: blender stopped"), "{msg}");
    back(&mut core, &node).await;
    // core sends it again (here, as it may): it's taken, not dropped as one already seen, and the
    // extension, started again, carries on
    let end = job(&mut core, &ctl, &node, 931, "blender.render", params).await;
    assert_eq!(end["body"]["status"], "done", "{end}\n{}", node.log_text());
    assert_eq!(end["body"]["result"]["got"]["crash_once"], json!(dir.path("crashed-render")));
    // blender.preview isn't: stopped mid-job, it fails
    let end =
        job(&mut core, &ctl, &node, 932, "blender.preview", json!({"crash_once": dir.path("crashed-preview")})).await;
    assert_eq!(end["body"]["status"], "failed", "{end}\n{}", node.log_text());
    assert!(end["body"]["message"].as_str().unwrap().starts_with("blender stopped"), "{end}");
}
