//! `pointman config show | get | set | unset | edit` (MB-366, epic MB-364; James, thread 4841 [5626]): your
//! app settings, which core keeps and every app follows, and `~/.config/pointman/app.toml`, the copy kept
//! in step (appconfig.rs). Like Ghostty's: `show --defaults` lists every key with its default and what it
//! does, `set` checks the key and value, and an unknown key is an error.

use std::process::Command;

use anyhow::{anyhow, bail, Result};
use clap::{Args, Subcommand};
use serde_json::{json, Map, Value};

use super::api::Core;
use crate::appconfig::{self, Key, Put, Store, SCOPE};
use crate::config;

#[derive(Args)]
#[command(after_help = "Settings are dotted keys: app.panes.terminal.on_exit. Your app settings follow you to every \
                        device; ~/.config/pointman/app.toml is a copy you can edit.")]
pub struct ConfigArgs {
    #[command(subcommand)]
    pub cmd: Option<ConfigCmd>,
    /// An app token of yours (default $POINTMAN_TOKEN; else this machine's own, as the person who approved it)
    #[arg(long, global = true)]
    pub token: Option<String>,
}

#[derive(Subcommand)]
pub enum ConfigCmd {
    /// Every setting and its value (the default); --defaults: what each does and its default
    Show {
        /// Every key with what it does, the values it takes and its default
        #[arg(long)]
        defaults: bool,
        /// As core has it, in JSON
        #[arg(long, conflicts_with = "defaults")]
        json: bool,
    },
    /// One setting's value
    Get { key: String },
    /// Set one: the key and its value are checked
    Set { key: String, value: String },
    /// Put one back to its default
    Unset { key: String },
    /// Open app.toml in $VISUAL or $EDITOR, and send what you change when you close it
    Edit,
}

/// Core's settings for you: `/v1/me/config` with an app token of yours, else `/v1/node/config` with this
/// machine's own token, as the person who approved its key (the same person the node keeps app.toml for).
struct Me {
    core: Core,
    path: &'static str,
}

impl Store for Me {
    fn schema(&self) -> Result<Value, String> {
        self.core.get("/v1/config/schema").map_err(|e| format!("{e:#}"))
    }

    fn get(&self) -> Result<Value, String> {
        self.core.get(self.path).map_err(|e| format!("{e:#}"))
    }

    fn put(&self, version: i64, values: &Map<String, Value>) -> Result<Put, String> {
        let body = json!({"version": version, "values": values});
        let (status, v) = self.core.request("PUT", self.path, Some(&body), &[]).map_err(|e| format!("{e:#}"))?;
        match status {
            200..=299 => Ok(Put::Done(if v.is_null() { self.get()? } else { v })),
            409 => {
                let current = v.get("current").filter(|c| c.is_object()).cloned();
                Ok(Put::Stale(match current {
                    Some(c) => c,
                    None => self.get()?,
                }))
            }
            _ => Err(v["message"].as_str().map(str::to_string).unwrap_or_else(|| format!("core answered {status}"))),
        }
    }
}

/// An app token given (`--token`, `$POINTMAN_TOKEN`) is yours; with none, this machine's own (agent.toml's
/// `token`). agent.toml's projects_token reaches only the project files, so it isn't used.
fn connect(token: Option<&str>) -> Result<Me> {
    let board = super::board()?;
    let given = token
        .map(str::to_string)
        .filter(|t| !t.is_empty())
        .or_else(|| config::env("TOKEN").map(|v| v.to_string_lossy().into_owned()).filter(|t| !t.is_empty()));
    Ok(match given {
        Some(t) => Me { core: Core::new(&board.server, &t)?, path: "/v1/me/config" },
        None => Me { core: board.core(None)?, path: "/v1/node/config" },
    })
}

fn state_dir() -> std::path::PathBuf {
    config::default_socket().parent().map(std::path::PathBuf::from).unwrap_or_else(config::home)
}

/// Brings app.toml in step: with `send`, what you changed in it goes to core first.
fn sync(me: &Me, send: bool) -> Result<(Value, Value)> {
    let file = appconfig::app_file();
    let (schema, cfg, did) =
        appconfig::sync(me, &file, &appconfig::synced_file(&state_dir()), send).map_err(anyhow::Error::msg)?;
    for (k, v) in &did.sent {
        let shown = if v.is_null() { "back to its default".to_string() } else { appconfig::toml_value(v) };
        eprintln!("sent from {}: {k} = {shown}", file.display());
    }
    if did.kept {
        eprintln!("{} has changes not sent yet: `pointman config edit` sends them", file.display());
    }
    Ok((schema, cfg))
}

