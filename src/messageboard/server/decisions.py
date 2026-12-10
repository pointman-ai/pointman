"""Decisions as buttons, and what needs you (thread 649, loupe's step 4).

An agent asks with an Ask block's choice, `create_post(..., blocks=["…", {"ask": {"choice": {"options": [...],
"pick": n}}}])`, and the post carries
meta["decision"] = {options, pick, for, asker, status: "open"}: up to 4 short labels (the post's
text says why), numbered from 1, and `for` is who decides (the people it @mentions; else the people
in the thread; else the board's owner). One of them answers with a tap, or in their own words
("Other…"), through AnswerDecision (POST /v1/…/decisions/{post}:answer). The answer is posted in the thread as their
reply, "@asker Option 2: FLUX on this Mac", which wakes the agent that asked and no one else, and
the decision records {choice (null for their own words), text, by, at, message_id}.

Settled in the thread (James, thread 649 [2220]): a decision can be made before anyone taps it, so
it fills itself in, status "settled", with how:
- "asker": the agent that asked says so, settle_decision(decision=<post>, choice=n) or settle();
- "reply": a person it's for replies in the thread naming an option ("option 2", "2.", its label);
- "asked_again": the asker asks a new decision in the same thread, which replaces the old one.
It then shows what was decided, by whom and where, and drops out of Needs you.

waiting(): what's waiting on a person, in two lists (MB-849; James, thread 2800 [34088], [34680]):
- Needs you, newest first: what an agent can't go on without. Open decisions for them, the cards that ask them
  (a permission request, ask_secret's), and runs their posts woke that are stuck.
- Asked of you, oldest first: agents' questions and requests ("run it yourself", "your OK") that @mention them,
  and posts that name them (needs=), which they haven't answered (answered(): a later post of theirs in the
  channel answers the newest ask since their post before it, not every ask above it). The Inbox shows them in
  orange; they're never red.
Done takes an item off either (they dealt with it somewhere else).
"""

from __future__ import annotations

import functools
import re

from . import board, db, needs

MAX_OPTIONS = 4
MAX_OPTION = 80
MAX_TEXT = 2000
QUESTION_DAYS = 14
DONE_REASONS = ("complete", "dismissed")      # why a person took a post off Needs you (MB-616)
ASKED = ("question", "request")               # an ask: Asked of you's kinds, never Needs you's (MB-849)
_CODE = re.compile(r"```.*?```|`[^`\n]*`", re.S)
_URL = re.compile(r"https?://\S+|" + board.ANY_SCHEME + r"://\S+")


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
    channel, else the board's owner."""
    m = board.message(conn, message_id)
    mentioned = [r[0] for r in conn.execute(
        """SELECT x.member_id FROM mentions x JOIN members p ON p.id = x.member_id
           WHERE x.message_id = ? AND p.kind = 'human' ORDER BY x.member_id""", (message_id,))]
    if mentioned:
        return mentioned
    posted = [r[0] for r in conn.execute(
        """SELECT DISTINCT x.author_id FROM messages x JOIN members p ON p.id = x.author_id
           WHERE x.channel_id = ? AND p.kind = 'human' AND x.deleted = 0 ORDER BY x.author_id""",
        (m["channel_id"],))]
    return posted or [db.owner_member(conn)]


def attach(conn, message_id: int, options: list[str], pick: int | None) -> None:
    """Make a post a decision (inside the caller's transaction): its record, and its Ask block's row."""
    from ..typed import blockrows   # (it imports this module)

    m = board.message(conn, message_id)
    meta = db.loads(m["meta"], {}) or {}
    meta["decision"] = {"options": options, "pick": pick, "for": deciders(conn, message_id),
                        "asker": board.member(conn, m["author_id"])["handle"], "status": "open"}
    conn.execute("UPDATE messages SET meta = ? WHERE id = ?", (db.dumps(meta), message_id))
    blockrows.carded(conn, message_id, "choice")
    # asking again in the same channel replaces what it asked before, but an ask for one thing (a secret, an MCP
    # server, a permission rule) stands beside the agent's other asks (2318 [3175], [3176]): a later plain decision
    # marked an open server or rule ask "Asked again below" (macaudit, thread 9175)
    asking = subject(meta)
    for row in open_in_channel(conn, m["channel_id"], message_id):
        if row["author_id"] == m["author_id"] and subject(db.loads(row["meta"], {}) or {}) == asking:
            settle(conn, row["id"], m["author_id"], text="Asked again below", where=message_id, how="asked_again")


