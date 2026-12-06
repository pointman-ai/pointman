//! References in text (server/text_refs.py `find` and `store`; docs/dev/references.md, "Refs in text"): what a
//! post's, a task's or a move's words name, found when they're written and kept as spans beside them (`text_refs`),
//! inside the caller's transaction, with Python's regexes as `re` reads them (look-behinds through fancy-regex).
//!
//! - **Python's classes:** `re`'s `\w` on a str is `[\p{L}\p{N}_]` (str.isalnum, so no marks, as Rust's `\w` has) and
//!   its `\s` is str.isspace's 29 characters, so the patterns spell both out. `\d` is `\p{Nd}` in both.
//! - **What goes to Python** ([`python_only`], read-only, before the write): a text whose finding Rust can't match. An
//!   extension's address (whether it's found depends on the registry on Python's disk and the manifests
//!   `catalogue()` reads), numbers in non-ASCII digits (`int()` reads them), a post or file number past 64 bits
//!   (Python fails on it), `İ`, `ı` or `ſ` (Python's case-insensitive `[a-z]` takes them), and a text the regexes
//!   give up on. Past that check, [`store_refs`] never hands over.

use std::collections::HashMap;
use std::sync::LazyLock;

use deadpool_postgres::GenericClient;
use fancy_regex::{Regex, RegexBuilder};

use crate::error::ApiError;
use crate::Timed;

/// Python's `\w` on a str, for inside a class.
const W: &str = r"\p{L}\p{N}_";
/// Python's `\s` on a str (str.isspace), for inside a class.
const S: &str =
    r"\t\n\x0B\x0C\r\x1C-\x1F \x{85}\x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}";
const SCHEMES: &str = "(?:pointman|messageboard|dailies)";

pub(crate) fn re(pattern: &str) -> Regex {
    RegexBuilder::new(pattern).backtrack_limit(10_000_000).build().unwrap()
}

/// `code` and ``` blocks: nothing in them is a reference (Python's `$` is the end, or before a last newline).
static FENCE: LazyLock<Regex> = LazyLock::new(|| re(r"```(?s:.)*?(?:```|(?=\n?\z))|(`+)[^`\n](?s:.)*?\1"));
static MDLINK: LazyLock<Regex> =
    LazyLock::new(|| re(&format!(r"\[([^\]\n]{{1,300}})\]\(({SCHEMES}://[^){S}]+|https://[^){S}]+)\)")));
static URL: LazyLock<Regex> = LazyLock::new(|| re(&format!(r#"{SCHEMES}://[^{S})\]>"'`]+|https://[^{S})\]>"'`]+"#)));
pub(crate) static MENTION: LazyLock<Regex> =
    LazyLock::new(|| re(&format!(r"(?i)(?<![{W}@/.:])@([a-z0-9][a-z0-9_-]{{0,31}})")));
static ITEM: LazyLock<Regex> =
    LazyLock::new(|| re(&format!(r"(?<![{W}/\[#=?&.:-])([A-Z][A-Z0-9]{{0,9}})-([1-9]\d{{0,5}})(?![{W}-])")));
// three digits at least: [1]–[99] are a list's citations far more often than a post
static POST: LazyLock<Regex> = LazyLock::new(|| re(&format!(r"(?<![{W}\\\[\]])\[([1-9]\d{{2,11}})\](?![(\[\]])")));
static ADDRESS: LazyLock<Regex> =
    LazyLock::new(|| re(&format!(r"\A{SCHEMES}://([a-z]+)/([^?#{S}]*)(?:\?([^#{S}]*))?")));
// a bare id: IDS' prefixes, then refkinds.PREFIXED's, in Python's order
static BARE: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r"(?<![{W}/=?&.:#-])(flow|flowrun|call|run|job|pane|apr|term|node|ms|sprint|sgn)_([1-9]\d{{0,17}})(?![{W}-])"
    ))
});
// sign_in_cards.GO: a sign-in's go link, on any host
static GO: LazyLock<Regex> =
    LazyLock::new(|| re(&format!(r"\Ahttps://[^/{S}?#]+/oauth/go/([0-9a-f]{{64}})(?:[?#][^{S}]*)?\z")));
// board_links.CHANNEL (no dailies://): a channel, `?post=`, `?thread=`
static CHANNEL: LazyLock<Regex> = LazyLock::new(|| {
    let q = format!(r"[{W}%-]+=[{W}%-]*");
    re(&format!(r"\A(?:pointman|messageboard)://channel/([1-9]\d{{0,17}})/?(?:\?({q}(?:&{q})*))?\z"))
});
static ID: LazyLock<Regex> = LazyLock::new(|| re(r"\A[1-9]\d{0,17}\z"));
static FLOW: LazyLock<Regex> = LazyLock::new(|| re(r"\Aflow_([1-9]\d{0,17})\z"));
static FLOWRUN: LazyLock<Regex> = LazyLock::new(|| re(r"\Aflowrun_([1-9]\d{0,17})\z"));
// board.SHOWN: a handle as it's shown
static SHOWN: LazyLock<Regex> = LazyLock::new(|| re(r"\A[A-Za-z0-9](?:[A-Za-z0-9_.()\[\]-]| (?! ))*\z"));
// board.ASSET_LINK: a board file's link, and its version
pub(crate) static ASSET_LINK: LazyLock<Regex> =
    LazyLock::new(|| re(&format!(r"{SCHEMES}://asset/(?:file_)?(\d+)(?:\?([^{S})\]>]*))?|/#asset-(\d+)(?:-v(\d+))?")));
