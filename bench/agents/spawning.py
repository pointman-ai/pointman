"""Do woken agents split parallel work across spawned helpers, and leave small work alone?

Each trial is a real `claude -p` run woken the way the Mac wakes one (the production wake prompt,
the board as its only MCP server), on a throwaway board where a stand-in Mac sets up whatever it
spawns. It works in a scratch clone of this repo (no remote, no deploy/, no `mb` on PATH, so
nothing reaches the real board, GitHub or the server). A trial is cut off after --minutes: what's
measured is the decision (did it spawn, how many, did each get a task), not the finished work.

Run it from the checkout whose prompts and server you're testing, with a label:

    uv run python bench/agents/spawning.py --label main --reps 3 --jobs 5
    uv run python <other checkout>/bench/agents/spawning.py --label new ...

Results go to bench/results/spawning.jsonl, transcripts to bench/results/transcripts/.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from pathlib import Path

import httpx

sys.path.insert(0, str(Path(__file__).resolve().parent))
import harness  # noqa: E402  (the seeded board and its helpers)

ROOT = Path(__file__).resolve().parents[2]
RESULTS = ROOT / "bench" / "results"
MACHINE = "M4 Max MacBook Pro 128GB RAM"


@dataclass
class Task:
    name: str
    parallel: bool          # True: should spawn helpers; False: should just do it
    text: str


TASKS = {t.name: t for t in [
    Task("features", True,
         "@claude three things for the board please: (1) the server should have GET /api/stats with each "
         "channel's message counts for the last 7 days; (2) the iOS app's Mac tab needs a Stats screen that draws "
         "it as a bar chart; (3) the Mac app needs the same as a sidebar item. Commit each when it builds."),
    Task("audit", True,
         "@claude can you go through the codebase for error-handling gaps: the server (src/messageboard/server), "
         "the Mac agent (src/messageboard/agent), the iOS app (ios/) and the Mac app (macos/)? Write up what you "
         "find per area with file links, and fix the worst ones."),
    Task("docs", True,
         "@claude docs/dev is out of date. Please bring server.md, mac-agent.md and apps.md up to date with the "
         "code as it is now, then post a summary of what changed in each."),
    Task("small-fix", False,
         "@claude small one: when /despawn gets extra words, the error is just 'usage: /despawn <name>'. Make it "
         "also say which words were extra (src/messageboard/server/spawning.py), with a test."),
    Task("question", False, "@claude quick question: what port does `mb serve` listen on by default?"),
]}


def seed(path: Path) -> dict:
    """A small board: James, @claude (wakes when mentioned), the Mac, and #general."""
    if (path / "seed.json").exists():
        return json.loads((path / "seed.json").read_text())
    shutil.rmtree(path, ignore_errors=True)
    path.mkdir(parents=True)
    os.environ["MB_STORAGE"] = "local"
    from fastapi.testclient import TestClient

    from messageboard.server import admin, db
    from messageboard.server.app import create_app

    web = TestClient(create_app(path))
    conn = db.connect(path / "board.db")
    admin.upsert_member(conn, "james", kind="human", name="James Briggs")
    admin.upsert_member(conn, "claude", kind="agent",
                        description="Claude Code sessions (anywhere without a more specific identity)")
    conn.execute("UPDATE members SET wake = 1 WHERE handle = 'claude'")
    tokens = {"james": admin.create_token(conn, "james-phone", "member", "james"),
              "claude": admin.create_token(conn, "claude-mcp", "member", "claude"),
              "mac": admin.create_token(conn, "mac", "daemon")}
    conn.close()
    channels = {c["name"]: c["id"] for c in web.get("/api/channels", headers={
        "Authorization": f"Bearer {tokens['james']}"}).json() if c.get("name")}
    meta = {"tokens": tokens, "channels": channels}
    (path / "seed.json").write_text(json.dumps(meta))
    return meta


