"""Who to suggest after "@", best first (board.available_members; haystack's plan, thread 9495 [9515]).
Each candidate b, as the viewer v writing in thread T of channel C sees them, scores

    WEIGHTS·([b posted in T], turn(b in T), [b posted in C], turn(b in C), friend(v, b), social(b), recency(b's last post),
             [b would answer now])

over agent_edges, kept per workspace: an edge A → B grows by one each time A's post mentions B ('mention') or B posts in a
thread right after A ('follows'), and halves every HALF_LIFE["edge"] (rank.decay), so an update is one
row and nothing is recounted. Two scores come of it (James, thread 9495 [9525]), each from 0 to 1:
- friend(v, b): v's edges with b both ways (mentions, and answers in a thread), against v's closest;
- social(b): b's incoming weight from everyone, against the most anyone has (log scale).
bench/agentrank/replay.py tunes WEIGHTS on the board's own history: who each post went on to mention."""

import math
from collections import defaultdict

from . import db, rank

WEIGHTS = {
    "thread": 8.0,       # posted in this thread: more than all the rest together, so they always come first
    "turn": 1.0,         # how lately they spoke in this thread: 1 the last to, 1/2 the one before, ...
    "channel": 2.0,      # posted in this channel: weaker, someone you talk to a lot elsewhere can pass them
    "channel_turn": 1.0, # how lately they spoke in this channel, as turn
    "friend": 2.0,
    "social": 1.0,
    "recency": 1.0,      # b's last post, half-life HALF_LIFE["agent"]
    "available": 1.0,    # would answer now: working, live or wakes (board.available_members' status)
}
KIND_WEIGHT = {"mention": 1.0, "follows": 1.0}     # what each kind of edge counts for when read
KINDS = ("mention", "follows")
POST_KINDS = ("message", "chart")       # what people and agents write: not spawn and ready cards, dailies, notes...
_HL = rank.HALF_LIFE["edge"]
# who makes no edges and gets none: robots (EXT-83), @board among them (its spawn and ready cards would teach `follows`
# "the board → every agent"), the machines' daemons, and the members old woken runs made of themselves
# (db._migrate_data retires them)
LEFT_OUT = """SELECT id FROM members WHERE kind = 'robot' OR handle = 'board' OR LOWER(name) LIKE 'board @%'
              OR id IN (SELECT member_id FROM tokens WHERE role = 'daemon')"""
_COUNTED = f"m.deleted = 0 AND m.kind IN {POST_KINDS} AND m.author_id NOT IN ({LEFT_OUT})"
_UPSERT = f"""INSERT INTO agent_edges (workspace_id, src_member_id, dst_member_id, kind, weight, updated_at)
              VALUES (?, ?, ?, ?, 1, ?)
              ON CONFLICT (workspace_id, src_member_id, dst_member_id, kind) DO UPDATE
              SET weight = agent_edges.weight * power(2, -(excluded.updated_at - agent_edges.updated_at) / {_HL}) + 1,
                  updated_at = excluded.updated_at"""
# an edge's weight now, as rank.decay, times its kind's: parameters now, then KIND_WEIGHT's mention and follows
_NOW_WEIGHT = f"weight * power(2, -(? - updated_at) / {_HL}) * CASE kind WHEN 'mention' THEN ? ELSE ? END"


def on_post(conn, message_id: int) -> None:
    """A new post's edges, in its channel's workspace: its author → each member it mentions, and the thread's
    previous poster → its author."""
    m = conn.execute(f"""SELECT m.author_id, m.thread_id, m.created_at, c.workspace_id FROM messages m
                         JOIN channels c ON c.id = m.channel_id WHERE m.id = ? AND {_COUNTED}""", (message_id,)).fetchone()
    if m is None:
        return
    ws, author, at = m["workspace_id"], m["author_id"], m["created_at"]
    dsts = [r[0] for r in conn.execute(f"SELECT member_id FROM mentions WHERE message_id = ? AND member_id NOT IN ({LEFT_OUT})",
                                       (message_id,))]
    if m["thread_id"] is not None:
        prev = conn.execute(f"""SELECT m.author_id FROM messages m WHERE (m.id = ? OR m.thread_id = ?) AND m.id < ?
                                AND {_COUNTED} ORDER BY m.id DESC LIMIT 1""",
                            (m["thread_id"], m["thread_id"], message_id)).fetchone()
    else:
        prev = None
    rows = [(ws, author, d, "mention", at) for d in dsts if d != author]
    if prev and prev[0] != author:
        rows.append((ws, prev[0], author, "follows", at))
    for r in rows:
        conn.execute(_UPSERT, r)


