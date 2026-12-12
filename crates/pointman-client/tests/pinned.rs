//! A board on your Wi-Fi (MB-1012): a pinned client trusts the one key its pairing link names. A stand-in board on this
//! machine serves openssl-made P-256 certificates over real TLS: its own key (and a renewal on it) gets through, another
//! key is refused as KeyChanged with nothing sent, even one whose chain a root vouches for; and the pair module's claim
//! and poll read core's answers. The pins are openssl's own hash of each certificate's SubjectPublicKeyInfo.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use futures::StreamExt;
use pointman_client::pair::{self, Answer, ClaimBody};
use pointman_client::{pin, Client, Error};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName};
use serde_json::{json, Value};

const PIN: &str = "sha256/A/1i/G4sEI8ar4XIx3iXR3qf0DXfS5A/GQ93TotPNfI=";

fn der(b64: &str) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD.decode(b64).unwrap()
}

/// What the stand-in board heard: each request's first line and its X-Claim-Secret.
type Heard = Arc<Mutex<Vec<(String, String)>>>;

/// A stand-in board on https://127.0.0.1:<port> with `cert` and `key`. The claim's state is `state`'s.
fn board(cert: &str, key: &str, state: Arc<Mutex<String>>) -> (String, Heard) {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = Arc::new(
        rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![CertificateDer::from(der(cert))], PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(der(key))))
            .unwrap(),
    );
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("https://{}", listener.local_addr().unwrap());
    let heard: Heard = Arc::default();
    let kept = heard.clone();
    std::thread::spawn(move || {
        for tcp in listener.incoming() {
            let Ok(tcp) = tcp else { continue };
            let (config, kept, state) = (config.clone(), kept.clone(), state.clone());
            std::thread::spawn(move || {
                let mut tls = rustls::StreamOwned::new(rustls::ServerConnection::new(config).unwrap(), tcp);
                let mut r = BufReader::new(&mut tls);
                let mut first = String::new();
                if r.read_line(&mut first).is_err() {
                    return; // the client gave up in the handshake
                }
                let (mut len, mut secret) = (0, String::new());
                loop {
                    let mut h = String::new();
                    r.read_line(&mut h).unwrap();
                    if h.trim().is_empty() {
                        break;
                    }
                    let lower = h.to_ascii_lowercase();
                    if let Some(v) = lower.strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap_or(0);
                    }
                    if lower.starts_with("x-claim-secret:") {
                        secret = h.split_once(':').unwrap().1.trim().to_string();
                    }
                }
                let mut body = vec![0; len];
                r.read_exact(&mut body).unwrap();
                let first = first.trim().to_string();
                kept.lock().unwrap().push((first.clone(), secret.clone()));
                let (status, answer) = if first.starts_with("POST /v1/pair/claim ") {
                    (201, json!({"claim": "pair_12", "secret": "mb_s", "match": "4821", "expires_at": "2026-12-12T09:30:00.000Z", "sent": serde_json::from_slice::<Value>(&body).unwrap()}))
                } else if first.starts_with("GET /v1/pair/claim/pair_12 ") && secret == "mb_s" {
                    (200, serde_json::from_str(&state.lock().unwrap()).unwrap())
                } else if first.starts_with("GET /v1/pair/claim/") {
                    (404, json!({"error": {"code": "not_found", "message": "No such claim."}}))
                } else {
                    (200, json!({"me": {"handle": "james", "workspaces": [{"id": "ws_1"}]}}))
                };
                let text = answer.to_string();
                let head = format!("HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", text.len());
                let _ = tls.write_all(head.as_bytes());
                let _ = tls.write_all(text.as_bytes());
                let _ = tls.flush();
            });
        }
    });
    (url, heard)
}

