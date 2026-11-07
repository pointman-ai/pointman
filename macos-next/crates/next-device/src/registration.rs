//! Telling core this Mac's key (DeviceRegistration in the SwiftUI app's Support/DeviceKey.swift): its public half and
//! kind, once per key and sign-in, then kept. Core knows a device by the token that posted its key, so a new sign-in
//! posts it again; and when the key changed, the old one is taken off the list. The device then waits until one of the
//! person's devices that's in lets it in (terminals-signing.md, "One check per device").
//!
//! The request is core's `CreateDevice`: `{"device": {"label", "key", "kind": "KIND_DESKTOP"}}`. Its name goes in
//! `label`, which is what core reads; `name` is the short name core makes from it, never sent. A failure comes back in
//! core's words, for the app to show, rather than being dropped.

use std::path::Path;

use pointman_client::Client;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{DeviceKey, trust};

/// The built-in group its settings read (docs/dev/config.md): app.desktop.toml, as the Mac app's.
pub const KIND: &str = "desktop";

/// What it's called in the person's device list: this Mac's name (System Settings › Sharing), as the Mac app says it.
pub fn label() -> String {
    #[cfg(target_os = "macos")]
    if let Some(name) = crate::enclave::computer_name().map(|n| n.trim().to_string()).filter(|n| !n.is_empty()) {
        return name;
    }
    "Pointman on this Mac".into()
}

/// Which sign-in this is, without keeping its token: the start of its SHA-256, 16 hex.
pub fn sign_in(token: &str) -> String {
    Sha256::digest(token.as_bytes())[..8].iter().map(|b| format!("{b:02x}")).collect()
}

