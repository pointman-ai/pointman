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
//!
//! A picture drawn small (`Board::media_sized`: a Files row's thumbnail) asks for the server's copy at that size, as
//! MediaCache.swift's `source` does: `url?w=<width>`, the width snapped up to the server's (`files::WIDTHS`), and
//! nothing asked when the file is that small already or isn't an image the server makes copies of (then the original,
//! as `media`). A copy already here is used, else the original or a bigger copy already here, without the network (in
//! Swift's order). Copies are kept apart from the originals, under a cap (copies.rs). Where the server sends no copy
//! (not a 200, or not an image), that rendition at that size asks for the original from then on. Its fetch is one of
//! the few at once, and says how it's going and what went wrong as an original's does (`problem`, `progress`).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use crate::locks::Mutex;
use std::time::{Duration, Instant};

use next_board::pb::Rendition;
use sha2::Digest;

use crate::Shared;
use crate::copies::Copies;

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
    /// images' copies at sizes (copies.rs)
    pub(crate) copies: Copies,
}

struct Fetches {
    /// where the bytes are kept
    dir: PathBuf,
    /// the fetches under way, by what they fetch (an original's `key`, a copy's `copy_name`), each with its bytes here
    /// so far
    under_way: HashMap<String, Arc<AtomicU64>>,
    /// those whose last fetch failed: Swift's words, and when
    failed: HashMap<String, (String, Instant)>,
    /// the copies the server didn't make (not a 200, or not an image): the original's asked in their place
    no_copy: HashSet<String>,
    /// how long a fetch goes without a byte before it stops (`IDLE`; a test's shorter)
    idle: Duration,
}

impl Default for Media {
    fn default() -> Media {
        Media::new(default_dir())
    }
}

impl Media {
    /// VEL-105 step 5: where the downloaded files are kept (Settings › Storage measures and clears it)
    pub(crate) fn dir(&self) -> PathBuf {
        self.state.lock().unwrap().dir.clone()
    }

    pub(crate) fn new(dir: PathBuf) -> Media {
        let state = Fetches { dir, under_way: HashMap::new(), failed: HashMap::new(), no_copy: HashSet::new(), idle: IDLE };
        Media { state: Mutex::new(state), copies: Copies::default() }
    }

    pub(crate) fn set_dir(&self, dir: PathBuf) {
        self.state.lock().unwrap().dir = dir;
    }

    #[cfg(test)]
    fn set_idle(&self, idle: Duration) {
        self.state.lock().unwrap().idle = idle;
    }

    /// Whether any fetch is under way.
    pub(crate) fn busy(&self) -> bool {
        !self.state.lock().unwrap().under_way.is_empty()
    }

    /// Why its last fetch failed (the original's, else a copy's), while that stands.
    pub(crate) fn problem(&self, r: &Rendition) -> Option<String> {
        let st = self.state.lock().unwrap();
        let standing = |name: String| st.failed.get(&name).filter(|(_, at)| at.elapsed() < RETRY_AFTER);
        names(&st.failed, &key(r)).into_iter().find_map(standing).map(|(why, _)| why.clone())
    }

    /// dd-files (VEL-120): a Retry: the words of its failed fetches (the original's and its copies') gone, so the next
    /// ask fetches again at once rather than once they've stood `RETRY_AFTER`.
    pub(crate) fn forget(&self, r: &Rendition) {
        let mut st = self.state.lock().unwrap();
        let gone = names(&st.failed, &key(r));
        for name in gone {
            st.failed.remove(&name);
        }
    }

    /// Its bytes here so far while its fetch is under way (the original's, else a copy's); None when none is.
    pub(crate) fn progress(&self, r: &Rendition) -> Option<u64> {
        let st = self.state.lock().unwrap();
        names(&st.under_way, &key(r)).first().map(|name| st.under_way[name].load(Ordering::Relaxed))
    }
}

/// The fetches of a rendition (by its `key`) in `of`: its original's first, then its copies', smallest first.
fn names<V>(of: &HashMap<String, V>, key: &str) -> Vec<String> {
    let copy = format!("{key}-");
    let mut found: Vec<String> = of.keys().filter(|n| *n == key || n.starts_with(&copy)).cloned().collect();
    found.sort_by_key(|n| (n != key, n.len(), n.clone()));
    found
}

