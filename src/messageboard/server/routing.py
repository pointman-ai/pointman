"""Which agent a person's post with no @mention wakes (thread 868). The rules decide since 7 Oct
(James, [3843], after a week in shadow, [3838]): continuing your own post that @mentioned agents,
them; otherwise the last agent to post in the thread. When they find no one, every agent in the
thread wakes, as before (`wakes`).

For each such post (not a DM: those go to the other member; not a /command), routing_log records,
side by side, the data for the "who answers" benchmark:
- today: every agent that has posted in the thread (who woke before the rules);
- rules: what wakes now;
- model: GLiNER2.5-Decide's pick from the thread's agents (or the channel's, in a thread with none),
  by their profile descriptions, with every candidate's score (the router service, deploy/router).
Nothing logged here changes who wakes. On the board's own history the rules, with the model only
where they find no one, were right on 97% of posts at 1.0 wake a post, against today's 95% at 2.25
(bench/routing). The logs are the data to confirm that, fit a threshold for waking a second agent,
and label for fine-tuning.
"""

from __future__ import annotations

import json
import logging
import re

import httpx

from . import db, names

log = logging.getLogger("messageboard.routing")

MENTION = re.compile(r"(?<![\w@/.`])@([a-z0-9][a-z0-9_-]*)")
CHANNEL_RECENT = 300        # a thread with no agents yet: candidates are the agents among the channel's last posts


def wakeable(conn) -> dict[str, dict]:
    """Agents a post can wake (on a wake list, not despawned), not the machines' own members."""
    machines = {r[0] for r in conn.execute("SELECT member_id FROM tokens WHERE role IN ('daemon', 'agent')")}
    rows = conn.execute(f"SELECT *, {names.member_machines()} FROM members WHERE kind = 'agent' AND wake = 1 AND despawned_at IS NULL").fetchall()
    return {r["handle"]: dict(r) for r in rows if r["id"] not in machines}


def describe(member: dict) -> str:
    return " ".join((member.get("description") or member["handle"]).split())[:220]


def plan(conn, message_id: int) -> dict | None:
    """What routing would consider for a post: None if it's not one routing decides (a mention, a DM,
    an agent's post, a command)."""
    m = conn.execute("SELECT * FROM messages WHERE id = ?", (message_id,)).fetchone()
    if m is None or m["deleted"] or m["kind"] != "message" or (m["body"] or "").lstrip().startswith("/"):
        return None
    if {"pin", "spawn", "github_watch"} & set(db.loads(m["meta"], {}) or {}):   # what a /pin, /spawn, /github posted
        return None
    author = conn.execute(f"SELECT *, {names.member_machines()} FROM members WHERE id = ?",
                          (m["author_id"],)).fetchone()
    channel = conn.execute("SELECT * FROM channels WHERE id = ?", (m["channel_id"],)).fetchone()
    if author["kind"] != "human" or channel["kind"] == "dm":
        return None
    if conn.execute("SELECT 1 FROM mentions WHERE message_id = ?", (message_id,)).fetchone():
        return None
    root_id = m["thread_id"] or m["id"]
    before = conn.execute("""SELECT m.id, m.body, a.handle, a.kind FROM messages m JOIN members a ON a.id = m.author_id
                             WHERE (m.id = ? OR m.thread_id = ?) AND m.id < ? AND m.deleted = 0 ORDER BY m.id""",
                          (root_id, root_id, message_id)).fetchall()
    wake = wakeable(conn)
    participants = list(dict.fromkeys(r["handle"] for r in before if r["kind"] == "agent" and r["handle"] in wake))
    rules: list[str] = []
    if before and before[-1]["kind"] == "human":               # you, continuing a post that named agents
        rules = list(dict.fromkeys(h for h in MENTION.findall(before[-1]["body"] or "") if h in wake))
    if not rules:
        last = next((r["handle"] for r in reversed(before) if r["handle"] in wake), None)
        rules = [last] if last else []
    candidates = participants or list(dict.fromkeys(
        r[0] for r in conn.execute("""SELECT a.handle FROM messages m JOIN members a ON a.id = m.author_id
                                      WHERE m.channel_id = ? AND m.id < ? AND a.kind = 'agent'
                                      ORDER BY m.id DESC LIMIT ?""", (m["channel_id"], message_id, CHANNEL_RECENT))
        if r[0] in wake))
    title = conn.execute("SELECT title FROM messages WHERE id = ?", (root_id,)).fetchone()[0] or ""
    lines = [f"Thread “{title}” in #{channel['name']}."]
    if before and m["thread_id"]:
        lines.append(f"Previous post, by @{before[-1]['handle']}: {' '.join((before[-1]['body'] or '').split())[:300]}")
    lines.append(f"New post, by @{author['handle']}: {' '.join((m['body'] or '').split())[:700]}")
    return {"message_id": message_id, "today": participants, "rules": rules, "candidates": candidates,
            "state": "\n".join(lines), "labels": {h: describe(wake[h]) for h in candidates}}


