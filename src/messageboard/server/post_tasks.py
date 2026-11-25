"""A post given a task after it's written, or one taken off it, and the tasks it's likeliest about (MB-535; James,
thread 2141 [15655]: "I should be able to link a message to a project task - and when doing so it should recommend
most likely tasks based on the text of the message, the thread context, and our existing search endpoints").

A post's tasks are three: its own (`messages.item_id`, the one it's filed under: CreatePost's `task`), the others it
was given (the post_tasks table, EXT-83: CreatePost's `tasks`) and those its words name (text_refs, MB-618). Linking
and unlinking change the first two (cairn, MB-535 rev 6):
- `link` makes the task its own when it has none, or with `own` (the one it had moves to its others); else it's one of
  its others. A task it has already, any of the three, changes nothing (with `own`, unless it isn't its own yet).
- `unlink` takes it off, own or other. Unlinked, a post stays unlinked: a channel's item applies only when a post
  is written (board.post). A task its words name can't be taken off (409): editing the post drops it.
- Neither touches auto mode's alert posts (meta `ready`, project_auto.py), which say who has heard about a ready task:
  a 409 (shipwright, thread 2141 [16124]).
Each change bumps the post's `updated_at`, never `edited_at`: the messages trigger sends `post.edited`, which the apps
already apply, so its chips change with no "edited" mark (cairn, thread 2141 [15684]).

`suggest` ranks the workspace's tasks for a post. Each thing known about one adds to its score (0 to 1), and its
`why` is the one that added most:
- its ref written in the post (NAMED, an old one too: MB-625), the channel being its (OWN), other posts in the
  channel having it (LINKED, a little more for each), its ref written in the channel (IN_CHANNEL);
- the post's words (TEXT): BM25 over tasks (db.words_search, the index the task search reads), and with the search
  service, nearness in meaning, half each; the channel's name and nearby posts by words (CONTEXT);
- in progress or in review (ACTIVE), a little.
The tasks the post has already are left out, and so are those in an archived project (projects.LIVE). Open ones come
first; a closed one is suggested only on a strong match: something names it (the post, the channel, a post there having
it, the channel being its), or the post has most of its title's words (COVERED). The text's scores are relative
(the best match has the most), so they can't say that alone. The service gets MEANING_WAIT at most, so the menu stays
quick (aim: under 300 ms on the real board); without it, words alone.
"""

from __future__ import annotations

import logging
import re

import httpx

from . import audit, board, db, projects, text_refs
from .search import Service

log = logging.getLogger("messageboard.projects")

GIVEN_MAX = 10             # tasks a post is given besides its own, as CreatePost's `tasks` allows
NAMED, OWN, LINKED, MORE_LINKS, IN_CHANNEL = 0.6, 0.5, 0.3, 0.05, 0.25
TEXT, CONTEXT, ACTIVE = 0.45, 0.2, 0.05
COVERED = 0.75             # of a closed task's title words in the post, for a strong match on words alone
NEARBY = 8                 # the channel's posts before this one read as its context (and NEARBY // 4 after)
TEXT_MAX = 2000            # characters of a post, or of its context, searched
CANDIDATES = 30            # from each search
MEANING_WAIT = 0.2         # seconds the search service may take
REF = re.compile(r"(?<![\w-])([A-Za-z][A-Za-z0-9]{0,9}-[1-9][0-9]{0,8})(?![\w-])")


def conflict(message: str):
    from .v1.common import ApiError   # (it imports board)

    return ApiError(409, "conflict", message)


def has(conn, post) -> tuple[list[int], list[int]]:
    """A post's (a messages row) other tasks in order, and those its words name."""
    given = [r[0] for r in conn.execute("SELECT item_id FROM post_tasks WHERE post_id = ? ORDER BY at", (post["id"],))]
    named = list(dict.fromkeys(int(f["target"]) for f in text_refs.load(conn, "post", [post["id"]]).get(post["id"], [])
                               if f["kind"] == "item"))
    return given, named


def changeable(conn, post) -> None:
    """Refuse a change to an archived channel's post (board.writable) or to auto mode's alerts (409)."""
    board.writable(conn, post["channel_id"])
    if (db.loads(post["meta"], {}) or {}).get("ready"):
        raise conflict("this is @board's alert that a task is ready: its task says who has heard about it, so it "
                       "can't change")


def link(conn, p, workspace_id: int, post, item_id: int, own: bool = False) -> bool:
    """Give `post` the task (an item id), its own when it has none or with `own`. False when nothing changed.
    Inside the caller's transaction."""
    changeable(conn, post)
    was = post["item_id"]
    given, named = has(conn, post)
    if item_id == was or (not own and (item_id in given or item_id in named)):
        return False
    if own or was is None:
        conn.execute("DELETE FROM post_tasks WHERE post_id = ? AND item_id = ?", (post["id"], item_id))
        if was is not None:
            _give(conn, post["id"], was)
        conn.execute("UPDATE messages SET item_id = ? WHERE id = ?", (item_id, post["id"]))
    else:
        _give(conn, post["id"], item_id)
    _changed(conn, p, workspace_id, post, "post.link", {"task": f"item_{item_id}", "own": own or was is None})
    return True


