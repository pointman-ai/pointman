//! `pointman add | upgrade | remove | list | agent` (MB-330), the real binary against a stand-in core that
//! answers by route, packages and all. Each run has a scratch home and only fake `uv`, `launchctl`,
//! `systemctl` and `claude` on its PATH, so nothing reaches this machine's node, its services or core.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

mod approver;
use approver::Approver;

const TOKEN: &str = "machine-token";

#[derive(Debug, Clone)]
struct Got {
    method: String,
    path: String,
    auth: String,
    body: Value,
}

#[derive(Clone)]
struct Resp {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

fn answer(status: u16, v: Value) -> Resp {
    Resp { status, headers: vec![("Content-Type".into(), "application/json".into())], body: v.to_string().into_bytes() }
}

fn sha(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

/// Bytes as core serves a package or a build: its hash and version in headers, and its file name.
fn bytes(body: Vec<u8>, version: &str, filename: &str) -> Resp {
    let headers = vec![
        ("X-MB-SHA256".into(), sha(&body)),
        ("X-MB-Version".into(), version.into()),
        ("Content-Disposition".into(), format!("attachment; filename=\"{filename}\"")),
    ];
    Resp { status: 200, headers, body }
}

/// A stand-in core on 127.0.0.1: each request is answered from the routes ("GET /v1/extensions", without
/// the query) as they are when it comes, else 404.
struct Core {
    url: String,
    routes: Arc<Mutex<HashMap<String, Resp>>>,
    got: Arc<Mutex<Vec<Got>>>,
}

impl Core {
    fn start() -> Core {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (routes, got) = (Arc::new(Mutex::new(HashMap::<String, Resp>::new())), Arc::new(Mutex::new(vec![])));
        let (r, seen) = (routes.clone(), got.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut rd = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                if rd.read_line(&mut line).unwrap_or(0) == 0 {
                    continue;
                }
                let mut parts = line.split_whitespace();
                let (method, path) = (parts.next().unwrap().to_string(), parts.next().unwrap().to_string());
                let (mut len, mut auth) = (0usize, String::new());
                loop {
                    let mut h = String::new();
                    rd.read_line(&mut h).unwrap();
                    if h.trim().is_empty() {
                        break;
                    }
                    let (k, v) = h.split_once(':').unwrap();
                    match k.to_ascii_lowercase().as_str() {
                        "content-length" => len = v.trim().parse().unwrap(),
                        "authorization" => auth = v.trim().to_string(),
                        _ => {}
                    }
                }
                let mut buf = vec![0; len];
                rd.read_exact(&mut buf).unwrap();
                let key = format!("{method} {}", path.split('?').next().unwrap());
                seen.lock().unwrap().push(Got {
                    method,
                    path,
                    auth,
                    body: serde_json::from_slice(&buf).unwrap_or(Value::Null),
                });
                let resp = r.lock().unwrap().get(&key).cloned().unwrap_or_else(|| {
                    answer(404, json!({"error": {"code": "not_found", "message": format!("no {key}")}}))
                });
                let mut head = format!(
                    "HTTP/1.1 {} X\r\nContent-Length: {}\r\nConnection: close\r\n",
                    resp.status,
                    resp.body.len()
                );
                for (k, v) in &resp.headers {
                    head += &format!("{k}: {v}\r\n");
                }
                let _ = stream.write_all(format!("{head}\r\n").as_bytes());
                let _ = stream.write_all(&resp.body);
            }
        });
        Core { url, routes, got }
    }

    fn set(&self, key: &str, resp: Resp) {
        self.routes.lock().unwrap().insert(key.to_string(), resp);
    }

    /// What core was asked since the last look: "GET /v1/…" each.
    fn calls(&self) -> Vec<String> {
        self.got.lock().unwrap().drain(..).map(|g| format!("{} {}", g.method, g.path)).collect()
    }

    fn last(&self, method_path: &str) -> Got {
        self.got
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|g| format!("{} {}", g.method, g.path) == method_path)
            .cloned()
            .unwrap()
    }
}

/// A machine of the test's own: agent.toml (node "studio"), the node's state, its allowlist, a home and a
/// PATH with only fakes on it, each of which writes down how it was run.
struct Machine {
    dir: PathBuf,
    /// Its node, approving each card as the person (`james`), when the test has one.
    node: Option<Approver>,
}

