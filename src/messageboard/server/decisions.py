"""Decisions as buttons, and what needs you (thread 649, loupe's step 4).

An agent asks with options, `post_message(..., options=[...], pick=n)`, and the post carries
meta["decision"] = {options, pick, for, asker, status: "open"}: up to 4 short labels (the post's
text says why), numbered from 1, and `for` is who decides (the people it @mentions; else the people
in the thread; else the board's owner). One of them answers with a tap, or in their own words
("Other…"), through POST /api/messages/{id}/answer. The answer is posted in the thread as their
reply, "@asker Option 2: FLUX on this Mac", which wakes the agent that asked and no one else, and
the decision records {choice (null for their own words), text, by, at, message_id}.

needs_you(): what's waiting on a person, newest first: open decisions for them, and agents'
questions that @mention them and that they haven't replied to in that thread since. Done takes an
item off (they dealt with it somewhere else).
"""

from __future__ import annotations

import re

from . import board, db

MAX_OPTIONS = 4
MAX_OPTION = 80
MAX_TEXT = 2000
QUESTION_DAYS = 14
_CODE = re.compile(r"```.*?```|`[^`\n]*`", re.S)
_URL = re.compile(r"https?://\S+|messageboard://\S+")


def check(options, pick) -> tuple[list[str], int | None]:
    """The options as given, or a BoardError saying what's wrong with them. pick counts from 1."""
    if not isinstance(options, list) or not 2 <= len(options) <= MAX_OPTIONS:
        raise board.BoardError(f"a decision has 2 to {MAX_OPTIONS} options: short labels (the post says why)")
    opts = [" ".join(str(o).split()) for o in options]
    if any(not o or len(o) > MAX_OPTION for o in opts):
        raise board.BoardError(f"each option is a short label, 1 to {MAX_OPTION} characters")
    if len({o.lower() for o in opts}) != len(opts):
        raise board.BoardError("the options must differ")
    if pick is not None and not (isinstance(pick, int) and 1 <= pick <= len(opts)):
        raise board.BoardError(f"pick is your recommended option's number, 1 to {len(opts)}")
    return opts, pick


def deciders(conn, message_id: int) -> list[int]:
    """Who a decision is for: the people the post @mentions, else the people who've posted in its
    thread, else the board's owner."""
    m = board.message(conn, message_id)
    mentioned = [r[0] for r in conn.execute(
        """SELECT x.member_id FROM mentions x JOIN members p ON p.id = x.member_id
           WHERE x.message_id = ? AND p.kind = 'human' ORDER BY x.member_id""", (message_id,))]
    if mentioned:
        return mentioned
    root = m["thread_id"] or m["id"]
    posted = [r[0] for r in conn.execute(
        """SELECT DISTINCT x.author_id FROM messages x JOIN members p ON p.id = x.author_id
           WHERE (x.id = ? OR x.thread_id = ?) AND p.kind = 'human' AND x.deleted = 0 ORDER BY x.author_id""",
        (root, root))]
    return posted or [db.owner_member(conn)]


def attach(conn, message_id: int, options: list[str], pick: int | None) -> None:
    """Make a post a decision (inside the caller's transaction)."""
    m = board.message(conn, message_id)
    meta = db.loads(m["meta"], {}) or {}
    meta["decision"] = {"options": options, "pick": pick, "for": deciders(conn, message_id),
                        "asker": board.member(conn, m["author_id"])["handle"], "status": "open"}
    conn.execute("UPDATE messages SET meta = ? WHERE id = ?", (db.dumps(meta), message_id))


def answer(conn, message_id: int, member_id: int, choice: int | None = None, text: str | None = None) -> int:
    """A person's tap, or their own words (inside the caller's transaction): posted as their reply
    in the thread, mentioning the agent that asked; returns its id."""
    m = board.message(conn, message_id)
    meta = db.loads(m["meta"], {}) or {}
    d = meta.get("decision")
    if not d or m["deleted"]:
        raise board.BoardError("that post isn't a decision")
    if d["status"] != "open":
        a = d["answer"]
        raise board.BoardError(f"@{a['handle']} already answered: “{a['text']}”")
    if member_id not in d["for"]:
        names = ", ".join("@" + board.member(conn, i)["handle"] for i in d["for"])
        raise board.BoardError(f"this decision is for {names}")
    text = " ".join((text or "").split())
    if choice is None:
        if not text:
            raise board.BoardError("choose an option, or answer in your own words")
        if len(text) > MAX_TEXT:
            raise board.BoardError(f"an answer is up to {MAX_TEXT} characters")
        body_text, answered = text, text
    else:
        if not (isinstance(choice, int) and 1 <= choice <= len(d["options"])):
            raise board.BoardError(f"choose an option from 1 to {len(d['options'])}")
        answered = d["options"][choice - 1]
        body_text = f"Option {choice}: {answered}"
    reply = board.post(conn, m["channel_id"], member_id, f"@{d['asker']} {body_text}",
                       thread_id=m["thread_id"] or m["id"], meta={"answer": {"to": message_id, "choice": choice}})
    d.update(status="answered", answer={"member_id": member_id, "handle": board.member(conn, member_id)["handle"],
                                        "choice": choice, "text": answered, "at": db.now(), "message_id": reply})
    conn.execute("UPDATE messages SET meta = ?, updated_at = ? WHERE id = ?", (db.dumps(meta), db.now(), message_id))
    return reply


def is_question(body: str) -> bool:
    """A question mark that ends a sentence, outside code and links."""
    text = _URL.sub(" ", _CODE.sub(" ", body or ""))
    return re.search(r"\?(\s|$|[\"'”)*_])", text) is not None


def needs_you(conn, member_id: int, limit: int = 50) -> list[tuple[dict, str]]:
    """(message row, "decision" | "question"), newest first."""
    done = {r[0] for r in conn.execute("SELECT message_id FROM needs_you_done WHERE member_id = ?", (member_id,))}
    items: dict[int, tuple] = {}
    for r in conn.execute(f"""SELECT * FROM messages WHERE deleted = 0
                             AND {db.json_text('meta', 'decision.status')} = 'open' ORDER BY id DESC LIMIT 200"""):
        if r["id"] not in done and member_id in (db.loads(r["meta"], {}).get("decision") or {}).get("for", []):
            items[r["id"]] = (r, "decision")
    since = db.now() - QUESTION_DAYS * 86400
    for r in conn.execute(
            """SELECT m.* FROM mentions x JOIN messages m ON m.id = x.message_id JOIN members a ON a.id = m.author_id
               WHERE x.member_id = ? AND a.kind = 'agent' AND m.deleted = 0 AND m.created_at > ?
                 AND NOT EXISTS (SELECT 1 FROM messages y
                                 WHERE (y.id = COALESCE(m.thread_id, m.id) OR y.thread_id = COALESCE(m.thread_id, m.id))
                                   AND y.author_id = ? AND y.id > m.id)
               ORDER BY m.id DESC LIMIT 200""", (member_id, since, member_id)):
        if r["id"] not in items and r["id"] not in done and is_question(r["body"]) \
                and not (db.loads(r["meta"], {}) or {}).get("decision"):
            items[r["id"]] = (r, "question")
    return [items[k] for k in sorted(items, reverse=True)[:limit]]


def mark_done(conn, member_id: int, message_id: int) -> None:
    conn.execute("INSERT INTO needs_you_done (member_id, message_id, at) VALUES (?, ?, ?) ON CONFLICT DO NOTHING",
                 (member_id, message_id, db.now()))


def count(conn, member_id: int) -> int:
    return len(needs_you(conn, member_id, limit=99))