fn pending() -> Arc<Mutex<String>> {
    Arc::new(Mutex::new(r#"{"state": "pending"}"#.into()))
}

fn get_me(c: &Client) -> Result<Value, Error> {
    futures::executor::block_on(c.call::<_, Value>("GetMe", &json!({})))
}

#[test]
fn the_pin_is_the_keys_hash_as_openssl_makes_it() {
    assert_eq!(pin::pin_of(&der(PINNED)).as_deref(), Some(PIN));
    assert_eq!(pin::pin_of(&der(RENEWED)).as_deref(), Some(PIN), "a renewal on the same key keeps its pin");
    assert_eq!(pin::pin_of(&der(OTHER)).as_deref(), Some("sha256/AXoeRdRb2hv2Kn5XEgclsOcB9U3NJ5Kc66LdxYiGT0c="));
    assert_eq!(pin::pin_of(&der(PUBLIC)).as_deref(), Some("sha256/WavjD52D724dy23ToTuV4lAzxZIPEOuOmx1uR9Xk1UU="));
    assert_eq!(pin::pin_of(&[0x30, 0x82, 0xff]), None, "cut short");
    assert_eq!(pin::pin_of(&[]), None);
}

#[test]
fn a_pinned_board_with_its_own_key_is_trusted_with_no_authority() {
    for cert in [PINNED, RENEWED] {
        let (url, heard) = board(cert, KEY_A, pending());
        assert_eq!(get_me(&Client::pinned(&url, "tok", PIN)).unwrap()["me"]["handle"], "james");
        assert_eq!(heard.lock().unwrap().len(), 1);
    }
    let (url, _) = board(PINNED, KEY_A, pending());
    assert!(matches!(get_me(&Client::new(&url, "tok")), Err(Error::Network(_))), "unpinned, the system's roots don't know it");
}

/// The public verifier, in a TLS config of the caller's own (the node's): its key's handshake passes, another's fails.
#[test]
fn the_verifier_alone_trusts_only_the_pinned_key() {
    for (cert, key, ok) in [(PINNED, KEY_A, true), (OTHER, KEY_B, false), (PUBLIC, KEY_C, false)] {
        let (url, _) = board(cert, key, pending());
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .dangerous()
            .with_custom_certificate_verifier(pin::verifier(PIN))
            .with_no_client_auth();
        let mut conn = rustls::ClientConnection::new(Arc::new(config), ServerName::try_from("127.0.0.1").unwrap()).unwrap();
        let mut tcp = std::net::TcpStream::connect(url.trim_start_matches("https://")).unwrap();
        let mut done = Ok(());
        while conn.is_handshaking() && done.is_ok() {
            done = conn.complete_io(&mut tcp).map(|_| ());
        }
        assert_eq!(done.is_ok(), ok, "{cert:.20}: {done:?}");
    }
}

#[test]
fn another_key_is_key_changed_with_nothing_sent() {
    let (url, heard) = board(OTHER, KEY_B, pending());
    let e = get_me(&Client::pinned(&url, "tok", PIN)).unwrap_err();
    assert!(matches!(&e, Error::KeyChanged(m) if m.contains("AXoeRdRb2hv2") && m.contains("Pair again")), "{e:?}");
    assert!(heard.lock().unwrap().is_empty(), "nothing reached it");
}

/// A certificate for the same address that a root vouches for (the handshake passes with that root trusted), with
/// another key: still refused. The pin is all a pinned client trusts.
#[test]
fn a_valid_certificate_for_the_same_address_with_another_key_is_refused() {
    let (url, heard) = board(PUBLIC, KEY_C, pending());
    let mut roots = rustls::RootCertStore::empty();
    roots.add(CertificateDer::from(der(TEST_ROOT))).unwrap();
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let addr = url.trim_start_matches("https://");
    let mut conn = rustls::ClientConnection::new(Arc::new(config), ServerName::try_from("127.0.0.1").unwrap()).unwrap();
    let mut tcp = std::net::TcpStream::connect(addr).unwrap();
    while conn.is_handshaking() {
        conn.complete_io(&mut tcp).expect("trusted by its root");
    }
    drop((conn, tcp));
    heard.lock().unwrap().clear();

    let e = get_me(&Client::pinned(&url, "tok", PIN)).unwrap_err();
    assert!(matches!(e, Error::KeyChanged(_)), "{e:?}");
    let e = pair::claim(&url, PIN, &ClaimBody { code: "c".into(), name: "n".into(), ..Default::default() }).unwrap_err();
    assert!(matches!(e, Error::KeyChanged(_)), "{e:?}");
    assert!(heard.lock().unwrap().is_empty());
}

#[test]
fn the_stream_of_a_board_with_another_key_ends_on_key_changed() {
    let (url, _) = board(OTHER, KEY_B, pending());
    let client = Client::pinned(&url, "tok", PIN); // a stream ends with its client's last clone
    let mut events = Box::pin(client.events(None));
    let first = futures::executor::block_on(events.next());
    assert!(matches!(first, Some(Err(Error::KeyChanged(_)))), "{first:?}");
    assert!(futures::executor::block_on(events.next()).is_none(), "never tried again");
}

#[test]
fn a_claim_waits_for_the_machine_and_its_secret_is_the_token() {
    let state = pending();
    let (url, heard) = board(PINNED, KEY_A, state.clone());
    let body = ClaimBody { code: "abcd".into(), name: "Studio (Pointman Next)".into(), device_key: Some("BAx=".into()), device_kind: Some("desktop".into()), ..Default::default() };
    let claim = pair::claim(&format!("{url}/"), PIN, &body).unwrap();
    assert_eq!((claim.claim.as_str(), claim.secret.as_str(), claim.r#match.as_str()), ("pair_12", "mb_s", "4821"));
    assert_eq!(claim.expires_at, "2026-12-12T09:30:00.000Z");
    assert_eq!(pair::poll(&claim).unwrap(), Answer::Pending);
    let asked = heard.lock().unwrap().clone();
    assert_eq!(asked.iter().map(|(l, _)| l.as_str()).collect::<Vec<_>>(), ["POST /v1/pair/claim HTTP/1.1", "GET /v1/pair/claim/pair_12 HTTP/1.1"]);
    assert_eq!(asked[1].1, "mb_s");

    for (said, want) in [
        (r#"{"state": "allowed", "token": "mb_s", "handle": "james"}"#, Answer::Allowed { token: "mb_s".into(), handle: "james".into() }),
        (r#"{"state": "denied", "why": "denied at the machine"}"#, Answer::Denied("denied at the machine".into())),
        (r#"{"state": "expired"}"#, Answer::Expired),
    ] {
        *state.lock().unwrap() = said.into();
        assert_eq!(pair::poll(&claim).unwrap(), want, "{said}");
    }
    let mut wrong = claim.clone();
    wrong.secret = "mb_x".into();
    assert_eq!(pair::poll(&wrong).unwrap(), Answer::Expired, "404: core has no such claim for that secret");
}

#[test]
fn the_claim_sends_only_the_fields_it_has() {
    let body = ClaimBody { code: "abcd".into(), name: "nixos".into(), machine_key: Some("mk".into()), ..Default::default() };
    assert_eq!(serde_json::to_value(&body).unwrap(), json!({"code": "abcd", "name": "nixos", "machine_key": "mk"}));
    assert!(matches!(pair::claim("http://127.0.0.1:1", PIN, &body), Err(Error::Request(_))), "a pin over http");
    let e = get_me(&Client::pinned("http://127.0.0.1:1", "tok", PIN)).unwrap_err();
    assert!(matches!(e, Error::Request(_)), "{e:?}");
}

/// Only a board on your network is trusted by its key alone: a pinned client or claim for a public host is refused
/// before anything is sent, so a link can't take hosted Pointman off the system's roots.
#[test]
fn a_public_host_with_a_pin_is_refused() {
    for url in ["https://pointman.ai", "https://8.8.8.8", "https://172.32.0.1", "https://192.169.1.1", "https://[2001:db8::1]:8443", "https://local", "https://mac.local.evil.com", "https://10.0.0.5.nip.io", "https://evil.com\\@10.0.0.5", "https://evil.com@10.0.0.5", "https://user@192.168.1.20:8443", "https://10.0.0.5\\evil.com"] {
        assert!(!pair::nearby(url), "{url}");
        let body = ClaimBody { code: "abcd".into(), name: "n".into(), ..Default::default() };
        assert!(matches!(pair::claim(url, PIN, &body), Err(Error::Request(_))), "{url}");
        let e = get_me(&Client::pinned(url, "tok", PIN)).unwrap_err();
        assert!(matches!(e, Error::Request(_)), "{url}: {e:?}");
        let client = Client::pinned(url, "tok", PIN);
        let first = futures::executor::block_on(Box::pin(client.events(None)).next());
        assert!(matches!(first, Some(Err(Error::Request(_)))), "{url}: the stream too: {first:?}");
    }
    for url in ["https://10.0.0.5", "https://172.16.0.1", "https://172.31.255.1:8443", "https://192.168.1.20:8443/", "https://169.254.10.1", "https://127.0.0.1:18443", "https://[fe80::1]:8443", "https://[fd12::1]", "https://[::1]", "https://Mac.local:8443", "wss://192.168.1.20:8443/v1/stream"] {
        assert!(pair::nearby(url), "{url}");
    }
}

/// openssl's, P-256: PINNED and RENEWED share KEY_A; OTHER has KEY_B; PUBLIC (KEY_C) chains to TEST_ROOT.
const PINNED: &str = "MIIBcDCCARWgAwIBAgIBATAKBggqhkjOPQQDAjAZMRcwFQYDVQQDDA5wb2ludG1hbiBib2FyZDAeFw0yNjEyMTIwOTA4NDVaFw0zNjEyMDkwOTA4NDVaMBkxFzAVBgNVBAMMDnBvaW50bWFuIGJvYXJkMFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEwJiuS4lnH1NajDRSmib/xx+Xfea65XD4N3vdS5P/69UtFEeuwltjvROCMIunzIIZRbkWPlwMeVqIUNBhFB1emaNOMEwwHQYDVR0OBBYEFPHvy618UyOKPGG0HDZZWCXxiFyhMA8GA1UdEwEB/wQFMAMBAf8wGgYDVR0RBBMwEYcEfwAAAYIJbG9jYWxob3N0MAoGCCqGSM49BAMCA0kAMEYCIQCKUP+Pid77SKwd3OEWw4z9gH+Pp0ZJGdlueG8C4P1uNgIhAJsTifBTVfs97KQey+BisaliWsGElE3nstVJmJTscOp8";
const RENEWED: &str = "MIIBbzCCARWgAwIBAgIBAjAKBggqhkjOPQQDAjAZMRcwFQYDVQQDDA5wb2ludG1hbiBib2FyZDAeFw0yNjEyMTIwOTA4NDVaFw00NjEyMDcwOTA4NDVaMBkxFzAVBgNVBAMMDnBvaW50bWFuIGJvYXJkMFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEwJiuS4lnH1NajDRSmib/xx+Xfea65XD4N3vdS5P/69UtFEeuwltjvROCMIunzIIZRbkWPlwMeVqIUNBhFB1emaNOMEwwHQYDVR0OBBYEFPHvy618UyOKPGG0HDZZWCXxiFyhMA8GA1UdEwEB/wQFMAMBAf8wGgYDVR0RBBMwEYcEfwAAAYIJbG9jYWxob3N0MAoGCCqGSM49BAMCA0gAMEUCIFq7CT4xcS/UAu2nWvc0jnchA/9k1HzOQItMfVnBK8MMAiEAqL5Le9BdK/ydIHhc2fo4T6ItCLNE+5epMGVMMhi/9MI=";
const OTHER: &str = "MIIBcDCCARWgAwIBAgIBAzAKBggqhkjOPQQDAjAZMRcwFQYDVQQDDA5wb2ludG1hbiBib2FyZDAeFw0yNjEyMTIwOTA4NDVaFw0zNjEyMDkwOTA4NDVaMBkxFzAVBgNVBAMMDnBvaW50bWFuIGJvYXJkMFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEEvuUP72fGsNx1TbywaAR+A2AH6hlofhzP2CFe20hdDOplLO6P0ND/cm7RsxM8dYXGd9eMaviascBAiKz1kTxmqNOMEwwHQYDVR0OBBYEFISIomhd1Ed8Zwv5LBep3OnFC962MA8GA1UdEwEB/wQFMAMBAf8wGgYDVR0RBBMwEYcEfwAAAYIJbG9jYWxob3N0MAoGCCqGSM49BAMCA0kAMEYCIQDV3LK2XoekxoB+r637UdmqaHNJeGZNToQ96+JchwCXLwIhAI/X8JfyysPIu17ox67vKk6DkYJy9W7jsfGmhvz06WJJ";
const PUBLIC: &str = "MIIBVjCB/aADAgECAgEFMAoGCCqGSM49BAMCMBQxEjAQBgNVBAMMCVRlc3QgUm9vdDAeFw0yNjEyMTIwOTA4NDVaFw0yNzEyMTIwOTA4NDVaMBQxEjAQBgNVBAMMCTEyNy4wLjAuMTBZMBMGByqGSM49AgEGCCqGSM49AwEHA0IABFrx1wgfGFARg12x1LQoxmE6IlxVBy9lIc9LaQ44TOEzK3suOrKTI2lHv/9LI+G8fEzOEUr71dFtaQDidhEkrRyjQDA+MA8GA1UdEQQIMAaHBH8AAAEwEwYDVR0lBAwwCgYIKwYBBQUHAwEwCQYDVR0TBAIwADALBgNVHQ8EBAMCB4AwCgYIKoZIzj0EAwIDSAAwRQIhAN/MZL5V7tR2pgeBx44EZzZq4s8zhoBd2NE3niAuq5PFAiAYMlhhvzG8U+o5vtyZGO5hAcDkRC5V0itpUf/VZWpSyg==";
const TEST_ROOT: &str = "MIIBWDCB/6ADAgECAgEEMAoGCCqGSM49BAMCMBQxEjAQBgNVBAMMCVRlc3QgUm9vdDAeFw0yNjEyMTIwOTA4NDVaFw0zNjEyMDkwOTA4NDVaMBQxEjAQBgNVBAMMCVRlc3QgUm9vdDBZMBMGByqGSM49AgEGCCqGSM49AwEHA0IABGi0JZR1659CWXYAMi07xsR9gpF3Esrxx72MSFPTWublS6K79JCsO8PmOUgBwldpK8HGV+ICSjWHI7KobVp7NOOjQjBAMB0GA1UdDgQWBBTPMDtbJlnJ0LOIS64afQaOtzXvyzAPBgNVHRMBAf8EBTADAQH/MA4GA1UdDwEB/wQEAwICBDAKBggqhkjOPQQDAgNIADBFAiAZVcJ0EkF2/w36Oq78vLxbCLR6PgwBdXyOdhK4943oHAIhAII2vA5s7HwCWavMFDG2+L7fFqCF8wskWaUuDec7P7i7";
const KEY_A: &str = "MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQggmv1TwPnQ+IyFB+0cBWDdTNGxwGJRqJEMA2RJfp4/bahRANCAATAmK5LiWcfU1qMNFKaJv/HH5d95rrlcPg3e91Lk//r1S0UR67CW2O9E4Iwi6fMghlFuRY+XAx5WohQ0GEUHV6Z";
const KEY_B: &str = "MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQg8htiAnhEj7sYb0f50PLFBklyGFABqDdWt42zyXmpT5uhRANCAAQS+5Q/vZ8aw3HVNvLBoBH4DYAfqGWh+HM/YIV7bSF0M6mUs7o/Q0P9ybtGzEzx1hcZ314xq+JqxwECIrPWRPGa";
const KEY_C: &str = "MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgUyGIDZsH0eejuk5esqmGTPdHZMvxbEODfCAamtJlxVOhRANCAARa8dcIHxhQEYNdsdS0KMZhOiJcVQcvZSHPS2kOOEzhMyt7LjqykyNpR7//SyPhvHxMzhFK+9XRbWkA4nYRJK0c";