/// What's kept once core has the key: `"<fingerprint> <sign-in> desktop"`.
pub fn mark(fingerprint: &str, token: &str) -> String {
    format!("{fingerprint} {} {KIND}", sign_in(token))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Registered {
    /// core had it already, for this key and sign-in: nothing was sent
    Already { fingerprint: String },
    /// sent now; `existed`: core had the key already. `replaced`: an earlier key's fingerprint, taken off the list.
    Now { fingerprint: String, existed: bool, replaced: Option<String> },
}

fn call(client: &Client, method: &str, req: &Value) -> Result<Value, String> {
    futures::executor::block_on(client.call::<Value, Value>(method, req)).map_err(|e| e.to_string())
}

/// Makes sure core has this device's key for this sign-in (`token`, the one `client` uses), unless `mark_file` says it
/// has. A failure is core's answer, as words to show.
pub fn ensure(client: &Client, key: &DeviceKey, token: &str, label: &str, mark_file: &Path) -> Result<Registered, String> {
    let before = std::fs::read_to_string(mark_file).ok().map(|s| s.trim().to_string());
    let fingerprint = key.fingerprint().map_err(|e| e.to_string())?;
    if before.as_deref() == Some(mark(&fingerprint, token).as_str()) {
        return Ok(Registered::Already { fingerprint });
    }
    let req = json!({"device": {"label": label, "key": key.public_key().map_err(|e| e.to_string())?, "kind": "KIND_DESKTOP"}});
    let made = call(client, "CreateDevice", &req).map_err(|e| format!("Core didn't take this device's key: {e}"))?;
    let made_fp = made
        .get("device")
        .and_then(|d| d.get("fingerprint"))
        .and_then(|f| f.as_str())
        .filter(|f| !f.is_empty())
        .ok_or("Core's answer had no device.")?
        .to_string();
    if let Some(dir) = mark_file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    std::fs::write(mark_file, mark(&made_fp, token)).map_err(|e| format!("{}: {e}", mark_file.display()))?;
    let old = before.and_then(|b| b.split(' ').next().map(str::to_string)).filter(|old| !trust::same(old, &made_fp));
    let replaced = old.filter(|old| remove(client, old));
    Ok(Registered::Now { fingerprint: made_fp, existed: made.get("existed").and_then(|e| e.as_bool()).unwrap_or(false), replaced })
}

/// This device's last key, gone from the Keychain: off the person's device list in core too (nodes that pinned it keep
/// it until it's unpinned there, though it can't sign any more). Whether it was taken off.
fn remove(client: &Client, fingerprint: &str) -> bool {
    let Ok(mine) = call(client, "ListDevices", &json!({})) else { return false };
    let id = mine["devices"].as_array().into_iter().flatten().find(|d| d["fingerprint"].as_str().is_some_and(|f| trust::same(f, fingerprint)));
    let Some(id) = id.and_then(|d| d["id"].as_str()) else { return false };
    call(client, "DeleteDevice", &json!({"device": {"id": id}})).is_ok()
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::stand_in::StandIn;

    type Seen = Arc<Mutex<Vec<(String, String, Value)>>>;

    /// A stand-in core for the device routes. CreateDevice refuses a device without its `label` as core does (422:
    /// /v1's NewDevice wants a name of at least one character) and gives back the key's fingerprint.
    fn core() -> (String, Seen) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen: Seen = Arc::default();
        let log = seen.clone();
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(mut conn) = conn else { continue };
                let mut buf = vec![];
                let mut chunk = [0u8; 4096];
                let (head, mut body) = loop {
                    let n = conn.read(&mut chunk).unwrap_or(0);
                    if n == 0 {
                        break (String::new(), vec![]);
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break (String::from_utf8_lossy(&buf[..i]).to_string(), buf[i + 4..].to_vec());
                    }
                };
                let want: usize = head
                    .lines()
                    .find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap_or(0)))
                    .unwrap_or(0);
                while body.len() < want {
                    let n = conn.read(&mut chunk).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    body.extend_from_slice(&chunk[..n]);
                }
                let mut line = head.lines().next().unwrap_or("").split(' ');
                let (method, path) = (line.next().unwrap_or("").to_string(), line.next().unwrap_or("").to_string());
                let req: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                log.lock().unwrap().push((method.clone(), path.clone(), req.clone()));
                let (status, out) = match (method.as_str(), path.split('?').next().unwrap()) {
                    ("POST", "/v1/me/devices") => {
                        let d = &req["device"];
                        match d["label"].as_str().filter(|l| !l.is_empty()) {
                            None => ("422 Unprocessable Entity", json!({"error": {"code": "invalid_request",
                                     "message": "name: String should have at least 1 character"}})),
                            Some(_) => {
                                let raw = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, d["key"].as_str().unwrap()).unwrap();
                                ("201 Created", json!({"device": {"id": "dev_9", "label": d["label"], "kind": d["kind"],
                                    "fingerprint": crate::fingerprint(&raw), "state": "STATE_WAITING"}}))
                            }
                        }
                    }
                    ("GET", "/v1/me/devices") => ("200 OK", json!({"devices": [{"id": "dev_3", "fingerprint": "AAAA-BBBB-CCCC-DDDD"}]})),
                    ("DELETE", _) => ("200 OK", json!({})),
                    _ => ("404 Not Found", json!({"error": {"code": "not_found", "message": "no such route"}})),
                };
                let out = out.to_string();
                let _ = write!(conn, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len());
            }
        });
        (url, seen)
    }

    fn mark_file(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("next-device-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("device-registered")
    }

    #[test]
    fn core_is_told_the_key_once_with_its_label_and_kind() {
        let (url, seen) = core();
        let client = Client::new(&url, "tok_1");
        let key = DeviceKey::new(Arc::new(StandIn::new()));
        let file = mark_file("once");
        let fp = key.fingerprint().unwrap();
        let got = ensure(&client, &key, "tok_1", "James's MacBook Air", &file).unwrap();
        assert_eq!(got, Registered::Now { fingerprint: fp.clone(), existed: false, replaced: None });
        {
            let seen = seen.lock().unwrap();
            assert_eq!(seen.len(), 1);
            let (method, path, body) = &seen[0];
            assert_eq!((method.as_str(), path.as_str()), ("POST", "/v1/me/devices"));
            assert_eq!(body["device"], json!({"label": "James's MacBook Air", "key": key.public_key().unwrap(), "kind": "KIND_DESKTOP"}));
            assert!(body["device"].get("name").is_none(), "never `name`: it's core's short name, output only");
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap(), mark(&fp, "tok_1"));
        // the same key and sign-in: kept, nothing sent
        assert_eq!(ensure(&client, &key, "tok_1", "James's MacBook Air", &file).unwrap(), Registered::Already { fingerprint: fp.clone() });
        assert_eq!(seen.lock().unwrap().len(), 1);
        // a new sign-in posts it again, so core moves the device onto the new token
        assert!(matches!(ensure(&client, &key, "tok_2", "James's MacBook Air", &file).unwrap(), Registered::Now { replaced: None, .. }));
        assert_eq!(seen.lock().unwrap().len(), 2);
    }

    #[test]
    fn a_registration_core_refuses_comes_back_in_cores_words_and_is_tried_again() {
        let (url, seen) = core();
        let client = Client::new(&url, "tok_1");
        let key = DeviceKey::new(Arc::new(StandIn::new()));
        let file = mark_file("refused");
        let err = ensure(&client, &key, "tok_1", "", &file).unwrap_err();
        assert!(err.starts_with("Core didn't take this device's key:"), "{err}");
        assert!(err.contains("name: String should have at least 1 character"), "core's own words: {err}");
        assert!(!file.exists(), "nothing kept, so the next launch tries again");
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert!(ensure(&client, &key, "tok_1", "Pointman on this Mac", &file).is_ok());
    }

    #[test]
    fn a_new_key_takes_the_old_one_off_the_list() {
        let (url, seen) = core();
        let client = Client::new(&url, "tok_1");
        let file = mark_file("replaced");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, mark("AAAA-BBBB-CCCC-DDDD", "tok_1")).unwrap();
        let key = DeviceKey::new(Arc::new(StandIn::new()));
        let got = ensure(&client, &key, "tok_1", "studio", &file).unwrap();
        assert!(matches!(got, Registered::Now { replaced: Some(ref old), .. } if old == "AAAA-BBBB-CCCC-DDDD"), "{got:?}");
        let calls: Vec<(String, String)> = seen.lock().unwrap().iter().map(|(m, p, _)| (m.clone(), p.clone())).collect();
        assert_eq!(calls[0], ("POST".into(), "/v1/me/devices".into()));
        assert_eq!(calls.last().unwrap(), &("DELETE".into(), "/v1/me/devices/dev_3".into()));
    }

    #[test]
    fn a_sign_in_is_known_without_its_token() {
        let (a, b) = (sign_in("mb_first"), sign_in("mb_second"));
        assert_eq!(a.len(), 16);
        assert_eq!(a, sign_in("mb_first"));
        assert_ne!(a, b);
        assert!(!a.contains("first"));
        assert!(!label().is_empty());
    }
}
