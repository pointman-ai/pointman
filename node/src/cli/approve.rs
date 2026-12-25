//! `sudo pointman approve <apr_…>` (MB-1107): on a board `pointman up` made, its owner approves a card for this
//! machine at the machine itself, with no phone. It signs as a device signs one, with this machine's own key, which
//! only root reads, so the password sudo asks for is the check. Core takes it only on such a board
//! (MB_LOCAL_BOARD), from this machine, for a card this node asked for, and only while the key is in.
//!
//! What it doesn't stop: agents run as you, so one that can change this binary, its folder or your PATH, or a
//! machine where sudo asks for no password, gets past it. A phone stays the strong way.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use serde_json::{json, Value};

use crate::{config, signed};

/// Approve card `approval` on this machine: shows it, asks y/N on the terminal, signs it with the machine's key
/// (made and registered first if the board has none: in at once only with no device in) and sends it.
pub fn run(approval: &str, agent_toml: Option<&Path>) -> Result<String> {
    super::machine::as_root("pointman approve")?;
    if let Some(c) = agent_toml {
        std::env::set_var("POINTMAN_AGENT_CONFIG", c); // sudo drops it: the waiting command passes its own
    }
    let path = super::machine::sign_key_path();
    ready(&config::default_config_path(), &path, on_board, super::machine::key)?;
    let (sk, _) = super::machine::sign_key(&path, false)?;
    let machine = config::load(&config::Overrides::default())?.machine;
    let core = super::board()?.core(None)?;
    send(&core, approval, &machine, &sk, |card| {
        let mut tty =
            std::fs::OpenOptions::new().read(true).write(true).open("/dev/tty").context("no terminal to ask on")?;
        write!(tty, "{}\nApprove it as you? [y/N] ", shown(card))?;
        let mut said = String::new();
        BufReader::new(&tty).read_line(&mut said)?;
        Ok(matches!(said.trim(), "y" | "Y" | "yes"))
    })
}

/// Its calls to core: the card and the workspace, the person's yes from `ask`, then the signed approve.
fn send(
    core: &super::api::Core,
    approval: &str,
    machine: &str,
    sk: &SigningKey,
    ask: impl FnOnce(&Value) -> Result<bool>,
) -> Result<String> {
    let card = core.get(&format!("/v1/node/approvals/{approval}?machine={machine}"))?;
    let ws = core.get("/v1/node/devices")?["ws"].as_str().unwrap_or_default().to_string();
    if card["state"] != "pending" {
        bail!("{approval} is {}: nothing to approve", card["state"].as_str().unwrap_or("gone"));
    }
    if !ask(&card)? {
        bail!("not approved: it waits for one of your devices, or for 10 minutes");
    }
    let (ts, nonce) = fresh();
    let body = signed_approval(sk, &card, &ws, machine, ts, &nonce)?;
    let (status, answer) = core.request("POST", &format!("/v1/node/approvals/{approval}/approve"), Some(&body), &[])?;
    match status {
        s if s < 400 => Ok(format!("Approved on {machine}: {}", card["command"].as_str().unwrap_or(approval))),
        404 => bail!("core takes an approval made on the machine only on a board `pointman up` made"),
        _ => bail!("core didn't take it: {}", refusal(&answer)),
    }
}

/// Why core said no, ending with the way out when it's this machine's key it didn't take.
pub(crate) fn refusal(answer: &Value) -> String {
    let why = answer["message"].as_str().unwrap_or("refused");
    if why.starts_with("signed.device") {
        return format!("{why}. `{}` registers this machine's key", super::sudo_pointman("machine key"));
    }
    why.to_string()
}

/// The keys the board has for this machine, whoever registered them (`GET /v1/node/devices`, as the node).
pub(crate) fn on_board() -> Result<Vec<Value>> {
    let machine = config::load(&config::Overrides::default())?.machine;
    keys_of(&super::board()?.core(None)?, &machine)
}

