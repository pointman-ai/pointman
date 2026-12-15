//! `pointman`'s commands that act on the board (MB-114; James, thread 2255 [2919]: "Rust, grown from
//! pointman-node"). Each is a thin client of core's /v1 with agent.toml's server and token. Core's own
//! commands run where core is ([`core`]): nothing here hands off to Python (MB-379).

pub mod admin;
pub mod agents; // #board-eng [7940]: `agents register`
pub mod api;
pub mod approve; // MB-1107: `sudo pointman approve` on a board `up` made
#[cfg(unix)]
pub mod attach; // P9 (MB-346)
#[cfg(windows)]
#[path = "attach_windows.rs"]
pub mod attach; // MB-359: not on Windows yet
pub mod board;
pub mod core; // MB-379
pub mod devices; // James, 4551 [5364]
pub mod doors; // TYPES-4: each method's doors, from the .proto files
pub mod extensions;
pub mod machine;
pub mod mcp_servers; // James, thread 9927 [10559]: the workspace's MCP servers
pub mod member;
pub mod node;
pub mod nodes; // James, thread 6914 [9855]: `--nodes a,b|all`
pub mod permissions; // MB-335
pub mod post;
pub mod printer; // TYPES-8: what a typed command prints for people
pub mod profile; // AP2 (MB-400): `agents export`
pub mod secrets; // P4
pub mod settings; // MB-366: `pointman config`
pub mod setup; // P2
pub mod slash; // thread 7431 [13755]: the slash commands, in the same words
pub mod themes; // MB-382: `pointman themes`
pub mod tree; // tests/cli_mirror.rs
pub mod typed; // TYPES-4, TYPES-8: every method's command, read from the .proto files
#[cfg(unix)]
pub mod pair; // MB-1012: `sudo pointman pair`, a phone or machine pairs with a board `up` made
#[cfg(unix)]
pub mod join; // MB-1012: `pointman join`, this machine's node joins a board on your Wi-Fi
#[cfg(unix)]
pub mod up; // MB-1011: `pointman up` and `down`, a board on this machine alone
pub mod vault;
pub mod view; // PT-4: plain `pm` on a terminal
pub mod workflows; // FLOW-5: `pointman workflows`

use anyhow::{bail, Context, Result};
use serde::Deserialize;

use crate::config;

/// What the commands read from agent.toml (config.py's keys): where core is, this machine's token and its name.
/// No token of its person's: what acts as them is approved on their device ([`Board::as_person`]).
pub struct Board {
    pub server: String,
    pub token: String,
    pub name: String,
    /// The node's workspace, once asked.
    pub(crate) ws: std::cell::OnceCell<String>,
}

#[derive(Deserialize)]
struct File {
    server: Option<String>,
    token: Option<String>,
    name: Option<String>,
}

pub fn board() -> Result<Board> {
    let path = config::default_config_path();
    let text = std::fs::read_to_string(&path)
        .with_context(|| format!("no agent config at {} (run `pointman init`)", path.display()))?;
    board_from(&text).with_context(|| format!("reading {}", path.display()))
}

fn board_from(text: &str) -> Result<Board> {
    let f: File = toml::from_str(text)?;
    let (Some(server), Some(token)) = (f.server, f.token) else { bail!("it needs `server` and `token`") };
    let name = f.name.filter(|n| !n.trim().is_empty()).or_else(config::short_hostname).unwrap_or_default();
    Ok(Board {
        server: server.trim_end_matches('/').to_string(),
        token: token.trim().to_string(),
        name,
        ws: std::cell::OnceCell::new(),
    })
}

impl Board {
    /// Core as this machine (its own token, or `--token`'s).
    pub fn core(&self, token: Option<&str>) -> Result<api::Core> {
        api::Core::new(&self.server, token.unwrap_or(&self.token))
    }

    /// The workspace this machine's node is in (`GET /v1/me` with its token), asked once.
    pub fn workspace(&self) -> Result<String> {
        if let Some(ws) = self.ws.get() {
            return Ok(ws.clone());
        }
        let ws = api::workspace(&self.core(None)?)?;
        Ok(self.ws.get_or_init(|| ws).clone())
    }