def subject(meta: dict) -> tuple[str, str] | None:
    """What an ask is for, when it's for one thing: a secret, an MCP server or a permission rule (its post's meta,
    written before attach); None for a plain decision."""
    for key, field in (("secret_access", "name"), ("access", "server"), ("permission", "rule"), ("workflow_ask", "run"),
                       ("workflow_enable", "workflow")):
        if value := (meta.get(key) or {}).get(field):
            return key, value
    return None


def words(text: str | None) -> str:
    """Your own words as you wrote them, line breaks kept (MB-853: James's answer stopped at "I think:"): each line's
    spaces closed up, runs of blank lines down to one, none at either end."""
    lines = "\n".join(" ".join(line.split()) for line in (text or "").splitlines())
    return re.sub(r"\n{3,}", "\n\n", lines).strip("\n")


def answer(conn, message_id: int, member_id: int, choice: int | None = None, text: str | None = None) -> int:
    """A person's tap, or their own words (inside the caller's transaction): posted as their reply where the card
    is, mentioning the agent that asked; returns its id."""
    m = board.message(conn, message_id)
    meta = db.loads(m["meta"], {}) or {}
    d = meta.get("decision")
    if not d or m["deleted"]:
        raise board.BoardError("that post isn't a decision")
    if d["status"] != "open":
        a = d["answer"]
        raise board.BoardError(f"@{a['handle']} already {'settled' if d['status'] == 'settled' else 'answered'} it: "
                               f"“{a['text']}”")
    if member_id not in d["for"]:
        names = ", ".join("@" + board.member(conn, i)["handle"] for i in d["for"])
        raise board.BoardError(f"this decision is for {names}")
    text = words(text)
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
    # answering the card in its thread: the one it's in, or its own when it's in the channel itself, never the channel
    # itself (James, 1018 [18209], MB-601; 649 [35011], MB-866)
    reply = board.post(conn, m["channel_id"], member_id, f"@{d['asker']} {body_text}",
                       in_thread=m["in_thread"] or m["id"], reply_to=message_id,
                       meta={"answer": {"to": message_id, "choice": choice}})
    d.update(status="answered", answer={"member_id": member_id, "handle": board.member(conn, member_id)["handle"],
                                        "choice": choice, "text": answered, "at": db.now(), "message_id": reply})
    conn.execute("UPDATE messages SET meta = ?, updated_at = ? WHERE id = ?", (db.dumps(meta), db.now(), message_id))
    from . import mcp_access, secret_requests, workflow_runs    # an agent's request, or a workflow's ask
    mcp_access.on_decided(conn, message_id, member_id, choice)
    secret_requests.on_decided(conn, message_id, member_id, choice)
    workflow_runs.on_decided(conn, message_id, member_id, choice)
    return reply


def _open(conn, message_id: int) -> tuple:
    m = board.message(conn, message_id)
    meta = db.loads(m["meta"], {}) or {}
    d = meta.get("decision")
    if not d or m["deleted"]:
        raise board.BoardError("that post isn't a decision")
    return m, meta, d


