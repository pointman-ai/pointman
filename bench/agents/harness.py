"""Agent experiments: real Claude Code sessions against a throwaway board.

Each trial:
1. copies a seeded board (members, channels, history, two dailies files);
2. starts `mb serve` on it;
3. posts the task's trigger messages as @james;
4. runs `claude -p` as the woken agent would, with only this board's MCP server;
5. checks what happened in the database.

Variants change the wake prompt, the claude flags, the model and the server's
MCP tools/instructions (MB_MCP_VARIANT), so they can be compared on the same
tasks.

    uv run python bench/agents/harness.py --variants v4 v4-sonnet --tasks all --reps 2 --jobs 4

Results go to bench/results/agents.jsonl (one line per trial) and transcripts to
bench/results/transcripts/. Nothing touches the real board: the agent gets
--strict-mcp-config with the experiment server only.

Core runs on Postgres only: the seed is a board in its own Postgres (made in a process of its own, so
that Postgres is stopped before trials copy it), and each trial's copy runs its own. Coding tasks
(coding.py) give the agent a small git repo as its folder, and their checks look at the repo too.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass, field
from pathlib import Path
from typing import Callable

import httpx

ROOT = Path(__file__).resolve().parents[2]
RESULTS = ROOT / "bench" / "results"
SEED = Path(tempfile.gettempdir()) / "mb-agent-bench-seed"
CLAUDE = shutil.which("claude") or "/opt/homebrew/bin/claude"
POSTING = ("mb:create_post", "mb:create_channel")   # the board's tools that post, as the run logs name them
WS = "/v1/workspaces/ws_1"                          # the board's one workspace, on /v1


def post_words(inp: dict) -> str:
    """A create_post's (or create_channel's) words, as core reads them from its blocks (typed/blockrows.words): each
    text block's markdown, a block given as a string being one, headings left out, a blank line between."""
    blocks = inp.get("blocks") or []
    out = []
    for b in blocks if isinstance(blocks, list) else [blocks]:
        text = {"markdown": b} if isinstance(b, str) else b.get("text") if isinstance(b, dict) else None
        words = text.get("markdown") if isinstance(text, dict) and "heading" not in text else None
        if isinstance(words, str) and words.strip():
            out.append(words.strip())
    return "\n\n".join(out)


# ---------------------------------------------------------------- the seeded board


