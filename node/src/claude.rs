//! Claude Code, as a harness the node runs agents on (harnessspec.rs): Anthropic's native build, a resident session in a
//! terminal with the board's channel or a run as `claude -p` with stream-json in and out, the node's MCP config file
//! (`--mcp-config`), its hooks and server rules in `--settings`, and a run that carries on in its session
//! (`--resume`) when it fails partway. A voice call's live session (VOICE-6) is a run whose words stream as they
//! come (`--include-partial-messages`) and whose turn a `control_request` interrupts.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{json, Value};

use crate::harnesses::{Harness, Search, Source};
use crate::harnessspec::{Check, HarnessSpec, CommandLine, Event, LiveEvent, McpVia, Outcome, Protocol, Session, SignIn};

/// Each interrupt's request id.
static INTERRUPTS: AtomicU64 = AtomicU64::new(0);

pub static HARNESS: Harness = Harness {
    name: "claude",
    npm: "@anthropic-ai/claude-code",
    label: "Claude Code",
    source: Source::Native,
    binaries: &["claude"],
};

pub struct Claude;

impl HarnessSpec for Claude {
    fn harness(&self) -> &'static Harness {
        &HARNESS
    }

    fn given(&self, search: &Search) -> Option<PathBuf> {
        search.claude.clone()
    }

    fn also_at(&self, search: &Search) -> Vec<PathBuf> {
        let mut places = Vec::new();
        if search.native_ours() {
            places.push(search.native_link()); // the native build the node installed, whatever PATH is
        }
        places.push(search.home.join(".claude/local/claude")); // Claude's own installer, before it moved
        places
    }

    fn sign_in(&self) -> SignIn {
        SignIn { how: "claude auth login", check: Check::ClaudeAuth, args: Some(&["auth", "login"]), device: None, again: None }
    }

    fn not_inherited(&self) -> &'static [&'static str] {
        &["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"]
    }

    fn resident(&self) -> bool {
        true
    }

    fn hooks(&self) -> bool {
        true
    }

    fn telemetry(&self) -> bool {
        true
    }

    fn carries_on(&self) -> bool {
        true
    }

    fn traced(&self) -> bool {
        true
    }

    fn live(&self) -> bool {
        true
    }

    fn mcp(&self) -> McpVia {
        McpVia::File
    }

    fn protocol(&self) -> Protocol {
        Protocol::ClaudeStream
    }

    /// wakes.rs's [`crate::wakes::argv`]: the prompt first, then only flags built there; the board's channel for a
    /// resident session.
    ///
    /// The node's guidance (persona, notes, behaviours) goes at the end of the system prompt, read fresh on every
    /// start and resume, rather than after each wake's prompt, where a resumed session took all of it in again with
    /// every wake (MB-1125: ~70k characters a wake). A `claude` too old for those flags gets it after the prompt.
    fn command(&self, s: &Session<'_>) -> Result<CommandLine, String> {
        let file = s.mcp_file.ok_or("no MCP config for Claude Code")?;
        let (settings, strict) = s.settings.map_or((None, false), |(v, strict)| (Some(v), strict));
        if s.guidance.is_empty() || !cfg!(unix) || !takes_guidance_file(s.bin) {
            let argv = crate::wakes::argv(s.bin, s.wake, file, settings, s.wake.resident, strict);
            return Ok(CommandLine { argv, env: Vec::new(), prompt: None });
        }
        let guidance = write_guidance(s.state_dir, &s.wake.handle, s.guidance)?;
        let wake = crate::wakes::Wake { prompt: s.asked.to_string(), ..s.wake.clone() };
        let mut argv = crate::wakes::argv(s.bin, &wake, file, settings, wake.resident, strict);
        argv.extend(system_file_args(&guidance));
        Ok(CommandLine { argv, env: Vec::new(), prompt: Some(wake.prompt) })
    }

    fn run_argv(&self, argv: Vec<String>) -> Vec<String> {
        print_argv(&argv)
    }

    fn keep(&self, logs: &Path, run: i64, argv: &[String]) -> i32 {
        crate::runs::keep_stream(logs, run, argv)
    }

    fn events(&self, line: &str) -> Vec<Event> {
        let Ok(v) = serde_json::from_str::<Value>(line) else { return Vec::new() };
        match v["type"].as_str() {
            Some("system") if v["subtype"] == "init" => {
                vec![Event::Started { session: v["session_id"].as_str().map(str::to_string) }]
            }
            Some("system") if v["subtype"] == "task_notification" => vec![Event::TaskEnded],
            Some("system") if v["subtype"] == "background_tasks_changed" => {
                vec![Event::Background { tasks: v["tasks"].as_array().map_or(0, Vec::len) }]
            }
            Some("assistant") => {
                let blocks = v["message"]["content"].as_array().map(Vec::as_slice).unwrap_or_default();
                let text: Vec<&str> =
                    blocks.iter().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect();
                let mut out = vec![Event::Message { text: text.join("\n") }];
                for block in blocks.iter().filter(|b| b["type"] == "tool_use") {
                    let now = crate::runs::step_text(block);
                    out.push(Event::ToolUse { activity: Some(now).filter(|n| !n.is_empty()) });
                }
                // the session's own calls, not a subagent's (its messages name the tool call it's in)
                let usage = &v["message"]["usage"];
                if usage.is_object() && v["parent_tool_use_id"].is_null() {
                    let tokens = ["input_tokens", "cache_read_input_tokens", "cache_creation_input_tokens"]
                        .iter()
                        .filter_map(|k| usage[k].as_u64())
                        .sum();
                    out.push(Event::Context { tokens });
                }
                out
            }
            Some("user")
                if v["parent_tool_use_id"].is_null()
                    && v["message"]["content"].as_array().is_some_and(|c| c.iter().any(|b| b["type"] == "tool_result")) =>
            {
                vec![Event::ToolResult]
            }
            Some("rate_limit_event") => vec![Event::Limit { info: v["rate_limit_info"].clone() }],
            Some("result") => vec![Event::Result(Outcome::of(&v))],
            _ => Vec::new(),
        }
    }

    /// Its last `rate_limit_event` (wake.py's last_limits): the last line that names one.
    fn last_limits(&self, log: &Path) -> Option<Value> {
        let text = std::fs::read_to_string(log).ok()?;
        let line = text.lines().rev().find(|l| l.contains("\"rate_limit_event\""))?;
        self.events(line).into_iter().find_map(|e| match e {
            Event::Limit { info } => Some(info).filter(|v| !v.is_null()),
            _ => None,
        })
    }

    fn session_of(&self, argv: &[String]) -> Option<(String, bool)> {
        let after = |flag: &str| argv.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone());
        after("--session-id").map(|id| (id, true)).or_else(|| after("--resume").map(|id| (id, false)))
    }

    /// `--session-id <id>` becomes `--resume <id>`.
    fn resumed(&self, argv: &[String]) -> Option<Vec<String>> {
        let mut a = argv.to_vec();
        if let Some(i) = a.iter().position(|x| x == "--session-id") {
            a[i] = "--resume".into();
        }
        a.windows(2).any(|w| w[0] == "--resume" && !w[1].starts_with('-')).then_some(a)
    }

    /// A session whose first run never started (stuck, 8 Oct) was never saved, and resuming it fails every time
    /// (patchbay, 5179 [5342]): `--resume` becomes `--session-id`.
    fn fresh(&self, argv: &[String]) -> Option<Vec<String>> {
        let mut a = argv.to_vec();
        let i = a.iter().position(|x| x == "--resume")?;
        a[i] = "--session-id".into();
        Some(a)
    }

    /// Claude Code's answer to a `--resume` of a session it never saved.
    fn never_saved(&self, said: &str) -> bool {
        said.contains("No conversation found with session ID")
    }

    /// Claude Code's session registry (moves.rs): one conversation is never open in two processes.
    fn open_elsewhere(&self, session_id: &str) -> Option<i64> {
        crate::moves::running(&crate::moves::claude_dir(), session_id)
    }

    fn live_posts_argv(&self, run: &[String]) -> Option<Vec<String>> {
        Some([run, &["--include-partial-messages".to_string()]].concat())
    }

    /// A resumed session sends the system prompt its first request recorded, whatever a later launch passes, unless
    /// the record is off: so the call's addition is taken only with `--system-prompt-snapshot off` (Claude Code
    /// 2.1.306, measured on mac-m4: "NONE" without it, the added word with it). Off records nothing, so the agent's
    /// next run resumes as before.
    /// Only the last `--append-system-prompt-file` is read (2.1.346), so the call's file, which has the wake's
    /// guidance in it, takes the wake's place.
    fn live_argv(&self, run: Vec<String>, system_file: Option<&Path>, effort: Option<&str>) -> Option<Vec<String>> {
        let mut a = run;
        a.push("--include-partial-messages".into());
        if let Some(f) = system_file {
            a = without_system_file(a);
            a.extend(system_file_args(f));
        }
        if let Some(e) = effort {
            a.extend(["--effort".into(), e.to_string()]);
        }
        if let Some(f) = system_file {
            a = quick_turns(a, &crate::moves::claude_dir().join("settings.json"), &f.with_extension("json"));
        }
        Some(a)
    }

    /// Its own words only: a subagent's (`parent_tool_use_id` set) are never spoken, and nor is its thinking.
    fn live_events(&self, line: &str) -> Vec<LiveEvent> {
        let Ok(v) = serde_json::from_str::<Value>(line) else { return Vec::new() };
        if !v["parent_tool_use_id"].is_null() {
            return Vec::new();
        }
        let text = |x: &Value| x.as_str().unwrap_or_default().to_string();
        match v["type"].as_str() {
            Some("stream_event") => {
                let e = &v["event"];
                match e["type"].as_str() {
                    Some("content_block_delta") if e["delta"]["type"] == "text_delta" => {
                        Some(text(&e["delta"]["text"]))
                            .filter(|t| !t.is_empty())
                            .map(LiveEvent::Text)
                            .into_iter()
                            .collect()
                    }
                    Some("content_block_start") if e["content_block"]["type"] == "tool_use" => {
                        let b = &e["content_block"];
                        vec![LiveEvent::ToolStart { id: text(&b["id"]), name: text(&b["name"]) }]
                    }
                    _ => Vec::new(),
                }
            }
            Some("assistant") => {
                let blocks = v["message"]["content"].as_array().map(Vec::as_slice).unwrap_or_default();
                blocks
                    .iter()
                    .filter(|b| b["type"] == "tool_use")
                    .map(|b| LiveEvent::ToolRuns {
                        id: text(&b["id"]),
                        name: text(&b["name"]),
                        text: crate::runs::called_text(&text(&b["name"]), &b["input"]),
                    })
                    .collect()
            }
            Some("user") => {
                let blocks = v["message"]["content"].as_array().map(Vec::as_slice).unwrap_or_default();
                blocks
                    .iter()
                    .filter(|b| b["type"] == "tool_result")
                    .map(|b| LiveEvent::ToolEnd { id: text(&b["tool_use_id"]) })
                    .collect()
            }
            Some("result") => vec![LiveEvent::Turn { text: text(&v["result"]), error: v["is_error"] == true }],
            _ => Vec::new(),
        }
    }

    fn interrupt_line(&self) -> Option<String> {
        let n = INTERRUPTS.fetch_add(1, Ordering::Relaxed) + 1;
        let id = format!("pointman-interrupt-{}-{n}", std::process::id());
        Some(json!({"type": "control_request", "request_id": id, "request": {"subtype": "interrupt"}}).to_string())
    }
}

