//! Media builds for extensions' outputs on the Rust node (MB-353), end to end against the mock core:
//! a stand-in extension (a small Python script speaking the protocol) makes a video, an image, a frame
//! sequence and a page with its still; the node builds each as the Python node does (agent/media.py,
//! sequences.py, pages.py), uploads it and publishes it. Where the Python node's own code can run
//! (a Python with Pillow), what's published is checked against what it would have published for the
//! same outputs. Needs ffmpeg; without it the tests say so and pass.

mod mock;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use mock::{Ctl, Event, Mock, Node, Opts, Scratch, TOKEN};
use serde_json::{json, Value};

const SCRIPT: &str = r#"
import json, sys

def send(o):
    sys.stdout.write(json.dumps(o) + "\n")
    sys.stdout.flush()

for line in sys.stdin:
    m = json.loads(line)
    meth, p, i = m.get("method"), m.get("params") or {}, m.get("id")
    if meth == "initialize":
        send({"jsonrpc": "2.0", "id": i, "result": {"protocol": 1, "version": "0.1.0"}})
    elif meth == "command.start":
        send({"jsonrpc": "2.0", "id": i, "result": {}})
        cid = p["id"]
        # what the test asks it to have made, as opendesign's job.output() says it
        for o in p["params"]["outputs"]:
            send({"jsonrpc": "2.0", "method": "output", "params": {"id": cid, **o}})
        send({"jsonrpc": "2.0", "method": "done", "params": {"id": cid, "result": p["params"].get("result")}})
    elif meth == "shutdown":
        send({"jsonrpc": "2.0", "id": i, "result": {}})
        break
    elif i is not None:
        send({"jsonrpc": "2.0", "id": i, "error": {"code": -32601, "message": "no " + str(meth)}})
"#;

/// The Python node's own `publish` (agent/extensions.py), with a client that hashes instead of
/// uploading and gives back the payload it would have POSTed.
const PYTHON_PUBLISH: &str = r#"
import hashlib, json, sys
from pathlib import Path
from types import SimpleNamespace
from messageboard.agent.extensions import NodeExtensions
from messageboard.agent.publisher import Publisher
from messageboard.extensions.host import Output

spec = json.load(sys.stdin)

class Client:
    def upload(self, path, mime, progress=None):
        return hashlib.sha256(Path(path).read_bytes()).hexdigest()
    def publish(self, payload):
        return payload

cfg = SimpleNamespace(root=Path(spec["root"]), name=spec["node"])
pub = Publisher.__new__(Publisher)
pub.cfg, pub.client, pub.state = cfg, Client(), None
nx = NodeExtensions.__new__(NodeExtensions)
nx.cfg, nx.publisher = cfg, pub
outs = [Output(Path(o["path"]), o["kind"], o.get("role", "main"), o.get("meta") or {}) for o in spec["outputs"]]
work = Path(spec["work"])
work.mkdir(parents=True, exist_ok=True)
got = [nx.publish(o, outs, spec["req"], spec["result"], work) for o in outs if o.role == "main"]
print(json.dumps([g for g in got if g]))
"#;

/// The stand-in's manifest, with `folder` its one folder.
fn manifest(folder: &Path) -> String {
    format!(
        r#"
[extension]
id = "opendesign"
name = "Open Design"
version = "0.1.0"
publisher = "aurelio"
summary = "A stand-in that makes media"
platforms = ["macos-arm64", "macos-x86_64", "linux-x86_64", "linux-arm64"]

[run]
command = ["python", "studio.py"]
runtime = "python3.12"

[permissions]
folders = ["{}"]

[[commands]]
kind = "opendesign.make"
title = "Make"
params = {{ type = "object" }}
outputs = ["page", "image", "video", "sequence"]
"#,
        folder.display()
    )
}

fn which(tool: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(tool)).find(|p| p.is_file())
}

fn python() -> &'static str {
    ["/usr/bin/python3", "/opt/homebrew/bin/python3", "/usr/local/bin/python3"]
        .into_iter()
        .find(|p| Path::new(p).exists())
        .expect("a python3 for the stand-in extension")
}

