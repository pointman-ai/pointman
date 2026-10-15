//! `pointman core …` (MB-379: no Python on nodes): the core commands people run from their own machine, with
//! cli.py's arguments, help and printed lines. `ext list` reads the workspace's catalogue with this machine's
//! token; `ext remove` acts as you, approved on your device. Core's own (serve, backup, db, storage,
//! setup-local, token, and `pointman launchd`) run where core is, so here they only say so: a token, or a
//! pairing, is never made from a machine (thread 10562 [11225], [11241]).

use anyhow::{anyhow, bail, Result};
use clap::{Args, Subcommand};
use serde_json::Value;

use super::api::{self, Card, Core};

#[derive(Args)]
#[command(after_help = "Core's own (serve, backup, db, storage, setup-local, token) and `pointman launchd` run \
                        where core is: on its server, or `uv run pointman …` in a checkout.")]
pub struct CoreArgs {
    #[command(subcommand)]
    cmd: CoreCmd,
}

#[derive(Subcommand)]
enum CoreCmd {
    #[command(about = "the workspace's catalogue of extensions: list, or remove one from its own repo \
                       (`pointman add owner/repo` brings one in)")]
    Ext(ExtArgs),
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
const WHERE_CORE_IS: [&str; 6] = ["serve", "backup", "db", "storage", "setup-local", "token"];

/// The one error for a command of core's own (`core serve`, `launchd`, …).
pub fn where_core_is(cmd: &str) -> anyhow::Error {
    anyhow!("`pointman {cmd}` runs where core is: on its server, or as `uv run pointman {cmd} …` in a checkout")
}

pub fn run(a: CoreArgs) -> Result<()> {
    match a.cmd {
        CoreCmd::Ext(ExtArgs { cmd: ExtCmd::List }) => {
            println!("{}", ext_list(&super::board()?.core(None)?)?);
            Ok(())
        }
        CoreCmd::Ext(ExtArgs { cmd: ExtCmd::Remove { id } }) => {
            let card = Card::new(format!("Take {id} out of the workspace's catalogue"), 1)
                .route("DELETE", "/v1/workspaces/{ws}/extensions/{ext}");
            println!("{}", ext_remove(&super::board()?.as_person(card)?, &id)?);
            Ok(())
        }
        CoreCmd::Other(args) => {
            let verb = args.first().map(String::as_str).unwrap_or("");
            if WHERE_CORE_IS.contains(&verb) {
                return Err(where_core_is(&format!("core {verb}")));
            }
            bail!("no command `core {verb}`: pointman core --help lists them")
        }
    }
}

// ---------------------------------------------------------------- the catalogue

/// `core ext list` (MB-37), as cli.py's `core_ext` says it, with this machine's token.
fn ext_list(core: &Core) -> Result<String> {
    let ws = api::workspace(core)?;
    let got = call(core, "GET", &format!("/v1/workspaces/{ws}/extensions"), None)?;
    let rows = ext_lines(got.as_array().map(Vec::as_slice).unwrap_or(&[]));
    Ok(if rows.is_empty() { "  nothing yet".into() } else { rows.join("\n") })
}

/// `core ext remove <id>`, as you.
fn ext_remove(core: &Core, id: &str) -> Result<String> {
    let ws = api::workspace(core)?;
    let got = call(core, "DELETE", &format!("/v1/workspaces/{ws}/extensions/{}", api::part(id)), None)?;
    Ok(format!(
        "{} is out of the catalogue ({} version(s)); machines keep what they have",
        s(&got["removed"]),
        got["versions"]
    ))
}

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
                nodes.iter().map(|n| n["machine"].as_str().filter(|m| !m.is_empty()).unwrap_or("?")).collect();
            let on = if on.is_empty() { String::new() } else { format!("  on {}", on.join(", ")) };
            format!("  {:<14} {:<10} {from}{on}", s(&e["id"]), s(&e["version"]))
        })
        .collect()
}

// ---------------------------------------------------------------- core, as RemoteAdmin

/// One call; what core said went wrong as `server: …`.
fn call(core: &Core, method: &str, path: &str, body: Option<&Value>) -> Result<Value> {
    let (status, out) = core.request(method, path, body, &[])?;
    if status >= 400 {
        bail!("server: {}", s(&out["message"]));
    }
    Ok(out)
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
             "nodes": [{"machine": "mac-m4"}, {"machine": null}]},
            {"id": "github", "version": "1.0.0", "source": null, "nodes": []}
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
