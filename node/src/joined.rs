//! Devices that joined the network (docs/dev/terminals-signing.md, "One check per device"; James, thread
//! 1018 [7320], [7802]). A device that isn't pinned here is trusted once core shows a chain of signed joins
//! from it back to one this machine pinned, and this node has checked every link. Core can't add a device:
//! each link needs a signature from a device that was in already. A device is trusted for [`KEEP`], then
//! asked about again, so a leave reaches this machine within a minute.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};
use tracing::{debug, warn};

use crate::signed::{self, Device};
use crate::stream::Stream;
use crate::wakes::Allow;

/// The most joins a chain may have.
pub const LINKS: usize = 8;
/// How long a device that joined is trusted before core is asked again.
pub const KEEP: Duration = Duration::from_secs(60);
/// How long one already proven here stays trusted while core can't be asked (the stream is down, or the ask failed):
/// a leave can't reach this node then, so it's short (MB-730; `local.trust_offline_minutes`).
pub const OFFLINE_KEEP: Duration = Duration::from_secs(60 * 60);

/// Checks the chain core sent for `fp` (`{"chain": [{device, key, name, join}, …]}`, X's own join first)
/// against this machine's `roots`, and returns the device it proves. Each link's join is a `device.join`
/// for this workspace, naming that link's device and key, whose fingerprint is the device's; it's signed by
/// the next link's device or, once it reaches one, by a root pinned here, whose pinned key is the one used.
pub fn check_chain(chain: &Value, fp: &str, roots: &[Device], ws: &str) -> Result<Device, String> {
    let fp = signed::normalize(fp);
    let links = chain["chain"].as_array().filter(|l| !l.is_empty()).ok_or_else(|| format!("core sent no chain for {fp}"))?;
    if links.len() > LINKS {
        return Err(format!("{fp}'s chain has {} joins (at most {LINKS})", links.len()));
    }
    let root = |f: &str| roots.iter().find(|d| signed::normalize(&d.fingerprint) == f);
    let mut seen = HashSet::new();
    let mut proven: Option<Device> = None;
    for (i, link) in links.iter().enumerate() {
        let text = |k: &str| link[k].as_str().map(str::trim).filter(|s| !s.is_empty());
        let device = signed::normalize(text("device").ok_or_else(|| format!("join {} names no device", i + 1))?);
        if i == 0 && device != fp {
            return Err(format!("core's chain for {fp} starts at {device}"));
        }
        if !seen.insert(device.clone()) {
            return Err(format!("{fp}'s chain has {device} twice"));
        }
        let key = text("key").ok_or_else(|| format!("{device}'s join has no key"))?;
        if signed::fingerprint(key)? != device {
            return Err(format!("{device}'s key isn't the one its fingerprint names"));
        }
        let join = &link["join"];
        let field = |k: &str| join.get(k).and_then(Value::as_str).ok_or_else(|| format!("{device}'s join has no {k}"));
        let (by, payload_text, signature) = (signed::normalize(field("device")?), field("payload")?, field("signature")?);
        let payload: Map<String, Value> = match serde_json::from_str(payload_text) {
            Ok(Value::Object(m)) => m,
            _ => return Err(format!("{device}'s join isn't a JSON object")),
        };
        let says = |k: &str| payload.get(k).and_then(Value::as_str);
        if says("op") != Some("device.join") {
            return Err(format!("{device}'s join isn't a device.join"));
        }
        if says("ws") != Some(ws) {
            return Err(format!("{device}'s join is for another workspace"));
        }
        if says("device").map(signed::normalize).as_deref() != Some(device.as_str()) || says("key").map(str::trim) != Some(key) {
            return Err(format!("{device}'s join is for another device or key"));
        }
        // the signer: a root here ends the chain; anyone else has to be the next link
        let (signer_key, last) = match root(&by) {
            Some(r) => (r.key.clone(), true),
            None => {
                let next = links.get(i + 1).ok_or_else(|| format!("{fp}'s chain doesn't reach a device this machine pinned"))?;
                let next_fp = next["device"].as_str().map(signed::normalize);
                if next_fp.as_deref() != Some(by.as_str()) {
                    return Err(format!("{device} was let in by {by}, but the chain goes on to another device"));
                }
                (next["key"].as_str().unwrap_or_default().trim().to_string(), false)
            }
        };
        if !signed::signature_checks(&signer_key, payload_text, signature) {
            return Err(format!("{device}'s join from {by} doesn't verify"));
        }
        if i == 0 {
            proven = Some(Device {
                name: says("name").filter(|n| !n.trim().is_empty()).unwrap_or("a device").trim().to_string(),
                key: key.to_string(),
                fingerprint: device.clone(),
                handle: String::new(),
                added: 0,
            });
        }
        if last {
            return proven.ok_or_else(|| "no device".into());
        }
    }
    Err(format!("{fp}'s chain doesn't reach a device this machine pinned"))
}

