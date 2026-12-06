//! `/v1/stream`'s front door (docs/dev/rust-core.md "The stream"): every node's and app's WebSocket ends here, and
//! behind each this core keeps one to Python's core, its leg, opened with the client's own request. Every frame is
//! passed on as it came, either way, so Python's stream (server/stream.py) serves it whole, in its own memory, and
//! its relays stay in one process. A kind of frame moves here when this core stops passing it on, and says so to
//! Python in `X-MB-Stream-Serves`; none has yet, so the header's list is empty.
//!
//! The leg is dialled before the client's handshake is answered: what Python refuses (a token that isn't a node's or
//! an app's, a ninth stream, a board that moved) is refused here as Python refused it: its status, headers and body. When the leg ends, the client's stream is closed
//! with Python's own close code, or 1012 when Python went without one (a restart); the leg is never dialled again
//! behind an open stream, since Python's hello went with it. The client reconnects, as it does to Python.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, HeaderValue, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use futures_util::{SinkExt, StreamExt};
use hmac::Mac;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{self, protocol::frame::coding::CloseCode};

use crate::{auth, now, Core};

/// Headers of the client's handshake that are each connection's own, or ours alone to say.
const OWN: [&str; 4] = ["connection", "upgrade", "host", "x-mb-stream-serves"];
/// Python's leg gone with no close of its own: "service restart", so a client reconnects at once.
const RESTART: u16 = 1012;

type Leg = tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>;

/// How often a client is pinged, and how long it has to answer (stream.py `keepalive`; MB_STREAM_PING seconds).
fn ping() -> Duration {
    let said = std::env::var("MB_STREAM_PING").ok().and_then(|s| s.parse::<f64>().ok()).filter(|s| *s > 0.0);
    Duration::from_secs_f64(said.unwrap_or(20.0))
}

/// How long a new stream waits for a Python that refuses the leg (MB_STREAM_HOLD seconds).
fn hold() -> Duration {
    let said = std::env::var("MB_STREAM_HOLD").ok().and_then(|s| s.parse::<f64>().ok()).filter(|s| *s >= 0.0);
    Duration::from_secs_f64(said.unwrap_or(15.0))
}

/// `X-MB-Stream-Serves`: `<kinds>.<unix time>.<hex HMAC-SHA256>` under `derive("x-mb-stream-serves/v1")`, over the
/// token's hash, whose stream it is (node, app), the kinds this core serves on it and the time.
pub fn serves(key: &[u8], token: &str, whose: &str, kinds: &str, at: i64) -> String {
    let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(key).expect("HMAC takes any key");
    mac.update(format!("x-mb-stream/v1\n{}\n{whose}\n{kinds}\n{at}", auth::hash_token(token)).as_bytes());
    format!("{kinds}.{at}.{}", hex::encode(mac.finalize().into_bytes()))
}

/// Whose stream a token opens, as stream.py's is_node and is_app say: none for any other, which Python refuses.
async fn whose(core: &Core, token: &str) -> Option<&'static str> {
    let db = core.pool.get().await.ok()?;
    let row = db
        .query_opt("SELECT kind, role FROM tokens WHERE token_hash = $1", &[&auth::hash_token(token)])
        .await
        .ok()??;
    let (kind, role): (Option<String>, String) = (row.get(0), row.get(1));
    match kind.as_deref() {
        Some("node") => Some("node"),
        None if role == "daemon" => Some("node"),
        Some("app") => Some("app"),
        _ => None,
    }
}

