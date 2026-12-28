//! The person's app settings and the node (MB-366): the node writes ~/.config/pointman/app.toml from core
//! when it connects and when core says they changed (a `config` frame), and sends what's saved in the
//! file. HOME and XDG_CONFIG_HOME are a scratch folder, never anyone's real settings.

// Unix only for now: these drive the node through its Unix socket, signals and sh stand-ins (MB-359).
#![cfg(unix)]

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

    let read = || std::fs::read_to_string(&file).unwrap();
    assert_eq!(ok(&["set", "node.extensions.demo.count", "5"]), "node.extensions.demo.count = 5\n");
    let text = read();
    assert!(text.contains("# How many\n# (a whole number, at least 1 · default 3)\ncount = 5\n"), "{text}");
    assert!(text.contains("# (\"fast\" | \"slow\" · default \"fast\")\n# mode = \"fast\"\n"), "{text}");
    assert_eq!(
        ok(&["list", "node.extensions.demo"]),
        "node.extensions.demo.count = 5\nnode.extensions.demo.mode = \"fast\"  (default)\nnode.extensions.demo.path  (not set)\n"
    );
    assert_eq!(ok(&["list", "node.extensions.demo.mode"]), "node.extensions.demo.mode = \"fast\"  (default)\n");
    assert_eq!(ok(&["list", "node.extensions"]), ok(&["list", "node.extensions.demo"]), "every one installed");
    // a path at any level (James, thread 5827 [6731]): `node` is this machine's; one nothing is under says so
    assert_eq!(
        ok(&["list", "node"]),
        format!("{NODE_DEFAULTS}{}", ok(&["list", "node.extensions"])),
        "node.toml's, then the extensions'"
    );
    let (code, out, err) = pointman(&["list", "node.extensions.demo.mo"], None);
    assert!(code != 0 && out.is_empty() && err.contains("no setting under node.extensions.demo.mo"), "{out}{err}");
    let one = ok(&["list", "--default", "node.extensions.demo.mode"]);
    assert!(one.contains("node.extensions.demo.mode = \"fast\"") && !one.contains("count"), "{one}");
    let every = ok(&["list", "--default", "--docs", "node.extensions.demo"]);
    assert!(
        every.contains("# How many\n#\n#   takes:   a whole number, at least 1\nnode.extensions.demo.count = 3\n"),
        "{every}"
    );
    assert!(every.contains("\n#   takes:   fast | slow\nnode.extensions.demo.mode = \"fast\"\n"), "{every}");
    // --default alone: the defaults, no notes; --docs alone: the notes above your values (thread 5827 [15122])
    let bare = ok(&["list", "--default", "node.extensions.demo"]);
    assert!(bare.contains("node.extensions.demo.count = 3\n") && !bare.contains('#'), "{bare}");
    let documented = ok(&["list", "--docs", "node.extensions.demo"]);
    assert!(
        documented.contains("\n#   takes:   fast | slow\nnode.extensions.demo.mode = \"fast\"  (default)\n"),
        "{documented}"
    );
    let json: Value = serde_json::from_str(&ok(&["list", "--json", "node.extensions.demo"])).unwrap();
    assert_eq!(json, json!({"count": 5}), "the file's values");

    // checked: a value it doesn't take, a key it hasn't got, an extension that isn't here
    let (code, _, err) = pointman(&["set", "node.extensions.demo.count", "0"], None);
    assert!(code != 0 && err.contains("node.extensions.demo.count: must be at least 1 (it's 0)"), "{err}");
    let (code, _, err) = pointman(&["set", "node.extensions.demo.mode", "medium"], None);
    assert!(code != 0 && err.contains("must be one of \"fast\", \"slow\""), "{err}");
    let (code, _, err) = pointman(&["set", "node.extensions.demo.colour", "red"], None);
    assert!(code != 0 && err.contains("no setting node.extensions.demo.colour: demo's are count, mode, path"), "{err}");
    let (code, _, err) = pointman(&["set", "node.extensions.nope.x", "1"], None);
    assert!(code != 0 && err.contains("extension nope isn't installed"), "{err}");
    assert_eq!(read(), text, "a refused set leaves the file");

    assert_eq!(ok(&["unset", "node.extensions.demo.count"]), "node.extensions.demo.count = 3 (the default)\n");
    assert!(read().contains("\n# count = 3\n"));

    // a key the file still sets that demo hasn't (an older version's, MB-539): set refuses it, unset takes it
    // out and leaves the rest; one the file hasn't is still refused
    ok(&["set", "node.extensions.demo.count", "4"]);
    let text = read();
    std::fs::write(&file, format!("{text}agents = [\"talk\"]\n")).unwrap();
    let (code, _, err) = pointman(&["set", "node.extensions.demo.agents", "[]"], None);
    let refused = err.contains("no setting node.extensions.demo.agents: demo's are count, mode, path");
    assert!(code != 0 && refused, "{err}");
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
    assert_eq!(read(), "count = 7\n", "as it was saved");
    // the next set reads it, and writes the file again with every key
    ok(&["set", "node.extensions.demo.mode", "slow"]);
    assert!(read().contains("\ncount = 7\n") && read().contains("\nmode = \"slow\"\n"), "{}", read());

    // your app settings are core's: `config update` changes them, not set
    let (code, _, err) = pointman(&["set", "app.panes.agents", "false"], None);
    assert!(code != 0 && err.contains("app.panes.agents isn't one of this machine's settings"), "{err}");
    assert!(err.contains("`pointman config update` changes them"), "{err}");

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
    assert!(code != 0 && err.contains("no setting under app.pan: they're under app.compose, app.keys, "), "{err}");
    assert!(
        err.contains(", app.panes, ") && err.contains("app.vignette and node; `pointman config list` lists them all"),
        "{err}"
    );
}