/// The devices that joined, asked of core when one signs and kept for [`KEEP`].
pub struct Joined {
    stream: Option<Arc<Stream>>,
    kept: Mutex<HashMap<String, (Device, Instant)>>,
    offline: Mutex<Duration>,
}

impl Joined {
    pub fn new(stream: Arc<Stream>) -> Arc<Self> {
        Arc::new(Joined { stream: Some(stream), kept: Mutex::default(), offline: Mutex::new(OFFLINE_KEEP) })
    }

    /// One that never finds a device that joined: only pinned ones count (tests with no core).
    #[cfg(test)]
    pub fn none() -> Arc<Self> {
        Arc::new(Joined { stream: None, kept: Mutex::default(), offline: Mutex::new(OFFLINE_KEEP) })
    }

    /// How long a device already proven stays trusted while core can't be asked.
    pub fn set_offline_keep(&self, keep: Duration) {
        *self.offline.lock().unwrap() = keep;
    }

    /// Core said this device left: it's trusted no more, at once (the stream's `devices.changed`).
    #[allow(dead_code)] // the stream's devices.changed will call it (MB-730, the vault and journal steps)
    pub fn forget(&self, fp: &str) {
        self.kept.lock().unwrap().remove(&signed::normalize(fp));
    }

    /// The device if it was proven here within `limit` ago.
    fn kept_within(&self, fp: &str, limit: Duration) -> Option<Device> {
        self.kept.lock().unwrap().get(fp).filter(|(_, at)| at.elapsed() < limit).map(|(d, _)| d.clone())
    }

    /// The devices a request signed as `signed` may be checked against: this machine's pinned ones, and the
    /// signer when it isn't one of them but has joined.
    pub async fn devices(&self, signed: &Value, allow: &Allow) -> Vec<Device> {
        let mut all = allow.devices.clone();
        let Some(fp) = signed.get("device").and_then(Value::as_str).map(signed::normalize) else { return all };
        if all.iter().any(|d| signed::normalize(&d.fingerprint) == fp) {
            return all;
        }
        if let Some(ws) = allow.workspace.as_deref() {
            if let Some(d) = self.joined(&fp, &allow.devices, ws).await {
                all.push(d);
            }
        }
        all
    }

    /// Whether the device with fingerprint `fp` is still trusted here: pinned, or joined.
    pub async fn trusts(&self, fp: &str, allow: &Allow) -> bool {
        let fp = signed::normalize(fp);
        if allow.devices.iter().any(|d| signed::normalize(&d.fingerprint) == fp) {
            return true;
        }
        match allow.workspace.as_deref() {
            Some(ws) => self.joined(&fp, &allow.devices, ws).await.is_some(),
            None => false,
        }
    }

