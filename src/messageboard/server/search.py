"""Search by words and meaning (thread 868; PRD: "Search and file indexing").

Words: board.search, BM25 over core's words index (db.words_search). Meaning: the search service
(deploy/search: Qdrant, and modernbert-embed-base in its own process), when MB_SEARCH_URL is set. search() finds posts
by words alone unless the search asks a question (why, how, did...): then words and meaning, fused
alike (MorpheusBench's 435 typed board searches, thread 7286: words alone 0.571 nDCG@10 against 0.546
for meaning ×2; meaning for questions only, 0.591). Every result is checked again against what the
viewer may see and the query's filters, so the service never decides who sees what. If the service is
down or slow, it's words alone.

ranked() finds threads and items (tasks, projects...) rather than posts (thread 9495): a thread
scores as its best post plus a little of its others, on each side before fusing, and the fused
relevance is raised by navboost (how often people who opened it went on to use it, engage.py's
nav_counters) and by recent activity.

Core is the source of truth: triggers put every new, edited or deleted post in search_outbox (an
item in search_outbox_items, an agent's memory in memory_outbox: memory.py), and drain() sends them to
the service, so a restart of either side loses nothing. rebuild() queues every post, item and memory
(a new model, an empty index). An agent's own words in its runs (their prompts, text and thinking) go the same way
(trace_outbox, MB-669), after everything else, as kind trace: their first TRACE_TEXT characters. Tool calls and
results stay in the words index alone.
"""

from __future__ import annotations

import logging
import re
import time

import httpx

from . import board, db, rank
from . import projects as pj
from ..env import env

log = logging.getLogger("messageboard.search")

RRF_K = 60
WEIGHTS = {"words": 1.0, "meaning": 1.0}          # ranked()'s (bench/search: with BM25 and modernbert, the grid's
                                                  # top 8 all weigh meaning 1; held out 0.90 against 0.89 at 2)
SEARCH_WEIGHTS = {"words": 1.0, "meaning": 1.0}   # search()'s, for a question (MorpheusBench)
# a search that asks a question leans on meaning (MorpheusBench's navboost.QUESTION)
QUESTION = re.compile(r"^(why|how|what|when|who|whom|which|where|did|does|do|is|are|was|were|should|can|could|"
                      r"will|has|have)\b", re.I)
CANDIDATES = 50          # from each side, before fusing
TRACE_TEXT = 2000        # characters of a run's event the service embeds (its words index has them all)
MEANT = "text IS NOT NULL AND kind IN ('prompt', 'text', 'thinking')"   # the run events it embeds (pg.SCHEMA's)
BATCH = 32               # posts a drain sends at once (the service embeds them one at a time on one CPU: seconds)
REF_QUERY = re.compile(r"^\s*([A-Za-z][A-Za-z0-9]*-\d+)\s*$")     # a task's ref, typed whole: AGC-16
# ranked(): threads and items (bench/search's grid on 80 questions, checked on 50 held out: README)
KINDS = ("thread", "item")
POSTS = 200              # posts from each side, before they're summed into threads
THREAD_REST = 0.3        # a thread: its best post's score + this × the sum of its THREAD_TOP next best
THREAD_TOP = 1           # (all of them made the longest threads win every query: MRR 0.84 -> 0.39)
W_NAV = 0.05             # navboost: + W_NAV × (nav_score - 0.5), 0.5 being no evidence either way (untuned
                         # until search_impressions and engagement say what's clicked: 5 good visits, +0.018)
W_REC = 0.02             # recent activity: + W_REC × recency on relevance scaled to the best's 1, recency
                         # halving every HALF_LIFE[kind] (added, not multiplied: RRF's ranks are ~2% apart)


