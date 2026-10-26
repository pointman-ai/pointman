//! The direct path's streams over the node's iroh endpoint (VOICE-28, calls.md "The direct path"): ALPN
//! [`super::ALPN`], one connection kept to each host node, one bidirectional stream per session on it. Each frame on a
//! stream is a 4-byte big-endian length, then a binary CallRelayFrame. Who's who: the agent's node knows it reached
//! the host because iroh's endpoint id is the host's key, from the join core vouched for; the host knows the dialer
//! is the agent's node by the secret in its hello ([`super::Relay::accept`]).

use std::collections::HashMap;
use std::sync::{Arc, Weak};

use ::iroh::endpoint::{Connection, RecvStream, SendStream, VarInt};
use ::iroh::{EndpointAddr, EndpointId, RelayUrl};
use buffa::Message;
use tokio::sync::mpsc;
use tracing::debug;

use super::{Direct, Pipe, Relay, ALPN, DIRECT_WITHIN};
use crate::extensions::BoxFuture;
use crate::irohpaths::Also;
use crate::terminals::Terminals;
use crate::types::pointman::v1 as pb;

/// A frame on a stream, at most: a say's 16 KiB of words, and what's shared with them (stream.proto's Say.shown: 4
/// frames of at most 512 KiB; VOICE-33).
const MOST: usize = 3 << 20;

/// The node's iroh endpoint as the direct path: terminals' endpoint, and the connections kept to host nodes.
pub struct IrohDirect {
    terminals: Arc<Terminals>,
    conns: tokio::sync::Mutex<HashMap<EndpointId, Connection>>,
}

impl IrohDirect {
    pub fn new(terminals: Arc<Terminals>) -> Arc<IrohDirect> {
        Arc::new(IrohDirect { terminals, conns: Default::default() })
    }
}

/// The ALPN on the node's endpoint: each stream an agent's node opens goes to the relay, which checks its hello.
pub fn also(relay: Weak<Relay>) -> Also {
    (ALPN, Arc::new(move |conn| Box::pin(serve(relay.clone(), conn))))
}

async fn serve(relay: Weak<Relay>, conn: Connection) {
    let peer = conn.remote_id().fmt_short();
    while let Ok((send, recv)) = conn.accept_bi().await {
        let Some(relay) = relay.upgrade() else { return conn.close(VarInt::from_u32(0), b"") };
        relay.accept(pipe(send, recv));
    }
    debug!("call relay: iroh {peer}'s connection closed");
}

/// A stream as frames: one task writes what goes out, one reads what comes in; either ending ends the pipe.
pub(super) fn pipe(mut send: SendStream, mut recv: RecvStream) -> Pipe {
    let (tx, mut out) = mpsc::unbounded_channel::<pb::CallRelayFrame>();
    let (came, rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Some(f) = out.recv().await {
            let bytes = f.encode_to_vec();
            let len = (bytes.len() as u32).to_be_bytes();
            if send.write_all(&len).await.is_err() || send.write_all(&bytes).await.is_err() {
                return;
            }
        }
        let _ = send.finish();
    });
    tokio::spawn(async move {
        let mut len = [0u8; 4];
        while recv.read_exact(&mut len).await.is_ok() {
            let n = u32::from_be_bytes(len) as usize;
            if n > MOST {
                return debug!("call relay: a {n}-byte frame on a direct stream; closed");
            }
            let mut bytes = vec![0u8; n];
            if recv.read_exact(&mut bytes).await.is_err() {
                return;
            }
            match pb::CallRelayFrame::decode_from_slice(&bytes) {
                Ok(f) => {
                    if came.send(f).is_err() {
                        return;
                    }
                }
                Err(e) => return debug!("call relay: a frame on a direct stream that isn't one ({e}); closed"),
            }
        }
    });
    Pipe { tx, rx }
}

impl Direct for IrohDirect {
    fn path(&self) -> BoxFuture<'_, Option<pb::DirectPath>> {
        Box::pin(async move {
            let endpoint = self.terminals.iroh_endpoint().await?;
            let relay = endpoint.addr().relay_urls().next().map(|u| u.to_string());
            Some(pb::DirectPath { iroh: Some(endpoint.id().to_string()), relay, ..Default::default() })
        })
    }

    fn dial<'a>(&'a self, to: &'a pb::DirectPath) -> BoxFuture<'a, Result<Pipe, String>> {
        Box::pin(async move {
            let endpoint = self.terminals.iroh_endpoint().await.ok_or("this node has no iroh endpoint")?;
            let id: EndpointId =
                to.iroh.as_deref().unwrap_or_default().parse().map_err(|_| "no iroh id in its path")?;
            let mut conns = self.conns.lock().await;
            let kept = conns.get(&id).filter(|c| c.close_reason().is_none()).cloned();
            let conn = match kept {
                Some(c) => c,
                None => {
                    let mut addr = EndpointAddr::new(id);
                    if let Some(relay) = to.relay.as_deref() {
                        addr =
                            addr.with_relay_url(relay.parse::<RelayUrl>().map_err(|e| format!("relay {relay}: {e}"))?);
                    }
                    let c = tokio::time::timeout(DIRECT_WITHIN, endpoint.connect(addr, ALPN))
                        .await
                        .map_err(|_| format!("no way to it within {} s", DIRECT_WITHIN.as_secs()))?
                        .map_err(|e| format!("reaching it: {e}"))?;
                    conns.insert(id, c.clone());
                    c
                }
            };
            drop(conns);
            let (send, recv) = conn.open_bi().await.map_err(|e| format!("a stream to it: {e}"))?;
            Ok(pipe(send, recv))
        })
    }
}