def settle(conn, message_id: int, member_id: int, *, choice: int | None = None, text: str | None = None,
           where: int | None = None, how: str = "asker") -> None:
    """A decision made in the conversation rather than by a tap (inside the caller's transaction): by
    the agent that asked, or someone it's for. `where`: the post that settled it."""
    m, meta, d = _open(conn, message_id)
    who = board.member(conn, member_id)
    if d["status"] != "open":
        a = d["answer"]
        raise board.BoardError(f"it's {d['status']} already: “{a['text']}” (@{a['handle']})")
    if who["handle"] != d["asker"] and member_id not in d["for"]:
        raise board.BoardError("only the agent that asked, or who it's for, can settle a decision")
    if choice is not None:
        if not (isinstance(choice, int) and 1 <= choice <= len(d["options"])):
            raise board.BoardError(f"choice is an option's number, 1 to {len(d['options'])}")
        settled = d["options"][choice - 1]
    else:
        settled = words(text)[:MAX_TEXT]
        if not settled:
            raise board.BoardError("say what was decided: choice=<option number>, or the words")
    d.update(status="settled", answer={"member_id": member_id, "handle": who["handle"], "choice": choice,
                                       "text": settled, "at": db.now(), "message_id": where, "how": how})
    conn.execute("UPDATE messages SET meta = ?, updated_at = ? WHERE id = ?", (db.dumps(meta), db.now(), message_id))
    from . import mcp_access, secret_requests, workflow_runs
    mcp_access.on_decided(conn, message_id, member_id, choice)
    secret_requests.on_decided(conn, message_id, member_id, choice)
    workflow_runs.on_decided(conn, message_id, member_id, choice)


_NAMED = re.compile(r"^(?:option\s*([1-4])\b|#([1-4])\b|([1-4])[.):](?:\s|$)|([1-4])$)")


def option_named(options: list[str], body: str) -> int | None:
    """The option a reply names at its start: "option 2", "#2", "2.", "2" alone, or its label."""
    t = " ".join(_URL.sub(" ", body or "").split()).lower()
    t = re.sub(r"^(?:@[\w.-]+[\s,:]*)+", "", t).strip()
    m = _NAMED.match(t)
    if m:
        n = int(next(g for g in m.groups() if g))
        return n if n <= len(options) else None
    for i, o in enumerate(options, 1):
        label = o.lower()
        if t == label or (t.startswith(label) and not t[len(label):len(label) + 1].isalnum()):
            return i
    return None


def open_in_channel(conn, channel_id: int, before: int):
    return conn.execute(f"""SELECT id, meta, author_id FROM messages WHERE channel_id = ? AND id < ?
                            AND deleted = 0 AND {db.json_text('meta', 'decision.status')} = 'open' ORDER BY id""",
                        (channel_id, before)).fetchall()


def on_reply(conn, reply_id: int) -> list[int]:
    """A post in a channel with open decisions (from board.post): one that names an option, by a
    person a decision is for, settles it. Returns the decisions it settled."""
    r = board.message(conn, reply_id)
    meta = db.loads(r["meta"], {}) or {}
    if meta.get("answer") or meta.get("decision"):
        return []
    done = []
    for row in open_in_channel(conn, r["channel_id"], reply_id):
        d = (db.loads(row["meta"], {}) or {}).get("decision") or {}
        if r["author_id"] in d.get("for", []) and (n := option_named(d.get("options") or [], r["body"])):
            settle(conn, row["id"], r["author_id"], choice=n, where=reply_id, how="reply")
            done.append(row["id"])
    return done


_QUESTION = re.compile(r"\?(\s|$|[\"'”)*_])")


def _plain(body: str | None) -> str:
    """The post's words: its code and links left out."""
    return _URL.sub(" ", _CODE.sub(" ", body or ""))


def is_question(body: str) -> bool:
    """A question mark that ends a sentence, outside code and links."""
    return _QUESTION.search(_plain(body)) is not None


