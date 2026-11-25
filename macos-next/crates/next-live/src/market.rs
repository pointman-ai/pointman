//! The extensions marketplace's index (next_board::marketplace): plain GETs of api.pointman.ai with no token, each on a
//! thread of its own, the board's version up when one lands. What came is kept for the session and asked again once it's
//! as old as the index's own cache (5 minutes), what was shown staying meanwhile, and staying if that isn't answered.
//! Icons are kept on disk in the caches' `market`, read again after a day.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use next_board::ListLoad;
use next_board::agents_writes::{Change, change_request};
use next_board::extensions::Changing;
use next_board::marketplace::{self as mk, Answer, Card, Detail, Query};
use pointman_client::Client;
use serde_json::Value;
use sha2::Digest;

use crate::Shared;
use crate::approvals::settle;
use crate::locks::Mutex;
use crate::writes::{Work, send_work, words};

const OLD: Duration = Duration::from_secs(300);
const WAIT: Duration = Duration::from_secs(20);
const ICON_OLD: Duration = Duration::from_secs(24 * 3600);
/// the most of an answer, and of an icon, that's read
const MOST: u64 = 8 << 20;
const MOST_ICON: u64 = 512 << 10;
/// how many searches are kept
const LISTS: usize = 40;

/// One thing asked of the index.
struct Got<T> {
    value: Option<T>,
    /// None: no answer yet
    load: Option<ListLoad>,
    /// when it was last answered, or turned down
    at: Option<Instant>,
    busy: bool,
}

impl<T> Default for Got<T> {
    fn default() -> Got<T> {
        Got { value: None, load: None, at: None, busy: false }
    }
}

impl<T> Got<T> {
    /// Whether to ask now; it's being asked from then on.
    fn ask(&mut self) -> bool {
        let ask = !self.busy && self.at.is_none_or(|at| at.elapsed() > OLD);
        self.busy |= ask;
        ask
    }

    fn landed(&mut self, got: Result<T, ListLoad>) {
        self.busy = false;
        self.at = Some(Instant::now());
        match got {
            Ok(v) => {
                self.value = Some(v);
                self.load = Some(ListLoad::Loaded);
            }
            Err(why) => self.load = Some(why),
        }
    }
}

/// A list's pages so far, and the cursor to the next.
#[derive(Clone, Default)]
struct Pages {
    cards: Vec<Card>,
    next: Option<String>,
}

struct Kept {
    base: String,
    lists: HashMap<Query, Got<Pages>>,
    pages: HashMap<String, Got<Detail>>,
    publishers: HashMap<String, Got<Vec<Card>>>,
    /// the icons asked for since the launch
    icons: HashSet<String>,
}

pub(crate) struct Market(Mutex<Kept>);

impl Default for Market {
    fn default() -> Market {
        Market(Mutex::new(Kept { base: mk::BASE.into(), lists: HashMap::new(), pages: HashMap::new(), publishers: HashMap::new(), icons: HashSet::new() }))
    }
}

impl Market {
    pub(crate) fn set_base(&self, base: &str) {
        self.0.lock().unwrap().base = base.into();
    }
}

fn failed(why: &str, offline: bool) -> ListLoad {
    ListLoad::Failed { why: why.into(), offline }
}

/// Its bytes (at most `most`), or why not.
fn get(url: &str, accept: &str, most: u64) -> Result<(u16, Vec<u8>), ListLoad> {
    let away = |e: &ureq::Error| match e {
        ureq::Error::Timeout(_) => failed(mk::SLOW, true),
        ureq::Error::HostNotFound | ureq::Error::ConnectionFailed | ureq::Error::Io(_) => failed(mk::UNREACHABLE, true),
        e => failed(&crate::media::words(e), false),
    };
    let request = crate::media::agent().get(url).header("accept", accept);
    let mut got = request.config().timeout_global(Some(WAIT)).build().call().map_err(|e| away(&e))?;
    let mut bytes = vec![];
    got.body_mut().as_reader().take(most + 1).read_to_end(&mut bytes).map_err(|_| failed(mk::UNREACHABLE, true))?;
    if bytes.len() as u64 > most {
        return Err(failed(mk::UNREADABLE, false));
    }
    Ok((got.status().as_u16(), bytes))
}