/// `pointman config list` (TYPES-21; James, thread 21282 [21287]): every app setting, the ones you set as core has
/// them and the rest at their defaults, then this machine's; read as `edit` reads them, with this machine's own token
/// (/v1/node/config), or an app token of yours (`--token`, `$POINTMAN_TOKEN`: ConfigService's GetConfig), never a
/// card on your device; `--on`, what a device or a group ends up with, each value set with its file. `--default`, and
/// a path nothing is under, ask no one. HOME and XDG_CONFIG_HOME are the scratch folder.
#[test]
fn config_list_shows_every_setting_yours_or_its_default() {
    let dir = Scratch::new("config-list");
    std::fs::create_dir_all(dir.path("home")).unwrap();
    let config = Arc::new(Mutex::new(json!({"version": 2, "values": {"app.panes.blocked": ["loupe", "scene"]},
        "set": ["app.panes.blocked"], "groups": [{"name": "work", "devices": ["macbook-pro-3"]}],
        "layers": [{"on": "mobile", "values": {"app.panes.agents": false}},
                   {"on": "work", "values": {"app.panes.bar": "always"}},
                   {"on": "iphone", "values": {"app.keys.go.inbox": ["ctrl+opt+cmd+i"]}}],
        "devices": [{"name": "iphone", "kind": "mobile"}, {"name": "macbook-pro-3", "kind": "desktop"}]})));
    let calls: Arc<Mutex<Vec<Value>>> = Arc::default();
    let url = http_core(config.clone(), calls.clone());
    std::fs::write(dir.path("agent.toml"), format!("server = \"{url}\"\ntoken = \"t\"\n")).unwrap();
    let pointman = |args: &[&str], token: Option<&str>| {
        let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_pointman"));
        c.arg("config")
            .args(args)
            .env_clear()
            .env("HOME", dir.path("home"))
            .env("XDG_CONFIG_HOME", dir.path("xdg"))
            .env("PATH", "/usr/bin:/bin")
            .env("POINTMAN_AGENT_CONFIG", dir.path("agent.toml"))
            .env("POINTMAN_AGENT_STATE", dir.path("state"));
        if let Some(t) = token {
            c.env("POINTMAN_TOKEN", t);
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
    let paths = || -> Vec<String> {
        calls
            .lock()
            .unwrap()
            .iter()
            .map(|c| format!("{} {}", c["method"].as_str().unwrap(), c["path"].as_str().unwrap()))
            .collect()
    };

    // yours and the defaults, then this machine's (node.toml; no extensions here)
    let all = ok(&["list"]);
    let panes = "app.panes.agents = true  (default)\napp.panes.bar = \"hover\"  (default)\napp.panes.blocked = [\"loupe\", \"scene\"]\n";
    assert!(all.contains(panes), "{all}");
    assert!(all.contains("\napp.keys.new.thread = [\"cmd+n\"]  (default)\n"), "keys/keys.toml's too: {all}");
    assert!(all.ends_with(&format!("\n{NODE_DEFAULTS}")), "{all}");
    let only = ok(&["list", "panes"]);
    assert!(only.starts_with(panes) && !only.contains("app.keys") && !only.contains("node."), "app. left off: {only}");
    // --docs: what each does and takes above it, and its default when yours isn't it
    let docs = ok(&["list", "--docs", "app.panes"]);
    assert!(docs.contains("#   default: []\napp.panes.blocked = [\"loupe\", \"scene\"]\n\n"), "{docs}");
    assert!(docs.contains("#   takes:   true or false\napp.panes.agents = true  (default)\n\n"), "{docs}");

    // --on: what that device or group ends up with, each value set with its file
    let iphone = ok(&["list", "--on", "iphone", "app.panes"]);
    let seen = "app.panes.agents = false  (app.mobile.toml)\napp.panes.bar = \"hover\"  (default)\n\
                app.panes.blocked = [\"loupe\", \"scene\"]  (app.toml)\n";
    assert!(iphone.starts_with(seen), "{iphone}");
    assert_eq!(
        ok(&["list", "--on", "macbook-pro-3", "app.panes.bar"]),
        "app.panes.bar = \"always\"  (app.work.toml)\n"
    );
    let json: Value = serde_json::from_str(&ok(&["list", "--json", "--on", "iphone"])).unwrap();
    assert_eq!(json["from"]["app.keys.go.inbox"], json!("app.iphone.toml"), "core's view");
    // all with this machine's own token, as edit and the node read them: no card on your device
    let node: Vec<String> = paths();
    assert_eq!(node.len(), 6, "{node:?}");
    assert!(node.iter().all(|p| p.starts_with("GET /v1/node/config")), "{node:?}");
    assert!(node.contains(&"GET /v1/node/config?on=iphone".to_string()), "{node:?}");

    // an app token of yours: GetConfig at /v1/me/config, and the same list, files and all
    let (code, out, err) = pointman(&["list", "--on", "iphone", "app.panes"], Some("person"));
    assert!(code == 0 && out.starts_with(seen), "{out}{err}");
    let (code, out, err) = pointman(&["list", "--token", "person", "app.panes"], None);
    assert!(code == 0 && out.starts_with(panes), "{out}{err}");
    assert_eq!(paths()[6..], ["GET /v1/me/config?on=iphone", "GET /v1/me/config"]);

    // refused: a name that's no group or device (core says so); then, asking no one, --on for this machine's
    // settings or with --default, a path nothing is under, --json with --docs
    let (code, _, err) = pointman(&["list", "--on", "nope"], None);
    assert!(code != 0 && err.contains("there's no group or device called \"nope\""), "{err}");
    let asked = paths().len();
    let (code, _, err) = pointman(&["list", "--on", "mobile", "node.keep_awake.mode"], None);
    assert!(code != 0 && err.contains("--on is for your app settings"), "{err}");
    let (code, _, err) = pointman(&["list", "--default", "--on", "mobile"], None);
    assert!(code != 0 && err.contains("takes no --on"), "{err}");
    let (code, out, err) = pointman(&["list", "app.pan"], None);
    assert!(code != 0 && out.is_empty() && err.contains("no setting under app.pan"), "{out}{err}");
    let (code, _, err) = pointman(&["list", "--json", "--docs"], None);
    assert!(code != 0 && err.contains("cannot be used with"), "{err}");
    assert_eq!(ok(&["list", "--default", "panes.blocked"]), "app.panes.blocked = []\n");
    assert_eq!(paths().len(), asked, "{:?}", paths());

    // a list reads: nothing sent, no file written
    assert!(paths().iter().all(|p| p.starts_with("GET ")), "{:?}", paths());
    assert!(!dir.path("xdg/pointman/app.toml").exists());
}

/// ConfigService's GetConfig and UpdateConfig at /v1/me/config, as core answers an app token since the switch
/// (TYPES-12): /v1/node/config's answer (mock::config_answer) as a typed Config, in standard JSON.
fn typed_answer(call: &Value, config: &Mutex<Value>) -> Option<(u16, Value)> {
    let (method, full) = (call["method"].as_str()?, call["path"].as_str()?);
    let (path, asked) = full.split_once('?').unwrap_or((full, ""));
    let method = match (method, path) {
        ("GET", "/v1/me/config") => "GET",
        ("PATCH", "/v1/me/config") => "PUT",
        _ => return None,
    };
    let query = asked.replace("layers=true", "layers=1");
    let node = json!({"method": method, "path": format!("/v1/node/config?{query}"), "body": call["body"]});
    let (_, status, reply) = mock::config_answer(&node, config)?;
    Some(match status {
        200 => (200, json!({"config": typed_config(&reply), "linked": {}})),
        409 => {
            let current = typed_config(&reply["error"]["current"]);
            (409, json!({"error": {"code": "conflict", "message": "stale", "current": current}}))
        }
        _ => (status, reply),
    })
}

/// /v1/node/config's answer as a Config: its keys' files as `sources`, a device's kind prefixed (KIND_MOBILE), and
/// nothing that's 0, empty or unset, as standard JSON leaves them out.
fn typed_config(c: &Value) -> Value {
    let given = |v: &Value| {
        !(v.is_null() || *v == json!(0) || v.as_array().is_some_and(Vec::is_empty))
            && !v.as_object().is_some_and(serde_json::Map::is_empty)
    };
    let layers: Vec<Value> = c["layers"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|l| Value::Object(l.as_object().unwrap().clone().into_iter().filter(|(_, v)| given(v)).collect()))
        .collect();
    let devices: Vec<Value> = c["devices"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|d| json!({"name": d["name"], "kind": format!("KIND_{}", d["kind"].as_str().unwrap().to_uppercase())}))
        .collect();
    // a group's devices as DeviceRefs, both halves (TYPES-20)
    let groups: Vec<Value> = c["groups"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|g| {
            let devices: Vec<Value> = g["devices"].as_array().into_iter().flatten()
                .enumerate()
                .map(|(i, d)| json!({"id": format!("dev_{}", i + 1), "name": d}))
                .collect();
            json!({"name": g["name"], "devices": devices})
        })
        .collect();
    let out = json!({"version": c["version"], "values": c["values"], "sources": c["from"], "groups": groups,
                     "layers": layers, "devices": devices});
    Value::Object(out.as_object().unwrap().clone().into_iter().filter(|(_, v)| given(v)).collect())
}

/// Core over HTTP, as /v1/node/config answers it (mock::config_answer) and /v1/me/config (typed_answer), on a port
/// of its own: every call kept.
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
            let (status, reply) = match typed_answer(&call, &config) {
                Some(answer) => answer,
                None => match mock::config_answer(&call, &config) {
                    Some((_, status, reply)) => (status, reply),
                    None => (404, json!({"error": {"message": "not here"}})),
                },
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

/// `pointman config edit --on <device|group>` (thread 7945): that layer's file in your editor, made for one with
/// nothing set yet, and what you change sent on its layer; a name that's no group or device is refused before an
/// editor opens. HOME and XDG_CONFIG_HOME are the scratch folder.
#[test]
fn config_edit_on_a_device_or_a_group() {
    use std::os::unix::fs::PermissionsExt;
    let dir = Scratch::new("config-on");
    std::fs::create_dir_all(dir.path("home")).unwrap();
    let config = Arc::new(Mutex::new(json!({"version": 1, "values": {}, "set": [],
        "groups": [{"name": "work", "devices": ["macbook-pro-3"]}],
        "layers": [{"on": "iphone", "values": {"app.keys.go.inbox": ["ctrl+opt+cmd+i"]}}],
        "devices": [{"name": "iphone", "kind": "mobile"}, {"name": "macbook-pro-3", "kind": "desktop"}]})));
    let calls: Arc<Mutex<Vec<Value>>> = Arc::default();
    let url = http_core(config.clone(), calls.clone());
    std::fs::write(dir.path("agent.toml"), format!("server = \"{url}\"\ntoken = \"t\"\n")).unwrap();
    // an editor that sets one key in the file it's given
    let editor = dir.path("editor.sh");
    std::fs::write(&editor, "#!/bin/sh\nprintf '\\n[panes]\\nagents = false\\n' >> \"$1\"\n").unwrap();
    std::fs::set_permissions(&editor, std::fs::Permissions::from_mode(0o755)).unwrap();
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
            .env("EDITOR", &editor)
            .output()
            .unwrap();
        let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        (out.status.code().unwrap_or(-1), text(&out.stdout), text(&out.stderr))
    };
    let puts = || -> Vec<Value> {
        calls.lock().unwrap().iter().filter(|c| c["method"] == "PUT").map(|c| c["body"].clone()).collect()
    };
    let file = |f: &str| std::fs::read_to_string(dir.path("xdg/pointman").join(f)).unwrap_or_default();

    let (code, out, err) = pointman(&["edit", "--on", "mobile"]);
    assert_eq!(code, 0, "{out}{err}");
    assert_eq!(puts(), vec![json!({"version": 1, "values": {"app.panes.agents": false}, "on": "mobile"})]);
    assert!(file("app.mobile.toml").contains("\n[panes]\nagents = false\n"), "{}", file("app.mobile.toml"));
    assert!(file("app.iphone.toml").contains("\n[keys.go]\ninbox = [\"ctrl+opt+cmd+i\"]\n"), "{}", file("app.iphone.toml"));

    let (code, _, err) = pointman(&["edit", "--on", "nope"]);
    let said = "there's no group or device called nope (yours: mobile, desktop, work, iphone, macbook-pro-3)";
    assert!(code != 0 && err.contains(said), "{err}");
    assert!(!dir.path("xdg/pointman/app.nope.toml").exists(), "no editor opened for it");
    assert_eq!(puts().len(), 1, "{:?}", puts());
}

/// `pointman config edit` with an app token of yours (TYPES-12): ConfigService's GetConfig and UpdateConfig at
/// /v1/me/config, in their typed shapes, never /v1/node/config; a key taken out of the file goes as null, and a
/// layer's edit with its `on`. HOME and XDG_CONFIG_HOME are the scratch folder.
#[test]
fn config_edit_with_your_token_calls_config_service() {
    use std::os::unix::fs::PermissionsExt;
    let dir = Scratch::new("config-typed");
    std::fs::create_dir_all(dir.path("home")).unwrap();
    let config = Arc::new(Mutex::new(json!({"version": 1, "values": {"app.panes.bar": "hidden"},
        "set": ["app.panes.bar"], "groups": [], "layers": [], "devices": [{"name": "iphone", "kind": "mobile"}]})));
    let calls: Arc<Mutex<Vec<Value>>> = Arc::default();
    let url = http_core(config.clone(), calls.clone());
    std::fs::write(dir.path("agent.toml"), format!("server = \"{url}\"\ntoken = \"t\"\n")).unwrap();
    // an editor that takes a set key out, and one that sets another
    let unsets = dir.path("unsets.sh");
    std::fs::write(&unsets, "#!/bin/sh\nsed -i.bak '/^bar = /d' \"$1\"\n").unwrap();
    let sets = dir.path("sets.sh");
    std::fs::write(&sets, "#!/bin/sh\nprintf '\\n[panes]\\nagents = false\\n' >> \"$1\"\n").unwrap();
    for e in [&unsets, &sets] {
        std::fs::set_permissions(e, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let pointman = |args: &[&str], editor: &std::path::Path| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_pointman"))
            .args(["config"])
            .args(args)
            .env_clear()
            .env("HOME", dir.path("home"))
            .env("XDG_CONFIG_HOME", dir.path("xdg"))
            // the editors' sed: NixOS keeps it outside /usr/bin, on the caller's PATH
            .env("PATH", format!("/usr/bin:/bin:{}", std::env::var("PATH").unwrap_or_default()))
            .env("POINTMAN_AGENT_CONFIG", dir.path("agent.toml"))
            .env("POINTMAN_AGENT_STATE", dir.path("state"))
            .env("POINTMAN_TOKEN", "person")
            .env("EDITOR", editor)
            .output()
            .unwrap();
        let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        (out.status.code().unwrap_or(-1), text(&out.stdout), text(&out.stderr))
    };
    let patches = || -> Vec<Value> {
        calls.lock().unwrap().iter().filter(|c| c["method"] == "PATCH").map(|c| c["body"].clone()).collect()
    };
    let file = |f: &str| std::fs::read_to_string(dir.path("xdg/pointman").join(f)).unwrap_or_default();

    let (code, out, err) = pointman(&["edit"], &unsets);
    assert_eq!(code, 0, "{out}{err}");
    assert_eq!(patches(), vec![json!({"version": 1, "values": {"app.panes.bar": null}})]);
    assert_eq!(config.lock().unwrap()["values"], json!({}), "taken off");
    assert!(file("app.toml").contains("# version 2 "), "{}", file("app.toml"));

    let (code, out, err) = pointman(&["edit", "--on", "mobile"], &sets);
    assert_eq!(code, 0, "{out}{err}");
    assert_eq!(patches()[1], json!({"version": 2, "values": {"app.panes.agents": false}, "on": "mobile"}));
    assert!(file("app.mobile.toml").contains("\n[panes]\nagents = false\n"), "{}", file("app.mobile.toml"));

    let calls = calls.lock().unwrap();
    let paths: std::collections::BTreeSet<String> =
        calls.iter().map(|c| format!("{} {}", c["method"].as_str().unwrap(), c["path"].as_str().unwrap())).collect();
    assert_eq!(
        paths.into_iter().collect::<Vec<_>>(),
        ["GET /v1/me/config?layers=true", "PATCH /v1/me/config"],
        "ConfigService's calls alone"
    );
}

/// `pointman config set|unset node.keep_awake.*` (MB-577, MB-781): this machine's node.toml, written without core,
/// which the node looks at every 2 s. HOME and XDG_CONFIG_HOME are the scratch folder.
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

    assert_eq!(ok(&["list", "node.keep_awake.mode"]), "node.keep_awake.mode = \"off\"  (default)\n", "no file: off");
    assert_eq!(ok(&["set", "node.keep_awake.mode", "Working"]), "node.keep_awake.mode = \"working\"\n");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("\n[keep_awake]\n") && text.contains("\nmode = \"working\"\n"), "{text}");
    let under = ok(&["list", "node.keep_awake"]);
    assert!(
        under.starts_with("node.keep_awake.mode = \"working\"\nnode.keep_awake.linger = \"10m\"  (default)\n")
            && under.ends_with("node.keep_awake.session.why  (not set)\n")
            && !under.contains("disk"),
        "a table lists its keys: {under}"
    );
    let docs = ok(&["list", "--docs", "node.keep_awake.mode"]);
    assert!(
        docs.starts_with("# When to keep this machine awake: off (the system decides)")
            && docs.ends_with(
                "#   takes:   off | working | always | schedule\n#   default: \"off\"\nnode.keep_awake.mode = \"working\"\n\n"
            ),
        "{docs}"
    );
    assert_eq!(ok(&["list", "--default", "node.keep_awake.mode"]), "node.keep_awake.mode = \"off\"\n");
    assert!(ok(&["list", "--default"]).contains("\nnode.keep_awake.mode = \"off\"\n"), "every key's default has it");

    let (code, _, err) = pointman(&["set", "node.keep_awake.mode", "maybe"]);
    assert!(code != 0 && err.contains("node.keep_awake.mode takes off, working, always or schedule"), "{err}");
    let (code, _, err) = pointman(&["set", "node.keep_awake", "true"]);
    assert!(code != 0 && err.contains("is the old form") && err.contains("mode = \"always\""), "the old way: {err}");
    let (code, _, err) = pointman(&["set", "node.keep_awake.mode", "always", "--on", "mobile"]);
    assert!(code != 0 && err.contains("unexpected argument '--on'"), "--on is for your app settings: {err}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text, "a refused set leaves the file");

    // every leaf of it, and a session that goes whole
    for (k, v, shown) in [
        ("linger", "1h30m", "\"1h30m\""),
        ("on_battery", "yes", "true"),
        ("stop_below_percent", "35", "35"),
        ("display", "true", "true"),
        ("session.awake", "true", "true"),
        ("session.until", "2026-11-01T09:00:00Z", "2026-11-01T09:00:00Z"),
        ("session.by", "@james", "\"james\""),
        ("session.why", "rendering", "\"rendering\""),
    ] {
        assert_eq!(ok(&["set", &format!("node.keep_awake.{k}"), v]), format!("node.keep_awake.{k} = {shown}\n"));
    }
    let windows =
        ok(&["set", "node.keep_awake.windows", r#"[{ days = ["mon", "fri"], from = "08:00", to = "23:00" }]"#]);
    assert!(windows.starts_with("node.keep_awake.windows = [") && windows.contains("\"08:00\""), "{windows}");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(
        text.contains("\n[[keep_awake.windows]]\ndays = [\"mon\", \"fri\"]\nfrom = \"08:00\"\nto = \"23:00\"\n"),
        "{text}"
    );
    assert!(text.contains("\n[keep_awake.session]\n"), "{text}");
    assert_eq!(ok(&["unset", "node.keep_awake.session"]), "node.keep_awake.session: unset\n");
    assert!(ok(&["list", "node.keep_awake.session"]).lines().all(|l| l.ends_with("(not set)")), "gone whole");
    let (code, _, err) = pointman(&["set", "node.keep_awake.session.until", "2026-11-01T09:00:00Z"]);
    assert!(code != 0 && err.contains("session.awake true"), "awake first: {err}");

    assert_eq!(ok(&["unset", "node.keep_awake.mode"]), "node.keep_awake.mode = off (the default)\n");
    assert!(std::fs::read_to_string(&file).unwrap().contains("\n# mode = \"off\"\n"));
    assert_eq!(ok(&["list", "node.keep_awake.mode"]), "node.keep_awake.mode = \"off\"  (default)\n");

    // it's a line in node.toml, which edit doesn't open
    let (code, _, err) = pointman(&["edit", "node.keep_awake.mode"]);
    assert!(code != 0 && err.contains("`pointman config set node.keep_awake.mode schedule`"), "{err}");

    // the disk's lines (MB-746): set beside keep_awake, which stays
    assert_eq!(ok(&["set", "node.disk_warn_gb", "5000"]), "node.disk_warn_gb = 5000\n");
    assert_eq!(ok(&["set", "node.keep_awake.mode", "always"]), "node.keep_awake.mode = \"always\"\n");
    assert_eq!(ok(&["set", "node.disk_fail_gb", "7.5"]), "node.disk_fail_gb = 7.5\n");
    let all = ok(&["list", "node"]);
    assert!(
        all.starts_with("node.disk_warn_gb = 5000\nnode.disk_fail_gb = 7.5\nnode.keep_awake.mode = \"always\"\n"),
        "each kept: {all}"
    );
    let json: serde_json::Value = serde_json::from_str(&ok(&["list", "--json", "node.disk_warn_gb"])).unwrap();
    assert_eq!(json, serde_json::json!({"node.disk_warn_gb": 5000}));
    let json: serde_json::Value = serde_json::from_str(&ok(&["list", "--json", "node.keep_awake.mode"])).unwrap();
    assert_eq!(json, serde_json::json!({"node.keep_awake.mode": "always"}));
    let (code, _, err) = pointman(&["set", "node.disk_warn_gb", "lots"]);
    assert!(code != 0 && err.contains("node.disk_warn_gb takes GB"), "{err}");
    assert_eq!(ok(&["unset", "node.disk_warn_gb"]), "node.disk_warn_gb = 50 (the default)\n");
    assert_eq!(ok(&["list", "node.disk_warn_gb"]), "node.disk_warn_gb = 50  (default)\n");
    assert_eq!(
        ok(&["list", "node.keep_awake.mode"]),
        "node.keep_awake.mode = \"always\"\n",
        "unsetting one keeps the rest"
    );
    let (code, _, err) = pointman(&["edit", "node.disk_fail_gb"]);
    assert!(code != 0 && err.contains("`pointman config set node.disk_fail_gb 20`"), "{err}");

    // a typo in the file is said, not read as off; so is the old bool, with its new form
    std::fs::write(&file, "keep_awak = true\n").unwrap();
    let (code, _, err) = pointman(&["list", "node.keep_awake.mode"]);
    assert!(code != 0 && err.contains("unknown field `keep_awak`"), "{err}");
    std::fs::write(&file, "keep_awake = true\n").unwrap();
    let (code, _, err) = pointman(&["list", "node.keep_awake.mode"]);
    assert!(code != 0 && err.contains("keep_awake = true is the old form"), "{err}");
}

/// `pointman config list node.*` from NodeSettings (MB-780, MB-781): each key, its notes, takes and default, as
/// the proto has them; the disk's two as they were before (origin/main's hand-written KEYS), keep_awake's table after.
#[test]
fn node_toml_lists_node_settings() {
    let dir = Scratch::new("nodelist");
    std::fs::create_dir_all(dir.path("home")).unwrap();
    let ok = |args: &[&str]| {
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
        assert!(out.status.success(), "pointman config {args:?}: {}{}", text(&out.stdout), text(&out.stderr));
        text(&out.stdout)
    };
    assert_eq!(ok(&["list", "node"]), NODE_DEFAULTS);
    assert_eq!(ok(&["list", "--docs", "node"]), DOCS);
    assert_eq!(ok(&["list", "--default", "node"]), DEFAULT_LIST);
    assert_eq!(ok(&["list", "--default", "--docs", "node"]), DEFAULT_DOCS);
    ok(&["set", "node.keep_awake.mode", "working"]);
    ok(&["set", "node.disk_warn_gb", "5000"]);
    assert_eq!(ok(&["list", "node"]), LIST_SET);
    assert_eq!(ok(&["list", "--docs", "node"]), DOCS_SET);
}

const NODE_DEFAULTS: &str = r#"node.disk_warn_gb = 50  (default)
node.disk_fail_gb = 20  (default)
node.keep_awake.mode = "off"  (default)
node.keep_awake.linger = "10m"  (default)
node.keep_awake.windows = []  (default)
node.keep_awake.on_battery = false  (default)
node.keep_awake.stop_below_percent = 20  (default)
node.keep_awake.display = false  (default)
node.keep_awake.session.awake  (not set)
node.keep_awake.session.until  (not set)
node.keep_awake.session.by  (not set)
node.keep_awake.session.why  (not set)
node.live_posts = true  (default)
node.calls_warm = "installed"  (default)
node.calls_pictures = "1m"  (default)
"#;

const DOCS: &str = r#"# Under this much room left on home's disk, a Needs you card for this machine's
# person, which names the folders that grew most (node health's `disk`). It
# clears 2 GB over it.
#
#   takes:   a number
node.disk_warn_gb = 50  (default)

# Under this much room left on home's disk, node health's `disk` part fails.
#
#   takes:   a number
node.disk_fail_gb = 20  (default)

# When to keep this machine awake: off (the system decides), working (while an
# agent run, an extension job or a call goes here, and `linger` after; a
# terminal counts for `linger` after its last input or output), always (while
# the node runs), or schedule (within `windows`).
#
#   takes:   off | working | always | schedule
node.keep_awake.mode = "off"  (default)

# How long working mode keeps it awake after the last work here ends.
#
#   takes:   a time: 90s, 10m, 1h30m
node.keep_awake.linger = "10m"  (default)

# When schedule mode keeps it awake, each `[[keep_awake.windows]]` a window in
# this machine's own time: `days = ["mon", "tue"]`, `from = "08:00"`, `to =
# "23:00"` (one that ends before it starts goes on past midnight).
#
#   takes:   TOML's inline tables, like [{ days = ["mon"], from = "08:00", to =
#            "23:00" }]; [] for none
node.keep_awake.windows = []  (default)

# Let the mode keep it awake on battery too (a session does anyway). Even then
# it stops below `stop_below_percent` and in Low Power Mode.
#
#   takes:   true or false
node.keep_awake.on_battery = false  (default)

# On battery, stop under this much charge left (a session started under it
# carries on).
#
#   takes:   a number from 0 to 100
node.keep_awake.stop_below_percent = 20  (default)

# Keep the display awake too, not only the machine.
#
#   takes:   true or false
node.keep_awake.display = false  (default)

# true: keep it awake; false: let it sleep, whatever the mode says.
#
#   takes:   true or false
node.keep_awake.session.awake  (not set)

# When it ends: a TOML date and time, `2026-11-01T09:00:00Z` (with no zone, this
# machine's). Unset: until it's removed.
#
#   takes:   a date and time: 2026-11-01T09:00:00Z
node.keep_awake.session.until  (not set)

# Who started it: a handle, `by = "james"`.
#
#   takes:   a handle: james
node.keep_awake.session.by  (not set)

# What for, in a few words.
#
#   takes:   a string
node.keep_awake.session.why  (not set)

# Show agents' posts as they write them: a Claude Code run here sends each
# post's words so far to the apps showing its thread. People may read words it
# then changes or never posts; false turns it off.
#
#   takes:   true or false
node.live_posts = true  (default)

# When the calls' engine starts with the node, so the first call here needn't
# wait for it: installed (when it has been downloaded here before), always
# (downloading it first, several GB), or never. Else it starts at the first call
# this node hosts. Read as the node starts.
#
#   takes:   installed | always | never
node.calls_warm = "installed"  (default)

# How often an agent in a call this node hosts is sent a new picture of a share
# that keeps changing: at most one this often, and never under 2 s. In between
# it's told the share changed, and can look. The first picture of a share goes
# at once. Pictures slow an agent's answers as a call goes on.
#
#   takes:   a time: 90s, 10m, 1h30m
node.calls_pictures = "1m"  (default)

"#;

const DEFAULT_LIST: &str = r#"node.disk_warn_gb = 50
node.disk_fail_gb = 20
node.keep_awake.mode = "off"
node.keep_awake.linger = "10m"
node.keep_awake.windows = []
node.keep_awake.on_battery = false
node.keep_awake.stop_below_percent = 20
node.keep_awake.display = false
node.keep_awake.session.awake  (not set)
node.keep_awake.session.until  (not set)
node.keep_awake.session.by  (not set)
node.keep_awake.session.why  (not set)
node.live_posts = true
node.calls_warm = "installed"
node.calls_pictures = "1m"
"#;

const DEFAULT_DOCS: &str = r#"# Under this much room left on home's disk, a Needs you card for this machine's
# person, which names the folders that grew most (node health's `disk`). It
# clears 2 GB over it.
#
#   takes:   a number
node.disk_warn_gb = 50

# Under this much room left on home's disk, node health's `disk` part fails.
#
#   takes:   a number
node.disk_fail_gb = 20

# When to keep this machine awake: off (the system decides), working (while an
# agent run, an extension job or a call goes here, and `linger` after; a
# terminal counts for `linger` after its last input or output), always (while
# the node runs), or schedule (within `windows`).
#
#   takes:   off | working | always | schedule
node.keep_awake.mode = "off"

# How long working mode keeps it awake after the last work here ends.
#
#   takes:   a time: 90s, 10m, 1h30m
node.keep_awake.linger = "10m"

# When schedule mode keeps it awake, each `[[keep_awake.windows]]` a window in
# this machine's own time: `days = ["mon", "tue"]`, `from = "08:00"`, `to =
# "23:00"` (one that ends before it starts goes on past midnight).
#
#   takes:   TOML's inline tables, like [{ days = ["mon"], from = "08:00", to =
#            "23:00" }]; [] for none
node.keep_awake.windows = []

# Let the mode keep it awake on battery too (a session does anyway). Even then
# it stops below `stop_below_percent` and in Low Power Mode.
#
#   takes:   true or false
node.keep_awake.on_battery = false

# On battery, stop under this much charge left (a session started under it
# carries on).
#
#   takes:   a number from 0 to 100
node.keep_awake.stop_below_percent = 20

# Keep the display awake too, not only the machine.
#
#   takes:   true or false
node.keep_awake.display = false

# true: keep it awake; false: let it sleep, whatever the mode says.
#
#   takes:   true or false
node.keep_awake.session.awake  (not set)

# When it ends: a TOML date and time, `2026-11-01T09:00:00Z` (with no zone, this
# machine's). Unset: until it's removed.
#
#   takes:   a date and time: 2026-11-01T09:00:00Z
node.keep_awake.session.until  (not set)

# Who started it: a handle, `by = "james"`.
#
#   takes:   a handle: james
node.keep_awake.session.by  (not set)

# What for, in a few words.
#
#   takes:   a string
node.keep_awake.session.why  (not set)

# Show agents' posts as they write them: a Claude Code run here sends each
# post's words so far to the apps showing its thread. People may read words it
# then changes or never posts; false turns it off.
#
#   takes:   true or false
node.live_posts = true

# When the calls' engine starts with the node, so the first call here needn't
# wait for it: installed (when it has been downloaded here before), always
# (downloading it first, several GB), or never. Else it starts at the first call
# this node hosts. Read as the node starts.
#
#   takes:   installed | always | never
node.calls_warm = "installed"

# How often an agent in a call this node hosts is sent a new picture of a share
# that keeps changing: at most one this often, and never under 2 s. In between
# it's told the share changed, and can look. The first picture of a share goes
# at once. Pictures slow an agent's answers as a call goes on.
#
#   takes:   a time: 90s, 10m, 1h30m
node.calls_pictures = "1m"

"#;

const LIST_SET: &str = r#"node.disk_warn_gb = 5000
node.disk_fail_gb = 20  (default)
node.keep_awake.mode = "working"
node.keep_awake.linger = "10m"  (default)
node.keep_awake.windows = []  (default)
node.keep_awake.on_battery = false  (default)
node.keep_awake.stop_below_percent = 20  (default)
node.keep_awake.display = false  (default)
node.keep_awake.session.awake  (not set)
node.keep_awake.session.until  (not set)
node.keep_awake.session.by  (not set)
node.keep_awake.session.why  (not set)
node.live_posts = true  (default)
node.calls_warm = "installed"  (default)
node.calls_pictures = "1m"  (default)
"#;

const DOCS_SET: &str = r#"# Under this much room left on home's disk, a Needs you card for this machine's
# person, which names the folders that grew most (node health's `disk`). It
# clears 2 GB over it.
#
#   takes:   a number
#   default: 50
node.disk_warn_gb = 5000

# Under this much room left on home's disk, node health's `disk` part fails.
#
#   takes:   a number
node.disk_fail_gb = 20  (default)

# When to keep this machine awake: off (the system decides), working (while an
# agent run, an extension job or a call goes here, and `linger` after; a
# terminal counts for `linger` after its last input or output), always (while
# the node runs), or schedule (within `windows`).
#
#   takes:   off | working | always | schedule
#   default: "off"
node.keep_awake.mode = "working"

# How long working mode keeps it awake after the last work here ends.
#
#   takes:   a time: 90s, 10m, 1h30m
node.keep_awake.linger = "10m"  (default)

# When schedule mode keeps it awake, each `[[keep_awake.windows]]` a window in
# this machine's own time: `days = ["mon", "tue"]`, `from = "08:00"`, `to =
# "23:00"` (one that ends before it starts goes on past midnight).
#
#   takes:   TOML's inline tables, like [{ days = ["mon"], from = "08:00", to =
#            "23:00" }]; [] for none
node.keep_awake.windows = []  (default)

# Let the mode keep it awake on battery too (a session does anyway). Even then
# it stops below `stop_below_percent` and in Low Power Mode.
#
#   takes:   true or false
node.keep_awake.on_battery = false  (default)

# On battery, stop under this much charge left (a session started under it
# carries on).
#
#   takes:   a number from 0 to 100
node.keep_awake.stop_below_percent = 20  (default)

# Keep the display awake too, not only the machine.
#
#   takes:   true or false
node.keep_awake.display = false  (default)

# true: keep it awake; false: let it sleep, whatever the mode says.
#
#   takes:   true or false
node.keep_awake.session.awake  (not set)

# When it ends: a TOML date and time, `2026-11-01T09:00:00Z` (with no zone, this
# machine's). Unset: until it's removed.
#
#   takes:   a date and time: 2026-11-01T09:00:00Z
node.keep_awake.session.until  (not set)

# Who started it: a handle, `by = "james"`.
#
#   takes:   a handle: james
node.keep_awake.session.by  (not set)

# What for, in a few words.
#
#   takes:   a string
node.keep_awake.session.why  (not set)

# Show agents' posts as they write them: a Claude Code run here sends each
# post's words so far to the apps showing its thread. People may read words it
# then changes or never posts; false turns it off.
#
#   takes:   true or false
node.live_posts = true  (default)

# When the calls' engine starts with the node, so the first call here needn't
# wait for it: installed (when it has been downloaded here before), always
# (downloading it first, several GB), or never. Else it starts at the first call
# this node hosts. Read as the node starts.
#
#   takes:   installed | always | never
node.calls_warm = "installed"  (default)

# How often an agent in a call this node hosts is sent a new picture of a share
# that keeps changing: at most one this often, and never under 2 s. In between
# it's told the share changed, and can look. The first picture of a share goes
# at once. Pictures slow an agent's answers as a call goes on.
#
#   takes:   a time: 90s, 10m, 1h30m
node.calls_pictures = "1m"  (default)

"#;
