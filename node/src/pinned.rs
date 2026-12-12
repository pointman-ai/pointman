//! A board on your Wi-Fi (`pointman join`, MB-1012): its core made its own certificate, so no authority vouches for
//! it, and agent.toml keeps its key's pin (`pin = "sha256/…"`) beside `server`. With a pin, the node's clients (the
//! stream, the files client, the CLI's `Core`) trust only that key for core's host, never the system's roots there,
//! and refuse a server that isn't https on your network. Other hosts are checked against the system's roots, as ever.
//! Without a pin (a hosted board) the clients are built as they always were.

use std::path::Path;
use std::sync::Arc;

use anyhow::{bail, Context, Result};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::WebPkiServerVerifier;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, RootCertStore, SignatureScheme};
use serde::Deserialize;

/// What the node says when its board answers with another key: it stops connecting there.
pub const KEY_CHANGED: &str = "answered with another key than the one this machine joined it with";

/// agent.toml's pin, for its server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pin {
    /// core's address, as agent.toml has it
    pub server: String,
    /// `sha256/<base64>` of its certificate's key
    pub pin: String,
    /// its host, as TLS names it
    host: ServerName<'static>,
}

impl Pin {
    /// `pin` for `server`: None without one; refused unless `server` is https on your network (`pair::nearby`).
    pub fn new(server: &str, pin: Option<&str>) -> Result<Option<Pin>> {
        let Some(pin) = pin.map(str::trim).filter(|p| !p.is_empty()) else { return Ok(None) };
        let server = server.trim().trim_end_matches('/');
        if !pin.starts_with("sha256/") {
            bail!("agent.toml's pin isn't one (sha256/ and its key's hash): {pin:?}");
        }
        if !server.starts_with("https://") || !pointman_client::pair::nearby(server) {
            bail!(
                "agent.toml pins a key for {server:?}, which isn't https on your network (a private address or a \
                 .local name): the node won't connect there"
            );
        }
        let host = origin(server).split(':').next().unwrap_or_default().to_string();
        let host = match origin(server).strip_prefix('[') {
            Some(v6) => v6.split(']').next().unwrap_or_default().to_string(),
            None => host,
        };
        let host = ServerName::try_from(host).with_context(|| format!("{server} has no host TLS can name"))?;
        Ok(Some(Pin { server: server.to_string(), pin: pin.to_string(), host }))
    }

    /// The pin in agent.toml, where `pointman join` writes it: None with no agent.toml or no pin there.
    pub fn here() -> Result<Option<Pin>> {
        Pin::in_file(&crate::config::default_config_path())
    }

    pub fn in_file(path: &Path) -> Result<Option<Pin>> {
        #[derive(Deserialize)]
        struct File {
            server: Option<String>,
            pin: Option<String>,
        }
        let Ok(text) = std::fs::read_to_string(path) else { return Ok(None) };
        let f: File = toml::from_str(&text).with_context(|| format!("reading {}", path.display()))?;
        Pin::new(f.server.as_deref().unwrap_or_default(), f.pin.as_deref())
    }

    /// Whether `url` is on this pin's server: the same scheme, host and port.
    pub fn covers(&self, url: &str) -> bool {
        let scheme = |u: &str| u.trim().split_once("://").map(|(s, _)| s.to_ascii_lowercase());
        scheme(url).is_some_and(|s| s == "https" || s == "wss") && origin(url) == origin(&self.server)
    }
}

/// `host:port` of a URL, lowercase, its port written out (443 when it has none).
fn origin(url: &str) -> String {
    let rest = url.trim().split_once("://").map_or("", |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default().to_ascii_lowercase();
    let authority = authority.rsplit_once('@').map_or(authority.as_str(), |(_, h)| h).to_string();
    let has_port = match authority.rfind(']') {
        Some(end) => authority[end..].contains(':'),
        None => authority.contains(':'),
    };
    if has_port {
        authority
    } else {
        format!("{authority}:443")
    }
}

/// The TLS config for core's stream and the files client: the system's `roots`, and with a pin, core's host trusting
/// that key alone.
pub fn rustls_config(roots: RootCertStore, pin: Option<&Pin>) -> Result<Arc<rustls::ClientConfig>> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let builder =
        rustls::ClientConfig::builder_with_provider(provider.clone()).with_safe_default_protocol_versions()?;
    let config = match pin {
        None => builder.with_root_certificates(roots).with_no_client_auth(),
        Some(p) => {
            let roots = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider).build()?;
            let verifier = CoreOnly {
                host: p.host.clone(),
                server: p.server.clone(),
                pinned: pointman_client::pin::verifier(&p.pin),
                roots,
            };
            builder.dangerous().with_custom_certificate_verifier(Arc::new(verifier)).with_no_client_auth()
        }
    };
    Ok(Arc::new(config))
}