fn keys_of(core: &super::api::Core, machine: &str) -> Result<Vec<Value>> {
    let got = core.get("/v1/node/devices")?;
    let devices = got["devices"].as_array().context("core didn't list the board's devices")?;
    Ok(devices.iter().filter(|d| d["kind"] == "machine" && d["name"] == machine).cloned().collect())
}

/// Before this machine's key signs: it's on the board and in. The config's server must be a core on this machine
/// (`http://127.0.0.1:<port>` or `localhost`), whatever any file says, so no other server ever gets the key. A board
/// with no key for this machine (`have`: a new one, whether or not the key file is) gets it by `make`, which is
/// `machine key` itself (MB-1214). One with another key is refused, never given this one: an agent can register a key
/// with the node's token (MB-1109), so which is right is the person's to say.
pub(crate) fn ready(
    config: &Path,
    key: &Path,
    have: impl Fn() -> Result<Vec<Value>>,
    make: impl FnOnce(&Path) -> Result<()>,
) -> Result<()> {
    let text = std::fs::read_to_string(config).with_context(|| format!("no agent config at {}", config.display()))?;
    let server = super::board_from(&text)?.server;
    let on_here = server.strip_prefix("http://").and_then(|a| a.split_once(':')).is_some_and(|(host, port)| {
        matches!(host, "127.0.0.1" | "localhost") && !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit())
    });
    if !on_here {
        bail!("{server} isn't a board on this machine: approving here works only on a board `pointman up` made");
    }
    let mut keys = have()?;
    if keys.is_empty() {
        make(key)?;
        keys = have()?;
    }
    let again = super::sudo_pointman("machine key");
    let ours = if key.exists() {
        let (sk, _) = super::machine::sign_key(key, false)?;
        Some(signed::fingerprint(&super::machine::public_key(&sk)).map_err(anyhow::Error::msg)?)
    } else {
        None
    };
    match keys.iter().find(|k| ours.as_deref().is_some_and(|fp| k["fingerprint"] == fp)) {
        Some(k) if super::devices::is_in(k) => Ok(()),
        Some(_) => {
            bail!("this machine's key waits to be let in: let it in from one of your devices (Settings › Devices)")
        }
        None => bail!(
            "the board has another key for this machine ({}), not the one in {}: `{again}` registers this one, to be \
             let in from one of your devices",
            keys.iter().filter_map(|k| k["fingerprint"].as_str()).collect::<Vec<_>>().join(", "),
            key.display()
        ),
    }
}

/// The card as the person checks it before they say yes: the command, what it does, its routes and its limit.
pub fn shown(card: &Value) -> String {
    let mut lines = vec![
        format!("{} asks to act as you:", card["machine"].as_str().unwrap_or("this machine")),
        format!("  {}", card["command"].as_str().unwrap_or("?")),
        format!("  {}", card["summary"].as_str().unwrap_or("")),
    ];
    for r in card["routes"].as_array().map(Vec::as_slice).unwrap_or_default() {
        lines.push(format!("  may call {} {}", r["method"].as_str().unwrap_or("?"), r["path"].as_str().unwrap_or("?")));
    }
    if let Some(n) = card["limit"].as_i64() {
        lines.push(format!("  at most {n} call{}, for 2 minutes", if n == 1 { "" } else { "s" }));
    }
    lines.join("\n")
}

/// The approve's body: `{op: "approval", id, request_sha256, ws, machine, ts, nonce}` signed with the machine's
/// key as the apps sign theirs (`pointman-sig-v1\n` and the payload, sorted, no spaces; raw r‖s).
pub fn signed_approval(sk: &SigningKey, card: &Value, ws: &str, machine: &str, ts: i64, nonce: &str) -> Result<Value> {
    let (Some(id), Some(sha)) = (card["id"].as_str(), card["request_sha256"].as_str()) else {
        bail!("core didn't say the card's id and hash")
    };
    if ws.is_empty() {
        bail!("core didn't say this machine's workspace");
    }
    let payload: BTreeMap<&str, Value> = BTreeMap::from([
        ("id", json!(id)),
        ("machine", json!(machine)),
        ("nonce", json!(nonce)),
        ("op", json!("approval")),
        ("request_sha256", json!(sha)),
        ("ts", json!(ts)),
        ("ws", json!(ws)),
    ]);
    signed_body(sk, &payload)
}

