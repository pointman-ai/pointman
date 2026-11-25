//! Requests signed by a person's device (MB-269, step S3; docs/dev/terminals-signing.md): a terminal's
//! open and an answer to an agent's question carry `signed: {device, payload, signature}`, made by a
//! key in the person's phone or Mac. Core passes it through; it can't make one. The node does what it
//! says only when:
//!
//! 1. the device is one pinned on this machine (node-allow.toml's `devices`, added at the machine with
//!    `pointman init`, never by core), or one core gives the key of, as a signed-in device of a person in this
//!    workspace, whose key is the fingerprint's (joined.rs; "One check per device", VEL-100);
//! 2. the signature verifies: ECDSA P-256 with SHA-256, over `"pointman-sig-v1\n" + payload`, raw r‖s;
//! 3. the payload is for this machine and its workspace, `ts` is within 60 s of this clock (a permission
//!    rule's approval that core kept while this node was away: up to a day old, [`verify_queued`]), and its
//!    `nonce` hasn't been seen in the last 10 minutes;
//! 4. the rest matches the job exactly (checked by the caller, [`Signed::matches`]).
//!
//! Refusals say why and which device, never what was signed.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

/// What every signature covers before the payload.
pub const PREFIX: &str = "pointman-sig-v1\n";
/// How far a payload's `ts` may be from this machine's clock, either way.
pub const MAX_SKEW: i64 = 60;
/// How long a nonce is remembered (well past [`MAX_SKEW`], so none is taken twice).
pub const NONCE_TTL: Duration = Duration::from_secs(10 * 60);

/// What a node may require a signature for (node-allow.toml's `require_signed`).
pub const SIGNABLE: [&str; 4] = ["shell", "session", "keys", "answer"];
/// Required once a device is pinned, unless the file says otherwise.
pub const DEFAULT_REQUIRED: [&str; 3] = ["shell", "keys", "answer"];

/// A device pinned on this machine.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Device {
    pub name: String,
    /// The P-256 public key, base64 of its 65-byte X9.63 form (`04‖X‖Y`).
    pub key: String,
    pub fingerprint: String,
    /// Whose it is.
    #[serde(default)]
    pub handle: String,
    /// When it was pinned (unix seconds).
    #[serde(default)]
    pub added: i64,
}

/// A device key's fingerprint: the first 16 hex characters (uppercase) of SHA-256 over its 65 bytes,
/// grouped XXXX-XXXX-XXXX-XXXX. Errors if it isn't a P-256 key.
pub fn fingerprint(key: &str) -> Result<String, String> {
    let raw = B64.decode(key.trim()).map_err(|_| "a device key that isn't base64".to_string())?;
    VerifyingKey::from_sec1_bytes(&raw).map_err(|_| "a device key that isn't a P-256 public key".to_string())?;
    if raw.len() != 65 {
        return Err("a device key that isn't in its 65-byte form".into());
    }
    Ok(group(&hex(&Sha256::digest(&raw)[..8]).to_uppercase()))
}

/// A fingerprint as typed (any case, with or without dashes or spaces), as the node writes them.
pub fn normalize(fp: &str) -> String {
    group(&fp.chars().filter(|c| c.is_ascii_hexdigit()).collect::<String>().to_uppercase())
}

