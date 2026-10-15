//! `pointman mcp-servers add | list | edit | remove | sign-in | import` (James, thread 9927 [10559]; thread
//! 10562): the real binary against a stand-in core, as tests/cli_secrets.rs does for the vault. Each test
//! has its own HOME, so `import` reads a ~/.claude.json made here, never the person's. What matters most:
//! a header's value never reaches core's server record or the terminal, only a sealed secret.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

const PERSON: &str = "person-token";
const VALUE: &str = "lin_api_not_for_core_0123";

#[derive(Debug, Clone)]
struct Got {
    method: String,
    path: String,
    auth: String,
    body: Value,
    raw: String,
}

/// A stand-in core on 127.0.0.1 that answers each request with the next (status, body) in order.
struct Core {
    url: String,
    got: Arc<Mutex<Vec<Got>>>,
}

impl Core {
    fn start(answers: Vec<(u16, Value)>) -> Core {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let got = Arc::new(Mutex::new(vec![]));
        let seen = got.clone();
        std::thread::spawn(move || {
            for (stream, (status, answer)) in listener.incoming().zip(answers) {
                let mut stream = stream.unwrap();
                let mut r = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                let mut parts = line.split_whitespace();
                let (method, path) = (parts.next().unwrap().to_string(), parts.next().unwrap().to_string());
                let (mut len, mut auth) = (0usize, String::new());
                loop {
                    let mut h = String::new();
                    r.read_line(&mut h).unwrap();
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
                r.read_exact(&mut buf).unwrap();
                let raw = String::from_utf8_lossy(&buf).into_owned();
                let body = serde_json::from_slice(&buf).unwrap_or(Value::Null);
                seen.lock().unwrap().push(Got { method, path, auth, body, raw });
                let out = answer.to_string();
                write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}",
                    out.len()
                )
                .unwrap();
            }
        });
        Core { url, got }
    }

    fn got(&self) -> Vec<Got> {
        self.got.lock().unwrap().clone()
    }

    fn calls(&self) -> Vec<String> {
        self.got().iter().map(|g| format!("{} {}", g.method, g.path)).collect()
    }
}

/// A HOME of its own for one test, with an agent.toml pointing at `core` that keeps the person's token
/// (so nothing here asks the Keychain or a terminal).
fn scratch(name: &str, core: &Core) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pointman-mcpcli-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("agent.toml"),
        format!(
            "server = \"{}\"\ntoken = \"machine-token\"\nroot = \"~\"\nname = \"studio\"\nadmin_token = \"{PERSON}\"\n",
            core.url
        ),
    )
    .unwrap();
    dir
}

