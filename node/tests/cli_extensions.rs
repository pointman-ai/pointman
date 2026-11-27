//! `pointman add | upgrade | remove | list | agent` (MB-330), the real binary against a stand-in core that
//! answers by route, packages and all. Each run has a scratch home and only fake `uv`, `launchctl`,
//! `systemctl` and `claude` on its PATH, so nothing reaches this machine's node, its services or core.

// Unix only for now: these drive the node through its Unix socket, signals and sh stand-ins (MB-359).
#![cfg(unix)]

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

/// What core answers since the switch (TYPES-12), in protobuf's standard JSON: a reference by its id as `{"id": …}`.
fn id(v: &str) -> Value {
    json!({"id": v})
}

/// A machine as core's answers name one: both halves (TYPES-20).
fn machine(name: &str) -> Value {
    json!({"id": format!("machine_{}", name.len()), "name": name})
}

fn ws() -> Value {
    id("ws_1")
}

/// ListPackages' answer: (id, name, version) each; no name, its id.
fn packages(list: &[(&str, &str, &str)]) -> Resp {
    let one = |(i, name, version): &(&str, &str, &str)| {
        let mut p = json!({"id": i, "version": version});
        if !name.is_empty() {
            p["name"] = json!(name);
        }
        p
    };
    answer(200, json!({"packages": list.iter().map(one).collect::<Vec<_>>()}))
}

/// ListPackageVersions' answer: the approved versions, newest first.
fn approved(versions: &[&str]) -> Resp {
    let v: Vec<Value> = versions.iter().map(|v| json!({"version": v, "state": "STATE_APPROVED"})).collect();
    answer(200, json!({"versions": v}))
}

/// ListNodes' answer: (name, online) each, on the machine of that name.
fn nodes(list: &[(&str, bool)]) -> Resp {
    let one = |(name, online): &(&str, bool)| json!({"name": name, "machine": machine(name), "online": online});
    answer(200, json!({"nodes": list.iter().map(one).collect::<Vec<_>>()}))
}

/// An install's or uninstall's jobs: (machine, job) each.
fn sent(list: &[(&str, &str)]) -> Value {
    list.iter().map(|(m, j)| json!({"machine": machine(m), "job": id(j)})).collect()
}

/// GetJob's answer: a job in `state` (STATE_DONE), saying `message`.
fn job(state: &str, message: &str) -> Resp {
    answer(200, json!({"job": {"id": "job_1", "kind": "extension.install", "state": state, "message": message}}))
}