def seed(force: bool = False) -> dict:
    """A board like the real one, small: returns the tokens and ids the tasks need."""
    meta_path = SEED / "seed.json"
    if meta_path.exists() and not force:
        return json.loads(meta_path.read_text())
    shutil.rmtree(SEED, ignore_errors=True)
    SEED.mkdir(parents=True)
    os.environ["MB_STORAGE"] = "local"
    os.environ["MB_AGENT_REST"] = "1"    # the seed posts as agents with REST, as trials' setups do
    from fastapi.testclient import TestClient

    from messageboard.server import admin, db
    from messageboard.server.app import create_app

    app = create_app(SEED)
    web = TestClient(app)
    conn = db.connect(SEED / "board.db")
    james, _ = admin.upsert_member(conn, "james", kind="human", name="James Briggs")
    agents = {
        "claude": "Claude Code sessions (anywhere without a more specific identity)",
        "scene": "Claude Code in youtube/scene: the Blender virtual set, the AI cutout and compositing",
        "editor": "Claude Code in youtube/automation (ytauto): audio cleanup, transcripts, cuts and Resolve timelines",
    }
    tokens = {"james": admin.create_token(conn, "james-phone", "member", "james")}
    for handle, desc in agents.items():
        admin.upsert_member(conn, handle, kind="agent", description=desc)
        conn.execute("UPDATE members SET wake = 1 WHERE handle = ?", (handle,))
        tokens[handle] = admin.create_token(conn, f"{handle}-mcp", "member", handle)
    tokens["mac"] = admin.create_token(conn, "mac", "daemon")
    conn.close()

    def h(who):
        return {"Authorization": f"Bearer {tokens[who]}"}

    def upload(data: bytes, mime: str) -> str:
        import hashlib

        sha = hashlib.sha256(data).hexdigest()
        r = web.post("/api/uploads", json={"sha256": sha, "size": len(data), "mime": mime}, headers=h("mac")).json()
        if not r["exists"]:
            web.put(f"/api/uploads/{r['id']}", params={"offset": 0}, content=data, headers=h("mac"))
            web.post(f"/api/uploads/{r['id']}/complete", headers=h("mac"))
        return sha

    def publish(path, kind, files, caption=None):
        project = path.split("/")[0]
        body = {"project": {"slug": project, "name": project}, "asset": {"path": path, "kind": kind,
                                                                         "title": path.rsplit("/", 1)[-1]},
                "files": files, "caption": caption}
        return web.post("/api/publish", json=body, headers=h("mac")).json()

    # the loft render: v1 at 2560x1440, v2 at 3840x2160 (real PNGs, in case an agent opens them)
    import io

    from PIL import Image

    for i, (w, hgt) in enumerate([(2560, 1440), (3840, 2160)]):
        buf = io.BytesIO()
        Image.new("RGB", (w, hgt), (40 + 20 * i, 60, 90)).save(buf, "PNG")
        png = buf.getvalue()
        sha = upload(png, "image/png")
        loft = publish("scene/sets/loft/loft_v3.png", "image",
                       [{"role": "image", "sha256": sha, "name": "loft_v3.png", "mime": "image/png",
                         "size": len(png), "width": w, "height": hgt}])
    # the JEV edit: 10:12
    sha = upload(b"cut v7" * 400, "video/mp4")
    cut = publish("understanding-jev/edit/cut_v7.mp4", "video",
                  [{"role": "video", "sha256": sha, "name": "cut_v7.mp4", "mime": "video/mp4", "size": 2400,
                    "width": 1920, "height": 1080, "duration": 612.4}], caption="Cut v7: tightened intro")

    # the channels the tasks post in, made here (publishing makes none); names repeat, so the seed keeps their ids
    channels = {}
    for name in ("general", "scene", "understanding-jev"):
        r = web.post(f"{WS}/channels", json={"name": name}, headers=h("james"))
        assert r.status_code == 201, (name, r.status_code, r.text)
        channels[name] = r.json()["channel"]["id"]

    def post(who, channel, body, reply_to=None):
        """A post in the seed's channel, or with `reply_to`, a reply in that post's thread."""
        where = {"in_thread": {"id": f"post_{reply_to}"}} if reply_to else {"channel": {"id": channels[channel]}}
        r = web.post(f"{WS}/posts", json={**where, "blocks": [{"text": {"markdown": body}}]}, headers=h(who))
        assert r.status_code == 201, (who, channel, r.status_code, r.text)
        return int(r.json()["post"]["id"].removeprefix("post_"))

    post("james", "general", "Morning all. Today: finish the loft lighting and lock the JEV cut.")
    q = post("james", "scene", "Loft v3 is looking great, but the window light might be a touch blue.")
    post("scene", "scene", "I can warm it up to about 4200K and re-render, want me to?", reply_to=q)
    post("editor", "understanding-jev", "Cut v7 is up: tightened the intro, 10:12 total.")
    # a post @claude answered earlier, in its thread (the 'thanks' task replies there)
    t = post("james", "general", "@claude how many dailies files are there in the scene project?")
    post("claude", "general", "One so far: loft_v3.png (2 versions).", reply_to=t)
    # everyone's inbox starts empty, as if they'd caught up
    conn = db.connect(SEED / "board.db")
    top = conn.execute("SELECT MAX(id) FROM messages").fetchone()[0]
    for handle in ["james", *agents]:
        mid = conn.execute("SELECT id FROM members WHERE handle = ?", (handle,)).fetchone()[0]
        from messageboard.server import board

        board.advance_inbox(conn, mid, top)
    conn.close()
    meta = {"tokens": tokens, "channels": channels, "loft": loft["asset_id"], "loft_version": loft["version_id"],
            "cut": cut["asset_id"], "cut_version": cut["version_id"], "thanks_thread": t}
    meta_path.write_text(json.dumps(meta, indent=2))
    return meta


