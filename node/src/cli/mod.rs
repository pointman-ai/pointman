//! `pointman`'s commands that act on the board (MB-114; James, thread 2255 [2919]: "Rust, grown from
//! mb-node"). Each is a thin client of core's /v1 with agent.toml's server and token. A command that
//! isn't here yet goes to the Python `pointman` ([`python`]), so `pointman` answers everything from day one.

pub mod admin;
pub mod api;
pub mod health;
pub mod machine;
pub mod member;
pub mod node;
pub mod post;
pub mod vault;

use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use serde::Deserialize;

use crate::config;

/// What the commands read from agent.toml (config.py's keys): where core is, this machine's token,
/// its name, and the admin token for the commands that act as its person.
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

    /// Core as this machine's person, for the commands only they may run (agent.toml's `admin_token`).
    pub fn as_person(&self) -> Result<api::Core> {
        let Some(t) = &self.admin_token else {
            bail!(
                "this asks core as you: add admin_token = \"...\" to {} (on the server: \
                 pointman core token create mac-cli --role admin)",
                config::default_config_path().display()
            )
        };
        api::Core::new(&self.server, t)
    }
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
fn find_python_cli() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("POINTMAN_PYTHON_CLI") {
        return Some(PathBuf::from(p));
    }
    let me = std::env::current_exe().ok().and_then(|p| p.canonicalize().ok());
    let path = std::env::var_os("PATH")?;
    for name in ["pointman", "mb"] {
        let found =
            std::env::split_paths(&path).map(|d| d.join(name)).find(|p| p.is_file() && p.canonicalize().ok() != me);
        if found.is_some() {
            return found;
        }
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