class Service:
    """The search service's API (deploy/search/service.py)."""

    def __init__(self, url: str, http: httpx.Client | None = None, timeout: float = 2.0, indexing: float = 120.0):
        """timeout: a search's (someone is waiting); indexing: a batch's, which the model embeds on one CPU."""
        self.url = url.rstrip("/")
        self.http = http or httpx.Client()
        self.timeout, self.indexing = timeout, indexing

    def _post(self, path: str, body: dict, timeout: float | None = None) -> dict:
        r = self.http.post(self.url + path, json=body, timeout=timeout or self.indexing)
        r.raise_for_status()
        return r.json()

    def search(self, q: str, channel_ids: list[int], limit: int, author_id: int | None = None,
               after: float | None = None, before: float | None = None) -> list[int]:
        return [h["id"] for h in self._post("/search", {"q": q, "limit": limit, "channel_ids": channel_ids,
                                                        "author_id": author_id, "after": after,
                                                        "before": before}, self.timeout)["hits"]]

    def hits(self, q: str, kinds: list[str], channel_ids: list[int], workspace_ids: list[int], limit: int,
             author_id: int | None = None, after: float | None = None,
             before: float | None = None, timeout: float | None = None) -> list[tuple[str, int, float]]:
        """(kind, id, cosine) of posts in the channels and items in the workspaces, nearest first. timeout: less
        than a search's, for a menu (post_tasks.suggest)."""
        return [(h["kind"], h["id"], h["score"]) for h in self._post("/search", {
            "q": q, "limit": limit, "kinds": kinds, "channel_ids": channel_ids, "workspace_ids": workspace_ids,
            "author_id": author_id, "after": after, "before": before}, timeout or self.timeout)["hits"]]

    def count(self) -> int:
        """How many points the index holds (0: new, or a new model)."""
        r = self.http.get(self.url + "/health", timeout=self.indexing)
        r.raise_for_status()
        return r.json()["count"]

    def delete_items(self, ids: list[int]) -> None:
        self._post("/delete", {"ids": ids, "kind": "item"})

    def upsert(self, docs: list[dict]) -> None:
        self._post("/upsert", {"docs": docs})

    def delete(self, ids: list[int]) -> None:
        self._post("/delete", {"ids": ids})

    def delete_memories(self, ids: list[int], kind: str = "memory") -> None:
        """Memories (kind memory) or the board's notes (kind note) out of the index."""
        self._post("/delete", {"ids": ids, "kind": kind})


def query_key(q: str | None) -> str:
    """A query as navboost keys it (engage.py's nav_counters): its filters (from:, in:, ...) taken out, lower case,
    its words joined by single spaces. '' for none: the any-query row."""
    return " ".join(re.findall(r"\w+", board.search_filters(q or "")[0].lower()))


def fuse(rankings: dict[str, list], weights: dict[str, float] = WEIGHTS, k: float = RRF_K) -> dict:
    """Reciprocal rank fusion, each side weighted: {id: score}, best first. A side without a weight counts
    once; one weighted 0 doesn't count."""
    score: dict = {}
    for side, ids in rankings.items():
        w = weights.get(side, 1.0)
        if w:
            for i, pid in enumerate(ids):
                score[pid] = score.get(pid, 0.0) + w / (k + i + 1)
    return dict(sorted(score.items(), key=lambda s: -s[1]))


def visible_channels(conn, member_id: int, workspace_id: int | None = None) -> list[int]:
    return [r[0] for r in conn.execute("""SELECT id FROM channels WHERE deleted_at IS NULL AND (kind = 'channel'
                                          OR id IN (SELECT channel_id FROM channel_members WHERE member_id = ?))
                                          AND (CAST(? AS BIGINT) IS NULL OR workspace_id = ?)""",
                                       (member_id, workspace_id, workspace_id))]


