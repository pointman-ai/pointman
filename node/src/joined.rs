//! Devices that are in without being pinned here (docs/dev/terminals-signing.md, "One check per device"; VEL-100,
//! James, thread 1018 [52385], [52585]: signing in is the one check). A device a person signed in on is in at once,
//! and core's word is enough: a device that isn't pinned here is trusted once core gives its key
//! (`GET /v1/node/devices/{fingerprint}`), the key is the one the fingerprint names, and what it signed verifies
//! under that key (signed.rs). A device is trusted for [`KEEP`], then asked about again, so a removed one is out
//! here within a minute. Devices pinned here (`pointman init`) are trusted as before, with core away too.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};
use tracing::{debug, warn};

use crate::signed::{self, Device};
use crate::stream::Stream;
use crate::wakes::Allow;

/// How long a device core gave is trusted before core is asked again.
pub const KEEP: Duration = Duration::from_secs(60);
/// How long one already proven here stays trusted while core can't be asked (the stream is down, or the ask failed):
/// a removal can't reach this node then, so it's short (MB-730; `local.trust_offline_minutes`).
pub const OFFLINE_KEEP: Duration = Duration::from_secs(60 * 60);

/// Checks core's answer for `fp` (`{"device": {fingerprint, key, name}}`) and returns the device: its key must be
/// the one `fp` names, so core can't hand over a key of its own under a device's name. The signature is checked
/// against that key by the caller (signed.rs).
pub fn check_device(answer: &Value, fp: &str) -> Result<Device, String> {
    let fp = signed::normalize(fp);
    let d = answer.get("device").filter(|d| d.is_object()).ok_or_else(|| format!("core sent no device for {fp}"))?;
    let text = |k: &str| d[k].as_str().map(str::trim).filter(|s| !s.is_empty());
    if text("fingerprint").map(signed::normalize).as_deref() != Some(fp.as_str()) {
        return Err(format!("core's answer for {fp} is for another device"));
    }
    let key = text("key").ok_or_else(|| format!("core sent no key for {fp}"))?;
    if signed::fingerprint(key)? != fp {
        return Err(format!("the key core sent for {fp} isn't the one its fingerprint names"));
    }
    Ok(Device {
        name: text("name").unwrap_or("a device").to_string(),
        key: key.to_string(),
        fingerprint: fp,
        handle: String::new(),
        added: 0,
    })
}

/// The devices core gave, asked of it when one signs and kept for [`KEEP`].
pub struct Joined {
    stream: Option<Arc<Stream>>,
    kept: Mutex<HashMap<String, (Device, Instant)>>,
    offline: Mutex<Duration>,
}

impl Joined {
    pub fn new(stream: Arc<Stream>) -> Arc<Self> {
        Arc::new(Joined { stream: Some(stream), kept: Mutex::default(), offline: Mutex::new(OFFLINE_KEEP) })
    }

    /// One that never asks core: only pinned devices count (tests with no core).
    #[cfg(test)]
    pub fn none() -> Arc<Self> {
        Arc::new(Joined { stream: None, kept: Mutex::default(), offline: Mutex::new(OFFLINE_KEEP) })
    }

    /// How long a device already proven stays trusted while core can't be asked.
    pub fn set_offline_keep(&self, keep: Duration) {
        *self.offline.lock().unwrap() = keep;
    }

    /// Core said this device was taken out: it's trusted no more, at once (the stream's `devices.changed`).
    #[allow(dead_code)] // the stream's devices.changed will call it (MB-730, the vault and journal steps)
    pub fn forget(&self, fp: &str) {
        self.kept.lock().unwrap().remove(&signed::normalize(fp));
    }

    /// The device if it was proven here within `limit` ago.
    fn kept_within(&self, fp: &str, limit: Duration) -> Option<Device> {
        self.kept.lock().unwrap().get(fp).filter(|(_, at)| at.elapsed() < limit).map(|(d, _)| d.clone())
    }

