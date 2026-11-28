//! Who asked over the node's socket, for a read card (PT-5): your Needs you and DMs, read for one sitting of `pm`'s
//! view, go only to `pm` in a terminal of yours, never to an agent (shipwright, thread 2800 [17089]).
//!
//! This is a first filter, not the wall (shipwright, [17302]). The node marks every agent's session and run with
//! `POINTMAN_VIEW=off` (cli/view.rs), and what they start inherits it, so an asker that has the mark, or sits under a
//! process that has it, is an agent's. An agent can still step outside its tree, terminal and all: a double fork,
//! `setsid script -q /dev/null pm &` (a detached `pm` with a terminal of its own), or a new Terminal window started for
//! it (shipwright, [17329]). So the card carries what asked (its command line, terminal, pid and the time) for the
//! person to check before they approve, and an asker with no terminal of its own is refused.
//!
//! macOS keeps the environment of its own programs (`/bin/zsh`, `login`) to itself, as it does another user's: such a
//! parent is passed over. `pm` and the agents' harnesses aren't the system's, so their marks are read.

use crate::cli::view::OFF;

/// A process, as far as this check needs it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Process {
    pub args: Vec<String>,
    /// None when it can't be read (another user's, as `login` is).
    pub env: Option<Vec<String>>,
    pub parent: Option<i32>,
    /// Its controlling terminal (`ttys004`, `pts/3`), if it has one.
    pub tty: Option<String>,
}

/// What asked for a read card, for the card to say.
#[derive(Debug, Clone, PartialEq)]
pub struct Asker {
    pub pid: i32,
    pub command: String,
    pub tty: String,
}

/// The process `pid` that asked, if a read card may go to it, or why not.
pub fn for_read_card(pid: Option<i32>) -> Result<Asker, String> {
    judge(pid, &process)
}

fn judge(pid: Option<i32>, look: &dyn Fn(i32) -> Option<Process>) -> Result<Asker, String> {
    let pid = pid.ok_or("the node couldn't tell which process asked, so it gives no read card")?;
    let me = look(pid).ok_or("the node couldn't read the process that asked, so it gives no read card")?;
    if me.env.is_none() {
        return Err("the node couldn't read the asking process's environment, so it gives no read card".into());
    }
    let Some(tty) = me.tty.clone() else {
        return Err("a read card goes only to pm in a terminal, and this asker has none".into());
    };
    let mark = format!("{}={}", OFF.0, OFF.1);
    let (mut at, mut p) = (Some(pid), Some(me.clone()));
    for _ in 0..64 {
        let (Some(here), Some(proc_)) = (at, p) else { break };
        if proc_.env.as_ref().is_some_and(|vars| vars.contains(&mark)) {
            return Err("an agent's session can't have a read card: only your own pm in a terminal can".into());
        }
        // up to the parent: one this user can't read (login, launchd) has no mark of the node's to find
        match proc_.parent.filter(|&pp| pp > 1 && pp != here) {
            Some(pp) => (at, p) = (Some(pp), look(pp)),
            None => break,
        }
    }
    // one printable line of at most 120 characters, as core takes it (PT-10): a newline or tab in an argument is a space
    let line: String =
        me.args.join(" ").chars().map(|c| if c.is_control() || c.is_whitespace() { ' ' } else { c }).collect();
    let command: String = line.trim().chars().take(120).collect::<String>().trim_end().to_string();
    Ok(Asker { pid, command: if command.is_empty() { "?".into() } else { command }, tty })
}

#[cfg(target_os = "macos")]
fn process(pid: i32) -> Option<Process> {
    // SAFETY: proc_pidinfo writes at most the struct's size into it
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    let n = unsafe {
        libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&mut info as *mut libc::proc_bsdinfo).cast(), size)
    };
    if n != size {
        return None;
    }
    let tty = (info.e_tdev != u32::MAX)
        .then(|| {
            // SAFETY: devname returns a static buffer or null; it's copied out at once
            let name = unsafe { libc::devname(info.e_tdev as libc::dev_t, libc::S_IFCHR) };
            (!name.is_null()).then(|| unsafe { std::ffi::CStr::from_ptr(name) }.to_string_lossy().into_owned())
        })
        .flatten()
        .filter(|t| !t.is_empty() && t != "??");
    let (args, env) = match procargs(pid) {
        Some((args, env)) => (args, Some(env)),
        None => (vec![], None),
    };
    Some(Process { args, env, parent: Some(info.pbi_ppid as i32), tty })
}

