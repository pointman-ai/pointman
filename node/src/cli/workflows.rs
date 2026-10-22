//! `pointman workflows list | show | edit | test | runs` (FLOW-5; docs/dev/workflows.md, "The API and CLI"): the
//! workspace's workflows, each a TOML file core keeps with revisions and runs on a trigger. `list`, `show`, `test`
//! and `runs` are `/workflows`'s twins; `edit` edits a file here (docs/dev/cli.md).
//!
//! **Who saves** (patchbay, #security 18010 [18640]): a person's save switches a workflow on and runs it as them, so
//! nothing here saves as a person by itself. `edit` and `test` take `--token` or `$POINTMAN_TOKEN` alone, never
//! agent.toml's `projects_token`, which is a person's on their own Mac: from an agent's shell it would be a silent
//! save as them. An agent's own token saves a draft beside what runs. Reads go as `--token`'s member, else as this
//! machine, whose token only reads.

use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use clap::Args;
use serde_json::{json, Value};

use super::api::{self, Core};
use crate::config;

#[derive(Args)]
pub struct WorkflowsArgs {
    #[arg(value_parser = ["list", "show", "edit", "test", "runs"])]
    pub action: String,
    #[arg(help = "show, edit, test, runs: the workflow's name (canary)")]
    pub name: Option<String>,
    #[arg(help = "edit: save this file (- for stdin) instead of opening your editor; runs: one run's number, for \
                  its log")]
    pub arg: Option<String>,
    #[arg(long, help = "test: the event to try, a JSON file (default: the last its trigger saw, else a sample)")]
    pub event: Option<PathBuf>,
    #[arg(long, help = "test: try this file, unsaved, instead of the saved one")]
    pub file: Option<PathBuf>,
    #[arg(long, help = "edit: save even if it changed since you read it")]
    pub force: bool,
    #[arg(long, default_value_t = 20, help = "runs: how many, newest first (at most 200)")]
    pub limit: u32,
    #[arg(long, help = "list, test, runs: core's answer as JSON")]
    pub json: bool,
    #[arg(
        long,
        help = "a person's or agent's token (default $POINTMAN_TOKEN; reads: else this machine's own). An \
                        agent's save is a draft; a person's switches it on and runs it as them"
    )]
    pub token: Option<String>,
    #[arg(long, help = "core's URL (default $POINTMAN_SERVER, else this machine's agent.toml)")]
    pub server: Option<String>,
}

pub fn run(a: WorkflowsArgs) -> Result<()> {
    let name = || -> Result<String> {
        let Some(n) = a.name.as_deref() else { bail!("pointman workflows {} <name>", a.action) };
        Ok(n.to_string())
    };
    match a.action.as_str() {
        "list" => list(&Client::connect(&a, None)?, a.json),
        "show" => show(&Client::connect(&a, None)?, &name()?),
        "edit" => {
            let name = name()?;
            // a file is read and checked first, so one that's another workflow's never reaches core
            let given = a.arg.as_deref().map(|f| given(f, &name)).transpose()?;
            edit(&Client::connect(&a, Some("edit"))?, &name, given, a.force)
        }
        "test" => test(&Client::connect(&a, Some("test"))?, &name()?, a.event.as_deref(), a.file.as_deref(), a.json),
        _ => runs(&Client::connect(&a, None)?, &name()?, a.arg.as_deref(), a.limit, a.json),
    }
}

/// Core, as the member the token is, in their workspace.
struct Client {
    core: Core,
    ws: String,
    /// The token's member's handle: who a save is by.
    me: String,
}

impl Client {
    /// `writes`: the verb, when it saves or tries something. It then needs a token of its own (see the module).
    fn connect(a: &WorkflowsArgs, writes: Option<&str>) -> Result<Client> {
        let from_env = |k: &str| config::env(k).map(|v| v.to_string_lossy().into_owned()).filter(|v| !v.is_empty());
        let given = a.token.clone().filter(|t| !t.is_empty()).or_else(|| from_env("TOKEN"));
        let server = a.server.clone().filter(|s| !s.is_empty()).or_else(|| from_env("SERVER"));
        let (server, token) = match (given, writes) {
            (Some(t), _) => (
                match server {
                    Some(s) => s,
                    None => super::board()?.server,
                },
                t,
            ),
            (None, Some(verb)) => bail!("{}", needs_token(verb)),
            (None, None) => {
                let b = super::board()?;
                (server.unwrap_or(b.server), b.token)
            }
        };
        let core = Core::new(&server, &token)?;
        let me = core.get("/v1/me")?;
        let Some(ws) = me["workspaces"].get(0).and_then(|w| w["id"].as_str()).map(str::to_string) else {
            bail!("this token's member isn't in a workspace")
        };
        Ok(Client { core, ws, me: plain(&me["handle"]) })
    }

