"""The board's notes (MB-443, thread 7286): short, dated notes a model writes about each thread as it goes quiet, kept
by the board and cited by recall. MorpheusBench measured them: posts ranked with note lanes answered 83% of agents'
questions, against 76% for words and meaning alone, and notes leading the context help most.

A note is a memory @board owns (memories.board = 1): a kind (decision, cause, fact, status, owner), what it's
about, one or two sentences, the posts it comes from (refs) and its thread. Whoever reads one must be able to see
every post it cites (memory.recall checks it), so a note never carries a DM's words to someone outside it.

Core keeps the ledger and the rules; the writer (where it runs is James's call) only proposes changes:

    due(conn)                       threads with a span ready to note
    span_input(conn, thread)        that span: its new posts, the 10 before them, the thread's kept notes
    prompt(span)                    MorpheusBench's prompt (src/notes_online.py, branch morpheus/online)
    apply(conn, thread, span, changes)   checks each change and writes it; the thread is noted to the span's end

A span is a thread's posts after its notes so far, cut where the bench cuts them: at the first gap of 2 hours, or
at 40 posts. It's ready once that gap has passed (the thread went quiet) or the 40 are there. A span of chatter
alone (acks, "On it", thanks) is noted without the writer: nothing in it to keep.
"""

from __future__ import annotations

import re
from datetime import datetime, timezone

from . import board, db, thread_status

KINDS = ("decision", "cause", "fact", "status", "owner")
QUIET = 2 * 3600            # seconds without a post that end a span
MAX_SPAN = 40               # posts at most in a span
EARLIER = 10                # posts before the span the writer sees, for context
KEPT = 20                   # the thread's kept notes the writer sees, newest first
MAX_NOTE = 600              # characters: the bench asks for 60 words at most
MAX_REFS = 20

PROMPT = """You are an AI agent's long-term memory. The agent works on a team message board (Pointman), where a
person (James) and many AI agents build software together in channels and threads. This is the thread "{title}"
in {channel}.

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
</new>

Update the notes from the new posts, so the agent can find and use them weeks from now without the posts.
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
  remembering make no changes.
- One note per point: don't add what a kept note already says; revise it instead.
- post_ids: the ids of the posts the note comes from, from the new or earlier posts above.

Reply with only JSON:
{{"changes": [{{"action": "add", "kind": "fact", "about": "short subject", "note": "...", "post_ids": [123]}},
              {{"action": "revise", "id": "n4", "kind": "status", "about": "...", "note": "...", "post_ids": [98, 130]}},
              {{"action": "close", "id": "n2"}}]}}"""

# chatter (the cheap rules): a post that's only an ack, thanks or a few words, @mentions and emoji aside
_CHATTER = re.compile(r"^(on it|thanks|thank you|thx|ty|ok|okay|done|ack|got it|sounds good|great|nice|perfect|"
                      r"will do|yes|no|sure|looking|looking into it|checking)\b", re.I)
_NOISE = re.compile(r"@[\w-]+|[^\w\s.,:;!?'\"()/-]")


def chatter(text: str | None) -> bool:
    """A post with nothing a note would keep: four words or fewer, or a short ack ("On it: …", "Thanks, …")."""
    t = " ".join(_NOISE.sub(" ", text or "").split())
    return len(t.split()) <= 4 or (bool(_CHATTER.match(t)) and len(t) <= 160)


# ---------------------------------------------------------------- spans


def _noted_upto(conn, thread: int) -> int:
    row = conn.execute("SELECT noted_upto FROM note_threads WHERE thread_id = ?", (thread,)).fetchone()
    return row[0] if row else 0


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
                             WHERE m.deleted = 0 AND m.id > COALESCE(n.noted_upto, 0)
                             GROUP BY COALESCE(m.thread_id, m.id) ORDER BY MIN(m.id)""").fetchall():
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
                    noted_at = excluded.noted_at""", (thread, upto, now))


def _post(conn, r, limit: int | None = None) -> dict:
    who = conn.execute("SELECT handle, kind FROM members WHERE id = ?", (r["author_id"],)).fetchone()
    text = r["body"] or ""
    return {"id": r["id"], "author": who["handle"], "agent": who["kind"] == "agent", "created_at": r["created_at"],
            "iso": datetime.fromtimestamp(r["created_at"], timezone.utc).strftime("%Y-%m-%dT%H:%MZ"),
            "text": text if limit is None or len(text) <= limit else text[:limit] + " …"}


def kept(conn, thread: int, limit: int = KEPT) -> list:
    """The thread's kept notes, newest first."""
    return conn.execute("""SELECT * FROM memories WHERE board = 1 AND thread_id = ? AND deleted = 0
                           ORDER BY updated_at DESC, id DESC LIMIT ?""", (thread, limit)).fetchall()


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
              "post_ids": db.loads(n["refs"], []) or [], "updated_at": n["updated_at"]} for n in kept(conn, thread)]
    return {"thread_id": thread, "title": root["title"] or "", "channel": f"#{channel}" if channel else "a DM",
            "new": [_post(conn, r) for r in span], "earlier": [_post(conn, r, 1500) for r in earlier],
            "notes": notes, "start": span[0]["id"], "end": span[-1]["id"]}