# a request for the person, though not a question (James, thread 649 [2356]: "Run it yourself in a
# terminal…" never showed in Needs you): asking them to act, or saying what waits on them
_ASKS = re.compile(r"\b(?:could|can|would|will) you\b|\bplease\b|\byourself\b"
                   r"|\byour (?:call|ok|okay|approval|answer|go-ahead|say-so|tap)\b"
                   r"|\b(?:needs?|waits? on|waiting on|blocked on|up to|over to) you\b|\bfor you to\b"
                   r"|\bonce you\b|\b(?:tell me|let me know) (?:once|when)\b"
                   # "One thing for you:", "Two picks for you", a line that starts "For you" (James, 1018 [3160]:
                   # [3075] asked him to make a token and never reached Needs you), "you'll need to",
                   # "it needs your …"
                   r"|\b(?:things?|steps?|picks?|calls?|questions?|decisions?|asks?|jobs?) for you\b"
                   r"|^\W*for you\b|\byou(?:'ll| will)? need to\b|\bneeds? your\b",
                   re.IGNORECASE | re.MULTILINE)


@functools.lru_cache(maxsize=4096)
def asks(body: str | None) -> str | None:
    """"question" or "request" when a post asks something of whoever it @mentions; else None. Kept by the
    post's text: Needs you asks it of the same couple of hundred posts on every call, and the patterns took
    47 ms of its 59 (optimisation sprint, thread 6216)."""
    text = _plain(body)
    if _QUESTION.search(text):
        return "question"
    return "request" if _ASKS.search(text) else None


def answered(conn, member_id: int, asks: list) -> set[int]:
    """Which of these asks (posts asking the person something, in any channels) their own posts have
    answered. Each post of theirs in a channel answers the newest ask made there since their post
    before it, and the newest from each agent it @mentions. An older ask stays until it's answered
    or marked done (James, thread 1018 [3160], MB-225): his [3138] in 2318, about MB-219, used to
    clear shipwright's earlier ask for the Grafana OTLP token ([3075]) because it came later."""
    by_channel: dict[int, list] = {}
    for r in asks:
        by_channel.setdefault(r["channel_id"], []).append(r)
    if not by_channel:
        return set()
    # their posts in all those channels, and the members they mention, in two reads whatever the
    # number of channels (one read per channel made Needs you 59 statements, MB-260)
    chans, marks = list(by_channel), ",".join("?" * len(by_channel))
    mine_in: dict[int, list] = {}
    for mine in conn.execute(f"""SELECT id, body, channel_id FROM messages
                                 WHERE channel_id IN ({marks}) AND author_id = ? AND deleted = 0
                                 ORDER BY id""", (*chans, member_id)).fetchall():
        mine_in.setdefault(mine["channel_id"], []).append(mine)
    slug = board.slugger(conn)
    handles = sorted({h for posts in mine_in.values() for m in posts for h in board.mentioned_handles(slug(m["body"]))})
    ids = {r["handle"]: r["id"] for r in conn.execute(
        f"SELECT id, handle FROM members WHERE handle IN ({','.join('?' * len(handles))})", handles)} if handles else {}
    done: set[int] = set()
    for channel_id, rows in by_channel.items():
        prev = 0
        for mine in mine_in.get(channel_id, []):
            window = [r for r in rows if prev < r["id"] < mine["id"]]
            if window:
                done.add(max(r["id"] for r in window))
                for handle in board.mentioned_handles(slug(mine["body"])):
                    theirs = [r["id"] for r in window if r["author_id"] == ids.get(handle)]
                    if theirs:
                        done.add(max(theirs))
            prev = mine["id"]
    return done


def needs_you(conn, member_id: int, limit: int = 50) -> list[tuple[dict, str]]:
    """Needs you: (message row, "decision" | "stuck" | "offline"), newest first."""
    return waiting(conn, member_id, limit)[0]


def asked(conn, member_id: int, limit: int = 50) -> list[tuple[dict, str]]:
    """Asked of you: (message row, "question" | "request"), oldest first."""
    return waiting(conn, member_id, limit)[1]


