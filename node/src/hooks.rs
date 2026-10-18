//! Claude Code's hooks, saying what a session is doing (boardsmith, #board-eng [7940]): `pointman hook <Event>` is
//! the command Claude Code runs on each hook event. It reads the event's JSON on stdin, sends the node one line
//! (`{"op": "session.report", "report": {...}}`, status.rs takes it) on its socket, and exits 0 at once (within a
//! second, whatever happens; it prints nothing, so it never decides anything for Claude Code). So a session
//! waiting on a permission, a question or a sign-in, or stopped by a usage limit, is reported by Claude Code
//! itself, not guessed from its screen.
//!
//! - **Which events:** SessionStart (idle), UserPromptSubmit (working), PermissionRequest (blocked: the moment
//!   Claude Code asks), Notification (`permission_prompt`, `elicitation_dialog`, `elicitation_url_dialog`,
//!   `agent_needs_input`: blocked; `idle_prompt`: idle; `quota_auto_resume_*`), PostToolUse and
//!   PostToolUseFailure (a tool ran, so whatever it asked was answered; async, so they never slow a tool down),
//!   Stop (idle), StopFailure (a usage limit, a sign-in, billing …) and SessionEnd.
//! - **What's sent:** the event, the session's id, its folder, the notification's type and Claude Code's own
//!   words for it, the error's type and text, the tool's name, a subagent's id, the herdr pane and socket it runs
//!   in (`HERDR_PANE_ID`, `HERDR_SOCKET_PATH`), Claude Code's pid, and when the hook started (the node orders
//!   reports by it). Never a prompt, a tool's input or output, or the transcript.
//! - **Where they're installed:** the sessions the node starts get them in their `--settings` (wakes.rs), always.
//!   People's own sessions get them only when they say so: `pointman hook install` merges them into
//!   `~/.claude/settings.json` (others' hooks, herdr's included, stay as they are) and `pointman hook remove`
//!   takes out only these. The command is the same both ways, so a session with both runs it once.
//! - Each command ends `|| true`: a hook that exits 2 would stop a prompt or keep Claude Code from stopping,
//!   and an older `pointman` without `hook` (or none at all) mustn't.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

/// The events hooked, in the order Claude Code meets them.
pub const EVENTS: [&str; 9] = [
    "SessionStart",
    "UserPromptSubmit",
    "PermissionRequest",
    "PostToolUse",
    "PostToolUseFailure",
    "Notification",
    "Stop",
    "StopFailure",
    "SessionEnd",
];

/// Events hooked in the background: they fire on every tool call.
pub const ASYNC_EVENTS: [&str; 2] = ["PostToolUse", "PostToolUseFailure"];

/// Seconds Claude Code gives a hook before it gives up on it (the hook itself takes well under one).
pub const TIMEOUT_SECS: u64 = 3;

/// The longest the hook spends, from start to exit.
const DEADLINE: Duration = Duration::from_millis(900);
/// The most of stdin read (a tool's output can be big; the fields wanted come with it).
const MAX_STDIN: u64 = 64 << 20;
/// The most of any text sent.
const MAX_TEXT: usize = 500;

/// What a hook sends the node: what Claude Code said, cut to what the node uses.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct Report {
    pub event: String,
    pub session_id: String,
    /// When the hook started, in unix nanoseconds: reports are applied in this order.
    pub seq: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// SessionStart's `source`: startup, resume, clear, compact, fork.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// SessionEnd's `reason`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Notification's `notification_type`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notification: Option<String>,
    /// Notification's `message`, Claude Code's own words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// StopFailure's `error`: rate_limit, authentication_failed, billing_error, …
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// StopFailure's `error_details`, else the error as Claude Code showed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_text: Option<String>,
    /// The tool's name (PermissionRequest, PostToolUse).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// A subagent's `agent_id`, when the event is from one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent: Option<String>,
    /// The herdr pane the session runs in, and that herdr's socket (a person's own herdr).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub herdr_socket: Option<String>,
    /// The node's own pane the session runs in, its keeper (`POINTMAN_PANE`, sessions.rs): one of the node's
    /// resident sessions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_pane: Option<String>,
    /// Claude Code's process.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
}