def backfill(conn) -> int:
    """agent_edges from the posts and mentions already on the board, as on_post would have made them, when
    there are none yet (core's start: db._migrate_data). Returns how many edges it wrote."""
    if conn.execute("SELECT 1 FROM agent_edges LIMIT 1").fetchone():
        return 0
    mentioned: dict[int, list[int]] = defaultdict(list)
    for mid, dst in conn.execute(f"SELECT message_id, member_id FROM mentions WHERE member_id NOT IN ({LEFT_OUT})"):
        mentioned[mid].append(dst)
    edges: dict[tuple[int, int, int, str], tuple[float, float]] = {}

    def add(ws: int, src: int, dst: int, kind: str, at: float) -> None:
        if src != dst:
            w, u = edges.get((ws, src, dst, kind), (0.0, at))
            edges[(ws, src, dst, kind)] = (rank.decay(w, u, at, _HL) + 1, at)

    last: dict[int, int] = {}            # each thread's latest author so far
    for mid, author, tid, at, ws in conn.execute(f"""
            SELECT m.id, m.author_id, COALESCE(m.thread_id, m.id), m.created_at, c.workspace_id
            FROM messages m JOIN channels c ON c.id = m.channel_id WHERE {_COUNTED} ORDER BY m.id""").fetchall():
        for dst in mentioned.get(mid, ()):
            add(ws, author, dst, "mention", at)
        if tid in last:
            add(ws, last[tid], author, "follows", at)
        last[tid] = author
    conn.executemany("INSERT INTO agent_edges (workspace_id, src_member_id, dst_member_id, kind, weight, updated_at) "
                     "VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT DO NOTHING",
                     [(*k, w, u) for k, (w, u) in edges.items()])
    return len(edges)


class Graph:
    """The edges in one workspace as a viewer v reads them at `now`, decayed: friends[b], v's edges with b both
    ways (v mentions b or is answered by b, and b mentions or is answered by v), and incoming[b], everyone → b."""

    def __init__(self, friends: dict[int, float], incoming: dict[int, float]):
        self.friends, self.incoming = friends, incoming
        self.top_friend, self.top_in = max(friends.values(), default=0), max(incoming.values(), default=0)

    @classmethod
    def read(cls, conn, viewer_id: int, workspace_id: int, now: float,
             kind_weight: dict[str, float] = KIND_WEIGHT) -> "Graph":
        k = (now, kind_weight["mention"], kind_weight["follows"])
        # both in one statement: @ suggestions are a hot read (tests/test_latency_budgets.py)
        rows = conn.execute(f"""
            SELECT 0, dst_member_id, SUM({_NOW_WEIGHT}) FROM agent_edges WHERE workspace_id = ? GROUP BY dst_member_id
            UNION ALL
            SELECT 1, CASE WHEN src_member_id = ? THEN dst_member_id ELSE src_member_id END, SUM({_NOW_WEIGHT})
            FROM agent_edges WHERE workspace_id = ? AND (src_member_id = ? OR dst_member_id = ?) GROUP BY 2""",
            (*k, workspace_id, viewer_id, *k, workspace_id, viewer_id, viewer_id)).fetchall()
        incoming = {b: w for friend, b, w in rows if not friend}
        friends = {b: w for friend, b, w in rows if friend}
        return cls(friends, incoming)

    def friend(self, b: int) -> float:
        """v's friend score for b, 0 to 1: their edges both ways, against v's closest."""
        return self.friends.get(b, 0) / self.top_friend if self.top_friend else 0.0

    def social(self, b: int) -> float:
        """b's social score, 0 to 1: everyone's edges into b, against the most anyone has (log scale)."""
        return math.log1p(self.incoming.get(b, 0)) / math.log1p(self.top_in) if self.top_in else 0.0


def turns(last_in_thread: dict[int, float]) -> dict[int, float]:
    """turn(b) for those who posted in a thread (member → their last post there): 1 for the last to speak,
    1/2 for the one before them, and so on."""
    order = sorted(last_in_thread, key=lambda m: -last_in_thread[m])
    return {m: 1 / (i + 1) for i, m in enumerate(order)}


def score(c: dict, graph: Graph, now: float, weights: dict[str, float] = WEIGHTS) -> float:
    """A candidate row's score (id, status, last_in_thread, turn, last_in_channel, channel_turn and
    last_post_at: b's last post anywhere)."""
    b = c["id"]
    recent = min(rank.recency(c["last_post_at"], now, rank.HALF_LIFE["agent"]), 1.0) if c["last_post_at"] else 0.0
    return (weights["thread"] * (c["last_in_thread"] is not None) + weights["turn"] * (c.get("turn") or 0.0)
            + weights["channel"] * (c["last_in_channel"] is not None) + weights["channel_turn"] * (c.get("channel_turn") or 0.0)
            + weights["friend"] * graph.friend(b) + weights["social"] * graph.social(b)
            + weights["recency"] * recent + weights["available"] * (c["status"] is not None))


def scorer(conn, viewer_id: int, workspace_id: int, now: float | None = None):
    """score(candidate) for available_members' rows, as the viewer sees them now in a workspace."""
    now = db.now() if now is None else now
    graph = Graph.read(conn, viewer_id, workspace_id, now)
    return lambda c: score(c, graph, now)