def unlink(conn, p, workspace_id: int, post, item_id: int) -> bool:
    """Take the task (an item id) off `post`, its own or another. False when it didn't have it. Inside the caller's
    transaction."""
    changeable(conn, post)
    given, named = has(conn, post)
    if item_id in named:
        ref = conn.execute("SELECT ref FROM items WHERE id = ?", (item_id,)).fetchone()
        raise conflict(f"its words name {ref[0] if ref and ref[0] else 'it'}: edit the post to drop it")
    if item_id == post["item_id"]:
        conn.execute("UPDATE messages SET item_id = NULL WHERE id = ?", (post["id"],))
    elif item_id in given:
        conn.execute("DELETE FROM post_tasks WHERE post_id = ? AND item_id = ?", (post["id"], item_id))
    else:
        return False
    _changed(conn, p, workspace_id, post, "post.unlink", {"task": f"item_{item_id}"})
    return True


def _give(conn, post_id: int, item_id: int) -> None:
    """One more of a post's other tasks, last."""
    n, at = conn.execute("SELECT COUNT(*), COALESCE(MAX(at), -1) FROM post_tasks WHERE post_id = ?",
                         (post_id,)).fetchone()
    if n >= GIVEN_MAX:
        raise conflict(f"a post has {GIVEN_MAX} other tasks at most: take one off first")
    conn.execute("INSERT INTO post_tasks (post_id, item_id, at) VALUES (?, ?, ?) ON CONFLICT DO NOTHING",
                 (post_id, item_id, at + 1))


def _changed(conn, p, workspace_id: int, post, action: str, detail: dict) -> None:
    """Its `post.edited` (the messages trigger, on updated_at) and its audit row."""
    conn.execute("UPDATE messages SET updated_at = ? WHERE id = ?", (db.now(), post["id"]))
    audit.by(conn, p, action, f"post_{post['id']}", detail, workspace_id)


def refs(text: str) -> list[str]:
    """The refs written in a text (MB-12, mb-12), upper case, once each."""
    return list(dict.fromkeys(m.upper() for m in REF.findall(text or "")))


