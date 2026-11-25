//! An agent's `/secrets add NAME <value>` (James, thread 7431 [13773]: "we simply (node-side) strip those values
//! out, replacing them with pointers to the actual vault data"; loupe, [13774]: the value is taken out where it's
//! typed, before it leaves that machine). A create_post or create_channel call on its way through this node's socket
//! (a new channel's first post too) whose first block starts with one has its value stored in the vault first, as
//! store_secret stores a file: the node writes it to a private file here, the agent's own store_secret (its token,
//! its session) has core ask this machine to read and seal it, and the file goes. Then the post goes on with
//! `pointman://secret/NAME` in the value's place, which the apps draw as a hidden secret. A value that can't be
//! stored never goes on: the agent is told why. Core refuses a raw value too, as a backstop.
//!
//! Nothing here logs or reports a value.

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde_json::value::{to_raw_value, RawValue};
use serde_json::{json, Map, Value};
use tracing::warn;
use zeroize::Zeroizing;

use crate::stream::Stream;

/// A `/secrets add` with a value, found in a create_post or create_channel call.
pub struct Found {
    pub name: String,
    value: Zeroizing<String>,
    /// `--access @x` (again for more): who else may use it.
    pub access: Vec<String>,
    /// `--note …`
    pub note: Option<String>,
    /// The value's place in the text.
    span: Range<usize>,
    text: String,
    /// Whether the text is a text block's markdown (`{"text": {"markdown": …}}`), not plain words.
    markdown: bool,
    /// The call as the session sent it.
    call: Value,
}

impl std::fmt::Debug for Found {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // never the value
        f.debug_struct("Found").field("name", &self.name).field("access", &self.access).finish_non_exhaustive()
    }
}

/// What a socket line's MCP body is to this module: nothing to do, a `/secrets add` to store, or one refused.
#[derive(Debug)]
pub enum Plan {
    Untouched,
    Store(Box<Found>),
    Refuse(String),
}

/// A secret in the vault, as a post points at it.
pub fn pointer(name: &str) -> String {
    format!("pointman://secret/{name}")
}

/// What `body` (a session's JSON-RPC line to core's /mcp) is: a create_post or create_channel whose first block
/// starts with `/secrets add NAME <value>` is stored, unless its value is the pointer already, or none is given.
pub fn plan(body: Option<&RawValue>) -> Plan {
    let Some(raw) = body.filter(|b| b.get().contains("/secrets")) else { return Plan::Untouched };
    let Ok(call) = serde_json::from_str::<Value>(raw.get()) else { return Plan::Untouched };
    if let Value::Array(calls) = &call {
        // a batch: one with a value in it is refused whole, never sent
        let one = |c: &Value| to_raw_value(c).ok().map(|r| plan(Some(&r)));
        return match calls.iter().filter_map(one).any(|p| !matches!(p, Plan::Untouched)) {
            true => Plan::Refuse("a /secrets add with its value is in a batch of calls: send it on its own".into()),
            false => Plan::Untouched,
        };
    }
    plan_one(call)
}