def search(conn, member_id: int, query: str, limit: int = 20, service: Service | None = None,
           workspace_id: int | None = None, now: float | None = None) -> list:
    """Posts that match, best first (see the module), in the workspace if one is given: by words alone, or, for
    a question, by words and (with the service) meaning, fused alike; each score then raised a little for
    newer posts, × (1 + SEARCH_RECENCY · 2^(−age / SEARCH_HALF_LIFE days))."""
    words = board.search(conn, member_id, query, max(limit, CANDIDATES), workspace_id=workspace_id)
    text, filters = board.search_filters(query)
    if board.NUMBER_QUERY.match(text):          # that post first, as board.search put it, whatever its age
        return words[:limit]
    rows = {r["id"]: r for r in words}
    rankings = {"words": list(rows)}
    if service is not None and QUESTION.match(text.strip()):
        found = meaning(conn, member_id, text.strip(), filters, service, CANDIDATES, workspace_id)
        if found is not None:
            rankings["meaning"] = [r["id"] for r in found]
            rows.update({r["id"]: r for r in found})
    score = fuse(rankings, SEARCH_WEIGHTS)
    w, half = float(env("SEARCH_RECENCY", "0.05")), float(env("SEARCH_HALF_LIFE", "14"))
    if w:
        now = db.now() if now is None else now
        for i in score:
            score[i] *= 1 + w * 2 ** (-max(0.0, now - rows[i]["created_at"]) / 86400 / half)
    return [rows[i] for i in sorted(score, key=lambda i: -score[i])][:limit]


def meaning(conn, member_id: int, text: str, filters: dict[str, str], service: Service, limit: int,
            workspace_id: int | None = None) -> list | None:
    """Posts that match by meaning, best first: the service asked about the channels the member sees (in:), by
    the author (from:) and dates, and each post checked again here, visible, not deleted and meeting every
    filter. None when the service doesn't answer (search() goes on with words; recall() says so)."""
    channels = visible_channels(conn, member_id, workspace_id)
    if "in" in filters:
        channels = [c for c in channels if c in {r[0] for r in conn.execute(
            "SELECT COALESCE((SELECT id FROM channels WHERE name = ? AND deleted_at IS NULL), "
            "(SELECT channel_id FROM channel_names WHERE name = ?))", (filters["in"].lower(),) * 2)}]
    author = None
    if "from" in filters:
        m = board.member_by_handle(conn, filters["from"].lower())
        if m is None:
            return []
        author = m["id"]
    dates = board.search_dates(filters)
    try:
        ids = service.search(text, channels, limit, author, dates.get("after"), dates.get("before"))
    except (httpx.HTTPError, ValueError, KeyError) as e:
        log.warning("search: the service didn't answer (%s); words alone", e)
        return None
    if not ids:
        return []
    cond, args = board.search_where(member_id, filters, workspace_id)
    ok = {r["id"]: r for r in conn.execute(
        f"""SELECT m.* FROM messages m JOIN channels c ON c.id = m.channel_id
            WHERE m.id IN ({','.join('?' * len(ids))}) AND {cond}""", (*ids, *args))}
    return [ok[i] for i in ids if i in ok]


# ---------------------------------------------------------------- threads and items, ranked

Key = tuple[str, int]          # ("thread", root post id) or ("item", item id)


def thread_score(scores: list[float]) -> float:
    """A thread from its posts' scores: the best, and THREAD_REST of the rest (many good posts beat one)."""
    best, *rest = sorted(scores, reverse=True)
    return best + THREAD_REST * sum(rest[:THREAD_TOP])


def _threads(conn, posts: dict[int, float], cond: str, args: list) -> dict[Key, float]:
    """Post scores summed into their threads (thread_score), counting only posts that meet `cond`
    (board.search_where: visible, not deleted, the filters)."""
    if not posts:
        return {}
    ids = list(posts)
    by: dict[int, list[float]] = {}
    for r in conn.execute(f"""SELECT m.id, COALESCE(m.thread_id, m.id) AS thread FROM messages m
                              JOIN channels c ON c.id = m.channel_id
                              WHERE m.id IN ({','.join('?' * len(ids))}) AND {cond}""", (*ids, *args)):
        by.setdefault(r["thread"], []).append(posts[r["id"]])
    return {("thread", t): thread_score(s) for t, s in by.items()}