    fn url(&self, rest: &str) -> String {
        format!("/v1/workspaces/{}/workflows{rest}", self.ws)
    }

    /// The workflow's file: its name, revision, text, whether it's on and which revision runs.
    fn file(&self, name: &str) -> Result<Option<Value>> {
        let (status, out) = self.core.request("GET", &self.url(&format!("/{}/toml", api::part(name))), None, &[])?;
        match status {
            200 => Ok(Some(out)),
            404 => Ok(None),
            _ => bail!("server: {}", plain(&out["message"])),
        }
    }
}

fn needs_token(verb: &str) -> String {
    if verb == "test" {
        return "pointman workflows test needs --token or $POINTMAN_TOKEN: this machine's own token only reads \
                (agents: test_workflow does it as you)"
            .into();
    }
    "pointman workflows edit saves as whoever's token it's given, and a person's save switches a workflow on and runs \
     it as them, so it takes --token or $POINTMAN_TOKEN, never agent.toml's projects_token. An agent's own token saves \
     a draft beside what runs (agents: save_workflow does the same)"
        .into()
}

// ---------------------------------------------------------------- list, show

fn list(c: &Client, json: bool) -> Result<()> {
    let out = c.core.get(&c.url(""))?;
    if json {
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }
    let flows = out.as_array().cloned().unwrap_or_default();
    if flows.is_empty() {
        println!("no workflows yet: `pointman workflows edit <name>` makes one");
    }
    for f in &flows {
        let last = match f["last_run"].as_str() {
            Some(s) => format!("last run {s} {}", when(&f["last_run_at"])),
            None => "no runs yet".into(),
        };
        println!(
            "{:<20} {:<9} {}  {last}",
            plain(&f["name"]),
            plain(&f["trigger"]),
            state(f["on"] == true, f["revision"].as_i64(), f["live_revision"].as_i64())
        );
    }
    Ok(())
}

/// On, and which revision runs (a newer one beside it is an agent's draft), or off.
fn state(on: bool, revision: Option<i64>, live: Option<i64>) -> String {
    let revision = revision.unwrap_or(0);
    match (on, live) {
        (false, _) => format!("off, revision {revision}"),
        (true, Some(l)) if l != revision => format!("on, running revision {l}; revision {revision} is a draft"),
        _ => format!("on, revision {revision}"),
    }
}

/// The line above a shown file: which workflow and revision it is, which `edit` sends back as If-Match, and who
/// saved it (core's `saved_by`, from release 41).
fn revision_line(name: &str, f: &Value) -> String {
    let by = f["saved_by"].as_str().map(|h| format!(" · saved by @{h}")).unwrap_or_default();
    format!(
        "# pointman: workflow {name} revision {}{by} · {} (pointman workflows edit sends this line back; keep it)\n",
        plain(&f["revision"]),
        state(f["on"] == true, f["revision"].as_i64(), f["live_revision"].as_i64())
    )
}

/// (workflow, revision, where the file's own text starts), from a shown file's first line.
fn read_revision_line(text: &str) -> Option<(String, String, usize)> {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(r"^# pointman: workflow ([a-z][a-z0-9-]*) revision (\d+)\b.*\n?").expect("valid")
    });
    re.captures(text).map(|c| (c[1].to_string(), c[2].to_string(), c.get(0).unwrap().end()))
}

fn show(c: &Client, name: &str) -> Result<()> {
    let Some(f) = c.file(name)? else { bail!("no workflow {name} (`pointman workflows list` lists them)") };
    print!("{}{}", revision_line(name, &f), f["text"].as_str().unwrap_or(""));
    Ok(())
}

// ---------------------------------------------------------------- edit

/// A new workflow's file, to fill in: off until a person saves it on.
fn starter(name: &str) -> String {
    format!(
        "# A workflow: a trigger, then steps (docs/dev/workflows.md). A person's save with on = true switches it on,\n\
         # running as them; an agent's save is a draft.\n\
         name = \"{name}\"\n\
         on = false\n\n\
         [trigger]\n\
         kind = \"webhook\"   # webhook, canary, schedule or event\n\n\
         [[step]]\n\
         id = \"say\"\n\
         post = {{ channel = \"#general\", text = \"{name} fired\" }}\n"
    )
}

