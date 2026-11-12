//! Opening a terminal from Pointman Next, signed by this Mac's device key (docs/dev/terminals-signing.md §3 and §6),
//! as the SwiftUI app opens one (Support/TerminalSigning.swift, Support/Terminals.swift, AppModel.sealingKey):
//!
//! 1. A fresh 32-byte key for the terminal's frames.
//! 2. **The machine's key, checked (§6):** core lists the machine's vault key (`ListMachines`), and the key is sealed
//!    only to one whose fingerprint the person confirmed on this device ([`MachineTrust`]); a new one is asked about
//!    first, so a core handing out a key of its own can't sit in the middle.
//! 3. **Sealed** to it: the vault's v1 layout (ephemeral X25519 ‖ nonce ‖ ciphertext ‖ tag, 92 bytes), HKDF info
//!    `pointman terminal v1`, the machine's name and the kind as associated data, as the node opens it.
//! 4. **Signed:** `terminal.open` with the kind, the agent's handle, the folder, `open_id`, `sealed_key_sha256` (and a
//!    shell's command), under the device key; core passes the signature on to the node, which checks it.
//!
//! There's no unsigned open: [`open`] takes the device key, and nothing here opens without it.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use next_device::trust::{MachineTrust, fingerprint_of_key};
use next_device::{DeviceKey, Signed};
use pointman_client::Client;
use rand_core::{OsRng, RngCore};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroizing;

/// The terminal key's own domain (thread 2800 [3956]).
const KEY_INFO: &[u8] = b"pointman terminal v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Shell,
    Session,
}

impl Kind {
    /// as it's signed and sealed for
    pub fn word(self) -> &'static str {
        match self {
            Kind::Shell => "shell",
            Kind::Session => "session",
        }
    }

    fn proto(self) -> &'static str {
        match self {
            Kind::Shell => "KIND_SHELL",
            Kind::Session => "KIND_SESSION",
        }
    }
}

/// What's opened: a shell (in a folder, maybe running one line) or an agent's session, on a machine (its id or name).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub machine: String,
    pub kind: Kind,
    /// a session's agent
    pub handle: Option<String>,
    /// where a shell starts: home when none
    pub folder: Option<String>,
    /// the one line a shell runs instead of a prompt (EXT-16)
    pub command: Option<String>,
    /// an agent let type in a shell, and until when (unix seconds): an agent's layout pane asks for one (Swift's
    /// TerminalDriver: always typing, for an hour); signed with the rest, so core can't grant it (dd-panes)
    pub driver: Option<(String, i64)>,
    /// the layout pane's `ref` this opens: core routes the agent's typing by it (not signed)
    pub pane_ref: Option<String>,
}

/// A machine as core lists it: its key once it's approved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Machine {
    pub id: String,
    pub name: String,
    pub key: Option<String>,
}

/// A terminal opened here: its id, and the key its frames are sealed with.
pub struct Opened {
    pub id: String,
    pub key: Zeroizing<[u8; 32]>,
}

/// `key` sealed to a machine's vault key (base64) for `machine` (its name) and `kind`.
pub fn seal_terminal_key(key: &[u8; 32], machine_key: &str, machine: &str, kind: &str) -> Result<String, String> {
    let mut nonce = [0u8; 12];
    OsRng.fill_bytes(&mut nonce);
    seal_with(key, machine_key, machine, kind, StaticSecret::random_from_rng(OsRng), nonce)
}

fn seal_with(key: &[u8; 32], machine_key: &str, machine: &str, kind: &str, eph: StaticSecret, nonce: [u8; 12]) -> Result<String, String> {
    let aad = format!("{machine}\n{kind}");
    seal_core(key, machine_key, KEY_INFO, aad.as_bytes(), eph, nonce).map_err(|e| e.unwrap_or("couldn't seal the terminal's key").to_string())
}

