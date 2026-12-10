//! Claude Code's own MCP logs, read only (#board-eng [7940]: agents' posts went unheard while every session
//! on the Mac's login had its board channel turned off by its org's policy).
//!
//! Claude Code writes each MCP server's log, a file per session start, to
//! `~/Library/Caches/claude-cli-nodejs/<folder>/mcp-logs-<server>/<time>.jsonl` (`~/.cache/claude-cli-nodejs/…`
//! off a Mac), where `<folder>` is the session's folder with every character but letters and digits as `-`
//! (`/Users/j/x.y` → `-Users-j-x-y`). Each line is `{"debug": "…", "timestamp", "sessionId", "cwd"}`. As a
//! session starts, its channel server's log says whether Claude Code listens to it:
//!
//! - `Channel notifications registered`: it does;
//! - `Channel notifications skipped: <why>`: it doesn't. `channels not enabled by org policy (set
//!   channelsEnabled: true in managed settings)` is the account's org; `server <name> not in --channels list
//!   for this session` is how that session was started. (`server did not declare claude/channel capability`
//!   is said of every server that isn't a channel: not about channels at all.)
//!
//! Node health reads the newest of these for the machine's own login (health/accounts.rs); a channel can read
//! its own session's with [`session_heard`].

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::Value;

/// What a channel's log says of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Heard {
    /// Claude Code listens to it in that session.
    Registered,
    /// It doesn't, and why, as Claude Code says it.
    Skipped(String),
}

impl Heard {
    /// Skipped for the account's org's policy (not for how the session was started).
    pub fn org_policy(&self) -> bool {
        matches!(self, Heard::Skipped(why) if why.contains("org policy"))
    }
}

/// One line of evidence: what was heard, when (Claude Code's ISO 8601 `timestamp`, which sorts as text),
/// and in which session and folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evidence {
    pub heard: Heard,
    pub at: String,
    pub session_id: Option<String>,
    pub cwd: Option<String>,
    /// The MCP server's name, from its folder (`mcp-logs-<server>`).
    pub server: String,
}

/// Where Claude Code keeps them on this machine.
pub fn cache_root(home: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        home.join("Library/Caches/claude-cli-nodejs")
    } else {
        home.join(".cache/claude-cli-nodejs")
    }
}

