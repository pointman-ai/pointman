//! A stand-in for `claude` in the node's resident session tests (tests/sessions.rs), which compile it into a file
//! named `claude`.
//!
//!     claude [--ask] [FIRST PROMPT] [claude's flags...]
//!
//! - Writes how it was started to `.standin-launch.json` in its folder (argv, MB_RUN_ID, PATH, POINTMAN_PANE), and
//!   what it says to `.standin-said` there too, a line at a time (the tests read that, not its screen).
//! - Runs Claude Code's hooks as Claude Code does, from the `--settings` the node gives it (hooks.rs): SessionStart
//!   once it's past its questions, UserPromptSubmit and Stop around each turn, SessionEnd as it exits, each with
//!   its session id (`--session-id` or `--resume`) on stdin.
//! - A first prompt of `die`: exits before it works.
//! - Turns bracketed paste on, as Claude Code does, so a prompt of several lines is one paste.
//! - With `--ask`, or a `.standin-ask` file in its folder: shows Claude Code 2.1.284's trust dialog word for word and
//!   waits; any line answers it (the node never should).
//! - With `--resume` and a `.standin-unsaved` file in its folder: says Claude Code has no such conversation and
//!   exits, as for a session that was never saved.
//! - With `--dangerously-load-development-channels`: shows Claude Code 2.1.284's dialog about it as it draws it (its
//!   cursor on "I am using this for local development") and waits; Enter goes on (the node answers it), anything
//!   else is "Exit".
//! - Takes the first prompt and each one typed in as a turn: working for a moment, a line saying how long the prompt
//!   was (never its text), then idle. The prompt `exit` (or `/exit`) ends it with 0, as `/exit` ends Claude Code.
//!   `tool <ms>` is a turn with one tool call that long (PreToolUse, then PostToolUse); `hang` says nothing more after
//!   its UserPromptSubmit, as a session stuck mid-turn (MB-941).
//! - With a `.standin-silent` file in its folder: shows one line and waits for good, no hook run, as a session left
//!   at its start that never takes its prompt (MB-941).
//! - With a `.standin-box` file in its folder: draws Claude Code's prompt box, empty, each time it's idle (what a
//!   restart looks for: nobody typing in it).
//! - Draws what it has said again, whole, when its terminal is resized (SIGWINCH), as Claude Code does: a node that
//!   takes up its keeper after a restart has it redraw so.
//! - With `--pane` (tests/terminals.rs): a screen a test draws instead. It shows `.standin-screen` (ANSI and all),
//!   again each time the file changes, keeps every byte typed into it in `.standin-typed`, raw, and exits (0) once
//!   `.standin-exit` is there. Only SessionStart and SessionEnd are its hooks: the test says the rest.

use std::io::{BufRead, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

/// Its terminal was resized: draw again.
static WINCH: AtomicBool = AtomicBool::new(false);
/// What it has said, its screen: drawn again on a resize.
static SHOWN: Mutex<String> = Mutex::new(String::new());
const SIGWINCH: i32 = 28; // macOS and Linux alike

extern "C" {
    fn signal(sig: i32, handler: extern "C" fn(i32)) -> usize;
}

extern "C" fn on_winch(_: i32) {
    WINCH.store(true, Ordering::SeqCst);
}

/// A resize draws what it has said again, whole (in raw mode, each line's start too).
fn redraws(raw: bool) {
    // SAFETY: the handler only stores to an atomic
    unsafe { signal(SIGWINCH, on_winch) };
    std::thread::spawn(move || loop {
        if WINCH.swap(false, Ordering::SeqCst) {
            let shown = SHOWN.lock().unwrap().clone();
            let shown = if raw { shown.replace('\n', "\r\n") } else { shown };
            let mut out = std::io::stdout();
            let _ = write!(out, "\x1b[2J\x1b[H{shown}");
            let _ = out.flush();
        }
        std::thread::sleep(Duration::from_millis(30));
    });
}

const PASTE_START: &str = "\x1b[200~";
const PASTE_END: &str = "\x1b[201~";

fn json_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A JSON string's text, from just after its opening quote; and what follows its closing one.
fn json_string(s: &str) -> Option<(String, &str)> {
    let mut out = String::new();
    let mut chars = s.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return Some((out, &s[i + 1..])),
            '\\' => match chars.next()?.1 {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'u' => {
                    let hex: String = (0..4).filter_map(|_| chars.next().map(|(_, h)| h)).collect();
                    out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
                }
                other => out.push(other),
            },
            c => out.push(c),
        }
    }
    None
}

