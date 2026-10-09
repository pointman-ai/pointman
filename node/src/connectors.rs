//! claude.ai connectors in agents' sessions (James, thread 1018 [4229]), as the Python node's
//! agent/connectors.py: `--strict-mcp-config` drops every connector, so a session is kept to its own
//! servers by settings instead. `allowedMcpServers` names them (which admits no connector); a session
//! granted a connector also allows remote servers by URL (the only way connectors match) and denies by
//! name each connector it wasn't granted, and the machine's other servers.

use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

pub const PREFIX: &str = "claude.ai ";
/// `claude mcp list` checks every server's health (4–8 s on the Mac): not on every session.
const REFRESH: Duration = Duration::from_secs(300);
/// A list older than REFRESH and this young is still used while a fresh one is made behind it, so a wake
/// doesn't wait on those checks (each of @search's and @loupe's wakes that did took 3–16 s, thread 6216);
/// one older is made first, so a connector added since is denied too.
const STALE_OK: Duration = Duration::from_secs(1800);

static CACHE: Mutex<Option<(Instant, Vec<String>)>> = Mutex::new(None);
static LISTING: AtomicBool = AtomicBool::new(false);

pub fn is_connector(name: &str) -> bool {
    name.strip_prefix(PREFIX).is_some_and(|rest| {
        !rest.is_empty()
            && rest.len() <= 61
            && rest.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
            && rest.chars().all(|c| c.is_ascii_alphanumeric() || " ._-".contains(c))
    })
}

/// The connectors in `claude mcp list`'s output (`claude.ai Google Drive: https://… - ✓ Connected`).
pub fn read_list(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let name = line.split(':').next().unwrap_or_default().trim();
        if is_connector(name) && !out.iter().any(|n| n == name) {
            out.push(name.to_string());
        }
    }
    out
}

/// The account's connectors as Claude Code lists them here, kept a while; None if it can't say.
pub fn listed(claude: &Path) -> Option<Vec<String>> {
    listed_within(claude, REFRESH, STALE_OK)
}

fn listed_within(claude: &Path, refresh: Duration, stale_ok: Duration) -> Option<Vec<String>> {
    let kept = CACHE.lock().unwrap().clone();
    if let Some((at, names)) = kept {
        if at.elapsed() < refresh {
            return Some(names);
        }
        if at.elapsed() < stale_ok {
            if !LISTING.swap(true, Ordering::SeqCst) {
                let claude = claude.to_path_buf();
                std::thread::spawn(move || {
                    list(&claude);
                    LISTING.store(false, Ordering::SeqCst);
                });
            }
            return Some(names);
        }
    }
    list(claude)
}

fn list(claude: &Path) -> Option<Vec<String>> {
    let started = Instant::now();
    let out = Command::new(claude).args(["mcp", "list"]).current_dir(crate::config::home()).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let names = read_list(&String::from_utf8_lossy(&out.stdout));
    tracing::info!("claude.ai connectors listed in {:.1} s: {}", started.elapsed().as_secs_f64(), names.len());
    *CACHE.lock().unwrap() = Some((Instant::now(), names.clone()));
    Some(names)
}

