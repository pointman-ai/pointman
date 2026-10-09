//! MB-379: `pointman core token | ext`, native, the real binary against a stand-in core, with cli.py's
//! printed lines; `token keep | forget` with a stand-in `security` (a file for the Keychain), never the
//! real one; and core's own commands, which only say where they run, with nothing handed to Python.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

const TOKEN: &str = "machine-token";
const PERSON: &str = "person-token";

#[derive(Debug, Clone)]
struct Got {
    method: String,
    path: String,
    auth: String,
    body: Value,
}

/// A stand-in core on 127.0.0.1 that answers each request with the next (status, body) in order.
struct Core {
    url: String,
    got: Arc<Mutex<Vec<Got>>>,
}

impl Core {
    fn start(answers: Vec<(u16, Value)>) -> Core {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let got = Arc::new(Mutex::new(vec![]));
        let seen = got.clone();
        std::thread::spawn(move || {
            for (stream, (status, answer)) in listener.incoming().zip(answers) {
                let mut stream = stream.unwrap();
                let mut r = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                let mut parts = line.split_whitespace();
                let (method, path) = (parts.next().unwrap().to_string(), parts.next().unwrap().to_string());
                let (mut len, mut auth) = (0usize, String::new());
                loop {
                    let mut h = String::new();
                    r.read_line(&mut h).unwrap();
                    if h.trim().is_empty() {
                        break;
                    }
                    let (k, v) = h.split_once(':').unwrap();
                    match k.to_ascii_lowercase().as_str() {
                        "content-length" => len = v.trim().parse().unwrap(),
                        "authorization" => auth = v.trim().to_string(),
                        _ => {}
                    }
                }
                let mut buf = vec![0; len];
                r.read_exact(&mut buf).unwrap();
                let body = serde_json::from_slice(&buf).unwrap_or(Value::Null);
                seen.lock().unwrap().push(Got { method, path, auth, body });
                let out = answer.to_string();
                write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}",
                    out.len()
                )
                .unwrap();
            }
        });
        Core { url, got }
    }

    fn got(&self) -> Vec<Got> {
        self.got.lock().unwrap().clone()
    }

    fn calls(&self) -> Vec<String> {
        self.got().iter().map(|g| format!("{} {}", g.method, g.path)).collect()
    }
}

