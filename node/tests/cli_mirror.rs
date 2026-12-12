//! The CLI and slash commands mirror each other (James, thread 7431 [13755]: "CLI and slash commands must always
//! mirror each other - that is a hard rule"; docs/dev/cli.md). Every command and verb in clap's tree is in core's
//! table of slash commands (docs/dev/commands.json, which `python -m messageboard.server.commands --json` writes) or
//! its `local` list of what only a machine does for itself, and every one in the table is in clap's tree with the
//! same verbs; one the table says runs in a channel takes `--channel`. What the table marks `app` (/token, /member,
//! /pair: they make a token or a pairing) runs only in the apps, so it has no `pointman` form (James, thread 7431
//! [13870]), but for what the machine reads with its own token and what's local (`devices add`). An extension's own
//! commands are in neither: the CLI reads them from core at run time (src/cli/slash.rs).

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// Core's table: docs/dev/commands.json.
fn table() -> Value {
    serde_json::from_str(&std::fs::read_to_string(repo().join("docs/dev/commands.json")).unwrap()).unwrap()
}

/// Each command in clap's tree, as `pointman cli-tree` says it: its path, its verbs, whether it takes `--channel`,
/// whether it's hidden, whether it's a method's (from the .proto files: cli/typed.rs).
struct Clap {
    verbs: Vec<String>,
    channel: bool,
    hidden: bool,
    typed: bool,
}

fn tree() -> BTreeMap<String, Clap> {
    let out = Command::new(env!("CARGO_BIN_EXE_pointman")).arg("cli-tree").output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    v.as_array()
        .unwrap()
        .iter()
        .map(|e| {
            let verbs = e["verbs"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
            let c = Clap { verbs, channel: e["channel"] == true, hidden: e["hidden"] == true, typed: e["typed"] == true };
            (e["path"].as_str().unwrap().to_string(), c)
        })
        .collect()
}

/// A slash command in the table: its name, its verbs, whether it runs in a channel, whether only the apps run it.
struct Slash {
    name: String,
    verbs: Vec<String>,
    channel: bool,
    app: bool,
}

/// What an `app` command's `pointman` form may be: what the machine reads with its own token, making nothing (`devices
/// list`: /v1/node/devices, and whether this machine trusts each; the API's `/devices list` is an app's alone).
const MACHINE_READS: [&str; 2] = ["member list", "devices list"];

/// Whether `pointman <path>` runs in a channel: it takes `--channel`, or each of its own verbs does, a method's (`github
/// get`) and a machine's (`permissions add`) aside, as neither is its slash command's.
fn runs_in_a_channel(clap: &BTreeMap<String, Clap>, local: &BTreeSet<String>, path: &str, c: &Clap) -> bool {
    let own: Vec<String> = c
        .verbs
        .iter()
        .map(|v| format!("{path} {v}"))
        .filter(|p| !local.contains(p) && !clap.get(p).is_some_and(|x| x.typed))
        .collect();
    let subs: Vec<&Clap> = own.iter().filter_map(|p| clap.get(p)).collect();
    if c.verbs.is_empty() || (subs.is_empty() && own.len() == c.verbs.len()) {
        return c.channel; // no verbs, or a positional's choices (`agent <name> add|…`)
    }
    !subs.is_empty() && subs.iter().all(|s| s.channel)
}

/// Each way the two differ, a line each.
fn mismatches(clap: &BTreeMap<String, Clap>, table: &Value) -> Vec<String> {
    let local: BTreeSet<String> =
        table["local"].as_array().unwrap().iter().map(|l| l.as_str().unwrap().to_string()).collect();
    // by the CLI's words: `cli` where they differ (`/ext` is `pointman core ext`), else its name
    let slash: BTreeMap<String, Slash> = table["commands"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            let name = c["name"].as_str().unwrap().to_string();
            let verbs = c["verbs"]
                .as_array()
                .map(|v| v.iter().filter_map(|x| x["name"].as_str().or(x.as_str())).map(str::to_string).collect())
                .unwrap_or_default();
            let path = c["cli"].as_str().map(str::to_string).unwrap_or_else(|| name.clone());
            (path, Slash { name, verbs, channel: c["channel"] == true, app: c["app"] == true })
        })
        .collect();
    let shown = |p: &str| clap.get(p).filter(|c| !c.hidden);
    let mut out = vec![];
    for (path, s) in slash.iter().filter(|(_, s)| s.app) {
        let forms: Vec<String> = match shown(path) {
            None => vec![],
            Some(c) if c.verbs.is_empty() => vec![path.clone()],
            Some(c) => c.verbs.iter().map(|v| format!("{path} {v}")).collect(),
        };
        for p in forms.iter().filter(|p| !MACHINE_READS.contains(&p.as_str()) && !local.contains(*p)) {
            out.push(format!("`pointman {p}` is there, but /{} runs only in the apps", s.name));
        }
    }
    for (path, s) in slash.iter().filter(|(_, s)| !s.app) {
        let Some(c) = shown(path) else {
            out.push(format!("/{} has no `pointman {path}`", s.name));
            continue;
        };
        for v in s.verbs.iter().filter(|v| !c.verbs.contains(v)) {
            out.push(format!("/{} {v} has no `pointman {path} {v}`", s.name));
        }
        for v in c.verbs.iter().filter(|v| !s.verbs.contains(v)) {
            let p = format!("{path} {v}");
            if !local.contains(&p) && !slash.contains_key(&p) {
                out.push(format!("`pointman {p}` has no /{} {v}, and isn't local", s.name));
            }
        }
        if s.channel != runs_in_a_channel(clap, &local, path, c) {
            out.push(if s.channel {
                format!("/{} runs in a channel, but `pointman {path}` takes no --channel", s.name)
            } else {
                format!("`pointman {path}` takes --channel, but /{} doesn't run in one", s.name)
            });
        }
    }
    for (path, c) in clap.iter().filter(|(p, c)| !p.contains(' ') && !c.hidden) {
        if local.contains(path) || slash.contains_key(path) {
            continue;
        }
        let deeper = format!("{path} ");
        if slash.keys().any(|k| k.starts_with(&deeper)) {
            // a group, as `core` is: each of its verbs a slash command (`core ext` is /ext) or local
            for v in &c.verbs {
                let p = format!("{path} {v}");
                if !slash.contains_key(&p) && !local.contains(&p) {
                    out.push(format!("`pointman {p}` has no slash command, and isn't local"));
                }
            }
            continue;
        }
        out.push(format!("`pointman {path}` has no slash command, and isn't local"));
    }
    // a command, or one of its verbs (a subcommand, or a choice of its first positional: `projects export`)
    let known = |l: &str| {
        clap.contains_key(l)
            || l.rsplit_once(' ').is_some_and(|(p, v)| clap.get(p).is_some_and(|c| c.verbs.iter().any(|x| x == v)))
    };
    for l in local.iter().filter(|l| !known(l)) {
        out.push(format!("`{l}` is local, but pointman has no such command"));
    }
    out
}

