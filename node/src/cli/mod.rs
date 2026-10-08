//! `pointman`'s commands that act on the board (MB-114; James, thread 2255 [2919]: "Rust, grown from
//! pointman-node"). Each is a thin client of core's /v1 with agent.toml's server and token. A command that
//! isn't here yet goes to the Python `pointman` ([`python`]), so `pointman` answers everything from day one.

pub mod admin;
pub mod api;
pub mod attach; // P9 (MB-346)
pub mod board;
pub mod devices; // James, 4551 [5364]
pub mod extensions;
pub mod health;
pub mod machine;
pub mod member;
pub mod node;
pub mod permissions; // MB-335
pub mod post;
pub mod secrets; // P4
pub mod setup; // P2
pub mod vault;

use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use serde::Deserialize;

use crate::config;

/// What the commands read from agent.toml (config.py's keys): where core is, this machine's token,
/// its name, and the admin token, if it's still kept there (MB-270: the Keychain is better).
pub struct Board {
    pub server: String,
    pub token: String,
    pub name: String,
    pub admin_token: Option<String>,
}

#[derive(Deserialize)]
struct File {
    server: Option<String>,
    token: Option<String>,
    name: Option<String>,
    admin_token: Option<String>,
}

pub fn board() -> Result<Board> {
    let path = config::default_config_path();
    let text = std::fs::read_to_string(&path)
        .with_context(|| format!("no agent config at {} (run `pointman node setup`)", path.display()))?;
    board_from(&text).with_context(|| format!("reading {}", path.display()))
}

fn board_from(text: &str) -> Result<Board> {
    let f: File = toml::from_str(text)?;
    let (Some(server), Some(token)) = (f.server, f.token) else { bail!("it needs `server` and `token`") };
    let name = f.name.filter(|n| !n.trim().is_empty()).or_else(config::short_hostname).unwrap_or_default();
    let admin_token = f.admin_token.filter(|t| !t.trim().is_empty());
    Ok(Board { server: server.trim_end_matches('/').to_string(), token: token.trim().to_string(), name, admin_token })
}

impl Board {
    /// Core as this machine (its own token, or `--token`'s).
    pub fn core(&self, token: Option<&str>) -> Result<api::Core> {
        api::Core::new(&self.server, token.unwrap_or(&self.token))
    }

    /// Core as this machine's person, for the commands only they may run (MB-270; James, thread 2800
    /// [3968]): on a Mac, their token from the Keychain, where macOS asks them each time (`pointman token
    /// keep` puts it there, keychain.py); elsewhere, asked for in the terminal and not kept. agent.toml's
    /// `admin_token` still works, but any agent here can read it.
    pub fn as_person(&self) -> Result<api::Core> {
        if let Some(t) = &self.admin_token {
            eprintln!("agent.toml's admin_token can be read by any agent here: `pointman token keep` moves it into the Keychain");
            return api::Core::new(&self.server, t);
        }
        let token = if cfg!(target_os = "macos") { keychain_token(&self.server) } else { ask_token() };
        let Some(t) = token else {
            bail!(
                "this acts as you: {}",
                if cfg!(target_os = "macos") {
                    "keep your token in the Keychain with `pointman token keep` (or click Allow when macOS asks)"
                } else {
                    "run it in a terminal and give your token when asked"
                }
            )
        };
        api::Core::new(&self.server, &t)
    }
}

/// keychain.py's: the person's token for a server, readable by no app without asking them.
const KEYCHAIN_SERVICE: &str = "ai.pointman.person";

fn keychain_token(server: &str) -> Option<String> {
    use std::process::Command;
    let find = |reveal: bool| {
        let mut c = Command::new("security");
        c.args(["find-generic-password", "-s", KEYCHAIN_SERVICE, "-a", server]);
        if reveal {
            c.arg("-w");
        }
        c.output().ok().filter(|o| o.status.success())
    };
    find(false)?;
    eprintln!("macOS will ask to let `security` read your Pointman token: click Allow if you ran this (never Always Allow)");
    let t = String::from_utf8(find(true)?.stdout).ok()?.trim().to_string();
    (!t.is_empty()).then_some(t)
}

/// The token from the terminal, typed without echo; None when there's no terminal.
fn ask_token() -> Option<String> {
    use std::io::{BufRead, Write};
    use std::os::fd::AsRawFd;
    let tty = std::fs::OpenOptions::new().read(true).write(true).open("/dev/tty").ok()?;
    let fd = tty.as_raw_fd();
    let mut was: libc::termios = unsafe { std::mem::zeroed() };
    if unsafe { libc::tcgetattr(fd, &mut was) } != 0 {
        return None;
    }
    let mut quiet = was;
    quiet.c_lflag &= !libc::ECHO;
    write!(&tty, "This acts as you. Your Pointman token (not kept): ").ok()?;
    unsafe { libc::tcsetattr(fd, libc::TCSANOW, &quiet) };
    let mut line = String::new();
    let read = std::io::BufReader::new(&tty).read_line(&mut line);
    unsafe { libc::tcsetattr(fd, libc::TCSANOW, &was) };
    writeln!(&tty).ok();
    read.ok()?;
    let t = line.trim().to_string();
    (!t.is_empty()).then_some(t)
}

/// A command this binary doesn't do itself yet: the Python `pointman` does it, with the same
/// arguments. Never returns: this process becomes it.
pub fn python(args: &[String]) -> Result<()> {
    use std::os::unix::process::CommandExt;
    let Some(cli) = find_python_cli() else {
        bail!(
            "`{}` still runs on the Python `pointman`, and it isn't on this machine's PATH",
            args.first().map(String::as_str).unwrap_or("")
        )
    };
    let err = std::process::Command::new(&cli).args(args).exec();
    bail!("running {}: {err}", cli.display())
}

/// `$POINTMAN_PYTHON_CLI`, else the first `pointman` on PATH that isn't this binary (installed as
/// `pointman-node` beside it), else `mb` from before it was dropped.
pub(crate) fn find_python_cli() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("POINTMAN_PYTHON_CLI") {
        return Some(PathBuf::from(p));
    }
    let me = std::env::current_exe().ok().and_then(|p| p.canonicalize().ok());
    let path = std::env::var_os("PATH")?;
    // `mb` is gone (MB-232): only `pointman`
    if let Some(found) =
        std::env::split_paths(&path).map(|d| d.join("pointman")).find(|p| p.is_file() && p.canonicalize().ok() != me)
    {
        return Some(found);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_agent_toml() {
        let b =
            board_from("server = \"https://b.example/\"\ntoken = \" t \"\nroot = \"~\"\nname = \"studio\"\n").unwrap();
        assert_eq!((b.server.as_str(), b.token.as_str(), b.name.as_str()), ("https://b.example", "t", "studio"));
        assert!(b.admin_token.is_none());
        assert!(b.as_person().is_err());
        let b = board_from("server = \"http://h\"\ntoken = \"t\"\nadmin_token = \"a\"\n").unwrap();
        assert_eq!(b.name, config::short_hostname().unwrap());
        assert!(b.as_person().is_ok());
        assert!(board_from("server = \"http://h\"\n").is_err());
    }
}
