//! `pointman agents register [handle…]` (boardsmith, #board-eng [7940]): agents that post under a name
//! nothing wakes (a session that chose its name, like shipwright, or an agent with its own token that no
//! machine runs), registered where they run so a mention wakes them there. Core lists them with where each
//! seems to run (`GET …/agents/unregistered`); registering is an owner's or admin's, as you
//! (`PUT …/agents/{handle}/registration`). A folder on this machine is checked against its allowlist first,
//! as its node checks every wake.
//!
//! `pointman agents move <name>` (MB-418; loupe, thread 8162): a Claude Code session running anywhere else on this
//! machine (James's own herdr session) brought into the node, which detects only the sessions it runs in its
//! own herdr session. Run in the session's pane, or given `--pane` and `--herdr-session`. The node checks it
//! could start there (`agent.move.check` on its socket); then it's registered with core as you, with its
//! conversation's id, and the node moves it (`agent.move`): once it's idle, `/exit` there and `claude --resume`
//! in the node (moves.rs). From outside the session the command follows each step to the end; inside it, it
//! can't (the session ends), so `--status` says how it went.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};

use crate::wakes::Allow;

/// Core as the command needs it (a test's own stands in).
pub trait Registry {
    /// `GET /v1/workspaces/{ws}/agents/unregistered`.
    fn unregistered(&self) -> Result<Vec<Value>>;
    /// `PUT /v1/workspaces/{ws}/agents/{handle}/registration`.
    fn register(&self, handle: &str, body: &Value) -> Result<Value>;
}

/// What the command was given.
pub struct Register<'a> {
    pub handles: &'a [String],
    pub machine: Option<&'a str>,
    pub folder: Option<&'a str>,
    /// Register every one listed without asking.
    pub yes: bool,
}

/// One to register: handle, machine, folder.
type Plan = (String, String, String);

fn text(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string)
}

fn line(a: &Value) -> String {
    let h = text(a, "handle").unwrap_or_default();
    let where_ = match (text(a, "machine"), text(a, "folder")) {
        (Some(m), Some(f)) => format!("{m}  {f}"),
        (Some(m), None) => format!("{m}  (folder unknown)"),
        _ => "(where it runs is unknown)".into(),
    };
    let what = if a["session"] == true {
        if a["open"] == true {
            "a named session, open now"
        } else {
            "a named session, closed"
        }
    } else {
        "its own token"
    };
    format!("  @{h:<20} {where_}  ({what})")
}

/// `here`: this machine's name, whose allowlist (`allow_file`) a folder here must pass; `ask` says yes or no.
pub fn register(
    a: &Register,
    core: &dyn Registry,
    here: &str,
    allow_file: &Path,
    ask: &mut dyn FnMut(&str) -> bool,
    out: &mut dyn Write,
) -> Result<()> {
    if (a.machine.is_some() || a.folder.is_some()) && a.handles.len() != 1 {
        bail!("--machine and --folder are for one agent: pointman agents register <handle> --machine M --folder F");
    }
    let listed = core.unregistered()?;
    let mut plan: Vec<Plan> = vec![];
    if a.handles.is_empty() {
        if listed.is_empty() {
            writeln!(out, "Every agent that posts is registered: a mention wakes each where it runs.")?;
            return Ok(());
        }
        writeln!(out, "Agents that post under a name nothing wakes ({}):", listed.len())?;
        for x in &listed {
            writeln!(out, "{}", line(x))?;
        }
        let (known, unknown): (Vec<&Value>, Vec<&Value>) =
            listed.iter().partition(|x| text(x, "machine").is_some() && text(x, "folder").is_some());
        for x in &unknown {
            let h = text(x, "handle").unwrap_or_default();
            writeln!(out, "@{h}: where it runs is unknown, so: pointman agents register {h} --machine M --folder F")?;
        }
        if known.is_empty() {
            return Ok(());
        }
        if !a.yes && !ask(&format!("Register {} where each runs, so a mention wakes it there? [y/N] ", known.len())) {
            writeln!(out, "Nothing registered.")?;
            return Ok(());
        }
        plan.extend(known.iter().map(|x| {
            (
                text(x, "handle").unwrap_or_default(),
                text(x, "machine").unwrap_or_default(),
                text(x, "folder").unwrap_or_default(),
            )
        }));
    } else {
        for h in a.handles {
            let h = h.trim_start_matches('@').to_lowercase();
            let seen = listed.iter().find(|x| text(x, "handle").as_deref() == Some(h.as_str()));
            let machine = a.machine.map(str::to_string).or_else(|| seen.and_then(|x| text(x, "machine")));
            let folder = a.folder.map(str::to_string).or_else(|| seen.and_then(|x| text(x, "folder")));
            match (machine, folder) {
                (Some(m), Some(f)) => plan.push((h, m, f)),
                _ if seen.is_none() && a.machine.is_none() => bail!(
                    "@{h} isn't an agent core lists as unregistered (registered already, or never posted): give \
                     --machine and --folder to register it anyway"
                ),
                _ => bail!("where @{h} runs is unknown: pointman agents register {h} --machine M --folder F"),
            }
        }
    }
    let mut failed = 0;
    for (h, machine, folder) in plan {
        if machine == here {
            // this machine's node would refuse every wake outside its allowlist: say so now
            if let Err(e) = Allow::load(allow_file).and_then(|al| al.check_folder(&folder)) {
                writeln!(out, "@{h} not registered: {e}")?;
                failed += 1;
                continue;
            }
        }
        match core.register(&h, &json!({"machine": machine, "folder": folder})) {
            Ok(_) => writeln!(out, "@{h} registered on {machine} in {folder}: a mention wakes it there.")?,
            Err(e) => {
                writeln!(out, "@{h} not registered: {e:#}")?;
                failed += 1;
            }
        }
    }
    if failed > 0 {
        bail!("{failed} not registered");
    }
    Ok(())
}

/// Core as you, in your workspace.
struct AsPerson {
    core: super::api::Core,
    ws: String,
}

impl Registry for AsPerson {
    fn unregistered(&self) -> Result<Vec<Value>> {
        let v = self.core.get(&format!("/v1/workspaces/{}/agents/unregistered", self.ws))?;
        Ok(v.as_array().cloned().unwrap_or_default())
    }

    fn register(&self, handle: &str, body: &Value) -> Result<Value> {
        let path = format!("/v1/workspaces/{}/agents/{}/registration", self.ws, super::health::encode(handle));
        self.core.call("PUT", &path, Some(body))
    }
}

pub fn register_here(a: &Register) -> Result<()> {
    let board = super::board()?;
    let card = super::api::Card::new(
        format!("Register agents that nothing wakes, to run on {}", a.machine.unwrap_or(&board.name)),
        100,
    )
    .route("GET", "/v1/workspaces/{ws}/agents/unregistered")
    .route("PUT", "/v1/workspaces/{ws}/agents/{handle}/registration");
    let core = board
        .as_person(card)
        .map_err(|e| anyhow::anyhow!(e.to_string().replacen("this acts", "registering an agent acts", 1)))?;
    let ws = super::api::workspace(&core)?;
    let allow = match crate::config::env("NODE_ALLOW") {
        Some(p) => crate::config::expand(Path::new(&p)),
        None => crate::wakes::default_allow_file(),
    };
    let mut ask = |prompt: &str| {
        print!("{prompt}");
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).is_ok() && matches!(line.trim().to_lowercase().as_str(), "y" | "yes")
    };
    register(a, &AsPerson { core, ws }, &board.name, &allow, &mut ask, &mut std::io::stdout())
}

// ---------------------------------------------------------------- `agents move` (MB-418)

/// The node, as `agents move` needs it: a line on its socket, its answer back (a test's own stands in).
pub trait Node {
    fn ask(&self, line: &Value) -> Result<Value>;
}

/// This machine's node, on its socket.
pub struct Socket(pub PathBuf);

impl Node for Socket {
    fn ask(&self, line: &Value) -> Result<Value> {
        self.ask_within(line, Duration::from_secs(120))
    }
}

impl Socket {
    /// One line asked, its answer waited for at most `wait`.
    pub fn ask_within(&self, line: &Value, wait: Duration) -> Result<Value> {
        use std::io::{BufRead, BufReader};
        let mut s = std::os::unix::net::UnixStream::connect(&self.0)
            .with_context(|| format!("this machine's node isn't running (nothing on {})", self.0.display()))?;
        s.set_read_timeout(Some(wait))?;
        let mut l = line.clone();
        l["id"] = json!(1);
        writeln!(s, "{l}")?;
        let mut got = String::new();
        BufReader::new(&s).read_line(&mut got).context("the node's answer")?;
        let v: Value = serde_json::from_str(&got).context("the node's answer")?;
        if let Some(e) = v["error"].as_str() {
            bail!("{e}");
        }
        Ok(v)
    }
}

// ---------------------------------------------------------------- `gc`

/// A size in MB as a person reads it.
fn size(mb: f64) -> String {
    if mb >= 1024.0 {
        format!("{:.1} GB", mb / 1024.0)
    } else {
        format!("{mb:.0} MB")
    }
}