/// One line of text: control characters gone, runs of spaces as one, at most `max` characters.
pub fn one_line(s: &str, max: usize) -> String {
    let flat: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let words: Vec<&str> = flat.split_whitespace().collect();
    let joined = words.join(" ");
    if joined.chars().count() <= max {
        joined
    } else {
        joined.chars().take(max.saturating_sub(1)).collect::<String>() + "…"
    }
}

fn text_field(v: &Value, k: &str, max: usize) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(|s| one_line(s, max)).filter(|s| !s.is_empty())
}

/// The report for one event's input (`event` as the command line named it; the input's own name wins).
pub fn report_of(event: &str, input: &Value, var: &dyn Fn(&str) -> Option<String>, seq: u64) -> Option<Report> {
    let event = input.get("hook_event_name").and_then(Value::as_str).filter(|e| !e.is_empty()).unwrap_or(event);
    let session_id = input.get("session_id").and_then(Value::as_str).filter(|s| !s.is_empty())?;
    let in_herdr = var("HERDR_ENV").as_deref() == Some("1");
    let error_text =
        text_field(input, "error_details", MAX_TEXT).or_else(|| text_field(input, "last_assistant_message", MAX_TEXT));
    Some(Report {
        event: one_line(event, 64),
        session_id: one_line(session_id, 128),
        seq,
        cwd: text_field(input, "cwd", 1024),
        source: text_field(input, "source", 32),
        reason: text_field(input, "reason", 64),
        notification: text_field(input, "notification_type", 64),
        message: text_field(input, "message", MAX_TEXT),
        error: text_field(input, "error", 64),
        error_text: if event == "StopFailure" { error_text } else { None },
        tool: text_field(input, "tool_name", 128),
        subagent: text_field(input, "agent_id", 128),
        pane: var("HERDR_PANE_ID").filter(|p| in_herdr && !p.is_empty()).map(|p| one_line(&p, 64)),
        herdr_socket: var("HERDR_SOCKET_PATH").filter(|p| in_herdr && !p.is_empty()),
        node_pane: var("POINTMAN_PANE").filter(|p| !p.is_empty()).map(|p| one_line(&p, 64)),
        pid: None,
    })
}

fn unix_nanos() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0)
}

/// A process's parent and name.
#[cfg(target_os = "macos")]
fn parent_and_name(pid: u32) -> Option<(u32, String)> {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: proc_pidinfo writes at most `size` bytes into `info`
    let n = unsafe {
        libc::proc_pidinfo(
            pid as libc::c_int,
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdinfo).cast(),
            size,
        )
    };
    if n != size {
        return None;
    }
    let comm: Vec<u8> = info.pbi_comm.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect();
    Some((info.pbi_ppid, String::from_utf8_lossy(&comm).into_owned()))
}

#[cfg(not(target_os = "macos"))]
fn parent_and_name(pid: u32) -> Option<(u32, String)> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // `pid (comm) state ppid …`; comm may hold spaces and parentheses, so from the last ')'
    let (head, rest) = stat.rsplit_once(')')?;
    let comm = head.split_once('(')?.1.to_string();
    let ppid = rest.split_whitespace().nth(1)?.parse().ok()?;
    Some((ppid, comm))
}

/// Claude Code's pid: the hook's parent, or the parent's parent when that's the shell running the command.
fn claude_pid() -> Option<u32> {
    let parent = std::os::unix::process::parent_id();
    match parent_and_name(parent) {
        Some((grand, name)) if ["sh", "bash", "dash", "zsh"].contains(&name.trim_start_matches('-')) && grand > 1 => {
            Some(grand)
        }
        Some(_) => Some(parent),
        None => None,
    }
}

/// stdin, read whole (up to [`MAX_STDIN`]) within `within`; None when it took longer.
fn read_stdin(within: Duration) -> Option<Vec<u8>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = std::io::stdin().take(MAX_STDIN).read_to_end(&mut buf);
        let _ = tx.send(buf);
    });
    rx.recv_timeout(within).ok()
}

