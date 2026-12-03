//! InboxService's ListInbox and NeedsYouService's ListNeedsYou and ListAsked (attention_service.proto) as Python's
//! core answers them: typed/attention.py over v1/conversations.py `list_inbox` and `waiting_items`. Each lists posts,
//! rendered as posts.rs renders them, with what's around them and what they link. All three only read.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::linked::linked;
use crate::posts::{render, truthy};
use crate::workspace::{decode, invalid, rules, Workspace};
use crate::Call;

/// What's for a member (board.INBOX_RULES), by rank, with `$1` the member and `{c}` the cursor: the first rule that
/// has a post is why it's there.
const INBOX_RULES: [(&str, &str); 6] = [
    (
        "job",
        "SELECT j.id FROM messages j WHERE j.id > {c} AND j.author_id = $1 \
             AND (j.meta::jsonb #> '{job,for}') IS NOT NULL \
             AND (j.meta::jsonb -> 'job') @> jsonb_build_object('for', CAST($1 AS BIGINT))",
    ),
    (
        "needs",
        "SELECT n.id FROM messages n WHERE n.id > {c} AND (n.meta::jsonb #>> '{needs}') IS NOT NULL \
               AND (n.meta::jsonb -> 'needs') @> jsonb_build_array(CAST($1 AS BIGINT)) \
               UNION SELECT n.id FROM messages n WHERE n.id > {c} AND (n.meta::jsonb #> '{decision,for}') IS NOT NULL \
               AND (n.meta::jsonb #> '{decision,for}') @> jsonb_build_array(CAST($1 AS BIGINT))",
    ),
    ("mention", "SELECT x.message_id AS id FROM mentions x WHERE x.member_id = $1 AND x.message_id > {c}"),
    (
        "dm",
        "SELECT d.id FROM channel_members cm JOIN channels dc ON dc.id = cm.channel_id AND dc.kind = 'dm' \
            JOIN messages d ON d.channel_id = dc.id AND d.id > {c} WHERE cm.member_id = $1",
    ),
    (
        "reply",
        "SELECT r.id FROM messages mine JOIN messages r ON r.reply_to = mine.id AND r.id > {c} \
               WHERE mine.author_id = $1",
    ),
    (
        "thread",
        "SELECT s.id FROM thread_follows f JOIN messages s ON s.in_thread = f.post_id AND s.id > {c} \
                AND s.created_at >= f.followed_at WHERE f.member_id = $1",
    ),
];

/// The reasons an inbox post notifies its member (alerts.py POSTS).
const ALERTS: [&str; 3] = ["needs", "mention", "dm"];

/// board.py `_inbox_sql`: `what` over the inbox's posts past `cursor` (SQL), `more` its own conditions.
pub(crate) fn inbox_sql(what: &str, cursor: &str, more: &str) -> String {
    let hits: Vec<String> = INBOX_RULES
        .iter()
        .enumerate()
        .map(|(rank, (_, sql))| format!("SELECT id, {rank} AS rank FROM ({}) AS r{rank}", sql.replace("{c}", cursor)))
        .collect();
    format!(
        "WITH hits AS ({}), found AS (SELECT id, MIN(rank) AS rank FROM hits GROUP BY id) SELECT {what} \
         FROM found f JOIN messages m ON m.id = f.id JOIN channels c ON c.id = m.channel_id \
         WHERE m.id > {cursor} AND (m.author_id != $1 OR f.rank = 0) AND m.deleted = 0{more}",
        hits.join(" UNION ALL ")
    )
}