def waiting(conn, member_id: int, limit: int = 50) -> tuple[list[tuple[dict, str]], list[tuple[dict, str]]]:
    """(Needs you, Asked of you), each (message row, kind): Needs you's decision, stuck and offline, newest first;
    Asked of you's question and request (ASKED), oldest first. The newest `limit` of each."""
    done = {r[0] for r in conn.execute("SELECT message_id FROM needs_you_done WHERE member_id = ?", (member_id,))}
    items: dict[int, tuple] = {}
    for r in conn.execute(f"""SELECT * FROM messages WHERE deleted = 0
                             AND {db.json_text('meta', 'decision.status')} = 'open' ORDER BY id DESC LIMIT 200"""):
        if r["id"] not in done and member_id in (db.loads(r["meta"], {}).get("decision") or {}).get("for", []):
            items[r["id"]] = (r, "decision")
    since = db.now() - QUESTION_DAYS * 86400
    asking: dict[int, tuple] = {}
    # posts that name what they need from them (create_post(needs=[...]), MB-73). A card that names them (a
    # permission request, ask_secret's "Add it") is an agent blocked on them: Needs you's, as a decision (MB-849)
    for r in conn.execute(f"""SELECT m.*, (SELECT p.state FROM permission_requests p WHERE p.message_id = m.id)
                              AS permission_state FROM messages m WHERE m.deleted = 0 AND m.created_at > ?
                              AND {db.json_text('meta', 'needs')} IS NOT NULL ORDER BY m.id DESC LIMIT 200""",
                          (since,)):
        meta = db.loads(r["meta"], {}) or {}
        # a card already answered (a secret stored, a permission decided) asks nothing more (MB-1100)
        closed = ("secret_request" in meta and (meta["secret_request"] or {}).get("status") != "open"
                  or r["permission_state"] not in (None, "open"))
        if member_id in (meta.get("needs") or []) and not closed:
            card = r["kind"] == "permission" or "secret_request" in meta
            asking[r["id"]] = (r, "decision" if card else "request")
    # agents' questions and requests that @mention them: only what's needed to tell, the whole post for those
    # kept (3.5 to 2.6 ms for James's 200 in core; optimisation sprint, thread 6216)
    for r in conn.execute(
            """SELECT m.id, m.channel_id, m.author_id, m.body, m.meta FROM mentions x
               JOIN messages m ON m.id = x.message_id JOIN members a ON a.id = m.author_id
               WHERE x.member_id = ? AND a.kind = 'agent' AND m.deleted = 0 AND m.created_at > ?
               ORDER BY m.id DESC LIMIT 200""", (member_id, since)):
        if r["id"] not in asking and not (db.loads(r["meta"], {}) or {}).get("decision") \
                and (kind := asks(r["body"])):
            asking[r["id"]] = (r, kind)
    gone = answered(conn, member_id, [r for r, _ in asking.values()])
    waits: dict[int, tuple] = {}         # the asks still open: Asked of you's
    for mid, item in asking.items():
        if mid not in items and mid not in done and mid not in gone:
            (waits if item[1] in ASKED else items)[mid] = item
    # a run your post woke that's stuck (nothing for 30 min) or lost its node (MB-102)
    from . import thread_status

    stuck: dict[int, str] = {}
    for post_id, kind in thread_status.stuck_runs(conn):
        if post_id not in items and post_id not in waits and post_id not in done:
            stuck.setdefault(post_id, kind)          # (the first run for a post says why, as before)
    if stuck:
        for r in conn.execute(f"""SELECT * FROM messages WHERE id IN ({','.join('?' * len(stuck))})
                                  AND deleted = 0 AND author_id = ?""", (*stuck, member_id)):
            items[r["id"]] = (r, stuck[r["id"]])
    keep, keep_asks = sorted(items, reverse=True)[:limit], sorted(sorted(waits, reverse=True)[:limit])
    if not keep and not keep_asks:
        return [], []
    ids = keep + keep_asks
    whole = {r["id"]: r for r in conn.execute(f"SELECT * FROM messages WHERE id IN ({','.join('?' * len(ids))})", ids)}
    return ([(whole[k], items[k][1]) for k in keep if k in whole],
            [(whole[k], waits[k][1]) for k in keep_asks if k in whole])