/// A session's folder as Claude Code names its logs' folder: letters and digits kept, the rest `-`.
pub fn folder_name(cwd: &str) -> String {
    cwd.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// What one log line says of the channel, if it says anything.
pub fn heard(line: &str) -> Option<Heard> {
    let v: Value = serde_json::from_str(line.trim()).ok()?;
    let said = v.get("debug").and_then(Value::as_str)?;
    if said.starts_with("Channel notifications registered") {
        return Some(Heard::Registered);
    }
    let why = said.strip_prefix("Channel notifications skipped:")?.trim();
    // every server that isn't a channel: says nothing of channels
    (!why.contains("did not declare claude/channel capability")).then(|| Heard::Skipped(why.to_string()))
}

/// Every line of evidence in one log file, in order.
pub fn read_file(path: &Path, server: &str) -> Vec<Evidence> {
    let Ok(text) = std::fs::read_to_string(path) else { return vec![] };
    text.lines()
        .filter_map(|line| {
            let heard = heard(line)?;
            let v: Value = serde_json::from_str(line.trim()).ok()?;
            let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
            Some(Evidence {
                heard,
                at: s("timestamp").unwrap_or_default(),
                session_id: s("sessionId"),
                cwd: s("cwd"),
                server: server.to_string(),
            })
        })
        .collect()
}

/// A log folder's files, newest first (by modification time), those changed since `since`.
fn files(dir: &Path, since: SystemTime) -> Vec<(SystemTime, PathBuf)> {
    let mut out: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".jsonl"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .filter(|(t, _)| *t >= since)
        .collect();
    out.sort_by_key(|f| std::cmp::Reverse(f.0));
    out
}

/// What a session's own channel log says (`server` in `cwd`, session `session_id`): the newest line about
/// it. None until Claude Code has said (or when its log isn't where it should be).
pub fn session_heard(root: &Path, cwd: &str, server: &str, session_id: &str, since: SystemTime) -> Option<Evidence> {
    let dir = root.join(folder_name(cwd)).join(format!("mcp-logs-{server}"));
    files(&dir, since).into_iter().find_map(|(_, f)| {
        read_file(&f, server).into_iter().rev().find(|e| e.session_id.as_deref() == Some(session_id))
    })
}

/// The newest evidence about any board channel on this machine (log folders `mcp-logs-*channel`, every
/// session folder), changed since `since`, leaving out what `skip` says (a session on another account):
/// at most `most` files are read, newest first.
pub fn newest_channel_heard(
    root: &Path,
    since: SystemTime,
    most: usize,
    skip: &dyn Fn(&Evidence) -> bool,
) -> Option<Evidence> {
    let mut found: Vec<(SystemTime, PathBuf, String)> = vec![];
    for project in std::fs::read_dir(root).into_iter().flatten().flatten() {
        for logs in std::fs::read_dir(project.path()).into_iter().flatten().flatten() {
            let name = logs.file_name().to_string_lossy().into_owned();
            let Some(server) = name.strip_prefix("mcp-logs-").filter(|s| s.ends_with("channel")) else { continue };
            // each session start is a new file there, which changes the folder: one unchanged since holds nothing newer
            if logs.metadata().ok().and_then(|m| m.modified().ok()).is_some_and(|t| t < since) {
                continue;
            }
            found.extend(files(&logs.path(), since).into_iter().map(|(t, f)| (t, f, server.to_string())));
        }
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    found
        .into_iter()
        .take(most)
        .flat_map(|(_, f, server)| read_file(&f, &server))
        .filter(|e| !skip(e))
        .max_by(|a, b| a.at.cmp(&b.at))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    // as Claude Code 2.1.284 wrote them on mac-m4 (session ids and folders changed)
    const REGISTERED: &str = r#"{"debug":"Channel notifications registered","timestamp":"2026-10-10T06:16:53.010Z","sessionId":"aaaa1111-0000-4000-8000-000000000001","cwd":"/Users/j/message-board"}"#;
    const ORG: &str = r#"{"debug":"Channel notifications skipped: channels not enabled by org policy (set channelsEnabled: true in managed settings)","timestamp":"2026-10-12T00:55:58.100Z","sessionId":"bbbb2222-0000-4000-8000-000000000002","cwd":"/Users/j/message-board"}"#;
    const NOT_LISTED: &str = r#"{"debug":"Channel notifications skipped: server pointman-channel not in --channels list for this session","timestamp":"2026-10-09T03:01:05.900Z","sessionId":"cccc3333-0000-4000-8000-000000000003","cwd":"/Users/j/spark"}"#;
    const NOT_A_CHANNEL: &str = r#"{"debug":"Channel notifications skipped: server did not declare claude/channel capability","timestamp":"2026-10-03T23:14:42.348Z","sessionId":"dddd","cwd":"/x"}"#;
    const OTHER: &str = r#"{"debug":"Successfully connected to stdio server in 412ms","timestamp":"2026-10-12T00:55:57.900Z","sessionId":"bbbb2222-0000-4000-8000-000000000002","cwd":"/Users/j/message-board"}"#;

    #[test]
    fn what_a_line_says() {
        assert_eq!(heard(REGISTERED), Some(Heard::Registered));
        let org = heard(ORG).unwrap();
        assert!(org.org_policy());
        assert_eq!(
            org,
            Heard::Skipped("channels not enabled by org policy (set channelsEnabled: true in managed settings)".into())
        );
        let listed = heard(NOT_LISTED).unwrap();
        assert!(!listed.org_policy() && matches!(listed, Heard::Skipped(_)));
        assert_eq!(heard(NOT_A_CHANNEL), None, "said of every server that isn't a channel");
        assert_eq!(heard(OTHER), None);
        assert_eq!(heard("not json"), None);
    }

    #[test]
    fn a_folder_as_claude_code_names_it() {
        assert_eq!(
            folder_name("/Users/alexjohnson/Documents/message-board"),
            "-Users-alexjohnson-Documents-message-board"
        );
        assert_eq!(
            folder_name("/private/tmp/claude-501/-Users-j/abc_d.noindex"),
            "-private-tmp-claude-501--Users-j-abc-d-noindex"
        );
    }

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mbn-claude-logs-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn write(root: &Path, cwd: &str, server: &str, file: &str, lines: &[&str]) {
        let dir = root.join(folder_name(cwd)).join(format!("mcp-logs-{server}"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(file), lines.join("\n") + "\n").unwrap();
    }

    #[test]
    fn the_newest_evidence_across_sessions_and_a_session_s_own() {
        let root = scratch("newest");
        write(
            &root,
            "/Users/j/message-board",
            "pointman-agent-channel",
            "2026-10-10T06-16-52-482Z.jsonl",
            &[OTHER, REGISTERED],
        );
        std::thread::sleep(Duration::from_millis(20));
        write(&root, "/Users/j/spark", "pointman-channel", "2026-10-09T03-01-05-468Z.jsonl", &[NOT_LISTED]);
        std::thread::sleep(Duration::from_millis(20));
        write(
            &root,
            "/Users/j/message-board",
            "pointman-agent-channel",
            "2026-10-12T00-55-57-582Z.jsonl",
            &[OTHER, ORG],
        );
        // not a channel's folder: never read
        write(&root, "/Users/j/message-board", "claude-ai-Notion", "2026-10-12T01-00-00-000Z.jsonl", &[REGISTERED]);
        let long_ago = SystemTime::now() - Duration::from_secs(86_400);

        let newest = newest_channel_heard(&root, long_ago, 50, &|_| false).unwrap();
        assert!(newest.heard.org_policy());
        assert_eq!(
            (newest.server.as_str(), newest.session_id.as_deref()),
            ("pointman-agent-channel", Some("bbbb2222-0000-4000-8000-000000000002"))
        );
        // a session on another account is left out: the newest left is the registered one
        let skip_b = |e: &Evidence| e.session_id.as_deref().is_some_and(|s| s.starts_with("bbbb"));
        assert_eq!(newest_channel_heard(&root, long_ago, 50, &skip_b).unwrap().heard, Heard::Registered);
        // nothing changed since `since`: nothing
        assert_eq!(newest_channel_heard(&root, SystemTime::now() + Duration::from_secs(60), 50, &|_| false), None);

        let own = session_heard(
            &root,
            "/Users/j/message-board",
            "pointman-agent-channel",
            "aaaa1111-0000-4000-8000-000000000001",
            long_ago,
        )
        .unwrap();
        assert_eq!(own.heard, Heard::Registered);
        assert_eq!(session_heard(&root, "/Users/j/message-board", "pointman-agent-channel", "nobody", long_ago), None);
        assert_eq!(newest_channel_heard(&root.join("missing"), long_ago, 50, &|_| false), None);
        std::fs::remove_dir_all(&root).ok();
    }
}
