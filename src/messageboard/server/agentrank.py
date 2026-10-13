"""Who to suggest after "@", best first (board.available_members; haystack's plan, thread 9495 [9515]).
Each candidate b, as the viewer v writing in thread T of channel C sees them, scores

    WEIGHTS·([b posted in T], turn(b in T), [b posted in C], friend(v, b), social(b), recency(b's last post),
             [b would answer now])

over agent_edges: an edge A → B grows by one each time A's post mentions B ('mention') or B posts in a
thread right after A ('follows'), and halves every HALF_LIFE["edge"] (rank.decay), so an update is one
row and nothing is recounted. Two scores come of it (James, thread 9495 [9525]), each from 0 to 1:
- friend(v, b): how much v mentions and is answered by b, blended with everyone's (v's own edges count
  for more the more of them there are), each as a share of its largest;
- social(b): b's incoming weight from everyone, against the most anyone has (log scale).
bench/agentrank/replay.py tunes WEIGHTS on the board's own history: who each post went on to mention."""

import math
from collections import defaultdict

from . import db, rank

WEIGHTS = {
    "thread": 8.0,       # posted in this thread: more than all the rest together, so they always come first
    "turn": 1.0,         # how lately they spoke in this thread: 1 the last to, 1/2 the one before, ...
    "channel": 2.0,      # posted in this channel: weaker, someone you talk to a lot elsewhere can pass them
    "friend": 2.0,
    "social": 1.0,
    "recency": 1.0,      # b's last post, half-life HALF_LIFE["agent"]
    "available": 1.0,    # would answer now: working, live or wakes (board.available_members' status)
}
KIND_WEIGHT = {"mention": 1.0, "follows": 1.0}     # what each kind of edge counts for when read
OWN_PRIOR = 5.0          # v's own edge weight at which v's edges and everyone's count the same
KINDS = ("mention", "follows")
_HL = rank.HALF_LIFE["edge"]
_UPSERT = f"""INSERT INTO agent_edges (src_member_id, dst_member_id, kind, weight, updated_at) VALUES (?, ?, ?, 1, ?)
              ON CONFLICT (src_member_id, dst_member_id, kind) DO UPDATE
              SET weight = agent_edges.weight * power(2, -(excluded.updated_at - agent_edges.updated_at) / {_HL}) + 1,
                  updated_at = excluded.updated_at"""


def bump(conn, src: int, dst: int, kind: str, at: float) -> None:
    """An edge src → dst grows by one at `at`: weight = decay(weight, updated_at, at, HALF_LIFE["edge"]) + 1."""
    if src != dst:
        conn.execute(_UPSERT, (src, dst, kind, at))


def on_post(conn, message_id: int) -> None:
    """A new post's edges: its author → each member it mentions, and the thread's previous poster → its author."""
    m = conn.execute("SELECT author_id, thread_id, created_at FROM messages WHERE id = ?", (message_id,)).fetchone()
    for (dst,) in conn.execute("SELECT member_id FROM mentions WHERE message_id = ?", (message_id,)).fetchall():
        bump(conn, m["author_id"], dst, "mention", m["created_at"])
    if m["thread_id"] is not None:
        prev = conn.execute("""SELECT author_id FROM messages WHERE (id = ? OR thread_id = ?) AND id < ? AND deleted = 0
                               ORDER BY id DESC LIMIT 1""", (m["thread_id"], m["thread_id"], message_id)).fetchone()
        if prev:
            bump(conn, prev["author_id"], m["author_id"], "follows", m["created_at"])