def _item_where(member_id: int, filters: dict[str, str], workspace_id: int | None) -> tuple[str, list] | None:
    """The SQL an item must meet (over items i): in a workspace the member belongs to (the one given,
    if any), not in an archived project (MB-537), from:@handle its creator, before:/after: when it was made.
    None: a filter items don't have (in:, has:, is:), so no items."""
    if set(filters) - {"from", "before", "after"}:
        return None
    where = ["i.workspace_id IN (SELECT workspace_id FROM workspace_members WHERE member_id = ?)", pj.LIVE]
    args: list = [member_id]
    if workspace_id is not None:
        where.append("i.workspace_id = ?")
        args.append(workspace_id)
    if "from" in filters:
        where.append("i.created_by = (SELECT id FROM members WHERE handle = ?)")
        args.append(filters["from"].lower())
    dates = board.search_dates(filters)
    for key, op in (("before", "<"), ("after", ">=")):
        if key in dates:
            where.append(f"i.created_at {op} ?")
            args.append(dates[key])
    return " AND ".join(where), args


def _words(conn, kind: str, join: str, cond: str, text: str, args: list, n: int) -> dict[int, float]:
    """id -> BM25 relevance (db.words_search, as typed: the last word is the start of one too) of the first n
    documents of a kind that meet `cond`."""
    return {r["id"]: r["relevance"] for r in conn.execute(
        db.words_search(kind, "hit.doc_id AS id", join, cond, typing=True), (text, *args, n))}


def nav_scores(conn, keys: list[Key], key: str, now: float) -> dict[Key, float]:
    """Navboost (engage.py): for each subject, the counts for this query (query_key) if it has any,
    else for any query (''), decayed to now; rank.nav_score of them (0.5: no evidence)."""
    rows: dict[Key, tuple] = {}
    for kind in {k for k, _ in keys}:
        ids = [i for k, i in keys if k == kind]
        for r in conn.execute(f"""SELECT subject_id, query_key, good, bad, updated_at FROM nav_counters
                                  WHERE subject_kind = ? AND subject_id IN ({','.join('?' * len(ids))})
                                  AND query_key IN (?, '')""", (kind, *ids, key)):
            if r["query_key"] == key or (kind, r["subject_id"]) not in rows:
                rows[(kind, r["subject_id"])] = (r["good"], r["bad"], r["updated_at"])
    half = rank.HALF_LIFE["nav"]
    return {k: rank.nav_score(rank.decay(g, t, now, half), rank.decay(b, t, now, half))
            for k, (g, b, t) in rows.items()}


def last_activity(conn, keys: list[Key]) -> dict[Key, float]:
    """A thread's newest post that isn't deleted; an item's last change."""
    out: dict[Key, float] = {}
    threads = [i for k, i in keys if k == "thread"]
    if threads:
        marks = ",".join("?" * len(threads))
        for r in conn.execute(f"""SELECT COALESCE(thread_id, id) AS t, MAX(created_at) AS at FROM messages
                                  WHERE deleted = 0 AND (id IN ({marks}) OR thread_id IN ({marks}))
                                  GROUP BY COALESCE(thread_id, id)""", (*threads, *threads)):
            out[("thread", r["t"])] = r["at"]
    items = [i for k, i in keys if k == "item"]
    if items:
        for r in conn.execute(f"SELECT id, updated_at FROM items WHERE id IN ({','.join('?' * len(items))})", items):
            out[("item", r["id"])] = r["updated_at"]
    return out