/// `KERN_PROCARGS2` for `pid` (a process of this user's): its arguments and environment.
#[cfg(target_os = "macos")]
fn procargs(pid: i32) -> Option<(Vec<String>, Vec<String>)> {
    let mut argmax: libc::c_int = 0;
    let mut len = std::mem::size_of::<libc::c_int>();
    let mut mib = [libc::CTL_KERN, libc::KERN_ARGMAX];
    // SAFETY: sysctl writes at most `len` bytes into `argmax`
    let r = unsafe {
        libc::sysctl(mib.as_mut_ptr(), 2, (&mut argmax as *mut libc::c_int).cast(), &mut len, std::ptr::null_mut(), 0)
    };
    if r != 0 || argmax <= 0 {
        return None;
    }
    let mut buf = vec![0u8; argmax as usize];
    let mut len = buf.len();
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    // SAFETY: sysctl writes at most `len` bytes into `buf`
    let r = unsafe { libc::sysctl(mib.as_mut_ptr(), 3, buf.as_mut_ptr().cast(), &mut len, std::ptr::null_mut(), 0) };
    if r != 0 {
        return None;
    }
    buf.truncate(len);
    Some(split_procargs(&buf))
}

/// `KERN_PROCARGS2`'s buffer: argc (an int), the program's path and NULs to align, argc arguments, then the
/// environment, each NUL-ended.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn split_procargs(buf: &[u8]) -> (Vec<String>, Vec<String>) {
    let Some(argc) = buf.get(..4).map(|b| i32::from_ne_bytes([b[0], b[1], b[2], b[3]]).max(0) as usize) else {
        return (vec![], vec![]);
    };
    let rest = &buf[4..];
    let rest = &rest[rest.iter().position(|&b| b == 0).unwrap_or(rest.len())..];
    let rest = &rest[rest.iter().position(|&b| b != 0).unwrap_or(rest.len())..];
    let mut words = rest.split(|&b| b == 0).map(|w| String::from_utf8_lossy(w).into_owned());
    let args: Vec<String> = words.by_ref().take(argc).collect();
    (args, words.take_while(|w| !w.is_empty()).collect())
}

#[cfg(target_os = "linux")]
fn process(pid: i32) -> Option<Process> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // after the command's closing parenthesis: state, ppid, pgrp, session, tty_nr
    let fields: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
    let parent = fields.get(1).and_then(|p| p.parse().ok());
    let tty_nr: u64 = fields.get(4).and_then(|t| t.parse().ok()).unwrap_or(0);
    let words = |file: &str| {
        std::fs::read(format!("/proc/{pid}/{file}")).ok().map(|b| {
            b.split(|&c| c == 0).filter(|w| !w.is_empty()).map(|w| String::from_utf8_lossy(w).into_owned()).collect()
        })
    };
    Some(Process { args: words("cmdline").unwrap_or_default(), env: words("environ"), parent, tty: tty_name(tty_nr) })
}

/// Windows: reading another process isn't there yet (MB-358), so no read card, as for a process the node can't read.
#[cfg(windows)]
fn process(_pid: i32) -> Option<Process> {
    None
}

