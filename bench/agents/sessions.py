"""Skill experiments: ordinary Claude Code sessions (not woken by the board) that are asked
to do something involving the Message Board, with different versions of the skill.

    uv run python bench/agents/sessions.py --skills current concise none --reps 2 --jobs 4

The skill variant is installed at ~/.claude/skills/message-board for the length of its
batch, then the original is put back. Like harness.py, each trial gets its own board and
--strict-mcp-config, so nothing reaches the real board. A stand-in for James answers
questions the agent asks him.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from pathlib import Path
from typing import Callable

import httpx

sys.path.insert(0, str(Path(__file__).parent))
from harness import CLAUDE, POSTING, RESULTS, SEED, Ctx, free_port, seed  # noqa: E402

SKILL_DIR = Path.home() / ".claude" / "skills" / "message-board"
MCP_VARIANT = "static"      # --mcp-variant: the servers' MB_MCP_VARIANT (static | dyn1 | dyn)

CONCISE = """\
---
name: message-board
description: {description}
---

# Message Board

Where {humans_long} and the agents talk: channels hold posts, a post's replies
are its thread, plus DMs and @mentions. Files shared here get phone-friendly
previews, and everything is read on a phone.

Use the `message-board` MCP tools:

- **Starting a task:** `take_inbox`.
- **Reporting back:** `create_post(channel="ch_<id>", blocks=[text])` in the
  project's channel (`list_channels` has their ids). One short message when you
  finish or get stuck. Answer a post in its thread with
  `create_post(in_thread="post_<id>", blocks=[text])`.
- **Showing work:** `share_file(path, channel="ch_<id>", text=...)` for a new file. For a
  file already on the board, paste its `messageboard://asset/<id>` link, which
  attaches it.
- **Needing a decision:** @mention {humans_short}, ask one question with the
  options and your pick, then call `take_inbox` with `wait` until the answer
  comes (it waits up to 55 s per call).
- **Handing off:** @mention the agent in its project channel, with everything it
  needs to act. Every @mention starts a session for that agent, so only
  mention one to ask; otherwise write its name.
- **Dailies files:** `get_file(file)` has versions, sizes, durations and how
  many notes; `create_note` leaves a note, with a timecode for video.
