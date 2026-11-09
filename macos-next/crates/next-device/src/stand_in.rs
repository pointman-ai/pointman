//! A software P-256 key in the enclave's place, for tests (here and in the crates that sign with one): never in the
//! app, as the SwiftUI app's stand-in is a simulator's debug build's alone. The check the node makes. And a stand-in
//! core: a plain HTTP server that answers each request as a test says, and keeps what it was asked.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use serde_json::Value;

use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_FIXED, ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair, UnparsedPublicKey};

use crate::{Problem, Signer};

pub struct StandIn {
    pair: EcdsaKeyPair,
    rng: SystemRandom,
}

impl StandIn {
    /// A fresh key.
    pub fn new() -> StandIn {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).expect("a P-256 key");
        let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng).expect("its own PKCS#8");
        StandIn { pair, rng }
    }

    /// Its public half, X9.63.
    pub fn public_key_bytes(&self) -> Vec<u8> {
        self.pair.public_key().as_ref().to_vec()
    }

    /// A known key (a test vector's): its scalar and its X9.63 public half.
    pub fn from_scalar(scalar: &[u8], public: &[u8]) -> StandIn {
        let rng = SystemRandom::new();
        let pair = EcdsaKeyPair::from_private_key_and_public_key(&ECDSA_P256_SHA256_FIXED_SIGNING, scalar, public, &rng)
            .expect("a scalar and its public key");
        StandIn { pair, rng }
    }
}

impl Default for StandIn {
    fn default() -> Self {
        StandIn::new()
    }
}

impl Signer for StandIn {
    fn public_key(&self) -> Result<[u8; 65], Problem> {
        self.pair.public_key().as_ref().try_into().map_err(|_| Problem::Enclave)
    }

    fn sign(&self, data: &[u8]) -> Result<[u8; 64], Problem> {
        let sig = self.pair.sign(&self.rng, data).map_err(|_| Problem::Enclave)?;
        sig.as_ref().try_into().map_err(|_| Problem::Enclave)
    }
}

/// Whether `signature` (raw r ‖ s) is `public`'s (X9.63) over `data`, as the node checks it.
pub fn verify(public: &[u8], data: &[u8], signature: &[u8]) -> bool {
    UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, public).verify(data, signature).is_ok()
}

/// What a stand-in core was asked: method, path (with its query) and the body as JSON (null when none).
pub type Seen = Arc<Mutex<Vec<(String, String, Value)>>>;

/// A stand-in core at the URL it gives: `answer(method, path, body)` is the status and the JSON to send back.
pub fn core(answer: impl Fn(&str, &str, &Value) -> (u16, Value) + Send + 'static) -> (String, Seen) {
    core_bytes(move |method, path, body| {
        let (status, out) = answer(method, path, body);
        (status, "application/json".into(), out.to_string().into_bytes())
    })
}

/// `core`, answering each connection on a thread of its own, as a real core answers calls at once (VEL-66: a board that
/// loads 6 channels at a time).
pub fn core_parallel(answer: impl Fn(&str, &str, &Value) -> (u16, Value) + Send + Sync + 'static) -> (String, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen: Seen = Arc::default();
    let log = seen.clone();
    let answer = Arc::new(answer);
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(conn) = conn else { continue };
            let (answer, log) = (answer.clone(), log.clone());
            std::thread::spawn(move || {
                serve_one(conn, &log, &|m, p, b| {
                    let (status, out) = answer(m, p, b);
                    (status, "application/json".into(), out.to_string().into_bytes())
                })
            });
        }
    });
    (url, seen)
}

/// `core`, sending any bytes: `answer(method, path, body)` is the status, the content type and the bytes (a file's, an
/// image's copy at a size).
pub fn core_bytes(answer: impl Fn(&str, &str, &Value) -> (u16, String, Vec<u8>) + Send + 'static) -> (String, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen: Seen = Arc::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(conn) = conn else { continue };
            serve_one(conn, &log, &answer);
        }
    });
    (url, seen)
}

/// One request read from `conn`, logged in `log`, and `answer`'s reply written back (the connection then closed).
fn serve_one(mut conn: std::net::TcpStream, log: &Seen, answer: &dyn Fn(&str, &str, &Value) -> (u16, String, Vec<u8>)) {
    let mut buf = vec![];
    let mut chunk = [0u8; 4096];
    let (head, mut body) = loop {
        let n = conn.read(&mut chunk).unwrap_or(0);
        if n == 0 {
            break (String::new(), vec![]);
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break (String::from_utf8_lossy(&buf[..i]).to_string(), buf[i + 4..].to_vec());
        }
    };
    let want: usize = head
        .lines()
        .find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap_or(0)))
        .unwrap_or(0);
    while body.len() < want {
        let n = conn.read(&mut chunk).unwrap_or(0);
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    let mut line = head.lines().next().unwrap_or("").split(' ');
    let (method, path) = (line.next().unwrap_or("").to_string(), line.next().unwrap_or("").to_string());
    let req: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    log.lock().unwrap().push((method.clone(), path.clone(), req.clone()));
    let (status, kind, out) = answer(&method, &path, &req);
    let _ = write!(
        conn,
        "HTTP/1.1 {status} X\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        out.len()
    )
    .and_then(|_| conn.write_all(&out));
}