/// ListInbox: what's for you in the workspace, newest first, a page at a time, each saying why and whether it's past
/// where you've seen your inbox to; and how many are, in every workspace.
pub async fn list_inbox(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::ListInboxRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let limit = req.page.limit.unwrap_or(50);
    if !(1..=200).contains(&limit) {
        return Err(ApiError::new(422, "invalid_request", "page.limit: 1 to 200"));
    }
    let before = match req.page.after.as_deref().filter(|a| !a.is_empty()) {
        Some(a) => Some(decode("post", "post", a)?),
        None => None,
    };
    // `since` as timings.when reads it: whole microseconds
    let posted = req.since.as_option().map(|t| (t.seconds * 1_000_000 + i64::from(t.nanos / 1000)) as f64 / 1e6);
    let me = call.p.member_id;
    let sql = inbox_sql(
        "m.id, f.rank",
        "0",
        " AND ($2::bigint IS NULL OR m.id < $2) AND c.workspace_id = $3 AND ($4::float8 IS NULL OR m.created_at >= $4) \
         ORDER BY m.id DESC LIMIT $5",
    );
    let rows = call.db.query(&sql, &[&me, &before, &w.id, &posted, &(i64::from(limit) + 1)]).await?;
    let seen = "(SELECT inbox_cursor FROM members WHERE id = $1)";
    let counted = call.db.query_one(&inbox_sql(&format!("COUNT(*), {seen}"), seen, ""), &[&me]).await?;
    let (unread, seen): (i64, i64) = (counted.get(0), counted.get(1));
    let more = rows.len() > limit as usize;
    let rows = &rows[..rows.len().min(limit as usize)];
    let ids: Vec<i64> = rows.iter().map(|r| r.get(0)).collect();
    let (posts, activity) = render(&call, &w, &ids).await?;
    let mut items = vec![];
    for (r, post) in rows.iter().zip(posts) {
        let why = INBOX_RULES[r.get::<_, i32>(1) as usize].0;
        let (word, alert) = (if why == "thread" { "FOLLOW".into() } else { why.to_uppercase() }, ALERTS.contains(&why));
        items.push(
            json!({"post": post, "why": format!("WHY_{word}"), "unread": r.get::<_, i64>(0) > seen, "alert": alert}),
        );
    }
    let mut out = json!({"items": items, "unread": unread, "activity": activity});
    if more {
        out["page"] = json!({"next": format!("post_{}", ids[ids.len() - 1])});
    }
    out["linked"] = linked(&call, &w, &[(&out, "pointman.v1.ListInboxResponse")]).await?;
    call.answer::<pointman_types::pb::ListInboxResponse>(out)
}

// ---------------------------------------------------------------- Needs you and Asked of you (decisions.waiting)

/// ListNeedsYou: what's waiting on you in the workspace, newest first: decisions for you, cards that ask you, and
/// runs your posts woke that are stuck or lost their machine.
pub async fn list_needs_you(call: Call, given: Value) -> Result<Value, ApiError> {
    // a node reading as its owner is Python's (its read goes in the audit), from GetLaunch's parts too
    if call.headers.contains_key("pointman-reads-as") {
        return Err(ApiError::to_python("Pointman-Reads-As"));
    }
    let req: pointman_types::pb::ListNeedsYouRequest = call.parse(given)?;
    waiting_list(call, &req.workspace, 0, "pointman.v1.ListNeedsYouResponse").await
}

/// ListAsked: what's been asked of you and not answered or cleared, oldest first.
pub async fn list_asked(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::ListAskedRequest = call.parse(given)?;
    waiting_list(call, &req.workspace, 1, "pointman.v1.ListAskedResponse").await
}

/// One of waiting()'s lists (0: Needs you, 1: Asked of you), its posts in channels the caller reads in the workspace
/// (conversations.py waiting_items).
async fn waiting_list(
    call: Call,
    workspace: &pointman_types::pb::WorkspaceRef,
    part: usize,
    response: &str,
) -> Result<Value, ApiError> {
    let mut found = vec![];
    rules(&mut found, "workspace", workspace);
    invalid(found)?;
    let w = call.workspace(workspace).await?;
    let kept = waiting_in(&call, &w).await?.swap_remove(part);
    let ids: Vec<i64> = kept.iter().map(|(id, _, _)| *id).collect();
    let (posts, activity) = render(&call, &w, &ids).await?;
    let items: Vec<Value> = kept
        .iter()
        .zip(posts)
        .map(|((_, _, kind), post)| json!({"kind": format!("KIND_{}", kind.to_uppercase()), "post": post}))
        .collect();
    let mut out = json!({"items": items, "activity": activity});
    out["linked"] = linked(&call, &w, &[(&out, response)]).await?;
    if part == 0 {
        call.answer::<pointman_types::pb::ListNeedsYouResponse>(out)
    } else {
        call.answer::<pointman_types::pb::ListAskedResponse>(out)
    }
}

