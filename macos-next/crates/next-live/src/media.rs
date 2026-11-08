//! A file's bytes on this Mac (`Board::media`), as the Swift app's `MediaCache.download` gets them for Quick Look and
//! Save As: from `stream_url` when core gave one, else `url` on the board's address (`api.media`); a plain GET, since
//! the address is signed (no token goes with it, as on Swift's `API.session`); kept by content as `<sha256>.<ext>` in
//! `~/Library/Application Support/Pointman Next/offline` (Swift's `Pointman/offline`), so a file fetched once is here
//! for good. Each is written aside and moved in, so a half file never shows. One fetch per rendition at a time, a few
//! at once, each on a thread of its own; when one lands (or fails) the board's version goes up, so the screens ask
//! again. A failed fetch's words (Swift's `LoadFailure`) stand a while, then the next ask fetches again.
//!
//! The bytes come in chunks, counted as they come (`Board::media_progress`, read on Save As's own timer: the version
//! doesn't move for each). A big file takes as long as it takes while its bytes keep coming; one that gets none for a
//! minute stops, its half file goes, and it says "The board isn't answering." (Swift's words for a request that timed
//! out: URLSession gives up after 20 s without a byte).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use next_board::pb::Rendition;
use sha2::Digest;

use crate::Shared;

/// How long a failed fetch's words stand before the next ask tries again.
#[cfg(not(test))]
const RETRY_AFTER: Duration = Duration::from_secs(10);
#[cfg(test)]
const RETRY_AFTER: Duration = Duration::from_millis(400);
/// Fetches under way at once: an ask past this starts nothing, and the screen asks again when one lands.
const MOST_AT_ONCE: usize = 4;
/// Swift's request waits 20 s for a word from the server.
const WAIT: Duration = Duration::from_secs(20);
/// A fetch whose bytes stop coming for this long stops (each read of the connection waits this long at most; there's
/// no limit on the whole, so a big file's bytes come for as long as they keep coming).
const IDLE: Duration = Duration::from_secs(60);
/// What's read from the connection and written aside at a time, then counted.
const CHUNK: usize = 64 * 1024;

/// Swift's words for a fetch that wasn't a 200 (`APIError.http(code, "download failed")`), and for a 401.
pub(crate) const FAILED: &str = "download failed";
pub(crate) const TOKEN: &str = "The server doesn't recognise this phone's token. Pair again from Settings.";
/// Swift's for the connection (`LoadFailure.connection`).
pub(crate) const NOT_ANSWERING: &str = "The board isn't answering.";
pub(crate) const LOST: &str = "Lost the connection.";
/// No address to fetch it from: a path and no board's address to put it on, or none at all.
pub(crate) const NO_ADDRESS: &str = "its address isn't known";

pub(crate) struct Media {
    state: Mutex<Fetches>,
}

struct Fetches {
    /// where the bytes are kept
    dir: PathBuf,
    /// the renditions (by `key`) being fetched now, each with its bytes here so far
    under_way: HashMap<String, Arc<AtomicU64>>,
    /// the renditions whose last fetch failed: Swift's words, and when
    failed: HashMap<String, (String, Instant)>,
    /// how long a fetch goes without a byte before it stops (`IDLE`; a test's shorter)
    idle: Duration,
}

impl Default for Media {
    fn default() -> Media {
        Media::new(default_dir())
    }
}

impl Media {
    pub(crate) fn new(dir: PathBuf) -> Media {
        Media { state: Mutex::new(Fetches { dir, under_way: HashMap::new(), failed: HashMap::new(), idle: IDLE }) }
    }

    pub(crate) fn set_dir(&self, dir: PathBuf) {
        self.state.lock().unwrap().dir = dir;
    }

    #[cfg(test)]
    fn set_idle(&self, idle: Duration) {
        self.state.lock().unwrap().idle = idle;
    }

    /// Why its last fetch failed, while that stands.
    pub(crate) fn problem(&self, r: &Rendition) -> Option<String> {
        let st = self.state.lock().unwrap();
        st.failed.get(&key(r)).filter(|(_, at)| at.elapsed() < RETRY_AFTER).map(|(why, _)| why.clone())
    }

    /// Its bytes here so far while its fetch is under way; None when none is.
    pub(crate) fn progress(&self, r: &Rendition) -> Option<u64> {
        let st = self.state.lock().unwrap();
        st.under_way.get(&key(r)).map(|came| came.load(Ordering::Relaxed))
    }
}

