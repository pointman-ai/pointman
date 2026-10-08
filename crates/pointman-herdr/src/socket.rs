//! Where a herdr session's socket lives.
//!
//! herdr keeps its sockets under its config folder (`$XDG_CONFIG_HOME/herdr`, else
//! `~/.config/herdr`, on macOS too):
//!
//! ```text
//! ~/.config/herdr/herdr.sock                   the default session
//! ~/.config/herdr/sessions/<name>/herdr.sock   a named session
//! ```
//!
//! The CLI resolves `--session <name>`, then `HERDR_SOCKET_PATH`, then `HERDR_SESSION`, then the
//! default. `HERDR_CONFIG_PATH` moves the config file but not the sockets.

use std::path::{Path, PathBuf};

use crate::error::{Error, Result};

/// The socket file inside a session's folder.
pub const SOCKET_FILE: &str = "herdr.sock";

/// Which herdr server to talk to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SocketTarget {
    /// The default session (`herdr` with no `--session`).
    Default,
    /// A named session (`herdr --session <name>`), checked like herdr checks it.
    Session(String),
    /// A socket path given outright.
    Path(PathBuf),
}

impl SocketTarget {
    /// A named session. `"default"` is the default session, as in the CLI.
    pub fn session(name: &str) -> Result<SocketTarget> {
        validate_session_name(name)?;
        Ok(if name == "default" { SocketTarget::Default } else { SocketTarget::Session(name.to_string()) })
    }

    /// The CLI's rules without `--session`: `HERDR_SOCKET_PATH`, then `HERDR_SESSION`, then the
    /// default. Inside a herdr pane these name the pane's own session, so a node or a test that
    /// means a particular session should name it instead.
    pub fn from_env() -> Result<SocketTarget> {
        if let Some(path) = std::env::var_os("HERDR_SOCKET_PATH").filter(|p| !p.is_empty()) {
            return Ok(SocketTarget::Path(PathBuf::from(path)));
        }
        match std::env::var("HERDR_SESSION") {
            Ok(name) if !name.is_empty() => SocketTarget::session(&name),
            _ => Ok(SocketTarget::Default),
        }
    }

    /// The socket's path.
    pub fn resolve(&self) -> Result<PathBuf> {
        match self {
            SocketTarget::Default => Ok(config_dir()?.join(SOCKET_FILE)),
            SocketTarget::Session(name) => {
                validate_session_name(name)?;
                Ok(config_dir()?.join("sessions").join(name).join(SOCKET_FILE))
            }
            SocketTarget::Path(path) => Ok(path.clone()),
        }
    }

    /// The session's name, if it has one (`"default"` for the default session).
    pub fn name(&self) -> Option<&str> {
        match self {
            SocketTarget::Default => Some("default"),
            SocketTarget::Session(name) => Some(name),
            SocketTarget::Path(_) => None,
        }
    }
}

impl std::fmt::Display for SocketTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SocketTarget::Default => f.write_str("the default herdr session"),
            SocketTarget::Session(name) => write!(f, "herdr session {name}"),
            SocketTarget::Path(path) => write!(f, "herdr socket {}", path.display()),
        }
    }
}

/// herdr's config folder: `$XDG_CONFIG_HOME/herdr`, else `$HOME/.config/herdr` (on macOS too).
pub fn config_dir() -> Result<PathBuf> {
    config_dir_from(std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from), std::env::var_os("HOME").map(PathBuf::from))
}

fn config_dir_from(xdg: Option<PathBuf>, home: Option<PathBuf>) -> Result<PathBuf> {
    // herdr takes XDG_CONFIG_HOME as it is, relative paths too (checked against herdr 0.9.0);
    // an empty one counts as unset here, where herdr would use a relative `herdr/`.
    if let Some(xdg) = xdg.filter(|p| !p.as_os_str().is_empty()) {
        return Ok(xdg.join("herdr"));
    }
    match home.filter(|p| !p.as_os_str().is_empty()) {
        Some(home) => Ok(home.join(".config").join("herdr")),
        None => Err(Error::NoHome),
    }
}

/// herdr's own rule: ASCII letters, digits, `.`, `_` and `-`; not empty, `.` or `..`.
pub fn validate_session_name(name: &str) -> Result<()> {
    let ok = !name.is_empty()
        && name != "."
        && name != ".."
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if ok {
        Ok(())
    } else {
        Err(Error::InvalidSession(name.to_string()))
    }
}

/// The folder a session keeps its socket, `session.json` and logs in.
pub fn session_dir(target: &SocketTarget) -> Result<PathBuf> {
    let socket = target.resolve()?;
    Ok(socket.parent().map(Path::to_path_buf).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_names_follow_herdr() {
        for ok in ["mb-james", "pointman-herdr-test", "UPPER_ok-1.2", "a"] {
            assert!(validate_session_name(ok).is_ok(), "{ok}");
        }
        for bad in ["", ".", "..", "a/b", "a b", "naïve", "../x"] {
            assert!(validate_session_name(bad).is_err(), "{bad}");
        }
        assert_eq!(SocketTarget::session("default").unwrap(), SocketTarget::Default);
    }

    #[test]
    fn paths_match_the_cli() {
        let home = Some(PathBuf::from("/Users/x"));
        assert_eq!(config_dir_from(None, home.clone()).unwrap(), PathBuf::from("/Users/x/.config/herdr"));
        assert_eq!(config_dir_from(Some("/xdg".into()), home.clone()).unwrap(), PathBuf::from("/xdg/herdr"));
        // herdr uses a relative XDG_CONFIG_HOME as it is; an empty one counts as unset.
        assert_eq!(config_dir_from(Some("rel".into()), home.clone()).unwrap(), PathBuf::from("rel/herdr"));
        assert_eq!(config_dir_from(Some("".into()), home).unwrap(), PathBuf::from("/Users/x/.config/herdr"));
        assert!(matches!(config_dir_from(None, None), Err(Error::NoHome)));
        let p = SocketTarget::Path("/tmp/h.sock".into());
        assert_eq!(p.resolve().unwrap(), PathBuf::from("/tmp/h.sock"));
    }
}
