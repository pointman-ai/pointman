"""The hot /v1 reads on a copy of a board (it adds a token), in process: each route's statements (with the line
that ran each), core's time, and its JSON, for comparing two trees on the same data (VEL-9).

    MB_DATABASE_URL=... PYTHONPATH=<tree>/src <tree>/.venv/bin/python bench/core_reads.py DATA_DIR OUT.json \
        [--runs N] [--handle james] [--only inbox,needsYou]      (PROBE_THREAD=thr_N: the thread to open)

The app is never started (no lifespan), so none of core's background loops, pushes or outbound calls run.
db.now is frozen once the token is made, so two trees' answers compare. Each statement keeps its median ms over
the runs (when every run made the same statements), so the slowest can be EXPLAINed."""
from __future__ import annotations

import argparse, json, os, statistics, sys, time, traceback
from pathlib import Path

ap = argparse.ArgumentParser()
ap.add_argument("data", type=Path); ap.add_argument("out", type=Path)
ap.add_argument("--runs", type=int, default=5); ap.add_argument("--handle", default="james")
ap.add_argument("--only", default="")
args = ap.parse_args()
os.environ.setdefault("MB_STORAGE", "local")
FROZEN = 1793420000.0
_real_time = time.time

from fastapi.testclient import TestClient
from messageboard.server import admin, db, pg
from messageboard.server.app import create_app
from messageboard.server.v1 import common

common.LIMITS.update({k: (1e9, 1e9) for k in common.LIMITS})
app = create_app(args.data)
conn = db.connect(args.data / "board.db")
me = conn.execute("SELECT id, handle FROM members WHERE handle = ?", (args.handle,)).fetchone()
token = admin.create_token(conn, f"probe-{int(_real_time())}", "member", me["handle"])
h = {"Authorization": f"Bearer {token}"}
db.now = lambda: FROZEN          # noqa: E731  (after the token, so its rows are real)

seen: list | None = None
_timed = pg._timed
def timed(call, *a):
    if seen is not None:
        site = next((f"{Path(f.filename).name}:{f.lineno} {f.name}" for f in reversed(traceback.extract_stack()[:-2])
                     if "messageboard" in f.filename and not f.filename.endswith(("pg.py", "db.py"))), "?")
        t0 = time.perf_counter()
        try:
            return _timed(call, *a)
        finally:
            seen.append([round((time.perf_counter() - t0) * 1000, 2), site, " ".join(str(a[0])[:140].split())])
    return _timed(call, *a)
pg._timed = timed

W = "/v1/workspaces/ws_1"
thr = os.environ.get("PROBE_THREAD", "thr_1018")
ch = common.encode("channel", conn.execute("SELECT channel_id FROM messages WHERE id = ?",
                                           (common.decode("thread", thr),)).fetchone()[0])
ROUTES = {
    "thread": (f"{W}/threads/{thr}", {"include_posts": "true", "include_pins": "true", "include_runs": "true",
                                       "include_available": "true", "limit": "50"}),
    "nodes": (f"{W}/nodes", {}), "inbox": (f"{W}/inbox", {}), "members": (f"{W}/members", {}),
    "needsYou": (f"{W}/needsYou", {}), "agents": (f"{W}/agents", {}), "channels": (f"{W}/channels", {}),
    "extensions": (f"{W}/extensions", {}), "available": (f"{W}/available", {}),
    "threads": (f"{W}/threads", {"channel": ch}),        # ListThreads' typed path (the plain one is gone)
    "me": ("/v1/me", {}),
}
only = set(filter(None, args.only.split(",")))
c = TestClient(app)
c.get("/v1/me", headers=h)           # the token's first call notes it was seen
out = {}
for name, (path, params) in ROUTES.items():
    if only and name not in only:
        continue
    times, runs, body, status = [], [], None, None
    for i in range(args.runs):
        seen = []
        t0 = time.perf_counter()
        r = c.get(path, params=params, headers=h)
        times.append((time.perf_counter() - t0) * 1000)
        runs.append(seen)
        if body is None:
            status, body = r.status_code, r.text
        seen = None
    times.sort()
    stmts = runs[0]
    if all(len(run) == len(stmts) for run in runs):
        stmts = [[round(statistics.median(run[i][0] for run in runs), 2), *stmts[i][1:]] for i in range(len(stmts))]
    out[name] = {"status": status, "statements": len(stmts), "p50": round(statistics.median(times), 1),
                 "max": round(times[-1], 1), "sql": stmts, "body": body}
    print(f"{name:12} {status} {len(stmts):3} statements  p50 {statistics.median(times):7.1f} ms  max {times[-1]:7.1f}",
          flush=True)
args.out.write_text(json.dumps(out, indent=1))