/// A copy's name, in the copies' folder and among the fetches: `<key>-<width>`, as Swift's `<sha256>-<width>`.
fn copy_name(key: &str, width: u32) -> String {
    format!("{key}-{width}")
}

/// `offline` in the app's own folder, `~/Library/Application Support/Pointman Next` once the launch names it (places.rs)
fn default_dir() -> PathBuf {
    crate::places::folder().join("offline")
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

/// Where a copy of it `width` wide comes from (Swift's `source`): its `url` on the board's address with `w` asked (the
/// bucket's `stream_url` makes no copies); None without one.
fn copy_source(address: &str, r: &Rendition, width: u32) -> Option<String> {
    let url = next_board::file_writes::absolute(address, &r.url)?;
    let (url, fragment) = url.split_once('#').map_or((url.as_str(), None), |(u, f)| (u, Some(f)));
    let joint = if url.contains('?') { '&' } else { '?' };
    Some(format!("{url}{joint}w={width}{}", fragment.map(|f| format!("#{f}")).unwrap_or_default()))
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
    // fetched before it was opened (ahead.rs)
    if let Some(here) = shared.media.copies.hit(&file_name(&key, r)) {
        return Some(here);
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
    start(shared, st, key, url, path, false);
    None
}

/// Fetches the rendition's bytes before anyone asks (ahead.rs), into the copies' capped folder; nothing when they're here
/// or on their way.
pub(crate) fn ahead(shared: &Arc<Shared>, address: &str, r: &Rendition) {
    let (key, copies) = (key(r), &shared.media.copies);
    let name = file_name(&key, r);
    let st = shared.media.state.lock().unwrap();
    if st.dir.join(&name).is_file() || copies.hit(&name).is_some() || st.under_way.contains_key(&key) {
        return;
    }
    if let Some(url) = source(address, r) {
        start(shared, st, key, url, copies.path(&name), false);
    }
}

/// The rendition's bytes at most `max_px` on their long side where the server makes such a copy (`media_sized`, as the
/// module says), else the original's (`media`); None while they aren't here, a fetch starting behind it as `media`'s.
pub(crate) fn media_sized(shared: &Arc<Shared>, address: &str, r: &Rendition, max_px: u32) -> Option<PathBuf> {
    let Some(width) = next_board::files::sized_width(r, max_px).filter(|_| !r.url.is_empty()) else {
        return media(shared, address, r, false);
    };
    let key = key(r);
    let name = copy_name(&key, width);
    let (original, fetching) = {
        let st = shared.media.state.lock().unwrap();
        if st.no_copy.contains(&name) {
            drop(st);
            return media(shared, address, r, false);
        }
        let failed = st.failed.get(&name).is_some_and(|(_, at)| at.elapsed() < RETRY_AFTER);
        (st.dir.join(file_name(&key, r)), st.under_way.contains_key(&name) || failed)
    };
    if fetching {
        return None;
    }
    // this size, else the original or a bigger copy already here (Swift's order): no fetch
    let copies = &shared.media.copies;
    if let Some(here) = copies.hit(&name) {
        return Some(here);
    }
    if original.is_file() {
        return Some(original);
    }
    if let Some(bigger) = next_board::files::WIDTHS.into_iter().filter(|w| *w > width).find_map(|w| copies.hit(&copy_name(&key, w))) {
        return Some(bigger);
    }
    let mut st = shared.media.state.lock().unwrap();
    if st.under_way.contains_key(&name) || st.under_way.len() >= MOST_AT_ONCE {
        return None;
    }
    st.failed.remove(&name);
    let Some(url) = copy_source(address, r, width) else {
        st.failed.insert(name, (NO_ADDRESS.into(), Instant::now()));
        return None;
    };
    let to = copies.path(&name);
    start(shared, st, name, url, to, true);
    None
}

/// A fetch of `url` into `to` started on a thread of its own, as `name` among those under way (`st`, given up here);
/// when it lands or fails the board's version goes up. `copy`: a copy at a size, which the server may not make.
fn start(shared: &Arc<Shared>, mut st: std::sync::MutexGuard<'_, Fetches>, name: String, url: String, to: PathBuf, copy: bool) {
    let came = Arc::new(AtomicU64::new(0));
    st.under_way.insert(name.clone(), came.clone());
    let idle = st.idle;
    drop(st);
    let spawned = std::thread::Builder::new().name("live-media".into()).spawn({
        let (shared, name) = (shared.clone(), name.clone());
        move || {
            let got = fetch(&url, &to, &came, idle, copy);
            if let Ok(len) = got
                && to.parent() == Some(shared.media.copies.dir().as_path())
            {
                shared.media.copies.landed(&to.file_name().unwrap_or_default().to_string_lossy(), len);
            }
            let mut st = shared.media.state.lock().unwrap();
            st.under_way.remove(&name);
            match got {
                Ok(_) => {}
                Err(Fail::NoCopy) => {
                    st.no_copy.insert(name);
                }
                Err(Fail::Words(why)) => {
                    // VEL-226: said in next.log (its name, never the signed link), so a picture that won't come shows
                    eprintln!("pointman-next: {name} not fetched: {why}");
                    st.failed.insert(name, (why, Instant::now()));
                }
            }
            drop(st);
            shared.changed();
        }
    });
    if let Err(e) = spawned {
        let mut st = shared.media.state.lock().unwrap();
        st.under_way.remove(&name);
        st.failed.insert(name, (e.to_string(), Instant::now()));
    }
}

/// Why a fetch brought nothing.
#[derive(Debug, PartialEq)]
enum Fail {
    /// what went wrong, in Swift's words
    Words(String),
    /// a copy asked for that the server didn't send (not a 200, or not an image)
    NoCopy,
}

impl From<String> for Fail {
    fn from(why: String) -> Fail {
        Fail::Words(why)
    }
}

/// One plain GET of `url` into `to`, written aside a chunk at a time (each counted into `came`) and moved in: its bytes,
/// or what went wrong in Swift's words. A connection that sends nothing for `idle` stops it, and its half file goes.
/// `copy`: an image's copy at a size, so anything but a 200 with an image in it is the server not making one.
fn fetch(url: &str, to: &Path, came: &AtomicU64, idle: Duration, copy: bool) -> Result<u64, Fail> {
    use std::io::{Read, Write};
    static PARTS: AtomicU64 = AtomicU64::new(0);
    let agent = agent();
    let mut got = agent.get(url).config().timeout_per_read(Some(idle)).build().call().map_err(|e| words(&e))?;
    let image = got.headers().get("content-type").and_then(|t| t.to_str().ok()).is_some_and(|t| {
        t.trim_start().get(..6).is_some_and(|p| p.eq_ignore_ascii_case("image/"))
    });
    match got.status().as_u16() {
        200 if copy && !image => return Err(Fail::NoCopy),
        200 => {}
        _ if copy => return Err(Fail::NoCopy),
        401 => return Err(TOKEN.to_string().into()),
        _ => return Err(FAILED.to_string().into()),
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
        return Err(io_words(&e).into());
    }
    Ok(came.load(Ordering::Relaxed))
}

/// The one agent for files' bytes: the system's root certificates and aws-lc-rs, as pointman-client's; no token, and a
/// status is an answer, not an error. Built the first time a fetch needs it.
pub(crate) fn agent() -> &'static ureq::Agent {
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
            .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
            .build(),
    )
}

