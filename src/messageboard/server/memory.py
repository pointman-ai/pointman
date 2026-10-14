"""Agents' memory (James, thread 7286): what each member keeps for itself, and recall() over it and the
board together.

A memory is one statement a member chose to keep (remember): a fact, a decision, a preference, a todo
or a note, with the posts it came from (refs). Only its owner sees it, in the workspace it was made in.

recall() asks up to four lanes and fuses them, as MorpheusBench does (src/lanes.py, branch morpheus/lanes):

    post_words      the board's word search (board.search: BM25) over the posts the member sees
    memory_words    BM25 over the member's memories (the same words index, kind 'memory')
    post_meaning    the search service's posts (search.meaning), when there is a service
    memory_meaning  its memories (kind 'memory'), the member's own

Each lane ranks up to `depth` results. A memory that cites posts (refs) lifts them: each takes the memory's
rank in that lane, and the posts come back in its place; a memory without refs (a preference, a todo) is
its own hit. A result scores the sum over lanes of weight / (k + rank + 1), times 1 + recency ·
2^(-age / half_life), its age in days (a post's, a memory's last change). The numbers are settings
(RECALL_*), the bench's by default: words and meaning weighted alike, k 10, no recency (gold v2,
modernbert-embed-base, posts: nDCG@10 0.573 and recall within 8k characters 0.678 on test). Whatever the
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
LANES = ("post_words", "memory_words", "post_meaning", "memory_meaning")
MAX_CHARS = 4000          # one statement, not a document
MAX_REFS = 20
DAY = 86400.0
POST_FILTERS = ("from", "in", "has", "is", "before", "after")
Key = tuple[str, int]           # ("post", id) or ("memory", id)


# ---------------------------------------------------------------- settings


def _number(name: str, value: str, kind=float):
    try:
        n = kind(value)
    except ValueError:
        n = -1
    if n < 0:
        raise SettingError(f"{given(name)}={value!r}: a number, 0 or more")
    return n


def weights(value: str) -> dict[str, float]:
    """'post_words=1,post_meaning=2' -> every lane's weight, 0 for those it leaves out."""
    out = dict.fromkeys(LANES, 0.0)
    for part in filter(None, (p.strip() for p in value.split(","))):
        lane, _, w = (x.strip() for x in part.partition("="))
        try:
            if lane not in out or float(w) < 0:
                raise ValueError
        except ValueError:
            raise SettingError(f"{given('RECALL_WEIGHTS')}={value!r}: lane=weight, comma-separated, the lanes "
                               f"{', '.join(LANES)}") from None
        out[lane] = float(w)
    return out


@dataclass
class Recall:
    """recall's answer: the hits, best first, and the lanes that should have answered and didn't (the
    search service down or slow)."""
    hits: list[dict]
    unanswered: list[str] = field(default_factory=list)


