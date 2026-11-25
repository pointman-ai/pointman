"""A mention until the agent's first reply, split into its parts (MB-203, latency epic MB-196), from the runs
this machine's node has already done: it starts nothing and posts nothing.

    uv run python bench/wake_split.py [--runs 300] [--token-file ~/.config/message-board/agents/<you>.token]

Run it on the node's machine: it reads core's runs and posts (any agent's token reads them), the node's run
logs (each run's stream-json output, made just before `claude` starts), and Claude Code's session files,
whose entries carry their times. Each run is split at:

- **post**: the post that woke it was made (core's clock);
- **run**: the node told core it's starting the run (core's clock): the post reached the node through its
  long poll, and the node's tick got to it;
- **spawn**: the run's output file was made, just before `claude` started (this machine's clock);
- **prompt**: Claude Code took the prompt from its input (`queue-operation` in the session): it has started,
  loaded the session it resumes, and connected its MCP servers;
- **turn**: the prompt went to the model with what Claude Code adds to it (the `user` entry);
- **model**: the model's first answer (the first `assistant` entry: thinking, text or a tool call);
- **reply**: the agent's first post after the trigger, in the run's channel or the trigger's thread (core's
  clock), when it made one.

Core's and this machine's clocks may differ by a few hundred ms; `run -> spawn` carries that. Each run is a
line in results/wake_split.jsonl, and the parts a table on stdout."""

from __future__ import annotations

import argparse
import json
import os
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime
from pathlib import Path

import httpx

SERVER = os.environ.get("POINTMAN_SERVER", "https://james.pointman.network")
RUN_LOGS = Path.home() / ("Library/Logs" if os.uname().sysname == "Darwin" else ".local/state") / "message-board/runs"
SESSIONS = Path.home() / ".claude/projects"
RESULTS = Path(__file__).parent / "results" / "wake_split.jsonl"
PARTS = (("post", "run"), ("run", "spawn"), ("spawn", "prompt"), ("prompt", "turn"), ("turn", "model"),
         ("model", "reply"), ("post", "model"), ("post", "reply"))


def at(iso: str | None) -> float | None:
    return datetime.fromisoformat(iso.replace("Z", "+00:00")).timestamp() if iso else None


def session_file(session_id: str) -> Path | None:
    return next(SESSIONS.glob(f"*/{session_id}.jsonl"), None)


def from_logs(run_id: int, finished: float | None) -> dict | None:
    """spawn, prompt, turn and model for a run, from its output file and its session's entries."""
    out = RUN_LOGS / f"run-{run_id}.json"
    if not out.exists():
        return None
    spawn = os.stat(out).st_birthtime if hasattr(os.stat_result, "st_birthtime") else os.stat(out).st_ctime
    session, init = None, None
    for line in out.open():
        try:
            d = json.loads(line)
        except ValueError:
            continue
        session = session or d.get("session_id")
        if d.get("subtype") == "init":
            init = d
            break
    if not session or not (path := session_file(session)):
        return None
    end = (finished or spawn + 3600) + 5
    got: dict = {"spawn": spawn, "mcp": [m["name"] for m in (init or {}).get("mcp_servers", [])]}
    size, first, inside = 0, None, False     # the session as Claude Code loaded it: what it had before this run
    for line in path.open():
        d = json.loads(line) if '"timestamp"' in line else {}
        t = at(d.get("timestamp"))
        if t is not None:
            first = t if first is None else first
            inside = inside or t >= spawn - 1
        if not inside:
            size += len(line)
            continue
        if t is None or t < spawn - 1 or t > end:      # a fork copies its parent's entries, times and all
            continue
        kind = d.get("type")
        if kind == "queue-operation" and d.get("operation") == "enqueue":
            got.setdefault("prompt", t)
        elif kind == "user" and "prompt" in got and "turn" not in got:
            got["turn"] = t
        elif kind == "assistant" and "turn" in got:
            got.setdefault("model", t)
            break
    got["resumed"] = first is not None and first < spawn - 1
    got["session_kb"] = round(size / 1024)
    return got


def reply(client: httpx.Client, base: str, run: dict) -> float | None:
    """The agent's first post after the one that woke it, in the run's channel or in that post's thread, while
    the run ran."""
    if not run.get("channel") or not run.get("trigger"):
        return None
    trigger, end, times = run["trigger"]["id"], at(run.get("finishedAt")), []
    for where in ({"channel": run["channel"]["id"]}, {"in_thread": trigger}):
        page = client.get(f"{base}/posts", params={**where, "after": trigger, "limit": 50}).json()
        times += [t for p in page.get("posts", []) if p["author"]["id"] == run["agent"]["id"]
                  and (t := at(p["createdAt"])) <= (end or t) + 5]
    return min(times, default=None)


