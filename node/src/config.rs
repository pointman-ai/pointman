//! Where the node finds core, its token and its name: the same `agent.toml` the Python node reads
//! (`server`, `token`, `name`), or flags that replace it.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::Deserialize;

/// What the node needs to connect.
#[derive(Debug, Clone)]
pub struct NodeConfig {
    pub server: String,
    pub token: String,
    pub name: String,
    pub machine: String,
}

#[derive(Deserialize, Default)]
struct File {
    server: Option<String>,
    token: Option<String>,
    name: Option<String>,
}

/// A setting from the environment: `POINTMAN_<name>`, else `MB_<name>`, else the older
/// `DAILIES_<name>` (as env.py), so each machine moves to the new names in its own time (MB-117).
pub fn env(name: &str) -> Option<std::ffi::OsString> {
    ["POINTMAN_", "MB_", "DAILIES_"].iter().find_map(|p| std::env::var_os(format!("{p}{name}")))
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

/// `~/x` -> `$HOME/x`.
pub fn expand(p: &Path) -> PathBuf {
    match p.strip_prefix("~") {
        Ok(rest) => home().join(rest),
        Err(_) => p.to_path_buf(),
    }
}

/// `$POINTMAN_AGENT_CONFIG` (or `MB_`), else `~/.config/message-board/agent.toml` (as config.py).
pub fn default_config_path() -> PathBuf {
    match env("AGENT_CONFIG") {
        Some(p) => expand(Path::new(&p)),
        None => home().join(".config/message-board/agent.toml"),
    }
}

/// The local socket sessions reach the node on (stream.md).
pub fn default_socket() -> PathBuf {
    home().join(".local/state/message-board/node.sock")
}

/// This computer's name, before the first dot (as config.py's `os.uname().nodename.split(".")[0]`).
pub fn short_hostname() -> Option<String> {
    let mut buf = [0u8; 256];
    // SAFETY: the buffer is valid for its whole length; gethostname writes at most that much.
    let rc = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) };
    if rc != 0 {
        return None;
    }
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    let name = String::from_utf8_lossy(&buf[..end]);
    let short = name.split('.').next().unwrap_or("").trim();
    (!short.is_empty()).then(|| short.to_string())
}

/// The flags `pointman-node run` takes that say where core is.
#[derive(Debug, Default, Clone)]
pub struct Overrides {
    pub config: Option<PathBuf>,
    pub server: Option<String>,
    pub token_file: Option<PathBuf>,
    pub name: Option<String>,
    pub machine: Option<String>,
}

/// Flags first, then the config file. The file is read only when `--config` names one, or when a
/// flag that would replace it (`--server`, `--token-file`) is missing.
pub fn load(o: &Overrides) -> Result<NodeConfig> {
    let need_file = o.config.is_some() || o.server.is_none() || o.token_file.is_none();
    let file = if need_file {
        let path = o.config.as_deref().map(expand).unwrap_or_else(default_config_path);
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("no node config at {} (or pass --server and --token-file)", path.display()))?;
        parse_file(&text).with_context(|| format!("reading {}", path.display()))?
    } else {
        File::default()
    };
    let server = match (&o.server, file.server) {
        (Some(s), _) => s.clone(),
        (None, Some(s)) => s,
        (None, None) => bail!("no server: set `server` in the config or pass --server"),
    };
    let token = match (&o.token_file, file.token) {
        (Some(p), _) => read_token(&expand(p))?,
        (None, Some(t)) => t.trim().to_string(),
        (None, None) => bail!("no token: set `token` in the config or pass --token-file"),
    };
    if token.is_empty() {
        bail!("the token is empty");
    }
    // the machine's name is what the Python node calls it (agent.toml's `name`, else the computer's
    // name): requests meant for a machine carry that name
    let host = short_hostname();
    let nonempty = |n: &String| !n.trim().is_empty();
    let file_name = file.name.filter(nonempty);
    let name = o.name.clone().filter(nonempty).or_else(|| file_name.clone()).or_else(|| host.clone());
    let Some(name) = name else { bail!("no name: set `name` in the config or pass --name") };
    let machine = o.machine.clone().filter(nonempty).or(file_name).or(host).unwrap_or_else(|| name.clone());
    Ok(NodeConfig { server: server.trim().trim_end_matches('/').to_string(), token, name, machine })
}

