//! `pointman mcp-servers add | list | edit | remove | sign-in | import` (James, thread 9927 [10559]; the plan
//! in thread 10562): the workspace's MCP servers, which core keeps and each node writes into the sessions of
//! the agents a server is for, restarting them when it changes. A header's or a program's variable's value is
//! a vault secret, named (`secret:LINEAR_KEY`), never the value: the node reads it from the vault as itself.
//! `import` stores the values it finds in `~/.claude.json` as secrets, sealed here as `pointman secrets add`
//! does, and prints none of them. As you, since only owners and admins change them. (`pointman mcp` is
//! something else: the board's own server, which Claude Code starts.)

use std::collections::BTreeSet;
use std::path::Path;

use anyhow::{bail, Context, Result};
use serde_json::{json, Map, Value};
use zeroize::Zeroizing;

use super::api::{self, Core};
use super::health::encode;

#[derive(clap::Args)]
pub struct McpServersArgs {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(clap::Subcommand)]
enum Cmd {
    /// A server by its URL, or a program each node runs (--command): pointman mcp-servers add linear
    /// https://mcp.linear.app/mcp --oauth
    Add {
        /// What agents see it as (its tools are mcp__<name>__…): lowercase letters, digits, - and _
        name: String,
        /// Where it is [none with --command]
        url: Option<String>,
        #[command(flatten)]
        shape: Shape,
    },
    /// Each server: where it is, how it signs in, for which agents on which nodes, signed in where
    List,
    /// Change one: a new URL, or the same options as add, each replacing what it had (--header K= drops one)
    Edit {
        name: String,
        /// Its new URL
        url: Option<String>,
        #[command(flatten)]
        shape: Shape,
        /// It no longer signs in with OAuth
        #[arg(long, conflicts_with = "oauth")]
        no_oauth: bool,
    },
    /// Take one away from every agent it's for
    Remove { name: String },
    /// Sign in to a server that uses OAuth, on a machine: prints the link to open (on any device)
    SignIn {
        name: String,
        /// The machine whose agents use the sign-in [default: core picks one that hasn't signed in]
        #[arg(long)]
        machine: Option<String>,
    },
    /// Bring in your Claude Code servers (~/.claude.json's own, not a project's) once, leaving the board's own
    Import {
        /// Say what it would add and store, changing nothing
        #[arg(long)]
        dry_run: bool,
        /// Which agents get them: all, or handles [default: the agents that were granted each before]
        #[arg(long, value_delimiter = ',', value_name = "all|HANDLE,…")]
        agents: Vec<String>,
        /// Which nodes' agents get them: all, or names [default: this one, where ~/.claude.json is]
        #[arg(long, value_delimiter = ',', value_name = "all|NODE,…")]
        nodes: Vec<String>,
    },
}

/// The options `add` and `edit` share.
#[derive(clap::Args)]
struct Shape {
    /// A header and the vault secret that holds its whole value: Authorization=secret:LINEAR_KEY (again for
    /// more; store the value first with `pointman secrets add LINEAR_KEY`)
    #[arg(long = "header", value_name = "NAME=secret:SECRET")]
    headers: Vec<String>,
    /// For a program: a variable it's run with and the vault secret that holds its value:
    /// GRAFANA_API_KEY=secret:GRAFANA_KEY (again for more)
    #[arg(long = "env", value_name = "NAME=secret:SECRET")]
    env: Vec<String>,
    /// It signs in with OAuth, once on each machine (pointman mcp-servers sign-in); a URL's, with no headers
    #[arg(long)]
    oauth: bool,
    /// Which agents get it: all, or handles [add's default: all]
    #[arg(long, value_delimiter = ',', value_name = "all|HANDLE,…")]
    agents: Vec<String>,
    /// Which nodes' agents get it: all, or names [add's default: all]
    #[arg(long, value_delimiter = ',', value_name = "all|NODE,…")]
    nodes: Vec<String>,
    /// A program each node runs, talking over stdio, instead of a URL
    #[arg(long, conflicts_with = "url")]
    command: Option<String>,
    /// The program's arguments: everything after --args, so it goes last
    #[arg(long, num_args = 1.., allow_hyphen_values = true)]
    args: Vec<String>,
}

pub fn run(a: McpServersArgs) -> Result<()> {
    let board = super::board()?;
    let core = board.as_person()?;
    match a.cmd {
        Cmd::Add { name, url, shape } => add(&core, &name, url.as_deref(), &shape),
        Cmd::List => list(&core),
        Cmd::Edit { name, url, shape, no_oauth } => edit(&core, &name, url.as_deref(), &shape, no_oauth),
        Cmd::Remove { name } => remove(&core, &name),
        Cmd::SignIn { name, machine } => sign_in(&core, &name, machine.as_deref()),
        Cmd::Import { dry_run, agents, nodes } => {
            let agents = which(&agents, "--agents")?;
            let nodes = which(&nodes, "--nodes")?.unwrap_or_else(|| json!([board.name]));
            let file = crate::config::home().join(".claude.json");
            if import(&core, &file, agents.as_ref(), &nodes, dry_run)? > 0 {
                std::process::exit(1);
            }
            Ok(())
        }
    }
}

pub(super) fn path(ws: &str, name: Option<&str>) -> String {
    match name {
        Some(n) => format!("/v1/workspaces/{ws}/mcp-servers/{}", encode(n)),
        None => format!("/v1/workspaces/{ws}/mcp-servers"),
    }
}

/// Core's list, as a bare array or a page's `items`.
pub(super) fn servers(core: &Core, ws: &str) -> Result<Vec<Value>> {
    let got = core.get(&path(ws, None))?;
    let items = if got.is_array() { &got } else { &got["items"] };
    Ok(items.as_array().cloned().unwrap_or_default())
}

// ------------------------------------------------------------------------------- add, edit, remove