pub fn run(a: ConfigArgs) -> Result<()> {
    let me = connect(a.token.as_deref())?;
    match a.cmd.unwrap_or(ConfigCmd::Show { defaults: false, json: false }) {
        ConfigCmd::Show { defaults: true, .. } => {
            let schema = me.schema().map_err(anyhow::Error::msg)?;
            print!("{}", describe(&appconfig::keys(&schema, None)));
        }
        ConfigCmd::Show { json: true, .. } => {
            let (_, cfg) = sync(&me, false)?;
            println!("{}", serde_json::to_string_pretty(&cfg)?);
        }
        ConfigCmd::Show { .. } => {
            let (schema, cfg) = sync(&me, false)?;
            print!("{}", values(&appconfig::keys(&schema, Some(SCOPE)), &cfg));
        }
        ConfigCmd::Get { key } => {
            let (schema, cfg) = sync(&me, false)?;
            let all = appconfig::keys(&schema, None);
            let k = appconfig::find(&all, &key).map_err(anyhow::Error::msg)?;
            println!("{}", plain(&cfg["values"][&k.key]));
        }
        ConfigCmd::Set { key, value } => change(&me, &key, Some(&value))?,
        ConfigCmd::Unset { key } => change(&me, &key, None)?,
        ConfigCmd::Edit => edit(&me)?,
    }
    Ok(())
}

/// `set` or `unset`: anything waiting in app.toml goes first, then this key; app.toml follows.
fn change(me: &Me, key: &str, value: Option<&str>) -> Result<()> {
    let (schema, cfg) = sync(me, true)?;
    let all = appconfig::keys(&schema, None);
    let k = appconfig::find(&all, key).map_err(anyhow::Error::msg)?;
    let v = match value {
        Some(t) => appconfig::coerce(k, t).map_err(anyhow::Error::msg)?,
        None => Value::Null,
    };
    let cfg = appconfig::put(me, &cfg, &Map::from_iter([(k.key.clone(), v)])).map_err(anyhow::Error::msg)?;
    sync(me, false)?;
    let now = &cfg["values"][&k.key];
    match value {
        Some(_) => println!("{} = {}", k.key, appconfig::toml_value(now)),
        None => println!("{} = {} (the default)", k.key, appconfig::toml_value(now)),
    }
    Ok(())
}

/// `edit`: app.toml in step, then your editor, then what you changed goes to core.
fn edit(me: &Me) -> Result<()> {
    sync(me, true)?;
    let file = appconfig::app_file();
    let editor = ["VISUAL", "EDITOR"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.trim().is_empty()))
        .unwrap_or_else(|| "vi".into());
    // the editor as the shell would run it ("code --wait" included), the file its last argument
    let status = Command::new("/bin/sh")
        .arg("-c")
        .arg(format!("{editor} \"$1\""))
        .arg("sh")
        .arg(&file)
        .status()
        .map_err(|e| anyhow!("running {editor}: {e}"))?;
    if !status.success() {
        bail!("{editor} exited with {status}: nothing sent (your changes, if any, stay in {})", file.display());
    }
    match sync(me, true) {
        Ok(_) => Ok(()),
        Err(e) => bail!(
            "{e:#}\nNothing was sent; {} is as you saved it. `pointman config edit` again to fix it.",
            file.display()
        ),
    }
}

/// `show`: each key and its value, those left at their default saying so.
fn values(keys: &[Key], cfg: &Value) -> String {
    let set: Vec<&str> =
        cfg["set"].as_array().map(Vec::as_slice).unwrap_or_default().iter().filter_map(Value::as_str).collect();
    keys.iter()
        .map(|k| {
            let line = format!("{} = {}", k.key, appconfig::toml_value(&cfg["values"][&k.key]));
            if set.contains(&k.key.as_str()) {
                format!("{line}\n")
            } else {
                format!("{line}  (default)\n")
            }
        })
        .collect()
}

/// `show --defaults`: every key, Ghostty-style: what it does, what it takes, and its default.
fn describe(keys: &[Key]) -> String {
    let mut out = String::new();
    for k in keys {
        for line in k.doc.lines().filter(|l| !l.trim().is_empty()) {
            out.push_str(&format!("# {}\n", line.trim()));
        }
        if !k.values.is_empty() {
            out.push_str(&format!("# {}\n", k.values.join(" | ")));
        } else {
            out.push_str(&format!("# a {}\n", k.kind));
        }
        out.push_str(&format!("{} = {}\n\n", k.key, appconfig::toml_value(&k.default)));
    }
    out
}

/// A value as a script wants it: a string bare, anything else as JSON.
fn plain(v: &Value) -> String {
    v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_values_and_defaults() {
        let all = appconfig::keys(&appconfig::tests::schema(), Some(SCOPE));
        let cfg = json!({"version": 2, "values": {"app.panes.terminal.on_exit": "close", "app.panes.agents": true,
                                                  "app.panes.blocked": ["scene"]},
                         "set": ["app.panes.terminal.on_exit", "app.panes.blocked"]});
        assert_eq!(
            values(&all, &cfg),
            "app.panes.agents = true  (default)\napp.panes.blocked = [\"scene\"]\napp.panes.terminal.on_exit = \"close\"\n"
        );
        let every = describe(&appconfig::keys(&appconfig::tests::schema(), None));
        assert!(every.contains("# close | retry\napp.panes.terminal.on_exit = \"retry\"\n"), "{every}");
        assert!(every.contains("# a bool\napp.panes.agents = true\n"), "{every}");
        assert_eq!(plain(&json!("close")), "close");
        assert_eq!(plain(&json!(false)), "false");
    }
}
