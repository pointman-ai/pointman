//! Terminals' frames over iroh (docs/dev/terminals.md, "Direct paths", 3): an app that can't reach the node
//! itself (a MacBook away from home, a phone on mobile data) dials the node's iroh endpoint by its ID, and
//! gets a QUIC connection that's direct when the two networks allow and goes through a relay when they don't
//! (n0's, for now). The relay sees only sealed bytes, and the attach is the listener's (direct.rs).
//!
//! - **The endpoint** comes up with the node when node-allow.toml lets it take terminals (else with the
//!   first one: it can take a few seconds to find its relay), and stays up while the node runs. Its key is
//!   `~/.config/pointman/iroh.key` (`$XDG_CONFIG_HOME/pointman`), made at first start, owner-only: its ID is
//!   what `opened.direct.iroh` says, with the relay it uses as `relay`.
//! - **ALPN `pointman/term/1`,** one bidirectional stream per terminal. The app opens it and writes an empty
//!   line first (QUIC shows a stream to its accepting side only once something's written on it); then the
//!   same messages as on the listener, one a line, and the same attach. An iroh connection finds a dead peer
//!   itself, so its paths aren't dropped for a silence.
//! - **Counted with the listener's:** every stream is one of the 64 connections, and each terminal's 8 paths.

use std::net::SocketAddr;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;

use iroh::endpoint::presets;
use iroh::{Endpoint, RelayMode, SecretKey};
use tracing::{debug, info, warn};

use crate::config;
use crate::direct::{self, Conn, Wire};

pub const ALPN: &[u8] = b"pointman/term/1";

/// How the node's iroh endpoint reaches out.
#[derive(Debug, Clone, PartialEq)]
pub enum Mode {
    Off,
    /// n0's relays and address lookup (agent.toml's `[terminals] iroh`, on by default).
    N0,
    /// No relay, no lookup, no port mapping: only this address (tests: `pointman run --iroh-local`).
    Local(SocketAddr),
}

/// `$XDG_CONFIG_HOME/pointman/iroh.key`, else `~/.config/pointman/iroh.key`.
pub fn key_file() -> PathBuf {
    config::config_dir().join("iroh.key")
}

/// This node's iroh key: the file's 32 bytes, else new ones written there first (owner-only, in an
/// owner-only folder), so its ID is the same from one start to the next.
pub fn key(path: &Path) -> Result<SecretKey, String> {
    let shown = path.display();
    match std::fs::read(path) {
        Ok(bytes) => {
            let raw: [u8; 32] = bytes.as_slice().try_into().map_err(|_| format!("{shown} isn't an iroh key"))?;
            return Ok(SecretKey::from_bytes(&raw));
        }
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("{shown}: {e}")),
        Err(_) => {}
    }
    let key = SecretKey::generate();
    if let Some(dir) = path.parent() {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).map_err(|e| format!("{shown}: {e}"))?;
    }
    use std::io::Write as _;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut f| {
            f.write_all(&key.to_bytes())?;
            f.sync_all()
        })
        .map_err(|e| format!("{shown}: {e}"))?;
    info!("iroh: a new key in {shown}");
    Ok(key)
}

/// The endpoint while it's up: each stream it's given goes to `on` as a path.
pub struct Iroh {
    pub endpoint: Endpoint,
    accepting: tokio::task::JoinHandle<()>,
}

impl Drop for Iroh {
    fn drop(&mut self) {
        self.accepting.abort();
    }
}

impl Iroh {
    pub async fn start(
        mode: &Mode,
        key: SecretKey,
        live: Arc<AtomicUsize>,
        on: Arc<dyn Fn(Wire, String, Conn) + Send + Sync>,
    ) -> Result<Iroh, String> {
        let builder = match mode {
            Mode::Off => return Err("iroh is off".into()),
            Mode::N0 => Endpoint::builder(presets::N0),
            Mode::Local(addr) => Endpoint::builder(presets::Minimal)
                .relay_mode(RelayMode::Disabled)
                .portmapper_config(iroh::endpoint::PortmapperConfig::Disabled)
                .clear_ip_transports()
                .bind_addr(*addr)
                .map_err(|e| format!("iroh on {addr}: {e}"))?,
        };
        let endpoint =
            builder.secret_key(key).alpns(vec![ALPN.to_vec()]).bind().await.map_err(|e| format!("iroh: {e}"))?;
        if *mode == Mode::N0 {
            // the first terminal's `opened` says its relay, once it has one
            let _ = tokio::time::timeout(std::time::Duration::from_secs(3), endpoint.online()).await;
        }
        info!("iroh: up as {} on {:?}", endpoint.id(), endpoint.bound_sockets());
        let ep = endpoint.clone();
        let accepting = tokio::spawn(async move {
            while let Some(incoming) = ep.accept().await {
                let (live, on) = (live.clone(), on.clone());
                tokio::spawn(async move {
                    let conn = match incoming.await {
                        Ok(c) => c,
                        Err(e) => return debug!("iroh: a connection that didn't come: {e}"),
                    };
                    let peer = format!("iroh {}", conn.remote_id().fmt_short());
                    if conn.alpn() != ALPN {
                        return conn.close(iroh::endpoint::VarInt::from_u32(0), b"");
                    }
                    // one stream a terminal, each a path; past 64 in all, one is turned away
                    loop {
                        let (send, recv) = match conn.accept_bi().await {
                            Ok(s) => s,
                            Err(e) => return debug!("{peer}: gone ({e})"),
                        };
                        match Conn::take(&live) {
                            Some(c) => on(direct::lines_wire(recv, send), peer.clone(), c),
                            None => debug!("{peer}: a stream turned away, {} connections open", direct::IN_ALL),
                        }
                    }
                });
            }
        });
        Ok(Iroh { endpoint, accepting })
    }

    /// Its ID, as `opened.direct.iroh` says it: 64 lowercase hex characters.
    pub fn id(&self) -> String {
        self.endpoint.id().to_string()
    }

    /// The relay it's reachable through now, if it has one yet.
    pub fn relay(&self) -> Option<String> {
        let addr = self.endpoint.addr();
        let relay = addr.relay_urls().next().map(|u| u.to_string());
        if relay.is_none() {
            debug!("iroh: no relay yet");
        }
        relay
    }
}

/// Starts the endpoint, saying why when it can't (the node carries on without it).
pub async fn try_start(
    mode: &Mode,
    key_path: &Path,
    live: Arc<AtomicUsize>,
    on: Arc<dyn Fn(Wire, String, Conn) + Send + Sync>,
) -> Option<Iroh> {
    if *mode == Mode::Off {
        return None;
    }
    let result = match key(key_path) {
        Ok(k) => Iroh::start(mode, k, live, on).await,
        Err(e) => Err(e),
    };
    match result {
        Ok(i) => Some(i),
        Err(e) => {
            warn!("{e}; terminals go without iroh");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_is_made_once_and_kept() {
        let dir = std::env::temp_dir().join(format!("pointman-iroh-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("pointman/iroh.key");
        let made = key(&file).unwrap();
        assert_eq!(key(&file).unwrap().public(), made.public(), "the same ID from one start to the next");
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::metadata(file.parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);
        std::fs::write(&file, b"short").unwrap();
        assert!(key(&file).unwrap_err().contains("isn't an iroh key"));
        let id = made.public().to_string();
        assert!(id.len() == 64 && id.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()), "{id}");
        std::fs::remove_dir_all(dir).ok();
    }
}
