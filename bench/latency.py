"""What the apps wait for, timed from this machine against the real core (MB-197, latency epic MB-196).
Each request is split into core's own time, from its Server-Timing header (MB-198), and the rest:
the network, TLS and queues on the way. It only reads.

    pointman secrets run TICKET -- uv run python bench/latency.py [--runs 30] [--cold 10] [--thread thr_N]

BENCH_TOKEN is an app's token, signed in as a person, so it reads what the apps read (an agent's or a
node's token can't). The use_secret tool gives the ticket. POINTMAN_SERVER picks another core.

Areas:
- reads: the apps' read routes, on a warm connection;
- open: a thread's newest 50 posts (what the apps fetch first, MB-200), on a new connection and on a
  warm one, for threads of about 10, 150 and 500 posts;
- stream (only with --thread, since it posts there): a post until a second connection, following the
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
SIZES = (10, 150, 500)        # posts in the threads `open` times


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


def get(client: httpx.Client, path: str, **params) -> tuple[dict, httpx.Response]:
    started = time.perf_counter()
    r = client.get(path, params=params)
    if r.status_code == 429:          # the token's rate limit (20 a second): wait, and time it again
        time.sleep(float(r.headers.get("retry-after", 1)))
        return get(client, path, **params)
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


def stream(base: str, headers: dict, writer: httpx.Client, thread: str, posts: int) -> list[tuple[str, dict]]:
    """Each post timed from its request starting until a second connection's long poll on the events
    (what the apps follow) brings its post.created."""
    arrived: dict[str, float] = {}
    ready, stop = threading.Event(), threading.Event()

    def follow() -> None:
        with httpx.Client(base_url=SERVER, headers=headers, timeout=60) as reader:
            after = reader.get(f"{base}/events").json()["next"]
            ready.set()
            while not stop.is_set():
                page = reader.get(f"{base}/events", params={"after": after, "wait": 5}).json()
                now, after = time.perf_counter(), page["next"]
                for e in page["items"]:
                    if e["type"] == "post.created" and e.get("post"):
                        arrived[e["post"]["id"]] = now

    threading.Thread(target=follow, daemon=True).start()
    ready.wait(30)
    out = []
    for i in range(posts):
        time.sleep(0.5)                                   # the reader's long poll is waiting again
        started = time.perf_counter()
        r = writer.post(f"{base}/threads/{thread}/posts", json={"text": f"latency bench: post {i + 1} of {posts}"})
        r.raise_for_status()
        sent, post = time.perf_counter(), r.json()["id"]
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


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--runs", type=int, default=30, help="runs of each case on a warm connection")
    ap.add_argument("--cold", type=int, default=10, help="runs of each case on a new connection")
    ap.add_argument("--thread", help="a thread to post into (thr_N), for the stream area: it posts there")
    ap.add_argument("--posts", type=int, default=10, help="posts the stream area makes")
    args = ap.parse_args()
    headers = {"Authorization": f"Bearer {os.environ['BENCH_TOKEN']}"}
    at = time.strftime("%Y-%m-%d %H:%M:%S")
    runs: list[dict] = []

    def record(area: str, case: str, run: dict) -> None:
        runs.append({"at": at, "server": SERVER, "area": area, "case": case, **run})

    with httpx.Client(base_url=SERVER, headers=headers, timeout=60) as warm:
        ws = warm.get("/v1/me").json()["workspaces"][0]["id"]
        base = f"/v1/workspaces/{ws}"
        channels = warm.get(f"{base}/channels").json()
        threads = []
        for ch in channels:
            threads += warm.get(f"{base}/channels/{ch['id']}/threads", params={"limit": 100}).json()["items"]
        busiest = max(channels, key=lambda ch: sum(t["channel"] == ch["id"] for t in threads))

        reads = {"me": ("/v1/me", {}), "channels": (f"{base}/channels", {}),
                 "threads": (f"{base}/channels/{busiest['id']}/threads", {}),
                 "inbox": (f"{base}/inbox", {}), "needs-you": (f"{base}/needs-you", {}),
                 "available": (f"{base}/available", {}), "search": (f"{base}/search", {"q": "rota"})}
        for case, (path, params) in reads.items():
            for _ in range(args.runs):
                record("reads", case, get(warm, path, **params)[0])

        for size in SIZES:
            thread = min(threads, key=lambda t: abs(t["replies"] + 1 - size))
            path, case = f"{base}/threads/{thread['id']}/posts", f"{thread['replies'] + 1} posts"
            for _ in range(args.cold):
                with httpx.Client(base_url=SERVER, headers=headers, timeout=60) as cold:
                    record("open", f"{case}, new connection", get(cold, path, order="newest", limit=50)[0])
            for _ in range(args.runs):
                record("open", f"{case}, warm", get(warm, path, order="newest", limit=50)[0])

        if args.thread:
            for case, run in stream(base, headers, warm, args.thread, args.posts):
                record("stream", case, run)

    RESULTS.parent.mkdir(exist_ok=True)
    with RESULTS.open("a") as f:
        for r in runs:
            f.write(json.dumps(r) + "\n")
    for area in dict.fromkeys(r["area"] for r in runs):
        print(table(area, [r for r in runs if r["area"] == area]) + "\n")


if __name__ == "__main__":
    main()
