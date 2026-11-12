//! Your settings' writes on core (VEL-46), as the Swift app sends them (ios/MessageBoard/Support/AppConfig.swift's
//! `setConfig`, API.swift's `saveConfig`): `UpdateConfig {version, values, on}` with the version GetConfig read, each key
//! on the layer its value comes from (AppConfig.layer, from GetConfig's `sources`; this Mac's own `app.mac.updates` on
//! its own), one call per layer, every device's first. Shown here at once, then sent on the writer (writes.rs) in its
//! turn. A 409 (another device of yours saved first) reads your settings again (GetConfig: core's 409 names who saved
//! only by id, so Swift reads them whole too), shows this change on top of theirs and sends it again at their version,
//! up to 3 times, else "Another device kept saving first: try again". One core turns down is put back, key by key,
//! unless that key's been changed again since, and its line ("Couldn't save that: …") waits in `take_refused`.

use std::collections::HashMap;
use std::sync::Arc;

use crate::locks::Mutex;

use next_board::config_writes::{NO_DEVICE, OWN_LAYER, Shown, by_layer, layer, refused_line};
use next_board::CONFIG_CONFLICT;
use pointman_client::Client;
use serde_json::{Map, Value, json};

use crate::writes::{Work, send_work, words};
use crate::{Shared, State, call};

/// Your settings as core last said them (GetConfig, UpdateConfig): what a change goes on top of.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Config {
    /// 0: none set yet
    pub(crate) version: i64,
    /// the keys set for this device, in any of its files
    pub(crate) values: Map<String, Value>,
    /// the file each key comes from: app.toml, app.mobile.toml, app.mac-m4.toml
    pub(crate) from: HashMap<String, String>,
    /// this device's name, as in pane addresses and app.<device>.toml (None: core didn't say)
    pub(crate) device: Option<String>,
}

impl Config {
    /// From GetConfig's or UpdateConfig's answer (`config`), read as JSON: a value is whatever app.toml's setting takes.
    pub(crate) fn of(got: &Value) -> Config {
        let c = got.get("config").unwrap_or(&Value::Null);
        let device = c.get("device").and_then(|d| d.get("name").or_else(|| d.get("id"))).and_then(Value::as_str);
        Config {
            version: c.get("version").and_then(Value::as_i64).unwrap_or(0),
            values: c.get("values").and_then(Value::as_object).cloned().unwrap_or_default(),
            from: c
                .get("sources")
                .and_then(Value::as_object)
                .map(|m| m.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect())
                .unwrap_or_default(),
            device: device.filter(|d| !d.is_empty()).map(str::to_string),
        }
    }
}

/// The readers' values (`links_open`…) from the settings as they are here now.
fn retype(st: &mut State) {
    let shown = Shown::of(&st.config.as_ref().map(|c| c.values.clone()).unwrap_or_default());
    st.links_open = shown.links_open;
    st.today_sections = Some(shown.today_sections);
    st.terminal_config = shown.terminal_config;
    st.look_config = shown.look_config;
    st.mac_updates = Some(shown.mac_updates);
    st.your_keys = shown.keys;
}

/// Core's settings, unless this device already has a newer version (Swift's `adoptConfig`).
pub(crate) fn adopt(st: &mut State, c: Config) {
    if st.config.as_ref().is_none_or(|now| c.version >= now.version) {
        st.config = Some(c);
        retype(st);
    }
}

/// `values` as they show here: null takes a key off (and its file with it), anything else is set on the layer it's on.
fn show(st: &mut State, values: &[(String, Value)]) {
    let c = st.config.get_or_insert_with(Config::default);
    for (k, v) in values {
        if v.is_null() {
            c.values.remove(k);
            c.from.remove(k);
        } else {
            c.values.insert(k.clone(), v.clone());
        }
    }
    retype(st);
}

/// One key's value here (None: not set).
fn now_of(st: &State, key: &str) -> Option<Value> {
    st.config.as_ref().and_then(|c| c.values.get(key).cloned())
}

/// A 409 of core's: another device of yours saved since the version sent.
fn conflict(e: &str) -> bool {
    e.starts_with("core: 409")
}

/// What a write keeps between its calls and its refusal: each key as it was (theirs, after a 409), and the keys a
/// layer core took already (they stay taken).
#[derive(Default)]
struct Pending {
    was: Vec<(String, Option<Value>)>,
    taken: Vec<String>,
}

