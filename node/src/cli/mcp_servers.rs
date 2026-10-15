//! MCP servers, as extensions of kind `mcp` (James, thread 10562 [10776]; the interface in [10785]): a server
//! by its URL, or a program each node runs, kept in core's catalogue beside the other extensions. `pm add <name>
//! --url …` adds one, or changes the one by that name; `pm list` shows them among the extensions; `pm remove`,
//! `pm sign-in`, `pm grant` and `pm revoke` act on them as on any extension; and `pm import-mcp` brings in
//! ~/.claude.json's once. A header's or a program's variable's value is a vault secret, named
//! (`secret:LINEAR_KEY`), never the value: the node reads it from the vault as itself. `import-mcp` stores the
//! values it finds as secrets, sealed here as `pointman secrets add` does, and prints none of them. As you, since
//! only owners and admins change them. (`pointman mcp` is something else: the board's own server, which Claude
//! Code starts.)

use std::collections::BTreeSet;
use std::path::Path;

use anyhow::{bail, Context, Result};
use serde_json::{json, Map, Value};
use zeroize::Zeroizing;

use super::api::{self, Card, Core};
use super::health::encode;

/// `pm add`'s options for an MCP server: any of them makes `<name>` one.
#[derive(clap::Args, Default)]
pub struct McpShape {
    /// An MCP server at this URL, for agents (its tools are mcp__<name>__…)
    #[arg(long, conflicts_with = "command")]
    pub url: Option<String>,
    /// It signs in with OAuth, once for you (pm sign-in <name>); a URL's, with no headers
    #[arg(long)]
    pub oauth: bool,
    /// It no longer signs in with OAuth
    #[arg(long, conflicts_with = "oauth")]
    pub no_oauth: bool,
    /// A header and the vault secret that holds its whole value: Authorization=secret:LINEAR_KEY (again for
    /// more; K= drops one; store the value first with `pointman secrets add LINEAR_KEY`)
    #[arg(long = "header", value_name = "NAME=secret:SECRET")]
    pub headers: Vec<String>,
    /// A program each node runs, talking over stdio, instead of a URL
    #[arg(long)]
    pub command: Option<String>,
    /// For a program: a variable it's run with and the vault secret that holds its value:
    /// GRAFANA_API_KEY=secret:GRAFANA_KEY (again for more; K= drops one)
    #[arg(long = "env", value_name = "NAME=secret:SECRET")]
    pub env: Vec<String>,
    /// The program's arguments: everything after --args, so it goes last
    #[arg(long, num_args = 1.., allow_hyphen_values = true)]
    pub args: Vec<String>,
}

impl McpShape {
    /// Whether any of its options was given: then `pm add <name>` is an MCP server's.
    pub fn given(&self) -> bool {
        self.url.is_some()
            || self.command.is_some()
            || self.oauth
            || self.no_oauth
            || !self.headers.is_empty()
            || !self.env.is_empty()
            || !self.args.is_empty()
    }
}

/// An extension in the workspace's catalogue, or the catalogue: `/v1/workspaces/{ws}/extensions[/{name}]`.
pub(super) fn path(ws: &str, name: Option<&str>) -> String {
    match name {
        Some(n) => format!("/v1/workspaces/{ws}/extensions/{}", encode(n)),
        None => format!("/v1/workspaces/{ws}/extensions"),
    }
}

/// The catalogue, every kind, as a bare array or a page's `items`.
pub(super) fn catalogue(core: &Core, ws: &str) -> Result<Vec<Value>> {
    let got = core.get(&path(ws, None))?;
    let items = if got.is_array() { &got } else { &got["items"] };
    Ok(items.as_array().cloned().unwrap_or_default())
}

pub(super) fn is_mcp(v: &Value) -> bool {
    v["kind"] == "mcp"
}

// ------------------------------------------------------------------------------- add, remove

