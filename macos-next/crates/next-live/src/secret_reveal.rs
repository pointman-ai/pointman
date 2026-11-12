//! dd-chips (VEL-102): a secret's value revealed to the person who asks (`RevealSecret` by its name,
//! `POST …/secrets:reveal` with `secret.name` in the body: the by-name twin of `…/secrets/{secret.id}:reveal`),
//! as the Swift app does it (ios/MessageBoard/Support/SecretChips.swift's SecretReveal):
//!
//! 1. **A key for this reveal alone:** a fresh X25519 key, its private half only in memory, let go when this returns.
//! 2. **Signed by this device:** `secret.reveal` with the name and `to` (that key's public half), the workspace, the
//!    time and a fresh nonce, and no machine: core picks one that's online and holds it.
//! 3. **Sealed by the machine:** its node opens the vault's seal and seals the value again to `to`, in the vault's v1
//!    layout (ephemeral X25519 ‖ nonce ‖ ciphertext ‖ tag), HKDF info `pointman secret reveal v1`, the name and the
//!    ask's nonce as associated data, so the answer opens for this reveal only. Core passes it on as it came.
//! 4. **Opened here** ([`open`]), and the value read out of the vault's payload ([`value`]).

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use next_board::secrets::Phase;
use next_device::DeviceKey;
use pointman_client::{Client, Error};
use rand_core::OsRng;
use serde_json::{Value, json};
use sha2::Sha256;
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroizing;

/// The reveal's own domain (SecretReveal.info).
pub const INFO: &[u8] = b"pointman secret reveal v1";

/// What a board without the route says (Swift's `VaultWrite.said(missing:)`).
pub const MISSING: &str = "This board can't reveal secrets yet.";
/// 409: no machine holding it is online.
pub const OFFLINE: &str = "No machine holding it is online.";
/// A call that never reached core (Swift's LoadFailure offline): Retry.
pub const UNREACHED: &str = "This device couldn't reach the board.";
/// No device key here, or it isn't in yet.
pub const NO_KEY: &str = "This device has no key to sign the ask with: reveal it from your iPhone, iPad or Mac.";

/// Why there's no value (SecretReveal.Failure, with core's refusals beside it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// 409: no machine holding it is online
    Offline,
    /// this device has no key to sign the ask with
    CantSign(String),
    /// what came back can't be shown (not the vault's payload, or a file that isn't text)
    Unreadable(String),
    /// core turned it down (not on its list, no such secret): its words, and asking again won't change it
    Refused(String),
    /// core couldn't be reached
    Unreached(String),
    /// anything else, which asking again can change (a timeout, core failing)
    Failed(String),
}

impl Failure {
    /// What the chip shows for it (SecretChip.phase(after:)): Retry only where asking again can change the answer.
    pub fn phase(self) -> Phase {
        match self {
            Failure::Offline => Phase::Offline(OFFLINE.into()),
            Failure::CantSign(why) | Failure::Unreadable(why) | Failure::Refused(why) => Phase::CantShow(why),
            Failure::Unreached(why) => Phase::Offline(why),
            Failure::Failed(why) => Phase::Failed(why),
        }
    }

    /// A call's error: 409 offline, 405 or a bare 404 a board without the route, another 4xx but 408 and 429 a
    /// refusal in core's words, a call that never reached core offline, and the rest a failure (Retry).
    pub(crate) fn of(e: Error) -> Failure {
        match e {
            Error::Status { status: 409, .. } => Failure::Offline,
            Error::Status { status, code, message, .. }
                if status == 405 || (status == 404 && (code == "http_404" || message == "Not Found" || message.trim().is_empty())) =>
            {
                Failure::Refused(MISSING.into())
            }
            Error::Status { status, message, .. } if (400..500).contains(&status) && status != 408 && status != 429 => Failure::Refused(message),
            Error::Status { message, .. } => Failure::Failed(message),
            Error::Refused(why) | Error::Withheld(why) => Failure::Refused(why),
            Error::Network(_) => Failure::Unreached(UNREACHED.into()),
            e => Failure::Failed(e.to_string()),
        }
    }
}

/// What's signed: op, name and `to`, with the workspace, the time and the nonce. No machine.
pub fn payload(name: &str, to: &str, ws: &str, ts: i64, nonce: &str) -> String {
    next_device::payload(ws, None, &[("op", "secret.reveal".into()), ("name", name.into()), ("to", to.into())], ts, nonce)
}

/// The answer's associated data: the name and the ask's nonce.
pub fn associated(name: &str, nonce: &str) -> String {
    format!("{name}\n{nonce}")
}

