//! Golden tests for the coding harnesses the node runs agents on (AGC-16, thread 16150): for Claude Code and Codex CLI,
//! what each run is started with (its command line, environment, folder, MCP config, Codex's home and config.toml,
//! what goes in on its input) and what the node makes of its stream (each step core hears, and how the run ended),
//! pinned in tests/goldens/harnesses/<case>.json. The node runs a stand-in (tests/goldens/harnesses/fake_harness.py) that
//! replays recorded streams (streams/*.jsonl), never a real harness, and its HOME is the scratch folder's.
//!
//! The files say what the node does today: one that changes is a change in behaviour. `POINTMAN_GOLDEN_UPDATE=1`
//! writes them again from what the node does now.

// Unix only for now: these drive the node through its Unix socket, signals and sh stand-ins (MB-359).
#![cfg(unix)]

mod mock;

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use mock::{Ctl, Mock, Node, Opts, Scratch, TOKEN};
use serde_json::{json, Map, Value};

const CLAUDE_NEW: &str = "3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c";
const CLAUDE_RESUMED: &str = "4c75b2d3-1e5f-4a6b-9c7d-8e9f0a1b2c3d";
const CODEX_SESSION: &str = "5d86c3e4-2f6a-4b7c-8d8e-9f0a1b2c3d4e";
const CODEX_SAVED_THREAD: &str = "22222222-3333-4444-5555-666666666666";

/// Keys the API keys the node never passes on (runs.rs API_KEY_VARS), each set in the node's own environment here.
const API_KEYS: [&str; 7] = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "OPENAI_API_KEY",
    "CODEX_API_KEY",
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "GOOGLE_GENAI_USE_VERTEXAI",
];

/// What a shell or Python sets in its own environment, never the node. `/usr/bin/python3` is Xcode's shim on a Mac
/// without another python3 first in PATH, and it adds the SDK's `SDKROOT`, `CPATH`, `LIBRARY_PATH` and `MANPATH` to
/// whatever it runs.
const NOISE: [&str; 9] = ["_", "PWD", "OLDPWD", "SHLVL", "LC_CTYPE", "SDKROOT", "CPATH", "LIBRARY_PATH", "MANPATH"];

fn goldens() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/harnesses")
}

/// The stand-in, run by this test's own python3 by its whole path: the PATH the node gives a harness may have none
/// (NixOS's: irohnix, thread 16150 [16453]).
fn stand_in() -> String {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let python = std::env::split_paths(&path).map(|d| d.join("python3")).find(|p| p.is_file());
    let python = python.expect("python3 on the test's PATH, for the stand-in harness");
    let text = std::fs::read_to_string(goldens().join("fake_harness.py")).unwrap();
    text.replacen("#!/usr/bin/env python3", &format!("#!{}", python.display()), 1)
}

/// One case: a node with its own scratch folder, a stand-in `claude` and `codex` in its bin/, and a mock core.
struct Case {
    dir: Scratch,
    core: Mock,
    ctl: tokio::sync::mpsc::UnboundedSender<Ctl>,
    node: Node,
    /// The node's environment as this test started it.
    env: BTreeMap<String, String>,
    /// How far into core's calls this case has read.
    read: usize,
}

struct Setup<'a> {
    tag: &'a str,
    handle: &'a str,
    /// node-allow.toml
    allow: &'a str,
    /// The recorded stream each start of a harness replays, in order.
    plan: &'a [&'a str],
    /// Behaviours installed in the node: one for every harness with files (`--add-dir`), one for Codex only.
    behaviours: bool,
    /// ~/.codex/config.toml, and an auth.json beside it
    codex_home: Option<&'a str>,
    /// The node's own flags besides these tests'.
    flags: &'a [&'a str],
    /// Harnesses that are extensions (AGC-17): each id, its extension.toml and its program, which the stand-in plays.
    manifests: &'a [(&'a str, &'a str, &'a str)],
}

