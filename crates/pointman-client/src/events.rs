//! Core's events, followed (docs/dev/stream.md, protocol 2): one WebSocket as an app (`app_hello`, `app_welcome`,
//! then `event` and `gap` frames), kept open, and opened again after the last event it gave when it drops, as
//! node/src/stream.rs keeps the node's. [`stream`] also hands on a terminal's frames (`term`, `termCtl`), which core
//! relays to the token's streams without opening them ("Terminals on the stream"), and a pane's (`pane`, `paneCtl`,
//! docs/dev/panes.md "Frames"), and sends the app's own up.

use std::pin::Pin;
use std::sync::{Arc, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::sync::{mpsc, watch};
use tokio::time::{interval_at, sleep, timeout, Instant, MissedTickBehavior};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::{self, Message};

use crate::auth::Auth;
use crate::pb::{self, frame::Kind as K};
use crate::{Error, Inner};

#[cfg(test)]
mod drops;

/// The stream's protocol (stream.md).
const PROTOCOL: u32 = 2;
/// Connecting, and waiting for `welcome`.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Ping every this often unless `welcome` says otherwise; a peer silent for three of them is gone.
const DEFAULT_PING: Duration = Duration::from_secs(20);
const DEAD_AFTER_PINGS: u32 = 3;

/// The stream's waits. [`Timing::default`] is the app's; a test that takes its stand-in core away for minutes scales
/// them down ([`crate::Client::with_timing`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timing {
    /// the first wait before connecting again; doubled each failed try, back to it once core has welcomed one
    pub first: Duration,
    /// the longest wait between tries
    pub most: Duration,
    /// at most this much more on each wait, so Macs that lost core together don't come back at once
    pub jitter: Duration,
    /// connecting, and waiting for `welcome`
    pub connect: Duration,
    /// the shortest ping `welcome` may ask for (and the longest is 120 s)
    pub ping_floor: Duration,
}

impl Default for Timing {
    fn default() -> Timing {
        Timing {
            first: Duration::from_millis(500),
            most: Duration::from_secs(30),
            jitter: Duration::from_millis(250),
            connect: CONNECT_TIMEOUT,
            ping_floor: Duration::from_secs(5),
        }
    }
}

/// What the app's stream hears: core's events, and terminals' frames as they came.
#[derive(Debug, Clone, PartialEq)]
pub enum Heard {
    Event(pb::Event),
    /// A terminal's frame, `{"term": …}` or `{"termCtl": …}`, as core relayed it: still sealed, for the app to open.
    /// Or a pane's, `{"pane": …}` or `{"paneCtl": …}`, as it came.
    Frame(Value),
    /// The stream is back after a break it said (an `Err` item): core welcomed it again, so it's live before anything
    /// new comes (what it missed comes after this).
    Back,
}

/// The events as a `futures` stream: what the following task sends. Dropping it ends the task.
struct Events(mpsc::Receiver<Result<Heard, Error>>);

impl futures_core::Stream for Events {
    type Item = Result<pb::Event, Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        loop {
            return match self.0.poll_recv(cx) {
                Poll::Ready(Some(Ok(Heard::Frame(_) | Heard::Back))) => continue,
                Poll::Ready(Some(Ok(Heard::Event(e)))) => Poll::Ready(Some(Ok(e))),
                Poll::Ready(Some(Err(e))) => Poll::Ready(Some(Err(e))),
                Poll::Ready(None) => Poll::Ready(None),
                Poll::Pending => Poll::Pending,
            };
        }
    }
}

/// Events and frames, as [`stream`] gives them.
struct Both(mpsc::Receiver<Result<Heard, Error>>);

impl futures_core::Stream for Both {
    type Item = Result<Heard, Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(cx)
    }
}

/// Where the app's frames go up its stream: each one as it's given, in order. One given while the stream is
/// reconnecting waits for it, and goes once core has welcomed it again.
#[derive(Clone)]
pub struct Upstream(mpsc::UnboundedSender<String>, Arc<std::sync::Mutex<crate::Writes>>);

