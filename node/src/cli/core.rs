//! `pointman core …` (MB-379: no Python on nodes): the core commands people run from their own machine,
//! with cli.py's arguments, help and printed lines. `token create|list|revoke` and `ext list|remove` act
//! as you through core's /v1 (cli.py's `RemoteAdmin`); `token keep|forget` put your token in this Mac's
//! Keychain and take it out (local.py's `save` and `forget`). Core's own (serve, backup, db, storage,
//! setup-local, token device, and `pointman launchd`) run where core is, so here they only say so.

use std::io::{IsTerminal, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{anyhow, bail, Context, Result};
use clap::{Args, Subcommand};
use serde_json::{json, Value};

use super::api::{self, Core};
use crate::config;

#[derive(Args)]
#[command(after_help = "Core's own (serve, backup, db, storage, setup-local, token device) and `pointman launchd` \
                        run where core is: on its server, or `uv run pointman …` in a checkout.")]
pub struct CoreArgs {
    #[command(subcommand)]
    cmd: CoreCmd,
}

#[derive(Subcommand)]
enum CoreCmd {
    #[command(about = "access tokens: create, list, revoke, device (where core's data is); keep, forget (your \
                       token in this Mac's Keychain)")]
    Token(TokenArgs),
    #[command(about = "the workspace's catalogue of extensions: list, or remove one from its own repo \
                       (`pointman add owner/repo` brings one in)")]
    Ext(ExtArgs),
    #[command(external_subcommand)]
    Other(Vec<String>),
}

#[derive(Args)]
pub struct TokenArgs {
    #[arg(value_parser = ["create", "list", "revoke", "keep", "forget", "device"],
          help = "keep: your token into this Mac's Keychain, behind a prompt (moves agent.toml's admin_token); \
                  forget: out of it; device: mark a person's app token (its name, or app_<id> when names \
                  repeat) as a device's, for terminals; only where core's data is")]
    action: String,
    #[arg(default_value = "iphone")]
    name: String,
    #[arg(long, value_parser = ["member", "reader", "projects", "daemon", "admin", "viewer", "agent"],
          default_value = "member",
          help = "reader: a member's token that only reads (GET and HEAD); projects: one that only reads and \
                  applies the workspace and project files")]
    role: String,
    #[arg(long, help = "whose token it is (a handle; default: you, or the Mac for daemon tokens)")]
    member: Option<String>,
    #[arg(long, help = "server URL, to print a pairing QR code for viewer tokens")]
    url: Option<String>,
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

/// Core's own commands, which need its data: they run on its server (or in a checkout), never here.
const WHERE_CORE_IS: [&str; 5] = ["serve", "backup", "db", "storage", "setup-local"];

/// The one error for a command of core's own (`core serve`, `launchd`, …).
pub fn where_core_is(cmd: &str) -> anyhow::Error {
    anyhow!("`pointman {cmd}` runs where core is: on its server, or as `uv run pointman {cmd} …` in a checkout")
}

