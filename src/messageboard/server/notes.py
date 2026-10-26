"""The board's notes (MB-443, thread 7286): short, dated notes a model writes about each thread as it goes quiet, kept
by the board and cited by recall. MorpheusBench measured them written as core writes them, through the API with Sonnet
5.5 and the least thinking: with the top notes leading the context (2k characters of notes, then 6k of posts) agents
answered 80% of its questions, against 76% for posts found by words and meaning, for about $0.52 a day batched
(morpheus, thread 7286 [10211]).

A note is a memory @board owns (memories.board = 1): a kind (decision, cause, fact, status, owner), what it's
about, one or two sentences, the posts it comes from (refs) and its thread. Whoever reads one must be able to see
every post it cites (memory.recall checks it), so a note never carries a DM's words to someone outside it.

Core keeps the ledger and the rules; the writer only proposes changes:

    due(conn)                       threads with a span ready to note
    span_input(conn, thread)        that span: its new posts, the 10 before them, the thread's kept notes
    prompt(span)                    the thread's part of MorpheusBench's prompt (src/notes_api.py); SYSTEM the rest
    apply(conn, thread, span, changes)   checks each change and writes it; the thread is noted to the span's end

A span is a thread's posts after its notes so far, cut where the bench cuts them: at the first gap of 2 hours, or
at 40 posts. It's ready once that gap has passed (the thread went quiet) or the 40 are there. A span of chatter
alone (acks, "On it", thanks) is noted without the writer: nothing in it to keep.

The writer is Anthropic's Messages API, called by core through the Message Batches API (half the price, and notes
can wait): tick() sends the spans due as one batch, keeps its id, and once the batch has ended applies each reply, JSON
in the shape of CHANGES (structured outputs: Sonnet 5.5 refuses a forced tool call, morpheus [10176]). It runs only
with ANTHROPIC_API_KEY set (app.py); without it there are no notes, and recall finds posts and memories as it always
has. Notes start where the writer first ran (start()): the posts before it are never noted.
"""

from __future__ import annotations

import json
import logging
import os
import re
from datetime import datetime, timezone

from ..env import env
from . import board, db, prices, settings, thread_status

log = logging.getLogger("messageboard.notes")
_capped_on: str | None = None   # the UTC day the cap was last logged: it's said once a day

KINDS = ("decision", "cause", "fact", "status", "owner")
QUIET = 2 * 3600            # seconds without a post that end a span
MAX_SPAN = 40               # posts at most in a span
EARLIER = 10                # posts before the span the writer sees, for context
KEPT = 40                   # the thread's kept notes the writer sees, newest first
MAX_NOTE = 600              # characters: the bench asks for 60 words at most
MAX_REFS = 20

MODEL = "claude-sonnet-5-5"     # the writer's model, the bench's (POINTMAN_NOTES_MODEL)
EVERY = 300                 # seconds between the writer's passes (app.py)
BATCH = 200                 # spans at most in a batch
THINKING = "between_tools"  # Sonnet 5.5's least thinking (it thinks by default); "default" sends none (Haiku 4.5)
THINKINGS = ("between_tools", "adaptive", "default")
MAX_TOKENS = 8000           # a reply's, thinking included (the bench's; replies run ~100 tokens)
TRIES = 3                   # failed replies for a span before it's noted without notes
BATCH_PRICE = 0.5           # the Batches API's price, of the list price, for every token
DAILY_USD = 3.0             # what the writer may spend a UTC day (POINTMAN_NOTES_DAILY_USD); the bench's day: ~$0.52
TOKENS = ("input", "output", "cache_read", "cache_write")