/// `~/Library/Application Support/Pointman Next/offline`: the app's own folder (test_board.rs, next-theme's settings).
fn default_dir() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    home.join("Library/Application Support/Pointman Next/offline")
}

/// The rendition's name in the cache: its sha256 (core's; content-addressed, so the same bytes are one file), else a
/// hash of what it has.
fn key(r: &Rendition) -> String {
    let sha = r.sha256.to_ascii_lowercase();
    if !sha.is_empty() && sha.len() <= 128 && sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return sha;
    }
    let of = if r.sha256.is_empty() { &r.url } else { &r.sha256 };
    sha2::Sha256::digest(of.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// `<key>.<ext>`, the extension the file's name has (lowercased), else `bin`, as Swift's `offlineURL`.
fn file_name(key: &str, r: &Rendition) -> String {
    let ext = Path::new(&r.name)
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .filter(|e| !e.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric()))
        .unwrap_or_else(|| "bin".into());
    format!("{key}.{ext}")
}

/// Where its bytes come from (Swift's `api.media`): `stream_url`, else `url` on the board's address.
fn source(address: &str, r: &Rendition) -> Option<String> {
    match r.stream_url.as_deref().filter(|u| !u.is_empty()) {
        Some(u) => next_board::file_writes::absolute(address, u),
        None => next_board::file_writes::absolute(address, &r.url),
    }
}

/// The rendition's bytes on this Mac, or None while they aren't: then a fetch starts, unless one is under way, its
/// last failed a moment ago, or enough are under way already (`now`: a person waits on it, so it starts anyway).
pub(crate) fn media(shared: &Arc<Shared>, address: &str, r: &Rendition, now: bool) -> Option<PathBuf> {
    let key = key(r);
    let mut st = shared.media.state.lock().unwrap();
    let path = st.dir.join(file_name(&key, r));
    if path.is_file() {
        return Some(path);
    }
    if st.under_way.contains_key(&key) || (!now && st.under_way.len() >= MOST_AT_ONCE) {
        return None;
    }
    if st.failed.get(&key).is_some_and(|(_, at)| at.elapsed() < RETRY_AFTER) {
        return None;
    }
    st.failed.remove(&key);
    let Some(url) = source(address, r) else {
        st.failed.insert(key, (NO_ADDRESS.into(), Instant::now()));
        return None;
    };
    let came = Arc::new(AtomicU64::new(0));
    st.under_way.insert(key.clone(), came.clone());
    let idle = st.idle;
    drop(st);
    let spawned = std::thread::Builder::new().name("live-media".into()).spawn({
        let (shared, key) = (shared.clone(), key.clone());
        move || {
            let got = fetch(&url, &path, &came, idle);
            let mut st = shared.media.state.lock().unwrap();
            st.under_way.remove(&key);
            if let Err(why) = got {
                st.failed.insert(key, (why, Instant::now()));
            }
            drop(st);
            shared.changed();
        }
    });
    if let Err(e) = spawned {
        let mut st = shared.media.state.lock().unwrap();
        st.under_way.remove(&key);
        st.failed.insert(key, (e.to_string(), Instant::now()));
    }
    None
}

/// One plain GET of `url` into `to`, written aside a chunk at a time (each counted into `came`) and moved in; what went
/// wrong in Swift's words. A connection that sends nothing for `idle` stops it, and its half file goes.
fn fetch(url: &str, to: &Path, came: &AtomicU64, idle: Duration) -> Result<(), String> {
    use std::io::{Read, Write};
    static PARTS: AtomicU64 = AtomicU64::new(0);
    let agent = agent();
    let mut got = agent.get(url).config().timeout_per_read(Some(idle)).build().call().map_err(|e| words(&e))?;
    match got.status().as_u16() {
        200 => {}
        401 => return Err(TOKEN.into()),
        _ => return Err(FAILED.into()),
    }
    let dir = to.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir).map_err(|e| io_words(&e))?;
    let name = to.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let part = dir.join(format!(".{name}.part-{}-{}", std::process::id(), PARTS.fetch_add(1, Ordering::Relaxed)));
    let written = (|| {
        let mut file = std::fs::File::create(&part)?;
        let mut body = got.body_mut().as_reader();
        let mut chunk = vec![0u8; CHUNK];
        loop {
            let n = match body.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            file.write_all(&chunk[..n])?;
            came.fetch_add(n as u64, Ordering::Relaxed);
        }
        drop(file);
        std::fs::rename(&part, to)
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&part);
        return Err(io_words(&e));
    }
    Ok(())
}