/// `claude`'s flags for guidance at the end of the system prompt, read fresh on every request and resume: with the
/// snapshot on (its default), a resumed conversation sends the text its first request recorded, whatever the file
/// says now (checked with 2.1.346).
fn system_file_args(file: &Path) -> [String; 4] {
    let file = file.to_string_lossy().into_owned();
    ["--system-prompt-snapshot".into(), "off".into(), "--append-system-prompt-file".into(), file]
}

/// argv without the flags [`system_file_args`] adds.
fn without_system_file(argv: Vec<String>) -> Vec<String> {
    let mut out = Vec::with_capacity(argv.len());
    let mut it = argv.into_iter();
    while let Some(a) = it.next() {
        if a == "--system-prompt-snapshot" || a == "--append-system-prompt-file" {
            it.next();
        } else {
            out.push(a);
        }
    }
    out
}

/// The hooks a turn waits for before it asks the model, and before the next turn can start.
const TURN_HOOKS: [&str; 3] = ["SessionStart", "UserPromptSubmit", "Stop"];

/// A call's command line with no hook to wait for at each turn (VOICE-54: 3.2 s of a 4.3 s first word): the node's
/// own run in the background, and the person's aren't loaded. Claude Code can't leave out some of a file's hooks, so
/// when `person` (their settings.json) has any, all the rest of it goes in `file` with the node's settings, and their
/// own source is off (their CLAUDE.md with it); their skills come in as an added folder's. Their other hooks stay: one
/// may be a guard on tools.
fn quick_turns(argv: Vec<String>, person: &Path, file: &Path) -> Vec<String> {
    let mut a = argv;
    let Some(at) = a.iter().position(|x| x == "--settings").map(|i| i + 1) else { return a };
    let Some(mut ours) = a.get(at).and_then(|s| serde_json::from_str::<Value>(s).ok()) else { return a };
    for event in TURN_HOOKS {
        let groups = ours.pointer_mut(&format!("/hooks/{event}")).and_then(Value::as_array_mut);
        for group in groups.into_iter().flatten() {
            for hook in group["hooks"].as_array_mut().into_iter().flatten() {
                hook["async"] = json!(true);
            }
        }
    }
    let theirs = std::fs::read(person).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    a[at] = ours.to_string();
    let Some(mut all) = theirs.filter(|t| TURN_HOOKS.iter().any(|e| t["hooks"].get(e).is_some())) else { return a };
    if let Some(hooks) = all["hooks"].as_object_mut() {
        hooks.retain(|event, _| !TURN_HOOKS.contains(&event.as_str()));
    }
    for (key, value) in ours.as_object().into_iter().flatten().filter(|(k, _)| *k != "hooks") {
        // (their MCP servers allowed and denied, joined with ours as Claude Code joins its sources' lists)
        match (all.get_mut(key).and_then(Value::as_array_mut), value.as_array()) {
            (Some(both), Some(more)) => {
                let new: Vec<Value> = more.iter().filter(|v| !both.contains(v)).cloned().collect();
                both.extend(new);
            }
            _ => all[key] = value.clone(),
        }
    }
    for (event, groups) in ours["hooks"].as_object().into_iter().flatten() {
        let mut both = all["hooks"][event].as_array().cloned().unwrap_or_default();
        both.extend(groups.as_array().cloned().unwrap_or_default());
        all["hooks"][event] = json!(both);
    }
    match write_private(file, &all.to_string()) {
        Ok(()) => {
            a[at] = file.to_string_lossy().into_owned();
            a.extend(["--setting-sources".into(), "project,local".into()]);
            a.extend(with_skills(person, file).map(|dir| format!("--add-dir={}", dir.display())));
        }
        Err(e) => tracing::warn!("a call's settings: {e}: its turns wait for the person's hooks"),
    }
    a
}