fn plan_one(call: Value) -> Plan {
    let posts = matches!(call["params"]["name"].as_str(), Some("create_post" | "create_channel"));
    if call["method"] != "tools/call" || !posts {
        return Plan::Untouched;
    }
    // a command is the post's first block, as plain words or a text block
    let first = &call["params"]["arguments"]["blocks"][0];
    let markdown = !first.is_string();
    let Some(text) = first.as_str().or(first["text"]["markdown"].as_str()).map(str::to_string) else {
        return Plan::Untouched;
    };
    let start = text.len() - text.trim_start().len();
    let end = text[start..].find('\n').map_or(text.len(), |n| start + n);
    let Some(words) = words(&text[start..end]) else {
        // an unclosed quote: where its value ends can't be told, so it isn't sent
        return if is_add(&text[start..end]) {
            Plan::Refuse("its /secrets add has an unclosed quote".into())
        } else {
            Plan::Untouched
        };
    };
    let at = |i: usize| words.get(i).map(|(_, w)| w.as_str());
    if at(0) != Some("/secrets") || at(1) != Some("add") {
        return Plan::Untouched;
    }
    let (Some(name), Some(value)) = (at(2), at(3)) else { return Plan::Untouched };
    // a pointer is no value (core says if it's another secret's)
    if value.starts_with("--") || value.starts_with("pointman://secret/") || placeholder(value) {
        return Plan::Untouched;
    }
    if name.is_empty() || name.contains(['/', '\\', '\0']) || name == "." || name == ".." {
        return Plan::Refuse(format!("{name:?} isn't a secret's name"));
    }
    let (mut access, mut note) = (vec![], None);
    let mut rest = words[4..].iter().map(|(_, w)| w.as_str());
    while let Some(w) = rest.next() {
        match w.split_once('=') {
            Some(("--access", h)) => access.push(h.to_string()),
            Some(("--note", n)) => note = Some(n.to_string()),
            _ if w == "--access" => access.extend(rest.next().map(str::to_string)),
            _ if w == "--note" => note = rest.next().map(str::to_string),
            _ => {}
        }
    }
    let r = words[3].0.clone();
    let span = start + r.start..start + r.end;
    let value = Zeroizing::new(value.to_string());
    let after = [&text[..span.start], &text[span.end..]].concat();
    let others = call["params"]["arguments"]["blocks"].as_array().map_or(&[][..], |b| &b[1..]);
    if after.contains(value.as_str()) || others.iter().any(|b| b.to_string().contains(value.as_str())) {
        // the same value elsewhere in the post would go to core with it
        return Plan::Refuse("its value is in the post a second time, beyond the command".into());
    }
    Plan::Store(Box::new(Found { name: name.to_string(), value, access, note, span, text, markdown, call }))
}

fn is_add(line: &str) -> bool {
    let mut w = line.split_whitespace();
    w.next() == Some("/secrets") && w.next() == Some("add")
}

/// `<value>`, `[token]`, `…`: how a value is written when there's none yet (an agent saying how it's done).
fn placeholder(v: &str) -> bool {
    v.starts_with('<') || v.starts_with('[') || matches!(v, "…" | "..." | "VALUE" | "value")
}

/// A line's words as a shell reads them ('…' and "…" quote, `\` escapes in "…"), each with where it is in the line;
/// None for an unclosed quote.
fn words(line: &str) -> Option<Vec<(Range<usize>, String)>> {
    let mut out = vec![];
    let mut chars = line.char_indices().peekable();
    while let Some(&(i, c)) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }
        let mut word = String::new();
        let mut end = i;
        while let Some(&(j, c)) = chars.peek() {
            if c.is_whitespace() {
                break;
            }
            chars.next();
            end = j + c.len_utf8();
            match c {
                '\'' => loop {
                    let (k, c) = chars.next()?;
                    end = k + c.len_utf8();
                    if c == '\'' {
                        break;
                    }
                    word.push(c);
                },
                '"' => loop {
                    let (k, c) = chars.next()?;
                    end = k + c.len_utf8();
                    match c {
                        '"' => break,
                        // the quote that ends it comes later, so `end` moves on then
                        '\\' if matches!(chars.peek(), Some((_, '"' | '\\'))) => word.push(chars.next()?.1),
                        c => word.push(c),
                    }
                },
                c => word.push(c),
            }
        }
        out.push((i..end, word));
    }
    Some(out)
}

impl Found {
    /// The call with the value's place in its text taken by the pointer.
    pub fn without_value(&self) -> Box<RawValue> {
        let text = [&self.text[..self.span.start], &pointer(&self.name), &self.text[self.span.end..]].concat();
        let mut call = self.call.clone();
        let first = &mut call["params"]["arguments"]["blocks"][0];
        *(if self.markdown { &mut first["text"]["markdown"] } else { first }) = json!(text);
        to_raw_value(&call).expect("a call always encodes")
    }