/// A Python that runs the Python node's code (Pillow and the rest): POINTMAN_TEST_PYTHON, else the
/// repo's .venv, else the main checkout's (from a worktree).
fn node_python() -> Option<PathBuf> {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf();
    let mut tries: Vec<PathBuf> = std::env::var_os("POINTMAN_TEST_PYTHON").map(PathBuf::from).into_iter().collect();
    tries.push(repo.join(".venv/bin/python"));
    let common = Command::new("git").args(["rev-parse", "--git-common-dir"]).current_dir(&repo).output().ok()?;
    let common = repo.join(String::from_utf8_lossy(&common.stdout).trim());
    if let Some(main) = common.parent() {
        tries.push(main.join(".venv/bin/python"));
    }
    tries.into_iter().find(|p| {
        p.is_file()
            && Command::new(p)
                .args(["-c", "import PIL, httpx"])
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
    })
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

/// What the extension makes: a video in the dailies, a picture, ten frames, a page with its still, a
/// model with its poster, and some text.
struct Made {
    dailies: PathBuf,
    video: PathBuf,
    image: PathBuf,
    frames: PathBuf,
    page: PathBuf,
    still: PathBuf,
    model: PathBuf,
    model_poster: PathBuf,
    text: PathBuf,
}

fn make(dir: &Scratch) -> Made {
    let dailies = dir.path("dailies");
    let own = dir.path("state/extensions/opendesign/out");
    std::fs::create_dir_all(dailies.join("ep1")).unwrap();
    std::fs::create_dir_all(own.join("frames")).unwrap();
    std::fs::create_dir_all(own.join("hello-card/img")).unwrap();
    // mpeg4 in a .mov with PCM: not phone-friendly, so it gets a proxy encoded, not a remux
    let video = dailies.join("ep1/clip.mov");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc=size=640x360:rate=25",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440",
        "-t",
        "2",
        "-c:v",
        "mpeg4",
        "-q:v",
        "5",
        "-c:a",
        "pcm_s16le",
        video.to_str().unwrap(),
    ]);
    let image = own.join("board.png");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc=size=1000x750", "-frames:v", "1", image.to_str().unwrap()]);
    for n in 1..=10 {
        let f = own.join(format!("frames/Set-{n:04}.png"));
        let src = format!("color=c=0x{:02x}3060:size=320x180", n * 20);
        ffmpeg(&["-f", "lavfi", "-i", &src, "-frames:v", "1", f.to_str().unwrap()]);
    }
    let page = own.join("hello-card/hello-card.html");
    std::fs::write(
        &page,
        "<html><head><title>Hello card</title><link rel=\"stylesheet\" href=\"style.css\"></head>\
         <body><img src=\"img/logo.png\"><img src=\"https://example.com/x.png\"></body></html>",
    )
    .unwrap();
    std::fs::write(own.join("hello-card/style.css"), "body { background: #111; }").unwrap();
    let logo = own.join("hello-card/img/logo.png");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc=size=64x64", "-frames:v", "1", logo.to_str().unwrap()]);
    let still = own.join("hello-card/still.png");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc=size=1440x2000", "-frames:v", "1", still.to_str().unwrap()]);
    let model = own.join("chair/chair.usdz");
    std::fs::create_dir_all(own.join("chair")).unwrap();
    std::fs::write(&model, b"PK\x03\x04 a stand-in usdz").unwrap();
    let model_poster = own.join("chair/preview.png");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc=size=800x600", "-frames:v", "1", model_poster.to_str().unwrap()]);
    let text = own.join("greeting.txt");
    std::fs::write(&text, "Hello, James!\n").unwrap();
    Made { dailies, video, image, frames: own.join("frames"), page, still, model, model_poster, text }
}

/// The extension installed with `folder` as its folder, and the node's dailies at `dailies`.
fn setup(dir: &Scratch, dailies: &Path, folder: &Path) {
    let root = dir.path("ext/opendesign/0.1.0");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("extension.toml"), manifest(folder)).unwrap();
    std::fs::write(root.join("studio.py"), SCRIPT).unwrap();
    std::fs::write(
        dir.path("agent.toml"),
        format!(
            "extensions = [\"opendesign\"]\nextensions_dir = \"{}\"\nroot = \"{}\"\n",
            dir.path("ext").display(),
            dailies.display()
        ),
    )
    .unwrap();
    std::fs::write(dir.path("allow.toml"), "extensions = []\n").unwrap();
    std::fs::create_dir_all(dir.path("sdk")).unwrap();
    std::fs::create_dir_all(dir.path("cache")).unwrap();
}