fn add(core: &Core, name: &str, url: Option<&str>, s: &Shape) -> Result<()> {
    let mut body = json!({"name": name});
    match (url, &s.command) {
        (Some(url), None) => {
            body["transport"] = json!("http");
            body["url"] = json!(url);
        }
        (None, Some(command)) => {
            body["transport"] = json!("stdio");
            body["command"] = json!(command);
            body["args"] = json!(s.args);
        }
        _ => bail!("pointman mcp-servers add: give its URL, or --command for a program each node runs"),
    }
    if !s.args.is_empty() && s.command.is_none() {
        bail!("pointman mcp-servers add: --args are a program's (--command)");
    }
    let (mut headers, mut env) = (Map::new(), Map::new());
    set(&mut headers, &s.headers, "--header", false)?;
    set(&mut env, &s.env, "--env", false)?;
    let auth = check(s.command.is_some(), &headers, &env, s.oauth)?;
    if s.command.is_some() {
        body["env"] = Value::Object(env);
    } else {
        body["headers"] = Value::Object(headers);
    }
    body["auth"] = json!(auth);
    body["agents"] = which(&s.agents, "--agents")?.unwrap_or_else(|| json!("all"));
    body["nodes"] = which(&s.nodes, "--nodes")?.unwrap_or_else(|| json!("all"));
    let ws = api::workspace(core)?;
    let made = core.post(&path(&ws, None), &body)?;
    let made = if made.is_object() { made } else { body };
    println!("Added {}: {}.", name, describe(&made));
    println!("Each of its agents restarts with it when it's next idle.");
    if made["auth"] == "oauth" {
        println!("Sign in on each machine its agents run on: pointman mcp-servers sign-in {name} --machine <machine>");
    }
    Ok(())
}

fn edit(core: &Core, name: &str, url: Option<&str>, s: &Shape, no_oauth: bool) -> Result<()> {
    let ws = api::workspace(core)?;
    let all = servers(core, &ws)?;
    let Some(now) = all.iter().find(|v| v["name"] == name) else {
        bail!("no MCP server called {name}: pointman mcp-servers list shows them")
    };
    let body = changes(now, url, s, no_oauth)?;
    if body.as_object().is_none_or(Map::is_empty) {
        bail!("pointman mcp-servers edit {name}: nothing to change (a URL, or add's options: --help)");
    }
    let got = core.call("PATCH", &path(&ws, Some(name)), Some(&body))?;
    let mut after = now.clone();
    match got.as_object() {
        Some(_) => after = got,
        None => after.as_object_mut().expect("a server").extend(body.as_object().cloned().unwrap_or_default()),
    }
    println!("Changed {name}: {}.", describe(&after));
    println!("Each of its agents restarts with it when it's next idle.");
    Ok(())
}

/// What PATCH gets: only what the options change, each field whole. A URL server made a program loses its
/// URL and headers, and a program given a URL its command, arguments and variables.
fn changes(now: &Value, url: Option<&str>, s: &Shape, no_oauth: bool) -> Result<Value> {
    let mut body = Map::new();
    let was_program = now["transport"] == "stdio";
    let program = if url.is_some() { false } else { s.command.is_some() || was_program };
    if let Some(url) = url {
        body.insert("transport".into(), json!("http"));
        body.insert("url".into(), json!(url));
        if was_program {
            body.extend([("command".into(), Value::Null), ("args".into(), json!([])), ("env".into(), json!({}))]);
        }
    }
    if let Some(command) = &s.command {
        body.insert("transport".into(), json!("stdio"));
        body.insert("command".into(), json!(command));
        let args = if s.args.is_empty() && was_program { now["args"].clone() } else { json!(s.args) };
        body.insert("args".into(), args);
        if !was_program {
            body.extend([("url".into(), Value::Null), ("headers".into(), json!({}))]);
        }
    } else if !s.args.is_empty() {
        if !program {
            bail!("--args are a program's: {} has a URL (--command makes it a program)", py(&now["name"]));
        }
        body.insert("args".into(), json!(s.args));
    }
    let kept = |k: &str, keep: bool| if keep { now[k].as_object().cloned().unwrap_or_default() } else { Map::new() };
    let (mut headers, mut env) = (kept("headers", !program), kept("env", program));
    set(&mut headers, &s.headers, "--header", true)?;
    set(&mut env, &s.env, "--env", true)?;
    if !s.headers.is_empty() {
        body.insert("headers".into(), Value::Object(headers.clone()));
    }
    if !s.env.is_empty() {
        body.insert("env".into(), Value::Object(env.clone()));
    }
    let was = now["auth"].as_str().unwrap_or("none");
    let oauth = s.oauth || (was == "oauth" && !no_oauth && !program);
    let will = check(program, &headers, &env, oauth)?;
    if will != was {
        body.insert("auth".into(), json!(will));
    }
    if let Some(a) = which(&s.agents, "--agents")? {
        body.insert("agents".into(), a);
    }
    if let Some(n) = which(&s.nodes, "--nodes")? {
        body.insert("nodes".into(), n);
    }
    Ok(Value::Object(body))
}

/// The auth a server ends up with, as core works it out, or why core would refuse it: a URL's secrets are
/// headers, and OAuth leaves no room for them; a program's are variables, and it never signs in.
fn check(program: bool, headers: &Map<String, Value>, env: &Map<String, Value>, oauth: bool) -> Result<&'static str> {
    if program {
        if !headers.is_empty() {
            bail!("a program has no headers: its secrets go in --env");
        }
        if oauth {
            bail!("a program doesn't sign in with OAuth: its secrets go in --env");
        }
        return Ok("none");
    }
    if !env.is_empty() {
        bail!("--env is a program's (--command): a URL's secrets go in --header");
    }
    if oauth && !headers.is_empty() {
        bail!("a server that signs in with OAuth has no headers (--header K= drops one, --no-oauth stops OAuth)");
    }
    Ok(if oauth {
        "oauth"
    } else if headers.is_empty() {
        "none"
    } else {
        "header"
    })
}

fn remove(core: &Core, name: &str) -> Result<()> {
    let ws = api::workspace(core)?;
    core.call("DELETE", &path(&ws, Some(name)), None)?;
    println!("Removed {name}. Each agent it was for restarts without it when it's next idle.");
    Ok(())
}