    /// The devices a request signed as `signed` may be checked against: this machine's pinned ones, and the
    /// signer when it isn't one of them but core gives its key.
    pub async fn devices(&self, signed: &Value, allow: &Allow) -> Vec<Device> {
        let mut all = allow.devices.clone();
        let Some(fp) = signed.get("device").and_then(Value::as_str).map(signed::normalize) else { return all };
        if all.iter().any(|d| signed::normalize(&d.fingerprint) == fp) {
            return all;
        }
        // (a machine with no workspace pinned refuses every signature: signed.rs)
        if allow.workspace.is_some() {
            if let Some(d) = self.joined(&fp).await {
                all.push(d);
            }
        }
        all
    }

    /// Whether the device with fingerprint `fp` is still trusted here: pinned, or one core gives.
    pub async fn trusts(&self, fp: &str, allow: &Allow) -> bool {
        let fp = signed::normalize(fp);
        if allow.devices.iter().any(|d| signed::normalize(&d.fingerprint) == fp) {
            return true;
        }
        allow.workspace.is_some() && self.joined(&fp).await.is_some()
    }

    async fn joined(&self, fp: &str) -> Option<Device> {
        if let Some(d) = self.kept_within(fp, KEEP) {
            return Some(d);
        }
        let stream = self.stream.as_ref()?;
        let grace = *self.offline.lock().unwrap();
        // core can't be asked: one proven within the grace still counts (a leave can't reach us either)
        if !stream.is_up() {
            return self.kept_within(fp, grace);
        }
        let path = format!("/v1/node/devices/{fp}");
        let reply = match stream.call("GET", &path, &Map::new(), &BTreeMap::new(), None).await {
            Ok(r) => r,
            Err(e) => {
                warn!("asking core for {fp}'s key: {e:?}");
                return self.kept_within(fp, grace);
            }
        };
        if reply.status == 404 {
            debug!("{fp} isn't in: core has no such device of this workspace's owners");
            self.kept.lock().unwrap().remove(fp);
            return None;
        }
        let body: Value = reply.body.as_deref().and_then(|b| serde_json::from_str(b.get()).ok()).unwrap_or(Value::Null);
        if reply.status >= 300 {
            warn!("core answered {} for {fp}'s key", reply.status);
            return None;
        }
        match check_device(&body, fp) {
            Ok(d) => {
                self.kept.lock().unwrap().insert(fp.to_string(), (d.clone(), Instant::now()));
                Some(d)
            }
            Err(e) => {
                warn!("{e}");
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signed::tests::{device, sign};
    use serde_json::json;

    const WS: &str = "ws_1";

    fn answer(d: &Device) -> Value {
        json!({"device": {"fingerprint": d.fingerprint, "key": d.key, "name": d.name}})
    }

    #[test]
    fn a_key_core_gives_is_trusted_only_when_its_the_fingerprints() {
        let (phone, other) = (device(2).1, device(3).1);
        let d = check_device(&answer(&phone), &phone.fingerprint).unwrap();
        assert_eq!((&d.fingerprint, &d.key, &d.name), (&phone.fingerprint, &phone.key, &phone.name));
        // as a node may write it
        let written = phone.fingerprint.to_lowercase().replace('-', "");
        assert_eq!(check_device(&answer(&phone), &written).unwrap().key, phone.key);

        let refused = |a: &Value| check_device(a, &phone.fingerprint).unwrap_err();
        // core swaps in a key of its own: the fingerprint doesn't match it
        let mut swapped = answer(&phone);
        swapped["device"]["key"] = json!(other.key);
        assert!(refused(&swapped).contains("isn't the one its fingerprint names"));
        // an answer about another device, or none
        assert!(refused(&answer(&other)).contains("another device"));
        assert!(refused(&json!({})).contains("no device"));
        let mut keyless = answer(&phone);
        keyless["device"]["key"] = json!("");
        assert!(refused(&keyless).contains("no key"));
        // a key that isn't one
        let mut junk = answer(&phone);
        junk["device"]["key"] = json!("not base64!");
        assert!(check_device(&junk, &phone.fingerprint).is_err());
        // no name: still the device
        let mut nameless = answer(&phone);
        nameless["device"].as_object_mut().unwrap().remove("name");
        assert_eq!(check_device(&nameless, &phone.fingerprint).unwrap().name, "a device");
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