/// `pm add <name> --url …` (or `--command …`): adds an MCP server, or changes the one by that name, each option
/// given replacing what it had (`--header K=` drops one). `nodes`: `--nodes` as core takes it, None to keep its
/// `scope` (all, for a new one). Core keeps a server's grants through a change; a new one has none
/// (shipwright, thread 10562 [10798], [10804]).
/// The catalogue is read with this machine's token; the change is yours, approved on your device.
pub fn add(board: &super::Board, name: &str, s: &McpShape, nodes: Option<Value>) -> Result<()> {
    let node = board.core(None)?;
    let ws = board.workspace()?;
    let all = catalogue(&node, &ws)?;
    let now = all.iter().find(|v| v["id"] == name);
    if now.is_some_and(|v| !is_mcp(v)) {
        bail!("{name} is one of the catalogue's extensions, not an MCP server: `pm add {name}` with no --url or --command adds it");
    }
    let body = merged(now, s, nodes)?;
    let card = Card::new(format!("{} the MCP server {name}", if now.is_some() { "Change" } else { "Add" }), 1)
        .route("PUT", "/v1/workspaces/{ws}/extensions/{ext}");
    board.as_person(card)?.call("PUT", &path(&ws, Some(name)), Some(&body))?;
    let mut shown = body.clone();
    shown["scope"] = body["nodes"].clone();
    shown["agents"] = now.map(|v| v["agents"].clone()).unwrap_or_else(|| json!([]));
    println!("{} {name}: {}.", if now.is_some() { "Changed" } else { "Added" }, describe(&shown));
    match now {
        Some(_) => println!("Each agent it's for restarts with it when it's next idle."),
        None => println!("No agent has it yet: pm grant {name} <handle…>"),
    }
    if body["oauth"] == true && now.is_none_or(|v| v["oauth"] != true) {
        println!("Sign in once for every node it's on: pm sign-in {name}");
    }
    Ok(())
}

/// What the options alone say core would refuse, before core is asked: a value given in place of a secret's name
/// (never sent anywhere), OAuth with headers, a URL's variables or a program's headers.
pub fn precheck(s: &McpShape) -> Result<()> {
    let named = |given: &[String], flag: &str| -> Result<bool> {
        let mut any = false;
        for g in given {
            any |= pair(flag, g)?.1.is_some();
        }
        Ok(any)
    };
    let (headers, env) = (named(&s.headers, "--header")?, named(&s.env, "--env")?);
    let none = Map::new();
    let some: Map<String, Value> = [("K".to_string(), json!("secret:K"))].into_iter().collect();
    let pick = |b: bool| if b { &some } else { &none };
    match (&s.url, &s.command) {
        (Some(_), None) => check(false, pick(headers), pick(env), s.oauth),
        (None, Some(_)) => check(true, pick(headers), pick(env), s.oauth),
        _ if s.oauth && headers => check(false, &some, &none, true),
        _ => Ok(()),
    }
}

