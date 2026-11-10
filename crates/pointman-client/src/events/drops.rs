//! The stream when core goes away (VEL-87): a stand-in core taken away for a while and brought back on the same port,
//! one that goes silent (a link that died while the Mac slept), one that forgot what the app missed, one that refuses
//! the token. The waits are the app's scaled down a hundred times ([`FAST`]), so "10 min" away is 6 s here; one test
//! (ignored, run by hand) takes the app's own waits for the real 10 s, 2 min and 10 min.

use std::net::SocketAddr;
use std::sync::mpsc as std_mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::net::{TcpSocket, TcpStream};
use tokio::sync::{broadcast, watch};
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::Message;

use crate::{pb, Client, Error, Timing};

/// The app's waits, a hundred times shorter.
const FAST: Timing = Timing {
    first: Duration::from_millis(5),
    most: Duration::from_millis(300),
    jitter: Duration::from_millis(3),
    connect: Duration::from_millis(500),
    ping_floor: Duration::from_millis(20),
};

#[derive(Default)]
struct Kept {
    /// every event published, oldest first: `evt_1`, `evt_2`, …
    ids: Vec<String>,
    /// how many of the oldest it no longer keeps: a hello after one of them is too far behind (a gap)
    forgot: usize,
    /// each hello's `after`, as it came
    hellos: Vec<(Instant, Option<String>)>,
    /// the token it takes; None: any
    token: Option<String>,
}

/// A stand-in core on its own runtime: an app's hello is welcomed, what it missed after its `after` replayed (or a gap
/// when that's forgotten), then each event as it's published. [`Core::away`] drops every connection and stops
/// listening; [`Core::back`] listens again on the same port; [`Core::go_silent`] leaves the connections open but says
/// nothing more on them, nor reads them (new ones are served).
struct Core {
    rt: tokio::runtime::Runtime,
    addr: SocketAddr,
    ping: &'static str,
    kept: Arc<Mutex<Kept>>,
    news: broadcast::Sender<String>,
    /// bumped by `away`: every connection made before it ends
    kill: watch::Sender<u64>,
    /// bumped by `go_silent`: every connection made before it goes quiet
    hush: watch::Sender<u64>,
    listening: Option<tokio::task::JoinHandle<()>>,
}

fn event(id: &str) -> String {
    json!({"event": {"event": {"id": id, "thread": {"id": "thr_1"}, "postCreated": {"post": {"id": format!("post_{id}"), "thread": {"id": "thr_1"}}}}}}).to_string()
}

impl Core {
    fn new(ping: &'static str) -> Core {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
        let mut core = Core {
            addr: "127.0.0.1:0".parse().unwrap(),
            rt,
            ping,
            kept: Arc::default(),
            news: broadcast::channel(1024).0,
            kill: watch::channel(0).0,
            hush: watch::channel(0).0,
            listening: None,
        };
        core.listen();
        core
    }

    fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn listen(&mut self) {
        let addr = self.addr;
        let listener = self.rt.block_on(async move {
            let s = TcpSocket::new_v4().unwrap();
            s.set_reuseaddr(true).unwrap();
            s.bind(addr).unwrap();
            s.listen(64).unwrap()
        });
        self.addr = listener.local_addr().unwrap();
        let (kept, news, kill, hush, ping) = (self.kept.clone(), self.news.clone(), self.kill.clone(), self.hush.clone(), self.ping);
        self.listening = Some(self.rt.spawn(async move {
            while let Ok((sock, _)) = listener.accept().await {
                let (kept, news, kill, hush) = (kept.clone(), news.clone(), kill.subscribe(), hush.subscribe());
                tokio::spawn(serve(sock, kept, news, kill, hush, ping));
            }
        }));
    }

    /// Gone: every connection dropped, nothing listening on its port.
    fn away(&mut self) {
        if let Some(l) = self.listening.take() {
            l.abort();
        }
        self.kill.send_modify(|n| *n += 1);
        // (the listener is dropped once its task has stopped)
        std::thread::sleep(Duration::from_millis(20));
    }

    /// Back on the same port; when it was.
    fn back(&mut self) -> Instant {
        self.listen();
        Instant::now()
    }