pub(crate) static VERSION: LazyLock<Regex> = LazyLock::new(|| re(r"(?:^|&)v=(\d+)"));

/// A regex that gave up (its backtracking limit): core's fault, a 500. python_only runs every pattern first.
pub(crate) fn gave_up(e: fancy_regex::Error) -> ApiError {
    eprintln!("text_refs: {e}");
    ApiError::new(500, "internal", "core couldn't read the text's references")
}

/// One reference in a text: its span in UTF-16 code units, what it names, and the words written.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub start: i32,
    pub stop: i32,
    pub kind: String,
    pub target: String,
    pub written: String,
}

/// text_refs.utf16: a byte offset as UTF-16 code units, as Swift's NSRange and JavaScript count them.
pub fn utf16(text: &str, i: usize) -> i32 {
    text[..i].encode_utf16().count() as i32
}

/// str.isdigit, for what python_only has left: ASCII digits (python_only hands over any other numeral first).
fn isdigit(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// int() of digits python_only has checked fit.
fn int(s: &str) -> i64 {
    s.parse().unwrap_or(i64::MAX)
}

/// urllib.parse.unquote (utf-8, errors="replace"): each run of ASCII decoded on its own, the rest kept.
pub fn unquote(s: &str) -> String {
    if !s.contains('%') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while !rest.is_empty() {
        let n = rest.find(|c: char| !c.is_ascii()).unwrap_or(rest.len());
        let (ascii, tail) = rest.split_at(n);
        let b = ascii.as_bytes();
        let mut bytes = Vec::with_capacity(b.len());
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'%' {
                if let (Some(h), Some(l)) = (
                    b.get(i + 1).and_then(|c| (*c as char).to_digit(16)),
                    b.get(i + 2).and_then(|c| (*c as char).to_digit(16)),
                ) {
                    bytes.push((h * 16 + l) as u8);
                    i += 3;
                    continue;
                }
            }
            bytes.push(b[i]);
            i += 1;
        }
        out.push_str(&String::from_utf8_lossy(&bytes));
        let m = tail.find(|c: char| c.is_ascii()).unwrap_or(tail.len());
        out.push_str(&tail[..m]);
        rest = &tail[m..];
    }
    out
}

/// urllib.parse.parse_qs: each name's values, blank ones left out, `+` a space.
pub fn parse_qs(q: &str) -> HashMap<String, Vec<String>> {
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    for part in q.split('&') {
        let Some((k, v)) = part.split_once('=') else { continue };
        if v.is_empty() {
            continue;
        }
        out.entry(unquote(&k.replace('+', " "))).or_default().push(unquote(&v.replace('+', " ")));
    }
    out
}

fn first<'a>(q: &'a HashMap<String, Vec<String>>, name: &str) -> &'a str {
    q.get(name).and_then(|v| v.first()).map(String::as_str).unwrap_or("")
}

/// board_links.parse: a channel link's (channel, thread, post); None for anything else.
pub fn parse_channel(url: &str) -> Option<(i64, Option<i64>, Option<i64>)> {
    let m = CHANNEL.captures(url).ok()??;
    let mut q: HashMap<&str, &str> = HashMap::new();
    if let Some(query) = m.get(2) {
        for p in query.as_str().split('&') {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            q.insert(k, v);
        }
    }
    let id = |v: Option<&&str>| v.filter(|v| ID.is_match(v).unwrap_or(false)).map(|v| int(v));
    Some((int(&m[1]), id(q.get("thread")), id(q.get("post"))))
}

/// board.slug_of: the handle a shown name stands for.
pub fn slug_of(shown: &str) -> String {
    let dropped: String = shown.to_lowercase().chars().filter(|c| !"[]()".contains(*c)).collect();
    let mut out = String::with_capacity(dropped.len());
    let mut gap = false;
    for c in dropped.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' {
            if gap {
                out.push('-');
            }
            gap = false;
            out.push(c);
        } else {
            gap = true;
        }
    }
    if gap {
        out.push('-');
    }
    out.trim_matches('-').to_string()
}

/// board.shown_names: (shown name, handle) of the workspace's members whose name was chosen as their handle as
/// shown and still slugs to it, longest first.
pub async fn shown_names(db: &Timed<impl GenericClient>, ws: i64) -> Result<Vec<(String, String)>, ApiError> {
    let sql = "SELECT handle, name, shown FROM members WHERE shown = 1 AND name <> handle \
               AND id IN (SELECT member_id FROM workspace_members WHERE workspace_id = $1)";
    let mut got: Vec<(String, String)> = db
        .query(sql, &[&ws])
        .await?
        .iter()
        .filter_map(|r| {
            let (handle, name, shown): (String, Option<String>, Option<i32>) = (r.get(0), r.get(1), r.get(2));
            let name = name?;
            (shown.unwrap_or(0) != 0
                && !name.is_empty()
                && name != handle
                && SHOWN.is_match(&name).unwrap_or(false)
                && slug_of(&name) == handle)
                .then_some((name, handle))
        })
        .collect();
    got.sort_by_key(|(n, _)| std::cmp::Reverse(n.chars().count()));
    Ok(got)
}