    async fn joined(&self, fp: &str, roots: &[Device], ws: &str) -> Option<Device> {
        if let Some(d) = self.kept_within(fp, KEEP) {
            return Some(d);
        }
        let stream = self.stream.as_ref()?;
        if roots.is_empty() {
            return None;
        }
        let grace = *self.offline.lock().unwrap();
        // core can't be asked: one proven within the grace still counts (a leave can't reach us either)
        if !stream.is_up() {
            return self.kept_within(fp, grace);
        }
        let path = format!("/v1/node/devices/{fp}/chain");
        let reply = match stream.call("GET", &path, &Map::new(), &BTreeMap::new(), None).await {
            Ok(r) => r,
            Err(e) => {
                warn!("asking core whether {fp} joined: {e:?}");
                return self.kept_within(fp, grace);
            }
        };
        if reply.status == 404 {
            debug!("{fp} hasn't joined (or not back to a device pinned here)");
            self.kept.lock().unwrap().remove(fp);
            return None;
        }
        let body: Value = reply.body.as_deref().and_then(|b| serde_json::from_str(b.get()).ok()).unwrap_or(Value::Null);
        if reply.status >= 300 {
            warn!("core answered {} for {fp}'s chain", reply.status);
            return None;
        }
        match check_chain(&body, fp, roots, ws) {
            Ok(d) => {
                self.kept.lock().unwrap().insert(fp.to_string(), (d.clone(), Instant::now()));
                Some(d)
            }
            Err(e) => {
                warn!("{fp}'s chain from core doesn't check: {e}");
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signed::tests::{device, sign};
    use p256::ecdsa::SigningKey;
    use serde_json::json;

    const WS: &str = "ws_1";

    /// A join of `new` signed by `by`, as the apps send it.
    fn join(by: &(SigningKey, Device), new: &Device, ws: &str) -> Value {
        let payload = json!({"op": "device.join", "ws": ws, "device": new.fingerprint, "key": new.key,
                             "name": new.name, "ts": 1, "nonce": "00112233445566778899aabbccddeeff"});
        sign(&by.0, &by.1.fingerprint, &payload)
    }

    fn link(d: &Device, j: Value) -> Value {
        json!({"device": d.fingerprint, "key": d.key, "name": d.name, "join": j})
    }

    #[test]
    fn a_chain_back_to_a_root_here_proves_the_device_and_nothing_else_does() {
        let (root, mac, phone, ipad) = (device(1), device(2), device(3), device(4));
        let roots = [root.1.clone()];
        // one link: the root let the Mac in
        let one = json!({"chain": [link(&mac.1, join(&root, &mac.1, WS))]});
        assert_eq!(check_chain(&one, &mac.1.fingerprint, &roots, WS).unwrap().key, mac.1.key);
        // three links: root → Mac → iPhone → iPad
        let three = json!({"chain": [link(&ipad.1, join(&phone, &ipad.1, WS)), link(&phone.1, join(&mac, &phone.1, WS)),
                                     link(&mac.1, join(&root, &mac.1, WS))]});
        let d = check_chain(&three, &ipad.1.fingerprint, &roots, WS).unwrap();
        assert_eq!((d.fingerprint.as_str(), d.key.as_str()), (ipad.1.fingerprint.as_str(), ipad.1.key.as_str()));

        let refused = |chain: &Value, fp: &str| check_chain(chain, fp, &roots, WS).unwrap_err();
        // another machine's root, not one here
        assert!(check_chain(&one, &mac.1.fingerprint, std::slice::from_ref(&ipad.1), WS).unwrap_err().contains("doesn't reach"));
        // for another workspace
        let other_ws = json!({"chain": [link(&mac.1, join(&root, &mac.1, "ws_2"))]});
        assert!(refused(&other_ws, &mac.1.fingerprint).contains("another workspace"));
        // core swaps in a key of its own: the fingerprint doesn't match it
        let mut swapped = one.clone();
        swapped["chain"][0]["key"] = json!(phone.1.key);
        assert!(refused(&swapped, &mac.1.fingerprint).contains("isn't the one its fingerprint names"));
        // a join core made itself: signed by a device that isn't the root
        let forged = json!({"chain": [link(&mac.1, join(&phone, &mac.1, WS))]});
        assert!(refused(&forged, &mac.1.fingerprint).contains("doesn't reach"));
        let mut bad_sig = one.clone();
        bad_sig["chain"][0]["join"]["device"] = json!(root.1.fingerprint);
        bad_sig["chain"][0]["join"]["signature"] = join(&phone, &mac.1, WS)["signature"].clone();
        assert!(refused(&bad_sig, &mac.1.fingerprint).contains("doesn't verify"));
        // a chain for someone else, a loop, too long
        assert!(refused(&one, &phone.1.fingerprint).contains("starts at"));
        let looped = json!({"chain": [link(&mac.1, join(&phone, &mac.1, WS)), link(&phone.1, join(&mac, &phone.1, WS)),
                                      link(&mac.1, join(&root, &mac.1, WS))]});
        assert!(refused(&looped, &mac.1.fingerprint).contains("twice"));
        let long = json!({"chain": vec![link(&mac.1, join(&root, &mac.1, WS)); LINKS + 1]});
        assert!(refused(&long, &mac.1.fingerprint).contains("at most"));
        // a join for another device, or a request rather than a join
        let other = json!({"chain": [link(&mac.1, join(&root, &phone.1, WS))]});
        assert!(refused(&other, &mac.1.fingerprint).contains("another device or key"));
        let request = sign(&root.0, &root.1.fingerprint, &json!({"op": "terminal.open", "ws": WS, "device": mac.1.fingerprint,
                                                                  "key": mac.1.key}));
        assert!(refused(&json!({"chain": [link(&mac.1, request)]}), &mac.1.fingerprint).contains("isn't a device.join"));
        assert!(refused(&json!({"chain": []}), &mac.1.fingerprint).contains("no chain"));
    }

    #[tokio::test]
    async fn with_no_core_only_pinned_devices_count() {
        let (root, mac) = (device(1), device(2));
        let mut allow = Allow::default();
        (allow.devices, allow.workspace) = (vec![root.1.clone()], Some(WS.into()));
        let by_mac = sign(&mac.0, &mac.1.fingerprint, &json!({"op": "terminal.open"}));
        assert_eq!(Joined::none().devices(&by_mac, &allow).await, vec![root.1.clone()]);
    }

    #[tokio::test]
    async fn a_device_already_proven_stays_trusted_while_core_cant_be_asked_but_not_for_ever() {
        let (root, phone) = (device(1), device(2));
        let joined = Joined::new(crate::stream::Stream::new(crate::proto::Offer::default())); // never connected
        let mut allow = Allow::default();
        allow.devices = vec![root.1.clone()];
        allow.workspace = Some(WS.into());
        let signed = json!({"device": phone.1.fingerprint});
        assert!(joined.trusts(&phone.1.fingerprint, &allow).await == false, "not proven yet, and core is away");
        // proven two minutes ago: past the minute it's kept with core up, within the hour with core away
        joined.kept.lock().unwrap().insert(
            phone.1.fingerprint.clone(),
            (phone.1.clone(), std::time::Instant::now() - Duration::from_secs(120)),
        );
        assert_eq!(joined.devices(&signed, &allow).await.len(), 2);
        joined.set_offline_keep(Duration::from_secs(60));
        assert_eq!(joined.devices(&signed, &allow).await.len(), 1, "past the grace: refused");
        joined.set_offline_keep(Duration::from_secs(0));
        assert!(!joined.trusts(&phone.1.fingerprint, &allow).await, "a grace of 0: only pinned devices count");
        // core said it left
        joined.set_offline_keep(Duration::from_secs(3600));
        assert!(joined.trusts(&phone.1.fingerprint, &allow).await);
        joined.forget(&phone.1.fingerprint);
        assert!(!joined.trusts(&phone.1.fingerprint, &allow).await, "forgotten at once");
    }
}