impl Case {
    async fn start(s: Setup<'_>) -> Case {
        let dir = Scratch::new(s.tag);
        for d in ["bin", "home/.codex", "agents", "work"] {
            std::fs::create_dir_all(dir.path(d)).unwrap();
        }
        let fake = stand_in();
        for name in ["claude", "codex"] {
            std::fs::write(dir.path(&format!("bin/{name}")), &fake).unwrap();
            std::fs::set_permissions(dir.path(&format!("bin/{name}")), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let plan: Vec<String> =
            s.plan.iter().map(|p| goldens().join("streams").join(format!("{p}.jsonl")).display().to_string()).collect();
        std::fs::write(dir.path("bin/plan.json"), json!(plan).to_string()).unwrap();
        std::fs::write(dir.path(&format!("agents/{}.token", s.handle)), "agent-board-token-0123\n").unwrap();
        let work = dir.0.canonicalize().unwrap().join("work");
        // the project's own servers (`mcp = "board"`): its .mcp.json and its local scope in ~/.claude.json
        std::fs::write(work.join(".mcp.json"), r#"{"mcpServers": {"proj": {"command": "p", "args": ["--x"]}}}"#)
            .unwrap();
        std::fs::write(
            dir.path("claude.json"),
            json!({"mcpServers": {"user-one": {"command": "u"}},
                   "projects": {work.to_string_lossy(): {"mcpServers": {"local-one": {"type": "stdio", "command": "l"}}}}})
            .to_string(),
        )
        .unwrap();
        std::fs::write(dir.path("allow.toml"), s.allow).unwrap();
        if let Some(config) = s.codex_home {
            std::fs::write(dir.path("home/.codex/config.toml"), config).unwrap();
            std::fs::write(dir.path("home/.codex/auth.json"), r#"{"tokens": "never-real"}"#).unwrap();
        }
        for (id, manifest, program) in s.manifests {
            let root = dir.path(&format!("extensions/{id}/0.1.0"));
            std::fs::create_dir_all(&root).unwrap();
            std::fs::write(root.join("extension.toml"), manifest).unwrap();
            std::fs::write(dir.path(&format!("bin/{program}")), &fake).unwrap();
            std::fs::set_permissions(dir.path(&format!("bin/{program}")), std::fs::Permissions::from_mode(0o755))
                .unwrap();
        }
        if s.behaviours {
            for (id, behaviour, skill) in [
                ("careful", "[behavior]\nfiles = [\"refs\"]\n", "---\nname: careful\n---\nCheck twice."),
                ("codexonly", "[behavior]\nharnesses = [\"codex\"]\n", "Codex only."),
            ] {
                let root = dir.path(&format!("extensions/{id}/0.1.0"));
                std::fs::create_dir_all(root.join("refs")).unwrap();
                std::fs::write(
                    root.join("extension.toml"),
                    format!(
                        "[extension]\nid = \"{id}\"\nname = \"{id}\"\nversion = \"0.1.0\"\n\n{behaviour}\n\
                         [permissions]\nrules = [\"Bash({id}:*)\"]\n"
                    ),
                )
                .unwrap();
                std::fs::write(root.join("SKILL.md"), skill).unwrap();
            }
        }
        let core = Mock::start(Opts::default()).await;
        let mut env: Vec<(&str, PathBuf)> = vec![
            ("HOME", dir.path("home")),
            ("CODEX_HOME", dir.path("home/.codex")),
            ("POINTMAN_HARNESSES_IN", dir.path("bin")),
            ("POINTMAN_CODEX_SESSION", PathBuf::from("from-the-nodes-own-env")),
            // Claude Code's own folder in the scratch one: a resume looks there for its conversation open elsewhere
            ("CLAUDE_CONFIG_DIR", dir.path("home/.claude")),
        ];
        env.extend(API_KEYS.map(|k| (k, PathBuf::from("must-not-reach-a-harness"))));
        // a harness that's an extension says its own (AGC-17's toy): only its runs go without it
        if s.tag == "opencode-wakes" {
            env.push(("XDG_DATA_HOME", dir.path("machine-data")));
        }
        if s.tag == "vibe-wakes" {
            env.push(("MISTRAL_API_KEY", PathBuf::from("must-not-reach-vibe")));
        }
        env.push(("TOY_API_KEY", PathBuf::from("must-not-reach-toy")));
        let pairs: Vec<(&str, &Path)> = env.iter().map(|(k, v)| (*k, v.as_path())).collect();
        let text = |p: PathBuf| p.to_string_lossy().into_owned();
        let (allow, claude_json, agents) =
            (text(dir.path("allow.toml")), text(dir.path("claude.json")), text(dir.path("agents")));
        let mut flags = vec![
            "--kinds",
            "agent.wake,agent.prompt,agent.stop,agent.run",
            "--machine",
            "studio",
            "--allow-file",
            &allow,
            "--claude-json",
            &claude_json,
            "--agents-dir",
            &agents,
        ];
        flags.extend(s.flags);
        let node = Node::start_with_env(&dir, &core.url(), TOKEN, &flags, &pairs);
        // the node's environment, as mock.rs starts it
        let mut base: BTreeMap<String, String> = std::env::vars().collect();
        // POINTMAN_VIEW: an agent session runs with it off (PT-4), and the goldens record that a harness gets it (MB-578)
        for k in ["XPC_SERVICE_NAME", "INVOCATION_ID", "MB_AGENT_CONFIG", "MB_AGENT_STATE", "POINTMAN_VIEW"] {
            base.remove(k);
        }
        base.insert("MB_NODE_LOG".into(), "debug".into());
        base.insert("XDG_CONFIG_HOME".into(), text(dir.path("xdg")));
        base.extend(env.iter().map(|(k, v)| (k.to_string(), text(v.clone()))));
        let mut core = core;
        let (_, _, _, ctl) = core.hello(10.0).await.expect("the node's hello");
        Case { dir, core, ctl, node, env: base, read: 0 }
    }

    fn work(&self) -> PathBuf {
        self.dir.0.canonicalize().unwrap().join("work")
    }

    fn send(&self, id: i64, kind: &str, params: Value) {
        self.ctl.send(Ctl::Send(json!({"t": "command", "id": id, "kind": kind, "params": params}))).unwrap();
    }

    /// What the node reported of a command: its status, message and the state it left the agent in (its pane as
    /// `$PANE`).
    async fn report(&self, id: i64) -> Value {
        let r = self.core.seen(0, 20.0, |f| f["path"] == format!("/v1/node/requests/{id}")).await;
        let r = r.unwrap_or_else(|| panic!("no report of command {id}:\n{}", self.node.log_text()))["body"].clone();
        let mut message = r["message"].as_str().unwrap_or_default().to_string();
        if let Some(pane) = r["result"]["pane"].as_str().filter(|p| !p.is_empty()) {
            message = message.replace(pane, "$PANE");
        }
        json!({"status": r["status"], "message": message, "state": r["result"]["state"]})
    }

    /// The node's next report of a run, after the last one read.
    async fn next_of_run(&mut self, run: i64) -> Value {
        let path = format!("/v1/node/runs/{run}");
        for _ in 0..600 {
            let found =
                self.core.history.lock().unwrap().iter().enumerate().skip(self.read).find_map(|(i, f)| {
                    (f["t"] == "call" && f["path"] == path.as_str()).then(|| (i, f["body"].clone()))
                });
            if let Some((i, body)) = found {
                self.read = i + 1;
                return body;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("no more reports of run {run}:\n{}", self.node.log_text());
    }

    /// Each report of a run to its end, one step at a time: the stand-in waits at each gate in its stream until
    /// the step before it is reported. `at_step(n)` runs once the nth is.
    async fn run_reports(&mut self, run: i64, mut at_step: impl AsyncFnMut(&Case, usize)) -> Vec<Value> {
        let mut out = Vec::new();
        loop {
            let body = self.next_of_run(run).await;
            let ended = body["status"].is_string();
            out.push(body);
            if ended {
                return out;
            }
            at_step(self, out.len()).await;
            std::fs::write(self.dir.path("bin/gate"), "").unwrap();
        }
    }

    /// How each start of a stand-in went: its argv (JSON ones as JSON), folder, and its environment where it's
    /// not the node's own (null: taken out).
    fn calls(&self) -> Vec<Value> {
        let text = std::fs::read_to_string(self.dir.path("bin/calls.jsonl")).unwrap_or_default();
        text.lines()
            .map(|l| {
                let c: Value = serde_json::from_str(l).unwrap();
                let args: Vec<Value> = c["args"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|a| match a.as_str().filter(|a| a.starts_with('{')).map(serde_json::from_str::<Value>) {
                        Some(Ok(v)) => json!({"json": v}),
                        _ => a.clone(),
                    })
                    .collect();
                let env: BTreeMap<String, String> = serde_json::from_value(c["env"].clone()).unwrap();
                let mut changed = Map::new();
                // and macOS's DYLD_ ones, which it takes from whatever starts through /usr/bin/env
                let noise = |k: &str| NOISE.contains(&k) || k.starts_with("__") || k.starts_with("DYLD_");
                for (k, v) in &env {
                    if !noise(k) && self.env.get(k) != Some(v) {
                        changed.insert(k.clone(), json!(if k == "PATH" { path_of(v) } else { v.clone() }));
                    }
                }
                for k in self.env.keys().filter(|k| !env.contains_key(*k) && !noise(k)) {
                    changed.insert(k.clone(), Value::Null);
                }
                json!({"harness": c["harness"], "args": args, "cwd": c["cwd"], "env": changed})
            })
            .collect()
    }

    /// What went in on each stand-in's input: claude's lines (as JSON), codex's prompt.
    fn inputs(&self) -> Vec<Value> {
        let text = std::fs::read_to_string(self.dir.path("bin/inputs.jsonl")).unwrap_or_default();
        text.lines()
            .map(|l| {
                let mut v: Value = serde_json::from_str(l).unwrap();
                if let Some(Ok(line)) = v["line"].as_str().map(serde_json::from_str::<Value>) {
                    v["line"] = line;
                }
                v
            })
            .collect()
    }

    /// Every file in a folder the node keeps for the agent: its mode and what it holds (JSON and TOML as such), or
    /// where a link goes.
    fn files_in(&self, folder: &Path) -> Value {
        let mut out = Map::new();
        let mut names: Vec<_> = std::fs::read_dir(folder).map(|d| d.flatten().collect()).unwrap_or_else(|_| vec![]);
        names.sort_by_key(|e| e.file_name());
        for e in names {
            let name = e.file_name().to_string_lossy().into_owned();
            let meta = std::fs::symlink_metadata(e.path()).unwrap();
            let v = if meta.file_type().is_symlink() {
                json!({"link": std::fs::read_link(e.path()).unwrap()})
            } else {
                let text = std::fs::read_to_string(e.path()).unwrap_or_default();
                let held = if name.ends_with(".json") {
                    serde_json::from_str(&text).unwrap_or(json!(text))
                } else if name.ends_with(".toml") {
                    serde_json::to_value(toml::from_str::<toml::Value>(&text).unwrap()).unwrap()
                } else {
                    json!(text)
                };
                json!({"mode": format!("{:o}", meta.permissions().mode() & 0o777), "holds": held})
            };
            out.insert(name, v);
        }
        Value::Object(out)
    }

    /// Paths in it as `$DIR` (the scratch folder), `$EXE` (the node) and `$CORE` (the mock's address), its maps' keys
    /// in order, so the files compare wherever they're made.
    fn normal(&self, v: Value) -> Value {
        let dir = self.dir.0.to_string_lossy().into_owned();
        let real = self.dir.0.canonicalize().unwrap().to_string_lossy().into_owned();
        let exe = env!("CARGO_BIN_EXE_pointman").to_string();
        let exe_real = std::fs::canonicalize(&exe).unwrap().to_string_lossy().into_owned();
        let mut pairs =
            vec![(exe_real, "$EXE"), (exe, "$EXE"), (real, "$DIR"), (dir, "$DIR"), (self.core.url(), "$CORE")];
        pairs.sort_by_key(|(from, _)| std::cmp::Reverse(from.len()));
        fn walk(v: Value, pairs: &[(String, &str)]) -> Value {
            let s = |t: &str| pairs.iter().fold(t.to_string(), |t, (from, to)| t.replace(from.as_str(), to));
            match v {
                Value::String(t) => Value::String(s(&t)),
                Value::Array(a) => Value::Array(a.into_iter().map(|x| walk(x, pairs)).collect()),
                Value::Object(m) => {
                    let sorted: BTreeMap<String, Value> = m.into_iter().map(|(k, x)| (s(&k), walk(x, pairs))).collect();
                    Value::Object(sorted.into_iter().collect())
                }
                other => other,
            }
        }
        walk(v, &pairs)
    }

    /// Compared with its golden file (or written, with `POINTMAN_GOLDEN_UPDATE=1`).
    fn check(&self, name: &str, got: Value) {
        let got = serde_json::to_string_pretty(&self.normal(got)).unwrap() + "\n";
        let file = goldens().join(format!("{name}.json"));
        if std::env::var_os("POINTMAN_GOLDEN_UPDATE").is_some() {
            std::fs::write(&file, &got).unwrap();
            return;
        }
        let want = std::fs::read_to_string(&file)
            .unwrap_or_else(|_| panic!("no {}: POINTMAN_GOLDEN_UPDATE=1 writes it", file.display()));
        if want != got {
            let (w, g): (Vec<&str>, Vec<&str>) = (want.lines().collect(), got.lines().collect());
            let first = w.iter().zip(&g).position(|(a, b)| a != b).unwrap_or(w.len().min(g.len()));
            let around = |l: &[&str]| l[first.saturating_sub(3)..(first + 8).min(l.len())].join("\n");
            panic!(
                "{name} isn't what {} says, from line {}:\n--- golden\n{}\n--- now\n{}\n\nall of it now:\n{got}",
                file.display(),
                first + 1,
                around(&w),
                around(&g)
            );
        }
    }
}

/// A session's PATH as it would be on any machine: NixOS's profiles left out where they're there.
fn path_of(path: &str) -> String {
    let nix = |d: &str| {
        d.starts_with("/run/") || d.starts_with("/etc/profiles/per-user/") || d.ends_with("/.nix-profile/bin")
    };
    path.split(':').filter(|d| !nix(d)).collect::<Vec<_>>().join(":")
}

fn wake(handle: &str, run: i64, harness: &str, work: &Path, session: (&str, &str), prompt: &str) -> Value {
    json!({"run_id": run, "handle": handle, "channel": 2800, "folder": work, "harness": harness,
           "session": {"id": session.0, "how": session.1}, "prompt": prompt, "resident": false})
}

/// A run of Claude Code, new: `claude -p` with its whole command line, the board's servers and the project's own, the
/// node's behaviours and their rules, a post while it works, its steps, background tasks and its end with its cost.
#[tokio::test]
async fn claude_run_new_session() {
    let mut c = Case::start(Setup {
        tag: "gold-claude-new",
        handle: "scene",
        allow: "",
        plan: &["claude-run"],
        behaviours: true,
        codex_home: None,
        flags: &[],
        manifests: &[],
    })
    .await;
    let mut w = wake("scene", 5, "claude", &c.work(), (CLAUDE_NEW, "new"), "You are @scene. Relight the loft.");
    w["model"] = json!("opus");
    w["mcp"] = json!("board");
    w["allowed_tools"] = json!(["Read"]);
    w["permissions"] = json!(["Bash(npm test:*)", "Bash(*)"]);
    w["mcp_records"] =
        json!([{"name": "docs", "transport": "http", "url": "https://docs.example/mcp", "auth": "none"}]);
    c.send(71, "agent.wake", w);
    let woke = c.report(71).await;
    let reports = c
        .run_reports(5, async |c: &Case, step| {
            if step == 1 {
                c.send(
                    72,
                    "agent.prompt",
                    json!({"run_id": 5, "handle": "scene", "channel": 9, "text": "Also the sky."}),
                );
                assert_eq!(c.report(72).await["status"], "done");
            }
        })
        .await;
    let got = json!({"wake": woke, "reports": reports, "calls": c.calls(), "inputs": c.inputs(),
                     "mcp": c.files_in(&c.dir.path("agents-mcp"))});
    c.check("claude-run-new", got);
}

/// A run of Claude Code resuming its session, with every MCP server (`mcp = "all"`), the node's plan mode and tools,
/// that stops at its account's limit: failed, with when it resets.
#[tokio::test]
async fn claude_run_resumed_to_its_limit() {
    let mut c = Case::start(Setup {
        tag: "gold-claude-limit",
        handle: "scene",
        allow: "permission_mode = \"plan\"\nallowed_tools = [\"mcp__message-board\", \"Read\"]\n",
        plan: &["claude-limit"],
        behaviours: false,
        codex_home: None,
        flags: &[],
        manifests: &[],
    })
    .await;
    let mut w = wake("scene", 6, "claude", &c.work(), (CLAUDE_RESUMED, "resume"), "-starts with a dash");
    w["mcp"] = json!("all");
    c.send(73, "agent.wake", w);
    let woke = c.report(73).await;
    let reports = c.run_reports(6, async |_: &Case, _| {}).await;
    let got = json!({"wake": woke, "reports": reports, "calls": c.calls(), "inputs": c.inputs(),
                     "mcp": c.files_in(&c.dir.path("agents-mcp"))});
    c.check("claude-run-resumed-limit", got);
}

/// A run of Codex CLI, new: `codex exec --json` with its own home and config.toml (the board's servers, the project's
/// and the workspace's), the node's behaviours (Codex's own among them), its steps from each kind of item, and a post
/// while it works, which goes in as the same thread resumed once its turn is over.
#[tokio::test]
async fn codex_run_new_with_a_queued_post() {
    let mut c = Case::start(Setup {
        tag: "gold-codex-new",
        handle: "astra",
        allow: "",
        plan: &["codex-turn", "codex-resumed"],
        behaviours: true,
        codex_home: None,
        flags: &[],
        manifests: &[],
    })
    .await;
    let mut w = wake("astra", 500, "codex", &c.work(), (CODEX_SESSION, "new"), "You are @astra. Read the thread.");
    w["model"] = json!("gpt-5-codex");
    w["resident"] = json!(true); // core may still say so: Codex runs a turn at a time
    w["mcp_records"] =
        json!([{"name": "docs", "transport": "http", "url": "https://docs.example/mcp", "auth": "none"}]);
    c.send(81, "agent.wake", w);
    let woke = c.report(81).await;
    let reports = c
        .run_reports(500, async |c: &Case, step| {
            if step == 1 {
                c.send(82, "agent.prompt", json!({"run_id": 500, "handle": "astra", "text": "second post"}));
                assert_eq!(c.report(82).await["status"], "done");
            }
        })
        .await;
    let got = json!({"wake": woke, "reports": reports, "calls": c.calls(), "inputs": c.inputs(),
                     "home": c.files_in(&c.dir.path("codex/astra"))});
    c.check("codex-run-new-queued", got);
}

/// A run of Codex CLI that resumes the thread its session had, with every MCP server (`mcp = "all"`: the person's own
/// from ~/.codex/config.toml, the board's in place of theirs), in the node's plan mode (read-only), and stops at its
/// account's usage limit.
#[tokio::test]
async fn codex_run_resumed_to_its_limit() {
    let mut c = Case::start(Setup {
        tag: "gold-codex-limit",
        handle: "astra",
        allow: "permission_mode = \"plan\"\n",
        plan: &["codex-limit"],
        behaviours: false,
        codex_home: Some(
            "model = \"o3\"\n\n[mcp_servers.theirs]\ncommand = \"t\"\n\n[mcp_servers.pointman]\ncommand = \"old-board\"\n",
        ),
        flags: &[],
        manifests: &[],
    })
    .await;
    let home = c.dir.path("codex/astra");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join(format!("pointman-{CODEX_SESSION}.thread")), CODEX_SAVED_THREAD).unwrap();
    let mut w = wake("astra", 501, "codex", &c.work(), (CODEX_SESSION, "resume"), "Carry on.");
    w["mcp"] = json!("all");
    c.send(83, "agent.wake", w);
    let woke = c.report(83).await;
    let reports = c.run_reports(501, async |_: &Case, _| {}).await;
    let got = json!({"wake": woke, "reports": reports, "calls": c.calls(), "inputs": c.inputs(),
                     "home": c.files_in(&home)});
    c.check("codex-run-resumed-limit", got);
}

/// A resident Claude Code session, new: its command line in its terminal (the prompt first, the board's channel, its
/// hooks in `--settings`) and its MCP config with the channel's server. tests/sessions.rs's stand-in plays it.
#[tokio::test]
async fn claude_resident_session_new() {
    let c = Case::start(Setup {
        tag: "gres",
        handle: "scout",
        allow: "",
        plan: &[],
        behaviours: false,
        codex_home: None,
        flags: &["--wake-poll-ms", "150", "--shell", "/bin/sh"],
        manifests: &[],
    })
    .await;
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/standin_claude.rs");
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let built = std::process::Command::new(rustc)
        .args(["--edition", "2021", "-O", "-o"])
        .arg(c.dir.path("bin/claude"))
        .arg(&src)
        .status()
        .expect("rustc");
    assert!(built.success(), "compiling the stand-in");
    let mut w = wake("scout", 7, "claude", &c.work(), (CLAUDE_NEW, "new"), "You are @scout. Look around.");
    w["resident"] = json!(true);
    w["mcp"] = json!("board");
    w["model"] = json!("sonnet");
    c.send(91, "agent.wake", w);
    let mut woke = c.report(91).await;
    woke["state"] = json!("(working or idle by now)"); // how far its first turn got
    let launch = c.work().join(".standin-launch.json");
    for _ in 0..200 {
        if launch.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let launched: Value =
        serde_json::from_str(&std::fs::read_to_string(&launch).expect("the stand-in started")).unwrap();
    let args: Vec<Value> = launched["argv"].as_array().unwrap()[1..]
        .iter()
        .map(|a| match a.as_str().filter(|a| a.starts_with('{')).map(serde_json::from_str::<Value>) {
            Some(Ok(v)) => json!({"json": v}),
            _ => a.clone(),
        })
        .collect();
    let session = json!({"program": launched["argv"][0], "args": args, "run": launched["run"],
                         "path": path_of(launched["path"].as_str().unwrap_or_default())});
    let mcp = c.files_in(&c.dir.path("agents-mcp"));
    c.send(92, "agent.stop", json!({"handle": "scout"}));
    let stopped = c.report(92).await["status"].clone();
    c.check("claude-resident-new", json!({"wake": woke, "session": session, "mcp": mcp, "stop": stopped}));
}

/// A text harness that ships as an extension (AGC-17): `toy`, all of it from its manifest's `[harness]`.
const TOY: &str = r#"[extension]
id = "toy"
name = "Toy CLI"
version = "0.1.0"
publisher = "aurelio"
summary = "A stand-in coding harness that prints its answer."

[harness]
binaries = ["toy"]
protocol = "text"
home_env = "TOY_HOME"
api_keys = ["TOY_API_KEY"]

[harness.install]
from = "binary"
url = "https://toy.example/{platform}/toy"
sha256 = { darwin-arm64 = "6a9724d9b50a5f22b4816cded441b5a8d9ddae546191a5e5b7efa5a5e2ee26d5" }

[harness.sign_in]
how = "toy login"
check = ["auth", "status"]

[harness.run]
args = ["run", "{permissions}", "{model}", "{add_dirs}", "{session}", "{instructions}", "--home={home}", "{prompt}"]
model = ["--model", "{value}"]
add_dir = ["--read", "{value}"]
new_session = ["--session", "{value}"]
resume = ["--continue", "{value}"]
permissions = { auto = ["--yes"], plan = ["--plan"] }

[harness.mcp]
via = "config-file"
file = "mcp.json"
key = "servers"
rename = { headers = "http_headers" }
drop = ["type"]

[harness.instructions]
via = "flag"
args = ["--system", "{value}"]

[harness.limits]
words = ["(?i)toy quota spent"]
"#;

/// A harness on Claude Code's stream-json that ships as an extension (AGC-17): `kin`.
const KIN: &str = r#"[extension]
id = "kin"
name = "Kin Code"
version = "0.1.0"
publisher = "aurelio"
summary = "A stand-in coding harness that speaks Claude Code's stream-json."

[harness]
binaries = ["kin"]
protocol = "claude-stream"

[harness.install]
from = "npm"
package = "kin-code"

[harness.run]
args = ["-p", "--input-format", "stream-json", "--output-format", "stream-json", "{model}", "{session}", "{mcp}"]
prompt = "stdin"
model = ["--model", "{value}"]
new_session = ["--session-id", "{value}"]
resume = ["--resume", "{value}"]

[harness.mcp]
via = "flag"
args = ["--mcp-config", "{value}"]
"#;

/// A text harness that's an extension (AGC-17): its command line from `run.args`, the node's permission mode, model,
/// folders, session and guidance in its words, its own home with its MCP config, its API key kept out, its answer as
/// what it printed, and its own words for its usage limit.
#[tokio::test]
async fn manifest_text_harness_runs_as_its_manifest_says() {
    let mut c = Case::start(Setup {
        tag: "gold-toy",
        handle: "toyer",
        allow: "",
        plan: &["toy-run", "toy-limit"],
        behaviours: true,
        codex_home: None,
        flags: &[],
        manifests: &[("toy", TOY, "toy")],
    })
    .await;
    let mut w = wake("toyer", 900, "toy", &c.work(), (CLAUDE_NEW, "new"), "You are @toyer. Relight the loft.");
    w["model"] = json!("toy-large");
    w["mcp_records"] =
        json!([{"name": "docs", "transport": "http", "url": "https://docs.example/mcp", "auth": "none"}]);
    c.send(95, "agent.wake", w);
    let woke = c.report(95).await;
    let reports = c.run_reports(900, async |_: &Case, _| {}).await;
    // core sends its records with every wake
    let mut w = wake("toyer", 901, "toy", &c.work(), (CLAUDE_NEW, "resume"), "Carry on.");
    w["mcp_records"] =
        json!([{"name": "docs", "transport": "http", "url": "https://docs.example/mcp", "auth": "none"}]);
    c.send(96, "agent.wake", w);
    let again = c.report(96).await;
    let limited = c.run_reports(901, async |_: &Case, _| {}).await;
    let got = json!({"wake": woke, "reports": reports, "wake_again": again, "limited": limited, "calls": c.calls(),
                     "inputs": c.inputs(), "home": c.files_in(&c.dir.path("homes/toy/toyer"))});
    c.check("manifest-text", got);
}

/// A harness on Claude Code's stream-json that's an extension (AGC-17): its command line from `run.args`, the node's
/// MCP file by its flag, and its stream read as Claude Code's is, step for step.
#[tokio::test]
async fn manifest_claude_stream_harness_runs_as_claude_code_reads() {
    let mut c = Case::start(Setup {
        tag: "gold-kin",
        handle: "kinny",
        allow: "",
        plan: &["claude-run"],
        behaviours: false,
        codex_home: None,
        flags: &[],
        manifests: &[("kin", KIN, "kin")],
    })
    .await;
    let mut w = wake("kinny", 910, "kin", &c.work(), (CLAUDE_NEW, "new"), "You are @kinny. Relight the loft.");
    w["model"] = json!("kin-1");
    w["mcp"] = json!("board");
    c.send(97, "agent.wake", w);
    let woke = c.report(97).await;
    let reports = c
        .run_reports(910, async |c: &Case, step| {
            if step == 1 {
                c.send(98, "agent.prompt", json!({"run_id": 910, "handle": "kinny", "text": "Also the sky."}));
                assert_eq!(c.report(98).await["status"], "done");
            }
        })
        .await;
    // the same steps as Claude Code's run of the same stream
    let claude: Value =
        serde_json::from_str(&std::fs::read_to_string(goldens().join("claude-run-new.json")).unwrap()).unwrap();
    let steps = |r: &[Value]| r.iter().filter(|r| r["status"].is_null()).cloned().collect::<Vec<_>>();
    assert_eq!(steps(&reports), steps(claude["reports"].as_array().unwrap()));
    let got = json!({"wake": woke, "reports": reports, "calls": c.calls(), "inputs": c.inputs(),
                     "mcp": c.files_in(&c.dir.path("agents-mcp"))});
    c.check("manifest-claude-stream", got);
}

/// Loupe's real OpenCode 2.2.1 captures: two wakes in the same explicit session,
/// both returning completed text without a final step_finish event.
#[tokio::test]
async fn manifest_opencode_runs_once_per_wake_and_resumes_its_own_session() {
    let manifest = r#"
[extension]
id = "opencode"
name = "OpenCode"
version = "0.1.0"
[harness]
binaries = ["opencode"]
protocol = "opencode-stream"
home_env = "HOME"
[harness.install]
from = "npm"
package = "opencode-fixture"
[harness.run]
args = ["run", "--standalone", "--format", "json", "{session}", "--auto", "{model}", "{prompt}"]
model = ["-m", "{value}"]
new_session = ["--session", "{value}"]
resume = ["--session", "{value}"]
"#;
    let mut c = Case::start(Setup {
        tag: "opencode-wakes",
        handle: "ocoder",
        allow: "",
        plan: &["opencode-s1", "opencode-s2"],
        behaviours: false,
        codex_home: None,
        flags: &[],
        manifests: &[("opencode", manifest, "opencode")],
    })
    .await;
    const SESSION: &str = "edc72f1f-c5f6-48bf-b521-32ce3c3751ab";
    for (index, how) in ["new", "resume"].into_iter().enumerate() {
        let run = 920 + index as i64;
        let mut w = wake("ocoder", run, "opencode", &c.work(), (SESSION, how), "Check this.");
        w["model"] = json!("zai-coding-plan/glm-5.3");
        c.send(100 + index as i64, "agent.wake", w);
        assert_eq!(c.report(100 + index as i64).await["status"], "done");
        let reports = c.run_reports(run, async |_: &Case, _| {}).await;
        let final_report = reports.last().unwrap();
        assert_eq!(final_report["status"], "done");
        assert_eq!(final_report["summary"], ["OK", "walnut"][index]);
        assert!(final_report["context_tokens"].is_null(), "the capture has no token counts");
    }
    let calls = c.calls();
    assert_eq!(calls.len(), 2);
    for call in calls {
        assert_eq!(
            call["args"],
            json!([
                "run",
                "--standalone",
                "--format",
                "json",
                "--session",
                format!("ses_{SESSION}"),
                "--auto",
                "-m",
                "zai-coding-plan/glm-5.3",
                "Check this."
            ])
        );
    }
    assert!(c.inputs().is_empty(), "each wake takes its prompt in argv");
}

/// Patchbay's real Mistral Vibe 3.1.0 captures (5 Nov 2026, mac-m4): a new session told to remember "walnut", then
/// the same session resumed, recalling it and running `echo hi`. Each ends with the export.json Vibe wrote, its
/// effective config left out (streams/vibe-source.md). Core names the agent's session itself and Vibe can't take
/// that name, so the second wake resumes Vibe's own session for it. A third finds that session gone ("Session not
/// found"), and the fourth starts a new one rather than failing the same way.
#[tokio::test]
async fn manifest_vibe_runs_once_per_wake_resumes_its_session_and_ends_from_its_export() {
    let manifest = r#"
[extension]
id = "vibe"
name = "Mistral Vibe"
version = "0.1.0"
[harness]
binaries = ["vibe"]
protocol = "vibe-stream"
home_env = "HOME"
api_keys = ["MISTRAL_API_KEY"]
[harness.install]
from = "pypi"
package = "vibe-fixture"
[harness.run]
args = ["-p", "{prompt}", "--output", "streaming", "--output-dir", "{home}/.vibe/run", "--trust", "{session}", "{model}", "{permissions}"]
resume = ["--resume", "{value}"]
model = ["--model", "{value}"]
[harness.run.env]
VIBE_HOME = "{home}/.vibe"
[harness.run.permissions]
default = ["--agent", "auto-approve"]
auto = ["--agent", "auto-approve"]
"#;
    let mut c = Case::start(Setup {
        tag: "vibe-wakes",
        handle: "vibes",
        allow: "",
        plan: &["vibe-s1", "vibe-s2", "vibe-unsaved", "vibe-s1"],
        behaviours: false,
        codex_home: None,
        flags: &[],
        manifests: &[("vibe", manifest, "vibe")],
    })
    .await;
    // core's id for the agent's session (waking.py's uuid5), and the one Vibe made for it
    const CORE: &str = "03f34556-0441-5571-bee2-32bf433ad907";
    const SESSION: &str = "d6b3268a-9bcc-754f-d11e-5cac6d663ca2";
    for (index, how) in ["new", "resume", "resume", "resume"].into_iter().enumerate() {
        let run = 940 + index as i64;
        let mut w = wake("vibes", run, "vibe", &c.work(), (CORE, how), "Check this.");
        w["model"] = json!("devstral-2");
        c.send(120 + index as i64, "agent.wake", w);
        assert_eq!(c.report(120 + index as i64).await["status"], "done");
        let reports = c.run_reports(run, async |_: &Case, _| {}).await;
        let final_report = reports.last().unwrap();
        if index == 2 {
            assert_eq!(final_report["status"], "failed");
            assert_eq!(final_report["error"], format!("Session not found: {SESSION}"));
            continue;
        }
        assert_eq!(final_report["status"], "done");
        assert_eq!(final_report["summary"], ["OK", "walnut\nwalnut\nIt printed: hi", "", "OK"][index]);
        // Vibe's export says each run's own cost (the node rounds to a millionth of a dollar)
        let cost = final_report["cost_usd"].as_f64().expect("its cost");
        assert!((cost - [0.0079275, 0.0103911, 0.0, 0.0079275][index]).abs() < 1e-6, "{cost}");
    }
    let calls = c.calls();
    assert_eq!(calls.len(), 4);
    let out = |call: &Value| {
        let args = call["args"].as_array().unwrap();
        let at = args.iter().position(|a| a == "--output-dir").unwrap();
        args[at + 1].as_str().unwrap().to_string()
    };
    for (index, call) in calls.iter().enumerate() {
        // never core's id: Vibe's own while it has it, else a new session
        let session: &[&str] = if matches!(index, 1 | 2) { &["--resume", SESSION] } else { &[] };
        let dir = out(call);
        let want: Vec<Value> = ["-p", "Check this.", "--output", "streaming", "--output-dir", dir.as_str(), "--trust"]
            .into_iter()
            .chain(session.iter().copied())
            .chain(["--model", "devstral-2", "--agent", "auto-approve"])
            .map(|a| json!(a))
            .collect();
        assert_eq!(call["args"], json!(want));
        assert!(dir.ends_with("homes/vibe/vibes/.vibe/run"), "{dir}");
        assert!(call["env"]["VIBE_HOME"].as_str().unwrap().ends_with("homes/vibe/vibes/.vibe"));
        // the harness records a key the node took out of the run's environment as null
        assert_eq!(call["env"].get("MISTRAL_API_KEY"), Some(&Value::Null), "the node's own key never reaches a run");
    }
    assert!(c.inputs().is_empty(), "each wake takes its prompt in argv");
}