fn parse_file(text: &str) -> Result<File> {
    Ok(toml::from_str(text)?)
}

fn read_token(path: &Path) -> Result<String> {
    let t = std::fs::read_to_string(path).with_context(|| format!("reading the token file {}", path.display()))?;
    Ok(t.trim().to_string())
}

/// Where extensions are installed: agent.toml's `extensions_dir` (as config.py), else
/// `~/.local/share/message-board/extensions`. The config named by `--config`, else the default one.
pub fn extensions_dir(config: Option<&Path>) -> PathBuf {
    #[derive(Deserialize)]
    struct Dir {
        extensions_dir: Option<String>,
    }
    let path = config.map(expand).unwrap_or_else(default_config_path);
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| toml::from_str::<Dir>(&t).ok())
        .and_then(|d| d.extensions_dir)
        .map(|d| expand(Path::new(&d)))
        .unwrap_or_else(crate::behaviors::default_dir)
}

/// `https://core` -> `wss://core/v1/stream` (and http -> ws).
pub fn stream_url(server: &str) -> Result<String> {
    let s = server.trim().trim_end_matches('/');
    let rest = if let Some(r) = s.strip_prefix("https://") {
        format!("wss://{r}")
    } else if let Some(r) = s.strip_prefix("http://") {
        format!("ws://{r}")
    } else if s.starts_with("wss://") || s.starts_with("ws://") {
        s.to_string()
    } else {
        bail!("the server must be an http(s) URL, not {s:?}");
    };
    Ok(format!("{rest}/v1/stream"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        assert_eq!(stream_url("https://board.example").unwrap(), "wss://board.example/v1/stream");
        assert_eq!(stream_url("https://board.example/").unwrap(), "wss://board.example/v1/stream");
        assert_eq!(stream_url("http://127.0.0.1:8000").unwrap(), "ws://127.0.0.1:8000/v1/stream");
        assert_eq!(stream_url("http://host/prefix/").unwrap(), "ws://host/prefix/v1/stream");
        assert!(stream_url("board.example").is_err());
    }

    #[test]
    fn reads_only_its_keys_from_agent_toml() {
        let f = parse_file(
            "server = \"http://127.0.0.1:9\"\ntoken = \"t\"\nroot = \"~/x\"\nname = \"studio\"\n\
             stable_seconds = 20\n[video]\nheight = 720\n[[rules]]\nmatch = \"*/raw/*\"\n",
        )
        .unwrap();
        assert_eq!(f.server.as_deref(), Some("http://127.0.0.1:9"));
        assert_eq!(f.token.as_deref(), Some("t"));
        assert_eq!(f.name.as_deref(), Some("studio"));
    }

    #[test]
    fn flags_replace_the_file_without_reading_it() {
        let dir = std::env::temp_dir().join(format!("pointman-node-cfg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let tf = dir.join("token");
        std::fs::write(&tf, "  abc\n").unwrap();
        let o = Overrides {
            config: None,
            server: Some("http://127.0.0.1:1/".into()),
            token_file: Some(tf.clone()),
            name: Some("n1".into()),
            machine: None,
        };
        let c = load(&o).unwrap();
        assert_eq!((c.server.as_str(), c.token.as_str(), c.name.as_str()), ("http://127.0.0.1:1", "abc", "n1"));
        assert_eq!(Some(c.machine), short_hostname());

        // a config file (never the real one): its `name` is the machine's, --name the node's
        let cfg = dir.join("agent.toml");
        std::fs::write(&cfg, "server = \"http://127.0.0.1:2\"\ntoken = \"t2\"\nroot = \"~\"\nname = \"studio\"\n")
            .unwrap();
        let o = Overrides { config: Some(cfg.clone()), name: Some("studio-rs".into()), ..Overrides::default() };
        let c = load(&o).unwrap();
        assert_eq!((c.server.as_str(), c.token.as_str()), ("http://127.0.0.1:2", "t2"));
        assert_eq!((c.name.as_str(), c.machine.as_str()), ("studio-rs", "studio"));
        let o = Overrides { config: Some(cfg), machine: Some("m".into()), ..Overrides::default() };
        let c = load(&o).unwrap();
        assert_eq!((c.name.as_str(), c.machine.as_str()), ("studio", "m"));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn hostname_is_short() {
        let h = short_hostname().unwrap();
        assert!(!h.contains('.') && !h.is_empty());
    }
}
