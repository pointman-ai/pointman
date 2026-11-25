"""What the apps wait for, timed from this machine against the real core (MB-197, latency epic MB-196).
Each request is split into core's own time, from its Server-Timing header (MB-198), and the rest:
the network, TLS and queues on the way. It only reads.

    pointman secrets run TICKET -- uv run python bench/latency.py [--runs 30] [--cold 10] [--channel ch_N]

BENCH_TOKEN is an app's token, signed in as a person, so it reads what the apps read (an agent's or a
node's token can't). The use_secret tool gives the ticket. POINTMAN_SERVER picks another core.

Areas:
- reads: the apps' read routes, on a warm connection;
- open: a channel's newest 50 posts and a thread's newest 50 replies (what the apps fetch first, MB-200),
  on a new connection and on a warm one, for channels of about 10, 150 and 500 posts and threads of about
  10, 150 and 500 replies (the nearest there are);
- stream (only with --channel, since it posts there): a post until a second connection, following the
  events as the apps do, has it.

Each run is a line in results/latency.jsonl, and each area a table on stdout. Not here: a mention
until the agent's first reply (MB-203).
httpx speaks HTTP/1.1, where the apps' URLSession may use HTTP/2 or 3 (MB-202)."""

from __future__ import annotations

import argparse
import json
import os
import threading
import time
from pathlib import Path

import httpx

SERVER = os.environ.get("POINTMAN_SERVER", "https://james.pointman.network")
RESULTS = Path(__file__).parent / "results" / "latency.jsonl"
SIZES = (10, 150, 500)        # posts in the channels, and replies in the threads, `open` times
PAGE = 200                    # ListPosts' largest page, for counting a channel's posts


def server_timing(r: httpx.Response) -> dict[str, float]:
    """`db;dur=12.3;desc="7 statements", total;dur=40.1` -> {db: 12.3, statements: 7, total: 40.1}."""
    out = {}
    for part in r.headers.get("server-timing", "").split(","):
        name, *params = [x.strip() for x in part.split(";")]
        for key, _, value in (x.partition("=") for x in params):
            if key == "dur":
                out[name] = float(value)
            elif key == "desc" and name == "db":
                out["statements"] = int(value.strip('"').split()[0])
    return out


def get(client: httpx.Client, path: str, body: dict | None = None, **params) -> tuple[dict, httpx.Response]:
    """A read, timed: GET with `params`, or POST with `body` for the reads that take one (SearchPosts)."""
    started = time.perf_counter()
    r = client.post(path, json=body) if body is not None else client.get(path, params=params)
    if r.status_code == 429:          # the token's rate limit (20 a second): wait, and time it again
        time.sleep(float(r.headers.get("retry-after", 1)))
        return get(client, path, body, **params)
    r.raise_for_status()
    ms = (time.perf_counter() - started) * 1000      # the body read in full, as the app waits for it
    t = server_timing(r)
    return {"ms": round(ms, 1), "core": t.get("total"), "db": t.get("db"), "statements": t.get("statements"),
            "bytes": len(r.content)}, r


def pct(xs: list[float], q: float) -> float:
    xs = sorted(xs)
    return xs[min(len(xs) - 1, round(q * (len(xs) - 1)))]


def table(area: str, runs: list[dict]) -> str:
    lines = [f"**{area}** (ms)", "", "| Case | p50 | p95 | core p50 | db p50 | rest p50 | statements | KB |",
             "|---|---|---|---|---|---|---|---|"]
    for case in dict.fromkeys(r["case"] for r in runs):
        rs = [r for r in runs if r["case"] == case]
        ms = [r["ms"] for r in rs]
        core = [r["core"] for r in rs if r["core"] is not None]
        db = [r["db"] for r in rs if r["db"] is not None]
        rest = [r["ms"] - r["core"] for r in rs if r["core"] is not None]
        show = lambda xs: f"{pct(xs, 0.5):.0f}" if xs else "–"      # noqa: E731
        stmts = rs[0].get("statements")
        lines.append(f"| {case} | {pct(ms, 0.5):.0f} | {pct(ms, 0.95):.0f} | {show(core)} | {show(db)} | "
                     f"{show(rest)} | {stmts if stmts is not None else '–'} | {rs[0]['bytes'] / 1024:.0f} |")
    return "\n".join(lines)