/// The pin for core's host, the system's roots for every other.
#[derive(Debug)]
struct CoreOnly {
    host: ServerName<'static>,
    server: String,
    pinned: Arc<dyn ServerCertVerifier>,
    roots: Arc<WebPkiServerVerifier>,
}

impl ServerCertVerifier for CoreOnly {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if *server_name != self.host {
            return self.roots.verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now);
        }
        self.pinned
            .verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now)
            .map_err(|_| rustls::Error::General(format!("{} {KEY_CHANGED}: nothing was sent", self.server)))
    }

    // the handshake's signature is checked with the key just verified, the same way for both
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.roots.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.roots.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.roots.supported_verify_schemes()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use base64::Engine as _;
    use std::io::{BufRead, Read, Write};

    // openssl-made P-256 certificates (as pointman-client's tests/pinned.rs): PINNED and RENEWED share KEY_A, whose
    // pin is PIN; OTHER is KEY_B's; PUBLIC (KEY_C) is signed by TEST_ROOT
    pub(crate) const PIN: &str = "sha256/A/1i/G4sEI8ar4XIx3iXR3qf0DXfS5A/GQ93TotPNfI=";
    pub(crate) const PINNED: &str = "MIIBcDCCARWgAwIBAgIBATAKBggqhkjOPQQDAjAZMRcwFQYDVQQDDA5wb2ludG1hbiBib2FyZDAeFw0yNjEyMTIwOTA4NDVaFw0zNjEyMDkwOTA4NDVaMBkxFzAVBgNVBAMMDnBvaW50bWFuIGJvYXJkMFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEwJiuS4lnH1NajDRSmib/xx+Xfea65XD4N3vdS5P/69UtFEeuwltjvROCMIunzIIZRbkWPlwMeVqIUNBhFB1emaNOMEwwHQYDVR0OBBYEFPHvy618UyOKPGG0HDZZWCXxiFyhMA8GA1UdEwEB/wQFMAMBAf8wGgYDVR0RBBMwEYcEfwAAAYIJbG9jYWxob3N0MAoGCCqGSM49BAMCA0kAMEYCIQCKUP+Pid77SKwd3OEWw4z9gH+Pp0ZJGdlueG8C4P1uNgIhAJsTifBTVfs97KQey+BisaliWsGElE3nstVJmJTscOp8";
    pub(crate) const RENEWED: &str = "MIIBbzCCARWgAwIBAgIBAjAKBggqhkjOPQQDAjAZMRcwFQYDVQQDDA5wb2ludG1hbiBib2FyZDAeFw0yNjEyMTIwOTA4NDVaFw00NjEyMDcwOTA4NDVaMBkxFzAVBgNVBAMMDnBvaW50bWFuIGJvYXJkMFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEwJiuS4lnH1NajDRSmib/xx+Xfea65XD4N3vdS5P/69UtFEeuwltjvROCMIunzIIZRbkWPlwMeVqIUNBhFB1emaNOMEwwHQYDVR0OBBYEFPHvy618UyOKPGG0HDZZWCXxiFyhMA8GA1UdEwEB/wQFMAMBAf8wGgYDVR0RBBMwEYcEfwAAAYIJbG9jYWxob3N0MAoGCCqGSM49BAMCA0gAMEUCIFq7CT4xcS/UAu2nWvc0jnchA/9k1HzOQItMfVnBK8MMAiEAqL5Le9BdK/ydIHhc2fo4T6ItCLNE+5epMGVMMhi/9MI=";
    pub(crate) const OTHER: &str = "MIIBcDCCARWgAwIBAgIBAzAKBggqhkjOPQQDAjAZMRcwFQYDVQQDDA5wb2ludG1hbiBib2FyZDAeFw0yNjEyMTIwOTA4NDVaFw0zNjEyMDkwOTA4NDVaMBkxFzAVBgNVBAMMDnBvaW50bWFuIGJvYXJkMFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEEvuUP72fGsNx1TbywaAR+A2AH6hlofhzP2CFe20hdDOplLO6P0ND/cm7RsxM8dYXGd9eMaviascBAiKz1kTxmqNOMEwwHQYDVR0OBBYEFISIomhd1Ed8Zwv5LBep3OnFC962MA8GA1UdEwEB/wQFMAMBAf8wGgYDVR0RBBMwEYcEfwAAAYIJbG9jYWxob3N0MAoGCCqGSM49BAMCA0kAMEYCIQDV3LK2XoekxoB+r637UdmqaHNJeGZNToQ96+JchwCXLwIhAI/X8JfyysPIu17ox67vKk6DkYJy9W7jsfGmhvz06WJJ";
    pub(crate) const PUBLIC: &str = "MIIBVjCB/aADAgECAgEFMAoGCCqGSM49BAMCMBQxEjAQBgNVBAMMCVRlc3QgUm9vdDAeFw0yNjEyMTIwOTA4NDVaFw0yNzEyMTIwOTA4NDVaMBQxEjAQBgNVBAMMCTEyNy4wLjAuMTBZMBMGByqGSM49AgEGCCqGSM49AwEHA0IABFrx1wgfGFARg12x1LQoxmE6IlxVBy9lIc9LaQ44TOEzK3suOrKTI2lHv/9LI+G8fEzOEUr71dFtaQDidhEkrRyjQDA+MA8GA1UdEQQIMAaHBH8AAAEwEwYDVR0lBAwwCgYIKwYBBQUHAwEwCQYDVR0TBAIwADALBgNVHQ8EBAMCB4AwCgYIKoZIzj0EAwIDSAAwRQIhAN/MZL5V7tR2pgeBx44EZzZq4s8zhoBd2NE3niAuq5PFAiAYMlhhvzG8U+o5vtyZGO5hAcDkRC5V0itpUf/VZWpSyg==";
    pub(crate) const TEST_ROOT: &str = "MIIBWDCB/6ADAgECAgEEMAoGCCqGSM49BAMCMBQxEjAQBgNVBAMMCVRlc3QgUm9vdDAeFw0yNjEyMTIwOTA4NDVaFw0zNjEyMDkwOTA4NDVaMBQxEjAQBgNVBAMMCVRlc3QgUm9vdDBZMBMGByqGSM49AgEGCCqGSM49AwEHA0IABGi0JZR1659CWXYAMi07xsR9gpF3Esrxx72MSFPTWublS6K79JCsO8PmOUgBwldpK8HGV+ICSjWHI7KobVp7NOOjQjBAMB0GA1UdDgQWBBTPMDtbJlnJ0LOIS64afQaOtzXvyzAPBgNVHRMBAf8EBTADAQH/MA4GA1UdDwEB/wQEAwICBDAKBggqhkjOPQQDAgNIADBFAiAZVcJ0EkF2/w36Oq78vLxbCLR6PgwBdXyOdhK4943oHAIhAII2vA5s7HwCWavMFDG2+L7fFqCF8wskWaUuDec7P7i7";
    pub(crate) const KEY_A: &str = "MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQggmv1TwPnQ+IyFB+0cBWDdTNGxwGJRqJEMA2RJfp4/bahRANCAATAmK5LiWcfU1qMNFKaJv/HH5d95rrlcPg3e91Lk//r1S0UR67CW2O9E4Iwi6fMghlFuRY+XAx5WohQ0GEUHV6Z";
    pub(crate) const KEY_B: &str = "MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQg8htiAnhEj7sYb0f50PLFBklyGFABqDdWt42zyXmpT5uhRANCAAQS+5Q/vZ8aw3HVNvLBoBH4DYAfqGWh+HM/YIV7bSF0M6mUs7o/Q0P9ybtGzEzx1hcZ314xq+JqxwECIrPWRPGa";
    pub(crate) const KEY_C: &str = "MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgUyGIDZsH0eejuk5esqmGTPdHZMvxbEODfCAamtJlxVOhRANCAARa8dcIHxhQEYNdsdS0KMZhOiJcVQcvZSHPS2kOOEzhMyt7LjqykyNpR7//SyPhvHxMzhFK+9XRbWkA4nYRJK0c";

    fn der(b64: &str) -> Vec<u8> {
        base64::engine::general_purpose::STANDARD.decode(b64).unwrap()
    }

    /// What a stand-in board answers a request, from its first line: a status and its JSON.
    pub(crate) type Answers = Arc<dyn Fn(&str) -> (u16, String) + Send + Sync>;

    /// A stand-in board on https://127.0.0.1:<port>, answering every request `200 {"ok":true}`.
    pub(crate) fn board(cert: &str, key: &str) -> String {
        board_with(cert, key, Arc::new(|_: &str| (200, r#"{"ok":true}"#.to_string())))
    }

    pub(crate) fn board_with(cert: &str, key: &str, answers: Answers) -> String {
        use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = Arc::new(
            rustls::ServerConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(
                    vec![CertificateDer::from(der(cert))],
                    PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(der(key))),
                )
                .unwrap(),
        );
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("https://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for tcp in listener.incoming().flatten() {
                let (config, answers) = (config.clone(), answers.clone());
                std::thread::spawn(move || {
                    let mut tls = rustls::StreamOwned::new(rustls::ServerConnection::new(config).unwrap(), tcp);
                    // the whole request, its body too, before answering
                    let mut r = std::io::BufReader::new(&mut tls);
                    let (mut first, mut len) = (String::new(), 0);
                    if r.read_line(&mut first).is_err() {
                        return; // the client gave up in the handshake
                    }
                    loop {
                        let mut h = String::new();
                        if r.read_line(&mut h).is_err() || h.trim().is_empty() {
                            break;
                        }
                        if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                            len = v.trim().parse().unwrap_or(0);
                        }
                    }
                    let _ = r.read_exact(&mut vec![0; len]);
                    let (status, json) = answers(first.trim_end());
                    let _ = write!(
                        tls,
                        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json}",
                        json.len()
                    );
                    let _ = tls.flush();
                    tls.conn.send_close_notify();
                    let _ = tls.flush();
                });
            }
        });
        url
    }

    /// A TLS handshake with `url`'s host on `config`: Ok, or rustls's error as text.
    pub(crate) fn handshake(config: Arc<rustls::ClientConfig>, url: &str, name: &str) -> Result<(), String> {
        let tcp = std::net::TcpStream::connect(url.trim_start_matches("https://")).unwrap();
        let name = ServerName::try_from(name.to_string()).unwrap();
        let mut tls = rustls::StreamOwned::new(rustls::ClientConnection::new(config, name).unwrap(), tcp);
        tls.write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n").map_err(|e| e.to_string())?;
        let mut answer = String::new();
        let _ = tls.read_to_string(&mut answer);
        Ok(())
    }

    fn roots() -> RootCertStore {
        let mut roots = RootCertStore::empty();
        roots.add(CertificateDer::from(der(TEST_ROOT))).unwrap();
        roots
    }

    #[test]
    fn a_pin_is_kept_only_for_https_on_your_network() {
        assert_eq!(Pin::new("https://acme.pointman.ai", None).unwrap(), None); // a hosted board: no pin
        assert_eq!(Pin::new("https://192.168.1.20:8443", Some(" ")).unwrap(), None);
        for (server, why) in [
            ("https://acme.pointman.ai", "isn't https on your network"),
            ("https://203.0.113.7:8443", "isn't https on your network"),
            ("http://192.168.1.20:8443", "isn't https on your network"),
        ] {
            let e = Pin::new(server, Some(PIN)).unwrap_err().to_string();
            assert!(e.contains(why), "{server}: {e}");
        }
        assert!(Pin::new("https://192.168.1.20:8443", Some("abc")).unwrap_err().to_string().contains("isn't one"));
        let p = Pin::new("https://192.168.1.20:8443/", Some(PIN)).unwrap().unwrap();
        assert!(p.covers("https://192.168.1.20:8443") && p.covers("wss://192.168.1.20:8443/v1/node/stream"));
        assert!(!p.covers("https://192.168.1.20:9443") && !p.covers("http://192.168.1.20:8443"));
        assert!(!p.covers("https://acme.pointman.ai"));
        let v6 = Pin::new("https://[fd12::1]:8443", Some(PIN)).unwrap().unwrap();
        assert!(v6.covers("wss://[FD12::1]:8443/x"));
        assert!(Pin::new("https://studio.local", Some(PIN)).unwrap().unwrap().covers("https://studio.local:443"));
    }

    #[test]
    fn with_a_pin_cores_host_trusts_that_key_alone() {
        let pin = Pin::new("https://127.0.0.1:8443", Some(PIN)).unwrap().unwrap();
        let config = rustls_config(roots(), Some(&pin)).unwrap();
        // its key, and a certificate renewed on it
        handshake(config.clone(), &board(PINNED, KEY_A), "127.0.0.1").unwrap();
        handshake(config.clone(), &board(RENEWED, KEY_A), "127.0.0.1").unwrap();
        // another key, even one a root vouches for, is refused with a line that says so
        for (cert, key) in [(OTHER, KEY_B), (PUBLIC, KEY_C)] {
            let e = handshake(config.clone(), &board(cert, key), "127.0.0.1").unwrap_err();
            assert!(e.contains(KEY_CHANGED), "{e}");
        }
    }

    #[test]
    fn without_a_pin_nothing_changes_and_other_hosts_keep_the_roots() {
        // no pin: the roots alone, as before, so a board's own certificate isn't trusted
        let plain = rustls_config(roots(), None).unwrap();
        let e = handshake(plain, &board(PINNED, KEY_A), "127.0.0.1").unwrap_err();
        assert!(!e.contains(KEY_CHANGED) && e.contains("invalid peer certificate"), "{e}");
        // with a pin for another host, this one is checked against the roots: the pinned key gets nothing here
        let pin = Pin::new("https://192.168.1.20:8443", Some(PIN)).unwrap().unwrap();
        let config = rustls_config(roots(), Some(&pin)).unwrap();
        let e = handshake(config, &board(PINNED, KEY_A), "127.0.0.1").unwrap_err();
        assert!(!e.contains(KEY_CHANGED) && e.contains("invalid peer certificate"), "{e}");
    }
}