/// board.shown_mentions: one pattern for every shown name, in any case.
pub fn shown_mentions(names: &[(String, String)]) -> Option<Regex> {
    if names.is_empty() {
        return None;
    }
    let alts: Vec<String> = names.iter().map(|(n, _)| fancy_regex::escape(n).into_owned()).collect();
    Some(re(&format!(r"(?i)(?<![{W}@/.:])@({})(?![{W}-])", alts.join("|"))))
}

/// Whether a text's references can't be found as Python finds them: why, or None. Read-only, from the text alone:
/// run it before the write, so [`store_refs`] never hands over.
pub fn python_only(body: &str) -> Option<&'static str> {
    if body.chars().any(|c| !c.is_ascii() && c.is_numeric() && is_nd(c)) {
        return Some("numbers in non-ASCII digits, which Python's \\d and int() read");
    }
    if body.contains(['İ', 'ı', 'ſ']) {
        return Some("İ, ı or ſ, which Python's case-insensitive [a-z] takes");
    }
    for p in [&*FENCE, &*MENTION, &*ITEM, &*POST, &*BARE, &*ASSET_LINK] {
        if p.find_iter(body).any(|m| m.is_err()) {
            return Some("a text the regexes give up on");
        }
    }
    let mut urls: Vec<&str> = vec![];
    for m in MDLINK.captures_iter(body) {
        match m {
            Ok(m) => urls.push(m.get(2).unwrap().as_str()),
            Err(_) => return Some("a text the regexes give up on"),
        }
    }
    for m in URL.find_iter(body) {
        match m {
            Ok(m) => urls.push(m.as_str().trim_end_matches(['.', ',', ';', ':', '!', '?'])),
            Err(_) => return Some("a text the regexes give up on"),
        }
    }
    for url in urls {
        if unquote(&url.replace('+', " ")).chars().any(|c| !c.is_ascii() && c.is_numeric()) {
            return Some("an address with a non-ASCII numeral, which Python's isdigit() reads");
        }
        let Ok(Some(a)) = ADDRESS.captures(url) else { continue };
        let path = a[2].trim_matches('/');
        if &a[1] == "extension" && !path.is_empty() {
            return Some("an extension's address, found from Python's registry and catalogue");
        }
        if &a[1] == "message" && isdigit(path) && path.parse::<i64>().is_err() {
            return Some("a post number past 64 bits");
        }
    }
    for m in ASSET_LINK.captures_iter(body).flatten() {
        let mut numbers: Vec<&str> = [1, 3, 4].iter().filter_map(|i| m.get(*i)).map(|g| g.as_str()).collect();
        if let Some(Ok(Some(v))) = m.get(2).map(|q| VERSION.captures(q.as_str())) {
            numbers.push(v.get(1).unwrap().as_str());
        }
        if numbers.iter().any(|n| n.parse::<i64>().is_err()) {
            return Some("a file or version number past 64 bits");
        }
    }
    None
}

/// Whether `c` is a decimal digit (\p{Nd}), which Python's `\d` matches.
fn is_nd(c: char) -> bool {
    static ND: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"^\p{Nd}$").unwrap());
    let mut b = [0; 4];
    ND.is_match(c.encode_utf8(&mut b))
}

