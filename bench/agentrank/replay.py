"""How well @ suggestions predict who a post mentions (agentrank.py; James, thread 9495 [9528]).

Replays the board's posts in order. At each post that @mentions someone, it ranks everyone seen so far
(less the author) as the author would see them at that moment in that thread, using only what came
before, and records where each mentioned member came. Then the post's own edges go in, as on_post
makes them. Reports MRR and hits@1/3/5 for the old tiers and for the score, and with --grid the best
WEIGHTS found.

    python bench/agentrank/replay.py posts.json [--grid]
    python bench/agentrank/replay.py --snapshot <board data folder> posts.json   # writes posts.json first

posts.json: [{"id", "thread", "channel", "author", "at" (unix seconds or ISO), "mentions": [handles]}],
board content: keep it out of git. "Would answer now" isn't in the history: a member counts as
available within LIVE seconds of their last post.
"""
import datetime as dt
import itertools
import json
import sys
from collections import defaultdict

from messageboard.server import agentrank, rank

LIVE = 600
HL = rank.HALF_LIFE["edge"]


def load(path: str) -> list[dict]:
    posts = json.load(open(path))
    for p in posts:
        if isinstance(p["at"], str):
            p["at"] = dt.datetime.fromisoformat(p["at"]).replace(
                tzinfo=dt.timezone(dt.timedelta(hours=8))).timestamp() if "+" not in p["at"] else \
                dt.datetime.fromisoformat(p["at"]).timestamp()
        p.setdefault("channel", 0)
    return sorted(posts, key=lambda p: p["id"])


def snapshot(folder: str, out: str) -> None:
    """posts.json from a board's database (every channel post, no DMs)."""
    from pathlib import Path

    from messageboard.server import db
    conn = db.connect(Path(folder) / "board.db")
    mentions = defaultdict(list)
    for mid, h in conn.execute("SELECT x.message_id, m.handle FROM mentions x JOIN members m ON m.id = x.member_id"):
        mentions[mid].append(h)
    rows = conn.execute("""SELECT m.id, COALESCE(m.thread_id, m.id), m.channel_id, a.handle, m.created_at
                           FROM messages m JOIN members a ON a.id = m.author_id JOIN channels c ON c.id = m.channel_id
                           WHERE m.deleted = 0 AND c.kind = 'channel' ORDER BY m.id""").fetchall()
    json.dump([{"id": i, "thread": t, "channel": c, "author": a, "at": at, "mentions": mentions.get(i, [])}
               for i, t, c, a, at in rows], open(out, "w"))


class State:
    """What the board knew before a post: edges, who posted where, and when each last posted."""

    def __init__(self):
        self.edges: dict[tuple[str, str, str], tuple[float, float]] = {}
        self.in_thread, self.in_channel = defaultdict(set), defaultdict(set)
        self.last_post: dict[str, float] = {}
        self.last_author: dict[int, str] = {}
        self.thread_at: dict[tuple[int, str], float] = {}
        self.channel_at: dict[tuple[int, str], float] = {}
        self.seen: set[str] = set()

    def bump(self, src, dst, kind, at):
        if src != dst:
            w, u = self.edges.get((src, dst, kind), (0.0, at))
            self.edges[(src, dst, kind)] = (rank.decay(w, u, at, HL) + 1, at)

    def add(self, p):
        for m in p["mentions"]:
            self.bump(p["author"], m, "mention", p["at"])
            self.seen.add(m)
        if p["thread"] in self.last_author:
            self.bump(self.last_author[p["thread"]], p["author"], "follows", p["at"])
        self.last_author[p["thread"]] = p["author"]
        self.in_thread[p["thread"]].add(p["author"])
        self.in_channel[p["channel"]].add(p["author"])
        self.thread_at[(p["thread"], p["author"])] = self.channel_at[(p["channel"], p["author"])] = p["at"]
        self.last_post[p["author"]] = p["at"]
        self.seen.add(p["author"])

    def graph(self, viewer, now, kind_weight):
        own, incoming = defaultdict(float), defaultdict(float)
        for (s, d, k), (w, u) in self.edges.items():
            w = rank.decay(w, u, now, HL) * kind_weight[k]
            incoming[d] += w
            if s == viewer:
                own[d] += w
        return agentrank.Graph(own, incoming)

    def rows(self, p):
        now = p["at"]
        posters = {m: self.thread_at[(p["thread"], m)] for m in self.in_thread[p["thread"]]}
        turn = agentrank.turns(posters)
        for b in sorted(self.seen - {p["author"]}):
            last = self.last_post.get(b)
            yield {"id": b, "handle": b, "last_post_at": last,
                   "status": "live" if last and now - last < LIVE else None,
                   "last_in_thread": self.thread_at.get((p["thread"], b)), "turn": turn.get(b),
                   "last_in_channel": self.channel_at.get((p["channel"], b))}