# MorpheusBench's prompt and schema as its API replay has them (src/notes_api.py), which measured the writer as core
# calls it: Sonnet 5.5 with the least thinking, 80% of questions answered with the top notes leading, against 76%
# without notes (morpheus, thread 7286 [10211]). What never changes is the system block the API caches; the thread is
# the user's turn. The bench names "a person (James)"; core says people.
SYSTEM = """You are an AI agent's long-term memory. The agent works on a team message board (Pointman), where people
and many AI agents build software together in channels and threads. Each time a thread goes quiet,
you get its kept notes, a few earlier posts for context and the new posts, and you update the notes from the new
posts, so the agent can find and use them weeks from now without the posts.

Kinds:
- decision: what was chosen, agreed or asked for, and who made the call.
- cause: why something broke or behaved as it did, or why a choice was made.
- fact: a specific detail: a number, name, setting, path, port, version, command, measurement, URL, design.
- status: whether something shipped, works, failed or is still pending, as of the latest post.
- owner: who owns, did, reported or was asked to do something.

Changes:
- add: a new point worth keeping from the new posts.
- revise: a kept note the new posts change (a status moved on, a decision reversed, a number corrected). Give its
  id and the whole revised note; it may cite old and new posts.
- close: a kept note that is no longer true and that no revised or added note replaces. Give its id.
- Leave every other kept note alone: don't list it.

Rules:
- Each note stands alone: name what it's about (the project, product, feature, file or bug, not "it", "this"
  or "the bug") and the people by their handles (@james, @scene), never by pronouns. One or two plain
  sentences, at most 60 words.
- Keep the specifics that make a note useful: numbers, names, paths, versions, ids like MB-12.
- Only what the posts state, not guesses.
- Skip chatter: greetings, "On it", thanks, progress pings with nothing new. New posts with nothing worth
  remembering make no changes (an empty list).
- One note per point: don't add what a kept note already says; revise it instead.
- Fields: `about` is 2 to 6 words naming the subject; `note` is the note itself, the full statement. `id` is
  empty for an add.
- post_ids: the ids of the posts the note comes from, from the new or earlier posts given. For a close, give
  the kept note's id and leave the other fields empty."""

USER = """The thread "{title}" in {channel}.

Notes already kept for this thread (id, date, kind: note, cited posts):
<notes>
{notes}
</notes>

Earlier posts, for context (the notes above already cover them):
<earlier>
{earlier}
</earlier>

New posts since the notes were last updated:
<new>
{new}
</new>"""

# the reply's shape (structured outputs: the API holds the reply to it); apply checks each change all the same
CHANGES = {
    "type": "object",
    "properties": {"changes": {"type": "array", "items": {
        "type": "object",
        "properties": {"action": {"type": "string", "enum": ["add", "revise", "close"]},
                       "id": {"type": "string", "description": "the kept note's id for revise or close; empty for add"},
                       "kind": {"type": "string", "enum": [*KINDS, ""]},
                       "about": {"type": "string", "description": "2 to 6 words naming the subject"},
                       "note": {"type": "string", "description": "the note itself, one or two sentences"},
                       "post_ids": {"type": "array", "items": {"type": "integer"}}},
        "required": ["action", "id", "kind", "about", "note", "post_ids"],
        "additionalProperties": False}}},
    "required": ["changes"],
    "additionalProperties": False,
}

# chatter (the cheap rules): a post that's only an ack, thanks or a few words, @mentions and emoji aside
_CHATTER = re.compile(r"^(on it|thanks|thank you|thx|ty|ok|okay|done|ack|got it|sounds good|great|nice|perfect|"
                      r"will do|yes|no|sure|looking|looking into it|checking)\b", re.I)
_NOISE = re.compile(r"@[\w-]+|[^\w\s.,:;!?'\"()/-]")


def chatter(text: str | None) -> bool:
    """A post with nothing a note would keep: four words or fewer, or a short ack ("On it: …", "Thanks, …")."""
    t = " ".join(_NOISE.sub(" ", text or "").split())
    return len(t.split()) <= 4 or (bool(_CHATTER.match(t)) and len(t) <= 160)


# ---------------------------------------------------------------- spans


def started(conn) -> int:
    """The newest post when notes started (start()), or 0."""
    row = conn.execute("SELECT post_id FROM notes_start").fetchone()
    return row[0] if row else 0


def start(conn, now: float | None = None) -> int:
    """Notes start here, once: at the newest post when the writer first runs, so the board's history before it is
    never noted, and never billed (morpheus, thread 7286 [10157]). Returns that post's id."""
    conn.execute("""INSERT INTO notes_start (one, post_id, started_at)
                    VALUES (1, (SELECT COALESCE(MAX(id), 0) FROM messages), ?) ON CONFLICT (one) DO NOTHING""",
                 (db.now() if now is None else now,))
    return started(conn)


def _noted_upto(conn, thread: int) -> int:
    row = conn.execute("SELECT noted_upto FROM note_threads WHERE thread_id = ?", (thread,)).fetchone()
    return max(row[0] if row else 0, started(conn))