/// dd-files: `payload` sealed to a machine's vault key (base64) as the vault's seal is made in any domain (Swift's
/// VaultSeal.seal): its info and what it's bound to (`aad`). A secret's: "messageboard secret v1" and its number.
pub(crate) fn seal_bytes(payload: &[u8], machine_key: &str, info: &[u8], aad: &[u8]) -> Result<String, String> {
    let mut nonce = [0u8; 12];
    OsRng.fill_bytes(&mut nonce);
    seal_core(payload, machine_key, info, aad, StaticSecret::random_from_rng(OsRng), nonce).map_err(|e| e.unwrap_or("couldn't seal it").to_string())
}

/// The seal: an ephemeral X25519 key agreed with the machine's, HKDF-SHA256 (salt: both public keys, `info`), then
/// ChaCha20-Poly1305 bound to `aad`; base64 of the ephemeral key, the nonce and the box. Err(Some): the machine's key
/// isn't one; Err(None): the box couldn't be made.
fn seal_core(payload: &[u8], machine_key: &str, info: &[u8], aad: &[u8], eph: StaticSecret, nonce: [u8; 12]) -> Result<String, Option<&'static str>> {
    let theirs: [u8; 32] = B64
        .decode(machine_key.trim())
        .ok()
        .and_then(|raw| raw.try_into().ok())
        .ok_or(Some("A machine's key isn't a key the vault can seal to."))?;
    let mine = PublicKey::from(&eph);
    let shared = eph.diffie_hellman(&PublicKey::from(theirs));
    let salt = [mine.as_bytes().as_slice(), &theirs].concat();
    let mut okm = Zeroizing::new([0u8; 32]);
    hkdf::Hkdf::<Sha256>::new(Some(&salt), shared.as_bytes()).expand(info, okm.as_mut()).expect("32 bytes is HKDF-SHA256's to give");
    let sealed = ChaCha20Poly1305::new(Key::from_slice(okm.as_ref()))
        .encrypt(Nonce::from_slice(&nonce), Payload { msg: payload, aad })
        .map_err(|_| None)?;
    Ok(B64.encode([mine.as_bytes().as_slice(), &nonce, &sealed].concat()))
}

/// SHA-256 of the sealed key's 92 bytes (not its base64), lowercase hex ([4007]).
pub fn sealed_key_sha256(sealed: &str) -> String {
    Sha256::digest(B64.decode(sealed).unwrap_or_default()).iter().map(|b| format!("{b:02x}")).collect()
}

/// The id the app picks for an open, 24 of [A-Za-z0-9_-]: core binds its terminal's id to it.
pub fn open_id() -> String {
    let mut b = [0u8; 18];
    OsRng.fill_bytes(&mut b);
    B64.encode(b).replace('+', "-").replace('/', "_")
}

/// The open's payload: what it opens, where, and the key it carries; `machine_name` as the node knows itself.
pub fn open_payload(target: &Target, machine_name: &str, ws: &str, sealed_key: &str, open_id: &str, ts: i64, nonce: &str) -> String {
    let opt = |v: &Option<String>| v.as_ref().map_or(Value::Null, |s| Value::String(s.clone()));
    let mut fields = vec![
        ("op", Value::from("terminal.open")),
        ("kind", target.kind.word().into()),
        ("handle", opt(&target.handle)),
        ("folder", if target.kind == Kind::Session { Value::Null } else { opt(&target.folder) }),
        ("open_id", open_id.into()),
        ("sealed_key_sha256", sealed_key_sha256(sealed_key).into()),
    ];
    // a shell that starts a program: its line beside the folder, so core can't add, change or drop one; left out
    // otherwise, so a plain shell signs as before
    if target.kind == Kind::Shell
        && let Some(command) = &target.command
    {
        fields.push(("command", command.as_str().into()));
    }
    // an agent asked to type in it (TerminalSigning.openPayload): who, until when and how, signed; left out
    // otherwise, so today's signatures are unchanged
    if target.kind == Kind::Shell
        && let Some((driver, until)) = &target.driver
    {
        fields.push(("driver", driver.as_str().into()));
        fields.push(("driver_until", (*until).into()));
        fields.push(("driver_mode", "type".into()));
    }
    next_device::payload(ws, Some(machine_name), &fields, ts, nonce)
}