impl Upstream {
    /// Sends `frame` (a Frame in protobuf's standard JSON: `{"term": …}`, `{"termCtl": …}`, `{"pane": …}`). False once
    /// the stream has ended.
    /// A client that may not write everything (guard.rs) sends none: a terminal's keys and a pane's edits are writes
    /// on someone's machine, in no thread. False then too.
    pub fn send(&self, frame: &Value) -> bool {
        let writes = crate::guard::stricter(&self.1.lock().unwrap_or_else(PoisonError::into_inner), &crate::guard::process());
        crate::guard::frames(&writes) && self.0.send(frame.to_string()).is_ok()
    }
}

pub(crate) fn follow(
    inner: &Arc<Inner>,
    since: Option<String>,
) -> impl futures_core::Stream<Item = Result<pb::Event, Error>> + Send + 'static {
    let (tx, rx) = mpsc::channel(256);
    let ends = Ends::of(inner);
    inner.rt.spawn(async move { run(ends, since, tx, None).await });
    Events(rx)
}

/// [`follow`], with terminals' frames heard and sent on the same connection.
pub(crate) fn stream(
    inner: &Arc<Inner>,
    since: Option<String>,
) -> (impl futures_core::Stream<Item = Result<Heard, Error>> + Send + 'static, Upstream) {
    let (tx, rx) = mpsc::channel(256);
    let (up, up_rx) = mpsc::unbounded_channel();
    let ends = Ends::of(inner);
    inner.rt.spawn(async move { run(ends, since, tx, Some(up_rx)).await });
    (Both(rx), Upstream(up, inner.writes.clone()))
}

/// What the following task takes of its client: never the client itself, whose last clone it mustn't drop on its own
/// runtime.
struct Ends {
    url: String,
    auth: Arc<Auth>,
    /// [`crate::Client::reconnect`]s
    kick: watch::Receiver<u64>,
    timing: Timing,
    /// a board on your Wi-Fi: its one key (crate::pin)
    pin: Option<Arc<crate::pin::Pinned>>,
}

impl Ends {
    fn of(inner: &Inner) -> Ends {
        Ends { url: stream_url(&inner.base), auth: inner.auth.clone(), kick: inner.kick.subscribe(), timing: inner.timing, pin: inner.pin.clone() }
    }
}

/// The next change `rx` hears; never, once its sender is gone (the client with it).
async fn changed(rx: &mut watch::Receiver<u64>) {
    if rx.changed().await.is_err() {
        std::future::pending::<()>().await
    }
}

/// `wss://host/v1/stream` for `https://host`.
pub(crate) fn stream_url(base: &str) -> String {
    let rest = base.strip_prefix("https://").map(|r| ("wss", r)).or_else(|| base.strip_prefix("http://").map(|r| ("ws", r)));
    match rest {
        Some((scheme, rest)) => format!("{scheme}://{}/v1/stream", rest.trim_end_matches('/')),
        None => format!("{}/v1/stream", base.trim_end_matches('/')),
    }
}

/// The app's hello: which app, and where its events start (unset: from now).
pub(crate) fn hello(after: Option<&str>) -> String {
    let mut app = json!({"protocol": PROTOCOL, "app": "pointman-client", "version": env!("CARGO_PKG_VERSION")});
    if let Some(id) = after {
        app["after"] = json!({"id": id});
    }
    json!({"appHello": app}).to_string()
}

/// One frame as stream.proto's Frame, unknown enum values and fields skipped (a later core's).
pub(crate) fn read(text: &str) -> serde_json::Result<pb::Frame> {
    let open = buffa::json::JsonParseOptions::new().ignore_unknown_enum_values(true);
    buffa::json::with_json_parse_options(&open, || serde_json::from_str(text))
}

/// Seconds in a Duration.
fn secs(d: &buffa_types::google::protobuf::Duration) -> f64 {
    d.seconds as f64 + f64::from(d.nanos) / 1e9
}

/// Why a connection ended.
enum Ended {
    /// Nobody is listening any more.
    Dropped,
    /// It dropped; reconnect. `welcomed`: it got as far as `welcome`.
    Lost { welcomed: bool, why: Error },
    /// It can't connect at all (a bad URL, no TLS roots, an old core): trying again won't help.
    Refused(Error),
    /// Core refused the token (HTTP 401/403, a close 4401/4403): a fresh one may do (auth.rs).
    SignedOut(Error),
    /// [`crate::Client::reconnect`]: connect again at once.
    Kicked,
}

