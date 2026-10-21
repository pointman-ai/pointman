//! The person's app settings and the node (MB-366): the node writes ~/.config/pointman/app.toml from core
//! when it connects and when core says they changed (a `config` frame), and sends what's saved in the
//! file. HOME and XDG_CONFIG_HOME are a scratch folder, never anyone's real settings.

mod mock;

use std::sync::{Arc, Mutex};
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
    *opts.config.lock().unwrap() = json!({"version": 1, "values": {}, "set": []});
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

    // connected: the file is written from the list built in, every key commented out at its default
    until("app.toml", 10.0, || read(&file).contains("# on_exit = \"close\""));
    assert!(dir.path("app.toml.synced").exists());
    assert!(read(&file).contains("# split_right = [\"ctrl+w>v\"]"), "keys.toml's too");

    // changed in the app: core says so, and the file follows
    *config.lock().unwrap() =
        json!({"version": 2, "values": {"app.panes.terminal.on_exit": "retry"}, "set": ["app.panes.terminal.on_exit"]});
    ctl.send(mock::Ctl::Send(json!({"t": "config", "version": 2}))).unwrap();
    until("the app's change in app.toml", 10.0, || read(&file).contains("\non_exit = \"retry\"\n"));
    let synced = read(&file);
    let puts = || -> Vec<Value> {
        core.history
            .lock()
            .unwrap()
            .iter()
            .filter(|f| f["method"] == "PUT" && f["path"] == "/v1/node/config")
            .cloned()
            .collect()
    };

    // saved with a key that clashes and a theme there's none of: refused here, nothing sent, the file as saved
    let bad = synced
        .replace("# thread = [\"cmd+n\"]", "thread = [\"shift+cmd+i\"]")
        .replace("# theme = \"auto\"", "theme = \"nosuch-theme\"");
    std::fs::write(&file, &bad).unwrap();
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert!(puts().is_empty(), "{:?}", puts());
    assert_eq!(read(&file), bad);

    // saved in the file: it goes to core, and the change made in the app stays
    std::fs::write(&file, synced.replace("# agents = true", "agents = false")).unwrap();
    until("the file's change in core", 15.0, || config.lock().unwrap()["values"]["app.panes.agents"] == json!(false));
    let c = config.lock().unwrap().clone();
    assert_eq!(c["values"]["app.panes.terminal.on_exit"], json!("retry"));
    assert_eq!(c["version"], json!(3));
    let puts = puts();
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
    *opts.config.lock().unwrap() = json!({"version": 1, "values": {}, "set": []});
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
    assert_eq!(
        ok(&["list", "node"]),
        format!("node.keep_awake = false  (default)\n{}", ok(&["list", "node.extensions"])),
        "node.toml's, then the extensions'"
    );
    let (code, out, err) = pointman(&["list", "node.extensions.demo.mo"], None);
    assert!(code != 0 && out.is_empty() && err.contains("no setting under node.extensions.demo.mo"), "{out}{err}");
    let one = ok(&["list", "--default", "node.extensions.demo.mode"]);
    assert!(one.contains("node.extensions.demo.mode = \"fast\"") && !one.contains("count"), "{one}");
    let every = ok(&["list", "--default", "--docs", "node.extensions.demo"]);
    assert!(every.contains("# How many\n#\n#   takes:   a whole number, at least 1\nnode.extensions.demo.count = 3\n"), "{every}");
    assert!(every.contains("\n#   takes:   fast | slow\nnode.extensions.demo.mode = \"fast\"\n"), "{every}");
    // --default alone: the defaults, no notes; --docs alone: the notes above your values (thread 5827 [15122])
    let bare = ok(&["list", "--default", "node.extensions.demo"]);
    assert!(bare.contains("node.extensions.demo.count = 3\n") && !bare.contains('#'), "{bare}");
    let documented = ok(&["list", "--docs", "node.extensions.demo"]);
    assert!(documented.contains("\n#   takes:   fast | slow\nnode.extensions.demo.mode = \"fast\"  (default)\n"), "{documented}");
    assert_eq!(ok(&["get", "--docs", "node.extensions.demo.mode"]), "#   takes:   fast | slow\nfast\n");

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

    // a key the file still sets that demo hasn't (an older version's, MB-539): get and set refuse it, unset
    // takes it out and leaves the rest; one the file hasn't is still refused
    ok(&["set", "node.extensions.demo.count", "4"]);
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, format!("{text}agents = [\"talk\"]\n")).unwrap();
    for args in [&["get", "node.extensions.demo.agents"][..], &["set", "node.extensions.demo.agents", "[]"]] {
        let (code, _, err) = pointman(args, None);
        let refused = err.contains("no setting node.extensions.demo.agents: demo's are count, mode, path");
        assert!(code != 0 && refused, "{err}");
    }
    assert_eq!(
        ok(&["unset", "node.extensions.demo.agents"]),
        "node.extensions.demo.agents taken out: demo 0.2.0 has no such setting\n"
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text, "count = 4 and the rest as they were");
    let (code, _, err) = pointman(&["unset", "node.extensions.demo.colour"], None);
    assert!(code != 0 && err.contains("no setting node.extensions.demo.colour: demo's are count, mode, path"), "{err}");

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

    // `list --default`: the list built in (no core needed), then the keys of the extensions installed here
    let every = ok(&["list", "--default", "--docs"]);
    assert!(every.contains("#   takes:   close | retry\napp.panes.terminal.on_exit = \"close\"\n"), "{every}");
    let (app, demo) =
        (every.find("app.panes.agents = true").unwrap(), every.find("node.extensions.demo.count = 3").unwrap());
    assert!(app < demo, "{every}");
    let (apps, node) = (ok(&["list", "--default", "app"]), ok(&["list", "--default", "node"]));
    assert!(apps.contains("app.panes.agents") && !apps.contains("node.extensions"), "{apps}");
    assert!(node.contains("node.extensions.demo.count") && !node.contains("app.panes"), "{node}");
    let (code, _, err) = pointman(&["list", "--default", "app.pan"], None);
    assert!(code != 0 && err.contains("no setting under app.pan: `pointman config list` lists them all"), "{err}");
}