    fn go_silent(&self) {
        self.hush.send_modify(|n| *n += 1);
    }

    /// One more event, sent to each app connected.
    fn publish(&self) -> String {
        let mut k = self.kept.lock().unwrap();
        let id = format!("evt_{}", k.ids.len() + 1);
        k.ids.push(id.clone());
        let _ = self.news.send(event(&id));
        id
    }

    /// Keeps only the newest event: an app that saw any older one is too far behind.
    fn forget(&self) {
        let mut k = self.kept.lock().unwrap();
        k.forgot = k.ids.len().saturating_sub(1);
    }

    fn takes_only(&self, token: &str) {
        self.kept.lock().unwrap().token = Some(token.to_string());
    }

    fn hellos(&self) -> Vec<(Instant, Option<String>)> {
        self.kept.lock().unwrap().hellos.clone()
    }
}

#[allow(clippy::result_large_err)] // (tungstenite's handshake callback returns its ErrorResponse)
async fn serve(
    sock: TcpStream,
    kept: Arc<Mutex<Kept>>,
    news: broadcast::Sender<String>,
    mut kill: watch::Receiver<u64>,
    mut hush: watch::Receiver<u64>,
    ping: &str,
) {
    kill.borrow_and_update();
    hush.borrow_and_update();
    let takes = kept.lock().unwrap().token.clone();
    // a token it doesn't take: the handshake refused, as core's close before accepting is (HTTP 403)
    let check = |req: &Request, resp: Response| -> Result<Response, ErrorResponse> {
        let sent = req.headers().get("authorization").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
        match &takes {
            Some(t) if sent != format!("Bearer {t}") => {
                let mut no = ErrorResponse::new(None);
                *no.status_mut() = tokio_tungstenite::tungstenite::http::StatusCode::FORBIDDEN;
                Err(no)
            }
            _ => Ok(resp),
        }
    };
    let Ok(mut ws) = tokio_tungstenite::accept_hdr_async(sock, check).await else { return };
    let Some(Ok(Message::Text(t))) = ws.next().await else { return };
    let hello: Value = serde_json::from_str(t.as_str()).unwrap();
    let after = hello["appHello"]["after"]["id"].as_str().map(str::to_string);
    // what it missed, and from now on what's new: both under the lock `publish` sends under, so nothing falls between
    let (first, mut live) = {
        let mut k = kept.lock().unwrap();
        k.hellos.push((Instant::now(), after.clone()));
        let newest = k.ids.last().cloned().unwrap_or_default();
        let welcome = json!({"appWelcome": {"protocol": 2, "core": "0.1.0", "app": "stand-in", "cursor": {"id": newest}, "ping": ping}}).to_string();
        let mut first = vec![welcome];
        if let Some(a) = &after {
            match k.ids.iter().position(|i| i == a) {
                Some(at) if at >= k.forgot => first.extend(k.ids[at + 1..].iter().map(|i| event(i))),
                _ => first.push(json!({"gap": {"cursor": {"id": newest}}}).to_string()),
            }
        }
        (first, news.subscribe())
    };
    for f in first {
        if ws.send(Message::text(f)).await.is_err() {
            return;
        }
    }
    loop {
        tokio::select! {
            _ = kill.changed() => return,
            _ = hush.changed() => {
                // the link is dead: the socket stays open, and nothing more goes either way until it's dropped
                let _ = kill.changed().await;
                return;
            }
            m = ws.next() => match m {
                Some(Ok(_)) => {} // pings are answered as they're read
                _ => return,
            },
            e = live.recv() => match e {
                Ok(f) => {
                    if ws.send(Message::text(f)).await.is_err() {
                        return;
                    }
                }
                Err(_) => return,
            },
        }
    }
}

type Item = (Instant, Result<pb::Event, Error>);

/// The stream's items, each as it came, on a thread of their own.
fn collect(client: &Client) -> std_mpsc::Receiver<Item> {
    let (tx, rx) = std_mpsc::channel();
    let events = client.events(None);
    std::thread::spawn(move || {
        let mut events = Box::pin(events);
        while let Some(item) = futures::executor::block_on(events.next()) {
            if tx.send((Instant::now(), item)).is_err() {
                return;
            }
        }
    });
    rx
}