/// The app's frames to send: none for [`follow`]. `pending` is one whose write failed, sent first on the next connection.
struct Up {
    rx: mpsc::UnboundedReceiver<String>,
    pending: Option<String>,
}

impl Up {
    /// The next frame to send; never, once every [`Upstream`] is gone.
    async fn next(up: &mut Option<Up>) -> String {
        match up {
            Some(u) => match u.pending.take() {
                Some(f) => f,
                None => match u.rx.recv().await {
                    Some(f) => f,
                    None => {
                        *up = None;
                        std::future::pending().await
                    }
                },
            },
            None => std::future::pending().await,
        }
    }
}

async fn run(
    mut ends: Ends,
    since: Option<String>,
    tx: mpsc::Sender<Result<Heard, Error>>,
    up: Option<mpsc::UnboundedReceiver<String>>,
) {
    let mut up = up.map(|rx| Up { rx, pending: None });
    let mut after = since;
    let timing = ends.timing;
    let mut delay = timing.first;
    // (a failure is told once, not each try)
    let mut told = false;
    if ends.pin.is_some() && !crate::pair::nearby(&ends.url) {
        let _ = tx.send(Err(crate::pair::not_nearby(&ends.url))).await;
        return;
    }
    let tls = match &ends.pin {
        Some(p) => Some(p.config()),
        None => ends.url.starts_with("wss://").then(crate::http::stream_tls),
    };
    let mut tokens = ends.auth.subscribe();
    ends.kick.borrow_and_update();
    loop {
        let token = ends.auth.token();
        let ended = session(&ends.url, &token, &tls, &timing, &mut after, &tx, &mut told, &mut up, &mut ends.kick).await;
        match ended {
            Ended::Dropped => return,
            Ended::Refused(e) => {
                let _ = tx.send(Err(e)).await;
                return;
            }
            Ended::SignedOut(why) => {
                // the sign-in's token now (a Keychain read, off the runtime's workers): another one connects at once
                tokens.borrow_and_update();
                let auth = ends.auth.clone();
                let sent = token.clone();
                if tokio::task::spawn_blocking(move || auth.refused(&sent)).await.ok().flatten().is_some() {
                    delay = timing.first;
                    continue;
                }
                // signed out: said, then it waits for a token (signed in again, or a call's refresh found one)
                if tx.send(Err(why)).await.is_err() {
                    return;
                }
                told = true;
                tokio::select! {
                    _ = changed(&mut tokens) => {}
                    _ = tx.closed() => return,
                }
                delay = timing.first;
                continue;
            }
            Ended::Kicked => {
                delay = timing.first;
                continue;
            }
            // another key: said, and never tried again (only pairing again trusts a new one)
            Ended::Lost { .. } if ends.pin.as_ref().is_some_and(|p| p.changed(&ends.url).is_some()) => {
                let _ = tx.send(Err(ends.pin.as_ref().and_then(|p| p.changed(&ends.url)).expect("checked"))).await;
                return;
            }
            Ended::Lost { welcomed, why } => {
                if welcomed {
                    delay = timing.first;
                }
                if !told {
                    told = true;
                    if tx.send(Err(why)).await.is_err() {
                        return;
                    }
                }
            }
        }
        // a growing, jittered wait; a reconnect asked for ends it
        let spread = (timing.jitter.as_millis() as u64).max(1);
        let jitter = Duration::from_millis(u64::from(std::process::id() ^ (delay.as_millis() as u32)) % spread);
        tokio::select! {
            _ = sleep(delay + jitter) => delay = (delay * 2).min(timing.most),
            _ = changed(&mut ends.kick) => delay = timing.first,
            _ = tx.closed() => return,
        }
    }
}

fn refusal(code: Option<u16>) -> bool {
    matches!(code, Some(401 | 403 | 4401 | 4403))
}

