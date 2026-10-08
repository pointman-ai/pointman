//! A stand-in for `claude` in the node's live session tests (tests/sessions_live.rs), which compile
//! it into a file named `claude`: herdr recognises Claude Code by its process's name, and only then
//! lets `agent.prompt` type into it (the node types into nothing else).
//!
//!     claude [--ask] [FIRST PROMPT] [claude's flags...]
//!
//! - Writes how it was started to `.standin-launch.json` in its folder (argv, MB_RUN_ID, PATH).
//! - A first prompt of `die`: exits before it works.
//! - Turns bracketed paste on, as Claude Code does, so a prompt of several lines is one paste.
//! - With `--ask`, or a `.standin-ask` file in its folder: shows Claude Code 2.1.284's trust dialog
//!   word for word and waits; any line answers it (the node never should).
//! - Reports its state to herdr as an integration would (`pane.report_agent`, agent `claude`), and
//!   takes the first prompt and each one typed in as a turn: working for a moment, a line saying how
//!   long the prompt was (never its text), then idle. The prompt `exit` ends it.

use std::io::{BufRead, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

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

fn report(state: &str) {
    let (Ok(pane), Ok(sock)) = (std::env::var("HERDR_PANE_ID"), std::env::var("HERDR_SOCKET_PATH")) else { return };
    let Ok(mut s) = UnixStream::connect(sock) else { return };
    let _ = s.set_read_timeout(Some(Duration::from_secs(1)));
    let line = format!(
        "{{\"id\":\"standin\",\"method\":\"pane.report_agent\",\"params\":{{\"pane_id\":{},\"source\":\"custom:pointman-node-test\",\"agent\":\"claude\",\"state\":{}}}}}\n",
        json_str(&pane),
        json_str(state)
    );
    let _ = s.write_all(line.as_bytes());
    let mut buf = [0u8; 4096];
    let _ = s.read(&mut buf);
}

fn say(s: &str) {
    let mut out = std::io::stdout();
    let _ = writeln!(out, "{s}");
    let _ = out.flush();
}

fn main() {
    let all: Vec<String> = std::env::args().collect();
    let cwd = std::env::current_dir().map(|p| p.display().to_string()).unwrap_or_default();
    let run = std::env::var("MB_RUN_ID").ok();
    let launch = format!(
        "{{\"argv\": [{}], \"run\": {}, \"path\": {}}}",
        all.iter().map(|a| json_str(a)).collect::<Vec<_>>().join(", "),
        run.as_deref().map(json_str).unwrap_or_else(|| "null".into()),
        json_str(&std::env::var("PATH").unwrap_or_default())
    );
    let _ = std::fs::write(".standin-launch.json", launch);
    let ask = all.iter().any(|a| a == "--ask") || std::path::Path::new(".standin-ask").exists();
    let args: Vec<&String> = all.iter().skip(1).filter(|a| *a != "--ask").collect();
    let first = args.first().filter(|a| !a.starts_with("--")).map(|a| a.to_string());
    if first.as_deref() == Some("die") {
        std::thread::sleep(Duration::from_millis(500));
        std::process::exit(1);
    }
    print!("\x1b[?2004h");
    let stdin = std::io::stdin();
    let mut lines = stdin.lock().lines();
    if ask {
        say(&format!(
            "Accessing workspace:\n\n {cwd}\n\n Quick safety check: Is this a project you created or one you trust? (Like your own code, a well-known open source project, or work from your team). If not, take a moment to review what's in this folder first.\n\n Claude Code'll be able to read, edit, and execute files here.\n\n Security guide\n\n ❯ No, exit\n   Yes, I trust this folder\n\n Enter to confirm · Esc to cancel"
        ));
        report("blocked");
        match lines.next() {
            Some(Ok(l)) if l.trim().is_empty() => say("standin: trusted"),
            _ => std::process::exit(3),
        }
    }
    say(&format!("standin: ready in {cwd} run={}", run.as_deref().unwrap_or("-")));
    let mut turns = 0;
    let mut turn = |text: &str| {
        turns += 1;
        report("working");
        std::thread::sleep(Duration::from_millis(600));
        say(&format!("standin: prompt {turns}: {} chars, {} lines", text.chars().count(), text.matches('\n').count() + 1));
        if text.trim() == "exit" {
            std::process::exit(0);
        }
        report("idle");
    };
    match first {
        Some(p) => turn(&p),
        None => report("idle"),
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
