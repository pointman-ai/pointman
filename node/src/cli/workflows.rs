//! `pointman workflows edit` (FLOW-5; docs/dev/workflows.md, "The API and CLI"): a workflow's TOML file, which core
//! keeps with revisions and runs on a trigger, edited here (docs/dev/cli.md). The rest of `workflows` (`list`, `get`,
//! `save`, `test`, …) and `workflow-runs list` are the commands from the .proto files (typed.rs).
//!
//! **Who saves** (patchbay, #security 18010 [18640]): a person's save switches a workflow on and runs it as them, so
//! nothing here saves as a person by itself. `edit` takes `--token` or `$POINTMAN_TOKEN` alone, never agent.toml's
//! `projects_token`, which is a person's on their own Mac: from an agent's shell it would be a silent save as them.
//! An agent's own token saves a draft beside what runs.

use std::io::Read;
use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use clap::{Args, Subcommand};
use serde_json::{json, Value};

use super::api::Core;
use crate::config;

#[derive(Args)]
pub struct WorkflowsArgs {
    #[command(subcommand)]
    pub cmd: WorkflowsCmd,
}

#[derive(Subcommand)]
pub enum WorkflowsCmd {
    /// A workflow's file in your editor (or a file here), saved when you close it: a new name makes one
    Edit {
        #[arg(help = "the workflow's name (canary)")]
        name: String,
        #[arg(help = "save this file (- for stdin) instead of opening your editor")]
        file: Option<String>,
        #[arg(long, help = "save even if it changed since you read it")]
        force: bool,
        #[arg(
            long,
            help = "a person's or agent's token (default $POINTMAN_TOKEN). An agent's save is a draft; a person's \
                    switches it on and runs it as them"
        )]
        token: Option<String>,
        #[arg(long, help = "core's URL (default $POINTMAN_SERVER, else this machine's agent.toml)")]
        server: Option<String>,
    },
}

pub fn run(a: WorkflowsArgs) -> Result<()> {
    let WorkflowsCmd::Edit { name, file, force, token, server } = a.cmd;
    // a file is read and checked first, so one that's another workflow's never reaches core
    let given = file.as_deref().map(|f| given(f, &name)).transpose()?;
    edit(&Client::connect(token, server)?, &name, given, force)
}

/// Core, as the member the token is, in their workspace.
struct Client {
    core: Core,
    ws: String,
    /// The token's member's handle: who a save is by.
    me: String,
}

impl Client {
    /// It saves, so it needs a token of its own (see the module).
    fn connect(token: Option<String>, server: Option<String>) -> Result<Client> {
        let from_env = |k: &str| config::env(k).map(|v| v.to_string_lossy().into_owned()).filter(|v| !v.is_empty());
        let Some(token) = token.filter(|t| !t.is_empty()).or_else(|| from_env("TOKEN")) else { bail!("{NEEDS_TOKEN}") };
        let server = match server.filter(|s| !s.is_empty()).or_else(|| from_env("SERVER")) {
            Some(s) => s,
            None => super::board()?.server,
        };
        let core = Core::new(&server, &token)?;
        let me = super::typed::call(&core, "MeService.GetMe", json!({}))?;
        let me = &me["me"];
        let Some(ws) = me["workspaces"].get(0).and_then(|w| w["id"].as_str()).map(str::to_string) else {
            bail!("this token's member isn't in a workspace")
        };
        Ok(Client { core, ws, me: plain(&me["handle"]) })
    }

    /// One of WorkflowService's calls on the workflow `name`, in this workspace.
    fn send(&self, method: &str, name: &str, mut req: Value) -> Result<(u16, Value)> {
        req["workspace"] = json!({"id": self.ws});
        req["workflow"] = json!({"name": name});
        super::typed::send(&self.core, &format!("WorkflowService.{method}"), req)
    }