fn group(s: &str) -> String {
    s.as_bytes().chunks(4).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join("-")
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// SHA-256 as lowercase hex.
pub fn sha256_hex(b: &[u8]) -> String {
    hex(&Sha256::digest(b))
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// A verified payload, and the device that signed it.
#[derive(Debug, Clone)]
pub struct Signed {
    pub payload: Map<String, Value>,
    pub device: Device,
}

impl Signed {
    /// Each `(field, value)` is exactly what was signed: written out, even when it's `null`, and of the
    /// same type (`1`, not `1.0` or `true`).
    pub fn matches(&self, fields: &[(&str, Value)]) -> Result<(), String> {
        for (k, want) in fields {
            if self.payload.get(*k) != Some(want) {
                return Err(format!("what {} signed doesn't match the request ({k})", self.device.fingerprint));
            }
        }
        Ok(())
    }
}

/// The nonces seen lately, shared by every check on this node.
#[derive(Default)]
pub struct Nonces(Mutex<HashMap<String, i64>>);

impl Nonces {
    /// True the first time a nonce is seen (within [`NONCE_TTL`]).
    fn first(&self, nonce: &str, at: i64) -> bool {
        let mut seen = self.0.lock().unwrap();
        seen.retain(|_, t| at - *t < NONCE_TTL.as_secs() as i64);
        if seen.contains_key(nonce) {
            return false;
        }
        seen.insert(nonce.to_string(), at);
        true
    }
}

/// What a check needs to know about this node.
pub struct Here<'a> {
    pub machine: &'a str,
    /// The workspace pinned with the devices.
    pub workspace: Option<&'a str>,
    pub devices: &'a [Device],
}

/// Why a device isn't trusted here, and what would make it so: signing in on it (a device is in once it's
/// signed in, VEL-100), or letting it in again from one that's in, for one that was removed ("One check per
/// device", terminals-signing.md); or, on a machine with no workspace pinned yet, `pointman init` there.
pub fn untrusted(here: &Here, fp: &str) -> String {
    let m = here.machine;
    if here.workspace.is_none() {
        return format!("{m} has no device pinned yet: run `pointman init` on {m}");
    }
    format!("this device ({fp}) isn't in: sign in on it, or let it in from a device that's in (Settings › Devices)")
}

/// Whether `signature` (base64 of r‖s) is `key`'s (base64, X9.63) over [`PREFIX`] + `payload`.
pub fn signature_checks(key: &str, payload: &str, signature: &str) -> bool {
    let Some(key) = B64.decode(key.trim()).ok().and_then(|k| VerifyingKey::from_sec1_bytes(&k).ok()) else { return false };
    let Some(sig) = B64.decode(signature).ok().and_then(|s| Signature::from_slice(&s).ok()) else { return false };
    // CryptoKit's S may be either half; the same signature either way
    let sig = sig.normalize_s().unwrap_or(sig);
    key.verify(format!("{PREFIX}{payload}").as_bytes(), &sig).is_ok()
}

/// Checks a request's `signed` ({device, payload, signature}) for `op` (1–3 above); the caller checks
/// the rest against the job with [`Signed::matches`].
pub fn verify(signed: &Value, op: &str, here: &Here, nonces: &Nonces) -> Result<Signed, String> {
    verify_at(signed, op, here, nonces, now())
}

/// As [`verify`], for a request core kept while this node was away (a permission rule's approval: James, thread
/// 1018 [13734]): signed up to `max_age` seconds before now, rather than within [`MAX_SKEW`], and never more than
/// [`MAX_SKEW`] ahead. Its caller's own record on disk (permissions.rs: the requests added) is what stops it being
/// used twice once the nonces are forgotten.
pub fn verify_queued(signed: &Value, op: &str, here: &Here, nonces: &Nonces, max_age: i64) -> Result<Signed, String> {
    check(signed, op, here, nonces, now(), max_age, false)
}

/// [`verify`] for a request the signer couldn't address to a machine, as a secret's reveal (core picks a machine
/// that holds it, after the person's device signs; thread 7431 [13784]): `machine` left out or null is taken here,
/// and one that names a machine must name this one. Its answer is sealed to a key in what was signed, so a payload
/// replayed to another machine gives nothing away.
pub fn verify_any_machine(signed: &Value, op: &str, here: &Here, nonces: &Nonces) -> Result<Signed, String> {
    check(signed, op, here, nonces, now(), MAX_SKEW, true)
}

pub fn verify_at(signed: &Value, op: &str, here: &Here, nonces: &Nonces, at: i64) -> Result<Signed, String> {
    check(signed, op, here, nonces, at, MAX_SKEW, false)
}

fn check(
    signed: &Value,
    op: &str,
    here: &Here,
    nonces: &Nonces,
    at: i64,
    max_age: i64,
    any_machine: bool,
) -> Result<Signed, String> {
    let field = |k: &str| signed.get(k).and_then(Value::as_str).ok_or_else(|| format!("a signature without its {k}"));
    let fp = normalize(field("device")?);
    let device = here.devices.iter().find(|d| normalize(&d.fingerprint) == fp).ok_or_else(|| untrusted(here, &fp))?;
    let key = B64
        .decode(device.key.trim())
        .ok()
        .and_then(|k| VerifyingKey::from_sec1_bytes(&k).ok())
        .ok_or_else(|| format!("the pinned key for {fp} isn't a P-256 key"))?;
    let sig = B64
        .decode(field("signature")?)
        .ok()
        .and_then(|s| Signature::from_slice(&s).ok())
        .ok_or_else(|| "a signature that isn't 64 bytes of r‖s".to_string())?;
    // CryptoKit's S may be either half; the same signature either way
    let sig = sig.normalize_s().unwrap_or(sig);
    let payload_text = field("payload")?;
    key.verify(format!("{PREFIX}{payload_text}").as_bytes(), &sig)
        .map_err(|_| format!("the signature from {fp} doesn't verify"))?;
    let payload: Map<String, Value> = match serde_json::from_str(payload_text) {
        Ok(Value::Object(m)) => m,
        _ => return Err(format!("what {fp} signed isn't a JSON object")),
    };
    let s = |k: &str| payload.get(k).and_then(Value::as_str);
    if s("op") != Some(op) {
        return Err(format!("what {fp} signed isn't a {op}"));
    }
    let unaddressed = any_machine && payload.get("machine").is_none_or(Value::is_null);
    if s("machine") != Some(here.machine) && !unaddressed {
        return Err(format!("what {fp} signed is for another machine, not {}", here.machine));
    }
    let Some(ws) = here.workspace else {
        return Err("this machine has no workspace pinned with its devices: pin a device again".into());
    };
    if s("ws") != Some(ws) {
        return Err(format!("what {fp} signed is for another workspace"));
    }
    let ts = payload.get("ts").and_then(Value::as_i64).ok_or_else(|| format!("what {fp} signed has no time"))?;
    let age = at - ts;
    if age > max_age.max(MAX_SKEW) {
        return Err(if max_age > MAX_SKEW {
            format!("what {fp} signed is {age} s old: one that waited for this node keeps {max_age} s")
        } else {
            format!("what {fp} signed is {} s from this machine's clock (at most {MAX_SKEW})", ts - at)
        });
    }
    if -age > MAX_SKEW {
        return Err(format!("what {fp} signed is {} s from this machine's clock (at most {MAX_SKEW})", ts - at));
    }
    let nonce = s("nonce").filter(|n| n.len() == 32 && n.chars().all(|c| c.is_ascii_hexdigit()));
    let nonce = nonce.ok_or_else(|| format!("what {fp} signed has no nonce of 32 hex characters"))?;
    if !nonces.first(&nonce.to_ascii_lowercase(), at) {
        return Err(format!("what {fp} signed was used before"));
    }
    Ok(Signed { payload, device: device.clone() })
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use p256::ecdsa::signature::Signer;
    use p256::ecdsa::SigningKey;
    use serde_json::json;

    /// A device for tests: its signing key and how the node pins it.
    pub fn device(seed: u8) -> (SigningKey, Device) {
        let sk = SigningKey::from_slice(&[seed; 32]).unwrap();
        let key = B64.encode(sk.verifying_key().to_encoded_point(false).as_bytes());
        let fp = fingerprint(&key).unwrap();
        (
            sk,
            Device {
                name: format!("phone {seed}"),
                key,
                fingerprint: fp,
                handle: "james".into(),
                added: 0,
            },
        )
    }

    /// `signed` as an app sends it: the payload's keys sorted, no spaces.
    pub fn sign(sk: &SigningKey, fp: &str, payload: &Value) -> Value {
        let text = serde_json::to_string(payload).unwrap(); // serde_json's maps are sorted
        let sig: Signature = sk.sign(format!("{PREFIX}{text}").as_bytes());
        json!({"device": fp, "payload": text, "signature": B64.encode(sig.to_bytes())})
    }

    fn payload(at: i64, nonce: &str) -> Value {
        json!({"op": "session.answer", "ws": "ws_1", "machine": "studio", "ts": at, "nonce": nonce,
               "question": "q_1", "pane": "w1:p1", "key": "1"})
    }

    #[test]
    fn fingerprints() {
        let (_, d) = device(7);
        assert_eq!(d.fingerprint.len(), 19);
        assert_eq!(normalize(&d.fingerprint.to_lowercase().replace('-', "")), d.fingerprint);
        assert!(fingerprint("not base64!").is_err());
        assert!(fingerprint(&B64.encode([4u8; 65])).is_err(), "not a point on the curve");
        // core's rule, worked by hand: SHA-256 over the 65 bytes, its first 16 hex, uppercase
        let raw = B64.decode(&d.key).unwrap();
        assert_eq!(d.fingerprint.replace('-', ""), sha256_hex(&raw)[..16].to_uppercase());
    }

    #[test]
    fn a_signed_answer_is_checked_every_way() {
        let (sk, d) = device(1);
        let (other_sk, other) = device(2);
        let devices = [d.clone()];
        let here = Here { machine: "studio", workspace: Some("ws_1"), devices: &devices };
        let at = 1_791_400_000;
        let n = Nonces::default();
        let nonce = |i: u8| format!("{i:032x}");
        let ok =
            verify_at(&sign(&sk, &d.fingerprint, &payload(at, &nonce(1))), "session.answer", &here, &n, at).unwrap();
        assert_eq!(ok.payload["key"], "1");
        assert!(ok.matches(&[("question", json!("q_1")), ("pane", json!("w1:p1")), ("key", json!("1"))]).is_ok());
        assert!(ok.matches(&[("key", json!("2"))]).unwrap_err().contains("doesn't match"));
        // a field left out isn't null, and a number isn't another type (shipwright, [4077])
        assert!(ok.matches(&[("folder", Value::Null)]).unwrap_err().contains("(folder)"));
        let typed = Signed { payload: json!({"thread": 1.0, "t": true}).as_object().unwrap().clone(), ..ok.clone() };
        assert!(typed.matches(&[("thread", json!(1))]).is_err() && typed.matches(&[("t", json!(1))]).is_err());
        let refused = |signed: Value, at2: i64| verify_at(&signed, "session.answer", &here, &n, at2).unwrap_err();
        // the same again: its nonce was used
        assert!(refused(sign(&sk, &d.fingerprint, &payload(at, &nonce(1))), at).contains("used before"));
        // a device that isn't pinned here, even with a good signature
        assert!(refused(sign(&other_sk, &other.fingerprint, &payload(at, &nonce(2))), at).contains("isn't in"));
        // another key's signature under the pinned device's name
        assert!(refused(sign(&other_sk, &d.fingerprint, &payload(at, &nonce(3))), at).contains("doesn't verify"));
        // a payload changed after signing
        let mut s = sign(&sk, &d.fingerprint, &payload(at, &nonce(4)));
        s["payload"] = json!(s["payload"].as_str().unwrap().replace("\"key\":\"1\"", "\"key\":\"2\""));
        assert!(refused(s, at).contains("doesn't verify"));
        // stale or early
        assert!(refused(sign(&sk, &d.fingerprint, &payload(at - 61, &nonce(5))), at).contains("clock"));
        assert!(refused(sign(&sk, &d.fingerprint, &payload(at + 61, &nonce(6))), at).contains("clock"));
        // another machine, another workspace, another op
        let mut p = payload(at, &nonce(7));
        p["machine"] = json!("laptop");
        assert!(refused(sign(&sk, &d.fingerprint, &p), at).contains("another machine"));
        let mut p = payload(at, &nonce(8));
        p["ws"] = json!("ws_2");
        assert!(refused(sign(&sk, &d.fingerprint, &p), at).contains("another workspace"));
        let mut p = payload(at, &nonce(9));
        p["op"] = json!("terminal.open");
        assert!(refused(sign(&sk, &d.fingerprint, &p), at).contains("isn't a session.answer"));
        // no nonce, or a short one
        let mut p = payload(at, "abc");
        assert!(refused(sign(&sk, &d.fingerprint, &p), at).contains("nonce"));
        p.as_object_mut().unwrap().remove("nonce");
        assert!(refused(sign(&sk, &d.fingerprint, &p), at).contains("nonce"));
        // and a nonce comes free again only after ten minutes
        let later = at + NONCE_TTL.as_secs() as i64 + 1;
        assert!(verify_at(&sign(&sk, &d.fingerprint, &payload(later, &nonce(1))), "session.answer", &here, &n, later)
            .is_ok());
        // a node with no workspace pinned refuses everything
        let bare = Here { machine: "studio", workspace: None, devices: &devices };
        let e = verify_at(&sign(&sk, &d.fingerprint, &payload(at, &nonce(11))), "session.answer", &bare, &n, at);
        assert!(e.unwrap_err().contains("no workspace pinned"));
    }

    /// CryptoKit's signatures may carry a high S: the same signature, so it verifies too.
    #[test]
    fn a_high_s_signature_verifies() {
        let (sk, d) = device(3);
        let devices = [d.clone()];
        let here = Here { machine: "studio", workspace: Some("ws_1"), devices: &devices };
        let at = 1_791_400_000;
        let text = serde_json::to_string(&payload(at, &format!("{:032x}", 12))).unwrap();
        let sig: Signature = sk.sign(format!("{PREFIX}{text}").as_bytes());
        let high = match sig.normalize_s() {
            Some(_) => sig, // it was the high one already
            None => {
                let (r, s) = sig.split_scalars();
                Signature::from_scalars(r, -*s).unwrap()
            }
        };
        assert!(high.normalize_s().is_some(), "it is the high one");
        let signed = json!({"device": d.fingerprint, "payload": text, "signature": B64.encode(high.to_bytes())});
        assert!(verify_at(&signed, "session.answer", &here, &Nonces::default(), at).is_ok());
    }
}