/// text_refs.find: the references in `text`, in order.
pub async fn find(db: &Timed<impl GenericClient>, ws: i64, text: &str) -> Result<Vec<Found>, ApiError> {
    let mut taken: Vec<(usize, usize)> = vec![];
    for m in FENCE.find_iter(text) {
        let m = m.map_err(gave_up)?;
        taken.push((m.start(), m.end()));
    }
    let free = |taken: &[(usize, usize)], a: usize, b: usize| taken.iter().all(|&(x, y)| b <= x || a >= y);
    let mut out: Vec<(usize, usize, String, String)> = vec![];
    macro_rules! add {
        ($a:expr, $b:expr, $got:expr) => {{
            let (a, b, (kind, target)): (usize, usize, (String, String)) = ($a, $b, $got);
            taken.push((a, b));
            out.push((a, b, kind, target));
        }};
    }
    for m in MDLINK.captures_iter(text) {
        let m = m.map_err(gave_up)?;
        let all = m.get(0).unwrap();
        if free(&taken, all.start(), all.end()) {
            let url = m.get(2).unwrap().as_str();
            let got = if url.starts_with("https://") {
                Some(https(db, ws, url).await?)
            } else {
                address(db, ws, url).await?
            };
            if let Some(got) = got {
                add!(all.start(), all.end(), got);
            }
        }
    }
    for m in URL.find_iter(text) {
        let m = m.map_err(gave_up)?;
        if free(&taken, m.start(), m.end()) {
            let url = m.as_str().trim_end_matches(['.', ',', ';', ':', '!', '?']);
            let got = if url.starts_with("https://") {
                Some(https(db, ws, url).await?)
            } else {
                address(db, ws, url).await?
            };
            if let Some(got) = got {
                add!(m.start(), m.start() + url.len(), got);
            }
        }
    }
    let names = shown_names(db, ws).await?;
    if let Some(p) = shown_mentions(&names) {
        let handles: HashMap<String, &str> = names.iter().map(|(n, h)| (n.to_lowercase(), h.as_str())).collect();
        for m in p.captures_iter(text) {
            let m = m.map_err(gave_up)?;
            let all = m.get(0).unwrap();
            if free(&taken, all.start(), all.end()) {
                let handle = handles.get(&m[1].to_lowercase()).copied().unwrap_or("");
                if let Some((id, kind)) = member(db, ws, handle).await? {
                    add!(all.start(), all.end(), (kind.into(), id.to_string()));
                }
            }
        }
    }
    for m in MENTION.captures_iter(text) {
        let m = m.map_err(gave_up)?;
        let all = m.get(0).unwrap();
        if free(&taken, all.start(), all.end()) {
            if let Some((id, kind)) = member(db, ws, &m[1]).await? {
                add!(all.start(), all.end(), (kind.into(), id.to_string()));
            }
        }
    }
    for m in ITEM.find_iter(text) {
        let m = m.map_err(gave_up)?;
        if free(&taken, m.start(), m.end()) {
            if let Some(iid) = ref_item(db, ws, m.as_str()).await? {
                add!(m.start(), m.end(), ("item".into(), iid.to_string()));
            }
        }
    }
    for m in POST.captures_iter(text) {
        let m = m.map_err(gave_up)?;
        let all = m.get(0).unwrap();
        if free(&taken, all.start(), all.end()) && message(db, ws, int(&m[1])).await? {
            add!(all.start(), all.end(), ("post".into(), m[1].to_string()));
        }
    }
    for m in BARE.captures_iter(text) {
        let m = m.map_err(gave_up)?;
        let all = m.get(0).unwrap();
        if !free(&taken, all.start(), all.end()) {
            continue;
        }
        let (prefix, n) = (&m[1], &m[2]);
        let got = match prefix {
            "flow" => {
                let sql = "SELECT 1 FROM workflows WHERE id = $1 AND workspace_id = $2";
                db.query_opt(sql, &[&int(n), &ws]).await?.map(|_| ("workflow".to_string(), n.to_string()))
            }
            "flowrun" => {
                let sql = "SELECT 1 FROM workflow_runs r JOIN workflows w ON w.id = r.workflow_id \
                           WHERE r.id = $1 AND w.workspace_id = $2";
                db.query_opt(sql, &[&int(n), &ws]).await?.map(|_| ("workflow_run".to_string(), n.to_string()))
            }
            _ => here(db, ws, prefixed(prefix), if prefix == "node" { all.as_str() } else { n }).await?,
        };
        if let Some(got) = got {
            add!(all.start(), all.end(), got);
        }
    }
    out.sort();
    Ok(out
        .into_iter()
        .map(|(a, b, kind, target)| Found {
            start: utf16(text, a),
            stop: utf16(text, b),
            kind,
            target,
            written: text[a..b].to_string(),
        })
        .collect())
}

/// text_refs.store: a text's references found again and kept, replacing what was there (field `body`, inside the
/// caller's transaction). `owner` is `post`, `item` or `move`. Run [`python_only`] on the text before the write.
pub async fn store_refs(
    tx: &Timed<impl GenericClient>,
    ws: i64,
    owner: &str,
    owner_id: i64,
    text: &str,
) -> Result<Vec<Found>, ApiError> {
    let found = find(tx, ws, text).await?;
    let del = "DELETE FROM text_refs WHERE owner = $1 AND owner_id = $2 AND field = 'body'";
    tx.execute(del, &[&owner, &owner_id]).await?;
    let ins = "INSERT INTO text_refs (owner, owner_id, field, start, stop, kind, target, written) \
               VALUES ($1, $2, 'body', $3, $4, $5, $6, $7) ON CONFLICT DO NOTHING";
    for f in &found {
        let written: String = f.written.chars().take(300).collect();
        tx.execute(ins, &[&owner, &owner_id, &f.start, &f.stop, &f.kind, &f.target, &written]).await?;
    }
    let done = "INSERT INTO text_refs_done (owner, owner_id) VALUES ($1, $2) ON CONFLICT DO NOTHING";
    tx.execute(done, &[&owner, &owner_id]).await?;
    Ok(found)
}

// ---------------------------------------------------------------- what an address or an id names (refkinds.py)

/// refkinds.PREFIXED: a bare id's prefix → its kind.
fn prefixed(prefix: &str) -> &'static str {
    match prefix {
        "call" => "call",
        "run" => "run",
        "job" => "job",
        "pane" => "pane",
        "apr" => "approval",
        "term" => "terminal",
        "node" => "machine",
        "ms" => "milestone",
        "sprint" => "sprint",
        "sgn" => "sign_in",
        _ => "",
    }
}

/// refkinds.HOSTS: an address's host whose path is a prefixed id → that prefix.
fn host_prefix(host: &str) -> Option<&'static str> {
    Some(match host {
        "call" => "call",
        "run" => "run",
        "job" => "job",
        "pane" => "pane",
        "approval" => "apr",
        "terminal" => "term",
        _ => return None,
    })
}

