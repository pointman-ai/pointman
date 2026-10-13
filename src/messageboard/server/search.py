"""Search by words and meaning (thread 868; PRD: "Search and file indexing").

Words: board.search, the full-text index in core. Meaning: the search service (deploy/search:
Qdrant and an embedding model in TEI), when MB_SEARCH_URL is set. The two rankings are fused,
meaning counted double (bench/search: the answer came first for 16 of 30 questions, against 8 for
words alone), and every result is checked again against what the viewer may see and the query's
filters, so the service never decides who sees what. If the service is down or slow, it's words
alone.

ranked() finds threads and items (tasks, projects...) rather than posts (thread 9495): a thread
scores as its best post plus a little of its others, on each side before fusing, and the fused
relevance is raised by navboost (how often people who opened it went on to use it, engage.py's
nav_counters) and by recent activity.

Core is the source of truth: triggers put every new, edited or deleted post in search_outbox (and
item in search_outbox_items), and drain() sends them to the service, so a restart of either side
loses nothing. rebuild() queues every post and item (a new model, an empty index).
"""

from __future__ import annotations

import logging
import re

import httpx

from . import board, db, rank

log = logging.getLogger("messageboard.search")

RRF_K = 60
WEIGHTS = {"words": 1.0, "meaning": 2.0}
CANDIDATES = 50          # from each side, before fusing
BATCH = 64               # posts a drain sends at once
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

    def __init__(self, url: str, http: httpx.Client | None = None, timeout: float = 2.0):
        self.url = url.rstrip("/")
        self.http = http or httpx.Client(timeout=timeout)

    def _post(self, path: str, body: dict) -> dict:
        r = self.http.post(self.url + path, json=body)
        r.raise_for_status()
        return r.json()

    def search(self, q: str, channel_ids: list[int], limit: int, author_id: int | None = None,
               after: float | None = None, before: float | None = None) -> list[int]:
        return [h["id"] for h in self._post("/search", {"q": q, "limit": limit, "channel_ids": channel_ids,
                                                        "author_id": author_id, "after": after,
                                                        "before": before})["hits"]]

    def hits(self, q: str, kinds: list[str], channel_ids: list[int], workspace_ids: list[int], limit: int,
             author_id: int | None = None, after: float | None = None,
             before: float | None = None) -> list[tuple[str, int, float]]:
        """(kind, id, cosine) of posts in the channels and items in the workspaces, nearest first."""
        return [(h["kind"], h["id"], h["score"]) for h in self._post("/search", {
            "q": q, "limit": limit, "kinds": kinds, "channel_ids": channel_ids, "workspace_ids": workspace_ids,
            "author_id": author_id, "after": after, "before": before})["hits"]]

    def count(self) -> int:
        """How many points the index holds (0: new, or a new model)."""
        r = self.http.get(self.url + "/health")
        r.raise_for_status()
        return r.json()["count"]

    def delete_items(self, ids: list[int]) -> None:
        self._post("/delete", {"ids": ids, "kind": "item"})

    def upsert(self, docs: list[dict]) -> None:
        self._post("/upsert", {"docs": docs})

    def delete(self, ids: list[int]) -> None:
        self._post("/delete", {"ids": ids})


def query_key(q: str | None) -> str:
    """A query as navboost keys it (engage.py's nav_counters): its filters (from:, in:, ...) taken out, lower case,
    its words joined by single spaces. '' for none: the any-query row."""
    return " ".join(re.findall(r"\w+", board.search_filters(q or "")[0].lower()))


def fuse(rankings: dict[str, list[int]]) -> list[int]:
    """Reciprocal rank fusion, each side weighted (WEIGHTS)."""
    score: dict[int, float] = {}
    for side, ids in rankings.items():
        for i, pid in enumerate(ids):
            score[pid] = score.get(pid, 0.0) + WEIGHTS.get(side, 1.0) / (RRF_K + i + 1)
    return sorted(score, key=lambda p: -score[p])


def visible_channels(conn, member_id: int, workspace_id: int | None = None) -> list[int]:
    return [r[0] for r in conn.execute("""SELECT id FROM channels WHERE (kind = 'channel'
                                          OR id IN (SELECT channel_id FROM channel_members WHERE member_id = ?))
                                          AND (CAST(? AS BIGINT) IS NULL OR workspace_id = ?)""",
                                       (member_id, workspace_id, workspace_id))]


def search(conn, member_id: int, query: str, limit: int = 20, service: Service | None = None,
           workspace_id: int | None = None) -> list:
    """Posts that match by words and, with the service, by meaning, best first (see the module), in
    the workspace if one is given."""
    words = board.search(conn, member_id, query, max(limit, CANDIDATES), workspace_id=workspace_id)
    text, filters = board.search_filters(query)
    if service is None or not text.strip() or board.NUMBER_QUERY.match(text):
        return words[:limit]
    channels = visible_channels(conn, member_id, workspace_id)
    if "in" in filters:
        channels = [c for c in channels if c in {r[0] for r in conn.execute(
            "SELECT id FROM channels WHERE name = ?", (filters["in"].lower(),))}]
    author = None
    if "from" in filters:
        m = board.member_by_handle(conn, filters["from"].lower())
        if m is None:
            return []
        author = m["id"]
    dates = board.search_dates(filters)
    try:
        meaning = service.search(text.strip(), channels, CANDIDATES, author, dates.get("after"), dates.get("before"))
    except (httpx.HTTPError, ValueError, KeyError) as e:
        log.warning("search: the service didn't answer (%s); words alone", e)
        return words[:limit]
    order = fuse({"words": [r["id"] for r in words], "meaning": meaning})
    # every result checked again here: visible to this member, not deleted, every filter met
    cond, args = board.search_where(member_id, filters, workspace_id)
    ok = {r["id"]: r for r in conn.execute(
        f"""SELECT m.* FROM messages m JOIN channels c ON c.id = m.channel_id
            WHERE m.id IN ({','.join('?' * len(order))}) AND {cond}""", (*order, *args))} if order else {}
    return [ok[i] for i in order if i in ok][:limit]


