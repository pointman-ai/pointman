//! MCP servers, as extensions of kind `mcp` (James, thread 10562 [10776]; the interface in [10785]): a server
//! by its URL, or a program each node runs, kept in core's catalogue beside the other extensions. `pm add <name>
//! --url …` adds one, or changes the one by that name; `pm list` shows them among the extensions; `pm remove` and
//! `pm sign-in` act on them as on any extension; `pm agent <handle> add|remove <name>` gives one to an agent or
//! takes it away; and `pm import-mcp` brings in ~/.claude.json's once. A header's or a program's variable's value
//! is a vault secret, named (`secret:LINEAR_KEY`), never the value: the node reads it from the vault as itself.
//! `import-mcp` stores the values it finds as secrets, sealed here as `pointman secrets add` does, and prints none
//! of them. Adding and removing one is this machine's node's, with nothing to approve, as every `pm add` is
//! (James, thread 649 [12177]); `sign-in`, `agent` and `import-mcp` act as you. (`pointman mcp` is something else:
//! the board's own server, which Claude Code starts.)

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{bail, Context, Result};
use serde_json::{json, Map, Value};
use zeroize::Zeroizing;

use super::api::{Card, Core};
use super::typed;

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

/// The workspace's extensions, every kind (ExtensionService.ListExtensions, each page), and the handles of the
/// members they name (each page's `linked`).
pub(super) struct Catalogue {
    pub extensions: Vec<Value>,
    handles: BTreeMap<String, String>,
}

impl Catalogue {
    /// The one called `id`.
    pub fn get(&self, id: &str) -> Option<&Value> {
        self.extensions.iter().find(|e| e["id"] == id)
    }

    /// Agents' member ids (an extension's `agents`) as their handles.
    pub fn agents(&self, ids: &Value) -> Vec<String> {
        handles_of(&self.handles, ids)
    }
}

pub(super) fn catalogue(core: &Core, ws: &str) -> Result<Catalogue> {
    let pages = pages(core, "ExtensionService.ListExtensions", json!({"workspace": {"id": ws}}))?;
    let extensions = pages.iter().flat_map(|p| list(&p["extensions"]).iter().cloned()).collect();
    Ok(Catalogue { extensions, handles: linked_handles(&pages) })
}

/// The members a typed answer links (its `linked.members`): each one's handle, by id.
pub(super) fn linked_handles(answers: &[Value]) -> BTreeMap<String, String> {
    let members = answers.iter().flat_map(|a| list(&a["linked"]["members"]));
    members.map(|m| (text(&m["id"]).to_string(), text(&m["handle"]).to_string())).collect()
}

/// Member ids as their handles, by `handles`; one it hasn't, as its id.
fn handles_of(handles: &BTreeMap<String, String>, ids: &Value) -> Vec<String> {
    list(ids).iter().map(|i| handles.get(text(i)).cloned().unwrap_or_else(|| text(i).to_string())).collect()
}

/// Every page of a typed list call, its answers whole (their `linked` too), as [`typed::every`] asks for them.
fn pages(core: &Core, method: &str, mut req: Value) -> Result<Vec<Value>> {
    let mut out: Vec<Value> = vec![];
    loop {
        let got = typed::call(core, method, req.clone())?;
        let next = got["page"]["next"].as_str().map(str::to_string);
        out.push(got);
        match next {
            Some(next) if req["page"]["after"] == next.as_str() => bail!("{method}: core gave page {next} twice"),
            Some(next) => req["page"] = json!({"after": next}),
            None => return Ok(out),
        }
    }
}

/// A reference as its text (TYPES-20): its name (`{"name": "mac-m4"}`), else its id (`{"id": "rota"}`); text as it is.
pub(super) fn text(v: &Value) -> &str {
    v["name"].as_str().filter(|n| !n.is_empty()).or(v["id"].as_str()).or(v.as_str()).unwrap_or("")
}