/// A folder whose skills are the person's: `person-skills/.claude/skills` beside `file`, a link to the `skills` beside
/// their `person` settings, the same one for every call. None when they have none.
#[cfg(unix)]
fn with_skills(person: &Path, file: &Path) -> Option<PathBuf> {
    let theirs = person.with_file_name("skills");
    let dir = file.with_file_name("person-skills");
    let link = dir.join(".claude/skills");
    if !theirs.is_dir() {
        return None;
    }
    if std::fs::read_link(&link).ok().as_ref() != Some(&theirs) {
        let _ = std::fs::remove_file(&link);
        std::fs::create_dir_all(dir.join(".claude")).and_then(|()| std::os::unix::fs::symlink(&theirs, &link)).ok()?;
    }
    Some(dir)
}

#[cfg(not(unix))]
fn with_skills(_: &Path, _: &Path) -> Option<PathBuf> {
    None
}

/// Whether this `claude` takes [`system_file_args`]: 2.1.299 on do; 2.1.250 refuses `--system-prompt-snapshot` and
/// doesn't start. From its `--help`, once per binary (again when it's replaced).
pub fn takes_guidance_file(bin: &Path) -> bool {
    use std::collections::BTreeMap;
    use std::sync::Mutex;
    type Seen = BTreeMap<(PathBuf, Option<std::time::SystemTime>), bool>;
    static SEEN: Mutex<Seen> = Mutex::new(BTreeMap::new());
    let key = (bin.to_path_buf(), std::fs::metadata(bin).and_then(|m| m.modified()).ok());
    if let Some(&takes) = SEEN.lock().unwrap().get(&key) {
        return takes;
    }
    let takes = std::process::Command::new(bin)
        .arg("--help")
        .stdin(std::process::Stdio::null())
        .output()
        .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).contains("--system-prompt-snapshot"));
    SEEN.lock().unwrap().insert(key, takes);
    takes
}