def _span(conn, thread: int, now: float) -> list | None:
    """The thread's next span (rows, oldest first) if it's ready, else None."""
    after = _noted_upto(conn, thread)
    rows = conn.execute("""SELECT * FROM messages WHERE (id = ? OR thread_id = ?) AND id > ? AND deleted = 0
                           ORDER BY id LIMIT ?""", (thread, thread, after, MAX_SPAN + 1)).fetchall()
    span = []
    for r in rows:
        if span and (r["created_at"] - span[-1]["created_at"] >= QUIET or len(span) >= MAX_SPAN):
            return span                                # cut by a gap, or full: ready
        span.append(r)
    if span and (len(span) >= MAX_SPAN or now - span[-1]["created_at"] >= QUIET):
        return span                                    # the thread has gone quiet since
    return None


def due(conn, now: float | None = None, limit: int = 50) -> list[int]:
    """Threads with a span ready to note, the longest waiting first. Spans of chatter alone are noted on the way,
    without the writer."""
    now = db.now() if now is None else now
    out = []
    for r in conn.execute("""SELECT COALESCE(m.thread_id, m.id) AS thread, MIN(m.id) AS first
                             FROM messages m LEFT JOIN note_threads n ON n.thread_id = COALESCE(m.thread_id, m.id)
                             WHERE m.deleted = 0 AND m.id > ? AND m.id > COALESCE(n.noted_upto, 0)
                             GROUP BY COALESCE(m.thread_id, m.id) ORDER BY MIN(m.id)""", (started(conn),)).fetchall():
        while (span := _span(conn, r["thread"], now)) and all(chatter(p["body"]) for p in span):
            _noted(conn, r["thread"], span[-1]["id"], now)
        if span:
            out.append(r["thread"])
            if len(out) >= limit:
                break
    return out


def _noted(conn, thread: int, upto: int, now: float) -> None:
    conn.execute("""INSERT INTO note_threads (thread_id, noted_upto, noted_at) VALUES (?, ?, ?)
                    ON CONFLICT (thread_id) DO UPDATE SET noted_upto = GREATEST(note_threads.noted_upto, excluded.noted_upto),
                    noted_at = excluded.noted_at, tries = 0""", (thread, upto, now))


def _post(conn, r, limit: int | None = None) -> dict:
    who = conn.execute("SELECT handle, kind FROM members WHERE id = ?", (r["author_id"],)).fetchone()
    text = r["body"] or ""
    return {"id": r["id"], "author": who["handle"], "agent": who["kind"] != "human", "created_at": r["created_at"],
            "iso": datetime.fromtimestamp(r["created_at"], timezone.utc).strftime("%Y-%m-%dT%H:%MZ"),
            "text": text if limit is None or len(text) <= limit else text[:limit] + " …"}


def kept(conn, thread: int, limit: int = KEPT) -> list:
    """The thread's kept notes, newest first, each with `cited_at`: when the latest post it cites was posted."""
    return conn.execute("""SELECT y.*, (SELECT MAX(m.created_at) FROM memory_posts p JOIN messages m ON m.id = p.post_id
                                       WHERE p.memory_id = y.id) AS cited_at
                           FROM memories y WHERE y.board = 1 AND y.thread_id = ? AND y.deleted = 0
                           ORDER BY y.updated_at DESC, y.id DESC LIMIT ?""", (thread, limit)).fetchall()


def span_input(conn, thread: int, now: float | None = None) -> dict | None:
    """What the writer sees for the thread's ready span, or None: the thread's title and channel, the span's posts
    (`new`), the EARLIER posts before them and the KEPT newest kept notes; `end` is the span's last post."""
    now = db.now() if now is None else now
    span = _span(conn, thread, now)
    if not span:
        return None
    root = board.message(conn, thread)
    channel = conn.execute("SELECT name FROM channels WHERE id = ?", (root["channel_id"],)).fetchone()[0]
    earlier = conn.execute("""SELECT * FROM messages WHERE (id = ? OR thread_id = ?) AND id < ? AND deleted = 0
                              ORDER BY id DESC LIMIT ?""", (thread, thread, span[0]["id"], EARLIER)).fetchall()[::-1]
    notes = [{"id": f"n{n['id']}", "kind": n["kind"], "about": n["about"], "note": n["body"],
              "post_ids": db.loads(n["refs"], []) or [], "updated_at": n["updated_at"],
              "cited_at": n["cited_at"] or n["updated_at"]} for n in kept(conn, thread)]
    return {"thread_id": thread, "title": root["title"] or "", "channel": f"#{channel}" if channel else "a DM",
            "new": [_post(conn, r) for r in span], "earlier": [_post(conn, r, 1500) for r in earlier],
            "notes": notes, "start": span[0]["id"], "end": span[-1]["id"]}