/// An enum's value as a word: `STATE_NEEDS_SIGN_IN` is `needs_sign_in` (`prefix` "STATE_"); unset, "".
pub(super) fn word(v: &Value, prefix: &str) -> String {
    v.as_str().map(|e| e.strip_prefix(prefix).unwrap_or(e).to_lowercase()).unwrap_or_default()
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}

pub(super) fn is_mcp(v: &Value) -> bool {
    v["kind"] == "KIND_MCP"
}

/// What an update sends whole, as `add` makes it: every field a server has (UpdateMcpServer's `update_mask`).
const EVERY_FIELD: &str = "transport,url,command,args,oauth,headers,env,scope";

// ------------------------------------------------------------------------------- add, remove

/// `pm add <name> --url …` (or `--command …`): adds an MCP server (CreateMcpServer), or changes the one by that name
/// (UpdateMcpServer, sent whole), each option given replacing what it had (`--header K=` drops one). `nodes`: the
/// machines `--nodes` names, none for every node, or None to keep where it is (every node, for a new one). Core keeps
/// a server's grants through a change; a new one has none (shipwright, thread 10562 [10798], [10804]).
/// The catalogue is read, and the server changed, with this machine's node's token.
pub fn add(board: &super::Board, name: &str, s: &McpShape, nodes: Option<Vec<String>>) -> Result<()> {
    let node = board.core(None)?;
    let ws = board.workspace()?;
    let all = catalogue(&node, &ws)?;
    let now = all.get(name);
    if now.is_some_and(|v| !is_mcp(v)) {
        bail!("{name} is one of the catalogue's extensions, not an MCP server: `pm add {name}` with no --url or --command adds it");
    }
    let had = now.map(|v| &v["mcpServer"]);
    let server = merged(had, s, nodes)?;
    let ws_id = json!({"id": ws});
    match had {
        Some(_) => typed::call(
            &node,
            "McpServerService.UpdateMcpServer",
            json!({"workspace": ws_id, "mcpServer": {"id": name}, "changes": server, "updateMask": EVERY_FIELD}),
        )?,
        None => typed::call(
            &node,
            "McpServerService.CreateMcpServer",
            json!({"workspace": ws_id, "name": name, "mcpServer": server}),
        )?,
    };
    let agents = had.map(|h| all.agents(&h["agents"])).unwrap_or_default();
    println!("{} {name}: {}.", if had.is_some() { "Changed" } else { "Added" }, describe(&server, &agents));
    match had {
        Some(_) => println!("Each agent it's for restarts with it when it's next idle."),
        None => println!("No agent has it yet: pm agent <handle> add {name}"),
    }
    if server["oauth"] == true && had.is_none_or(|v| v["oauth"] != true) {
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

/// The server as it'll be, whole (a McpServer). Options given replace what `now` had: a URL server made a program
/// loses its URL, headers and OAuth, and a program given a URL its command, arguments and variables.
fn merged(now: Option<&Value>, s: &McpShape, nodes: Option<Vec<String>>) -> Result<Value> {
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
    let mut body = match (url, command) {
        (Some(u), _) => json!({"transport": "TRANSPORT_HTTP", "oauth": oauth, "url": u, "headers": headers}),
        (None, Some(c)) => {
            json!({"transport": "TRANSPORT_STDIO", "oauth": oauth, "command": c, "args": args, "env": env})
        }
        (None, None) => unreachable!("checked above"),
    };
    // where it is: none named, every node (ones that join later too); the machines named; no --nodes, as it was
    // (unset, for a new one: every node)
    let scope = match nodes {
        Some(names) if names.is_empty() => json!({"all": true}),
        Some(names) => json!({"machines": names.into_iter().map(|n| json!({"name": n})).collect::<Vec<_>>()}),
        None => had("scope"),
    };
    if !scope.is_null() {
        body["scope"] = scope;
    }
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

/// `pm remove <mcp server>`: gone from every node, and from every agent it was for.
pub fn remove(core: &Core, ws: &str, name: &str) -> Result<()> {
    let req = json!({"workspace": {"id": ws}, "mcpServer": {"id": name}});
    typed::call(core, "McpServerService.DeleteMcpServer", req)?;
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

// ------------------------------------------------------------------------------- list

/// The catalogue's MCP servers (extensions of kind mcp), as `pm list` shows them among the extensions: name, `mcp`,
/// and whether it's ready, then where it is and how it signs in, its nodes and agents, and where it's signed in.
pub(super) fn list_lines(servers: &[&Value], all: &Catalogue) -> Vec<String> {
    let mut out = vec![];
    for e in servers {
        let v = &e["mcpServer"];
        let signed: Vec<&str> = list(&v["signedIn"]).iter().map(text).collect();
        let state = match (v["oauth"] == true, signed.is_empty()) {
            (true, true) => "needs sign-in",
            (true, false) => "signed in",
            (false, _) => "ready",
        };
        out.push(format!("{:<20} {:<10} {state}", text(&e["id"]), "mcp"));
        out.push(format!("{:<20} {}", "", describe(v, &all.agents(&v["agents"]))));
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

/// A server's `scope`: every node (`all`, or unset), its machines, or none of them.
fn nodes_text(scope: &Value) -> String {
    if scope.is_null() || scope["all"] == true {
        return "all nodes".into();
    }
    match list(&scope["machines"]) {
        [] => "no nodes".into(),
        names => names.iter().map(|n| text(n).to_string()).collect::<Vec<_>>().join(", "),
    }
}

fn agents_text(handles: &[String]) -> String {
    if handles.is_empty() {
        "no agents yet".into()
    } else {
        handles.iter().map(|h| format!("@{h}")).collect::<Vec<_>>().join(", ")
    }
}

/// One line for add, list and import: `https://…, OAuth, on all nodes, for @scene`, of a server (a McpServer) and
/// the agents it's for.
fn describe(v: &Value, agents: &[String]) -> String {
    format!("{}, {}, on {}, for {}", target(v), auth_text(v), nodes_text(&v["scope"]), agents_text(agents))
}

fn py(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

// ------------------------------------------------------------------------------- sign-in

/// The route a sign-in's card carries (ExtensionSignInService.CreateSignIn's).
pub const SIGN_IN: &str = "/v1/workspaces/{ws}/signIns";

/// A sign-in's card: on the machines `nodes` names, none for every node.
pub fn sign_in_card(name: &str, nodes: &[String]) -> Card {
    let on = if nodes.is_empty() { "every node".to_string() } else { nodes.join(", ") };
    Card::new(format!("Sign in to {name} for {on}"), 1).route("POST", SIGN_IN)
}

/// The request of a sign-in to `name`, on the machines `nodes` names (none: every one it's on).
pub fn sign_in_request(ws: &str, name: &str, nodes: &[String]) -> Value {
    let mut req = json!({"workspace": {"id": ws}, "extension": {"id": name}});
    if !nodes.is_empty() {
        req["nodes"] = nodes.iter().map(|n| json!({"name": n})).collect();
    }
    req
}

/// `pm sign-in <name> [--nodes …]`: once for you, and core seals the token to every node in `nodes` (none: every
/// node), and to a node that joins later. Prints the link to open, on any device. An extension that runs in core
/// (GitHub) signs in the same way.
pub fn sign_in(core: &Core, ws: &str, name: &str, nodes: &[String]) -> Result<()> {
    let got = typed::call(core, "ExtensionSignInService.CreateSignIn", sign_in_request(ws, name, nodes))?;
    let got = &got["signIn"];
    let on = if nodes.is_empty() { String::new() } else { format!(" for {}", nodes.join(", ")) };
    match (word(&got["state"], "STATE_"), got["url"].as_str().filter(|u| !u.is_empty())) {
        (_, Some(url)) => {
            println!("Open this to sign in to {name}{on} (on any device):\n{url}");
            println!("Once the page says you're in, pm list shows it signed in.");
        }
        (state, None) if state == "starting" => {
            println!("{name}'s sign-in link is still being made: run this again in a moment")
        }
        (state, None) if state == "failed" => {
            bail!("{name}'s sign-in failed: {}", got["error"].as_str().unwrap_or("no reason given"))
        }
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
    /// The server (a McpServer), its headers' and variables' values already swapped for `secret:` names.
    body: Value,
    secrets: Vec<Stored>,
    notes: Vec<String>,
}

/// `pm import-mcp`: reads `file`'s own `mcpServers` and adds each to core's catalogue, for every node and, until
/// `pm agent <handle> add`, no agent; the number that failed. The catalogue is read with this machine's token; the vault's
/// names and the changes are yours, approved on your device.
pub fn import(board: &super::Board, file: &Path, dry_run: bool) -> Result<usize> {
    let shown = file.display().to_string().replacen(&crate::config::home().display().to_string(), "~", 1);
    let raw = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            println!("No {shown} here, so nothing to import");
            return Ok(0);
        }
        Err(e) => return Err(e).with_context(|| format!("reading {shown}")),
    };
    let config: Value = serde_json::from_str(&raw).with_context(|| format!("{shown} isn't JSON"))?;
    drop(raw);
    let Some(found) = config["mcpServers"].as_object().filter(|m| !m.is_empty()) else {
        println!("{shown} has no servers of its own (a project's aren't imported), so nothing to import");
        return Ok(0);
    };
    let node = board.core(None)?;
    let ws = board.workspace()?;
    let have: BTreeSet<String> = catalogue(&node, &ws)?.extensions.iter().map(|v| text(&v["id"]).to_string()).collect();
    let core = &board.as_person(import_card(found, dry_run))?;
    // a page of core's most, so the card's one call for it reads them all
    let names = json!({"workspace": {"id": ws}, "page": {"limit": 200}});
    let secrets: BTreeSet<String> =
        typed::every(core, "SecretService.ListSecrets", names, "secrets")?.iter().map(|i| py(&i["name"])).collect();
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
            println!("{}{renamed}: would add, {}", p.name, describe(&p.body, &[]));
            for (what, s, _) in &p.secrets {
                println!("  would store {what}'s value as the secret {s} (not shown)");
            }
        } else {
            match add_one(core, &ws, &p) {
                Ok((lines, agents)) => {
                    println!("{}{renamed}: added, {}", p.name, describe(&p.body, &agents));
                    for l in lines {
                        println!("  {l}");
                    }
                    if agents.is_empty() {
                        println!("  No agent has it yet: pm agent <handle> add {}", p.name);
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
        .route("POST", "/v1/workspaces/{ws}/secrets/{secret}/versions")
        .route("POST", "/v1/workspaces/{ws}/secrets/{secret}/versions/{secret_version}:seal")
        .route("POST", "/v1/workspaces/{ws}/mcp-servers")
}

/// Its secrets, then the server: what each secret's store said, and the agents core says the server is for.
fn add_one(core: &Core, ws: &str, p: &Plan) -> Result<(Vec<String>, Vec<String>)> {
    let mut said = vec![];
    for (what, s, v) in &p.secrets {
        let what = what.strip_prefix("its ").unwrap_or(what);
        let note = format!("the {what} of the MCP server {} (pm import-mcp)", p.name);
        said.push(super::secrets::store(core, ws, s, super::secrets::env_payload(s, v)?, &[], Some(&note))?);
    }
    let req = json!({"workspace": {"id": ws}, "name": p.name, "mcpServer": p.body});
    let made = typed::call(core, "McpServerService.CreateMcpServer", req)?;
    let agents = handles_of(&linked_handles(std::slice::from_ref(&made)), &made["mcpServer"]["agents"]);
    Ok((said, agents))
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
            let mut body = json!({});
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
                    body["transport"] = json!("TRANSPORT_HTTP");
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
                    body["transport"] = json!("TRANSPORT_STDIO");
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
        // as ListExtensions has a server: its `mcpServer`, in protobuf's standard JSON
        let now = json!({"name": {"id": "linear"}, "transport": "TRANSPORT_HTTP", "url": "https://a/mcp",
                         "headers": {"Authorization": "secret:A"}, "scope": {"machines": [{"name": "mac-m4"}]},
                         "agents": [{"id": "mem_3"}]});
        let url = |headers: Value, oauth: bool, scope: Option<Value>| {
            let mut v =
                json!({"transport": "TRANSPORT_HTTP", "oauth": oauth, "url": "https://a/mcp", "headers": headers});
            if let Some(n) = scope {
                v["scope"] = n;
            }
            v
        };
        let mac = || Some(json!({"machines": [{"name": "mac-m4"}]}));
        // a header added keeps the others and where it is; one dropped with K=
        let s = McpShape { headers: vec!["X-Team=secret:T".into()], ..shape() };
        assert_eq!(
            merged(Some(&now), &s, None).unwrap(),
            url(json!({"Authorization": "secret:A", "X-Team": "secret:T"}), false, mac())
        );
        let s = McpShape { headers: vec!["Authorization=".into()], ..shape() };
        assert_eq!(merged(Some(&now), &s, None).unwrap(), url(json!({}), false, mac()));
        // OAuth needs the headers gone; on, then off again; --nodes replaces where it is (`all`: every node)
        assert!(merged(Some(&now), &McpShape { oauth: true, ..shape() }, None).is_err());
        let s = McpShape { headers: vec!["Authorization=".into()], oauth: true, ..shape() };
        assert_eq!(merged(Some(&now), &s, Some(vec![])).unwrap(), url(json!({}), true, Some(json!({"all": true}))));
        let s = McpShape { headers: vec!["X=secret:X".into()], ..shape() };
        assert_eq!(
            merged(Some(&now), &s, Some(vec!["nixos".into()])).unwrap()["scope"],
            json!({"machines": [{"name": "nixos"}]})
        );
        let oauth = json!({"name": {"id": "linear"}, "transport": "TRANSPORT_HTTP", "url": "https://a/mcp",
                           "oauth": true});
        let s = McpShape { no_oauth: true, ..shape() };
        assert_eq!(merged(Some(&oauth), &s, None).unwrap(), url(json!({}), false, None));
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
            json!({"transport": "TRANSPORT_STDIO", "oauth": false, "command": "uvx", "args": ["mcp-linear"],
                   "env": {"LINEAR_API_KEY": "secret:A"}})
        );
        // a program's arguments or variables alone; a program given a URL loses them
        let prog = json!({"name": {"id": "fs"}, "transport": "TRANSPORT_STDIO", "command": "npx", "args": ["a"],
                          "env": {"K": "secret:K"}});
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
            json!({"transport": "TRANSPORT_HTTP", "oauth": false, "url": "https://fs/mcp", "headers": {}})
        );
        // a new one: on every node unless --nodes says; nothing to drop yet
        assert!(merged(None, &McpShape { oauth: true, ..shape() }, None).is_err(), "no URL or command");
        let s = McpShape { url: Some("https://n/mcp".into()), oauth: true, ..shape() };
        assert_eq!(
            merged(None, &s, None).unwrap(),
            json!({"transport": "TRANSPORT_HTTP", "oauth": true, "url": "https://n/mcp", "headers": {}})
        );
        let s = McpShape { url: Some("https://n/mcp".into()), headers: vec!["A=".into()], ..shape() };
        assert!(merged(None, &s, None).is_err(), "a new one has no header to drop");
    }

    #[test]
    fn mcp_servers_among_the_extensions() {
        let server = |id: &str, m: Value| json!({"id": id, "name": id, "kind": "KIND_MCP", "mcpServer": m});
        let all = Catalogue {
            extensions: vec![
                server(
                    "linear",
                    json!({"name": {"id": "linear"}, "transport": "TRANSPORT_HTTP",
                           "url": "https://mcp.linear.app/mcp", "oauth": true, "scope": {"all": true},
                           "agents": [{"id": "mem_3"}],
                           "signedIn": [{"name": "mac-m4"}]}),
                ),
                server(
                    "grafana",
                    json!({"name": {"id": "grafana"}, "transport": "TRANSPORT_STDIO", "command": "uvx",
                           "args": ["mcp-grafana", "--org id"], "env": {"GRAFANA_API_KEY": "secret:GRAFANA_KEY"},
                           "scope": {"machines": [{"name": "mac-m4"}]}}),
                ),
                server(
                    "new",
                    json!({"name": {"id": "new"}, "transport": "TRANSPORT_HTTP", "url": "https://new.example/mcp",
                           "oauth": true, "scope": {"machines": [{"name": "nixos"}]},
                           "agents": [{"id": "mem_3"}, {"id": "mem_9"}]}),
                ),
            ],
            handles: linked_handles(&[json!({"linked": {"members": [
                {"id": "mem_3", "kind": "KIND_AGENT", "handle": "scene"},
                {"id": "mem_9", "kind": "KIND_AGENT", "handle": "loupe"}]}})]),
        };
        let refs: Vec<&Value> = all.extensions.iter().collect();
        assert_eq!(
            list_lines(&refs, &all),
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
        let plain = json!({"transport": "TRANSPORT_HTTP", "url": "https://x/mcp", "headers": {"A": "secret:A"}});
        assert_eq!(describe(&plain, &[]), "https://x/mcp, A: secret:A, on all nodes, for no agents yet");
        let nowhere = json!({"transport": "TRANSPORT_HTTP", "url": "https://x/mcp", "scope": {}});
        assert_eq!(describe(&nowhere, &[]), "https://x/mcp, no sign-in, on no nodes, for no agents yet");
        // a member the answer didn't link is said by its id
        assert_eq!(all.agents(&json!([{"id": "mem_3"}, {"id": "mem_4"}])), ["scene", "mem_4"]);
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
                r#"linear: add {"transport":"TRANSPORT_HTTP","url":"https://mcp.linear.app/mcp","oauth":false,"headers":{"Authorization":"secret:MCP_LINEAR_AUTHORIZATION"}} [its Authorization header→MCP_LINEAR_AUTHORIZATION]"#,
                r#"grafana: add {"transport":"TRANSPORT_STDIO","command":"uvx","args":["mcp-grafana"],"oauth":false,"env":{"GRAFANA_API_KEY":"secret:MCP_GRAFANA_GRAFANA_API_KEY","GRAFANA_URL":"secret:GRAFANA_URL"}} [its GRAFANA_API_KEY variable→MCP_GRAFANA_GRAFANA_API_KEY]"#,
                r#"fs: add {"transport":"TRANSPORT_STDIO","command":"npx","args":["-y","@modelcontextprotocol/server-filesystem","/tmp"],"oauth":false,"env":{}} []"#,
                "old: skip, it's sse, and core's servers are http or stdio",
                "kept: skip, the catalogue has one by that name already",
                r#"apikey: add {"transport":"TRANSPORT_HTTP","url":"https://k.example/mcp","oauth":false,"headers":{"X-Api-Key":"secret:MCP_APIKEY_X_API_KEY_2","X-Org":"secret:ORG"}} [its X-Api-Key header→MCP_APIKEY_X_API_KEY_2]"#,
                "unset: skip, its Authorization header uses ${NOT_SET}, which isn't set here",
                r#"deflt: add {"transport":"TRANSPORT_HTTP","url":"https://d.example/mcp","oauth":false,"headers":{"X-Region":"secret:MCP_DEFLT_X_REGION"}} [its X-Region header→MCP_DEFLT_X_REGION]"#,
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
        assert!(!describe(&p.body, &[]).contains("SHOULD_NOT_SHOW"));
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
