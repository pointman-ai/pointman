"""Agents' memory (James, thread 7286): what each member keeps for itself, and recall() over it and the
board together.

A memory is one statement a member chose to keep (remember): a fact, a decision, a preference, a todo
or a note, with the posts it came from (refs). Only its owner sees it, in the workspace it was made in.

recall() asks up to six lanes and fuses them, as MorpheusBench does (src/lanes.py, branch morpheus/lanes):

    post_words      the board's word search (board.search: BM25) over the posts the member sees
    memory_words    BM25 over the member's memories (the same words index, kind 'memory')
    note_words      BM25 over the board's notes (notes.py, kind 'note') the member may read
    post_meaning    the search service's posts (search.meaning), when there is a service
    memory_meaning  its memories (kind 'memory'), the member's own
    note_meaning    its notes (kind 'note')

Each lane ranks up to `depth` results. A memory that cites posts (refs) lifts them: each takes the memory's
rank in that lane, and the posts come back in its place; a memory without refs (a preference, a todo) is
its own hit. A result scores the sum over lanes of weight / (k + rank + 1), times 1 + recency ·
2^(-age / half_life), its age in days (a post's, a memory's last change). The numbers are settings
(RECALL_*), the bench's by default: words and meaning weighted alike, notes' lanes light (words 0.25, meaning
0.5), k 10, no recency (gold v2, modernbert-embed-base, posts: nDCG@10 0.573 and recall within 8k characters 0.678
on test; with notes written online, 0.596 and 0.705). The board's notes the member may read lead the context
(`Recall.notes`, a quarter of it), ranked apart. Whatever the
service names is checked again here (visible, the member's own, every filter met), so the service never
decides who sees what. A lane the service didn't answer is named in the result (`unanswered`), so the
caller says so rather than passing words alone off as everything.
"""

from __future__ import annotations

import logging
import re
from dataclasses import dataclass, field
from datetime import datetime, timezone
from typing import Literal

import httpx

from ..env import env
from . import board, db, search
from .settings import SettingError, given

log = logging.getLogger("messageboard.memory")

KINDS = ("fact", "decision", "preference", "todo", "note")
SCOPES = ("mine", "board", "all")
Kind = Literal["fact", "decision", "preference", "todo", "note"]
Scope = Literal["mine", "board", "all"]
LANES = ("post_words", "post_meaning", "note_words", "note_meaning", "memory_words", "memory_meaning")
NOTE_LANES = ("note_words", "note_meaning", "post_words", "post_meaning")     # the notes' own ranking
MAX_CHARS = 4000          # one statement, not a document
MAX_REFS = 20
DAY = 86400.0
POST_FILTERS = ("from", "has", "is", "before", "after")
Key = tuple[str, int]           # ("post", id), ("memory", id) or ("note", id)
WEIGHTS = "post_words=1,post_meaning=1,note_words=0.25,note_meaning=0.5,memory_words=1,memory_meaning=1"
NOTE_WEIGHTS = "note_words=2,note_meaning=3,post_words=2,post_meaning=2"
LEAD_POSTS = 20             # a note citing a post a post lane ranks this high may lead the context


# ---------------------------------------------------------------- settings


def _number(name: str, value: str, kind=float):
    try:
        n = kind(value)
    except ValueError:
        n = -1
    if n < 0:
        raise SettingError(f"{given(name)}={value!r}: a number, 0 or more")
    return n


def weights(value: str, lanes: tuple[str, ...] = LANES, name: str = "RECALL_WEIGHTS") -> dict[str, float]:
    """'post_words=1,post_meaning=2' -> every lane's weight, 0 for those it leaves out."""
    out = dict.fromkeys(lanes, 0.0)
    for part in filter(None, (p.strip() for p in value.split(","))):
        lane, _, w = (x.strip() for x in part.partition("="))
        try:
            if lane not in out or float(w) < 0:
                raise ValueError
        except ValueError:
            raise SettingError(f"{given(name)}={value!r}: lane=weight, comma-separated, the lanes "
                               f"{', '.join(lanes)}") from None
        out[lane] = float(w)
    return out


