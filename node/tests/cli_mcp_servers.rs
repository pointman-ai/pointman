//! MCP servers as extensions (James, thread 10562 [10776]; the interface in [10785], [10804]): `pointman add <name>
//! --url|--command`, `list`, `remove`, `sign-in`, `agent <handle> add|remove` and `import-mcp`, the real binary against a
//! stand-in core, as tests/cli_secrets.rs does for the vault. Each test has its own HOME, so `import-mcp` reads a
//! ~/.claude.json made here, never the person's. What matters most: a header's value never reaches core's record or
//! the terminal, only a sealed secret.

// Unix only for now: these drive the node through its Unix socket, signals and sh stand-ins (MB-359).
#![cfg(unix)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

mod approver;
use approver::Approver;

const TOKEN: &str = "machine-token";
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

/// A HOME of its own for one test, with an agent.toml pointing at `core`, and its node (a stand-in) approving
/// each card, whose calls go to `core` as the person.
fn scratch(_name: &str, core: &Core) -> PathBuf {
    with_node(core).0
}

fn with_node(core: &Core) -> (PathBuf, Approver) {
    let dir = approver::short_home();
    std::fs::write(
        dir.join("agent.toml"),
        format!("server = \"{}\"\ntoken = \"{TOKEN}\"\nroot = \"~\"\nname = \"studio\"\n", core.url),
    )
    .unwrap();
    let node = Approver::start(&dir, &core.url, PERSON);
    (dir, node)
}

fn pointman(home: &Path, args: &[&str], env: &[(&str, &str)]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_pointman"))
        // a person's terminal: an agent's run (MB_RUN_ID) never acts as them
        .env_remove("MB_RUN_ID")
        .env_remove("POINTMAN_RUN_ID")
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
    (200, json!({"me": {"handle": "james", "workspaces": [{"id": "ws_1"}]}}))
}

/// The workspace's extensions as ListExtensions answers, in protobuf's standard JSON: the agents they name linked.
fn listed(extensions: Vec<Value>) -> (u16, Value) {
    let members = json!([{"id": "mem_3", "kind": "KIND_AGENT", "handle": "scene"},
                         {"id": "mem_9", "kind": "KIND_AGENT", "handle": "loupe"}]);
    (200, json!({"extensions": extensions, "linked": {"members": members}}))
}

/// An MCP server as the workspace has it: an extension of kind mcp, the server in it.
fn mcp(server: Value) -> Value {
    let name = server["name"]["id"].clone();
    json!({"id": name, "name": name, "kind": "KIND_MCP", "state": "STATE_READY", "mcpServer": server})
}

fn linear() -> Value {
    json!({"name": {"id": "linear"}, "transport": "TRANSPORT_HTTP", "url": "https://mcp.linear.app/mcp",
           "oauth": true, "scope": {"all": true}, "agents": [{"id": "mem_3"}], "signedIn": [{"name": "studio"}]})
}

fn grafana() -> Value {
    json!({"name": {"id": "grafana"}, "transport": "TRANSPORT_STDIO", "command": "uvx", "args": ["mcp-grafana"],
           "env": {"GRAFANA_API_KEY": "secret:GRAFANA_KEY"}, "scope": {"machines": [{"name": "studio"}]}})
}

fn docs() -> Value {
    json!({"name": {"id": "docs"}, "transport": "TRANSPORT_HTTP", "url": "https://docs.example/mcp",
           "headers": {"Authorization": "secret:DOCS"}, "scope": {"all": true},
           "agents": [{"id": "mem_3"}, {"id": "mem_9"}]})
}

fn rota() -> Value {
    json!({"id": "rota", "name": "Rota", "kind": "KIND_EXTENSION", "runsIn": "RUNS_IN_NODE",
           "state": "STATE_READY",
           "nodes": [{"node": {"id": "node_1"}, "machine": {"name": "studio"}, "state": "running",
                      "version": "0.13.0"}]})
}