/// `pointman gc [--dry-run]` (James, thread 4555 [10021]): the node's garbage collection now, as it runs every
/// 6 hours (gc.rs): what agents left behind, and builds in their worktrees untouched for a day. With
/// `dry_run`, what it would stop and remove, with sizes.
pub fn gc(dry_run: bool, node: &dyn Node, out: &mut dyn Write) -> Result<()> {
    let v = node.ask(&json!({"op": "node.gc", "dry_run": dry_run})).map_err(|e| match e.to_string() {
        s if s.contains("no op \"node.gc") => {
            anyhow!("this machine's node is older than this command (`pointman upgrade`, then try again)")
        }
        _ => e,
    })?;
    let plan = v["plan"].as_array().cloned().unwrap_or_default();
    let (stops, removes): (Vec<&Value>, Vec<&Value>) = plan.iter().partition(|c| c.get("stop").is_some());
    if dry_run {
        if plan.is_empty() {
            writeln!(out, "Nothing to collect.")?;
            return Ok(());
        }
        let mb: f64 = plan.iter().filter_map(|c| c["mb"].as_f64()).sum();
        let (n, m) = (stops.len(), removes.len());
        writeln!(out, "Would stop {n} process(es) and remove {m} folder(s), {} in all:", size(mb))?;
        for c in &stops {
            let (name, pid) = (c["stop"].as_str().unwrap_or("?"), c["pid"].as_i64().unwrap_or(0));
            writeln!(out, "  stop {name} ({pid}, {}): {}", size(c["mb"].as_f64().unwrap_or(0.0)), field(c, "why"))?;
        }
        for c in &removes {
            let path = c["remove"].as_str().unwrap_or("?");
            writeln!(out, "  remove {path} ({}): {}", size(c["mb"].as_f64().unwrap_or(0.0)), field(c, "why"))?;
        }
        writeln!(out, "Dry run: nothing changed.")?;
        return Ok(());
    }
    let (stopped, removed) = (v["stopped"].as_u64().unwrap_or(0), v["removed"].as_u64().unwrap_or(0));
    if plan.is_empty() {
        writeln!(out, "Nothing to collect.")?;
        return Ok(());
    }
    writeln!(
        out,
        "Stopped {stopped} process(es) ({}) and removed {removed} folder(s) ({}).",
        size(v["stopped_mb"].as_f64().unwrap_or(0.0)),
        size(v["removed_mb"].as_f64().unwrap_or(0.0))
    )?;
    let left = plan.len() as u64 - stopped - removed;
    if left > 0 {
        writeln!(out, "{left} left: in use or changed since it looked. The node's log says why.")?;
    }
    Ok(())
}

/// [`gc`] on this machine's node, waiting as long as removing takes.
pub fn gc_here(dry_run: bool) -> Result<()> {
    struct Waiting(Socket);
    impl Node for Waiting {
        fn ask(&self, line: &Value) -> Result<Value> {
            self.0.ask_within(line, Duration::from_secs(1800))
        }
    }
    gc(dry_run, &Waiting(Socket(crate::config::default_socket())), &mut std::io::stdout())
}

/// What `agents move` was given.
pub struct Move<'a> {
    pub name: &'a str,
    pub pane: Option<&'a str>,
    pub herdr_session: Option<&'a str>,
    /// A conversation that isn't running anywhere, by its id.
    pub session: Option<&'a str>,
    /// The node it moves to [default: the node of the machine it's on].
    pub node: Option<&'a str>,
    /// The machine it's on, when core doesn't know.
    pub from: Option<&'a str>,
    /// Its folder on the node it moves to [default: its folder, with that machine's home].
    pub folder: Option<&'a str>,
    pub dry_run: bool,
    pub status: bool,
    pub cancel: bool,
}

/// Where the command runs: herdr's pane and session, when it's inside one.
#[derive(Default)]
pub struct Here {
    pub herdr_session: Option<String>,
    pub pane: Option<String>,
}

impl Here {
    pub fn from_env() -> Here {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        Here { herdr_session: var("HERDR_SESSION"), pane: var("HERDR_PANE_ID") }
    }
}

/// A move's steps from `seen` on, one per line; how many it has.
fn steps(status: &Value, seen: usize, out: &mut dyn Write) -> Result<usize> {
    let all = status["steps"].as_array().cloned().unwrap_or_default();
    for s in all.iter().skip(seen) {
        writeln!(out, "  {}", s["text"].as_str().unwrap_or_default())?;
    }
    Ok(all.len().max(seen))
}

/// Core as you, as `agents move` needs it (a test's own stands in).
pub trait Person {
    /// `GET …/agents/{handle}/session`: the agent's conversation and folder as core knows them, each null when
    /// it doesn't.
    fn session(&mut self, handle: &str) -> Result<Value>;
    /// `PUT …/agents/{handle}/registration`: its answer, the agent's settings (AgentOut).
    fn register(&mut self, handle: &str, body: &Value) -> Result<Value>;
    /// `GET …/agents/{handle}`: its settings in core's registry (AgentOut), None when it isn't registered.
    fn agent(&mut self, handle: &str) -> Result<Option<Value>>;
    /// `POST …/agents/{handle}/move`: core asks the node on another machine to move it (`agents.move`); the job.
    fn move_there(&mut self, handle: &str, body: &Value) -> Result<Value>;
    /// `GET …/jobs/{job}`.
    fn job(&mut self, id: &str) -> Result<Value>;
}

/// An answer's text field, "" when it has none.
fn field(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or_default().to_string()
}

/// The move as the node is asked for it, from what the command was given: a pane it names, else (or with
/// `--session`) the agent's conversation core knows, which the node finds wherever it is, else a new one in
/// the agent's folder.
fn target(a: &Move, h: &str, here: &Here, known: Option<&Value>) -> Result<Value> {
    let base = |more: Value| {
        let mut v = json!({"op": "agent.move.check", "handle": h});
        v.as_object_mut().expect("an object").extend(more.as_object().cloned().unwrap_or_default());
        v
    };
    match (a.herdr_session, a.pane) {
        (Some(s), Some(p)) => return Ok(base(json!({"herdr_session": s, "pane": p}))),
        (None, Some(p)) => {
            let s = here.pane.as_ref().map(|_| here.herdr_session.clone().unwrap_or_else(|| "default".into()));
            let s = s.ok_or_else(|| anyhow!("--herdr-session: the herdr session pane {p} is in"))?;
            return Ok(base(json!({"herdr_session": s, "pane": p})));
        }
        (Some(_), None) => bail!("--pane: the pane it runs in (`herdr --session <name> agent list` lists them)"),
        (None, None) => {}
    }
    if let Some(id) = a.session {
        return Ok(base(json!({"session_id": id})));
    }
    let known = known.cloned().unwrap_or_default();
    match known["session_id"].as_str().filter(|s| !s.is_empty()) {
        Some(id) => Ok(base(json!({"session_id": id}))),
        None => {
            let folder = known["folder"].as_str().filter(|f| !f.is_empty()).ok_or_else(|| {
                anyhow!("@{h} not moved: core doesn't know where it runs (pointman agents register {h} --machine M --folder F)")
            })?;
            Ok(base(json!({"session_id": super::setup::uuid4(), "fresh": true, "folder": folder})))
        }
    }
}