def tiers(c):
    """The old order (board.available_members before agentrank): this thread, this channel, the most recent first,
    then who's available, then the most recently active."""
    return (c["last_in_thread"] is None, -(c["last_in_thread"] or 0), c["last_in_channel"] is None,
            -(c["last_in_channel"] or 0), c["status"] is None, -(c["last_post_at"] or 0))


def cases(posts):
    """(rows the author would see, who they mentioned) at each post that mentions someone already seen."""
    state = State()
    for p in posts:
        targets = [m for m in set(p["mentions"]) if m != p["author"] and m in state.seen]
        if targets:
            yield p, state, list(state.rows(p)), targets
        state.add(p)


def evaluate(posts, rankers):
    """{name: [rank of each mentioned member, 1 = first]} for each ranker(p, state, rows) → ordered handles."""
    out = {n: [] for n in rankers}
    for p, state, rows, targets in cases(posts):
        for name, ranker in rankers.items():
            order = ranker(p, state, rows)
            out[name] += [order.index(t) + 1 for t in targets]
    return out


def metrics(ranks):
    n = len(ranks) or 1
    return {"n": len(ranks), "mrr": round(sum(1 / r for r in ranks) / n, 3),
            **{f"hit@{k}": round(sum(r <= k for r in ranks) / n, 3) for k in (1, 3, 5)}}


def scored(weights=agentrank.WEIGHTS, kind_weight=agentrank.KIND_WEIGHT):
    def ranker(p, state, rows):
        g = state.graph(p["author"], p["at"], kind_weight)
        return [c["handle"] for c in sorted(rows, key=lambda c: (-agentrank.score(c, g, p["at"], weights),
                                                                 -(c["last_post_at"] or 0)))]
    return ranker


def main():
    args = sys.argv[1:]
    if args[0] == "--snapshot":
        snapshot(args[1], args[2])
        args = args[2:]
    posts = load(args[0])
    rankers = {"tiers (before)": lambda p, s, rows: [c["handle"] for c in sorted(rows, key=tiers)],
               "score (after)": scored()}
    for name, ranks in evaluate(posts, rankers).items():
        print(f"{name:16} {metrics(ranks)}")
    if "--grid" in args:
        grid_search(posts)


FEATURES = ("thread", "turn", "channel", "friend", "social", "recency", "available")


def features(posts, kind_weight):
    """Each case's rows as feature vectors (agentrank.score's terms, unweighted), with its targets' indexes."""
    out = []
    for p, state, rows, targets in cases(posts):
        g = state.graph(p["author"], p["at"], kind_weight)
        one = {f: 0.0 for f in FEATURES}
        vecs = [[agentrank.score(c, g, p["at"], {**one, f: 1.0}) for f in FEATURES] for c in rows]
        ties = [-(c["last_post_at"] or 0) for c in rows]
        handles = [c["handle"] for c in rows]
        out.append((vecs, ties, [handles.index(t) for t in targets]))
    return out


def grid_search(posts):
    import numpy as np

    grid = {"thread": [2, 4, 8], "turn": [0, 1, 2, 4], "channel": [0, 0.5, 1, 2], "friend": [0, 1, 2, 4], "social": [0, 0.5, 1, 2],
            "recency": [0, 0.5, 1, 2, 4], "available": [0, 0.5, 1, 2]}
    W = np.array(list(itertools.product(*grid.values())), dtype=float)       # (configs, features)
    results = []
    for follows in (0.0, 0.25, 0.5, 1.0, 2.0):
        rr = np.zeros(len(W))
        hits1 = np.zeros(len(W))
        n = 0
        for vecs, ties, targets in features(posts, {"mention": 1.0, "follows": follows}):
            S = W @ np.array(vecs).T                                           # (configs, rows)
            tie = np.array(ties)
            for t in targets:
                # rank: rows scoring higher, or the same with a more recent post, plus one
                better = (S > S[:, [t]] + 1e-9) | ((np.abs(S - S[:, [t]]) <= 1e-9) & (tie < tie[t]))
                r = better.sum(axis=1) + 1
                rr += 1 / r
                hits1 += r == 1
                n += 1
        for i in range(len(W)):
            results.append((rr[i] / n, hits1[i] / n, dict(zip(FEATURES, W[i])), follows))
    results.sort(key=lambda r: -r[0])
    print(f"{len(results)} settings tried; best by MRR:")
    for mrr, h1, w, f in results[:8]:
        print(f"  mrr {mrr:.3f} hit@1 {h1:.3f}  {({k: float(v) for k, v in w.items()})}  follows {f}")

if __name__ == "__main__":
    main()
