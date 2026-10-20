//! `pointman secrets add | list | remove | allow | disallow` (P4, MB-333): the vault as you, as the
//! Python `cmd_secrets` did (James, thread 2255 [3329]–[3333]; allow and disallow MB-243) and `/secrets`
//! does in the apps (`get`, which only posts a pointer, is slash.rs's). `add` seals the value here, to
//! each approved machine's key, as the apps do (Support/Secrets.swift), so core only ever holds sealed
//! copies. `run`, how an agent uses one, is vault.rs. Nothing here prints a value or puts one in an error.

use std::io::{IsTerminal, Read};
use std::sync::OnceLock;

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use zeroize::Zeroizing;

use super::api::{self, Card, Core};
use super::health::encode;

#[derive(clap::Args)]
pub struct AddArgs {
    /// Like GRAFANA_API_KEY: the variable a command gets it as
    pub name: String,
    /// Left out, it's asked for (not shown) or read from a pipe
    pub value: Option<String>,
    /// An agent that may use it (again for more)
    #[arg(long, value_name = "@HANDLE")]
    pub access: Vec<String>,
    /// What it's for
    #[arg(long)]
    pub note: Option<String>,
    /// Say it in this thread too, as `/secrets add NAME pointman://secret/NAME` (the thread's number)
    #[arg(long)]
    pub thread: Option<String>,
}

#[derive(clap::Args)]
pub struct WhoArgs {
    pub name: String,
    #[arg(value_name = "@HANDLE", required = true)]
    pub who: Vec<String>,
}

/// A new version of `name`: core says which machines to seal it to, with their approved keys; it's
/// sealed here to each (the vault's v1 format, bound to the version's number) and only the sealed
/// copies go back.
/// `add`, once you approve it on your device. A value given on the command line never goes on the card. Then it's
/// said as /secrets add says it, by its pointer (`/secrets add NAME pointman://secret/NAME`; thread 7431 [13774]),
/// in `--thread` if there's one.
pub fn add(board: &super::Board, a: AddArgs) -> Result<()> {
    let said = super::slash::secrets_add(&a.name, a.thread.as_deref())?;
    let value = value(a.value)?;
    if value.is_empty() {
        bail!("pointman secrets add: no value, so nothing stored");
    }
    // core runs a card's /secrets add only when the card names it (`Run /secrets …`)
    let card = Card::new(format!("Run /secrets add {}: a new version of it, its value sealed here", a.name), 3)
        .route("POST", "/v1/workspaces/{ws}/secrets")
        .route("PUT", "/v1/workspaces/{ws}/secrets/{secret}/seals")
        .route("POST", "/v1/workspaces/{ws}/commands/run")
        .command(super::command_line_hiding(value.as_str()));
    let core = board.as_person(card)?;
    let core = &core;
    let ws = api::workspace(core)?;
    let access: Vec<&str> = a.access.iter().map(|h| h.trim_start_matches('@')).collect();
    println!("{}", store(core, &ws, &a.name, value, &access, a.note.as_deref())?);
    let answer = super::slash::send(core, &said.text, said.thread.as_deref())
        .map_err(|e| anyhow!("it's stored, but `{}` wasn't taken: {e:#}", said.text))?;
    if said.thread.is_some() {
        println!("{}", super::slash::said(&answer));
    }
    Ok(())
}

/// `add`'s work, which `mcp-servers import` does too: a new version of `name` in workspace `ws`, sealed
/// here, and the line that says so (never the value).
pub fn store(
    core: &Core,
    ws: &str,
    name: &str,
    value: Zeroizing<String>,
    access: &[&str],
    note: Option<&str>,
) -> Result<String> {
    let mut body = json!({"name": name, "access": access});
    if let Some(note) = note.filter(|n| !n.is_empty()) {
        body["note"] = json!(note);
    }
    let made = core.post(&format!("/v1/workspaces/{ws}/secrets"), &body)?;
    let id = made["id"].as_str().unwrap_or_default();
    let Some(number) = id.rsplit('_').next().and_then(|n| n.parse::<i64>().ok()) else {
        bail!("core's answer has no version id to seal to ({id:?})")
    };
    // the apps' payload: one variable, as a .env line holds it
    let payload = env_payload(name, &value)?;
    drop(value);
    let (mut seals, mut machines) = (vec![], vec![]);
    for t in made["seal_to"].as_array().map(Vec::as_slice).unwrap_or_default() {
        let machine = t["machine"].as_str().unwrap_or_default();
        let sealed = pointman_vault::seal(&payload, t["key"].as_str().unwrap_or_default(), number, false)
            .map_err(|e| anyhow!("sealing it to {machine}'s key: {e}"))?;
        seals.push(json!({"machine": machine, "sealed": sealed}));
        machines.push(machine);
    }
    drop(payload);
    core.call("PUT", &format!("/v1/workspaces/{ws}/secrets/{}/seals", encode(id)), Some(&json!({"seals": seals})))?;
    Ok(format!(
        "Stored {} (version {}), sealed to {}. Core never had the value.",
        made["item"].as_str().unwrap_or(name),
        made["version"].as_i64().map(|v| v.to_string()).unwrap_or_else(|| "?".into()),
        machines.join(", ")
    ))
}