/// (Needs you, Asked of you) in the workspace, each (post, its channel, kind), only those in channels the caller reads
/// there (conversations.py waiting_items): ListNeedsYou's, ListAsked's and Today's.
pub(crate) async fn waiting_in(call: &Call, w: &Workspace) -> Result<crate::WaitingLists, ApiError> {
    // read already in this request, for this caller and workspace (GetLaunch's parts): not read again
    if let Some((_, got)) = call.waiting.get().filter(|(ws, _)| *ws == w.id) {
        return Ok(got.clone());
    }
    let me = call.p.member_id;
    let found = waiting(call, me).await?;
    let chans: std::collections::HashSet<i64> = call
        .db
        .query(
            "SELECT c.id FROM channels c WHERE c.workspace_id = $1 AND c.workspace_id IN \
             (SELECT workspace_id FROM workspace_members WHERE member_id = $2) AND (c.kind = 'channel' OR c.id IN \
             (SELECT channel_id FROM channel_members WHERE member_id = $2))",
            &[&w.id, &me],
        )
        .await?
        .iter()
        .map(|r| r.get(0))
        .collect();
    let got: crate::WaitingLists =
        found.into_iter().map(|part| part.into_iter().filter(|(_, ch, _)| chans.contains(ch)).collect()).collect();
    let _ = call.waiting.set((w.id, got.clone()));
    Ok(got)
}

const QUESTION_DAYS: f64 = 14.0;
const OFFLINE: f64 = 120.0; // thread_status.OFFLINE: a node not seen for this long is offline
const STUCK: f64 = 30.0 * 60.0; // thread_status.STUCK: a run with nothing for this long