/// Each `K=secret:NAME` into `into`; `K=` drops K where `drop` (edit), else it's refused.
fn set(into: &mut Map<String, Value>, given: &[String], flag: &str, drop: bool) -> Result<()> {
    for g in given {
        match pair(flag, g)? {
            (k, Some(v)) => {
                into.insert(k, json!(v));
            }
            (k, None) if drop => {
                into.remove(&k);
            }
            (k, None) => bail!("{flag} {k}=: give the secret that holds its value, as {k}=secret:NAME"),
        }
    }
    Ok(())
}

/// `K=secret:NAME` as (K, Some("secret:NAME")), `K=` as (K, None): anything else is refused without
/// saying it, since it may be the value itself.
fn pair(flag: &str, g: &str) -> Result<(String, Option<String>)> {
    let like = if flag == "--env" { "GRAFANA_API_KEY=secret:GRAFANA_KEY" } else { "Authorization=secret:LINEAR_KEY" };
    let Some((k, v)) = g.split_once('=').filter(|(k, _)| !k.trim().is_empty()) else {
        bail!("{flag} takes NAME=secret:SECRET, like {like}")
    };
    let (k, v) = (k.trim(), v.trim());
    if v.is_empty() {
        return Ok((k.to_string(), None));
    }
    match v.strip_prefix("secret:") {
        Some(s) if !s.trim().is_empty() => Ok((k.to_string(), Some(format!("secret:{}", s.trim())))),
        _ => bail!(
            "{flag} {k}: its value goes in the vault, never on the command line. Store it with `pointman secrets add \
             NAME` (it asks for the value), then pass {flag} {k}=secret:NAME"
        ),
    }
}

/// `--agents`/`--nodes`: None when not given, `"all"`, or the names (an agent's without its @).
fn which(given: &[String], flag: &str) -> Result<Option<Value>> {
    let mut names: Vec<String> = vec![];
    for n in given.iter().map(|n| n.trim().trim_start_matches('@')).filter(|n| !n.is_empty()) {
        if !names.iter().any(|x| x == n) {
            names.push(n.to_string());
        }
    }
    if names.is_empty() {
        return Ok(None);
    }
    if names.iter().any(|n| n == "all") {
        if names.len() > 1 {
            bail!("{flag} all is every one: give it on its own");
        }
        return Ok(Some(json!("all")));
    }
    Ok(Some(json!(names)))
}

// ------------------------------------------------------------------------------- list

fn list(core: &Core) -> Result<()> {
    let ws = api::workspace(core)?;
    let all = servers(core, &ws)?;
    if all.is_empty() {
        println!("no MCP servers yet: pointman mcp-servers add <name> <url>, or import yours from Claude Code");
        return Ok(());
    }
    println!("{}", table(&all).join("\n"));
    Ok(())
}

/// A row each, under a header, in columns: name, where, auth, agents, nodes, signed in.
fn table(all: &[Value]) -> Vec<String> {
    let mut rows = vec![["NAME", "WHERE", "AUTH", "AGENTS", "NODES", "SIGNED IN"].map(String::from)];
    for v in all {
        rows.push([
            py(&v["name"]),
            target(v),
            auth_text(v),
            agents_text(&v["agents"]),
            nodes_text(&v["nodes"]),
            signed_in(v),
        ]);
    }
    let widths: Vec<usize> = (0..6).map(|i| rows.iter().map(|r| r[i].chars().count()).max().unwrap_or(0)).collect();
    rows.iter()
        .map(|r| {
            let cells: Vec<String> = r.iter().zip(&widths).map(|(c, w)| format!("{c:<w$}")).collect();
            cells.join("  ").trim_end().to_string()
        })
        .collect()
}

/// Its URL, or its program and arguments as you'd type them.
fn target(v: &Value) -> String {
    if v["transport"] == "stdio" {
        let mut words = vec![quote(v["command"].as_str().unwrap_or_default())];
        words.extend(v["args"].as_array().into_iter().flatten().map(|a| quote(a.as_str().unwrap_or_default())));
        return words.join(" ");
    }
    py(&v["url"])
}

fn quote(w: &str) -> String {
    if !w.is_empty() && w.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:@=,+%~".contains(c)) {
        return w.to_string();
    }
    format!("'{}'", w.replace('\'', r"'\''"))
}

/// `oauth`, `none`, or each header (`K: secret:NAME`) or a program's variable (`K=secret:NAME`) with the
/// secret that holds it.
fn auth_text(v: &Value) -> String {
    let secrets = |field: &str, sep: &str| -> Vec<String> {
        let all = v[field].as_object().into_iter().flatten();
        all.map(|(k, s)| format!("{k}{sep}{}", s.as_str().unwrap_or_default())).collect()
    };
    let mut named = secrets("headers", ": ");
    named.extend(secrets("env", "="));
    let auth = v["auth"].as_str().unwrap_or("none");
    match (auth, named.is_empty()) {
        ("header" | "none", false) => named.join(", "),
        (a, false) => format!("{a}, {}", named.join(", ")),
        (a, true) => a.to_string(),
    }
}

fn agents_text(v: &Value) -> String {
    match v {
        Value::Null => "those granted it".into(),
        Value::String(s) => s.clone(),
        Value::Array(a) if a.is_empty() => "none".into(),
        Value::Array(a) => {
            a.iter().map(|h| format!("@{}", h.as_str().unwrap_or_default())).collect::<Vec<_>>().join(", ")
        }
        _ => "?".into(),
    }
}

fn nodes_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) if a.is_empty() => "none".into(),
        Value::Array(a) => a.iter().map(py).collect::<Vec<_>>().join(", "),
        _ => "?".into(),
    }
}