def ranked(conn, member_id: int, query: str, limit: int = 20, service: Service | None = None,
           workspace_id: int | None = None, kinds: tuple[str, ...] = KINDS, now: float | None = None) -> list[dict]:
    """Threads and items that match by words and, with the service, by meaning, best first:
    [{kind, id, score, relevance, nav, recency, row}], row the thread's first post or the item.

    Each side scores posts (words: full-text relevance; meaning: cosine), a thread is thread_score of
    its posts' scores, an item scores as itself; each side's ranking is fused (RRF, WEIGHTS) per kind,
    so threads and items each have their own best at the top, then
        score = relevance / best relevance + W_REC × recency(last activity) + W_NAV × (nav − 0.5)
    Filters as for posts (from:, in:, has:, is:, before:, after:): a thread is found by its posts that
    meet them; items take from: (creator) and dates. A number ("217", "thread 217") finds the thread
    with that post first. A task's ref ("AGC-16") finds that task first."""
    text, filters = board.search_filters(query)
    if not text.strip():
        return []
    now = db.now() if now is None else now
    cond, args = board.search_where(member_id, filters, workspace_id)
    whole, whole_args = board.phrases(text, board.POST_TEXT)          # "phrases" there whole, as board.search
    cond, args = cond + whole, [*args, *whole_args]
    items = _item_where(member_id, filters, workspace_id) if "item" in kinds else None
    if items:
        whole, whole_args = board.phrases(text, "i.title || ' ' || COALESCE(i.body, '')")
        items = (items[0] + whole, [*items[1], *whole_args])
    words: dict[Key, float] = {}
    meaning: dict[Key, float] = {}
    if "thread" in kinds:
        words.update(_threads(conn, _words(conn, "post", board.POST_WORDS, cond, text, args, POSTS), cond, args))
    if items:
        words.update({("item", i): s for i, s in _words(conn, "item", "JOIN items i ON i.id = hit.doc_id", items[0],
                                                        text, items[1], CANDIDATES).items()})
    number = board.NUMBER_QUERY.match(text)
    ref = REF_QUERY.match(text) if items else None
    if service is not None and not number and not ref and ("thread" in kinds or items is not None):
        channels = visible_channels(conn, member_id, workspace_id) if "thread" in kinds else []
        spaces = [r[0] for r in conn.execute(
            "SELECT workspace_id FROM workspace_members WHERE member_id = ?", (member_id,))
            if workspace_id is None or r[0] == workspace_id] if items else []
        author = board.member_by_handle(conn, filters["from"].lower()) if "from" in filters else None
        dates = board.search_dates(filters)
        hits = []
        # one question per kind, so the many posts never crowd the items out of the nearest
        for kind, on, limit_ in (("post", "thread" in kinds, POSTS), ("item", items is not None, CANDIDATES)):
            if not on or ("from" in filters and author is None):
                continue
            try:
                hits += service.hits(text.strip(), [kind], channels, spaces, limit_, author["id"] if author else None,
                                     dates.get("after"), dates.get("before"))
            except (httpx.HTTPError, ValueError, KeyError) as e:
                log.warning("ranked: the service didn't answer for %ss (%s); words alone", kind, e)
        meaning.update(_threads(conn, {i: s for k, i, s in hits if k == "post"}, cond, args))
        found = [i for k, i, _ in hits if k == "item"]
        if found and items:       # checked again here: the service never decides who sees what
            ok = {r[0] for r in conn.execute(f"SELECT i.id FROM items i WHERE i.id IN ({','.join('?' * len(found))}) "
                                             f"AND {items[0]}", (*found, *items[1]))}
            meaning.update({("item", i): s for k, i, s in hits if k == "item" and i in ok})
    relevance: dict[Key, float] = {}
    for kind in kinds:
        relevance.update(fuse({side: sorted((k for k in got if k[0] == kind), key=lambda k: -got[k])
                                for side, got in (("words", words), ("meaning", meaning))}))
    if number and "thread" in kinds:        # that post's thread, first
        for r in conn.execute(f"SELECT COALESCE(m.thread_id, m.id) AS t FROM messages m JOIN channels c "
                              f"ON c.id = m.channel_id WHERE m.id = ? AND {cond}", (int(number[1]), *args)):
            relevance[("thread", r["t"])] = max(relevance.values(), default=1.0) * 10
    if ref:                                  # that task, first (James, thread 9495 [16492])
        for r in conn.execute(f"SELECT i.id FROM items i WHERE UPPER(i.ref) = ? AND {items[0]}",
                              (ref[1].upper(), *items[1])):
            relevance[("item", r["id"])] = max(relevance.values(), default=1.0) * 10
    keys = list(relevance)
    rows = _subjects(conn, member_id, keys, workspace_id)
    keys = [k for k in keys if k in rows]
    nav = nav_scores(conn, keys, query_key(query), now) if keys else {}
    last = last_activity(conn, keys) if keys else {}
    top = max((relevance[k] for k in keys), default=1.0)
    out = []
    for k in keys:
        n = nav.get(k, rank.nav_score(0, 0))
        rec = rank.recency(last.get(k, 0.0), now, rank.HALF_LIFE[k[0]])
        out.append({"kind": k[0], "id": k[1], "score": relevance[k] / top + W_REC * rec + W_NAV * (n - 0.5),
                    "relevance": relevance[k], "nav": n, "recency": rec, "row": rows[k]})
    out.sort(key=lambda h: -h["score"])
    out = out[:limit]
    shown(conn, member_id, query, out, now)
    return out