def _line(p: dict) -> str:
    return f"[{p['id']}] {p['iso']} @{p['author']}{' (agent)' if p['agent'] else ''}: {p['text']}"


def prompt(span: dict) -> str:
    """The writer's message for a span (span_input), as MorpheusBench's notes_api.py writes the thread's part:
    each kept note dated by the latest post it cites."""
    notes = [f"{n['id']} {datetime.fromtimestamp(n['cited_at'], timezone.utc):%Y-%m-%d} {n['kind']}: {n['note']} "
             f"(posts {', '.join(map(str, n['post_ids']))})" for n in reversed(span["notes"])]
    return USER.format(title=span["title"], channel=span["channel"], notes="\n".join(notes) or "(none yet)",
                       earlier="\n\n".join(map(_line, span["earlier"])) or "(none)",
                       new="\n\n".join(map(_line, span["new"])))


# ---------------------------------------------------------------- writing


def _note_id(value) -> int | None:
    m = re.fullmatch(r"n?(\d+)", str(value or "").strip())
    return int(m[1]) if m else None


def apply(conn, thread: int, span: dict, changes: list[dict], now: float | None = None) -> dict:
    """The writer's changes for a span, checked and written, then the thread noted to the span's end (no longer
    due), all in the caller's transaction, as MorpheusBench's replay applies them (src/notes_api.py). A change cites
    only posts of the thread up to the span's end (others it names are dropped) and needs one at least; an add needs
    a note's kind, a revise or close a kept note of this thread (a revise with no kind keeps the note's); a note
    needs words. Any other change is skipped, and said so. Returns {"added", "revised", "closed": [ids], "skipped":
    [(change, why)]}."""
    now = db.now() if now is None else now
    owner = thread_status.board_member(conn)
    if owner is None:
        raise board.BoardError("the handle @board is someone else's, so the board can't keep notes")
    root = board.message(conn, thread)
    ws = conn.execute("SELECT workspace_id FROM channels WHERE id = ?", (root["channel_id"],)).fetchone()[0]
    posts = {r[0] for r in conn.execute("SELECT id FROM messages WHERE (id = ? OR thread_id = ?) AND id <= ? "
                                        "AND deleted = 0", (thread, thread, span["end"]))}
    mine = {r["id"]: r["kind"] for r in conn.execute(
        "SELECT id, kind FROM memories WHERE board = 1 AND thread_id = ? AND deleted = 0", (thread,))}
    out: dict = {"added": [], "revised": [], "closed": [], "skipped": []}
    for c in changes:
        action = c.get("action")
        nid = _note_id(c.get("id")) if action in ("revise", "close") else None
        if action in ("revise", "close") and nid not in mine:
            out["skipped"].append((c, "no kept note of this thread by that id"))
            continue
        if action == "close":           # its words go with it (MB-649), as a forgotten memory's
            conn.execute("UPDATE memories SET deleted = 1, body = '', about = NULL, updated_at = ? WHERE id = ?",
                         (now, nid))
            del mine[nid]
            out["closed"].append(nid)
            continue
        text = " ".join(str(c.get("note") or "").split())
        about = " ".join(str(c.get("about") or "").split())
        if not text and len(about.split()) > 6:        # the note put in `about` (Haiku, now and then)
            text, about = about, ""
        refs = [p for p in dict.fromkeys(int(p) for p in c.get("post_ids") or [] if str(p).strip().isdigit())
                if p in posts]
        kind = c.get("kind") or (mine[nid] if action == "revise" else None)
        why = ("an action of add, revise or close" if action not in ("add", "revise") else
               f"a kind of {', '.join(KINDS)}" if kind not in KINDS else
               "a note's words" if not text else
               f"a note of at most {MAX_NOTE} characters" if len(text) > MAX_NOTE else
               "posts of this thread up to the span's end" if not refs else
               f"at most {MAX_REFS} posts" if len(refs) > MAX_REFS else None)
        if why:
            out["skipped"].append((c, f"it needs {why}"))
            continue
        about = about[:200] or None
        if action == "revise":
            conn.execute("UPDATE memories SET kind = ?, about = ?, body = ?, refs = ?, updated_at = ? WHERE id = ?",
                         (kind, about, text, db.dumps(refs), now, nid))
            out["revised"].append(nid)
        else:
            nid = conn.execute("""INSERT INTO memories (workspace_id, member_id, kind, body, refs, created_at,
                                                        updated_at, board, about, thread_id)
                                  VALUES (?, ?, ?, ?, ?, ?, ?, 1, ?, ?) RETURNING id""",
                               (ws, owner, kind, text, db.dumps(refs), now, now, about, thread)).fetchone()[0]
            out["added"].append(nid)
        mine[nid] = kind
    _noted(conn, thread, span["end"], now)
    return out