/// refkinds.NAMED: an address's host whose path is a name → its kind.
fn named(host: &str) -> Option<&'static str> {
    Some(match host {
        "machine" => "machine",
        "extension" => "extension",
        "secret" => "secret",
        "needs" => "need_record",
        _ => return None,
    })
}

/// text_refs._address: what a pointman:// address opens, if it's here.
async fn address(db: &Timed<impl GenericClient>, ws: i64, url: &str) -> Result<Option<(String, String)>, ApiError> {
    let Some(m) = ADDRESS.captures(url).map_err(gave_up)? else { return Ok(None) };
    let host = m.get(1).unwrap().as_str();
    let path = m.get(2).unwrap().as_str().trim_matches('/');
    let query = parse_qs(m.get(3).map_or("", |q| q.as_str()));
    Ok(match host {
        "member" if !path.is_empty() => member(db, ws, path).await?.map(|(id, kind)| (kind.into(), id.to_string())),
        "item" if !path.is_empty() => ref_item(db, ws, path).await?.map(|i| ("item".into(), i.to_string())),
        "message" if isdigit(path) => message(db, ws, int(path)).await?.then(|| ("post".into(), path.to_string())),
        "channel" => match parse_channel(url) {
            Some((channel, thread, post)) => match post.or(thread) {
                Some(post) => message(db, ws, post).await?.then(|| ("post".into(), post.to_string())),
                None => {
                    let sql = "SELECT id FROM channels WHERE id = $1 AND workspace_id = $2";
                    db.query_opt(sql, &[&channel, &ws]).await?.map(|_| ("channel".into(), channel.to_string()))
                }
            },
            None => None,
        },
        "asset" => {
            let n = path.strip_prefix("file_").unwrap_or(path);
            isdigit(n).then(|| ("file".into(), n.to_string()))
        }
        "workflow" if !path.is_empty() => workflow(db, ws, path, first(&query, "run")).await?,
        "project" if !path.is_empty() => project(db, ws, path, &query).await?,
        h if host_prefix(h).is_some() => {
            let (head, n) = path.split_once('_').unwrap_or((path, ""));
            if Some(head) == host_prefix(h) {
                here(db, ws, prefixed(head), n).await?
            } else {
                None
            }
        }
        h if named(h).is_some() && !path.is_empty() => here(db, ws, named(h).unwrap(), &unquote(path)).await?,
        _ => None,
    })
}

/// text_refs._project: a project's board, or it at a milestone, a sprint or a label.
async fn project(
    db: &Timed<impl GenericClient>,
    ws: i64,
    key: &str,
    query: &HashMap<String, Vec<String>>,
) -> Result<Option<(String, String)>, ApiError> {
    let key = key.to_uppercase();
    let sql = "SELECT id FROM items WHERE workspace_id = $1 AND level = 'project' AND ref = $2";
    let Some(row) = db.query_opt(sql, &[&ws, &key]).await? else { return Ok(None) };
    let id: i64 = row.get(0);
    let ms = first(query, "milestone");
    if !ms.is_empty() {
        let Some(got) = here(db, ws, "milestone", ms).await? else { return Ok(None) };
        let sql = "SELECT 1 FROM milestones WHERE id = $1 AND project_id = $2";
        return Ok(db.query_opt(sql, &[&int(&got.1), &id]).await?.map(|_| got));
    }
    let sprint = first(query, "sprint");
    if !sprint.is_empty() {
        return here(db, ws, "sprint", sprint).await;
    }
    let label = first(query, "label");
    if !label.is_empty() {
        return Ok(Some(("label".into(), format!("{key}/{label}"))));
    }
    Ok(Some(("item".into(), id.to_string())))
}

/// text_refs._workflow: pointman://workflow/flow_N, and `?run=flowrun_N` for one of its runs.
async fn workflow(
    db: &Timed<impl GenericClient>,
    ws: i64,
    path: &str,
    run: &str,
) -> Result<Option<(String, String)>, ApiError> {
    let Some(m) = FLOW.captures(path).map_err(gave_up)? else { return Ok(None) };
    let sql = "SELECT id FROM workflows WHERE workspace_id = $1 AND id = $2";
    let Some(row) = db.query_opt(sql, &[&ws, &int(&m[1])]).await? else { return Ok(None) };
    let id: i64 = row.get(0);
    if run.is_empty() {
        return Ok(Some(("workflow".into(), id.to_string())));
    }
    let Some(r) = FLOWRUN.captures(run).map_err(gave_up)? else { return Ok(None) };
    let sql = "SELECT 1 FROM workflow_runs WHERE id = $1 AND workflow_id = $2";
    Ok(db.query_opt(sql, &[&int(&r[1]), &id]).await?.map(|_| ("workflow_run".into(), r[1].to_string())))
}

/// text_refs._member: a workspace member by handle, as (id, `person` or `agent`).
async fn member(
    db: &Timed<impl GenericClient>,
    ws: i64,
    handle: &str,
) -> Result<Option<(i64, &'static str)>, ApiError> {
    let handle = handle.trim_start_matches('@').to_lowercase();
    let sql = "SELECT m.id, m.kind FROM members m JOIN workspace_members wm ON wm.member_id = m.id \
               WHERE wm.workspace_id = $1 AND m.handle = $2";
    Ok(db.query_opt(sql, &[&ws, &handle]).await?.map(|r| {
        (r.get(0), if r.get::<_, Option<String>>(1).as_deref() == Some("human") { "person" } else { "agent" })
    }))
}