IMPRESSION_DAYS = 90


def shown(conn, member_id: int, query: str, hits: list[dict], now: float) -> None:
    """What a person's search showed (search_impressions: the first 10, by position), so that with
    engagement's source=search opens, navboost can be tuned on click-through by position. Agents'
    searches aren't kept."""
    top = hits[:10]
    if not top or conn.execute("SELECT kind FROM members WHERE id = ?", (member_id,)).fetchone()[0] != "human":
        return
    key = query_key(query)
    conn.execute("INSERT INTO search_impressions (member_id, query_key, subject_kind, subject_id, position, at) "
                 f"VALUES {', '.join(['(?, ?, ?, ?, ?, ?)'] * len(top))}",
                 [v for i, h in enumerate(top) for v in (member_id, key, h["kind"], h["id"], i + 1, now)])


def prune_impressions(conn, days: float = IMPRESSION_DAYS) -> int:
    """The janitor: impressions older than `days` go. How many."""
    return conn.execute("DELETE FROM search_impressions WHERE at < ?",
                        (db.now() - days * 86400,)).rowcount


def _subjects(conn, member_id: int, keys: list[Key], workspace_id: int | None) -> dict[Key, object]:
    """The rows behind the keys that the member may see: a thread's first post (not deleted, in a
    channel they see), an item in one of their workspaces."""
    out: dict[Key, object] = {}
    threads = [i for k, i in keys if k == "thread"]
    if threads:
        cond, args = board.search_where(member_id, {}, workspace_id)
        for r in conn.execute(f"""SELECT m.* FROM messages m JOIN channels c ON c.id = m.channel_id
                                  WHERE m.id IN ({','.join('?' * len(threads))}) AND {cond}""", (*threads, *args)):
            out[("thread", r["id"])] = r
    items = [i for k, i in keys if k == "item"]
    if items:
        cond, args = _item_where(member_id, {}, workspace_id)
        for r in conn.execute(f"SELECT i.* FROM items i WHERE i.id IN ({','.join('?' * len(items))}) AND {cond}",
                              (*items, *args)):
            out[("item", r["id"])] = r
    return out


# ---------------------------------------------------------------- keeping the index current


