//! `pointman permissions request | add | remove | list` (MB-335, docs/dev/permissions.md; James, thread 4841
//! [5113]): Claude Code permission rules in this machine's `~/.claude/settings.json`. `request` posts a card
//! for a person to approve; their app signs the approval and the node adds the rule (permissions.rs).
//! `add` is `request`, then waiting until it's in: nothing adds a rule without a signature. `remove` edits
//! the file here, only taking rules out of the lists that allow. `list` shows them, here or (through core)
//! on another machine. Every verb names its list first (James, [5142]): allow, ask, deny, autoMode.allow or
//! autoMode.environment.

use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use clap::{Args, Subcommand};
use serde_json::{json, Value};

use super::api::{self, Core};
use crate::config;
use crate::permissions::{self, FILE, LISTS};

#[derive(Args)]
#[command(after_help = "Adding a rule needs a person's approval, signed in the app by a device this machine trusts \
                        (`pointman allow --device`): there's no other way in. Agents can ask over MCP too: \
                        request_permission(rule, reason, thread_id, list=…).")]
pub struct PermissionsArgs {
    #[command(subcommand)]
    pub cmd: PermissionsCmd,
}

#[derive(Subcommand)]
pub enum PermissionsCmd {
    /// Ask for a rule: a card in the thread for a person to approve. Changes nothing here
    Request(AskArgs),
    /// Ask for a rule, then wait until this machine has added it (or it's declined)
    Add {
        #[command(flatten)]
        ask: AskArgs,
        /// How long to wait for the approval, in seconds
        #[arg(long, default_value_t = 600)]
        wait: u64,
    },
    /// Take a rule out of a list that allows (allow, autoMode.allow, autoMode.environment)
    Remove {
        /// Which list: allow, autoMode.allow or autoMode.environment (out of ask or deny would loosen things)
        #[arg(value_parser = list_name)]
        list: String,
        rule: String,
        /// Say so in this thread (its number)
        #[arg(long)]
        thread: Option<String>,
    },
    /// The rules in ~/.claude/settings.json, by list: this machine's, or another's through core
    List {
        /// Another machine (through core; its node answers)
        #[arg(long)]
        machine: Option<String>,
        /// A person's or agent's token, for --machine (default $POINTMAN_TOKEN, else agent.toml's projects_token)
        #[arg(long)]
        token: Option<String>,
    },
}

/// A list as typed (allow, ask, deny, autoMode.allow, autoMode.environment), as its full name.
fn list_name(s: &str) -> Result<String, String> {
    permissions::full_list(s).map(str::to_string)
}

#[derive(Args)]
pub struct AskArgs {
    /// Which list it goes in: allow, ask, deny, autoMode.allow or autoMode.environment
    #[arg(value_parser = list_name)]
    pub list: String,
    /// The rule, as Claude Code writes it: Edit(//**/a.swift), Bash(gh pr merge:*), or an autoMode sentence
    pub rule: String,
    /// What it's for, in a line (shown on the card)
    #[arg(long)]
    pub why: String,
    /// The thread the card goes in (its number)
    #[arg(long)]
    pub thread: String,
    /// Ask as this agent (its token from ~/.config/message-board/agents/<handle>.token)
    #[arg(long = "as", value_name = "HANDLE")]
    pub as_agent: Option<String>,
    /// A person's or agent's token (default $POINTMAN_TOKEN, else agent.toml's projects_token)
    #[arg(long)]
    pub token: Option<String>,
}

pub fn run(a: PermissionsArgs) -> Result<()> {
    match a.cmd {
        PermissionsCmd::Request(ask) => {
            let (core, ws, made) = request(&ask)?;
            drop(core);
            println!(
                "Asked for `{}` in {} on {} ({}, {ws}). It's added when a person approves it in the app.",
                made["rule"].as_str().unwrap_or(&ask.rule),
                made["list"].as_str().unwrap_or(&ask.list),
                made["machine"].as_str().unwrap_or("this machine"),
                made["id"].as_str().unwrap_or("?"),
            );
            Ok(())
        }
        PermissionsCmd::Add { ask, wait } => add(&ask, Duration::from_secs(wait)),
        PermissionsCmd::Remove { list, rule, thread } => remove(&rule, &list, thread.as_deref()),
        PermissionsCmd::List { machine: None, .. } => list(),
        PermissionsCmd::List { machine: Some(m), token } => list_on(&m, token.as_deref()),
    }
}

/// Core as whoever asks: --token, $POINTMAN_TOKEN, --as's agent, else agent.toml's projects_token.
fn asker(a: &AskArgs) -> Result<Core> {
    connect(a.token.as_deref(), a.as_agent.as_deref())
}

fn connect(token: Option<&str>, as_agent: Option<&str>) -> Result<Core> {
    let board = super::board()?;
    let token = token
        .map(str::to_string)
        .filter(|t| !t.is_empty())
        .or_else(|| config::env("TOKEN").map(|v| v.to_string_lossy().into_owned()).filter(|t| !t.is_empty()))
        .or_else(|| {
            as_agent.and_then(|h| crate::wakes::Board::default_sources().find(h.trim_start_matches('@'), &[]).0)
        })
        .or_else(super::board::projects_token);
    let Some(token) = token else {
        bail!(
            "pointman permissions needs a person's or agent's token: --token, $POINTMAN_TOKEN, --as HANDLE or \
             agent.toml's projects_token"
        )
    };
    Core::new(&board.server, &token)
}