@dataclass
class Recall:
    """recall's answer: the board's notes to lead with (about a quarter of the context, best first), the hits
    (posts and memories, best first), and the lanes that should have answered and didn't (the search service
    down or slow)."""
    hits: list[dict]
    unanswered: list[str] = field(default_factory=list)
    notes: list[dict] = field(default_factory=list)


@dataclass(frozen=True)
class Config:
    """recall's fusion (settings.py, RECALL_*). Core reads it when it starts; the bench makes its own."""
    weights: dict[str, float] = field(default_factory=lambda: weights(WEIGHTS))
    note_weights: dict[str, float] = field(default_factory=lambda: weights(NOTE_WEIGHTS, NOTE_LANES,
                                                                           "RECALL_NOTE_WEIGHTS"))
    notes_share: float = 0.25     # of the context, led by notes
    k: float = 10.0
    recency: float = 0.0
    half_life: float = 14.0       # days
    depth: int = 50
    around: int = 1

    @classmethod
    def from_env(cls) -> Config:
        """The settings; a value recall can't use stops core with the variable's name."""
        half_life = _number("RECALL_HALF_LIFE", env("RECALL_HALF_LIFE", "14"))
        if not half_life:
            raise SettingError(f"{given('RECALL_HALF_LIFE')}=0: a half-life is more than 0 days")
        share = _number("RECALL_NOTES_SHARE", env("RECALL_NOTES_SHARE", "0.25"))
        if share >= 1:
            raise SettingError(f"{given('RECALL_NOTES_SHARE')}={share}: a share of the context, less than 1")
        return cls(weights=weights(env("RECALL_WEIGHTS", "post_words=1,post_meaning=1,note_words=0.25,note_meaning=0.5,"
                                                         "memory_words=1,memory_meaning=1")),
                   note_weights=weights(env("RECALL_NOTE_WEIGHTS", "note_words=2,note_meaning=3,post_words=2,"
                                                                   "post_meaning=2"), NOTE_LANES, "RECALL_NOTE_WEIGHTS"),
                   notes_share=share, k=_number("RECALL_K", env("RECALL_K", "10")),
                   recency=_number("RECALL_RECENCY", env("RECALL_RECENCY", "0")), half_life=half_life,
                   depth=max(1, _number("RECALL_DEPTH", env("RECALL_DEPTH", "50"), int)),
                   around=_number("RECALL_AROUND", env("RECALL_AROUND", "1"), int))


# ---------------------------------------------------------------- memories


def _kind(kind: str | None) -> str:
    kind = (kind or "note").strip().lower()
    if kind not in KINDS:
        raise board.BoardError(f"a memory's kind is one of {', '.join(KINDS)}")
    return kind


def _text(text: str | None) -> str:
    text = (text or "").strip()
    if not text:
        raise board.BoardError("a memory needs words")
    if len(text) > MAX_CHARS:
        raise board.BoardError(f"a memory is one statement: at most {MAX_CHARS} characters ({len(text)} here)")
    return text


def _refs(conn, member_id: int, refs) -> str:
    """The posts a memory came from, as JSON: each one the member can see."""
    ids = list(dict.fromkeys(int(r) for r in refs or ()))
    if len(ids) > MAX_REFS:
        raise board.BoardError(f"at most {MAX_REFS} posts a memory")
    if ids:
        cond, args = board.search_where(member_id, {})
        seen = {r[0] for r in conn.execute(f"""SELECT m.id FROM messages m JOIN channels c ON c.id = m.channel_id
                                               WHERE m.id IN ({','.join('?' * len(ids))}) AND {cond}""", (*ids, *args))}
        if missing := [i for i in ids if i not in seen]:
            raise board.BoardError(f"no post {missing[0]} that you can see")
    return db.dumps(ids)