# ---------------------------------------------------------------- the writer: Anthropic's Message Batches API


def configured() -> dict | None:
    """The writer's settings ({"key", "model", "thinking"}), or None with no ANTHROPIC_API_KEY: notes are off. Read
    when core starts (app.py), so a value it can't use stops core with the variable's name."""
    cap = daily_usd()
    key = os.environ.get("ANTHROPIC_API_KEY")
    if not key:
        return None
    model = env("NOTES_MODEL", "claude-sonnet-5-5").strip()
    thinking = env("NOTES_THINKING", "between_tools").strip()
    if not model:
        raise settings.SettingError(f"{settings.given('NOTES_MODEL')} is empty: it names the notes writer's model")
    if thinking not in THINKINGS:
        raise settings.SettingError(f"{settings.given('NOTES_THINKING')}={thinking!r}: it's one of "
                                    f"{', '.join(THINKINGS)}")
    if usd(model, dict.fromkeys(TOKENS, 0)) is None:
        raise settings.SettingError(f"{settings.given('NOTES_MODEL')}={model!r} has no price in prices.py, so "
                                    "POINTMAN_NOTES_DAILY_USD couldn't count what it spends")
    return {"key": key, "model": model, "thinking": thinking, "daily_usd": cap}


def daily_usd() -> float:
    """What the writer may spend a UTC day, in dollars, at the Batches API's price (NOTES_DAILY_USD); 0 sends nothing."""
    value = env("NOTES_DAILY_USD", "3").strip()
    try:
        cap = float(value)
    except ValueError:
        cap = -1.0
    if not cap >= 0:
        raise settings.SettingError(f"{settings.given('NOTES_DAILY_USD')}={value!r}: dollars a day, 0 or more")
    return cap


def _utc_day(t: float) -> str:
    return datetime.fromtimestamp(t, timezone.utc).strftime("%Y-%m-%d")


def worst(span: dict, model: str = MODEL) -> float:
    """The most a span's request could cost (a batch's spans are paid for only once it has ended): its words at
    three characters a token, uncached, and a reply of MAX_TOKENS."""
    return usd(model, {"input": len(SYSTEM + prompt(span)) // 3, "output": MAX_TOKENS, "cache_read": 0,
                       "cache_write": 0}) or 0.0


def request(span: dict, model: str = MODEL, thinking: str = THINKING) -> dict:
    """The Messages API request for a span: the fixed instructions as a system block the API caches (on Sonnet 5.5;
    Haiku 4.5 caches nothing this short), the thread as the user's turn, and the reply held to CHANGES."""
    params = {"model": model, "max_tokens": MAX_TOKENS,
              "system": [{"type": "text", "text": SYSTEM, "cache_control": {"type": "ephemeral"}}],
              "output_config": {"format": {"type": "json_schema", "schema": CHANGES}},
              "messages": [{"role": "user", "content": prompt(span)}]}
    if thinking != "default":
        params["thinking"] = {"type": thinking}
    return params


def changes_in(result) -> tuple[list | None, str | None]:
    """A batch result's changes, or None and why there are none (an error, an expired request, a reply cut short,
    refused or not the JSON asked for)."""
    if result.type != "succeeded":
        error = getattr(getattr(getattr(result, "error", None), "error", None), "message", None)
        return None, result.type + (f": {error}" if error else "")
    message = result.message
    if message.stop_reason in ("max_tokens", "refusal"):
        return None, f"the reply stopped: {message.stop_reason}"
    text = next((b.text for b in message.content if b.type == "text"), None)
    try:
        data = json.loads(text or "")
    except ValueError:
        return None, "the reply isn't JSON"
    changes = data.get("changes") if isinstance(data, dict) else None
    if not isinstance(changes, list) or not all(isinstance(c, dict) for c in changes):
        return None, "the reply's changes aren't a list of changes"
    return changes, None


