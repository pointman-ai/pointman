//! `pointman permissions add | remove` (MB-335, docs/dev/permissions.md; James, thread 4841 [5113]): Claude Code
//! permission rules in this machine's `~/.claude/settings.json`. `add` posts a card for a person to approve, then
//! waits until the rule is in: their app signs the approval and the node adds it (permissions.rs), and nothing adds
//! a rule without a signature. `remove` edits the file here, only taking rules out of the lists that allow. Both name
//! their list first (James, [5142]): allow, ask, deny, autoMode.allow or autoMode.environment. Asking without
//! waiting, and reading a machine's lists, are `pointman permissions create` and `pointman permission-rules list`,
//! the commands from the .proto files (typed.rs).

use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use clap::{Args, Subcommand};
use serde_json::{json, Value};

use super::api::{self, Core};
use super::slash::thread_ref;
use super::typed;
use crate::config;
use crate::permissions::{self, FILE};

#[derive(Args)]
#[command(after_help = "Adding a rule needs a person's approval, signed in the app by one of their devices that's in \
                        (`pointman devices list`): there's no other way in. Agents can ask over MCP too: \
                        create_permission(rule, why, thread, list=…).")]
pub struct PermissionsArgs {
    #[command(subcommand)]
    pub cmd: PermissionsCmd,
}

#[derive(Subcommand)]
pub enum PermissionsCmd {
    /// Ask for a rule (a card in the thread for a person to approve), then wait until this machine has added it (or
    /// it's declined)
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
    /// Ask as this agent (its token from ~/.config/pointman/agents/<handle>.token)
    #[arg(long = "as", value_name = "HANDLE")]
    pub as_agent: Option<String>,
    /// A person's or agent's token (default $POINTMAN_TOKEN)
    #[arg(long)]
    pub token: Option<String>,
}

pub fn run(a: PermissionsArgs) -> Result<()> {
    match a.cmd {
        PermissionsCmd::Add { ask, wait } => add(&ask, Duration::from_secs(wait)),
        PermissionsCmd::Remove { list, rule, thread } => remove(&rule, &list, thread.as_deref()),
    }
}

/// Core as whoever asks: --token, $POINTMAN_TOKEN, or --as's agent (agent.toml's projects_token reaches only the
/// project files since the switch, TYPES-24).
fn asker(a: &AskArgs) -> Result<Core> {
    let board = super::board()?;
    let as_agent = a.as_agent.as_deref();
    let token = a
        .token
        .as_deref()
        .map(str::to_string)
        .filter(|t| !t.is_empty())
        .or_else(|| config::env("TOKEN").map(|v| v.to_string_lossy().into_owned()).filter(|t| !t.is_empty()))
        .or_else(|| {
            as_agent.and_then(|h| crate::wakes::Board::default_sources().find(h.trim_start_matches('@'), &[]).0)
        });
    let Some(token) = token else {
        bail!("pointman permissions needs a person's or agent's token: --token, $POINTMAN_TOKEN or --as HANDLE")
    };
    Core::new(&board.server, &token)
}

fn request(a: &AskArgs) -> Result<(Core, Value, Value)> {
    let rule = permissions::clean_rule(&a.rule).map_err(anyhow::Error::msg)?;
    if a.why.trim().is_empty() {
        bail!("--why: what it's for, in a line");
    }
    let core = asker(a)?;
    let ws = json!({"id": api::workspace(&core)?});
    let machine = super::board()?.name;
    let req = json!({"workspace": ws, "rule": rule, "list": list_value(&a.list), "why": a.why.trim(),
                     "thread": {"id": thread_ref(&a.thread)?}, "machine": {"name": machine}});
    let made = typed::call(&core, "PermissionService.CreatePermission", req)?;
    Ok((core, ws, made["permission"].clone()))
}

/// A list's full name (permissions.allow) as PermissionList's value.
fn list_value(list: &str) -> &'static str {
    match list {
        "permissions.ask" => "PERMISSION_LIST_ASK",
        "permissions.deny" => "PERMISSION_LIST_DENY",
        "autoMode.allow" => "PERMISSION_LIST_AUTO_MODE_ALLOW",
        "autoMode.environment" => "PERMISSION_LIST_AUTO_MODE_ENVIRONMENT",
        _ => "PERMISSION_LIST_ALLOW",
    }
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
        let got = typed::call(
            &core,
            "PermissionService.GetPermission",
            json!({"workspace": ws, "permission": {"id": id}}),
        )?;
        let p = &got["permission"];
        let said = p["result"].as_str().unwrap_or_default();
        match p["state"].as_str().unwrap_or_default() {
            "STATE_ADDED" => {
                println!("{}", if said.is_empty() { "Added." } else { said });
                return Ok(());
            }
            "STATE_DECLINED" => bail!("declined{}", decided_by(&got).map(|h| format!(" by @{h}")).unwrap_or_default()),
            "STATE_FAILED" => bail!("the node didn't add it: {said}"),
            _ => {}
        }
        if Instant::now() >= until {
            bail!("not approved within {} s: {id} stays open, and it's added whenever it is", wait.as_secs());
        }
        std::thread::sleep(Duration::from_secs(3));
    }
}

/// Who decided a request (GetPermission's answer), by handle: its reference's name (TYPES-20), else its `linked`
/// member's.
fn decided_by(got: &Value) -> Option<&str> {
    let by = &got["permission"]["decidedBy"];
    if let Some(name) = by["name"].as_str().filter(|n| !n.is_empty()) {
        return Some(name);
    }
    let members = got["linked"]["members"].as_array()?;
    members.iter().find(|m| by["id"].is_string() && m["id"] == by["id"])?["handle"].as_str()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_and_deciders_as_core_has_them() {
        let lists = permissions::LISTS.map(list_value);
        assert_eq!(
            lists,
            [
                "PERMISSION_LIST_ALLOW",
                "PERMISSION_LIST_ASK",
                "PERMISSION_LIST_DENY",
                "PERMISSION_LIST_AUTO_MODE_ALLOW",
                "PERMISSION_LIST_AUTO_MODE_ENVIRONMENT"
            ]
        );
        let got = serde_json::json!({"permission": {"state": "STATE_DECLINED", "decidedBy": {"id": "mem_1"}},
                                     "linked": {"members": [{"id": "mem_1", "handle": "james"}]}});
        assert_eq!(decided_by(&got), Some("james"));
        assert_eq!(decided_by(&serde_json::json!({"permission": {}, "linked": {"members": []}})), None);
    }

    #[test]
    fn threads_as_typed() {
        assert_eq!(thread_ref("4841").unwrap(), "thr_4841");
        assert_eq!(thread_ref("thr_4841").unwrap(), "thr_4841");
        assert_eq!(thread_ref("[4841]").unwrap(), "thr_4841");
        assert!(thread_ref("general").is_err());
    }
}