fn start(dir: &Scratch, core: &Mock, path: Option<&Path>) -> Node {
    let (config, allow) = (dir.path("agent.toml"), dir.path("allow.toml"));
    let (state, sdk, cache) = (dir.path("state"), dir.path("sdk"), dir.path("cache"));
    let py = Path::new(python());
    let mut env = vec![
        ("POINTMAN_AGENT_STATE", state.as_path()),
        ("POINTMAN_EXTENSIONS_PYTHON", py),
        ("POINTMAN_EXTENSIONS_SDK", sdk.as_path()),
        ("POINTMAN_AGENT_CACHE", cache.as_path()),
    ];
    if let Some(p) = path {
        env.push(("PATH", p));
    }
    Node::start_with_env(
        dir,
        &core.url(),
        TOKEN,
        &["--extensions", "--config", config.to_str().unwrap(), "--allow-file", allow.to_str().unwrap()],
        &env,
    )
}

/// The node's stream up and the extension running: core's handle on the connection.
async fn running(core: &mut Mock, node: &Node) -> tokio::sync::mpsc::UnboundedSender<Ctl> {
    let (_, _, _, ctl) = core.hello(30.0).await.expect("hello");
    let up = core
        .wait(30.0, |e| match e {
            Event::Frame { frame, .. } if frame["t"] == "update" && frame["extensions"][0]["state"] == "running" => {
                Some(())
            }
            _ => None,
        })
        .await;
    up.unwrap_or_else(|| panic!("the extension never ran:\n{}", node.log_text()));
    ctl
}

/// Asks for one job with these outputs; the node's report of it when it's over.
async fn job(
    core: &mut Mock,
    ctl: &tokio::sync::mpsc::UnboundedSender<Ctl>,
    node: &Node,
    id: i64,
    params: Value,
) -> Value {
    let cmd = json!({"t": "command", "id": id, "kind": "opendesign.make", "params": params, "created_by": "james"});
    ctl.send(Ctl::Send(cmd)).unwrap();
    let path = format!("/v1/node/requests/{id}");
    let end = core
        .call(180.0, |f| f["path"] == path && matches!(f["body"]["status"].as_str(), Some("done" | "failed")))
        .await;
    end.unwrap_or_else(|| panic!("job {id} never ended:\n{}", node.log_text()))
}

/// The publishes core got for a job, in order.
fn publishes(core: &Mock, id: i64) -> Vec<Value> {
    let history = core.history.lock().unwrap();
    history
        .iter()
        .filter(|f| f["path"] == "/v1/node/publish" && f["body"]["post"]["request_id"] == id)
        .map(|f| f["body"].clone())
        .collect()
}

fn roles(body: &Value) -> Vec<&str> {
    body["files"].as_array().unwrap().iter().map(|f| f["role"].as_str().unwrap()).collect()
}

type Blobs = std::sync::Arc<std::sync::Mutex<std::collections::BTreeMap<String, Vec<u8>>>>;

/// The bytes core was sent under a sha256.
fn blob(blobs: &Blobs, sha: &str) -> Vec<u8> {
    blobs.lock().unwrap().get(sha).cloned().unwrap_or_else(|| panic!("core never got {sha}"))
}

/// A picture's size, from the bytes core was sent.
fn size_of(blobs: &Blobs, dir: &Scratch, f: &Value) -> (u64, u64) {
    let sha = f["sha256"].as_str().unwrap();
    let p = dir.path(&format!("got-{sha}"));
    std::fs::write(&p, blob(blobs, sha)).unwrap();
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "stream=width,height", "-of", "json"])
        .arg(&p)
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    (v["streams"][0]["width"].as_u64().unwrap(), v["streams"][0]["height"].as_u64().unwrap())
}

