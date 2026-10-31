//! `pointman attach` (P9, MB-346), end to end: the real binary, a real node's shell (/bin/sh in a scratch
//! folder) behind a mock core, and this test in the Pointman app's place: the socket, the hello, the key
//! line, then every frame passed on unchanged, both ways, as the Mac's AttachRelay does.

// Unix only for now: these drive the node through its Unix socket, signals and sh stand-ins (MB-359).
#![cfg(unix)]

mod mock;

use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use mock::{Ctl, Event, Mock, Node, Opts, Scratch, TOKEN};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::UnixListener;
use tokio::sync::mpsc::UnboundedSender;

const MACHINE: &str = "testbox";

/// A device pinned on the node, as the app's key is: it signs a shell's open.
struct Phone {
    sk: p256::ecdsa::SigningKey,
    key: String,
    fp: String,
}

impl Phone {
    fn new(seed: u8) -> Phone {
        use sha2::Digest;
        let sk = p256::ecdsa::SigningKey::from_slice(&[seed; 32]).unwrap();
        let raw = sk.verifying_key().to_encoded_point(false).as_bytes().to_vec();
        let hex: String = sha2::Sha256::digest(&raw)[..8].iter().map(|b| format!("{b:02X}")).collect();
        let fp = format!("{}-{}-{}-{}", &hex[..4], &hex[4..8], &hex[8..12], &hex[12..]);
        Phone { sk, key: B64.encode(raw), fp }
    }

    fn sign(&self, payload: &Value) -> Value {
        use p256::ecdsa::signature::Signer;
        let text = serde_json::to_string(payload).unwrap();
        let sig: p256::ecdsa::Signature = self.sk.sign(format!("pointman-sig-v1\n{text}").as_bytes());
        json!({"device": self.fp, "payload": text, "signature": B64.encode(sig.to_bytes())})
    }
}