/// A thread as /v1 names it (thr_N), from its number as typed (4841, thr_4841, [4841]).
fn thread_ref(t: &str) -> Result<String> {
    let n = t.trim().trim_start_matches("thr_").trim_matches(|c| c == '[' || c == ']');
    n.parse::<u64>().map(|n| format!("thr_{n}")).map_err(|_| anyhow!("--thread: a thread's number, like 4841"))
}

fn request(a: &AskArgs) -> Result<(Core, String, Value)> {
    let rule = permissions::clean_rule(&a.rule).map_err(anyhow::Error::msg)?;
    if a.why.trim().is_empty() {
        bail!("--why: what it's for, in a line");
    }
    let core = asker(a)?;
    let ws = api::workspace(&core)?;
    let machine = super::board()?.name;
    let made = core.post(
        &format!("/v1/workspaces/{ws}/permissions"),
        &json!({"rule": rule, "list": a.list, "why": a.why.trim(), "thread": thread_ref(&a.thread)?, "machine": machine}),
    )?;
    Ok((core, ws, made))
}

fn add(a: &AskArgs, wait: Duration) -> Result<()> {
    let (core, ws, made) = request(a)?;
    let id = made["id"].as_str().ok_or_else(|| anyhow!("core's answer has no request id"))?.to_string();
    println!(
        "Asked for `{}` ({id}): waiting for a person to approve it in the app…",
        made["rule"].as_str().unwrap_or(&a.rule)
    );
    let until = Instant::now() + wait;
    loop {
        let p = core.get(&format!("/v1/workspaces/{ws}/permissions/{id}"))?;
        let said = p["result"].as_str().unwrap_or_default();
        match p["state"].as_str().unwrap_or_default() {
            "added" => {
                println!("{}", if said.is_empty() { "Added." } else { said });
                return Ok(());
            }
            "declined" => {
                bail!("declined{}", p["decided_by"].as_str().map(|h| format!(" by @{h}")).unwrap_or_default())
            }
            "failed" => bail!("the node didn't add it: {said}"),
            _ => {}
        }
        if Instant::now() >= until {
            bail!("not approved within {} s: {id} stays open, and it's added whenever it is", wait.as_secs());
        }
        std::thread::sleep(Duration::from_secs(3));
    }
}

fn remove(rule: &str, list: &str, thread: Option<&str>) -> Result<()> {
    let file = permissions::settings_file();
    let gone = permissions::remove(&file, list, rule).map_err(anyhow::Error::msg)?;
    let rule = rule.trim();
    if !gone {
        println!("`{rule}` isn't in {list} in {FILE}: nothing to remove");
        return Ok(());
    }
    let state = config::default_socket().parent().map(std::path::PathBuf::from).unwrap_or_else(config::home);
    permissions::log(
        &permissions::log_file(&state),
        json!({"op": "permission.remove", "rule": rule, "list": list, "by": std::env::var("USER").unwrap_or_default()}),
    );
    println!("Took `{rule}` out of {list} in {FILE}: from the next run on, it asks again");
    if let Some(t) = thread {
        let board = super::board()?;
        let core = board.core(None)?;
        let n = thread_ref(t)?;
        let root = core.get(&format!("/v1/node/messages/{}", n.trim_start_matches("thr_")))?;
        let channel = root["channel_id"].as_i64().ok_or_else(|| anyhow!("no thread {t}"))?;
        let text = format!("`{rule}` is out of {list} in `{FILE}` on {} (`pointman permissions remove`)", board.name);
        core.post(&format!("/v1/node/channels/{channel}/messages"), &json!({"body": text, "thread_id": root["id"]}))?;
    }
    Ok(())
}

/// Another machine's lists, from its node through core.
fn list_on(machine: &str, token: Option<&str>) -> Result<()> {
    let core = connect(token, None)?;
    let ws = api::workspace(&core)?;
    let got = core.get(&format!("/v1/workspaces/{ws}/machines/{}/permissions", api::part(machine)))?;
    let mut any = false;
    for list in LISTS {
        let rules = got["lists"][list].as_array().map(Vec::as_slice).unwrap_or_default();
        if !rules.is_empty() {
            any = true;
            println!("{list}:");
            for r in rules {
                println!("  {}", r.as_str().map(str::to_string).unwrap_or_else(|| r.to_string()));
            }
        }
    }
    if !any {
        println!("{FILE} on {machine} has no rules");
    }
    Ok(())
}

fn list() -> Result<()> {
    let file = permissions::settings_file();
    let all = permissions::rules(&file).map_err(anyhow::Error::msg)?;
    if all.is_empty() {
        println!("{} has no rules", file.display());
    }
    for (list, rules) in all {
        println!("{list}:");
        for r in rules {
            println!("  {r}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn threads_as_typed() {
        assert_eq!(thread_ref("4841").unwrap(), "thr_4841");
        assert_eq!(thread_ref("thr_4841").unwrap(), "thr_4841");
        assert_eq!(thread_ref("[4841]").unwrap(), "thr_4841");
        assert!(thread_ref("general").is_err());
    }
}