def tick(conn, client, model: str = MODEL, thinking: str = THINKING, now: float | None = None,
         limit: int = BATCH, daily_usd: float = DAILY_USD) -> dict:
    """One pass of the writer (app.py, every EVERY seconds with ANTHROPIC_API_KEY set; `client` is an
    anthropic.Anthropic). The batch in flight, once it has ended, is applied (finish); then, with none in flight, the
    spans due go out as a new batch, one a thread (a thread's next span waits for this one's notes). The batch's id is
    kept as soon as it's made, so a restart carries on with it.

    The day's spend is capped (shipwright, thread 7286 [10258]): a batch takes only the spans whose worst cost
    (worst()) the rest of today's `daily_usd` covers, so what ended batches cost a UTC day stays under it. Once no
    span fits, nothing goes out until the next UTC day, said once in the log; the spans due wait. Returns {"ended":
    what finish did, or None, "sent": the new batch's id, or None, "capped": whether the cap held spans back}."""
    global _capped_on
    now = db.now() if now is None else now
    start(conn, now)
    out = {"ended": None, "sent": None, "capped": False}
    row = conn.execute("SELECT * FROM note_batches WHERE ended_at IS NULL ORDER BY created_at LIMIT 1").fetchone()
    if row is not None:
        try:
            batch = client.messages.batches.retrieve(row["id"])
        except Exception as e:
            if getattr(e, "status_code", None) != 404:
                raise
            # gone (made with another key, or deleted): its spans are still due, and go out again
            conn.execute("UPDATE note_batches SET ended_at = ?, result = ? WHERE id = ?",
                         (now, db.dumps({"lost": str(e)[:300]}), row["id"]))
            log.warning("notes: batch %s is gone (%s); its spans go out again", row["id"], e)
            batch = None
        if batch is not None and batch.processing_status != "ended":
            return out
        if batch is not None:
            out["ended"] = finish(conn, client, row, now)
    spent = spend(conn, now - now % 86400, _utc_day, now)["today_usd"]
    left = daily_usd - spent
    spans = {}
    for thread in due(conn, now, limit):
        if span := span_input(conn, thread, now):
            if (cost := worst(span, model)) > left:
                out["capped"] = True
                continue                            # waits for tomorrow, or room in today's cap
            left -= cost
            spans[f"t{thread}-{span['end']}"] = span
    if out["capped"] and _capped_on != _utc_day(now):
        _capped_on = _utc_day(now)
        log.warning("notes: $%.2f spent today (UTC) of the $%.2f cap (POINTMAN_NOTES_DAILY_USD): threads due wait for "
                    "room, or tomorrow", spent, daily_usd)
    if not spans:
        return out
    batch = client.messages.batches.create(requests=[{"custom_id": cid, "params": request(span, model, thinking)}
                                                     for cid, span in spans.items()])
    conn.execute("INSERT INTO note_batches (id, model, spans, created_at) VALUES (?, ?, ?, ?)",
                 (batch.id, model, db.dumps({cid: {"thread_id": span["thread_id"], "start": span["start"],
                                                   "end": span["end"]} for cid, span in spans.items()}), now))
    log.info("notes: %d span(s) sent to %s, batch %s", len(spans), model, batch.id)
    out["sent"] = batch.id
    return out