def by_workspace(conn, member_id: int) -> dict[int, tuple[list[tuple[dict, str]], list[tuple[dict, str]]]]:
    """waiting(), each workspace's apart (by its post's channel): {workspace: (Needs you, Asked of you)}."""
    found = waiting(conn, member_id)
    chans = list({r["channel_id"] for part in found for r, _ in part})
    spaces = {r[0]: r[1] for r in conn.execute(
        f"SELECT id, workspace_id FROM channels WHERE id IN ({','.join('?' * len(chans))})",
        chans)} if chans else {}
    out: dict[int, tuple[list, list]] = {}
    for i, part in enumerate(found):
        for r, kind in part:
            if r["channel_id"] in spaces:
                out.setdefault(spaces[r["channel_id"]], ([], []))[i].append((r, kind))
    return out


def refresh(conn, member_ids: list[int] | None = None) -> int:
    """Each person's Needs you and Asked of you, as a fingerprint in needs_you_status per workspace: a change there
    is a needs_you.changed for them (its trigger), so their apps needn't ask again after every post (ionet, thread
    7376 [7455]). Its count is Needs you's alone, with its records: asks aren't counted (MB-849). Everyone's
    (people, not agents) unless named. Returns how many changed."""
    people = member_ids or [r[0] for r in conn.execute(
        "SELECT DISTINCT m.id FROM members m JOIN workspace_members w ON w.member_id = m.id WHERE m.kind = 'human'")]
    changed = 0
    for m in people:
        found = by_workspace(conn, m)
        kept = {r["workspace_id"]: r["fingerprint"] for r in conn.execute(
            "SELECT workspace_id, fingerprint FROM needs_you_status WHERE member_id = ?", (m,))}
        for ws in {r[0] for r in conn.execute("SELECT workspace_id FROM workspace_members WHERE member_id = ?", (m,))}:
            fp, count = fingerprint(conn, m, ws, found)
            if kept.get(ws, "" if not fp else None) != fp:
                conn.execute("""INSERT INTO needs_you_status (member_id, workspace_id, fingerprint, count, updated_at)
                                VALUES (?, ?, ?, ?, ?) ON CONFLICT (member_id, workspace_id) DO UPDATE SET
                                fingerprint = excluded.fingerprint, count = excluded.count, updated_at = excluded.updated_at""",
                             (m, ws, fp, count, db.now()))
                changed += 1
    return changed


def fingerprint(conn, member_id: int, ws: int, found: dict | None = None) -> tuple[str, int]:
    """A person's Needs you and Asked of you in a workspace as refresh keeps them (from by_workspace, `found` when
    read already): the fingerprint, and Needs you's count."""
    items, waits = (found if found is not None else by_workspace(conn, member_id)).get(ws, ([], []))
    fp = ",".join(f"{r['id']}:{kind}" for r, kind in items + waits)
    # and their records (needs.py): a record that comes, goes or changes is a needs_you.changed too
    rfp, rcount = needs.fingerprint(conn, member_id, ws)
    return (f"{fp}|{rfp}" if rfp else fp), len(items) + rcount


def mark_done(conn, member_id: int, message_id: int, *, by_person: bool = False, reason: str = "complete") -> None:
    """`by_person`: they swiped it Done themselves (not an answer elsewhere taking it off), which navboost reads
    (engage.on_done). `reason` (DONE_REASONS) is kept with the mark; the first mark stays."""
    if conn.execute("""INSERT INTO needs_you_done (member_id, message_id, at, reason) VALUES (?, ?, ?, ?)
                       ON CONFLICT DO NOTHING""", (member_id, message_id, db.now(), reason)).rowcount and by_person:
        from . import engage
        engage.on_done(conn, member_id, message_id)