/// The one agent for files' bytes: the system's root certificates and ring, as pointman-client's; no token, and a
/// status is an answer, not an error. Built the first time a fetch needs it.
fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        let mut config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(WAIT))
            .timeout_recv_response(Some(WAIT))
            .user_agent(concat!("pointman-next/", env!("CARGO_PKG_VERSION")));
        if let Some(tls) = tls() {
            config = config.tls_config(tls);
        }
        config.build().new_agent()
    })
}

fn tls() -> Option<ureq::tls::TlsConfig> {
    use ureq::tls::{Certificate, RootCerts, TlsConfig, TlsProvider};
    let found = rustls_native_certs::load_native_certs();
    if found.certs.is_empty() {
        return None;
    }
    let roots: Vec<Certificate<'static>> = found.certs.iter().map(|c| Certificate::from_der(c.as_ref()).to_owned()).collect();
    Some(
        TlsConfig::builder()
            .provider(TlsProvider::Rustls)
            .root_certs(RootCerts::Specific(Arc::new(roots)))
            .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .build(),
    )
}

/// A fetch that didn't get an answer, in Swift's words (`LoadFailure`): the connection's own lines, else the error's
/// first sentence.
fn words(e: &ureq::Error) -> String {
    match e {
        ureq::Error::Timeout(_) | ureq::Error::HostNotFound | ureq::Error::ConnectionFailed => NOT_ANSWERING.into(),
        ureq::Error::Io(io) => io_words(io),
        other => first_sentence(&other.to_string()),
    }
}

fn io_words(e: &std::io::Error) -> String {
    use std::io::ErrorKind::*;
    // a body's read that failed in ureq (one that waited out the idle limit: its Timeout) comes wrapped
    if let Some(inner) = e.get_ref().and_then(|e| e.downcast_ref::<ureq::Error>()) {
        return words(inner);
    }
    match e.kind() {
        TimedOut | ConnectionRefused | HostUnreachable | NetworkUnreachable => NOT_ANSWERING.into(),
        ConnectionReset | ConnectionAborted | BrokenPipe | UnexpectedEof | NotConnected => LOST.into(),
        _ => first_sentence(&e.to_string()),
    }
}