def create(conn, member_id: int, workspace_id: int, text: str, kind: str | None = "note", refs=()) -> int:
    """Keep a memory for the member. Returns its id."""
    now = db.now()
    return conn.execute("""INSERT INTO memories (workspace_id, member_id, kind, body, refs, created_at, updated_at)
                           VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                        (workspace_id, member_id, _kind(kind), _text(text), _refs(conn, member_id, refs), now,
                         now)).fetchone()[0]


def seed(conn, member_id: int, workspace_id: int, text: str) -> int:
    """A memory from an agent profile's memory folder (spawning.seed_memory; AP6, MB-404), the agent's own: a note,
    its text as written (its file is at most 8 KB, so it may be more than one statement's MAX_CHARS). Its id."""
    now = db.now()
    return conn.execute("""INSERT INTO memories (workspace_id, member_id, kind, body, refs, created_at, updated_at)
                           VALUES (?, ?, 'note', ?, '[]', ?, ?) RETURNING id""",
                        (workspace_id, member_id, text, now, now)).fetchone()[0]


def get(conn, member_id: int, memory_id: int):
    """One of the member's memories (not forgotten)."""
    row = conn.execute("SELECT * FROM memories WHERE id = ? AND member_id = ? AND deleted = 0 AND board = 0",
                       (memory_id, member_id)).fetchone()
    if row is None:
        raise board.BoardError(f"no memory {memory_id} of yours")
    return row


def update(conn, member_id: int, memory_id: int, text: str | None = None, kind: str | None = None, refs=None):
    """Change a memory's words, kind or posts (what isn't given stays). Returns it."""
    row = get(conn, member_id, memory_id)
    conn.execute("UPDATE memories SET body = ?, kind = ?, refs = ?, updated_at = ? WHERE id = ?",
                 (row["body"] if text is None else _text(text), row["kind"] if kind is None else _kind(kind),
                  row["refs"] if refs is None else _refs(conn, member_id, refs), db.now(), memory_id))
    return get(conn, member_id, memory_id)


def delete(conn, member_id: int, memory_id: int):
    """Forget a memory: it's found no more (the outbox takes it out of the service), and its words go (MB-649;
    pointman.ai/privacy): the row keeps whose it was and when. Returns it as it was."""
    row = get(conn, member_id, memory_id)
    conn.execute("UPDATE memories SET deleted = 1, body = '', about = NULL, updated_at = ? WHERE id = ?",
                 (db.now(), memory_id))
    return row


def mine(conn, member_id: int, workspace_id: int, kind: str | None = None, limit: int = 50,
         before: int | None = None) -> list:
    """The member's memories in the workspace, newest first (before: an id, to page)."""
    return conn.execute("""SELECT * FROM memories WHERE member_id = ? AND workspace_id = ? AND deleted = 0 AND board = 0
                           AND (CAST(? AS TEXT) IS NULL OR kind = ?) AND (CAST(? AS BIGINT) IS NULL OR id < ?)
                           ORDER BY id DESC LIMIT ?""",
                        (member_id, workspace_id, kind and _kind(kind), kind and _kind(kind), before, before,
                         limit)).fetchall()


# ---------------------------------------------------------------- recall


def _memory_where(member_id: int, workspace_id: int | None, kind: str | None, dates: dict) -> tuple[str, list]:
    where, args = ["m.member_id = ?", "m.deleted = 0", "m.board = 0"], [member_id]
    if workspace_id is not None:
        where.append("m.workspace_id = ?")
        args.append(workspace_id)
    if kind:
        where.append("m.kind = ?")
        args.append(kind)
    for key, op in (("before", "<"), ("after", ">=")):
        if key in dates:
            where.append(f"m.created_at {op} ?")
            args.append(dates[key])
    return " AND ".join(where), args


def _note_where(workspace_id: int | None) -> tuple[str, list]:
    if workspace_id is None:
        return "m.board = 1 AND m.deleted = 0", []
    return "m.board = 1 AND m.deleted = 0 AND m.workspace_id = ?", [workspace_id]


MEMORY_WORDS = "JOIN memories m ON m.id = hit.doc_id"


def _memory_words(conn, text: str, cond: str, args: list, limit: int) -> list:
    """Memories that match by words, best first (BM25 over every memory: db.words_search); no words at all, the
    newest."""
    if not text:
        return conn.execute(f"SELECT m.* FROM memories m WHERE {cond} ORDER BY m.updated_at DESC LIMIT ?",
                            (*args, limit)).fetchall()
    return conn.execute(db.words_search("memory", "m.*", MEMORY_WORDS, cond), (text, *args, limit)).fetchall()


def _checked_memories(conn, ids: list[int], cond: str, args: list) -> list:
    if not ids:
        return []
    ok = {r["id"]: r for r in conn.execute(f"SELECT m.* FROM memories m WHERE m.id IN ({','.join('?' * len(ids))}) "
                                           f"AND {cond}", (*ids, *args))}
    return [ok[i] for i in ids if i in ok]


def _readable(conn, member_id: int, note_ids, workspace_id: int | None) -> dict[int, list]:
    """note id -> the posts it cites (rows, oldest first), for the notes the member may read: every post it cites is
    one the member can see, so a note never carries a DM's words to someone outside it."""
    ids = sorted(set(note_ids))
    if not ids:
        return {}
    cites: dict[int, set] = {}
    for r in conn.execute(f"SELECT memory_id, post_id FROM memory_posts WHERE memory_id IN ({','.join('?' * len(ids))})",
                          ids):
        cites.setdefault(r[0], set()).add(r[1])
    wanted = sorted({p for ps in cites.values() for p in ps})
    if not wanted:
        return {}
    cond, args = board.search_where(member_id, {}, workspace_id)
    seen = {r["id"]: r for r in conn.execute(f"""SELECT m.* FROM messages m JOIN channels c ON c.id = m.channel_id
                                                 WHERE m.id IN ({','.join('?' * len(wanted))}) AND {cond}""",
                                             (*wanted, *args))}
    return {n: [seen[p] for p in sorted(ps)] for n, ps in cites.items() if all(p in seen for p in ps)}


def recall(conn, member_id: int, query: str, scope: str = "all", limit: int = 10, filters: dict | None = None, *,
           workspace_id: int | None = None, service: search.Service | None = None, config: Config | None = None,
           now: float | None = None) -> Recall:
    """The member's memories and the posts it can see that best match the query (see the module), best first,
    each with how it was found, and the board's notes to lead with. scope: mine (memories), board (posts and
    notes) or all. Filters, in the query or `filters`: from:@handle, has:file, is:decision (or a
    memory's kind), before:/after: YYYY-MM-DD, and kind (a memory's); a filtered search leaves notes out. A post
    comes with where it is (its channel, and its thread when it's a reply) and the posts around it there."""
    if scope not in SCOPES:
        raise board.BoardError(f"scope is one of {', '.join(SCOPES)}")
    cfg = config or Config.from_env()
    text, inline = board.search_filters(query)
    text = text.strip()
    filters = {**inline, **{k.lower(): str(v).lstrip("@#") for k, v in (filters or {}).items() if v not in (None, "")}}
    dates = board.search_dates(filters)
    is_ = filters.get("is", "").lower()
    kind = _kind(filters["kind"]) if "kind" in filters else (is_ if is_ in KINDS else None)
    me = board.member(conn, member_id)
    # a memory's kind (kind:, or is: with one) finds memories alone, but is:decision decision posts too
    posts = scope != "mine" and "kind" not in filters and (is_ not in KINDS or is_ == "decision")
    memories = scope != "board" and "has" not in filters \
        and filters.get("from", me["handle"]).lower() == me["handle"]
    notes = posts and bool(text) and not any(k in filters for k in POST_FILTERS)
    on = lambda lane: cfg.weights.get(lane, 0) > 0 or (lane in NOTE_LANES and notes and cfg.note_weights.get(lane, 0) > 0)
    meaning = service is not None and bool(text) and not board.NUMBER_QUERY.match(text)
    spaces = [workspace_id] if workspace_id is not None else [r[0] for r in conn.execute(
        "SELECT workspace_id FROM workspace_members WHERE member_id = ?", (member_id,))]
    lanes: dict[str, list] = {}
    rows: dict[Key, object] = {}
    unanswered: list[str] = []

    def add(lane: str, kind_: str, found: list) -> None:
        lanes[lane] = [(kind_, r["id"]) for r in found]
        for r in found:
            rows.setdefault((kind_, r["id"]), r)

    def by_meaning(lane: str, kind_: str, cond: str, args: list, author: int | None) -> list | None:
        try:
            hits = service.hits(text, [kind_], [], spaces, cfg.depth, author, dates.get("after"), dates.get("before"))
        except (httpx.HTTPError, ValueError, KeyError) as e:
            log.warning("recall: the service didn't answer (%s)", e)
            unanswered.append(lane)
            return None
        return _checked_memories(conn, [i for k, i, _ in hits if k == kind_], cond, args)

    if posts and on("post_words"):
        words_q = " ".join([text] + [f'{k}:"{v}"' for k, v in filters.items() if k in POST_FILTERS])
        add("post_words", "post", board.search(conn, member_id, words_q, cfg.depth, workspace_id=workspace_id,
                                               typing=False))
    if posts and meaning and on("post_meaning"):
        post_filters = {k: v for k, v in filters.items() if k in POST_FILTERS}
        if (found := search.meaning(conn, member_id, text, post_filters, service, cfg.depth, workspace_id)) is None:
            unanswered.append("post_meaning")
        else:
            add("post_meaning", "post", found)
    if notes:
        cond, args = _note_where(workspace_id)
        if on("note_words"):
            add("note_words", "note", conn.execute(db.words_search("note", "m.*", MEMORY_WORDS, cond),
                                                   (text, *args, cfg.depth)).fetchall())
        if meaning and on("note_meaning") and (found := by_meaning("note_meaning", "note", cond, args, None)) is not None:
            add("note_meaning", "note", found)
    if memories:
        cond, args = _memory_where(member_id, workspace_id, kind, dates)
        if on("memory_words"):
            add("memory_words", "memory", _memory_words(conn, text, cond, args, cfg.depth))
        if meaning and on("memory_meaning") and (found := by_meaning("memory_meaning", "memory", cond, args,
                                                                     member_id)) is not None:
            add("memory_meaning", "memory", found)

    # the notes the member may read lift the posts they cite; so does a memory that cites posts, and both come back
    # as those posts, a memory carrying its words (MorpheusBench, notes written by Sonnet 5.5 through the API as core
    # writes them: the top notes leading an 8k context, then posts ranked with these lanes, answered 80% of questions,
    # posts alone 76%). A memory without refs is its own hit, and so is every memory when it's memories asked for
    # (scope mine). A note the member may not read counts nowhere.
    readable = _readable(conn, member_id, [k[1] for keys in lanes.values() for k in keys if k[0] == "note"],
                         workspace_id)
    for lane in ("note_words", "note_meaning"):
        if lane in lanes:
            lanes[lane] = [k for k in lanes[lane] if k[1] in readable]
    cited = {} if scope == "mine" else _cited(
        conn, member_id, [rows[key] for keys in lanes.values() for key in keys if key[0] == "memory"], workspace_id)
    for post_rows in (*cited.values(), *readable.values()):
        for r in post_rows:
            rows.setdefault(("post", r["id"]), r)
    ranks: dict[str, dict[Key, int]] = {}
    by: dict[Key, list[int]] = {}
    for lane, keys in lanes.items():
        ranks[lane] = {}
        for i, key in enumerate(keys):
            lifted = ([("post", r["id"]) for r in readable[key[1]]] if key[0] == "note" else
                      [("post", r["id"]) for r in cited.get(key[1], ())] if key[0] == "memory" else [])
            for k in lifted or [key]:
                ranks[lane].setdefault(k, i)
                if key[0] == "memory" and lifted and key[1] not in by.setdefault(k, []):
                    by[k].append(key[1])
    now = db.now() if now is None else now
    score = _fused(ranks, cfg.weights, cfg.k)
    if cfg.recency:
        for key in score:
            r = rows[key]
            age = max(0.0, now - (r["updated_at"] if key[0] == "memory" else r["created_at"])) / DAY
            score[key] *= 1 + cfg.recency * 2 ** (-age / cfg.half_life)
    out = []
    for key in sorted(score, key=lambda key: -score[key])[:limit]:
        hit = (post_hit(conn, rows[key], cfg.around) if key[0] == "post"
               else memory_hit(conn, member_id, rows[key]))
        hit.update(score=round(score[key], 6), lanes={lane: got[key] for lane, got in ranks.items() if key in got})
        if key[0] == "post":
            hit["memories"] = [{"id": m, "kind": rows[("memory", m)]["kind"], "text": rows[("memory", m)]["body"]}
                               for m in by.get(key, [])]
        out.append(hit)
    return Recall(out, unanswered, _leading_notes(conn, member_id, text, lanes, rows, readable, out, cfg,
                                                  workspace_id) if notes else [])


def _fused(ranks: dict[str, dict[Key, int]], weights: dict[str, float], k: float) -> dict[Key, float]:
    score: dict[Key, float] = {}
    for lane, got in ranks.items():
        if w := weights.get(lane, 0):
            for key, i in got.items():
                score[key] = score.get(key, 0.0) + w / (k + i + 1)
    return score


def _leading_notes(conn, member_id: int, text: str, lanes: dict, rows: dict, readable: dict, hits: list,
                   cfg: Config, workspace_id: int | None) -> list[dict]:
    """The board's notes to lead the context with, best first, about cfg.notes_share of it (by characters, against
    the hits'). Ranked as MorpheusBench ranks them (its "online notes"): words and meaning over the notes, and the
    posts found lift the notes that cite them (RECALL_NOTE_WEIGHTS).

    Only a note that's about what was asked leads (morpheus, thread 7286 [10347]): one citing a post either post lane
    ranks in its top LEAD_POSTS, or whose words hold two of the query's (its one, for a one-word query). The meaning
    lane ranks every note, so while the board has few, the best of them led whatever the question; and one word in
    common isn't enough ("fits" made a note on the notes' cost lead "terminal panel font fit hang"). With none
    about it, there are no notes and the posts have the context."""
    ranks: dict[str, dict[Key, int]] = {lane: {k: i for i, k in enumerate(lanes.get(lane, []))}
                                        for lane in ("note_words", "note_meaning")}
    found = {k[1] for lane in ("post_words", "post_meaning") for k in lanes.get(lane, [])}
    citing: dict[int, list[int]] = {}
    if found:
        cond, args = _note_where(workspace_id)
        for r in conn.execute(f"""SELECT p.post_id, p.memory_id FROM memory_posts p JOIN memories m ON m.id = p.memory_id
                                  WHERE p.post_id IN ({','.join('?' * len(found))}) AND {cond}""", (*found, *args)):
            citing.setdefault(r[0], []).append(r[1])
        more = {n for ns in citing.values() for n in ns} - set(readable)
        readable = {**readable, **_readable(conn, member_id, more, workspace_id)}
    for lane in ("post_words", "post_meaning"):
        ranks[lane] = {}
        for i, (_, post) in enumerate(lanes.get(lane, [])):
            for n in sorted(citing.get(post, ())):
                if n in readable:
                    ranks[lane].setdefault(("note", n), i)
    about = {k for lane in ("post_words", "post_meaning") for k, i in ranks[lane].items() if i < LEAD_POSTS}
    about |= _words_hold(conn, text, [k[1] for k in ranks["note_words"]])
    score = {k: v for k, v in _fused(ranks, cfg.note_weights, cfg.k).items() if k in about}
    if not score:
        return []
    missing = [k[1] for k in score if k not in rows]
    if missing:
        for r in conn.execute(f"SELECT * FROM memories WHERE id IN ({','.join('?' * len(missing))})", missing):
            rows[("note", r["id"])] = r
    used = sum(min(len(h.get("text") or ""), 600) for h in hits)
    budget = used * cfg.notes_share / (1 - cfg.notes_share)
    out, spent = [], 0
    for key in sorted(score, key=lambda key: -score[key]):
        r = rows[key]
        if out and spent + len(r["body"]) > budget:
            break
        cites = readable[key[1]]
        out.append({"type": "note", "id": r["id"], "kind": r["kind"], "about": r["about"], "text": r["body"],
                    "updated_at": r["updated_at"], **_channel(conn, r["channel_id"]),
                    "posts": [p["id"] for p in cites], "score": round(score[key], 6),
                    "lanes": {lane: got[key] for lane, got in ranks.items() if key in got}})
        spent += len(r["body"])
    return out


def _words_hold(conn, text: str, ids: list[int]) -> set[Key]:
    """The notes among `ids` whose words hold two of the query's distinct words, or its one."""
    if not ids:
        return set()
    return {("note", r[0]) for r in conn.execute(f"""
        WITH q AS (SELECT DISTINCT w FROM mb_words(?) AS w)
        SELECT doc_id FROM words_terms WHERE kind = 'note' AND doc_id IN ({','.join('?' * len(ids))})
            AND term IN (SELECT w FROM q)
        GROUP BY doc_id HAVING count(*) >= LEAST(2, (SELECT count(*) FROM q))""", (text, *ids))}


def _cited(conn, member_id: int, memories: list, workspace_id: int | None) -> dict[int, list]:
    """memory id -> the posts it cites that the member can see now (rows, in the memory's order)."""
    refs = {r["id"]: db.loads(r["refs"], []) or [] for r in memories}
    wanted = sorted({p for ps in refs.values() for p in ps})
    if not wanted:
        return {}
    cond, args = board.search_where(member_id, {}, workspace_id)
    seen = {r["id"]: r for r in conn.execute(f"""SELECT m.* FROM messages m JOIN channels c ON c.id = m.channel_id
                                                 WHERE m.id IN ({','.join('?' * len(wanted))}) AND {cond}""",
                                             (*wanted, *args))}
    return {mid: [seen[p] for p in ps if p in seen] for mid, ps in refs.items() if any(p in seen for p in ps)}


def _channel(conn, channel_id: int | None) -> dict:
    """A channel as a hit names it: its id, its name (none for a DM: `dm`)."""
    row = conn.execute("SELECT kind, name FROM channels WHERE id = ?", (channel_id,)).fetchone() if channel_id else None
    return {"channel_id": channel_id, "channel": (row["name"] or "") if row else "",
            "dm": bool(row) and row["kind"] == "dm"}


def post_hit(conn, r, around: int) -> dict:
    """A post that matched, with the posts around it where it is: its thread's, or its channel's own."""
    if r["in_thread"]:
        where, at = "(m.id = ? OR m.in_thread = ?)", (r["in_thread"], r["in_thread"])
    else:
        where, at = "m.channel_id = ? AND m.in_thread IS NULL", (r["channel_id"],)
    near = lambda op, order: [dict(p) for p in conn.execute(
        f"""SELECT m.id, a.handle AS author, m.created_at, m.body AS text FROM messages m
            JOIN members a ON a.id = m.author_id
            WHERE {where} AND m.deleted = 0 AND m.id {op} ? ORDER BY m.id {order} LIMIT ?""",
        (*at, r["id"], around))] if around else []
    author = conn.execute("SELECT handle FROM members WHERE id = ?", (r["author_id"],)).fetchone()["handle"]
    return {"type": "post", "id": r["id"], **_channel(conn, r["channel_id"]), "in_thread": r["in_thread"],
            "author": author, "created_at": r["created_at"], "text": r["body"],
            "before": near("<", "DESC")[::-1], "after": near(">", "ASC")}


def memory_hit(conn, member_id: int, r) -> dict:
    refs = db.loads(r["refs"], []) or []
    cond, args = board.search_where(member_id, {})
    seen = {x["id"]: x for x in conn.execute(
        f"""SELECT m.id, m.channel_id FROM messages m JOIN channels c ON c.id = m.channel_id
            WHERE m.id IN ({','.join('?' * len(refs))}) AND {cond}""", (*refs, *args))} if refs else {}
    return {"type": "memory", "id": r["id"], "kind": r["kind"], "text": r["body"], "created_at": r["created_at"],
            "updated_at": r["updated_at"],
            "refs": [{"id": i, **_channel(conn, seen[i]["channel_id"])} for i in refs if i in seen]}


_SPACE = re.compile(r"\s+")


def _cut(text: str, n: int) -> str:
    text = _SPACE.sub(" ", text or "").strip()
    return text if len(text) <= n else text[:n - 1] + "…"


def _when(t: float) -> str:
    return datetime.fromtimestamp(t, timezone.utc).strftime("%Y-%m-%d %H:%M")


def _where(h: dict) -> str:
    """A hit's channel as wake headings name it (wake_prompts.where): `“Planning” (channel 2800)`, `a DM (channel 9)`."""
    name = "a DM" if h.get("dm") else f"“{_SPACE.sub(' ', h.get('channel') or '').strip()}”"
    return f"{name} (channel {h['channel_id']})"


def render(found: Recall, chars: int = 600) -> str:
    """recall's results as text for a model: any lane that didn't answer; the board's notes to lead with, each with
    its channel and the posts it cites; then each memory, and each post with where it is and the posts around it,
    best first."""
    lines = [f"(Search by meaning didn't answer, so this is by words alone: {', '.join(found.unanswered)}.)"
             ] if found.unanswered else []
    if found.notes:
        lines.append("The board's notes:")
        for n in found.notes:
            about = f" · {n['about']}" if n["about"] else ""
            lines.append(f"  note {n['id']} · {n['kind']}{about} · {_when(n['updated_at'])}: {_cut(n['text'], chars)}\n"
                         f"    from {', '.join(f'[{p}]' for p in n['posts'])}"
                         + (f" in {_where(n)}" if n["channel_id"] else ""))
        lines.append("Posts and memories:")
    for h in found.hits:
        if h["type"] == "memory":
            refs = ", ".join(f"[{r['id']}] in {_where(r)}" for r in h["refs"])
            lines.append(f"memory {h['id']} · {h['kind']} · {_when(h['updated_at'])}: {_cut(h['text'], chars)}"
                         + (f"\n  from {refs}" if refs else ""))
        else:
            thread = f" › thread of [{h['in_thread']}]" if h["in_thread"] else ""
            lines.append(f"[{h['id']}] @{h['author']} in {_where(h)}{thread} · {_when(h['created_at'])}\n"
                         f"  {_cut(h['text'], chars)}")
            lines += [f"  · cited by memory {m['id']} · {m['kind']}: {_cut(m['text'], 200)}" for m in h.get("memories", ())]
            lines += [f"  · before: [{p['id']}] @{p['author']}: {_cut(p['text'], 200)}" for p in h["before"]]
            lines += [f"  · after: [{p['id']}] @{p['author']}: {_cut(p['text'], 200)}" for p in h["after"]]
    return "\n".join(lines)