    /// The file store_secret reads, in `dir`: `.env` holding `NAME='value'` when NAME is a variable's name (what
    /// `pointman secrets add` stores), else the value as a file called NAME. None when a `.env` line can't hold it
    /// as it is.
    fn file(&self, dir: &Path) -> Option<(PathBuf, Option<String>, Zeroizing<Vec<u8>>)> {
        let v = self.value.as_str();
        let var = self.name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && self.name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !var {
            return Some((dir.join(&self.name), None, Zeroizing::new(v.as_bytes().to_vec())));
        }
        // bare, so the vault holds the value as `pointman secrets add` stores it (and a reveal shows it so); in
        // '…', which the vault's .env reader takes off again, only what a bare line can't hold as it is (a quote
        // first, or a space at either end)
        let line = if !v.starts_with(['"', '\'']) && v.trim() == v {
            format!("{}={v}\n", self.name)
        } else if !v.contains('\'') {
            format!("{}='{v}'\n", self.name)
        } else {
            return None;
        };
        Some((dir.join(".env"), Some(self.name.clone()), Zeroizing::new(line.into_bytes())))
    }
}

/// Where the files store_secret reads go, each in a folder of its own: under home (the vault reads nothing
/// elsewhere), outside its protected places (`.local/state/message-board` is one).
pub fn default_dir() -> PathBuf {
    crate::config::home().join(".cache/pointman/secret-posts")
}

/// A folder that's removed, with what's in it, whatever happens.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// How long store_secret waits for this machine to read the file.
const WAIT_SECONDS: u64 = 30;

/// `found`'s value into the vault, as the agent (`headers`: its token and session), by its own store_secret
/// through `stream`: what core said, or why it couldn't be stored.
pub async fn store(
    stream: &Stream,
    headers: &BTreeMap<String, String>,
    found: &Found,
    dir: &Path,
) -> Result<String, String> {
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let folder = dir.join(format!("{}-{n}", std::process::id()));
    let _gone = Scratch(folder.clone());
    let (path, key, bytes) = found.file(&folder).ok_or(
        "its value starts with a quote and has a ' in it, so it can't go in a .env line: store it from a file with \
         store_secret",
    )?;
    write_private(&path, &bytes).map_err(|e| format!("couldn't write it for the vault to read here: {e}"))?;
    drop(bytes);
    let mut args = json!({"name": found.name, "path": path.to_string_lossy(), "wait_seconds": WAIT_SECONDS});
    if let Some(k) = key {
        args["keys"] = json!([k]);
    }
    if !found.access.is_empty() {
        args["access"] = json!(found.access);
    }
    if let Some(note) = &found.note {
        args["note"] = json!(note);
    }
    let call = json!({"jsonrpc": "2.0", "id": format!("pointman-secret-post-{n}"), "method": "tools/call",
                      "params": {"name": "store_secret", "arguments": args}});
    let body = to_raw_value(&call).expect("always encodes");
    let reply = tokio::time::timeout(
        Duration::from_secs(WAIT_SECONDS + 15),
        stream.call("POST", "/mcp", &Map::new(), headers, Some(&body)),
    )
    .await
    .map_err(|_| "core didn't answer store_secret in time".to_string())?
    .map_err(|e| format!("core couldn't be asked: {}", e.message()))?;
    let v: Value = reply.body.and_then(|b| serde_json::from_str(b.get()).ok()).unwrap_or_default();
    if let Some(e) = v["error"]["message"].as_str() {
        return Err(e.to_string());
    }
    let said = v["result"]["content"][0]["text"].as_str().unwrap_or_default().to_string();
    // only core's "Stored NAME vN in the vault…" means it's sealed; "hasn't read it yet" isn't
    if reply.status >= 400 || v["result"]["isError"] == true || !said.starts_with("Stored ") {
        return Err(if said.is_empty() { format!("core answered {}", reply.status) } else { said });
    }
    Ok(said)
}