/// Some settings changed: here at once, then UpdateConfig on the writer.
pub(crate) fn set_config(shared: &Arc<Shared>, client: &Client, values: Vec<(String, Value)>) -> Result<(), String> {
    let pending = {
        let mut st = shared.state.lock().unwrap();
        let device = st.config.as_ref().and_then(|c| c.device.clone());
        if device.is_none() && values.iter().any(|(k, _)| OWN_LAYER.contains(&k.as_str())) {
            // it would go to every device
            return Err(NO_DEVICE.into());
        }
        if values.is_empty() {
            return Ok(());
        }
        let was = values.iter().map(|(k, _)| (k.clone(), now_of(&st, k))).collect();
        show(&mut st, &values);
        Arc::new(Mutex::new(Pending { was, taken: vec![] }))
    };
    shared.changed();
    let made: Vec<(String, Option<Value>)> = values.iter().map(|(k, v)| (k.clone(), (!v.is_null()).then(|| v.clone()))).collect();
    let made2 = made.clone();
    let keys: Vec<String> = values.iter().map(|(k, _)| k.clone()).collect();
    let p1 = pending.clone();
    send_work(shared, client, Work::Run {
        run: Box::new(move |s, c| save(s, c, &values, &p1)),
        back: Box::new(move |st, e| {
            let p = pending.lock().unwrap();
            let mut any = false;
            for (k, made) in &made {
                if p.taken.contains(k) || now_of(st, k) != *made {
                    continue;
                }
                let was = p.was.iter().find(|(w, _)| w == k).and_then(|(_, v)| v.clone());
                let c = st.config.get_or_insert_with(Config::default);
                match was {
                    Some(v) => c.values.insert(k.clone(), v),
                    None => c.values.remove(k),
                };
                any = true;
            }
            if !any {
                return None;
            }
            retype(st);
            let why = if e == CONFIG_CONFLICT { e.to_string() } else { words(e) };
            Some(format!("{}: {why}", refused_line(&keys)))
        }),
        // core's answer: its version, and its copy of each key, unless that key's been changed here since
        took: Box::new(move |st, v| {
            let core = Config::of(&v);
            if core == Config::default() {
                return;
            }
            let c = st.config.get_or_insert_with(Config::default);
            c.version = c.version.max(core.version);
            if c.device.is_none() {
                c.device = core.device.clone();
            }
            for (k, made) in &made2 {
                if c.values.get(k) != made.as_ref() {
                    continue;
                }
                match core.values.get(k) {
                    Some(v) => c.values.insert(k.clone(), v.clone()),
                    None => c.values.remove(k),
                };
                match core.from.get(k) {
                    Some(f) => c.from.insert(k.clone(), f.clone()),
                    None => c.from.remove(k),
                };
            }
            retype(st);
        }),
    });
    Ok(())
}

/// The calls, on the writer: a call per layer, each at the version the last left; a 409 reads theirs and goes again
/// on top, up to 3 times.
fn save(shared: &Shared, client: &Client, values: &[(String, Value)], pending: &Mutex<Pending>) -> Result<Value, String> {
    for _ in 0..3 {
        let base = shared.state.lock().unwrap().config.clone().unwrap_or_default();
        let layers = by_layer(values.iter().map(|(k, _)| k.as_str()), |k| layer(k, &base.from, base.device.as_deref()));
        let mut version = base.version;
        let mut saved = None;
        let mut again = false;
        for (on, keys) in layers {
            let sent: Map<String, Value> = values.iter().filter(|(k, _)| keys.contains(k)).map(|(k, v)| (k.clone(), v.clone())).collect();
            let mut req = json!({"version": version, "values": sent});
            if let Some(on) = on {
                req["on"] = json!(on);
            }
            match call::<Value>(client, "UpdateConfig", req) {
                Ok(v) => {
                    version = Config::of(&v).version.max(version);
                    pending.lock().unwrap().taken.extend(keys);
                    saved = Some(v);
                }
                Err(e) if conflict(&e) => {
                    // theirs, whole; this change shown on top of it, and what it's put back to if it never lands
                    let got: Value = call(client, "GetConfig", json!({}))?;
                    let theirs = Config::of(&got);
                    let mut st = shared.state.lock().unwrap();
                    let mut p = pending.lock().unwrap();
                    for (k, was) in p.was.iter_mut() {
                        *was = theirs.values.get(k).cloned();
                    }
                    drop(p);
                    adopt(&mut st, theirs);
                    show(&mut st, values);
                    drop(st);
                    shared.changed();
                    again = true;
                    break;
                }
                Err(e) => return Err(e),
            }
        }
        if !again {
            return Ok(saved.unwrap_or(Value::Null));
        }
    }
    Err(CONFIG_CONFLICT.into())
}