pub fn run(a: CoreArgs) -> Result<()> {
    match a.cmd {
        CoreCmd::Token(t) => token(t),
        CoreCmd::Ext(e) => {
            let core = super::board()?.as_person()?;
            println!("{}", ext(&core, e.cmd)?);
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

// ---------------------------------------------------------------- tokens

fn token(a: TokenArgs) -> Result<()> {
    match a.action.as_str() {
        "keep" => return keep(&config::default_config_path()),
        "forget" => return forget(&config::default_config_path()),
        // a token that could make itself a device would let anything holding a person's token open
        // terminals (pairing.py; security review 2026-10-07, B2): never over the API
        "device" => return Err(where_core_is("core token device")),
        _ => {}
    }
    let core = super::board()?.as_person()?;
    match a.action.as_str() {
        "create" => {
            let out = call(
                &core,
                "POST",
                "/v1/admin/tokens",
                Some(&json!({"name": a.name, "role": a.role, "member": a.member})),
            )?;
            let token = out["token"].as_str().unwrap_or("");
            println!("token {} ({}):\n  {token}", py_repr(&a.name), a.role);
            if let (true, Some(url)) = (matches!(a.role.as_str(), "viewer" | "member"), &a.url) {
                let link = super::board::pairing_link(url, token, Some(&a.name));
                println!("\npairing link:\n  {link}\n");
                print!("{}", super::board::qr_text(&link)?);
            }
        }
        "list" => {
            let rows = call(&core, "GET", "/v1/admin/tokens", None)?;
            for r in rows.as_array().map(Vec::as_slice).unwrap_or(&[]) {
                println!("{}", token_line(r, &local_time));
            }
        }
        _ => {
            let out = call(&core, "DELETE", &format!("/v1/admin/tokens/{}", api::part(&a.name)), None)?;
            println!("revoked {} token(s) named {}", out["revoked"], py_repr(&a.name));
        }
    }
    Ok(())
}

/// One of `token list`'s lines; `when` turns seconds since 1970 into the local time shown.
fn token_line(r: &Value, when: &dyn Fn(i64) -> String) -> String {
    let used = r["last_used"].as_f64().filter(|t| *t != 0.0).map(|t| when(t as i64)).unwrap_or("never".into());
    let handle = r["handle"].as_str().filter(|h| !h.is_empty()).unwrap_or("?");
    format!("{:<20} @{handle:<14} {:<8} last used {used}", s(&r["name"]), s(&r["role"]))
}

/// Seconds since 1970 as this machine's local `YYYY-MM-DD HH:MM`.
fn local_time(t: i64) -> String {
    let t = t as libc::time_t;
    // SAFETY: localtime_r writes only into `tm`, which lives for the call
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        return "?".into();
    }
    format!("{}-{:02}-{:02} {:02}:{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min)
}

/// A name as Python's `{name!r}` prints it.
fn py_repr(v: &str) -> String {
    let v = v.replace('\\', "\\\\");
    if v.contains('\'') && !v.contains('"') {
        format!("\"{v}\"")
    } else {
        format!("'{}'", v.replace('\'', "\\'"))
    }
}

// ---------------------------------------------------------------- the catalogue

/// `core ext list | remove <id>` (MB-37), as cli.py's `core_ext` says it.
fn ext(core: &Core, cmd: ExtCmd) -> Result<String> {
    let ws = workspace(core)?;
    if let ExtCmd::Remove { id } = cmd {
        let got = call(core, "DELETE", &format!("/v1/workspaces/{ws}/extensions/{}", api::part(&id)), None)?;
        return Ok(format!(
            "{} is out of the catalogue ({} version(s)); machines keep what they have",
            s(&got["removed"]),
            got["versions"]
        ));
    }
    let got = call(core, "GET", &format!("/v1/workspaces/{ws}/extensions"), None)?;
    let rows = ext_lines(got.as_array().map(Vec::as_slice).unwrap_or(&[]));
    Ok(if rows.is_empty() { "  nothing yet".into() } else { rows.join("\n") })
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

/// The workspace these act on: the token's person's first.
fn workspace(core: &Core) -> Result<String> {
    let me = call(core, "GET", "/v1/me", None)?;
    match me["workspaces"].get(0).and_then(|w| w["id"].as_str()) {
        Some(id) => Ok(id.to_string()),
        None => bail!("server: this token's person isn't in a workspace"),
    }
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

// ---------------------------------------------------------------- the Keychain

/// `core token keep`: your token into this Mac's Keychain, where macOS asks you before anything reads it
/// (MB-270). It moves agent.toml's admin_token, if there is one, else asks for it (or reads a pipe).
fn keep(path: &Path) -> Result<()> {
    keychain_here()?;
    let board = read_board(path)?;
    let token = match &board.admin_token {
        Some(t) => t.clone(),
        None => given_token()?,
    };
    if token.is_empty() {
        bail!("no token given");
    }
    save(&board.server, &token)?;
    if board.admin_token.is_some() {
        let text = std::fs::read_to_string(path)?;
        let kept: String = text.split_inclusive('\n').filter(|l| !admin_token_line(l)).collect();
        std::fs::write(path, kept).with_context(|| format!("writing {}", path.display()))?;
        println!("moved admin_token from {} into the Keychain", path.display());
    } else {
        println!("kept in the Keychain");
    }
    println!("Commands that act as you now ask macOS first: click Allow when it's you, never Always Allow.");
    Ok(())
}

/// `core token forget`: out of the Keychain again.
fn forget(path: &Path) -> Result<()> {
    keychain_here()?;
    let board = read_board(path)?;
    let gone = security(&["delete-generic-password", "-s", super::KEYCHAIN_SERVICE, "-a", &board.server]);
    println!("{}", if gone { "taken out of the Keychain" } else { "there was no token in the Keychain" });
    Ok(())
}

fn keychain_here() -> Result<()> {
    let on_path =
        std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("security").is_file()));
    if !(cfg!(target_os = "macos") && on_path) {
        bail!("the Keychain is on a Mac: elsewhere, commands that act as you ask for the token");
    }
    Ok(())
}

fn read_board(path: &Path) -> Result<super::Board> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("no agent config at {} (run `pointman init`)", path.display()))?;
    super::board_from(&text).with_context(|| format!("reading {}", path.display()))
}

/// `admin_token = …`, as local.py's `\s*admin_token\s*=`.
fn admin_token_line(line: &str) -> bool {
    line.trim_start().strip_prefix("admin_token").is_some_and(|r| r.trim_start().starts_with('='))
}

/// The token typed in the terminal without echo, else one line piped in.
fn given_token() -> Result<String> {
    let stdin = std::io::stdin();
    if stdin.is_terminal() {
        return Ok(super::ask_token("Your Pointman token (it acts as you): ").unwrap_or_default());
    }
    let mut got = String::new();
    stdin.lock().read_to_string(&mut got)?;
    Ok(got.trim().to_string())
}

/// Keep `token` for `server`, replacing one kept before, readable by no app without asking you. The token
/// goes in through `security -i`'s input, never a command's arguments, which other processes can see.
fn save(server: &str, token: &str) -> Result<()> {
    let safe = |v: &str| !v.is_empty() && v.chars().all(|c| c.is_ascii_alphanumeric() || "_-./:".contains(c));
    if !(safe(server) && safe(token)) {
        bail!("a token or server with characters the Keychain step can't take");
    }
    let service = super::KEYCHAIN_SERVICE;
    security(&["delete-generic-password", "-s", service, "-a", server]);
    let mut child = Command::new("security")
        .arg("-i")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("running security")?;
    let line = format!("add-generic-password -s {service} -a {server} -T \"\" -w {token}\n");
    child.stdin.take().context("security's input")?.write_all(line.as_bytes())?;
    let done = child.wait()?.success();
    if !done || !security(&["find-generic-password", "-s", service, "-a", server]) {
        bail!("the Keychain didn't take the token");
    }
    Ok(())
}

/// `security` with these arguments (never a token), quietly: whether it succeeded.
fn security(args: &[&str]) -> bool {
    Command::new("security")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_list_as_cli_py_printed_them() {
        let when = |t: i64| format!("t{t}");
        let r = json!({"name": "iphone", "role": "member", "last_used": 1_791_214_812.5, "handle": "james"});
        assert_eq!(
            token_line(&r, &when),
            format!("{:<20} @{:<14} {:<8} last used t1791214812", "iphone", "james", "member")
        );
        let r = json!({"name": "studio", "role": "daemon", "last_used": null, "handle": null});
        assert_eq!(token_line(&r, &when), format!("{:<20} @{:<14} {:<8} last used never", "studio", "?", "daemon"));
    }

    #[test]
    fn names_as_python_reprs_them() {
        assert_eq!(py_repr("iphone"), "'iphone'");
        assert_eq!(py_repr("james's"), "\"james's\"");
        assert_eq!(py_repr("a'b\"c"), "'a\\'b\"c'");
        assert_eq!(py_repr("a\\b"), "'a\\\\b'");
    }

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

    #[test]
    fn only_admin_token_lines_go() {
        assert!(admin_token_line("admin_token = \"a\"\n"));
        assert!(admin_token_line("  admin_token=\"a\""));
        assert!(!admin_token_line("admin_tokens = 1"));
        assert!(!admin_token_line("# admin_token = \"a\""));
        assert!(!admin_token_line("token = \"t\""));
    }
}
