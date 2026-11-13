//! This Mac's device key for Pointman Next (docs/dev/terminals-signing.md, S1 and N3), kept and used as the SwiftUI
//! app keeps its own (ios/MessageBoard/Support/DeviceKey.swift, shared with the Mac):
//!
//! - **The key:** P-256, made in the Secure Enclave, so the private half never leaves the chip. It signs with no
//!   prompt while the Mac is unlocked; the enclave's handle to it lives in a generic-password Keychain item
//!   (swift/DeviceKey.swift, through CryptoKit as the app does). This app's item is its own, as each build of the app
//!   keeps its own ([`SERVICE`]).
//! - **Its fingerprint:** the first 16 hex of SHA-256 over the public key's 65 X9.63 bytes, uppercase, in fours.
//! - **What it signs:** `pointman-sig-v1\n` + a payload of JSON with sorted keys and no spaces, carrying `ws`,
//!   `machine` (by name), `ts` and a random 32-hex `nonce`: ECDSA P-256 over SHA-256, raw r ‖ s, base64.
//! - **Registration** ([`registration`]): core is told its public half once per key and sign-in.
//! - **Machine keys** ([`trust`]): the fingerprints the person confirmed, the only keys a terminal's key is sealed to.
//! - **The owner's check** ([`owner`]): Touch ID or the password before this Mac lets something act as you.

use std::fmt;
use std::sync::Arc;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

#[cfg(target_os = "macos")]
mod enclave;
pub mod owner;
pub mod registration;
#[cfg(any(test, feature = "stand-in"))]
pub mod stand_in;
pub mod trust;

/// The prefix every signed payload goes under (thread 2800 [4002]).
pub const DOMAIN: &str = "pointman-sig-v1\n";

/// The Keychain item's service: the app's (`ai.aurelio.pointman.device-key`), as a build of its own keeps it
/// (PairedBoard.keychain gives the Debug build `.dev`): this app's key is its own device, never the SwiftUI app's.
pub const SERVICE: &str = "ai.aurelio.pointman.device-key.next";

/// Why there's no key or signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    NoEnclave,
    /// the Secure Enclave refused to make or use the key
    Enclave,
    Keychain(i32),
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Problem::NoEnclave => write!(f, "This device has no Secure Enclave, so it can't sign what it opens."),
            Problem::Enclave => write!(f, "The Secure Enclave wouldn't make or use this device's key."),
            Problem::Keychain(status) => write!(f, "The device key couldn't be kept in the Keychain ({status})."),
        }
    }
}

impl std::error::Error for Problem {}

/// What signs: the Secure Enclave's key, or a test's stand-in.
pub trait Signer: Send + Sync {
    /// X9.63, 65 bytes: 04 ‖ X ‖ Y
    fn public_key(&self) -> Result<[u8; 65], Problem>;
    /// ECDSA P-256 over SHA-256 of `data`, raw r ‖ s
    fn sign(&self, data: &[u8]) -> Result<[u8; 64], Problem>;
}

/// What core passes through to the node unchanged: proto's `Signed`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signed {
    /// the device's fingerprint
    pub device: String,
    /// the JSON that was signed
    pub payload: String,
    /// raw r ‖ s, base64
    pub signature: String,
}

impl Signed {
    /// As a request carries it.
    pub fn json(&self) -> Value {
        json!({"device": self.device, "payload": self.payload, "signature": self.signature})
    }
}

/// This app's device key.
#[derive(Clone)]
pub struct DeviceKey {
    signer: Arc<dyn Signer>,
    /// the Keychain item its handle is kept in; None: a stand-in's
    service: Option<Arc<str>>,
}

impl DeviceKey {
    pub fn new(signer: Arc<dyn Signer>) -> DeviceKey {
        DeviceKey { signer, service: None }
    }

    /// This Mac's, in the Secure Enclave, made the first time it's used. None where there's no enclave (an Intel Mac
    /// without a T2, or not a Mac).
    pub fn this_mac() -> Option<DeviceKey> {
        DeviceKey::this_mac_in(SERVICE)
    }

    /// This Mac's key kept under another Keychain service: a device of its own (a test board's), never the app's
    /// ([`SERVICE`]).
    pub fn this_mac_in(service: &str) -> Option<DeviceKey> {
        #[cfg(target_os = "macos")]
        if enclave::available() {
            return Some(DeviceKey { signer: Arc::new(enclave::Enclave::new(service)), service: Some(service.into()) });
        }
        let _ = service;
        None
    }