/// Your settings as this device has them (GetConfig): where web links open, Today's sections, your terminal panes'
/// settings, this Mac's checks for updates and your keys, with the version a change goes at and where each comes from.
/// `config.updated` (another device of yours saved) reads them again.
pub(crate) fn config_of(shared: &Shared, client: &Client) -> Result<(), String> {
    let got: Value = call(client, "GetConfig", json!({}))?;
    adopt(&mut shared.state.lock().unwrap(), Config::of(&got));
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use next_board::{Board, LinksOpen, OnExit};
    use serde_json::{Value, json};

    use crate::LiveBoard;

    fn until(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    /// Core's settings as a stand-in keeps them: its version, values and each one's file.
    struct Kept {
        version: i64,
        values: serde_json::Map<String, Value>,
        sources: serde_json::Map<String, Value>,
    }

    impl Kept {
        fn answer(&self, device: bool) -> Value {
            let mut c = json!({"version": self.version, "values": self.values, "sources": self.sources});
            if device {
                c["device"] = json!({"id": "device_7", "name": "mac-m4"});
            }
            json!({"config": c})
        }
    }

    /// A stand-in core with your settings at version 3 (`app.links.open` from app.mobile.toml), taking an UpdateConfig
    /// at its version a moment later (to see the change shown before core's answer): `conflicts` more 409s first, each
    /// as if another device had saved (version up, opacity theirs), and a theme of "nope" turned down.
    fn core(conflicts: usize, device: bool) -> (String, next_device::stand_in::Seen, std::sync::Arc<Mutex<Kept>>) {
        let kept = std::sync::Arc::new(Mutex::new(Kept {
            version: 3,
            values: json!({"app.links.open": "pane", "app.panes.terminal.opacity": 0.8}).as_object().unwrap().clone(),
            sources: json!({"app.links.open": "app.mobile.toml", "app.panes.terminal.opacity": "app.toml"}).as_object().unwrap().clone(),
        }));
        let k = kept.clone();
        let left = AtomicUsize::new(conflicts);
        let (url, seen) = next_device::stand_in::core(move |method, path, body| {
            match (method, path.split('?').next().unwrap()) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/me/config") => (200, k.lock().unwrap().answer(device)),
                ("PATCH", "/v1/me/config") => {
                    std::thread::sleep(Duration::from_millis(150));
                    let mut kept = k.lock().unwrap();
                    if left.load(Ordering::SeqCst) > 0 {
                        left.fetch_sub(1, Ordering::SeqCst);
                        kept.version += 1;
                        kept.values.insert("app.panes.terminal.opacity".into(), json!(0.3));
                        return (409, json!({"error": {"code": "aborted", "message": "your settings changed since version 3"}}));
                    }
                    if body["version"].as_i64() != Some(kept.version) {
                        return (409, json!({"error": {"code": "aborted", "message": "stale"}}));
                    }
                    if body.pointer("/values/app.panes.terminal.theme") == Some(&json!("nope")) {
                        return (422, json!({"error": {"code": "invalid_request", "message": "app.panes.terminal.theme isn't a theme"}}));
                    }
                    for (key, v) in body["values"].as_object().unwrap() {
                        if v.is_null() {
                            kept.values.remove(key);
                            kept.sources.remove(key);
                        } else {
                            kept.values.insert(key.clone(), v.clone());
                            let file = body["on"].as_str().map(|on| format!("app.{on}.toml")).unwrap_or("app.toml".into());
                            kept.sources.entry(key.clone()).or_insert(json!(file));
                        }
                    }
                    kept.version += 1;
                    (200, kept.answer(device))
                }
                _ => (200, json!({})),
            }
        });
        (url, seen, kept)
    }

    fn sent(seen: &next_device::stand_in::Seen) -> Vec<Value> {
        seen.lock().unwrap().iter().filter(|(m, _, _)| m == "PATCH").map(|(_, _, b)| b.clone()).collect()
    }

    fn gets(seen: &next_device::stand_in::Seen) -> usize {
        seen.lock().unwrap().iter().filter(|(m, p, _)| m == "GET" && p.split('?').next() == Some("/v1/me/config")).count()
    }

    fn board(conflicts: usize, device: bool) -> (LiveBoard, next_device::stand_in::Seen, std::sync::Arc<Mutex<Kept>>) {
        let (url, seen, kept) = core(conflicts, device);
        let b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded());
        (b, seen, kept)
    }

    fn set(b: &mut LiveBoard, k: &str, v: Value) -> Result<(), String> {
        b.set_config(vec![(k.to_string(), v)])
    }

    #[test]
    fn a_change_shows_at_once_then_goes_with_the_version_read_on_its_values_layer() {
        let (mut b, seen, kept) = board(0, true);
        set(&mut b, "app.panes.terminal.on_exit", json!("retry")).unwrap();
        assert_eq!(b.terminal_config().on_exit, OnExit::Retry, "at once");
        until("UpdateConfig", || sent(&seen).len() == 1);
        assert_eq!(sent(&seen)[0], json!({"version": 3, "values": {"app.panes.terminal.on_exit": "retry"}}), "every device's: no `on`");
        // the next goes at the version core's answer brought; app.links.open on the file its value comes from
        until("core's answer", || b.shared.state.lock().unwrap().config.as_ref().unwrap().version == 4);
        set(&mut b, "app.links.open", json!("browser")).unwrap();
        assert_eq!(b.links_open(), LinksOpen::Browser);
        until("the second", || sent(&seen).len() == 2);
        assert_eq!(sent(&seen)[1], json!({"version": 4, "values": {"app.links.open": "browser"}, "on": "mobile"}));
        // this Mac's own on its own layer; null takes one off
        set(&mut b, "app.mac.updates", json!(false)).unwrap();
        set(&mut b, "app.panes.terminal.opacity", Value::Null).unwrap();
        assert!(!b.mac_updates());
        assert_eq!(b.terminal_config().opacity, 1., "its default at once");
        until("both", || sent(&seen).len() == 4);
        let s = sent(&seen);
        assert_eq!((s[2]["on"].clone(), s[2]["values"].clone()), (json!("mac-m4"), json!({"app.mac.updates": false})));
        assert_eq!(s[3]["values"], json!({"app.panes.terminal.opacity": null}), "null as itself");
        until("core took them", || kept.lock().unwrap().version == 7);
        assert!(!kept.lock().unwrap().values.contains_key("app.panes.terminal.opacity"));
        std::thread::sleep(Duration::from_millis(200));
        assert!(b.take_refused().is_empty());
        assert_eq!((b.links_open(), b.mac_updates(), b.terminal_config().opacity), (LinksOpen::Browser, false, 1.));
    }

    #[test]
    fn a_409_reads_theirs_and_sends_again_on_top() {
        let (mut b, seen, _) = board(1, true);
        set(&mut b, "app.panes.terminal.theme", json!("amber")).unwrap();
        until("sent again", || sent(&seen).len() == 2);
        let s = sent(&seen);
        assert_eq!(s[0]["version"], json!(3));
        assert_eq!(s[1], json!({"version": 4, "values": {"app.panes.terminal.theme": "amber"}}), "theirs' version, the same change");
        assert_eq!(gets(&seen), 2, "the first load's, then theirs read again whole");
        until("core's answer", || b.shared.state.lock().unwrap().config.as_ref().unwrap().version == 5);
        assert_eq!(b.terminal_config().theme, "amber", "this change");
        assert_eq!(b.terminal_config().opacity, 0.3, "on top of theirs");
        assert!(b.take_refused().is_empty());
    }

    #[test]
    fn three_409s_in_a_row_put_it_back_and_say_so() {
        let (mut b, seen, _) = board(3, true);
        set(&mut b, "app.links.open", json!("browser")).unwrap();
        until("put back", || sent(&seen).len() == 3 && b.links_open() == LinksOpen::Pane);
        assert_eq!(sent(&seen).iter().map(|s| s["version"].as_i64().unwrap()).collect::<Vec<_>>(), [3, 4, 5]);
        until("the line", || !b.shared.state.lock().unwrap().refused.is_empty());
        assert_eq!(b.take_refused(), ["Couldn't save that: Another device kept saving first: try again"]);
        assert_eq!(b.terminal_config().opacity, 0.3, "theirs kept");
    }

    #[test]
    fn a_change_core_turns_down_goes_back_unless_changed_since() {
        let (mut b, seen, _) = board(0, true);
        set(&mut b, "app.panes.terminal.theme", json!("nope")).unwrap();
        assert_eq!(b.terminal_config().theme, "nope", "shown at once");
        until("put back", || b.terminal_config().theme == "auto");
        assert_eq!(b.take_refused(), ["Couldn't save that: app.panes.terminal.theme isn't a theme"]);
        // changed again before core's answer: the later stands, nothing said
        set(&mut b, "app.panes.terminal.theme", json!("nope")).unwrap();
        set(&mut b, "app.panes.terminal.theme", json!("amber")).unwrap();
        until("both answers", || sent(&seen).len() == 3);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(b.terminal_config().theme, "amber");
        assert!(b.take_refused().is_empty(), "nothing put back, so nothing said");
    }

    #[test]
    fn your_keys_come_from_core_and_again_when_another_device_changes_them() {
        let (url, seen, kept) = core(0, true);
        kept.lock().unwrap().values.insert("app.keys.go.inbox".into(), json!(["opt+cmd+9"]));
        let mut b = LiveBoard::open(&url, "tok");
        until("your keys", || b.your_keys().get("app.keys.go.inbox") == Some(&vec!["opt+cmd+9".to_string()]));
        // the Swift app's Settings changes it: core says config.updated, and it's read again
        {
            let mut k = kept.lock().unwrap();
            k.values.insert("app.keys.go.inbox".into(), json!(["ctrl+cmd+i"]));
            k.values.insert("app.keys.go.search".into(), json!([]));
            k.version += 1;
        }
        b.shared.want(crate::Want::Config);
        until("theirs", || b.your_keys().get("app.keys.go.inbox") == Some(&vec!["ctrl+cmd+i".to_string()]));
        assert_eq!(b.your_keys()["app.keys.go.search"], Vec::<String>::new(), "[]: none");
        // one changed here: shown at once, then sent to every device's, as Swift's setKeys
        set(&mut b, "app.keys.go.inbox", Value::Null).unwrap();
        assert!(!b.your_keys().contains_key("app.keys.go.inbox"), "its own keys again, at once");
        until("UpdateConfig", || sent(&seen).len() == 1);
        assert_eq!(sent(&seen)[0], json!({"version": 4, "values": {"app.keys.go.inbox": null}}));
        until("core took it", || !kept.lock().unwrap().values.contains_key("app.keys.go.inbox"));
    }

    /// VEL-108: the keys this Mac kept from core are yours from the start, with core unreachable too; once core says,
    /// its own replace them, and keys kept after that change nothing.
    #[test]
    fn keys_this_mac_kept_are_yours_until_core_says_offline_too() {
        let here = || std::collections::HashMap::from([("app.keys.panels.focus_left".to_string(), vec!["opt+h".to_string()])]);
        // nobody at core's address: they stay
        let mut b = LiveBoard::open("http://127.0.0.1:9", "tok");
        b.start_with_keys(here());
        assert_eq!(b.your_keys(), here(), "at once");
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!((b.your_keys(), b.config_load()), (here(), next_board::ListLoad::Loading), "while core can't be reached");
        // core says: its keys, not this Mac's (an action it has none for has its own)
        let (url, _, kept) = core(0, true);
        kept.lock().unwrap().values.insert("app.keys.go.inbox".into(), json!(["opt+cmd+9"]));
        let mut b = LiveBoard::open(&url, "tok");
        b.start_with_keys(here());
        until("core's keys", || b.your_keys().contains_key("app.keys.go.inbox"));
        assert!(!b.your_keys().contains_key("app.keys.panels.focus_left"), "{:?}", b.your_keys());
        b.start_with_keys(here());
        assert!(!b.your_keys().contains_key("app.keys.panels.focus_left"), "kept after core said: nothing changes");
    }

    #[test]
    fn this_macs_own_needs_its_name_from_core() {
        let (mut b, seen, _) = board(0, false);
        assert_eq!(set(&mut b, "app.mac.updates", json!(false)), Err(next_board::config_writes::NO_DEVICE.into()));
        assert!(b.mac_updates(), "nothing changed");
        set(&mut b, "app.links.open", json!("browser")).unwrap();
        until("the other", || sent(&seen).len() == 1);
        assert!(sent(&seen).iter().all(|s| s["values"].get("app.mac.updates").is_none()), "never to every device");
        // nothing loaded yet: the change goes at version 0, as Swift's
        let (url, _, _) = core(0, true);
        let mut fresh = LiveBoard::open(&url, "tok");
        assert_eq!(set(&mut fresh, "app.mac.updates", json!(false)), Err(next_board::config_writes::NO_DEVICE.into()), "no name before core says");
    }
}
