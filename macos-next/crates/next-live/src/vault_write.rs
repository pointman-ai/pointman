//! dd-files (VEL-102): storing a secret, as Swift's VaultWrite.store (Secrets.swift): CreateSecretVersion makes the
//! version (and answers the ask it names), and says which machines to seal it to, with their keys; the value is sealed
//! here to each (VaultSeal: X25519, HKDF-SHA256 with "messageboard secret v1", ChaCha20-Poly1305 bound to the version's
//! number); SealSecretVersion sends the sealed copies. Core never has the value. It runs on a thread of its own, and
//! what it came to waits in the board's state for `take_secret_stored`.

use std::sync::Arc;

use next_board::vault::{SecretDraft, SecretStored, SecretVar, Stored};
use pointman_client::Client;
use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::Shared;

/// The vault's seal's domain for a secret (VaultSeal.info).
pub(crate) const SECRET_INFO: &[u8] = b"messageboard secret v1";

/// A form filled in by someone who has since signed out.
pub(crate) const SOMEONE_ELSE: &str = "Someone else is signed in now. Fill it in again.";

/// `d` stored: sealed here and sent, on a thread; its answer goes in the board's state.
pub(crate) fn store(shared: &Arc<Shared>, client: &Client, d: SecretDraft) -> Result<(), String> {
    let (s, c) = (shared.clone(), client.clone());
    std::thread::Builder::new()
        .name("live-vault".into())
        .spawn(move || {
            let name = d.name.clone();
            let result = stored(&c, &d);
            s.state.lock().unwrap().secrets_stored.push(SecretStored { name, result });
            s.changed();
        })
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// What's sealed: one variable, as a .env line holds it (vault.py's `read`): `{"kind":"env","vars":{NAME: value}}`.
pub(crate) fn payload(name: &str, value: &str) -> Zeroizing<Vec<u8>> {
    let mut vars = serde_json::Map::new();
    vars.insert(name.to_string(), Value::from(value));
    Zeroizing::new(serde_json::to_vec(&json!({"kind": "env", "vars": vars})).unwrap_or_default())
}

/// What a form with several values seals (Swift's `VaultSeal.payload(vars:plain:)`): one record of the filled ones, the
/// shown ones' names in `plain`, sorted, theirs without the whitespace around them.
pub(crate) fn record(vars: &[SecretVar]) -> Zeroizing<Vec<u8>> {
    let (mut out, mut plain) = (serde_json::Map::new(), vec![]);
    for v in vars {
        let value = if v.plain { v.value.trim() } else { v.value.as_str() };
        if value.is_empty() {
            continue;
        }
        out.insert(v.name.clone(), Value::from(value));
        if v.plain {
            plain.push(v.name.clone());
        }
    }
    plain.sort();
    Zeroizing::new(serde_json::to_vec(&json!({"kind": "env", "vars": out, "plain": plain})).unwrap_or_default())
}

/// The item's ref, by its name: a SecretRef's id is core's `secret_N`, which a name never is (core turns the name down
/// as an id: "secret.id: does not match regex pattern", James [80846]).
fn secret_ref(name: &str) -> Value {
    json!({"name": name})
}

fn stored(client: &Client, d: &SecretDraft) -> Result<Stored, String> {
    let me: Value = crate::call(client, "GetMe", json!({}))?;
    // typed by whoever was signed in then: never stored as someone else
    if !d.person.is_empty() && me["me"]["id"].as_str() != Some(d.person.as_str()) {
        return Err(SOMEONE_ELSE.into());
    }
    let ws = me["me"]["workspaces"][0]["id"].as_str().filter(|w| !w.is_empty()).ok_or("You're in no workspace here.")?.to_string();
    let mut ask = json!({"workspace": {"id": ws}, "secret": secret_ref(&d.name)});
    if !d.access.is_empty() {
        ask["access"] = d.access.iter().map(|h| json!({"id": h})).collect();
    }
    if let Some(n) = &d.note {
        ask["note"] = Value::from(n.as_str());
    }
    if let Some(p) = &d.request {
        ask["request"] = json!({"id": p});
    }
    // MB-1190: a command's card moves instead of a second post, so the channel goes with it
    match (&d.post, &d.thread) {
        (Some(p), _) => ask["post"] = json!({"id": p}),
        (None, Some(t)) => ask["channel"] = json!({"id": t}),
        (None, None) => {}
    }
    let made: Value = crate::call(client, "CreateSecretVersion", ask)?;
    let v = &made["secretVersion"];
    let id = v["id"].as_str().filter(|i| !i.is_empty()).ok_or("Core's answer had no secret version.")?;
    let number = id.rsplit('_').next().filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())).ok_or("Core's answer had no secret number.")?;
    let item = v["secret"]["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(&d.name).to_string();
    let payload = if d.vars.is_empty() { payload(&d.name, &d.value) } else { record(&d.vars) };
    let seals = made["sealTo"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| {
            let sealed = crate::open::seal_bytes(&payload, t["key"].as_str().unwrap_or_default(), SECRET_INFO, number.as_bytes())?;
            Ok(json!({"machine": t["machine"].clone(), "sealed": sealed}))
        })
        .collect::<Result<Vec<Value>, String>>()?;
    let _: Value = crate::call(
        client,
        "SealSecretVersion",
        json!({"workspace": {"id": ws}, "secret": secret_ref(&d.name), "secretVersion": {"id": id}, "seals": seals}),
    )?;
    Ok(Stored { item, version: v["version"].as_i64() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD as B64;
    use chacha20poly1305::aead::{Aead, KeyInit, Payload};
    use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
    use next_board::Board;
    use sha2::Sha256;
    use std::time::{Duration, Instant};
    use x25519_dalek::{PublicKey, StaticSecret};

    /// open.rs's tests' machine: its private key is 32 nines
    const MACHINE_PUBLIC: &str = "V9tLNZ8jrl4Ubk4lEgVnBHIlBjSMFQwUdT0Mkz0E1CE=";

    /// The node's side (pointman-vault's open): the payload, if the seal opens for this machine and number.
    fn node_opens(sealed: &str, number: &str) -> Option<Vec<u8>> {
        let raw = B64.decode(sealed).ok()?;
        let (eph, rest) = raw.split_at(32);
        let (nonce, body) = rest.split_at(12);
        let secret = StaticSecret::from([9u8; 32]);
        let shared = secret.diffie_hellman(&PublicKey::from(<[u8; 32]>::try_from(eph).ok()?));
        let salt = [eph, PublicKey::from(&secret).as_bytes()].concat();
        let mut okm = [0u8; 32];
        hkdf::Hkdf::<Sha256>::new(Some(&salt), shared.as_bytes()).expand(SECRET_INFO, &mut okm).unwrap();
        ChaCha20Poly1305::new(Key::from_slice(&okm)).decrypt(Nonce::from_slice(nonce), Payload { msg: body, aad: number.as_bytes() }).ok()
    }

    #[test]
    fn the_payload_is_one_variable_as_the_vault_reads_it() {
        assert_eq!(payload("GRAFANA_API_KEY", "glc_1/2").as_slice(), br#"{"kind":"env","vars":{"GRAFANA_API_KEY":"glc_1/2"}}"#);
    }

    /// VEL-181: several values are one record as the vault and Swift write it: an empty one left out, a shown one named
    /// in `plain` and trimmed, a hidden one as typed.
    #[test]
    fn several_values_are_one_record_naming_the_shown_ones() {
        let v = |name: &str, value: &str, plain| SecretVar { name: name.into(), value: value.into(), plain };
        let sealed = record(&[v("URL", " https://zoom.us ", true), v("EMAIL", "a@b.c", true), v("PASSWORD", " p w ", false), v("CODE", "", false)]);
        let got: Value = serde_json::from_slice(&sealed).unwrap();
        assert_eq!(got, json!({"kind": "env", "vars": {"URL": "https://zoom.us", "EMAIL": "a@b.c", "PASSWORD": " p w "}, "plain": ["EMAIL", "URL"]}));
    }

    /// An ask's secret stored: core makes the version for the ask and its thread, with who else may use it, never
    /// hearing the value; each machine core names gets a seal it opens with its key for that version's number.
    #[test]
    fn a_secret_is_sealed_here_to_each_machine_and_core_never_hears_its_value() {
        let (url, seen) = next_device::stand_in::core(|method, path, _| match (method, path.split('?').next().unwrap()) {
            ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_2", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
            ("POST", p) if p.ends_with("/versions") => (200, json!({"secretVersion": {"id": "sec_12", "secret": {"name": "linear.work"}, "version": 3},
                "sealTo": [{"machine": {"id": "machine_4", "name": "mac-m4"}, "key": MACHINE_PUBLIC}]})),
            ("POST", p) if p.ends_with(":seal") => (200, json!({})),
            _ => (200, json!({})),
        });
        let mut b = crate::LiveBoard::open(&url, "tok");
        let value = "lin_api_s3cret";
        let d = SecretDraft { name: "linear.work".into(), value: value.into(), note: Some("Filing issues only".into()), request: Some("post_70007".into()), thread: Some("ch_30003".into()), access: vec!["mem_21010".into()], ..Default::default() };
        b.store_secret(d).unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        let got = loop {
            if let Some(s) = b.take_secret_stored() {
                break s;
            }
            assert!(Instant::now() < end, "timed out waiting for the store");
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(got.result, Ok(Stored { item: "linear.work".into(), version: Some(3) }));
        let seen = seen.lock().unwrap().clone();
        let body = |end: &str| seen.iter().find(|(m, p, _)| m == "POST" && p.ends_with(end)).map(|(_, p, r)| (p.clone(), r.clone())).unwrap();
        let (path, made) = body("/versions");
        assert_eq!(path, "/v1/workspaces/ws_1/secrets/linear.work/versions");
        // by its name alone: an id is core's secret_N, and a name there is turned down (James [80846])
        assert_eq!(made["secret"], json!({"name": "linear.work"}));
        assert_eq!((made["request"]["id"].as_str(), made["channel"]["id"].as_str()), (Some("post_70007"), Some("ch_30003")));
        assert_eq!(made["access"], json!([{"id": "mem_21010"}]), "by member id only: the form maps a picked name to it (VEL-231)");
        assert_eq!(made["note"], "Filing issues only", "when to use: core keeps it, agents read it");
        assert!(seen.iter().all(|(_, _, r)| !r.to_string().contains(value)), "core never hears the value");
        let (path, seal) = body(":seal");
        assert_eq!(path, "/v1/workspaces/ws_1/secrets/linear.work/versions/sec_12:seal");
        assert_eq!(seal["seals"][0]["machine"]["id"], "machine_4");
        let opened = node_opens(seal["seals"][0]["sealed"].as_str().unwrap(), "12").expect("the machine opens it, for version 12");
        assert_eq!(opened, payload("linear.work", value).to_vec());
        assert_eq!(node_opens(seal["seals"][0]["sealed"].as_str().unwrap(), "13"), None, "bound to its version");
    }

    /// Core turning it down: its words come back, and nothing is sealed.
    #[test]
    fn a_refusal_comes_back_in_cores_words() {
        let (url, seen) = next_device::stand_in::core(|method, path, _| match (method, path.split('?').next().unwrap()) {
            ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_2", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
            ("POST", p) if p.ends_with("/versions") => (403, json!({"error": {"code": "forbidden", "message": "Only the board's owner stores secrets"}})),
            _ => (200, json!({})),
        });
        let mut b = crate::LiveBoard::open(&url, "tok");
        b.store_secret(SecretDraft { name: "X".into(), value: "y".into(), ..Default::default() }).unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        let got = loop {
            if let Some(s) = b.take_secret_stored() {
                break s;
            }
            assert!(Instant::now() < end, "timed out waiting for the store");
            std::thread::sleep(Duration::from_millis(20));
        };
        assert!(got.result.as_ref().is_err_and(|e| e.contains("Only the board's owner stores secrets")), "{:?}", got.result);
        assert!(!seen.lock().unwrap().iter().any(|(_, p, _)| p.ends_with(":seal")));
    }

    /// VEL-181: filled in by one person and Done once core says another is signed in: nothing is made or sealed. Its own
    /// person's goes through.
    #[test]
    fn what_one_person_typed_isnt_stored_as_another() {
        let (url, seen) = next_device::stand_in::core(|method, path, _| match (method, path.split('?').next().unwrap()) {
            ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_2", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
            ("POST", p) if p.ends_with("/versions") => (200, json!({"secretVersion": {"id": "sec_12", "secret": {"name": "X"}, "version": 1}, "sealTo": []})),
            _ => (200, json!({})),
        });
        let mut b = crate::LiveBoard::open(&url, "tok");
        let mut store = |person: &str| {
            b.store_secret(SecretDraft { name: "X".into(), value: "y".into(), person: person.into(), ..Default::default() }).unwrap();
            let end = Instant::now() + Duration::from_secs(10);
            loop {
                if let Some(s) = b.take_secret_stored() {
                    break s.result;
                }
                assert!(Instant::now() < end, "timed out waiting for the store");
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        assert_eq!(store("mem_7"), Err(SOMEONE_ELSE.into()));
        assert!(!seen.lock().unwrap().iter().any(|(m, p, _)| m == "POST" && (p.ends_with("/versions") || p.ends_with(":seal"))), "nothing sent");
        assert!(store("mem_2").is_ok());
    }
}