/// `pointman config set` checks everything here before it goes to core, which keeps what it's sent (James,
/// thread 649 [7053]): an unknown key, a value the key doesn't take, keys that clash and a theme there's no
/// file for are refused with nothing sent. HOME and XDG_CONFIG_HOME are the scratch folder.
#[test]
fn config_set_is_checked_here_and_nothing_wrong_is_sent() {
    let dir = Scratch::new("config-set");
    std::fs::create_dir_all(dir.path("home")).unwrap();
    // a theme of yours, as the node keeps them in step
    std::fs::create_dir_all(dir.path("xdg/pointman/themes")).unwrap();
    std::fs::write(dir.path("xdg/pointman/themes/mine.toml"), "").unwrap();

    // core over HTTP, as /v1/node/config answers: every call kept
    let config = Arc::new(Mutex::new(json!({"version": 1, "values": {}, "set": []})));
    let calls: Arc<Mutex<Vec<Value>>> = Arc::default();
    let url = http_core(config.clone(), calls.clone());
    std::fs::write(dir.path("agent.toml"), format!("server = \"{url}\"\ntoken = \"t\"\n")).unwrap();
    let pointman = |args: &[&str]| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_pointman"))
            .args(["config"])
            .args(args)
            .env_clear()
            .env("HOME", dir.path("home"))
            .env("XDG_CONFIG_HOME", dir.path("xdg"))
            .env("PATH", "/usr/bin:/bin")
            .env("POINTMAN_AGENT_CONFIG", dir.path("agent.toml"))
            .env("POINTMAN_AGENT_STATE", dir.path("state"))
            .output()
            .unwrap();
        let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        (out.status.code().unwrap_or(-1), text(&out.stdout), text(&out.stderr))
    };
    let puts = || -> Vec<Value> {
        calls.lock().unwrap().iter().filter(|c| c["method"] == "PUT").map(|c| c["body"]["values"].clone()).collect()
    };

    for (args, says) in [
        (["set", "app.panes.nope", "1"], "no setting app.panes.nope"),
        (["set", "app.panes.agents", "maybe"], "app.panes.agents: true or false"),
        (["set", "app.panes.opacity", "2"], "app.panes.opacity: a number from 0.1 to 1, not 2"),
        (["set", "app.keys.panels.split_right", "d"], "starts with ctrl, opt or cmd"),
        (["set", "app.keys.new.thread", "shift+cmd+i"], "shift+cmd+i would be the key of both new.thread and go.inbox"),
        (["set", "app.keys.list.next", "g"], "g for list.next and g>g for list.first would overlap"),
        (["set", "app.panes.terminal.theme", "nosuch-theme"], "there's no theme called nosuch-theme"),
    ] {
        let (code, out, err) = pointman(&args);
        assert!(code != 0 && err.contains(says), "{args:?}: {out}{err}");
    }
    assert!(puts().is_empty(), "nothing sent: {:?}", puts());

    // what's right goes, as core keeps it; core has no defaults, so they come from the list
    let ok = |args: &[&str]| {
        let (code, out, err) = pointman(args);
        assert_eq!(code, 0, "pointman config {args:?}: {out}{err}");
        out
    };
    assert_eq!(ok(&["get", "app.panes.agents"]), "true\n");
    assert_eq!(ok(&["set", "app.panes.terminal.theme", "mine"]), "app.panes.terminal.theme = \"mine\"\n");
    assert_eq!(ok(&["set", "panes.blocked", "@Scene, loupe"]), "app.panes.blocked = [\"loupe\", \"scene\"]\n");
    assert_eq!(ok(&["set", "app.keys.list.done", "shift+cmd+e"]), "app.keys.list.done = [\"shift+cmd+e\"]\n");
    assert_eq!(
        puts(),
        vec![
            json!({"app.panes.terminal.theme": "mine"}),
            json!({"app.panes.blocked": ["loupe", "scene"]}),
            json!({"app.keys.list.done": ["shift+cmd+e"]})
        ]
    );
    let panes = ok(&["list", "app.panes"]);
    assert!(panes.contains("app.panes.agents = true  (default)\n") && panes.contains("app.panes.blocked = [\"loupe\", \"scene\"]\n"), "{panes}");
    let file = std::fs::read_to_string(dir.path("xdg/pointman/app.toml")).unwrap();
    assert!(file.contains("\ntheme = \"mine\"\n") && file.contains("\n# on_exit = \"close\"\n"), "{file}");
    assert_eq!(ok(&["unset", "app.panes.terminal.theme"]), "app.panes.terminal.theme = \"auto\" (the default)\n");
    assert_eq!(config.lock().unwrap()["set"], json!(["app.keys.list.done", "app.panes.blocked"]));
}