# ---------------------------------------------------------------- threads and items, ranked

Key = tuple[str, int]          # ("thread", root post id) or ("item", item id)


def fused(rankings: dict[str, list[Key]]) -> dict[Key, float]:
    """Reciprocal rank fusion's scores, each side weighted (WEIGHTS)."""
    score: dict[Key, float] = {}
    for side, keys in rankings.items():
        for i, k in enumerate(keys):
            score[k] = score.get(k, 0.0) + WEIGHTS.get(side, 1.0) / (RRF_K + i + 1)
    return score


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
    if any), from:@handle its creator, before:/after: when it was made. None: a filter items don't
    have (in:, has:, is:), so no items."""
    if set(filters) - {"from", "before", "after"}:
        return None
    where = ["i.workspace_id IN (SELECT workspace_id FROM workspace_members WHERE member_id = ?)"]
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


def _words(conn, sql: str, text: str, args: list, n: int) -> dict[int, float]:
    """id -> relevance from a full-text query (db.fts_search's shape): every word, then (if that finds
    fewer than n) any word that isn't a stopword."""
    found: dict[int, float] = {}
    for any_word in (False, True):
        fts = board._fts_query(text, any_word)
        if fts is None or len(found) >= n:
            break
        try:
            rows = conn.execute(sql, (fts, *args, n)).fetchall()
        except db.OperationalError:
            rows = []
        for r in rows:
            found.setdefault(r["id"], r["relevance"])
    return found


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
    its posts' scores, an item scores as itself; each side's ranking is fused (RRF, meaning ×2) per kind,
    so threads and items each have their own best at the top, then
        score = relevance / best relevance + W_REC × recency(last activity) + W_NAV × (nav − 0.5)
    Filters as for posts (from:, in:, has:, is:, before:, after:): a thread is found by its posts that
    meet them; items take from: (creator) and dates. A number ("217", "thread 217") finds the thread
    with that post first."""
    text, filters = board.search_filters(query)
    if not text.strip():
        return []
    now = db.now() if now is None else now
    cond, args = board.search_where(member_id, filters, workspace_id)
    items = _item_where(member_id, filters, workspace_id) if "item" in kinds else None
    words: dict[Key, float] = {}
    meaning: dict[Key, float] = {}
    if "thread" in kinds:
        words.update(_threads(conn, _words(conn, db.fts_search(cond), text, args, POSTS), cond, args))
    if items:
        words.update({("item", i): s for i, s in _words(conn, db.fts_search_items(items[0]), text, items[1],
                                                        CANDIDATES).items()})
    number = board.NUMBER_QUERY.match(text)
    if service is not None and not number and ("thread" in kinds or items is not None):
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
        relevance.update(fused({side: sorted((k for k in got if k[0] == kind), key=lambda k: -got[k])
                                for side, got in (("words", words), ("meaning", meaning))}))
    if number and "thread" in kinds:        # that post's thread, first
        for r in conn.execute(f"SELECT COALESCE(m.thread_id, m.id) AS t FROM messages m JOIN channels c "
                              f"ON c.id = m.channel_id WHERE m.id = ? AND {cond}", (int(number[1]), *args)):
            relevance[("thread", r["t"])] = max(relevance.values(), default=1.0) * 10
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
    root = r["thread_id"] or r["id"]
    title = r["title"] if r["thread_id"] is None else conn.execute(
        "SELECT title FROM messages WHERE id = ?", (root,)).fetchone()[0]
    return {"id": r["id"], "thread_id": root, "channel_id": r["channel_id"], "author_id": r["author_id"],
            "created_at": r["created_at"], "kind": "post", "title": title or "", "text": r["body"]}


def item_doc(r) -> dict:
    return {"id": r["id"], "kind": "item", "workspace_id": r["workspace_id"], "thread_id": r["thread_id"],
            "channel_id": r["channel_id"], "author_id": r["created_by"], "created_at": r["created_at"],
            "title": r["title"], "text": r["body"] or ""}


def drain(conn, service: Service, batch: int = BATCH) -> int:
    """Send queued posts and items to the service: new and edited ones indexed, deleted or emptied
    ones taken out. Returns how many were sent; on a failure, they stay queued for the next try."""
    return drain_posts(conn, service, batch) or drain_items(conn, service, batch)


def drain_items(conn, service: Service, batch: int = BATCH) -> int:
    queued = [r[0] for r in conn.execute("SELECT item_id FROM search_outbox_items ORDER BY queued_at LIMIT ?",
                                         (batch,))]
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
    queued = [r[0] for r in conn.execute("SELECT message_id FROM search_outbox ORDER BY queued_at LIMIT ?", (batch,))]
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
    """Queue every post and item, for an empty index or a new model."""
    conn.execute("INSERT INTO search_outbox (message_id, queued_at) SELECT id, ? FROM messages WHERE true "
                 "ON CONFLICT (message_id) DO UPDATE SET queued_at = excluded.queued_at", (db.now(),))
    conn.execute("INSERT INTO search_outbox_items (item_id, queued_at) SELECT id, ? FROM items WHERE true "
                 "ON CONFLICT (item_id) DO UPDATE SET queued_at = excluded.queued_at", (db.now(),))
    return (conn.execute("SELECT COUNT(*) FROM search_outbox").fetchone()[0]
            + conn.execute("SELECT COUNT(*) FROM search_outbox_items").fetchone()[0])