/// The agent's guidance, owner-only (its notes are the workspace's): `<state>/guidance/<handle>.md`.
#[cfg(unix)]
fn write_guidance(state_dir: &Path, handle: &str, text: &str) -> Result<PathBuf, String> {
    use std::os::unix::fs::DirBuilderExt;
    let dir = state_dir.join("guidance");
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{handle}.md"));
    write_private(&path, text).map_err(|e| format!("writing @{handle}'s guidance: {e}"))?;
    Ok(path)
}

/// An owner-only file, written whole before it's renamed into place, so a session starting meanwhile never reads half
/// of it.
#[cfg(unix)]
fn write_private(path: &Path, text: &str) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let tmp = path.with_file_name(format!(".{name}.{}", std::process::id()));
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(|e| e.to_string())?;
    f.write_all(text.as_bytes()).and_then(|()| std::fs::rename(&tmp, path)).map_err(|e| e.to_string())
}

#[cfg(not(unix))]
fn write_private(_: &Path, _: &str) -> Result<(), String> {
    Err("owner-only files aren't there on Windows yet".into())
}

/// Windows: owner-only files aren't there yet (MB-361), so its guidance stays after the prompt.
#[cfg(not(unix))]
fn write_guidance(_: &Path, handle: &str, _: &str) -> Result<PathBuf, String> {
    Err(format!("@{handle}'s guidance as a file isn't there on Windows yet"))
}