/// Core over HTTP, as /v1/node/config answers it (mock::config_answer), on a port of its own: every call kept.
fn http_core(config: Arc<Mutex<Value>>, calls: Arc<Mutex<Vec<Value>>>) -> String {
    use std::io::{BufRead, Read, Write};
    let core = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", core.local_addr().unwrap());
    std::thread::spawn(move || {
        for tcp in core.incoming().flatten() {
            let mut r = std::io::BufReader::new(tcp);
            let mut first = String::new();
            let _ = r.read_line(&mut first);
            let mut len = 0;
            loop {
                let mut line = String::new();
                if r.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                    break;
                }
                if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = n.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0; len];
            let _ = r.read_exact(&mut body);
            let mut words = first.split_whitespace();
            let call = json!({"method": words.next(), "path": words.next(),
                              "body": serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null)});
            calls.lock().unwrap().push(call.clone());
            let (status, reply) = match mock::config_answer(&call, &config) {
                Some((_, status, reply)) => (status, reply),
                None => (404, json!({"error": {"message": "not here"}})),
            };
            let reply = reply.to_string();
            let _ = r.get_mut().write_all(
                format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                    reply.len()
                )
                .as_bytes(),
            );
        }
    });
    url
}

/// Settings per device and per group (thread 7945; config.md, "Per device and per group"): the node writes
/// each layer's file beside app.toml with only its keys, sends an edit of one with its `on`, takes one away when
/// its layer has gone, sends app.toml's `[groups]` in order, and leaves a file named for no group or device as
/// it is. HOME and XDG_CONFIG_HOME are a scratch folder.
#[tokio::test(flavor = "multi_thread")]
async fn each_group_and_device_has_its_file() {
    let dir = Scratch::new("config-layers");
    let home = dir.path("home");
    let xdg = home.join(".config");
    std::fs::create_dir_all(&xdg).unwrap();
    let opts = Opts::default();
    *opts.config.lock().unwrap() = json!({"version": 1, "values": {}, "set": [], "groups": [],
        "layers": [{"on": "mobile", "values": {"app.panes.bar": "always"}}],
        "devices": [{"name": "iphone", "kind": "mobile"}, {"name": "testbox", "kind": "desktop"}]});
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
    let folder = xdg.join("pointman");
    let read = |f: &str| std::fs::read_to_string(folder.join(f)).unwrap_or_default();
    let puts = || -> Vec<Value> {
        let history = core.history.lock().unwrap();
        history.iter().filter(|f| f["method"] == "PUT" && f["path"] == "/v1/node/config").map(|f| f["body"].clone()).collect()
    };

    // connected: app.toml, and the group's file with only its keys
    until("app.mobile.toml", 10.0, || read("app.mobile.toml").contains("\n[panes]\nbar = \"always\"\n"));
    assert!(read("app.toml").contains("# Your devices: iphone (mobile), testbox (desktop)\n[groups]\n"), "{}", read("app.toml"));
    assert!(read("app.toml").contains("# bar = \"hover\""), "app.toml's own layer");
    assert!(dir.path("app.mobile.toml.synced").exists());

    // a device's layer set in an app: core says so, and its file is written
    {
        let mut c = config.lock().unwrap();
        c["layers"].as_array_mut().unwrap().push(json!({"on": "iphone", "values": {"app.compose.vim": false}}));
        c["version"] = json!(2);
    }
    ctl.send(mock::Ctl::Send(json!({"t": "config", "version": 2}))).unwrap();
    until("app.iphone.toml", 10.0, || read("app.iphone.toml").contains("\n[compose]\nvim = false\n"));
    assert!(read("app.iphone.toml").starts_with("# Your Pointman app settings for your device iphone,"));

    // saved in the group's file: it goes to core on its layer
    std::fs::write(folder.join("app.mobile.toml"), read("app.mobile.toml").replace("bar = \"always\"", "bar = \"hidden\"")).unwrap();
    until("the group's change in core", 15.0, || !puts().is_empty());
    assert_eq!(puts(), vec![json!({"version": 2, "values": {"app.panes.bar": "hidden"}, "on": "mobile"})]);
    assert_eq!(config.lock().unwrap()["values"], json!({}), "app.toml's layer untouched");

    // a file for no group or device: not sent, and left as it is
    std::fs::write(folder.join("app.nope.toml"), "[compose]\nvim = true\n").unwrap();
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(puts().len(), 1, "{:?}", puts());
    assert_eq!(read("app.nope.toml"), "[compose]\nvim = true\n");
    std::fs::remove_file(folder.join("app.nope.toml")).unwrap();

    // your groups, in the order written
    let grouped = read("app.toml").replace("# work = [\"macbook-pro-3\", \"nixos\"]\n", "zed = [\"testbox\"]\nalpha = [\"testbox\", \"iphone\"]\n");
    std::fs::write(folder.join("app.toml"), grouped).unwrap();
    until("the groups in core", 15.0, || puts().len() == 2);
    assert_eq!(
        puts()[1],
        json!({"version": 3, "values": {"groups": [{"name": "zed", "devices": ["testbox"]}, {"name": "alpha", "devices": ["testbox", "iphone"]}]}})
    );

    // the device's layer emptied in an app: its file goes
    {
        let mut c = config.lock().unwrap();
        c["layers"].as_array_mut().unwrap().retain(|l| l["on"] != "iphone");
        c["version"] = json!(5);
    }
    ctl.send(mock::Ctl::Send(json!({"t": "config", "version": 5}))).unwrap();
    until("app.iphone.toml taken away", 10.0, || !folder.join("app.iphone.toml").exists());
    assert!(!dir.path("app.iphone.toml.synced").exists());
    assert!(read("app.mobile.toml").contains("bar = \"hidden\""));
}

