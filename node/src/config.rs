//! Where the node finds core, its token and its name: `agent.toml` (`server`, `token`, `name`) in this
//! machine's config folder, or flags that replace it.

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
    /// The agent.toml `server` came from, which the node rewrites when core has moved (setup.rs `follow`); none when
    /// `--server` named it.
    pub file: Option<PathBuf>,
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

/// The node's uv (uv.rs): the one beside this program in the Pointman app's bundle, else the node's own
/// (`~/.local/share/message-board/bin/uv`); never one on PATH, which is the person's. The docs' publisher builds
/// with it, and Python extensions get their Python from it.
pub fn find_uv() -> Option<PathBuf> {
    crate::uv::find(std::env::current_exe().ok().as_deref(), &home())
}

/// `$XDG_CONFIG_HOME/pointman`, else `~/.config/pointman`: every file of this machine's that you edit
/// (agent.toml, wake.toml, node-allow.toml, agents/, app.toml, themes/, extensions/).
pub fn config_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home().join(".config"));
    base.join("pointman")
}

/// `$POINTMAN_AGENT_CONFIG` (or `MB_`), else agent.toml in [`config_dir`].
pub fn default_config_path() -> PathBuf {
    match env("AGENT_CONFIG") {
        Some(p) => expand(Path::new(&p)),
        None => config_dir().join("agent.toml"),
    }
}

/// Each agent's token, `<handle>.token`, in [`config_dir`].
pub fn agents_dir() -> PathBuf {
    config_dir().join("agents")
}

/// Where [`config_dir`]'s files were before (MB-117), relative to the home folder.
const OLD_DIR: &str = ".config/message-board";

/// `~/.config/message-board`'s files and folders moved into `to`, once (MB-117; James, thread 5827 [6626]):
/// the node does it at its start, and nothing reads the old folder again. One `to` has already is kept, and
/// the old one is left where it was, said each time; the old folder goes once it's empty. What to log.
pub fn move_old_config(home: &Path, to: &Path) -> Vec<String> {
    let old = home.join(OLD_DIR);
    let Ok(entries) = std::fs::read_dir(&old) else { return vec![] };
    if let Err(e) = std::fs::create_dir_all(to) {
        return vec![format!("couldn't make {} to move {} into: {e}", to.display(), old.display())];
    }
    let (mut said, mut moved) = (vec![], 0);
    let mut names: Vec<_> = entries.flatten().map(|e| e.file_name()).collect();
    names.sort();
    for name in names {
        let (from, dest) = (old.join(&name), to.join(&name));
        if dest.symlink_metadata().is_ok() {
            said.push(format!("kept {} and left {}: both folders have it", dest.display(), from.display()));
            continue;
        }
        match std::fs::rename(&from, &dest) {
            Ok(()) => moved += 1,
            Err(e) => said.push(format!("couldn't move {} to {}: {e}", from.display(), dest.display())),
        }
    }
    if moved > 0 {
        said.insert(0, format!("moved {moved} file(s) and folder(s) from {} to {}", old.display(), to.display()));
    }
    if std::fs::remove_dir(&old).is_ok() {
        said.push(format!("{} is gone", old.display()));
    }
    said
}

/// The local socket sessions reach the node on (stream.md).
pub fn default_socket() -> PathBuf {
    home().join(".local/state/message-board/node.sock")
}

/// This computer's name, before the first dot (as config.py's `os.uname().nodename.split(".")[0]`).
#[cfg(unix)]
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