/// A Linux `tty_nr` as its name: `pts/3`, `tty2`, or None for no terminal.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn tty_name(nr: u64) -> Option<String> {
    let (major, minor) = ((nr >> 8) & 0xfff, (nr & 0xff) | ((nr >> 12) & 0xfff00));
    match major {
        0 => None,
        136..=143 => Some(format!("pts/{}", (major - 136) * 256 + minor)),
        4 => Some(format!("tty{minor}")),
        // core takes letters, digits and `/._-` (PT-10)
        _ => Some(format!("tty{major}-{minor}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn proc_(env: &[&str], parent: i32, tty: Option<&str>) -> Process {
        Process {
            args: vec!["pm".into()],
            env: Some(env.iter().map(|s| s.to_string()).collect()),
            parent: Some(parent),
            tty: tty.map(str::to_string),
        }
    }

    fn table(rows: Vec<(i32, Process)>) -> impl Fn(i32) -> Option<Process> {
        let t: HashMap<i32, Process> = rows.into_iter().collect();
        move |pid| t.get(&pid).cloned()
    }

    #[test]
    fn your_pm_in_a_terminal_gets_a_card_naming_it() {
        // Terminal → login (root: unreadable) → zsh → pm
        let mut login = proc_(&[], 300, None);
        login.env = None;
        let look = table(vec![
            (500, proc_(&["HOME=/Users/j"], 400, Some("ttys004"))),
            (400, proc_(&["HOME=/Users/j"], 350, Some("ttys004"))),
            (350, login),
            (300, proc_(&["HOME=/Users/j"], 1, None)),
        ]);
        assert_eq!(judge(Some(500), &look), Ok(Asker { pid: 500, command: "pm".into(), tty: "ttys004".into() }));
    }

    #[test]
    fn an_agents_pm_is_refused_however_far_down() {
        let marked = "POINTMAN_VIEW=off";
        // the asker has the mark
        let look = table(vec![(500, proc_(&[marked], 1, Some("ttys009")))]);
        assert!(judge(Some(500), &look).unwrap_err().contains("agent's session"));
        // it cleared it (env -u POINTMAN_VIEW pm), but the agent's shell above it has it
        let look = table(vec![
            (500, proc_(&[], 450, Some("ttys009"))),
            (450, proc_(&[marked], 400, Some("ttys009"))),
            (400, proc_(&[], 1, None)),
        ]);
        assert!(judge(Some(500), &look).unwrap_err().contains("agent's session"));
    }

    #[test]
    fn no_terminal_no_pid_or_an_unreadable_asker_gets_nothing() {
        let look = table(vec![(500, proc_(&[], 1, None))]);
        assert!(judge(Some(500), &look).unwrap_err().contains("in a terminal"));
        assert!(judge(None, &look).unwrap_err().contains("couldn't tell"));
        assert!(judge(Some(9), &look).unwrap_err().contains("couldn't read the process"));
        let mut hidden = proc_(&[], 1, Some("ttys001"));
        hidden.env = None;
        assert!(judge(Some(500), &table(vec![(500, hidden)])).unwrap_err().contains("environment"));
    }

    #[test]
    fn the_command_is_one_line_of_at_most_120_characters() {
        let mut me = proc_(&[], 1, Some("ttys004"));
        me.args = vec!["pm".into(), "a\nb\tc".into(), "x".repeat(200)];
        let asker = judge(Some(500), &table(vec![(500, me)])).unwrap();
        assert!(asker.command.starts_with("pm a b c xxx"), "{}", asker.command);
        assert_eq!(asker.command.chars().count(), 120);
        assert!(!asker.command.chars().any(char::is_control));
    }

    #[test]
    fn a_loop_in_the_table_ends() {
        let look = table(vec![(500, proc_(&[], 501, Some("ttys1"))), (501, proc_(&[], 500, None))]);
        assert!(judge(Some(500), &look).is_ok());
    }

    #[test]
    fn procargs_split_into_arguments_and_environment() {
        let mut buf = 2i32.to_ne_bytes().to_vec();
        buf.extend_from_slice(b"/usr/local/bin/pm\0\0\0\0pm\0--x\0HOME=/h\0POINTMAN_VIEW=off\0\0junk\0");
        let (args, env) = split_procargs(&buf);
        assert_eq!(args, ["pm", "--x"]);
        assert_eq!(env, ["HOME=/h", "POINTMAN_VIEW=off"]);
        assert_eq!(split_procargs(b"\x01"), (vec![], vec![]));
    }

    #[test]
    fn linux_tty_numbers_name_their_terminal() {
        assert_eq!(tty_name(0), None);
        assert_eq!(tty_name((136 << 8) | 3), Some("pts/3".into()));
        assert_eq!(tty_name((4 << 8) | 2), Some("tty2".into()));
        assert_eq!(tty_name((5 << 8) | 1), Some("tty5-1".into()), "only characters core takes");
    }

    /// Sleeps: a child of the test below that isn't one of the system's own programs, whose environment macOS keeps
    /// to itself (as it does a shell's).
    #[test]
    #[ignore = "run by a_childs_environment_and_parent_are_read"]
    fn sleeper() {
        std::thread::sleep(std::time::Duration::from_secs(5));
    }

    /// The real process table: a child's environment, arguments and parent, read as the node reads an asker's.
    #[test]
    fn a_childs_environment_and_parent_are_read() {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "asker::tests::sleeper", "--ignored", "--test-threads=1"])
            .env_clear()
            .env("POINTMAN_VIEW", "off")
            .env("PT5_TEST", "yes")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id() as i32;
        let mut got = None;
        for _ in 0..100 {
            // once it has exec'd: on Linux, between fork and exec, /proc shows the parent's environment and maybe no
            // arguments (irohnix, thread 15619 [17357])
            got = process(pid).filter(|p| {
                p.env.as_ref().is_some_and(|e| e.iter().any(|v| v == "PT5_TEST=yes"))
                    && p.args.iter().any(|a| a == "asker::tests::sleeper")
            });
            if got.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let _ = child.kill();
        let _ = child.wait();
        let p = got.expect("the child's environment");
        assert_eq!(p.parent, Some(std::process::id() as i32));
        assert!(p.args.iter().any(|a| a == "asker::tests::sleeper"), "{:?}", p.args);
        let env = p.env.unwrap();
        assert!(env.contains(&"POINTMAN_VIEW=off".to_string()) && env.contains(&"PT5_TEST=yes".to_string()), "{env:?}");
        assert_eq!(p.tty, None, "no terminal: it's ours, with output to /dev/null");
    }
}