/// `pointman agents move`: as above, with `core` as you (only asked once it's needed, as it may ask you to
/// allow it) and `node` this machine's.
pub fn move_agent(
    a: &Move,
    here: &Here,
    node: &dyn Node,
    core: &mut dyn Person,
    poll: Duration,
    out: &mut dyn Write,
) -> Result<()> {
    let h = a.name.trim_start_matches('@').to_lowercase();
    let op = |op: &str| json!({"op": op, "handle": h});
    if a.status {
        let s = node.ask(&op("agent.move.status"))?;
        if s["state"] == "none" {
            writeln!(out, "This node hasn't moved @{h} since it started.")?;
            return Ok(());
        }
        writeln!(out, "Moving @{h}: {}", s["state"].as_str().unwrap_or("?"))?;
        steps(&s, 0, out)?;
        return Ok(());
    }
    if a.cancel {
        let s = node.ask(&op("agent.move.cancel"))?;
        match (s["cancelled"] == true, s["state"].as_str().unwrap_or("none")) {
            (true, _) => writeln!(out, "Stopped moving @{h}: nothing was moved.")?,
            (false, "none") => writeln!(out, "This node isn't moving @{h}.")?,
            (false, state) => bail!("@{h}'s move is {state}: past the point it can stop"),
        }
        return Ok(());
    }
    if a.session.is_some() && (a.pane.is_some() || a.herdr_session.is_some()) {
        bail!("--session names a conversation for the node to find: no --pane or --herdr-session");
    }
    // by name: core says which conversation it is, and on which machine; on another, its node moves it there
    let by_name = a.pane.is_none() && a.herdr_session.is_none() && a.session.is_none();
    let known = if by_name {
        Some(core.session(&h).map_err(|e| anyhow!("@{h} not moved: asking core which conversation it is: {e:#}"))?)
    } else {
        None
    };
    if by_name {
        let k = known.as_ref().expect("asked above");
        let from = a.from.map(str::to_string).or_else(|| k["machine"].as_str().map(str::to_string));
        // to another node: through core, from the node it's on to that one
        if let Some(to) = a.node.filter(|to| from.as_deref() != Some(*to)) {
            return move_there(a, &h, from.as_deref(), Some(to), k, core, poll, out);
        }
        if let Some(m) = from {
            // this node's machine (none without a node here)
            let here_machine =
                node.ask(&op("agent.move.status")).ok().and_then(|s| s["machine"].as_str().map(str::to_string));
            if here_machine.as_deref() != Some(m.as_str()) {
                return move_there(a, &h, Some(&m), None, k, core, poll, out);
            }
        }
    }
    let mut ask = target(a, &h, here, known.as_ref())?;
    let found = node.ask(&ask).map_err(|e| match e.to_string() {
        // a node from before `agents move` takes the line as a session op it doesn't know
        s if s.contains("no op \"agent.move") => {
            anyhow!(
                "@{h} not moved: this machine's node is older than this command (`pointman upgrade`, then try again)"
            )
        }
        _ => anyhow!("@{h} not moved: {e:#}"),
    })?;
    let (machine, folder, state) = (field(&found, "machine"), field(&found, "folder"), field(&found, "state"));
    let (from_session, from_pane) = (field(&found, "from_herdr_session"), field(&found, "from_pane"));
    let dry = |out: &mut dyn Write| -> Result<()> {
        if a.dry_run {
            writeln!(out, "Dry run: nothing changed.")?;
        }
        Ok(())
    };
    if state != "in_node" && a.pane.is_some() {
        // a pane named: it must be the conversation core knows as the agent's, if it knows one
        let known =
            core.session(&h).map_err(|e| anyhow!("@{h} not moved: asking core which conversation it is: {e:#}"))?;
        if let Some(id) = known["session_id"].as_str().filter(|id| *id != field(&found, "session_id")) {
            bail!("@{h} not moved: it's conversation {id}, and pane {from_pane} runs another");
        }
    }
    // its settings in core's registry, if it's registered (registering changes only where it runs)
    let registered = if state == "in_node" { None } else { core.agent(&h)? };
    // in the node already: its session open there, or registered there and asleep (core wakes it there)
    let asleep_here = matches!(state.as_str(), "closed" | "new")
        && registered
            .as_ref()
            .is_some_and(|ag| ag["machine"].as_str() == Some(machine.as_str()) && ag["resident"] == true);
    if state == "in_node" || asleep_here {
        writeln!(out, "@{h} already lives in the node.")?;
        return dry(out);
    }
    match state.as_str() {
        "new" => writeln!(out, "@{h} has never run.")?,
        "closed" => writeln!(out, "@{h} isn't running.")?,
        _ => writeln!(out, "@{h} is in herdr session {from_session}, pane {from_pane}.")?,
    }
    if a.dry_run {
        return dry(out);
    }
    // the move first: from now the node holds core's wakes for the agent until it's moved, so registering it
    // can't start its conversation a second time while it's open where it is (thread 8162 [8297])
    let settings = registered.unwrap_or_default();
    ask["op"] = json!("agent.move");
    // what the registry gives; an agent that isn't registered gives nothing, and the node's own defaults apply
    for k in ["model", "mcp", "mcp_servers", "mcp_records", "permissions"] {
        if !settings[k].is_null() {
            ask[k] = settings[k].clone();
        }
    }
    node.ask(&ask).map_err(|e| anyhow!("@{h} not moved: {e:#}"))?;
    let body = json!({"machine": machine, "folder": folder, "client": "claude", "resident": true,
                      "session_id": field(&found, "session_id")});
    if let Err(e) = core.register(&h, &body) {
        let stopped = node.ask(&op("agent.move.cancel")).is_ok_and(|c| c["cancelled"] == true);
        if stopped {
            bail!("@{h} not moved: registering it with core: {e:#}");
        }
        bail!("@{h} is moving into the node, but registering it with core failed: {e:#}");
    }
    // run in the session itself, it ends once this turn is over: the node goes on alone
    let inside = !from_pane.is_empty()
        && here.pane.as_deref() == Some(from_pane.as_str())
        && here.herdr_session.as_deref().unwrap_or("default") == from_session;
    if inside {
        writeln!(out, "@{h} moves into the node when this turn ends.")?;
        return Ok(());
    }
    loop {
        std::thread::sleep(poll);
        let s = node.ask(&op("agent.move.status"))?;
        match s["state"].as_str() {
            Some("done") => {
                writeln!(out, "@{h} lives in the node now.")?;
                return Ok(());
            }
            Some("failed" | "cancelled") => bail!("@{h} not moved: {}", s["why"].as_str().unwrap_or("it stopped")),
            _ => {}
        }
    }
}

/// The move of an agent on another machine, or to another machine's node: core asks the node it's on (an
/// `agents.move` job), which does the same steps; to another node, that one ends it and hands its conversation
/// over sealed, and core asks the other (the first job's `result.next`) to resume it and register it. This
/// follows the jobs, saying what their messages say.
#[allow(clippy::too_many_arguments)]
fn move_there(
    a: &Move,
    h: &str,
    from: Option<&str>,
    to: Option<&str>,
    known: &Value,
    core: &mut dyn Person,
    poll: Duration,
    out: &mut dyn Write,
) -> Result<()> {
    if to.is_none() {
        // asleep in the node there: registered there as resident, its session open nowhere (core wakes it there)
        let registered = core.agent(h)?;
        if known["open"] != true
            && registered.as_ref().is_some_and(|ag| ag["machine"].as_str() == from && ag["resident"] == true)
        {
            writeln!(out, "@{h} already lives in the node on {}.", from.unwrap_or_default())?;
            if a.dry_run {
                writeln!(out, "Dry run: nothing changed.")?;
            }
            return Ok(());
        }
    }
    let body = json!({"from": from, "to": to, "folder": a.folder.filter(|_| to.is_some()), "dry_run": a.dry_run});
    let job = core.move_there(h, &body).map_err(|e| anyhow!("@{h} not moved: {e:#}"))?;
    let mut id = field(&job, "id");
    let mut said: Vec<String> = Vec::new();
    loop {
        let j = match core.job(&id) {
            Ok(j) => j,
            // the card's 2 minutes (or its calls) are up: the move goes on without this command
            Err(e) if super::api::card_over(&e) => {
                writeln!(out, "@{h} is still moving ({id}): this command can't follow it any longer, and it goes on")?;
                return Ok(());
            }
            Err(e) => return Err(e),
        };
        let message = field(&j, "message");
        if matches!(j["status"].as_str(), Some("failed" | "cancelled")) {
            bail!("{}", if message.is_empty() { format!("@{h} not moved") } else { message });
        }
        for line in message.lines().filter(|l| !l.trim().is_empty()) {
            if !said.iter().any(|s| s == line) {
                writeln!(out, "{line}")?;
                said.push(line.to_string());
            }
        }
        if j["status"] == "done" {
            match j["result"]["next"].as_str() {
                // the node it goes to takes over (a dry run there says whether it could)
                Some(next) => id = next.to_string(),
                None => return Ok(()),
            }
            continue;
        }
        std::thread::sleep(poll);
    }
}

/// Core as you, made at its first use, once you approve the move on your device.
struct LazyPerson {
    got: Option<AsPerson>,
    card: super::api::Card,
}

impl LazyPerson {
    fn new(a: &Move) -> LazyPerson {
        let h = a.name.trim_start_matches('@').to_lowercase();
        let to = a.node.map(|n| format!(" to {n}'s node")).unwrap_or_else(|| " into its machine's node".into());
        let card = super::api::Card::new(format!("Move @{h}{to}"), 100)
            .route("GET", "/v1/workspaces/{ws}/agents/{handle}/session")
            .route("GET", "/v1/workspaces/{ws}/agents/{handle}")
            .route("PUT", "/v1/workspaces/{ws}/agents/{handle}/registration")
            .route("POST", "/v1/workspaces/{ws}/agents/{handle}/move")
            .route("GET", "/v1/workspaces/{ws}/jobs/{job}");
        LazyPerson { got: None, card }
    }

    fn core(&mut self) -> Result<&AsPerson> {
        if self.got.is_none() {
            let board = super::board()?;
            let c = board
                .as_person(self.card.clone())
                .map_err(|e| anyhow!(e.to_string().replacen("this acts", "moving an agent acts", 1)))?;
            let ws = super::api::workspace(&c)?;
            self.got = Some(AsPerson { core: c, ws });
        }
        Ok(self.got.as_ref().expect("made above"))
    }
}

impl Person for LazyPerson {
    fn session(&mut self, handle: &str) -> Result<Value> {
        let c = self.core()?;
        c.core.get(&format!("/v1/workspaces/{}/agents/{}/session", c.ws, super::health::encode(handle)))
    }

    fn register(&mut self, handle: &str, body: &Value) -> Result<Value> {
        Registry::register(self.core()?, handle, body)
    }

    fn move_there(&mut self, handle: &str, body: &Value) -> Result<Value> {
        let c = self.core()?;
        c.core.post(&format!("/v1/workspaces/{}/agents/{}/move", c.ws, super::health::encode(handle)), body)
    }

    fn job(&mut self, id: &str) -> Result<Value> {
        let c = self.core()?;
        c.core.get(&format!("/v1/workspaces/{}/jobs/{}", c.ws, super::health::encode(id)))
    }

    fn agent(&mut self, handle: &str) -> Result<Option<Value>> {
        let c = self.core()?;
        let path = format!("/v1/workspaces/{}/agents/{}", c.ws, super::health::encode(handle));
        match c.core.request("GET", &path, None, &[])? {
            (404, _) => Ok(None),
            (s, e) if s >= 400 => bail!("GET {path}: {s} {}", e["message"].as_str().unwrap_or_default()),
            (_, v) => Ok(Some(v)),
        }
    }
}

pub fn move_here(a: &Move, socket: Option<&Path>) -> Result<()> {
    let socket = socket.map(crate::config::expand).unwrap_or_else(crate::config::default_socket);
    let node = Socket(socket);
    move_agent(a, &Here::from_env(), &node, &mut LazyPerson::new(a), Duration::from_secs(1), &mut std::io::stdout())
}

// ---------------------------------------------------------------- `agents restart`

/// What `agents restart` was given.
pub struct Restart<'a> {
    pub names: &'a [String],
    pub dry_run: bool,
    pub status: bool,
    pub cancel: bool,
    /// Only those another build of the node started.
    pub outdated: bool,
}