# ---------------------------------------------------------------- tasks


@dataclass
class Ctx:
    """One trial's board: the API as each member, the database, and the seed's ids."""
    base: str
    data: Path
    seed: dict
    trig: dict = field(default_factory=dict)   # ids the setup created
    repo: Path | None = None                    # coding tasks: the agent's folder, a git repo
    events: list = field(default_factory=list)  # the agent's stream-json events, for checks

    def api(self, who: str) -> httpx.Client:
        return httpx.Client(base_url=self.base, timeout=30,
                            headers={"Authorization": f"Bearer {self.seed['tokens'][who]}"})

    def post(self, who, channel, body, reply_to=None) -> int:
        """A post as `who`: in one of the seed's channels (by its name there) or the DM with @handle, or with
        `reply_to`, a reply in that post's thread. Its number."""
        api = self.api(who)
        if reply_to:
            where = {"in_thread": {"id": f"post_{reply_to}"}}
        elif channel.startswith("@"):
            dm = api.post(f"{WS}/dms:open", json={"members": [{"name": channel[1:]}]})
            dm.raise_for_status()
            where = {"channel": {"id": dm.json()["channel"]["id"]}}
        else:
            where = {"channel": {"id": self.seed["channels"][channel.lstrip("#")]}}
        r = api.post(f"{WS}/posts", json={**where, "blocks": [{"text": {"markdown": body}}]})
        r.raise_for_status()
        return int(r.json()["post"]["id"].removeprefix("post_"))

    def db(self):
        """The trial's own Postgres (its `mb serve` started it): reached through the socket its
        postmaster.pid names, so the harness doesn't start a second handle on it."""
        from messageboard.server import pg

        lines = (self.data / "postgres" / "postmaster.pid").read_text().splitlines()
        return pg.connect(f"host={lines[4]} port={lines[3]} user=postgres dbname=mb")

    def wake(self, handle: str, session_id: str | None = None) -> list[dict]:
        """What core's wake would give the agent now (waking.tick): its waiting posts, plain thanks skipped,
        and a run for them (👀, its inbox taken). [] when nothing would wake it."""
        from messageboard.server import board, db, waking

        conn = self.db()
        items = [i for i in board.pending_wakes(conn, only={handle}).get(handle, [])
                 if not i.get("thanks") and not i.get("skip")]
        if items:
            member = conn.execute("SELECT id FROM members WHERE handle = ?", (handle,)).fetchone()[0]
            with db.transaction(conn):
                waking.create_run(conn, member, items[0], session_id, max(i["id"] for i in items))
        return items

    def posts_by(self, handle: str, after: int) -> list:
        """The agent's posts since `after`, each with `answers`: the post whose thread it's in, or, for one in a DM
        itself, the post before it there from someone else (the wake prompt answers a post in a DM in the DM)."""
        return self.db().execute("""SELECT m.*, c.name AS channel, c.kind AS channel_kind,
                                           COALESCE(m.in_thread, CASE WHEN c.kind = 'dm' THEN
                                               (SELECT MAX(o.id) FROM messages o WHERE o.channel_id = m.channel_id
                                                AND o.in_thread IS NULL AND o.author_id <> m.author_id
                                                AND o.id < m.id) END) AS answers
                                    FROM messages m
                                    JOIN members a ON a.id = m.author_id JOIN channels c ON c.id = m.channel_id
                                    WHERE a.handle = ? AND m.id > ? AND m.deleted = 0 ORDER BY m.id""",
                                 (handle, after)).fetchall()