/// What a session may load, as Claude Code's settings (connectors.py's `run_settings`).
pub fn settings(
    own: &[String],
    granted: &[String],
    connectors: Option<&[String]>,
    machine: &[String],
    own_urls: &[String],
) -> Value {
    let mut allowed: Vec<Value> = Vec::new();
    for n in own {
        let v = json!({"serverName": n});
        if !allowed.contains(&v) {
            allowed.push(v);
        }
    }
    let wanted: Vec<&String> = granted.iter().filter(|g| is_connector(g)).collect();
    let Some(connectors) = connectors.filter(|_| !wanted.is_empty()) else {
        return json!({"allowedMcpServers": allowed});
    };
    allowed.push(json!({"serverUrl": "https://*"}));
    // with a URL rule, remote servers match by URL alone: the session's own each by its own (an
    // http://localhost one isn't https://*), so none of them is lost (thread 4175 [4258])
    for u in own_urls.iter().filter(|u| !u.starts_with("https://")) {
        let v = json!({"serverUrl": u});
        if !allowed.contains(&v) {
            allowed.push(v);
        }
    }
    let mut denied: Vec<String> = Vec::new();
    for n in connectors.iter().filter(|c| !wanted.contains(c)).chain(machine.iter().filter(|m| !own.contains(m))) {
        if !denied.contains(n) {
            denied.push(n.clone());
        }
    }
    json!({"allowedMcpServers": allowed,
           "deniedMcpServers": denied.into_iter().map(|n| json!({"serverName": n})).collect::<Vec<_>>()})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connectors_are_read_from_claude_mcp_list() {
        let text = "Checking MCP server health…\n\nclaude.ai Claude Docs: https://d - ✓ Connected\n\
                    claude.ai Google Drive: https://g - ! Needs authentication\nspacesheep: https://s (HTTP) - ✓ Connected\n";
        assert_eq!(read_list(text), vec!["claude.ai Claude Docs", "claude.ai Google Drive"]);
        assert!(!is_connector("claude.ai ") && !is_connector("spacesheep") && !is_connector("claude.ai x;rm"));
    }

    #[test]
    fn a_session_gets_its_own_servers_and_only_its_granted_connectors() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let (own, machine) = (s(&["pointman", "blender"]), s(&["pointman", "spacesheep", "blender"]));
        let account = s(&["claude.ai Claude Docs", "claude.ai Google Drive"]);
        assert_eq!(
            settings(&own, &[], Some(&account), &machine, &[]),
            json!({"allowedMcpServers": [{"serverName": "pointman"}, {"serverName": "blender"}]})
        );
        let got = settings(
            &own,
            &s(&["claude.ai Google Drive"]),
            Some(&account),
            &machine,
            &s(&["http://localhost:9000/mcp"]),
        );
        assert_eq!(got["allowedMcpServers"][3], json!({"serverUrl": "http://localhost:9000/mcp"}));
        assert_eq!(got["allowedMcpServers"][2], json!({"serverUrl": "https://*"}));
        assert_eq!(
            got["deniedMcpServers"],
            json!([{"serverName": "claude.ai Claude Docs"}, {"serverName": "spacesheep"}])
        );
        // the account's list unknown: no connector rather than all of them
        assert!(settings(&own, &s(&["claude.ai Google Drive"]), None, &machine, &[]).get("deniedMcpServers").is_none());
    }

    #[test]
    fn a_kept_list_is_used_while_a_fresh_one_is_made_and_one_too_old_is_made_first() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("pointman-connectors-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let claude = dir.join("claude");
        let says = |name: &str| {
            let script = format!(
                "#!/bin/sh\necho x >> \"$(dirname \"$0\")/calls\"\nsleep 0.3\necho 'claude.ai {name}: https://c - ✓ Connected'\n"
            );
            std::fs::write(&claude, script).unwrap();
            std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        let calls = || std::fs::read_to_string(dir.join("calls")).map_or(0, |t| t.lines().count());
        let (refresh, stale_ok) = (Duration::from_millis(500), Duration::from_secs(3));
        let got = |want: &str| Some(vec![format!("claude.ai {want}")]);

        says("Gmail");
        assert_eq!(listed_within(&claude, refresh, stale_ok), got("Gmail"));
        assert_eq!((listed_within(&claude, refresh, stale_ok), calls()), (got("Gmail"), 1), "kept, not listed again");
        // past refresh: the kept one at once, and the fresh one for the next
        std::thread::sleep(refresh);
        says("Drive");
        assert_eq!(listed_within(&claude, refresh, stale_ok), got("Gmail"));
        let until = Instant::now() + Duration::from_secs(10);
        while CACHE.lock().unwrap().as_ref().map(|c| c.1.clone()) != got("Drive") && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(listed_within(&claude, refresh, stale_ok), got("Drive"));
        // past stale_ok: listed before it's used
        std::thread::sleep(stale_ok);
        says("Slack");
        assert_eq!(listed_within(&claude, refresh, stale_ok), got("Slack"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