/// A node from before restarts takes their ops as session ops it doesn't know.
fn older(e: anyhow::Error) -> anyhow::Error {
    match e.to_string() {
        s if s.contains("no op \"agent.restart") => {
            anyhow!("this machine's node is older than this command (`pointman upgrade`, then try again)")
        }
        _ => e,
    }
}

/// `@handle` padded, so what's said of each lines up.
fn who(s: &Value) -> String {
    format!("@{:<14}", s["handle"].as_str().unwrap_or("?"))
}

/// How long ago, as a person says it.
fn ago(at: f64, now: f64) -> String {
    match (now - at).max(0.0) as u64 {
        s if s < 10 => "just now".into(),
        s if s < 60 => format!("{s} s ago"),
        s if s < 3600 => format!("{} min ago", s / 60),
        s => format!("{} h ago", s / 3600),
    }
}

/// `pointman agents restart [name…]` (James, thread 7940 [9454]): every agent session in this machine's node, or
/// those named, restarted when each is next idle, its conversation resumed in its pane with the node's settings
/// as they are now (restarts.rs). `--outdated`: only those an earlier build of the node started. `--dry-run`
/// says which would, `--status` how each went, `--cancel` drops those still waiting.
pub fn restart_agents(a: &Restart, node: &dyn Node, out: &mut dyn Write) -> Result<()> {
    let handles: Vec<String> = a.names.iter().map(|h| h.trim_start_matches('@').to_lowercase()).collect();
    if a.status {
        let s = node.ask(&json!({"op": "agent.restart.status"})).map_err(older)?;
        let list = s["restarts"].as_array().cloned().unwrap_or_default();
        let list: Vec<&Value> =
            list.iter().filter(|r| handles.is_empty() || handles.contains(&field(r, "handle"))).collect();
        if list.is_empty() {
            writeln!(out, "This node hasn't restarted any agent's session since it started.")?;
            return Ok(());
        }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
        writeln!(out, "Restarts since the node started:")?;
        for r in list {
            let when = r["at"].as_f64().map(|t| ago(t, now)).unwrap_or_default();
            let said = match r["state"].as_str().unwrap_or("?") {
                "waiting" => match r["waiting_on"].as_str() {
                    Some(on) => format!("waiting: {on}"),
                    None => "waiting".into(),
                },
                "restarting" => "restarting now".into(),
                "restarted" => format!("restarted {when}, in pane {}", field(r, "pane")),
                "cancelled" => format!("cancelled {when}"),
                state => format!("{state} {when}: {}", field(r, "why")),
            };
            writeln!(out, "  {}{said}", who(r))?;
        }
        return Ok(());
    }
    if a.cancel {
        let s = node.ask(&json!({"op": "agent.restart.cancel", "handles": handles})).map_err(older)?;
        let gone: Vec<String> = s["cancelled"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|h| format!("@{h}"))
            .collect();
        if gone.is_empty() {
            writeln!(out, "Nothing was waiting to restart.")?;
        } else {
            writeln!(out, "Not restarting {}: nothing else changed.", gone.join(", "))?;
        }
        return Ok(());
    }
    let s = node
        .ask(&json!({"op": "agent.restart", "handles": handles, "dry_run": a.dry_run, "outdated": a.outdated}))
        .map_err(older)?;
    let all = s["sessions"].as_array().cloned().unwrap_or_default();
    let (going, left): (Vec<&Value>, Vec<&Value>) = all.iter().partition(|x| x["will"] != "none");
    for x in left.iter().filter(|x| x["state"] == "missing") {
        writeln!(out, "@{} has no session in this node.", field(x, "handle"))?;
    }
    if going.is_empty() {
        let said = if !handles.is_empty() {
            "Nothing to restart."
        } else if a.outdated {
            "Every agent session in this node runs its settings as they are now."
        } else {
            "No agent sessions in this node to restart."
        };
        writeln!(out, "{said}")?;
        if !handles.is_empty() && left.iter().any(|x| x["state"] == "missing") {
            bail!("no session in this node to restart");
        }
        return Ok(());
    }
    if a.dry_run {
        writeln!(out, "Would restart, each when it's next idle, with the node's settings as they are now:")?;
    } else {
        writeln!(
            out,
            "Restarting {} when each is next idle: its conversation resumed in its pane, with the node's settings \
             as they are now.",
            if going.len() == 1 { "1 session".to_string() } else { format!("{} sessions", going.len()) }
        )?;
    }
    for x in &going {
        let state = field(x, "state");
        let said = match (x["will"].as_str(), state.as_str()) {
            (Some("put away"), _) => format!(
                "{state}: put away once it's idle (the node didn't start it), then core starts it at its next post"
            ),
            (_, "idle") if a.dry_run => "idle".into(),
            (_, "idle") => "idle: now".into(),
            (_, _) if a.dry_run => state,
            _ => format!("{state}: once it's idle"),
        };
        writeln!(out, "  {}{said}", who(x))?;
    }
    if a.dry_run {
        writeln!(out, "Dry run: nothing changed.")?;
    } else {
        writeln!(out, "`pointman agents restart --status` says how each went.")?;
    }
    Ok(())
}

pub fn restart_here(a: &Restart, socket: Option<&Path>) -> Result<()> {
    let socket = socket.map(crate::config::expand).unwrap_or_else(crate::config::default_socket);
    restart_agents(a, &Socket(socket), &mut std::io::stdout())
}