fn pointman(home: &Path, args: &[&str], env: &[(&str, &str)]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_pointman"))
        .args(args)
        .env("HOME", home)
        .env("POINTMAN_AGENT_CONFIG", home.join("agent.toml"))
        .env_remove("MB_AGENT_CONFIG")
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn me() -> (u16, Value) {
    (200, json!({"handle": "james", "workspaces": [{"id": "ws_1"}]}))
}

fn linear() -> Value {
    json!({"name": "linear", "transport": "http", "url": "https://mcp.linear.app/mcp", "auth": "oauth",
           "headers": {}, "agents": "all", "nodes": "all", "signed_in": {"studio": true, "nixos": false}})
}

fn grafana() -> Value {
    json!({"name": "grafana", "transport": "stdio", "command": "uvx", "args": ["mcp-grafana"], "auth": "none",
           "headers": {}, "env": {"GRAFANA_API_KEY": "secret:GRAFANA_KEY"}, "agents": ["scene"],
           "nodes": ["studio"], "signed_in": null})
}

#[test]
fn add_a_url_and_a_program() {
    let core = Core::start(vec![me(), (201, linear()), me(), (201, grafana())]);
    let home = scratch("add", &core);
    let out = pointman(&home, &["mcp-servers", "add", "linear", "https://mcp.linear.app/mcp", "--oauth"], &[]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        "Added linear: https://mcp.linear.app/mcp, oauth, for all agents on all nodes.\n\
         Each of its agents restarts with it when it's next idle.\n\
         Sign in on each machine its agents run on: pointman mcp-servers sign-in linear --machine <machine>\n"
    );
    // --args goes last: it takes every word after it, those that start with - too
    let out = pointman(
        &home,
        &[
            "mcp-servers",
            "add",
            "grafana",
            "--agents",
            "@scene",
            "--nodes",
            "studio",
            "--env",
            "GRAFANA_API_KEY=secret:GRAFANA_KEY",
            "--command",
            "uvx",
            "--args",
            "mcp-grafana",
            "--debug",
        ],
        &[],
    );
    assert!(out.status.success(), "{}", text(&out.stderr));
    let got = core.got();
    assert_eq!(
        core.calls(),
        ["GET /v1/me", "POST /v1/workspaces/ws_1/mcp-servers", "GET /v1/me", "POST /v1/workspaces/ws_1/mcp-servers"]
    );
    assert!(got.iter().all(|g| g.auth == format!("Bearer {PERSON}")), "as the person");
    assert_eq!(
        got[1].body,
        json!({"name": "linear", "transport": "http", "url": "https://mcp.linear.app/mcp", "headers": {},
               "auth": "oauth", "agents": "all", "nodes": "all"})
    );
    assert_eq!(
        got[3].body,
        json!({"name": "grafana", "transport": "stdio", "command": "uvx", "args": ["mcp-grafana", "--debug"],
               "env": {"GRAFANA_API_KEY": "secret:GRAFANA_KEY"}, "auth": "none", "agents": ["scene"],
               "nodes": ["studio"]})
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_value_on_the_command_line_is_refused_unsent_and_unsaid() {
    let core = Core::start(vec![]);
    let home = scratch("refused", &core);
    let header = format!("Authorization=Bearer {VALUE}");
    let out =
        pointman(&home, &["mcp-servers", "add", "linear", "https://mcp.linear.app/mcp", "--header", &header], &[]);
    assert!(!out.status.success());
    let said = format!("{}{}", text(&out.stdout), text(&out.stderr));
    assert!(said.contains("--header Authorization: its value goes in the vault, never on the command line"), "{said}");
    assert!(!said.contains(VALUE), "{said}");
    // and what core would refuse is said before asking it
    let out = pointman(
        &home,
        &["mcp-servers", "add", "linear", "https://mcp.linear.app/mcp", "--oauth", "--header", "A=secret:A"],
        &[],
    );
    assert!(!out.status.success());
    assert!(text(&out.stderr).contains("a server that signs in with OAuth has no headers"), "{}", text(&out.stderr));
    assert!(core.calls().is_empty(), "nothing sent: {:?}", core.calls());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn list_edit_and_remove() {
    let docs = json!({"name": "docs", "transport": "http", "url": "https://docs.example/mcp", "auth": "header",
                      "headers": {"Authorization": "secret:DOCS"}, "agents": [], "nodes": "all", "signed_in": null});
    let mut edited = docs.clone();
    edited["headers"] = json!({"Authorization": "secret:DOCS", "X-Team": "secret:TEAM"});
    edited["agents"] = json!(["scene", "loupe"]);
    let core = Core::start(vec![
        me(),
        (200, json!([linear(), grafana(), docs.clone()])),
        me(),
        (200, json!([linear(), grafana(), docs])),
        (200, edited),
        me(),
        (200, Value::Null),
        me(),
        (200, json!([])),
    ]);
    let home = scratch("list", &core);
    let out = pointman(&home, &["mcp-servers", "list"], &[]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        "NAME     WHERE                       AUTH                                AGENTS  NODES   SIGNED IN\n\
         linear   https://mcp.linear.app/mcp  oauth                               all     all     studio; not on nixos\n\
         grafana  uvx mcp-grafana             GRAFANA_API_KEY=secret:GRAFANA_KEY  @scene  studio  -\n\
         docs     https://docs.example/mcp    Authorization: secret:DOCS          none    all     -\n"
    );
    let out = pointman(
        &home,
        &["mcp-servers", "edit", "docs", "--header", "X-Team=secret:TEAM", "--agents", "scene,loupe"],
        &[],
    );
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        "Changed docs: https://docs.example/mcp, Authorization: secret:DOCS, X-Team: secret:TEAM, for @scene, @loupe on all nodes.\n\
         Each of its agents restarts with it when it's next idle.\n"
    );
    let out = pointman(&home, &["mcp-servers", "remove", "docs"], &[]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "Removed docs. Each agent it was for restarts without it when it's next idle.\n");
    let out = pointman(&home, &["mcp-servers", "list"], &[]);
    assert!(text(&out.stdout).starts_with("no MCP servers yet"), "{}", text(&out.stdout));
    assert_eq!(
        core.calls(),
        [
            "GET /v1/me",
            "GET /v1/workspaces/ws_1/mcp-servers",
            "GET /v1/me",
            "GET /v1/workspaces/ws_1/mcp-servers",
            "PATCH /v1/workspaces/ws_1/mcp-servers/docs",
            "GET /v1/me",
            "DELETE /v1/workspaces/ws_1/mcp-servers/docs",
            "GET /v1/me",
            "GET /v1/workspaces/ws_1/mcp-servers",
        ]
    );
    assert_eq!(
        core.got()[4].body,
        json!({"headers": {"Authorization": "secret:DOCS", "X-Team": "secret:TEAM"}, "agents": ["scene", "loupe"]}),
        "only what changed, the headers whole"
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn sign_in_prints_the_link() {
    let core = Core::start(vec![
        me(),
        (201, json!({"state": "open", "url": "https://mcp.linear.app/authorize?x=1", "job": "job_7"})),
        me(),
        (201, json!({"state": "starting", "job": "job_8"})),
        me(),
        (201, json!({"state": "failed", "job": "job_9", "error": "no node runs on nixos"})),
        me(),
        (409, json!({"error": {"code": "conflict", "message": "linear doesn't sign in with OAuth"}})),
    ]);
    let home = scratch("signin", &core);
    let out = pointman(&home, &["mcp-servers", "sign-in", "linear", "--machine", "studio"], &[]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        "Open this to sign in to linear on studio (on any device):\nhttps://mcp.linear.app/authorize?x=1\n\
         Once the page says you're in, pointman mcp-servers list shows it signed in.\n"
    );
    let out = pointman(&home, &["mcp-servers", "sign-in", "linear"], &[]);
    assert!(out.status.success());
    assert_eq!(text(&out.stdout), "The node is still making linear's sign-in link: run this again in a moment\n");
    let out = pointman(&home, &["mcp-servers", "sign-in", "linear", "--machine", "nixos"], &[]);
    assert!(!out.status.success());
    assert!(
        text(&out.stderr).contains("linear's sign-in on nixos failed: no node runs on nixos"),
        "{}",
        text(&out.stderr)
    );
    let out = pointman(&home, &["mcp-servers", "sign-in", "linear"], &[]);
    assert!(!out.status.success());
    assert!(text(&out.stderr).contains("409 linear doesn't sign in with OAuth"), "{}", text(&out.stderr));
    let got = core.got();
    assert_eq!(got[1].path, "/v1/workspaces/ws_1/mcp-servers/linear/sign-in");
    assert_eq!(got[1].body, json!({"machine": "studio"}));
    assert_eq!(got[3].body, json!({}));
    std::fs::remove_dir_all(home).unwrap();
}

/// ~/.claude.json as Claude Code keeps it: its own servers, a project's, and the board's.
fn claude_json(home: &Path) {
    let config = json!({
        "numStartups": 12,
        "mcpServers": {
            "pointman": {"type": "stdio", "command": "/Users/x/.local/bin/pointman", "args": ["mcp"]},
            "pointman-channel": {"type": "stdio", "command": "/Users/x/.local/bin/pointman", "args": ["channel"]},
            "Linear": {"type": "http", "url": "https://mcp.linear.app/mcp", "headers": {"Authorization": "Bearer ${LINEAR_KEY}"}},
            "fs": {"type": "stdio", "command": "npx", "args": ["-y", "@modelcontextprotocol/server-filesystem", "/tmp"], "env": {}},
            "old": {"type": "sse", "url": "https://old.example/sse"},
        },
        "projects": {"/Users/x/p": {"mcpServers": {"project-only": {"type": "http", "url": "https://p.example/mcp"}}}},
    });
    std::fs::write(home.join(".claude.json"), serde_json::to_vec_pretty(&config).unwrap()).unwrap();
}

#[test]
fn import_dry_run_changes_nothing() {
    let core = Core::start(vec![me(), (200, json!([])), (200, json!([]))]);
    let home = scratch("import-dry", &core);
    claude_json(&home);
    let before = std::fs::read(home.join(".claude.json")).unwrap();
    let out = pointman(&home, &["mcp-servers", "import", "--dry-run"], &[("LINEAR_KEY", VALUE)]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        "pointman: skipped, the board's own (every node gives it to its agents)\n\
         pointman-channel: skipped, the board's own (every node gives it to its agents)\n\
         linear (from Linear): would add, https://mcp.linear.app/mcp, Authorization: secret:MCP_LINEAR_AUTHORIZATION, for the agents granted it today on studio\n\
         \x20 would store its Authorization header's value as the secret MCP_LINEAR_AUTHORIZATION (not shown)\n\
         \x20 Its tools are mcp__linear__… now, not mcp__Linear__…\n\
         fs: would add, npx -y @modelcontextprotocol/server-filesystem /tmp, no sign-in, for the agents granted it today on studio\n\
         old: skipped, it's sse, and core's servers are http or stdio\n\
         Nothing was changed (--dry-run).\n"
    );
    assert_eq!(core.calls(), ["GET /v1/me", "GET /v1/workspaces/ws_1/mcp-servers", "GET /v1/workspaces/ws_1/secrets"]);
    assert!(!text(&out.stdout).contains(VALUE) && !text(&out.stderr).contains(VALUE));
    assert_eq!(std::fs::read(home.join(".claude.json")).unwrap(), before);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn import_seals_each_value_here_and_core_never_has_it() {
    let keys = std::env::temp_dir().join(format!("pointman-mcpcli-keys-{}", std::process::id()));
    std::fs::create_dir_all(&keys).unwrap();
    let key = pointman_vault::MachineKey::load(&keys.join("studio.key")).unwrap();
    let core = Core::start(vec![
        me(),
        (200, json!([{"name": "fs", "transport": "stdio", "command": "npx", "args": [], "auth": "none"}])),
        (200, json!([{"name": "OTHER", "version": 1}])),
        (
            201,
            json!({"id": "sec_MCP_LINEAR_AUTHORIZATION_41", "item": "MCP_LINEAR_AUTHORIZATION", "version": 1,
                     "seal_to": [{"machine": "studio", "key": key.public_key()}]}),
        ),
        (200, json!({})),
        (201, json!({"name": "linear", "agents": ["cairn"]})),
    ]);
    let home = scratch("import", &core);
    claude_json(&home);
    let out = pointman(&home, &["mcp-servers", "import"], &[("LINEAR_KEY", VALUE)]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        "pointman: skipped, the board's own (every node gives it to its agents)\n\
         pointman-channel: skipped, the board's own (every node gives it to its agents)\n\
         linear (from Linear): added, https://mcp.linear.app/mcp, Authorization: secret:MCP_LINEAR_AUTHORIZATION, for @cairn on studio\n\
         \x20 Stored MCP_LINEAR_AUTHORIZATION (version 1), sealed to studio. Core never had the value.\n\
         \x20 Its tools are mcp__linear__… now, not mcp__Linear__…\n\
         fs: skipped, core has it already\n\
         old: skipped, it's sse, and core's servers are http or stdio\n\
         ~/.claude.json is as it was: your own Claude Code sessions still use it, and agents now get core's.\n"
    );
    assert_eq!(
        core.calls(),
        [
            "GET /v1/me",
            "GET /v1/workspaces/ws_1/mcp-servers",
            "GET /v1/workspaces/ws_1/secrets",
            "POST /v1/workspaces/ws_1/secrets",
            "PUT /v1/workspaces/ws_1/secrets/sec_MCP_LINEAR_AUTHORIZATION_41/seals",
            "POST /v1/workspaces/ws_1/mcp-servers",
        ]
    );
    let got = core.got();
    assert_eq!(
        got[3].body,
        json!({"name": "MCP_LINEAR_AUTHORIZATION", "access": [],
               "note": "the Authorization header of the MCP server linear (pointman mcp-servers import)"})
    );
    // the sealed copy opens with the machine's key, bound to its version, to the whole header's value
    let sealed = got[4].body["seals"][0]["sealed"].as_str().unwrap();
    let opened = pointman_vault::unseal(sealed, &key, 41).unwrap();
    assert_eq!(
        pointman_vault::environment(&opened).unwrap(),
        [("MCP_LINEAR_AUTHORIZATION".into(), format!("Bearer {VALUE}"))]
    );
    assert_eq!(
        got[5].body,
        json!({"name": "linear", "transport": "http", "url": "https://mcp.linear.app/mcp", "auth": "header",
               "headers": {"Authorization": "secret:MCP_LINEAR_AUTHORIZATION"}, "nodes": ["studio"]}),
        "no agents: core gives it to those granted it today"
    );
    for g in &got {
        assert!(!g.raw.contains(VALUE), "{} {} carried the value", g.method, g.path);
    }
    assert!(!text(&out.stdout).contains(VALUE) && !text(&out.stderr).contains(VALUE));
    std::fs::remove_dir_all(home).unwrap();
    std::fs::remove_dir_all(keys).unwrap();
}

#[test]
fn import_says_what_core_refused_and_goes_on() {
    let core = Core::start(vec![
        me(),
        (200, json!([])),
        (200, json!([])),
        (409, json!({"error": {"code": "conflict", "message": "fs is an extension's name in this workspace"}})),
        (201, json!({"name": "web", "agents": []})),
    ]);
    let home = scratch("import-refused", &core);
    std::fs::write(
        home.join(".claude.json"),
        json!({"mcpServers": {"fs": {"command": "npx", "args": ["fs"]}, "web": {"url": "https://web.example/mcp"}}})
            .to_string(),
    )
    .unwrap();
    let out = pointman(&home, &["mcp-servers", "import", "--nodes", "all"], &[]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
    assert!(
        text(&out.stdout).contains(
            "fs: not added: POST /v1/workspaces/ws_1/mcp-servers: 409 fs is an extension's name in this workspace"
        ),
        "{}",
        text(&out.stdout)
    );
    assert_eq!(core.got()[3].body.get("agents"), None, "core gives it to those granted it");
    assert_eq!(core.got()[3].body["nodes"], "all");
    // core gave the next one to nobody (no grants): said, with how to give it
    assert!(
        text(&out.stdout).contains(
            "web: added, https://web.example/mcp, no sign-in, for no agents yet on all nodes\n  \
             No agent was granted it: pointman mcp-servers edit web --agents all (or handles)\n"
        ),
        "{}",
        text(&out.stdout)
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn import_with_no_claude_json() {
    let core = Core::start(vec![]);
    let home = scratch("import-none", &core);
    let out = pointman(&home, &["mcp-servers", "import"], &[]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "No ~/.claude.json here, so nothing to import\n");
    assert!(core.calls().is_empty());
    std::fs::remove_dir_all(home).unwrap();
}

/// `pointman spawn` of an agent on this node opens Claude Code with the workspace's servers for it from core, as
/// the node's woken runs get them, each secret opened with this machine's key; never one from ~/.claude.json
/// (thread 10562 [10738]). Claude Code here is a script that keeps what it was given.
#[test]
fn spawn_here_opens_with_cores_servers_alone() {
    let state = std::env::temp_dir().join(format!("pointman-mcpcli-spawn-state-{}", std::process::id()));
    std::fs::create_dir_all(&state).unwrap();
    let key = pointman_vault::MachineKey::load(&state.join("secret.key")).unwrap();
    let payload = json!({"kind": "env", "vars": {"LINEAR_KEY": format!("Bearer {VALUE}")}}).to_string();
    let sealed = pointman_vault::seal(payload.as_bytes(), &key.public_key(), 41, false).unwrap();
    let core = Core::start(vec![(
        200,
        json!({"servers": [
            {"name": "linear", "transport": "http", "url": "https://mcp.linear.app/mcp", "auth": "header",
             "headers": {"Authorization": "secret:LINEAR_KEY"},
             "secrets": {"LINEAR_KEY": {"secret_id": 41, "sealed": sealed}}, "agents": ["scene"]},
            {"name": "docs", "transport": "http", "url": "https://docs.example/mcp", "auth": "none", "agents": ["cairn"]},
        ]}),
    )]);
    let home = scratch("spawn", &core);
    let folder = home.join("scene");
    std::fs::create_dir_all(&folder).unwrap();
    let kept = home.join("kept");
    let claude = home.join("claude");
    std::fs::write(
        &claude,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > {kept}.argv\nwhile [ $# -gt 0 ]; do [ \"$1\" = --mcp-config ] && cp \"$2\" \
             {kept}.json; shift; done\n",
            kept = kept.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&claude, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    std::fs::write(
        home.join("wake.toml"),
        format!(
            "claude = \"{}\"\n[[agents]]\nhandle = \"scene\"\ndir = \"{}\"\nmcp_servers = [\"spacesheep\"]\n",
            claude.display(),
            folder.display()
        ),
    )
    .unwrap();
    // the machine's Claude Code config: @scene's board entry, and a spacesheep wake.toml names
    std::fs::write(
        home.join(".claude.json"),
        json!({"mcpServers": {
            "message-board": {"type": "http", "url": format!("{}/mcp", core.url), "headers": {"Authorization": "Bearer scene-token"}},
            "spacesheep": {"type": "http", "url": "https://s/mcp"},
        }})
        .to_string(),
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_pointman"))
        .args(["spawn", "scene"])
        .env("HOME", &home)
        .env("PATH", "/usr/bin:/bin")
        .env("POINTMAN_AGENT_CONFIG", home.join("agent.toml"))
        .env("POINTMAN_WAKE_CONFIG", home.join("wake.toml"))
        .env("POINTMAN_AGENT_STATE", &state)
        .env("POINTMAN_NODE_SOCKET", home.join("mcp.sock"))
        .env_remove("MB_AGENT_CONFIG")
        .env_remove("MB_WAKE_CONFIG")
        .env_remove("MB_AGENT_STATE")
        .env_remove("MB_NODE_SOCKET")
        .env_remove("XDG_CONFIG_HOME")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(out.status.success(), "{}{}", text(&out.stdout), text(&out.stderr));
    let got = core.got();
    assert_eq!(core.calls(), ["GET /v1/node/agent/mcp-servers?machine=studio"]);
    assert_eq!(got[0].auth, "Bearer machine-token", "as the node asks, with its token");
    let config: Value = serde_json::from_str(&std::fs::read_to_string(kept.with_extension("json")).unwrap()).unwrap();
    let names: Vec<&String> = config["mcpServers"].as_object().unwrap().keys().collect();
    assert_eq!(names, ["linear", "pointman"], "core's for @scene, not cairn's docs or the machine's spacesheep");
    assert_eq!(
        config["mcpServers"]["linear"],
        json!({"type": "http", "url": "https://mcp.linear.app/mcp", "headers": {"Authorization": format!("Bearer {VALUE}")}})
    );
    let argv = std::fs::read_to_string(kept.with_extension("argv")).unwrap();
    assert!(!argv.contains(VALUE), "the value is only in the session's own file");
    assert!(!text(&out.stdout).contains(VALUE) && !text(&out.stderr).contains(VALUE));
    std::fs::remove_dir_all(home).unwrap();
    std::fs::remove_dir_all(state).unwrap();
}