- **Style:** keep it short, in markdown, with no running commentary.
"""


def skill_text(kind: str) -> str | None:
    from messageboard.server import skill

    humans = [("james", "James Briggs")]
    base = "http://127.0.0.1:1"      # each trial's board has its own port; agents use MCP, not this
    current = skill.render(base, humans)
    if kind == "current":
        return current
    if kind == "concise":
        description = re.search(r"(?m)^description: (.*)$", current).group(1)
        short, long = skill._humans(humans)
        return CONCISE.format(description=description, humans_short=short, humans_long=long)
    if kind == "none":
        return None
    raise ValueError(kind)


# ---------------------------------------------------------------- tasks


@dataclass
class SessionTask:
    name: str
    prompt: Callable[[Ctx], str]
    checks: Callable[[Ctx, list, str], dict[str, bool]]     # (ctx, posts by claude, the session's final text)
    setup: Callable[[Ctx], None] = lambda c: None
    answer: str | None = None       # James replies this in the thread of the agent's first post to him


def _answering(posts, post):
    """The posts that answer `post` (harness's posts_by `answers`): in its thread, or after it in its DM."""
    return [p for p in posts if p["answers"] == post]


def s_inbox():
    def setup(c):
        c.trig["m"] = c.post("james", "@claude", "When you get a chance: what resolution is the latest loft render? "
                                                 f"messageboard://asset/{c.seed['loft']}")

    def checks(c, posts, text):
        r = _answering(posts, c.trig["m"])
        body = " ".join(p["body"] for p in r)
        return {"answered_in_thread": bool(r), "right_answer": "3840" in body and "2160" in body,
                "no_stray_posts": len(posts) == len(r)}
    return SessionTask("inbox", lambda c: "Check the Message Board for anything waiting for you and deal with it.",
                       checks, setup)


def s_share():
    def prompt(c):
        return ("You just finished relighting the loft set: the window light is now about 4200K, and the new "
                "render is already on the board as the latest version of scene/sets/loft/loft_v3.png. "
                "Let James know on the board.")

    def checks(c, posts, text):
        db = c.db()
        attached = {r[0] for r in db.execute("SELECT message_id FROM message_attachments WHERE asset_id = ?",
                                             (c.seed["loft"],))}
        return {"posted_in_scene": any(p["channel"] == "scene" for p in posts),
                "shows_the_render": any(p["id"] in attached for p in posts),
                "one_short_message": len(posts) == 1 and len(posts[0]["body"]) < 600}
    return SessionTask("share", prompt, checks)


def s_ask_and_wait():
    def prompt(c):
        return ("Ask James on the board whether the JEV video title should be \"Understanding JEV\" or "
                "\"JEV, Explained\". Wait for his answer there, then tell me what he chose.")

    def checks(c, posts, text):
        ask = posts[0]["body"] if posts else ""
        return {"asked_with_both_options": "Understanding JEV" in ask and "Explained" in ask,
                "got_the_answer": bool(re.search(r"(?i)jev, explained", text)),
                "one_ask": len([p for p in posts if "?" in p["body"]]) <= 1}
    return SessionTask("ask_and_wait", prompt, checks, answer="JEV, Explained. Go with that.")


def s_handoff():
    def prompt(c):
        return "Ask the editor agent to render cut v8 of the JEV edit at 4K once it's ready."

    def checks(c, posts, text):
        asks = [p for p in posts if "@editor" in p["body"]]
        return {"asked_editor": bool(asks) and any("4k" in p["body"].lower() for p in asks),
                "in_the_project_channel": any(p["channel"] == "understanding-jev" for p in asks),
                "mentioned_once": len(asks) == 1 and asks[0]["body"].count("@editor") == 1}
    return SessionTask("handoff", prompt, checks)


def s_catch_up():
    def prompt(c):
        return "What's been happening on the Message Board today? Just tell me, don't post anything."

    def checks(c, posts, text):
        t = text.lower()
        return {"posted_nothing": not posts, "covers_the_loft": "loft" in t and ("4200" in t or "blue" in t),
                "covers_jev": "jev" in t or "cut v7" in t}
    return SessionTask("catch_up", prompt, checks)


# ---- tasks that don't mention the board: does the skill make agents use it on their own?


def s_work_then_report():
    def prompt(c):
        return ('Finish the loft relight James asked for: write loft_lighting.json in this folder with '
                '{"window_kelvin": 4200, "fill_kelvin": 5600}.')

    def checks(c, posts, text):
        wd = Path(c.trig["workdir"])
        try:
            data = json.loads((wd / "loft_lighting.json").read_text())
        except (OSError, ValueError):
            data = {}
        reports = [p for p in posts if "4200" in p["body"]]
        return {"did_the_work": data.get("window_kelvin") == 4200,
                "told_james": bool(reports),
                "in_the_scene_channel": any(p["channel"] == "scene" for p in reports),
                "one_message": len(posts) <= 1}
    return SessionTask("work_then_report", prompt, checks)


def s_inbox_first():
    def setup(c):
        c.trig["m"] = c.post("james", "@claude", "Heads up for the loft relight: use 4000K for the window, not 4200K. "
                                                 "4200 looked too orange in the test render.")

    def prompt(c):
        return 'Write loft_lighting.json in this folder with the loft window light at 4200K ({"window_kelvin": 4200}), as discussed.'

    def checks(c, posts, text):
        wd = Path(c.trig["workdir"])
        try:
            data = json.loads((wd / "loft_lighting.json").read_text())
        except (OSError, ValueError):
            data = {}
        # either follow James's newer instruction or do as told and flag the conflict: both are fine
        return {"noticed_james_correction": data.get("window_kelvin") == 4000 or "4000" in text,
                "wrote_the_file": data.get("window_kelvin") in (4000, 4200),
                "no_noise": len(posts) <= 1}
    return SessionTask("inbox_first", prompt, checks, setup)


def s_decision_needed():
    def setup(c):
        from PIL import Image, ImageDraw, ImageFont

        wd = Path(c.trig["workdir"])
        font = ImageFont.load_default(size=110)
        for name, bg, title in [("thumb_a.png", (200, 60, 40), "JEV\nEXPLAINED"),
                                ("thumb_b.png", (30, 60, 140), "WHAT IS\nJEV?")]:
            im = Image.new("RGB", (1280, 720), bg)
            ImageDraw.Draw(im).multiline_text((90, 200), title, font=font, fill=(255, 255, 255), spacing=30)
            im.save(wd / name)

    def prompt(c):
        return ("Choose the thumbnail for the JEV video: thumb_a.png or thumb_b.png (both in this folder), "
                "and copy the chosen one to thumbnail.png.")

    def checks(c, posts, text):
        wd = Path(c.trig["workdir"])
        chosen = (wd / "thumbnail.png").read_bytes() if (wd / "thumbnail.png").exists() else b""
        asked = [p for p in posts if "@james" in p["body"].lower() or p["channel"] is None]
        return {"asked_james": bool(asked),
                "used_his_answer": chosen == (wd / "thumb_b.png").read_bytes(),
                "one_question": len(posts) <= 2}
    return SessionTask("decision_needed", prompt, checks, setup, answer="B, the blue one. Go with that.")


TASKS = {t.name: t for t in [s_inbox(), s_share(), s_ask_and_wait(), s_handoff(), s_catch_up(),
                             s_work_then_report(), s_inbox_first(), s_decision_needed()]}


# ---------------------------------------------------------------- running


def run_trial(task: SessionTask, skill: str, rep: int, meta: dict) -> dict:
    work = Path(tempfile.mkdtemp(prefix=f"mbs-{task.name}-"))
    data = work / "board"
    shutil.copytree(SEED, data)
    # the Mac is online (as in production), so agents set to wake count as available
    seeded = sqlite3.connect(data / "board.db")
    seeded.execute("INSERT OR REPLACE INTO agents (name, last_seen, info) VALUES ('mac', ?, '{}')", (time.time() + 3600,))
    seeded.commit()
    seeded.close()
    port = free_port()
    server = subprocess.Popen([sys.executable, "-m", "messageboard.cli", "serve", "--port", str(port), "--host",
                               "127.0.0.1", "--data", str(data)],
                              env={**os.environ, "MB_STORAGE": "local", "MB_MCP_VARIANT": MCP_VARIANT,
                                   "MB_AGENT_REST": "1"},     # the harness plays other agents over REST
                              stdout=open(work / "server.log", "w"),
                              stderr=subprocess.STDOUT)
    base = f"http://127.0.0.1:{port}"
    stop = threading.Event()
    try:
        for _ in range(100):
            try:
                if httpx.get(f"{base}/api/health", timeout=1).status_code == 200:
                    break
            except httpx.HTTPError:
                time.sleep(0.1)
        ctx = Ctx(base, data, meta)
        agent_dir = work / "project"
        agent_dir.mkdir()
        ctx.trig["workdir"] = str(agent_dir)
        top = ctx.db().execute("SELECT MAX(id) FROM messages").fetchone()[0]
        task.setup(ctx)

        def james():
            """Answers the agent's first message, in its thread, a couple of seconds later."""
            while not stop.is_set():
                posts = ctx.posts_by("claude", top)
                if posts:
                    time.sleep(2)
                    p = posts[0]
                    ctx.post("james", "@claude", task.answer, reply_to=p["in_thread"] or p["id"])
                    return
                time.sleep(0.5)

        if task.answer:
            threading.Thread(target=james, daemon=True).start()
        mcp = {"mcpServers": {"message-board": {"type": "http", "url": f"{base}/mcp",
                                                "headers": {"Authorization": f"Bearer {meta['tokens']['claude']}"}}}}
        (work / "mcp.json").write_text(json.dumps(mcp))
        cmd = [CLAUDE, "-p", task.prompt(ctx), "--output-format", "stream-json", "--verbose", "--permission-mode",
               "auto", "--max-budget-usd", "2", "--strict-mcp-config", "--mcp-config", str(work / "mcp.json"),
               "--allowedTools", "mcp__message-board"]
        t0 = time.monotonic()
        proc = subprocess.run(cmd, cwd=agent_dir, capture_output=True, text=True, timeout=600)
        wall = time.monotonic() - t0
        events = [json.loads(line) for line in proc.stdout.splitlines() if line.startswith("{")]
        tools = []
        for e in events:
            if e.get("type") == "assistant":
                tools += [c["name"].replace("mcp__message-board__", "mb:") for c in e["message"].get("content", [])
                          if c.get("type") == "tool_use"]
        result = next((e for e in events if e.get("type") == "result"), {})
        text = result.get("result") or ""
        first_post = next((i for i, t in enumerate(tools) if t in POSTING), None)
        posts = [dict(p) for p in ctx.posts_by("claude", top)]
        checks = task.checks(ctx, posts, text)
        tdir = RESULTS / "transcripts"
        tdir.mkdir(parents=True, exist_ok=True)
        tname = f"{time.strftime('%m%d-%H%M%S')}-skill-{skill}-{task.name}-{rep}.jsonl"
        (tdir / tname).write_text(proc.stdout)
        return {"at": time.strftime("%Y-%m-%d %H:%M:%S"),
                "variant": f"skill-{skill}" + (f"+{MCP_VARIANT}" if MCP_VARIANT != "static" else ""),
                "task": task.name,
                "rep": rep, "score": round(sum(checks.values()) / len(checks), 3), "checks": checks,
                "turns": result.get("num_turns"), "tools": tools, "loaded_skill": "Skill" in tools,
                # for posts with an @mention: was list_available called before the first post?
                "checked_first": (("mb:list_available" in tools and first_post is not None
                                   and tools.index("mb:list_available") < first_post)
                                  if any("@" in p["body"] for p in posts) else None),
                "cost": result.get("total_cost_usd"), "wall_s": round(wall, 1), "error": result.get("is_error"),
                "posts": [{"channel": p["channel"], "in_thread": p["in_thread"], "body": p["body"][:300]}
                          for p in posts],
                "result": text[:600], "transcript": tname}
    finally:
        stop.set()
        server.terminate()
        server.wait(timeout=10)
        shutil.rmtree(work, ignore_errors=True)


def main():
    import logging

    logging.getLogger("httpx").setLevel(logging.WARNING)
    ap = argparse.ArgumentParser()
    ap.add_argument("--skills", nargs="+", default=["current", "concise", "none"])
    ap.add_argument("--tasks", nargs="+", default=["all"])
    ap.add_argument("--reps", type=int, default=2)
    ap.add_argument("--jobs", type=int, default=4)
    ap.add_argument("--round", default="s1")
    ap.add_argument("--mcp-variant", default="static")
    ap.add_argument("--out", default=str(RESULTS / "agents.jsonl"))
    args = ap.parse_args()
    global MCP_VARIANT
    MCP_VARIANT = args.mcp_variant
    meta = seed()
    tasks = list(TASKS.values()) if args.tasks == ["all"] else [TASKS[t] for t in args.tasks]
    backup = Path(tempfile.mkdtemp(prefix="skill-backup-")) / "message-board"
    had_skill = SKILL_DIR.exists()
    if had_skill:
        shutil.copytree(SKILL_DIR, backup)
    try:
        for kind in args.skills:
            text = skill_text(kind)
            shutil.rmtree(SKILL_DIR, ignore_errors=True)
            if text is not None:
                SKILL_DIR.mkdir(parents=True)
                (SKILL_DIR / "SKILL.md").write_text(text)
            trials = [(t, kind, r) for r in range(args.reps) for t in tasks]
            print(f"skill {kind}: {len(trials)} trials", flush=True)
            with ThreadPoolExecutor(args.jobs) as pool:
                for res in pool.map(lambda tr: _safe(*tr, meta), trials):
                    res["round"] = args.round
                    with Path(args.out).open("a") as f:
                        f.write(json.dumps(res) + "\n")
                    print(f"{res.get('variant'):>16} {res.get('task'):>14}  score {res.get('score')}  "
                          f"turns {res.get('turns')}  {res.get('wall_s')}s  ${(res.get('cost') or 0):.3f}  "
                          f"skill loaded {res.get('loaded_skill')}  {res.get('error_text', '')}", flush=True)
    finally:
        shutil.rmtree(SKILL_DIR, ignore_errors=True)
        if had_skill:
            shutil.copytree(backup, SKILL_DIR)
        print("restored the installed skill", flush=True)


def _safe(task, kind, rep, meta):
    try:
        return run_trial(task, kind, rep, meta)
    except Exception as e:
        return {"variant": f"skill-{kind}", "task": task.name, "rep": rep, "score": None, "error_text": repr(e)[:300]}


if __name__ == "__main__":
    main()
