//! A person's own themes and the node (MB-382, docs/dev/themes.md § Sync): the node writes
//! ~/.config/pointman/themes/ from core when it connects and when core says they changed (a `themes`
//! frame), and sends what's added, saved or taken out there. HOME and XDG_CONFIG_HOME are a scratch folder,
//! never anyone's real themes.

// Unix only for now: these drive the node through its Unix socket, signals and sh stand-ins (MB-359).
#![cfg(unix)]

mod mock;

use std::path::Path;
use std::time::{Duration, Instant};

use mock::{Mock, Node, Opts, Scratch, TOKEN};
use serde_json::{json, Value};

const MINE: &str = include_str!("../../tests/fixtures/themes/mine.toml");

fn theme(id: &str, name: &str) -> String {
    MINE.replace("id = \"mine\"", &format!("id = \"{id}\"")).replace("name = \"Mine\"", &format!("name = \"{name}\""))
}

fn until(what: &str, secs: f64, mut check: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs_f64(secs);
    while Instant::now() < end {
        if check() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("timed out waiting for {what}");
}

fn read(f: &Path) -> String {
    std::fs::read_to_string(f).unwrap_or_default()
}

fn core_version(themes: &std::sync::Mutex<Value>) -> i64 {
    themes.lock().unwrap()["version"].as_i64().unwrap()
}

fn core_has(themes: &std::sync::Mutex<Value>, id: &str) -> Option<String> {
    let c = themes.lock().unwrap();
    c["themes"].as_array()?.iter().find(|t| t["id"] == json!(id)).and_then(|t| t["toml"].as_str()).map(str::to_string)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_themes_folder_follows_core_and_sends_what_is_saved() {
    let dir = Scratch::new("themes");
    let home = dir.path("home");
    let xdg = home.join(".config");
    std::fs::create_dir_all(&xdg).unwrap();
    let opts = Opts::default();
    let (a1, a2, a3, b1, c1) =
        (theme("aa", "A"), theme("aa", "A two"), theme("aa", "A three"), theme("bb", "B"), theme("cc", "C"));
    *opts.themes.lock().unwrap() = json!({"person": "james", "version": 1, "themes": [{"id": "aa", "toml": a1, "updated_at": "2026-10-09T00:00:00Z"}]});
    let themes = opts.themes.clone();
    let mut core = Mock::start(opts).await;
    let _node = Node::start_with_env(
        &dir,
        &core.url(),
        TOKEN,
        &["--kinds", "node_ping", "--machine", "testbox"],
        &[("HOME", home.as_path()), ("XDG_CONFIG_HOME", xdg.as_path())],
    );
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let folder = xdg.join("pointman/themes");

    // connected: core's are written to the folder, and remembered as agreed
    until("aa.toml", 10.0, || read(&folder.join("aa.toml")) == a1);
    // the base, kept for this person and folder (one folder of them)
    let bases: Vec<_> = std::fs::read_dir(dir.path("themes.synced")).unwrap().flatten().map(|e| e.path()).collect();
    assert_eq!(bases.len(), 1, "{bases:?}");
    assert_eq!(read(&bases[0].join("aa.toml")), a1);

    // changed on another device: core says so, and the folder follows
    *themes.lock().unwrap() = json!({"person": "james", "version": 2, "themes": [
        {"id": "aa", "toml": a2, "updated_at": "2026-10-09T00:00:00Z"},
        {"id": "bb", "toml": b1, "updated_at": "2026-10-09T00:00:00Z"}]});
    ctl.send(mock::Ctl::Send(json!({"t": "themes", "version": 2}))).unwrap();
    until("core's change in the folder", 10.0, || {
        read(&folder.join("aa.toml")) == a2 && read(&folder.join("bb.toml")) == b1
    });

    // added, saved and taken out here: each goes to core
    std::fs::write(folder.join("cc.toml"), &c1).unwrap();
    until("cc in core", 10.0, || core_has(&themes, "cc").as_deref() == Some(c1.as_str()));
    std::fs::write(folder.join("aa.toml"), &a3).unwrap();
    until("aa's edit in core", 10.0, || core_has(&themes, "aa").as_deref() == Some(a3.as_str()));
    std::fs::remove_file(folder.join("bb.toml")).unwrap();
    until("bb gone from core", 10.0, || core_has(&themes, "bb").is_none());
    assert_eq!(core_has(&themes, "cc").as_deref(), Some(c1.as_str()), "the others stay");

    // deleted on another device: taken out of the folder
    {
        let mut t = themes.lock().unwrap();
        let n = t["version"].as_i64().unwrap() + 1;
        let list: Vec<Value> =
            t["themes"].as_array().unwrap().iter().filter(|x| x["id"] != json!("cc")).cloned().collect();
        *t = json!({"person": "james", "version": n, "themes": list});
    }
    ctl.send(mock::Ctl::Send(json!({"t": "themes", "version": 0}))).unwrap();
    until("cc taken out", 10.0, || !folder.join("cc.toml").exists());

    // a file that isn't a theme (here, or by core's check) stays as it is, and isn't sent again and again
    std::fs::write(folder.join("My Theme.toml"), "anything").unwrap();
    let broken = a3.replace("scheme = \"dark\"", "scheme = \"dim\"");
    std::fs::write(folder.join("aa.toml"), &broken).unwrap();
    let refused = theme("ee", "E") + "\n# not a theme\n";
    std::fs::write(folder.join("ee.toml"), &refused).unwrap();
    until("ee sent", 10.0, || core.history.lock().unwrap().iter().any(|f| f["path"] == "/v1/node/themes/ee"));
    // another sync (core changed something else) doesn't send either again
    themes.lock().unwrap()["version"] = json!(core_version(&themes) + 1);
    ctl.send(mock::Ctl::Send(json!({"t": "themes", "version": 0}))).unwrap();
    tokio::time::sleep(Duration::from_secs(5)).await;
    let sent: Vec<String> = core
        .history
        .lock()
        .unwrap()
        .iter()
        .filter(|f| f["method"] != "GET" && f["path"].as_str().is_some_and(|p| p.starts_with("/v1/node/themes/")))
        .map(|f| format!("{} {}", f["method"].as_str().unwrap(), f["path"].as_str().unwrap()))
        .collect();
    assert_eq!(
        sent,
        ["PUT /v1/node/themes/cc", "PUT /v1/node/themes/aa", "DELETE /v1/node/themes/bb", "PUT /v1/node/themes/ee"],
        "aa's mistake never sent, ee sent once"
    );
    assert_eq!(read(&folder.join("aa.toml")), broken, "kept as saved");
    assert_eq!(read(&folder.join("ee.toml")), refused, "kept as saved");
    assert_eq!(core_has(&themes, "aa").as_deref(), Some(a3.as_str()));
    assert!(core_has(&themes, "ee").is_none());
    assert_eq!(read(&folder.join("My Theme.toml")), "anything", "not a theme's name: left be");

    // fixed: sent
    std::fs::write(folder.join("aa.toml"), &a1).unwrap();
    until("the fix in core", 10.0, || core_has(&themes, "aa").as_deref() == Some(a1.as_str()));
}

/// A file saved while a sync runs is left for the next sync, never overwritten, and that sync happens:
/// the save isn't taken as seen because the sync wrote the folder after it.
#[tokio::test(flavor = "multi_thread")]
async fn a_save_during_a_sync_goes_in_the_next() {
    let dir = Scratch::new("themes-during");
    let home = dir.path("home");
    let xdg = home.join(".config");
    std::fs::create_dir_all(&xdg).unwrap();
    let opts = Opts { themes_delay: Duration::from_millis(1500), ..Opts::default() };
    let (a1, a2, b1) = (theme("aa", "A"), theme("aa", "A two"), theme("bb", "B"));
    *opts.themes.lock().unwrap() = json!({"person": "james", "version": 1, "themes": [{"id": "aa", "toml": a1, "updated_at": "2026-10-09T00:00:00Z"}]});
    let themes = opts.themes.clone();
    let mut core = Mock::start(opts).await;
    let _node = Node::start_with_env(
        &dir,
        &core.url(),
        TOKEN,
        &["--kinds", "node_ping", "--machine", "testbox"],
        &[("HOME", home.as_path()), ("XDG_CONFIG_HOME", xdg.as_path())],
    );
    core.hello(5.0).await.unwrap();
    let folder = xdg.join("pointman/themes");
    until("aa.toml", 10.0, || read(&folder.join("aa.toml")) == a1);

    // bb's sync waits on core's answer; aa is saved meanwhile
    std::fs::write(folder.join("bb.toml"), &b1).unwrap();
    until("bb sent", 10.0, || core.history.lock().unwrap().iter().any(|f| f["path"] == "/v1/node/themes/bb"));
    std::fs::write(folder.join("aa.toml"), &a2).unwrap();
    until("aa's save in core", 10.0, || core_has(&themes, "aa").as_deref() == Some(a2.as_str()));
    assert_eq!(read(&folder.join("aa.toml")), a2, "never overwritten");
    assert_eq!(core_has(&themes, "bb").as_deref(), Some(b1.as_str()));
}

/// MB-382's review, 7: the machine approved by someone else now: their themes start as a first sync, so the
/// folder's files go to them and nothing here is taken out for not being theirs.
#[tokio::test(flavor = "multi_thread")]
async fn another_persons_themes_start_as_a_first_sync() {
    let dir = Scratch::new("themes-person");
    let home = dir.path("home");
    let xdg = home.join(".config");
    std::fs::create_dir_all(&xdg).unwrap();
    let opts = Opts::default();
    let a1 = theme("aa", "A");
    *opts.themes.lock().unwrap() = json!({"person": "james", "version": 1, "themes": [{"id": "aa", "toml": a1, "updated_at": "2026-10-09T00:00:00Z"}]});
    let themes = opts.themes.clone();
    let mut core = Mock::start(opts).await;
    let _node = Node::start_with_env(
        &dir,
        &core.url(),
        TOKEN,
        &["--kinds", "node_ping", "--machine", "testbox"],
        &[("HOME", home.as_path()), ("XDG_CONFIG_HOME", xdg.as_path())],
    );
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let folder = xdg.join("pointman/themes");
    until("aa.toml", 10.0, || read(&folder.join("aa.toml")) == a1);

    *themes.lock().unwrap() = json!({"person": "olive", "version": 4, "themes": []});
    ctl.send(mock::Ctl::Send(json!({"t": "themes", "version": 4}))).unwrap();
    until("aa sent to olive's", 10.0, || core_has(&themes, "aa").as_deref() == Some(a1.as_str()));
    assert_eq!(read(&folder.join("aa.toml")), a1, "kept here");
    assert_eq!(std::fs::read_dir(dir.path("themes.synced")).unwrap().count(), 2, "a base each");
}

/// The folder gone while the node was stopped (or XDG_CONFIG_HOME pointing elsewhere now) is a first sync:
/// core's are written again and nothing is deleted, where a folder emptied by hand deletes what was in it.
#[tokio::test(flavor = "multi_thread")]
async fn a_missing_folder_deletes_nothing_in_core() {
    let dir = Scratch::new("themes-gone");
    let home = dir.path("home");
    let xdg = home.join(".config");
    std::fs::create_dir_all(&xdg).unwrap();
    let opts = Opts::default();
    let (a1, b1) = (theme("aa", "A"), theme("bb", "B"));
    *opts.themes.lock().unwrap() = json!({"person": "james", "version": 1, "themes": [
        {"id": "aa", "toml": a1, "updated_at": "2026-10-09T00:00:00Z"},
        {"id": "bb", "toml": b1, "updated_at": "2026-10-09T00:00:00Z"}]});
    let themes = opts.themes.clone();
    let mut core = Mock::start(opts).await;
    let url = core.url();
    let start = |dir: &Scratch| {
        Node::start_with_env(
            dir,
            &url,
            TOKEN,
            &["--kinds", "node_ping", "--machine", "testbox"],
            &[("HOME", home.as_path()), ("XDG_CONFIG_HOME", xdg.as_path())],
        )
    };
    let node = start(&dir);
    core.hello(5.0).await.unwrap();
    let folder = xdg.join("pointman/themes");
    until("both written", 10.0, || read(&folder.join("aa.toml")) == a1 && read(&folder.join("bb.toml")) == b1);
    drop(node);

    std::fs::remove_dir_all(&folder).unwrap();
    let _node = start(&dir);
    core.hello(5.0).await.unwrap();
    until("both written again", 10.0, || read(&folder.join("aa.toml")) == a1 && read(&folder.join("bb.toml")) == b1);
    assert_eq!(core_version(&themes), 1, "nothing sent");

    // emptied by hand: that's a delete
    std::fs::remove_file(folder.join("bb.toml")).unwrap();
    until("bb deleted in core", 10.0, || core_has(&themes, "bb").is_none());
    assert_eq!(core_has(&themes, "aa").as_deref(), Some(a1.as_str()));
}

/// As app.toml's follower (ab762f30): with a sync waiting on a core that no longer answers, the node still
/// stops on SIGTERM, at once.
#[tokio::test(flavor = "multi_thread")]
async fn the_node_stops_while_a_themes_sync_waits_on_a_silent_core() {
    let dir = Scratch::new("themes-stop");
    let home = dir.path("home");
    let xdg = home.join(".config");
    std::fs::create_dir_all(&xdg).unwrap();
    let opts = Opts::default();
    *opts.themes.lock().unwrap() = json!({"person": "james", "version": 0, "themes": []});
    let mut core = Mock::start(opts).await;
    let mut node = Node::start_with_env(
        &dir,
        &core.url(),
        TOKEN,
        &["--kinds", "node_ping", "--machine", "testbox"],
        &[("HOME", home.as_path()), ("XDG_CONFIG_HOME", xdg.as_path())],
    );
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let folder = xdg.join("pointman/themes");
    until("the first sync", 10.0, || {
        core.history.lock().unwrap().iter().any(|f| f["method"] == "GET" && f["path"] == "/v1/node/themes")
    });

    // core stops answering; a save starts a sync that waits on it
    ctl.send(mock::Ctl::Silence).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("aa.toml"), theme("aa", "A")).unwrap();
    tokio::time::sleep(Duration::from_secs(4)).await;

    unsafe { libc::kill(node.child.id() as i32, libc::SIGTERM) };
    let started = Instant::now();
    let status = loop {
        if let Some(s) = node.child.try_wait().unwrap() {
            break s;
        }
        assert!(started.elapsed() < Duration::from_secs(10), "the node didn't stop within 10 s of SIGTERM");
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert!(status.success(), "{status}");
    assert!(started.elapsed() < Duration::from_secs(5), "stopped, but took {:?}", started.elapsed());
}