/// The command Claude Code would run for a hook `event`: from `--settings`, as the node gives it.
fn hook_command(event: &str) -> Option<String> {
    let all: Vec<String> = std::env::args().collect();
    let settings = all.windows(2).find(|w| w[0] == "--settings").map(|w| w[1].clone())?;
    let mut rest = settings.as_str();
    while let Some(at) = rest.find("\"command\":\"") {
        let (cmd, after) = json_string(&rest[at + 11..])?;
        if cmd.ends_with(" SessionStart || true") {
            return Some(cmd.replace(" SessionStart || true", &format!(" {event} || true")));
        }
        rest = after;
    }
    None
}

fn session_id() -> String {
    let all: Vec<String> = std::env::args().collect();
    all.windows(2)
        .find(|w| w[0] == "--session-id" || w[0] == "--resume")
        .map(|w| w[1].clone())
        .unwrap_or_else(|| "standin".into())
}

/// One of Claude Code's hooks, run as Claude Code runs it (and waited for).
fn hook(event: &str) {
    let Some(cmd) = hook_command(event) else { return };
    let cwd = std::env::current_dir().map(|p| p.display().to_string()).unwrap_or_default();
    let input = format!(
        "{{\"session_id\":{},\"hook_event_name\":{},\"cwd\":{}}}",
        json_str(&session_id()),
        json_str(event),
        json_str(&cwd)
    );
    let Ok(mut child) = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(cmd)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    else {
        return;
    };
    if let Some(mut i) = child.stdin.take() {
        let _ = i.write_all(input.as_bytes());
    }
    let _ = child.wait();
}