/// A folder of its own for one test: agent.toml pointing at `core` (keeping the person's token when
/// `admin` is), and a bin with only a stand-in `security`, which keeps "the Keychain" in bin/kept and
/// writes down its arguments (bin/security.args) and what came in on `-i` (bin/security.input).
fn scratch(name: &str, core: &Core, admin: bool) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pointman-core-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    let admin = if admin { format!("admin_token = \"{PERSON}\"\n") } else { String::new() };
    std::fs::write(
        dir.join("agent.toml"),
        format!("server = \"{}\"\ntoken = \"{TOKEN}\"\n{admin}root = \"~\"\nname = \"studio\"\n", core.url),
    )
    .unwrap();
    let security = dir.join("bin/security");
    std::fs::write(
        &security,
        r#"#!/bin/sh
d=${0%/*}
echo "$*" >> "$d/security.args"
case "$1" in
  -i) line=$(cat); printf '%s\n' "$line" >> "$d/security.input"; printf '%s' "${line##*-w }" > "$d/kept"; exit 0 ;;
  find-generic-password) [ -f "$d/kept" ] || exit 44; case "$*" in *" -w") cat "$d/kept"; echo ;; esac; exit 0 ;;
  delete-generic-password) [ -f "$d/kept" ] || exit 44; rm "$d/kept"; exit 0 ;;
esac
exit 1
"#,
    )
    .unwrap();
    std::fs::set_permissions(&security, std::fs::Permissions::from_mode(0o755)).unwrap();
    // a Python CLI that would leave a mark if anything were handed to it
    let py = dir.join("bin/pointman-py");
    std::fs::write(&py, format!("#!/bin/sh\necho \"$@\" > {}\n", dir.join("PYTHON-RAN").display())).unwrap();
    std::fs::set_permissions(&py, std::fs::Permissions::from_mode(0o755)).unwrap();
    dir
}

/// The binary in `dir`'s world (its PATH: the stand-ins, then /bin), with `stdin` piped in.
fn pointman(dir: &Path, args: &[&str], stdin: &str) -> std::process::Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_pointman"))
        .args(args)
        .env_clear()
        .env("HOME", dir)
        .env("PATH", format!("{}:/bin", dir.join("bin").display()))
        .env("TZ", "UTC")
        .env("POINTMAN_AGENT_CONFIG", dir.join("agent.toml"))
        .env("POINTMAN_PYTHON_CLI", dir.join("bin/pointman-py"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
    child.wait_with_output().unwrap()
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn me() -> (u16, Value) {
    (200, json!({"handle": "james", "workspaces": [{"id": "ws_1"}]}))
}

#[test]
fn tokens_are_made_listed_and_revoked_as_you() {
    let core = Core::start(vec![
        (200, json!({"token": "mbt_studio"})),
        (200, json!({"token": "mbt_tv"})),
        (
            200,
            json!([
                {"name": "iphone", "role": "member", "last_used": 1_791_214_812.25, "created_at": 1, "handle": "james"},
                {"name": "studio", "role": "daemon", "last_used": null, "created_at": 2, "handle": null}
            ]),
        ),
        (200, json!({"revoked": 2})),
        (403, json!({"error": {"code": "forbidden", "message": "admins only"}})),
    ]);
    let dir = scratch("tokens", &core, true);

    let out = pointman(&dir, &["core", "token", "create", "studio", "--role", "daemon", "--member", "studio"], "");
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "token 'studio' (daemon):\n  mbt_studio\n");

    // a viewer's with --url: its pairing link and QR code too
    let out = pointman(&dir, &["core", "token", "create", "tv", "--role", "viewer", "--url", "https://b.example"], "");
    assert!(out.status.success(), "{}", text(&out.stderr));
    let said = text(&out.stdout);
    let link = "pointman://pair?url=https%3A%2F%2Fb.example&token=mbt_tv&name=tv";
    assert!(said.starts_with(&format!("token 'tv' (viewer):\n  mbt_tv\n\npairing link:\n  {link}\n\n")), "{said}");
    assert!(said.contains('█') && said.contains('▀'), "{said}");

    let out = pointman(&dir, &["core", "token", "list"], "");
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        format!(
            "{:<20} @{:<14} {:<8} last used 2026-10-05 15:40\n{:<20} @{:<14} {:<8} last used never\n",
            "iphone", "james", "member", "studio", "?", "daemon"
        )
    );

    let out = pointman(&dir, &["core", "token", "revoke", "iphone-old"], "");
    assert_eq!(text(&out.stdout), "revoked 2 token(s) named 'iphone-old'\n");

    let out = pointman(&dir, &["core", "token", "revoke", "x"], "");
    assert!(!out.status.success() && text(&out.stderr).contains("server: admins only"), "{}", text(&out.stderr));

    let got = core.got();
    assert_eq!(
        core.calls(),
        [
            "POST /v1/admin/tokens",
            "POST /v1/admin/tokens",
            "GET /v1/admin/tokens",
            "DELETE /v1/admin/tokens/iphone-old",
            "DELETE /v1/admin/tokens/x"
        ]
    );
    assert!(got.iter().all(|g| g.auth == format!("Bearer {PERSON}")), "as you: {got:?}");
    assert_eq!(got[0].body, json!({"name": "studio", "role": "daemon", "member": "studio"}));
    assert_eq!(got[1].body, json!({"name": "tv", "role": "viewer", "member": null}));
    assert!(!dir.join("PYTHON-RAN").exists());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_new_token_is_an_iphones_member_token_by_default() {
    let core = Core::start(vec![(200, json!({"token": "mbt_p"}))]);
    let dir = scratch("default", &core, true);
    let out = pointman(&dir, &["core", "token", "create"], "");
    assert!(out.status.success(), "{}", text(&out.stderr));
    // a member's, but no --url: no pairing link
    assert_eq!(text(&out.stdout), "token 'iphone' (member):\n  mbt_p\n");
    assert_eq!(core.got()[0].body, json!({"name": "iphone", "role": "member", "member": null}));
    let out = pointman(&dir, &["core", "token", "create", "x", "--role", "owner"], "");
    assert_eq!(out.status.code(), Some(2), "clap refuses a role cli.py didn't have: {}", text(&out.stderr));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn the_catalogue_is_listed_and_one_removed_as_you() {
    let core = Core::start(vec![
        me(),
        (
            200,
            json!([
                {"id": "rota", "name": "Rota", "version": "0.9.1", "runs_in": "node", "state": "ready",
                 "source": {"repo": "pointman-ai/mb-rota", "tag": "v0.9.1", "commit": "0123456789abcdef"},
                 "nodes": [{"machine": "mac-m4", "state": "running"}, {"machine": null, "state": "running"}]},
                {"id": "github", "name": "GitHub", "version": "1.0.0", "runs_in": "core", "state": "ready", "nodes": []}
            ]),
        ),
        me(),
        (200, json!([])),
        me(),
        (200, json!({"removed": "rota", "versions": 3})),
        me(),
        (404, json!({"error": {"code": "not_found", "message": "no such extension"}})),
    ]);
    let dir = scratch("ext", &core, true);
    let out = pointman(&dir, &["core", "ext", "list"], "");
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        format!(
            "  {:<14} {:<10} pointman-ai/mb-rota v0.9.1 (0123456)  on mac-m4, ?\n  {:<14} {:<10} core\n",
            "rota", "0.9.1", "github", "1.0.0"
        )
    );
    assert_eq!(text(&pointman(&dir, &["core", "ext", "list"], "").stdout), "  nothing yet\n");
    let out = pointman(&dir, &["core", "ext", "remove", "rota"], "");
    assert_eq!(text(&out.stdout), "rota is out of the catalogue (3 version(s)); machines keep what they have\n");
    let out = pointman(&dir, &["core", "ext", "remove", "nope"], "");
    assert!(!out.status.success() && text(&out.stderr).contains("server: no such extension"));
    assert_eq!(
        core.calls(),
        [
            "GET /v1/me",
            "GET /v1/workspaces/ws_1/extensions",
            "GET /v1/me",
            "GET /v1/workspaces/ws_1/extensions",
            "GET /v1/me",
            "DELETE /v1/workspaces/ws_1/extensions/rota",
            "GET /v1/me",
            "DELETE /v1/workspaces/ws_1/extensions/nope"
        ]
    );
    assert!(core.got().iter().all(|g| g.auth == format!("Bearer {PERSON}")));
    std::fs::remove_dir_all(&dir).ok();
}

/// keep moves agent.toml's admin_token into the Keychain through `security -i`'s input (never its
/// arguments), commands that act as you then read it from there, forget takes it out, and keep with no
/// admin_token reads a pipe.
#[cfg(target_os = "macos")]
#[test]
fn keep_and_forget_your_token_in_the_keychain() {
    let core = Core::start(vec![me(), (200, json!([]))]);
    let dir = scratch("keep", &core, true);
    let bin = dir.join("bin");
    let toml = dir.join("agent.toml");
    let read = |f: &str| std::fs::read_to_string(bin.join(f)).unwrap_or_default();

    let out = pointman(&dir, &["core", "token", "keep"], "");
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        format!(
            "moved admin_token from {} into the Keychain\nCommands that act as you now ask macOS first: click Allow \
             when it's you, never Always Allow.\n",
            toml.display()
        )
    );
    assert_eq!(read("kept"), PERSON);
    assert_eq!(
        read("security.input"),
        format!("add-generic-password -s ai.pointman.person -a {} -T \"\" -w {PERSON}\n", core.url)
    );
    assert!(!read("security.args").contains(PERSON), "never in its arguments: {}", read("security.args"));
    let left = std::fs::read_to_string(&toml).unwrap();
    assert_eq!(left, format!("server = \"{}\"\ntoken = \"{TOKEN}\"\nroot = \"~\"\nname = \"studio\"\n", core.url));

    // now a command that acts as you asks the Keychain (macOS would ask the person)
    let out = pointman(&dir, &["core", "ext", "list"], "");
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(text(&out.stderr).contains("macOS will ask"), "{}", text(&out.stderr));
    assert!(core.got().iter().all(|g| g.auth == format!("Bearer {PERSON}")));

    let out = pointman(&dir, &["core", "token", "forget"], "");
    assert_eq!(text(&out.stdout), "taken out of the Keychain\n");
    assert!(!bin.join("kept").exists());
    let out = pointman(&dir, &["core", "token", "forget"], "");
    assert_eq!(text(&out.stdout), "there was no token in the Keychain\n");

    // no admin_token left: keep takes it from a pipe, or refuses none, or one it can't pass on safely
    let out = pointman(&dir, &["core", "token", "keep"], "mbp_piped-1\n");
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(text(&out.stdout).starts_with("kept in the Keychain\n"), "{}", text(&out.stdout));
    assert_eq!(read("kept"), "mbp_piped-1");
    let out = pointman(&dir, &["core", "token", "keep"], "");
    assert!(!out.status.success() && text(&out.stderr).contains("no token given"), "{}", text(&out.stderr));
    let out = pointman(&dir, &["core", "token", "keep"], "two words\n");
    assert!(!out.status.success() && text(&out.stderr).contains("characters the Keychain step can't take"));
    assert_eq!(read("kept"), "mbp_piped-1", "left as it was");
    assert!(!read("security.args").contains("two words"));
    std::fs::remove_dir_all(&dir).ok();
}

#[cfg(not(target_os = "macos"))]
#[test]
fn the_keychain_is_a_macs() {
    let core = Core::start(vec![]);
    let dir = scratch("keep", &core, true);
    for verb in ["keep", "forget"] {
        let out = pointman(&dir, &["core", "token", verb], "");
        assert!(!out.status.success() && text(&out.stderr).contains("the Keychain is on a Mac"));
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// Core's own commands need its data: each says where it runs, and nothing reaches Python or core.
#[test]
fn cores_own_commands_say_where_they_run() {
    let core = Core::start(vec![]);
    let dir = scratch("own", &core, true);
    for (args, cmd) in [
        (&["core", "serve", "--port", "8787"][..], "core serve"),
        (&["core", "backup", "--keep", "60"], "core backup"),
        (&["core", "db", "migrate-to-postgres", "postgresql://x/y"], "core db"),
        (&["core", "storage", "stats"], "core storage"),
        (&["core", "setup-local", "--root", "/x"], "core setup-local"),
        (&["core", "token", "device", "iPhone"], "core token device"),
        (&["launchd", "install"], "launchd"),
    ] {
        let out = pointman(&dir, args, "");
        let err = text(&out.stderr);
        assert!(!out.status.success(), "{args:?}");
        assert!(
            err.contains(&format!(
                "`pointman {cmd}` runs where core is: on its server, or as `uv run pointman {cmd} …`"
            )),
            "{args:?}: {err}"
        );
    }
    let out = pointman(&dir, &["core", "nope"], "");
    assert!(!out.status.success() && text(&out.stderr).contains("no command `core nope`"), "{}", text(&out.stderr));
    let help = text(&pointman(&dir, &["core", "--help"], "").stdout);
    for verb in ["token", "ext"] {
        assert!(help.lines().any(|l| l.trim_start().starts_with(verb)), "{verb} in:\n{help}");
    }
    assert!(help.contains("run where core is"), "{help}");
    assert!(!dir.join("PYTHON-RAN").exists() && core.calls().is_empty());
    std::fs::remove_dir_all(&dir).ok();
}