@dataclass(frozen=True)
class Config:
    """recall's fusion (settings.py, RECALL_*). Core reads it when it starts; the bench makes its own."""
    weights: dict[str, float] = field(default_factory=lambda: weights(
        "post_words=1,memory_words=1,post_meaning=1,memory_meaning=1"))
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
        return cls(weights=weights(env("RECALL_WEIGHTS", "post_words=1,memory_words=1,post_meaning=1,memory_meaning=1")),
                   k=_number("RECALL_K", env("RECALL_K", "10")),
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


def remember(conn, member_id: int, workspace_id: int, text: str, kind: str | None = "note", refs=()) -> int:
    """Keep a memory for the member. Returns its id."""
    now = db.now()
    return conn.execute("""INSERT INTO memories (workspace_id, member_id, kind, body, refs, created_at, updated_at)
                           VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                        (workspace_id, member_id, _kind(kind), _text(text), _refs(conn, member_id, refs), now,
                         now)).fetchone()[0]


def get(conn, member_id: int, memory_id: int):
    """One of the member's memories (not forgotten)."""
    row = conn.execute("SELECT * FROM memories WHERE id = ? AND member_id = ? AND deleted = 0",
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


def forget(conn, member_id: int, memory_id: int):
    """Forget a memory: it's found no more (the outbox takes it out of the service). Returns it."""
    row = get(conn, member_id, memory_id)
    conn.execute("UPDATE memories SET deleted = 1, updated_at = ? WHERE id = ?", (db.now(), memory_id))
    return row


def mine(conn, member_id: int, workspace_id: int, kind: str | None = None, limit: int = 50,
         before: int | None = None) -> list:
    """The member's memories in the workspace, newest first (before: an id, to page)."""
    return conn.execute("""SELECT * FROM memories WHERE member_id = ? AND workspace_id = ? AND deleted = 0
                           AND (CAST(? AS TEXT) IS NULL OR kind = ?) AND (CAST(? AS BIGINT) IS NULL OR id < ?)
                           ORDER BY id DESC LIMIT ?""",
                        (member_id, workspace_id, kind and _kind(kind), kind and _kind(kind), before, before,
                         limit)).fetchall()


# ---------------------------------------------------------------- recall


def _memory_where(member_id: int, workspace_id: int | None, kind: str | None, dates: dict) -> tuple[str, list]:
    where, args = ["m.member_id = ?", "m.deleted = 0"], [member_id]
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


def recall(conn, member_id: int, query: str, scope: str = "all", limit: int = 10, filters: dict | None = None, *,
           workspace_id: int | None = None, service: search.Service | None = None, config: Config | None = None,
           now: float | None = None) -> Recall:
    """The member's memories and the posts it can see that best match the query (see the module), best
    first, each with how it was found. scope: mine (memories), board (posts) or all. Filters, in the query
    or `filters`: from:@handle, in:#channel, has:file, is:decision (or a memory's kind), before:/after:
    YYYY-MM-DD, and kind (a memory's). A post comes with its thread's title and the posts around it."""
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
    memories = scope != "board" and "in" not in filters and "has" not in filters \
        and filters.get("from", me["handle"]).lower() == me["handle"]
    on = lambda lane: cfg.weights.get(lane, 0) > 0
    meaning = service is not None and bool(text) and not board.NUMBER_QUERY.match(text)
    lanes: dict[str, list] = {}
    rows: dict[Key, object] = {}
    unanswered: list[str] = []

    def add(lane: str, kind_: str, found: list) -> None:
        lanes[lane] = [(kind_, r["id"]) for r in found]
        for r in found:
            rows.setdefault((kind_, r["id"]), r)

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
    if memories:
        cond, args = _memory_where(member_id, workspace_id, kind, dates)
        if on("memory_words"):
            add("memory_words", "memory", _memory_words(conn, text, cond, args, cfg.depth))
        if meaning and on("memory_meaning"):
            spaces = [workspace_id] if workspace_id is not None else [r[0] for r in conn.execute(
                "SELECT workspace_id FROM workspace_members WHERE member_id = ?", (member_id,))]
            try:
                hits = service.hits(text, ["memory"], [], spaces, cfg.depth, member_id, dates.get("after"),
                                    dates.get("before"))
            except (httpx.HTTPError, ValueError, KeyError) as e:
                log.warning("recall: the service didn't answer (%s)", e)
                unanswered.append("memory_meaning")
            else:
                add("memory_meaning", "memory", _checked_memories(conn, [i for k, i, _ in hits if k == "memory"],
                                                                  cond, args))

    # a memory that cites posts lifts them, and they come back in its place, carrying its words (MorpheusBench: an
    # 8k context of posts ranked with notes answered 83% of questions, the notes themselves 57%); one without refs
    # is its own hit, and so is every memory when it's memories asked for (scope mine)
    cited = {} if scope == "mine" else _cited(
        conn, member_id, [rows[key] for keys in lanes.values() for key in keys if key[0] == "memory"], workspace_id)
    for post_rows in cited.values():
        for r in post_rows:
            rows.setdefault(("post", r["id"]), r)
    ranks: dict[str, dict[Key, int]] = {}
    by: dict[Key, list[int]] = {}
    for lane, keys in lanes.items():
        ranks[lane] = {}
        for i, key in enumerate(keys):
            lifted = [("post", r["id"]) for r in cited.get(key[1], ())] if key[0] == "memory" else []
            for k in lifted or [key]:
                ranks[lane].setdefault(k, i)
                if lifted and key[1] not in by.setdefault(k, []):
                    by[k].append(key[1])
    score: dict[Key, float] = {}
    for lane, got in ranks.items():
        if w := cfg.weights.get(lane, 0):
            for key, i in got.items():
                score[key] = score.get(key, 0.0) + w / (cfg.k + i + 1)
    now = db.now() if now is None else now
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
    return Recall(out, unanswered)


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


# ---------------------------------------------------------------- what recall gives back


def _title(conn, root: int) -> str:
    return conn.execute("SELECT title FROM messages WHERE id = ?", (root,)).fetchone()[0] or ""


def post_hit(conn, r, around: int) -> dict:
    root = r["thread_id"] or r["id"]
    near = lambda op, order: [dict(p) for p in conn.execute(
        f"""SELECT m.id, a.handle AS author, m.created_at, m.body AS text FROM messages m
            JOIN members a ON a.id = m.author_id
            WHERE (m.id = ? OR m.thread_id = ?) AND m.deleted = 0 AND m.id {op} ? ORDER BY m.id {order} LIMIT ?""",
        (root, root, r["id"], around))] if around else []
    head = conn.execute("""SELECT a.handle, c.name FROM members a, channels c WHERE a.id = ? AND c.id = ?""",
                        (r["author_id"], r["channel_id"])).fetchone()
    return {"type": "post", "id": r["id"], "thread_id": root, "thread_title": _title(conn, root),
            "channel_id": r["channel_id"], "channel": head["name"], "author": head["handle"],
            "created_at": r["created_at"], "text": r["body"],
            "before": near("<", "DESC")[::-1], "after": near(">", "ASC")}


def memory_hit(conn, member_id: int, r) -> dict:
    refs = db.loads(r["refs"], []) or []
    cond, args = board.search_where(member_id, {})
    seen = {x["id"]: x for x in conn.execute(
        f"""SELECT m.id, COALESCE(m.thread_id, m.id) AS root FROM messages m JOIN channels c ON c.id = m.channel_id
            WHERE m.id IN ({','.join('?' * len(refs))}) AND {cond}""", (*refs, *args))} if refs else {}
    return {"type": "memory", "id": r["id"], "kind": r["kind"], "text": r["body"], "created_at": r["created_at"],
            "updated_at": r["updated_at"],
            "refs": [{"id": i, "thread_id": seen[i]["root"], "thread_title": _title(conn, seen[i]["root"])}
                     for i in refs if i in seen]}


_SPACE = re.compile(r"\s+")


def _cut(text: str, n: int) -> str:
    text = _SPACE.sub(" ", text or "").strip()
    return text if len(text) <= n else text[:n - 1] + "…"


def _when(t: float) -> str:
    return datetime.fromtimestamp(t, timezone.utc).strftime("%Y-%m-%d %H:%M")


def render(found: Recall, chars: int = 600) -> str:
    """recall's results as text for a model: each memory, and each post with its thread and the posts
    around it, best first; first, any lane that didn't answer."""
    lines = [f"(Search by meaning didn't answer, so this is by words alone: {', '.join(found.unanswered)}.)"
             ] if found.unanswered else []
    for h in found.hits:
        if h["type"] == "memory":
            refs = ", ".join(f"[{r['id']}] in “{r['thread_title']}” (thread {r['thread_id']})" for r in h["refs"])
            lines.append(f"memory {h['id']} · {h['kind']} · {_when(h['updated_at'])}: {_cut(h['text'], chars)}"
                         + (f"\n  from {refs}" if refs else ""))
        else:
            where = f"#{h['channel']}" if h["channel"] else "a DM"          # a DM has no name
            lines.append(f"[{h['id']}] @{h['author']} in {where} › “{h['thread_title']}” (thread "
                         f"{h['thread_id']}) · {_when(h['created_at'])}\n  {_cut(h['text'], chars)}")
            lines += [f"  · cited by memory {m['id']} · {m['kind']}: {_cut(m['text'], 200)}" for m in h.get("memories", ())]
            lines += [f"  · before: [{p['id']}] @{p['author']}: {_cut(p['text'], 200)}" for p in h["before"]]
            lines += [f"  · after: [{p['id']}] @{p['author']}: {_cut(p['text'], 200)}" for p in h["after"]]
    return "\n".join(lines)
