//! `pointman core …` (MB-379: no Python on nodes): the core commands people run from their own machine, with
//! cli.py's arguments, help and printed lines. `ext list` reads the workspace's catalogue with this machine's
//! token; `ext remove` acts as you, approved on your device. Core's own (serve, backup, storage, token)
//! run where core is, so here they only say so: a token, or a pairing, is never made from a machine (thread
//! 10562 [11225], [11241]). A board on this machine is `pointman up`'s (`setup-local` and `launchd` were).

use anyhow::{anyhow, bail, Result};
use clap::{Args, Subcommand};
use serde_json::{json, Value};

use super::api::{self, Card, Core};
use super::mcp_servers::text;

#[derive(Args)]
#[command(after_help = "Core's own (serve, backup, storage, token) run where core is: on its server, or \
                        `uv run pointman …` in a checkout. A board on this machine: `pointman up`.")]
pub struct CoreArgs {
    #[command(subcommand)]
    cmd: CoreCmd,
}

#[derive(Subcommand)]
enum CoreCmd {
    #[command(about = "the workspace's catalogue of extensions: list, or remove one from its own repo \
                       (`pointman add owner/repo` brings one in)")]
    Ext(ExtArgs),
    #[command(about = "this machine's local board, in the foreground (`pointman up`'s service runs it); --once: \
                       start it to make what a first start makes, then stop")]
    Run {
        #[arg(long)]
        once: bool,
    },
    #[command(external_subcommand)]
    Other(Vec<String>),
}

#[derive(Args)]
pub struct ExtArgs {
    #[command(subcommand)]
    cmd: ExtCmd,
}

#[derive(Subcommand)]
enum ExtCmd {
    #[command(about = "what the workspace's machines can install, where each comes from, who runs it")]
    List,
    #[command(about = "take one from its own repo out of the catalogue")]
    Remove { id: String },
}

/// Core's own commands, which need its data: they run on its server (or in a checkout), never here. `token`
/// makes a lasting way to act as someone, so it's only ever made there.
const WHERE_CORE_IS: [&str; 5] = ["serve", "backup", "storage", "token", "move"];

/// What `pointman core setup-local` and `pointman launchd` did is `pointman up`'s now (MB-1011).
pub fn now_up(cmd: &str) -> anyhow::Error {
    anyhow!("`pointman {cmd}` is gone: `pointman up` sets up a board on this machine and keeps it running")
}

/// The one error for a command of core's own (`core serve`, `pair`, …).
pub fn where_core_is(cmd: &str) -> anyhow::Error {
    anyhow!("`pointman {cmd}` runs where core is: on its server, or as `uv run pointman {cmd} …` in a checkout")
}

pub fn run(a: CoreArgs) -> Result<()> {
    match a.cmd {
        #[cfg(unix)]
        CoreCmd::Run { once } => super::up::core_run(&super::setup::Places::here(), once),
        #[cfg(not(unix))]
        CoreCmd::Run { .. } => bail!("{}", crate::compat::not_yet("a local board")),
        CoreCmd::Ext(ExtArgs { cmd: ExtCmd::List }) => {
            println!("{}", ext_list(&super::board()?.core(None)?)?);
            Ok(())
        }
        CoreCmd::Ext(ExtArgs { cmd: ExtCmd::Remove { id } }) => {
            let card = Card::new(format!("Take {id} out of the workspace's catalogue"), 1)
                .route("DELETE", "/v1/workspaces/{ws}/extensions/{extension}");
            println!("{}", ext_remove(&super::board()?.as_person(card)?, &id)?);
            Ok(())
        }
        CoreCmd::Other(args) => {
            let verb = args.first().map(String::as_str).unwrap_or("");
            if verb == "setup-local" {
                return Err(now_up("core setup-local"));
            }
            if WHERE_CORE_IS.contains(&verb) {
                return Err(where_core_is(&format!("core {verb}")));
            }
            bail!("no command `core {verb}`: pointman core --help lists them")
        }
    }
}

// ---------------------------------------------------------------- the catalogue

/// `core ext list` (MB-37), as cli.py's `core_ext` says it, with this machine's token: the workspace's extensions
/// (ListExtensions), every kind.
fn ext_list(core: &Core) -> Result<String> {
    let ws = api::workspace(core)?;
    let rows = ext_lines(&super::mcp_servers::catalogue(core, &ws)?.extensions);
    Ok(if rows.is_empty() { "  nothing yet".into() } else { rows.join("\n") })
}

/// `core ext remove <id>` (DeleteExtension), as you; what core said went wrong as `server: …`.
fn ext_remove(core: &Core, id: &str) -> Result<String> {
    let ws = api::workspace(core)?;
    let req = json!({"workspace": {"id": ws}, "extension": {"id": id}});
    let got = super::typed::call(core, "ExtensionService.DeleteExtension", req)?;
    Ok(format!(
        "{id} is out of the catalogue ({} version(s)); machines keep what they have",
        got["versions"].as_i64().unwrap_or(0)
    ))
}

/// Each extension, where it's from (its repo and tag, or core) and the machines that have it.
fn ext_lines(items: &[Value]) -> Vec<String> {
    items
        .iter()
        .map(|e| {
            let src = &e["source"];
            let from = if src.is_object() {
                let commit: String = s(&src["commit"]).chars().take(7).collect();
                format!("{} {} ({commit})", s(&src["repo"]), s(&src["tag"]))
            } else {
                "core".into()
            };
            let nodes = e["nodes"].as_array().map(Vec::as_slice).unwrap_or(&[]);
            let on: Vec<&str> =
                nodes.iter().map(|n| Some(text(&n["machine"])).filter(|m| !m.is_empty()).unwrap_or("?")).collect();
            let on = if on.is_empty() { String::new() } else { format!("  on {}", on.join(", ")) };
            format!("  {:<14} {:<10} {from}{on}", text(&e["id"]), s(&e["version"]))
        })
        .collect()
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_catalogue_as_cli_py_printed_it() {
        let items = json!([
            {"id": "rota", "version": "0.9.1",
             "source": {"repo": "pointman-ai/mb-rota", "tag": "v0.9.1", "commit": "0123456789abcdef"},
             "nodes": [{"node": {"id": "node_1"}, "machine": {"name": "mac-m4"}}, {"node": {"id": "node_2"}}]},
            {"id": "github", "version": "1.0.0"}
        ]);
        assert_eq!(
            ext_lines(items.as_array().unwrap()),
            [
                format!("  {:<14} {:<10} pointman-ai/mb-rota v0.9.1 (0123456)  on mac-m4, ?", "rota", "0.9.1"),
                format!("  {:<14} {:<10} core", "github", "1.0.0"),
            ]
        );
    }
}