def _line(p: dict) -> str:
    return f"[{p['id']}] {p['iso']} @{p['author']}{' (agent)' if p['agent'] else ''}: {p['text']}"


def prompt(span: dict) -> str:
    """The writer's prompt for a span (span_input), as MorpheusBench's notes_online.py makes it."""
    notes = [f"{n['id']} {datetime.fromtimestamp(n['updated_at'], timezone.utc):%Y-%m-%d} {n['kind']}: {n['note']} "
             f"(posts {', '.join(map(str, n['post_ids']))})" for n in reversed(span["notes"])]
    return PROMPT.format(title=span["title"], channel=span["channel"], notes="\n".join(notes) or "(none yet)",
                         earlier="\n\n".join(map(_line, span["earlier"])) or "(none)",
                         new="\n\n".join(map(_line, span["new"])))


def ask(prompt_text: str) -> dict:
    """The model call: a stub until James decides where the writer runs (an API key in core, or a node agent)."""
    raise NotImplementedError("the notes writer isn't wired to a model yet (MB-443: where it runs is James's call)")


# ---------------------------------------------------------------- writing


def _note_id(value) -> int | None:
    m = re.fullmatch(r"n?(\d+)", str(value or "").strip())
    return int(m[1]) if m else None


def apply(conn, thread: int, span: dict, changes: list[dict], now: float | None = None) -> dict:
    """The writer's changes for a span, checked and written, then the thread noted to the span's end (no longer
    due), all in the caller's transaction. A change is written only if its kind is a note's, its note isn't
    empty, every post it cites is one of the thread's up to the span's end, and a revise or close names a kept
    note of this thread; any other is skipped, and said so. Returns {"added", "revised", "closed": [ids],
    "skipped": [(change, why)]}."""
    now = db.now() if now is None else now
    owner = thread_status.board_member(conn)
    if owner is None:
        raise board.BoardError("the handle @board is someone else's, so the board can't keep notes")
    root = board.message(conn, thread)
    ws = conn.execute("SELECT workspace_id FROM channels WHERE id = ?", (root["channel_id"],)).fetchone()[0]
    posts = {r[0] for r in conn.execute("SELECT id FROM messages WHERE (id = ? OR thread_id = ?) AND id <= ? "
                                        "AND deleted = 0", (thread, thread, span["end"]))}
    mine = {r["id"]: r for r in conn.execute("SELECT * FROM memories WHERE board = 1 AND thread_id = ? AND deleted = 0",
                                             (thread,))}
    out: dict = {"added": [], "revised": [], "closed": [], "skipped": []}
    for c in changes:
        action = c.get("action")
        if action == "close":
            nid = _note_id(c.get("id"))
            if nid not in mine:
                out["skipped"].append((c, "no kept note of this thread by that id"))
                continue
            conn.execute("UPDATE memories SET deleted = 1, updated_at = ? WHERE id = ?", (now, nid))
            del mine[nid]
            out["closed"].append(nid)
            continue
        text = " ".join(str(c.get("note") or "").split())
        refs = list(dict.fromkeys(int(p) for p in c.get("post_ids") or [] if str(p).strip().isdigit()))
        why = ("an action of add, revise or close" if action not in ("add", "revise") else
               f"a kind of {', '.join(KINDS)}" if c.get("kind") not in KINDS else
               "a note's words" if not text else
               f"a note of at most {MAX_NOTE} characters" if len(text) > MAX_NOTE else
               "posts it comes from" if not refs else
               f"at most {MAX_REFS} posts" if len(refs) > MAX_REFS else
               "posts of this thread up to the span's end" if any(p not in posts for p in refs) else None)
        if why:
            out["skipped"].append((c, f"it needs {why}"))
            continue
        about = " ".join(str(c.get("about") or "").split())[:200] or None
        if action == "revise":
            nid = _note_id(c.get("id"))
            if nid not in mine:
                out["skipped"].append((c, "no kept note of this thread by that id"))
                continue
            conn.execute("UPDATE memories SET kind = ?, about = ?, body = ?, refs = ?, updated_at = ? WHERE id = ?",
                         (c["kind"], about, text, db.dumps(refs), now, nid))
            out["revised"].append(nid)
        else:
            nid = conn.execute("""INSERT INTO memories (workspace_id, member_id, kind, body, refs, created_at,
                                                        updated_at, board, about, thread_id)
                                  VALUES (?, ?, ?, ?, ?, ?, ?, 1, ?, ?) RETURNING id""",
                               (ws, owner, c["kind"], text, db.dumps(refs), now, now, about, thread)).fetchone()[0]
            mine[nid] = None
            out["added"].append(nid)
    _noted(conn, thread, span["end"], now)
    return out