/// A file only its owner reads, in a folder only they open.
#[cfg(unix)]
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let dir = path.parent().unwrap_or(Path::new("."));
    if let Some(parent) = dir.parent() {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(parent)?;
    }
    std::fs::DirBuilder::new().mode(0o700).create(dir)?;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
    f.write_all(bytes)
}

/// Windows: owner-only files aren't there yet (MB-361).
#[cfg(windows)]
fn write_private(path: &Path, _bytes: &[u8]) -> std::io::Result<()> {
    Err(crate::compat::not_yet(&format!("writing {} owner-only", path.display())))
}

/// The agent's answer when its post wasn't sent: a tool error, as core's own are.
pub fn refused(body: Option<&RawValue>, why: &str) -> Box<RawValue> {
    let id = body.and_then(|b| serde_json::from_str::<Value>(b.get()).ok()).map(|v| v["id"].clone());
    let text = format!(
        "Not posted: the value in your /secrets add couldn't go into the vault ({why}). It never left this machine. \
         Post `/secrets add NAME pointman://secret/NAME` once it's stored (store_secret), or ask a person to add it."
    );
    warn!("an agent's /secrets add wasn't posted: {why}");
    let out = json!({"jsonrpc": "2.0", "id": id.unwrap_or(Value::Null),
                     "result": {"content": [{"type": "text", "text": text}], "isError": true}});
    to_raw_value(&out).expect("always encodes")
}