impl Machine {
    fn new(_name: &str, core: &Core, person: bool) -> Machine {
        let dir = approver::short_home();
        for d in ["home", "bin", "tmp"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        std::fs::write(
            dir.join("agent.toml"),
            format!(
                "server = \"{}\"\ntoken = \"{TOKEN}\"\nroot = \"~\"\nname = \"studio\"\nextensions_dir = \"{}\"\n",
                core.url,
                dir.join("installed").display()
            ),
        )
        .unwrap();
        let node = person.then(|| Approver::start(&dir.join("home"), &core.url, "james"));
        for fake in ["uv", "launchctl", "systemctl", "claude"] {
            let p = dir.join("bin").join(fake);
            // `launchctl print` only asks whether the Pointman app's node is a job here: no, as launchctl says
            // (113), unless a test puts home/app-node there; it's not one of the calls the tests count
            let ask = if fake == "launchctl" {
                "[ \"$1\" = print ] && { [ -e \"$HOME/app-node\" ]; exit $(( $? ? 113 : 0 )); }\n"
            } else {
                ""
            };
            std::fs::write(&p, format!("#!/bin/sh\n{ask}printf '%s\\n' \"$@\" > \"$HOME/{fake}-args\"\nexit 0\n"))
                .unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        Machine { dir, node }
    }

    fn cards(&self) -> Vec<Value> {
        self.node.as_ref().map(Approver::cards).unwrap_or_default()
    }

    fn pointman(&self, args: &[&str]) -> (i32, String, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_pointman"))
            .args(args)
            .env_clear()
            .env("HOME", self.dir.join("home"))
            .env("PATH", self.dir.join("bin"))
            .env("TMPDIR", self.dir.join("tmp"))
            .env("POINTMAN_AGENT_CONFIG", self.dir.join("agent.toml"))
            .env("POINTMAN_AGENT_STATE", self.dir.join("state"))
            .env("POINTMAN_NODE_ALLOW", self.dir.join("node-allow.toml"))
            // clients only from bin/, never this computer's own Homebrew ones
            .env("POINTMAN_CLIENTS_IN", self.dir.join("bin"))
            .output()
            .unwrap();
        let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        (out.status.code().unwrap_or(-1), text(&out.stdout), text(&out.stderr))
    }

    fn ok(&self, args: &[&str]) -> String {
        let (code, out, err) = self.pointman(args);
        assert_eq!(code, 0, "pointman {args:?}: {out}{err}");
        out
    }

    fn installed(&self, id: &str) -> PathBuf {
        self.dir.join("installed").join(id)
    }

    fn state(&self, file: &str) -> Value {
        std::fs::read_to_string(self.dir.join("state/extensions").join(file))
            .map(|t| serde_json::from_str(&t).unwrap())
            .unwrap_or(Value::Null)
    }

    /// The installed copy of `id`, renamed and relabelled as an older release.
    fn older(&self, id: &str, now: &str, version: &str) {
        let base = self.installed(id);
        let toml = base.join(now).join("extension.toml");
        let text = std::fs::read_to_string(&toml)
            .unwrap()
            .replace(&format!("version = \"{now}\""), &format!("version = \"{version}\""));
        std::fs::write(&toml, text).unwrap();
        std::fs::rename(base.join(now), base.join(version)).unwrap();
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A tar entry's header (ustar), its checksum filled in.
fn header(name: &str, size: usize, mode: u32) -> Vec<u8> {
    let mut h = vec![0u8; 512];
    h[..name.len()].copy_from_slice(name.as_bytes());
    h[100..107].copy_from_slice(format!("{mode:07o}").as_bytes());
    h[124..135].copy_from_slice(format!("{size:011o}").as_bytes());
    h[156] = b'0';
    h[257..263].copy_from_slice(b"ustar\0");
    h[148..156].copy_from_slice(b"        ");
    let sum: u32 = h.iter().map(|b| *b as u32).sum();
    h[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
    h
}

/// An extension's package, as core packs one: its files in a .tar.gz.
fn package(id: &str, name: &str, version: &str, extra: &str) -> Vec<u8> {
    let manifest = format!(
        "[extension]\nid = \"{id}\"\nname = \"{name}\"\nversion = \"{version}\"\npublisher = \"aurelio\"\nsummary = \"x\"\n\n\
         [run]\ncommand = [\"python\", \"-m\", \"pointman_{id}\"]\nruntime = \"python3.12\"\n{extra}"
    );
    let mut tar = vec![];
    for (path, data) in
        [("extension.toml", manifest.as_bytes()), (&format!("pointman_{id}/__main__.py") as &str, b"print(1)\n")]
    {
        tar.extend(header(path, data.len(), 0o644));
        tar.extend(data);
        tar.resize(tar.len().div_ceil(512) * 512, 0);
    }
    tar.extend([0u8; 1024]);
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(&tar).unwrap();
    gz.finish().unwrap()
}

fn serve_package(core: &Core, id: &str, name: &str, version: &str, extra: &str) {
    core.set(
        &format!("GET /v1/extensions/{id}/package"),
        bytes(package(id, name, version, extra), version, "x.tar.gz"),
    );
}

/// Added, an extension with settings has its file at once (MB-383): every key commented out at its default.
#[test]
fn add_writes_its_settings_file() {
    let core = Core::start();
    let m = Machine::new("addcfg", &core, false);
    core.set("GET /v1/extensions", answer(200, json!([{"id": "demo", "version": "0.2.0"}])));
    serve_package(
        &core,
        "demo",
        "Demo",
        "0.2.0",
        "[settings]\ntype = \"object\"\n[settings.properties.count]\ntype = \"integer\"\ndefault = 3\n",
    );
    let out = m.ok(&["add", "demo", "--nodes", "studio"]);
    assert!(out.contains("\nits settings: ~/.config/pointman/extensions/demo/config.toml\n"), "{out}");
    let text = std::fs::read_to_string(m.dir.join("home/.config/pointman/extensions/demo/config.toml")).unwrap();
    assert!(text.contains("# extension demo 0.2.0 ") && text.contains("\n# count = 3\n"), "{text}");
}

#[test]
fn add_list_and_upgrade_from_cores_package() {
    let core = Core::start();
    let m = Machine::new("add", &core, false);
    core.set("GET /v1/extensions", answer(200, json!([{"id": "demo", "version": "0.2.0"}, {"id": "x"}])));
    serve_package(
        &core,
        "demo",
        "Demo",
        "0.2.0",
        "[[credentials]]\nid = \"work\"\ntitle = \"work account\"\nitem = \"demo.work\"\n",
    );

    let out = m.ok(&["add", "demo", "--nodes", "studio"]);
    let dest = m.installed("demo").join("0.2.0");
    let allow = m.dir.join("node-allow.toml");
    assert_eq!(
        out,
        format!(
            "Demo 0.2.0 added on studio, in {}\ndemo is now in extensions in {}\nthe node starts it within 10 s \
             (`pointman nodes` says when it's running)\nIt needs a work account: in the apps, /demo add in any thread \
             (or the alert on Machines).\n",
            dest.display(),
            allow.display()
        )
    );
    assert!(dest.join("pointman_demo/__main__.py").exists());
    let calls = core.calls();
    assert_eq!(calls[0], "GET /v1/extensions");
    assert!(calls[1].starts_with("GET /v1/extensions/demo/package?platform="), "{calls:?}");
    assert!(core.got.lock().unwrap().is_empty());
    assert_eq!(std::fs::read_to_string(&allow).unwrap(), "extensions = [\"demo\"]\n");
    assert_eq!(m.state("enabled.json"), json!({"on": ["demo"], "off": []}));
    assert_eq!(
        m.ok(&["list", "--nodes", "studio"]),
        format!(
            "  {:<14} {:<10} {:<9} {:<12} up to date\n  {:<14} {:<10} {:<9} {:<12} installed by hand\n",
            "demo", "0.2.0", "process", "on", "claude", "?", "client", "yours"
        )
    );

    // an older release installed: list says so, upgrade fetches core's beside it
    m.older("demo", "0.2.0", "0.1.0");
    assert!(m.ok(&["list", "--nodes", "studio"]).contains(" 0.1.0 → 0.2.0\n"));
    assert_eq!(
        m.ok(&["upgrade", "demo"]),
        "demo 0.1.0 → 0.2.0\n  the node starts it within 10 s, and stops the old version once it's running\n"
    );
    let mut have: Vec<String> = std::fs::read_dir(m.installed("demo"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    have.sort();
    assert_eq!(have, ["0.1.0", "0.2.0"]);
    assert_eq!(m.ok(&["upgrade", "demo"]), "demo 0.2.0: up to date\n");

    // a version that didn't start is skipped by the node; upgrade asks for it again
    std::fs::write(m.dir.join("state/extensions/failed.json"), r#"{"demo": {"0.2.0": "exited with code 1"}}"#).unwrap();
    let out = m.ok(&["list", "--nodes", "studio"]);
    assert!(out.contains(" 0.1.0 → 0.2.0\n") && out.contains("0.2.0 didn't start here: exited with code 1"), "{out}");
    let out = m.ok(&["upgrade", "demo"]);
    assert!(out.starts_with("demo 0.1.0 → 0.2.0 (it didn't start here before: exited with code 1; trying it again)\n"));
    assert_eq!(m.state("failed.json"), json!({}));

    let (code, out, _) = m.pointman(&["upgrade", "nope"]);
    assert_eq!((code, out.as_str()), (1, "nope isn't installed here: pointman add nope\n"));

    // not in core's catalogue, and no node here to ask your device: it says so, and nothing is fetched
    core.set("GET /v1/me", answer(200, json!({"workspaces": [{"id": "ws_1"}]})));
    core.set("GET /v1/workspaces/ws_1/extensions", answer(200, json!([])));
    let (code, _, err) = m.pointman(&["add", "rota", "--nodes", "studio"]);
    assert_eq!(code, 1);
    assert!(err.contains("`pointman add rota` acts as you: this machine's node asks your device first"), "{err}");
    assert!(!m.installed("rota").exists());

    // a package that doesn't match its hash is refused, and nothing is left of it
    let mut bad = bytes(package("demo", "Demo", "0.3.0", ""), "0.3.0", "x");
    bad.headers[0].1 = "0".repeat(64);
    core.set("GET /v1/extensions/demo/package", bad);
    let (code, _, err) = m.pointman(&["add", "demo@latest", "--nodes", "studio"]);
    assert_eq!((code, err.as_str()), (1, "pointman add: the package doesn't match its hash; not installed\n"));
    assert!(!m.installed("demo").join("0.3.0").exists() && !m.installed("demo").join(".0.3.0.partial").exists());

    let (code, _, err) = m.pointman(&["add", "Demo", "--nodes", "studio"]);
    assert_eq!(code, 1);
    assert!(err.starts_with("'Demo' isn't an extension's name (rota)"), "{err}");
}

#[test]
fn add_keeps_to_versions_as_uv_does() {
    let core = Core::start();
    let m = Machine::new("versions", &core, true);
    core.set("GET /v1/extensions", answer(200, json!([])));
    core.set("GET /v1/me", answer(200, json!({"workspaces": [{"id": "ws_1"}]})));
    core.set("GET /v1/workspaces/ws_1/extensions", answer(200, json!([])));
    core.set(
        "POST /v1/workspaces/ws_1/extensions",
        answer(
            201,
            json!({"id": "rota", "name": "Rota", "version": "0.6.0", "source": {"repo": "pointman-ai/pointman-rota"}}),
        ),
    );
    core.set("GET /v1/extensions/rota/versions", answer(200, json!({"versions": ["0.6.0"]})));
    serve_package(&core, "rota", "Rota", "0.6.0", "");

    let (code, out, err) = m.pointman(&["add", "rota==0.6.0", "--nodes", "studio"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.starts_with(
        "Rota 0.6.0 is in the workspace's catalogue, from pointman-ai/pointman-rota\nRota 0.6.0 added on studio"
    ));
    assert!(out.ends_with(
        "Kept to rota==0.6.0: pointman upgrade moves it within that, pointman add rota@latest lets it go\n"
    ));
    // the card: the command, and every route it may take, following jobs among them
    let card = &m.cards()[0];
    assert_eq!(card["command"], "pointman add rota==0.6.0 --nodes studio");
    assert_eq!(card["summary"], "Add rota==0.6.0 to studio");
    let routes: Vec<String> = card["routes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| format!("{} {}", r["method"].as_str().unwrap(), r["path"].as_str().unwrap()))
        .collect();
    assert_eq!(
        routes,
        [
            "POST /v1/workspaces/ws_1/extensions",
            "POST /v1/workspaces/ws_1/extensions/{ext}/sign-in",
            "POST /v1/workspaces/ws_1/extensions/{ext}/install",
            "GET /v1/workspaces/ws_1/jobs",
            "GET /v1/workspaces/ws_1/jobs/{job}"
        ]
    );
    assert_eq!((card["limit"].as_u64(), card["calls"].as_array().unwrap().len()), (Some(100), 1));
    let added = core.last("POST /v1/workspaces/ws_1/extensions");
    assert_eq!((added.auth.as_str(), &added.body), ("Bearer james", &json!({"repo": "rota", "tag": "v0.6.0"})));
    assert!(core.calls().iter().any(|c| c.ends_with("&version=0.6.0")));
    assert_eq!(m.state("requirements.json"), json!({"rota": "==0.6.0"}));

    core.set("GET /v1/extensions", answer(200, json!([{"id": "rota", "version": "0.7.0"}])));
    core.set("GET /v1/extensions/rota/versions", answer(200, json!({"versions": ["0.7.0", "0.6.0"]})));
    assert_eq!(m.ok(&["upgrade", "rota"]), "rota 0.6.0: up to date (kept to ==0.6.0)\n");
    let (code, _, err) = m.pointman(&["upgrade", "rota>=0.7"]);
    assert_eq!(code, 1);
    assert_eq!(
        err,
        "pointman upgrade takes names. A range is set with add, as uv tool install does: pointman add rota>=0.7\n"
    );

    let out = m.ok(&["add", "rota", "--nodes", "studio"]); // added again with no range: it keeps the one it had
    assert!(core.calls().iter().any(|c| c.ends_with("&version=0.6.0")), "{out}");
    assert_eq!(m.state("requirements.json"), json!({"rota": "==0.6.0"}));
    serve_package(&core, "rota", "Rota", "0.7.0", "");
    let out = m.ok(&["add", "rota@latest", "--nodes", "studio"]); // lets it go: core's newest
    assert!(out.contains("Rota 0.7.0 added on studio") && !out.contains("Kept to"), "{out}");
    assert_eq!(m.state("requirements.json"), json!({}));
    let (code, _, err) = m.pointman(&["add", "rota>=0.5,<0.6", "--nodes", "studio"]);
    assert_eq!((code, err.as_str()), (1, "pointman add: core has no rota >=0.5,<0.6: it has 0.7.0, 0.6.0\n"));
    assert_eq!(m.state("requirements.json"), json!({}));

    assert_eq!(
        m.ok(&["remove", "rota", "--nodes", "studio"]),
        "rota is off and no longer allowed on studio: the node stops it within 10 s\n"
    );
    assert_eq!(m.state("enabled.json"), json!({"on": [], "off": ["rota"]}));
    assert_eq!(std::fs::read_to_string(m.dir.join("node-allow.toml")).unwrap(), "extensions = []\n");
    assert_eq!(m.ok(&["remove", "rota", "--nodes", "studio"]), "rota isn't on studio's node\n");
}

#[test]
fn add_goes_where_the_extension_runs() {
    let core = Core::start();
    let m = Machine::new("where", &core, true);
    core.set("GET /v1/extensions", answer(200, json!([{"id": "rota", "version": "0.6.0"}])));
    core.set("GET /v1/me", answer(200, json!({"workspaces": [{"id": "ws_1"}]})));
    core.set(
        "GET /v1/workspaces/ws_1/extensions",
        answer(
            200,
            json!([{"id": "github", "name": "GitHub", "runs_in": "core", "state": "needs_sign_in", "nodes": []},
                   {"id": "rota", "name": "Rota", "runs_in": "node", "nodes": [{"machine": "mac"}]},
                   {"id": "other", "name": "Other", "runs_in": "node", "nodes": [{"machine": "studio"}]}]),
        ),
    );
    core.set(
        "POST /v1/workspaces/ws_1/extensions/github/sign-in",
        answer(201, json!({"url": "https://github.com/login/x"})),
    );
    // runs in core: no node, and --nodes is ignored
    assert_eq!(
        m.ok(&["add", "github", "--nodes", "studio"]),
        "GitHub runs in core, for the whole workspace. Sign it in: https://github.com/login/x\n"
    );
    // each node named gets a job, followed to its own line (James, thread 6914 [9855])
    core.set(
        "GET /v1/workspaces/ws_1/nodes",
        answer(
            200,
            json!([{"name": "studio", "machine": "studio", "online": true},
                   {"name": "mac", "machine": "mac", "online": true},
                   {"name": "nixos", "machine": "nixos", "online": false}]),
        ),
    );
    let jobs = |js: Value| answer(202, json!({"extension": "rota", "jobs": js}));
    // no job open as each round looks: each that's left the open ones is asked after once
    core.set("GET /v1/workspaces/ws_1/jobs", answer(200, json!({"items": [], "next": null})));
    core.set("POST /v1/workspaces/ws_1/extensions/rota/install", jobs(json!([{"machine": "mac", "job": "job_7"}])));
    core.set(
        "GET /v1/workspaces/ws_1/jobs/job_7",
        answer(200, json!({"status": "done", "message": "Rota 0.6.0 is running on mac"})),
    );
    assert_eq!(m.ok(&["add", "rota==0.6.0", "--nodes", "mac"]), "mac: Rota 0.6.0 is running on mac\n");
    assert_eq!(
        core.last("POST /v1/workspaces/ws_1/extensions/rota/install").body,
        json!({"nodes": ["mac"], "want": "==0.6.0"})
    );
    // one offline and one core doesn't know say so; the rest go on, and it exits 1
    let (code, out, _) = m.pointman(&["add", "rota==0.6.0", "--nodes", "mac,nixos,laptop"]);
    assert_eq!(code, 1);
    assert_eq!(
        out,
        "nixos: offline, so nothing was sent\nlaptop: core knows no node called that (pointman status --nodes all)\n\
         mac: Rota 0.6.0 is running on mac\n"
    );
    // a node whose own allowlist doesn't name it
    core.set(
        "GET /v1/workspaces/ws_1/jobs/job_7",
        answer(200, json!({"status": "failed", "message": "not allowed on this machine: add rota to extensions in node-allow.toml"})),
    );
    let (code, out, _) = m.pointman(&["add", "rota", "--nodes", "mac"]);
    assert_eq!(
        (code, out.as_str()),
        (1, "mac: adding rota failed: not allowed on this machine: add rota to extensions in node-allow.toml\n")
    );
    let (code, _, err) = m.pointman(&["add", "rota", "--nodes", "all,mac"]);
    assert_eq!((code, err.as_str()), (1, "pointman add: --nodes all is every node: give it on its own\n"));

    // every node, the default (thread 10562 [10776]): this one here, the others by core's jobs (this one's left to
    // what was done here); one that's offline gets nothing now, and isn't a failure
    serve_package(&core, "rota", "Rota", "0.6.0", "");
    core.set("GET /v1/extensions/rota/versions", answer(200, json!({"versions": ["0.6.0"]})));
    core.set(
        "POST /v1/workspaces/ws_1/extensions/rota/install",
        jobs(json!([{"machine": "studio", "job": "job_6"}, {"machine": "mac", "job": "job_7"}])),
    );
    core.set(
        "GET /v1/workspaces/ws_1/jobs/job_7",
        answer(200, json!({"status": "done", "message": "Rota 0.6.0 is running on mac"})),
    );
    let (code, out, err) = m.pointman(&["add", "rota==0.6.0"]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.starts_with("nixos: offline, so nothing was sent\nRota 0.6.0 added on studio"), "{out}");
    assert!(out.ends_with("mac: Rota 0.6.0 is running on mac\n"), "{out}");
    assert_eq!(
        core.last("POST /v1/workspaces/ws_1/extensions/rota/install").body,
        json!({"nodes": "all", "want": "==0.6.0"})
    );
    assert!(!core.calls().iter().any(|c| c == "GET /v1/workspaces/ws_1/jobs/job_6"), "this node's: done here");

    core.set(
        "POST /v1/workspaces/ws_1/extensions/rota/uninstall",
        answer(202, json!({"extension": "rota", "jobs": [{"machine": "studio", "job": "job_9"}, {"machine": "mac", "job": "job_8"}]})),
    );
    core.set(
        "GET /v1/workspaces/ws_1/jobs/job_8",
        answer(200, json!({"status": "done", "message": "rota is off on mac"})),
    );
    let (code, out, _) = m.pointman(&["remove", "rota"]);
    assert_eq!(code, 0);
    assert_eq!(
        out,
        "nixos: offline, so nothing was sent\nrota is off and no longer allowed on studio: the node stops it within 10 \
         s\nmac: rota is off on mac\n"
    );
    assert_eq!(core.last("POST /v1/workspaces/ws_1/extensions/rota/uninstall").body, json!({"nodes": "all"}));

    core.set(
        "GET /v1/workspaces/ws_1/health",
        answer(200, json!([{"machine": "mac", "parts": [{"id": "node", "needs": ["update"], "version": "aaaaaaaaa", "latest": "bbbbbbbbb"}]}])),
    );
    core.set("POST /v1/workspaces/ws_1/health/fix", answer(201, json!([{"job": "job_10"}])));
    core.set("POST /v1/workspaces/ws_1/extensions/rota/install", jobs(json!([{"machine": "mac", "job": "job_7"}])));
    core.set(
        "GET /v1/workspaces/ws_1/jobs/job_7",
        answer(200, json!({"status": "done", "message": "Rota 0.7.0 is running on mac"})),
    );
    core.set(
        "GET /v1/workspaces/ws_1/jobs/job_10",
        answer(200, json!({"status": "done", "message": "node bbbbbbb installed"})),
    );
    assert_eq!(
        m.ok(&["upgrade", "--nodes", "mac"]),
        "mac: Rota 0.7.0 is running on mac\nmac: node bbbbbbb installed\n"
    );
    assert_eq!(core.last("POST /v1/workspaces/ws_1/extensions/rota/install").body, json!({"nodes": ["mac"]}));
    assert_eq!(
        core.last("POST /v1/workspaces/ws_1/health/fix").body,
        json!({"items": [{"machine": "mac", "part": "node", "action": "update", "force": false}]})
    );
    assert!(core.calls().iter().any(|c| c == "GET /v1/workspaces/ws_1/health?machine=mac"));

    // a job still open is followed by the round's one look at the open jobs, never asked after by itself
    core.set(
        "GET /v1/workspaces/ws_1/jobs",
        answer(200, json!({"items": [{"id": "job_7", "status": "done", "message": "said in the open ones"}]})),
    );
    assert_eq!(m.ok(&["add", "rota==0.6.0", "--nodes", "mac"]), "mac: said in the open ones\n");
    let calls = core.calls();
    assert!(calls.contains(&"GET /v1/workspaces/ws_1/jobs?status=open&limit=200".to_string()), "{calls:?}");
    assert!(!calls.iter().any(|c| c.starts_with("GET /v1/workspaces/ws_1/jobs/")), "{calls:?}");
    // each command its own card: github's sign-in, then each add, remove and upgrade
    let cards = m.cards();
    assert_eq!(cards[0]["summary"], "Add github to studio");
    assert!(cards.iter().any(|c| c["summary"] == "Remove rota from every node"), "{cards:?}");
    assert!(cards.iter().any(|c| c["summary"] == "Upgrade its extensions and the node on mac"), "{cards:?}");
    assert!(cards.iter().all(|c| c["calls"].as_array().unwrap().len() as u64 <= c["limit"].as_u64().unwrap()));
}

#[test]
fn lists_the_workspace_and_other_nodes() {
    let core = Core::start();
    let m = Machine::new("lists", &core, true);
    core.set("GET /v1/me", answer(200, json!({"workspaces": [{"id": "ws_1"}]})));
    core.set(
        "GET /v1/workspaces/ws_1/extensions",
        answer(
            200,
            json!([{"id": "blender", "name": "Blender", "runs_in": "node", "state": "ready",
                    "nodes": [{"machine": "laptop", "node": "laptop", "version": "0.1.0", "state": "running"}]},
                   {"id": "github", "name": "GitHub", "runs_in": "core", "state": "needs sign-in", "nodes": []}]),
        ),
    );
    let every = m.ok(&["list"]);
    assert!(
        every.contains(&format!("{:<20} {:<10} ready", "Blender", "node"))
            && every.contains("on laptop: running (0.1.0)")
    );
    core.set(
        "GET /v1/workspaces/ws_1/nodes",
        answer(
            200,
            json!([{"name": "studio", "machine": "studio", "online": true},
                   {"name": "laptop", "machine": "laptop", "online": false}]),
        ),
    );
    assert_eq!(
        m.ok(&["list", "--nodes", "laptop"]).split_whitespace().collect::<Vec<_>>(),
        ["laptop:", "offline;", "as", "it", "last", "reported", "blender", "0.1.0", "running"]
    );
    assert_eq!(
        m.ok(&["list", "--nodes", "mac"]),
        "mac: core knows no node called that (pointman status --nodes all)\n"
    );
    // all, said or not, is the catalogue with the nodes running each
    assert_eq!(m.ok(&["list", "--nodes", "all"]), every);
    assert_eq!(
        m.ok(&["list", "--nodes", "studio,laptop"]).split_whitespace().collect::<Vec<_>>(),
        [
            "studio:",
            "claude",
            "?",
            "client",
            "yours",
            "installed",
            "by",
            "hand",
            "laptop:",
            "offline;",
            "as",
            "it",
            "last",
            "reported",
            "blender",
            "0.1.0",
            "running"
        ]
    );
    assert!(core.got.lock().unwrap().iter().all(|g| g.auth == format!("Bearer {TOKEN}"))); // the node's own token
                                                                                           // nothing added, but this machine's claude (bin/claude, yours) is a client agents run on
    assert_eq!(
        m.ok(&["list", "--nodes", "studio"]),
        format!("  {:<14} {:<10} {:<9} {:<12} installed by hand\n", "claude", "?", "client", "yours")
    );
}

#[test]
fn upgrade_does_extensions_then_the_node() {
    let core = Core::start();
    let m = Machine::new("node", &core, false);
    let platform = format!("{}-{}", std::env::consts::ARCH, if cfg!(target_os = "macos") { "macos" } else { "linux" });
    let route = format!("GET /v1/node/binary/{platform}");
    core.set("GET /v1/extensions", answer(200, json!([])));
    core.set(&route, bytes(b"rust build".to_vec(), &"d".repeat(40), "pointman"));
    let args =
        |fake: &str| std::fs::read_to_string(m.dir.join("home").join(format!("{fake}-args"))).unwrap_or_default();
    let none = "No extensions here yet: pointman add <name>\n";

    // core's build goes in, and `pointman` is it from then on; no node service here: nothing to restart
    assert_eq!(m.ok(&["upgrade"]), format!("{none}node → ddddddd\n  `pointman` is the Rust build now\n"));
    let bin = m.dir.join("home/.local/bin");
    let binary = bin.join("pointman-node");
    assert_eq!(std::fs::read(&binary).unwrap(), b"rust build");
    assert_eq!(std::fs::metadata(&binary).unwrap().permissions().mode() & 0o777, 0o755);
    assert_eq!(std::fs::read_link(bin.join("pointman")).unwrap(), Path::new("pointman-node"));
    assert_eq!(args("launchctl") + &args("systemctl"), "");

    // level with core: nothing fetched; something else written over `pointman` goes back, said once
    std::fs::remove_file(bin.join("pointman")).unwrap();
    std::fs::write(bin.join("pointman"), "#!python").unwrap();
    assert_eq!(m.ok(&["upgrade"]), format!("{none}node ddddddd: up to date\n  `pointman` is the Rust build now\n"));
    assert_eq!(m.ok(&["upgrade"]), format!("{none}node ddddddd: up to date\n"));
    // no node running here: no sessions of its to restart, so nothing's said of them, asked to or not
    assert_eq!(m.ok(&["upgrade", "--keep-sessions"]), format!("{none}node ddddddd: up to date\n"));
    assert_eq!(std::fs::read_link(bin.join("pointman")).unwrap(), Path::new("pointman-node"));

    // the node's service restarts when core's build changes
    let service = if cfg!(target_os = "macos") {
        let plist = format!(
            "<?xml version=\"1.0\"?>\n<plist version=\"1.0\"><dict><key>ProgramArguments</key><array>\
             <string>{}</string><string>run</string></array></dict></plist>\n",
            binary.display()
        );
        (m.dir.join("home/Library/LaunchAgents/ai.aurelio.messageboard.node.plist"), plist)
    } else {
        let unit = "[Service]\nExecStart=%h/.local/bin/pointman-node run\n".to_string();
        (m.dir.join("home/.config/systemd/user/pointman-rust-node.service"), unit)
    };
    std::fs::create_dir_all(service.0.parent().unwrap()).unwrap();
    std::fs::write(&service.0, &service.1).unwrap();
    assert_eq!(m.ok(&["upgrade"]), format!("{none}node ddddddd: up to date\n"));
    assert_eq!(args("launchctl") + &args("systemctl"), "");
    core.set(&route, bytes(b"rust build 2".to_vec(), &"f".repeat(40), "pointman"));
    let restarting = "  The node is restarting: it's back in about 10 s, and woken runs carry on.\n";
    assert_eq!(m.ok(&["upgrade"]), format!("{none}node → fffffff\n{restarting}"));
    if cfg!(target_os = "macos") {
        let uid = String::from_utf8(Command::new("/usr/bin/id").arg("-u").output().unwrap().stdout).unwrap();
        assert_eq!(args("launchctl"), format!("kickstart\n-k\ngui/{}/ai.aurelio.messageboard.node\n", uid.trim()));
    } else {
        assert_eq!(args("systemctl"), "--user\nrestart\npointman-rust-node\n");
    }
    assert_eq!(std::fs::read(&binary).unwrap(), b"rust build 2");

    // core has none for this kind of machine: nothing to do
    core.set(&route, answer(404, json!({})));
    assert_eq!(m.ok(&["upgrade"]), format!("{none}node: core has no build of pointman-node for this machine\n"));

    // core says no: the extensions' lines, then why, and it fails
    core.set(&route, answer(502, json!({})));
    let (code, out, _) = m.pointman(&["upgrade"]);
    assert_eq!(code, 1);
    assert!(
        out.ends_with(&format!(
            "node: couldn't ask core which build it has: core didn't say which pointman-node it has for {platform}: \
             502\n"
        )),
        "{out}"
    );
}

/// The Pointman app's node (macos/Node) is the app's own build: upgrade leaves it to the app, and says so.
#[cfg(target_os = "macos")]
#[test]
fn upgrade_leaves_the_apps_node_to_the_app() {
    let core = Core::start();
    let m = Machine::new("node", &core, false);
    core.set("GET /v1/extensions", answer(200, json!([])));
    let route = format!("GET /v1/node/binary/{}-macos", std::env::consts::ARCH);
    core.set(&route, bytes(b"rust build".to_vec(), &"d".repeat(40), "pointman"));
    std::fs::write(m.dir.join("home/app-node"), "").unwrap(); // launchctl print finds its job
    assert_eq!(
        m.ok(&["upgrade"]),
        "No extensions here yet: pointman add <name>\nnode: the Pointman app runs this Mac's node, and it updates with \
         the app\n"
    );
    assert!(!m.dir.join("home/.local/bin/pointman-node").exists());
}