pub fn list_card() -> Card {
    Card::new("List the workspace's secrets (never their values)", 1).route("GET", "/v1/workspaces/{ws}/secrets")
}

pub fn remove_card(name: &str) -> Card {
    Card::new(format!("Remove the secret {name}"), 1).route("POST", "/v1/workspaces/{ws}/secrets/{name}/revoke")
}

/// `allow` (`on`) or `disallow`: a call for each agent.
pub fn access_card(name: &str, who: &[String], on: bool) -> Card {
    let (verb, method) = if on { ("Let", "PUT") } else { ("Stop", "DELETE") };
    let who: Vec<String> = who.iter().map(|h| format!("@{}", h.trim_start_matches('@'))).collect();
    let what = if on { format!("use the secret {name}") } else { format!("using the secret {name}") };
    Card::new(format!("{verb} {} {what}", who.join(", ")), who.len() as u32)
        .route(method, "/v1/workspaces/{ws}/secrets/{name}/access/{handle}")
}

pub fn list(core: &Core) -> Result<()> {
    let ws = api::workspace(core)?;
    let items = core.get(&format!("/v1/workspaces/{ws}/secrets"))?;
    let lines = lines(items.as_array().map(Vec::as_slice).unwrap_or_default());
    println!("{}", if lines.is_empty() { "no secrets yet".to_string() } else { lines.join("\n") });
    Ok(())
}