/// The `-p` command line from a resident one (`wakes::argv`, prompt first): stream-json in and out.
pub fn print_argv(resident: &[String]) -> Vec<String> {
    let mut a = vec![resident[0].clone()];
    a.extend(["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose"].map(String::from));
    // each prompt in the log where the session read it, so a run's trace is its log alone (traces.rs, MB-669)
    a.push("--replay-user-messages".into());
    a.extend(resident.iter().skip(2).cloned());
    a
}

/// The context a conversation's last model call read, from its transcript (MB-897): its last line of the session's
/// own (not a subagent's) with a call's usage, its input, cache reads and cache writes, as `Event::Context` counts a
/// run's (MB-684). A resident session's run ends with it, so core starts the next one fresh past 200k. Reads the
/// file's last MiB, then its last 16: a transcript grows to hundreds of MB. None when no such line is there.
pub fn last_context(transcript: &Path) -> Option<u64> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(transcript).ok()?;
    let len = f.metadata().ok()?.len();
    for window in [1u64 << 20, 16 << 20] {
        let start = len.saturating_sub(window);
        f.seek(SeekFrom::Start(start)).ok()?;
        let mut buf = Vec::new();
        f.read_to_end(&mut buf).ok()?;
        let lines: Vec<&[u8]> = buf.split(|b| *b == b'\n').collect();
        let whole = if start > 0 { &lines[1..] } else { &lines[..] }; // the first may start mid-line
        if let Some(tokens) = whole.iter().rev().find_map(|l| context_line(l)) {
            return Some(tokens);
        }
        if start == 0 {
            break;
        }
    }
    None
}

/// The context a conversation's first model call read, from its transcript's top (MB-1135): what the session started
/// at (its prompt, tools and CLAUDE.md) before any work. Core lets one that started above 200k grow 200k past its
/// start before the next wake starts fresh, and holds one that started small to 200k however big its first run
/// ended. Reads its first 16 MiB. None when no such line is there.
pub fn first_context(transcript: &Path) -> Option<u64> {
    use std::io::{BufRead, Read};
    let f = std::fs::File::open(transcript).ok()?;
    std::io::BufReader::new(f.take(16 << 20)).split(b'\n').map_while(Result::ok).find_map(|l| context_line(&l))
}