fn json(url: &str) -> Result<Value, ListLoad> {
    let (status, bytes) = get(url, "application/json", MOST)?;
    let v: Option<Value> = serde_json::from_slice(&bytes).ok();
    match (status, v) {
        (200, Some(v)) => Ok(v),
        (200, None) => Err(failed(mk::UNREADABLE, false)),
        (_, v) => Err(failed(&mk::refusal(status, &v.unwrap_or_default()), false)),
    }
}

/// `ask` on a thread of its own, its answer kept by `keep`; then the screens look again.
fn fetch<T: Send + 'static>(shared: &Arc<Shared>, ask: impl FnOnce() -> Result<T, ListLoad> + Send + 'static, keep: impl Fn(&mut Kept, Result<T, ListLoad>) + Send + Sync + 'static) {
    let keep = Arc::new(keep);
    let (s, k) = (shared.clone(), keep.clone());
    let spawned = std::thread::Builder::new().name("live-market".into()).spawn(move || {
        let got = ask();
        k(&mut s.market.0.lock().unwrap(), got);
        s.changed();
    });
    if let Err(e) = spawned {
        keep(&mut shared.market.0.lock().unwrap(), Err(failed(&e.to_string(), false)));
    }
}

/// A list's first page; `keep`ing as many cards as it showed (the list doesn't shrink under you).
fn first(shared: &Arc<Shared>, base: String, q: &Query, shown: usize) {
    let (q, q2) = (q.clone(), q.clone());
    fetch(
        shared,
        move || {
            let mut all = page(&base, &q, None)?;
            while all.cards.len() < shown
                && let Some(after) = all.next.clone()
            {
                add(&mut all, page(&base, &q, Some(&after))?);
            }
            Ok(all)
        },
        move |k, got| k.lists.entry(q2.clone()).or_default().landed(got),
    );
}

fn page(base: &str, q: &Query, cursor: Option<&str>) -> Result<Pages, ListLoad> {
    let v = json(&mk::list_url(base, q, cursor))?;
    let Some(items) = v.get("items") else { return Err(failed(mk::UNREADABLE, false)) };
    // a cursor that gives itself again is the last page
    let next = v.get("next").and_then(Value::as_str).filter(|n| !n.is_empty() && Some(*n) != cursor).map(str::to_string);
    Ok(Pages { cards: mk::cards(items), next })
}

fn add(all: &mut Pages, page: Pages) {
    let new: Vec<Card> = page.cards.into_iter().filter(|c| !all.cards.iter().any(|a| a.path() == c.path())).collect();
    // a page with nothing new is the last
    all.next = page.next.filter(|_| !new.is_empty());
    all.cards.extend(new);
}

pub(crate) fn list(shared: &Arc<Shared>, q: &Query) -> Answer {
    let mut k = shared.market.0.lock().unwrap();
    if k.lists.len() >= LISTS && !k.lists.contains_key(q) {
        k.lists.retain(|_, l| l.busy);
    }
    let base = k.base.clone();
    let l = k.lists.entry(q.clone()).or_default();
    let ask = l.ask();
    let pages = l.value.clone().unwrap_or_default();
    let load = if l.busy && l.value.is_none() { ListLoad::Loading } else { l.load.clone().unwrap_or(ListLoad::Loading) };
    drop(k);
    if ask {
        first(shared, base, q, pages.cards.len());
    }
    Answer { more: pages.next.is_some(), cards: pages.cards, load }
}