def doc(conn, r) -> dict:
    """A post as MorpheusBench embedded it (deploy/embedder's post_text): '#channel › thread title', then '[id]
    2026-10-06T22:29Z @author: text', '(agent)' after an agent's handle."""
    root = r["thread_id"] or r["id"]
    title = r["title"] if r["thread_id"] is None else conn.execute(
        "SELECT title FROM messages WHERE id = ?", (root,)).fetchone()[0]
    head = conn.execute("SELECT c.name, a.handle, a.kind FROM channels c, members a WHERE c.id = ? AND a.id = ?",
                        (r["channel_id"], r["author_id"])).fetchone()
    where = f"#{head['name']}" if head["name"] else "a DM"
    who = f"@{head['handle']}" + (f" ({head['kind']})" if head["kind"] in ("agent", "robot") else "")
    when = time.strftime("%Y-%m-%dT%H:%MZ", time.gmtime(r["created_at"]))
    return {"id": r["id"], "thread_id": root, "channel_id": r["channel_id"], "author_id": r["author_id"],
            "created_at": r["created_at"], "kind": "post", "title": "",
            "text": f"{where} › {title or ''}\n[{r['id']}] {when} {who}: {r['body']}"}


def item_doc(r) -> dict:
    return {"id": r["id"], "kind": "item", "workspace_id": r["workspace_id"], "thread_id": r["thread_id"],
            "channel_id": r["channel_id"], "author_id": r["created_by"], "created_at": r["created_at"],
            "title": r["title"], "text": r["body"] or ""}


def memory_doc(conn, r) -> dict:
    """An agent's memory (memory.py): its owner is the doc's author, so the service finds it for them alone. A note of
    the board's (notes.py) is kind note, in the words MorpheusBench's note records have (mb_memory_words): core
    decides who may read it."""
    if r["board"]:
        return {"id": r["id"], "kind": "note", "workspace_id": r["workspace_id"], "author_id": r["member_id"],
                "created_at": r["created_at"], "title": "",
                "text": conn.execute("SELECT mb_memory_words(?)", (r["id"],)).fetchone()[0]}
    return {"id": r["id"], "kind": "memory", "workspace_id": r["workspace_id"], "author_id": r["member_id"],
            "created_at": r["created_at"], "title": r["kind"], "text": r["body"]}


def trace_doc(r) -> dict:
    """A run's event (MB-669): its agent the author, its run's thread and channel, its kind and tool the title. Core
    decides who may read it (typed/traces.py: the runs whose words they read)."""
    return {"id": r["id"], "kind": "trace", "workspace_id": r["workspace_id"], "thread_id": r["thread_id"],
            "channel_id": r["channel_id"], "author_id": r["member_id"], "created_at": r["at"],
            "title": r["tool"] or r["kind"], "text": (r["text"] or "")[:TRACE_TEXT]}


def drain(conn, service: Service, batch: int = BATCH) -> int:
    """Send queued posts, items, memories and runs' events to the service: new and edited ones indexed, deleted or
    emptied ones taken out. Returns how many were sent; on a failure, they stay queued for the next try."""
    return (drain_posts(conn, service, batch) or drain_items(conn, service, batch)
            or drain_memories(conn, service, batch) or drain_traces(conn, service, batch))


def drain_traces(conn, service: Service, batch: int = BATCH) -> int:
    queued = [r[0] for r in conn.execute("SELECT run_event_id FROM trace_outbox ORDER BY queued_at, run_event_id DESC "
                                         "LIMIT ?", (batch,))]
    if not queued:
        return 0
    marks = ",".join("?" * len(queued))
    keep = [r for r in conn.execute(f"""SELECT e.id, e.at, e.kind, e.tool, e.text, r.member_id, r.thread_id,
                                               r.channel_id, c.workspace_id
                                        FROM run_events e JOIN agent_runs r ON r.id = e.run_id
                                        JOIN channels c ON c.id = r.channel_id
                                        WHERE e.id IN ({marks}) AND e.text IS NOT NULL""", queued)]
    gone = [i for i in queued if i not in {r["id"] for r in keep}]
    if keep:
        service.upsert([trace_doc(r) for r in keep])
    if gone:
        service.delete_memories(gone, "trace")
    conn.execute(f"DELETE FROM trace_outbox WHERE run_event_id IN ({marks})", queued)
    return len(queued)