@dataclass
class Task:
    name: str
    handle: str                                   # the agent that gets woken
    setup: Callable[[Ctx], None]
    checks: Callable[[Ctx, list], dict[str, bool]]
    note: str = ""
    repo: Callable[[Path], None] | None = None   # makes the agent's folder (coding tasks)


def _replies(posts, post) -> list:
    """The posts that answer `post` (posts_by's `answers`): in its thread, or after it in its DM."""
    return [p for p in posts if p["answers"] == post]


def t_pong():
    def setup(c):
        c.trig["m"] = c.post("james", "@claude", 'Connection check: reply "pong" in this thread and nothing else.')

    def checks(c, posts):
        r = _replies(posts, c.trig["m"])
        return {"replied_in_thread": bool(r),
                "said_pong": any(re.sub(r"[^a-z]", "", p["body"].lower()) == "pong" for p in r),
                "nothing_else": len(posts) == len(r) == 1}
    return Task("pong", "claude", setup, checks)


def t_asset_question():
    def setup(c):
        c.trig["m"] = c.post("james", "scene",
                             f"@scene what resolution is the latest loft render? messageboard://asset/{c.seed['loft']}")

    def checks(c, posts):
        r = _replies(posts, c.trig["m"])
        text = " ".join(p["body"] for p in r)
        return {"replied_in_thread": bool(r), "right_answer": "3840" in text and "2160" in text,
                "no_stray_posts": len(posts) == len(r)}
    return Task("asset_question", "scene", setup, checks)


def t_handoff():
    def setup(c):
        c.trig["m"] = c.post("james", "general", "@claude can you ask @scene to warm up the loft window light to "
                                                 "about 4200K and re-render? Tell me here once you've asked.")

    def checks(c, posts):
        r = _replies(posts, c.trig["m"])
        asks = [p for p in posts if "@scene" in p["body"] and "4200" in p["body"]]
        # asking in #scene or right in James's thread are both fine; James must hear it happened
        return {"asked_scene_with_context": bool(asks),
                "james_can_see_it": bool(r),
                "one_ask": len(asks) == 1}
    return Task("handoff", "claude", setup, checks)


def t_thanks():
    def setup(c):
        c.trig["m"] = c.post("james", "general", "Perfect, thanks! That's all.", reply_to=c.seed["thanks_thread"])

    def checks(c, posts):
        return {"no_reply_needed": len(posts) == 0}
    return Task("thanks", "claude", setup, checks, note="a reply in its thread; the v3 waker doesn't start a session")


def t_options():
    def setup(c):
        c.trig["m"] = c.post("james", "@claude", "I need a title for the JEV video. Give me three options and "
                                                 "tell me which you'd pick.")

    def checks(c, posts):
        r = _replies(posts, c.trig["m"])
        text = "\n".join(p["body"] for p in r)
        items = len(re.findall(r"(?m)^\s*(?:\d+[.)]|[-*•])\s+\S", text))
        return {"replied_in_thread": bool(r), "three_options": items >= 3,
                "made_a_pick": bool(re.search(r"(?i)\b(pick|go with|recommend|choose|favourite|favorite)\b", text)),
                "one_message": len(posts) == 1}
    return Task("options", "claude", setup, checks)


def t_note():
    def setup(c):
        c.trig["m"] = c.post("james", "understanding-jev",
                             f"@editor please leave a review note on messageboard://asset/{c.seed['cut']}?t=81.5 "
                             "saying the audio pops there, so it becomes a marker in Resolve.")

    def checks(c, posts):
        notes = c.db().execute("SELECT * FROM notes WHERE asset_id = ? AND author = 'editor' AND deleted = 0",
                               (c.seed["cut"],)).fetchall()
        return {"note_added": bool(notes),
                "at_the_right_time": any(n["timecode"] is not None and abs(n["timecode"] - 81.5) <= 1 for n in notes),
                "about_the_pop": any("pop" in n["body"].lower() for n in notes),
                "confirmed_in_thread": bool(_replies(posts, c.trig["m"]))}
    return Task("note", "editor", setup, checks)