/// What `PUT` gets: the server as it'll be, whole. Options given replace what `now` had: a URL server made a
/// program loses its URL, headers and OAuth, and a program given a URL its command, arguments and variables.
fn merged(now: Option<&Value>, s: &McpShape, nodes: Option<Value>) -> Result<Value> {
    let had = |k: &str| now.map(|v| v[k].clone()).unwrap_or(Value::Null);
    let str_of = |v: Value| v.as_str().filter(|x| !x.is_empty()).map(str::to_string);
    let map_of = |v: Value| v.as_object().cloned().unwrap_or_default();
    let (mut url, mut command) = (str_of(had("url")), str_of(had("command")));
    let mut args: Vec<Value> = had("args").as_array().cloned().unwrap_or_default();
    let (mut headers, mut env) = (map_of(had("headers")), map_of(had("env")));
    let mut oauth = had("oauth") == true;
    if let Some(u) = &s.url {
        url = Some(u.clone());
        (command, args, env) = (None, vec![], Map::new());
    }
    if let Some(c) = &s.command {
        if url.is_some() {
            (headers, oauth) = (Map::new(), false);
        }
        if command.is_none() || !s.args.is_empty() {
            args = s.args.iter().map(|a| json!(a)).collect();
        }
        (url, command) = (None, Some(c.clone()));
    } else if !s.args.is_empty() {
        if command.is_none() {
            bail!("--args are a program's (--command): a URL server has none");
        }
        args = s.args.iter().map(|a| json!(a)).collect();
    }
    let changing = now.is_some();
    set(&mut headers, &s.headers, "--header", changing)?;
    set(&mut env, &s.env, "--env", changing)?;
    if s.oauth {
        oauth = true;
    }
    if s.no_oauth {
        oauth = false;
    }
    let program = command.is_some();
    if url.is_none() && !program {
        bail!("give its --url, or --command for a program each node runs");
    }
    check(program, &headers, &env, oauth)?;
    let mut body = json!({"kind": "mcp", "oauth": oauth});
    match (url, command) {
        (Some(u), _) => {
            body["url"] = json!(u);
            body["headers"] = Value::Object(headers);
        }
        (None, Some(c)) => {
            body["command"] = json!(c);
            body["args"] = Value::Array(args);
            body["env"] = Value::Object(env);
        }
        (None, None) => unreachable!("checked above"),
    }
    body["nodes"] = nodes.unwrap_or_else(|| match had("scope") {
        Value::Null => json!("all"),
        n => n,
    });
    Ok(body)
}

/// Why core would refuse a server, said first: a URL's secrets are headers, and OAuth leaves no room for them; a
/// program's are variables, and it never signs in.
fn check(program: bool, headers: &Map<String, Value>, env: &Map<String, Value>, oauth: bool) -> Result<()> {
    if program {
        if !headers.is_empty() {
            bail!("a program has no headers: its secrets go in --env");
        }
        if oauth {
            bail!("a program doesn't sign in with OAuth: its secrets go in --env");
        }
        return Ok(());
    }
    if !env.is_empty() {
        bail!("--env is a program's (--command): a URL's secrets go in --header");
    }
    if oauth && !headers.is_empty() {
        bail!("a server that signs in with OAuth has no headers (--header K= drops one, --no-oauth stops OAuth)");
    }
    Ok(())
}

pub fn remove_card(name: &str) -> Card {
    Card::new(format!("Remove the MCP server {name} from every node and agent"), 1)
        .route("DELETE", "/v1/workspaces/{ws}/extensions/{ext}")
}

/// `pm remove <mcp server>`: gone from every node, and from every agent it was for.
pub fn remove(core: &Core, ws: &str, name: &str) -> Result<()> {
    core.call("DELETE", &path(ws, Some(name)), None)?;
    println!("Removed {name}. Each agent it was for restarts without it when it's next idle.");
    Ok(())
}

/// Each `K=secret:NAME` into `into`; `K=` drops K where `drop` (a change), else it's refused.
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

// ------------------------------------------------------------------------------- grants

/// `grant`'s card: a call for each agent.
pub fn grant_card(name: &str, handles: &[String], on: bool) -> Card {
    let who: Vec<String> = handles.iter().map(|h| format!("@{}", h.trim().trim_start_matches('@'))).collect();
    let summary =
        if on { format!("Give {} {name}", who.join(", ")) } else { format!("Take {name} from {}", who.join(", ")) };
    Card::new(summary, who.len() as u32)
        .route(if on { "PUT" } else { "DELETE" }, "/v1/workspaces/{ws}/extensions/{ext}/agents/{handle}")
}

