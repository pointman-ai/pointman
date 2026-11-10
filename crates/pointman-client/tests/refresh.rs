//! VEL-87: a call core turns away with 401 has the sign-in asked again once; with a new token it's sent again and
//! carries on, with none the client is signed out until it's given one.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use pointman_client::{Client, Error};
use serde_json::{json, Value};

/// A stand-in core that takes only `Bearer new`: 401 for anything else. Each request's token is kept.
fn core() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(vec![]));
    let log = seen.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut conn) = conn else { continue };
            let mut buf = vec![];
            let mut chunk = [0u8; 4096];
            while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = conn.read(&mut chunk).unwrap_or(0);
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            let head = String::from_utf8_lossy(&buf).to_lowercase();
            let token = head.lines().find_map(|l| l.strip_prefix("authorization: bearer ")).unwrap_or("").trim().to_string();
            log.lock().unwrap().push(token.clone());
            let (status, body) = if token == "new" {
                (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}}))
            } else {
                (401, json!({"error": {"code": "unauthenticated", "message": "unknown token"}}))
            };
            let body = body.to_string();
            let _ = write!(conn, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    (url, seen)
}

#[allow(clippy::result_large_err)] // (the client's own Error)
fn get_me(client: &Client) -> Result<Value, Error> {
    futures::executor::block_on(client.call::<Value, Value>("GetMe", &json!({})))
}

#[test]
fn a_401_is_sent_again_once_with_the_keychain_s_new_token_and_carries_on() {
    let (url, seen) = core();
    let asked = Arc::new(Mutex::new(0));
    let a = asked.clone();
    let client = Client::new(&url, "old").with_refresh(Arc::new(move || {
        *a.lock().unwrap() += 1;
        Some("new".into())
    }));
    assert_eq!(get_me(&client).unwrap()["me"]["id"], "mem_1");
    assert_eq!(*seen.lock().unwrap(), ["old", "new"]);
    // the calls after it go with the new one, asking the Keychain nothing more
    assert!(get_me(&client).is_ok());
    assert_eq!(*seen.lock().unwrap(), ["old", "new", "new"]);
    assert_eq!(*asked.lock().unwrap(), 1);
    assert!(!client.signed_out());
}

#[test]
fn with_no_new_token_a_401_signs_it_out_until_it_is_signed_in_again() {
    let (url, seen) = core();
    let keychain = Arc::new(Mutex::new(None::<String>));
    let k = keychain.clone();
    let client = Client::new(&url, "old").with_refresh(Arc::new(move || k.lock().unwrap().clone()));
    let e = get_me(&client).unwrap_err();
    assert!(matches!(e, Error::Status { status: 401, .. }), "{e:?}");
    assert!(client.signed_out());
    assert_eq!(*seen.lock().unwrap(), ["old"], "not sent twice with the same token");
    assert!(!client.refresh_now(), "nothing new in the Keychain yet");
    // a pairing keeps a new token: signed in again, no relaunch
    *keychain.lock().unwrap() = Some("new".into());
    assert!(client.refresh_now());
    assert!(!client.signed_out());
    assert!(get_me(&client).is_ok());
    assert_eq!(seen.lock().unwrap().last().map(String::as_str), Some("new"));
}

#[test]
fn a_401_on_a_client_with_no_token_asks_nothing() {
    // the pairing's trade (CreateApp with no token) is turned away as it is
    let (url, seen) = core();
    let asked = Arc::new(Mutex::new(0));
    let a = asked.clone();
    let client = Client::new(&url, "").with_refresh(Arc::new(move || {
        *a.lock().unwrap() += 1;
        Some("new".into())
    }));
    assert!(matches!(get_me(&client), Err(Error::Status { status: 401, .. })));
    assert_eq!(*asked.lock().unwrap(), 0);
    assert_eq!(seen.lock().unwrap().len(), 1);
}