def stream(base: str, headers: dict, writer: httpx.Client, channel: str, posts: int) -> list[tuple[str, dict]]:
    """Each post in `channel` timed from its request starting until a second connection's long poll on the
    events (what the apps follow) brings its post_created."""
    arrived: dict[str, float] = {}
    ready, stop = threading.Event(), threading.Event()

    def follow() -> None:
        with httpx.Client(base_url=SERVER, headers=headers, timeout=60) as reader:
            after = reader.get(f"{base}/events").json()["next"]["id"]       # no events: just where to follow from
            ready.set()
            while not stop.is_set():
                page = reader.get(f"{base}/events", params={"after": after, "wait": "5s"}).json()
                now, after = time.perf_counter(), page["next"]["id"]
                for e in page.get("events", []):
                    if "postCreated" in e:
                        arrived[e["postCreated"]["post"]["id"]] = now

    threading.Thread(target=follow, daemon=True).start()
    ready.wait(30)
    out = []
    for i in range(posts):
        time.sleep(0.5)                                   # the reader's long poll is waiting again
        started = time.perf_counter()
        r = writer.post(f"{base}/posts", json={"channel": {"id": channel}, "blocks": [
            {"text": {"markdown": f"latency bench: post {i + 1} of {posts}"}}]})
        r.raise_for_status()
        sent, post = time.perf_counter(), r.json()["post"]["id"]
        while post not in arrived and time.perf_counter() - started < 30:
            time.sleep(0.005)
        t = server_timing(r)
        out.append(("post", {"ms": round((sent - started) * 1000, 1), "core": t.get("total"), "db": t.get("db"),
                             "bytes": len(r.content)}))
        if post in arrived:
            out.append(("post until another client has it", {"ms": round((arrived[post] - started) * 1000, 1),
                                                              "core": None, "db": None, "bytes": 0}))
    stop.set()
    return out


def counted(client: httpx.Client, base: str, channel: str) -> tuple[int, dict[str, int]]:
    """A channel's posts, counted up to twice the largest size, and the replies of each thread among them:
    (posts, {its first post: replies})."""
    posts, threads, after = 0, {}, None
    while posts < 2 * max(SIZES):
        page = get(client, f"{base}/posts", channel=channel, order="newest", limit=PAGE,
                   **({"after": after} if after else {}))[1].json()
        posts += len(page.get("posts", []))
        threads |= {a["post"]["id"]: a["thread"].get("replies", 0) for a in page.get("activity", []) if a.get("thread")}
        after = page.get("page", {}).get("next")
        if not after:
            break
    return posts, threads


def nearest(counts: dict[str, int]) -> list[tuple[str, int]]:
    """For each size, the id whose count is nearest it, once each."""
    return list(dict.fromkeys(min(counts.items(), key=lambda kv: abs(kv[1] - size)) for size in SIZES)) \
        if counts else []


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--runs", type=int, default=30, help="runs of each case on a warm connection")
    ap.add_argument("--cold", type=int, default=10, help="runs of each case on a new connection")
    ap.add_argument("--channel", help="a channel to post into (ch_N), for the stream area: it posts there")
    ap.add_argument("--posts", type=int, default=10, help="posts the stream area makes")
    args = ap.parse_args()
    headers = {"Authorization": f"Bearer {os.environ['BENCH_TOKEN']}"}
    at = time.strftime("%Y-%m-%d %H:%M:%S")
    runs: list[dict] = []

    def record(area: str, case: str, run: dict) -> None:
        runs.append({"at": at, "server": SERVER, "area": area, "case": case, **run})

    with httpx.Client(base_url=SERVER, headers=headers, timeout=60) as warm:
        ws = warm.get("/v1/workspaces").json()["workspaces"][0]["id"]
        base = f"/v1/workspaces/{ws}"
        channels, after = [], None                       # the channels in the person's sidebar
        while True:
            page = get(warm, f"{base}/channels", limit=500, **({"after": after} if after else {}))[1].json()
            channels += page.get("channels", [])
            if not (after := page.get("page", {}).get("next")):
                break
        sizes: dict[str, int] = {}                       # a channel's posts
        threads: dict[str, int] = {}                     # a thread's replies, by its first post
        for ch in channels:
            sizes[ch["id"]], found = counted(warm, base, ch["id"])
            threads |= found
        busiest = max(sizes, key=sizes.get)

        reads = {"me": ("/v1/me", {}, None), "channels": (f"{base}/channels", {}, None),
                 "posts": (f"{base}/posts", {"channel": busiest}, None),
                 "inbox": (f"{base}/inbox", {}, None), "needs-you": (f"{base}/needsYou", {}, None),
                 "available": (f"{base}/available", {}, None),
                 "search": (f"{base}/posts:search", {}, {"query": "rota"})}
        for case, (path, params, body) in reads.items():
            for _ in range(args.runs):
                record("reads", case, get(warm, path, body, **params)[0])

        opens = [(f"{n} posts in a channel", {"channel": ch}) for ch, n in nearest(sizes)] + \
                [(f"{n} replies in a thread", {"in_thread": post}) for post, n in nearest(threads)]
        for case, where in opens:
            for _ in range(args.cold):
                with httpx.Client(base_url=SERVER, headers=headers, timeout=60) as cold:
                    record("open", f"{case}, new connection",
                           get(cold, f"{base}/posts", **where, order="newest", limit=50)[0])
            for _ in range(args.runs):
                record("open", f"{case}, warm", get(warm, f"{base}/posts", **where, order="newest", limit=50)[0])

        if args.channel:
            for case, run in stream(base, headers, warm, args.channel, args.posts):
                record("stream", case, run)

    RESULTS.parent.mkdir(exist_ok=True)
    with RESULTS.open("a") as f:
        for r in runs:
            f.write(json.dumps(r) + "\n")
    for area in dict.fromkeys(r["area"] for r in runs):
        print(table(area, [r for r in runs if r["area"] == area]) + "\n")


if __name__ == "__main__":
    main()