/// The machines core lists in `ws`, with their keys.
pub fn list_machines(client: &Client, ws: &str) -> Result<Vec<Machine>, String> {
    let got: Value = futures::executor::block_on(client.call("ListMachines", &json!({"workspace": {"id": ws}, "page": {"limit": 200}})))
        .map_err(|e| e.to_string())?;
    Ok(got["machines"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|m| Machine {
            id: m["id"].as_str().unwrap_or_default().into(),
            name: m["name"].as_str().unwrap_or_default().into(),
            key: m["key"].as_str().filter(|k| !k.is_empty()).map(str::to_string),
        })
        .collect())
}

/// The machine to seal to, with its key, as one the person confirmed on this device (§6): `confirm(name,
/// fingerprint)` asks them the first time a key is seen (they compare it with `pointman machine fingerprint` there),
/// and a yes is kept. An error says why nothing was sealed.
pub fn sealing_key(
    machines: &[Machine],
    machine: &str,
    trust: &MachineTrust,
    confirm: &mut dyn FnMut(&str, &str) -> bool,
) -> Result<(Machine, String), String> {
    let listed = machines.iter().find(|m| m.id == machine || m.name == machine);
    let shown = listed.map_or(machine, |m| m.name.as_str());
    let unapproved = || format!("{shown}'s vault key isn't approved yet (Settings › Privacy & Security), so nothing can be sealed to it.");
    let listed = listed.ok_or_else(unapproved)?;
    let key = listed.key.clone().ok_or_else(unapproved)?;
    let fingerprint = fingerprint_of_key(&key).ok_or_else(unapproved)?;
    if !trust.is_trusted(&fingerprint, &[listed.id.as_str(), listed.name.as_str()]) {
        if !confirm(&listed.name, &fingerprint) {
            return Err(format!("{}'s key ({fingerprint}) wasn't confirmed, so nothing was sealed to it.", listed.name));
        }
        trust.trust(&fingerprint, &listed.id).map_err(|e| e.to_string())?;
    }
    Ok((listed.clone(), key))
}