/// Core's answer to the post, with a line first saying the value went into the vault.
pub fn told(reply: Option<Box<RawValue>>, name: &str) -> Option<Box<RawValue>> {
    let raw = reply?;
    let Ok(mut v) = serde_json::from_str::<Value>(raw.get()) else { return Some(raw) };
    let Some(content) = v["result"]["content"].as_array_mut() else { return Some(raw) };
    let line = format!(
        "Your /secrets add's value went into the vault as {name}, from this machine: the post has {} in its place.",
        pointer(name)
    );
    content.insert(0, json!({"type": "text", "text": line}));
    Some(to_raw_value(&v).unwrap_or(raw))
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALUE: &str = "glc_typed-in-a-post-0123";

    fn call(text: &str) -> Box<RawValue> {
        to_raw_value(&json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call",
            "params": {"name": "create_post", "arguments": {"channel": "ch_812", "blocks": [text]}}}))
        .unwrap()
    }

    fn found(text: &str) -> Found {
        match plan(Some(&call(text))) {
            Plan::Store(f) => *f,
            other => panic!("{text:?}: {other:?}"),
        }
    }

    fn text_of(b: &RawValue) -> String {
        serde_json::from_str::<Value>(b.get()).unwrap()["params"]["arguments"]["blocks"][0]
            .as_str()
            .unwrap()
            .to_string()
    }

    #[test]
    fn a_value_is_found_and_its_place_taken_by_the_pointer() {
        let f = found(&format!("/secrets add GRAFANA_API_KEY {VALUE} --access @scene\nFor the dashboards."));
        assert_eq!(
            (f.name.as_str(), f.access.clone(), f.note.clone()),
            ("GRAFANA_API_KEY", vec!["@scene".into()], None)
        );
        let sent = f.without_value();
        assert_eq!(
            text_of(&sent),
            "/secrets add GRAFANA_API_KEY pointman://secret/GRAFANA_API_KEY --access @scene\nFor the dashboards."
        );
        assert!(!sent.get().contains(VALUE));
        let mut asked: Value = serde_json::from_str(sent.get()).unwrap();
        asked["params"]["arguments"]["blocks"] = json!([]);
        assert_eq!(asked["params"]["arguments"]["channel"], "ch_812", "the rest of the call as it was");
        assert!(!format!("{f:?}").contains(VALUE), "never in a log line");
        // quoted, with flags as name=value, after leading space
        let f = found(&format!("  /secrets add K \"{VALUE} two\" --note=ci --access=@a --access @b"));
        assert_eq!(f.value.as_str(), format!("{VALUE} two"));
        assert_eq!((f.access.clone(), f.note.as_deref()), (vec!["@a".to_string(), "@b".into()], Some("ci")));
        assert_eq!(
            text_of(&f.without_value()),
            "  /secrets add K pointman://secret/K --note=ci --access=@a --access @b"
        );
        let f = found("/secrets add K 'it is' x");
        assert_eq!(f.value.as_str(), "it is");
        assert_eq!(text_of(&f.without_value()), "/secrets add K pointman://secret/K x");
        // the first block as a text block, with a chart after it
        let chart = json!({"chart": {"type": "stat"}});
        let blocks = json!([{"text": {"markdown": format!("/secrets add K {VALUE}")}}, chart]);
        let typed = to_raw_value(&json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call",
            "params": {"name": "create_post", "arguments": {"channel": "ch_812", "blocks": blocks}}}))
        .unwrap();
        let Plan::Store(f) = plan(Some(&typed)) else { panic!("a text block's command") };
        let sent: Value = serde_json::from_str(f.without_value().get()).unwrap();
        assert_eq!(
            sent["params"]["arguments"]["blocks"],
            json!([{"text": {"markdown": "/secrets add K pointman://secret/K"}}, chart])
        );
        // a new channel's first post: create_channel, with the same blocks
        let channel = to_raw_value(&json!({"jsonrpc": "2.0", "id": 8, "method": "tools/call",
            "params": {"name": "create_channel", "arguments": {"name": "Grafana",
                                                                "blocks": [format!("/secrets add K {VALUE}")]}}}))
        .unwrap();
        let Plan::Store(f) = plan(Some(&channel)) else { panic!("create_channel's command") };
        let sent = f.without_value();
        assert!(!sent.get().contains(VALUE));
        let sent: Value = serde_json::from_str(sent.get()).unwrap();
        assert_eq!(sent["params"]["name"], "create_channel");
        assert_eq!(sent["params"]["arguments"]["blocks"], json!(["/secrets add K pointman://secret/K"]));
        assert_eq!(sent["params"]["arguments"]["name"], "Grafana", "the rest of the call as it was");
    }

    #[test]
    fn only_a_post_that_starts_with_one_and_has_a_value() {
        let untouched = |text: &str| matches!(plan(Some(&call(text))), Plan::Untouched);
        assert!(untouched("/secrets add K pointman://secret/K"), "the pointer already");
        assert!(untouched("/secrets add K pointman://secret/OTHER"), "a pointer, core's to check");
        assert!(untouched("/secrets add K"), "no value: core says how");
        assert!(untouched("/secrets add K --access @a"));
        assert!(untouched("/secrets add K <your key>"), "how it's done, not a value");
        assert!(untouched("/secrets list"));
        assert!(untouched(&format!("Type this:\n/secrets add K {VALUE}")), "a command is a post's first line");
        assert!(untouched("about /secrets add"));
        // another tool, or no text
        let other = to_raw_value(&json!({"method": "tools/call", "params": {"name": "update_me",
                                                                             "arguments": {"text": "/secrets add K v"}}}))
        .unwrap();
        assert!(matches!(plan(Some(&other)), Plan::Untouched));
        // a batch with one in it is refused whole; one without goes as it is
        let one: Value = serde_json::from_str(call(&format!("/secrets add K {VALUE}")).get()).unwrap();
        let batch = to_raw_value(&json!([{"jsonrpc": "2.0", "method": "notifications/x"}, one])).unwrap();
        assert!(matches!(plan(Some(&batch)), Plan::Refuse(why) if why.contains("batch")));
        let fine: Value = serde_json::from_str(call("/secrets list").get()).unwrap();
        assert!(matches!(plan(Some(&to_raw_value(&json!([fine])).unwrap())), Plan::Untouched));
        assert!(matches!(plan(None), Plan::Untouched));
        // refused, never sent
        let refused = |text: &str| match plan(Some(&call(text))) {
            Plan::Refuse(why) => why,
            other => panic!("{text:?}: {other:?}"),
        };
        assert!(refused("/secrets add K 'unclosed").contains("unclosed quote"));
        assert!(refused(&format!("/secrets add K {VALUE}\nit's {VALUE}")).contains("a second time"));
        let twice = to_raw_value(&json!({"method": "tools/call", "params": {"name": "create_post",
            "arguments": {"blocks": [format!("/secrets add K {VALUE}"), format!("again: {VALUE}")]}}}))
        .unwrap();
        assert!(matches!(plan(Some(&twice)), Plan::Refuse(why) if why.contains("a second time")), "in another block");
        assert!(refused(&format!("/secrets add ../x {VALUE}")).contains("isn't a secret's name"));
    }

    #[cfg(unix)]
    #[test]
    fn the_file_store_secret_reads() {
        let dir = std::env::temp_dir().join(format!("pointman-secret-posts-{}", std::process::id()));
        let read = |f: &Found| {
            let (path, key, bytes) = f.file(&dir).unwrap();
            let _ = std::fs::remove_dir_all(&dir);
            write_private(&path, &bytes).unwrap();
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
            assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
            let keys: Vec<String> = key.into_iter().collect();
            let (payload, _) = pointman_vault::read(&path, &keys, Path::new("/nowhere")).unwrap();
            std::fs::remove_dir_all(&dir).unwrap();
            payload
        };
        // a variable, as `pointman secrets add` stores one: what the command it's run for gets
        for value in [VALUE.to_string(), format!("{VALUE} two"), "it's".into(), "a\"b".into(), " padded ".into()] {
            let quoted = if value.contains('\'') {
                format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
            } else {
                format!("'{value}'")
            };
            let f = found(&format!("/secrets add API_KEY {quoted}"));
            let payload = read(&f);
            let env = pointman_vault::environment(&payload).unwrap();
            assert_eq!(env, [("API_KEY".to_string(), value.clone())], "{value:?}");
            if !value.starts_with(' ') {
                // held as typed, as `pointman secrets add` holds it, so a reveal shows it so
                let held: Value = serde_json::from_slice(&payload).unwrap();
                assert_eq!(held["vars"]["API_KEY"], json!(value));
            }
        }
        // not a variable's name: a file of that name
        let f = found(&format!("/secrets add hetzner-ssh {VALUE}"));
        let (name, bytes) = pointman_vault::file_bytes(&read(&f)).unwrap();
        assert_eq!((name.as_str(), bytes.as_slice()), ("hetzner-ssh", VALUE.as_bytes()));
        // what a .env line can't hold
        assert!(found("/secrets add K \"'both\"").file(&dir).is_none());
    }

    #[test]
    fn the_agent_hears_why_or_what_became_of_it() {
        let r = refused(Some(&call("x")), "core couldn't be asked");
        let v: Value = serde_json::from_str(r.get()).unwrap();
        assert_eq!((v["id"].clone(), v["result"]["isError"].clone()), (json!(7), json!(true)));
        assert!(v["result"]["content"][0]["text"].as_str().unwrap().contains("never left this machine"));
        let posted = to_raw_value(&json!({"jsonrpc": "2.0", "id": 7,
                                          "result": {"content": [{"type": "text", "text": "Posted [9]"}]}}))
        .unwrap();
        let v: Value = serde_json::from_str(told(Some(posted), "K").unwrap().get()).unwrap();
        assert_eq!(v["result"]["content"][1]["text"], "Posted [9]");
        assert!(v["result"]["content"][0]["text"].as_str().unwrap().contains("pointman://secret/K"));
        assert!(told(None, "K").is_none());
    }
}