/// Each item, its version, who may use it and where it can be opened (never a value).
fn lines(items: &[Value]) -> Vec<String> {
    items
        .iter()
        .map(|i| {
            let version = i["version"].as_i64().filter(|v| *v != 0).map(|v| v.to_string()).unwrap_or("?".into());
            let access = handles(&i["access"]);
            let machines: Vec<&str> =
                i["machines"].as_array().map(|m| m.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
            format!(
                "{:<28} v{version}  for {}{}",
                i["name"].as_str().unwrap_or_default(),
                if access.is_empty() { "nobody" } else { &access },
                if machines.is_empty() {
                    "  (not sealed yet)".to_string()
                } else {
                    format!("  on {}", machines.join(", "))
                }
            )
        })
        .collect()
}

/// `["james", "scene"]` as `@james, @scene`.
fn handles(v: &Value) -> String {
    let all: Vec<String> =
        v.as_array().map(|a| a.iter().filter_map(Value::as_str).map(|h| format!("@{h}")).collect()).unwrap_or_default();
    all.join(", ")
}

pub fn remove(core: &Core, name: &str) -> Result<()> {
    let ws = api::workspace(core)?;
    let saved = core.call("POST", &format!("/v1/workspaces/{ws}/secrets/{}/revoke", encode(name)), None)?;
    let saved: Vec<&str> = saved.as_array().map(|s| s.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    println!(
        "Removed {name}: nothing can use it any more.{}",
        if saved.is_empty() { String::new() } else { format!(" Copies were saved as files at: {}", saved.join(", ")) }
    );
    Ok(())
}

/// Put each of `who` on the item's list (`allow`), or take them off: what the list is after.
pub fn access(core: &Core, name: &str, who: &[String], allow: bool) -> Result<()> {
    let ws = api::workspace(core)?;
    let mut item = Value::Null;
    for h in who {
        let path = format!("/v1/workspaces/{ws}/secrets/{}/access/{}", encode(name), encode(h.trim_start_matches('@')));
        item = core.call(if allow { "PUT" } else { "DELETE" }, &path, None)?;
    }
    let who: Vec<String> = who.iter().map(|h| format!("@{}", h.trim_start_matches('@'))).collect();
    println!(
        "{} {} {name}. It's for {} now.{}",
        who.join(", "),
        if allow { "may use" } else { "can no longer use" },
        handles(&item["access"]),
        if allow {
            " Tell an agent in its thread (or post `/secrets allow` there, which @mentions it) so it knows."
        } else {
            ""
        }
    );
    Ok(())
}

/// What `add` stores: the value given, else what's piped in (less the newline `echo` adds), else asked
/// for without showing it.
fn value(given: Option<String>) -> Result<Zeroizing<String>> {
    if let Some(v) = given {
        return Ok(Zeroizing::new(v));
    }
    let stdin = std::io::stdin();
    if !stdin.is_terminal() {
        // room for the largest secret up front, so no copy is left behind as it grows
        let mut v = Zeroizing::new(String::with_capacity(pointman_vault::MAX_BYTES as usize + 1));
        stdin.lock().read_to_string(&mut v)?;
        if v.ends_with('\n') {
            v.pop();
        }
        return Ok(v);
    }
    ask_hidden("value (not shown): ")
}

/// `{"kind":"env","vars":{NAME:value}}`, written straight into memory that's wiped when dropped.
fn env_payload(name: &str, value: &str) -> Result<Zeroizing<Vec<u8>>> {
    let mut out = Zeroizing::new(Vec::with_capacity(32 + 6 * (name.len() + value.len())));
    out.extend_from_slice(br#"{"kind":"env","vars":{"#);
    serde_json::to_writer(&mut *out, name)?;
    out.push(b':');
    serde_json::to_writer(&mut *out, value)?;
    out.extend_from_slice(b"}}");
    Ok(out)
}

/// The terminal's settings while echo is off, put back if Ctrl-C (or a kill) comes first.
static TYPING: OnceLock<(libc::c_int, libc::termios)> = OnceLock::new();

extern "C" fn put_back(sig: libc::c_int) {
    if let Some((fd, was)) = TYPING.get() {
        unsafe { libc::tcsetattr(*fd, libc::TCSANOW, was) };
    }
    unsafe {
        libc::signal(sig, libc::SIG_DFL);
        libc::raise(sig);
    }
}

/// A line typed in the terminal without echo, as Python's getpass reads it.
fn ask_hidden(prompt: &str) -> Result<Zeroizing<String>> {
    use std::io::{BufRead, Write};
    use std::os::fd::AsRawFd;
    let tty = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/tty")
        .map_err(|e| anyhow!("no terminal to ask for the value in: {e}"))?;
    let fd = tty.as_raw_fd();
    let mut was: libc::termios = unsafe { std::mem::zeroed() };
    if unsafe { libc::tcgetattr(fd, &mut was) } != 0 {
        bail!("no terminal to ask for the value in");
    }
    let _ = TYPING.set((fd, was));
    let handler = put_back as extern "C" fn(libc::c_int) as libc::sighandler_t;
    unsafe {
        libc::signal(libc::SIGINT, handler);
        libc::signal(libc::SIGTERM, handler);
    }
    let mut quiet = was;
    quiet.c_lflag &= !libc::ECHO;
    write!(&tty, "{prompt}")?;
    unsafe { libc::tcsetattr(fd, libc::TCSAFLUSH, &quiet) };
    let mut line = Zeroizing::new(String::with_capacity(pointman_vault::MAX_BYTES as usize + 1));
    let read = std::io::BufReader::new(&tty).read_line(&mut line);
    unsafe { libc::tcsetattr(fd, libc::TCSAFLUSH, &was) };
    writeln!(&tty).ok();
    read?;
    if line.ends_with('\n') {
        line.pop();
    }
    Ok(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_as_python_printed_them() {
        let items = vec![
            json!({"name": "GRAFANA_API_KEY", "version": 1, "access": ["james", "scene"], "machines": ["studio"]}),
            json!({"name": "UNSEALED", "version": 2, "access": [], "machines": []}),
            json!({"name": "ODD", "version": null}),
        ];
        assert_eq!(
            lines(&items),
            [
                "GRAFANA_API_KEY              v1  for @james, @scene  on studio",
                "UNSEALED                     v2  for nobody  (not sealed yet)",
                "ODD                          v?  for nobody  (not sealed yet)",
            ]
        );
    }

    #[test]
    fn the_apps_payload_and_its_seal() {
        let p = env_payload("API_KEY", "a \"quoted\" välue\\").unwrap();
        assert_eq!(std::str::from_utf8(&p).unwrap(), r#"{"kind":"env","vars":{"API_KEY":"a \"quoted\" välue\\"}}"#);
        let dir = std::env::temp_dir().join(format!("pointman-p4-seal-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let key = pointman_vault::MachineKey::load(&dir.join("secret.key")).unwrap();
        let sealed = pointman_vault::seal(&p, &key.public_key(), 7, false).unwrap();
        assert!(!base64_decodes_to_age(&sealed), "v1, as Python's CLI and the apps seal");
        let opened = pointman_vault::unseal(&sealed, &key, 7).unwrap();
        assert_eq!(pointman_vault::environment(&opened).unwrap(), [("API_KEY".into(), "a \"quoted\" välue\\".into())]);
        assert!(pointman_vault::unseal(&sealed, &key, 8).is_err(), "bound to its version");
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn base64_decodes_to_age(s: &str) -> bool {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.decode(s).unwrap().starts_with(b"age-encryption.org/v1\n")
    }
}