/// `pointman upgrade`'s last step, once the node is upgraded (James, thread 7940 [9457]): the agent sessions an
/// earlier build of the node started restart when each is next idle, so they take this build's settings.
/// `build`: the build just installed, when the node restarts onto it: until the node that answers is that
/// build (it's back in about 10 s), nothing is asked of it, for at most `wait`. Says what it did, in a line.
pub fn restart_after_upgrade(
    node: &dyn Node,
    build: Option<&str>,
    wait: Duration,
    poll: Duration,
    out: &mut dyn Write,
) -> Result<()> {
    let until = std::time::Instant::now() + wait;
    let look = json!({"op": "agent.restart", "outdated": true, "dry_run": true});
    loop {
        let why = match node.ask(&look) {
            Ok(v) if build.is_none_or(|b| v["build"] == b) => break,
            Ok(_) => "the node isn't back on its new build yet".to_string(),
            Err(e) => format!("{:#}", older(e)),
        };
        if std::time::Instant::now() >= until || build.is_none() {
            writeln!(
                out,
                "  Agents' sessions weren't restarted ({why}): `pointman agents restart --outdated` restarts those an \
                 earlier build started, when each is next idle."
            )?;
            return Ok(());
        }
        std::thread::sleep(poll);
    }
    let v = node.ask(&json!({"op": "agent.restart", "outdated": true})).map_err(older)?;
    let going: Vec<String> = v["sessions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|x| x["will"] != "none")
        .map(|x| format!("@{}", field(x, "handle")))
        .collect();
    if going.is_empty() {
        writeln!(out, "  Agents' sessions: every one runs this build's settings.")?;
    } else {
        writeln!(
            out,
            "  Agents' sessions an earlier build started restart when each is next idle, with this build's settings: \
             {}. `pointman agents restart --status` says how; `--cancel` stops it, and `pointman upgrade \
             --keep-sessions` doesn't do it.",
            going.join(", ")
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::path::PathBuf;

    use super::*;

    struct Fake {
        listed: Vec<Value>,
        put: RefCell<Vec<(String, Value)>>,
    }

    impl Registry for Fake {
        fn unregistered(&self) -> Result<Vec<Value>> {
            Ok(self.listed.clone())
        }
        fn register(&self, handle: &str, body: &Value) -> Result<Value> {
            if handle == "taken" {
                bail!("PUT /v1/workspaces/ws_1/agents/taken/registration: 403 only a workspace's owners and admins register an agent");
            }
            self.put.borrow_mut().push((handle.to_string(), body.clone()));
            Ok(json!({}))
        }
    }

    fn scratch(tag: &str) -> (PathBuf, PathBuf) {
        let d = std::env::temp_dir().join(format!("mbn-cli-agents-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("agents/ship")).unwrap();
        let root = d.join("agents").canonicalize().unwrap();
        std::fs::write(d.join("node-allow.toml"), format!("folders = [{:?}]\n", root.to_string_lossy())).unwrap();
        (d.clone(), d.join("node-allow.toml"))
    }

    fn listed(d: &Path) -> Vec<Value> {
        vec![
            json!({"handle": "shipwright", "session": true, "open": false, "machine": "studio",
                   "folder": d.join("agents/ship").to_string_lossy()}),
            json!({"handle": "spark-triage", "session": true, "open": true, "machine": "laptop", "folder": "/Users/j/spark"}),
            json!({"handle": "nightly", "session": false, "open": false, "machine": null, "folder": null}),
        ]
    }

    fn run(a: &Register, fake: &Fake, allow: &Path, answer: bool) -> (Result<()>, String, Vec<String>) {
        let (mut out, mut asked) = (Vec::new(), vec![]);
        let r = register(
            a,
            fake,
            "studio",
            allow,
            &mut |p: &str| {
                asked.push(p.to_string());
                answer
            },
            &mut out,
        );
        (r, String::from_utf8(out).unwrap(), asked)
    }

    #[test]
    fn with_no_handle_it_lists_them_and_asks_first() {
        let (d, allow) = scratch("list");
        let fake = Fake { listed: listed(&d), put: RefCell::default() };
        let none = Register { handles: &[], machine: None, folder: None, yes: false };
        let (r, said, asked) = run(&none, &fake, &allow, false);
        assert!(r.is_ok());
        assert!(said.contains("Agents that post under a name nothing wakes (3):"), "{said}");
        assert!(said.contains("  @spark-triage         laptop  /Users/j/spark  (a named session, open now)"), "{said}");
        assert!(said.contains(
            "@nightly: where it runs is unknown, so: pointman agents register nightly --machine M --folder F"
        ));
        assert_eq!(asked, ["Register 2 where each runs, so a mention wakes it there? [y/N] "]);
        assert!(said.ends_with("Nothing registered.\n") && fake.put.borrow().is_empty());
        // yes: both where they run (spark-triage's folder is another machine's, its node checks it)
        let (r, said, _) = run(&none, &fake, &allow, true);
        assert!(r.is_ok(), "{said}");
        let put = fake.put.borrow();
        assert_eq!(
            put.iter().map(|(h, b)| (h.as_str(), b["machine"].as_str().unwrap())).collect::<Vec<_>>(),
            [("shipwright", "studio"), ("spark-triage", "laptop")]
        );
        assert!(said.contains("@spark-triage registered on laptop in /Users/j/spark: a mention wakes it there."));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn named_ones_and_a_folder_here_this_node_wouldn_t_wake_in() {
        let (d, allow) = scratch("named");
        let fake = Fake { listed: listed(&d), put: RefCell::default() };
        let ship = vec!["@shipwright".to_string()];
        let (r, said, asked) =
            run(&Register { handles: &ship, machine: None, folder: None, yes: false }, &fake, &allow, false);
        assert!(r.is_ok() && asked.is_empty(), "{said}");
        assert_eq!(fake.put.borrow()[0].0, "shipwright");
        // on this machine, outside its allowlist: refused here, never sent
        let night = vec!["nightly".to_string()];
        let (r, said, _) = run(
            &Register { handles: &night, machine: Some("studio"), folder: Some("/tmp"), yes: false },
            &fake,
            &allow,
            false,
        );
        assert!(r.is_err() && said.contains("@nightly not registered: the folder /tmp"), "{said}");
        assert_eq!(fake.put.borrow().len(), 1);
        // where it runs unknown, or not listed at all
        let (r, _, _) =
            run(&Register { handles: &night, machine: None, folder: None, yes: false }, &fake, &allow, false);
        assert!(r.unwrap_err().to_string().contains("where @nightly runs is unknown"));
        let ghost = vec!["ghost".to_string()];
        let (r, _, _) =
            run(&Register { handles: &ghost, machine: None, folder: None, yes: false }, &fake, &allow, false);
        assert!(r.unwrap_err().to_string().contains("isn't an agent core lists as unregistered"));
        // --machine and --folder name one agent
        let two = vec!["a".to_string(), "b".to_string()];
        let (r, _, _) =
            run(&Register { handles: &two, machine: Some("studio"), folder: None, yes: false }, &fake, &allow, false);
        assert!(r.unwrap_err().to_string().starts_with("--machine and --folder are for one agent"));
        // core refuses: said, and the command fails
        let taken = vec!["taken".to_string()];
        let (r, said, _) = run(
            &Register { handles: &taken, machine: Some("laptop"), folder: Some("/x"), yes: false },
            &fake,
            &allow,
            false,
        );
        assert!(r.is_err() && said.contains("@taken not registered: PUT"), "{said}");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn nothing_to_register() {
        let (d, allow) = scratch("none");
        let fake = Fake { listed: vec![], put: RefCell::default() };
        let (r, said, asked) =
            run(&Register { handles: &[], machine: None, folder: None, yes: false }, &fake, &allow, true);
        assert!(r.is_ok() && asked.is_empty());
        assert_eq!(said, "Every agent that posts is registered: a mention wakes each where it runs.\n");
        std::fs::remove_dir_all(&d).ok();
    }

    // ------------------------------------------------------------ agents move (MB-418)

    const SID: &str = "14ccd2b8-af5c-45ec-94fa-803e8a4f1f81";

    /// The node: what it was asked, and its answers. A check of a conversation finds it where `at` says (a pane,
    /// or closed); a move's status advances a step at each look.
    struct FakeNode {
        asked: RefCell<Vec<Value>>,
        refuse_check: Option<&'static str>,
        at: Option<(&'static str, &'static str)>,
        looks: RefCell<usize>,
        ends: &'static str,
    }

    impl Node for FakeNode {
        fn ask(&self, line: &Value) -> Result<Value> {
            self.asked.borrow_mut().push(line.clone());
            let step = |t: &str| json!({"at": 1.0, "text": t});
            match line["op"].as_str().unwrap() {
                "agent.move.check" => {
                    if let Some(why) = self.refuse_check {
                        bail!("{why}");
                    }
                    if self.at == Some(("board", "w1:p1")) {
                        return Ok(
                            json!({"ok": true, "machine": "studio", "herdr_session": "board", "state": "in_node",
                                         "pane": "w1:p1"}),
                        );
                    }
                    let (state, from, pane, id) = if line["fresh"] == true {
                        ("new", "", "", line["session_id"].as_str().unwrap().to_string())
                    } else if let Some(p) = line["pane"].as_str() {
                        ("idle", line["herdr_session"].as_str().unwrap(), p, SID.to_string())
                    } else {
                        match self.at {
                            Some((s, p)) => ("idle", s, p, SID.to_string()),
                            None => ("closed", "", "", SID.to_string()),
                        }
                    };
                    let folder = line["folder"].as_str().unwrap_or("/w/spark");
                    Ok(json!({"ok": true, "machine": "studio", "herdr_session": "board", "session_id": id,
                              "folder": folder, "state": state, "from_herdr_session": from, "from_pane": pane,
                              "servers": ["pointman", "pointman-agent-channel"], "left_out": ["google-workspace"]}))
                }
                "agent.move" => {
                    // read as the node reads it, so what the CLI sends is what a node takes
                    let ask: crate::moves::Ask = serde_json::from_value(line.clone())?;
                    assert!(!ask.handle.is_empty());
                    Ok(json!({"ok": true, "state": "waiting", "steps": [step("found it"), step("it can start")]}))
                }
                "agent.move.status" => {
                    *self.looks.borrow_mut() += 1;
                    let n = *self.looks.borrow();
                    let mut steps = vec![step("found it"), step("it can start"), step("waiting until it's idle")];
                    let state = if n < 2 {
                        "waiting"
                    } else {
                        steps.push(step("ended in pane w9:p5"));
                        if self.ends == "done" {
                            steps.push(step("@spark-triage lives in the node now"));
                        }
                        self.ends
                    };
                    Ok(json!({"ok": true, "state": state, "steps": steps, "why": "it didn't start in the node (x)",
                              "machine": "studio"}))
                }
                "agent.move.cancel" => Ok(json!({"ok": true, "cancelled": true, "state": "waiting"})),
                other => bail!("no op {other}"),
            }
        }
    }

    /// What the node was asked but where it is (its machine, from `agent.move.status`).
    fn moves_asked(n: &FakeNode) -> Vec<Value> {
        n.asked.borrow().iter().filter(|l| l["op"] != "agent.move.status").cloned().collect()
    }

    fn node(
        refuse_check: Option<&'static str>,
        at: Option<(&'static str, &'static str)>,
        ends: &'static str,
    ) -> FakeNode {
        FakeNode { asked: RefCell::default(), refuse_check, at, looks: RefCell::default(), ends }
    }

    /// Core as you: the agent's conversation as it knows it, and the registrations asked for (or refused).
    struct FakePerson {
        known: Value,
        asked: usize,
        put: Vec<(String, Value)>,
        refuse: bool,
        registered: Option<Value>,
        /// Moves asked of core, and the job's answers in turn.
        moved: Vec<(String, Value)>,
        jobs: RefCell<VecDeque<Value>>,
    }

    impl Person for FakePerson {
        fn session(&mut self, handle: &str) -> Result<Value> {
            self.asked += 1;
            let mut k = self.known.clone();
            k["handle"] = json!(handle);
            Ok(k)
        }
        fn register(&mut self, h: &str, body: &Value) -> Result<Value> {
            self.put.push((h.to_string(), body.clone()));
            if self.refuse {
                bail!("403 only a workspace's owners and admins register an agent");
            }
            Ok(json!({"handle": h, "model": "opus", "mcp": "board", "mcp_servers": ["linear"], "permissions": []}))
        }
        fn agent(&mut self, _: &str) -> Result<Option<Value>> {
            Ok(self.registered.clone())
        }
        fn move_there(&mut self, h: &str, body: &Value) -> Result<Value> {
            self.moved.push((h.to_string(), body.clone()));
            Ok(json!({"id": "job_9", "status": "queued"}))
        }
        fn job(&mut self, id: &str) -> Result<Value> {
            assert_eq!(id, "job_9");
            let mut jobs = self.jobs.borrow_mut();
            Ok(if jobs.len() > 1 { jobs.pop_front().unwrap() } else { jobs.front().cloned().unwrap() })
        }
    }

    fn person(known: Value) -> FakePerson {
        FakePerson {
            known,
            asked: 0,
            put: vec![],
            refuse: false,
            registered: None,
            moved: vec![],
            jobs: RefCell::new(VecDeque::new()),
        }
    }

    fn moving(name: &str) -> Move<'_> {
        Move {
            name,
            pane: None,
            herdr_session: None,
            session: None,
            node: None,
            from: None,
            folder: None,
            dry_run: false,
            status: false,
            cancel: false,
        }
    }

    fn run_move(a: &Move, here: &Here, n: &FakeNode, p: &mut FakePerson) -> (Result<()>, String) {
        let mut out = Vec::new();
        let r = move_agent(a, here, n, p, Duration::from_millis(1), &mut out);
        (r, String::from_utf8(out).unwrap())
    }

    fn inside() -> Here {
        Here { herdr_session: Some("nvim".into()), pane: Some("w9:p5".into()) }
    }

    #[test]
    fn moved_by_name_from_inside_the_node_holds_its_wakes_then_it_is_registered() {
        let n = node(None, Some(("nvim", "w9:p5")), "done");
        let mut p = FakePerson {
            registered: Some(json!({"machine": "studio", "resident": false, "model": "opus", "mcp": "board",
                                    "mcp_servers": ["linear"], "permissions": []})),
            ..person(json!({"session_id": SID, "folder": "/w/spark", "machine": "studio", "open": true}))
        };
        let (r, said) = run_move(&moving("@Spark-Triage"), &inside(), &n, &mut p);
        assert!(r.is_ok(), "{said}");
        let asked = moves_asked(&n);
        // core says which conversation it is; the node finds it (here, this pane)
        assert_eq!(p.asked, 1);
        assert_eq!(asked[0], json!({"op": "agent.move.check", "handle": "spark-triage", "session_id": SID}));
        assert_eq!(said, "@spark-triage is in herdr session nvim, pane w9:p5.\n@spark-triage moves into the node when this turn ends.\n");
        // the move first, with the registry's settings, so it starts as core's wakes start it: from then the node
        // holds core's wakes for it, so registering it can't start it twice
        assert_eq!(asked[1]["op"], "agent.move");
        assert_eq!((asked[1]["model"].clone(), asked[1]["mcp_servers"].clone()), (json!("opus"), json!(["linear"])));
        // then registered as you, with its conversation
        assert_eq!(
            p.put,
            [(
                "spark-triage".to_string(),
                json!({"machine": "studio", "folder": "/w/spark", "client": "claude", "resident": true, "session_id": SID})
            )]
        );
        // inside it, it can't watch: the session ends once this turn is over
        assert_eq!(asked.len(), 2);
    }

    #[test]
    fn moved_by_name_from_anywhere_it_says_where_it_was_and_that_it_lives_in_the_node() {
        // running in a pane elsewhere: where it is, then that it's in the node, nothing else
        let n = node(None, Some(("nvim", "w9:p5")), "done");
        let mut p = person(json!({"session_id": SID, "folder": "/w/spark"}));
        let (r, said) = run_move(&moving("spark-triage"), &Here::default(), &n, &mut p);
        assert!(r.is_ok(), "{said}");
        assert_eq!(said, "@spark-triage is in herdr session nvim, pane w9:p5.\n@spark-triage lives in the node now.\n");
        // one that isn't registered has no settings to send: none is sent as null (James, 1018 [9775])
        let sent = moves_asked(&n).into_iter().find(|l| l["op"] == "agent.move").unwrap();
        assert!(sent.as_object().unwrap().values().all(|v| !v.is_null()), "{sent}");
        // closed: it starts in the node
        let n = node(None, None, "done");
        let mut p = person(json!({"session_id": SID, "folder": "/w/spark"}));
        let (r, said) = run_move(&moving("shipwright"), &Here::default(), &n, &mut p);
        assert!(r.is_ok(), "{said}");
        assert_eq!(said, "@shipwright isn't running.\n@shipwright lives in the node now.\n");
        // a move that fails says why, and the command fails
        let n = node(None, Some(("nvim", "w9:p5")), "failed");
        let (r, said) =
            run_move(&moving("spark-triage"), &Here::default(), &n, &mut person(json!({"session_id": SID})));
        assert_eq!(r.unwrap_err().to_string(), "@spark-triage not moved: it didn't start in the node (x)");
        assert_eq!(said, "@spark-triage is in herdr session nvim, pane w9:p5.\n");
    }

    #[test]
    fn an_agent_in_the_node_already_is_said_to_be_and_left_alone() {
        // its session open in the node's herdr session
        let n = node(None, Some(("board", "w1:p1")), "done");
        let mut p = person(json!({"session_id": SID}));
        let (r, said) = run_move(&moving("shipwright"), &Here::default(), &n, &mut p);
        assert!(r.is_ok());
        assert_eq!(said, "@shipwright already lives in the node.\n");
        assert!(p.put.is_empty() && n.asked.borrow().len() == 1);
        // registered here as resident, asleep: core wakes it here
        let n = node(None, None, "done");
        let mut p = FakePerson {
            registered: Some(json!({"machine": "studio", "resident": true})),
            ..person(json!({"session_id": SID}))
        };
        let (r, said) = run_move(&Move { dry_run: true, ..moving("shipwright") }, &Here::default(), &n, &mut p);
        assert!(r.is_ok());
        assert_eq!(said, "@shipwright already lives in the node.\nDry run: nothing changed.\n");
        // registered elsewhere, or not as resident: moved
        let n = node(None, None, "done");
        let mut p = FakePerson {
            registered: Some(json!({"machine": "nixos", "resident": true})),
            ..person(json!({"session_id": SID}))
        };
        let (_, said) = run_move(&moving("shipwright"), &Here::default(), &n, &mut p);
        assert_eq!(said, "@shipwright isn't running.\n@shipwright lives in the node now.\n");
    }

    #[test]
    fn an_agent_core_knows_no_conversation_of_starts_afresh_in_its_folder() {
        let n = node(None, None, "done");
        let mut p = person(json!({"session_id": null, "folder": "/w/new", "machine": "studio"}));
        let (r, said) = run_move(&moving("nightly"), &Here::default(), &n, &mut p);
        assert!(r.is_ok(), "{said}");
        let check = moves_asked(&n)[0].clone();
        let id = check["session_id"].as_str().unwrap().to_string();
        assert!(crate::wakes::valid_uuid(&id) && check["fresh"] == true && check["folder"] == "/w/new", "{check}");
        assert_eq!(said, "@nightly has never run.\n@nightly lives in the node now.\n");
        assert_eq!(p.put[0].1["session_id"], json!(id), "registered with its new conversation");
        // nothing known at all: said, and nothing asked of the node
        let n = node(None, None, "done");
        let (r, _) =
            run_move(&moving("ghost"), &Here::default(), &n, &mut person(json!({"session_id": null, "folder": null})));
        assert!(r.unwrap_err().to_string().contains("core doesn't know where it runs"));
        assert!(n.asked.borrow().is_empty());
    }

    #[test]
    fn a_pane_named_must_run_the_conversation_core_knows() {
        let n = node(None, None, "done");
        let mut p = person(json!({}));
        let a = Move { pane: Some("w9:p5"), herdr_session: Some("nvim"), ..moving("spark-triage") };
        let (r, said) = run_move(&a, &Here::default(), &n, &mut p);
        assert!(r.is_ok(), "{said}");
        assert_eq!(p.asked, 1, "core's conversation, to compare");
        assert_eq!(
            n.asked.borrow()[0],
            json!({"op": "agent.move.check", "handle": "spark-triage",
                                               "herdr_session": "nvim", "pane": "w9:p5"})
        );
        // --pane alone, from another pane of the same herdr session
        let n = node(None, None, "done");
        let other = Here { pane: Some("w1:p1".into()), ..inside() };
        let (r, _) =
            run_move(&Move { pane: Some("w9:p5"), ..moving("spark-triage") }, &other, &n, &mut person(json!({})));
        assert!(r.is_ok());
        assert_eq!(n.asked.borrow()[0]["herdr_session"], "nvim");
        // --session: that conversation, wherever the node finds it
        let n = node(None, None, "done");
        let mut p = person(json!({}));
        let (r, _) = run_move(&Move { session: Some(SID), ..moving("shipwright") }, &Here::default(), &n, &mut p);
        assert!(r.is_ok() && p.asked == 0);
        assert_eq!(n.asked.borrow()[0], json!({"op": "agent.move.check", "handle": "shipwright", "session_id": SID}));
        let (r, _) =
            run_move(&Move { session: Some(SID), pane: Some("w1:p1"), ..moving("x") }, &Here::default(), &n, &mut p);
        assert!(r.unwrap_err().to_string().starts_with("--session names a conversation"));
        let (r, _) = run_move(&Move { pane: Some("w9:p5"), ..moving("x") }, &Here::default(), &n, &mut p);
        assert!(r.unwrap_err().to_string().starts_with("--herdr-session"));
        // another conversation than core knows as the agent's: nothing changes
        let n = node(None, None, "done");
        let mut p = person(json!({"session_id": "another"}));
        let (r, _) = run_move(&a, &Here::default(), &n, &mut p);
        assert_eq!(
            r.unwrap_err().to_string(),
            "@spark-triage not moved: it's conversation another, and pane w9:p5 runs another"
        );
        assert!(p.put.is_empty() && n.asked.borrow().len() == 1);
    }

    #[test]
    fn nothing_changes_when_a_check_or_core_says_no() {
        // the node's check: nothing registered, nothing moved
        let n = node(Some("pane w9:p5 runs session 1, not 2"), None, "done");
        let mut p = person(json!({"session_id": SID}));
        let (r, _) = run_move(&moving("spark-triage"), &inside(), &n, &mut p);
        assert_eq!(r.unwrap_err().to_string(), "@spark-triage not moved: pane w9:p5 runs session 1, not 2");
        assert!(p.put.is_empty() && n.asked.borrow().len() == 1);
        // core won't register it: the move, still waiting, is cancelled
        let n = node(None, Some(("nvim", "w9:p5")), "done");
        let mut p = FakePerson { refuse: true, ..person(json!({"session_id": SID})) };
        let (r, _) = run_move(&moving("spark-triage"), &inside(), &n, &mut p);
        assert!(r.unwrap_err().to_string().starts_with("@spark-triage not moved: registering it with core: 403"));
        assert_eq!(p.put.len(), 1);
        assert_eq!(
            n.asked.borrow().iter().map(|l| l["op"].clone()).collect::<Vec<_>>(),
            [json!("agent.move.check"), json!("agent.move"), json!("agent.move.cancel")]
        );
        // a dry run only checks
        let n = node(None, Some(("nvim", "w9:p5")), "done");
        let mut p = person(json!({"session_id": SID}));
        let (r, said) = run_move(&Move { dry_run: true, ..moving("spark-triage") }, &inside(), &n, &mut p);
        assert!(r.is_ok() && p.put.is_empty() && n.asked.borrow().len() == 1, "{said}");
        assert_eq!(said, "@spark-triage is in herdr session nvim, pane w9:p5.\nDry run: nothing changed.\n");
        // a node from before `agents move`
        let n = node(Some("no op \"agent.move.check\""), None, "done");
        let (r, _) = run_move(&moving("spark-triage"), &inside(), &n, &mut person(json!({"session_id": SID})));
        assert!(r.unwrap_err().to_string().contains("this machine's node is older than this command"));
    }

    #[test]
    fn an_agent_on_another_machine_is_moved_by_its_node_through_core() {
        // core saw it on nixos; this node is studio's: core asks nixos's node, and the job says how it went
        let n = node(None, None, "done");
        let mut p = person(json!({"session_id": SID, "folder": "/home/j/youtube", "machine": "nixos", "open": true}));
        p.jobs = RefCell::new(VecDeque::from([
            json!({"status": "queued", "message": null}),
            json!({"status": "running", "message": "@rtx-render is on nixos, suspended outside herdr."}),
            json!({"status": "running", "message": "@rtx-render is on nixos, suspended outside herdr."}),
            json!({"status": "done", "message": "@rtx-render lives in the node on nixos now."}),
        ]));
        let (r, said) = run_move(&moving("rtx-render"), &Here::default(), &n, &mut p);
        assert!(r.is_ok(), "{said}");
        assert_eq!(
            said,
            "@rtx-render is on nixos, suspended outside herdr.\n@rtx-render lives in the node on nixos now.\n"
        );
        assert_eq!(
            p.moved,
            [("rtx-render".to_string(), json!({"from": "nixos", "to": null, "folder": null, "dry_run": false}))]
        );
        // only asked where this node is: nothing checked or moved here, nothing registered by this command
        assert_eq!(n.asked.borrow().iter().map(|l| l["op"].clone()).collect::<Vec<_>>(), [json!("agent.move.status")]);
        assert!(p.put.is_empty());
        // a dry run there; --from names the machine when core doesn't know it
        let n = node(None, None, "done");
        let mut p = person(json!({"session_id": SID, "machine": null}));
        p.jobs = RefCell::new(VecDeque::from([json!({"status": "done",
            "message": "@rtx-render is on nixos, in herdr session work, pane w2:p1.\nDry run: nothing changed."})]));
        let a = Move { from: Some("nixos"), dry_run: true, ..moving("rtx-render") };
        let (r, said) = run_move(&a, &Here::default(), &n, &mut p);
        assert!(r.is_ok());
        assert_eq!(said, "@rtx-render is on nixos, in herdr session work, pane w2:p1.\nDry run: nothing changed.\n");
        assert_eq!(p.moved[0].1, json!({"from": "nixos", "to": null, "folder": null, "dry_run": true}));
        // the node there refuses: the job's message is the error
        let mut p = person(json!({"session_id": SID, "machine": "nixos"}));
        p.jobs = RefCell::new(VecDeque::from([json!({"status": "failed",
            "message": "@rtx-render not moved: it runs outside herdr (pid 7): end it there, then move it again"})]));
        let (r, said) = run_move(&moving("rtx-render"), &Here::default(), &node(None, None, "done"), &mut p);
        assert_eq!(
            r.unwrap_err().to_string(),
            "@rtx-render not moved: it runs outside herdr (pid 7): end it there, then move it again"
        );
        assert_eq!(said, "");
        // registered there as resident and asleep: in the node already, nothing asked of core
        let mut p = FakePerson {
            registered: Some(json!({"machine": "nixos", "resident": true})),
            ..person(json!({"session_id": SID, "machine": "nixos", "open": false}))
        };
        let (r, said) = run_move(&moving("rtx-render"), &Here::default(), &node(None, None, "done"), &mut p);
        assert!(r.is_ok());
        assert_eq!(said, "@rtx-render already lives in the node on nixos.\n");
        assert!(p.moved.is_empty());
        // on this machine (studio): moved here, as before
        let n = node(None, Some(("nvim", "w9:p5")), "done");
        let mut p = person(json!({"session_id": SID, "machine": "studio"}));
        let (r, said) = run_move(&moving("spark-triage"), &Here::default(), &n, &mut p);
        assert!(r.is_ok() && p.moved.is_empty(), "{said}");
        assert!(said.ends_with("@spark-triage lives in the node now.\n"));
    }

    #[test]
    fn an_agent_moved_to_another_node_is_followed_through_both_jobs() {
        // on nixos; --node mac-m4: the first job ends it there, the second resumes it on mac-m4
        let n = node(None, None, "done");
        let mut p = person(json!({"session_id": SID, "machine": "nixos", "open": true}));
        p.jobs = RefCell::new(VecDeque::from([
            json!({"status": "running", "message": "@rtx-render is on nixos, in herdr session work, pane w2:p1."}),
            json!({"status": "done", "message": "@rtx-render is on nixos, in herdr session work, pane w2:p1.",
                   "result": {"next": "job_9"}}),
            json!({"status": "running", "message": null}),
            json!({"status": "done", "message": "@rtx-render lives in the node on mac-m4 now."}),
        ]));
        let a = Move { node: Some("mac-m4"), folder: Some("/Users/j/mb"), ..moving("rtx-render") };
        let (r, said) = run_move(&a, &Here::default(), &n, &mut p);
        assert!(r.is_ok(), "{said}");
        assert_eq!(said, "@rtx-render is on nixos, in herdr session work, pane w2:p1.\n@rtx-render lives in the node on mac-m4 now.\n");
        assert_eq!(p.moved[0].1, json!({"from": "nixos", "to": "mac-m4", "folder": "/Users/j/mb", "dry_run": false}));
        assert!(n.asked.borrow().is_empty(), "this node isn't asked: core is");
        // --node of the machine it's on: moved into that node, as without it
        let mut p = person(json!({"session_id": SID, "machine": "nixos"}));
        p.jobs = RefCell::new(VecDeque::from([
            json!({"status": "done", "message": "@rtx-render lives in the node on nixos now."}),
        ]));
        let (r, _) = run_move(
            &Move { node: Some("nixos"), ..moving("rtx-render") },
            &Here::default(),
            &node(None, None, "done"),
            &mut p,
        );
        assert!(r.is_ok());
        assert_eq!(p.moved[0].1["to"], Value::Null);
    }

    #[test]
    fn status_and_cancel_ask_the_node() {
        let n = node(None, None, "done");
        let mut p = person(json!({}));
        let (r, said) = run_move(&Move { status: true, ..moving("spark-triage") }, &Here::default(), &n, &mut p);
        assert!(r.is_ok());
        assert!(said.starts_with("Moving @spark-triage: waiting\n  found it\n"), "{said}");
        let (r, said) = run_move(&Move { cancel: true, ..moving("spark-triage") }, &Here::default(), &n, &mut p);
        assert!(r.is_ok());
        assert_eq!(said, "Stopped moving @spark-triage: nothing was moved.\n");
        assert_eq!(
            n.asked.borrow().iter().map(|l| l["op"].clone()).collect::<Vec<_>>(),
            [json!("agent.move.status"), json!("agent.move.cancel")]
        );
        assert_eq!(p.asked, 0);
    }

    // ------------------------------------------------------------ gc

    struct Collector(Value);
    impl Node for Collector {
        fn ask(&self, line: &Value) -> Result<Value> {
            assert_eq!(line["op"], "node.gc");
            let mut v = self.0.clone();
            v["dry_run"] = line["dry_run"].clone();
            Ok(v)
        }
    }

    #[test]
    fn gc_says_what_it_would_collect_and_what_it_did() {
        let plan = json!([
            {"stop": "postgres", "pid": 50, "mb": 2.0, "why": "left running by a session that has gone"},
            {"remove": "/Users/j/Documents/mb-x/node/target", "mb": 9216.0, "why": "build output untouched 1 day"},
            {"remove": "/tmp/claude-501/p/aaaa", "mb": 3.0, "why": "a gone session's, untouched 3 days"},
        ]);
        let n = Collector(json!({"ok": true, "plan": plan, "stopped": 1, "stopped_mb": 2.0, "removed": 1,
                                 "removed_mb": 9216.0}));
        let run = |dry: bool, n: &Collector| {
            let mut out = Vec::new();
            gc(dry, n, &mut out).unwrap();
            String::from_utf8(out).unwrap()
        };
        assert_eq!(
            run(true, &n),
            "Would stop 1 process(es) and remove 2 folder(s), 9.0 GB in all:\n  stop postgres (50, 2 MB): left running by a \
             session that has gone\n  remove /Users/j/Documents/mb-x/node/target (9.0 GB): build output untouched 1 day\n  \
             remove /tmp/claude-501/p/aaaa (3 MB): a gone session's, untouched 3 days\nDry run: nothing changed.\n"
        );
        // one of the three was in use by the time it was removed: said, with where to look
        assert_eq!(
            run(false, &n),
            "Stopped 1 process(es) (2 MB) and removed 1 folder(s) (9.0 GB).\n1 left: in use or changed since it looked. \
             The node's log says why.\n"
        );
        let none = Collector(json!({"ok": true, "plan": [], "stopped": 0, "removed": 0}));
        assert_eq!(run(true, &none), "Nothing to collect.\n");
        assert_eq!(run(false, &none), "Nothing to collect.\n");
    }

    // ------------------------------------------------------------ agents restart

    /// The node's restart ops: its sessions (each `(handle, state, started by this build)`), what it was asked,
    /// and the build it answers as (another, `looks` times, as an old node does until the new one is back).
    struct Restarter {
        sessions: Vec<(&'static str, &'static str, Option<bool>)>,
        asked: RefCell<Vec<Value>>,
        old_for: RefCell<usize>,
        older: bool,
    }

    impl Node for Restarter {
        fn ask(&self, line: &Value) -> Result<Value> {
            self.asked.borrow_mut().push(line.clone());
            if self.older {
                bail!("no op \"{}\"", line["op"].as_str().unwrap());
            }
            let build = if *self.old_for.borrow() > 0 {
                *self.old_for.borrow_mut() -= 1;
                "old"
            } else {
                "new"
            };
            match line["op"].as_str().unwrap() {
                "agent.restart" => {
                    let named: Vec<String> = serde_json::from_value(line["handles"].clone()).unwrap_or_default();
                    let mut out: Vec<Value> = self
                        .sessions
                        .iter()
                        .filter(|(h, ..)| named.is_empty() || named.contains(&h.to_string()))
                        .map(|(h, state, current)| {
                            let will = match current {
                                _ if *state == "exited" => "none",
                                Some(true) if line["outdated"] == true => "none",
                                None => "put away",
                                _ => "restart",
                            };
                            json!({"handle": h, "pane": "w1:p1", "state": state, "will": will,
                                   "current": current == &Some(true)})
                        })
                        .collect();
                    for h in named.iter().filter(|h| !self.sessions.iter().any(|(s, ..)| s == h)) {
                        out.push(json!({"handle": h, "state": "missing", "will": "none", "why": "no session in this node"}));
                    }
                    Ok(json!({"ok": true, "build": build, "sessions": out}))
                }
                "agent.restart.status" => Ok(json!({"ok": true, "build": build, "restarts": [
                    {"handle": "loupe", "state": "restarted", "pane": "w1H:p1", "at": 1.0},
                    {"handle": "shipwright", "state": "waiting", "waiting_on": "working"},
                    {"handle": "scout", "state": "failed", "at": 1.0, "why": "it was ended, and didn't start again (x)"},
                ]})),
                "agent.restart.cancel" => Ok(json!({"ok": true, "cancelled": ["shipwright"]})),
                other => bail!("no op {other}"),
            }
        }
    }

    fn restarter(sessions: Vec<(&'static str, &'static str, Option<bool>)>) -> Restarter {
        Restarter { sessions, asked: RefCell::default(), old_for: RefCell::new(0), older: false }
    }

    fn restarting(names: &[String]) -> Restart<'_> {
        Restart { names, dry_run: false, status: false, cancel: false, outdated: false }
    }

    fn run_restart(a: &Restart, n: &Restarter) -> (Result<()>, String) {
        let mut out = Vec::new();
        let r = restart_agents(a, n, &mut out);
        (r, String::from_utf8(out).unwrap())
    }

    #[test]
    fn every_session_restarts_when_it_is_next_idle_and_a_dry_run_only_says_so() {
        let n = restarter(vec![("loupe", "blocked", Some(false)), ("shipwright", "working", Some(true)), ("scout", "idle", None)]);
        let (r, said) = run_restart(&Restart { dry_run: true, ..restarting(&[]) }, &n);
        assert!(r.is_ok(), "{said}");
        assert_eq!(
            said,
            "Would restart, each when it's next idle, with the node's settings as they are now:\n  @loupe         blocked\n  \
             @shipwright    working\n  @scout         idle: put away once it's idle (the node didn't start it), then core \
             starts it at its next post\nDry run: nothing changed.\n"
        );
        assert_eq!(n.asked.borrow()[0], json!({"op": "agent.restart", "handles": [], "dry_run": true, "outdated": false}));
        let (r, said) = run_restart(&restarting(&[]), &n);
        assert!(r.is_ok());
        assert!(said.starts_with("Restarting 3 sessions when each is next idle: its conversation resumed in its pane"), "{said}");
        assert!(said.contains("  @loupe         blocked: once it's idle\n"), "{said}");
        assert!(said.ends_with("`pointman agents restart --status` says how each went.\n"), "{said}");
        // only another build's: one this build started is left
        let (_, said) = run_restart(&Restart { outdated: true, ..restarting(&[]) }, &n);
        assert!(said.starts_with("Restarting 2 sessions") && !said.contains("@shipwright"), "{said}");
        let n = restarter(vec![("shipwright", "idle", Some(true))]);
        let (r, said) = run_restart(&Restart { outdated: true, ..restarting(&[]) }, &n);
        assert!(r.is_ok());
        assert_eq!(said, "Every agent session in this node runs its settings as they are now.\n");
        let (_, said) = run_restart(&restarting(&[]), &restarter(vec![]));
        assert_eq!(said, "No agent sessions in this node to restart.\n");
    }

    #[test]
    fn named_ones_only_and_one_with_no_session_is_said() {
        let n = restarter(vec![("loupe", "idle", Some(false)), ("shipwright", "working", Some(false))]);
        let names = ["@Loupe".to_string(), "ghost".to_string()];
        let (r, said) = run_restart(&restarting(&names), &n);
        assert!(r.is_ok(), "{said}");
        assert_eq!(n.asked.borrow()[0]["handles"], json!(["loupe", "ghost"]));
        assert!(said.starts_with("@ghost has no session in this node.\nRestarting 1 session when"), "{said}");
        assert!(said.contains("  @loupe         idle: now\n") && !said.contains("shipwright"), "{said}");
        // nothing to restart among those named: the command fails
        let names = ["ghost".to_string()];
        let (r, said) = run_restart(&restarting(&names), &n);
        assert_eq!(r.unwrap_err().to_string(), "no session in this node to restart");
        assert_eq!(said, "@ghost has no session in this node.\nNothing to restart.\n");
    }

    #[test]
    fn status_cancel_and_an_older_node() {
        let n = restarter(vec![]);
        let (r, said) = run_restart(&Restart { status: true, ..restarting(&[]) }, &n);
        assert!(r.is_ok());
        assert!(said.starts_with("Restarts since the node started:\n  @loupe         restarted "), "{said}");
        assert!(said.contains(" ago, in pane w1H:p1\n  @shipwright    waiting: working\n"), "{said}");
        assert!(said.contains("  @scout         failed ") && said.ends_with(": it was ended, and didn't start again (x)\n"));
        let (r, said) = run_restart(&Restart { cancel: true, ..restarting(&[]) }, &n);
        assert!(r.is_ok());
        assert_eq!(said, "Not restarting @shipwright: nothing else changed.\n");
        assert_eq!(
            n.asked.borrow().iter().map(|l| l["op"].clone()).collect::<Vec<_>>(),
            [json!("agent.restart.status"), json!("agent.restart.cancel")]
        );
        let old = Restarter { older: true, ..restarter(vec![]) };
        let (r, _) = run_restart(&restarting(&[]), &old);
        assert!(r.unwrap_err().to_string().contains("this machine's node is older than this command"));
    }

    #[test]
    fn an_upgrade_restarts_another_builds_sessions_once_the_new_node_answers() {
        let up = |n: &Restarter, build: Option<&str>| {
            let mut out = Vec::new();
            restart_after_upgrade(n, build, Duration::from_millis(200), Duration::from_millis(1), &mut out).unwrap();
            String::from_utf8(out).unwrap()
        };
        // the old node answers for a moment as it restarts: nothing is asked of it but a look
        let n = restarter(vec![("loupe", "blocked", Some(false)), ("shipwright", "working", None), ("scout", "idle", Some(true))]);
        *n.old_for.borrow_mut() = 3;
        let said = up(&n, Some("new"));
        assert_eq!(
            said,
            "  Agents' sessions an earlier build started restart when each is next idle, with this build's settings: \
             @loupe, @shipwright. `pointman agents restart --status` says how; `--cancel` stops it, and `pointman \
             upgrade --keep-sessions` doesn't do it.\n"
        );
        let asked = n.asked.borrow();
        assert!(asked[..4].iter().all(|l| l["dry_run"] == true && l["outdated"] == true), "{asked:?}");
        assert_eq!(asked[4], json!({"op": "agent.restart", "outdated": true}));
        // the node wasn't restarted: whichever build it is, at once
        let n = restarter(vec![("scout", "idle", Some(true))]);
        assert_eq!(up(&n, None), "  Agents' sessions: every one runs this build's settings.\n");
        assert_eq!(n.asked.borrow().len(), 2);
        // never back on the new build, or a node from before restarts: said, nothing asked
        let n = restarter(vec![("loupe", "idle", Some(false))]);
        *n.old_for.borrow_mut() = usize::MAX;
        assert!(up(&n, Some("new")).starts_with("  Agents' sessions weren't restarted (the node isn't back on its new build yet)"));
        assert!(n.asked.borrow().iter().all(|l| l["dry_run"] == true));
        let old = Restarter { older: true, ..restarter(vec![]) };
        assert!(up(&old, None).contains("this machine's node is older than this command"));
    }
}
