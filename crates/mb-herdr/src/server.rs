//! Starting a herdr server for a session the node owns.
//!
//! `herdr --session <name> server` runs a headless server in the foreground, no TTY needed; it
//! prints its sockets and logs to `<session dir>/herdr-server.log`. herdr hands its own
//! environment to every pane, so it's started with a clean one: inherited `HERDR_*` variables
//! would point it (and its panes) at another session, and `CLAUDE_CODE_*` ones stop Claude Code
//! saving transcripts (arch PRD, step 3).

use std::path::Path;
use std::process::Command;

use crate::error::Result;
use crate::socket::validate_session_name;

/// The variables a headless server keeps from the caller's environment; everything else goes.
/// `XDG_CONFIG_HOME` moves the sockets, so the server and its clients must agree on it.
pub const KEPT_ENV: &[&str] = &["HOME", "USER", "LOGNAME", "PATH", "LANG", "LC_ALL", "TMPDIR", "XDG_CONFIG_HOME"];

/// `herdr --session <session> server` with a clean environment (only [`KEPT_ENV`], plus
/// `TERM=xterm-256color`, plus `HERDR_CONFIG_PATH` when `config` is given). Spawn it, then
/// [`Client::connect_when_ready`](crate::Client::connect_when_ready).
pub fn headless_command(herdr: &Path, session: &str, config: Option<&Path>) -> Result<Command> {
    validate_session_name(session)?;
    let mut cmd = Command::new(herdr);
    cmd.arg("--session").arg(session).arg("server").env_clear();
    for key in KEPT_ENV {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    cmd.env("TERM", "xterm-256color");
    if let Some(config) = config {
        cmd.env("HERDR_CONFIG_PATH", config);
    }
    Ok(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_environment_is_clean() {
        let cmd = headless_command(Path::new("/bin/herdr"), "mb-x", Some(Path::new("/tmp/c.toml"))).unwrap();
        let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args, ["--session", "mb-x", "server"]);
        let envs: Vec<_> = cmd.get_envs().map(|(k, _)| k.to_string_lossy().into_owned()).collect();
        assert!(envs.iter().all(|k| KEPT_ENV.contains(&k.as_str()) || k == "TERM" || k == "HERDR_CONFIG_PATH"));
        assert!(envs.contains(&"HERDR_CONFIG_PATH".to_string()));
        assert!(headless_command(Path::new("/bin/herdr"), "../x", None).is_err());
    }
}
