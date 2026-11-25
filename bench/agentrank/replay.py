"""How well @ suggestions predict who a post mentions (agentrank.py; James, thread 9495 [9528]).

Replays the board's posts in order. At each post that @mentions someone, it ranks everyone seen so far
(less the author) as the author would see them at that moment in that conversation (the post's thread,
else its channel, as board.available_members has it), using only what came before, and records where
each mentioned member came. Then the post's own edges go in, as on_post makes them. Reports MRR and
hits@1/3/5 for the old tiers and for the score, and with --grid the best WEIGHTS found.

    python bench/agentrank/replay.py posts.json [--grid]
    python bench/agentrank/replay.py --snapshot <board data folder> posts.json   # writes posts.json first
    python bench/agentrank/replay.py --csv <folder of messages.csv, members.csv> posts.json   # the same, from
        the CSV snapshot bench/search uses (mentions read from each post's text, as board.post finds them)

posts.json: [{"id", "in_thread" (its thread's first post, or null), "channel", "author", "at" (unix seconds or
ISO), "mentions": [handles]}],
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
LEFT_OUT = {"board", "mac"}      # agentrank.LEFT_OUT as the CSVs can tell it: @board and the Mac's daemon (no tokens)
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
    rows = conn.execute("""SELECT m.id, m.in_thread, m.channel_id, a.handle, m.created_at
                           FROM messages m JOIN members a ON a.id = m.author_id JOIN channels c ON c.id = m.channel_id
                           WHERE m.deleted = 0 AND c.kind = 'channel' ORDER BY m.id""").fetchall()
    json.dump([{"id": i, "in_thread": t, "channel": c, "author": a, "at": at, "mentions": mentions.get(i, [])}
               for i, t, c, a, at in rows], open(out, "w"))


def from_csv(folder: str, out: str) -> None:
    import csv
    from pathlib import Path

    from messageboard.server import board
    csv.field_size_limit(10**8)
    rows = list(csv.DictReader(open(Path(folder) / "members.csv")))
    handles, names = {r["id"]: r["handle"] for r in rows}, {r["id"]: r["name"] for r in rows}
    known = set(handles.values()) - LEFT_OUT
    posts = []
    for r in csv.DictReader(open(Path(folder) / "messages.csv")):
        if r["deleted"] not in ("0", "f", "false", ""):
            continue
        author = handles.get(r["author_id"])
        if r["kind"] not in agentrank.POST_KINDS or author in LEFT_OUT or (names[r["author_id"]] or "").lower().startswith("board @"):
            continue
        posts.append({"id": int(r["id"]), "in_thread": int(r["in_thread"]) if r["in_thread"] else None,
                      "channel": int(r["channel_id"]),
                      "author": author, "at": float(r["created_at"]),
                      "mentions": sorted(h for h in board.mentioned_handles(r["body"]) if h in known and h != author)})
    json.dump(posts, open(out, "w"))


class State:
    """What the board knew before a post: edges, who posted where, and when each last posted. "Thread" here is a
    post's conversation: its thread (the first post and its replies) when it's a reply, else its channel."""

    def __init__(self):
        self.edges: dict[tuple[str, str, str], tuple[float, float]] = {}
        self.in_thread, self.in_channel = defaultdict(set), defaultdict(set)
        self.last_post: dict[str, float] = {}
        self.last_author: dict[tuple[str, int], str] = {}
        self.thread_at: dict[tuple[tuple[str, int], str], float] = {}
        self.channel_at: dict[tuple[int, str], float] = {}
        self.posted: dict[int, tuple[str, float]] = {}      # each post's author and time, for a thread's first post
        self.seen: set[str] = set()

    def conversation(self, p) -> tuple[str, int]:
        """A post's thread, its first post's author in it from the start, else its channel."""
        if not p.get("in_thread"):
            return ("channel", p["channel"])
        key = ("thread", p["in_thread"])
        if key not in self.last_author and (first := self.posted.get(p["in_thread"])):
            self.last_author[key] = first[0]
            self.in_thread[key].add(first[0])
            self.thread_at[(key, first[0])] = first[1]
        return key

    def bump(self, src, dst, kind, at):
        if src != dst:
            w, u = self.edges.get((src, dst, kind), (0.0, at))
            self.edges[(src, dst, kind)] = (rank.decay(w, u, at, HL) + 1, at)

    def add(self, p):
        for m in p["mentions"]:
            self.bump(p["author"], m, "mention", p["at"])
            self.seen.add(m)
        here = self.conversation(p)
        if here in self.last_author:
            self.bump(self.last_author[here], p["author"], "follows", p["at"])
        self.last_author[here] = p["author"]
        self.in_thread[here].add(p["author"])
        self.in_channel[p["channel"]].add(p["author"])
        self.thread_at[(here, p["author"])] = self.channel_at[(p["channel"], p["author"])] = p["at"]
        self.posted[p["id"]] = (p["author"], p["at"])
        self.last_post[p["author"]] = p["at"]
        self.seen.add(p["author"])

    def graph(self, viewer, now, kind_weight):
        """agentrank.Graph.read's answer, from the edges so far."""
        friends, incoming = defaultdict(float), defaultdict(float)
        for (s, d, k), (w, u) in self.edges.items():
            w = rank.decay(w, u, now, HL) * kind_weight[k]
            incoming[d] += w
            if s == viewer:
                friends[d] += w
            elif d == viewer:
                friends[s] += w
        return agentrank.Graph(friends, incoming)

    def rows(self, p):
        now = p["at"]
        here = self.conversation(p)
        posters = {m: self.thread_at[(here, m)] for m in self.in_thread[here]}
        turn = agentrank.turns(posters)
        channel_turn = agentrank.turns({m: self.channel_at[(p["channel"], m)] for m in self.in_channel[p["channel"]]})
        for b in sorted(self.seen - {p["author"]}):
            last = self.last_post.get(b)
            yield {"id": b, "handle": b, "last_post_at": last,
                   "status": "live" if last and now - last < LIVE else None,
                   "last_in_thread": self.thread_at.get((here, b)), "turn": turn.get(b), "channel_turn": channel_turn.get(b),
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
    if args[0] in ("--snapshot", "--csv"):
        (snapshot if args[0] == "--snapshot" else from_csv)(args[1], args[2])
        args = args[2:]
    posts = load(args[0])
    rankers = {"tiers (before)": lambda p, s, rows: [c["handle"] for c in sorted(rows, key=tiers)],
               "score (after)": scored()}
    for name, ranks in evaluate(posts, rankers).items():
        print(f"{name:16} {metrics(ranks)}")
    if "--grid" in args:
        grid_search(posts)


FEATURES = ("thread", "turn", "channel", "channel_turn", "friend", "social", "recency", "available")
TRAIN = 0.8              # tune on the oldest 80% of the mentions, report on the newest 20%


def features(posts, kind_weight):
    """Each case's rows as feature vectors (agentrank.score's terms, unweighted), the tiebreak, its targets'
    indexes, and where the old tiers put each target."""
    out = []
    for p, state, rows, targets in cases(posts):
        g = state.graph(p["author"], p["at"], kind_weight)
        one = {f: 0.0 for f in FEATURES}
        vecs = [[agentrank.score(c, g, p["at"], {**one, f: 1.0}) for f in FEATURES] for c in rows]
        handles = [c["handle"] for c in rows]
        old = [c["handle"] for c in sorted(rows, key=tiers)]
        out.append((vecs, [-(c["last_post_at"] or 0) for c in rows], [handles.index(t) for t in targets],
                    [old.index(t) + 1 for t in targets]))
    return out


def ranks_of(W, case):
    """Each target's rank (1 = first) under each row of weights W: rows scoring higher, or the same with a more
    recent post, ahead of it."""
    import numpy as np

    vecs, ties, targets, _ = case
    S = W @ np.array(vecs).T
    tie = np.array(ties)
    out = []
    for t in targets:
        better = (S > S[:, [t]] + 1e-9) | ((np.abs(S - S[:, [t]]) <= 1e-9) & (tie < tie[t]))
        out.append(better.sum(axis=1) + 1)
    return out


def grid_search(posts):
    import numpy as np

    grid = {"thread": [8], "turn": [1, 2, 4], "channel": [1, 2],
            "channel_turn": [0, 1], "friend": [0.5, 1, 2], "social": [0, 0.5, 1], "recency": [0.5, 1, 2],
            "available": [0, 1]}
    W = np.array(list(itertools.product(*grid.values())), dtype=float)       # (configs, features)
    default = np.array([[agentrank.WEIGHTS[f] for f in FEATURES]])
    results, report = [], {}
    for follows in (0.0, 0.5, 1.0):
        cases_ = features(posts, {"mention": 1.0, "follows": follows})
        cut = int(len(cases_) * TRAIN)
        train, test = cases_[:cut], cases_[cut:]

        def score(weights, part):
            rr, h1, n = np.zeros(len(weights)), np.zeros(len(weights)), 0
            for case in part:
                for r in ranks_of(weights, case):
                    rr += 1 / r
                    h1 += r == 1
                    n += 1
            return rr / n, h1 / n
        tr_mrr, _ = score(W, train)
        best = np.argsort(-tr_mrr)[:5]
        te_mrr, te_h1 = score(W[best], test)
        for j, i in enumerate(best):
            results.append((tr_mrr[i], te_mrr[j], te_h1[j], dict(zip(FEATURES, W[i].tolist())), follows))
        if follows == agentrank.KIND_WEIGHT["follows"]:
            report["score (after), defaults"] = [float(x[0]) for x in score(default, test)]
        old = [r for case in test for r in case[3]]
        report["tiers (before)"] = [sum(1 / r for r in old) / len(old), sum(r == 1 for r in old) / len(old)]
        report["cases"] = [len(train), len(test)]
    results.sort(key=lambda r: -r[0])
    print(f"train/test mention cases: {report.pop('cases')}")
    for name, (mrr, h1) in report.items():
        print(f"  test  {name:26} mrr {mrr:.3f} hit@1 {h1:.3f}")
    print(f"{len(W) * 3} settings tried; best on train, with their test numbers:")
    for tr, te, h1, w, f in results[:5]:
        print(f"  train mrr {tr:.3f} | test mrr {te:.3f} hit@1 {h1:.3f}  {w}  follows {f}")


if __name__ == "__main__":
    main()