/// `{signed: {device, payload, signature}}`: `payload` signed with the machine's key as the apps sign theirs.
pub fn signed_body(sk: &SigningKey, payload: &BTreeMap<&str, Value>) -> Result<Value> {
    let text = serde_json::to_string(payload)?;
    let sig: Signature = sk.sign(format!("{}{text}", signed::PREFIX).as_bytes());
    let device = signed::fingerprint(&super::machine::public_key(sk)).map_err(anyhow::Error::msg)?;
    Ok(json!({"signed": {"device": device, "payload": text, "signature": B64.encode(sig.to_bytes())}}))
}

/// A signature's `ts` (now, unix seconds) and `nonce` (32 hex).
pub fn fresh() -> (i64, String) {
    let mut nonce = [0u8; 16];
    rand_core::RngCore::fill_bytes(&mut rand_core::OsRng, &mut nonce);
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).map(|t| t.as_secs() as i64).unwrap_or(0);
    (ts, nonce.iter().map(|b| format!("{b:02x}")).collect())
}

/// The binary `sudo` would run, as an absolute path, when only root or `uid` can change it or its folder; else why
/// not. It narrows what an agent running as you can swap, and doesn't close it: you can change your own files.
#[cfg(unix)]
pub fn sudo_binary(exe: &Path, uid: u32) -> Result<PathBuf, String> {
    use std::os::unix::fs::MetadataExt;
    let exe = exe.canonicalize().map_err(|e| format!("{}: {e}", exe.display()))?;
    for p in [exe.as_path(), exe.parent().unwrap_or(Path::new("/"))] {
        let m = std::fs::metadata(p).map_err(|e| format!("{}: {e}", p.display()))?;
        if m.uid() != 0 && m.uid() != uid {
            return Err(format!("{} belongs to another user", p.display()));
        }
        if m.mode() & 0o022 != 0 {
            return Err(format!("{} can be changed by other users", p.display()));
        }
    }
    Ok(exe)
}

/// Where the offer to approve here looks for sudo, in order: macOS's and most Linux's, then NixOS's setuid wrapper.
/// Never on PATH: an agent running as you can put a `sudo` of its own earlier there, and be handed your password.
pub const SUDO: [&str; 2] = ["/usr/bin/sudo", "/run/wrappers/bin/sudo"];

/// The first of `places` that's there and root's (it, and the file a link names), and that nobody else can change;
/// else why there's none.
#[cfg(unix)]
pub fn system_sudo(places: &[&str]) -> Result<PathBuf, String> {
    use std::os::unix::fs::MetadataExt;
    let roots = |m: &std::fs::Metadata| m.uid() == 0 && m.mode() & 0o022 == 0;
    for place in places {
        let (Ok(link), Ok(file)) = (std::fs::symlink_metadata(place), std::fs::metadata(place)) else { continue };
        if (!link.file_type().is_symlink() && !roots(&link)) || !roots(&file) {
            continue;
        }
        return Ok(PathBuf::from(place));
    }
    Err(format!("no sudo of root's at {}", places.join(" or ")))
}