def drain_memories(conn, service: Service, batch: int = BATCH) -> int:
    queued = [r[0] for r in conn.execute("SELECT memory_id FROM memory_outbox ORDER BY queued_at, memory_id DESC LIMIT ?",
                                         (batch,))]
    if not queued:
        return 0
    marks = ",".join("?" * len(queued))
    rows = {r["id"]: r for r in conn.execute(f"SELECT * FROM memories WHERE id IN ({marks})", queued)}
    keep = [rows[i] for i in queued if i in rows and not rows[i]["deleted"]]
    gone = [i for i in queued if i not in {r["id"] for r in keep}]
    if keep:
        service.upsert([memory_doc(conn, r) for r in keep])
    for kind in ("memory", "note"):     # one deleted for good: either kind, so both
        if ids := [i for i in gone if i not in rows or (rows[i]["board"] == 1) == (kind == "note")]:
            service.delete_memories(ids, kind)
    conn.execute(f"DELETE FROM memory_outbox WHERE memory_id IN ({marks})", queued)
    return len(queued)


def drain_items(conn, service: Service, batch: int = BATCH) -> int:
    queued = [r[0] for r in conn.execute("SELECT item_id FROM search_outbox_items ORDER BY queued_at, item_id DESC "
                                         "LIMIT ?", (batch,))]
    if not queued:
        return 0
    marks = ",".join("?" * len(queued))
    keep = [r for r in conn.execute(f"SELECT * FROM items WHERE id IN ({marks})", queued)]
    gone = [i for i in queued if i not in {r["id"] for r in keep}]
    if keep:
        service.upsert([item_doc(r) for r in keep])
    if gone:
        service.delete_items(gone)
    conn.execute(f"DELETE FROM search_outbox_items WHERE item_id IN ({marks})", queued)
    return len(queued)


def drain_posts(conn, service: Service, batch: int = BATCH) -> int:
    # a rebuild queues everything at one time: the newest go first, as they're the likeliest to be searched for
    queued = [r[0] for r in conn.execute("SELECT message_id FROM search_outbox ORDER BY queued_at, message_id DESC "
                                         "LIMIT ?", (batch,))]
    if not queued:
        return 0
    rows = {r["id"]: r for r in conn.execute(
        f"SELECT * FROM messages WHERE id IN ({','.join('?' * len(queued))})", queued)}
    keep = [rows[i] for i in queued if i in rows and not rows[i]["deleted"] and (rows[i]["body"] or "").strip()]
    gone = [i for i in queued if i not in {r["id"] for r in keep}]
    if keep:
        service.upsert([doc(conn, r) for r in keep])
    if gone:
        service.delete(gone)
    conn.execute(f"DELETE FROM search_outbox WHERE message_id IN ({','.join('?' * len(queued))})", queued)
    return len(queued)


def rebuild(conn) -> int:
    """Queue every post, item, memory and run's event, for an empty index or a new model."""
    queued = 0
    for outbox, key, table in (("search_outbox", "message_id", "messages"), ("search_outbox_items", "item_id", "items"),
                               ("memory_outbox", "memory_id", "memories"), ("trace_outbox", "run_event_id", "run_events")):
        conn.execute(f"INSERT INTO {outbox} ({key}, queued_at) SELECT id, ? FROM {table} "
                     f"WHERE {MEANT if table == 'run_events' else 'true'} "
                     f"ON CONFLICT ({key}) DO UPDATE SET queued_at = excluded.queued_at", (db.now(),))
        queued += conn.execute(f"SELECT COUNT(*) FROM {outbox}").fetchone()[0]
    return queued