/// `pm grant <name> <handle…>` (`on`), or `pm revoke`: each agent given the extension, an MCP server or a claude.ai
/// connector (`claude.ai Gmail`, which goes on the agent's own list), or no longer; a line each. How many failed.
pub fn grant(core: &Core, ws: &str, name: &str, handles: &[String], on: bool) -> Result<usize> {
    let mut failed = 0;
    for h in handles.iter().map(|h| h.trim().trim_start_matches('@').to_lowercase()).filter(|h| !h.is_empty()) {
        let at = format!("{}/agents/{}", path(ws, Some(name)), encode(&h));
        let (status, answer) =
            if on { core.request("PUT", &at, Some(&json!({})), &[])? } else { core.request("DELETE", &at, None, &[])? };
        if status >= 400 {
            println!("@{h}: {}", answer["message"].as_str().unwrap_or("refused"));
            failed += 1;
        } else if on {
            println!("@{h} has {name} now: its session restarts with it when it's next idle");
        } else {
            println!("@{h} no longer has {name}: its session restarts without it when it's next idle");
        }
    }
    Ok(failed)
}

// ------------------------------------------------------------------------------- list

/// The catalogue's MCP servers, as `pm list` shows them among the extensions: name, `mcp`, and whether it's
/// ready, then where it is and how it signs in, its nodes and agents, and where it's signed in.
pub fn list_lines(servers: &[&Value]) -> Vec<String> {
    let mut out = vec![];
    for v in servers {
        let signed: Vec<&str> = v["signed_in"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let state = match (v["oauth"] == true, signed.is_empty()) {
            (true, true) => "needs sign-in",
            (true, false) => "signed in",
            (false, _) => "ready",
        };
        out.push(format!("{:<20} {:<10} {state}", py(&v["id"]), "mcp"));
        out.push(format!("{:<20} {}", "", describe(v)));
        if !signed.is_empty() {
            out.push(format!("{:<20} your sign-in is on {}", "", signed.join(", ")));
        }
    }
    out
}

/// Its URL, or its program and arguments as you'd type them.
fn target(v: &Value) -> String {
    if v["command"].is_string() {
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

/// `OAuth`, `no sign-in`, or each header (`K: secret:NAME`) or a program's variable (`K=secret:NAME`) with the
/// secret that holds it.
fn auth_text(v: &Value) -> String {
    let secrets = |field: &str, sep: &str| -> Vec<String> {
        let all = v[field].as_object().into_iter().flatten();
        all.map(|(k, s)| format!("{k}{sep}{}", s.as_str().unwrap_or_default())).collect()
    };
    let mut named = secrets("headers", ": ");
    named.extend(secrets("env", "="));
    match (v["oauth"] == true, named.is_empty()) {
        (true, _) => "OAuth".into(),
        (false, true) => "no sign-in".into(),
        (false, false) => named.join(", "),
    }
}

fn nodes_text(v: &Value) -> String {
    match v {
        Value::String(s) if s == "all" => "all nodes".into(),
        Value::String(s) => s.clone(),
        Value::Array(a) if a.is_empty() => "no nodes".into(),
        Value::Array(a) => a.iter().map(py).collect::<Vec<_>>().join(", "),
        _ => "?".into(),
    }
}

fn agents_text(v: &Value) -> String {
    let handles: Vec<String> =
        v.as_array().into_iter().flatten().filter_map(Value::as_str).map(|h| format!("@{h}")).collect();
    if handles.is_empty() {
        "no agents yet".into()
    } else {
        handles.join(", ")
    }
}

/// One line for add, list and import: `https://…, OAuth, on all nodes, for @scene` (`scope`: where it's meant to
/// be).
fn describe(v: &Value) -> String {
    format!("{}, {}, on {}, for {}", target(v), auth_text(v), nodes_text(&v["scope"]), agents_text(&v["agents"]))
}

fn py(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

// ------------------------------------------------------------------------------- sign-in

pub fn sign_in_card(name: &str, nodes: &Value) -> Card {
    let on = match nodes {
        Value::String(_) => "every node".to_string(),
        n => nodes_text(n),
    };
    Card::new(format!("Sign in to {name} for {on}"), 1).route("POST", "/v1/workspaces/{ws}/extensions/{ext}/sign-in")
}

/// `pm sign-in <name> [--nodes …]`: once for you, and core seals the token to every node in `nodes` (`"all"`, or
/// names), and to a node that joins later. Prints the link to open, on any device. An extension that runs in core
/// (GitHub) signs in the same way.
pub fn sign_in(core: &Core, ws: &str, name: &str, nodes: Value) -> Result<()> {
    let got = core.post(&format!("{}/sign-in", path(ws, Some(name))), &json!({"nodes": nodes}))?;
    let on = match &nodes {
        Value::String(_) => String::new(),
        n => format!(" for {}", nodes_text(n)),
    };
    match (got["state"].as_str().unwrap_or_default(), got["url"].as_str().filter(|u| !u.is_empty())) {
        (_, Some(url)) => {
            println!("Open this to sign in to {name}{on} (on any device):\n{url}");
            println!("Once the page says you're in, pm list shows it signed in.");
        }
        ("starting", None) => println!("{name}'s sign-in link is still being made: run this again in a moment"),
        ("failed", None) => bail!("{name}'s sign-in failed: {}", got["error"].as_str().unwrap_or("no reason given")),
        (state, None) => println!("{name}'s sign-in is {state}"),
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

/// `pm import-mcp`: reads `file`'s own `mcpServers` and adds each to core's catalogue, for every node and, until
/// `pm grant`, no agent; the number that failed. The catalogue is read with this machine's token; the vault's
/// names and the changes are yours, approved on your device.
pub fn import(board: &super::Board, file: &Path, dry_run: bool) -> Result<usize> {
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
    let node = board.core(None)?;
    let ws = board.workspace()?;
    let have: BTreeSet<String> = catalogue(&node, &ws)?.iter().map(|v| py(&v["id"])).collect();
    let core = &board.as_person(import_card(found, dry_run))?;
    let secrets: BTreeSet<String> = core
        .get(&format!("/v1/workspaces/{ws}/secrets"))?
        .as_array()
        .into_iter()
        .flatten()
        .map(|i| py(&i["name"]))
        .collect();
    let env = |k: &str| std::env::var(k).ok();
    let steps = plan(found, &have, &secrets, &env);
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
            let mut shown = p.body.clone();
            shown["scope"] = p.body["nodes"].clone();
            println!("{}{renamed}: would add, {}", p.name, describe(&shown));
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
                    if made["agents"].as_array().is_none_or(Vec::is_empty) {
                        println!("  No agent has it yet: pm grant {} <handle…>", p.name);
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

/// `import`'s card: the vault's names, then for each server at most a secret for each header or variable (stored,
/// then sealed) and the server.
fn import_card(found: &Map<String, Value>, dry_run: bool) -> Card {
    let names = |v: &Value| v.as_object().map_or(0, Map::len) as u32;
    let card = Card::new(
        if dry_run {
            "Read the vault's names, to show what importing ~/.claude.json's MCP servers would do".to_string()
        } else {
            format!("Import {} MCP server(s) from ~/.claude.json, their values stored as secrets", found.len())
        },
        1,
    )
    .route("GET", "/v1/workspaces/{ws}/secrets");
    if dry_run {
        return card;
    }
    let calls: u32 = found.values().map(|v| 1 + 2 * (names(&v["headers"]) + names(&v["env"]))).sum();
    Card { limit: (1 + calls).min(100), ..card }
        .route("POST", "/v1/workspaces/{ws}/secrets")
        .route("PUT", "/v1/workspaces/{ws}/secrets/{secret}/seals")
        .route("PUT", "/v1/workspaces/{ws}/extensions/{ext}")
}

/// Its secrets, then the server: what each secret's store said, and the server as core has it.
fn add_one(core: &Core, ws: &str, p: &Plan) -> Result<(Vec<String>, Value)> {
    let mut said = vec![];
    for (what, s, v) in &p.secrets {
        let what = what.strip_prefix("its ").unwrap_or(what);
        let note = format!("the {what} of the MCP server {} (pm import-mcp)", p.name);
        said.push(super::secrets::store(core, ws, s, v.clone(), &[], Some(&note))?);
    }
    let mut made = p.body.clone();
    made["scope"] = p.body["nodes"].clone();
    if let (Some(m), Some(got)) =
        (made.as_object_mut(), core.call("PUT", &path(ws, Some(&p.name)), Some(&p.body))?.as_object())
    {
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
                return skip("the catalogue has one by that name already");
            }
            if slugs.contains(&name) {
                return skip(&format!("another server here is called {name} too"));
            }
            let kind = cfg["type"].as_str().unwrap_or(if cfg["url"].is_string() { "http" } else { "stdio" });
            let mut body = json!({"kind": "mcp"});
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
                    body["command"] = json!(command);
                    body["args"] = json!(args);
                }
                other => return skip(&format!("it's {other}, and core's servers are http or stdio")),
            }
            if cfg.get("headersHelper").is_some() {
                return skip("a command makes its headers (headersHelper): add it by hand with --header");
            }
            let program = body["command"].is_string();
            let (field, what): (&str, fn(&str) -> String) = if program {
                ("env", |k| format!("its {k} variable"))
            } else {
                ("headers", |k| format!("its {k} header"))
            };
            let (named, stored) = match as_secrets(&name, &cfg[field], what, &mut taken, env) {
                Ok(got) => got,
                Err(why) => return skip(&why),
            };
            let no_secrets = named.is_empty();
            body["oauth"] = json!(false);
            body[field] = Value::Object(named);
            body["nodes"] = json!("all");
            let mut notes = vec![];
            if !program && no_secrets {
                notes.push(format!("If it signs in with OAuth: pm add {name} --oauth, then pm sign-in {name}"));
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

    fn shape() -> McpShape {
        McpShape::default()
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
    fn what_core_would_refuse_is_said_first() {
        let none = Map::new();
        let one: Map<String, Value> = [("A".to_string(), json!("secret:A"))].into_iter().collect();
        assert!(check(false, &none, &none, false).is_ok());
        assert!(check(false, &one, &none, false).is_ok());
        assert!(check(false, &none, &none, true).is_ok());
        assert!(check(true, &none, &one, false).is_ok());
        assert!(check(false, &one, &none, true).is_err(), "OAuth with headers");
        assert!(check(false, &none, &one, false).is_err(), "a URL's variables");
        assert!(check(true, &one, &none, false).is_err(), "a program's headers");
        assert!(check(true, &none, &none, true).is_err(), "a program's OAuth");
    }

    #[test]
    fn a_change_replaces_only_what_is_given() {
        let now = json!({"id": "linear", "kind": "mcp", "url": "https://a/mcp", "oauth": false,
                         "headers": {"Authorization": "secret:A"}, "scope": ["mac-m4"], "agents": ["scene"],
                         "nodes": [{"machine": "mac-m4", "state": "running"}], "signed_in": []});
        let url = |headers: Value, oauth: bool, nodes: Value| json!({"kind": "mcp", "oauth": oauth, "url": "https://a/mcp", "headers": headers, "nodes": nodes});
        // a header added keeps the others and where it is; one dropped with K=
        let s = McpShape { headers: vec!["X-Team=secret:T".into()], ..shape() };
        assert_eq!(
            merged(Some(&now), &s, None).unwrap(),
            url(json!({"Authorization": "secret:A", "X-Team": "secret:T"}), false, json!(["mac-m4"]))
        );
        let s = McpShape { headers: vec!["Authorization=".into()], ..shape() };
        assert_eq!(merged(Some(&now), &s, None).unwrap(), url(json!({}), false, json!(["mac-m4"])));
        // OAuth needs the headers gone; on, then off again; --nodes replaces where it is
        assert!(merged(Some(&now), &McpShape { oauth: true, ..shape() }, None).is_err());
        let s = McpShape { headers: vec!["Authorization=".into()], oauth: true, ..shape() };
        assert_eq!(merged(Some(&now), &s, Some(json!("all"))).unwrap(), url(json!({}), true, json!("all")));
        let oauth = json!({"id": "linear", "kind": "mcp", "url": "https://a/mcp", "oauth": true, "headers": {},
                           "scope": "all"});
        let s = McpShape { no_oauth: true, ..shape() };
        assert_eq!(merged(Some(&oauth), &s, None).unwrap(), url(json!({}), false, json!("all")));
        // a new URL keeps its headers
        let s = McpShape { url: Some("https://b/mcp".into()), ..shape() };
        let b = merged(Some(&now), &s, None).unwrap();
        assert_eq!(
            (b["url"].clone(), b["headers"].clone()),
            (json!("https://b/mcp"), json!({"Authorization": "secret:A"}))
        );
        // a URL server made a program loses its URL, headers and OAuth
        let s = McpShape {
            command: Some("uvx".into()),
            args: vec!["mcp-linear".into()],
            env: vec!["LINEAR_API_KEY=secret:A".into()],
            ..shape()
        };
        assert_eq!(
            merged(Some(&oauth), &s, None).unwrap(),
            json!({"kind": "mcp", "oauth": false, "command": "uvx", "args": ["mcp-linear"],
                   "env": {"LINEAR_API_KEY": "secret:A"}, "nodes": "all"})
        );
        // a program's arguments or variables alone; a program given a URL loses them
        let prog = json!({"id": "fs", "kind": "mcp", "command": "npx", "args": ["a"], "oauth": false,
                          "env": {"K": "secret:K"}, "scope": "all"});
        let s = McpShape { args: vec!["b".into()], ..shape() };
        assert_eq!(merged(Some(&prog), &s, None).unwrap()["args"], json!(["b"]));
        assert!(merged(Some(&now), &s, None).is_err(), "--args on a URL server");
        let s = McpShape { env: vec!["K=".into(), "J=secret:J".into()], ..shape() };
        assert_eq!(merged(Some(&prog), &s, None).unwrap()["env"], json!({"J": "secret:J"}));
        let s = McpShape { headers: vec!["A=secret:A".into()], ..shape() };
        assert!(merged(Some(&prog), &s, None).is_err(), "a program's headers");
        let s = McpShape { url: Some("https://fs/mcp".into()), ..shape() };
        assert_eq!(
            merged(Some(&prog), &s, None).unwrap(),
            json!({"kind": "mcp", "oauth": false, "url": "https://fs/mcp", "headers": {}, "nodes": "all"})
        );
        // a new one: where it is, on every node unless --nodes says; nothing to drop yet
        assert!(merged(None, &McpShape { oauth: true, ..shape() }, None).is_err(), "no URL or command");
        let s = McpShape { url: Some("https://n/mcp".into()), oauth: true, ..shape() };
        assert_eq!(
            merged(None, &s, None).unwrap(),
            json!({"kind": "mcp", "oauth": true, "url": "https://n/mcp", "headers": {}, "nodes": "all"})
        );
        let s = McpShape { url: Some("https://n/mcp".into()), headers: vec!["A=".into()], ..shape() };
        assert!(merged(None, &s, None).is_err(), "a new one has no header to drop");
    }

    #[test]
    fn mcp_servers_among_the_extensions() {
        let all = [
            json!({"id": "linear", "kind": "mcp", "url": "https://mcp.linear.app/mcp", "oauth": true, "headers": {},
                   "scope": "all", "agents": ["scene"], "signed_in": ["mac-m4"]}),
            json!({"id": "grafana", "kind": "mcp", "command": "uvx", "args": ["mcp-grafana", "--org id"],
                   "oauth": false, "env": {"GRAFANA_API_KEY": "secret:GRAFANA_KEY"}, "scope": ["mac-m4"],
                   "agents": [], "signed_in": []}),
            json!({"id": "new", "kind": "mcp", "url": "https://new.example/mcp", "oauth": true, "headers": {},
                   "scope": ["nixos"], "agents": ["scene", "loupe"], "signed_in": []}),
        ];
        let refs: Vec<&Value> = all.iter().collect();
        assert_eq!(
            list_lines(&refs),
            [
                format!("{:<20} {:<10} signed in", "linear", "mcp"),
                format!("{:<20} https://mcp.linear.app/mcp, OAuth, on all nodes, for @scene", ""),
                format!("{:<20} your sign-in is on mac-m4", ""),
                format!("{:<20} {:<10} ready", "grafana", "mcp"),
                format!(
                    "{:<20} uvx mcp-grafana '--org id', GRAFANA_API_KEY=secret:GRAFANA_KEY, on mac-m4, for no agents yet",
                    ""
                ),
                format!("{:<20} {:<10} needs sign-in", "new", "mcp"),
                format!("{:<20} https://new.example/mcp, OAuth, on nixos, for @scene, @loupe", ""),
            ]
        );
        let plain = json!({"url": "https://x/mcp", "oauth": false, "headers": {"A": "secret:A"}, "scope": "all"});
        assert_eq!(describe(&plain), "https://x/mcp, A: secret:A, on all nodes, for no agents yet");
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
        let steps = plan(&found, &have, &secrets, &env);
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
                r#"linear: add {"kind":"mcp","url":"https://mcp.linear.app/mcp","oauth":false,"headers":{"Authorization":"secret:MCP_LINEAR_AUTHORIZATION"},"nodes":"all"} [its Authorization header→MCP_LINEAR_AUTHORIZATION]"#,
                r#"grafana: add {"kind":"mcp","command":"uvx","args":["mcp-grafana"],"oauth":false,"env":{"GRAFANA_API_KEY":"secret:MCP_GRAFANA_GRAFANA_API_KEY","GRAFANA_URL":"secret:GRAFANA_URL"},"nodes":"all"} [its GRAFANA_API_KEY variable→MCP_GRAFANA_GRAFANA_API_KEY]"#,
                r#"fs: add {"kind":"mcp","command":"npx","args":["-y","@modelcontextprotocol/server-filesystem","/tmp"],"oauth":false,"env":{},"nodes":"all"} []"#,
                "old: skip, it's sse, and core's servers are http or stdio",
                "kept: skip, the catalogue has one by that name already",
                r#"apikey: add {"kind":"mcp","url":"https://k.example/mcp","oauth":false,"headers":{"X-Api-Key":"secret:MCP_APIKEY_X_API_KEY_2","X-Org":"secret:ORG"},"nodes":"all"} [its X-Api-Key header→MCP_APIKEY_X_API_KEY_2]"#,
                "unset: skip, its Authorization header uses ${NOT_SET}, which isn't set here",
                r#"deflt: add {"kind":"mcp","url":"https://d.example/mcp","oauth":false,"headers":{"X-Region":"secret:MCP_DEFLT_X_REGION"},"nodes":"all"} [its X-Region header→MCP_DEFLT_X_REGION]"#,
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
        let one: Map<String, Value> = [("x".to_string(), json!({"url": "https://x/mcp"}))].into_iter().collect();
        let Step::Add(x) = &plan(&one, &have, &secrets, &env)[0] else { panic!() };
        assert_eq!(x.notes, ["If it signs in with OAuth: pm add x --oauth, then pm sign-in x"]);
    }

    #[test]
    fn values_never_show() {
        let found: Map<String, Value> = serde_json::from_value(json!({
            "a": {"type": "http", "url": "https://a/mcp", "headers": {"Authorization": "Bearer tok_SHOULD_NOT_SHOW"}},
        }))
        .unwrap();
        let steps = plan(&found, &BTreeSet::new(), &BTreeSet::new(), &|_| None);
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