/// A stand-in core on 127.0.0.1: each request is answered from the routes ("GET /v1/packages", without
/// the query) as they are when it comes, else 404. A route with its caller after it ("POST /v1/… Bearer james")
/// answers that caller only, before the route's own, and one with a field after it ("POST /v1/… +allowUnverified") a
/// body that sets it, before both.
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
                let by = format!("{key} {auth}");
                let body: Value = serde_json::from_slice(&buf).unwrap_or(Value::Null);
                let with: Vec<String> = body
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(_, v)| !v.is_null() && **v != json!(false))
                    .map(|(k, _)| format!("{key} +{k}"))
                    .collect();
                seen.lock().unwrap().push(Got { method, path, auth, body });
                let resp = {
                    let routes = r.lock().unwrap();
                    with.iter().find_map(|w| routes.get(w)).or(routes.get(&by)).or(routes.get(&key)).cloned()
                }
                .unwrap_or_else(|| {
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

/// A machine of the test's own: agent.toml (node "studio"), the node's state, a home and a PATH with only fakes
/// on it, each of which writes down how it was run, and a stand-in for uv's archive.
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
        // uv's archive, as Astral's has it, for the node's own uv (upgrade fetches it, never Astral's here)
        let mut tgz = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
        let body = b"#!/bin/sh\necho uv 0.13.5\n";
        let mut h = tar::Header::new_gnu();
        h.set_size(body.len() as u64);
        h.set_mode(0o755);
        h.set_entry_type(tar::EntryType::Regular);
        tgz.append_data(&mut h, "uv-aarch64-apple-darwin/uv", &body[..]).unwrap();
        std::fs::write(dir.join("uv.tar.gz"), tgz.into_inner().unwrap().finish().unwrap()).unwrap();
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
            // harnesses only from bin/, never this computer's own Homebrew ones
            .env("POINTMAN_HARNESSES_IN", self.dir.join("bin"))
            .env("POINTMAN_UV_FROM", self.uv_from())
            .output()
            .unwrap();
        let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        (out.status.code().unwrap_or(-1), text(&out.stdout), text(&out.stderr))
    }

    /// The stand-in for uv's archive, as `$POINTMAN_UV_FROM` names it: `<url> <sha-256>`.
    fn uv_from(&self) -> String {
        let file = self.dir.join("uv.tar.gz");
        format!("file://{} {:x}", file.display(), Sha256::digest(std::fs::read(&file).unwrap()))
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
    pack(&manifest, id)
}

/// A harness extension's package: a `[harness]` and no `[run]` (AGC-17).
fn harness_package(id: &str, name: &str, version: &str) -> Vec<u8> {
    pack(&harness_manifest(id, name, version), id)
}

/// A harness's extension.toml: its program from npm's @toy/cli.
fn harness_manifest(id: &str, name: &str, version: &str) -> String {
    format!(
        "[extension]\nid = \"{id}\"\nname = \"{name}\"\nversion = \"{version}\"\npublisher = \"aurelio\"\nsummary = \"x\"\n\n\
         [harness]\nbinaries = [\"{id}\"]\nprotocol = \"text\"\nhome_env = \"TOY_HOME\"\napi_keys = [\"TOY_API_KEY\"]\n\
         [harness.install]\nfrom = \"npm\"\npackage = \"@toy/cli\"\n\
         [harness.run]\nargs = [\"-p\", \"{{prompt}}\", \"{{model}}\", \"{{mcp}}\", \"{{instructions}}\"]\n\
         model = [\"--model\", \"{{value}}\"]\n"
    )
}

fn pack(manifest: &str, id: &str) -> Vec<u8> {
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
    core.set("GET /v1/packages", packages(&[("demo", "", "0.2.0")]));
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
    core.set("GET /v1/packages", packages(&[("demo", "", "0.2.0"), ("x", "", "")]));
    serve_package(
        &core,
        "demo",
        "Demo",
        "0.2.0",
        "[[credentials]]\nid = \"work\"\ntitle = \"work account\"\nitem = \"demo.work\"\n",
    );

    let out = m.ok(&["add", "demo", "--nodes", "studio"]);
    let dest = m.installed("demo").join("0.2.0");
    // one line, people-first (James, thread 649 [12177]), and nothing written to any allowlist
    assert_eq!(
        out,
        "Demo 0.2.0 added on studio\nIt needs a work account: in the apps, /demo add in any channel (or the alert on \
         Machines).\n"
    );
    assert!(dest.join("pointman_demo/__main__.py").exists());
    let calls = core.calls();
    assert_eq!(calls[0], "GET /v1/packages");
    assert!(calls[1].starts_with("GET /v1/extensions/demo/package?platform="), "{calls:?}");
    assert!(core.got.lock().unwrap().is_empty());
    assert!(!m.dir.join("node-allow.toml").exists() && !m.dir.join("home/.config/pointman/node-allow.toml").exists());
    assert_eq!(m.state("enabled.json"), json!({"on": ["demo"], "off": []}));
    assert_eq!(
        m.ok(&["list", "--nodes", "studio"]),
        format!(
            "  {:<14} {:<10} {:<9} {:<12} up to date\n  {:<14} {:<10} {:<9} {:<12} installed by hand\n",
            "demo", "0.2.0", "process", "on", "claude", "?", "harness", "yours"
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

    // not in core's catalogue: this machine's node asks core to bring it in, with its own token and no node here
    // to ask your device (James, thread 649 [12177]); core can't, and says so, and nothing is fetched
    core.set("GET /v1/me", answer(200, json!({"me": {"workspaces": [{"id": "ws_1"}]}})));
    core.set("GET /v1/workspaces/ws_1/extensions", answer(200, json!({})));
    let (code, _, err) = m.pointman(&["add", "rota", "--nodes", "studio"]);
    assert_eq!((code, err.as_str()), (1, "server: no POST /v1/workspaces/ws_1/extensions\n"));
    assert_eq!(core.last("POST /v1/workspaces/ws_1/extensions").auth, format!("Bearer {TOKEN}"));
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

/// A community publisher's extension (docs/dev/marketplace.md, "Installing from it"): core refuses this node's add
/// with 409 `unverified_publisher`, so the command says the marketplace's warning and stops, unless `--unverified`
/// was given: then it adds it again with `allow_unverified`, as this node, with no card. Agents add official and
/// verified ones on their own, and others when a person asked (James, thread 21796 [21888], EXT-88).
#[test]
fn a_community_publishers_extension_is_added_with_unverified() {
    let core = Core::start();
    let m = Machine::new("unverified", &core, true);
    core.set("GET /v1/me", answer(200, json!({"me": {"workspaces": [{"id": "ws_1"}]}})));
    core.set("GET /v1/packages", packages(&[("notes", "", "0.1.0")]));
    let refused = json!({"error": {"code": "unverified_publisher", "message": "someone/pointman-notes is from someone, \
        an unverified publisher", "publisher": "someone", "repo": "someone/pointman-notes", "tier": "community"}});
    let notes = json!({"extension": {"id": "notes", "name": "Notes", "version": "0.1.0",
                                     "source": {"repo": "someone/pointman-notes"}}});
    // as this node: refused without allowUnverified, added with it
    core.set("POST /v1/workspaces/ws_1/extensions", answer(409, refused.clone()));
    core.set("POST /v1/workspaces/ws_1/extensions +allowUnverified", answer(201, notes));
    serve_package(&core, "notes", "Notes", "0.1.0", "");

    let warning = "someone/pointman-notes is from someone, an unverified publisher: Pointman hasn't checked who they \
                   are or reviewed their extensions. It runs on your machines with what its extension.toml asks for. \
                   Add it only if you trust someone.";
    // without --unverified: the warning, and nothing added
    let (code, out, err) = m.pointman(&["add", "someone/pointman-notes", "--nodes", "studio"]);
    assert_eq!((code, out.as_str()), (1, ""), "{err}");
    assert_eq!(
        err,
        format!(
            "{warning}\nNot added: pointman add someone/pointman-notes --unverified adds it, once a person has asked \
             for that extension\n"
        )
    );
    assert_eq!(core.calls(), ["GET /v1/me", "POST /v1/workspaces/ws_1/extensions"]);
    assert!(!m.installed("notes").exists());

    // with it: added, with no card
    let (code, out, err) = m.pointman(&["add", "someone/pointman-notes", "--nodes", "studio", "--unverified"]);
    assert_eq!((code, out.as_str()), (0, "Notes 0.1.0 added on studio\n"), "{err}");
    assert_eq!(err, format!("{warning}\n"));
    assert!(m.cards().is_empty(), "no card: {:?}", m.cards());
    let posts: Vec<Got> =
        core.got.lock().unwrap().iter().filter(|g| g.path == "/v1/workspaces/ws_1/extensions").cloned().collect();
    let asked: Vec<(&str, &Value)> = posts.iter().rev().take(2).rev().map(|g| (g.auth.as_str(), &g.body)).collect();
    let node = format!("Bearer {TOKEN}");
    assert_eq!(
        asked,
        [
            (node.as_str(), &json!({"workspace": ws(), "repo": "someone/pointman-notes"})),
            (node.as_str(), &json!({"workspace": ws(), "repo": "someone/pointman-notes", "allowUnverified": true})),
        ]
    );
    assert!(m.installed("notes").join("0.1.0").exists());

    // core refusing it even so (a blocked repo): said as core says it, and nothing is installed
    let m = Machine::new("blocked", &core, true);
    core.set("POST /v1/workspaces/ws_1/extensions +allowUnverified", answer(409, refused));
    let (code, out, err) = m.pointman(&["add", "someone/pointman-notes", "--nodes", "studio", "--unverified"]);
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(err.starts_with("someone/pointman-notes is from someone, an unverified publisher"), "{err}");
    assert!(!m.installed("notes").exists());

    // any other refusal is said as core says it, with no card
    core.set(
        "POST /v1/workspaces/ws_1/extensions",
        answer(
            403,
            json!({"error": {"code": "forbidden", "message": "core serves no extensions from spammer's \
                 repos (MB_EXTENSION_OWNERS)"}}),
        ),
    );
    let (code, _, err) = m.pointman(&["add", "spammer/pointman-spam", "--nodes", "studio"]);
    assert_eq!(
        (code, err.as_str()),
        (1, "server: core serves no extensions from spammer's repos (MB_EXTENSION_OWNERS)\n")
    );
    assert!(m.cards().is_empty());
}

#[test]
fn add_keeps_to_versions_as_uv_does() {
    let core = Core::start();
    let m = Machine::new("versions", &core, false);
    core.set("GET /v1/packages", answer(200, json!({})));
    core.set("GET /v1/me", answer(200, json!({"me": {"workspaces": [{"id": "ws_1"}]}})));
    core.set("GET /v1/workspaces/ws_1/extensions", answer(200, json!({})));
    core.set(
        "POST /v1/workspaces/ws_1/extensions",
        answer(
            201,
            json!({"extension": {"id": "rota", "name": "Rota", "version": "0.6.0",
                                 "source": {"repo": "pointman-ai/pointman-rota"}}}),
        ),
    );
    core.set("GET /v1/packages/rota/versions", approved(&["0.6.0"]));
    serve_package(&core, "rota", "Rota", "0.6.0", "");

    let (code, out, err) = m.pointman(&["add", "rota==0.6.0", "--nodes", "studio"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out,
        "Rota 0.6.0 added on studio\nKept to rota==0.6.0: pointman upgrade moves it within that, pointman add \
         rota@latest lets it go\n"
    );
    // no card to approve: this machine's node brings it into the catalogue (James, thread 649 [12177])
    let added = core.last("POST /v1/workspaces/ws_1/extensions");
    let node = format!("Bearer {TOKEN}");
    assert_eq!((&added.auth, &added.body), (&node, &json!({"workspace": ws(), "repo": "rota", "tag": "v0.6.0"})));
    assert!(core.calls().iter().any(|c| c.ends_with("&version=0.6.0")));
    assert_eq!(m.state("requirements.json"), json!({"rota": "==0.6.0"}));

    core.set("GET /v1/packages", packages(&[("rota", "", "0.7.0")]));
    core.set("GET /v1/packages/rota/versions", approved(&["0.7.0", "0.6.0"]));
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
        "rota is off on studio: the node stops it within 10 s\n"
    );
    assert_eq!(m.state("enabled.json"), json!({"on": [], "off": ["rota"]}));
    assert!(!m.dir.join("home/.config/pointman/node-allow.toml").exists());
    assert_eq!(m.ok(&["remove", "rota", "--nodes", "studio"]), "rota isn't on studio's node\n");
}

/// A profile's newer release that asks for more waits for an OK (AP6, MB-404; thread 7431 [13456], [13468]): core's
/// versions answer has it in `pending`, and `pointman list` says what it asks for. `pointman upgrade` approves it as
/// this node and moves to it, saying what it asked for, with nothing to approve on anyone's device (James, thread 21796
/// [21894], EXT-88); a range that leaves it out never approves or says it.
#[test]
fn a_held_profile_upgrade_is_approved_by_the_upgrade() {
    let core = Core::start();
    let m = Machine::new("held", &core, false);
    let root = m.installed("loupe").join("0.3.0");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join("extension.toml"),
        "[extension]\nid = \"loupe\"\nname = \"Loupe\"\nversion = \"0.3.0\"\npublisher = \"pointman-ai\"\n\
         summary = \"A designer.\"\n\n[agent]\nharnesses = [\"claude\"]\ndescription = \"Designs things.\"\n",
    )
    .unwrap();
    std::fs::write(root.join("AGENT.md"), "# Loupe\n").unwrap();
    core.set("GET /v1/me", answer(200, json!({"me": {"workspaces": [{"id": "ws_1"}]}})));
    core.set("GET /v1/packages", packages(&[("loupe", "", "0.3.0")]));
    let versions = json!([{"version": "0.4.0", "state": "STATE_PENDING",
                           "added": {"dependencies": ["penpot"], "rules": ["Bash(npm:*)"]}},
                          {"version": "0.3.0", "state": "STATE_APPROVED"}]);
    core.set("GET /v1/packages/loupe/versions", answer(200, json!({"versions": versions})));
    let approve = "POST /v1/workspaces/ws_1/extensions/loupe:approve";
    let asks = "it asks for penpot (dependency), Bash(npm:*) (rule)";

    // listed as waiting
    assert_eq!(
        m.ok(&["list", "--nodes", "studio"]).lines().take(2).collect::<Vec<_>>(),
        [
            format!("  {:<14} {:<10} {:<9} {:<12} up to date", "loupe", "0.3.0", "agent", "on"),
            format!("  {:<14} 0.4.0 waits for approval: {asks}", ""),
        ]
    );
    // asked for by its version: none approved is in that range, so that's said, and core isn't asked to bring it in
    let (code, _, err) = m.pointman(&["add", "loupe==0.4.0", "--nodes", "studio"]);
    assert_eq!((code, err.as_str()), (1, format!("loupe 0.4.0 waits for approval: {asks}\n").as_str()));
    assert!(!core.calls().iter().any(|c| c.starts_with("POST ") || c.contains("/package?")));

    // kept to a range without it: neither approved nor said
    std::fs::create_dir_all(m.dir.join("state/extensions")).unwrap();
    std::fs::write(m.dir.join("state/extensions/requirements.json"), r#"{"loupe": ">=0.3,<0.4"}"#).unwrap();
    assert_eq!(m.ok(&["upgrade", "loupe"]), "loupe 0.3.0: up to date (kept to >=0.3,<0.4)\n");
    assert!(!core.calls().iter().any(|c| c.starts_with("POST ")));
    std::fs::write(m.dir.join("state/extensions/requirements.json"), "{}").unwrap();

    // a core that won't take this node's approval: said, it stays where it is, and the command exits 1
    let refused = json!({"error": {"code": "forbidden", "message": "only owners and admins approve a version"}});
    core.set(approve, answer(403, refused));
    let (code, out, _) = m.pointman(&["upgrade", "loupe"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.starts_with(&format!("loupe 0.4.0 waits for approval: {asks}: not approved: ")), "{out}");
    assert!(out.contains("loupe 0.3.0: up to date"), "{out}");
    assert!(!core.calls().iter().any(|c| c.contains("/extensions/loupe/package")), "nothing fetched");

    // approved as this node, then upgraded to it
    core.set(approve, answer(200, json!({"extension": id("loupe"), "version": "0.4.0", "was": "pending"})));
    serve_package(&core, "loupe", "Loupe", "0.4.0", "");
    let out = m.ok(&["upgrade", "loupe"]);
    assert!(out.starts_with("loupe 0.3.0 → 0.4.0\n"), "{out}");
    assert!(out.ends_with(&format!("  approved 0.4.0: {asks}\n")), "{out}");
    let asked = core.last(approve);
    assert_eq!(
        (asked.auth.as_str(), asked.body),
        (format!("Bearer {TOKEN}").as_str(), json!({"workspace": ws(), "extension": id("loupe"), "version": "0.4.0"}))
    );
    assert!(m.installed("loupe").join("0.4.0").exists());
}

#[test]
fn add_goes_where_the_extension_runs() {
    let core = Core::start();
    // its node approves GitHub's sign-in as the person: the only card here
    let m = Machine::new("where", &core, true);
    core.set("GET /v1/packages", packages(&[("rota", "Rota", "0.6.0")]));
    core.set("GET /v1/me", answer(200, json!({"me": {"workspaces": [{"id": "ws_1"}]}})));
    let on = |m: &str| json!([{"node": id("node_1"), "machine": machine(m)}]);
    core.set(
        "GET /v1/workspaces/ws_1/extensions",
        answer(
            200,
            json!({"extensions": [
                {"id": "github", "name": "GitHub", "runsIn": "RUNS_IN_CORE", "state": "STATE_NEEDS_SIGN_IN"},
                {"id": "rota", "name": "Rota", "runsIn": "RUNS_IN_NODE", "nodes": on("mac")},
                {"id": "other", "name": "Other", "runsIn": "RUNS_IN_NODE", "nodes": on("studio")}]}),
        ),
    );
    core.set(
        "POST /v1/workspaces/ws_1/signIns",
        answer(201, json!({"signIn": {"state": "STATE_OPEN", "url": "https://github.com/login/x"}})),
    );
    // runs in core: no node, and --nodes is ignored
    assert_eq!(
        m.ok(&["add", "github", "--nodes", "studio"]),
        "GitHub runs in core, for the whole workspace. Sign it in: https://github.com/login/x\n"
    );
    // that sign-in is the person's, on their card; reading the catalogue was the node's
    let signed = core.last("POST /v1/workspaces/ws_1/signIns");
    assert_eq!(
        (signed.auth.as_str(), signed.body),
        ("Bearer james", json!({"workspace": ws(), "extension": id("github")}))
    );
    assert_eq!(core.last("GET /v1/workspaces/ws_1/extensions").auth, format!("Bearer {TOKEN}"));
    // each node named gets a job, followed to its own line (James, thread 6914 [9855])
    core.set("GET /v1/workspaces/ws_1/nodes", nodes(&[("studio", true), ("mac", true), ("nixos", false)]));
    let jobs = |js: &[(&str, &str)]| answer(200, json!({"extension": id("rota"), "jobs": sent(js)}));
    // no job open as each round looks: each that's left the open ones is asked after once
    core.set("GET /v1/workspaces/ws_1/jobs", answer(200, json!({})));
    core.set("POST /v1/workspaces/ws_1/extensions/rota:install", jobs(&[("mac", "job_7")]));
    core.set("GET /v1/workspaces/ws_1/jobs/job_7", job("STATE_DONE", "Rota 0.6.0 is running on mac"));
    assert_eq!(m.ok(&["add", "rota==0.6.0", "--nodes", "mac"]), "Rota 0.6.0 added on mac\n");
    assert_eq!(
        core.last("POST /v1/workspaces/ws_1/extensions/rota:install").body,
        json!({"workspace": ws(), "extension": id("rota"), "nodes": [{"name": "mac"}], "want": "==0.6.0"})
    );
    // --unverified goes with an install too, so its community dependencies are added with it (EXT-88)
    m.ok(&["add", "rota==0.6.0", "--nodes", "mac", "--unverified"]);
    assert_eq!(core.last("POST /v1/workspaces/ws_1/extensions/rota:install").body["allowUnverified"], json!(true));
    // one offline and one core doesn't know say so; the rest go on, and it exits 1
    let (code, out, _) = m.pointman(&["add", "rota==0.6.0", "--nodes", "mac,nixos,laptop"]);
    assert_eq!(code, 1);
    assert_eq!(
        out,
        "nixos: offline, so nothing was sent\nlaptop: core knows no node called that (pointman status --nodes all)\n\
         Rota 0.6.0 added on mac\n"
    );
    // a node that couldn't: it says why on its own line
    core.set("GET /v1/workspaces/ws_1/jobs/job_7", job("STATE_FAILED", "core has no build of rota for linux-arm64"));
    let (code, out, _) = m.pointman(&["add", "rota", "--nodes", "mac"]);
    assert_eq!((code, out.as_str()), (1, "mac: adding rota failed: core has no build of rota for linux-arm64\n"));
    let (code, _, err) = m.pointman(&["add", "rota", "--nodes", "all,mac"]);
    assert_eq!((code, err.as_str()), (1, "pointman add: --nodes all is every node: give it on its own\n"));

    // every node, the default (thread 10562 [10776]): this one here, the others by core's jobs (this one's left to
    // what was done here); one that's offline gets nothing now, and isn't a failure
    serve_package(&core, "rota", "Rota", "0.6.0", "");
    core.set("GET /v1/packages/rota/versions", approved(&["0.6.0"]));
    core.set("POST /v1/workspaces/ws_1/extensions/rota:install", jobs(&[("studio", "job_6"), ("mac", "job_7")]));
    core.set("GET /v1/workspaces/ws_1/jobs/job_7", job("STATE_DONE", "Rota 0.6.0 is running on mac"));
    let (code, out, err) = m.pointman(&["add", "rota==0.6.0"]);
    assert_eq!(code, 0, "{out}{err}");
    assert_eq!(
        out,
        "nixos: offline, so nothing was sent\nRota 0.6.0 added on studio and mac\nKept to rota==0.6.0: pointman upgrade \
         moves it within that, pointman add rota@latest lets it go\n"
    );
    assert_eq!(
        core.last("POST /v1/workspaces/ws_1/extensions/rota:install").body,
        json!({"workspace": ws(), "extension": id("rota"), "want": "==0.6.0"}),
        "every node: none named"
    );
    assert!(!core.calls().iter().any(|c| c == "GET /v1/workspaces/ws_1/jobs/job_6"), "this node's: done here");

    core.set("POST /v1/workspaces/ws_1/extensions/rota:uninstall", jobs(&[("studio", "job_9"), ("mac", "job_8")]));
    core.set("GET /v1/workspaces/ws_1/jobs/job_8", job("STATE_DONE", "rota is off on mac"));
    let (code, out, _) = m.pointman(&["remove", "rota"]);
    assert_eq!(code, 0);
    assert_eq!(
        out,
        "nixos: offline, so nothing was sent\nrota is off on studio: the node stops it within 10 s\nmac: rota is off on \
         mac\n"
    );
    let off = core.last("POST /v1/workspaces/ws_1/extensions/rota:uninstall");
    assert_eq!((off.body, off.auth), (json!({"workspace": ws(), "extension": id("rota")}), format!("Bearer {TOKEN}")));

    let node = json!({"id": "node", "kind": "node", "needs": ["ACTION_UPDATE"], "version": "aaaaaaaaa",
                      "latest": "bbbbbbbbb"});
    core.set(
        "GET /v1/workspaces/ws_1/health",
        answer(200, json!({"health": [{"machine": machine("mac"), "parts": [node]}]})),
    );
    core.set(
        "POST /v1/workspaces/ws_1/health:fix",
        answer(
            200,
            json!({"jobs": [{"job": id("job_10"), "machine": machine("mac"), "part": "node", "action": "ACTION_UPDATE"}]}),
        ),
    );
    core.set("POST /v1/workspaces/ws_1/extensions/rota:install", jobs(&[("mac", "job_7")]));
    core.set("GET /v1/workspaces/ws_1/jobs/job_7", job("STATE_DONE", "Rota 0.7.0 is running on mac"));
    core.set("GET /v1/workspaces/ws_1/jobs/job_10", job("STATE_DONE", "node bbbbbbb installed"));
    // its node checks again first: a report from before core's last deploy says it's up to date when it isn't
    // (ttystay, thread 9175 [13210])
    core.set(
        "POST /v1/workspaces/ws_1/health:check",
        answer(200, json!({"jobs": [{"job": id("job_11"), "machine": machine("mac"), "action": "ACTION_CHECK"}]})),
    );
    core.set("GET /v1/workspaces/ws_1/jobs/job_11", job("STATE_DONE", "1 of 4 parts on mac need something"));
    assert_eq!(
        m.ok(&["upgrade", "--nodes", "mac"]),
        "mac: Rota 0.7.0 is running on mac\nmac: node bbbbbbb installed\n"
    );
    assert_eq!(
        core.last("POST /v1/workspaces/ws_1/extensions/rota:install").body,
        json!({"workspace": ws(), "extension": id("rota"), "nodes": [{"name": "mac"}]})
    );
    let fix = core.last("POST /v1/workspaces/ws_1/health:fix");
    assert_eq!(
        fix.body,
        json!({"workspace": ws(),
               "fixes": [{"machine": {"name": "mac"}, "part": "node", "action": "ACTION_UPDATE", "force": false}]})
    );
    assert_eq!(fix.auth, format!("Bearer {TOKEN}"), "the node's own token: no card for it");
    let check = core.last("POST /v1/workspaces/ws_1/health:check");
    assert_eq!((check.body, check.auth), (json!({"workspace": ws(), "machine": {"name": "mac"}}), format!("Bearer {TOKEN}")));
    let calls = core.calls();
    let at = |c: &str| calls.iter().position(|x| x == c).unwrap_or_else(|| panic!("{c} in {calls:?}"));
    assert!(at("GET /v1/workspaces/ws_1/jobs/job_11") < at("GET /v1/workspaces/ws_1/health?machine=mac"), "{calls:?}");

    // up to date, as it said just now; or as it said before, when it couldn't check again, with when that was
    core.set(
        "GET /v1/workspaces/ws_1/health",
        answer(
            200,
            json!({"health": [{"machine": machine("mac"), "reportedAt": "2026-10-18T07:40:12Z",
                               "parts": [{"id": "node", "kind": "node", "version": "bbbbbbbbb"}]}]}),
        ),
    );
    assert_eq!(
        m.ok(&["upgrade", "--nodes", "mac"]),
        "mac: its node is up to date (it checked just now)\nmac: Rota 0.7.0 is running on mac\n"
    );
    core.set("GET /v1/workspaces/ws_1/jobs/job_11", job("STATE_FAILED", "no health checks here"));
    assert_eq!(
        m.ok(&["upgrade", "--nodes", "mac"]),
        "mac: its node was up to date when it reported, at 2026-10-18 07:40 UTC, but its check failed: no health checks \
         here: pointman upgrade on it to be sure\nmac: Rota 0.7.0 is running on mac\n"
    );
    assert!(!core.calls().iter().any(|c| c.ends_with("/health:fix")), "nothing to fix as far as core knows");

    // a job still open is followed by the round's one look at the open jobs, never asked after by itself
    core.set(
        "GET /v1/workspaces/ws_1/jobs",
        answer(200, json!({"jobs": [{"id": "job_7", "state": "STATE_DONE", "message": "said in the open ones"}]})),
    );
    assert_eq!(m.ok(&["add", "rota==0.6.0", "--nodes", "mac"]), "Rota 0.6.0 added on mac\n");
    assert_eq!(core.last("POST /v1/workspaces/ws_1/extensions/rota:install").auth, format!("Bearer {TOKEN}"));
    let calls = core.calls();
    assert!(calls.contains(&"GET /v1/workspaces/ws_1/jobs?open=true&limit=200".to_string()), "{calls:?}");
    assert!(!calls.iter().any(|c| c.starts_with("GET /v1/workspaces/ws_1/jobs/")), "{calls:?}");
    // one card, GitHub's sign-in, which is the person's own; every add, remove and upgrade went as this machine's
    // node, with nothing to approve (James, thread 649 [12177])
    let cards = m.cards();
    assert_eq!(cards.len(), 1, "{cards:?}");
    assert_eq!(cards[0]["summary"], "Sign GitHub in, for the whole workspace");
}

/// What an extension depends on (AP4, MB-402; thread 7431 [13370], [13381]): core's answer to its install says, a need
/// per dependency and state. `pointman add` follows the jobs core sent for the required ones (this node's too: they
/// weren't done here) and says where each went, then what's optional and not installed, and what needs a person.
/// On this node alone, core is asked only when the package has dependencies.
#[test]
fn add_says_what_its_dependencies_need() {
    let core = Core::start();
    let m = Machine::new("deps", &core, false);
    core.set("GET /v1/packages", packages(&[("rota", "Rota", "0.6.0")]));
    core.set("GET /v1/me", answer(200, json!({"me": {"workspaces": [{"id": "ws_1"}]}})));
    core.set("GET /v1/workspaces/ws_1/extensions", answer(200, json!({})));
    core.set("GET /v1/workspaces/ws_1/nodes", nodes(&[("studio", true), ("mac", true)]));
    core.set("GET /v1/workspaces/ws_1/jobs", answer(200, json!({})));
    let deps = "[dependencies]\nopendesign = { version = \">=0.1,<1\", why = \"makes the designs\" }\n";
    serve_package(&core, "rota", "Rota", "0.6.0", deps);
    let both = json!([machine("studio"), machine("mac")]);
    let needs = json!([
        {"id": "opendesign", "name": "Open Design", "kind": "node", "required": true, "why": "makes the designs",
         "version": ">=0.1,<1", "state": "STATE_MISSING", "tier": "verified", "action": "ACTION_INSTALL",
         "machines": both, "added": true, "jobs": sent(&[("studio", "job_20"), ("mac", "job_21")])},
        {"id": "karpathy", "name": "Karpathy", "kind": "node", "required": true, "state": "STATE_OK",
         "machines": both},
        {"id": "figma", "name": "Figma", "kind": "mcp", "why": "reads your files", "state": "STATE_MISSING",
         "action": "ACTION_GRANT", "machines": both},
        {"id": "notes", "kind": "node", "required": true, "why": "keeps notes", "state": "STATE_NOT_IN_CATALOGUE",
         "tier": "community", "action": "ACTION_ADD", "machines": both, "repo": "someone/pointman-notes",
         "error": "an unverified publisher's: it's added by confirming that (allow_unverified)"},
        {"id": "lint", "kind": "node", "required": true, "state": "STATE_NOT_IN_CATALOGUE", "tier": "verified",
         "action": "ACTION_ADD", "machines": both, "error": "GitHub: no release in pointman-ai/pointman-lint"},
        {"id": "github", "name": "GitHub", "kind": "core", "required": true, "state": "STATE_UNCONNECTED",
         "action": "ACTION_CONNECT"},
    ]);
    let install = |jobs: &[(&str, &str)], needs: &Value| {
        answer(200, json!({"extension": id("rota"), "jobs": sent(jobs), "needs": needs}))
    };
    core.set(
        "POST /v1/workspaces/ws_1/extensions/rota:install",
        install(&[("studio", "job_6"), ("mac", "job_7")], &needs),
    );
    let done = |what: &str| job("STATE_DONE", what);
    core.set("GET /v1/workspaces/ws_1/jobs/job_7", done("Rota 0.6.0 is running on mac"));
    core.set("GET /v1/workspaces/ws_1/jobs/job_20", done("Open Design 0.2.0 is running on studio"));
    core.set("GET /v1/workspaces/ws_1/jobs/job_21", done("Open Design 0.2.0 is running on mac"));

    let (code, out, err) = m.pointman(&["add", "rota"]);
    assert_eq!(code, 0, "{out}{err}");
    assert_eq!(
        out,
        "Rota 0.6.0 added on studio and mac\n\
         Also added on studio and mac: Open Design, which Rota needs (makes the designs)\n\
         Optional, not installed on studio and mac: Figma (reads your files): pointman add figma\n\
         notes, which Rota needs (keeps notes), is from a community publisher Pointman hasn't checked: pointman add \
         someone/pointman-notes --unverified adds it, once a person has asked for it\n\
         lint, which Rota needs, couldn't be added: GitHub: no release in pointman-ai/pointman-lint\n\
         Needs you: GitHub, which Rota needs, isn't signed in for the workspace: pointman sign-in github\n"
    );
    let calls = core.calls();
    // the dependency's job for this node is followed too: it wasn't done here; the extension's own was
    for (job, followed) in [("job_6", false), ("job_7", true), ("job_20", true), ("job_21", true)] {
        let asked = calls.iter().any(|c| c == &format!("GET /v1/workspaces/ws_1/jobs/{job}"));
        assert_eq!(asked, followed, "{job}: {calls:?}");
    }

    // a dependency that didn't go in: said on its node's line, and the command exits 1
    core.set(
        "GET /v1/workspaces/ws_1/jobs/job_21",
        job("STATE_FAILED", "core has no build of opendesign for linux-arm64"),
    );
    let (code, out, _) = m.pointman(&["add", "rota"]);
    assert_eq!(code, 1);
    assert!(
        out.contains(
            "mac: adding opendesign failed: core has no build of opendesign for linux-arm64\n\
             Also added on studio: Open Design, which Rota needs (makes the designs)\n"
        ),
        "{out}"
    );

    // on this node alone: core's install is asked for this node, for the needs, and its own job left (done here)
    let here = json!([{"id": "opendesign", "name": "Open Design", "required": true, "why": "makes the designs",
                       "state": "STATE_MISSING", "machines": [machine("studio")], "jobs": sent(&[("studio", "job_20")])}]);
    core.set("POST /v1/workspaces/ws_1/extensions/rota:install", install(&[("studio", "job_8")], &here));
    core.calls();
    let out = m.ok(&["add", "rota", "--nodes", "studio"]);
    assert_eq!(
        out,
        "Rota 0.6.0 added on studio\nAlso added on studio: Open Design, which Rota needs (makes the designs)\n"
    );
    assert_eq!(
        core.last("POST /v1/workspaces/ws_1/extensions/rota:install").body,
        json!({"workspace": ws(), "extension": id("rota"), "nodes": [{"name": "studio"}]})
    );
    let calls = core.calls();
    assert!(!calls.iter().any(|c| c.ends_with("/jobs/job_8")), "{calls:?}");
    // with no dependencies there's nothing to ask: no install call
    serve_package(&core, "rota", "Rota", "0.6.0", "");
    assert_eq!(m.ok(&["add", "rota", "--nodes", "studio"]), "Rota 0.6.0 added on studio\n");
    assert!(!core.calls().iter().any(|c| c.ends_with(":install")));

    // no needs: nothing more is said
    core.set("POST /v1/workspaces/ws_1/extensions/rota:install", install(&[("mac", "job_7")], &json!([])));
    assert_eq!(m.ok(&["add", "rota"]), "Rota 0.6.0 added on studio and mac\n");
}

/// A harness the workspace's catalogue hasn't got (taken out, or never put in): `pointman add codex` brings in its
/// pointman-codex repo's release first, as `pointman add rota` does rota's, then sends the jobs (thread 9921
/// [12842]). One the catalogue has goes straight to the jobs.
#[test]
fn add_brings_a_harness_into_the_catalogue_first() {
    let core = Core::start();
    let m = Machine::new("harness", &core, false);
    core.set("GET /v1/packages", packages(&[("rota", "Rota", "0.6.0")]));
    core.set("GET /v1/me", answer(200, json!({"me": {"workspaces": [{"id": "ws_1"}]}})));
    core.set("GET /v1/workspaces/ws_1/nodes", nodes(&[("studio", true), ("mac", true)]));
    core.set(
        "POST /v1/workspaces/ws_1/extensions",
        answer(201, json!({"extension": {"id": "codex", "version": "0.1.1"}})),
    );
    core.set(
        "POST /v1/workspaces/ws_1/extensions/codex:install",
        answer(200, json!({"extension": id("codex"), "jobs": sent(&[("mac", "job_3")])})),
    );
    core.set("GET /v1/workspaces/ws_1/jobs", answer(200, json!({})));
    core.set("GET /v1/workspaces/ws_1/jobs/job_3", job("STATE_DONE", "Codex CLI 0.150.0 installed on mac"));
    let (code, out, err) = m.pointman(&["add", "codex", "--nodes", "mac"]);
    assert_eq!(code, 0, "{out}{err}");
    let added = core.last("POST /v1/workspaces/ws_1/extensions");
    assert_eq!((added.body, added.auth), (json!({"workspace": ws(), "repo": "codex"}), format!("Bearer {TOKEN}")));
    assert_eq!(
        core.last("POST /v1/workspaces/ws_1/extensions/codex:install").body,
        json!({"workspace": ws(), "extension": id("codex"), "nodes": [{"name": "mac"}]})
    );
    let calls = core.calls();
    let at = |c: &str| calls.iter().position(|x| x == c).unwrap_or_else(|| panic!("no {c}: {calls:?}"));
    assert!(at("POST /v1/workspaces/ws_1/extensions") < at("POST /v1/workspaces/ws_1/extensions/codex:install"));

    // in the catalogue: nothing to bring in
    core.set("GET /v1/packages", packages(&[("codex", "Codex CLI", "0.1.1")]));
    let (code, out, err) = m.pointman(&["add", "codex", "--nodes", "mac"]);
    assert_eq!(code, 0, "{out}{err}");
    let calls = core.calls();
    assert!(calls.contains(&"POST /v1/workspaces/ws_1/extensions/codex:install".to_string()), "{calls:?}");
    assert!(!calls.contains(&"POST /v1/workspaces/ws_1/extensions".to_string()), "{calls:?}");
}

/// A harness that isn't built in (AGC-76): core serves its package, the node unpacks its manifest (a `[harness]` and no
/// `[run]`), so the harness is known here (`harnesses::named`), then goes on to the program, which the person already has
/// in bin/ and keeps. Added or upgraded again, it's core's package again, so a new manifest reaches the node (AGC-86).
#[test]
fn add_installs_a_harnesses_extension_then_its_program() {
    let core = Core::start();
    let m = Machine::new("harnesspkg", &core, false);
    core.set("GET /v1/packages", packages(&[("toyc", "Toy CLI", "0.1.0")]));
    core.set("GET /v1/me", answer(200, json!({"me": {"workspaces": [{"id": "ws_1"}]}})));
    core.set("GET /v1/packages/toyc/versions", approved(&["0.1.0"]));
    core.set("GET /v1/extensions/toyc/package", bytes(harness_package("toyc", "Toy CLI", "0.1.0"), "0.1.0", "x.tar.gz"));
    let program = m.dir.join("bin/toyc");
    std::fs::write(&program, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();

    let (code, out, err) = m.pointman(&["add", "toyc", "--nodes", "studio"]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("is on studio already") && out.contains("left as it is"), "{out}");
    assert!(out.contains("Toy CLI 0.1.0 added on studio"), "{out}");
    assert!(m.dir.join("installed/toyc/0.1.0/extension.toml").exists());
    assert!(core.calls().iter().any(|c| c.contains("/extensions/toyc/package")));

    // known here now, and a newer release in core: adding it again fetches that package, not only the program, or the
    // manifest would stay 0.1.0's (AGC-86: zcode 0.1.2's program ran with 0.1.1's manifest)
    let release = |v: &str, all: &[&str]| {
        core.set("GET /v1/packages", packages(&[("toyc", "Toy CLI", v)]));
        core.set("GET /v1/packages/toyc/versions", approved(all));
        core.set("GET /v1/extensions/toyc/package", bytes(harness_package("toyc", "Toy CLI", v), v, "x.tar.gz"));
    };
    release("0.1.1", &["0.1.0", "0.1.1"]);
    let (code, out, err) = m.pointman(&["add", "toyc", "--nodes", "studio"]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("Toy CLI 0.1.1 added on studio") && out.contains("left as it is"), "{out}");
    assert!(m.dir.join("installed/toyc/0.1.1/extension.toml").exists());
    assert!(core.calls().iter().any(|c| c.contains("/extensions/toyc/package")));

    // and `pointman upgrade toyc` does both too
    release("0.1.2", &["0.1.0", "0.1.1", "0.1.2"]);
    let (code, out, err) = m.pointman(&["upgrade", "toyc"]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("toyc 0.1.1 → 0.1.2") && out.contains("left as it is"), "{out}");
    assert!(m.dir.join("installed/toyc/0.1.2/extension.toml").exists());
}

/// A harness whose newer package gets its program from somewhere else: `pointman upgrade` installs the program the new
/// manifest names, after the package, not the old one's before it (AGC-86).
#[test]
fn upgrade_installs_a_harnesses_program_from_its_new_package() {
    let core = Core::start();
    let m = Machine::new("harnesssrc", &core, false);
    core.set("GET /v1/me", answer(200, json!({"me": {"workspaces": [{"id": "ws_1"}]}})));
    let platform = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "darwin-arm64",
        ("macos", _) => "darwin-x64",
        (_, "aarch64") => "linux-arm64",
        _ => "linux-x64",
    };
    // each version's program is its maker's download from its own place
    let release = |v: &str, all: &[&str], from: &str| {
        let (dir, program) = (m.dir.join("sources").join(from), format!("#!/bin/sh\necho {from}\n"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(platform), &program).unwrap();
        let install = format!(
            "from = \"binary\"\nurl = \"file://{}/{{platform}}\"\nsha256 = {{ {platform} = \"{}\" }}",
            dir.display(),
            sha(program.as_bytes())
        );
        let manifest =
            harness_manifest("toyb", "Toy Binary", v).replace("from = \"npm\"\npackage = \"@toy/cli\"", &install);
        core.set("GET /v1/packages", packages(&[("toyb", "Toy Binary", v)]));
        core.set("GET /v1/packages/toyb/versions", approved(all));
        core.set("GET /v1/extensions/toyb/package", bytes(pack(&manifest, "toyb"), v, "x.tar.gz"));
    };
    let ours = m.dir.join("home/.local/share/message-board/harnesses/toyb/bin/toyb");
    release("0.1.1", &["0.1.1"], "old");
    let (code, out, err) = m.pointman(&["add", "toyb", "--nodes", "studio"]);
    assert_eq!(code, 0, "{out}{err}");
    assert_eq!(std::fs::read_to_string(&ours).unwrap(), "#!/bin/sh\necho old\n", "{out}");

    release("0.1.2", &["0.1.1", "0.1.2"], "new");
    let (code, out, err) = m.pointman(&["upgrade", "toyb"]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("toyb 0.1.1 → 0.1.2"), "{out}");
    assert!(m.dir.join("installed/toyb/0.1.2/extension.toml").exists());
    assert_eq!(std::fs::read_to_string(&ours).unwrap(), "#!/bin/sh\necho new\n", "{out}");
}

#[test]
fn lists_the_workspace_and_other_nodes() {
    let core = Core::start();
    let m = Machine::new("lists", &core, true);
    core.set("GET /v1/me", answer(200, json!({"me": {"workspaces": [{"id": "ws_1"}]}})));
    core.set(
        "GET /v1/workspaces/ws_1/extensions",
        answer(
            200,
            json!({"extensions": [
                {"id": "blender", "name": "Blender", "runsIn": "RUNS_IN_NODE", "state": "STATE_READY",
                 "nodes": [{"node": id("node_4"), "machine": id("laptop"), "version": "0.1.0", "state": "running"}]},
                {"id": "github", "name": "GitHub", "runsIn": "RUNS_IN_CORE", "state": "STATE_NEEDS_SIGN_IN"}]}),
        ),
    );
    let every = m.ok(&["list"]);
    assert!(
        every.contains(&format!("{:<20} {:<10} ready", "Blender", "node"))
            && every.contains("on laptop: running (0.1.0)")
    );
    core.set("GET /v1/workspaces/ws_1/nodes", nodes(&[("studio", true), ("laptop", false)]));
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
            "harness",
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
                                                                                           // nothing added, but this machine's claude (bin/claude, yours) is a harness agents run on
    assert_eq!(
        m.ok(&["list", "--nodes", "studio"]),
        format!("  {:<14} {:<10} {:<9} {:<12} installed by hand\n", "claude", "?", "harness", "yours")
    );
}

#[test]
fn upgrade_does_extensions_then_the_node() {
    let core = Core::start();
    let m = Machine::new("node", &core, false);
    let platform = format!("{}-{}", std::env::consts::ARCH, if cfg!(target_os = "macos") { "macos" } else { "linux" });
    let route = format!("GET /v1/node/binary/{platform}");
    core.set("GET /v1/packages", answer(200, json!({})));
    core.set(&route, bytes(b"rust build".to_vec(), &"d".repeat(40), "pointman"));
    let args =
        |fake: &str| std::fs::read_to_string(m.dir.join("home").join(format!("{fake}-args"))).unwrap_or_default();
    let none = "No extensions here yet: pointman add <name>\n";
    let uv = m.dir.join("home/.local/share/message-board/bin/uv");
    let level = "uv 0.13.5: up to date\n";

    // core's build goes in, and `pointman` is it from then on, with the node's own uv beside it; no node service here:
    // nothing to restart
    assert_eq!(
        m.ok(&["upgrade"]),
        format!("{none}uv 0.13.5 → {}\nnode → ddddddd\n  `pointman` is the Rust build now\n", uv.display())
    );
    assert_eq!(std::fs::read(&uv).unwrap(), b"#!/bin/sh\necho uv 0.13.5\n");
    assert_eq!(std::fs::metadata(&uv).unwrap().permissions().mode() & 0o777, 0o755);
    let bin = m.dir.join("home/.local/bin");
    let binary = bin.join("pointman-node");
    assert_eq!(std::fs::read(&binary).unwrap(), b"rust build");
    assert_eq!(std::fs::metadata(&binary).unwrap().permissions().mode() & 0o777, 0o755);
    assert_eq!(std::fs::read_link(bin.join("pointman")).unwrap(), Path::new("pointman-node"));
    assert_eq!(args("launchctl") + &args("systemctl"), "");

    // level with core: nothing fetched; something else written over `pointman` goes back, said once
    std::fs::remove_file(bin.join("pointman")).unwrap();
    std::fs::write(bin.join("pointman"), "#!python").unwrap();
    assert_eq!(
        m.ok(&["upgrade"]),
        format!("{none}{level}node ddddddd: up to date\n  `pointman` is the Rust build now\n")
    );
    assert_eq!(m.ok(&["upgrade"]), format!("{none}{level}node ddddddd: up to date\n"));
    // no node running here: no sessions of its to restart, so nothing's said of them, asked to or not
    assert_eq!(m.ok(&["upgrade", "--keep-sessions"]), format!("{none}{level}node ddddddd: up to date\n"));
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
    assert_eq!(m.ok(&["upgrade"]), format!("{none}{level}node ddddddd: up to date\n"));
    assert_eq!(args("launchctl") + &args("systemctl"), "");
    core.set(&route, bytes(b"rust build 2".to_vec(), &"f".repeat(40), "pointman"));
    let restarting = "  The node is restarting: it's back in about 10 s, and woken runs carry on.\n";
    assert_eq!(m.ok(&["upgrade"]), format!("{none}{level}node → fffffff\n{restarting}"));
    if cfg!(target_os = "macos") {
        let uid = String::from_utf8(Command::new("/usr/bin/id").arg("-u").output().unwrap().stdout).unwrap();
        assert_eq!(args("launchctl"), format!("kickstart\n-k\ngui/{}/ai.aurelio.messageboard.node\n", uid.trim()));
    } else {
        assert_eq!(args("systemctl"), "--user\nrestart\npointman-rust-node\n");
    }
    assert_eq!(std::fs::read(&binary).unwrap(), b"rust build 2");

    // core has none for this kind of machine: nothing to do
    core.set(&route, answer(404, json!({})));
    assert_eq!(m.ok(&["upgrade"]), format!("{none}{level}node: core has no build of pointman-node for this machine\n"));

    // a uv that can't be had: said, the node's line after it, and it fails
    std::fs::remove_file(&uv).unwrap();
    std::fs::write(m.dir.join("uv.tar.gz"), b"not uv's").unwrap();
    let (code, out, _) = m.pointman(&["upgrade"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.starts_with(&format!("{none}uv 0.13.5: couldn't fetch it: reading the .tar.gz: ")), "{out}");
    assert!(out.ends_with("node: core has no build of pointman-node for this machine\n") && !uv.exists(), "{out}");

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
    core.set("GET /v1/packages", answer(200, json!({})));
    let route = format!("GET /v1/node/binary/{}-macos", std::env::consts::ARCH);
    core.set(&route, bytes(b"rust build".to_vec(), &"d".repeat(40), "pointman"));
    std::fs::write(m.dir.join("home/app-node"), "").unwrap(); // launchctl print finds its job
    assert_eq!(
        m.ok(&["upgrade"]),
        "No extensions here yet: pointman add <name>\nnode: the Pointman app runs this Mac's node, and it updates with \
         the app\n"
    );
    assert!(!m.dir.join("home/.local/bin/pointman-node").exists());
    assert!(!m.dir.join("home/.local/share/message-board/bin/uv").exists(), "the app has its own uv");
}