#[cfg(test)]
#[cfg(unix)]
pub(crate) mod tests {
    use super::*;
    use p256::ecdsa::signature::Verifier;
    use p256::ecdsa::VerifyingKey;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn the_approval_is_signed_as_the_apps_sign_one() {
        let sk = <SigningKey as p256::elliptic_curve::Generate>::generate();
        let card = json!({"id": "apr_3", "request_sha256": "ab", "machine": "studio"});
        let body = signed_approval(&sk, &card, "ws_1", "studio", 1700000000, "n1").unwrap();
        let text = body["signed"]["payload"].as_str().unwrap();
        assert_eq!(
            text,
            r#"{"id":"apr_3","machine":"studio","nonce":"n1","op":"approval","request_sha256":"ab","ts":1700000000,"ws":"ws_1"}"#
        );
        let raw = B64.decode(body["signed"]["signature"].as_str().unwrap()).unwrap();
        let sig = Signature::from_slice(&raw).unwrap();
        let vk = VerifyingKey::from(&sk);
        assert!(vk.verify(format!("{}{text}", signed::PREFIX).as_bytes(), &sig).is_ok());
        assert_eq!(
            body["signed"]["device"],
            json!(signed::fingerprint(&super::super::machine::public_key(&sk)).unwrap())
        );
        assert!(signed_approval(&sk, &json!({"id": "apr_3"}), "ws_1", "studio", 1, "n").is_err());
        assert!(signed_approval(&sk, &card, "", "studio", 1, "n").is_err());
    }