/// `edit`'s file (None: stdin) and its text, refused when its revision line names another workflow.
fn given(file: &str, name: &str) -> Result<(Option<PathBuf>, String)> {
    let (path, text) = if file == "-" {
        let mut s = String::new();
        std::io::stdin().read_to_string(&mut s)?;
        (None, s)
    } else {
        (Some(PathBuf::from(file)), std::fs::read_to_string(file).with_context(|| format!("reading {file}"))?)
    };
    if let Some((n, _, _)) = read_revision_line(&text).filter(|h| h.0 != name) {
        bail!("this file is workflow {n}'s, not {name}'s");
    }
    Ok((path, text))
}

fn edit(c: &Client, name: &str, given: Option<(Option<PathBuf>, String)>, force: bool) -> Result<()> {
    let from_file = given.is_some();
    let (kept, text) = match given {
        Some(g) => g,
        None => match in_editor(c, name)? {
            Some((path, text)) => (Some(path), text),
            None => return Ok(()),
        },
    };
    let head = read_revision_line(&text);
    let body = head.as_ref().map(|h| &text[h.2..]).unwrap_or(&text);
    let tag = head.as_ref().filter(|_| !force).map(|h| h.1.clone());
    let headers: Vec<(&str, &str)> = tag.as_deref().map(|t| vec![("If-Match", t)]).unwrap_or_default();
    let url = c.url(&format!("/{}/toml", api::part(name)));
    let (status, out) = c.core.request("PUT", &url, Some(&json!({"text": body})), &headers)?;
    let shown = kept.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "stdin".into());
    let again = |why: &str| -> String {
        match &kept {
            Some(p) => format!(
                "{why} Your edit is in {}: `pointman workflows edit {name} {}` sends it again.",
                p.display(),
                p.display()
            ),
            None => why.to_string(),
        }
    };
    match status {
        200 | 201 => {}
        422 => {
            let shift = usize::from(head.is_some());
            let mut lines: Vec<String> = out["problems"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|p| match p["at"].as_str().filter(|a| !a.is_empty()) {
                    Some(at) => format!("{shown}: {at}: {}", plain(&p["message"])),
                    None => format!("{shown}: {}", shifted(&plain(&p["message"]), shift)),
                })
                .collect();
            if lines.is_empty() {
                lines.push(format!("{shown}: {}", plain(&out["message"])));
            }
            lines.push(again("Nothing was saved."));
            bail!("{}", lines.join("\n"));
        }
        409 => bail!(
            "{}",
            again(&format!(
                "{name} changed since revision {} (it's at {} now): nothing was saved. `pointman workflows show \
                 {name}` has it; --force saves yours over it.",
                tag.as_deref().unwrap_or("?"),
                plain(&out["revision"])
            ))
        ),
        _ => bail!("{}", again(&format!("server: {}", plain(&out["message"])))),
    }
    if let Some(p) = &kept {
        if from_file {
            // the file gets its new revision line, so the next edit sends the right one
            std::fs::write(p, format!("{}{body}", revision_line(name, &saved_as_file(&out))))?;
        } else {
            let _ = std::fs::remove_file(p);
        }
    }
    println!("{}", saved(name, &c.me, &out));
    Ok(())
}

/// What core said of a save, as a file's fields (for its revision line).
fn saved_as_file(out: &Value) -> Value {
    json!({"revision": out["revision"], "on": out["on"], "live_revision": out["live_revision"]})
}

/// Whose save it was, and what runs now.
fn saved(name: &str, me: &str, out: &Value) -> String {
    let revision = plain(&out["revision"]);
    if out["draft"] == true {
        let runs = match out["live_revision"].as_i64() {
            Some(l) if out["on"] == true => format!("revision {l} keeps running"),
            _ => "it isn't on".into(),
        };
        return format!(
            "Saved {name} revision {revision} as @{me}, a draft: it switches nothing, and {runs}. A person switches it \
             on in the apps, or by saving it with their own token."
        );
    }
    if out["on"] == true {
        format!("Saved {name} revision {revision} as @{me}: it's on, and runs as @{me}.")
    } else {
        format!("Saved {name} revision {revision} as @{me}: it's off.")
    }
}

