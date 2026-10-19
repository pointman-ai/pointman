//! Our iroh relays (docs/dev/relays.md; PFE-33, thread 13661 [14107]): the only relays the node's iroh endpoint uses
//! (deliveries, terminals, moves), from core's list; n0's are gone, and so is its address lookup.
//!
//! - **Registered as it asks:** the node sends core its endpoint's ID (iroh.key's) with `POST /v1/node/relays` and
//!   gets the list back, at its start and every [`EVERY`] (sooner after a failed try), so our relays let it through:
//!   they let through only endpoints core has seen in the last week.
//! - **Taken up at once:** the endpoint starts with the list there is (none yet, before core first answers: direct
//!   paths only), and relays added or removed after are put to it as they come (irohpaths.rs), with no restart.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use iroh::{RelayConfig, RelayMap, RelayUrl};
use iroh_relay::RelayQuicConfig;
use serde::Deserialize;
use serde_json::{json, value::to_raw_value, Map, Value};
use tokio::sync::watch;
use tracing::{debug, info, warn};

use crate::stream::Stream;

pub const PATH: &str = "/v1/node/relays";
/// How often the node registers again, and takes the list again.
pub const EVERY: Duration = Duration::from_secs(6 * 3600);
/// After a try that didn't reach core, or that it refused.
const AGAIN: Duration = Duration::from_secs(60);

/// A relay as core lists it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Relay {
    pub url: String,
    /// Its QUIC address discovery's UDP port; none, none there.
    pub quic_port: Option<u16>,
}

/// The relays the node uses now, and a watch for when they change.
#[derive(Debug)]
pub struct Relays {
    list: watch::Sender<Vec<Relay>>,
}

impl Relays {
    pub fn new(list: Vec<Relay>) -> Arc<Relays> {
        Arc::new(Relays { list: watch::Sender::new(list) })
    }

    pub fn now(&self) -> Vec<Relay> {
        self.list.borrow().clone()
    }

    pub fn watch(&self) -> watch::Receiver<Vec<Relay>> {
        self.list.subscribe()
    }

    /// The list from now on: whether it changed.
    pub fn set(&self, list: Vec<Relay>) -> bool {
        self.list.send_if_modified(|now| {
            let changed = *now != list;
            *now = list;
            changed
        })
    }

    /// The iroh relay map for a list: each relay with its QUIC address discovery, a URL that isn't one left out.
    pub fn map(list: &[Relay]) -> RelayMap {
        list.iter().filter_map(config).collect()
    }

    /// Registers `endpoint_id` with core and takes the list it answers: now (once the stream's up), then every
    /// [`EVERY`].
    pub fn follow(self: &Arc<Self>, stream: Arc<Stream>, endpoint_id: String) -> tokio::task::JoinHandle<()> {
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                let wait = match ask(&stream, &endpoint_id).await {
                    Ok(list) => {
                        let urls: Vec<&str> = list.iter().map(|r| r.url.as_str()).collect();
                        let said = format!("relays: {}", if urls.is_empty() { "none".into() } else { urls.join(", ") });
                        if me.set(list) {
                            info!("{said}");
                        } else {
                            debug!("{said}, as before");
                        }
                        EVERY
                    }
                    Err(e) => {
                        warn!("relays: {e}; again in {} s", AGAIN.as_secs());
                        AGAIN
                    }
                };
                tokio::time::sleep(wait).await;
            }
        })
    }
}

/// One relay as iroh takes it.
pub fn config(r: &Relay) -> Option<RelayConfig> {
    match r.url.parse::<RelayUrl>() {
        Ok(url) => Some(RelayConfig::new(url, r.quic_port.map(RelayQuicConfig::new))),
        Err(e) => {
            warn!("relays: {} isn't a relay's URL ({e}); left out", r.url);
            None
        }
    }
}

/// `POST /v1/node/relays` once: the list core answers.
async fn ask(stream: &Stream, endpoint_id: &str) -> Result<Vec<Relay>, String> {
    let body = to_raw_value(&json!({"endpoint_id": endpoint_id})).expect("always encodes");
    let reply = stream.call("POST", PATH, &Map::new(), &BTreeMap::new(), Some(&body)).await;
    let reply = reply.map_err(|e| format!("core: {e:?}"))?;
    let v: Value = reply.body.as_ref().and_then(|b| serde_json::from_str(b.get()).ok()).unwrap_or_default();
    if reply.status >= 300 {
        let why = v["error"]["message"].as_str().or(v["detail"].as_str()).unwrap_or("no reason given");
        return Err(format!("core answered {}: {why}", reply.status));
    }
    serde_json::from_value(v["relays"].clone()).map_err(|e| format!("core's list: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_is_a_relay_map_with_quic_where_it_says() {
        let list = vec![
            Relay { url: "https://sin1.relay.pointman.network/".into(), quic_port: Some(7842) },
            Relay { url: "https://fra1.relay.pointman.network/".into(), quic_port: None },
            Relay { url: "not a url".into(), quic_port: None },
        ];
        let map = Relays::map(&list);
        assert_eq!(map.len(), 2, "the one that isn't a URL is left out");
        let sin: RelayUrl = "https://sin1.relay.pointman.network/".parse().unwrap();
        assert_eq!(map.get(&sin).unwrap().quic, Some(RelayQuicConfig::new(7842)));
        let fra: RelayUrl = "https://fra1.relay.pointman.network/".parse().unwrap();
        assert_eq!(map.get(&fra).unwrap().quic, None);

        let relays = Relays::new(vec![]);
        let mut seen = relays.watch();
        assert!(relays.set(list.clone()) && seen.has_changed().unwrap());
        seen.mark_unchanged();
        assert!(!relays.set(list), "the same list again isn't a change");
        assert!(!seen.has_changed().unwrap());
    }
}