    /// A core that gives `answers` in turn: its address, and what it was asked (the request line, the body).
    pub(crate) fn stand_in(
        answers: Vec<(u16, Value)>,
    ) -> (String, std::thread::JoinHandle<Vec<(String, String)>>) {
        use std::io::Read;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let server = format!("http://{}", listener.local_addr().unwrap());
        let heard = std::thread::spawn(move || {
            let mut got = vec![];
            for (status, answer) in answers {
                let (mut c, _) = listener.accept().unwrap();
                let mut req = Vec::new();
                let mut buf = [0u8; 8192];
                loop {
                    let n = c.read(&mut buf).unwrap();
                    if n == 0 {
                        break;
                    }
                    req.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&req).to_string();
                    let Some((head, body)) = text.split_once("\r\n\r\n") else { continue };
                    let len = head
                        .lines()
                        .find_map(|l| l.to_lowercase().strip_prefix("content-length: ").map(|v| v.parse().unwrap()))
                        .unwrap_or(0);
                    if body.len() >= len {
                        break;
                    }
                }
                let text = String::from_utf8_lossy(&req).to_string();
                got.push((text.lines().next().unwrap().to_string(), text.split_once("\r\n\r\n").unwrap().1.to_string()));
                let body = answer.to_string();
                let head = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                c.write_all(format!("{head}{body}").as_bytes()).unwrap();
            }
            got
        });
        (server, heard)
    }

    /// Through the CLI's real calls to a stand-in core, so a route missing from api::PATHS fails here (a debug
    /// build asserts each call is listed), not on a person's machine.
    #[test]
    fn approving_calls_core_on_listed_routes_only() {
        let (server, heard) = stand_in(vec![
            (200, json!({"id": "apr_3", "state": "pending", "request_sha256": "ab", "command": "pointman spawn trial"})),
            (200, json!({"ws": "ws_1"})),
            (200, json!({"ok": true})),
        ]);
        let sk = <SigningKey as p256::elliptic_curve::Generate>::generate();
        let core = super::super::api::Core::new(&server, "t").unwrap();
        let said = send(&core, "apr_3", "studio", &sk, |card| Ok(card["id"] == "apr_3")).unwrap();
        assert_eq!(said, "Approved on studio: pointman spawn trial");
        let got = heard.join().unwrap();
        let lines: Vec<&str> = got.iter().map(|(l, _)| l.as_str()).collect();
        assert_eq!(
            lines,
            [
                "GET /v1/node/approvals/apr_3?machine=studio HTTP/1.1",
                "GET /v1/node/devices HTTP/1.1",
                "POST /v1/node/approvals/apr_3/approve HTTP/1.1"
            ]
        );
        let sent: Value = serde_json::from_str(&got[2].1).unwrap();
        assert!(sent["signed"]["payload"].as_str().unwrap().contains(r#""id":"apr_3""#), "{sent}");
    }

    #[test]
    fn a_board_not_on_this_machine_is_refused_before_any_key() {
        let dir = std::env::temp_dir().join(format!("pm-ready-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (config, key) = (dir.join("agent.toml"), dir.join("machine-sign.key"));
        for server in [
            "https://example.com",
            "http://127.0.0.1.example.com:80",
            "http://127.0.0.1:80@example.com",
            "http://10.0.0.2:8787",
            "http://localhost",
        ] {
            std::fs::write(&config, format!("server = \"{server}\"\ntoken = \"t\"\n")).unwrap();
            let mut made = false;
            let asked = || -> Result<Vec<Value>> { panic!("{server}: asked") };
            assert!(ready(&config, &key, asked, |_| {
                made = true;
                Ok(())
            }).is_err(), "{server}");
            assert!(!made && !key.exists(), "{server}: no key made or registered");
        }
        for server in ["http://127.0.0.1:18900", "http://localhost:18900/"] {
            std::fs::write(&config, format!("server = \"{server}\"\ntoken = \"t\"\n")).unwrap();
            let _ = std::fs::remove_file(&key);
            let board = std::cell::RefCell::new(vec![]);
            ready(&config, &key, || Ok(board.borrow().clone()), |k| registers(k, "joined", &board)).unwrap();
            assert!(key.exists() && board.borrow().len() == 1, "{server}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// What `machine key` does here: the key made if there's none, and registered.
    fn registers(path: &Path, state: &str, board: &std::cell::RefCell<Vec<Value>>) -> Result<()> {
        let (sk, _) = super::super::machine::sign_key(path, true)?;
        let fp = signed::fingerprint(&super::super::machine::public_key(&sk)).unwrap();
        board.borrow_mut().push(json!({"kind": "machine", "name": "studio", "fingerprint": fp, "state": state}));
        Ok(())
    }

    /// MB-1214: a reinstall keeps the key file, and the new board has never seen the key.
    #[test]
    fn a_kept_key_is_registered_only_on_a_board_with_none_for_this_machine() {
        let dir = std::env::temp_dir().join(format!("pm-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (config, key) = (dir.join("agent.toml"), dir.join("machine-sign.key"));
        std::fs::write(&config, "server = \"http://127.0.0.1:18900\"\ntoken = \"t\"\n").unwrap();
        super::super::machine::sign_key(&key, true).unwrap();
        let kept = std::fs::read(&key).unwrap();
        let never = |_: &Path| -> Result<()> { panic!("registered") };
        let hint = super::super::sudo_pointman("machine key");
        // none on the board: registered, by the same code as `machine key`, and the file kept
        let board = std::cell::RefCell::new(vec![]);
        ready(&config, &key, || Ok(board.borrow().clone()), |k| registers(k, "joined", &board)).unwrap();
        assert_eq!((board.borrow().len(), std::fs::read(&key).unwrap()), (1, kept));
        // there and in: nothing registered again
        ready(&config, &key, || Ok(board.borrow().clone()), never).unwrap();
        // registered but not let in (it was removed, or a device is in already): said before anything opens
        let waits = std::cell::RefCell::new(vec![]);
        let e = ready(&config, &key, || Ok(waits.borrow().clone()), |k| registers(k, "waiting", &waits)).unwrap_err();
        assert!(e.to_string().contains("waits to be let in"), "{e}");
        // another key for this machine, in or not: refused with the way out, this one never registered
        for state in ["joined", "waiting"] {
            let fp = "AAAA-BBBB-CCCC-DDDD";
            let other = json!({"kind": "machine", "name": "studio", "fingerprint": fp, "state": state});
            let e = ready(&config, &key, || Ok(vec![other.clone()]), never).unwrap_err().to_string();
            assert!(e.contains(fp) && e.contains(&hint), "{e}");
            // the same with no key file here: none is made
            let none = dir.join("none.key");
            assert!(ready(&config, &none, || Ok(vec![other.clone()]), never).is_err());
            assert!(!none.exists());
        }
        // the board can't say: nothing registered
        assert!(ready(&config, &key, || bail!("no answer"), never).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_machines_keys_are_the_boards_of_that_name_and_kind() {
        let (server, heard) = stand_in(vec![(200, json!({"ws": "ws_1", "devices": [
            {"kind": "machine", "name": "studio", "fingerprint": "A"},
            {"kind": "machine", "name": "nixos", "fingerprint": "B"},
            {"kind": "desktop", "name": "studio", "fingerprint": "C"},
        ]}))]);
        let got = keys_of(&super::super::api::Core::new(&server, "t").unwrap(), "studio").unwrap();
        assert_eq!(got.iter().map(|k| k["fingerprint"].as_str().unwrap()).collect::<Vec<_>>(), ["A"]);
        assert_eq!(heard.join().unwrap()[0].0, "GET /v1/node/devices HTTP/1.1");
    }

    #[test]
    fn the_card_shows_its_command_routes_and_limit() {
        let card = json!({"machine": "studio", "command": "pointman spawn helper claude", "summary": "Spawn @helper",
                          "routes": [{"method": "POST", "path": "/v1/workspaces/ws_1/agents"}], "limit": 1});
        assert_eq!(
            shown(&card),
            "studio asks to act as you:\n  pointman spawn helper claude\n  Spawn @helper\n  may call POST /v1/workspaces/ws_1/agents\n  at most 1 call, for 2 minutes"
        );
    }

    #[test]
    fn sudo_runs_only_a_binary_others_cant_change() {
        let dir = std::env::temp_dir().join(format!("pm-approve-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // SAFETY: getuid has no preconditions
        let uid = unsafe { libc::getuid() };
        let bin = dir.join("pointman");
        std::fs::write(&bin, "x").unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(dir.as_path(), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(sudo_binary(&bin, uid).unwrap(), bin.canonicalize().unwrap());
        // owned by someone else
        assert!(sudo_binary(&bin, uid + 1).unwrap_err().contains("another user"));
        // writable by others: the file, then its folder
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o775)).unwrap();
        assert!(sudo_binary(&bin, uid).unwrap_err().contains("other users"));
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(dir.as_path(), std::fs::Permissions::from_mode(0o777)).unwrap();
        assert!(sudo_binary(&bin, uid).unwrap_err().contains("other users"));
        // a link is followed to the file it names
        std::fs::set_permissions(dir.as_path(), std::fs::Permissions::from_mode(0o755)).unwrap();
        let link = dir.as_path().join("pm");
        std::os::unix::fs::symlink(&bin, &link).unwrap();
        assert_eq!(sudo_binary(&link, uid).unwrap(), bin.canonicalize().unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sudo_is_one_of_roots_at_a_fixed_place() {
        // the first place that's there and root's: /bin/sh stands in for sudo, root's on every machine tests run on
        let got = system_sudo(&["/no/such/sudo", "/bin/sh"]).unwrap();
        assert_eq!(got, PathBuf::from("/bin/sh"));
        // none there: no sudo, and why
        let none = system_sudo(&["/no/such/sudo", "/nor/this/sudo"]).unwrap_err();
        assert_eq!(none, "no sudo of root's at /no/such/sudo or /nor/this/sudo");
        // SAFETY: getuid has no preconditions
        if unsafe { libc::getuid() } != 0 {
            // one of yours (an agent running as you could have made it) isn't taken, though it's in the list
            let dir = std::env::temp_dir().join(format!("pm-sudo-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let fake = dir.join("sudo");
            std::fs::write(&fake, "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
            let fake = fake.to_str().unwrap();
            assert!(system_sudo(&[fake]).unwrap_err().contains("no sudo of root's"));
            assert_eq!(system_sudo(&[fake, "/bin/sh"]).unwrap(), PathBuf::from("/bin/sh"));
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }
}