fn ws() -> Value {
    json!({"id": "ws_1"})
}

#[test]
fn add_a_url_and_a_program() {
    let core = Core::start(vec![
        me(),
        listed(vec![rota()]),
        (201, json!({"mcpServer": linear()})),
        me(),
        listed(vec![rota()]),
        (201, json!({"mcpServer": grafana()})),
        me(),
        listed(vec![rota()]),
    ]);
    let (home, node) = with_node(&core);
    let out = pointman(&home, &["add", "linear", "--url", "https://mcp.linear.app/mcp", "--oauth"], &[]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        "Added linear: https://mcp.linear.app/mcp, OAuth, on all nodes, for no agents yet.\n\
         No agent has it yet: pm agent <handle> add linear\n\
         Sign in once for every node it's on: pm sign-in linear\n"
    );
    // --args goes last: it takes every word after it, those that start with - too
    let out = pointman(
        &home,
        &[
            "add",
            "grafana",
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
    assert_eq!(
        text(&out.stdout),
        "Added grafana: uvx mcp-grafana --debug, GRAFANA_API_KEY=secret:GRAFANA_KEY, on studio, for no agents yet.\n\
         No agent has it yet: pm agent <handle> add grafana\n"
    );
    // a name the catalogue has for an extension isn't an MCP server's
    let out = pointman(&home, &["add", "rota", "--url", "https://x/mcp"], &[]);
    assert!(!out.status.success());
    assert!(
        text(&out.stderr).contains("rota is one of the catalogue's extensions, not an MCP server"),
        "{}",
        text(&out.stderr)
    );
    let got = core.got();
    assert_eq!(
        core.calls(),
        [
            "GET /v1/me",
            "GET /v1/workspaces/ws_1/extensions",
            "POST /v1/workspaces/ws_1/mcp-servers",
            "GET /v1/me",
            "GET /v1/workspaces/ws_1/extensions",
            "POST /v1/workspaces/ws_1/mcp-servers",
            "GET /v1/me",
            "GET /v1/workspaces/ws_1/extensions",
        ]
    );
    // every call this machine's node's, the changes too: nothing to approve (James, thread 649 [12177])
    assert!(
        got.iter().all(|g| g.auth == format!("Bearer {TOKEN}")),
        "{:?}",
        got.iter().map(|g| &g.auth).collect::<Vec<_>>()
    );
    assert!(node.cards().is_empty(), "{:?}", node.cards());
    assert_eq!(
        got[2].body,
        json!({"workspace": ws(), "name": "linear",
               "mcpServer": {"transport": "TRANSPORT_HTTP", "oauth": true, "url": "https://mcp.linear.app/mcp",
                             "headers": {}}})
    );
    assert_eq!(
        got[5].body,
        json!({"workspace": ws(), "name": "grafana",
               "mcpServer": {"transport": "TRANSPORT_STDIO", "oauth": false, "command": "uvx",
                             "args": ["mcp-grafana", "--debug"], "env": {"GRAFANA_API_KEY": "secret:GRAFANA_KEY"},
                             "scope": {"machines": [{"name": "studio"}]}}})
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_value_on_the_command_line_is_refused_unsent_and_unsaid() {
    let core = Core::start(vec![]);
    let home = scratch("refused", &core);
    let header = format!("Authorization=Bearer {VALUE}");
    let out = pointman(&home, &["add", "linear", "--url", "https://mcp.linear.app/mcp", "--header", &header], &[]);
    assert!(!out.status.success());
    let said = format!("{}{}", text(&out.stdout), text(&out.stderr));
    assert!(said.contains("--header Authorization: its value goes in the vault, never on the command line"), "{said}");
    assert!(!said.contains(VALUE), "{said}");
    // and what core would refuse is said before asking it
    let out = pointman(
        &home,
        &["add", "linear", "--url", "https://mcp.linear.app/mcp", "--oauth", "--header", "A=secret:A"],
        &[],
    );
    assert!(!out.status.success());
    assert!(text(&out.stderr).contains("a server that signs in with OAuth has no headers"), "{}", text(&out.stderr));
    let out = pointman(&home, &["add", "grafana", "--command", "uvx", "--header", "A=secret:A"], &[]);
    assert!(text(&out.stderr).contains("a program has no headers"), "{}", text(&out.stderr));
    assert!(core.calls().is_empty(), "nothing sent: {:?}", core.calls());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn listed_among_the_extensions_changed_granted_and_removed() {
    let core = Core::start(vec![
        // list, with the node's token
        me(),
        listed(vec![rota(), mcp(linear()), mcp(grafana())]),
        // add again: a change
        me(),
        listed(vec![rota(), mcp(docs())]),
        (200, json!({"mcpServer": docs()})),
        // an agent given it, as /agent does it
        me(),
        (200, json!({"reply": "**scene** has the linear MCP server now: its session restarts with it when idle."})),
        // one that core turns down
        me(),
        (400, json!({"error": {"code": "invalid_request", "message": "there's no agent @nobody here"}})),
        // a claude.ai connector taken away
        me(),
        (200, json!({"reply": "**scene** no longer has claude.ai Gmail: its session restarts without it."})),
        // remove: from every node, so --nodes is refused before you're asked
        me(),
        listed(vec![mcp(docs())]),
        me(),
        listed(vec![mcp(docs())]),
        (200, json!({})),
    ]);
    let home = scratch("list", &core);
    let out = pointman(&home, &["list"], &[]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        format!(
            "{:<20} {:<10} ready\n{:<20} on studio: running (0.13.0)\n\
             {:<20} {:<10} signed in\n{:<20} https://mcp.linear.app/mcp, OAuth, on all nodes, for @scene\n\
             {:<20} your sign-in is on studio\n\
             {:<20} {:<10} ready\n{:<20} uvx mcp-grafana, GRAFANA_API_KEY=secret:GRAFANA_KEY, on studio, for no agents yet\n",
            "Rota", "node", "", "linear", "mcp", "", "", "grafana", "mcp", ""
        )
    );
    let out = pointman(&home, &["add", "docs", "--header", "X-Team=secret:TEAM"], &[]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        "Changed docs: https://docs.example/mcp, Authorization: secret:DOCS, X-Team: secret:TEAM, on all nodes, for \
         @scene, @loupe.\nEach agent it's for restarts with it when it's next idle.\n"
    );
    let out = pointman(&home, &["agent", "@scene", "add", "linear"], &[]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "scene has the linear MCP server now: its session restarts with it when idle.\n");
    let out = pointman(&home, &["agent", "nobody", "add", "linear"], &[]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("server: there's no agent @nobody here"), "{}", text(&out.stderr));
    let out = pointman(&home, &["agent", "scene", "remove", "claude.ai", "Gmail"], &[]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "scene no longer has claude.ai Gmail: its session restarts without it.\n");
    let out = pointman(&home, &["remove", "docs", "--nodes", "studio"], &[]);
    assert!(!out.status.success());
    assert!(text(&out.stderr).contains("an MCP server goes from every node"), "{}", text(&out.stderr));
    let out = pointman(&home, &["remove", "docs"], &[]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "Removed docs. Each agent it was for restarts without it when it's next idle.\n");
    assert_eq!(
        core.calls(),
        [
            "GET /v1/me",
            "GET /v1/workspaces/ws_1/extensions",
            "GET /v1/me",
            "GET /v1/workspaces/ws_1/extensions",
            "PATCH /v1/workspaces/ws_1/mcp-servers/docs",
            "GET /v1/me",
            "POST /v1/workspaces/ws_1/commands/agent:run",
            "GET /v1/me",
            "POST /v1/workspaces/ws_1/commands/agent:run",
            "GET /v1/me",
            "POST /v1/workspaces/ws_1/commands/agent:run",
            "GET /v1/me",
            "GET /v1/workspaces/ws_1/extensions",
            "GET /v1/me",
            "GET /v1/workspaces/ws_1/extensions",
            "DELETE /v1/workspaces/ws_1/mcp-servers/docs",
        ]
    );
    let got = core.got();
    assert_eq!(
        (got[0].auth.as_str(), got[1].auth.as_str()),
        ("Bearer machine-token", "Bearer machine-token"),
        "list: the node's own"
    );
    assert_eq!(
        got[4].body,
        json!({"workspace": ws(), "mcpServer": {"id": "docs"},
               "changes": {"transport": "TRANSPORT_HTTP", "oauth": false, "url": "https://docs.example/mcp",
                           "headers": {"Authorization": "secret:DOCS", "X-Team": "secret:TEAM"},
                           "scope": {"all": true}},
               "updateMask": "transport,url,command,args,oauth,headers,env,scope"}),
        "the record whole, where it is as it was, its grants left to core"
    );
    assert_eq!(got[15].auth, format!("Bearer {TOKEN}"), "removed as this machine's node");
    assert_eq!(got[6].auth, format!("Bearer {PERSON}"), "a grant is yours");
    assert_eq!(got[6].body, json!({"workspace": ws(), "command": "agent", "args": "scene add linear"}));
    assert_eq!(
        got[10].body,
        json!({"workspace": ws(), "command": "agent", "args": "scene remove claude.ai Gmail"}),
        "a connector's name as typed"
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn sign_in_once_for_every_node() {
    let core = Core::start(vec![
        me(),
        (201, json!({"signIn": {"state": "STATE_OPEN", "url": "https://mcp.linear.app/authorize?x=1"}})),
        me(),
        (201, json!({"signIn": {"state": "STATE_STARTING"}})),
        me(),
        (201, json!({"signIn": {"state": "STATE_FAILED", "error": "no node runs on nixos"}})),
        me(),
        (409, json!({"error": {"code": "conflict", "message": "linear doesn't sign in with OAuth"}})),
    ]);
    let home = scratch("signin", &core);
    let out = pointman(&home, &["sign-in", "linear"], &[]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        "Open this to sign in to linear (on any device):\nhttps://mcp.linear.app/authorize?x=1\n\
         Once the page says you're in, pm list shows it signed in.\n"
    );
    let out = pointman(&home, &["sign-in", "linear", "--nodes", "studio,nixos"], &[]);
    assert!(out.status.success());
    assert_eq!(text(&out.stdout), "linear's sign-in link is still being made: run this again in a moment\n");
    let out = pointman(&home, &["sign-in", "linear", "--nodes", "nixos"], &[]);
    assert!(!out.status.success());
    assert!(text(&out.stderr).contains("linear's sign-in failed: no node runs on nixos"), "{}", text(&out.stderr));
    let out = pointman(&home, &["sign-in", "linear"], &[]);
    assert!(!out.status.success());
    assert!(text(&out.stderr).contains("server: linear doesn't sign in with OAuth"), "{}", text(&out.stderr));
    let got = core.got();
    assert_eq!(got[1].path, "/v1/workspaces/ws_1/signIns");
    assert_eq!(got[1].body, json!({"workspace": ws(), "extension": {"id": "linear"}}), "every node");
    assert_eq!(
        got[3].body,
        json!({"workspace": ws(), "extension": {"id": "linear"},
               "nodes": [{"name": "studio"}, {"name": "nixos"}]})
    );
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
    let core = Core::start(vec![me(), listed(vec![rota()]), (200, json!({}))]);
    let home = scratch("import-dry", &core);
    claude_json(&home);
    let before = std::fs::read(home.join(".claude.json")).unwrap();
    let out = pointman(&home, &["import-mcp", "--dry-run"], &[("LINEAR_KEY", VALUE)]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        "pointman: skipped, the board's own (every node gives it to its agents)\n\
         pointman-channel: skipped, the board's own (every node gives it to its agents)\n\
         linear (from Linear): would add, https://mcp.linear.app/mcp, Authorization: secret:MCP_LINEAR_AUTHORIZATION, on all nodes, for no agents yet\n\
         \x20 would store its Authorization header's value as the secret MCP_LINEAR_AUTHORIZATION (not shown)\n\
         \x20 Its tools are mcp__linear__… now, not mcp__Linear__…\n\
         fs: would add, npx -y @modelcontextprotocol/server-filesystem /tmp, no sign-in, on all nodes, for no agents yet\n\
         old: skipped, it's sse, and core's servers are http or stdio\n\
         Nothing was changed (--dry-run).\n"
    );
    assert_eq!(
        core.calls(),
        ["GET /v1/me", "GET /v1/workspaces/ws_1/extensions", "GET /v1/workspaces/ws_1/secrets?limit=200"]
    );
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
        listed(vec![mcp(json!({"name": {"id": "fs"}, "transport": "TRANSPORT_STDIO", "command": "npx"}))]),
        (200, json!({"secrets": [{"name": "OTHER"}]})),
        (
            201,
            // its references with both halves, as core's answers give them (TYPES-20)
            json!({"secretVersion": {"id": "sec_41", "secret": {"id": "secret_1", "name": "MCP_LINEAR_AUTHORIZATION"},
                                     "version": 1},
                   "sealTo": [{"machine": {"id": "machine_6", "name": "studio"}, "key": key.public_key()}]}),
        ),
        (200, json!({"secret": {"name": "MCP_LINEAR_AUTHORIZATION"}})),
        (201, json!({"mcpServer": {"name": {"id": "linear"}, "transport": "TRANSPORT_HTTP"}})),
    ]);
    let home = scratch("import", &core);
    claude_json(&home);
    let out = pointman(&home, &["import-mcp"], &[("LINEAR_KEY", VALUE)]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        "pointman: skipped, the board's own (every node gives it to its agents)\n\
         pointman-channel: skipped, the board's own (every node gives it to its agents)\n\
         linear (from Linear): added, https://mcp.linear.app/mcp, Authorization: secret:MCP_LINEAR_AUTHORIZATION, on all nodes, for no agents yet\n\
         \x20 Stored MCP_LINEAR_AUTHORIZATION (version 1), sealed to studio. Core never had the value.\n\
         \x20 No agent has it yet: pm agent <handle> add linear\n\
         \x20 Its tools are mcp__linear__… now, not mcp__Linear__…\n\
         fs: skipped, the catalogue has one by that name already\n\
         old: skipped, it's sse, and core's servers are http or stdio\n\
         ~/.claude.json is as it was: your own Claude Code sessions still use it, and agents now get core's.\n"
    );
    assert_eq!(
        core.calls(),
        [
            "GET /v1/me",
            "GET /v1/workspaces/ws_1/extensions",
            "GET /v1/workspaces/ws_1/secrets?limit=200",
            "POST /v1/workspaces/ws_1/secrets/MCP_LINEAR_AUTHORIZATION/versions",
            "POST /v1/workspaces/ws_1/secrets/MCP_LINEAR_AUTHORIZATION/versions/sec_41:seal",
            "POST /v1/workspaces/ws_1/mcp-servers",
        ]
    );
    let got = core.got();
    assert_eq!(
        got[3].body,
        json!({"workspace": ws(), "secret": {"name": "MCP_LINEAR_AUTHORIZATION"}, "access": [],
               "note": "the Authorization header of the MCP server linear (pm import-mcp)"})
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
        json!({"workspace": ws(), "name": "linear",
               "mcpServer": {"transport": "TRANSPORT_HTTP", "url": "https://mcp.linear.app/mcp", "oauth": false,
                             "headers": {"Authorization": "secret:MCP_LINEAR_AUTHORIZATION"}}})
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
        listed(vec![]),
        (200, json!({})),
        (409, json!({"error": {"code": "conflict", "message": "fs is an extension's name in this workspace"}})),
        (201, json!({"mcpServer": {"name": {"id": "web"}, "transport": "TRANSPORT_HTTP"}})),
    ]);
    let home = scratch("import-refused", &core);
    std::fs::write(
        home.join(".claude.json"),
        json!({"mcpServers": {"fs": {"command": "npx", "args": ["fs"]}, "web": {"url": "https://web.example/mcp"}}})
            .to_string(),
    )
    .unwrap();
    let out = pointman(&home, &["import-mcp"], &[]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
    assert!(
        text(&out.stdout).contains("fs: not added: server: fs is an extension's name in this workspace"),
        "{}",
        text(&out.stdout)
    );
    assert_eq!(core.got()[3].body["mcpServer"].get("agents"), None, "grants are their own");
    assert_eq!(core.got()[3].body["mcpServer"].get("scope"), None, "unset when made: every node");
    assert!(
        text(&out.stdout).contains(
            "web: added, https://web.example/mcp, no sign-in, on all nodes, for no agents yet\n  \
             No agent has it yet: pm agent <handle> add web\n  If it signs in with OAuth: pm add web --oauth, then pm \
             sign-in web\n"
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
    let out = pointman(&home, &["import-mcp"], &[]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "No ~/.claude.json here, so nothing to import\n");
    assert!(core.calls().is_empty());
    std::fs::remove_dir_all(home).unwrap();
}

/// The old commands are gone, with no aliases (James's rule): `mcp-servers`, `agents grant|revoke`, and `grant`
/// and `revoke`, which `agent <handle> add|remove` replaced (thread 7431 [13773]).
#[test]
fn the_old_commands_are_gone() {
    let core = Core::start(vec![]);
    let home = scratch("old", &core);
    for args in [
        &["mcp-servers", "list"][..],
        &["agents", "grant", "scene", "linear"],
        &["agents", "revoke", "scene", "linear"],
        &["grant", "linear", "scene"],
        &["revoke", "linear", "scene"],
        &["list", "--all"],
    ] {
        let out = pointman(&home, args, &[]);
        assert!(!out.status.success(), "{args:?} still runs");
    }
    assert!(core.calls().is_empty());
    std::fs::remove_dir_all(home).unwrap();
}

/// `pointman mcp` is the sessions' plumbing, which Claude Code starts: the help never offers it to people, who add a
/// server with `add --url` (irohnix, thread 10562 [10850]); `mcp-servers` is the API's own calls (TYPES-8).
#[test]
fn the_help_says_mcp_once() {
    let core = Core::start(vec![]);
    let home = scratch("help", &core);
    let help = text(&pointman(&home, &["--help"], &[]).stdout);
    let commands: Vec<&str> = help.lines().filter_map(|l| l.split_whitespace().next()).collect();
    assert!(commands.contains(&"add") && commands.contains(&"sign-in"), "{help}");
    assert!(!commands.contains(&"mcp"), "{help}");
    assert!(pointman(&home, &["mcp", "--help"], &[]).status.success(), "still there for Claude Code");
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
    let core = Core::start(vec![
        (
            200,
            json!({"servers": [
                {"name": "linear", "transport": "http", "url": "https://mcp.linear.app/mcp", "auth": "header",
                 "headers": {"Authorization": "secret:LINEAR_KEY"},
                 "secrets": {"LINEAR_KEY": {"secret_id": 41, "sealed": sealed}}, "agents": ["scene"]},
                {"name": "docs", "transport": "http", "url": "https://docs.example/mcp", "auth": "none", "agents": ["cairn"]},
            ]}),
        ),
        (200, json!({"handle": "scene", "profile": null})),
    ]);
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
        // a person's terminal: an agent's run (MB_RUN_ID) never acts as them
        .env_remove("MB_RUN_ID")
        .env_remove("POINTMAN_RUN_ID")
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
    // and the profile it's spawned from (AP1, MB-399): none
    assert_eq!(
        core.calls(),
        ["GET /v1/node/agent/mcp-servers?machine=studio", "GET /v1/node/agents/scene?machine=studio"]
    );
    assert_eq!(got[0].auth, "Bearer machine-token", "as the node asks, with its token");
    assert_eq!(got[1].auth, "Bearer machine-token");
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

/// `pointman spawn` of an agent here spawned from a profile (AP1, MB-399; thread 7431 [13122]): core says which, asked
/// as the node, and the session has its persona ahead of the behaviours, its skills folder and its rules. A core with
/// no profile for it (a 404, as a core from before the route says) opens it without one, and says so.
#[test]
fn spawn_here_opens_with_its_profile() {
    for (answer, persona) in [((200, json!({"handle": "scene", "profile": "loupe"})), true), ((404, json!({})), false)]
    {
        let state = std::env::temp_dir().join(format!("pointman-mcpcli-profile-state-{}", std::process::id()));
        std::fs::create_dir_all(&state).unwrap();
        let core = Core::start(vec![(200, json!({"servers": []})), answer]);
        let home = scratch("profile", &core);
        let folder = home.join("scene");
        std::fs::create_dir_all(&folder).unwrap();
        let pkg = home.join(".local/share/message-board/extensions/loupe/0.3.0");
        std::fs::create_dir_all(pkg.join("skills")).unwrap();
        std::fs::write(
            pkg.join("extension.toml"),
            "[extension]\nid = \"loupe\"\nname = \"Loupe\"\nversion = \"0.3.0\"\n\n[agent]\npersona = \"AGENT.md\"\n\
             harnesses = [\"claude\"]\ndescription = \"Designs.\"\n\n[permissions]\nrules = [\"Bash(xcodebuild:*)\"]\n",
        )
        .unwrap();
        std::fs::write(pkg.join("AGENT.md"), "---\nname: loupe\n---\n# Loupe\n\nYou design.\n").unwrap();
        let kept = home.join("kept");
        let claude = home.join("claude");
        std::fs::write(&claude, format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > {}.argv\n", kept.display())).unwrap();
        std::fs::set_permissions(&claude, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        std::fs::write(
            home.join("wake.toml"),
            format!(
                "claude = \"{}\"\n[[agents]]\nhandle = \"scene\"\ndir = \"{}\"\n",
                claude.display(),
                folder.display()
            ),
        )
        .unwrap();
        std::fs::write(
            home.join(".claude.json"),
            json!({"mcpServers": {"message-board": {"type": "http", "url": format!("{}/mcp", core.url),
                                                    "headers": {"Authorization": "Bearer scene-token"}}}})
            .to_string(),
        )
        .unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_pointman"))
            // a person's terminal: an agent's run (MB_RUN_ID) never acts as them
            .env_remove("MB_RUN_ID")
            .env_remove("POINTMAN_RUN_ID")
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
        assert_eq!(core.calls()[1], "GET /v1/node/agents/scene?machine=studio");
        let argv = std::fs::read_to_string(kept.with_extension("argv")).unwrap();
        let skills = format!("--add-dir={}", pkg.join("skills").display());
        assert_eq!(argv.contains("# Loupe\n\nYou design."), persona, "{argv}");
        assert_eq!(argv.lines().any(|l| l == skills), persona, "{argv}");
        assert_eq!(argv.lines().any(|l| l == "Bash(xcodebuild:*)"), persona, "{argv}");
        let said = text(&out.stderr).contains("(core has no profile for @scene on studio, so it opens without one)");
        assert_eq!(said, !persona, "{}", text(&out.stderr));
        std::fs::remove_dir_all(home).unwrap();
        std::fs::remove_dir_all(state).unwrap();
    }
}