    /// Core as this machine's person, for what only they may do, once they approve this command on their
    /// device (James, thread 10562 [11200]: "every 'acts as you' command is approved from your device, and no
    /// person token stays on a machine"). Its card is the command line as typed and `card`; the workspace is
    /// the node's, asked with the node's own token. In an agent's run it's refused before anything is sent
    /// (api::not_in_a_run).
    pub fn as_person(&self, mut card: api::Card) -> Result<api::Core> {
        let command = card.command.take().unwrap_or_else(|| command_line_hiding(""));
        api::not_in_a_run(&command)?;
        let ws = self.workspace()?;
        api::Core::as_person(&self.server, &config::default_socket(), &ws, &command, card)
    }
}

/// This command as typed, for its card: the program's name, then each word, quoted if it needs to be, and
/// `secret` (a value given on the command line) as `…`, so it never leaves this machine.
pub fn command_line_hiding(secret: &str) -> String {
    let mut words = std::env::args();
    let program = words.next().unwrap_or_default();
    let program = std::path::Path::new(&program).file_name().map(|n| n.to_string_lossy().into_owned());
    let words = words.map(|w| if !secret.is_empty() && w.contains(secret) { "…".to_string() } else { quoted(&w) });
    std::iter::once(program.unwrap_or_else(|| "pointman".into())).chain(words).collect::<Vec<_>>().join(" ")
}

/// A word as a shell takes it back: as it is when it's plain, else in single quotes.
fn quoted(w: &str) -> String {
    let plain = !w.is_empty() && w.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_./:=@,+%^".contains(&b));
    if plain {
        w.to_string()
    } else {
        format!("'{}'", w.replace('\'', "'\\''"))
    }
}

/// keychain.py's service: where `pointman core token keep` put a person's token on a Mac, before tokens left
/// machines.
const KEYCHAIN_SERVICE: &str = "ai.pointman.person";

/// A person's token kept here goes (James, thread 10562 [11200]: "James's Keychain entry is deleted on the next
/// `pm upgrade`"): each Keychain item `core token keep` made, and agent.toml's `admin_token` lines. What went,
/// a line each.
pub fn drop_kept_tokens(agent_toml: &std::path::Path) -> Vec<String> {
    let mut gone = Vec::new();
    // the account's own Keychain, only from its own home: never under a test's or a stand-in's HOME
    let own_home =
        crate::terminals::account().0.and_then(|n| machine::home_of(&n)).is_some_and(|h| h == config::home());
    if cfg!(target_os = "macos") && own_home {
        // one item per server it was kept for; deleting needs no password, so macOS asks nothing
        let mut n = 0;
        while n < 20
            && std::process::Command::new("security")
                .args(["delete-generic-password", "-s", KEYCHAIN_SERVICE])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        {
            n += 1;
        }
        if n > 0 {
            gone.push(format!(
                "Deleted the Pointman token kept in this Mac's Keychain{}: what acts as you is approved on your device now",
                if n > 1 { format!(" ({n} of them)") } else { String::new() }
            ));
        }
    }
    if drop_admin_token(agent_toml) {
        gone.push(format!(
            "Took admin_token out of {}: what acts as you is approved on your device now",
            agent_toml.display()
        ));
    }
    gone
}

/// agent.toml without its `admin_token` lines: true when there were some.
fn drop_admin_token(agent_toml: &std::path::Path) -> bool {
    let Ok(text) = std::fs::read_to_string(agent_toml) else { return false };
    let kept: String = text.split_inclusive('\n').filter(|l| !admin_token_line(l)).collect();
    kept.len() != text.len() && std::fs::write(agent_toml, kept).is_ok()
}

/// `admin_token = …`, as local.py's `\s*admin_token\s*=`.
fn admin_token_line(line: &str) -> bool {
    line.trim_start().strip_prefix("admin_token").is_some_and(|r| r.trim_start().starts_with('='))
}

/// A command clap doesn't know: `launchd` is `pointman up` now; an extension's
/// own (`pointman rota usage`, as /rota usage) runs from core's table ([`slash::extension_here`]); anything else isn't
/// a command (an old name included: there are none, James, thread 868 [5730]).
/// Where sudo looks for a command on every Linux (`secure_path` on Ubuntu and Debian, which has no ~/.local/bin, and
/// Fedora, which has no /usr/local/bin either).
const SUDO_FINDS: [&str; 4] = ["/usr/bin", "/usr/sbin", "/bin", "/sbin"];

/// A hint to type, `sudo pointman <rest>`, naming this binary by its path when sudo wouldn't find it as `pointman`
/// (MB-1132: `sudo: pointman: command not found` from ~/.local/bin), with `~` for your home folder.
pub fn sudo_pointman(rest: &str) -> String {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    sudo_line(std::env::current_exe().ok().as_deref(), home.as_deref(), rest)
}