/// The machine's answer opened with this reveal's key: base64 of its ephemeral key ‖ nonce ‖ ciphertext ‖ tag.
pub fn open(sealed: &str, key: &StaticSecret, name: &str, nonce: &str) -> Result<Zeroizing<Vec<u8>>, Failure> {
    let bad = || Failure::Unreadable("The machine's answer wasn't sealed as the vault seals.".into());
    let raw = B64.decode(sealed.trim()).map_err(|_| bad())?;
    if raw.len() < 32 + 12 + 16 {
        return Err(bad());
    }
    let (theirs, rest) = raw.split_at(32);
    let (box_nonce, body) = rest.split_at(12);
    let theirs: [u8; 32] = theirs.try_into().map_err(|_| bad())?;
    let shared = key.diffie_hellman(&PublicKey::from(theirs));
    let salt = [theirs.as_slice(), PublicKey::from(key).as_bytes()].concat();
    let mut okm = Zeroizing::new([0u8; 32]);
    hkdf::Hkdf::<Sha256>::new(Some(&salt), shared.as_bytes()).expand(INFO, okm.as_mut()).expect("32 bytes is HKDF-SHA256's to give");
    let aad = associated(name, nonce);
    ChaCha20Poly1305::new(Key::from_slice(okm.as_ref()))
        .decrypt(Nonce::from_slice(box_nonce), Payload { msg: body, aad: aad.as_bytes() })
        .map(Zeroizing::new)
        .map_err(|_| bad())
}

/// `'…'` or `"…"` round a whole value, off (as the vault's `environment()` takes a .env file's quotes off).
pub fn unquoted(v: &str) -> &str {
    let b = v.as_bytes();
    if b.len() >= 2 && matches!(b[0], b'\'' | b'"') && b[b.len() - 1] == b[0] {
        &v[1..v.len() - 1]
    } else {
        v
    }
}

/// A file's size as the apps say it: "3 bytes", "1.2 KB", "4.5 MB".
fn bytes(n: usize) -> String {
    match n {
        1 => "1 byte".into(),
        n if n < 1000 => format!("{n} bytes"),
        n if n < 1_000_000 => format!("{:.1} KB", n as f64 / 1e3),
        n => format!("{:.1} MB", n as f64 / 1e6),
    }
}

/// The value in the vault's payload: the variable named, or the only one, or each as NAME=value; a file's text.
pub fn value(payload: &[u8], name: &str) -> Result<String, Failure> {
    let unread = || Failure::Unreadable("The machine's answer wasn't a value the vault keeps.".into());
    let p: Value = serde_json::from_slice(payload).map_err(|_| unread())?;
    match p["kind"].as_str() {
        Some("env") => {
            let mut vars: Vec<(&str, &str)> =
                p["vars"].as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.as_str(), unquoted(v.as_str()?)))).collect();
            vars.sort();
            if let Some((_, v)) = vars.iter().find(|(k, _)| *k == name) {
                return Ok(v.to_string());
            }
            if let [(_, v)] = vars.as_slice() {
                return Ok(v.to_string());
            }
            Ok(vars.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("\n"))
        }
        Some("file") => {
            let data = p["data"].as_str().and_then(|d| B64.decode(d).ok()).ok_or_else(unread)?;
            let n = data.len();
            String::from_utf8(data).map_err(|_| Failure::Unreadable(format!("It's a file of {}, not text: save_secret writes it to a file.", bytes(n))))
        }
        _ => Err(unread()),
    }
}