/// A TOML error's "line N" as you see the file, the revision line counted.
fn shifted(message: &str, by: usize) -> String {
    if by == 0 {
        return message.to_string();
    }
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"\bline (\d+)").expect("valid"));
    re.replace_all(message, |c: &regex::Captures| format!("line {}", c[1].parse::<usize>().unwrap_or(0) + by))
        .into_owned()
}

/// The workflow (or a starter, for a new name) in $VISUAL or $EDITOR, in a file of its own; None when it's left as
/// it was, so nothing is sent.
fn in_editor(c: &Client, name: &str) -> Result<Option<(PathBuf, String)>> {
    let before = match c.file(name)? {
        Some(f) => format!("{}{}", revision_line(name, &f), f["text"].as_str().unwrap_or("")),
        None => starter(name),
    };
    let dir = std::env::temp_dir().join("pointman-workflows");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{name}-{}.toml", std::process::id()));
    std::fs::write(&path, &before)?;
    super::settings::open_in_editor(&path)?;
    let after = std::fs::read_to_string(&path)?;
    if after == before {
        let _ = std::fs::remove_file(&path);
        println!("No change: nothing saved.");
        return Ok(None);
    }
    Ok(Some((path, after)))
}

// ---------------------------------------------------------------- test, runs

fn test(c: &Client, name: &str, event: Option<&Path>, file: Option<&Path>, json: bool) -> Result<()> {
    let mut body = json!({});
    if let Some(e) = event {
        let text = std::fs::read_to_string(e).with_context(|| format!("reading {}", e.display()))?;
        body["event"] = serde_json::from_str(&text).with_context(|| format!("{}: not JSON", e.display()))?;
    }
    if let Some(f) = file {
        let text = std::fs::read_to_string(f).with_context(|| format!("reading {}", f.display()))?;
        let start = read_revision_line(&text).map(|h| h.2).unwrap_or(0);
        body["text"] = json!(text[start..]);
    }
    let (status, out) = c.core.request("POST", &c.url(&format!("/{}/test", api::part(name))), Some(&body), &[])?;
    if status == 422 {
        let probs: Vec<String> = out["problems"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|p| match p["at"].as_str().filter(|a| !a.is_empty()) {
                Some(at) => format!("{at}: {}", plain(&p["message"])),
                None => plain(&p["message"]),
            })
            .collect();
        bail!("{}", if probs.is_empty() { plain(&out["message"]) } else { probs.join("\n") });
    }
    if status != 200 {
        bail!("server: {}", plain(&out["message"]));
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }
    println!("Dry run of {name}, doing none of it, with the event {}", clipped(&out["event"], 300));
    let steps = out["steps"].as_array().cloned().unwrap_or_default();
    if steps.is_empty() {
        println!("It has no steps.");
    }
    for (i, s) in steps.iter().enumerate() {
        println!("{}. {} ({}): {}", i + 1, plain(&s["id"]), plain(&s["kind"]), plain(&s["would"]));
    }
    Ok(())
}

fn runs(c: &Client, name: &str, one: Option<&str>, limit: u32, json: bool) -> Result<()> {
    let limit = (if one.is_some() { 200 } else { limit.clamp(1, 200) }).to_string();
    let url = c.url(&format!("/{}/runs{}", api::part(name), api::query(&[("limit", &limit)])));
    let (status, out) = c.core.request("GET", &url, None, &[])?;
    if status != 200 {
        bail!("server: {}", plain(&out["message"]));
    }
    let all = out.as_array().cloned().unwrap_or_default();
    let Some(one) = one else {
        if json {
            println!("{}", serde_json::to_string_pretty(&out)?);
        } else if all.is_empty() {
            println!("{name} has no runs yet");
        }
        for r in all.iter().filter(|_| !json) {
            println!(
                "#{:<6} {:<8} {}  revision {}{}",
                plain(&r["id"]),
                plain(&r["state"]),
                when(&r["started_at"]),
                plain(&r["revision"]),
                run_note(r)
            );
        }
        return Ok(());
    };
    let Some(r) = all.iter().find(|r| plain(&r["id"]) == one.trim_start_matches('#')) else {
        bail!("{name} has no run {one} in its last 200 (`pointman workflows runs {name}` lists them)");
    };
    if json {
        println!("{}", serde_json::to_string_pretty(r)?);
        return Ok(());
    }
    println!(
        "Run {} of {name}: {}{}, revision {}, from {}",
        plain(&r["id"]),
        plain(&r["state"]),
        run_note(r),
        plain(&r["revision"]),
        when(&r["started_at"])
    );
    println!("Its event: {}", clipped(&r["event"], 300));
    let log = r["log"].as_array().cloned().unwrap_or_default();
    if log.is_empty() {
        println!("No steps yet.");
    }
    for (i, e) in log.iter().enumerate() {
        let did = match e["error"].as_str() {
            Some(err) => format!("failed: {err}"),
            None => e["did"].as_str().unwrap_or("done").to_string(),
        };
        println!("{}. {} ({}) {}: {did}", i + 1, plain(&e["id"]), plain(&e["kind"]), at_epoch(&e["at"]));
    }
    Ok(())
}

