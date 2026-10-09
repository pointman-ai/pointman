//! The person's app settings and the node (MB-366): the node writes ~/.config/pointman/app.toml from core
//! when it connects and when core says they changed (a `config` frame), and sends what's saved in the
//! file. HOME and XDG_CONFIG_HOME are a scratch folder, never anyone's real settings.

mod mock;

use std::time::{Duration, Instant};

use mock::{Mock, Node, Opts, Scratch, TOKEN};
use serde_json::{json, Value};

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

#[tokio::test(flavor = "multi_thread")]
async fn app_toml_follows_core_and_sends_what_is_saved() {
    let dir = Scratch::new("config");
    let home = dir.path("home");
    let xdg = home.join(".config");
    std::fs::create_dir_all(&xdg).unwrap();
    let opts = Opts::default();
    *opts.config.lock().unwrap() = json!({
        "schema": {"keys": [
            {"key": "app.panes.terminal.on_exit", "type": "enum", "values": ["close", "retry"], "default": "retry",
             "doc": "What a terminal pane does when its shell ends."},
            {"key": "app.panes.agents", "type": "bool", "default": true, "doc": "Whether agents may arrange your panes."}]},
        "config": {"version": 1, "values": {"app.panes.terminal.on_exit": "retry", "app.panes.agents": true}, "set": []}});
    let config = opts.config.clone();
    let mut core = Mock::start(opts).await;
    let _node = Node::start_with_env(
        &dir,
        &core.url(),
        TOKEN,
        &["--kinds", "node_ping", "--machine", "testbox"],
        &[("HOME", home.as_path()), ("XDG_CONFIG_HOME", xdg.as_path())],
    );
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let file = xdg.join("pointman/app.toml");
    let read = |f: &std::path::Path| std::fs::read_to_string(f).unwrap_or_default();

    // connected: the file is written from core, every key commented out at its default
    until("app.toml", 10.0, || read(&file).contains("# on_exit = \"retry\""));
    assert!(dir.path("app.toml.synced").exists());

    // changed in the app: core says so, and the file follows
    {
        let mut c = config.lock().unwrap();
        c["config"] = json!({"version": 2, "values": {"app.panes.terminal.on_exit": "close", "app.panes.agents": true},
                             "set": ["app.panes.terminal.on_exit"]});
    }
    ctl.send(mock::Ctl::Send(json!({"t": "config", "version": 2}))).unwrap();
    until("the app's change in app.toml", 10.0, || read(&file).contains("\non_exit = \"close\"\n"));

    // saved in the file: it goes to core, and the change made in the app stays
    std::fs::write(&file, read(&file).replace("# agents = true", "agents = false")).unwrap();
    until("the file's change in core", 10.0, || {
        config.lock().unwrap()["config"]["values"]["app.panes.agents"] == json!(false)
    });
    let c = config.lock().unwrap()["config"].clone();
    assert_eq!(c["values"]["app.panes.terminal.on_exit"], json!("close"));
    assert_eq!(c["version"], json!(3));
    let puts: Vec<Value> = core
        .history
        .lock()
        .unwrap()
        .iter()
        .filter(|f| f["method"] == "PUT" && f["path"] == "/v1/node/config")
        .cloned()
        .collect();
    assert_eq!(puts.len(), 1, "{puts:?}");
    assert_eq!(puts[0]["body"], json!({"version": 2, "values": {"app.panes.agents": false}}));
    until("app.toml written again", 10.0, || read(&file).contains("\nagents = false\n"));
}

/// shipwright's find in the release ([5791]): with a sync waiting on a core that no longer answers, the
/// node still stops on SIGTERM, at once.
#[tokio::test(flavor = "multi_thread")]
async fn the_node_stops_while_a_sync_waits_on_a_silent_core() {
    let dir = Scratch::new("config-stop");
    let home = dir.path("home");
    let xdg = home.join(".config");
    std::fs::create_dir_all(&xdg).unwrap();
    let opts = Opts::default();
    *opts.config.lock().unwrap() = json!({
        "schema": {"keys": [{"key": "app.panes.agents", "type": "bool", "default": true, "doc": "Agents arrange panes."}]},
        "config": {"version": 1, "values": {"app.panes.agents": true}, "set": []}});
    let mut core = Mock::start(opts).await;
    let mut node = Node::start_with_env(
        &dir,
        &core.url(),
        TOKEN,
        &["--kinds", "node_ping", "--machine", "testbox"],
        &[("HOME", home.as_path()), ("XDG_CONFIG_HOME", xdg.as_path())],
    );
    let (_, _, _, ctl) = core.hello(5.0).await.unwrap();
    let file = xdg.join("pointman/app.toml");
    until("app.toml", 10.0, || std::fs::read_to_string(&file).unwrap_or_default().contains("# agents = true"));

    // core stops answering; a save starts a sync that waits on it
    ctl.send(mock::Ctl::Silence).unwrap();
    std::fs::write(&file, std::fs::read_to_string(&file).unwrap().replace("# agents = true", "agents = false"))
        .unwrap();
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