/// Asks core for `name`'s value, signed by `device`, in `ws`, and opens the answer. The key it's sealed to is made
/// here and let go when this returns.
pub fn reveal(client: &Client, ws: &str, device: &DeviceKey, name: &str) -> Result<String, Failure> {
    let key = StaticSecret::random_from_rng(OsRng);
    let to = B64.encode(PublicKey::from(&key).as_bytes());
    let nonce = next_device::nonce();
    let asked = payload(name, &to, ws, next_device::now(), &nonce);
    let signed = device.sign(&asked).map_err(|e| Failure::CantSign(e.to_string()))?;
    let req = json!({"workspace": {"id": ws}, "secret": {"name": name}, "signed": signed.json()});
    let got: Value = futures::executor::block_on(client.call("RevealSecret", &req)).map_err(Failure::of)?;
    let sealed = got["sealed"].as_str().unwrap_or_default();
    let opened = open(sealed, &key, name, &nonce)?;
    value(&opened, name)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Arc;

    use next_device::stand_in::{self, StandIn, verify};

    use super::*;

    /// The node's side (pointman-vault's reveal seal), for the tests: `payload` sealed to `to` for `name` and `nonce`.
    pub(crate) fn node_seals(payload: &[u8], to: &str, name: &str, nonce: &str) -> String {
        let theirs: [u8; 32] = B64.decode(to).unwrap().try_into().unwrap();
        let eph = StaticSecret::random_from_rng(OsRng);
        let mine = PublicKey::from(&eph);
        let shared = eph.diffie_hellman(&PublicKey::from(theirs));
        let salt = [mine.as_bytes().as_slice(), &theirs].concat();
        let mut okm = [0u8; 32];
        hkdf::Hkdf::<Sha256>::new(Some(&salt), shared.as_bytes()).expand(INFO, &mut okm).unwrap();
        let box_nonce = [7u8; 12];
        let aad = associated(name, nonce);
        let sealed = ChaCha20Poly1305::new(Key::from_slice(&okm)).encrypt(Nonce::from_slice(&box_nonce), Payload { msg: payload, aad: aad.as_bytes() }).unwrap();
        B64.encode([mine.as_bytes().as_slice(), &box_nonce, &sealed].concat())
    }

    pub(crate) fn env(vars: Value) -> Vec<u8> {
        json!({"kind": "env", "vars": vars}).to_string().into_bytes()
    }

    /// A stand-in core that answers a reveal as a node would: `value` sealed to the ask's `to`, for its name and nonce.
    pub(crate) fn revealing_core(value: &'static str) -> (String, stand_in::Seen) {
        stand_in::core(move |method, path, req| {
            if (method, path) == ("GET", "/v1/me") {
                return (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}}));
            }
            if method != "POST" || !path.ends_with(":reveal") {
                return (404, json!({"error": {"code": "not_found", "message": "no such route"}}));
            }
            let Some(asked) = req["signed"]["payload"].as_str().and_then(|p| serde_json::from_str::<Value>(p).ok()) else {
                return (400, json!({"error": {"code": "invalid_request", "message": "stand-in: not a reveal"}}));
            };
            let (to, nonce, name) = (asked["to"].as_str().unwrap(), asked["nonce"].as_str().unwrap(), asked["name"].as_str().unwrap());
            let mut vars = serde_json::Map::new();
            vars.insert(name.to_string(), value.into());
            let sealed = node_seals(&env(Value::Object(vars)), to, name, nonce);
            (200, json!({"sealed": sealed, "machine": {"name": "mac-m4"}}))
        })
    }

    /// The ask, signed by this device: op, name, a fresh `to`, the workspace, the time and a nonce, no machine. A
    /// stand-in core seals the value to `to` as a node does, and it comes back opened (testTheRevealRoundTrip).
    #[test]
    fn a_reveal_round_trip() {
        let (url, seen) = revealing_core("sk-live-0123456789abcdef");
        let client = Client::new(&url, "tok");
        let signer = Arc::new(StandIn::new());
        let device = DeviceKey::new(signer.clone());
        assert_eq!(reveal(&client, "ws_1", &device, "OPENAI_KEY").as_deref(), Ok("sk-live-0123456789abcdef"));
        let seen = seen.lock().unwrap();
        let (method, path, req) = seen.iter().find(|(_, p, _)| p.ends_with(":reveal")).unwrap();
        // by its name: core's twin of `…/secrets/{secret.id}:reveal` (TYPES-20), the name in the body
        assert_eq!((method.as_str(), path.as_str()), ("POST", "/v1/workspaces/ws_1/secrets:reveal"));
        assert_eq!(req["secret"]["name"].as_str(), Some("OPENAI_KEY"));
        let signed = &req["signed"];
        assert_eq!(signed["device"].as_str().unwrap(), device.fingerprint().unwrap());
        let p = signed["payload"].as_str().unwrap();
        let sig = B64.decode(signed["signature"].as_str().unwrap()).unwrap();
        assert!(verify(&signer.public_key_bytes(), format!("{}{p}", next_device::DOMAIN).as_bytes(), &sig), "signed by this device");
        let asked: Value = serde_json::from_str(p).unwrap();
        assert_eq!((asked["op"].as_str(), asked["name"].as_str(), asked["ws"].as_str()), (Some("secret.reveal"), Some("OPENAI_KEY"), Some("ws_1")));
        assert!(asked.get("machine").is_none(), "core picks a machine that's online");
        assert_eq!(B64.decode(asked["to"].as_str().unwrap()).unwrap().len(), 32);
        assert_eq!(asked["nonce"].as_str().unwrap().len(), 32);
        let mut keys: Vec<&str> = asked.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort();
        assert_eq!(keys, ["name", "nonce", "op", "to", "ts", "ws"]);
        assert!(!req.to_string().contains("sk-live"), "the value never goes up");
    }

    /// On the live board: with no device key in, the chip says so and nothing is asked; with one, it says Asking at once,
    /// then shows the value a stand-in core sealed to it, Copy gives it, and hiding lets it go.
    #[test]
    fn a_chip_on_the_live_board_asks_then_shows_its_value() {
        use next_board::Board;
        use next_board::secrets::Phase;
        let (url, seen) = revealing_core("glc_live");
        let b = crate::LiveBoard::open(&url, "tok");
        b.reveal_secret("post_1", "GRAFANA_API_KEY");
        assert_eq!(b.secret_chip("post_1", "GRAFANA_API_KEY").phase, Phase::CantShow(NO_KEY.into()), "no key in: no ask");
        assert!(!b.secret_chip("post_1", "GRAFANA_API_KEY").phase.can_ask(), "and no Retry");
        b.hide_secret("post_1", None);
        *b.shared.key.lock().unwrap() = Some(DeviceKey::new(Arc::new(StandIn::new())));
        *b.shared.device.lock().unwrap() = Some(next_board::DeviceState::In);
        let v = b.version();
        b.reveal_secret("post_1", "GRAFANA_API_KEY");
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            match b.secret_chip("post_1", "GRAFANA_API_KEY").phase {
                Phase::Asking(_) => assert!(b.secrets_busy(), "asking: the view ticks"),
                Phase::Shown { value, .. } => {
                    assert_eq!(value, "glc_live");
                    break;
                }
                other => panic!("{other:?}"),
            }
            assert!(std::time::Instant::now() < end, "the answer never came");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(b.version() > v, "the window hears it");
        assert_eq!(b.secret_chip("post_2", "GRAFANA_API_KEY"), next_board::secrets::Chip::default(), "another post's chip stays hidden");
        assert_eq!(b.copy_secret("post_1", "GRAFANA_API_KEY").as_deref(), Some("glc_live"));
        assert!(b.secret_chip("post_1", "GRAFANA_API_KEY").copied);
        b.hide_secret("post_1", Some("GRAFANA_API_KEY"));
        assert_eq!(b.secret_chip("post_1", "GRAFANA_API_KEY").phase, Phase::Hidden);
        assert!(b.copy_secret("post_1", "GRAFANA_API_KEY").is_none(), "hidden: nothing to copy");
        assert!(!b.secrets_busy());
        assert_eq!(seen.lock().unwrap().iter().filter(|(_, p, _)| p.ends_with(":reveal")).count(), 1, "the ask with no key sent nothing");
    }

    /// testARevealCoreRefuses: offline, a refusal in core's words, a failure that asking again can change, and a
    /// board without the route.
    #[test]
    fn what_a_refused_reveal_shows() {
        let device = DeviceKey::new(Arc::new(StandIn::new()));
        let asks = |status: u16, body: Value| {
            let (url, _) = stand_in::core(move |_, _, _| (status, body.clone()));
            reveal(&Client::new(&url, "tok"), "ws_1", &device, "OPENAI_KEY").unwrap_err().phase()
        };
        assert_eq!(asks(409, json!({"error": {"code": "conflict", "message": "no machine holding OPENAI_KEY is online"}})), Phase::Offline(OFFLINE.into()));
        let refusal = "you're not on OPENAI_KEY's list: ask whoever stored it to add you";
        assert_eq!(asks(403, json!({"error": {"code": "forbidden", "message": refusal}})), Phase::CantShow(refusal.into()), "a refusal: core's words, no Retry");
        assert_eq!(asks(502, json!({"error": {"code": "bad_gateway", "message": "the node didn't answer"}})), Phase::Failed("the node didn't answer".into()), "Retry");
        assert_eq!(asks(429, json!({"error": {"code": "rate_limited", "message": "slow"}})), Phase::Failed("slow".into()));
        assert_eq!(asks(404, json!({"error": {"code": "http_404", "message": "Not Found"}})), Phase::CantShow(MISSING.into()), "a board without the route");
        assert_eq!(asks(404, json!({"error": {"code": "not_found", "message": "no secret OPENAI_KEY"}})), Phase::CantShow("no secret OPENAI_KEY".into()));
        assert_eq!(asks(200, json!({"sealed": "c2hvcnQ="})), Phase::CantShow("The machine's answer wasn't sealed as the vault seals.".into()));
        // core not reached at all: offline, Retry (the client's own tries take 6 s, so its error is made here)
        let gone = Failure::of(Error::Network("can't reach http://x: connection failed".into())).phase();
        assert_eq!(gone, Phase::Offline(UNREACHED.into()));
        assert!(gone.can_ask());
        assert_eq!(Failure::of(Error::Withheld("Not sent: Next is read-only".into())).phase(), Phase::CantShow("Not sent: Next is read-only".into()));
    }

    /// testTheAnswerOpensForItsRevealOnly: this reveal's key, for this name and nonce only.
    #[test]
    fn the_answer_opens_for_its_reveal_only() {
        let key = StaticSecret::random_from_rng(OsRng);
        let to = B64.encode(PublicKey::from(&key).as_bytes());
        let payload = env(json!({"K": "v"}));
        let sealed = node_seals(&payload, &to, "K", "n1");
        assert_eq!(open(&sealed, &key, "K", "n1").unwrap().as_slice(), payload.as_slice());
        assert!(open(&sealed, &key, "K", "n2").is_err(), "another reveal's");
        assert!(open(&sealed, &key, "J", "n1").is_err(), "another secret's");
        assert!(open(&sealed, &StaticSecret::random_from_rng(OsRng), "K", "n1").is_err(), "another device's");
        assert!(open("c2hvcnQ=", &key, "K", "n1").is_err());
        assert!(open("not base64!", &key, "K", "n1").is_err());
    }

    /// testTheNodesVectorOpens: the node's seal (crates/pointman-vault's `a_reveal_opens_only_on_its_device_for_its_name_and_nonce`)
    /// opens here, the same bytes from fixed keys and nonce.
    #[test]
    fn the_nodes_vector_opens() {
        let key = StaticSecret::from([3u8; 32]);
        assert_eq!(B64.encode(PublicKey::from(&key).as_bytes()), "Xf7dO2vUf2+ijuFdlp1bsOpTd01Ii9r53xxuASSz7yI=");
        let sealed = "pOCSkrZRwni5dyxWn1+puxPZBrRqtoyd+dwrRAn4ogkCAgICAgICAgICAgJqxmVfR2d4nya7kNfgZUCW0NzG+YVBJX4peQtL2jjFaWmwmSZ4CzTjVhynLKNXmBgBcgEhhO6NPs4i/WleE5OI3Q==";
        let opened = open(sealed, &key, "GRAFANA_API_KEY", "000102030405060708090a0b0c0d0e0f").unwrap();
        assert_eq!(std::str::from_utf8(&opened).unwrap(), r#"{"kind":"env","vars":{"GRAFANA_API_KEY":"glc_x"}}"#);
        assert_eq!(value(&opened, "GRAFANA_API_KEY").as_deref(), Ok("glc_x"));
        assert!(open(sealed, &key, "GRAFANA_API_KEY", "000102030405060708090a0b0c0d0e0e").is_err());
    }

    /// testTheValueInThePayload.
    #[test]
    fn the_value_in_the_payload() {
        assert_eq!(value(&env(json!({"K": "v"})), "K").as_deref(), Ok("v"));
        assert_eq!(value(&env(json!({"OTHER": "v"})), "K").as_deref(), Ok("v"), "the only one");
        assert_eq!(value(&env(json!({"B": "2", "A": "1"})), "K").as_deref(), Ok("A=1\nB=2"));
        assert_eq!(value(&env(json!({"K": "\"a b\""})), "K").as_deref(), Ok("a b"), "a .env file's quotes come off");
        assert_eq!(value(&env(json!({"K": "'x'"})), "K").as_deref(), Ok("x"));
        assert_eq!(value(&env(json!({"K": "\"x'"})), "K").as_deref(), Ok("\"x'"), "only a matching pair");
        let file = json!({"kind": "file", "name": "c.json", "data": B64.encode("{}")}).to_string();
        assert_eq!(value(file.as_bytes(), "c.json").as_deref(), Ok("{}"));
        let binary = json!({"kind": "file", "name": "k.der", "data": B64.encode([0xff, 0xfe, 0x00])}).to_string();
        let err = value(binary.as_bytes(), "k.der").unwrap_err();
        assert_eq!(err.clone().phase(), Phase::CantShow("It's a file of 3 bytes, not text: save_secret writes it to a file.".into()));
        assert!(value(b"nope", "K").is_err());
        assert_eq!(unquoted("\""), "\"", "one quote alone stays");
    }
}