pub(crate) fn more(shared: &Arc<Shared>, q: &Query) {
    let mut k = shared.market.0.lock().unwrap();
    let base = k.base.clone();
    let Some(l) = k.lists.get_mut(q).filter(|l| !l.busy) else { return };
    let Some(after) = l.value.as_ref().and_then(|p| p.next.clone()) else { return };
    l.busy = true;
    drop(k);
    let (q1, q2) = (q.clone(), q.clone());
    fetch(
        shared,
        move || page(&base, &q1, Some(&after)),
        move |k, got| {
            let l = k.lists.entry(q2.clone()).or_default();
            let mut all = l.value.clone().unwrap_or_default();
            l.landed(got.map(|p| {
                add(&mut all, p);
                all
            }));
        },
    );
}

/// Asked again now (Retry).
pub(crate) fn retry(shared: &Arc<Shared>, q: &Query) {
    if let Some(l) = shared.market.0.lock().unwrap().lists.get_mut(q) {
        l.at = None;
    }
    list(shared, q);
    shared.changed();
}

pub(crate) fn detail(shared: &Arc<Shared>, path: &str) -> (Option<Detail>, ListLoad) {
    if !mk::is_path(path) {
        return (None, failed("Not in the marketplace.", false));
    }
    let mut k = shared.market.0.lock().unwrap();
    let url = mk::page_url(&k.base, path);
    let d = k.pages.entry(path.to_string()).or_default();
    let ask = d.ask();
    let got = (d.value.clone(), d.load.clone().unwrap_or(ListLoad::Loading));
    drop(k);
    if ask {
        let path = path.to_string();
        let read = move || Detail::of(&json(&url)?).ok_or_else(|| failed(mk::UNREADABLE, false));
        fetch(shared, read, move |k, got| k.pages.entry(path.clone()).or_default().landed(got));
    }
    got
}

pub(crate) fn publisher(shared: &Arc<Shared>, name: &str) -> Vec<Card> {
    let mut k = shared.market.0.lock().unwrap();
    let url = mk::publisher_url(&k.base, name);
    let p = k.publishers.entry(name.to_string()).or_default();
    let ask = p.ask();
    let got = p.value.clone().unwrap_or_default();
    drop(k);
    if ask {
        let name = name.to_string();
        let read = move || Ok(mk::cards(json(&url)?.get("extensions").unwrap_or(&Value::Null)));
        fetch(shared, read, move |k, got| k.publishers.entry(name.clone()).or_default().landed(got));
    }
    got
}