def backfill(conn) -> int:
    """agent_edges from the posts and mentions already on the board, as on_post would have made them, when
    there are none yet (core's start: db._migrate_data). Returns how many edges it wrote."""
    if conn.execute("SELECT 1 FROM agent_edges LIMIT 1").fetchone():
        return 0
    mentioned: dict[int, list[int]] = defaultdict(list)
    for mid, dst in conn.execute("SELECT message_id, member_id FROM mentions").fetchall():
        mentioned[mid].append(dst)
    edges: dict[tuple[int, int, str], tuple[float, float]] = {}

    def add(src: int, dst: int, kind: str, at: float) -> None:
        if src != dst:
            w, u = edges.get((src, dst, kind), (0.0, at))
            edges[(src, dst, kind)] = (rank.decay(w, u, at, _HL) + 1, at)

    last: dict[int, int] = {}            # each thread's latest author so far
    for mid, author, tid, at in conn.execute("""SELECT id, author_id, COALESCE(thread_id, id), created_at FROM messages
                                                WHERE deleted = 0 ORDER BY id""").fetchall():
        for dst in mentioned.get(mid, ()):
            add(author, dst, "mention", at)
        if tid in last:
            add(last[tid], author, "follows", at)
        last[tid] = author
    conn.executemany("INSERT INTO agent_edges (src_member_id, dst_member_id, kind, weight, updated_at) "
                     "VALUES (?, ?, ?, ?, ?) ON CONFLICT DO NOTHING",
                     [(s, d, k, w, u) for (s, d, k), (w, u) in edges.items()])
    return len(edges)


class Graph:
    """The edges as one viewer reads them at `now`: own[b] (v → b) and incoming[b] (everyone → b), decayed."""

    def __init__(self, own: dict[int, float], incoming: dict[int, float]):
        self.own, self.incoming = own, incoming
        self.own_total = sum(own.values())
        self.top_own, self.top_in = max(own.values(), default=0), max(incoming.values(), default=0)

    @classmethod
    def read(cls, conn, viewer_id: int, now: float, kind_weight: dict[str, float] = KIND_WEIGHT) -> "Graph":
        own, incoming = defaultdict(float), defaultdict(float)
        for src, dst, kind, w, u in conn.execute(
                "SELECT src_member_id, dst_member_id, kind, weight, updated_at FROM agent_edges").fetchall():
            w = rank.decay(w, u, now, _HL) * kind_weight.get(kind, 0.0)
            incoming[dst] += w
            if src == viewer_id:
                own[dst] += w
        return cls(own, incoming)

    def friend(self, b: int, prior: float = OWN_PRIOR) -> float:
        lam = self.own_total / (self.own_total + prior)
        mine = self.own.get(b, 0) / self.top_own if self.top_own else 0.0
        everyone = self.incoming.get(b, 0) / self.top_in if self.top_in else 0.0
        return lam * mine + (1 - lam) * everyone

    def social(self, b: int) -> float:
        return math.log1p(self.incoming.get(b, 0)) / math.log1p(self.top_in) if self.top_in else 0.0


def turns(last_in_thread: dict[int, float]) -> dict[int, float]:
    """turn(b) for those who posted in a thread (member → their last post there): 1 for the last to speak,
    1/2 for the one before them, and so on."""
    order = sorted(last_in_thread, key=lambda m: -last_in_thread[m])
    return {m: 1 / (i + 1) for i, m in enumerate(order)}


def score(c: dict, graph: Graph, now: float, weights: dict[str, float] = WEIGHTS) -> float:
    """A candidate row's score (id, status, last_in_thread, turn, last_in_channel and last_post_at: b's last
    post anywhere)."""
    b = c["id"]
    recent = min(rank.recency(c["last_post_at"], now, rank.HALF_LIFE["agent"]), 1.0) if c["last_post_at"] else 0.0
    return (weights["thread"] * (c["last_in_thread"] is not None) + weights["turn"] * (c.get("turn") or 0.0)
            + weights["channel"] * (c["last_in_channel"] is not None)
            + weights["friend"] * graph.friend(b) + weights["social"] * graph.social(b)
            + weights["recency"] * recent + weights["available"] * (c["status"] is not None))


def scorer(conn, viewer_id: int, now: float | None = None):
    """score(candidate) for available_members' rows, as the viewer sees them now."""
    now = db.now() if now is None else now
    graph = Graph.read(conn, viewer_id, now)
    return lambda c: score(c, graph, now)