/// A fetch that didn't get an answer, in Swift's words (`LoadFailure`): the connection's own lines, else the error's
/// first sentence.
pub(crate) fn words(e: &ureq::Error) -> String {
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

    /// dd-files (VEL-120): a file card's Retry: the failed fetch's words go at once, and the next ask fetches again
    /// then, not once they've stood a while.
    #[test]
    fn a_retry_fetches_again_at_once() {
        let (b, seen, now, d) = board("retry", 500);
        let r = render();
        assert_eq!(b.media_now(&r), None);
        until("its problem", || b.media_problem(&r).is_some());
        now.store(200, Ordering::SeqCst);
        assert_eq!(b.media_now(&r), None, "its words stand: no fetch again by itself");
        b.media_again(&r);
        assert_eq!(b.media_problem(&r), None, "gone at once");
        until("its bytes", || b.media_now(&r).is_some());
        assert_eq!(fetches(&seen, "/media/").len(), 2, "asked again once");
        let _ = std::fs::remove_dir_all(&d);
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
            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: image/webp\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n");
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
            if let Some(n) = b.media_progress(&r)
                && came.last() != Some(&n)
            {
                came.push(n);
            }
            b.media(&r).is_some()
        });
        assert!(began.elapsed() > TEST_IDLE, "longer than the idle limit in all: {:?}", began.elapsed());
        assert_eq!(std::fs::read(b.media(&r).unwrap()).unwrap(), whole, "every byte");
        assert!(came.windows(2).all(|w| w[0] < w[1]), "it only goes up: {came:?}");
        assert!(came.iter().filter(|n| **n > 0 && (**n as usize) < whole.len()).count() >= 3, "counted as they came: {came:?}");
        // (the file is in place a moment before its fetch is marked done, and the board says so after that)
        until("landed: no fetch under way", || b.media_progress(&r).is_none());
        until("the board saying so", || b.version() > before);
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

    // ---- copies at sizes (`media_sized`)

    const SHA: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

    /// The bytes the stand-in sends for a copy `w` wide: a kilobyte.
    fn copy_bytes(w: &str) -> Vec<u8> {
        let mut b = format!("webp {w} wide").into_bytes();
        b.resize(1000, b'.');
        b
    }

    /// What the stand-in answers when a copy is asked for: a status and a content type (the copy's bytes on a 200).
    type CopyAnswer = Arc<Mutex<(u16, String)>>;

    /// A stand-in core whose `/media/…` answers the original (`bytes()`, a JPEG) a moment after it's asked, or, with
    /// `w` asked, `copy`'s answer.
    fn copies_core(copy: CopyAnswer) -> (String, next_device::stand_in::Seen) {
        next_device::stand_in::core_bytes(move |_, path, _| {
            if !path.starts_with("/media/") {
                return (200, "application/json".into(), b"{}".to_vec());
            }
            std::thread::sleep(Duration::from_millis(50));
            if let Some(w) = path.split(['?', '&']).find_map(|p| p.strip_prefix("w=")) {
                let (status, kind) = copy.lock().unwrap().clone();
                let body = if status == 200 { copy_bytes(w) } else { b"{\"error\": {\"code\": \"not_found\"}}".to_vec() };
                return (status, kind, body);
            }
            (200, "image/jpeg".into(), bytes().to_string().into_bytes())
        })
    }

    /// A board on `copies_core`, its originals and its copies each in a folder of the test's own.
    fn sized_board(name: &str, status: u16, kind: &str) -> (LiveBoard, next_device::stand_in::Seen, CopyAnswer, PathBuf, PathBuf) {
        let copy: CopyAnswer = Arc::new(Mutex::new((status, kind.to_string())));
        let (url, seen) = copies_core(copy.clone());
        let (offline, images) = (dir(&format!("{name}-offline")), dir(&format!("{name}-images")));
        let b = LiveBoard::open(&url, "tok").with_media_dir(offline.clone()).with_image_dir(images.clone());
        (b, seen, copy, offline, images)
    }

    fn names_in(d: &Path) -> Vec<String> {
        let mut names: Vec<String> =
            std::fs::read_dir(d).map(|r| r.map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect()).unwrap_or_default();
        names.sort();
        names
    }

    fn sized(sha: &str, url: &str) -> Rendition {
        Rendition { sha256: sha.into(), url: url.into(), ..render() }
    }

    #[test]
    fn a_picture_drawn_small_asks_for_the_servers_copy_at_swifts_width_once_kept_in_caches() {
        let (b, seen, _, offline, images) = sized_board("width", 200, "image/webp");
        let r = render();
        let before = b.version();
        assert_eq!(b.media_sized(&r, 80), None, "not here yet: the fetch starts behind it");
        for _ in 0..5 {
            assert_eq!(b.media_sized(&r, 80), None);
            assert_eq!(b.media_problem(&r), None, "on its way: no problem");
        }
        assert!(b.media_progress(&r).is_some(), "under way, as an original's is");
        until("its copy", || b.media_sized(&r, 80).is_some());
        let path = b.media_sized(&r, 80).unwrap();
        assert_eq!(path, images.join(format!("{SHA}-160")), "Swift's <sha256>-<width>, apart from the originals");
        assert_eq!(std::fs::read(&path).unwrap(), copy_bytes("160"), "the copy core sent");
        assert!(b.version() > before, "the board said so");
        assert_eq!(b.media_progress(&r), None);
        // 80 and 160 are both the 160 copy: here, nothing asked again
        for px in [1, 80, 100, 160] {
            assert_eq!(b.media_sized(&r, px).as_deref(), Some(path.as_path()), "{px}");
        }
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(fetches(&seen, "/media/"), ["GET /media/9f86d081?sig=abc&w=160"], "w on core's query, snapped up from 80");
        assert!(names_in(&offline).is_empty(), "the original isn't fetched");
        // bigger: snapped up to the next of the server's widths, and past the biggest, the biggest
        for (px, w) in [(161, 320), (1000, 1280), (9000, 2560)] {
            until("the bigger copy", || b.media_sized(&r, px).is_some());
            assert_eq!(b.media_sized(&r, px).unwrap(), images.join(format!("{SHA}-{w}")), "{px}");
            assert_eq!(fetches(&seen, "/media/").last().unwrap(), &format!("GET /media/9f86d081?sig=abc&w={w}"));
        }
        // a url with no query of its own
        let other = sized(&format!("{:064x}", 7), "/media/7/plan.png");
        until("its copy", || b.media_sized(&other, 160).is_some());
        assert_eq!(fetches(&seen, "/media/").last().unwrap(), "GET /media/7/plan.png?w=160");
        assert_eq!(names_in(&images).len(), 5, "each copy once, nothing half-written beside them: {:?}", names_in(&images));
        let _ = (std::fs::remove_dir_all(&offline), std::fs::remove_dir_all(&images));
    }

    #[test]
    fn a_file_thats_small_already_or_not_one_the_server_resizes_is_asked_for_as_it_is() {
        let (b, seen, _, offline, images) = sized_board("as-is", 200, "image/webp");
        let cases = [
            ("small", Rendition { mime: "image/png".into(), width: Some(160), height: Some(120), ..render() }, "jpg"),
            ("heic", Rendition { mime: "image/heic".into(), name: "IMG_1.HEIC".into(), ..render() }, "heic"),
            ("svg", Rendition { mime: "image/svg+xml".into(), name: "logo.svg".into(), ..render() }, "svg"),
            ("video", Rendition { mime: "video/mp4".into(), name: "cut.mp4".into(), ..render() }, "mp4"),
            ("pdf, by its name", Rendition { name: "brief.pdf".into(), ..render() }, "pdf"),
        ];
        for (i, (what, r, ext)) in cases.into_iter().enumerate() {
            let r = Rendition { sha256: format!("{i:064x}"), url: format!("/media/{i}?sig=abc"), ..r };
            until(what, || b.media_sized(&r, 160).is_some());
            assert_eq!(b.media_sized(&r, 160).unwrap(), offline.join(format!("{i:064x}.{ext}")), "{what}: the original, as media keeps it");
            assert_eq!(fetches(&seen, "/media/").last().unwrap(), &format!("GET /media/{i}?sig=abc"), "{what}: no w");
        }
        assert!(fetches(&seen, "/media/").iter().all(|f| !f.contains("w=")));
        assert!(names_in(&images).is_empty(), "no copies");
        let _ = (std::fs::remove_dir_all(&offline), std::fs::remove_dir_all(&images));
    }

    #[test]
    fn no_copy_from_the_server_a_404_or_not_an_image_falls_back_to_the_original() {
        for (status, kind) in [(404, "application/json"), (500, "application/json"), (200, "application/json"), (200, "text/html")] {
            let (b, seen, _, offline, images) = sized_board(&format!("no-copy-{status}-{}", kind.len()), status, kind);
            let r = render();
            until("the original", || b.media_sized(&r, 160).is_some());
            let path = b.media_sized(&r, 160).unwrap();
            assert_eq!(path, offline.join(format!("{SHA}.jpg")), "{status} {kind}: the original, through media");
            assert_eq!(std::fs::read(&path).unwrap(), bytes().to_string().into_bytes());
            assert_eq!(b.media_problem(&r), None, "{status} {kind}: no problem to say");
            // asked again and again: the copy isn't asked for again
            for _ in 0..5 {
                assert_eq!(b.media_sized(&r, 160).as_deref(), Some(path.as_path()));
            }
            std::thread::sleep(Duration::from_millis(200));
            assert_eq!(
                fetches(&seen, "/media/"),
                ["GET /media/9f86d081?sig=abc&w=160", "GET /media/9f86d081?sig=abc"],
                "{status} {kind}: the copy, then the original, each once"
            );
            assert!(names_in(&images).is_empty(), "{status} {kind}: nothing kept as a copy: {:?}", names_in(&images));
            let _ = (std::fs::remove_dir_all(&offline), std::fs::remove_dir_all(&images));
        }
    }

    #[test]
    fn the_original_or_a_bigger_copy_already_here_is_used_without_a_fetch() {
        let (b, seen, _, offline, images) = sized_board("here", 200, "image/webp");
        let r = render();
        // the original here (Save As fetched it, or the viewer): used as it is
        std::fs::create_dir_all(&offline).unwrap();
        let original = offline.join(format!("{SHA}.jpg"));
        std::fs::write(&original, b"the original").unwrap();
        assert_eq!(b.media_sized(&r, 160), Some(original.clone()));
        // a bigger copy here too: the original first, as Swift's order is
        std::fs::create_dir_all(&images).unwrap();
        std::fs::write(images.join(format!("{SHA}-640")), b"640").unwrap();
        assert_eq!(b.media_sized(&r, 160), Some(original.clone()));
        std::fs::remove_file(&original).unwrap();
        // no original: the bigger copy, for any size below it
        for px in [80, 160, 320, 640] {
            assert_eq!(b.media_sized(&r, px), Some(images.join(format!("{SHA}-640"))), "{px}");
        }
        // the copy at its size beats a bigger one
        std::fs::write(images.join(format!("{SHA}-160")), b"160").unwrap();
        assert_eq!(b.media_sized(&r, 160), Some(images.join(format!("{SHA}-160"))));
        std::thread::sleep(Duration::from_millis(200));
        assert!(fetches(&seen, "/media/").is_empty(), "nothing fetched: {:?}", fetches(&seen, "/media/"));
        // a smaller copy doesn't do for a bigger size: that one's fetched
        until("the 1280 copy", || b.media_sized(&r, 1000).is_some());
        assert_eq!(fetches(&seen, "/media/"), ["GET /media/9f86d081?sig=abc&w=1280"]);
        let _ = (std::fs::remove_dir_all(&offline), std::fs::remove_dir_all(&images));
    }

    #[test]
    fn a_copys_fetch_says_how_its_going_and_what_went_wrong_as_an_originals_does() {
        // a board that isn't there
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = closed.local_addr().unwrap().port();
        drop(closed);
        let (images, offline) = (dir("closed-images"), dir("closed-offline"));
        let b = LiveBoard::open(&format!("http://127.0.0.1:{port}"), "tok").with_media_dir(offline.clone()).with_image_dir(images.clone());
        let r = render();
        assert_eq!(b.media_sized(&r, 160), None);
        until("its problem", || b.media_problem(&r).is_some());
        assert_eq!(b.media_problem(&r).as_deref(), Some(NOT_ANSWERING));
        assert_eq!(b.media_sized(&r, 160), None, "no fetch again at once");
        std::thread::sleep(RETRY_AFTER);
        assert_eq!(b.media_problem(&r), None, "its words stand only a while");
        // a copy that comes slowly: counted as it comes
        let (b, _, _, offline, images) = sized_board("slow", 200, "image/webp");
        let pieces: Vec<Vec<u8>> = (0..5u8).map(|i| vec![b'a' + i; 1000]).collect();
        let whole = pieces.concat();
        let url = trickle(whole.len(), pieces, Duration::from_millis(100), Duration::ZERO);
        let r = Rendition { url: url.replace("/bucket/big.mov", "/media/big.png"), ..render() };
        assert_eq!(b.media_sized(&r, 160), None);
        assert!(b.media_progress(&r).is_some(), "under way from the ask");
        let mut came = vec![];
        until("the copy", || {
            if let Some(n) = b.media_progress(&r)
                && came.last() != Some(&n)
            {
                came.push(n);
            }
            b.media_sized(&r, 160).is_some()
        });
        assert!(came.iter().filter(|n| **n > 0 && (**n as usize) < whole.len()).count() >= 2, "counted as it came: {came:?}");
        assert_eq!(std::fs::read(b.media_sized(&r, 160).unwrap()).unwrap(), whole);
        assert_eq!(b.media_progress(&r), None);
        let _ = (std::fs::remove_dir_all(&offline), std::fs::remove_dir_all(&images));
    }

    #[test]
    fn past_the_cap_the_least_recently_used_copies_go_never_one_used_a_moment_ago() {
        let (b, seen, _, offline, images) = sized_board("cap", 200, "image/webp");
        // room for two and a half copies of a kilobyte; none kept for being used a moment ago
        b.shared.media.copies.set_cap(2500, Duration::ZERO);
        let rs: Vec<Rendition> = (0..4).map(|i| sized(&format!("{i:064x}"), &format!("/media/{i}"))).collect();
        let name = |i: usize| format!("{i:064x}-160");
        let fetch = |r: &Rendition| until("its copy", || b.media_sized(r, 160).is_some());
        for r in &rs[..3] {
            fetch(r);
        }
        // three: past the cap, so down to four fifths of it, the first fetched (the least recently used) gone
        assert_eq!(names_in(&images), [name(1), name(2)]);
        assert_eq!(b.shared.media.copies.counted(), (2, 2000));
        // the older of those two used again (a row scrolled back on screen): the other's the least recently used now
        assert!(b.media_sized(&rs[1], 160).is_some());
        fetch(&rs[3]);
        assert_eq!(names_in(&images), [name(1), name(3)]);
        // the first, asked again: fetched again
        let asked = |i: usize| fetches(&seen, "/media/").iter().filter(|f| **f == format!("GET /media/{i}?w=160")).count();
        assert_eq!(asked(0), 1);
        fetch(&rs[0]);
        assert_eq!(asked(0), 2);
        assert_eq!(names_in(&images), [name(0), name(3)], "and the least recently used went for it");
        let _ = (std::fs::remove_dir_all(&offline), std::fs::remove_dir_all(&images));

        // each used a moment ago (on screen): none goes, whatever the cap
        let (b, _, _, offline, images) = sized_board("cap-recent", 200, "image/webp");
        b.shared.media.copies.set_cap(2500, Duration::from_secs(3600));
        for r in &rs {
            fetch_on(&b, r);
        }
        assert_eq!(names_in(&images).len(), 4, "over the cap, and kept");
        assert_eq!(b.shared.media.copies.counted(), (4, 4000));
        let _ = (std::fs::remove_dir_all(&offline), std::fs::remove_dir_all(&images));
    }

    fn fetch_on(b: &LiveBoard, r: &Rendition) {
        until("its copy", || b.media_sized(r, 160).is_some());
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
        let at = |url: &str| copy_source("https://b.example/x", &Rendition { url: url.into(), ..Default::default() }, 160);
        assert_eq!(at("/media/a?sig=1").as_deref(), Some("https://b.example/media/a?sig=1&w=160"));
        assert_eq!(at("/media/a").as_deref(), Some("https://b.example/media/a?w=160"));
        assert_eq!(at("https://c.example/m/a#top").as_deref(), Some("https://c.example/m/a?w=160#top"));
        assert_eq!(at(""), None);
    }
}