/// Windows: COMPUTERNAME, before the first dot.
#[cfg(windows)]
pub fn short_hostname() -> Option<String> {
    let name = std::env::var("COMPUTERNAME").ok()?;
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
    let path = o.config.as_deref().map(expand).unwrap_or_else(default_config_path);
    let file = if need_file {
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
    let file = o.server.is_none().then_some(path);
    Ok(NodeConfig { server: server.trim().trim_end_matches('/').to_string(), token, name, machine, file })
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

/// agent.toml's `[local] trust_offline_minutes`: how long a device that joined stays trusted by the local API and
/// signed requests while core can't be asked (MB-730); [`crate::joined::OFFLINE_KEEP`] (60) when it doesn't say.
/// One that isn't a whole number of minutes from 0 to 1440 leaves the default.
pub fn trust_offline(config: Option<&Path>) -> std::time::Duration {
    local_minutes(config, "trust_offline_minutes", |l| l.trust_offline_minutes, 1440)
        .unwrap_or(crate::joined::OFFLINE_KEEP)
}

/// agent.toml's `[local] vault_offline_minutes`: how long the seals this node keeps of the vault are still used once
/// core can't be reached (MB-730, vault_cache.rs); [`crate::vault_cache::OFFLINE_KEEP`] (10) when it doesn't say, and
/// at most 60, the most any is kept. 0: none is used while core is away.
pub fn vault_offline(config: Option<&Path>) -> std::time::Duration {
    local_minutes(config, "vault_offline_minutes", |l| l.vault_offline_minutes, 60)
        .unwrap_or(crate::vault_cache::OFFLINE_KEEP)
}

/// agent.toml's `[local]`: what the node does on this machine without core (MB-730).
#[derive(Deserialize)]
struct Local {
    trust_offline_minutes: Option<toml::Value>,
    vault_offline_minutes: Option<toml::Value>,
}

#[derive(Deserialize)]
struct LocalTop {
    local: Option<Local>,
}

/// A whole number of minutes from 0 to `most` in agent.toml's `[local]` (`key`, which `pick` reads): None when it
/// doesn't say, or says something else (said in the log).
fn local_minutes(
    config: Option<&Path>,
    key: &str,
    pick: fn(Local) -> Option<toml::Value>,
    most: i64,
) -> Option<std::time::Duration> {
    let path = config.map(expand).unwrap_or_else(default_config_path);
    let text = std::fs::read_to_string(&path).ok()?;
    match toml::from_str::<LocalTop>(&text).ok()?.local.and_then(pick)? {
        toml::Value::Integer(n) if (0..=most).contains(&n) => Some(std::time::Duration::from_secs(n as u64 * 60)),
        _ => {
            let path = path.display();
            tracing::warn!("{path}: [local] {key} isn't a number of minutes from 0 to {most}; using the default");
            None
        }
    }
}

/// agent.toml's `[terminals]`.
#[derive(Deserialize, Default)]
struct Terminals {
    direct_port: Option<toml::Value>,
    iroh: Option<toml::Value>,
}

/// agent.toml's `[terminals]` table, from the config named by `--config` (else the default one): empty when
/// there's no file or no table; Err (why) for a file that isn't TOML or a `terminals` that isn't a table.
fn terminals(config: Option<&Path>) -> (PathBuf, Result<Terminals, String>) {
    #[derive(Deserialize)]
    struct Top {
        terminals: Option<toml::Value>,
    }
    let path = config.map(expand).unwrap_or_else(default_config_path);
    let Ok(text) = std::fs::read_to_string(&path) else { return (path, Ok(Terminals::default())) };
    let read = match toml::from_str::<Top>(&text) {
        Err(_) => Err("not valid TOML".to_string()),
        Ok(Top { terminals: None }) => Ok(Terminals::default()),
        Ok(Top { terminals: Some(t) }) => {
            t.try_into::<Terminals>().map_err(|_| "[terminals] isn't a table".to_string())
        }
    };
    (path, read)
}

/// agent.toml's `[terminals] direct_port`: where terminals' direct listener listens, on every interface
/// (docs/dev/terminals.md, "Direct paths"); [`crate::direct::DEFAULT_PORT`] when it doesn't say, 0 for no
/// direct paths. One that isn't a port (or a file that isn't TOML) leaves them off, rather than open a port
/// nobody asked for.
pub fn direct_port(config: Option<&Path>) -> u16 {
    let (path, read) = terminals(config);
    let off = |why: String| {
        tracing::warn!("{}: {why}; no direct paths for terminals", path.display());
        0
    };
    match read.map(|t| t.direct_port) {
        Err(why) => off(why),
        Ok(None) => crate::direct::DEFAULT_PORT,
        Ok(Some(toml::Value::Integer(n))) if (0..=65535).contains(&n) => n as u16,
        Ok(Some(other)) => off(format!("[terminals] direct_port {other} isn't a port")),
    }
}

/// agent.toml's `[terminals] iroh`: whether terminals' frames can take iroh, from anywhere (true when it
/// doesn't say). Anything but `true` or `false`, or a file that isn't TOML, leaves it off.
pub fn iroh(config: Option<&Path>) -> bool {
    let (path, read) = terminals(config);
    match read.map(|t| t.iroh) {
        Ok(None) => true,
        Ok(Some(toml::Value::Boolean(on))) => on,
        _ => {
            tracing::warn!("{}: [terminals] iroh isn't true or false; terminals go without iroh", path.display());
            false
        }
    }
}

/// agent.toml's `[deliveries]` and what they go by (docs/dev/deliveries.md): the inbox files sent here go
/// into, the folders files may be sent from (`root`, and `[deliveries] send`), and the room to leave on the
/// disk (`min_free_gb`, as push).
#[derive(Debug, Clone, PartialEq)]
pub struct Deliveries {
    pub inbox: PathBuf,
    pub send: Vec<PathBuf>,
    pub root: Option<PathBuf>,
    pub min_free_gb: f64,
}

/// Where deliveries go when agent.toml doesn't say: outside `root`, which dailies publishes from.
pub const INBOX: &str = "~/Pointman/Inbox";

/// agent.toml's `[deliveries]`, from the config named by `--config` (else the default one). A file that
/// isn't TOML, or a table that isn't one, is the defaults, said so.
pub fn deliveries(config: Option<&Path>) -> Deliveries {
    #[derive(Deserialize, Default)]
    struct DeliveriesTable {
        inbox: Option<String>,
        #[serde(default)]
        send: Vec<String>,
    }
    #[derive(Deserialize, Default)]
    struct DeliveriesTop {
        root: Option<String>,
        min_free_gb: Option<f64>,
        deliveries: Option<DeliveriesTable>,
    }
    let path = config.map(expand).unwrap_or_else(default_config_path);
    let top = match std::fs::read_to_string(&path) {
        Err(_) => DeliveriesTop::default(),
        Ok(text) => toml::from_str::<DeliveriesTop>(&text).unwrap_or_else(|e| {
            tracing::warn!("{}: {e}; deliveries go by the defaults", path.display());
            DeliveriesTop::default()
        }),
    };
    let table = top.deliveries.unwrap_or_default();
    let root = top.root.filter(|r| !r.trim().is_empty()).map(|r| expand(Path::new(&r)));
    let send = root.iter().cloned().chain(table.send.iter().map(|s| expand(Path::new(s)))).collect();
    Deliveries {
        inbox: expand(Path::new(table.inbox.as_deref().filter(|i| !i.trim().is_empty()).unwrap_or(INBOX))),
        send,
        root,
        min_free_gb: top.min_free_gb.unwrap_or(10.0),
    }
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

    /// MB-117: a home folder of its own, never this machine's ~/.config.
    #[cfg(unix)]
    #[test]
    fn the_old_config_folder_moves_once() {
        use std::os::unix::fs::PermissionsExt;
        let home = std::env::temp_dir().join(format!("mbn-config-move-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let (old, to) = (home.join(".config/message-board"), home.join(".config/pointman"));
        std::fs::create_dir_all(old.join("agents")).unwrap();
        std::fs::write(old.join("agent.toml"), "token = \"t\"\n").unwrap();
        std::fs::set_permissions(old.join("agent.toml"), std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::write(old.join("agents/scene.token"), "s\n").unwrap();
        std::fs::write(old.join("wake.toml"), "old\n").unwrap();
        // app.toml's folder is already there, with a wake.toml of its own: that one is kept
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(to.join("app.toml"), "").unwrap();
        std::fs::write(to.join("wake.toml"), "new\n").unwrap();

        let said = move_old_config(&home, &to);
        assert_eq!(said.len(), 2, "{said:?}");
        assert!(said[0].starts_with("moved 2 file(s) and folder(s) from "), "{said:?}");
        assert!(said[1].starts_with(&format!("kept {}", to.join("wake.toml").display())), "{said:?}");
        assert_eq!(std::fs::read_to_string(to.join("agent.toml")).unwrap(), "token = \"t\"\n");
        assert_eq!(std::fs::metadata(to.join("agent.toml")).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::read_to_string(to.join("agents/scene.token")).unwrap(), "s\n");
        assert_eq!(std::fs::read_to_string(to.join("wake.toml")).unwrap(), "new\n");
        assert_eq!(std::fs::read_to_string(old.join("wake.toml")).unwrap(), "old\n", "left where it was");

        // with the clash gone, the old folder empties and goes; after that there's nothing to say
        std::fs::remove_file(old.join("wake.toml")).unwrap();
        assert_eq!(move_old_config(&home, &to), [format!("{} is gone", old.display())]);
        assert!(!old.exists());
        assert!(move_old_config(&home, &to).is_empty());
        std::fs::remove_dir_all(&home).unwrap();
    }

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
    fn the_direct_port_is_7744_unless_agent_toml_says() {
        let dir = std::env::temp_dir().join(format!("pointman-node-port-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cfg = dir.join("agent.toml");
        std::fs::write(&cfg, "server = \"http://127.0.0.1:2\"\n").unwrap();
        assert_eq!(direct_port(Some(&cfg)), 7744);
        std::fs::write(&cfg, "server = \"x\"\n[terminals]\ndirect_port = 7800\n").unwrap();
        assert_eq!(direct_port(Some(&cfg)), 7800);
        std::fs::write(&cfg, "[terminals]\ndirect_port = 0\n").unwrap();
        assert_eq!(direct_port(Some(&cfg)), 0);
        // one that isn't a port leaves direct paths off, never on 7744
        for bad in
            ["[terminals]\ndirect_port = 70000\n", "[terminals]\ndirect_port = \"7744\"\n", "terminals = 3\n", "[x"]
        {
            std::fs::write(&cfg, bad).unwrap();
            assert_eq!(direct_port(Some(&cfg)), 0, "{bad}");
        }
        assert_eq!(direct_port(Some(&dir.join("missing.toml"))), 7744);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn iroh_is_on_unless_agent_toml_says() {
        let dir = std::env::temp_dir().join(format!("pointman-node-iroh-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cfg = dir.join("agent.toml");
        assert!(iroh(Some(&dir.join("missing.toml"))));
        for (text, on) in [
            ("server = \"x\"\n", true),
            ("[terminals]\ndirect_port = 7744\n", true),
            ("[terminals]\niroh = false\n", false),
            ("[terminals]\niroh = true\n", true),
            ("[terminals]\niroh = \"yes\"\n", false),
            ("[x", false),
        ] {
            std::fs::write(&cfg, text).unwrap();
            assert_eq!(iroh(Some(&cfg)), on, "{text}");
        }
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn hostname_is_short() {
        let h = short_hostname().unwrap();
        assert!(!h.contains('.') && !h.is_empty());
    }
}
