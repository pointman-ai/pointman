//! `pointman secrets add` (P4, MB-333): a secret stored as you, as the Python `cmd_secrets` did (James, thread 2255
//! [3329]–[3333]) and `/secrets` does in the apps (`share`, which only posts a pointer, is slash.rs's). It seals the
//! value here, to each approved machine's key, as the apps do (Support/Secrets.swift), so core only ever holds sealed
//! copies. `run`, how an agent uses one, is vault.rs. Listing, revoking and who may use one are the commands from
//! the .proto files (`pointman secrets list|revoke|update`, typed.rs). Nothing here prints a value or puts one in an
//! error.

use std::io::{IsTerminal, Read};
use std::sync::OnceLock;

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use zeroize::Zeroizing;

use super::api::{self, Card, Core};
use super::typed;

#[derive(clap::Args)]
pub struct AddArgs {
    /// Like GRAFANA_API_KEY: the variable a command gets it as
    pub name: String,
    /// Left out, it's asked for (not shown) or read from a pipe
    pub value: Option<String>,
    /// A whole file instead of a value, kept as the file it is (a client's sign-in, say)
    #[arg(long, conflicts_with = "value")]
    pub file: Option<std::path::PathBuf>,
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

/// A new version of `name`: core says which machines to seal it to, with their approved keys; it's
/// sealed here to each (the vault's v1 format, bound to the version's number) and only the sealed
/// copies go back.
/// `add`, once you approve it on your device. A value given on the command line never goes on the card. Then it's
/// said as /secrets add says it, by its pointer (`/secrets add NAME pointman://secret/NAME`; thread 7431 [13774]),
/// in `--thread` if there's one.
pub fn add(board: &super::Board, a: AddArgs) -> Result<()> {
    let said = super::slash::secrets_add(&a.name, a.thread.as_deref())?;
    let value = if a.file.is_some() { Zeroizing::new(String::new()) } else { value(a.value)? };
    let payload = match &a.file {
        Some(f) => Zeroizing::new(pointman_vault::read(f, &[], &crate::config::home()).map_err(|e| anyhow!("{e}"))?.0),
        None if value.is_empty() => bail!("pointman secrets add: no value, so nothing stored"),
        None => env_payload(&a.name, &value)?,
    };
    // core runs a card's /secrets add only when the card names it (`Run /secrets …`)
    let card = Card::new(format!("Run /secrets add {}: a new version of it, its value sealed here", a.name), 3)
        .route("POST", "/v1/workspaces/{ws}/secrets/{secret}/versions")
        .route("POST", "/v1/workspaces/{ws}/secrets/{secret}/versions/{secret_version}:seal")
        .route("POST", &super::slash::run_route("secrets"))
        .command(super::command_line_hiding(value.as_str()));
    let core = board.as_person(card)?;
    let core = &core;
    let ws = api::workspace(core)?;
    let access: Vec<&str> = a.access.iter().map(|h| h.trim_start_matches('@')).collect();
    drop(value);
    println!("{}", store(core, &ws, &a.name, payload, &access, a.note.as_deref())?);
    let answer = super::slash::send(core, &said.text, said.thread.as_deref())
        .map_err(|e| anyhow!("it's stored, but `{}` wasn't taken: {e:#}", said.text))?;
    if said.thread.is_some() {
        println!("{}", super::slash::said(&answer));
    }
    Ok(())
}

/// `add`'s work, which `mcp-servers import` does too: a new version of `name` in workspace `ws`
/// (CreateSecretVersion), its payload sealed here (SealSecretVersion), and the line that says so (never the value).
pub fn store(
    core: &Core,
    ws: &str,
    name: &str,
    payload: Zeroizing<Vec<u8>>,
    access: &[&str],
    note: Option<&str>,
) -> Result<String> {
    let access: Vec<Value> = access.iter().map(|h| json!({"name": h})).collect();
    let mut req = json!({"workspace": {"id": ws}, "secret": {"name": name}, "access": access});
    if let Some(note) = note.filter(|n| !n.is_empty()) {
        req["note"] = json!(note);
    }
    let made = typed::call(core, "SecretVersionService.CreateSecretVersion", req)?;
    let version = &made["secretVersion"];
    let id = version["id"].as_str().unwrap_or_default();
    let Some(number) = id.rsplit('_').next().and_then(|n| n.parse::<i64>().ok()) else {
        bail!("core's answer has no version id to seal to ({id:?})")
    };
    let (mut seals, mut machines) = (vec![], vec![]);
    for t in made["sealTo"].as_array().map(Vec::as_slice).unwrap_or_default() {
        let machine = t["machine"]["name"].as_str().unwrap_or_default();
        let sealed = pointman_vault::seal(&payload, t["key"].as_str().unwrap_or_default(), number, false)
            .map_err(|e| anyhow!("sealing it to {machine}'s key: {e}"))?;
        seals.push(json!({"machine": {"name": machine}, "sealed": sealed}));
        machines.push(machine);
    }
    drop(payload);
    let req = json!({"workspace": {"id": ws}, "secret": {"name": name}, "secretVersion": {"id": id}, "seals": seals});
    typed::call(core, "SecretVersionService.SealSecretVersion", req)?;
    Ok(format!(
        "Stored {} (version {}), sealed to {}. Core never had the value.",
        version["secret"].as_str().unwrap_or(name),
        version["version"].as_i64().map(|v| v.to_string()).unwrap_or_else(|| "?".into()),
        machines.join(", ")
    ))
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
pub fn env_payload(name: &str, value: &str) -> Result<Zeroizing<Vec<u8>>> {
    let mut out = Zeroizing::new(Vec::with_capacity(32 + 6 * (name.len() + value.len())));
    out.extend_from_slice(br#"{"kind":"env","vars":{"#);
    serde_json::to_writer(&mut *out, name)?;
    out.push(b':');
    serde_json::to_writer(&mut *out, value)?;
    out.extend_from_slice(b"}}");
    Ok(out)
}

/// The terminal's settings while echo is off, put back if Ctrl-C (or a kill) comes first.
#[cfg(unix)]
static TYPING: OnceLock<(libc::c_int, libc::termios)> = OnceLock::new();

#[cfg(unix)]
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
#[cfg(unix)]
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

/// Windows: typing a value unseen isn't there yet (MB-358): pass it on stdin instead.
#[cfg(windows)]
fn ask_hidden(_prompt: &str) -> Result<Zeroizing<String>> {
    bail!("{}", crate::compat::not_yet("asking for a value unseen in the terminal"))
}

#[cfg(test)]
mod tests {
    use super::*;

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