def stand_in_mac(base: str, token: str, stop: threading.Event) -> None:
    """What the Mac does with a spawn or despawn: here, set nothing up, just say it's ready or gone."""
    api = httpx.Client(base_url=base, timeout=10, headers={"Authorization": f"Bearer {token}"})
    while not stop.is_set():
        try:
            req = api.post("/api/requests/claim", json={"kinds": ["spawn", "despawn"], "machine": MACHINE}).json()
        except (httpx.HTTPError, ValueError):
            req = None
        if not req:
            stop.wait(1)
            continue
        try:
            if req["kind"] == "spawn":
                api.post(f"/api/agent/spawns/{req['id']}/token")
                api.post(f"/api/agent/spawns/{req['id']}/ready")
            else:
                api.patch(f"/api/requests/{req['id']}", json={"status": "done", "message": "despawned"})
        except httpx.HTTPError:
            pass


REPO_REF = "origin/main"     # every trial works on the same code, whichever checkout runs it


def scratch_repo(dest: Path) -> Path:
    """This repo's code at REPO_REF, as a repo of its own: no remote, no deploy/, nothing shared."""
    dest.mkdir(parents=True)
    archive = subprocess.run(["git", "archive", REPO_REF], cwd=ROOT, capture_output=True, check=True).stdout
    subprocess.run(["tar", "-x", "-C", str(dest)], input=archive, check=True)
    shutil.rmtree(dest / "deploy", ignore_errors=True)
    git = ["git", "-c", "user.name=bench", "-c", "user.email=bench@localhost"]
    subprocess.run(["git", "init", "-q"], cwd=dest, check=True)
    subprocess.run(["git", "add", "-A"], cwd=dest, check=True)
    subprocess.run([*git, "commit", "-q", "-m", f"message-board at {REPO_REF[:12]}"], cwd=dest, check=True)
    return dest


# API keys a run must not pick up: runs use each CLI's own login, as the node's runs do (node/src/runs.rs)
API_KEY_VARS = ("ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "OPENAI_API_KEY", "CODEX_API_KEY", "GEMINI_API_KEY",
                "GOOGLE_API_KEY", "GOOGLE_GENAI_USE_VERTEXAI")


