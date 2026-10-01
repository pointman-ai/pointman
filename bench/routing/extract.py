import json, sqlite3
conn = sqlite3.connect("file:/data/board.db?mode=ro", uri=True)
conn.row_factory = sqlite3.Row
mem = {r["id"]: dict(r) for r in conn.execute("SELECT id, handle, name, kind, wake, description, parent_id, session_id, despawned_at FROM members")}
chan = {r["id"]: dict(r) for r in conn.execute("SELECT id, name, kind, topic FROM channels")}
mentioned = {r[0] for r in conn.execute("SELECT DISTINCT message_id FROM mentions")}
rows = conn.execute("SELECT * FROM messages WHERE deleted = 0 AND kind = 'message' ORDER BY id").fetchall()
by_root = {}
for r in rows:
    by_root.setdefault(r["thread_id"] or r["id"], []).append(r)
out = []
for r in rows:
    a = mem.get(r["author_id"])
    if not a or a["kind"] != "human" or r["id"] in mentioned or "@" in (r["body"] or "")[:0]:
        continue
    root = r["thread_id"] or r["id"]
    posts = by_root[root]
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
        "id": r["id"], "root": root, "new_thread": r["thread_id"] is None,
        "channel": c["name"], "channel_kind": c["kind"], "topic": c["topic"],
        "title": (posts[0]["title"] or ""), "body": r["body"],
        "context": [{"author": who(p), "body": (p["body"] or "")[:400]} for p in before[-4:]],
        "participants": participants, "answered": answered, "created_at": r["created_at"],
    })
agents = [{k: m[k] for k in ("handle", "name", "wake", "description", "parent_id", "session_id", "despawned_at")}
          for m in mem.values() if m["kind"] == "agent"]
print(json.dumps({"posts": out, "agents": agents}))