def finish(conn, client, row, now: float | None = None) -> dict:
    """An ended batch's replies applied, each span with its thread's noting in a transaction of its own, so a restart
    part way through passes over the spans already applied (their thread is noted past them). A reply that fails
    counts against its span: at TRIES the span is noted without notes, so one bad span can't hold its thread up for
    good. Then the batch's tokens and what it did are kept with it, and logged. Returns what it did, its tokens and
    what they cost (`usd`)."""
    now = db.now() if now is None else now
    spans = db.loads(row["spans"], {})
    results = list(client.messages.batches.results(row["id"]))
    tokens = dict.fromkeys(TOKENS, 0)
    did = {"spans": len(spans), "applied": 0, "failed": 0, "added": 0, "revised": 0, "closed": 0, "skipped": 0}
    failed = []
    for r in results:
        span = spans.get(r.custom_id)
        if span is None:
            continue
        if r.result.type == "succeeded":
            u = r.result.message.usage
            for k, field in (("input", "input_tokens"), ("output", "output_tokens"),
                             ("cache_read", "cache_read_input_tokens"), ("cache_write", "cache_creation_input_tokens")):
                tokens[k] += getattr(u, field, 0) or 0
        changes, why = changes_in(r.result)
        if changes is None:
            failed.append((span, why))
            continue
        with db.transaction(conn):
            done = None if _noted_upto(conn, span["thread_id"]) >= span["end"] else \
                apply(conn, span["thread_id"], span, changes, now)
        if done is None:
            continue                                # applied before a restart
        did["applied"] += 1
        for k in ("added", "revised", "closed", "skipped"):
            did[k] += len(done[k])
        for change, why in done["skipped"]:
            log.info("notes: thread %d: a change skipped, %s: %s", span["thread_id"], why, json.dumps(change)[:300])
    did["failed"] = len(failed)
    with db.transaction(conn):
        for span, why in failed:
            _failed(conn, span, why, now)
        conn.execute("""UPDATE note_batches SET ended_at = ?, input = ?, output = ?, cache_read = ?, cache_write = ?,
                        result = ? WHERE id = ?""", (now, *(tokens[k] for k in TOKENS), db.dumps(did), row["id"]))
    cost = usd(row["model"], tokens)
    log.info("notes: batch %s ended: %d of %d span(s) applied (%d added, %d revised, %d closed, %d skipped), %d failed;"
             " tokens: %d in, %d out, %d cache read, %d cache write; %s", row["id"], did["applied"], did["spans"],
             did["added"], did["revised"], did["closed"], did["skipped"], did["failed"], *(tokens[k] for k in TOKENS),
             "unpriced" if cost is None else f"${cost:.4f}")
    return {**did, **tokens, "usd": cost}


def _failed(conn, span: dict, why: str, now: float) -> None:
    thread = span["thread_id"]
    tries = conn.execute("""INSERT INTO note_threads (thread_id, noted_upto, noted_at, tries) VALUES (?, ?, ?, 1)
                            ON CONFLICT (thread_id) DO UPDATE SET tries = note_threads.tries + 1 RETURNING tries""",
                         (thread, _noted_upto(conn, thread), now)).fetchone()[0]
    if tries >= TRIES:
        _noted(conn, thread, span["end"], now)
        log.warning("notes: thread %d's posts to %d noted without notes after %d failed replies (%s)", thread,
                    span["end"], tries, why)
    else:
        log.warning("notes: thread %d's posts to %d failed (%s), try %d of %d", thread, span["end"], why, tries, TRIES)


def usd(model: str, tokens) -> float | None:
    """What a batch's tokens cost: the list price (prices.py) at the Batches API's half; None for an unpriced model."""
    full = prices.api_usd(model, *(tokens[k] for k in ("input", "output", "cache_read", "cache_write")))
    return None if full is None else full * BATCH_PRICE


def spend(conn, since: float, day, now: float | None = None) -> dict:
    """The writer's batches that ended since `since`, by day (`day(t)` names a time's day): batches, spans, tokens and
    their cost; and the cap (`daily_usd`) with what today's batches, by the UTC day, have cost (`today_usd`). For
    usage.summary, so they're in the admin usage, and tick()."""
    now = db.now() if now is None else now
    midnight = now - now % 86400                    # the cap's day: UTC
    blank = lambda: {"batches": 0, "spans": 0, **dict.fromkeys(TOKENS, 0), "usd": 0.0}
    total, by, today = blank(), {}, 0.0
    for r in conn.execute("SELECT * FROM note_batches WHERE ended_at >= ? ORDER BY ended_at", (min(since, midnight),)):
        cost = usd(r["model"], r) or 0.0
        if r["ended_at"] >= midnight:
            today += cost
        if r["ended_at"] < since:
            continue
        for bucket in (total, by.setdefault(day(r["ended_at"]), blank())):
            bucket["batches"] += 1
            bucket["spans"] += len(db.loads(r["spans"], {}))
            for k in TOKENS:
                bucket[k] += r[k]
            bucket["usd"] += cost
    return {"total": total, "by_day": [{"day": d, **v} for d, v in sorted(by.items())], "batch_price": BATCH_PRICE,
            "today_usd": today, "daily_usd": daily_usd()}