    /// The Keychain service its handle is kept under; None for a stand-in's.
    pub fn service(&self) -> Option<&str> {
        self.service.as_deref()
    }

    /// The public half as core and the nodes take it: X9.63, base64.
    pub fn public_key(&self) -> Result<String, Problem> {
        Ok(B64.encode(self.signer.public_key()?))
    }

    pub fn fingerprint(&self) -> Result<String, Problem> {
        Ok(fingerprint(&self.signer.public_key()?))
    }

    /// Signs [`DOMAIN`] + `payload`, asking for nothing.
    pub fn sign(&self, payload: &str) -> Result<Signed, Problem> {
        let device = self.fingerprint()?;
        let signature = B64.encode(self.signer.sign(format!("{DOMAIN}{payload}").as_bytes())?);
        Ok(Signed { device, payload: payload.to_string(), signature })
    }
}

/// A generic-password item's data in this Mac's Keychain (`service`, `account`); None when there's none, or no
/// Keychain (not a Mac).
pub fn keychain_item(service: &str, account: &str) -> Result<Option<Vec<u8>>, Problem> {
    #[cfg(target_os = "macos")]
    return enclave::read(service, account);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (service, account);
        Ok(None)
    }
}

/// Keeps `data` as the generic-password item `service`, `account` in this Mac's Keychain (this device only, while it's
/// unlocked), in place of what was there. Err when there's no Keychain (not a Mac).
pub fn set_keychain_item(service: &str, account: &str, data: &[u8]) -> Result<(), Problem> {
    #[cfg(target_os = "macos")]
    return enclave::write(service, account, data);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (service, account, data);
        Err(Problem::Keychain(-4))
    }
}

/// This Mac's name as System Settings › Sharing gives it; None when there's none (or not a Mac).
pub fn computer_name() -> Option<String> {
    #[cfg(target_os = "macos")]
    return enclave::computer_name().map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
    #[cfg(not(target_os = "macos"))]
    None
}

/// "3E9D-2B26-01EA-5740": the first 16 hex (uppercase) of SHA-256 over a key's bytes, in fours, as device and machine
/// keys are both shown.
pub fn fingerprint(raw: &[u8]) -> String {
    let hex: String = Sha256::digest(raw)[..8].iter().map(|b| format!("{b:02X}")).collect();
    hex.as_bytes().chunks(4).map(|c| std::str::from_utf8(c).unwrap()).collect::<Vec<_>>().join("-")
}

