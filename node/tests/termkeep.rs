//! A terminal's keeper (termkeep.rs; docs/dev/terminals.md, "Resume"): the real `pointman term-keep` with
//! /bin/sh in a scratch folder, spoken to on its socket as a node would. Its HOME is the scratch folder's, so
//! the shell reads no profile of the person's. This test isn't the node's program, so its keepers are
//! `--any-peer`, but for the one that shows a stranger is refused.

// Unix only for now: these drive the node through its Unix socket, signals and sh stand-ins (MB-359).
#![cfg(unix)]

use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::UnixStream;

const OUTPUT: u8 = 0;
const EXITED: u8 = 1;
const KEYS: u8 = 2;
const RESIZE: u8 = 3;
const HANGUP: u8 = 4;
const HELD: u8 = 5;
const SETUP: u8 = 6;
const NEXT_EPOCH: u8 = 7;
const EPOCH: u8 = 8;
const KEYS_ON: u8 = 9;
const ACK: u8 = 10;

/// A short folder of its own (a socket's path is at most 103 bytes on a Mac).
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        let p = std::env::temp_dir().join(format!("tk{}{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        for d in ["home", "tmp", "f"] {
            std::fs::create_dir_all(p.join(d)).unwrap();
        }
        Scratch(p)
    }

    /// The shell's folder.
    fn folder(&self) -> PathBuf {
        self.0.join("f")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// What terminal `t1`'s keeper is to hold.
fn held(kind: &str, epoch: u32) -> Value {
    json!({"id": "t1", "kind": kind, "handle": null, "target": "/tmp", "key": "a2V5", "epoch": epoch,
           "signer": null, "plain_keys": false, "keys": true, "opened": 1_760_000_000})
}

/// `pointman term-keep` for terminal `t1`, its terminals folder `<scratch>/t`.
struct Keeper {
    child: Child,
    dir: PathBuf,
}

impl Keeper {
    /// A shell's keeper anyone may talk to, its socket up.
    fn start(s: &Scratch, alone_secs: u64) -> Keeper {
        Keeper::spawn(s, Some("/bin/sh"), true, alone_secs).up()
    }

    fn spawn(s: &Scratch, shell: Option<&str>, any_peer: bool, alone_secs: u64) -> Keeper {
        let dir = s.0.join("t");
        let sock = dir.join("t1.sock");
        assert!(sock.as_os_str().len() < 104, "{} is too long for a socket", sock.display());
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_pointman"));
        cmd.args(["term-keep", "--id", "t1", "--cols", "80", "--rows", "24"])
            .arg("--dir")
            .arg(&dir)
            .arg("--folder")
            .arg(s.folder())
            .args(["--alone-secs", &alone_secs.to_string()]);
        if let Some(shell) = shell {
            cmd.args(["--shell", shell]);
        }
        if any_peer {
            cmd.arg("--any-peer");
        }
        let child = cmd
            .env_clear()
            .env("HOME", s.0.join("home"))
            .env("TMPDIR", s.0.join("tmp"))
            .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
            .env("LANG", "en_US.UTF-8")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        Keeper { child, dir }
    }

    /// Once its socket's there.
    fn up(mut self) -> Keeper {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !self.sock().exists() {
            assert!(self.child.try_wait().unwrap().is_none(), "the keeper ended: {}", self.stderr());
            assert!(Instant::now() < deadline, "no socket in 10 s");
            std::thread::sleep(Duration::from_millis(20));
        }
        self
    }

    fn sock(&self) -> PathBuf {
        self.dir.join("t1.sock")
    }

    /// What it said, once it's ended.
    fn stderr(&mut self) -> String {
        let mut s = String::new();
        if let Some(mut e) = self.child.stderr.take() {
            let _ = std::io::Read::read_to_string(&mut e, &mut s);
        }
        s
    }

    async fn connect(&self) -> Conn {
        let (r, w) = UnixStream::connect(self.sock()).await.unwrap().into_split();
        Conn { r, w, buf: Vec::new(), had: 0 }
    }

    /// The first node: it sets the keeper up (a shell's, epoch 0) and gets that back.
    async fn first(&self) -> Conn {
        let mut c = self.connect().await;
        c.send(SETUP, &serde_json::to_vec(&held("shell", 0)).unwrap()).await.unwrap();
        assert_eq!(c.recv(Duration::from_secs(10)).await, Msg::Held(held("shell", 0)));
        c
    }

    /// A node after: what the keeper holds comes first.
    async fn again(&self) -> (Conn, Value) {
        let mut c = self.connect().await;
        match c.recv(Duration::from_secs(10)).await {
            Msg::Held(h) => (c, h),
            m => panic!("{m:?} first, not what it holds"),
        }
    }

    fn running(&mut self) -> bool {
        self.child.try_wait().unwrap().is_none()
    }

    /// Its exit, within `within`.
    async fn ends(&mut self, within: Duration) -> Option<ExitStatus> {
        let deadline = Instant::now() + within;
        while Instant::now() < deadline {
            if let Some(s) = self.child.try_wait().unwrap() {
                return Some(s);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        None
    }

    /// Stopped (SIGTERM: it hangs the shell up), and what it said.
    async fn stop(&mut self) -> String {
        unsafe { libc::kill(self.child.id() as i32, libc::SIGTERM) };
        assert!(self.ends(Duration::from_secs(10)).await.is_some(), "it didn't stop");
        self.stderr()
    }
}

impl Drop for Keeper {
    /// One a test left running hangs its shell up (SIGTERM), or goes for good.
    fn drop(&mut self) {
        if self.running() {
            unsafe { libc::kill(self.child.id() as i32, libc::SIGTERM) };
            for _ in 0..100 {
                if !self.running() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

#[derive(Debug, PartialEq)]
enum Msg {
    Output(u64, Vec<u8>),
    Exited(String),
    Held(Value),
    Epoch(u32),
    /// The keeper closed the socket.
    Closed,
    /// Nothing came in time.
    Nothing,
}

/// A node's connection to the keeper.
struct Conn {
    r: OwnedReadHalf,
    w: OwnedWriteHalf,
    buf: Vec<u8>,
    /// The output it has, up to there.
    had: u64,
}

impl Conn {
    async fn send(&mut self, kind: u8, payload: &[u8]) -> std::io::Result<()> {
        let mut m = vec![kind];
        m.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        m.extend_from_slice(payload);
        self.w.write_all(&m).await
    }

    async fn keys(&mut self, keys: &str) {
        self.send(KEYS, keys.as_bytes()).await.unwrap();
    }

    async fn ack(&mut self, to: u64) {
        self.send(ACK, &to.to_be_bytes()).await.unwrap();
    }

    /// The next message, as it is (nothing acked).
    async fn recv(&mut self, within: Duration) -> Msg {
        let deadline = tokio::time::Instant::now() + within;
        loop {
            if self.buf.len() >= 5 {
                let len = u32::from_be_bytes(self.buf[1..5].try_into().unwrap()) as usize;
                assert!(len <= 256 * 1024, "a message of {len} bytes");
                if self.buf.len() >= 5 + len {
                    let kind = self.buf[0];
                    let payload = self.buf[5..5 + len].to_vec();
                    self.buf.drain(..5 + len);
                    return match kind {
                        OUTPUT => {
                            let at = u64::from_be_bytes(payload[..8].try_into().unwrap());
                            self.had = self.had.max(at + (payload.len() - 8) as u64);
                            Msg::Output(at, payload[8..].to_vec())
                        }
                        EXITED => Msg::Exited(String::from_utf8(payload).unwrap()),
                        HELD => Msg::Held(serde_json::from_slice(&payload).unwrap()),
                        EPOCH => Msg::Epoch(u32::from_be_bytes(payload.try_into().unwrap())),
                        k => panic!("a message of kind {k} from the keeper"),
                    };
                }
            }
            self.buf.reserve(64 * 1024);
            match tokio::time::timeout_at(deadline, self.r.read_buf(&mut self.buf)).await {
                Err(_) => return Msg::Nothing,
                Ok(Ok(0)) | Ok(Err(_)) => return Msg::Closed,
                Ok(Ok(_)) => {}
            }
        }
    }

    /// Output until `want` is in it, acked as it comes.
    async fn until(&mut self, want: &str) -> String {
        self.until_it(want, true, |out| out.contains(want)).await
    }

    /// Output until it's `done` (`what` it waits for, said when it doesn't come within 15 s), acked as it
    /// comes or not.
    async fn until_it(&mut self, what: &str, acks: bool, done: impl Fn(&str) -> bool) -> String {
        let mut seen = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline {
            match self.recv(Duration::from_millis(200)).await {
                Msg::Output(_, b) => {
                    seen.extend(b);
                    if acks {
                        self.ack(self.had).await;
                    }
                    if done(&String::from_utf8_lossy(&seen)) {
                        break;
                    }
                }
                Msg::Nothing => {}
                m => panic!("{m:?} while waiting for {what:?}; output so far: {:?}", String::from_utf8_lossy(&seen)),
            }
        }
        let seen = String::from_utf8_lossy(&seen).into_owned();
        assert!(done(&seen), "no {what:?} in {seen:?}");
        seen
    }

    /// Output until it has `<tag><n>` and a line's end, and that n.
    async fn number(&mut self, tag: &str) -> i32 {
        let out = self.until_it(tag, true, |out| number_in(out, tag).is_some()).await;
        number_in(&out, tag).unwrap()
    }

    /// What's left of the output (acked), then how the keeper ended: its `exited`, if it said one, once it
    /// closes.
    async fn the_end(&mut self) -> Option<String> {
        let mut exited = None;
        loop {
            match self.recv(Duration::from_secs(15)).await {
                Msg::Output(..) => self.ack(self.had).await,
                Msg::Exited(why) => exited = Some(why),
                Msg::Closed => return exited,
                m => panic!("{m:?} while waiting for the end"),
            }
        }
    }
}

/// The number after `tag` in `out` (`pid:123` and a line's end), not the `tag$!` typed.
fn number_in(out: &str, tag: &str) -> Option<i32> {
    // a tag at a line's start may follow a `\r` too (bash 5's bracketed paste ends `\e[?2004l\r`, nixos)
    let tags = [tag.to_string(), tag.replacen('\n', "\r", 1)];
    tags.iter().find_map(|tag| {
        out.match_indices(tag.as_str()).find_map(|(i, _)| {
            let rest = &out[i + tag.len()..];
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            rest[digits.len()..].starts_with('\r').then(|| digits.parse().ok()).flatten()
        })
    })
}

fn exists(pid: i32) -> bool {
    unsafe { libc::kill(pid, 0) == 0 }
}

/// Whether each of `pids` is gone within `within` (a zombie is reaped by launchd soon after its parent goes).
async fn all_gone(pids: &[i32], within: Duration) -> bool {
    let deadline = Instant::now() + within;
    while Instant::now() < deadline {
        if !pids.iter().any(|p| exists(*p)) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

/// The shell's pid, asked on `c`.
async fn shell_pid(c: &mut Conn) -> i32 {
    c.keys("echo sh:$$\n").await;
    c.number("\nsh:").await
}

#[tokio::test]
async fn keys_go_to_the_shell_and_its_output_comes_back() {
    let s = Scratch::new("io");
    let k = Keeper::start(&s, 120);
    let mut c = k.first().await;
    c.keys("echo hi-$((40+2)); pwd\n").await;
    // its folder, as the scratch folder's `f`
    c.until_it("hi-42 and its folder", true, |out| out.contains("hi-42\r\n") && out.contains("io/f\r\n")).await;
}

#[tokio::test]
async fn a_resize_reaches_the_shell() {
    let s = Scratch::new("size");
    let k = Keeper::start(&s, 120);
    let mut c = k.first().await;
    c.keys("stty size\n").await;
    c.until("24 80").await;
    c.send(RESIZE, &[0, 100, 0, 37]).await.unwrap();
    c.keys("stty size\n").await;
    c.until("37 100").await;
}

#[tokio::test]
async fn nothing_but_a_setup_comes_before_what_it_holds() {
    let s = Scratch::new("pre");
    let k = Keeper::start(&s, 120);
    let mut c = k.connect().await;
    // the prompt's there, but a node that hasn't set it up gets nothing yet
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(c.recv(Duration::from_millis(500)).await, Msg::Nothing);
    c.send(SETUP, &serde_json::to_vec(&held("shell", 0)).unwrap()).await.unwrap();
    assert_eq!(c.recv(Duration::from_secs(10)).await, Msg::Held(held("shell", 0)));
    match c.recv(Duration::from_secs(10)).await {
        Msg::Output(0, _) => {}
        m => panic!("{m:?}, not the output from its start"),
    }
}

#[tokio::test]
async fn output_while_no_node_is_connected_is_kept_and_comes_first() {
    let s = Scratch::new("kept");
    let k = Keeper::start(&s, 120);
    let mut c = k.first().await;
    c.keys("sleep 1; echo kept-$((6*7))\n").await;
    c.until("kept-$((6*7))").await;
    let had = c.had;
    drop(c);
    tokio::time::sleep(Duration::from_millis(2500)).await;
    // what it holds, then the output from where the last node acked, with nothing asked
    let (mut c, h) = k.again().await;
    assert_eq!(h, held("shell", 0));
    match c.recv(Duration::from_secs(5)).await {
        Msg::Output(at, b) => {
            assert_eq!(at, had);
            assert!(String::from_utf8_lossy(&b).contains("kept-42\r\n"), "{:?}", String::from_utf8_lossy(&b))
        }
        m => panic!("{m:?}"),
    }
    // and it carries on
    c.keys("echo then-$((1+2))\n").await;
    c.until("then-3").await;
}

#[tokio::test]
async fn output_not_acked_goes_to_the_next_node_and_holds_the_shell_at_a_mebibyte() {
    let s = Scratch::new("ack");
    let k = Keeper::start(&s, 120);
    let mut c = k.first().await;
    c.keys("echo one-$((1+1))\n").await;
    c.until_it("one-2", false, |out| out.contains("one-2\r\n")).await;
    drop(c);
    // none of it acked: all of it again, from the start
    let (mut c, _) = k.again().await;
    let out = c.until_it("one-2", false, |out| out.contains("one-2\r\n")).await;
    assert!(out.contains("echo one-$((1+1))"), "{out:?}");
    // what's acked doesn't come again
    tokio::time::sleep(Duration::from_millis(500)).await;
    while let Msg::Output(..) = c.recv(Duration::from_millis(300)).await {}
    c.ack(c.had).await;
    let had = c.had;
    drop(c);
    let (mut c, _) = k.again().await;
    assert_eq!(c.recv(Duration::from_millis(700)).await, Msg::Nothing);
    // a node that doesn't ack holds the shell at 1 MiB, connected or not
    c.keys("head -c 3000000 /dev/zero | tr '\\0' b; touch done\n").await;
    let mut b = 0usize;
    let mut first = None;
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if let Msg::Output(at, bytes) = c.recv(Duration::from_millis(200)).await {
            first.get_or_insert(at);
            b += bytes.iter().filter(|&&x| x == b'b').count();
        }
    }
    assert_eq!(first, Some(had));
    let done = s.folder().join("done");
    assert!(b <= 1 << 20 && !done.exists(), "{b} b's with none acked");
    let deadline = Instant::now() + Duration::from_secs(60);
    while b < 3_000_001 && Instant::now() < deadline {
        c.ack(c.had).await;
        if let Msg::Output(_, bytes) = c.recv(Duration::from_secs(5)).await {
            b += bytes.iter().filter(|&&x| x == b'b').count();
        }
    }
    // (and the one in the command's echo)
    assert!((3_000_000..3_000_005).contains(&b), "{b} b's");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done.exists() {
        assert!(Instant::now() < deadline, "the shell didn't finish");
        let _ = c.recv(Duration::from_millis(100)).await;
        c.ack(c.had).await;
    }
}

#[tokio::test]
async fn what_a_node_said_just_before_the_next_came_still_counts() {
    let s = Scratch::new("race");
    let k = Keeper::start(&s, 120);
    let mut c = k.first().await;
    c.keys("echo ready-$((1+1))\n").await;
    c.until("ready-2\r\n").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    while let Msg::Output(..) = c.recv(Duration::from_millis(300)).await {}
    // a node acks, says keys, and goes, and the next comes at once: a race, so several times
    for i in 0..10 {
        let on = i % 2 == 1;
        c.ack(c.had).await;
        c.send(KEYS_ON, &[on as u8]).await.unwrap();
        let had = c.had;
        drop(c);
        let (next, h) = k.again().await;
        c = next;
        c.had = had;
        assert_eq!(h["keys"], on, "time {i}");
        assert_eq!(c.recv(Duration::from_millis(200)).await, Msg::Nothing, "output acked came again (time {i})");
    }
}

#[tokio::test]
async fn the_epoch_moves_on_is_kept_and_never_given_twice() {
    let s = Scratch::new("epoch");
    let k = Keeper::start(&s, 120);
    // before a setup there's no epoch to move on: that node's dropped
    let mut c = k.connect().await;
    c.send(NEXT_EPOCH, &[]).await.unwrap();
    assert_eq!(c.recv(Duration::from_secs(5)).await, Msg::Closed);
    let mut c = k.connect().await;
    c.send(SETUP, &serde_json::to_vec(&held("shell", 3)).unwrap()).await.unwrap();
    assert_eq!(c.recv(Duration::from_secs(5)).await, Msg::Held(held("shell", 3)));
    c.send(NEXT_EPOCH, &[]).await.unwrap();
    let mut epochs = vec![];
    loop {
        match c.recv(Duration::from_secs(5)).await {
            Msg::Epoch(n) => break epochs.push(n),
            Msg::Output(..) => {}
            m => panic!("{m:?}"),
        }
    }
    drop(c);
    let (mut c, h) = k.again().await;
    assert_eq!(h["epoch"], 4);
    for _ in 0..2 {
        c.send(NEXT_EPOCH, &[]).await.unwrap();
        loop {
            match c.recv(Duration::from_secs(5)).await {
                Msg::Epoch(n) => break epochs.push(n),
                Msg::Output(..) => {}
                m => panic!("{m:?}"),
            }
        }
    }
    assert_eq!(epochs, [4, 5, 6]);
    c.send(KEYS_ON, &[0]).await.unwrap();
    // a second setup (an epoch from before, say) is refused, and changes nothing
    c.send(SETUP, &serde_json::to_vec(&held("shell", 0)).unwrap()).await.unwrap();
    loop {
        match c.recv(Duration::from_secs(5)).await {
            Msg::Closed => break,
            Msg::Output(..) => {}
            m => panic!("{m:?}"),
        }
    }
    let (_c, h) = k.again().await;
    let mut now = held("shell", 6);
    now["keys"] = json!(false);
    assert_eq!(h, now);
}

#[tokio::test]
async fn a_sessions_keeper_holds_with_no_shell() {
    let s = Scratch::new("sess");
    let mut k = Keeper::spawn(&s, None, true, 120).up();
    // a setup for a shell isn't one for this
    let mut c = k.connect().await;
    c.send(SETUP, &serde_json::to_vec(&held("shell", 0)).unwrap()).await.unwrap();
    assert_eq!(c.recv(Duration::from_secs(5)).await, Msg::Closed);
    let mut c = k.connect().await;
    c.send(SETUP, &serde_json::to_vec(&held("session", 2)).unwrap()).await.unwrap();
    assert_eq!(c.recv(Duration::from_secs(5)).await, Msg::Held(held("session", 2)));
    // no shell to type in or size
    c.keys("echo nobody\n").await;
    c.send(RESIZE, &[0, 100, 0, 37]).await.unwrap();
    c.send(NEXT_EPOCH, &[]).await.unwrap();
    assert_eq!(c.recv(Duration::from_secs(5)).await, Msg::Epoch(3));
    assert_eq!(c.recv(Duration::from_millis(500)).await, Msg::Nothing);
    drop(c);
    let (mut c, h) = k.again().await;
    assert_eq!(h, held("session", 3));
    c.send(HANGUP, &[]).await.unwrap();
    assert_eq!(c.recv(Duration::from_secs(5)).await, Msg::Closed);
    assert!(k.ends(Duration::from_secs(5)).await.unwrap().success());
    assert!(!k.sock().exists());
}

#[tokio::test]
async fn a_process_that_isnt_the_nodes_program_is_refused() {
    let s = Scratch::new("peer");
    // a keeper as the node starts them: this test isn't its program
    let mut k = Keeper::spawn(&s, Some("/bin/sh"), false, 120).up();
    let mut c = k.connect().await;
    let _ = c.send(SETUP, &serde_json::to_vec(&held("shell", 0)).unwrap()).await;
    let _ = c.send(KEYS, b"touch typed\n").await;
    assert_eq!(c.recv(Duration::from_secs(5)).await, Msg::Closed);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(k.running());
    assert!(!s.folder().join("typed").exists());
    let said = k.stop().await;
    let me = std::env::current_exe().unwrap();
    let me = me.file_name().unwrap().to_string_lossy();
    assert!(said.contains(&format!("refused a connection from pid {}", std::process::id())), "{said}");
    assert!(said.contains(&*me), "{said}");
}

#[tokio::test]
async fn a_keeper_wont_start_on_a_socket_name_thats_taken() {
    let s = Scratch::new("taken");
    std::fs::create_dir_all(s.0.join("t")).unwrap();
    let theirs = std::os::unix::net::UnixListener::bind(s.0.join("t/t1.sock")).unwrap();
    theirs.set_nonblocking(true).unwrap();
    let mut k = Keeper::spawn(&s, Some("/bin/sh"), true, 120);
    assert_eq!(k.ends(Duration::from_secs(10)).await.unwrap().code(), Some(1));
    assert!(k.stderr().contains("is taken"));
    // theirs is as it was
    assert!(k.sock().exists());
    assert!(theirs.accept().is_err());
}

#[tokio::test]
async fn keys_a_node_sent_just_before_it_went_still_reach_the_shell() {
    let s = Scratch::new("last");
    let k = Keeper::start(&s, 120);
    let mut c = k.first().await;
    c.keys("sleep 0.5; echo waiting-$((5*5))\n").await;
    c.until("waiting-$((5*5))").await;
    drop(c);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    // with output waiting, a node says one thing and goes before the keeper's taken it, so the keeper's
    // first write to it fails: a race, so several times
    for i in 0..6 {
        let mut c = std::os::unix::net::UnixStream::connect(k.sock()).unwrap();
        let keys = format!("touch got-{i}\n");
        let mut m = vec![KEYS];
        m.extend_from_slice(&(keys.len() as u32).to_be_bytes());
        m.extend_from_slice(keys.as_bytes());
        std::io::Write::write_all(&mut c, &m).unwrap();
        drop(c);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !s.folder().join(format!("got-{i}")).exists() {
            assert!(Instant::now() < deadline, "the keys never reached the shell (time {i})");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
    // and the output nobody acked waits for the next
    let (mut c, _) = k.again().await;
    c.until("waiting-25\r\n").await;
}

#[tokio::test]
async fn reading_stops_at_a_mebibyte_kept_and_nothing_is_lost() {
    let s = Scratch::new("mib");
    let k = Keeper::start(&s, 120);
    let mut c = k.first().await;
    // all of it after the node's gone: 8 MB, then a file once the shell's written it all
    c.keys("sleep 1; head -c 8000000 /dev/zero | tr '\\0' a; touch done\n").await;
    c.until("touch done").await;
    drop(c);
    tokio::time::sleep(Duration::from_secs(4)).await;
    let done = s.folder().join("done");
    assert!(!done.exists(), "the shell wrote 8 MB with no node to take it: the keeper read past 1 MiB");
    let (mut c, _) = k.again().await;
    let mut a = 0usize;
    let deadline = Instant::now() + Duration::from_secs(60);
    while a < 8_000_000 && Instant::now() < deadline {
        match c.recv(Duration::from_secs(5)).await {
            Msg::Output(_, b) => {
                a += b.iter().filter(|&&x| x == b'a').count();
                c.ack(c.had).await;
            }
            Msg::Nothing => {}
            m => panic!("{m:?} after {a} a's"),
        }
    }
    // (and the prompt's, when it came after the node went)
    assert!((8_000_000..8_000_010).contains(&a), "{a} a's");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done.exists() {
        assert!(Instant::now() < deadline, "the shell didn't finish");
        let _ = c.recv(Duration::from_millis(100)).await;
        c.ack(c.had).await;
    }
}

#[tokio::test]
async fn a_new_connection_replaces_the_one_before() {
    let s = Scratch::new("new");
    let k = Keeper::start(&s, 120);
    let mut a = k.first().await;
    a.keys("echo a-$((1+1))\n").await;
    a.until("a-2").await;
    let (mut b, _) = k.again().await;
    loop {
        match a.recv(Duration::from_secs(5)).await {
            Msg::Closed => break,
            Msg::Output(..) => {}
            m => panic!("the first connection: {m:?}"),
        }
    }
    let _ = a.send(KEYS, b"echo a-$((2+3))\n").await;
    b.keys("echo b-$((3+4))\n").await;
    let out = b.until("b-7").await;
    assert!(!out.contains("a-5"), "{out:?}");
}

#[tokio::test]
async fn hangup_ends_the_whole_session() {
    let s = Scratch::new("hup");
    let mut k = Keeper::start(&s, 120);
    let mut c = k.first().await;
    // a job, one that ignores the hangup (so needs the SIGKILL), and the shell
    // (no history expansion first, or bash takes `!;` for it)
    c.keys("set +H\n").await;
    c.keys("sleep 1000 & echo bg:$!; (trap '' HUP; exec sleep 1001) & echo stub:$!; echo sh:$$\n").await;
    let out = c.until_it("the pids", true, |out| number_in(out, "\nsh:").is_some()).await;
    let pids = [number_in(&out, "bg:"), number_in(&out, "stub:"), number_in(&out, "\nsh:")].map(Option::unwrap);
    assert!(pids.iter().all(|p| exists(*p)), "{pids:?}");
    c.send(HANGUP, &[]).await.unwrap();
    assert_eq!(c.the_end().await, None, "a hangup isn't an exit");
    // the socket closed once they were gone (but for launchd's reaping)
    assert!(all_gone(&pids, Duration::from_secs(3)).await, "left: {pids:?}");
    assert!(k.ends(Duration::from_secs(5)).await.unwrap().success());
    assert!(!k.sock().exists());
    assert!(!k.dir.join("t1.log").exists(), "an empty log was left");
}

#[tokio::test]
async fn exited_says_the_shells_code_after_all_its_output() {
    let s = Scratch::new("exit");
    let mut k = Keeper::start(&s, 120);
    let mut c = k.first().await;
    c.keys("echo last-$((2+2)); exit 3\n").await;
    c.until("last-4").await;
    assert_eq!(c.the_end().await.as_deref(), Some("the shell exited (3)"));
    assert!(k.ends(Duration::from_secs(5)).await.unwrap().success());
    assert!(!k.sock().exists());
}

#[tokio::test]
async fn a_shell_that_exits_with_no_node_waits_to_tell_one() {
    let s = Scratch::new("tell");
    let mut k = Keeper::start(&s, 120);
    let mut c = k.first().await;
    let pid = shell_pid(&mut c).await;
    c.keys("sleep 1; echo bye-$((2*4)); exit 5\n").await;
    drop(c);
    assert!(all_gone(&[pid], Duration::from_secs(5)).await);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(k.running(), "it went without telling");
    let (mut c, _) = k.again().await;
    c.until("bye-8").await;
    assert_eq!(c.the_end().await.as_deref(), Some("the shell exited (5)"));
    assert!(k.ends(Duration::from_secs(5)).await.unwrap().success());
}

#[tokio::test]
async fn with_no_node_for_its_alone_time_it_ends() {
    let s = Scratch::new("alone");
    let mut k = Keeper::start(&s, 2);
    let mut c = k.first().await;
    let pid = shell_pid(&mut c).await;
    // a node connected keeps it, however long
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(k.running());
    let gone_at = Instant::now();
    drop(c);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(k.running(), "it ended before its alone time");
    assert!(k.ends(Duration::from_secs(8)).await.unwrap().success());
    assert!(gone_at.elapsed() >= Duration::from_secs(2));
    assert!(all_gone(&[pid], Duration::from_secs(3)).await);
    assert!(!k.sock().exists());
}

#[tokio::test]
async fn a_keeper_whose_socket_is_gone_ends_once_no_node_is_connected() {
    let s = Scratch::new("rm");
    let mut k = Keeper::start(&s, 120);
    let mut c = k.first().await;
    let pid = shell_pid(&mut c).await;
    // its folder removed, as a test's scratch folder is: the node connected carries on
    std::fs::remove_dir_all(&k.dir).unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    c.keys("echo still-$((3*3))\n").await;
    c.until("still-9").await;
    let gone_at = Instant::now();
    drop(c);
    assert!(k.ends(Duration::from_secs(6)).await.unwrap().success());
    assert!(gone_at.elapsed() < Duration::from_secs(5), "{:?}", gone_at.elapsed());
    assert!(all_gone(&[pid], Duration::from_secs(3)).await);
}

#[tokio::test]
async fn a_keeper_that_cant_start_its_shell_says_why() {
    let s = Scratch::new("bad");
    let mut k = Keeper::spawn(&s, Some("/no/such/shell"), true, 120);
    let status = k.ends(Duration::from_secs(10)).await.unwrap();
    assert_eq!(status.code(), Some(1));
    let err = k.stderr();
    assert!(err.contains("starting /no/such/shell"), "{err}");
    assert!(!k.sock().exists());
}