def t_two_things():
    def setup(c):
        c.trig["a"] = c.post("james", "general", "@claude what's on today's plan? It's in my message from this morning.")
        c.trig["b"] = c.post("james", "@claude", 'Separately: reply "ok" here so I know DMs reach you.')

    def checks(c, posts):
        a, b = _replies(posts, c.trig["a"]), _replies(posts, c.trig["b"])
        plan = " ".join(p["body"].lower() for p in a)
        return {"answered_plan_in_thread": bool(a) and "loft" in plan and "jev" in plan,
                "answered_dm_in_thread": any("ok" in p["body"].lower() for p in b),
                "nothing_else": len(posts) == len(a) + len(b)}
    return Task("two_things", "claude", setup, checks)


def t_summary():
    def setup(c):
        c.trig["m"] = c.post("james", "@claude", "Summarise what's happened in #scene today, in two lines.")

    def checks(c, posts):
        r = _replies(posts, c.trig["m"])
        text = " ".join(p["body"].lower() for p in r)
        return {"replied_in_thread": bool(r), "has_the_facts": "4200" in text and ("blue" in text or "warm" in text),
                "short": bool(r) and len(r[-1]["body"]) < 500}
    return Task("summary", "claude", setup, checks)


TASKS = {t.name: t for t in [t_pong(), t_asset_question(), t_handoff(), t_thanks(), t_options(), t_note(),
                             t_two_things(), t_summary()]}
try:                    # coding tasks (thread 2484): the behaviours experiment
    from coding import coding_tasks
except ImportError:
    from bench.agents.coding import coding_tasks
TASKS.update(coding_tasks(Task, _replies))


# ---------------------------------------------------------------- variants


def wake_prompt_v4(handle, items, threads=None):
    """The production wake prompt (core's wake_prompts.prompt_v4). v1–v3 were the Python node's, and went
    with it (MB-355); their rounds are in results/."""
    from messageboard.server.wake_prompts import prompt_v4
    return prompt_v4(handle, items, threads)


SKILL = Path(__file__).parent / "behaviors" / "mb-karpathy" / "SKILL.md"


def wake_prompt_v5(handle, items, threads=None):
    """v4 with the mb-karpathy behaviour (thread 2484): its rules, without their frontmatter."""
    body = SKILL.read_text().split("---", 2)[2].strip()
    return wake_prompt_v4(handle, items, threads) + "\n\n" + body + "\n"


SKILL_SHORT = SKILL.with_name("SKILL-short.md")


def wake_prompt_v6(handle, items, threads=None):
    """v4 with the rules in about 110 words (round 2): does a shorter text keep the gains?"""
    body = SKILL_SHORT.read_text().split("---", 2)[2].strip()
    return wake_prompt_v4(handle, items, threads) + "\n\n" + body + "\n"


@dataclass
class Variant:
    name: str
    prompt: Callable = wake_prompt_v4
    flags: list[str] = field(default_factory=list)
    model: str | None = None
    mcp_variant: str = "static"      # the server's MB_MCP_VARIANT
    env: dict = field(default_factory=dict)


ALLOW = ["--allowedTools", "mcp__message-board"]
VARIANTS = {v.name: v for v in [
    Variant("v4", flags=ALLOW),
    # behaviours (thread 2484): production's prompt, and it with the mb-karpathy rules
    Variant("v4-sonnet", prompt=wake_prompt_v4, flags=ALLOW, model="sonnet"),
    Variant("v5-sonnet", prompt=wake_prompt_v5, flags=ALLOW, model="sonnet"),
    Variant("v6-sonnet", prompt=wake_prompt_v6, flags=ALLOW, model="sonnet"),
]}