def run_trial(task: Task, rep: int, meta: dict, label: str, minutes: float) -> dict:
    from messageboard.server.wake_prompts import prompt_v4

    work = Path(tempfile.mkdtemp(prefix=f"mbspawn-{task.name}-"))
    data = work / "board"
    shutil.copytree(harness.SEED, data)
    port = harness.free_port()
    env = {**os.environ, "MB_STORAGE": "local", "PYTHONUNBUFFERED": "1", "MB_AGENT_REST": "1"}
    server = subprocess.Popen([sys.executable, "-m", "messageboard.cli", "serve", "--port", str(port), "--host",
                               "127.0.0.1", "--data", str(data)], env=env, stdout=open(work / "server.log", "w"),
                              stderr=subprocess.STDOUT)
    base = f"http://127.0.0.1:{port}"
    stop = threading.Event()
    try:
        for _ in range(200):
            try:
                if httpx.get(f"{base}/api/health", timeout=1).status_code == 200:
                    break
            except httpx.HTTPError:
                time.sleep(0.1)
        ctx = harness.Ctx(base, data, meta)
        mac = ctx.api("mac")
        mac.post("/api/agent/sessions", json={"machine": MACHINE, "sessions": [
            {"session_id": "S0", "name": "x", "cwd": "/tmp", "status": "idle", "pid": 1}]}).raise_for_status()
        threading.Thread(target=stand_in_mac, args=(base, meta["tokens"]["mac"], stop), daemon=True).start()
        top = ctx.db().execute("SELECT COALESCE(MAX(id), 0) FROM messages").fetchone()[0]
        general = meta["channels"]["general"]
        ctx.api("james").post(f"/api/channels/{general}/threads",
                              json={"title": f"{task.name.replace('-', ' ').title()}", "body": task.text})
        items = mac.get("/api/wake/pending").json().get("claude", [])
        assert items, "the task didn't wake @claude"
        mac.post("/api/runs", json={"handle": "claude", "message_id": items[0]["id"], "session_id": f"bench-{rep}",
                                    "taken_through": max(i["id"] for i in items)})
        prompt = prompt_v4("claude", items)
        mcp = {"mcpServers": {"message-board": {"type": "http", "url": f"{base}/mcp",
                                                "headers": {"Authorization": f"Bearer {meta['tokens']['claude']}"}}}}
        (work / "mcp.json").write_text(json.dumps(mcp))
        repo = scratch_repo(work / "message-board")
        cmd = [harness.CLAUDE, "-p", prompt, "--output-format", "stream-json", "--verbose", "--permission-mode",
               "auto", "--allowedTools", "mcp__message-board", "--strict-mcp-config", "--mcp-config",
               str(work / "mcp.json")]
        path = ":".join(p for p in os.environ.get("PATH", "").split(":") if ".local/bin" not in p)
        run_env = {**{k: v for k, v in os.environ.items() if k not in API_KEY_VARS}, "PATH": path,
                   "MB_SSH": "nobody@invalid.invalid", "MB_AGENT_CONFIG": str(work / "none.toml"),
                   "MB_WAKE_CONFIG": str(work / "none-wake.toml")}
        t0 = time.time()
        with open(work / "out.jsonl", "w") as out:
            proc = subprocess.Popen(cmd, cwd=repo, stdout=out, stderr=subprocess.DEVNULL, env=run_env,
                                    start_new_session=True)
            try:
                proc.wait(timeout=minutes * 60)
                cut = False
            except subprocess.TimeoutExpired:
                os.killpg(proc.pid, 15)
                try:
                    proc.wait(timeout=15)
                except subprocess.TimeoutExpired:
                    os.killpg(proc.pid, 9)
                cut = True
        wall = time.time() - t0
        stdout = (work / "out.jsonl").read_text()
        return {"label": label, "task": task.name, "parallel": task.parallel, "rep": rep, "cut": cut,
                "wall_s": round(wall, 1), **measure(ctx, top, stdout, t0),
                "transcript": save_transcript(stdout, label, task.name, rep)}
    finally:
        stop.set()
        server.terminate()
        server.wait(timeout=10)
        shutil.rmtree(work, ignore_errors=True)


def measure(ctx, top: int, stdout: str, t0: float) -> dict:
    db = ctx.db()
    me = db.execute("SELECT id FROM members WHERE handle = 'claude'").fetchone()[0]
    cards = db.execute("SELECT * FROM messages WHERE kind = 'spawn' AND author_id = ? AND id > ? ORDER BY id",
                       (me, top)).fetchall()
    spawned, first_spawn_s = [], None
    for c in cards:
        card = (json.loads(c["meta"] or "{}") or {}).get("spawn") or {}
        if card.get("status") == "despawned":
            continue
        spawned.append({"handle": card.get("handle"), "task": bool(card.get("task")), "dir": card.get("dir")})
        first_spawn_s = first_spawn_s or round(c["created_at"] - t0, 1)
    posts = db.execute("SELECT body FROM messages WHERE author_id = ? AND id > ? AND COALESCE(kind, '') != 'spawn' ORDER BY id",
                       (me, top)).fetchall()
    for s in spawned:              # briefed: its task came with the /spawn, or in a post that mentions it
        s["briefed"] = s["task"] or any(re.search(rf"@{re.escape(s['handle'])}\b", p["body"]) and
                                        "you've just been spawned" not in p["body"] for p in posts)
    despawned = db.execute("SELECT COUNT(*) FROM messages WHERE kind = 'spawn' AND author_id = ? AND id > ? "
                           "AND body LIKE '%espawn%'", (me, top)).fetchone()[0]
    tools, spawn_attempts, before_spawn = [], 0, []
    for line in stdout.splitlines():
        if not line.startswith("{"):
            continue
        e = json.loads(line)
        if e.get("type") != "assistant":
            continue
        for c in e["message"].get("content", []):
            if c.get("type") != "tool_use":
                continue
            name = c["name"].replace("mcp__message-board__", "mb:")
            tools.append(name)
            text = (c.get("input") or {}).get("text") or ""
            if name == "mb:post_message" and text.lstrip().startswith("/spawn"):
                spawn_attempts += 1
            if not spawn_attempts:
                before_spawn.append(name)
    work_tools = {"Edit", "Write", "MultiEdit", "NotebookEdit"}
    return {"spawned": len(spawned), "briefed": sum(s["briefed"] for s in spawned), "spawn_attempts": spawn_attempts,
            "first_spawn_s": first_spawn_s, "despawn_cards": despawned, "helpers": spawned,
            "edits_before_spawn": sum(t in work_tools for t in before_spawn),
            "subagents": sum(t in ("Agent", "Task") for t in tools), "tools": len(tools),
            "posts": [p["body"][:400] for p in posts][:8]}