/// Opens `target` at `cols` × `rows`, signed by `device`: its key sealed to the machine's confirmed key, the open
/// signed, then core's `CreateTerminal`. The terminal's frames then come on the stream with the id it gives.
#[allow(clippy::too_many_arguments)]
pub fn open(
    client: &Client,
    ws: &str,
    device: &DeviceKey,
    trust: &MachineTrust,
    confirm: &mut dyn FnMut(&str, &str) -> bool,
    target: &Target,
    cols: u16,
    rows: u16,
) -> Result<Opened, String> {
    let machines = list_machines(client, ws)?;
    let (machine, machine_key) = sealing_key(&machines, &target.machine, trust, confirm)?;
    let mut key = Zeroizing::new([0u8; 32]);
    OsRng.fill_bytes(key.as_mut());
    let sealed = seal_terminal_key(&key, &machine_key, &machine.name, target.kind.word())?;
    let open_id = open_id();
    let payload = open_payload(target, &machine.name, ws, &sealed, &open_id, next_device::now(), &next_device::nonce());
    let signed: Signed = device.sign(&payload).map_err(|e| e.to_string())?;
    let mut req = json!({"workspace": {"id": ws}, "machine": {"id": machine.id}, "kind": target.kind.proto(),
                         "cols": cols, "rows": rows, "sealedKey": sealed, "openId": open_id, "signed": signed.json()});
    if let Some(handle) = &target.handle {
        req["agent"] = json!({"name": handle});
    }
    if target.kind == Kind::Shell {
        if let Some(folder) = &target.folder {
            req["folder"] = folder.as_str().into();
        }
        if let Some(command) = &target.command {
            req["command"] = command.as_str().into();
        }
        if let Some((driver, until)) = &target.driver {
            req["driver"] = json!({"name": driver});
            req["driverMode"] = json!("DRIVER_MODE_TYPE");
            req["driverUntil"] = json!(next_board::controlled::rfc3339(*until));
        }
        if let Some(r) = &target.pane_ref {
            req["paneRef"] = r.as_str().into();
        }
    }
    let made: Value = futures::executor::block_on(client.call("CreateTerminal", &req)).map_err(|e| e.to_string())?;
    let id = made["terminal"]["id"].as_str().filter(|i| !i.is_empty()).ok_or("Core's answer had no terminal.")?;
    Ok(Opened { id: id.to_string(), key })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use next_device::stand_in::{self, StandIn, verify};

    use super::*;

    /// tests/fixtures/record_terminal_key_seal.swift: CryptoKit's seal (the SwiftUI app's), ephemeral key of 7s, nonce
    /// 1…12, a key of 0x42s for mac-m4's shell, to a machine whose private key is 32 nines.
    const MACHINE_PUBLIC: &str = "V9tLNZ8jrl4Ubk4lEgVnBHIlBjSMFQwUdT0Mkz0E1CE=";
    const CRYPTOKIT_SEALED: &str =
        "E75P6uryBMf9M1j8nAByGIHRdCeBKCJ+xnTzf3/pe20BAgMEBQYHCAkKCwzT6qcahmlN67Y120v+XRcns1ieo7bV8jHqfYy2wq2BGP36NW+DnMF/ZolB8CpKrcI=";

    /// The node's side (pointman-vault's unseal_terminal_key, open_v1), for the tests: the key, if `sealed` opens with
    /// the machine's private key for this machine's name and this kind.
    fn node_opens(sealed: &str, machine_secret: [u8; 32], machine: &str, kind: &str) -> Option<[u8; 32]> {
        let raw = B64.decode(sealed).ok()?;
        if raw.len() != 32 + 12 + 32 + 16 {
            return None;
        }
        let (eph, rest) = raw.split_at(32);
        let (nonce, body) = rest.split_at(12);
        let eph: [u8; 32] = eph.try_into().unwrap();
        let secret = StaticSecret::from(machine_secret);
        let shared = secret.diffie_hellman(&PublicKey::from(eph));
        let salt = [eph.as_slice(), PublicKey::from(&secret).as_bytes()].concat();
        let mut okm = [0u8; 32];
        hkdf::Hkdf::<Sha256>::new(Some(&salt), shared.as_bytes()).expand(KEY_INFO, &mut okm).unwrap();
        let aad = format!("{machine}\n{kind}");
        let key = ChaCha20Poly1305::new(Key::from_slice(&okm)).decrypt(Nonce::from_slice(nonce), Payload { msg: body, aad: aad.as_bytes() }).ok()?;
        key.try_into().ok()
    }

    #[test]
    fn a_terminals_key_is_sealed_as_the_swiftui_app_seals_it() {
        assert_eq!(B64.encode(PublicKey::from(&StaticSecret::from([9u8; 32])).as_bytes()), MACHINE_PUBLIC);
        let nonce: [u8; 12] = std::array::from_fn(|i| i as u8 + 1);
        let ours = seal_with(&[0x42; 32], MACHINE_PUBLIC, "mac-m4", "shell", StaticSecret::from([7u8; 32]), nonce).unwrap();
        assert_eq!(ours, CRYPTOKIT_SEALED, "the same bytes as CryptoKit's");
        assert_eq!(B64.decode(&ours).unwrap().len(), 92);
        assert_eq!(node_opens(&ours, [9; 32], "mac-m4", "shell"), Some([0x42; 32]));
        assert_eq!(node_opens(&ours, [9; 32], "mac-m4", "session"), None, "a key sealed for a shell doesn't open a session");
        assert_eq!(node_opens(&ours, [9; 32], "studio", "shell"), None, "nor on another machine");
        // a fresh one each time, that the node still opens
        let fresh = seal_terminal_key(&[5; 32], MACHINE_PUBLIC, "mac-m4", "session").unwrap();
        assert_ne!(fresh, seal_terminal_key(&[5; 32], MACHINE_PUBLIC, "mac-m4", "session").unwrap());
        assert_eq!(node_opens(&fresh, [9; 32], "mac-m4", "session"), Some([5; 32]));
        assert!(seal_terminal_key(&[5; 32], &B64.encode([1u8; 31]), "mac-m4", "shell").is_err(), "not an X25519 key");
    }

    #[test]
    fn the_open_signs_what_it_opens_and_the_key_it_carries() {
        let shell = Target { machine: "machine_4".into(), kind: Kind::Shell, handle: None, folder: Some("~/x".into()), command: Some("nvim .".into()), driver: None, pane_ref: None };
        let p = open_payload(&shell, "mac-m4", "ws_1", CRYPTOKIT_SEALED, "oid_0123456789abcdef", 1791800000, "00112233445566778899aabbccddeeff");
        let sha = sealed_key_sha256(CRYPTOKIT_SEALED);
        assert_eq!(sha, Sha256::digest(B64.decode(CRYPTOKIT_SEALED).unwrap()).iter().map(|b| format!("{b:02x}")).collect::<String>());
        assert_eq!(p, format!(r#"{{"command":"nvim .","folder":"~/x","handle":null,"kind":"shell","machine":"mac-m4","nonce":"00112233445566778899aabbccddeeff","op":"terminal.open","open_id":"oid_0123456789abcdef","sealed_key_sha256":"{sha}","ts":1791800000,"ws":"ws_1"}}"#),
                   "the machine by its name; sorted, no spaces");
        // a session: its agent, no folder, and never a command
        let session = Target { machine: "mac-m4".into(), kind: Kind::Session, handle: Some("velocity".into()), folder: Some("~/x".into()), command: Some("rm -rf ~".into()), driver: None, pane_ref: None };
        let p: Value = serde_json::from_str(&open_payload(&session, "mac-m4", "ws_1", CRYPTOKIT_SEALED, "oid", 1, "n")).unwrap();
        assert_eq!((p["kind"].as_str(), p["handle"].as_str(), p["folder"].is_null()), (Some("session"), Some("velocity"), true));
        assert!(p.get("command").is_none());
        let id = open_id();
        assert_eq!(id.len(), 24);
        assert!(id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'), "{id}");
    }

    fn machines(key: &str) -> Vec<Machine> {
        vec![Machine { id: "machine_4".into(), name: "mac-m4".into(), key: Some(key.into()) },
             Machine { id: "machine_5".into(), name: "studio".into(), key: None }]
    }

    #[test]
    fn a_machine_key_is_sealed_to_only_once_the_person_has_confirmed_it() {
        let trust = MachineTrust::in_memory();
        let fp = fingerprint_of_key(MACHINE_PUBLIC).unwrap();
        // asked the first time; a no seals nothing and keeps nothing
        let mut asked = vec![];
        let err = sealing_key(&machines(MACHINE_PUBLIC), "mac-m4", &trust, &mut |m, f| {
            asked.push((m.to_string(), f.to_string()));
            false
        })
        .unwrap_err();
        assert_eq!(asked, [("mac-m4".to_string(), fp.clone())]);
        assert!(err.contains("wasn't confirmed"), "{err}");
        assert!(!trust.is_trusted(&fp, &["machine_4"]));
        // a yes is kept under its id, and found again by its name without asking
        let (m, key) = sealing_key(&machines(MACHINE_PUBLIC), "machine_4", &trust, &mut |_, _| true).unwrap();
        assert_eq!((m.name.as_str(), key.as_str()), ("mac-m4", MACHINE_PUBLIC));
        assert!(sealing_key(&machines(MACHINE_PUBLIC), "mac-m4", &trust, &mut |_, _| panic!("asked again")).is_ok());
        // a core that hands over a key of its own: a fingerprint the person never confirmed, asked about, refused
        let swapped = B64.encode(PublicKey::from(&StaticSecret::from([3u8; 32])).as_bytes());
        let mut asked_again = false;
        assert!(sealing_key(&machines(&swapped), "mac-m4", &trust, &mut |_, f| {
            asked_again = f != fp;
            false
        })
        .is_err());
        assert!(asked_again, "the swapped key is asked about, by its own fingerprint");
        // a machine whose key isn't approved, or one core doesn't list
        let err = sealing_key(&machines(MACHINE_PUBLIC), "studio", &trust, &mut |_, _| true).unwrap_err();
        assert!(err.starts_with("studio's vault key isn't approved yet"), "{err}");
        assert!(sealing_key(&machines(MACHINE_PUBLIC), "nowhere", &trust, &mut |_, _| true).is_err());
    }

    #[test]
    fn an_open_is_sealed_to_the_confirmed_key_and_signed_by_this_device() {
        let (url, seen) = stand_in::core(|method, path, _| match (method, path.split('?').next().unwrap()) {
            ("GET", p) if p.ends_with("/machines") => (200, json!({"machines": [
                {"id": "machine_4", "name": "mac-m4", "state": "STATE_APPROVED", "key": MACHINE_PUBLIC}]})),
            ("POST", p) if p.ends_with("/terminals") => (200, json!({"terminal": {"id": "term_7", "kind": "KIND_SHELL"}})),
            _ => (404, json!({"error": {"code": "not_found", "message": "no such route"}})),
        });
        let client = Client::new(&url, "tok");
        let signer = Arc::new(StandIn::new());
        let device = DeviceKey::new(signer.clone());
        let trust = MachineTrust::in_memory();
        let target = Target { machine: "mac-m4".into(), kind: Kind::Shell, handle: None, folder: Some("~/vel29".into()), command: None, driver: None, pane_ref: None };
        let opened = open(&client, "ws_1", &device, &trust, &mut |_, _| true, &target, 100, 30).unwrap();
        assert_eq!(opened.id, "term_7");
        let seen = seen.lock().unwrap();
        let (method, path, req) = seen.iter().find(|(_, p, _)| p.ends_with("/terminals")).unwrap();
        assert_eq!((method.as_str(), path.as_str()), ("POST", "/v1/workspaces/ws_1/terminals"));
        assert_eq!((req["machine"]["id"].as_str(), req["kind"].as_str(), req["cols"].as_i64(), req["rows"].as_i64()),
                   (Some("machine_4"), Some("KIND_SHELL"), Some(100), Some(30)));
        assert_eq!(req["folder"], "~/vel29");
        // the key it carries opens at the node, as this terminal's
        let sealed = req["sealedKey"].as_str().unwrap();
        assert_eq!(node_opens(sealed, [9; 32], "mac-m4", "shell").as_ref(), Some(&*opened.key));
        // signed by this device, over what the node checks against the job
        let signed = &req["signed"];
        assert_eq!(signed["device"].as_str().unwrap(), device.fingerprint().unwrap());
        let payload = signed["payload"].as_str().unwrap();
        let sig = B64.decode(signed["signature"].as_str().unwrap()).unwrap();
        assert!(verify(&signer.public_key_bytes(), format!("{}{payload}", next_device::DOMAIN).as_bytes(), &sig));
        let p: Value = serde_json::from_str(payload).unwrap();
        assert_eq!((p["op"].as_str(), p["machine"].as_str(), p["ws"].as_str(), p["kind"].as_str()),
                   (Some("terminal.open"), Some("mac-m4"), Some("ws_1"), Some("shell")));
        assert_eq!(p["open_id"], req["openId"]);
        assert_eq!(p["sealed_key_sha256"].as_str().unwrap(), sealed_key_sha256(sealed));
        assert_eq!(p["folder"], "~/vel29");
        assert!(p.get("command").is_none(), "a plain shell signs no command");
        assert!(trust.is_trusted(&fingerprint_of_key(MACHINE_PUBLIC).unwrap(), &["machine_4"]));
    }

    #[test]
    fn nothing_is_opened_when_the_person_doesnt_confirm_the_machines_key() {
        let (url, seen) = stand_in::core(|_, path, _| {
            if path.contains("/machines") {
                (200, json!({"machines": [{"id": "machine_4", "name": "mac-m4", "key": MACHINE_PUBLIC}]}))
            } else {
                (200, json!({"terminal": {"id": "term_8"}}))
            }
        });
        let client = Client::new(&url, "tok");
        let device = DeviceKey::new(Arc::new(StandIn::new()));
        let target = Target { machine: "mac-m4".into(), kind: Kind::Session, handle: Some("velocity".into()), folder: None, command: None, driver: None, pane_ref: None };
        assert!(open(&client, "ws_1", &device, &MachineTrust::in_memory(), &mut |_, _| false, &target, 80, 24).is_err());
        assert!(seen.lock().unwrap().iter().all(|(_, p, _)| !p.ends_with("/terminals")), "core never asked to open it");
    }
}