/// `pointman config … --on <device|group>` (thread 7945): set and unset on that layer, get and list as that
/// device or group sees it with each value's file, and keys checked for a clash on each device the change
/// reaches. HOME and XDG_CONFIG_HOME are the scratch folder.
#[test]
fn config_on_a_device_or_a_group() {
    let dir = Scratch::new("config-on");
    std::fs::create_dir_all(dir.path("home")).unwrap();
    let config = Arc::new(Mutex::new(json!({"version": 1, "values": {}, "set": [],
        "groups": [{"name": "work", "devices": ["macbook-pro-3"]}],
        "layers": [{"on": "iphone", "values": {"app.keys.go.inbox": ["ctrl+opt+cmd+i"]}}],
        "devices": [{"name": "iphone", "kind": "mobile"}, {"name": "macbook-pro-3", "kind": "desktop"}]})));
    let calls: Arc<Mutex<Vec<Value>>> = Arc::default();
    let url = http_core(config.clone(), calls.clone());
    std::fs::write(dir.path("agent.toml"), format!("server = \"{url}\"\ntoken = \"t\"\n")).unwrap();
    let pointman = |args: &[&str]| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_pointman"))
            .args(["config"])
            .args(args)
            .env_clear()
            .env("HOME", dir.path("home"))
            .env("XDG_CONFIG_HOME", dir.path("xdg"))
            .env("PATH", "/usr/bin:/bin")
            .env("POINTMAN_AGENT_CONFIG", dir.path("agent.toml"))
            .env("POINTMAN_AGENT_STATE", dir.path("state"))
            .output()
            .unwrap();
        let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        (out.status.code().unwrap_or(-1), text(&out.stdout), text(&out.stderr))
    };
    let ok = |args: &[&str]| {
        let (code, out, err) = pointman(args);
        assert_eq!(code, 0, "pointman config {args:?}: {out}{err}");
        out
    };
    let puts = || -> Vec<Value> {
        calls.lock().unwrap().iter().filter(|c| c["method"] == "PUT").map(|c| c["body"].clone()).collect()
    };
    let file = |f: &str| std::fs::read_to_string(dir.path("xdg/pointman").join(f)).unwrap_or_default();

    assert_eq!(ok(&["set", "--on", "mobile", "app.panes.agents", "false"]), "app.panes.agents = false  (app.mobile.toml)\n");
    assert_eq!(puts(), vec![json!({"version": 1, "values": {"app.panes.agents": false}, "on": "mobile"})]);
    assert!(file("app.mobile.toml").contains("\n[panes]\nagents = false\n"), "{}", file("app.mobile.toml"));
    assert!(file("app.iphone.toml").contains("\n[keys.go]\ninbox = [\"ctrl+opt+cmd+i\"]\n"), "{}", file("app.iphone.toml"));

    // as each sees it, and where it comes from
    assert_eq!(ok(&["get", "--on", "iphone", "app.panes.agents"]), "false  (app.mobile.toml)\n");
    assert_eq!(ok(&["get", "app.panes.agents", "--on", "macbook-pro-3"]), "true  (default)\n");
    assert_eq!(ok(&["get", "app.panes.agents"]), "true\n", "app.toml's");
    assert_eq!(ok(&["set", "--on", "work", "app.panes.bar", "always"]), "app.panes.bar = \"always\"  (app.work.toml)\n");
    let iphone = ok(&["list", "--on", "iphone", "app.panes"]);
    assert!(iphone.starts_with("app.panes.agents = false  (app.mobile.toml)\napp.panes.bar = \"hover\"  (default)\n"), "{iphone}");
    let work = ok(&["list", "--on", "macbook-pro-3", "app.panes.bar"]);
    assert_eq!(work, "app.panes.bar = \"always\"  (app.work.toml)\n");
    let json: Value = serde_json::from_str(&ok(&["list", "--json", "--on", "iphone"])).unwrap();
    assert_eq!(json["from"]["app.keys.go.inbox"], json!("app.iphone.toml"));

    // refused here, nothing sent: a clash on a device the change reaches, a name that's no group or device
    let before = puts().len();
    let (code, _, err) = pointman(&["set", "--on", "mobile", "app.keys.new.thread", "ctrl+opt+cmd+i"]);
    assert!(code != 0 && err.contains("on iphone: ctrl+opt+cmd+i would be the key of both new.thread and go.inbox"), "{err}");
    assert!(ok(&["set", "--on", "desktop", "app.keys.new.thread", "ctrl+opt+cmd+i"]).contains("(app.desktop.toml)"), "no iPhone there");
    let (code, _, err) = pointman(&["set", "--on", "nope", "app.panes.bar", "always"]);
    assert!(code != 0 && err.contains("there's no group or device called nope (yours: mobile, desktop, work, iphone, macbook-pro-3)"), "{err}");
    let (code, _, err) = pointman(&["get", "--on", "nope", "app.panes.bar"]);
    assert!(code != 0 && err.contains("no group or device called nope"), "{err}");
    let (code, _, err) = pointman(&["list", "--default", "--on", "mobile"]);
    assert!(code != 0 && err.contains("takes no --on"), "{err}");
    assert_eq!(puts().len(), before + 1, "only the desktop one: {:?}", puts());

    // unset: back to what's under it, and an emptied layer's file goes
    assert_eq!(ok(&["unset", "--on", "mobile", "app.panes.agents"]), "app.panes.agents = true  (default)\n");
    assert_eq!(puts().last().unwrap(), &json!({"version": 4, "values": {"app.panes.agents": null}, "on": "mobile"}));
    assert!(!dir.path("xdg/pointman/app.mobile.toml").exists());
    assert_eq!(ok(&["get", "--on", "macbook-pro-3", "app.keys.new.thread"]), "[\"ctrl+opt+cmd+i\"]  (app.desktop.toml)\n");
}