#[allow(clippy::too_many_arguments)]
async fn session(
    url: &str,
    token: &str,
    tls: &Option<Result<Arc<rustls::ClientConfig>, Error>>,
    timing: &Timing,
    after: &mut Option<String>,
    tx: &mpsc::Sender<Result<Heard, Error>>,
    told: &mut bool,
    up: &mut Option<Up>,
    kick: &mut watch::Receiver<u64>,
) -> Ended {
    // (a reconnect asked for before this connection is this connection)
    kick.borrow_and_update();
    let lost = |welcomed: bool, m: String| Ended::Lost { welcomed, why: Error::Stream(m) };
    let mut req = match url.into_client_request() {
        Ok(r) => r,
        Err(e) => return Ended::Refused(Error::Request(format!("the stream URL {url}: {e}"))),
    };
    let Ok(auth) = HeaderValue::from_str(&format!("Bearer {token}")) else {
        return Ended::Refused(Error::Request("the token isn't a header value".into()));
    };
    req.headers_mut().insert("authorization", auth);
    req.headers_mut()
        .insert("user-agent", HeaderValue::from_static(concat!("pointman-client/", env!("CARGO_PKG_VERSION"))));
    let connector = match tls {
        Some(Ok(c)) => Some(tokio_tungstenite::Connector::Rustls(c.clone())),
        Some(Err(e)) => return Ended::Refused(e.clone()),
        None => None,
    };
    let (ws, _) = match timeout(timing.connect, tokio_tungstenite::connect_async_tls_with_config(req, None, true, connector))
        .await
    {
        Err(_) => return lost(false, format!("connecting to {url} timed out")),
        Ok(Err(tungstenite::Error::Http(resp))) if refusal(Some(resp.status().as_u16())) => {
            return Ended::SignedOut(Error::Refused(format!("core refused the stream: HTTP {}", resp.status())))
        }
        Ok(Err(e)) => return lost(false, format!("can't connect to {url}: {e}")),
        Ok(Ok(x)) => x,
    };
    let (mut sink, mut source) = ws.split();
    if timeout(timing.connect, sink.send(Message::text(hello(after.as_deref())))).await.is_err() {
        return lost(false, "sending hello timed out".into());
    }
    // welcome (or core's reason for not)
    let welcome = timeout(timing.connect, async {
        loop {
            match source.next().await {
                Some(Ok(Message::Text(t))) => {
                    if serde_json::from_str::<Value>(t.as_str()).is_ok_and(|v| v.get("t").is_some()) {
                        return Err(Ended::Refused(Error::Refused("core speaks the old stream protocol; update core".into())));
                    }
                    match read(t.as_str()).ok().and_then(|f| f.kind) {
                        Some(K::AppWelcome(w)) => return Ok(w),
                        Some(K::Error(e)) => return Err(lost(false, format!("core refused hello: {}", e.message))),
                        _ => {}
                    }
                }
                Some(Ok(Message::Close(c))) => {
                    let code = c.as_ref().map(|c| u16::from(c.code));
                    return Err(if refusal(code) {
                        Ended::SignedOut(Error::Refused(format!("core closed the stream before welcome ({code:?})")))
                    } else {
                        lost(false, format!("core closed the stream before welcome ({code:?})"))
                    });
                }
                Some(Ok(_)) => {}
                Some(Err(e)) => return Err(lost(false, format!("before welcome: {e}"))),
                None => return Err(lost(false, "core closed the stream before welcome".into())),
            }
        }
    })
    .await;
    let welcome = match welcome {
        Err(_) => return lost(false, "no welcome from core in time".into()),
        Ok(Err(ended)) => return ended,
        Ok(Ok(w)) => w,
    };
    // from now on, a reconnect resumes from the newest event it has seen, or where core said it began
    if after.is_none() && !welcome.cursor.id.is_empty() {
        *after = Some(welcome.cursor.id.clone());
    }
    // back after a break it said: the app hears so at once, not only with the next event
    if std::mem::take(told) && tx.send(Ok(Heard::Back)).await.is_err() {
        return Ended::Dropped;
    }
    let ping = welcome
        .ping
        .as_option()
        .map(secs)
        .filter(|p| p.is_finite())
        .map(|p| Duration::from_secs_f64(p.clamp(timing.ping_floor.as_secs_f64(), 120.0)))
        .unwrap_or(DEFAULT_PING);
    let dead = ping * DEAD_AFTER_PINGS;
    let mut pings = interval_at(Instant::now() + ping, ping);
    pings.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let silence = sleep(dead);
    tokio::pin!(silence);
    loop {
        let frames = up.is_some();
        tokio::select! {
            biased;
            _ = tx.closed() => return Ended::Dropped,
            msg = source.next() => {
                silence.as_mut().reset(Instant::now() + dead);
                match msg {
                    Some(Ok(Message::Text(t))) => {
                        let Ok(frame) = read(t.as_str()) else { continue };
                        match frame.kind {
                            Some(K::Event(f)) => {
                                let Some(event) = f.event.into_option() else { continue };
                                if !event.id.is_empty() {
                                    *after = Some(event.id.clone());
                                }
                                if tx.send(Ok(Heard::Event(event))).await.is_err() {
                                    return Ended::Dropped;
                                }
                            }
                            Some(K::Gap(g)) => {
                                if !g.cursor.id.is_empty() {
                                    *after = Some(g.cursor.id.clone());
                                }
                                if tx.send(Err(Error::Gap(g.cursor.id.clone()))).await.is_err() {
                                    return Ended::Dropped;
                                }
                            }
                            Some(K::Error(e)) => return lost(true, format!("core: {}", e.message)),
                            // a terminal's or a pane's frame, or a post being written, as it came, when the app takes them
                            Some(K::Term(_) | K::TermCtl(_) | K::Pane(_) | K::PaneCtl(_) | K::Draft(_)) if frames => {
                                let Ok(raw) = serde_json::from_str::<Value>(t.as_str()) else { continue };
                                if tx.send(Ok(Heard::Frame(raw))).await.is_err() {
                                    return Ended::Dropped;
                                }
                            }
                            _ => {} // a kind this reader doesn't take: skipped
                        }
                    }
                    Some(Ok(Message::Close(c))) => {
                        let code = c.as_ref().map(|c| u16::from(c.code));
                        return if refusal(code) {
                            Ended::SignedOut(Error::Refused(format!("core closed the stream ({code:?})")))
                        } else {
                            lost(true, "core closed the stream".into())
                        };
                    }
                    Some(Ok(_)) => {} // pings (answered by tungstenite), pongs
                    Some(Err(e)) => return lost(true, format!("reading from core: {e}")),
                    None => return lost(true, "core closed the connection".into()),
                }
            }
            frame = Up::next(up) => {
                if timeout(dead, sink.send(Message::text(frame.clone()))).await.map_or(true, |r| r.is_err()) {
                    if let Some(u) = up.as_mut() {
                        u.pending = Some(frame);
                    }
                    return lost(true, "writing to core failed".into());
                }
            }
            _ = pings.tick() => {
                if timeout(dead, sink.send(Message::Ping(Vec::new().into()))).await.map_or(true, |r| r.is_err()) {
                    return lost(true, "writing to core failed".into());
                }
            }
            _ = &mut silence => return lost(true, format!("nothing from core for {dead:?}: the stream is dead")),
            _ = changed(kick) => {
                // (said as a break: the app refreshes its lists, and what was missed comes after the last event)
                if !*told {
                    *told = true;
                    if tx.send(Err(Error::Stream("reconnecting now".into()))).await.is_err() {
                        return Ended::Dropped;
                    }
                }
                return Ended::Kicked;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use futures::StreamExt;
    use tokio::net::TcpListener;
    use tokio_tungstenite::tungstenite::protocol::CloseFrame;

    use super::*;

    fn fixture(name: &str) -> Value {
        let path = format!("{}/../../proto/fixtures/stream/{name}.json", env!("CARGO_MANIFEST_DIR"));
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    /// What core sends for each fixture, as the typed Frame's JSON.
    fn typed(name: &str, which: &str) -> Vec<String> {
        fixture(name)["frames"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["from"] == which && f["typed"].is_object())
            .map(|f| f["typed"].to_string())
            .collect()
    }

    #[test]
    fn core_s_events_decode_from_the_fixtures() {
        let frames = typed("event", "core");
        assert_eq!(frames.len(), 2);
        let ids: Vec<String> = frames
            .iter()
            .map(|t| match read(t).unwrap().kind {
                Some(K::Event(f)) => {
                    let e = f.event.into_option().unwrap();
                    assert_eq!(e.channel.id, "ch_1");
                    e.id
                }
                other => panic!("not an event: {other:?}"),
            })
            .collect();
        assert_eq!(ids, ["evt_13", "evt_15"]);
        let post = match read(&frames[1]).unwrap().kind {
            Some(K::Event(f)) => f.event.into_option().unwrap(),
            _ => unreachable!(),
        };
        assert!(matches!(post.payload, Some(pb::event::Payload::PostCreated(_))), "{:?}", post.payload);
    }

    #[test]
    fn a_gap_and_a_welcome_decode_from_the_fixtures() {
        match read(&typed("gap", "core")[0]).unwrap().kind {
            Some(K::Gap(g)) => assert_eq!(g.cursor.id, "evt_90233"),
            other => panic!("{other:?}"),
        }
        let welcomes = typed("welcome", "core");
        match read(&welcomes[1]).unwrap().kind {
            Some(K::AppWelcome(w)) => {
                assert_eq!((w.app.as_str(), w.cursor.id.as_str()), ("iPhone", "evt_90233"));
                assert_eq!(secs(w.ping.as_option().unwrap()), 20.0);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn our_hello_is_the_apps_hello() {
        // the fixture's `app` hello says where its events start; ours reads as the same message kind
        let theirs = typed("hello", "app");
        let ours: Value = serde_json::from_str(&hello(Some("evt_90210"))).unwrap();
        let fixture: Value = serde_json::from_str(&theirs[0]).unwrap();
        assert_eq!(ours["appHello"]["protocol"], fixture["appHello"]["protocol"]);
        assert_eq!(ours["appHello"]["after"], fixture["appHello"]["after"]);
        match read(&hello(None)).unwrap().kind {
            Some(K::AppHello(h)) => assert!(h.after.is_unset() && h.protocol == 2 && !h.app.is_empty()),
            other => panic!("{other:?}"),
        }
        assert_eq!(stream_url("https://pointman.example/"), "wss://pointman.example/v1/stream");
        assert_eq!(stream_url("http://127.0.0.1:8080"), "ws://127.0.0.1:8080/v1/stream");
    }

    /// A stand-in core: each connection takes the app's hello, says what `script` has for it, then closes (a close
    /// code of 4401 when `refuse`). It reports each hello it got.
    async fn core(
        script: Vec<Vec<String>>,
        refuse_last: bool,
    ) -> (String, mpsc::UnboundedReceiver<Value>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (seen, hellos) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            let n = script.len();
            for (i, frames) in script.into_iter().enumerate() {
                let (sock, _) = listener.accept().await.unwrap();
                let mut ws = tokio_tungstenite::accept_async(sock).await.unwrap();
                if let Some(Ok(Message::Text(t))) = ws.next().await {
                    seen.send(serde_json::from_str(t.as_str()).unwrap()).unwrap();
                }
                for f in frames {
                    ws.send(Message::text(f)).await.unwrap();
                }
                if refuse_last && i + 1 == n {
                    let c = CloseFrame { code: 4401.into(), reason: "no".into() };
                    ws.send(Message::Close(Some(c))).await.unwrap();
                }
                // (dropped: the connection ends)
            }
        });
        (url, hellos)
    }

    /// A stand-in core for one connection: says `frames`, then reports each text the app sends (its hello first) until
    /// the app goes.
    async fn listening_core(frames: Vec<String>) -> (String, mpsc::UnboundedReceiver<Value>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (seen, heard) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            let (sock, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(sock).await.unwrap();
            for f in frames {
                ws.send(Message::text(f)).await.unwrap();
            }
            while let Some(Ok(m)) = ws.next().await {
                if let Message::Text(t) = m {
                    if seen.send(serde_json::from_str(t.as_str()).unwrap()).is_err() {
                        return;
                    }
                }
            }
        });
        (url, heard)
    }

    /// welcome, an event, the node's `term` and `opened`, the next event, then core's `closed`
    fn with_a_terminal() -> Vec<String> {
        let events = typed("event", "core");
        let ctl = typed("term_ctl", "node");
        let opened = ctl.iter().find(|f| f.contains("\"opened\"")).unwrap().clone();
        let gone = typed("term_ctl", "core").into_iter().find(|f| f.contains("\"closed\"")).unwrap();
        vec![typed("welcome", "core")[1].clone(), events[0].clone(), typed("term", "node")[0].clone(), opened,
             events[1].clone(), gone]
    }

    #[test]
    fn a_terminal_s_frames_come_in_order_with_the_events_as_they_came_and_the_app_s_go_up() {
        let script = with_a_terminal();
        let host = crate::Client::new("http://127.0.0.1:1", "tok");
        let (url, mut heard) = host.inner.rt.block_on(listening_core(script.clone()));
        let client = crate::Client::new(&url, "tok");
        let (stream, up) = client.stream(None);
        let mut stream = Box::pin(stream);
        // typed before core has welcomed it: it waits for the welcome, and goes after the hello
        let mine: Value = serde_json::from_str(&typed("term", "app")[0]).unwrap();
        assert!(up.send(&mine));
        let mut got = vec![];
        for _ in 0..5 {
            let item = client.inner.rt.block_on(async { timeout(Duration::from_secs(20), stream.next()).await });
            got.push(item.expect("an item in time").unwrap().unwrap());
        }
        let ids: Vec<&str> = got.iter().filter_map(|h| if let Heard::Event(e) = h { Some(e.id.as_str()) } else { None }).collect();
        assert_eq!(ids, ["evt_13", "evt_15"]);
        let frames: Vec<Value> = got.iter().filter_map(|h| if let Heard::Frame(f) = h { Some(f.clone()) } else { None }).collect();
        let sent: Vec<Value> = [&script[2], &script[3], &script[5]].iter().map(|t| serde_json::from_str(t).unwrap()).collect();
        assert_eq!(frames, sent, "as core relayed them, still sealed");
        assert!(matches!(&got[1], Heard::Frame(f) if f["term"]["seq"] == "41"), "in the stream's order: {got:?}");
        let hello = host.inner.rt.block_on(async { timeout(Duration::from_secs(20), heard.recv()).await }).unwrap().unwrap();
        assert!(hello.get("appHello").is_some(), "the hello first: {hello}");
        let up_frame = host.inner.rt.block_on(async { timeout(Duration::from_secs(20), heard.recv()).await }).unwrap().unwrap();
        assert_eq!(up_frame, mine);
    }

    #[test]
    fn events_alone_skip_a_terminal_s_frames() {
        let host = crate::Client::new("http://127.0.0.1:1", "tok");
        let (url, _heard) = host.inner.rt.block_on(listening_core(with_a_terminal()));
        let client = crate::Client::new(&url, "tok");
        let mut events = Box::pin(client.events(None));
        let mut next = || {
            client.inner.rt.block_on(async { timeout(Duration::from_secs(20), events.next()).await }).expect("in time")
        };
        assert_eq!(next().unwrap().unwrap().id, "evt_13");
        assert_eq!(next().unwrap().unwrap().id, "evt_15");
    }

    #[test]
    fn a_pane_s_frames_come_as_they_came_and_events_alone_skip_them() {
        let events = typed("event", "core");
        let set = typed("pane", "node")[0].clone();
        let refused = typed("pane", "node").into_iter().find(|f| f.contains("\"refused\"")).unwrap();
        let gone = typed("pane_ctl", "core").into_iter().find(|f| f.contains("\"closed\"")).unwrap();
        let script = vec![typed("welcome", "core")[1].clone(), set.clone(), events[0].clone(), refused.clone(), gone.clone()];
        let host = crate::Client::new("http://127.0.0.1:1", "tok");
        let (url, mut heard) = host.inner.rt.block_on(listening_core(script.clone()));
        let client = crate::Client::new(&url, "tok");
        let (stream, up) = client.stream(None);
        let mut stream = Box::pin(stream);
        let tap: Value = serde_json::from_str(&typed("pane", "app")[0]).unwrap();
        assert!(up.send(&tap));
        let mut got = vec![];
        for _ in 0..4 {
            let item = client.inner.rt.block_on(async { timeout(Duration::from_secs(20), stream.next()).await });
            got.push(item.expect("an item in time").unwrap().unwrap());
        }
        let raw = |t: &String| Heard::Frame(serde_json::from_str(t).unwrap());
        assert_eq!(got[0], raw(&set), "as core relayed it");
        assert!(matches!(&got[1], Heard::Event(e) if e.id == "evt_13"), "in the stream's order: {got:?}");
        assert_eq!((&got[2], &got[3]), (&raw(&refused), &raw(&gone)));
        let hello = host.inner.rt.block_on(async { timeout(Duration::from_secs(20), heard.recv()).await }).unwrap().unwrap();
        assert!(hello.get("appHello").is_some());
        let up_frame = host.inner.rt.block_on(async { timeout(Duration::from_secs(20), heard.recv()).await }).unwrap().unwrap();
        assert_eq!(up_frame, tap, "the app's input goes up as given");

        // the node's own use (events alone) hears the event and nothing of the pane
        let (url, _heard) = host.inner.rt.block_on(listening_core(script));
        let client = crate::Client::new(&url, "tok");
        let mut events = Box::pin(client.events(None));
        let first = client.inner.rt.block_on(async { timeout(Duration::from_secs(20), events.next()).await }).expect("in time");
        assert_eq!(first.unwrap().unwrap().id, "evt_13");
    }

    #[test]
    fn it_follows_the_events_and_picks_up_after_the_last_one_when_the_connection_drops() {
        let welcome = typed("welcome", "core")[1].clone();
        let events = typed("event", "core");
        let client = crate::Client::new("http://127.0.0.1:1", "tok");
        let (url, mut hellos) = client.inner.rt.block_on(core(
            vec![
                vec![welcome.clone(), events[0].clone(), events[1].clone()],
                vec![welcome.clone(), typed("gap", "core")[0].clone()],
                vec![],
            ],
            true,
        ));
        let client = crate::Client::new(&url, "tok");
        let mut stream: std::pin::Pin<Box<dyn futures_core::Stream<Item = Result<pb::Event, Error>> + Send>> =
            Box::pin(client.events(Some("evt_5".into())));
        let rt = &client.inner.rt;
        let next = |s: &mut std::pin::Pin<Box<dyn futures_core::Stream<Item = Result<pb::Event, Error>> + Send>>| {
            rt.block_on(async { timeout(Duration::from_secs(20), s.next()).await }).expect("an item in time")
        };
        // (this stream is over `client`'s runtime; the stand-in's is the other's)
        let first = next(&mut stream).unwrap().unwrap();
        assert_eq!(first.id, "evt_13");
        assert_eq!(next(&mut stream).unwrap().unwrap().id, "evt_15");
        // the connection dropped: said once, then it reconnects after evt_15
        assert!(matches!(next(&mut stream), Some(Err(Error::Stream(_)))));
        assert_eq!(next(&mut stream), Some(Err(Error::Gap("evt_90233".into()))));
        assert!(matches!(next(&mut stream), Some(Err(Error::Stream(_)))));
        // then core refuses the token: told, and with no fresh token the client is signed out; the stream waits for one
        // (auth.rs, VEL-87) rather than ending
        assert!(matches!(next(&mut stream), Some(Err(Error::Refused(_)))));
        assert!(client.signed_out());
        let waited = rt.block_on(async { timeout(Duration::from_millis(1500), stream.next()).await });
        assert!(waited.is_err(), "nothing more until it's signed in again: {waited:?}");
        let after: Vec<Value> = std::iter::from_fn(|| hellos.try_recv().ok()).map(|h| h["appHello"]["after"]["id"].clone()).collect();
        assert_eq!(after, [json!("evt_5"), json!("evt_15"), json!("evt_90233")]);
    }
}