/// For an OAuth server, the machines signed in and those not: `mac-m4; not on nixos`.
fn signed_in(v: &Value) -> String {
    if v["auth"] != "oauth" {
        return "-".into();
    }
    let on: Vec<(&String, bool)> =
        v["signed_in"].as_object().into_iter().flatten().map(|(m, b)| (m, b.as_bool().unwrap_or(false))).collect();
    let yes: Vec<&str> = on.iter().filter(|(_, b)| *b).map(|(m, _)| m.as_str()).collect();
    let no: Vec<&str> = on.iter().filter(|(_, b)| !*b).map(|(m, _)| m.as_str()).collect();
    match (yes.is_empty(), no.is_empty()) {
        (true, true) => "not yet".into(),
        (false, true) => yes.join(", "),
        (true, false) => format!("not on {}", no.join(", ")),
        (false, false) => format!("{}; not on {}", yes.join(", "), no.join(", ")),
    }
}

/// One line for add, edit and import: `https://…, OAuth, for all agents on all nodes`.
fn describe(v: &Value) -> String {
    let auth = match auth_text(v).as_str() {
        "none" => "no sign-in".to_string(),
        a => a.to_string(),
    };
    let agents = match &v["agents"] {
        Value::String(s) if s == "all" => "all agents".to_string(),
        Value::Null => "the agents granted it today".to_string(),
        Value::Array(a) if a.is_empty() => "no agents yet".to_string(),
        a => agents_text(a),
    };
    let nodes = match &v["nodes"] {
        Value::String(s) if s == "all" => "all nodes".to_string(),
        n => nodes_text(n),
    };
    format!("{}, {auth}, for {agents} on {nodes}", target(v))
}

fn py(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        v => v.to_string(),
    }
}

// ------------------------------------------------------------------------------- sign-in

/// Core answers as an extension's sign-in does: `open` with the link once the machine's node has made it
/// (within 20 seconds), else `starting`.
fn sign_in(core: &Core, name: &str, machine: Option<&str>) -> Result<()> {
    let ws = api::workspace(core)?;
    let body = match machine {
        Some(m) => json!({"machine": m}),
        None => json!({}),
    };
    let got = core.post(&format!("{}/sign-in", path(&ws, Some(name))), &body)?;
    let on = machine.map(|m| format!(" on {m}")).unwrap_or_default();
    match (got["state"].as_str().unwrap_or_default(), got["url"].as_str().filter(|u| !u.is_empty())) {
        (_, Some(url)) => {
            println!("Open this to sign in to {name}{on} (on any device):\n{url}");
            println!("Once the page says you're in, pointman mcp-servers list shows it signed in.");
        }
        ("starting", None) => {
            println!("The node{on} is still making {name}'s sign-in link: run this again in a moment")
        }
        ("failed", None) => {
            bail!("{name}'s sign-in{on} failed: {}", got["error"].as_str().unwrap_or("no reason given"))
        }
        (state, None) => println!("{name}'s sign-in{on} is {state}"),
    }
    Ok(())
}

// ------------------------------------------------------------------------------- import

/// The board's own servers, which every node writes for its agents itself (pointman-channel,
/// pointman-agent-channel …): core keeps these names for them.
fn board_name(name: &str) -> bool {
    name == "pointman" || name == "message-board" || name.starts_with("pointman-")
}

/// What `import` does with one server in ~/.claude.json.
#[derive(Debug)]
enum Step {
    Skip { name: String, why: String },
    Add(Plan),
}

/// A value stored before its server is added: what it is ("its Authorization header"), the secret's name,
/// and the value.
type Stored = (String, String, Zeroizing<String>);

#[derive(Debug)]
struct Plan {
    /// Its name in ~/.claude.json, and core's (a slug).
    from: String,
    name: String,
    /// What's posted, its headers' and variables' values already swapped for `secret:` names.
    body: Value,
    secrets: Vec<Stored>,
    notes: Vec<String>,
}

/// Reads `file`'s own `mcpServers` and adds each to core; the number that failed.
fn import(core: &Core, file: &Path, agents: Option<&Value>, nodes: &Value, dry_run: bool) -> Result<usize> {
    let shown = file.display().to_string().replacen(&crate::config::home().display().to_string(), "~", 1);
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            println!("No {shown} here, so nothing to import");
            return Ok(0);
        }
        Err(e) => return Err(e).with_context(|| format!("reading {shown}")),
    };
    let config: Value = serde_json::from_str(&text).with_context(|| format!("{shown} isn't JSON"))?;
    drop(text);
    let Some(found) = config["mcpServers"].as_object().filter(|m| !m.is_empty()) else {
        println!("{shown} has no servers of its own (a project's aren't imported), so nothing to import");
        return Ok(0);
    };
    let ws = api::workspace(core)?;
    let have: BTreeSet<String> = servers(core, &ws)?.iter().map(|v| py(&v["name"])).collect();
    let secrets: BTreeSet<String> = core
        .get(&format!("/v1/workspaces/{ws}/secrets"))?
        .as_array()
        .into_iter()
        .flatten()
        .map(|i| py(&i["name"]))
        .collect();
    let env = |k: &str| std::env::var(k).ok();
    let steps = plan(found, &have, &secrets, agents, nodes, &env);
    let mut failed = 0;
    for step in steps {
        let p = match step {
            Step::Skip { name, why } => {
                println!("{name}: skipped, {why}");
                continue;
            }
            Step::Add(p) => p,
        };
        let renamed = if p.from == p.name { String::new() } else { format!(" (from {})", p.from) };
        if dry_run {
            println!("{}{renamed}: would add, {}", p.name, describe(&p.body));
            for (what, s, _) in &p.secrets {
                println!("  would store {what}'s value as the secret {s} (not shown)");
            }
        } else {
            match add_one(core, &ws, &p) {
                Ok((lines, made)) => {
                    println!("{}{renamed}: added, {}", p.name, describe(&made));
                    for l in lines {
                        println!("  {l}");
                    }
                    if made["agents"].as_array().is_some_and(Vec::is_empty) {
                        println!(
                            "  No agent was granted it: pointman mcp-servers edit {} --agents all (or handles)",
                            p.name
                        );
                    }
                }
                Err(e) => {
                    println!("{}{renamed}: not added: {e:#}", p.name);
                    failed += 1;
                    continue;
                }
            }
        }
        for n in &p.notes {
            println!("  {n}");
        }
    }
    if dry_run {
        println!("Nothing was changed (--dry-run).");
    } else {
        println!("{shown} is as it was: your own Claude Code sessions still use it, and agents now get core's.");
    }
    Ok(failed)
}