/// Sends one line to the node's socket and waits for its answer, all within `deadline`.
pub fn send(socket: &Path, line: &str, deadline: Instant) -> Result<String, String> {
    let left = |d: Instant| d.checked_duration_since(Instant::now()).filter(|l| !l.is_zero());
    let mut s = UnixStream::connect(socket).map_err(|e| format!("{}: {e}", socket.display()))?;
    let t = left(deadline).ok_or("out of time")?;
    s.set_write_timeout(Some(t)).map_err(|e| e.to_string())?;
    s.write_all(line.as_bytes()).and_then(|_| s.write_all(b"\n")).map_err(|e| e.to_string())?;
    let t = left(deadline).ok_or("out of time")?;
    s.set_read_timeout(Some(t)).map_err(|e| e.to_string())?;
    let mut answer = Vec::new();
    let mut byte = [0u8; 1024];
    loop {
        match s.read(&mut byte) {
            Ok(0) => break,
            Ok(n) => {
                answer.extend_from_slice(&byte[..n]);
                if answer.contains(&b'\n') || answer.len() > 64 * 1024 {
                    break;
                }
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(String::from_utf8_lossy(&answer).trim().to_string())
}

/// `pointman hook <Event>`: what Claude Code runs. Always 0, quickly, and nothing on stdout.
pub fn run(event: &str, socket: &Path) -> i32 {
    let start = Instant::now();
    let seq = unix_nanos();
    let deadline = start + DEADLINE;
    let Some(bytes) = read_stdin(Duration::from_millis(400)) else { return 0 };
    let Ok(input) = serde_json::from_slice::<Value>(&bytes) else { return 0 };
    let from_env = |k: &str| std::env::var(k).ok();
    let Some(mut report) = report_of(event, &input, &from_env, seq) else { return 0 };
    report.pid = claude_pid();
    let line = json!({"id": 1, "op": "session.report", "report": report}).to_string();
    if let Err(e) = send(socket, &line, deadline) {
        // the node isn't there (or is slow): nothing for Claude Code to see, only a note for whoever looks
        if std::env::var_os("POINTMAN_HOOK_DEBUG").is_some() {
            eprintln!("pointman hook {event}: {e}");
        }
    }
    0
}

// ------------------------------------------------------------------------------- settings

/// `'…'` for sh.
fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// The command Claude Code runs for an event. `socket` only when it isn't the default one.
pub fn command(exe: &Path, socket: Option<&Path>, event: &str) -> String {
    let mut c = format!("{} hook", quote(&exe.to_string_lossy()));
    if let Some(s) = socket {
        c.push_str(&format!(" --socket {}", quote(&s.to_string_lossy())));
    }
    format!("{c} {event} || true")
}

/// The socket to name in a command: None when it's the default (so a person's install and the node's match).
pub fn named_socket(socket: &Path) -> Option<&Path> {
    (socket != crate::config::default_socket()).then_some(socket)
}

/// The `hooks` settings: every event, its command, background for the ones on every tool call.
pub fn settings(exe: &Path, socket: Option<&Path>) -> Value {
    let mut hooks = Map::new();
    for event in EVENTS {
        let mut handler = json!({"type": "command", "command": command(exe, socket, event), "timeout": TIMEOUT_SECS});
        if ASYNC_EVENTS.contains(&event) {
            handler["async"] = json!(true);
        }
        hooks.insert(event.into(), json!([{"hooks": [handler]}]));
    }
    Value::Object(hooks)
}

/// A handler's command one of ours made: `'…pointman…' hook [--socket '…'] <Event> || true`.
pub fn is_ours(command: &str) -> bool {
    let Some((program, rest)) = command.split_once(" hook ") else { return false };
    let program = program.trim().trim_matches('\'');
    let base = Path::new(program).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    (base == "pointman-node" || base == "pointman") && rest.trim_end().ends_with("|| true")
}

/// Our hooks merged into a settings file's: ours replaced where they are, added where they aren't, everything
/// else as it was. True when something changed.
pub fn merge(settings: &mut Map<String, Value>, ours: &Value) -> Result<bool, String> {
    let before = Value::Object(settings.clone());
    remove_from(settings)?;
    let hooks = settings.entry("hooks").or_insert_with(|| json!({}));
    let Some(hooks) = hooks.as_object_mut() else {
        return Err("its \"hooks\" isn't an object: fix it by hand first".into());
    };
    for (event, groups) in ours.as_object().into_iter().flatten() {
        let list = hooks.entry(event.clone()).or_insert_with(|| json!([]));
        let Some(list) = list.as_array_mut() else {
            return Err(format!("its hooks.{event} isn't a list: fix it by hand first"));
        };
        list.extend(groups.as_array().into_iter().flatten().cloned());
    }
    Ok(Value::Object(settings.clone()) != before)
}

/// Our hooks taken out of a settings file's (a group left with no handlers goes, then an event with none, then
/// `hooks` if it's empty). True when something changed.
pub fn remove_from(settings: &mut Map<String, Value>) -> Result<bool, String> {
    let Some(hooks) = settings.get_mut("hooks") else { return Ok(false) };
    let Some(map) = hooks.as_object_mut() else {
        return Err("its \"hooks\" isn't an object: fix it by hand first".into());
    };
    let mut changed = false;
    for groups in map.values_mut() {
        let Some(list) = groups.as_array_mut() else { continue };
        for group in list.iter_mut() {
            let Some(handlers) = group.get_mut("hooks").and_then(Value::as_array_mut) else { continue };
            let n = handlers.len();
            handlers.retain(|h| !h.get("command").and_then(Value::as_str).is_some_and(is_ours));
            changed |= handlers.len() != n;
        }
        let n = list.len();
        list.retain(|g| g.get("hooks").and_then(Value::as_array).is_none_or(|h| !h.is_empty()));
        changed |= list.len() != n;
    }
    let n = map.len();
    map.retain(|_, g| g.as_array().is_none_or(|l| !l.is_empty()));
    changed |= map.len() != n;
    if map.is_empty() {
        settings.remove("hooks");
    }
    Ok(changed)
}

/// Whether a settings file has ours, for every event.
pub fn installed(settings: &Map<String, Value>) -> Vec<&'static str> {
    EVENTS
        .iter()
        .copied()
        .filter(|event| {
            settings
                .get("hooks")
                .and_then(|h| h.get(*event))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|g| g.get("hooks").and_then(Value::as_array))
                .flatten()
                .any(|h| h.get("command").and_then(Value::as_str).is_some_and(is_ours))
        })
        .collect()
}

/// The program a command names: the node's own path, as launchd starts it (it stays the node's across an
/// update), so a person's install and the node's sessions' settings say the same.
pub fn exe() -> PathBuf {
    crate::termkeep::node_exe()
}

/// `pointman hook install | remove | status`: Claude Code's hooks in `~/.claude/settings.json`, for a person's own
/// sessions (the node's have them already). Merged, never written over: others' hooks stay as they are.
pub fn cli(what: &str, file: &Path, socket: &Path) -> anyhow::Result<()> {
    use anyhow::anyhow;
    let mut settings = crate::permissions::read(file).map_err(|e| anyhow!(e))?;
    let shown = file.display();
    match what {
        "install" => {
            let ours = self::settings(&exe(), named_socket(socket));
            if merge(&mut settings, &ours).map_err(|e| anyhow!("{shown}: {e}"))? {
                crate::permissions::write(file, &settings).map_err(|e| anyhow!(e))?;
                println!("Claude Code's hooks are in {shown}: your sessions say what they're doing to this machine's");
                println!("node from their next start (blocked, a usage limit …), and herdr shows it");
            } else {
                println!("{shown} has them already");
            }
        }
        "remove" => {
            if remove_from(&mut settings).map_err(|e| anyhow!("{shown}: {e}"))? {
                crate::permissions::write(file, &settings).map_err(|e| anyhow!(e))?;
                println!("Pointman's hooks are out of {shown} (the rest is as it was)");
            } else {
                println!("{shown} doesn't have them");
            }
        }
        _ => {
            let have = installed(&settings);
            if have.len() == EVENTS.len() {
                println!("{shown} has Pointman's hooks: your own sessions report to this machine's node");
            } else if have.is_empty() {
                println!("{shown} doesn't have Pointman's hooks: `pointman hook install` adds them (the node's own sessions have them anyway)");
            } else {
                println!(
                    "{shown} has some of Pointman's hooks ({}): `pointman hook install` puts them all in",
                    have.join(", ")
                );
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env_of<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |k| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string())
    }

    #[test]
    fn a_report_takes_only_what_the_node_uses() {
        let input = json!({
            "session_id": "abc", "transcript_path": "/x/t.jsonl", "cwd": "/w", "hook_event_name": "Notification",
            "message": "Claude needs your\npermission to use Bash", "title": "Permission needed",
            "notification_type": "permission_prompt", "prompt": "never this", "tool_input": {"command": "rm -rf /"}
        });
        let env = env_of(&[("HERDR_ENV", "1"), ("HERDR_PANE_ID", "w9:p5"), ("HERDR_SOCKET_PATH", "/h/herdr.sock")]);
        let r = report_of("Notification", &input, &env, 7).unwrap();
        assert_eq!(r.event, "Notification");
        assert_eq!((r.session_id.as_str(), r.seq, r.cwd.as_deref()), ("abc", 7, Some("/w")));
        assert_eq!(r.notification.as_deref(), Some("permission_prompt"));
        assert_eq!(r.message.as_deref(), Some("Claude needs your permission to use Bash"));
        assert_eq!((r.pane.as_deref(), r.herdr_socket.as_deref()), (Some("w9:p5"), Some("/h/herdr.sock")));
        let line = serde_json::to_string(&r).unwrap();
        for never in ["never this", "rm -rf", "t.jsonl"] {
            assert!(!line.contains(never), "{line}");
        }
        // outside herdr (no HERDR_ENV), no pane; no session id, no report
        let r = report_of(
            "Stop",
            &json!({"session_id": "abc", "hook_event_name": "Stop"}),
            &env_of(&[("HERDR_PANE_ID", "w1:p1")]),
            1,
        )
        .unwrap();
        assert_eq!(r.pane, None);
        assert!(report_of("Stop", &json!({"hook_event_name": "Stop"}), &env_of(&[]), 1).is_none());
    }

    #[test]
    fn stop_failure_says_the_error_and_its_text() {
        let input = json!({"session_id": "s", "hook_event_name": "StopFailure", "error": "rate_limit",
                           "error_details": "429 Too Many Requests", "last_assistant_message": "API Error: Rate limit reached"});
        let r = report_of("StopFailure", &input, &env_of(&[]), 1).unwrap();
        assert_eq!((r.error.as_deref(), r.error_text.as_deref()), (Some("rate_limit"), Some("429 Too Many Requests")));
        let input = json!({"session_id": "s", "hook_event_name": "StopFailure", "error": "rate_limit",
                           "last_assistant_message": "Claude usage limit reached. Your limit will reset at 3pm (Europe/London)."});
        let r = report_of("StopFailure", &input, &env_of(&[]), 1).unwrap();
        assert!(r.error_text.unwrap().contains("reset at 3pm"));
        // a Stop's last message (Claude's reply) is never sent
        let input = json!({"session_id": "s", "hook_event_name": "Stop", "last_assistant_message": "the reply"});
        assert_eq!(report_of("Stop", &input, &env_of(&[]), 1).unwrap().error_text, None);
    }

    #[test]
    fn commands_end_true_and_name_the_socket_only_when_its_not_the_default() {
        let exe = Path::new("/Users/j/.local/bin/pointman-node");
        assert_eq!(command(exe, None, "Stop"), "'/Users/j/.local/bin/pointman-node' hook Stop || true");
        assert_eq!(
            command(Path::new("/a b/it's/pointman"), Some(Path::new("/s/node.sock")), "Stop"),
            r"'/a b/it'\''s/pointman' hook --socket '/s/node.sock' Stop || true"
        );
        assert_eq!(named_socket(&crate::config::default_socket()), None);
        assert!(named_socket(Path::new("/tmp/other.sock")).is_some());
        let s = settings(exe, None);
        assert_eq!(s.as_object().unwrap().keys().collect::<Vec<_>>(), EVENTS.iter().collect::<Vec<_>>());
        let stop = &s["Stop"][0]["hooks"][0];
        assert_eq!(
            (stop["type"].as_str(), stop["timeout"].as_u64(), stop.get("async")),
            (Some("command"), Some(3), None)
        );
        assert_eq!(s["PostToolUse"][0]["hooks"][0]["async"], true);
        assert!(s["Notification"][0].get("matcher").is_none(), "every notification type");
        for event in EVENTS {
            assert!(is_ours(s[event][0]["hooks"][0]["command"].as_str().unwrap()));
        }
        assert!(!is_ours("/Users/j/.claude/hooks/herdr-agent-state.sh session"));
        assert!(!is_ours("'/x/notpointman' hook Stop || true"));
        assert!(!is_ours("pointman hook Stop"), "without || true it isn't one of ours");
    }

    #[test]
    fn install_merges_and_remove_takes_only_ours() {
        let herdr = json!({"type": "command", "command": "/Users/j/.claude/hooks/herdr-agent-state.sh session"});
        let mut file: Map<String, Value> = serde_json::from_value(json!({
            "permissions": {"allow": ["Bash(ls:*)"]},
            "hooks": {"SessionStart": [{"hooks": [herdr.clone()]}], "PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "x"}]}]},
            "env": {"A": "1"}
        }))
        .unwrap();
        let ours = settings(Path::new("/Users/j/.local/bin/pointman-node"), None);
        assert!(merge(&mut file, &ours).unwrap());
        assert_eq!(installed(&file), EVENTS.to_vec());
        // herdr's hook and everything else stay
        assert_eq!(file["hooks"]["SessionStart"][0]["hooks"][0], herdr);
        assert_eq!(file["hooks"]["SessionStart"].as_array().unwrap().len(), 2);
        assert_eq!(file["permissions"]["allow"][0], "Bash(ls:*)");
        assert_eq!(file["hooks"]["PreToolUse"][0]["matcher"], "Bash");
        // again: nothing changes (an install from another path replaces ours, never doubles it)
        assert!(!merge(&mut file, &ours).unwrap());
        let moved = settings(Path::new("/opt/pointman/bin/pointman-node"), None);
        assert!(merge(&mut file, &moved).unwrap());
        assert_eq!(file["hooks"]["Stop"].as_array().unwrap().len(), 1);
        assert!(file["hooks"]["Stop"][0]["hooks"][0]["command"].as_str().unwrap().starts_with("'/opt/pointman"));
        // remove: only ours
        assert!(remove_from(&mut file).unwrap());
        assert!(installed(&file).is_empty());
        assert_eq!(file["hooks"]["SessionStart"], json!([{"hooks": [herdr]}]));
        assert!(file["hooks"].get("Stop").is_none());
        assert!(!remove_from(&mut file).unwrap());
        // a file with only ours loses its hooks altogether
        let mut only: Map<String, Value> = Map::new();
        merge(&mut only, &ours).unwrap();
        remove_from(&mut only).unwrap();
        assert!(only.is_empty());
        // a file whose hooks aren't an object is left alone
        let mut odd: Map<String, Value> = serde_json::from_value(json!({"hooks": []})).unwrap();
        assert!(merge(&mut odd, &ours).is_err());
    }

    #[test]
    fn the_hook_sends_one_line_and_waits_for_the_answer() {
        let dir = std::env::temp_dir().join(format!("pointman-hook-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("node.sock");
        let _ = std::fs::remove_file(&sock);
        let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let server = std::thread::spawn(move || {
            let (mut c, _) = listener.accept().unwrap();
            let mut line = Vec::new();
            let mut b = [0u8; 1];
            while c.read(&mut b).unwrap() == 1 && b[0] != b'\n' {
                line.push(b[0]);
            }
            c.write_all(b"{\"id\":1,\"ok\":true}\n").unwrap();
            String::from_utf8(line).unwrap()
        });
        let answer = send(&sock, r#"{"op":"session.report"}"#, Instant::now() + Duration::from_secs(2)).unwrap();
        assert_eq!(answer, r#"{"id":1,"ok":true}"#);
        assert_eq!(server.join().unwrap(), r#"{"op":"session.report"}"#);
        // no node: an error, at once
        let t = Instant::now();
        assert!(send(&dir.join("none.sock"), "x", Instant::now() + Duration::from_secs(2)).is_err());
        assert!(t.elapsed() < Duration::from_millis(200));
        // a node that never answers: given up on by the deadline
        let quiet = dir.join("quiet.sock");
        let _ = std::fs::remove_file(&quiet);
        let _l = std::os::unix::net::UnixListener::bind(&quiet).unwrap();
        let t = Instant::now();
        assert!(send(&quiet, "x", Instant::now() + Duration::from_millis(300)).is_err());
        assert!(t.elapsed() < Duration::from_millis(800));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn lines_are_one_line() {
        assert_eq!(one_line("a\n\tb\u{1b}[31m  c", 100), "a b [31m c");
        assert_eq!(one_line(&"x".repeat(10), 5), "xxxx…");
    }

    #[test]
    fn this_process_has_a_parent_with_a_name() {
        let (ppid, name) = parent_and_name(std::process::id()).unwrap();
        assert_eq!(ppid, std::os::unix::process::parent_id());
        assert!(!name.is_empty());
    }
}