fn next(rx: &std_mpsc::Receiver<Item>, within: Duration) -> Item {
    rx.recv_timeout(within).unwrap_or_else(|e| panic!("nothing from the stream in {within:?}: {e}"))
}

fn id(item: &Item) -> &str {
    match &item.1 {
        Ok(e) => e.id.as_str(),
        Err(e) => panic!("an error, not an event: {e:?}"),
    }
}

/// Waits for the `n`th hello.
fn hello(core: &Core, n: usize, within: Duration) -> (Instant, Option<String>) {
    let until = Instant::now() + within;
    loop {
        if let Some(h) = core.hellos().get(n - 1) {
            return h.clone();
        }
        assert!(Instant::now() < until, "no hello #{n} in {within:?}: {:?}", core.hellos());
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Core away for each of `outages`: the break said once however many tries it takes, then on its return what was
/// published meanwhile, after the last event the app had, and the live events after. Each return's wait: when the
/// replay came, after core was back.
fn away_and_back(timing: Timing, ping: &'static str, outages: &[(&str, Duration)]) -> Vec<(String, Duration)> {
    let mut core = Core::new(ping);
    let client = Client::new(&core.url(), "tok").with_timing(timing);
    let rx = collect(&client);
    hello(&core, 1, Duration::from_secs(10));
    let mut seen = vec![core.publish(), core.publish()];
    for want in seen.clone() {
        assert_eq!(id(&next(&rx, Duration::from_secs(5))), want);
    }
    let mut waits = vec![];
    for (i, (name, away)) in outages.iter().enumerate() {
        core.away();
        let broke = next(&rx, Duration::from_secs(5));
        assert!(matches!(broke.1, Err(Error::Stream(_))), "{name}: the break is said: {:?}", broke.1);
        // what others post while this Mac can't reach core
        let missed = [core.publish(), core.publish()];
        std::thread::sleep(*away);
        let back = core.back();
        for want in &missed {
            let got = next(&rx, timing.most * 2 + timing.connect + Duration::from_secs(2));
            assert_eq!(id(&got), want, "{name}: what it missed, in order, and no error said again however many tries it took");
            if want == &missed[0] {
                waits.push((name.to_string(), got.0 - back));
            }
        }
        let (_, after) = hello(&core, i + 2, Duration::from_secs(1));
        assert_eq!(after.as_deref(), seen.last().map(String::as_str), "{name}: it asks after the last event it had");
        seen.extend(missed);
        let live = core.publish();
        assert_eq!(id(&next(&rx, Duration::from_secs(5))), live, "{name}: and goes on live");
        seen.push(live);
    }
    assert!(rx.try_recv().is_err(), "nothing twice");
    waits
}

#[test]
fn it_comes_back_after_core_is_away_10_s_2_min_and_10_min_scaled_and_catches_up_from_the_last_event() {
    let waits = away_and_back(FAST, "0.1s", &[
        ("10 s", Duration::from_millis(100)),
        ("2 min", Duration::from_millis(1200)),
        ("10 min", Duration::from_millis(6000)),
    ]);
    for (name, w) in waits {
        // at most the longest wait between tries (and its jitter) after core is back, and a little for the connect
        assert!(w <= FAST.most + FAST.jitter + Duration::from_millis(400), "{name}: back {w:?} after core");
    }
}

/// The app's own waits and the real outages (about 13 min): `cargo test -- --ignored --nocapture real_outages`.
#[test]
#[ignore]
fn real_outages_10_s_2_min_10_min_with_the_apps_waits() {
    let t = Timing::default();
    let waits = away_and_back(t, "20s", &[
        ("10 s", Duration::from_secs(10)),
        ("2 min", Duration::from_secs(120)),
        ("10 min", Duration::from_secs(600)),
    ]);
    for (name, w) in &waits {
        eprintln!("real outage {name}: events again {:.2} s after core was back", w.as_secs_f64());
        assert!(*w <= t.most + t.jitter + Duration::from_secs(2), "{name}: {w:?}");
    }
}

#[test]
fn a_link_that_went_silent_is_found_dead_after_three_pings_and_followed_again() {
    let core = Core::new("0.1s");
    let client = Client::new(&core.url(), "tok").with_timing(FAST);
    let rx = collect(&client);
    hello(&core, 1, Duration::from_secs(5));
    let e1 = core.publish();
    assert_eq!(id(&next(&rx, Duration::from_secs(5))), e1);
    let hushed = Instant::now();
    core.go_silent();
    let missed = core.publish();
    let broke = next(&rx, Duration::from_secs(5));
    assert!(matches!(&broke.1, Err(Error::Stream(m)) if m.contains("nothing from core")), "{:?}", broke.1);
    let found = broke.0 - hushed;
    // three pings of 0.1 s: not before, and not long after
    assert!(found >= Duration::from_millis(250) && found < Duration::from_millis(1500), "found dead after {found:?}");
    assert_eq!(id(&next(&rx, Duration::from_secs(5))), missed, "what it missed, from the new connection");
    assert_eq!(hello(&core, 2, Duration::from_secs(1)).1, Some(e1));
}

#[test]
fn reconnect_follows_again_at_once_without_waiting_for_three_pings() {
    // pings of 2 s: a dead link takes 6 s to notice
    let core = Core::new("2s");
    let client = Client::new(&core.url(), "tok").with_timing(FAST);
    let rx = collect(&client);
    hello(&core, 1, Duration::from_secs(5));
    let e1 = core.publish();
    assert_eq!(id(&next(&rx, Duration::from_secs(5))), e1);
    // the Mac slept: its connection died with nothing said, and core is there again on waking
    core.go_silent();
    let missed = core.publish();
    let woke = Instant::now();
    client.reconnect();
    let (at, after) = hello(&core, 2, Duration::from_secs(2));
    assert!(at - woke < Duration::from_millis(500), "connected again {:?} after waking", at - woke);
    assert_eq!(after, Some(e1));
    let broke = next(&rx, Duration::from_secs(2));
    assert!(matches!(broke.1, Err(Error::Stream(_))), "said once, so the app refreshes its lists: {:?}", broke.1);
    assert_eq!(id(&next(&rx, Duration::from_secs(2))), missed);
    // waiting to try again: a reconnect ends the wait too
    let mut core = core;
    core.away();
    assert!(matches!(next(&rx, Duration::from_secs(5)).1, Err(Error::Stream(_))));
    std::thread::sleep(Duration::from_millis(1000)); // (its waits are up to 0.3 s now)
    let back = core.back();
    client.reconnect();
    let (at, _) = hello(&core, 3, Duration::from_secs(2));
    assert!(at - back < Duration::from_millis(150), "connected {:?} after", at - back);
}

#[test]
fn too_far_behind_it_says_gap_so_the_app_reloads_and_follows_from_core_s_newest() {
    let mut core = Core::new("0.1s");
    let client = Client::new(&core.url(), "tok").with_timing(FAST);
    let rx = collect(&client);
    hello(&core, 1, Duration::from_secs(5));
    let e1 = core.publish();
    assert_eq!(id(&next(&rx, Duration::from_secs(5))), e1);
    core.away();
    assert!(matches!(next(&rx, Duration::from_secs(5)).1, Err(Error::Stream(_))));
    for _ in 0..5 {
        core.publish();
    }
    let newest = core.publish();
    core.forget();
    core.back();
    assert_eq!(next(&rx, Duration::from_secs(5)).1, Err(Error::Gap(newest.clone())), "reload: what it missed is gone");
    assert_eq!(hello(&core, 2, Duration::from_secs(1)).1, Some(e1));
    let live = core.publish();
    assert_eq!(id(&next(&rx, Duration::from_secs(5))), live);
    // and a drop after it asks from core's newest, not from before the gap
    core.away();
    assert!(matches!(next(&rx, Duration::from_secs(5)).1, Err(Error::Stream(_))));
    core.back();
    hello(&core, 3, Duration::from_secs(5));
    assert_eq!(core.hellos()[2].1, Some(live));
}

#[test]
fn a_refused_token_is_refreshed_once_and_the_stream_goes_on_with_the_new_one() {
    let core = Core::new("0.1s");
    core.takes_only("new");
    let asked = Arc::new(Mutex::new(0));
    let a = asked.clone();
    let client = Client::new(&core.url(), "old").with_timing(FAST).with_refresh(Arc::new(move || {
        *a.lock().unwrap() += 1;
        Some("new".into())
    }));
    let rx = collect(&client);
    hello(&core, 1, Duration::from_secs(5));
    let e1 = core.publish();
    assert_eq!(id(&next(&rx, Duration::from_secs(5))), e1, "nothing said of the refusal: it carried on");
    assert_eq!(*asked.lock().unwrap(), 1);
    assert!(!client.signed_out());
}

#[test]
fn with_no_new_token_it_is_signed_out_and_waits_then_goes_on_once_signed_in_again() {
    let core = Core::new("0.1s");
    core.takes_only("new");
    let client = Client::new(&core.url(), "old").with_timing(FAST).with_refresh(Arc::new(|| None));
    let rx = collect(&client);
    let refused = next(&rx, Duration::from_secs(5));
    assert!(matches!(&refused.1, Err(Error::Refused(m)) if m.contains("403")), "{:?}", refused.1);
    assert!(client.signed_out());
    // it waits: no tries in a loop, nothing more said
    assert!(rx.recv_timeout(Duration::from_millis(500)).is_err());
    assert!(core.hellos().is_empty());
    client.set_token("new");
    hello(&core, 1, Duration::from_secs(5));
    assert!(!client.signed_out());
    let e1 = core.publish();
    assert_eq!(id(&next(&rx, Duration::from_secs(5))), e1);
}

/// Everything the stream gives (events, frames, Back, errors), each as it came.
fn collect_all(client: &Client) -> std_mpsc::Receiver<(Instant, Result<crate::Heard, Error>)> {
    let (tx, rx) = std_mpsc::channel();
    let (stream, _up) = client.stream(None);
    std::thread::spawn(move || {
        let _up = _up;
        let mut stream = Box::pin(stream);
        while let Some(item) = futures::executor::block_on(stream.next()) {
            if tx.send((Instant::now(), item)).is_err() {
                return;
            }
        }
    });
    rx
}

#[test]
fn back_is_said_on_each_welcome_after_a_break_before_anything_new_comes() {
    let mut core = Core::new("0.1s");
    let client = Client::new(&core.url(), "tok").with_timing(FAST);
    let rx = collect_all(&client);
    hello(&core, 1, Duration::from_secs(5));
    let e1 = core.publish();
    // the first welcome says nothing: there was no break
    assert!(matches!(&rx.recv_timeout(Duration::from_secs(5)).unwrap().1, Ok(crate::Heard::Event(e)) if e.id == e1));
    core.away();
    assert!(matches!(rx.recv_timeout(Duration::from_secs(5)).unwrap().1, Err(Error::Stream(_))));
    core.back();
    // a quiet core: nothing new, and the app hears it's back all the same
    let back = rx.recv_timeout(Duration::from_secs(5)).expect("Back, with nothing new from core").1;
    assert_eq!(back, Ok(crate::Heard::Back));
    assert!(rx.recv_timeout(Duration::from_millis(300)).is_err(), "said once");
    let e2 = core.publish();
    assert!(matches!(&rx.recv_timeout(Duration::from_secs(5)).unwrap().1, Ok(crate::Heard::Event(e)) if e.id == e2));
}

#[test]
fn signed_in_again_with_a_silent_core_the_stream_says_back_at_once() {
    let core = Core::new("0.1s");
    core.takes_only("new");
    let client = Client::new(&core.url(), "old").with_timing(FAST).with_refresh(Arc::new(|| None));
    let rx = collect_all(&client);
    assert!(matches!(rx.recv_timeout(Duration::from_secs(5)).unwrap().1, Err(Error::Refused(_))));
    client.set_token("new");
    let (at, back) = rx.recv_timeout(Duration::from_secs(5)).expect("Back, with no event from core");
    assert_eq!(back, Ok(crate::Heard::Back));
    assert_eq!(hello(&core, 1, Duration::from_secs(1)).0 <= at, true, "after core welcomed it");
}