fn sha256_hex(b: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

/// The node, taking shells; with a phone, only shells that phone signs (and their keys tagged).
fn node(dir: &Scratch, core: &Mock, phone: Option<&Phone>) -> Node {
    let allow = dir.path("allow.toml");
    let text = match phone {
        Some(p) => format!(
            "questions = false\nworkspace = \"ws_1\"\n[[devices]]\nname = \"phone\"\nkey = \"{}\"\n\
             fingerprint = \"{}\"\nhandle = \"james\"\n",
            p.key, p.fp
        ),
        None => "questions = false\n".into(),
    };
    std::fs::write(&allow, text).unwrap();
    let (key, allow) = (dir.path("secret.key").to_string_lossy().into_owned(), allow.to_string_lossy().into_owned());
    let args = [
        "--kinds",
        "terminal.open",
        "--machine",
        MACHINE,
        "--key-file",
        &key,
        "--allow-file",
        &allow,
        "--shell",
        "/bin/sh",
    ];
    Node::start(dir, &core.url(), TOKEN, &args)
}

/// What core sends the node when the app opens a shell with this key (signed by the phone, if any).
fn open_shell(dir: &Scratch, job: i64, id: &str, key: &[u8; 32], phone: Option<&Phone>) -> Value {
    let public = pointman_vault::MachineKey::load(&dir.path("secret.key")).unwrap().public_key();
    let sealed = pointman_vault::seal_terminal_key(key, &public, MACHINE, "shell").unwrap();
    let mut params = json!({"terminal": id, "kind": "shell", "handle": null, "thread": null, "folder": dir.0,
                            "cols": 100, "rows": 30, "sealed_key": sealed, "keys": true});
    if let Some(p) = phone {
        let oid = "open-0123456789abcdef";
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        let payload = json!({"op": "terminal.open", "ws": "ws_1", "machine": MACHINE, "ts": now,
                             "nonce": format!("{:032x}", 7), "kind": "shell", "handle": null, "thread": null,
                             "folder": dir.0, "open_id": oid, "sealed_key_sha256": sha256_hex(&B64.decode(&sealed).unwrap())});
        params["open_id"] = json!(oid);
        params["signed"] = p.sign(&payload);
    }
    json!({"t": "command", "id": job, "kind": "terminal.open", "params": params})
}

/// The app's side once attach is connected: frames from the node go to attach, attach's go to the node, each line a
/// Frame as the stream has it (TYPES-12); `up` keeps attach's as today's objects.
struct Relay {
    id: String,
    to_attach: OwnedWriteHalf,
    from_attach: Lines<BufReader<OwnedReadHalf>>,
    ctl: UnboundedSender<Ctl>,
    /// what attach sent, in order
    up: Vec<Value>,
    attach_gone: bool,
}

impl Relay {
    /// Passes frames on until `done` says so (true), or `secs` pass (false).
    async fn until(
        &mut self,
        core: &mut Mock,
        screen: &Arc<Mutex<String>>,
        secs: f64,
        done: impl Fn(&[Value], &str) -> bool,
    ) -> bool {
        let deadline = tokio::time::Instant::now() + Duration::from_secs_f64(secs);
        let frames = core.frames.clone();
        while tokio::time::Instant::now() < deadline {
            if done(&self.up, &screen.lock().unwrap()) {
                return true;
            }
            let id = self.id.clone();
            tokio::select! {
                f = core.wait(0.05, |e| match e {
                    Event::Frame { frame, .. } if frame["id"] == id.as_str() && (frame["t"] == "term" || frame["t"] == "term_ctl") => Some(frame),
                    _ => None,
                }) => {
                    if let Some(f) = f {
                        let line = format!("{}\n", frames.wire(&f));
                        let _ = self.to_attach.write_all(line.as_bytes()).await;
                    }
                }
                l = self.from_attach.next_line(), if !self.attach_gone => match l {
                    Ok(Some(l)) => {
                        let f = frames.today(&l);
                        assert_eq!(f["id"], self.id.as_str(), "attach speaks only for its own terminal: {f}");
                        self.ctl.send(Ctl::Send(f.clone())).unwrap();
                        self.up.push(f);
                    }
                    _ => self.attach_gone = true,
                },
            }
        }
        done(&self.up, &screen.lock().unwrap())
    }
}

/// attach as the terminal app starts it, its screen gathered as it comes.
fn attach(socket: &Path) -> (tokio::process::Child, Arc<Mutex<String>>, Arc<Mutex<String>>) {
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_pointman"))
        .args(["attach", "--socket"])
        .arg(socket)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let gather = |mut r: Box<dyn tokio::io::AsyncRead + Unpin + Send>| {
        let text = Arc::new(Mutex::new(String::new()));
        let t = text.clone();
        tokio::spawn(async move {
            let mut buf = [0u8; 4096];
            while let Ok(n) = r.read(&mut buf).await {
                if n == 0 {
                    break;
                }
                t.lock().unwrap().push_str(&String::from_utf8_lossy(&buf[..n]));
            }
        });
        text
    };
    let out = gather(Box::new(child.stdout.take().unwrap()));
    let err = gather(Box::new(child.stderr.take().unwrap()));
    (child, out, err)
}

async fn shell_through_attach(tag: &str, signed: bool) {
    let dir = Scratch::new(tag);
    let mut core = Mock::start(Opts::default()).await;
    let phone = signed.then(|| Phone::new(21));
    let node = node(&dir, &core, phone.as_ref());
    let Some((_, _, _, ctl)) = core.hello(5.0).await else { panic!("no hello; the node's log:\n{}", node.log_text()) };

    // the app makes the socket and starts attach in the terminal app
    let socket = dir.path("a");
    let listener = UnixListener::bind(&socket).unwrap();
    let (mut child, screen, said) = attach(&socket);
    let (conn, _) = tokio::time::timeout(Duration::from_secs(10), listener.accept()).await.unwrap().unwrap();
    std::fs::remove_file(&socket).unwrap();
    let (rd, mut to_attach) = conn.into_split();
    let mut from_attach = BufReader::new(rd).lines();

    // attach says hello first: its pid, as the app checks against the socket's peer
    let hello: Value = serde_json::from_str(&from_attach.next_line().await.unwrap().unwrap()).unwrap();
    assert_eq!(hello["v"], 2);
    assert_eq!(hello["pid"], child.id().unwrap());
    assert!(hello.get("ticket").is_none(), "{hello}");

    // the app opens the shell as always, then hands attach the key; attach types before it's open
    let key = [9u8; 32];
    ctl.send(Ctl::Send(open_shell(&dir, 601, "term_a1", &key, phone.as_ref()))).unwrap();
    let first = json!({"v": 2, "terminal": "term_a1", "key": B64.encode(key), "signed": signed, "seq_up": 0,
                       "cols": 120, "rows": 40});
    to_attach.write_all(format!("{first}\n").as_bytes()).await.unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(b"echo HELLO_$((6*7))\n").await.unwrap();

    let mut relay = Relay { id: "term_a1".into(), to_attach, from_attach, ctl, up: vec![], attach_gone: false };
    assert!(
        relay.until(&mut core, &screen, 15.0, |_, out| out.contains("HELLO_42")).await,
        "the shell's answer on attach's screen; it shows:\n{}\nand said:\n{}",
        screen.lock().unwrap(),
        said.lock().unwrap()
    );
    // attach's frames counted from the app's seq_up, one by one, and only after the node opened it
    let seqs: Vec<u64> = relay.up.iter().filter(|f| f["t"] == "term").map(|f| f["seq"].as_u64().unwrap()).collect();
    assert_eq!(seqs, (0..seqs.len() as u64).collect::<Vec<_>>());
    assert!(relay.up.iter().all(|f| f["t"] == "term"), "no plaintext control from attach yet: {:?}", relay.up);

    // Ctrl-] then . closes it: the node's close (sealed, for a signed shell), then core's own
    stdin.write_all(b"\x1d.").await.unwrap();
    assert!(
        relay
            .until(&mut core, &screen, 10.0, |up, _| up.iter().any(|f| f["t"] == "term_ctl" && f["op"] == "close"))
            .await,
        "attach's close: {:?}",
        relay.up
    );
    let close = relay.up.iter().find(|f| f["t"] == "term_ctl").unwrap().clone();
    assert_eq!(close["reason"], "closed in the terminal");
    let code = tokio::time::timeout(Duration::from_secs(5), child.wait()).await.expect("attach exits").unwrap();
    assert!(code.success(), "{code:?}: {}", said.lock().unwrap());

    // the node closed the shell, and its job ended with attach's reason
    let report = core
        .seen(0, 10.0, |f| f["path"] == "/v1/node/requests/601" && f["body"]["status"] == "done")
        .await
        .expect("the job's report");
    assert!(report["body"]["message"].as_str().unwrap().ends_with(": closed in the terminal"), "{report}");
    let log = node.log_text();
    assert!(!log.contains("HELLO"), "what's typed is never in the node's log:\n{log}");
    assert!(!said.lock().unwrap().contains(&B64.encode(key)), "attach never shows the key");
}

#[tokio::test]
async fn attach_types_into_a_shell_through_the_apps_relay() {
    shell_through_attach("attach", false).await;
}

#[tokio::test]
async fn a_signed_shell_takes_attachs_tagged_keys_and_sealed_close() {
    shell_through_attach("attachs", true).await;
}

#[tokio::test]
async fn attach_says_why_when_the_app_turns_it_away() {
    let dir = Scratch::new("attachno");
    let socket = dir.path("a");
    let listener = UnixListener::bind(&socket).unwrap();
    let (mut child, _, said) = attach(&socket);
    let (conn, _) = listener.accept().await.unwrap();
    let (rd, _wr) = conn.into_split();
    let mut lines = BufReader::new(rd).lines();
    lines.next_line().await.unwrap().unwrap();
    drop(lines); // the app closes it without a key line: not the process it started
    drop(_wr);
    let code = tokio::time::timeout(Duration::from_secs(5), child.wait()).await.unwrap().unwrap();
    assert!(!code.success());
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(said.lock().unwrap().contains("turned this attach away"), "{}", said.lock().unwrap());

    // and no app at all
    let (mut child, _, said) = attach(&dir.path("nothing-here"));
    let code = tokio::time::timeout(Duration::from_secs(5), child.wait()).await.unwrap().unwrap();
    assert!(!code.success());
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(said.lock().unwrap().contains("connecting to the Pointman app"), "{}", said.lock().unwrap());
}