/// One transcript line's context, when it's a model call of the session's own: not a subagent's (`isSidechain`), nor
/// one Claude Code wrote itself with no usage (an interrupted turn's, all zeros).
fn context_line(line: &[u8]) -> Option<u64> {
    if !line.windows(11).any(|w| w == b"\"assistant\"") {
        return None; // most lines, unparsed
    }
    let v: Value = serde_json::from_slice(line).ok()?;
    if v["type"] != "assistant" || v["isSidechain"] == true {
        return None;
    }
    let usage = &v["message"]["usage"];
    let tokens: u64 = ["input_tokens", "cache_read_input_tokens", "cache_creation_input_tokens"]
        .iter()
        .filter_map(|k| usage[k].as_u64())
        .sum();
    (tokens > 0).then_some(tokens)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fake `claude` whose `--help` lists the snapshot flag (2.1.299 on) or doesn't (2.1.250).
    #[cfg(unix)]
    fn fake_claude(dir: &Path, new: bool) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(dir).unwrap();
        let bin = dir.join("claude");
        let help = if new { "  --system-prompt-snapshot <on|off>  Record the system prompt" } else { "  --settings <file>" };
        std::fs::write(&bin, format!("#!/bin/sh\necho '{help}'\n")).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        bin
    }

    #[cfg(unix)]
    fn command_for(bin: &Path, state: &Path, how: &str, guidance: &str) -> CommandLine {
        let wake = crate::wakes::parse_wake(&json!({"run_id": 1, "handle": "scene", "channel": 9, "folder": "/w",
            "harness": "claude", "session": {"id": "3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c", "how": how},
            "prompt": format!("Hi.\n\n{guidance}")}))
        .unwrap();
        let s = Session {
            wake: &wake,
            bin,
            state_dir: state,
            servers: &json!({}),
            mcp_file: Some(Path::new("/s/mcp/scene.json")),
            settings: None,
            asked: "Hi.",
            guidance,
        };
        Claude.command(&s).unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn the_guidance_goes_to_the_system_prompt_and_a_resume_reads_it_as_it_is_now() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("mb-claude-guidance-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bin = fake_claude(&dir.join("new"), true);
        let line = command_for(&bin, &dir, "new", "# Browser\n\nDrive it.");
        let file = dir.join("guidance/scene.md");
        // the prompt alone; the same words as before, in the file, read fresh on every request (no snapshot)
        assert_eq!((line.argv[1].as_str(), line.prompt.as_deref()), ("Hi.", Some("Hi.")));
        let tail = ["--system-prompt-snapshot", "off", "--append-system-prompt-file", file.to_str().unwrap()];
        assert_eq!(line.argv[line.argv.len() - 4..], tail);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "# Browser\n\nDrive it.");
        let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "its notes are the workspace's");
        // an extension updated before the next wake: the resumed session is given what's installed now
        let again = command_for(&bin, &dir, "resume", "# Browser\n\nDrive it, v2.");
        assert!(again.argv.contains(&"--resume".to_string()) && again.argv[again.argv.len() - 4..] == tail);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "# Browser\n\nDrive it, v2.");
        // a `claude` too old for the flags would refuse to start: it gets the guidance after the prompt, as before
        let old = fake_claude(&dir.join("old"), false);
        let line = command_for(&old, &dir, "new", "# Browser\n\nDrive it.");
        assert_eq!((line.argv[1].as_str(), line.prompt), ("Hi.\n\n# Browser\n\nDrive it.", None));
        assert!(!line.argv.iter().any(|a| a.starts_with("--system-prompt") || a.starts_with("--append-system")));
        // nothing to add: nothing written, nothing passed
        let bare = command_for(&bin, &dir.join("bare"), "new", "");
        assert!(bare.prompt.is_none() && !dir.join("bare/guidance").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_calls_system_file_takes_the_place_of_the_wakes() {
        let wake = ["claude", "-p", "--resume", "3b64", "--system-prompt-snapshot", "off"];
        let wake = a(&[&wake[..], &["--append-system-prompt-file", "/g/scene.md"]].concat());
        let live = Claude.live_argv(wake, Some(Path::new("/l/run-7.system.md")), None).unwrap();
        let call = ["claude", "-p", "--resume", "3b64", "--include-partial-messages", "--system-prompt-snapshot"];
        let call = a(&[&call[..], &["off", "--append-system-prompt-file", "/l/run-7.system.md"]].concat());
        assert_eq!(live, call, "only the last file is read (2.1.346): one, the call's");
    }

    #[cfg(unix)]
    #[test]
    fn a_calls_turns_wait_for_no_hook_and_keep_the_persons_guards() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("voice54-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (person, file) = (dir.join("settings.json"), dir.join("run-7.system.json"));
        let hook = |c: &str| json!([{"hooks": [{"type": "command", "command": c}]}]);
        let server = |n: &str| json!({"serverName": n});
        let ours = json!({"allowedMcpServers": [server("pointman")], "deniedMcpServers": [server("a"), server("b")],
                          "hooks": {"Stop": hook("node"), "PreToolUse": hook("node")}});
        let argv = a(&["claude", "-p", "--settings", &ours.to_string()]);
        let quick = json!([{"hooks": [{"type": "command", "command": "node", "async": true}]}]);

        // no settings of theirs, or none with a turn's hooks: theirs load as ever, and ours don't hold a turn
        for theirs in [None, Some(json!({"hooks": {"PreToolUse": hook("guard")}}))] {
            if let Some(t) = theirs {
                std::fs::write(&person, t.to_string()).unwrap();
            }
            let got = quick_turns(argv.clone(), &person, &file);
            let set: Value = serde_json::from_str(&got[3]).unwrap();
            assert_eq!((got.len(), &set["hooks"]["Stop"], file.exists()), (4, &quick, false));
        }

        let theirs = json!({"model": "opus", "env": {"KEY": "secret"}, "deniedMcpServers": [server("theirs"), server("a")],
                            "hooks": {"UserPromptSubmit": hook("slow"), "Stop": hook("slow"), "PreToolUse": hook("guard")}});
        std::fs::write(&person, theirs.to_string()).unwrap();
        let got = quick_turns(argv.clone(), &person, &file);
        assert_eq!(got[3..], a(&[file.to_str().unwrap(), "--setting-sources", "project,local"]));
        // their skills too, once they have some, by one link however many calls
        std::fs::create_dir_all(dir.join("skills/sheep")).unwrap();
        for _ in 0..2 {
            let got = quick_turns(argv.clone(), &person, &file);
            assert_eq!(got.last().unwrap(), &format!("--add-dir={}", dir.join("person-skills").display()));
            assert!(dir.join("person-skills/.claude/skills/sheep").is_dir());
        }
        let set: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        let tools = json!([hook("guard")[0], hook("node")[0]]);
        assert_eq!(
            set,
            json!({"model": "opus", "env": {"KEY": "secret"}, "allowedMcpServers": [server("pointman")],
                   "deniedMcpServers": [server("theirs"), server("a"), server("b")],
                   "hooks": {"Stop": quick, "PreToolUse": tools}})
        );
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600, "it may hold their keys");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// MB-897: a resident session's size, from its transcript's end: the session's own last call, not a subagent's
    /// nor a zero one Claude Code wrote itself, and found past a MiB of later lines.
    #[test]
    fn a_transcript_says_its_last_calls_context() {
        let dir = std::env::temp_dir().join(format!("mb897-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let call = |input: u64, read: u64, side: bool| {
            json!({"type": "assistant", "isSidechain": side, "message": {"role": "assistant", "content": [],
                   "usage": {"input_tokens": input, "cache_read_input_tokens": read,
                             "cache_creation_input_tokens": 500, "output_tokens": 90}}})
            .to_string()
        };
        let zero = json!({"type": "assistant", "isSidechain": false, "message": {"model": "<synthetic>",
                          "usage": {"input_tokens": 0, "output_tokens": 0}}})
        .to_string();
        let user = json!({"type": "user", "message": {"role": "user", "content": "go"}}).to_string();
        let t = dir.join("a.jsonl");
        std::fs::write(
            &t,
            [call(10, 100_000, false), call(6, 240_000, false), call(5, 7_000, true), zero.clone(), user.clone()]
                .join("\n")
                + "\n",
        )
        .unwrap();
        assert_eq!(last_context(&t), Some(240_506), "the session's last call, not the subagent's or the zero one");
        // MB-1135: and its start, its first call of its own (a subagent's or a zero one before it isn't)
        std::fs::write(
            &t,
            [user.clone(), zero.clone(), call(5, 7_000, true), call(10, 315_000, false), call(6, 400_000, false)]
                .join("\n"),
        )
        .unwrap();
        assert_eq!(first_context(&t), Some(315_510));
        // its last call more than a MiB from the end: a big tool result after it
        let big = json!({"type": "user", "message": {"content": "x".repeat(3 << 20)}}).to_string();
        std::fs::write(&t, [call(6, 950_000, false), big, user].join("\n") + "\n").unwrap();
        assert_eq!(last_context(&t), Some(950_506));
        std::fs::write(&t, zero + "\n").unwrap();
        assert_eq!(last_context(&t), None, "no call of its own");
        assert_eq!(last_context(&dir.join("none.jsonl")), None);
        assert_eq!(first_context(&t), None, "no call of its own");
        assert_eq!(first_context(&dir.join("none.jsonl")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_run_carries_on_by_resuming_its_session() {
        assert_eq!(
            Claude.resumed(&a(&["claude", "-p", "--session-id", "3b64", "--model", "opus"])),
            Some(a(&["claude", "-p", "--resume", "3b64", "--model", "opus"]))
        );
        assert_eq!(
            Claude.resumed(&a(&["claude", "-p", "--resume", "3b64"])),
            Some(a(&["claude", "-p", "--resume", "3b64"]))
        );
        assert_eq!(Claude.resumed(&a(&["claude", "-p"])), None); // no session to carry on
        assert_eq!(Claude.fresh(&a(&["claude", "--resume", "3b64"])), Some(a(&["claude", "--session-id", "3b64"])));
        assert_eq!(Claude.session_of(&a(&["claude", "--session-id", "3b64"])), Some(("3b64".into(), true)));
        assert_eq!(Claude.session_of(&a(&["claude", "--resume", "3b64"])), Some(("3b64".into(), false)));
        assert_eq!(Claude.session_of(&a(&["claude", "-p"])), None);
    }

    #[test]
    fn the_print_command_line_is_the_residents_without_its_prompt() {
        let resident = a(&[
            "/c/claude",
            "You are @scene",
            "--permission-mode",
            "auto",
            "--mcp-config",
            "/m.json",
            "--resume",
            "id",
        ]);
        assert_eq!(
            Claude.run_argv(resident),
            [
                "/c/claude",
                "-p",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--verbose",
                "--replay-user-messages",
                "--permission-mode",
                "auto",
                "--mcp-config",
                "/m.json",
                "--resume",
                "id"
            ]
        );
    }

    #[test]
    fn its_stream_as_events() {
        let tools = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"On it."},
            {"type":"tool_use","name":"Read","input":{"file_path":"/x/wake.py"}},{"type":"tool_use","name":"","input":{}}]}}"#;
        assert_eq!(
            Claude.events(&tools.replace('\n', "")),
            [
                Event::Message { text: "On it.".into() },
                Event::ToolUse { activity: Some("Reading wake.py".into()) },
                Event::ToolUse { activity: None }
            ]
        );
        assert_eq!(
            Claude.events(r#"{"type":"system","subtype":"init","session_id":"3b64"}"#),
            [Event::Started { session: Some("3b64".into()) }]
        );
        assert_eq!(
            Claude.events(
                r#"{"type":"result","is_error":false,"result":"Done.","total_cost_usd":0.5,"session_id":"3b64"}"#
            ),
            [Event::Result(Outcome {
                error: false,
                text: "Done.".into(),
                cost: Some(0.5),
                session: Some("3b64".into())
            })]
        );
        assert!(Claude.events("not json").is_empty());
        assert!(Claude.never_saved("No conversation found with session ID: 3b64"));
    }

    /// A prompt `--replay-user-messages` echoes (MB-669) says nothing to a live session's extension: not words, not a
    /// tool's end; and nothing to a run's steps.
    #[test]
    fn a_replayed_prompt_is_no_live_event() {
        let lines = [
            r#"{"type":"user","message":{"role":"user","content":"Say hi"},"parent_tool_use_id":null,"isReplay":true}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"Look"},{"type":"image","source":{"type":"base64","media_type":"image/jpeg","data":"AAAA"}}]},"parent_tool_use_id":null,"isReplay":true}"#,
        ];
        for line in lines {
            assert!(Claude.live_events(line).is_empty(), "{line}");
            assert!(Claude.events(line).is_empty(), "{line}");
        }
    }

    /// MB-684: each of the session's own model calls says the context it read; a subagent's calls don't count.
    #[test]
    fn its_calls_say_their_context() {
        let call = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"On it."}],"usage":
            {"input_tokens":6,"cache_read_input_tokens":240000,"cache_creation_input_tokens":1500,"output_tokens":90}},
            "parent_tool_use_id":null}"#;
        assert_eq!(
            Claude.events(&call.replace('\n', "")),
            [Event::Message { text: "On it.".into() }, Event::Context { tokens: 241_506 }]
        );
        let sub = call.replace('\n', "").replace(r#""parent_tool_use_id":null"#, r#""parent_tool_use_id":"toolu_09""#);
        assert_eq!(Claude.events(&sub), [Event::Message { text: "On it.".into() }]);
    }

    /// Lines as Claude Code 2.1.306 wrote them with `--include-partial-messages` (mac-m4, 22 Oct).
    #[test]
    fn a_live_sessions_stream_as_it_goes() {
        let lines = [
            r#"{"type":"stream_event","event":{"type":"message_start","message":{"role":"assistant","content":[]}},"parent_tool_use_id":null}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"Hmm"}},"parent_tool_use_id":null}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"Hi there!"}},"parent_tool_use_id":null}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"toolu_01","name":"Bash","input":{}}},"parent_tool_use_id":null}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Hi there!"}]},"parent_tool_use_id":null}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_01","name":"Bash","input":{"command":"cat ~/.netrc","description":"Read the login"}}]},"parent_tool_use_id":null}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_10","name":"Bash","input":{}}]},"parent_tool_use_id":"toolu_09"}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"a subagent's"}},"parent_tool_use_id":"toolu_09"}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"toolu_01","type":"tool_result","content":"done"}]},"parent_tool_use_id":null}"#,
            r#"{"type":"result","subtype":"success","is_error":false,"result":"Hi there! Done.","stop_reason":"end_turn"}"#,
            r#"{"type":"result","subtype":"error_during_execution","is_error":true,"stop_reason":null,"total_cost_usd":0}"#,
        ];
        let said: Vec<LiveEvent> = lines.iter().flat_map(|l| Claude.live_events(l)).collect();
        assert_eq!(
            said,
            [
                LiveEvent::Text("Hi there!".into()),
                LiveEvent::ToolStart { id: "toolu_01".into(), name: "Bash".into() },
                LiveEvent::ToolRuns { id: "toolu_01".into(), name: "Bash".into(), text: "Ran a command".into() },
                LiveEvent::ToolEnd { id: "toolu_01".into() },
                LiveEvent::Turn { text: "Hi there! Done.".into(), error: false },
                LiveEvent::Turn { text: "".into(), error: true },
            ],
            "its words and tools, never its thinking, a subagent's words, or the whole message again"
        );
        let live = Claude.live_argv(
            a(&["claude", "-p", "--resume", "3b64"]),
            Some(Path::new("/l/run-7.system.md")),
            Some("low"),
        );
        assert_eq!(
            live.unwrap(),
            a(&[
                "claude",
                "-p",
                "--resume",
                "3b64",
                "--include-partial-messages",
                "--system-prompt-snapshot",
                "off",
                "--append-system-prompt-file",
                "/l/run-7.system.md",
                "--effort",
                "low"
            ])
        );
        let i: Value = serde_json::from_str(&Claude.interrupt_line().unwrap()).unwrap();
        assert_eq!(
            (i["type"].as_str(), i["request"]["subtype"].as_str()),
            (Some("control_request"), Some("interrupt"))
        );
        assert_ne!(Claude.interrupt_line(), Claude.interrupt_line(), "each its own request id");
        assert!(Claude.live());
    }
}