/// decisions.waiting: (Needs you, Asked of you) in every workspace, each (post, its channel, kind): Needs you's
/// decision, stuck and offline, newest first; Asked of you's question and request, oldest first; the newest 50 of
/// each.
async fn waiting(call: &Call, me: i64) -> Result<[Vec<(i64, i64, &'static str)>; 2], ApiError> {
    let db = &call.db;
    let done: std::collections::HashSet<i64> = db
        .query("SELECT message_id FROM needs_you_done WHERE member_id = $1", &[&me])
        .await?
        .iter()
        .map(|r| r.get(0))
        .collect();
    let has = |v: Option<&Value>| v.and_then(Value::as_array).is_some_and(|a| a.iter().any(|m| m.as_i64() == Some(me)));
    let meta = |t: Option<String>| t.and_then(|t| serde_json::from_str::<Value>(&t).ok()).unwrap_or(Value::Null);
    let mut items: std::collections::BTreeMap<i64, &'static str> = Default::default();
    for r in db
        .query(
            "SELECT id, meta FROM messages WHERE deleted = 0 AND (meta::jsonb #>> '{decision,status}') = 'open' \
             ORDER BY id DESC LIMIT 200",
            &[],
        )
        .await?
    {
        let id: i64 = r.get(0);
        if !done.contains(&id) && has(meta(r.get(1)).get("decision").and_then(|d| d.get("for"))) {
            items.insert(id, "decision");
        }
    }
    let since = crate::now() - QUESTION_DAYS * 86400.0;
    // (id, channel, author, kind) of the asks: posts that name them in `needs`, and agents' that @mention them
    let mut asking: Vec<(i64, i64, i64, &'static str)> = vec![];
    for r in db
        .query(
            "SELECT m.id, m.channel_id, m.author_id, m.kind, m.meta FROM messages m WHERE m.deleted = 0 \
             AND m.created_at > $1 AND (m.meta::jsonb #>> '{needs}') IS NOT NULL ORDER BY m.id DESC LIMIT 200",
            &[&since],
        )
        .await?
    {
        let m = meta(r.get(4));
        if has(m.get("needs")) {
            let card = r.get::<_, String>(3) == "permission" || m.get("secret_request").is_some();
            asking.push((r.get(0), r.get(1), r.get(2), if card { "decision" } else { "request" }));
        }
    }
    for r in db
        .query(
            "SELECT m.id, m.channel_id, m.author_id, m.body, m.meta FROM mentions x \
             JOIN messages m ON m.id = x.message_id JOIN members a ON a.id = m.author_id \
             WHERE x.member_id = $1 AND a.kind = 'agent' AND m.deleted = 0 AND m.created_at > $2 \
             ORDER BY m.id DESC LIMIT 200",
            &[&me, &since],
        )
        .await?
    {
        let id: i64 = r.get(0);
        let decided = meta(r.get(4)).get("decision").is_some_and(truthy);
        if !asking.iter().any(|a| a.0 == id) && !decided {
            if let Some(kind) = asks(&r.get::<_, String>(3)) {
                asking.push((id, r.get(1), r.get(2), kind));
            }
        }
    }
    let gone = answered(call, me, &asking).await?;
    let mut waits: std::collections::BTreeMap<i64, &'static str> = Default::default();
    for (id, _, _, kind) in &asking {
        if !items.contains_key(id) && !done.contains(id) && !gone.contains(id) {
            if *kind == "question" || *kind == "request" {
                waits.insert(*id, kind);
            } else {
                items.insert(*id, kind);
            }
        }
    }
    // a run your post woke that's stuck or lost its node (thread_status.stuck_runs), the first run for a post saying why
    let runs = db
        .query(
            "SELECT r.trigger_message_id, r.started_at, r.activity_at, (SELECT name FROM machines WHERE id = \
             COALESCE(m.wake_machine_id, m.spawned_machine_id, m.machine_id)) FROM agent_runs r \
             JOIN members m ON m.id = r.member_id WHERE r.status = 'running' AND r.trigger_message_id IS NOT NULL",
            &[],
        )
        .await?;
    let names: Vec<String> =
        runs.iter().filter_map(|r| r.get::<_, Option<String>>(3)).filter(|n| !n.is_empty()).collect();
    let seen: std::collections::HashMap<String, Option<f64>> = if names.is_empty() {
        Default::default()
    } else {
        db.query("SELECT name, last_seen FROM agents WHERE name = ANY($1)", &[&names])
            .await?
            .iter()
            .map(|r| (r.get(0), r.get(1)))
            .collect()
    };
    let now = crate::now();
    let mut stuck: Vec<(i64, &'static str)> = vec![];
    for r in &runs {
        let (post, started, active, machine): (i64, f64, Option<f64>, Option<String>) =
            (r.get(0), r.get(1), r.get(2), r.get(3));
        let last = machine.as_ref().filter(|m| !m.is_empty()).and_then(|m| seen.get(m));
        let kind = match last {
            Some(Some(at)) if now - at > OFFLINE => "offline",
            Some(None) => return Err(ApiError::to_python("a node never seen")),
            _ if now - active.filter(|a| *a != 0.0).unwrap_or(started) >= STUCK => "stuck",
            _ => continue,
        };
        if !items.contains_key(&post)
            && !waits.contains_key(&post)
            && !done.contains(&post)
            && !stuck.iter().any(|s| s.0 == post)
        {
            stuck.push((post, kind));
        }
    }
    if !stuck.is_empty() {
        let ids: Vec<i64> = stuck.iter().map(|s| s.0).collect();
        for r in db
            .query("SELECT id FROM messages WHERE id = ANY($1) AND deleted = 0 AND author_id = $2", &[&ids, &me])
            .await?
        {
            let id: i64 = r.get(0);
            items.insert(id, stuck.iter().find(|s| s.0 == id).unwrap().1);
        }
    }
    let keep: Vec<i64> = items.keys().rev().take(50).copied().collect();
    let mut keep_asks: Vec<i64> = waits.keys().rev().take(50).copied().collect();
    keep_asks.reverse();
    let ids: Vec<i64> = keep.iter().chain(&keep_asks).copied().collect();
    if ids.is_empty() {
        return Ok([vec![], vec![]]);
    }
    let channels: std::collections::HashMap<i64, i64> = db
        .query("SELECT id, channel_id FROM messages WHERE id = ANY($1)", &[&ids])
        .await?
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect();
    let list = |ids: &[i64], kinds: &std::collections::BTreeMap<i64, &'static str>| {
        ids.iter().filter_map(|id| channels.get(id).map(|ch| (*id, *ch, kinds[id]))).collect::<Vec<_>>()
    };
    Ok([list(&keep, &items), list(&keep_asks, &waits)])
}

/// decisions.asks: "question" or "request" when a post asks something of whoever it @mentions, by its words outside
/// code and links.
fn asks(body: &str) -> Option<&'static str> {
    static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)```.*?```|`[^`\n]*`").unwrap());
    static URL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"https?://\S+|(?:pointman|messageboard|dailies)://\S+").unwrap());
    static QUESTION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"\?(\s|$|["'”)*_])"#).unwrap());
    static ASKS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?im)\b(?:could|can|would|will) you\b|\bplease\b|\byourself\b",
            r"|\byour (?:call|ok|okay|approval|answer|go-ahead|say-so|tap)\b",
            r"|\b(?:needs?|waits? on|waiting on|blocked on|up to|over to) you\b|\bfor you to\b",
            r"|\bonce you\b|\b(?:tell me|let me know) (?:once|when)\b",
            r"|\b(?:things?|steps?|picks?|calls?|questions?|decisions?|asks?|jobs?) for you\b",
            r"|^\W*for you\b|\byou(?:'ll| will)? need to\b|\bneeds? your\b",
        ))
        .unwrap()
    });
    let text = URL.replace_all(&CODE.replace_all(body, " "), " ").into_owned();
    if QUESTION.is_match(&text) {
        Some("question")
    } else {
        ASKS.is_match(&text).then_some("request")
    }
}

/// decisions.answered: which of these asks the member's own posts have answered. Each post of theirs in a channel
/// answers the newest ask there since their post before it, and the newest from each agent it @mentions.
async fn answered(
    call: &Call,
    me: i64,
    asks: &[(i64, i64, i64, &'static str)],
) -> Result<std::collections::HashSet<i64>, ApiError> {
    let mut done = std::collections::HashSet::new();
    let chans: Vec<i64> = asks.iter().map(|a| a.1).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
    if chans.is_empty() {
        return Ok(done);
    }
    let mine = call
        .db
        .query(
            "SELECT id, body, channel_id FROM messages WHERE channel_id = ANY($1) AND author_id = $2 AND deleted = 0 \
             ORDER BY id",
            &[&chans, &me],
        )
        .await?;
    let slug = Slugger::new(call).await?;
    let mentioned: Vec<std::collections::BTreeSet<String>> =
        mine.iter().map(|m| mentioned_handles(&slug.slug(&m.get::<_, String>(1)))).collect();
    let handles: Vec<String> =
        mentioned.iter().flatten().cloned().collect::<std::collections::BTreeSet<_>>().into_iter().collect();
    let ids: std::collections::HashMap<String, i64> = if handles.is_empty() {
        Default::default()
    } else {
        call.db
            .query("SELECT handle, id FROM members WHERE handle = ANY($1)", &[&handles])
            .await?
            .iter()
            .map(|r| (r.get(0), r.get(1)))
            .collect()
    };
    for ch in &chans {
        let rows: Vec<&(i64, i64, i64, &str)> = asks.iter().filter(|a| a.1 == *ch).collect();
        let mut prev = 0;
        for (m, handles) in mine.iter().zip(&mentioned).filter(|(m, _)| m.get::<_, i64>(2) == *ch) {
            let id: i64 = m.get(0);
            let window: Vec<&&(i64, i64, i64, &str)> = rows.iter().filter(|r| prev < r.0 && r.0 < id).collect();
            if let Some(newest) = window.iter().map(|r| r.0).max() {
                done.insert(newest);
                for h in handles {
                    if let Some(theirs) = window.iter().filter(|r| Some(&r.2) == ids.get(h)).map(|r| r.0).max() {
                        done.insert(theirs);
                    }
                }
            }
            prev = id;
        }
    }
    Ok(done)
}

/// board.mentioned_handles: the handles a text @mentions, lowercased, those in code left out.
fn mentioned_handles(body: &str) -> std::collections::BTreeSet<String> {
    static MENTION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)@([a-z0-9][a-z0-9_-]{0,31})").unwrap());
    let text = without_code(body);
    MENTION
        .captures_iter(&text)
        .filter(|m| {
            !text[..m.get(0).unwrap().start()].chars().next_back().is_some_and(|c| word(c) || "@/.:".contains(c))
        })
        .map(|m| m[1].to_lowercase())
        .collect()
}

/// Python's `\w` for one character.
fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// board.CODE's substitution, `(`+).*?\1` (a run of backticks to the next run as long) each made a space, as Python's
/// backtracking finds them: the longest opening first, then shorter ones, then the next character.
fn without_code(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let b = text.as_bytes();
    while i < b.len() {
        if b[i] != b'`' {
            let c = text[i..].chars().next().unwrap();
            out.push(c);
            i += c.len_utf8();
            continue;
        }
        let run = b[i..].iter().take_while(|c| **c == b'`').count();
        let found = (1..=run).rev().find_map(|n| text[i + n..].find(&"`".repeat(n)).map(|j| i + n + j + n));
        match found {
            Some(end) => {
                out.push(' ');
                i = end;
            }
            None => {
                out.push('`');
                i += 1;
            }
        }
    }
    out
}

/// board.slugger: each `@Shown Name` (a name chosen as the handle as shown, slugging to it) as its `@handle`.
struct Slugger {
    names: Vec<(String, String)>,
}

impl Slugger {
    async fn new(call: &Call) -> Result<Self, ApiError> {
        static SHOWN: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"^[A-Za-z0-9](?:[A-Za-z0-9_.()\[\]-]| )*$").unwrap());
        static DROP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\[\]()]").unwrap());
        static JOIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^a-z0-9_]+").unwrap());
        let mut names: Vec<(String, String)> = call
            .db
            .query("SELECT handle, name FROM members WHERE shown = 1 AND name <> handle", &[])
            .await?
            .iter()
            .map(|r| (r.get::<_, String>(1), r.get::<_, String>(0)))
            .filter(|(name, handle)| {
                SHOWN.is_match(name)
                    && !name.contains("  ")
                    && JOIN.replace_all(&DROP.replace_all(&name.to_lowercase(), ""), "-").trim_matches('-') == handle
            })
            .collect();
        names.sort_by_key(|(n, _)| std::cmp::Reverse(n.chars().count()));
        Ok(Slugger { names })
    }

    /// shown_mentions' `(?<![\w@/.:])@(names)(?![\w-])`, any case, each replaced with `@handle`.
    fn slug(&self, text: &str) -> String {
        if self.names.is_empty() || !text.contains('@') {
            return text.to_string();
        }
        let mut out = String::with_capacity(text.len());
        let mut i = 0;
        while i < text.len() {
            let c = text[i..].chars().next().unwrap();
            let before_ok = !text[..i].chars().next_back().is_some_and(|p| word(p) || "@/.:".contains(p));
            if c == '@' && before_ok {
                let rest = &text[i + 1..];
                let hit = self.names.iter().find(|(name, _)| {
                    rest.get(..name.len()).is_some_and(|s| s.eq_ignore_ascii_case(name))
                        && !rest[name.len()..].chars().next().is_some_and(|n| word(n) || n == '-')
                });
                if let Some((name, handle)) = hit {
                    out.push('@');
                    out.push_str(handle);
                    i += 1 + name.len();
                    continue;
                }
            }
            out.push(c);
            i += c.len_utf8();
        }
        out
    }
}