/// The leg's handshake: the client's request as it came (its token, X-Forwarded-For, X-MB-Conn, User-Agent), with
/// the address and the name it came to where no proxy before us said them.
fn leg_request(
    core: &Core,
    headers: &HeaderMap,
    peer: SocketAddr,
    whose: Option<(&str, &str)>,
) -> anyhow::Result<Request<()>> {
    let base: axum::http::Uri = core.python.parse()?;
    let authority = base.authority().ok_or_else(|| anyhow::anyhow!("MB_PYTHON_URL has no host"))?;
    // tungstenite's own handshake headers (its key, Host, Upgrade), then the client's
    let mut req = format!("ws://{authority}/v1/stream").into_client_request()?;
    let said = req.headers_mut();
    for (k, v) in headers {
        if !OWN.contains(&k.as_str()) && !k.as_str().starts_with("sec-websocket-") {
            said.append(k, v.clone());
        }
    }
    if !headers.contains_key("x-forwarded-for") {
        said.insert("x-forwarded-for", HeaderValue::from_str(&peer.ip().to_string())?);
    }
    if !headers.contains_key("x-forwarded-host") {
        if let Some(host) = headers.get("host") {
            said.insert("x-forwarded-host", host.clone());
        }
    }
    if let Some((whose, token)) = whose {
        let serves = serves(&core.signs_stream, token, whose, "", now() as i64);
        said.insert("x-mb-stream-serves", HeaderValue::from_str(&serves)?);
    }
    Ok(req)
}

async fn dial(req: Request<()>) -> Result<Leg, Response> {
    let down = |e: &dyn std::fmt::Display| {
        eprintln!("stream: Python's core didn't take the leg: {e}");
        StatusCode::SERVICE_UNAVAILABLE.into_response()
    };
    let authority = req.uri().authority().map(|a| a.to_string()).unwrap_or_default();
    // while Python restarts (a deploy), a new stream is held and the dial tried again, as Caddy holds one sent
    // straight to Python (lb_try_duration): a refused connection reached nobody
    let until = tokio::time::Instant::now() + hold();
    let tcp = loop {
        match tokio::net::TcpStream::connect(&authority).await {
            Ok(tcp) => break tcp,
            Err(e) if tokio::time::Instant::now() >= until => return Err(down(&e)),
            Err(_) => tokio::time::sleep(Duration::from_millis(250)).await,
        }
    };
    match tokio::time::timeout(Duration::from_secs(15), tokio_tungstenite::client_async(req, tcp)).await {
        Ok(Ok((leg, _))) => Ok(leg),
        // Python's own refusal, passed on whole: its status (403: a close before it accepted), its headers and its
        // body, so a node whose board moved hears where (410 with X-MB-Moved-To, app.py `Moved`)
        Ok(Err(tungstenite::Error::Http(r))) => {
            let (said, body) = r.into_parts();
            let mut refusal = (said.status, body.unwrap_or_default()).into_response();
            let ours = ["connection", "upgrade", "transfer-encoding", "content-length"];
            let theirs = said.headers.iter().filter(|(k, _)| !ours.contains(&k.as_str()));
            refusal.headers_mut().extend(theirs.map(|(k, v)| (k.clone(), v.clone())));
            Err(refusal)
        }
        Ok(Err(e)) => Err(down(&e)),
        Err(_) => Err(down(&"no answer in 15 s")),
    }
}

/// GET /v1/stream.
pub async fn open(core: Arc<Core>, ws: WebSocketUpgrade, peer: SocketAddr, headers: HeaderMap) -> Response {
    let token = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split_once(' ').filter(|(s, _)| s.eq_ignore_ascii_case("bearer")).map(|(_, t)| t.trim()));
    let whose = match token {
        Some(t) => whose(&core, t).await,
        None => None,
    };
    let req = match leg_request(&core, &headers, peer, whose.zip(token)) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("stream: {e}");
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
    };
    let leg = match dial(req).await {
        Ok(leg) => leg,
        Err(refusal) => return refusal,
    };
    let from = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()).map_or(peer.ip().to_string(), Into::into);
    // at most uvicorn's own 16 MiB a message, held before Python can refuse it (its limit is 1 MiB, said in a frame)
    let mut r = ws.max_message_size(16 << 20).on_upgrade(move |client| async move {
        let started = std::time::Instant::now();
        let closed = pipe(client, leg).await;
        let whose = whose.unwrap_or("?");
        eprintln!("stream: {whose} from {from} {:.0} s closed {closed}", started.elapsed().as_secs_f64());
    });
    r.headers_mut().insert("x-pointman-core", HeaderValue::from_static("rust"));
    r
}