/// What a run waits on, or why it failed, and the firings it skipped.
fn run_note(r: &Value) -> String {
    let mut note = String::new();
    if r["state"] == "waiting" {
        if let Some(step) = r["waiting"]["step"].as_str() {
            note.push_str(&format!(" on {step}"));
        }
    }
    if let Some(e) = r["error"].as_str().filter(|e| !e.is_empty()) {
        note.push_str(&format!(": {e}"));
    }
    if r["skipped"].as_i64().unwrap_or(0) > 0 {
        note.push_str(&format!(" ({} firings skipped)", plain(&r["skipped"])));
    }
    note
}

// ---------------------------------------------------------------- words

fn plain(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        v => v.to_string(),
    }
}

/// `2026-10-22T13:05:00.123Z` as `22 Oct 13:05 UTC`.
fn when(v: &Value) -> String {
    let s = plain(v);
    let months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    match (s.get(5..7).and_then(|m| m.parse::<usize>().ok()), s.get(8..10), s.get(11..16)) {
        (Some(m @ 1..=12), Some(d), Some(t)) => format!("{} {} {t} UTC", d.trim_start_matches('0'), months[m - 1]),
        _ => s,
    }
}

/// A log entry's time (core's seconds since 1970) as `13:05:42 UTC`.
fn at_epoch(v: &Value) -> String {
    match v.as_f64() {
        Some(t) if t >= 0.0 => {
            let s = t as u64 % 86_400;
            format!("{:02}:{:02}:{:02} UTC", s / 3600, s % 3600 / 60, s % 60)
        }
        _ => plain(v),
    }
}

/// JSON on one line, at most `max` characters.
fn clipped(v: &Value, max: usize) -> String {
    let s = v.to_string();
    if s.chars().count() <= max {
        s
    } else {
        format!("{}…", s.chars().take(max).collect::<String>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revision_lines_round_trip() {
        let f = json!({"revision": 5, "on": true, "live_revision": 4});
        let line = revision_line("canary", &f);
        assert_eq!(
            line,
            "# pointman: workflow canary revision 5 · on, running revision 4; revision 5 is a draft (pointman \
             workflows edit sends this line back; keep it)\n"
        );
        let text = format!("{line}name = \"x\"\n");
        let (name, rev, start) = read_revision_line(&text).unwrap();
        assert_eq!((name.as_str(), rev.as_str(), &text[start..]), ("canary", "5", "name = \"x\"\n"));
        assert!(read_revision_line("name = \"x\"\n").is_none());
    }

    #[test]
    fn states_and_saves_in_words() {
        assert_eq!(state(false, Some(2), None), "off, revision 2");
        assert_eq!(state(true, Some(3), Some(3)), "on, revision 3");
        let draft = json!({"revision": 6, "on": true, "draft": true, "live_revision": 5, "saved": true});
        assert_eq!(
            saved("canary", "pm-cli", &draft),
            "Saved canary revision 6 as @pm-cli, a draft: it switches nothing, and revision 5 keeps running. A person \
             switches it on in the apps, or by saving it with their own token."
        );
        let mine = json!({"revision": 7, "on": true, "draft": false, "live_revision": 7, "saved": true});
        assert_eq!(saved("canary", "james", &mine), "Saved canary revision 7 as @james: it's on, and runs as @james.");
    }

    #[test]
    fn times_lines_and_clips() {
        assert_eq!(when(&json!("2026-10-22T13:05:00.123Z")), "22 Oct 13:05 UTC");
        assert_eq!(when(&json!(null)), "");
        assert_eq!(at_epoch(&json!(1_792_674_342.5)), "13:05:42 UTC");
        assert_eq!(shifted("Expected ']' (at line 2, column 7)", 1), "Expected ']' (at line 3, column 7)");
        assert_eq!(clipped(&json!({"memo": "abcdef"}), 8), "{\"memo\":…");
    }
}
