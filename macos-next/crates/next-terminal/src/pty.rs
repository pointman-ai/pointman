//! A shell on a local pty: the demo's stand-in for the node's stream. Ghostty runs host-managed, as it does in the
//! SwiftUI app (no process of Ghostty's own): the shell's output goes into the surface (`Feeder`), and what the
//! terminal writes (keys, its answers) and its size come back here (`host::Io`).

use std::ffi::CString;
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::Instant;

use crate::host::{Feeder, Io};

pub struct Pty {
    master: OwnedFd,
    pid: u32,
    /// the bytes the terminal wrote, for the self-test (the last 64 KB)
    pub written: Mutex<Vec<u8>>,
    pub sizes: Mutex<Vec<(u16, u16)>>,
}

impl Pty {
    /// `$SHELL -l` (zsh if unset) in `folder`, 80×24 until the terminal says its size.
    pub fn spawn(folder: Option<&str>) -> std::io::Result<Pty> {
        let mut master: libc::c_int = -1;
        let mut slave: libc::c_int = -1;
        let mut ws = libc::winsize { ws_row: 24, ws_col: 80, ws_xpixel: 0, ws_ypixel: 0 };
        if unsafe { libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), std::ptr::null_mut(), &mut ws) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        let master = unsafe { OwnedFd::from_raw_fd(master) };
        let slave = unsafe { OwnedFd::from_raw_fd(slave) };
        unsafe { libc::fcntl(master.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) };
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
        let mut cmd = Command::new(&shell);
        cmd.arg("-l")
            .env("TERM", "xterm-256color")
            .env("COLORTERM", "truecolor")
            .env("TERM_PROGRAM", "PointmanNext")
            .stdin(Stdio::from(slave.try_clone()?))
            .stdout(Stdio::from(slave.try_clone()?))
            .stderr(Stdio::from(slave));
        if std::env::var("LANG").is_err() {
            cmd.env("LANG", "en_US.UTF-8");
        }
        if let Some(f) = folder {
            cmd.current_dir(shellexpand(f));
        }
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                if libc::ioctl(0, libc::TIOCSCTTY as _, 0) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let child = cmd.spawn()?;
        Ok(Pty { master, pid: child.id(), written: Mutex::new(vec![]), sizes: Mutex::new(vec![]) })
    }

    /// Reads the shell's output on a thread of its own into `feeder` until it exits; then `exited(code, ms)` runs on
    /// the main thread.
    pub fn pump(&self, feeder: Feeder, exited: impl FnOnce(i32, u64) + Send + 'static) {
        let fd = unsafe { libc::dup(self.master.as_raw_fd()) };
        let pid = self.pid as libc::pid_t;
        let start = Instant::now();
        std::thread::Builder::new()
            .name("next-terminal pty".into())
            .spawn(move || {
                let mut f = unsafe { std::fs::File::from_raw_fd(fd) };
                let mut buf = vec![0u8; 64 * 1024];
                loop {
                    match f.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => feeder.feed(buf[..n].to_vec()),
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => break, // EIO: the shell and everything on the pty have gone
                    }
                }
                let mut status = 0;
                unsafe { libc::waitpid(pid, &mut status, 0) };
                let code = if libc::WIFEXITED(status) { libc::WEXITSTATUS(status) } else { 128 + libc::WTERMSIG(status) };
                let ms = start.elapsed().as_millis() as u64;
                crate::engine::on_main(move || exited(code, ms));
            })
            .expect("the pty's reader");
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Ends the shell (the pane's Close): SIGHUP, as closing a terminal window does.
    pub fn hang_up(&self) {
        unsafe { libc::kill(self.pid as libc::pid_t, libc::SIGHUP) };
    }

    pub fn winsize(&self) -> (u16, u16) {
        let mut ws = libc::winsize { ws_row: 0, ws_col: 0, ws_xpixel: 0, ws_ypixel: 0 };
        unsafe { libc::ioctl(self.master.as_raw_fd(), libc::TIOCGWINSZ, &mut ws) };
        (ws.ws_col, ws.ws_row)
    }
}

impl Io for Pty {
    fn write(&self, bytes: &[u8]) {
        let mut off = 0;
        while off < bytes.len() {
            let n = unsafe { libc::write(self.master.as_raw_fd(), bytes[off..].as_ptr() as *const _, bytes.len() - off) };
            if n <= 0 {
                if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                break;
            }
            off += n as usize;
        }
        let mut w = self.written.lock().unwrap();
        w.extend_from_slice(bytes);
        let over = w.len().saturating_sub(64 * 1024);
        w.drain(..over);
    }

    fn resize(&self, cols: u16, rows: u16, w: u32, h: u32) {
        let ws = libc::winsize { ws_row: rows, ws_col: cols, ws_xpixel: w as u16, ws_ypixel: h as u16 };
        unsafe { libc::ioctl(self.master.as_raw_fd(), libc::TIOCSWINSZ, &ws) };
        self.sizes.lock().unwrap().push((cols, rows));
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        self.hang_up();
    }
}

fn shellexpand(p: &str) -> String {
    match p.strip_prefix("~") {
        Some(rest) => format!("{}{}", std::env::var("HOME").unwrap_or_default(), rest),
        None => p.to_string(),
    }
}

#[allow(dead_code)]
fn _c(s: &str) -> CString {
    CString::new(s).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shell_runs_on_the_pty_and_takes_its_size() {
        let pty = Pty::spawn(None).unwrap();
        pty.resize(100, 30, 0, 0);
        assert_eq!(pty.winsize(), (100, 30));
        pty.write(b"exit\r");
        assert_eq!(pty.written.lock().unwrap().as_slice(), b"exit\r");
    }

    #[test]
    fn a_folder_with_a_tilde_is_home() {
        let home = std::env::var("HOME").unwrap();
        assert_eq!(shellexpand("~/x"), format!("{home}/x"));
        assert_eq!(shellexpand("/tmp"), "/tmp");
    }
}