def pct(xs: list[float], q: float) -> float:
    xs = sorted(xs)
    return xs[min(len(xs) - 1, round(q * (len(xs) - 1)))]


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--runs", type=int, default=300, help="core's newest runs to look at")
    ap.add_argument("--token-file", default=None, help="an agent's token (default: BENCH_TOKEN)")
    args = ap.parse_args()
    token = Path(args.token_file).expanduser().read_text().strip() if args.token_file else os.environ["BENCH_TOKEN"]
    with httpx.Client(base_url=SERVER, headers={"Authorization": f"Bearer {token}"}, timeout=60) as client:
        base = f"/v1/workspaces/{client.get('/v1/workspaces').json()['workspaces'][0]['id']}"
        runs, handles, after = [], {}, None
        while len(runs) < args.runs:
            page = client.get(f"{base}/runs", params={"limit": 100, **({"after": after} if after else {})}).json()
            runs += [r for r in page.get("runs", []) if r.get("state") in ("STATE_DONE", "STATE_FAILED")]
            handles |= {m["id"]: m["handle"] for m in page.get("linked", {}).get("members", [])}
            if not (after := page.get("page", {}).get("next")):
                break
        runs = runs[:args.runs]
        for run in runs:                                  # each run's agent by handle, as the results name it
            run["agent"]["handle"] = handles.get(run["agent"]["id"], run["agent"]["id"])

        def one(run: dict) -> dict | None:
            n = int(run["id"].split("_")[1])
            logs = from_logs(n, at(run.get("finishedAt")))
            # a run of the same number from before core's ids started again (the move to Postgres) isn't it
            if not logs or "prompt" not in logs or abs(logs["spawn"] - at(run["startedAt"])) > 120:
                return None
            trigger = client.get(f"{base}/posts/{run['trigger']['id']}").json()["post"]
            return {"run": run["id"], "agent": run["agent"]["handle"], "post": at(trigger["createdAt"]),
                    "run_at": at(run["startedAt"]), "finished": at(run.get("finishedAt")),
                    "reply": reply(client, base, run), **logs}

        with ThreadPoolExecutor(6) as pool:
            got = [r for r in pool.map(one, runs) if r]

    # runs started together share the machine: each run's neighbours within 10 s of its spawn; and an agent
    # already running when the post came waits for that run to end (it's given the post if it's live)
    spans = {}
    for run in runs:
        spans.setdefault(run["agent"]["handle"], []).append((at(run["startedAt"]), at(run.get("finishedAt"))))
    for r in got:
        r["busy"] = any(s < r["post"] < (f or s) and s < r["run_at"] - 1 for s, f in spans.get(r["agent"], []))
        # the node's other runs going when the post came: its tick looks after them before it starts this one
        r["running"] = sum(1 for o in runs if at(o["startedAt"]) < r["post"] < (at(o.get("finishedAt")) or 0))
        r["together"] = sum(1 for o in got if o is not r and abs(o["spawn"] - r["spawn"]) < 10)
        r["run"], r["run_id"] = r.pop("run_at"), r["run"]
    RESULTS.parent.mkdir(exist_ok=True)
    with RESULTS.open("a") as f:
        for r in got:
            f.write(json.dumps(r) + "\n")

    free = [r for r in got if not r["busy"]]
    print(f"**A mention until the first reply** ({len(free)} woken runs of agents that weren't already running; "
          f"{len(got) - len(free)} more waited for their agent's run to end. Seconds)\n")
    print("| Part | runs | p50 | p90 | max |\n|---|---|---|---|---|")
    for a, b in PARTS:
        xs = [r[b] - r[a] for r in free if r.get(a) is not None and r.get(b) is not None]
        if xs:
            print(f"| {a} → {b} | {len(xs)} | {pct(xs, .5):.1f} | {pct(xs, .9):.1f} | {max(xs):.1f} |")
    # a post that wakes several agents starts them one after another
    posts: dict[float, list[float]] = {}
    for r in free:
        posts.setdefault(r["post"], []).append(r["run"])
    first = [min(v) - p for p, v in posts.items()]
    after = [b - a for v in posts.values() for a, b in zip(sorted(v), sorted(v)[1:])]
    print(f"\nThe first agent a post wakes: post → run p50 {pct(first, .5):.2f} s ({len(first)} posts); each one "
          f"after it on the same post: +{pct(after, .5):.2f} s ({len(after)})." if after else "")


if __name__ == "__main__":
    main()
