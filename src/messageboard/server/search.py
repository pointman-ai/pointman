"""Search by words and meaning (thread 868; PRD: "Search and file indexing").

Words: board.search, the full-text index in core. Meaning: the search service (deploy/search:
Qdrant and an embedding model in TEI), when MB_SEARCH_URL is set. The two rankings are fused,
meaning counted double (bench/search: the answer came first for 16 of 30 questions, against 8 for
words alone), and every result is checked again against what the viewer may see and the query's
filters, so the service never decides who sees what. If the service is down or slow, it's words
alone.

Core is the source of truth: triggers put every new, edited or deleted post in search_outbox, and
drain() sends them to the service, so a restart of either side loses nothing. rebuild() queues
every post (a new model, an empty index).
"""

from __future__ import annotations

import logging
import re

import httpx

from . import board, db

log = logging.getLogger("messageboard.search")

RRF_K = 60
WEIGHTS = {"words": 1.0, "meaning": 2.0}
CANDIDATES = 50          # from each side, before fusing
BATCH = 64               # posts a drain sends at once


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


# ---------------------------------------------------------------- keeping the index current


def doc(conn, r) -> dict:
    root = r["thread_id"] or r["id"]
    title = r["title"] if r["thread_id"] is None else conn.execute(
        "SELECT title FROM messages WHERE id = ?", (root,)).fetchone()[0]
    return {"id": r["id"], "thread_id": root, "channel_id": r["channel_id"], "author_id": r["author_id"],
            "created_at": r["created_at"], "kind": "post", "title": title or "", "text": r["body"]}


def drain(conn, service: Service, batch: int = BATCH) -> int:
    """Send queued posts to the service: new and edited ones indexed, deleted or emptied ones taken
    out. Returns how many were sent; on a failure, they stay queued for the next try."""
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
    """Queue every post, for an empty index or a new model."""
    conn.execute("INSERT INTO search_outbox (message_id, queued_at) SELECT id, ? FROM messages WHERE true "
                 "ON CONFLICT (message_id) DO UPDATE SET queued_at = excluded.queued_at", (db.now(),))
    return conn.execute("SELECT COUNT(*) FROM search_outbox").fetchone()[0]