/// An icon of the index's on this Mac; asked once a launch, when it isn't here or is a day old.
pub(crate) fn icon(shared: &Arc<Shared>, url: &str) -> Option<PathBuf> {
    let name: String = sha2::Sha256::digest(url.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    let path = crate::places::caches().join("market").join(format!("{name}.png"));
    let since = std::fs::metadata(&path).ok().and_then(|m| m.modified().ok());
    let new = since.is_some_and(|t| SystemTime::now().duration_since(t).is_ok_and(|d| d < ICON_OLD));
    if !new {
        let mut k = shared.market.0.lock().unwrap();
        if mk::is_icon(&k.base, url) && k.icons.insert(url.to_string()) {
            drop(k);
            let (url, to) = (url.to_string(), path.clone());
            fetch(shared, move || keep_icon(&url, &to), |_, _| {});
        }
    }
    since.map(|_| path)
}

/// Written aside and moved in, so a half icon never shows. One that isn't a picture isn't kept.
fn keep_icon(url: &str, to: &std::path::Path) -> Result<(), ListLoad> {
    let (status, bytes) = get(url, "image/png", MOST_ICON)?;
    if status != 200 || !bytes.starts_with(b"\x89PNG") {
        return Err(failed(mk::UNREADABLE, false));
    }
    let part = to.with_extension("part");
    let written = std::fs::create_dir_all(to.parent().unwrap_or(to)).and_then(|_| std::fs::write(&part, &bytes)).and_then(|_| std::fs::rename(&part, to));
    written.map_err(|e| failed(&e.to_string(), false))
}

/// Install: the repo into the workspace's catalogue (CreateExtension), then onto the machines (InstallExtension), one
/// after the other on the writer. Core wanting the publisher's warning confirmed says so on its line.
pub(crate) fn install(shared: &Arc<Shared>, client: &Client, card: &Card, machines: Option<Vec<String>>, allow: bool) {
    let made = Changing { change: Change::Add(machines.clone()), since: next_board::unix_now(), taken: false, refused: None };
    let id = card.id.clone();
    shared.state.lock().unwrap().approvals.changing.insert(id.clone(), made.clone());
    let (add, put) = (mk::add_request(card, allow), change_request(&id, &machines));
    let (i1, m1, s2) = (id.clone(), made.clone(), shared.clone());
    send_work(shared, client, Work::Run {
        run: Box::new(move |shared, client| {
            match crate::call_as::<Value>(client, "CreateExtension", add) {
                Ok(_) => {}
                Err(pointman_client::Error::Status { code, .. }) if code == "unverified_publisher" => return Err(mk::UNVERIFIED.into()),
                Err(e) => return Err(e.to_string()),
            }
            shared.want(crate::Want::Extensions);
            crate::call_as::<Value>(client, "InstallExtension", put).map_err(|e| e.to_string())
        }),
        back: Box::new(move |st, e| {
            settle(st, &i1, &m1, |c| c.refused = Some(words(e)));
            Some(format!("{}: {}", mk::INSTALL_REFUSED, words(e)))
        }),
        took: Box::new(move |st, _| {
            settle(st, &id, &made, |c| c.taken = true);
            s2.want(crate::Want::Extensions);
        }),
    });
    shared.changed();
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU16, Ordering};

    use next_board::Board;
    use serde_json::json;

    use super::*;
    use crate::LiveBoard;

    fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(30);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// A stand-in that's core and the index: the index's lists answer `status`, CreateExtension wants the warning confirmed.
    fn board() -> (LiveBoard, Arc<Mutex<Vec<(String, String, Value)>>>, Arc<AtomicU16>) {
        let asked: Arc<Mutex<Vec<(String, String, Value)>>> = Arc::default();
        let status = Arc::new(AtomicU16::new(200));
        let (seen, st) = (asked.clone(), status.clone());
        let (url, _) = next_device::stand_in::core(move |method, path, body| {
            let (p, query) = path.split_once('?').unwrap_or((path, ""));
            let card = |id: &str| json!({"id": id, "publisher": "acme", "name": id, "tier": "community", "icon": null});
            if p.contains("/marketplace/") || p.ends_with("/extensions") || p.ends_with(":install") {
                seen.lock().unwrap().push((method.into(), path.into(), body.clone()));
            }
            match (method, p) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/marketplace/extensions") if st.load(Ordering::SeqCst) != 200 => {
                    (st.load(Ordering::SeqCst), json!({"error": {"code": "busy", "message": "resting"}}))
                }
                ("GET", "/v1/marketplace/extensions") if query.contains("cursor=two") => (200, json!({"items": [card("kite"), card("lantern")], "next": null})),
                ("GET", "/v1/marketplace/extensions") => (200, json!({"items": [card("lantern"), {"id": "../x"}], "next": "two"})),
                ("GET", "/v1/marketplace/extensions/acme/lantern") => {
                    (200, json!({"id": "lantern", "publisher": "acme", "manifest": {"permissions": {"network": true, "read": null}}}))
                }
                ("GET", "/v1/marketplace/extensions/acme/gone") => (404, json!({"error": {"code": "not_found", "message": "no acme/gone"}})),
                ("GET", "/v1/marketplace/publishers/acme") => (200, json!({"publisher": "acme", "extensions": [card("lantern")]})),
                ("POST", "/v1/workspaces/ws_1/extensions") if body["allowUnverified"] != json!(true) => {
                    (409, json!({"error": {"code": "unverified_publisher", "message": "unverified"}}))
                }
                _ => (200, json!({})),
            }
        });
        (LiveBoard::open(&url, "tok").with_market(&url), asked, status)
    }

    #[test]
    fn the_list_comes_a_page_at_a_time_and_stays_when_the_index_wont_answer() {
        let (mut b, asked, status) = board();
        let q = Query { words: "a b".into(), kind: None };
        let ids = |b: &LiveBoard| b.market(&q).cards.iter().map(|c| c.id.clone()).collect::<Vec<_>>();
        assert_eq!((b.market(&q).load, b.market(&q).cards.len()), (ListLoad::Loading, 0));
        wait_for("the first page", || b.market(&q).load == ListLoad::Loaded);
        assert_eq!((ids(&b), b.market(&q).more), (vec!["lantern".to_string()], true));
        b.market_more(&q);
        wait_for("the next", || ids(&b).len() == 2);
        assert_eq!((ids(&b), b.market(&q).more), (vec!["lantern".to_string(), "kite".into()], false), "one that came twice is there once");
        let lists: Vec<String> = asked.lock().unwrap().iter().filter(|a| a.1.contains("/marketplace/")).map(|a| a.1.clone()).collect();
        assert_eq!(lists, ["/v1/marketplace/extensions?q=a%20b", "/v1/marketplace/extensions?q=a%20b&cursor=two"], "each asked once");
        status.store(503, Ordering::SeqCst);
        b.market_retry(&q);
        wait_for("the refusal", || b.market(&q).load != ListLoad::Loaded);
        assert_eq!(b.market(&q).load, ListLoad::Failed { why: "resting".into(), offline: false });
        assert_eq!(ids(&b).len(), 2, "what was there stays");
        status.store(200, Ordering::SeqCst);
        b.market_retry(&q);
        wait_for("again", || b.market(&q).load == ListLoad::Loaded);
        assert_eq!(ids(&b).len(), 2, "as many as it showed");
    }

    #[test]
    fn a_page_a_publisher_and_an_index_thats_away() {
        let (b, _, _) = board();
        wait_for("the page", || b.market_page("acme/lantern").0.is_some());
        assert!(b.market_page("acme/lantern").0.unwrap().manifest.permissions.network);
        wait_for("none", || matches!(b.market_page("acme/gone").1, ListLoad::Failed { .. }));
        assert_eq!(b.market_page("acme/gone").1, ListLoad::Failed { why: "no acme/gone".into(), offline: false });
        assert!(matches!(b.market_page("../me").1, ListLoad::Failed { .. }), "not an address: not asked");
        wait_for("its publisher's", || b.market_of("acme").len() == 1);
        assert_eq!(b.market_icon("https://elsewhere.example/v1/marketplace/icons/acme/lantern.png"), None);
        let away = LiveBoard::open("http://127.0.0.1:9", "tok").with_market("http://127.0.0.1:9");
        wait_for("away", || away.market(&Query::default()).load == ListLoad::Failed { why: mk::UNREACHABLE.into(), offline: true });
    }

    #[test]
    fn install_adds_the_repo_then_the_machines_and_says_when_the_warning_is_wanted() {
        let (mut b, asked, _) = board();
        wait_for("the workspace", || b.extensions_load() == ListLoad::Loaded);
        let card = mk::cards(&json!([{"id": "lantern", "publisher": "acme"}])).remove(0);
        b.install_from_market(&card, Some(vec!["nixos".into()]), false).unwrap();
        wait_for("the refusal", || b.extension_change("lantern").is_some_and(|c| c.refused.is_some()));
        assert_eq!(b.extension_change("lantern").unwrap().refused.as_deref(), Some(mk::UNVERIFIED));
        let posts = || asked.lock().unwrap().iter().filter(|a| a.0 == "POST").cloned().collect::<Vec<_>>();
        assert_eq!(posts().len(), 1, "nothing installed");
        b.install_from_market(&card, Some(vec!["nixos".into()]), true).unwrap();
        wait_for("taken", || b.extension_change("lantern").is_some_and(|c| c.taken));
        let sent = posts();
        assert_eq!((sent[1].1.as_str(), sent[1].2["repo"].as_str()), ("/v1/workspaces/ws_1/extensions", Some("acme/pointman-lantern")));
        assert_eq!((sent[2].1.as_str(), sent[2].2["nodes"].clone()), ("/v1/workspaces/ws_1/extensions/lantern:install", json!([{"name": "nixos"}])));
    }
}