#[test]
fn clap_and_the_slash_commands_mirror_each_other() {
    let problems = mismatches(&tree(), &table());
    assert!(problems.is_empty(), "the CLI and slash commands don't mirror each other:\n{}", problems.join("\n"));
}

/// What's on one side only, each way, is found.
#[test]
fn a_command_or_verb_on_one_side_only_is_found() {
    let clap = tree();
    let mut t = table();
    let commands = t["commands"].as_array_mut().unwrap();
    commands.retain(|c| c["name"] != "pin");
    for c in commands.iter_mut() {
        match c["name"].as_str().unwrap() {
            "agent" => c["verbs"].as_array_mut().unwrap().push("frobnicate".into()),
            "machine" => c["verbs"].as_array_mut().unwrap().retain(|v| v != "rename"),
            "unpin" => c["channel"] = false.into(),
            "spawn" => c["app"] = true.into(),
            _ => {}
        }
    }
    commands.push(serde_json::json!({"name": "dance", "usage": "/dance", "summary": "", "verbs": []}));
    let local = t["local"].as_array_mut().unwrap();
    local.retain(|l| l != "secrets run");
    local.push("teleport".into());
    let mut problems = mismatches(&clap, &t);
    problems.sort();
    assert_eq!(
        problems,
        [
            "/agent frobnicate has no `pointman agent frobnicate`",
            "/dance has no `pointman dance`",
            "`pointman machine rename` has no /machine rename, and isn't local",
            "`pointman pin` has no slash command, and isn't local",
            "`pointman secrets run` has no /secrets run, and isn't local",
            "`pointman spawn` is there, but /spawn runs only in the apps",
            "`pointman unpin` takes --channel, but /unpin doesn't run in one",
            "`teleport` is local, but pointman has no such command",
        ]
    );
    // grant and revoke are gone from both (thread 7431 [13773]); token is the apps' alone ([13870]), and so is pair
    // but on a board `up` made, where core is this machine (MB-1012)
    for gone in ["grant", "revoke", "token", "member add", "member remove"] {
        assert!(!clap.contains_key(gone), "{gone}");
    }
}