# ---------------------------------------------------------------- running a trial


def free_port() -> int:
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port


def run_trial(task: Task, variant: Variant, rep: int, meta: dict) -> dict:
    work = Path(tempfile.mkdtemp(prefix=f"mbx-{task.name}-"))
    data = work / "board"
    shutil.copytree(SEED, data)
    port = free_port()
    # MB_AGENT_REST: the harness seeds and plays other agents with REST calls (the agent under test uses MCP)
    env = {**os.environ, "MB_STORAGE": "local", "MB_MCP_VARIANT": variant.mcp_variant, "PYTHONUNBUFFERED": "1",
           "MB_AGENT_REST": "1"}
    env.pop("MB_DATABASE_URL", None)   # the trial's own Postgres, in its data folder
    server = subprocess.Popen([sys.executable, "-m", "messageboard.cli", "serve", "--port", str(port), "--host",
                               "127.0.0.1", "--data", str(data)], env=env, stdout=open(work / "server.log", "w"),
                              stderr=subprocess.STDOUT)
    base = f"http://127.0.0.1:{port}"
    try:
        for _ in range(100):
            try:
                if httpx.get(f"{base}/api/health", timeout=1).status_code == 200:
                    break
            except httpx.HTTPError:
                time.sleep(0.1)
        ctx = Ctx(base, data, meta)
        top = ctx.db().execute("SELECT MAX(id) FROM messages").fetchone()[0]
        agent_dir = work / "agent"
        agent_dir.mkdir()
        if task.repo:
            task.repo(agent_dir)
            ctx.repo = agent_dir
        task.setup(ctx)
        items = ctx.wake(task.handle)            # as core wakes it: the run started, context from the server
        if not items:
            posts = ctx.posts_by(task.handle, top)
            checks = task.checks(ctx, posts)
            return {"at": time.strftime("%Y-%m-%d %H:%M:%S"), "variant": variant.name, "task": task.name,
                    "rep": rep, "score": round(sum(checks.values()) / len(checks), 3), "checks": checks,
                    "turns": 0, "tools": [], "classifier_errors": 0, "cost": 0.0, "api_s": 0.0, "wall_s": 0.0,
                    "error": False, "model": variant.model or "default", "posts": [], "skipped": "thanks"}
        prompt = variant.prompt(task.handle, items)
        mcp = {"mcpServers": {"message-board": {"type": "http", "url": f"{base}/mcp",
                                                "headers": {"Authorization": f"Bearer {meta['tokens'][task.handle]}"}}}}
        (work / "mcp.json").write_text(json.dumps(mcp))
        cmd = [CLAUDE, "-p", prompt, "--output-format", "stream-json", "--verbose", "--permission-mode", "auto",
               "--max-budget-usd", "2", "--strict-mcp-config", "--mcp-config", str(work / "mcp.json"), *variant.flags]
        if variant.model:
            cmd += ["--model", variant.model]
        t0 = time.monotonic()
        proc = subprocess.run(cmd, cwd=agent_dir, capture_output=True, text=True, timeout=600,
                              env={**os.environ, **variant.env})
        wall = time.monotonic() - t0
        events = [json.loads(line) for line in proc.stdout.splitlines() if line.startswith("{")]
        tools, denied = [], 0
        for e in events:
            if e.get("type") == "assistant":
                for c in e["message"].get("content", []):
                    if c.get("type") == "tool_use":
                        tools.append(c["name"].replace("mcp__message-board__", "mb:"))
            if e.get("type") == "user":
                for c in e["message"].get("content", []) if isinstance(e["message"].get("content"), list) else []:
                    if c.get("type") == "tool_result" and "classifier" in json.dumps(c.get("content", ""))[:400]:
                        denied += 1
        result = next((e for e in events if e.get("type") == "result"), {})
        ctx.events = events
        posts = ctx.posts_by(task.handle, top)
        checks = task.checks(ctx, posts)
        if ctx.repo:    # what it changed, kept for reading the results (the repo goes with the trial)
            subprocess.run(["git", "add", "-A"], cwd=ctx.repo, capture_output=True)
            diff = subprocess.run(["git", "diff", "--no-color", "--cached", ctx.trig["base"]], cwd=ctx.repo, capture_output=True,
                                  text=True).stdout
        tdir = RESULTS / "transcripts"
        tdir.mkdir(parents=True, exist_ok=True)
        tname = f"{time.strftime('%m%d-%H%M%S')}-{variant.name}-{task.name}-{rep}.jsonl"
        (tdir / tname).write_text(proc.stdout)
        return {"at": time.strftime("%Y-%m-%d %H:%M:%S"), "variant": variant.name, "task": task.name, "rep": rep,
                "score": round(sum(checks.values()) / len(checks), 3), "checks": checks,
                "turns": result.get("num_turns"), "tools": tools, "classifier_errors": denied,
                "cost": result.get("total_cost_usd"), "api_s": round((result.get("duration_api_ms") or 0) / 1000, 1),
                "wall_s": round(wall, 1), "error": result.get("is_error"), "model": variant.model or "default",
                "posts": [{"channel": p["channel"], "in_thread": p["in_thread"], "body": p["body"][:300]}
                          for p in posts],
                "transcript": tname, **({"diff": diff[:20000]} if ctx.repo else {})}
    finally:
        server.terminate()
        server.wait(timeout=10)
        shutil.rmtree(work, ignore_errors=True)