/// `pointman config … node.keep_awake` (MB-577): this machine's node.toml, read and written without core, which the
/// node looks at every 2 s. HOME and XDG_CONFIG_HOME are the scratch folder.
#[test]
fn keep_awake_from_the_command_line() {
    let dir = Scratch::new("awakecli");
    std::fs::create_dir_all(dir.path("home")).unwrap();
    let pointman = |args: &[&str]| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_pointman"))
            .arg("config")
            .args(args)
            .env_clear()
            .env("HOME", dir.path("home"))
            .env("XDG_CONFIG_HOME", dir.path("xdg"))
            .env("PATH", "/usr/bin:/bin")
            .env("POINTMAN_AGENT_CONFIG", dir.path("agent.toml"))
            .env("POINTMAN_AGENT_STATE", dir.path("state"))
            .output()
            .unwrap();
        let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        (out.status.code().unwrap_or(-1), text(&out.stdout), text(&out.stderr))
    };
    let ok = |args: &[&str]| {
        let (code, out, err) = pointman(args);
        assert_eq!(code, 0, "pointman config {args:?}: {out}{err}");
        out
    };
    let file = dir.path("xdg/pointman/node.toml");

    assert_eq!(ok(&["get", "node.keep_awake"]), "false\n", "no file: off");
    assert_eq!(ok(&["list", "node.keep_awake"]), "node.keep_awake = false  (default)\n");
    assert_eq!(ok(&["set", "node.keep_awake", "on"]), "node.keep_awake = true\n");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("\nkeep_awake = true\n"), "{text}");
    assert_eq!(ok(&["get", "node.keep_awake"]), "true\n");
    assert_eq!(ok(&["list", "node"]), "node.keep_awake = true\n", "no extensions here");
    let docs = ok(&["list", "--docs", "node.keep_awake"]);
    assert!(
        docs.starts_with("# Keep this Mac from sleeping")
            && docs.contains("#   takes:   true or false\n#   default: false\nnode.keep_awake = true\n"),
        "{docs}"
    );
    assert_eq!(ok(&["list", "--default", "node.keep_awake"]), "node.keep_awake = false\n");
    assert!(ok(&["list", "--default"]).contains("\nnode.keep_awake = false\n"), "every key's default has it");

    let (code, _, err) = pointman(&["set", "node.keep_awake", "maybe"]);
    assert!(code != 0 && err.contains("node.keep_awake takes true or false"), "{err}");
    let (code, _, err) = pointman(&["set", "node.keep_awake", "true", "--on", "mobile"]);
    assert!(code != 0 && err.contains("--on is for your app settings"), "{err}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text, "a refused set leaves the file");

    assert_eq!(ok(&["unset", "node.keep_awake"]), "node.keep_awake = false (the default)\n");
    assert!(std::fs::read_to_string(&file).unwrap().contains("\n# keep_awake = false\n"));
    assert_eq!(ok(&["list", "node.keep_awake"]), "node.keep_awake = false  (default)\n");

    // a typo in the file is said, not read as off
    std::fs::write(&file, "keep_awak = true\n").unwrap();
    let (code, _, err) = pointman(&["get", "node.keep_awake"]);
    assert!(code != 0 && err.contains("unknown field `keep_awak`"), "{err}");
}