#[tokio::test]
async fn extensions_outputs_get_the_python_nodes_builds() {
    if which("ffmpeg").is_none() || which("ffprobe").is_none() {
        eprintln!("no ffmpeg here: skipped");
        return;
    }
    let dir = Scratch::new("media");
    let made = make(&dir);
    setup(&dir, &made.dailies, &made.dailies);
    let opts = Opts::default();
    let blobs = opts.blobs.clone();
    let mut core = Mock::start(opts).await;
    let node = start(&dir, &core, None);
    let ctl = running(&mut core, &node).await;
    let meta = json!({"file": "hello-card", "project": "hello-card", "revised": false, "publish_as": "index.html"});
    let jobs: Vec<(i64, Vec<Value>, Value)> = vec![
        (601, vec![json!({"path": made.video, "kind": "video"})], json!({})),
        (602, vec![json!({"path": made.image, "kind": "image", "meta": {"file": "brief.md"}})], json!({})),
        (
            603,
            vec![
                json!({"path": made.frames, "kind": "sequence", "meta": {"first_file": "Set-0001.png", "file": "scene.blend"}}),
            ],
            json!({}),
        ),
        (
            604,
            vec![
                json!({"path": made.page, "kind": "page", "meta": meta}),
                json!({"path": made.still, "kind": "image", "role": "poster", "meta": meta}),
            ],
            json!({"project": "hello-card", "seconds": 600, "revised": false}),
        ),
        (
            605,
            vec![
                json!({"path": made.model, "kind": "model"}),
                json!({"path": made.model_poster, "kind": "image", "role": "poster"}),
            ],
            json!({}),
        ),
        // a kind the Python node didn't publish (the SDK template's): the file as it is
        (606, vec![json!({"path": made.text, "kind": "text"})], json!({"text": "Hello, James!"})),
    ];
    let mut got = Vec::new();
    for (id, outputs, result) in &jobs {
        let end = job(&mut core, &ctl, &node, *id, json!({"outputs": outputs, "result": result})).await;
        assert_eq!(end["body"]["status"], "done", "{end}\n{}", node.log_text());
        // the job's result is core's answer to the publish, as on the Python node
        assert_eq!(end["body"]["result"]["asset_id"], 41, "{end}");
        let mut p = publishes(&core, *id);
        assert_eq!(p.len(), 1, "{p:?}");
        let p = p.remove(0);
        // every file went up, and core has its bytes under the sha256 it was told
        for f in p["files"].as_array().unwrap() {
            let sha = f["sha256"].as_str().unwrap();
            let bytes = blob(&blobs, sha);
            assert_eq!(bytes.len() as u64, f["size"].as_u64().unwrap(), "{f}");
            assert!(f.get("file").is_none(), "a local path went to core: {f}");
        }
        got.push(p);
    }

    // a video in the dailies: its proxy, poster and thumb, placed as the dailies place it
    let v = &got[0];
    assert_eq!(roles(v), ["video", "poster", "thumb"]);
    assert_eq!(v["asset"], json!({"path": "ep1/clip.mov", "title": "clip.mov", "kind": "video"}));
    assert_eq!(v["project"], json!({"slug": "ep1", "name": "ep1"}));
    assert_eq!((v["files"][0]["name"].as_str(), v["files"][0]["mime"].as_str()), (Some("clip.mp4"), Some("video/mp4")));
    assert_eq!((v["files"][0]["width"].as_u64(), v["files"][0]["height"].as_u64()), (Some(640), Some(360)));
    assert!((v["files"][0]["duration"].as_f64().unwrap() - 2.0).abs() < 0.2, "{v}");
    assert_eq!(size_of(&blobs, &dir, &v["files"][1]), (640, 360));
    assert_eq!(size_of(&blobs, &dir, &v["files"][2]), (640, 360));
    assert_eq!(v["meta"]["container"], "mov");
    assert_eq!(v["meta"]["audio"], true);
    assert!(v["meta"]["proxy"].as_str().unwrap().starts_with("hevc 1080p"), "{v}");
    assert_eq!(v["by"], "james");
    assert_eq!(v["source"], json!({"host": "testnode", "request": 601}));
    assert_eq!(v["post"], json!({"request_id": 601}));

    // an image: itself (small enough to go as it is) and a thumb, under the extension's project
    let i = &got[1];
    assert_eq!(roles(i), ["image", "thumb"]);
    assert_eq!(i["asset"], json!({"path": "opendesign/brief/board.png", "title": "board.png", "kind": "image"}));
    assert_eq!(i["project"], json!({"slug": "opendesign", "name": "Opendesign"}));
    assert_eq!(size_of(&blobs, &dir, &i["files"][1]), (640, 480));
    assert_eq!(i["meta"]["file"], "brief.md"); // the extension's meta, beside the build's
    assert_eq!(i["meta"]["width"], 1000);

    // ten frames: one video, a poster and thumb from the middle one
    let s = &got[2];
    assert_eq!(roles(s), ["video", "poster", "thumb"]);
    assert_eq!(s["asset"]["path"], "opendesign/scene/Set-####.png");
    assert_eq!(s["asset"]["title"], "scene");
    assert_eq!(s["files"][0]["name"], "Set-.mp4");
    assert_eq!((s["meta"]["frames"].as_u64(), s["meta"]["first_frame"].as_u64()), (Some(10), Some(1)));
    assert_eq!((s["meta"]["last_frame"].as_u64(), s["meta"]["fps"].as_u64()), (Some(10), Some(24)));
    assert_eq!(s["meta"]["sequence"], true);
    assert_eq!(size_of(&blobs, &dir, &s["files"][1]), (320, 180));

    // a page: itself and what it uses, the extension's still as its preview and the still's top as thumb
    let pg = &got[3];
    assert_eq!(roles(pg), ["page", "page_file", "page_file", "preview", "thumb"]);
    assert_eq!(pg["asset"], json!({"path": "opendesign/hello-card/index.html", "title": "Hello card", "kind": "page"}));
    let rels: Vec<&str> = pg["files"].as_array().unwrap().iter().filter_map(|f| f["path"].as_str()).collect();
    assert_eq!(rels, ["hello-card.html", "style.css", "img/logo.png"]);
    assert_eq!(size_of(&blobs, &dir, &pg["files"][3]), (1440, 2000));
    assert_eq!(size_of(&blobs, &dir, &pg["files"][4]), (640, 400));
    assert_eq!(pg["meta"]["publish_as"], "index.html");
    assert!(pg["caption"].as_str().unwrap().starts_with("Designed with Open Design in 10 min"), "{pg}");

    // a model: the USDZ, its poster as preview and thumb
    let m = &got[4];
    assert_eq!(roles(m), ["usdz", "preview", "thumb"]);
    assert_eq!(m["asset"], json!({"path": "opendesign/chair/chair.usdz", "title": "chair.usdz", "kind": "model"}));
    assert_eq!(m["files"][0]["mime"], "model/vnd.usdz+zip");
    assert_eq!(size_of(&blobs, &dir, &m["files"][1]), (800, 600));
    assert_eq!(size_of(&blobs, &dir, &m["files"][2]), (640, 480));

    // text: the file as it is
    let t = &got[5];
    assert_eq!(roles(t), ["file"]);
    assert_eq!(t["asset"], json!({"path": "opendesign/out/greeting.txt", "title": "greeting.txt", "kind": "other"}));
    assert_eq!((t["files"][0]["mime"].as_str(), t["meta"]["format"].as_str()), (Some("text/plain"), Some("txt")));

    // the scratch folders are gone once each is published
    let left: Vec<_> = std::fs::read_dir(dir.path("cache/work")).unwrap().flatten().collect();
    assert!(left.is_empty(), "{left:?}");

    // and what the Python node would have published for the same outputs
    let Some(py) = node_python() else {
        eprintln!("no Python with the Python node's packages: not compared with it");
        return;
    };
    for ((id, outputs, result), rust) in jobs.iter().zip(&got) {
        let spec = json!({
            "outputs": outputs, "result": result, "root": made.dailies, "node": "testnode",
            "work": dir.path(&format!("py-{id}")),
            "req": {"id": id, "kind": "opendesign.make", "created_by": "james"},
        });
        let mut child = Command::new(&py)
            .args(["-c", PYTHON_PUBLISH])
            .env("PYTHONPATH", Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("src"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        use std::io::Write as _;
        child.stdin.take().unwrap().write_all(spec.to_string().as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let python: Vec<Value> = serde_json::from_slice(&out.stdout).unwrap();
        if *id == 606 {
            assert!(python.is_empty(), "the Python node publishes text now: {python:?}");
            continue;
        }
        assert_eq!(python.len(), 1);
        same_as_python(rust, &python[0]);
    }
}

/// Everything but what an encoder makes differently: the bytes of re-encoded files (Pillow's JPEGs
/// and ffmpeg's aren't the same bytes), and a proxy's duration to a frame.
fn same_as_python(rust: &Value, python: &Value) {
    for k in ["project", "asset", "caption", "source", "meta", "by", "post"] {
        assert_eq!(rust[k], python[k], "{k} differs from the Python node's");
    }
    let (r, p) = (rust["files"].as_array().unwrap(), python["files"].as_array().unwrap());
    assert_eq!(r.len(), p.len(), "{r:?}\n{p:?}");
    for (a, b) in r.iter().zip(p) {
        for k in ["role", "name", "path", "mime", "width", "height"] {
            assert_eq!(a[k], b[k], "{k} of {a} differs from the Python node's {b}");
        }
        match (a["duration"].as_f64(), b["duration"].as_f64()) {
            (Some(x), Some(y)) => assert!((x - y).abs() < 0.05, "{a} {b}"),
            (x, y) => assert_eq!(x, y),
        }
        // what goes as it is (the page, what it uses, an image small enough, a USDZ) is the same bytes
        if matches!(a["role"].as_str(), Some("page" | "page_file" | "image" | "usdz")) {
            assert_eq!((&a["sha256"], &a["size"]), (&b["sha256"], &b["size"]), "{a} {b}");
        }
    }
}

#[tokio::test]
async fn without_ffmpeg_a_job_says_why_it_couldnt_publish() {
    if which("ffmpeg").is_none() {
        eprintln!("no ffmpeg here to make the clip: skipped");
        return;
    }
    let dir = Scratch::new("noff");
    let made = make(&dir);
    setup(&dir, &made.dailies, &made.dailies);
    let mut core = Mock::start(Opts::default()).await;
    // a PATH without ffmpeg (the stand-in's Python is named in full)
    let bare = dir.path("bin");
    std::fs::create_dir_all(&bare).unwrap();
    let node = start(&dir, &core, Some(&bare));
    let ctl = running(&mut core, &node).await;
    let end = job(&mut core, &ctl, &node, 701, json!({"outputs": [{"path": made.video, "kind": "video"}]})).await;
    assert_eq!(end["body"]["status"], "failed", "{end}");
    let msg = end["body"]["message"].as_str().unwrap();
    assert!(msg.contains("ffprobe isn't installed") && msg.contains("install ffmpeg"), "{msg}");
    assert!(publishes(&core, 701).is_empty());
}

#[tokio::test]
async fn an_output_outside_the_extensions_folders_isnt_built() {
    let dir = Scratch::new("outside");
    let dailies = dir.path("dailies");
    std::fs::create_dir_all(&dailies).unwrap();
    setup(&dir, &dailies, &dailies);
    let elsewhere = dir.path("elsewhere.png");
    std::fs::write(&elsewhere, b"not for the board").unwrap();
    let mut core = Mock::start(Opts::default()).await;
    let node = start(&dir, &core, None);
    let ctl = running(&mut core, &node).await;
    let end = job(&mut core, &ctl, &node, 801, json!({"outputs": [{"path": elsewhere, "kind": "image"}]})).await;
    assert_eq!(end["body"]["status"], "failed", "{end}");
    assert!(end["body"]["message"].as_str().unwrap().contains("isn't in a folder the extension may publish from"));
    assert!(publishes(&core, 801).is_empty());
}

#[tokio::test]
async fn an_output_in_the_dailies_publishes_as_the_dailies_place_it() {
    // the dailies aren't among the extension's folders, but the node gives it them to write in (a
    // render beside its .blend), so what it makes there is published, placed as the dailies place it
    let dir = Scratch::new("indailies");
    let (dailies, own) = (dir.path("dailies"), dir.path("own"));
    std::fs::create_dir_all(dailies.join("ep2/renders")).unwrap();
    std::fs::create_dir_all(&own).unwrap();
    setup(&dir, &dailies, &own);
    let notes = dailies.join("ep2/renders/notes.txt");
    std::fs::write(&notes, "frame 12 needs another pass\n").unwrap();
    let mut core = Mock::start(Opts::default()).await;
    let node = start(&dir, &core, None);
    let ctl = running(&mut core, &node).await;
    let end = job(&mut core, &ctl, &node, 901, json!({"outputs": [{"path": notes, "kind": "text"}]})).await;
    assert_eq!(end["body"]["status"], "done", "{end}\n{}", node.log_text());
    let p = publishes(&core, 901);
    assert_eq!(p.len(), 1, "{p:?}");
    assert_eq!(p[0]["asset"], json!({"path": "ep2/renders/notes.txt", "title": "notes.txt", "kind": "other"}));
    assert_eq!(p[0]["project"], json!({"slug": "ep2", "name": "ep2"}));
}