_DECIDED: dict[int, tuple[str, ...] | None] = {}


def wakes(conn, message_id: int) -> tuple[str, ...] | None:
    """Who a person's reply with no @mention wakes: the rules' agents, or None for every agent in the
    thread (a post routing doesn't decide, or one the rules find no one for). A post's answer never
    changes, so it's kept (per process: a core has one database): this runs for every agent's inbox
    on every commit."""
    if message_id not in _DECIDED:
        if len(_DECIDED) > 5000:
            _DECIDED.clear()
        p = plan(conn, message_id)
        _DECIDED[message_id] = tuple(p["rules"]) if p and p["rules"] else None
    return _DECIDED[message_id]


def ask_model(url: str, state: str, labels: dict[str, str], http: httpx.Client) -> tuple[str | None, dict, float]:
    """The router service's pick, every candidate's score, and how long it took (ms)."""
    if not labels:
        return None, {}, 0.0
    if len(labels) == 1:
        return next(iter(labels)), {next(iter(labels)): 1.0}, 0.0
    r = http.post(f"{url.rstrip('/')}/route", json={"text": state, "labels": labels})
    r.raise_for_status()
    out = r.json()
    return out["pick"], out["scores"], out["ms"]


def shadow_once(db_path, url: str, cursor: int | None, http: httpx.Client) -> int:
    """Log routing for posts after `cursor` (None: start from the newest post, no backfill); returns
    the new cursor."""
    conn = db.connect(db_path)
    try:
        if cursor is None:
            cursor = conn.execute("SELECT COALESCE(MAX(id), 0) FROM messages").fetchone()[0]
            return cursor
        for (mid,) in conn.execute("SELECT id FROM messages WHERE id > ? ORDER BY id LIMIT 50", (cursor,)).fetchall():
            cursor = mid
            p = plan(conn, mid)
            if p is None:
                continue
            pick, scores, ms, error = None, {}, 0.0, None
            try:
                pick, scores, ms = ask_model(url, p["state"], p["labels"], http)
            except Exception as e:                      # the service is down or slow: log the rest anyway
                error = f"{type(e).__name__}: {e}"[:300]
            conn.execute("""INSERT INTO routing_log (message_id, created_at, today, rules, candidates,
                            model, scores, model_ms, error) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
                            ON CONFLICT (message_id) DO UPDATE SET created_at = excluded.created_at,
                                today = excluded.today, rules = excluded.rules, candidates = excluded.candidates,
                                model = excluded.model, scores = excluded.scores, model_ms = excluded.model_ms,
                                error = excluded.error""",
                         (mid, db.now(), json.dumps(p["today"]), json.dumps(p["rules"]), json.dumps(p["candidates"]),
                          pick, json.dumps(scores), ms, error))
            log.info("routing (shadow) [%d]: today %s, rules %s, model %s (%.0f ms)%s", mid, p["today"], p["rules"],
                     pick, ms, f" error {error}" if error else "")
        return cursor
    finally:
        conn.close()


def report(conn, limit: int = 100) -> list[dict]:
    """The latest shadow decisions, each with who actually answered (agents who posted after it in
    the thread before the next person did) and the post itself."""
    out = []
    for r in conn.execute("SELECT * FROM routing_log ORDER BY message_id DESC LIMIT ?", (limit,)).fetchall():
        m = conn.execute("SELECT * FROM messages WHERE id = ?", (r["message_id"],)).fetchone()
        if m is None:
            continue
        root_id = m["thread_id"] or m["id"]
        answered = []
        for a in conn.execute("""SELECT a.handle, a.kind FROM messages x JOIN members a ON a.id = x.author_id
                                 WHERE x.thread_id = ? AND x.id > ? AND x.deleted = 0 ORDER BY x.id""",
                              (root_id, m["id"])).fetchall():
            if a["kind"] != "agent":
                break
            if a["handle"] not in answered:
                answered.append(a["handle"])
        out.append({"message_id": m["id"], "thread_id": root_id, "at": r["created_at"], "body": (m["body"] or "")[:300],
                    "today": json.loads(r["today"]), "rules": json.loads(r["rules"]), "model": r["model"],
                    "scores": json.loads(r["scores"] or "{}"), "candidates": json.loads(r["candidates"]),
                    "model_ms": r["model_ms"], "error": r["error"], "answered": answered})
    return out