    /// The workflow's file, as its revision line reads it: its revision, text, who saved it, whether it's on and
    /// which revision runs.
    fn file(&self, name: &str) -> Result<Option<Value>> {
        let (status, out) = self.send("GetWorkflow", name, json!({}))?;
        match status {
            200 => Ok(Some(as_file(&out))),
            404 => Ok(None),
            _ => bail!("server: {}", plain(&out["message"])),
        }
    }
}

/// GetWorkflow's answer as a file's fields: its revision and text, the handle of who saved it (from `linked`),
/// whether it's on and which revision runs.
fn as_file(out: &Value) -> Value {
    let (w, f) = (&out["workflow"], &out["file"]);
    let by = out["linked"]["members"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|m| f["savedBy"]["id"].is_string() && m["id"] == f["savedBy"]["id"])
        .map(|m| m["handle"].clone());
    json!({"revision": f["revision"].as_i64().unwrap_or(0), "text": f["text"], "saved_by": by,
           "on": w["on"] == true, "live_revision": w["liveRevision"]})
}

const NEEDS_TOKEN: &str = "pointman workflows edit saves as whoever's token it's given, and a person's save \
    switches a workflow on and runs it as them, so it takes --token or $POINTMAN_TOKEN, never agent.toml's \
    projects_token. An agent's own token saves a draft beside what runs (agents: save_workflow does the same)";

// ---------------------------------------------------------------- the file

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
         post = {{ channel = \"ch_N\", text = \"{name} fired\" }}   # a channel by its id, or @handle: the DM with them\n"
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
    let mut req = json!({"text": body});
    if let Some(t) = &tag {
        req["revision"] = json!(t.parse::<i32>().with_context(|| format!("revision {t}: too large"))?);
    }
    let (status, out) = c.send("SaveWorkflow", name, req)?;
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
                "{name} changed since revision {} (it's at {} now): nothing was saved. `pointman workflows get \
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

/// What core said of a save (SaveWorkflow's `workflow`), as a file's fields (for its revision line).
fn saved_as_file(out: &Value) -> Value {
    let w = &out["workflow"];
    json!({"revision": w["revision"].as_i64().unwrap_or(0), "on": w["on"] == true, "live_revision": w["liveRevision"]})
}

/// Whose save it was, and what runs now.
fn saved(name: &str, me: &str, out: &Value) -> String {
    let w = &out["workflow"];
    let revision = w["revision"].as_i64().unwrap_or(0);
    if out["draft"] == true {
        let runs = match w["liveRevision"].as_i64() {
            Some(l) if w["on"] == true => format!("revision {l} keeps running"),
            _ => "it isn't on".into(),
        };
        return format!(
            "Saved {name} revision {revision} as @{me}, a draft: it switches nothing, and {runs}. A person switches it \
             on in the apps, or by saving it with their own token."
        );
    }
    if w["on"] == true {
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

// ---------------------------------------------------------------- words

fn plain(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        v => v.to_string(),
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
        let draft = json!({"workflow": {"revision": 6, "on": true, "liveRevision": 5}, "draft": true, "saved": true});
        assert_eq!(
            saved("canary", "pm-cli", &draft),
            "Saved canary revision 6 as @pm-cli, a draft: it switches nothing, and revision 5 keeps running. A person \
             switches it on in the apps, or by saving it with their own token."
        );
        let mine = json!({"workflow": {"revision": 7, "on": true, "liveRevision": 7}, "saved": true});
        assert_eq!(saved("canary", "james", &mine), "Saved canary revision 7 as @james: it's on, and runs as @james.");
        let off = json!({"workflow": {"revision": 1}, "draft": true, "saved": true});
        assert_eq!(
            saved("canary", "pm-cli", &off),
            "Saved canary revision 1 as @pm-cli, a draft: it switches nothing, and it isn't on. A person switches it on \
             in the apps, or by saving it with their own token."
        );
    }

    #[test]
    fn a_toml_errors_line_counts_the_revision_line() {
        assert_eq!(shifted("Expected ']' (at line 2, column 7)", 1), "Expected ']' (at line 3, column 7)");
    }
}