fn say(s: &str) {
    let mut out = std::io::stdout();
    let _ = writeln!(out, "{s}");
    let _ = out.flush();
    {
        let mut shown = SHOWN.lock().unwrap();
        shown.push_str(s);
        shown.push('\n');
        let lines: Vec<&str> = shown.lines().collect();
        if lines.len() > 30 {
            *shown = lines[lines.len() - 30..].join("\n") + "\n";
        }
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(".standin-said") {
        let _ = writeln!(f, "{s}");
    }
}

/// Waiting for a prompt: idle, with Claude Code's prompt box drawn empty below when `.standin-box` asks.
fn idle() {
    if std::path::Path::new(".standin-box").exists() {
        let rule = "─".repeat(40);
        say(&format!("{rule}\n❯ \n{rule}"));
    }
}

/// `--pane`: a screen the test draws, and what's typed kept as it comes.
fn pane() -> ! {
    let _ = std::process::Command::new("stty").args(["raw", "-echo"]).status();
    // SAFETY: the handler only stores to an atomic
    unsafe { signal(SIGWINCH, on_winch) };
    hook("SessionStart");
    std::thread::spawn(|| {
        let mut buf = [0u8; 4096];
        let mut stdin = std::io::stdin();
        while let Ok(n @ 1..) = stdin.read(&mut buf) {
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(".standin-typed") {
                let _ = f.write_all(&buf[..n]);
            }
        }
    });
    let mut last = None;
    loop {
        if std::path::Path::new(".standin-exit").exists() {
            hook("SessionEnd");
            std::process::exit(0);
        }
        let now = std::fs::read_to_string(".standin-screen").unwrap_or_default();
        if last.as_ref() != Some(&now) || WINCH.swap(false, Ordering::SeqCst) {
            let mut out = std::io::stdout();
            let _ = write!(out, "\x1b[2J\x1b[H{}", now.replace('\n', "\r\n"));
            let _ = out.flush();
            last = Some(now);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn main() {
    let all: Vec<String> = std::env::args().collect();
    if all.iter().any(|a| a == "--pane") {
        pane();
    }
    let cwd = std::env::current_dir().map(|p| p.display().to_string()).unwrap_or_default();
    let run = std::env::var("MB_RUN_ID").ok();
    let pane = std::env::var("POINTMAN_PANE").ok();
    let launch = format!(
        "{{\"argv\": [{}], \"run\": {}, \"path\": {}, \"pane\": {}}}",
        all.iter().map(|a| json_str(a)).collect::<Vec<_>>().join(", "),
        run.as_deref().map(json_str).unwrap_or_else(|| "null".into()),
        json_str(&std::env::var("PATH").unwrap_or_default()),
        pane.as_deref().map(json_str).unwrap_or_else(|| "null".into()),
    );
    let _ = std::fs::write(".standin-launch.json", launch);
    let ask = all.iter().any(|a| a == "--ask") || std::path::Path::new(".standin-ask").exists();
    let args: Vec<&String> = all.iter().skip(1).filter(|a| *a != "--ask").collect();
    let first = args.first().filter(|a| !a.starts_with("--")).map(|a| a.to_string());
    if all.iter().any(|a| a == "--resume") && std::path::Path::new(".standin-unsaved").exists() {
        let id = all.iter().skip_while(|a| *a != "--resume").nth(1).cloned().unwrap_or_default();
        say(&format!("No conversation found with session ID: {id}"));
        std::thread::sleep(Duration::from_millis(500));
        std::process::exit(1);
    }
    if first.as_deref() == Some("die") {
        std::thread::sleep(Duration::from_millis(500));
        std::process::exit(1);
    }
    print!("\x1b[?2004h");
    redraws(false);
    let stdin = std::io::stdin();
    let mut lines = stdin.lock().lines();
    if ask {
        say(&format!(
            "Accessing workspace:\n\n {cwd}\n\n Quick safety check: Is this a project you created or one you trust? (Like your own code, a well-known open source project, or work from your team). If not, take a moment to review what's in this folder first.\n\n Claude Code'll be able to read, edit, and execute files here.\n\n Security guide\n\n ❯ No, exit\n   Yes, I trust this folder\n\n Enter to confirm · Esc to cancel"
        ));
        match lines.next() {
            Some(Ok(l)) if l.trim().is_empty() => say("standin: trusted"),
            _ => std::process::exit(3),
        }
    }
    if let Some(at) = all.iter().position(|a| a == "--dangerously-load-development-channels") {
        let channels = all.get(at + 1).cloned().unwrap_or_default();
        say(&format!(
            " WARNING: Loading development channels\n\n --dangerously-load-development-channels is for local channel development only. Do not use this option to run\n channels you have downloaded off the internet.\n\n Please use --channels to run a list of approved channels.\n\n Channels: {channels}\n\n ❯ 1. I am using this for local development\n   2. Exit\n\n Enter to confirm · Esc to cancel"
        ));
        match lines.next() {
            Some(Ok(l)) if l.trim().is_empty() => {
                // the dialog goes, as Claude Code draws its screen again
                print!("\x1b[2J\x1b[H");
                say(&format!("standin: channels loaded: {channels}"))
            }
            _ => std::process::exit(4),
        }
    }
    if std::path::Path::new(".standin-silent").exists() {
        say("standin: left at its start");
        loop {
            std::thread::sleep(Duration::from_secs(3600));
        }
    }
    say(&format!("standin: ready in {cwd} run={}", run.as_deref().unwrap_or("-")));
    hook("SessionStart");
    let mut turns = 0;
    let mut turn = |text: &str| {
        turns += 1;
        hook("UserPromptSubmit");
        if let Some(ms) = text.trim().strip_prefix("tool ").and_then(|ms| ms.parse().ok()) {
            hook("PreToolUse");
            std::thread::sleep(Duration::from_millis(ms));
            hook("PostToolUse");
        }
        while text.trim() == "hang" {
            std::thread::sleep(Duration::from_secs(60));
        }
        std::thread::sleep(Duration::from_millis(600));
        say(&format!(
            "standin: prompt {turns}: {} chars, {} lines",
            text.chars().count(),
            text.matches('\n').count() + 1
        ));
        if matches!(text.trim(), "exit" | "/exit") {
            hook("SessionEnd");
            std::process::exit(0);
        }
        hook("Stop");
        idle();
    };
    match first {
        Some(p) => turn(&p),
        None => idle(),
    }
    while let Some(Ok(line)) = lines.next() {
        let mut text = line;
        if text.contains(PASTE_START) {
            while !text.contains(PASTE_END) {
                match lines.next() {
                    Some(Ok(more)) => {
                        text.push('\n');
                        text.push_str(&more);
                    }
                    _ => break,
                }
            }
            text = text.replace(PASTE_START, "").replace(PASTE_END, "");
        }
        turn(&text);
    }
}