/// A fresh nonce: 16 random bytes as 32 hex.
pub fn nonce() -> String {
    let mut b = [0u8; 16];
    rand_core::RngCore::fill_bytes(&mut rand_core::OsRng, &mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Now, in whole unix seconds.
pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// A payload as core and the nodes check it (SignedPayload.make): `fields` plus `ws`, `machine` (its name; left out
/// for what holds on every machine), `ts` and `nonce`, as JSON with sorted keys and no spaces. A field that's `null`
/// stays, as null.
pub fn payload(ws: &str, machine: Option<&str>, fields: &[(&str, Value)], ts: i64, nonce: &str) -> String {
    let mut all = Map::new();
    for (k, v) in fields {
        all.insert((*k).to_string(), v.clone());
    }
    all.insert("ws".into(), ws.into());
    if let Some(m) = machine {
        all.insert("machine".into(), m.into());
    }
    all.insert("ts".into(), ts.into());
    all.insert("nonce".into(), nonce.into());
    let mut out = String::new();
    canonical(&Value::Object(all), &mut out);
    out
}

/// JSON with every object's keys sorted, and no spaces (the app's serde_json keeps insertion order, so it's sorted
/// here rather than trusted).
fn canonical(v: &Value, out: &mut String) {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            out.push('{');
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(k.clone()).to_string());
                out.push(':');
                canonical(&m[k], out);
            }
            out.push('}');
        }
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                canonical(x, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stand_in::{StandIn, verify};

    /// The SwiftUI app's vectors (ios/MessageBoardTests/DeviceKeyTests.swift), from Python's `cryptography`.
    const PUBLIC: &str = "BFFcPW6545a5BNP+yn9U/c0MwemXvzddylFa0KbDtANfRTa+OlDzGPv5pUdZAqIhUCvvDVfgjFOyzApW8X2fk1Q=";
    const PAYLOAD: &str = r#"{"kind":"shell","machine":"studio","nonce":"00112233445566778899aabbccddeeff","op":"terminal.open","ts":1791340800,"ws":"ws_1"}"#;
    const PYTHON_SIGNED: &str = "C2CUOStxm6efhojZdIHYagIkk0WXqqQykpmCqNS90rXA7vkJGLH92eHdt3MZJ+y/JROijQ0yf/WLPd5vgbrWow==";

    fn vectors_key() -> DeviceKey {
        let scalar: Vec<u8> = (1..=32).collect();
        DeviceKey::new(Arc::new(StandIn::from_scalar(&scalar, &B64.decode(PUBLIC).unwrap())))
    }

    #[test]
    fn its_fingerprint_is_the_apps() {
        let key = vectors_key();
        assert_eq!(key.public_key().unwrap(), PUBLIC);
        assert_eq!(key.fingerprint().unwrap(), "4269-8894-31E3-1319");
        // core's rule, worked by hand (node/src/signed.rs): SHA-256 over the 65 bytes, its first 16 hex, uppercase
        let raw = B64.decode(PUBLIC).unwrap();
        assert_eq!(raw.len(), 65);
        let hex: String = Sha256::digest(&raw).iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(fingerprint(&raw).replace('-', ""), hex[..16].to_uppercase());
    }

    #[test]
    fn the_payload_is_sorted_with_no_spaces() {
        let p = payload("ws_1", Some("studio"), &[("op", "terminal.open".into()), ("kind", "shell".into())], 1791340800,
                        "00112233445566778899aabbccddeeff");
        assert_eq!(p, PAYLOAD);
        let nulls = payload("ws_1", Some("m"), &[("folder", Value::Null), ("thread", 868.into()), ("target", "~/a/b".into())], 1, "n");
        assert!(nulls.contains(r#""folder":null"#), "a missing field is null, not left out: {nulls}");
        assert!(nulls.contains(r#""target":"~/a/b""#), "slashes as they are: {nulls}");
        let nested = payload("ws_1", None, &[("target", json!({"z": 1, "a": {"y": 2, "b": 3}}))], 1, "n");
        assert_eq!(nested, r#"{"nonce":"n","target":{"a":{"b":3,"y":2},"z":1},"ts":1,"ws":"ws_1"}"#, "sorted all the way down; no machine for a join");
        assert_eq!(nonce().len(), 32);
        assert_ne!(nonce(), nonce());
    }

    /// Python signed it; the check here is the node's (p256 there, ring here), so the forms agree.
    #[test]
    fn a_signature_from_python_checks() {
        let public = B64.decode(PUBLIC).unwrap();
        let sig = B64.decode(PYTHON_SIGNED).unwrap();
        assert!(verify(&public, format!("{DOMAIN}{PAYLOAD}").as_bytes(), &sig));
        assert!(!verify(&public, PAYLOAD.as_bytes(), &sig), "only under its prefix");
    }

    #[test]
    fn what_it_signs_checks_under_its_key_alone() {
        let key = vectors_key();
        let p = payload("ws_1", Some("studio"), &[("op", "session.answer".into()), ("question", "q_1".into())], now(), &nonce());
        let signed = key.sign(&p).unwrap();
        assert_eq!(signed.device, "4269-8894-31E3-1319");
        assert_eq!(signed.payload, p);
        let raw = B64.decode(&signed.signature).unwrap();
        assert_eq!(raw.len(), 64, "raw r ‖ s");
        assert!(verify(&B64.decode(PUBLIC).unwrap(), format!("{DOMAIN}{p}").as_bytes(), &raw));
        let other = StandIn::new();
        assert!(!verify(&other.public_key().unwrap(), format!("{DOMAIN}{p}").as_bytes(), &raw));
        assert_eq!(signed.json(), json!({"device": signed.device, "payload": p, "signature": signed.signature}));
    }

    #[test]
    fn this_macs_key_is_its_own_item() {
        assert_eq!(SERVICE, "ai.aurelio.pointman.device-key.next", "never the SwiftUI app's item, nor its key");
        assert_eq!(Problem::Keychain(-25300).to_string(), "The device key couldn't be kept in the Keychain (-25300).");
        // where the enclave is, the app's key is kept under its own service, another device's under its own; making
        // either touches no item (the enclave and the Keychain are asked when it signs or gives its public half)
        if let Some(key) = DeviceKey::this_mac() {
            assert_eq!(key.service(), Some(SERVICE));
            assert_eq!(DeviceKey::this_mac_in("ai.aurelio.pointman.device-key.next.test").unwrap().service(), Some("ai.aurelio.pointman.device-key.next.test"));
        }
        assert_eq!(vectors_key().service(), None, "a stand-in's is in no item");
    }
}