/// text_refs._message: a post of this workspace's that isn't deleted.
async fn message(db: &Timed<impl GenericClient>, ws: i64, mid: i64) -> Result<bool, ApiError> {
    let sql = "SELECT 1 FROM messages m JOIN channels c ON c.id = m.channel_id \
               WHERE m.id = $1 AND c.workspace_id = $2 AND m.deleted = 0";
    Ok(db.query_opt(sql, &[&mid, &ws]).await?.is_some())
}

/// projects.ref_item: the item a ref names, by its live ref, else by one it had before.
async fn ref_item(db: &Timed<impl GenericClient>, ws: i64, r: &str) -> Result<Option<i64>, ApiError> {
    let sql = "SELECT id FROM items WHERE workspace_id = $1 AND ref = $2";
    if let Some(row) = db.query_opt(sql, &[&ws, &r]).await? {
        return Ok(Some(row.get(0)));
    }
    let sql = "SELECT item_id FROM item_refs WHERE workspace_id = $1 AND ref = $2";
    Ok(db.query_opt(sql, &[&ws, &r]).await?.map(|row| row.get(0)))
}

/// text_refs._https: a sign-in's go link names its sign-in; anything else is a link.
async fn https(db: &Timed<impl GenericClient>, ws: i64, url: &str) -> Result<(String, String), ApiError> {
    if let Some(m) = GO.captures(url).map_err(gave_up)? {
        let h = &m[1];
        let mut row =
            db.query_opt("SELECT id FROM sign_ins WHERE state_hash = $1 AND workspace_id = $2", &[&h, &ws]).await?;
        if row.is_none() {
            let sql = "SELECT id FROM oauth_states WHERE state_hash = $1 AND workspace_id = $2";
            row = db.query_opt(sql, &[&h, &ws]).await?;
        }
        if let Some(n) = row.and_then(|r| r.get::<_, Option<i64>>(0)) {
            return Ok(("sign_in".into(), n.to_string()));
        }
    }
    Ok(("link".into(), url.to_string()))
}

/// refkinds.here: (kind, target) when `key` names one of this workspace's.
async fn here(
    db: &Timed<impl GenericClient>,
    ws: i64,
    kind: &str,
    key: &str,
) -> Result<Option<(String, String)>, ApiError> {
    let num = |k: &str| (isdigit(k) && k.len() <= 18).then(|| int(k));
    match kind {
        "machine" => {
            let mut key = key.to_string();
            if let Some(n) = key.strip_prefix("node_") {
                key = match num(n) {
                    Some(t) => {
                        let sql = "SELECT mc.name FROM node_machines n JOIN machines mc ON mc.id = n.machine_id \
                                   WHERE n.token_id = $1";
                        db.query_opt(sql, &[&t]).await?.map(|r| r.get(0)).unwrap_or_default()
                    }
                    None => String::new(),
                };
            }
            Ok((!key.is_empty() && machine_here(db, ws, &key).await?).then(|| ("machine".into(), key)))
        }
        "extension" => Err(ApiError::to_python("an extension's address (python_only wasn't run)")),
        "sign_in" => {
            let Some(n) = num(key) else { return Ok(None) };
            let sql = "SELECT 1 FROM sign_ins WHERE id = $1 AND workspace_id = $2 \
                       UNION ALL SELECT 1 FROM oauth_states WHERE id = $1 AND workspace_id = $2";
            Ok(db.query_opt(sql, &[&n, &ws]).await?.map(|_| ("sign_in".into(), key.to_string())))
        }
        "secret" => {
            let sql = "SELECT name FROM vault_items WHERE name = $1 AND workspace_id = $2 AND revoked_at IS NULL";
            Ok(db.query_opt(sql, &[&key, &ws]).await?.map(|r| ("secret".into(), r.get::<_, String>(0))))
        }
        "need_record" => {
            let sql = "SELECT id FROM needs_records WHERE id = $1 AND workspace_id = $2";
            Ok(db.query_opt(sql, &[&key, &ws]).await?.map(|r| ("need_record".into(), r.get::<_, String>(0))))
        }
        _ => {
            let sql = match kind {
                "call" => "SELECT id FROM calls WHERE id = $1 AND workspace_id = $2",
                "approval" => "SELECT id FROM approvals WHERE id = $1 AND workspace_id = $2",
                "pane" => "SELECT id FROM panes WHERE id = $1 AND workspace_id = $2",
                "terminal" => "SELECT id FROM terminals WHERE id = $1 AND workspace_id = $2",
                "milestone" => "SELECT id FROM milestones WHERE id = $1 AND workspace_id = $2",
                "sprint" => "SELECT id FROM sprints WHERE id = $1 AND workspace_id = $2",
                "job" => "SELECT id FROM requests WHERE id = $1 AND workspace_id = $2",
                "run" => {
                    "SELECT r.id FROM agent_runs r JOIN channels c ON c.id = r.channel_id \
                          WHERE r.id = $1 AND c.workspace_id = $2"
                }
                _ => return Ok(None),
            };
            let Some(n) = num(key) else { return Ok(None) };
            Ok(db.query_opt(sql, &[&n, &ws]).await?.map(|r| (kind.to_string(), r.get::<_, i64>(0).to_string())))
        }
    }
}