/// A frame to the client, given a ping's time to take it: one that doesn't (a Mac asleep, its buffer full) is gone,
/// as for a ping it didn't answer, or the pipe would wait on it and never ping.
async fn give(to: &mut futures_util::stream::SplitSink<WebSocket, Message>, m: Message) -> bool {
    matches!(tokio::time::timeout(ping(), to.send(m)).await, Ok(Ok(())))
}

/// Frames passed both ways until either end goes: the close code the client was given, or 0 when it went first.
async fn pipe(client: WebSocket, leg: Leg) -> u16 {
    let (mut to_client, mut from_client) = client.split();
    let (mut to_leg, mut from_leg) = leg.split();
    let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + ping(), ping());
    let mut unanswered = false;
    let code = loop {
        tokio::select! {
            m = from_client.next() => match m {
                Some(Ok(Message::Text(t))) => {
                    if to_leg.send(tungstenite::Message::text(t.as_str())).await.is_err() {
                        break RESTART;
                    }
                }
                Some(Ok(Message::Binary(b))) => {
                    if to_leg.send(tungstenite::Message::binary(b)).await.is_err() {
                        break RESTART;
                    }
                }
                Some(Ok(Message::Pong(_))) => unanswered = false,
                Some(Ok(Message::Ping(_))) => {}          // answered by axum
                Some(Ok(Message::Close(f))) => {
                    let f = f.map(|f| tungstenite::protocol::CloseFrame {
                        code: CloseCode::from(f.code),
                        reason: f.reason.as_str().into(),
                    });
                    let _ = to_leg.send(tungstenite::Message::Close(f)).await;
                    break 0;
                }
                Some(Err(_)) | None => break 0,
            },
            m = from_leg.next() => match m {
                Some(Ok(tungstenite::Message::Text(t))) => {
                    if !give(&mut to_client, Message::text(t.as_str())).await {
                        break 0;
                    }
                }
                Some(Ok(tungstenite::Message::Close(Some(f)))) => {
                    let code = u16::from(f.code);
                    let said = CloseFrame { code, reason: f.reason.as_str().into() };
                    let _ = to_client.send(Message::Close(Some(said))).await;
                    return code;
                }
                Some(Ok(tungstenite::Message::Close(None))) | Some(Err(_)) | None => break RESTART,
                // Python's pings, which tungstenite answers. Bytes too: Python's core sends a client none (no
                // send_bytes under server/), and one it ever sent would be dropped here
                Some(Ok(_)) => {}
            },
            _ = tick.tick() => {
                // a client that hasn't answered the last ping is gone (a Mac asleep, MB-577): Python hears with the leg
                if unanswered || !give(&mut to_client, Message::Ping(Default::default())).await {
                    break 0;
                }
                unanswered = true;
            }
        }
    };
    if code != 0 {
        let said = CloseFrame { code, reason: "core restarted: connect again".into() };
        let _ = to_client.send(Message::Close(Some(said))).await;
    }
    let _ = to_leg.close().await;
    code
}

#[cfg(test)]
mod tests {
    #[test]
    fn serves_is_signed_as_python_checks_it() {
        // hmac.new(b"k", b"x-mb-stream/v1\n" + sha256(b"tok").hexdigest() + b"\nnode\ncalls,jobs\n1796540400", sha256)
        let said = super::serves(b"k", "tok", "node", "calls,jobs", 1_796_540_400);
        assert_eq!(said, format!("calls,jobs.1796540400.{}", SIGNATURE));
    }
    const SIGNATURE: &str = "ce21dd8cde77ee580bdc97a5f8925df23c992eea565bf3897afee56af959e3a5";
}
