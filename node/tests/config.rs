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

/// `pointman config … node.extensions.<id>[.<key>]` (MB-383): this machine's file for an extension
/// installed here, read and written without core. HOME and XDG_CONFIG_HOME are the scratch folder.
#[test]
fn extension_settings_from_the_command_line() {
    use std::os::unix::fs::PermissionsExt;
    let dir = Scratch::new("extcli");
    let root = dir.path("ext/demo/0.2.0");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(dir.path("home")).unwrap();
    std::fs::write(
        root.join("extension.toml"),
        "[extension]\nid = \"demo\"\nname = \"Demo\"\nversion = \"0.2.0\"\n\n[run]\ncommand = [\"python\", \"demo.py\"]\n\
         runtime = \"python3.12\"\n\n[settings]\ntype = \"object\"\n\n[settings.properties.count]\ntype = \"integer\"\n\
         title = \"How many\"\nminimum = 1\ndefault = 3\n\n[settings.properties.mode]\ntype = \"string\"\n\
         enum = [\"fast\", \"slow\"]\ndefault = \"fast\"\n\n[settings.properties.path]\ntype = \"string\"\n",
    )
    .unwrap();
    std::fs::write(dir.path("agent.toml"), format!("extensions_dir = \"{}\"\n", dir.path("ext").display())).unwrap();
    let pointman = |args: &[&str], editor: Option<&str>| {
        let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_pointman"));
        c.args(["config"])
            .args(args)
            .env_clear()
            .env("HOME", dir.path("home"))
            .env("XDG_CONFIG_HOME", dir.path("xdg"))
            .env("PATH", "/usr/bin:/bin")
            .env("POINTMAN_AGENT_CONFIG", dir.path("agent.toml"))
            .env("POINTMAN_AGENT_STATE", dir.path("state"));
        if let Some(e) = editor {
            c.env("EDITOR", e);
        }
        let out = c.output().unwrap();
        let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        (out.status.code().unwrap_or(-1), text(&out.stdout), text(&out.stderr))
    };
    let ok = |args: &[&str]| {
        let (code, out, err) = pointman(args, None);
        assert_eq!(code, 0, "pointman config {args:?}: {out}{err}");
        out
    };
    let file = dir.path("xdg/pointman/extensions/demo/config.toml");

    assert_eq!(ok(&["get", "node.extensions.demo.count"]), "3\n", "the default, with no file");
    assert_eq!(ok(&["set", "node.extensions.demo.count", "5"]), "node.extensions.demo.count = 5\n");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("# How many\n# (a whole number, at least 1 · default 3)\ncount = 5\n"), "{text}");
    assert!(text.contains("# (\"fast\" | \"slow\" · default \"fast\")\n# mode = \"fast\"\n"), "{text}");
    assert_eq!(ok(&["get", "node.extensions.demo.count"]), "5\n");
    assert_eq!(
        ok(&["list", "node.extensions.demo"]),
        "node.extensions.demo.count = 5\nnode.extensions.demo.mode = \"fast\"  (default)\nnode.extensions.demo.path  (not set)\n"
    );
    assert_eq!(ok(&["list", "node.extensions.demo.mode"]), "node.extensions.demo.mode = \"fast\"  (default)\n");
    assert_eq!(ok(&["list", "node.extensions"]), ok(&["list", "node.extensions.demo"]), "every one installed");
    // a path at any level (James, thread 5827 [6731]): `node` is this machine's; one nothing is under says so
    assert_eq!(ok(&["list", "node"]), ok(&["list", "node.extensions"]));
    let (code, out, err) = pointman(&["list", "node.extensions.demo.mo"], None);
    assert!(code != 0 && out.is_empty() && err.contains("no setting under node.extensions.demo.mo"), "{out}{err}");
    let one = ok(&["list", "--defaults", "node.extensions.demo.mode"]);
    assert!(one.contains("node.extensions.demo.mode = \"fast\"") && !one.contains("count"), "{one}");
    let every = ok(&["list", "--defaults", "node.extensions.demo"]);
    assert!(every.contains("# How many\n# a whole number, at least 1\nnode.extensions.demo.count = 3\n"), "{every}");
    assert!(every.contains("# fast | slow\nnode.extensions.demo.mode = \"fast\"\n"), "{every}");

    // checked: a value it doesn't take, a key it hasn't got, an extension that isn't here
    let (code, _, err) = pointman(&["set", "node.extensions.demo.count", "0"], None);
    assert!(code != 0 && err.contains("node.extensions.demo.count: must be at least 1 (it's 0)"), "{err}");
    let (code, _, err) = pointman(&["set", "node.extensions.demo.mode", "medium"], None);
    assert!(code != 0 && err.contains("must be one of \"fast\", \"slow\""), "{err}");
    let (code, _, err) = pointman(&["set", "node.extensions.demo.colour", "red"], None);
    assert!(code != 0 && err.contains("no setting node.extensions.demo.colour: demo's are count, mode, path"), "{err}");
    let (code, _, err) = pointman(&["get", "node.extensions.nope.x"], None);
    assert!(code != 0 && err.contains("extension nope isn't installed"), "{err}");
    let (code, _, err) = pointman(&["get", "node.extensions.demo.path"], None);
    assert!(code != 0 && err.contains("isn't set, and has no default"), "{err}");

    assert_eq!(ok(&["unset", "node.extensions.demo.count"]), "node.extensions.demo.count = 3 (the default)\n");
    assert!(std::fs::read_to_string(&file).unwrap().contains("\n# count = 3\n"));

    // edit: the file in $EDITOR, checked when it's closed
    let editor = dir.path("editor.sh");
    std::fs::write(&editor, "#!/bin/sh\nprintf 'count = 0\\nspeed = 2\\n' > \"$1\"\n").unwrap();
    std::fs::set_permissions(&editor, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (code, _, err) = pointman(&["edit", "node.extensions.demo"], Some(editor.to_str().unwrap()));
    assert!(code != 0, "{err}");
    assert!(
        err.contains("count must be at least 1 (it's 0)") && err.contains("speed isn't one of demo's settings"),
        "{err}"
    );
    assert!(err.contains("demo won't start until that's fixed"), "{err}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "count = 0\nspeed = 2\n", "as it was saved");
    std::fs::write(&editor, "#!/bin/sh\nprintf 'count = 7\\n' > \"$1\"\n").unwrap();
    let (code, out, err) = pointman(&["edit", "node.extensions.demo"], Some(editor.to_str().unwrap()));
    assert_eq!(code, 0, "{out}{err}");
    assert_eq!(ok(&["get", "node.extensions.demo.count"]), "7\n");

    // `list --defaults`: core's keys, then those of the extensions installed here
    let core = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", core.local_addr().unwrap());
    std::thread::spawn(move || {
        use std::io::{BufRead, Write};
        for tcp in core.incoming().flatten() {
            let mut r = std::io::BufReader::new(tcp);
            let mut line = String::new();
            while r.read_line(&mut line).is_ok_and(|n| n > 2) {
                line.clear();
            }
            let body = r#"{"keys": [{"key": "app.panes.agents", "type": "bool", "default": true, "doc": "Whether agents may arrange your panes."}]}"#;
            let reply = format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
            let _ = r.get_mut().write_all(reply.as_bytes());
        }
    });
    let agent = std::fs::read_to_string(dir.path("agent.toml")).unwrap();
    std::fs::write(dir.path("agent.toml"), format!("server = \"{url}\"\ntoken = \"t\"\n{agent}")).unwrap();
    let every = ok(&["list", "--defaults"]);
    let (app, demo) =
        (every.find("app.panes.agents = true").unwrap(), every.find("node.extensions.demo.count = 3").unwrap());
    assert!(app < demo, "{every}");
    let (apps, node) = (ok(&["list", "--defaults", "app"]), ok(&["list", "--defaults", "node"]));
    assert!(apps.contains("app.panes.agents") && !apps.contains("node.extensions"), "{apps}");
    assert!(node.contains("node.extensions.demo.count") && !node.contains("app.panes"), "{node}");
    let (code, _, err) = pointman(&["list", "--defaults", "app.pan"], None);
    assert!(code != 0 && err.contains("no setting under app.pan: `pointman config list` lists them all"), "{err}");
}