/// refkinds.machine_here: a machine some node or key speaks for, in this workspace (node_binding.workspace_of_machine:
/// its bound node token's, else the one that sent its key, else the first workspace).
async fn machine_here(db: &Timed<impl GenericClient>, ws: i64, name: &str) -> Result<bool, ApiError> {
    let known = "SELECT 1 FROM node_machines n JOIN machines mc ON mc.id = n.machine_id WHERE mc.name = $1 \
                 UNION ALL SELECT 1 FROM machine_keys k JOIN machines mc ON mc.id = k.machine_id \
                 WHERE mc.name = $1 LIMIT 1";
    if db.query_opt(known, &[&name]).await?.is_none() {
        return Ok(false);
    }
    let Some(n) = db.query_opt("SELECT id FROM machines WHERE name = $1", &[&name]).await?.map(|r| r.get::<_, i64>(0))
    else {
        return Ok(ws == 1);
    };
    let bound = "SELECT w.workspace_id FROM node_machines n JOIN tokens t ON t.id = n.token_id \
                 JOIN workspace_members w ON w.member_id = t.member_id \
                 WHERE n.machine_id = $1 ORDER BY n.bound_at, w.workspace_id LIMIT 1";
    let keyed = "SELECT w.workspace_id FROM machine_keys k JOIN tokens t ON t.name = k.token_name \
                 JOIN workspace_members w ON w.member_id = t.member_id \
                 WHERE k.machine_id = $1 ORDER BY w.workspace_id LIMIT 1";
    let row = match db.query_opt(bound, &[&n]).await? {
        Some(r) => Some(r),
        None => db.query_opt(keyed, &[&n]).await?,
    };
    Ok(row.map_or(1, |r| r.get::<_, i64>(0)) == ws)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(re: &Regex, text: &str) -> Vec<String> {
        re.find_iter(text).map(|m| m.unwrap().as_str().to_string()).collect()
    }

    fn groups(re: &Regex, text: &str, i: usize) -> Vec<String> {
        re.captures_iter(text).map(|m| m.unwrap()[i].to_string()).collect()
    }

    // test_a_posts_references_come_back_as_spans_and_refs's text, with MB-12 for its task and post 345 for its plan
    const SAID: &str =
        "🎙 @scene MB-12 needs pointman://channel/2800?post=345, see [the plan](pointman://item/MB-12) and \
                        https://github.com/pointman-ai/pointman/pull/42. Not `MB-99` or MB-1999 or @nobody, \
                        and [2800] is a list's citation: three digits at least make a post number.";

    #[test]
    fn spans_count_utf16() {
        let at = SAID.find("@scene").unwrap();
        assert_eq!((utf16(SAID, at), utf16(SAID, at + 6)), (3, 9));
        assert_eq!(utf16("é@x", "é".len()), 1);
    }

    #[test]
    fn code_is_taken() {
        assert_eq!(all(&FENCE, SAID), ["`MB-99`"]);
        assert_eq!(all(&FENCE, "a ```x\n@scene``` b ``c`d`` e `f"), ["```x\n@scene```", "``c`d``"]);
        // an unclosed fence runs to the end, less a last newline (Python's `$`)
        assert_eq!(all(&FENCE, "a ```x @scene\n"), ["```x @scene"]);
        assert_eq!(all(&FENCE, "a ```x\n@scene\nmore"), ["```x\n@scene\nmore"]);
        assert!(all(&FENCE, "`` ` ``").len() == 1 && all(&FENCE, "``").is_empty());
    }

    #[test]
    fn links_and_addresses() {
        assert_eq!(groups(&MDLINK, SAID, 0), ["[the plan](pointman://item/MB-12)"]);
        assert_eq!(
            all(&URL, SAID),
            [
                "pointman://channel/2800?post=345,",
                "pointman://item/MB-12",
                "https://github.com/pointman-ai/pointman/pull/42."
            ]
        );
        let a = ADDRESS.captures("pointman://workflow/flow_3?run=flowrun_9").unwrap().unwrap();
        assert_eq!((&a[1], &a[2], &a[3]), ("workflow", "flow_3", "run=flowrun_9"));
        assert!(ADDRESS.captures("pointman://foo").unwrap().is_none());
        assert!(GO.is_match(&format!("https://x.dev/oauth/go/{}?a=1", "a".repeat(64))).unwrap());
        assert!(!GO.is_match(&format!("https://x.dev/oauth/go/{}", "A".repeat(64))).unwrap());
    }

    #[test]
    fn mentions_tasks_posts_and_ids() {
        assert_eq!(groups(&MENTION, SAID, 1), ["scene", "nobody"]);
        assert_eq!(groups(&MENTION, "from:@scene a@b x/@c (@Atlas) é@d", 1), ["Atlas"]);
        assert_eq!(all(&ITEM, SAID), ["MB-12", "MB-99", "MB-1999"]);
        assert_eq!(all(&ITEM, "xMB-1 /MB-2 MB-3x MB-4- MB-1234567 (MB-5) #MB-6 é-MB-7"), ["MB-5"]);
        // a mark is no \w to Python: after one, a ref still starts
        assert_eq!(all(&ITEM, "e\u{301}MB-8"), ["MB-8"]);
        assert_eq!(groups(&POST, SAID, 1), ["2800"]);
        assert_eq!(groups(&POST, "[12] [123] x[124] [125](u) [[126]] \\[127] [128].", 1), ["123", "128"]);
        let text = "flow_12 ran as flowrun_40; x/flow_1 call_5 node_2 sgn_7 `flow_9` flow_3x run_0";
        assert_eq!(all(&BARE, text), ["flow_12", "flowrun_40", "call_5", "node_2", "sgn_7", "flow_9"]);
    }

    #[test]
    fn channel_links() {
        // tests/test_board_links.py test_parse
        assert_eq!(parse_channel("pointman://channel/2800"), Some((2800, None, None)));
        assert_eq!(parse_channel("pointman://channel/2800?post=32233"), Some((2800, None, Some(32233))));
        assert_eq!(parse_channel("pointman://channel/2800?thread=32206"), Some((2800, Some(32206), None)));
        assert_eq!(
            parse_channel("pointman://channel/2800?thread=32206&post=32233"),
            Some((2800, Some(32206), Some(32233)))
        );
        assert_eq!(parse_channel("messageboard://channel/2800?post=1"), Some((2800, None, Some(1))));
        assert_eq!(parse_channel("pointman://channel/2800?post=abc"), Some((2800, None, None)));
        for old in ["pointman://thread/2800", "pointman://thread/2800?post=1", "dailies://channel/5", "thr_2800"] {
            assert_eq!(parse_channel(old), None, "{old}");
        }
    }

    #[test]
    fn queries_as_urllib_reads_them() {
        let q = parse_qs("run=flowrun_9&run=x&milestone=&label=a+b%20c&bare&%72un2=%E2%9C%93");
        assert_eq!(q["run"], ["flowrun_9", "x"]);
        assert_eq!((q.get("milestone"), q.get("bare")), (None, None));
        assert_eq!((q["label"][0].as_str(), q["run2"][0].as_str()), ("a b c", "✓"));
        assert_eq!(unquote("a%2Fb%zz%4"), "a/b%zz%4");
        assert_eq!(unquote("%C3é%A9"), "\u{FFFD}é\u{FFFD}");
    }

    #[test]
    fn shown_names_slug() {
        assert_eq!(slug_of("Atlas [Grokbot]"), "atlas-grokbot");
        assert_eq!(slug_of("-Spark  Voice (x)-"), "spark-voice-x");
        assert!(SHOWN.is_match("Atlas [Grokbot]").unwrap());
        assert!(!SHOWN.is_match("Atlas  Two").unwrap() && !SHOWN.is_match(" Atlas").unwrap());
        let names = vec![("Atlas [Grokbot]".to_string(), "atlas-grokbot".to_string())];
        let p = shown_mentions(&names).unwrap();
        assert_eq!(groups(&p, "hi @atlas [grokbot], @Atlas [Grokbot]x and a@Atlas [Grokbot]", 1), ["atlas [grokbot]"]);
    }

    #[test]
    fn what_goes_to_python() {
        assert_eq!(python_only(SAID), None);
        assert_eq!(python_only("pointman://machine/mac-m4 node_2 pointman://secret/X"), None);
        assert!(python_only("see pointman://extension/oura.").is_some());
        assert!(python_only("[x](messageboard://extension/oura)").is_some());
        assert!(python_only("post [١٢٣]").is_some());
        assert!(python_only("pointman://project/MB?milestone=%C2%B2").is_some());
        assert!(python_only("pointman://message/99999999999999999999").is_some());
        assert!(python_only("pointman://asset/99999999999999999999").is_some());
        assert!(python_only("pointman://asset/1?v=99999999999999999999").is_some());
        assert!(python_only("@İnan").is_some() && python_only("@ſam").is_some());
        assert_eq!(python_only("½ an hour, x²"), None);
    }

    /// tests/test_text_refs.py's row-for-row check against Python's store: with MB_TEXT_REFS_BOARD naming its JSON
    /// ({url, ws, owner_id, texts}), each text's references are stored as posts `owner_id + i` and committed, for the
    /// pytest to compare with Python's rows. Without it there's no board: nothing to do.
    #[tokio::test]
    async fn stores_on_a_python_board() {
        let Ok(path) = std::env::var("MB_TEXT_REFS_BOARD") else { return };
        let board: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let pg: tokio_postgres::Config = board["url"].as_str().unwrap().parse().unwrap();
        let manager = deadpool_postgres::Manager::new(pg, tokio_postgres::NoTls);
        let pool = deadpool_postgres::Pool::builder(manager).max_size(1).build().unwrap();
        let mut conn = pool.get().await.unwrap();
        let tx = Timed { c: conn.transaction().await.unwrap(), spent: Default::default() };
        let (ws, owner) = (board["ws"].as_i64().unwrap(), board["owner_id"].as_i64().unwrap());
        for (i, text) in board["texts"].as_array().unwrap().iter().enumerate() {
            let text = text.as_str().unwrap();
            assert_eq!(python_only(text), None, "{text}");
            store_refs(&tx, ws, "post", owner + i as i64, text).await.unwrap();
        }
        tx.commit().await.unwrap();
    }
}