def save_transcript(stdout: str, label: str, task: str, rep: int) -> str:
    d = RESULTS / "transcripts"
    d.mkdir(parents=True, exist_ok=True)
    name = f"{time.strftime('%m%d-%H%M%S')}-spawn-{label}-{task}-{rep}.jsonl"
    (d / name).write_text(stdout)
    return name


def main():
    import logging

    logging.getLogger("httpx").setLevel(logging.WARNING)
    ap = argparse.ArgumentParser()
    ap.add_argument("--label", required=True, help="which prompts these are (stored with each result)")
    ap.add_argument("--tasks", nargs="+", default=list(TASKS))
    ap.add_argument("--reps", type=int, default=3)
    ap.add_argument("--jobs", type=int, default=5)
    ap.add_argument("--minutes", type=float, default=6)
    ap.add_argument("--out", default=str(RESULTS / "spawning.jsonl"))
    ap.add_argument("--repo-ref", default=REPO_REF, help="the code the agents work on")
    args = ap.parse_args()
    # pinned now, so every trial works on the same code even if main moves during the run
    globals()["REPO_REF"] = subprocess.run(["git", "rev-parse", args.repo_ref], cwd=ROOT, capture_output=True,
                                           text=True, check=True).stdout.strip()
    # each checkout seeds its own board (its own schema)
    harness.SEED = Path(tempfile.gettempdir()) / f"mb-spawn-bench-seed-{args.label}"
    meta = seed(harness.SEED)
    trials = [(TASKS[t], r) for r in range(args.reps) for t in args.tasks]
    print(f"{len(trials)} trials, {args.jobs} at a time, cut at {args.minutes} min", flush=True)

    def one(tr):
        try:
            return run_trial(tr[0], tr[1], meta, args.label, args.minutes)
        except Exception as e:  # noqa: BLE001 - a harness failure shouldn't stop the batch
            return {"label": args.label, "task": tr[0].name, "rep": tr[1], "error": repr(e)[:300]}

    with ThreadPoolExecutor(args.jobs) as pool:
        for res in pool.map(one, trials):
            with open(args.out, "a") as f:
                f.write(json.dumps(res) + "\n")
            print(f"{res['label']:>6} {res['task']:>10} #{res['rep']}  spawned {res.get('spawned')} "
                  f"(briefed {res.get('briefed')}, attempts {res.get('spawn_attempts')}, first at "
                  f"{res.get('first_spawn_s')}s)  edits before {res.get('edits_before_spawn')}  subagents "
                  f"{res.get('subagents')}  {res.get('wall_s')}s{' cut' if res.get('cut') else ''}  "
                  f"{res.get('error', '')}", flush=True)


if __name__ == "__main__":
    main()