/// Words to their first sentence, without the OS's "(os error 28)", and never nothing (Swift's `firstSentence`).
fn first_sentence(text: &str) -> String {
    let text = text.split(" (os error").next().unwrap_or(text);
    let text = text.lines().next().unwrap_or("").trim();
    if text.is_empty() { "Something went wrong.".into() } else { text.to_string() }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU16, Ordering};

    use next_board::Board;
    use serde_json::json;

    use super::*;
    use crate::LiveBoard;

    fn until(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The bytes the stand-in sends for a file: its JSON, as text.
    fn bytes() -> serde_json::Value {
        json!({"pixels": [1, 2, 3], "of": "render-v2.jpg"})
    }

    /// A stand-in core whose `/media/…` and `/bucket/…` answer `status` (bytes() on a 200) a moment after they're
    /// asked; anything else, an empty answer.
    fn core(status: Arc<AtomicU16>) -> (String, next_device::stand_in::Seen) {
        next_device::stand_in::core(move |_, path, _| {
            if path.starts_with("/media/") || path.starts_with("/bucket/") {
                std::thread::sleep(Duration::from_millis(150));
                let s = status.load(Ordering::SeqCst);
                return (s, if s == 200 { bytes() } else { json!({"error": {"code": "not_found", "message": "no such file"}}) });
            }
            (200, json!({}))
        })
    }

    fn fetches(seen: &next_device::stand_in::Seen, prefix: &str) -> Vec<String> {
        seen.lock().unwrap().iter().filter(|(_, p, _)| p.starts_with(prefix)).map(|(m, p, _)| format!("{m} {p}")).collect()
    }

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("next-live-media-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn board(name: &str, status: u16) -> (LiveBoard, next_device::stand_in::Seen, Arc<AtomicU16>, PathBuf) {
        let status = Arc::new(AtomicU16::new(status));
        let (url, seen) = core(status.clone());
        let d = dir(name);
        let b = LiveBoard::open(&url, "tok").with_media_dir(d.clone());
        (b, seen, status, d)
    }

    fn render() -> Rendition {
        Rendition {
            role: "image".into(),
            sha256: "9f86D081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08".into(),
            url: "/media/9f86d081?sig=abc".into(),
            name: "render-v2.JPG".into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_files_bytes_come_once_into_the_cache_by_its_hash_and_the_board_says_so() {
        let (b, seen, _, d) = board("once", 200);
        let r = render();
        let before = b.version();
        assert_eq!(b.media(&r), None, "not here yet: the fetch starts behind it");
        // asked again and again while it comes (each frame, the save's poll): still one fetch
        for _ in 0..5 {
            assert_eq!(b.media(&r), None);
            assert_eq!(b.media_problem(&r), None, "on its way: no problem");
        }
        until("its bytes", || b.media(&r).is_some());
        let path = b.media(&r).unwrap();
        assert_eq!(path, d.join("9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08.jpg"), "Swift's <sha>.<ext>");
        assert_eq!(std::fs::read(&path).unwrap(), bytes().to_string().into_bytes(), "the bytes core sent");
        assert!(b.version() > before, "the board said it changed, so the screens ask again");
        // here for good: asked again, nothing goes to core
        for _ in 0..5 {
            assert_eq!(b.media(&r).as_deref(), Some(path.as_path()));
        }
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(fetches(&seen, "/media/"), ["GET /media/9f86d081?sig=abc"], "one fetch, at core's path as given");
        // nothing half-written is left beside it
        let names: Vec<String> =
            std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect();
        assert_eq!(names, ["9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08.jpg"]);
        // another board on this Mac (the app opened again) finds them without asking
        let (b2, seen2, _, _) = board("once-again", 200);
        let b2 = b2.with_media_dir(d.clone());
        assert_eq!(b2.media(&r).as_deref(), Some(path.as_path()));
        std::thread::sleep(Duration::from_millis(300));
        assert!(fetches(&seen2, "/media/").is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_stream_url_is_where_the_bytes_come_from_when_core_gives_one() {
        let (b, seen, _, d) = board("stream", 200);
        let address = seen_address(&b);
        let r = Rendition { stream_url: Some(format!("{address}/bucket/cut.mp4?X-Sig=1")), name: "cut.mp4".into(), ..render() };
        until("its bytes", || b.media(&r).is_some());
        assert_eq!(fetches(&seen, "/bucket/"), ["GET /bucket/cut.mp4?X-Sig=1"]);
        assert!(fetches(&seen, "/media/").is_empty(), "not the board's copy");
        assert!(b.media(&r).unwrap().ends_with("9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08.mp4"));
        let _ = std::fs::remove_dir_all(&d);
    }

    fn seen_address(b: &LiveBoard) -> String {
        b.address.clone()
    }

    #[test]
    fn a_fetch_that_fails_says_why_in_swifts_words_then_the_next_ask_tries_again() {
        for (status, said) in [(404, FAILED), (500, FAILED), (401, TOKEN)] {
            let (b, seen, now, d) = board(&format!("fails-{status}"), status);
            let r = render();
            assert_eq!(b.media(&r), None);
            until("its problem", || b.media_problem(&r).is_some());
            assert_eq!(b.media_problem(&r).as_deref(), Some(said), "{status}");
            assert_eq!(b.media(&r), None, "{status}: no bytes, and no fetch again at once");
            assert_eq!(fetches(&seen, "/media/").len(), 1, "{status}: a 5xx isn't asked again by itself");
            assert!(!d.exists() || std::fs::read_dir(&d).unwrap().next().is_none(), "{status}: nothing kept");
            // a while later, asked again: it comes this time
            now.store(200, Ordering::SeqCst);
            std::thread::sleep(RETRY_AFTER);
            assert_eq!(b.media_problem(&r), None, "{status}: its words stand only a while");
            until("its bytes", || b.media(&r).is_some());
            assert_eq!(fetches(&seen, "/media/").len(), 2);
            let _ = std::fs::remove_dir_all(&d);
        }
    }

    #[test]
    fn a_board_that_isnt_there_isnt_answering() {
        // a port nothing listens on
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = closed.local_addr().unwrap().port();
        drop(closed);
        let (b, _, _, d) = board("closed", 200);
        let r = Rendition { stream_url: Some(format!("http://127.0.0.1:{port}/bucket/x.png")), ..render() };
        assert_eq!(b.media(&r), None);
        until("its problem", || b.media_problem(&r).is_some());
        assert_eq!(b.media_problem(&r).as_deref(), Some(NOT_ANSWERING));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn no_address_no_fetch() {
        let (url, seen) = core(Arc::new(AtomicU16::new(200)));
        let b = LiveBoard::with_client(pointman_client::Client::new(&url, "tok")).with_media_dir(dir("none"));
        let r = render();
        assert_eq!(b.media(&r), None);
        assert_eq!(b.media_problem(&r).as_deref(), Some(NO_ADDRESS), "a path, and no board's address to put it on");
        std::thread::sleep(Duration::from_millis(300));
        assert!(fetches(&seen, "/media/").is_empty());
    }

    #[test]
    fn a_few_at_once_and_the_rest_when_one_lands() {
        let (b, seen, _, d) = board("few", 200);
        let rs: Vec<Rendition> = (0..7)
            .map(|i| Rendition { sha256: format!("{i:064x}"), url: format!("/media/{i}"), name: format!("{i}.png"), ..render() })
            .collect();
        for r in &rs {
            assert_eq!(b.media(r), None);
        }
        assert_eq!(b.shared.media.state.lock().unwrap().under_way.len(), MOST_AT_ONCE, "the rest wait");
        // the screen asks again as each lands: every one comes, each once
        until("every file", || rs.iter().filter(|r| b.media(r).is_some()).count() == rs.len());
        let mut got = fetches(&seen, "/media/");
        got.sort();
        assert_eq!(got, (0..7).map(|i| format!("GET /media/{i}")).collect::<Vec<_>>());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The idle limit for the tests of it: a second, not a minute.
    const TEST_IDLE: Duration = Duration::from_secs(1);

    /// A stand-in for where a file's bytes are: one GET answered 200 with a body `length` long, of which it sends
    /// `pieces`, `gap` apart, then holds the connection `hold` before it closes.
    fn trickle(length: usize, pieces: Vec<Vec<u8>>, gap: Duration, hold: Duration) -> String {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let Ok((mut s, _)) = listener.accept() else { return };
            let (mut asked, mut b) = (Vec::new(), [0u8; 1024]);
            while !asked.windows(4).any(|w| w == b"\r\n\r\n") {
                match s.read(&mut b) {
                    Ok(0) | Err(_) => return,
                    Ok(n) => asked.extend_from_slice(&b[..n]),
                }
            }
            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n");
            for p in pieces {
                if s.write_all(&p).and_then(|_| s.flush()).is_err() {
                    return;
                }
                std::thread::sleep(gap);
            }
            std::thread::sleep(hold);
        });
        format!("http://127.0.0.1:{port}/bucket/big.mov")
    }

    #[test]
    fn a_big_files_bytes_keep_coming_past_the_idle_limit_and_land_counted_as_they_come() {
        let (b, _, _, d) = board("trickle", 200);
        b.shared.media.set_idle(TEST_IDLE);
        // ten pieces 200 ms apart: twice the idle limit in all, never that long without a byte
        let pieces: Vec<Vec<u8>> = (0..10u8).map(|i| vec![b'a' + i; 1000]).collect();
        let whole: Vec<u8> = pieces.concat();
        let gap = Duration::from_millis(200);
        assert!(gap * pieces.len() as u32 >= TEST_IDLE * 2);
        let url = trickle(whole.len(), pieces, gap, Duration::ZERO);
        let r = Rendition { stream_url: Some(url), name: "big.mov".into(), ..render() };
        assert_eq!(b.media_progress(&r), None, "never asked: no fetch");
        let began = Instant::now();
        assert_eq!(b.media(&r), None);
        assert!(b.media_progress(&r).is_some(), "under way from the ask");
        let before = b.version();
        let mut came = vec![];
        until("its bytes", || {
            if let Some(n) = b.media_progress(&r) {
                if came.last() != Some(&n) {
                    came.push(n);
                }
            }
            b.media(&r).is_some()
        });
        assert!(began.elapsed() > TEST_IDLE, "longer than the idle limit in all: {:?}", began.elapsed());
        assert_eq!(std::fs::read(b.media(&r).unwrap()).unwrap(), whole, "every byte");
        assert!(came.windows(2).all(|w| w[0] < w[1]), "it only goes up: {came:?}");
        assert!(came.iter().filter(|n| **n > 0 && (**n as usize) < whole.len()).count() >= 3, "counted as they came: {came:?}");
        assert_eq!(b.media_progress(&r), None, "landed: no fetch under way");
        assert!(b.version() > before, "the board said so once it landed");
        assert_eq!(b.media_problem(&r), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_body_that_stops_coming_stops_after_the_idle_limit_in_swifts_words_and_leaves_nothing() {
        let (b, _, _, d) = board("stall", 200);
        b.shared.media.set_idle(TEST_IDLE);
        // half the body, then nothing, the connection held open three times the limit
        let hold = TEST_IDLE * 3;
        let url = trickle(4000, vec![vec![7u8; 2000]], Duration::ZERO, hold);
        let r = Rendition { stream_url: Some(url), name: "big.mov".into(), ..render() };
        let began = Instant::now();
        assert_eq!(b.media(&r), None);
        until("half its bytes", || b.media_progress(&r) == Some(2000));
        until("its problem", || b.media_problem(&r).is_some());
        let took = began.elapsed();
        assert_eq!(b.media_problem(&r).as_deref(), Some(NOT_ANSWERING), "Swift's words for a request that timed out");
        assert!(took >= TEST_IDLE && took < hold, "stopped at the idle limit, not when the connection closed: {took:?}");
        assert_eq!(b.media_progress(&r), None, "no fetch under way");
        assert_eq!(b.media(&r), None, "no bytes, and no fetch again at once");
        let left: Vec<String> =
            std::fs::read_dir(&d).map(|r| r.map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect()).unwrap_or_default();
        assert!(left.is_empty(), "its half file went: {left:?}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_person_waiting_isnt_held_behind_the_fetches_under_way() {
        let (b, seen, _, d) = board("now", 200);
        // as many as may be at once, each slow: half its body, then nothing for a while
        let slow: Vec<Rendition> = (0..MOST_AT_ONCE)
            .map(|i| Rendition {
                sha256: format!("{i:064x}"),
                stream_url: Some(trickle(4000, vec![vec![1u8; 2000]], Duration::ZERO, Duration::from_secs(5))),
                name: format!("{i}.mov"),
                ..render()
            })
            .collect();
        for r in &slow {
            assert_eq!(b.media(r), None);
        }
        until("the slow ones' first bytes", || slow.iter().all(|r| b.media_progress(r) == Some(2000)));
        // Save As's file, asked as the screens ask: it waits for one of them to land
        let r = render();
        assert_eq!(b.media(&r), None);
        assert_eq!(b.media_progress(&r), None, "held: no fetch");
        // a person waiting on it: it starts at once
        assert_eq!(b.media_now(&r), None);
        assert!(b.media_progress(&r).is_some(), "under way beside the four");
        // asked again and again (Save As's timer, the list's frames): still one fetch
        for _ in 0..5 {
            let _ = (b.media_now(&r), b.media(&r));
        }
        until("its bytes", || b.media_now(&r).is_some());
        assert_eq!(std::fs::read(b.media(&r).unwrap()).unwrap(), bytes().to_string().into_bytes());
        assert!(slow.iter().all(|r| b.media_progress(r) == Some(2000)), "it landed while the four were still coming");
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(fetches(&seen, "/media/"), ["GET /media/9f86d081?sig=abc"], "one fetch");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn swifts_words_for_what_went_wrong() {
        assert_eq!(first_sentence("No space left on device (os error 28)"), "No space left on device");
        assert_eq!(first_sentence(""), "Something went wrong.");
        assert_eq!(io_words(&std::io::Error::from(std::io::ErrorKind::ConnectionReset)), LOST);
        assert_eq!(io_words(&std::io::Error::from(std::io::ErrorKind::TimedOut)), NOT_ANSWERING);
        assert_eq!(io_words(&ureq::Error::Timeout(ureq::Timeout::PerRead).into_io()), NOT_ANSWERING, "a body's read that waited out IDLE");
        assert_eq!(io_words(&ureq::Error::Io(std::io::ErrorKind::ConnectionReset.into()).into_io()), LOST);
        assert_eq!(file_name("ab", &Rendition { name: "notes".into(), ..Default::default() }), "ab.bin", "no extension: bin");
        assert_eq!(file_name("ab", &Rendition { name: "a.b/../x".into(), ..Default::default() }), "ab.bin");
        assert_eq!(key(&Rendition { sha256: "../../etc".into(), ..Default::default() }).len(), 64, "never a path");
    }
}