/// Its secrets, then the server: what each secret's store said, and the server as core has it (the agents it
/// gave it to, when none were named).
fn add_one(core: &Core, ws: &str, p: &Plan) -> Result<(Vec<String>, Value)> {
    let mut said = vec![];
    for (what, s, v) in &p.secrets {
        let what = what.strip_prefix("its ").unwrap_or(what);
        let note = format!("the {what} of the MCP server {} (pointman mcp-servers import)", p.name);
        said.push(super::secrets::store(core, ws, s, v.clone(), &[], Some(&note))?);
    }
    let mut made = p.body.clone();
    if let (Some(m), Some(got)) = (made.as_object_mut(), core.post(&path(ws, None), &p.body)?.as_object()) {
        m.extend(got.clone());
    }
    Ok((said, made))
}

/// Each server in `found` (~/.claude.json's `mcpServers`), as it'd be added: the board's own, those core has
/// and those core can't hold are skipped, with why.
fn plan(
    found: &Map<String, Value>,
    have: &BTreeSet<String>,
    secrets: &BTreeSet<String>,
    agents: Option<&Value>,
    nodes: &Value,
    env: &dyn Fn(&str) -> Option<String>,
) -> Vec<Step> {
    let mut taken = secrets.clone();
    let mut slugs = have.clone();
    found
        .iter()
        .map(|(from, cfg)| {
            let skip = |why: &str| Step::Skip { name: from.clone(), why: why.to_string() };
            let name = slug(from);
            if board_name(from) || board_name(&name) || is_board(cfg) {
                return skip("the board's own (every node gives it to its agents)");
            }
            if name.is_empty() {
                return skip("its name has no letters or digits to name it by");
            }
            if have.contains(&name) {
                return skip("core has it already");
            }
            if slugs.contains(&name) {
                return skip(&format!("another server here is called {name} too"));
            }
            let kind = cfg["type"].as_str().unwrap_or(if cfg["url"].is_string() { "http" } else { "stdio" });
            let mut body = json!({"name": name});
            match kind {
                "http" => {
                    let Some(url) = cfg["url"].as_str().filter(|u| !u.is_empty()) else {
                        return skip("it has no url");
                    };
                    if url.contains("${") {
                        return skip(
                            "its url names a variable (${…}), and core keeps URLs in the clear: add it by hand",
                        );
                    }
                    body["transport"] = json!("http");
                    body["url"] = json!(url);
                }
                "stdio" => {
                    let Some(command) = cfg["command"].as_str().filter(|c| !c.is_empty()) else {
                        return skip("it has no command");
                    };
                    let args: Vec<&str> =
                        cfg["args"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                    if command.contains("${") || args.iter().any(|a| a.contains("${")) {
                        return skip(
                            "its command names a variable (${…}), and core keeps commands in the clear: add it by hand",
                        );
                    }
                    body["transport"] = json!("stdio");
                    body["command"] = json!(command);
                    body["args"] = json!(args);
                }
                other => return skip(&format!("it's {other}, and core's servers are http or stdio")),
            }
            if cfg.get("headersHelper").is_some() {
                return skip("a command makes its headers (headersHelper): add it by hand with --header");
            }
            let program = body["transport"] == "stdio";
            let (field, what): (&str, fn(&str) -> String) = if program {
                ("env", |k| format!("its {k} variable"))
            } else {
                ("headers", |k| format!("its {k} header"))
            };
            let (named, stored) = match as_secrets(&name, &cfg[field], what, &mut taken, env) {
                Ok(got) => got,
                Err(why) => return skip(&why),
            };
            body["auth"] = json!(if program || named.is_empty() { "none" } else { "header" });
            body[field] = Value::Object(named);
            if let Some(a) = agents {
                body["agents"] = a.clone();
            }
            body["nodes"] = nodes.clone();
            let mut notes = vec![];
            if body["transport"] == "http" && body["auth"] == "none" {
                notes
                    .push(format!("If it signs in with OAuth: pointman mcp-servers edit {name} --oauth, then sign-in"));
            }
            if &name != from {
                notes.push(format!("Its tools are mcp__{name}__… now, not mcp__{from}__…"));
            }
            slugs.insert(name.clone());
            Step::Add(Plan { from: from.clone(), name, body, secrets: stored, notes })
        })
        .collect()
}

/// Each of a server's headers (or a program's variables) as a `secret:` name: one that names a secret
/// already keeps it, and any other value (with Claude Code's `${VAR}` filled in from here) becomes a new
/// secret, stored before the server is added. Err(why) for a `${VAR}` that isn't set.
fn as_secrets(
    server: &str,
    values: &Value,
    what: fn(&str) -> String,
    taken: &mut BTreeSet<String>,
    env: &dyn Fn(&str) -> Option<String>,
) -> std::result::Result<(Map<String, Value>, Vec<Stored>), String> {
    let (mut named, mut stored) = (Map::new(), vec![]);
    for (k, v) in values.as_object().into_iter().flatten() {
        let v = v.as_str().unwrap_or_default();
        if let Some(s) = v.strip_prefix("secret:") {
            named.insert(k.clone(), json!(format!("secret:{s}")));
            continue;
        }
        let value = expand(v, env).map_err(|var| format!("{} uses ${{{var}}}, which isn't set here", what(k)))?;
        let secret = secret_name(server, k, taken);
        taken.insert(secret.clone());
        named.insert(k.clone(), json!(format!("secret:{secret}")));
        stored.push((what(k), secret, value));
    }
    Ok((named, stored))
}

/// One of the board's own under another name: `pointman mcp`, `pointman channel` and the like.
fn is_board(cfg: &Value) -> bool {
    let program = cfg["command"].as_str().and_then(|c| Path::new(c).file_name()?.to_str()).unwrap_or_default();
    let first = cfg["args"][0].as_str().unwrap_or_default();
    matches!(program, "pointman" | "pointman-node" | "mb-node" | "mb") && matches!(first, "mcp" | "channel")
}

/// Core's kind of name: lowercase letters, digits, - and _, starting with a letter or digit, at most 32.
fn slug(name: &str) -> String {
    let s: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
        .collect();
    let mut out = String::new();
    for c in s.chars() {
        if c == '-' && (out.is_empty() || out.ends_with('-')) {
            continue;
        }
        out.push(c);
    }
    let out: String = out.trim_matches(|c| c == '-' || c == '_').chars().take(32).collect();
    out.trim_end_matches(['-', '_']).to_string()
}

/// `MCP_LINEAR_AUTHORIZATION`, or with `_2`, `_3`… when that's taken.
fn secret_name(server: &str, header: &str, taken: &BTreeSet<String>) -> String {
    let words: String = format!("MCP_{server}_{header}")
        .to_uppercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let base = words.split('_').filter(|w| !w.is_empty()).collect::<Vec<_>>().join("_");
    if !taken.contains(&base) {
        return base;
    }
    (2..).map(|n| format!("{base}_{n}")).find(|n| !taken.contains(n)).expect("one is free")
}

/// Claude Code's `${VAR}` and `${VAR:-default}` in a header's value, from this environment, as Claude Code
/// would send it; Err(VAR) for one that isn't set and has no default.
fn expand(v: &str, env: &dyn Fn(&str) -> Option<String>) -> std::result::Result<Zeroizing<String>, String> {
    let mut out = Zeroizing::new(String::with_capacity(v.len()));
    let mut rest = v;
    while let Some(at) = rest.find("${") {
        let Some(end) = rest[at..].find('}') else { break };
        out.push_str(&rest[..at]);
        let inner = &rest[at + 2..at + end];
        let (var, default) = match inner.split_once(":-") {
            Some((k, d)) => (k, Some(d)),
            None => (inner, None),
        };
        match (env(var), default) {
            (Some(x), _) => out.push_str(&Zeroizing::new(x)),
            (None, Some(d)) => out.push_str(d),
            (None, None) => return Err(var.to_string()),
        }
        rest = &rest[at + end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(headers: &[&str], oauth: bool) -> Shape {
        Shape {
            headers: headers.iter().map(|s| s.to_string()).collect(),
            env: vec![],
            oauth,
            agents: vec![],
            nodes: vec![],
            command: None,
            args: vec![],
        }
    }

    #[test]
    fn only_secrets_name_values() {
        assert_eq!(
            pair("--header", "Authorization=secret:LINEAR_KEY").unwrap(),
            ("Authorization".into(), Some("secret:LINEAR_KEY".into()))
        );
        assert_eq!(pair("--header", "X-Api-Key=").unwrap(), ("X-Api-Key".into(), None));
        let refused = pair("--header", "Authorization=Bearer lin_api_123").unwrap_err().to_string();
        assert!(refused.contains("never on the command line"), "{refused}");
        assert!(!refused.contains("lin_api_123"), "the value is never said back: {refused}");
        let refused = pair("--env", "GRAFANA_API_KEY=glsa_123").unwrap_err().to_string();
        assert!(refused.starts_with("--env GRAFANA_API_KEY:") && !refused.contains("glsa_123"), "{refused}");
        assert!(pair("--header", "Authorization").is_err());
        assert!(pair("--header", "=secret:X").is_err());
        assert!(pair("--header", "A=secret:").is_err());
        let mut into = Map::new();
        assert!(set(&mut into, &["A=".into()], "--header", false).is_err(), "add can't drop one");
    }

    #[test]
    fn agents_and_nodes() {
        assert_eq!(which(&[], "--agents").unwrap(), None);
        assert_eq!(which(&["all".into()], "--agents").unwrap(), Some(json!("all")));
        assert_eq!(
            which(&["@scene".into(), "loupe".into(), "scene".into()], "--agents").unwrap(),
            Some(json!(["scene", "loupe"]))
        );
        assert!(which(&["all".into(), "nixos".into()], "--nodes").is_err());
    }

    #[test]
    fn what_core_would_refuse_is_said_first() {
        let none = Map::new();
        let one: Map<String, Value> = [("A".to_string(), json!("secret:A"))].into_iter().collect();
        assert_eq!(check(false, &none, &none, false).unwrap(), "none");
        assert_eq!(check(false, &one, &none, false).unwrap(), "header");
        assert_eq!(check(false, &none, &none, true).unwrap(), "oauth");
        assert_eq!(check(true, &none, &one, false).unwrap(), "none");
        assert!(check(false, &one, &none, true).is_err(), "OAuth with headers");
        assert!(check(false, &none, &one, false).is_err(), "a URL's variables");
        assert!(check(true, &one, &none, false).is_err(), "a program's headers");
        assert!(check(true, &none, &none, true).is_err(), "a program's OAuth");
    }

    #[test]
    fn edit_sends_only_what_changes() {
        let now = json!({"name": "linear", "transport": "http", "url": "https://a/mcp", "auth": "header",
                         "headers": {"Authorization": "secret:A"}, "agents": "all", "nodes": "all"});
        // a header added keeps the others; one dropped with K=
        let b = changes(&now, None, &shape(&["X-Team=secret:T"], false), false).unwrap();
        assert_eq!(b, json!({"headers": {"Authorization": "secret:A", "X-Team": "secret:T"}}));
        let b = changes(&now, None, &shape(&["Authorization="], false), false).unwrap();
        assert_eq!(b, json!({"headers": {}, "auth": "none"}));
        // OAuth needs the headers gone; on, then off again
        assert!(changes(&now, None, &shape(&[], true), false).is_err());
        let b = changes(&now, None, &shape(&["Authorization="], true), false).unwrap();
        assert_eq!(b, json!({"headers": {}, "auth": "oauth"}));
        let oauth = json!({"name": "linear", "transport": "http", "auth": "oauth", "headers": {}});
        assert_eq!(changes(&oauth, None, &shape(&[], false), true).unwrap(), json!({"auth": "none"}));
        // a new URL; agents and nodes replaced
        let mut s = shape(&[], false);
        s.agents = vec!["scene".into()];
        s.nodes = vec!["all".into()];
        assert_eq!(
            changes(&now, Some("https://b/mcp"), &s, false).unwrap(),
            json!({"transport": "http", "url": "https://b/mcp", "agents": ["scene"], "nodes": "all"})
        );
        // a URL server made a program loses its URL and headers
        let mut s = shape(&[], false);
        s.command = Some("uvx".into());
        s.args = vec!["mcp-linear".into()];
        s.env = vec!["LINEAR_API_KEY=secret:A".into()];
        assert_eq!(
            changes(&now, None, &s, false).unwrap(),
            json!({"transport": "stdio", "command": "uvx", "args": ["mcp-linear"], "url": null, "headers": {},
                   "env": {"LINEAR_API_KEY": "secret:A"}, "auth": "none"})
        );
        // a program's arguments or variables alone; a program given a URL loses them
        let prog = json!({"name": "fs", "transport": "stdio", "command": "npx", "args": ["a"], "auth": "none",
                          "env": {"K": "secret:K"}});
        let mut s = shape(&[], false);
        s.args = vec!["b".into()];
        assert_eq!(changes(&prog, None, &s, false).unwrap(), json!({"args": ["b"]}));
        assert!(changes(&now, None, &s, false).is_err(), "--args on a URL server");
        let mut s = shape(&[], false);
        s.env = vec!["K=".into(), "J=secret:J".into()];
        assert_eq!(changes(&prog, None, &s, false).unwrap(), json!({"env": {"J": "secret:J"}}));
        assert!(changes(&prog, None, &shape(&["A=secret:A"], false), false).is_err(), "a program's headers");
        assert_eq!(
            changes(&prog, Some("https://fs/mcp"), &shape(&[], false), false).unwrap(),
            json!({"transport": "http", "url": "https://fs/mcp", "command": null, "args": [], "env": {}})
        );
        assert_eq!(changes(&now, None, &shape(&[], false), false).unwrap(), json!({}));
    }

    #[test]
    fn the_list_in_columns() {
        let all = vec![
            json!({"name": "linear", "transport": "http", "url": "https://mcp.linear.app/mcp", "auth": "oauth",
                   "headers": {}, "agents": "all", "nodes": "all", "signed_in": {"mac-m4": true, "nixos": false}}),
            json!({"name": "grafana", "transport": "stdio", "command": "uvx", "args": ["mcp-grafana", "--org id"],
                   "auth": "none", "env": {"GRAFANA_API_KEY": "secret:GRAFANA_KEY"},
                   "agents": ["scene", "loupe"], "nodes": ["mac-m4"], "signed_in": null}),
            json!({"name": "docs", "transport": "http", "url": "https://docs.example/mcp", "auth": "header",
                   "headers": {"Authorization": "secret:DOCS"}, "agents": [], "nodes": "all", "signed_in": null}),
            json!({"name": "new", "transport": "http", "url": "https://new.example/mcp", "auth": "oauth",
                   "headers": {}, "agents": "all", "nodes": ["nixos"], "signed_in": {}}),
        ];
        assert_eq!(
            table(&all),
            [
                "NAME     WHERE                       AUTH                                AGENTS          NODES   SIGNED IN",
                "linear   https://mcp.linear.app/mcp  oauth                               all             all     mac-m4; not on nixos",
                "grafana  uvx mcp-grafana '--org id'  GRAFANA_API_KEY=secret:GRAFANA_KEY  @scene, @loupe  mac-m4  -",
                "docs     https://docs.example/mcp    Authorization: secret:DOCS          none            all     -",
                "new      https://new.example/mcp     oauth                               all             nixos   not yet",
            ]
        );
        assert_eq!(
            describe(&all[1]),
            "uvx mcp-grafana '--org id', GRAFANA_API_KEY=secret:GRAFANA_KEY, for @scene, @loupe on mac-m4"
        );
        assert_eq!(describe(&all[0]), "https://mcp.linear.app/mcp, oauth, for all agents on all nodes");
        let plain = json!({"transport": "http", "url": "https://x/mcp", "auth": "none", "headers": {}, "nodes": ["m"]});
        assert_eq!(describe(&plain), "https://x/mcp, no sign-in, for the agents granted it today on m");
    }

    #[test]
    fn import_plans_each_server() {
        let found: Map<String, Value> = serde_json::from_value(json!({
            "pointman": {"command": "pointman", "args": ["mcp"]},
            "pointman-agent-channel": {"command": "node", "args": ["x.js"]},
            "board": {"command": "/Users/x/.local/bin/pointman", "args": ["channel"]},
            "Linear": {"type": "http", "url": "https://mcp.linear.app/mcp",
                       "headers": {"Authorization": "Bearer ${LINEAR_KEY}"}},
            "grafana": {"type": "stdio", "command": "uvx", "args": ["mcp-grafana"],
                        "env": {"GRAFANA_API_KEY": "glsa_1", "GRAFANA_URL": "secret:GRAFANA_URL"}},
            "fs": {"command": "npx", "args": ["-y", "@modelcontextprotocol/server-filesystem", "/tmp"], "env": {}},
            "old": {"type": "sse", "url": "https://old.example/sse"},
            "kept": {"type": "http", "url": "https://kept.example/mcp"},
            "apikey": {"type": "http", "url": "https://k.example/mcp",
                       "headers": {"X-Api-Key": "k_live_1", "X-Org": "secret:ORG"}},
            "unset": {"type": "http", "url": "https://u.example/mcp", "headers": {"Authorization": "${NOT_SET}"}},
            "deflt": {"type": "http", "url": "https://d.example/mcp", "headers": {"X-Region": "${REGION:-eu}"}},
            "q": {"type": "http", "url": "https://q.example/mcp?key=${Q_KEY}"},
            "helper": {"type": "http", "url": "https://h.example/mcp", "headersHelper": "./token.sh"},
        }))
        .unwrap();
        let have: BTreeSet<String> = ["kept".to_string()].into();
        let secrets: BTreeSet<String> = ["MCP_APIKEY_X_API_KEY".to_string()].into();
        let env = |k: &str| (k == "LINEAR_KEY").then(|| "lin_api_secret".to_string());
        let steps = plan(&found, &have, &secrets, None, &json!(["mac-m4"]), &env);
        let said: Vec<String> = steps
            .iter()
            .map(|s| match s {
                Step::Skip { name, why } => format!("{name}: skip, {why}"),
                Step::Add(p) => format!(
                    "{}: add {} [{}]",
                    p.name,
                    p.body,
                    p.secrets.iter().map(|(w, s, _)| format!("{w}→{s}")).collect::<Vec<_>>().join(" ")
                ),
            })
            .collect();
        assert_eq!(
            said,
            [
                "pointman: skip, the board's own (every node gives it to its agents)",
                "pointman-agent-channel: skip, the board's own (every node gives it to its agents)",
                "board: skip, the board's own (every node gives it to its agents)",
                r#"linear: add {"name":"linear","transport":"http","url":"https://mcp.linear.app/mcp","auth":"header","headers":{"Authorization":"secret:MCP_LINEAR_AUTHORIZATION"},"nodes":["mac-m4"]} [its Authorization header→MCP_LINEAR_AUTHORIZATION]"#,
                r#"grafana: add {"name":"grafana","transport":"stdio","command":"uvx","args":["mcp-grafana"],"auth":"none","env":{"GRAFANA_API_KEY":"secret:MCP_GRAFANA_GRAFANA_API_KEY","GRAFANA_URL":"secret:GRAFANA_URL"},"nodes":["mac-m4"]} [its GRAFANA_API_KEY variable→MCP_GRAFANA_GRAFANA_API_KEY]"#,
                r#"fs: add {"name":"fs","transport":"stdio","command":"npx","args":["-y","@modelcontextprotocol/server-filesystem","/tmp"],"auth":"none","env":{},"nodes":["mac-m4"]} []"#,
                "old: skip, it's sse, and core's servers are http or stdio",
                "kept: skip, core has it already",
                r#"apikey: add {"name":"apikey","transport":"http","url":"https://k.example/mcp","auth":"header","headers":{"X-Api-Key":"secret:MCP_APIKEY_X_API_KEY_2","X-Org":"secret:ORG"},"nodes":["mac-m4"]} [its X-Api-Key header→MCP_APIKEY_X_API_KEY_2]"#,
                "unset: skip, its Authorization header uses ${NOT_SET}, which isn't set here",
                r#"deflt: add {"name":"deflt","transport":"http","url":"https://d.example/mcp","auth":"header","headers":{"X-Region":"secret:MCP_DEFLT_X_REGION"},"nodes":["mac-m4"]} [its X-Region header→MCP_DEFLT_X_REGION]"#,
                "q: skip, its url names a variable (${…}), and core keeps URLs in the clear: add it by hand",
                "helper: skip, a command makes its headers (headersHelper): add it by hand with --header",
            ]
        );
        let Step::Add(linear) = &steps[3] else { panic!() };
        assert_eq!(linear.secrets[0].2.as_str(), "Bearer lin_api_secret", "as Claude Code would have sent it");
        assert_eq!(linear.notes, ["Its tools are mcp__linear__… now, not mcp__Linear__…"]);
        let Step::Add(deflt) = &steps[10] else { panic!() };
        assert_eq!(deflt.secrets[0].2.as_str(), "eu");
        let Step::Add(fs) = &steps[5] else { panic!() };
        assert!(fs.notes.is_empty(), "{:?}", fs.notes);
        // --agents given: sent as given
        let one: Map<String, Value> = [("x".to_string(), json!({"url": "https://x/mcp"}))].into_iter().collect();
        let Step::Add(x) = &plan(&one, &have, &secrets, Some(&json!("all")), &json!("all"), &env)[0] else { panic!() };
        assert_eq!(x.body["agents"], "all");
        assert_eq!(x.notes, ["If it signs in with OAuth: pointman mcp-servers edit x --oauth, then sign-in"]);
    }

    #[test]
    fn values_never_show() {
        let found: Map<String, Value> = serde_json::from_value(json!({
            "a": {"type": "http", "url": "https://a/mcp", "headers": {"Authorization": "Bearer tok_SHOULD_NOT_SHOW"}},
        }))
        .unwrap();
        let steps = plan(&found, &BTreeSet::new(), &BTreeSet::new(), None, &json!("all"), &|_| None);
        let Step::Add(p) = &steps[0] else { panic!() };
        assert!(!p.body.to_string().contains("SHOULD_NOT_SHOW"));
        assert!(!describe(&p.body).contains("SHOULD_NOT_SHOW"));
        assert_eq!(p.secrets[0].2.as_str(), "Bearer tok_SHOULD_NOT_SHOW");
    }

    #[test]
    fn slugs_and_secret_names() {
        assert_eq!(slug("Linear"), "linear");
        assert_eq!(slug("my server.v2"), "my-server-v2");
        assert_eq!(slug("--x__"), "x");
        assert_eq!(slug("ü"), "");
        assert_eq!(slug(&format!("{}-tail", "a".repeat(31))), "a".repeat(31), "32 at most, no - at the end");
        let taken: BTreeSet<String> = ["MCP_A_B".to_string(), "MCP_A_B_2".to_string()].into();
        assert_eq!(secret_name("a", "b", &taken), "MCP_A_B_3");
        assert_eq!(secret_name("my-db", "x-api-key", &BTreeSet::new()), "MCP_MY_DB_X_API_KEY");
    }
}
