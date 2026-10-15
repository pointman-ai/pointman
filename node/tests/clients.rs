//! Clients as extensions (James, thread 10399 [10869]): core's `extension.install` of codex has the node install its
//! own copy from npm, and core hears it in an update; `extension.remove` takes it away. A stand-in npm and a scratch
//! home only: no real client is installed, and nothing outside the scratch folder is touched.
mod mock;

use mock::{Ctl, Mock, Node, Opts, Scratch, TOKEN};
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;

/// npm as far as the node uses it: `install --global --prefix <prefix> … <pkg>@latest` puts the package's
/// package.json (version from `npm-version`) and a program linked into `<prefix>/bin`.
const NPM: &str = r#"#!/bin/sh
echo "$@" >> "$(dirname "$0")/npm-calls"
prefix="$4"; for a in "$@"; do pkg="$a"; done; pkg="${pkg%@latest}"
mkdir -p "$prefix/lib/node_modules/$pkg" "$prefix/bin"
printf '{"version": "%s"}' "$(cat "$(dirname "$0")/npm-version")" > "$prefix/lib/node_modules/$pkg/package.json"
printf '#!/bin/sh\necho stand-in\n' > "$prefix/lib/node_modules/$pkg/cli.js"
chmod +x "$prefix/lib/node_modules/$pkg/cli.js"
ln -sf "../lib/node_modules/$pkg/cli.js" "$prefix/bin/codex"
"#;

fn setup(dir: &Scratch) {
    for name in ["tools", "home", "state", "sdk"] {
        std::fs::create_dir_all(dir.path(name)).unwrap();
    }
    std::fs::write(dir.path("tools/npm"), NPM).unwrap();
    std::fs::set_permissions(dir.path("tools/npm"), std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(dir.path("tools/npm-version"), "0.150.0").unwrap();
    std::fs::write(dir.path("agent.toml"), format!("extensions_dir = \"{}\"\n", dir.path("ext").display())).unwrap();
    // an allowlist from before: its clients do nothing, and the node says so
    std::fs::write(dir.path("allow.toml"), "folders = []\nclients = [\"claude\"]\n").unwrap();
}

fn start(dir: &Scratch, core: &Mock) -> Node {
    let tools = dir.path("tools");
    Node::start_with_env(
        dir,
        &core.url(),
        TOKEN,
        &[
            "--extensions",
            "--machine",
            "studio",
            "--config",
            dir.path("agent.toml").to_str().unwrap(),
            "--allow-file",
            dir.path("allow.toml").to_str().unwrap(),
            "--health-tools",
            tools.to_str().unwrap(),
        ],
        &[
            ("HOME", &dir.path("home")),
            ("POINTMAN_AGENT_STATE", &dir.path("state")),
            ("POINTMAN_EXTENSIONS_SDK", &dir.path("sdk")),
        ],
    )
}

/// A job sent to the node, and how it ended (its report's body), with the `update` frames that came while it ran:
/// the node tells core its clients before it reports the job.
async fn job(
    core: &mut Mock,
    node: &Node,
    ctl: &tokio::sync::mpsc::UnboundedSender<Ctl>,
    id: u64,
    kind: &str,
    params: Value,
) -> (Value, Vec<Value>) {
    ctl.send(Ctl::Send(json!({"t": "command", "id": id, "kind": kind, "params": params}))).unwrap();
    let path = format!("/v1/node/requests/{id}");
    let mut updates = vec![];
    let ended = core
        .wait(60.0, |e| match e {
            mock::Event::Frame { frame, .. } if frame["t"] == "update" => {
                updates.push(frame);
                None
            }
            mock::Event::Frame { frame, .. }
                if frame["t"] == "call"
                    && frame["path"] == path.as_str()
                    && matches!(frame["body"]["status"].as_str(), Some("done" | "failed")) =>
            {
                Some(frame["body"].clone())
            }
            _ => None,
        })
        .await;
    (ended.unwrap_or_else(|| panic!("no end for {kind}:\n{}", node.log_text())), updates)
}

fn last_clients(updates: &[Value]) -> Value {
    updates.iter().rev().map(|u| u["clients"].clone()).next().unwrap_or(Value::Null)
}

#[tokio::test]
async fn pm_add_codex_installs_the_nodes_own_copy_and_core_hears_it() {
    let dir = Scratch::new("clients");
    setup(&dir);
    let mut core = Mock::start(Opts::default()).await;
    let node = start(&dir, &core);
    let (_, hello, _, ctl) = core.hello(10.0).await.unwrap_or_else(|| panic!("no hello:\n{}", node.log_text()));
    // none here yet, and it says so (an older node leaves `clients` out)
    assert_eq!(hello["clients"], json!([]), "{hello}");
    // the apps' installs are taken once its extensions are up
    let takes = |f: &Value| f["kinds"].as_array().is_some_and(|k| k.iter().any(|k| k == "extension.install"));
    core.wait(10.0, |e| match e {
        mock::Event::Frame { frame, .. } if frame["t"] == "update" && takes(&frame) => Some(()),
        _ => None,
    })
    .await
    .unwrap_or_else(|| panic!("never took extension.install:\n{}", node.log_text()));

    // core's install: the node's own copy, from npm, in the node's folder
    let (done, updates) = job(&mut core, &node, &ctl, 801, "extension.install", json!({"id": "codex"})).await;
    assert_eq!(
        (done["status"].as_str(), done["message"].as_str()),
        (Some("done"), Some("Codex CLI 0.150.0 installed on studio, in ~/.local/share/message-board/clients/codex"))
    );
    let prefix = dir.path("home/.local/share/message-board/clients/codex");
    let calls = std::fs::read_to_string(dir.path("tools/npm-calls")).unwrap();
    assert_eq!(
        calls.trim(),
        format!(
            "install --global --prefix {} --no-fund --no-audit --loglevel=error @openai/codex@latest",
            prefix.display()
        )
    );
    // core heard before the job's end
    assert_eq!(
        last_clients(&updates),
        json!([{"id": "codex", "version": "0.150.0", "how": "pointman"}]),
        "{updates:?}"
    );

    // a version isn't something a client keeps to
    let (refused, _) =
        job(&mut core, &node, &ctl, 802, "extension.install", json!({"id": "codex", "want": ">=1"})).await;
    assert_eq!(refused["status"], "failed");
    assert_eq!(refused["message"], "a client is installed at npm's newest: `pm add codex`, with no version");

    // removed: its folder goes, and core hears it's gone
    let (gone, updates) = job(&mut core, &node, &ctl, 803, "extension.remove", json!({"id": "codex"})).await;
    assert_eq!(
        (gone["status"].as_str(), gone["message"].as_str()),
        (Some("done"), Some("Codex CLI is gone from studio"))
    );
    assert!(!prefix.exists());
    assert_eq!(last_clients(&updates), json!([]), "{updates:?}");

    // the old allowlist's clients line, said once in the node's log
    let log = node.log_text();
    assert!(log.contains("`clients = [\"claude\"]` in") && log.contains("does nothing now"), "{log}");
}