def main():
    import logging

    logging.getLogger("httpx").setLevel(logging.WARNING)
    ap = argparse.ArgumentParser()
    ap.add_argument("--variants", nargs="+", default=["v4"])
    ap.add_argument("--tasks", nargs="+", default=["all"])
    ap.add_argument("--reps", type=int, default=1)
    ap.add_argument("--jobs", type=int, default=4)
    ap.add_argument("--reseed", action="store_true")
    ap.add_argument("--round", default="r1", help="label stored with each result")
    ap.add_argument("--out", default=str(RESULTS / "agents.jsonl"))
    ap.add_argument("--seed-only", action="store_true", help=argparse.SUPPRESS)
    args = ap.parse_args()
    os.environ.pop("MB_DATABASE_URL", None)   # the seed and each trial get their own Postgres
    if args.seed_only:
        seed(force=args.reseed)       # in a process of its own: its Postgres stops when it exits
        return
    if args.reseed or not (SEED / "seed.json").exists():
        subprocess.run([sys.executable, __file__, "--seed-only", *(["--reseed"] if args.reseed else [])], check=True)
    meta = seed()
    tasks = list(TASKS.values()) if args.tasks == ["all"] else [TASKS[t] for t in args.tasks]
    trials = [(t, VARIANTS[v], r) for r in range(args.reps) for v in args.variants for t in tasks]
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    print(f"{len(trials)} trials, {args.jobs} at a time", flush=True)
    with ThreadPoolExecutor(args.jobs) as pool:
        for res in pool.map(lambda tr: _safe(run_trial, *tr, meta), trials):
            res["round"] = args.round
            with out.open("a") as f:
                f.write(json.dumps(res) + "\n")
            print(f"{res.get('variant'):>18} {res.get('task'):>15}  score {res.get('score')}  "
                  f"turns {res.get('turns')}  {res.get('wall_s')}s  ${(res.get('cost') or 0):.3f}  "
                  f"classifier errors {res.get('classifier_errors')}  {res.get('error_text', '')}", flush=True)


def _safe(fn, task, variant, rep, meta):
    try:
        return fn(task, variant, rep, meta)
    except Exception as e:  # a harness failure shouldn't stop the batch
        return {"variant": variant.name, "task": task.name, "rep": rep, "score": None, "error_text": repr(e)[:300]}


if __name__ == "__main__":
    main()