def suggest(conn, workspace_id: int, post, limit: int = 6, service: Service | None = None) -> list[dict]:
    """The tasks `post` (a messages row) is likeliest about, best first: [{item_id, score, why}], open ones first.
    The tasks it has already aren't among them."""
    cid = post["channel_id"]
    ch = board.channel(conn, cid)
    text = (post["body"] or "")[:TEXT_MAX]
    near = [r["body"] or "" for r in conn.execute(
        """(SELECT id, body FROM messages WHERE channel_id = ? AND id < ? AND deleted = 0 ORDER BY id DESC LIMIT ?)
           UNION ALL
           (SELECT id, body FROM messages WHERE channel_id = ? AND id > ? AND deleted = 0 ORDER BY id LIMIT ?)""",
        (cid, post["id"], NEARBY, cid, post["id"], NEARBY // 4))]
    if post["in_thread"] is not None:       # a reply: its thread's first post too
        first = conn.execute("SELECT body FROM messages WHERE id = ? AND deleted = 0", (post["in_thread"],)).fetchone()
        if first:
            near.append(first["body"] or "")
    context = "\n".join([ch["name"] or "", *near])[:TEXT_MAX]

    score: dict[int, dict[str, float]] = {}       # item -> what added how much
    named_by: set[int] = set()                     # the ones something names: a strong match

    def add(item_id: int | None, why: str, amount: float, names: bool = False) -> None:
        if item_id is not None and amount > 0:
            got = score.setdefault(item_id, {})
            got[why] = got.get(why, 0.0) + amount
            if names:
                named_by.add(item_id)

    named = refs(post["body"])
    for r in named:
        add(projects.ref_item(conn, workspace_id, r), "named in the post", NAMED, True)
    for r in refs(context):
        if r not in named:
            add(projects.ref_item(conn, workspace_id, r), "named in this channel", IN_CHANNEL, True)
    # the item it's for (channels.item_id), and the one whose own channel it is (items.channel_id)
    for (i,) in conn.execute("""SELECT id FROM items WHERE channel_id = ? AND workspace_id = ?
                                UNION SELECT item_id FROM channels WHERE id = ? AND item_id IS NOT NULL""",
                             (cid, workspace_id, cid)):
        add(i, "this channel's task", OWN, True)
    # the tasks other posts in the channel have, their own or given (EXT-83)
    for i, n in conn.execute("""SELECT item_id, COUNT(DISTINCT post_id) FROM (
                                    SELECT item_id, id AS post_id FROM messages
                                    WHERE channel_id = ? AND id <> ? AND deleted = 0 AND item_id IS NOT NULL
                                    UNION ALL
                                    SELECT t.item_id, t.post_id FROM post_tasks t JOIN messages m ON m.id = t.post_id
                                    WHERE m.channel_id = ? AND m.id <> ? AND m.deleted = 0) AS had
                                GROUP BY item_id""",
                             (cid, post["id"], cid, post["id"])):
        add(i, "linked in this channel" if n == 1 else f"linked {n}× in this channel",
            LINKED + MORE_LINKS * min(n - 1, 3), True)

    words = _words(conn, workspace_id, text)
    meaning = _meaning(service, workspace_id, text)
    top = max(words.values(), default=0.0)
    shared = _shared(conn, list(words), text)
    for i, rel in words.items():
        add(i, f"matches '{shared[i]}'" if i in shared else "matches the post",
            TEXT * (rel / top) * (0.5 if meaning is not None else 1.0))
    if meaning:
        low, high = min(meaning.values()), max(meaning.values())
        for i, cos in meaning.items():
            close = 1.0 if high == low else (cos - low) / (high - low)
            add(i, "close to the post in meaning", TEXT * 0.5 * close)
    ctx = _words(conn, workspace_id, context)
    top = max(ctx.values(), default=0.0)
    for i, rel in ctx.items():
        add(i, "matches this channel", CONTEXT * rel / top)

    given, said = has(conn, post)
    for i in (post["item_id"], *given, *said):
        score.pop(i, None)
    if not score:
        return []
    rows = {r["id"]: r for r in conn.execute(
        f"""SELECT i.id, i.category, i.title FROM items i
            WHERE i.id IN ({','.join('?' * len(score))}) AND i.workspace_id = ? AND i.level = 'task'
            AND i.ref IS NOT NULL AND {projects.LIVE}""", (*score, workspace_id))}
    covered = _covered(conn, [i for i, r in rows.items() if r["category"] in ("done", "dropped") and i not in named_by],
                       text)
    out = []
    for i, why in score.items():
        if (r := rows.get(i)) is None:
            continue
        total = min(1.0, sum(why.values()) + (ACTIVE if r["category"] in ("active", "review") else 0.0))
        closed = r["category"] in ("done", "dropped")
        if closed and i not in named_by and covered.get(i, 0.0) < COVERED:
            continue
        out.append((closed, -total, -i, {"item_id": i, "score": round(total, 3), "why": max(why, key=why.get)}))
    return [s for *_, s in sorted(out, key=lambda s: s[:3])][:limit]


def _words(conn, workspace_id: int, text: str) -> dict[int, float]:
    """Tasks sharing words with the text: id -> BM25 relevance (db.words_search, as the task search)."""
    if not text.strip():
        return {}
    return {r["id"]: r["relevance"] for r in conn.execute(
        db.words_search("item", "hit.doc_id AS id", "JOIN items i ON i.id = hit.doc_id",
                        "i.workspace_id = ? AND i.level = 'task'"),
        (text, workspace_id, CANDIDATES))}


def _meaning(service: Service | None, workspace_id: int, text: str) -> dict[int, float] | None:
    """Items near the text in meaning (id -> cosine), from the search service in MEANING_WAIT at most; None without
    it, or when it doesn't answer in time. Which items may be shown is decided in suggest, never by the service."""
    if service is None or not text.strip():
        return None
    try:
        return {i: s for kind, i, s in service.hits(text[:500], ["item"], [], [workspace_id], CANDIDATES,
                                                     timeout=MEANING_WAIT) if kind == "item"}
    except (httpx.HTTPError, ValueError, KeyError) as e:
        log.info("suggest: the search service didn't answer in time (%s); words alone", e)
        return None


def _covered(conn, ids: list[int], text: str) -> dict[int, float]:
    """For each item, how much of its title's words (db's mb_words: stems, no stop words) the text has, 0 to 1."""
    if not ids:
        return {}
    return {r["id"]: r["shared"] / r["n"] for r in conn.execute(
        f"""WITH said AS (SELECT DISTINCT w FROM mb_words(CAST(? AS text)) AS w)
            SELECT i.id, count(*) FILTER (WHERE t.w IN (SELECT w FROM said)) AS shared, count(*) AS n
            FROM items i, LATERAL (SELECT DISTINCT w FROM mb_words(i.title) AS w) t
            WHERE i.id IN ({','.join('?' * len(ids))}) GROUP BY i.id""", (text, *ids))}


def _shared(conn, ids: list[int], text: str) -> dict[int, str]:
    """For each item, the post's word it shares that the fewest items have (its why: matches 'relay')."""
    if not ids:
        return {}
    return dict(conn.execute(
        f"""WITH typed AS (SELECT r.m[1] AS word, mb_stem(r.m[1]) AS term, r.n
                           FROM regexp_matches(lower(CAST(? AS text)), '[a-z0-9]+', 'g') WITH ORDINALITY AS r(m, n)),
                 shared AS (SELECT x.doc_id, t.word, t.n, (SELECT count(*) FROM words_terms y
                                                          WHERE y.kind = 'item' AND y.term = x.term) AS df
                            FROM words_terms x JOIN typed t ON t.term = x.term
                            WHERE x.kind = 'item' AND x.doc_id IN ({','.join('?' * len(ids))}))
            SELECT DISTINCT ON (doc_id) doc_id, word FROM shared ORDER BY doc_id, df, n""", (text, *ids)).fetchall())
