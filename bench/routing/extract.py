"""board.json for bench.py, read-only from the live board: each person's post with no @mention, its
conversation so far (its thread when it's a reply, else its channel), and which agents answered it."""
import json
from pathlib import Path

from messageboard.server import db

conn = db.connect(Path("/data/board.db"))
mem = {r["id"]: dict(r) for r in conn.execute("SELECT id, handle, name, kind, wake, description, parent_id, session_id, despawned_at FROM members")}
chan = {r["id"]: dict(r) for r in conn.execute("SELECT id, name, kind, topic FROM channels")}
mentioned = {r[0] for r in conn.execute("SELECT DISTINCT message_id FROM mentions")}
rows = conn.execute("SELECT * FROM messages WHERE deleted = 0 AND kind = 'message' ORDER BY id").fetchall()
by_id = {r["id"]: r for r in rows}
by_conv = {}           # ("thread", its first post) or ("channel", id): the posts in it, in order
for r in rows:
    conv = ("thread", r["in_thread"]) if r["in_thread"] else ("channel", r["channel_id"])
    if conv[0] == "thread" and conv not in by_conv and r["in_thread"] in by_id:
        by_conv[conv] = [by_id[r["in_thread"]]]          # a thread starts with the post it's on
    by_conv.setdefault(conv, []).append(r)
out = []
for r in rows:
    a = mem.get(r["author_id"])
    if not a or a["kind"] != "human" or r["id"] in mentioned or "@" in (r["body"] or "")[:0]:
        continue
    conv = ("thread", r["in_thread"]) if r["in_thread"] else ("channel", r["channel_id"])
    posts = by_conv[conv]
    i = next(k for k, p in enumerate(posts) if p["id"] == r["id"])
    before, after = posts[:i], posts[i + 1:]
    def who(p): return mem[p["author_id"]]["handle"]
    def is_agent(p): return mem[p["author_id"]]["kind"] == "agent"
    participants = sorted({who(p) for p in before if is_agent(p)})
    answered = []
    for p in after:
        if not is_agent(p): break
        if who(p) not in answered: answered.append(who(p))
    c = chan[r["channel_id"]]
    out.append({
        "id": r["id"], "root": posts[0]["id"], "first": i == 0,
        "channel": c["name"], "channel_kind": c["kind"], "topic": c["topic"], "body": r["body"],
        "context": [{"author": who(p), "body": (p["body"] or "")[:400]} for p in before[-4:]],
        "participants": participants, "answered": answered, "created_at": r["created_at"],
    })
agents = [{k: m[k] for k in ("handle", "name", "wake", "description", "parent_id", "session_id", "despawned_at")}
          for m in mem.values() if m["kind"] == "agent"]
print(json.dumps({"posts": out, "agents": agents}))