/// [`sudo_pointman`] for the binary at `exe`.
pub fn sudo_line(exe: Option<&std::path::Path>, home: Option<&std::path::Path>, rest: &str) -> String {
    let found = |exe: &std::path::Path| {
        exe.file_name().is_some_and(|n| n == "pointman")
            && exe.parent().is_some_and(|d| SUDO_FINDS.iter().any(|f| d == std::path::Path::new(f)))
    };
    let bin = match exe {
        Some(exe) if !found(exe) => match home.filter(|h| !h.as_os_str().is_empty()).and_then(|h| exe.strip_prefix(h).ok()) {
            Some(under) => format!("~/{}", quoted(&under.to_string_lossy())),
            None => quoted(&exe.to_string_lossy()),
        },
        _ => "pointman".into(),
    };
    format!("sudo {bin} {rest}")
}

pub fn other(args: &[String]) -> Result<()> {
    let first = args.first().map(String::as_str).unwrap_or("");
    if first == "launchd" {
        return Err(core::now_up(first));
    }
    if first.is_empty() || first.starts_with('-') {
        bail!("no command `{first}`: pointman --help lists them")
    }
    if let [name, verb, rest @ ..] = args {
        if verb == "add" {
            if let Some(done) = extensions::sign_in_here(name, rest) {
                return done;
            }
        }
    }
    slash::extension_here(args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_agent_toml() {
        let b =
            board_from("server = \"https://b.example/\"\ntoken = \" t \"\nroot = \"~\"\nname = \"studio\"\n").unwrap();
        assert_eq!((b.server.as_str(), b.token.as_str(), b.name.as_str()), ("https://b.example", "t", "studio"));
        // an admin_token left from before is ignored, and goes at the next upgrade
        let b = board_from("server = \"http://h\"\ntoken = \"t\"\nadmin_token = \"a\"\n").unwrap();
        assert_eq!(b.name, config::short_hostname().unwrap());
        assert!(board_from("server = \"http://h\"\n").is_err());
    }

    #[test]
    fn words_are_quoted_only_when_they_need_it() {
        assert_eq!(quoted("vault"), "vault");
        assert_eq!(quoted("--nodes=mac-m4,nixos"), "--nodes=mac-m4,nixos");
        assert_eq!(quoted("@thumbs"), "@thumbs");
        assert_eq!(quoted("two words"), "'two words'");
        assert_eq!(quoted("it's"), "'it'\\''s'");
        assert_eq!(quoted(""), "''");
        assert_eq!(quoted("$(rm -rf ~)"), "'$(rm -rf ~)'");
    }

    #[test]
    fn a_sudo_hint_names_the_binary_where_sudo_wouldnt_find_it() {
        let (p, home) = (|s: &str| std::path::PathBuf::from(s), Some(std::path::Path::new("/home/ada")));
        let line = |exe: &str| sudo_line(Some(&p(exe)), home, "pair");
        assert_eq!(line("/home/ada/.local/bin/pointman-node"), "sudo ~/.local/bin/pointman-node pair");
        assert_eq!(line("/home/ada/my bin/pointman"), "sudo ~/'my bin/pointman' pair");
        assert_eq!(line("/usr/local/bin/pointman"), "sudo /usr/local/bin/pointman pair"); // Fedora's sudo
        assert_eq!(line("/opt/pm/pointman"), "sudo /opt/pm/pointman pair");
        assert_eq!(line("/usr/bin/pointman-node"), "sudo /usr/bin/pointman-node pair"); // not `pointman`
        assert_eq!(line("/usr/bin/pointman"), "sudo pointman pair");
        assert_eq!(sudo_line(Some(&p("/home/ada/.local/bin/pointman")), None, "pair"), "sudo /home/ada/.local/bin/pointman pair");
        assert_eq!(sudo_line(None, home, "machine key"), "sudo pointman machine key");
    }

    #[test]
    fn admin_token_leaves_agent_toml() {
        let dir = std::env::temp_dir().join(format!("pmcli-admin-token-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("agent.toml");
        std::fs::write(&f, "server = \"http://h\"\nadmin_token = \"a\"\ntoken = \"t\"\n").unwrap();
        assert!(drop_admin_token(&f));
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "server = \"http://h\"\ntoken = \"t\"\n");
        assert!(!drop_admin_token(&f), "nothing more to take out");
        assert!(!drop_admin_token(&dir.join("none.toml")));
        let _ = std::fs::remove_dir_all(&dir);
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
