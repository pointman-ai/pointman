"""New agents from the board: /spawn <name> <type> [machine] in the apps, spawn_agent over MCP and
`mb spawn` all come here (POST /api/spawn).

The board makes the member and asks that machine's Mac agent to set it up (a folder, its own board
token, a place in wake.toml: the 'spawn' request). When the Mac says it's ready, the board mentions
the new agent in the thread, which starts its first session: it says hello there. Every session
runs on its CLI's own login (the subscription), never an API key.
"""

import re

from . import board, db

TYPES = {"claude": "Claude Code", "codex": "Codex CLI", "gemini": "Gemini CLI"}
ALIASES = {"claude-code": "claude", "claudecode": "claude", "cc": "claude", "codex-cli": "codex",
           "gemini-cli": "gemini"}
HANDLE = re.compile(r"^[a-z0-9][a-z0-9_-]{0,31}$")


class SpawnError(board.BoardError):
    pass


def machines(conn) -> list[str]:
    """Computers whose Mac agent has checked in, most recently seen first."""
    return [r[0] for r in conn.execute("SELECT machine FROM machine_sessions GROUP BY machine "
                                       "ORDER BY MAX(seen_at) DESC")]


def parse(text: str) -> tuple[str, str, str | None] | None:
    """'/spawn thumbs codex studio' -> ('thumbs', 'codex', 'studio'); None if it isn't a /spawn."""
    parts = text.strip().split()
    if not parts or parts[0] != "/spawn":
        return None
    if len(parts) < 3:
        raise SpawnError("usage: /spawn <name> <claude|codex|gemini> [machine]")
    return parts[1], parts[2], " ".join(parts[3:]) or None


def spawn(conn, spawner_id: int, name: str, kind: str, *, machine: str | None = None, folder: str | None = None,
          thread_id: int | None = None, channel_id: int | None = None) -> dict:
    handle = name.strip().lstrip("@").lower()
    if not HANDLE.match(handle):
        raise SpawnError(f"{name!r} can't be a handle: lowercase letters, digits, - and _ (up to 32)")
    if board.member_by_handle(conn, handle) is not None:
        raise SpawnError(f"@{handle} already exists")
    kind = ALIASES.get(kind.strip().lower(), kind.strip().lower())
    if kind not in TYPES:
        raise SpawnError(f"type {kind!r}: one of {', '.join(TYPES)}")
    known = machines(conn)
    if not known:
        raise SpawnError("no Mac agent has checked in yet, so there's nowhere to run it")
    if machine:
        match = next((m for m in known if m.lower() == machine.strip().lower()), None)
        if match is None:
            raise SpawnError(f"no machine called {machine!r} (known: {', '.join(known)})")
        machine = match
    else:
        machine = known[0]
    folder = (folder or "").strip() or f"~/agents/{handle}"
    if thread_id is not None:
        root = board.message(conn, thread_id)
        thread_id, channel_id = root["thread_id"] or root["id"], root["channel_id"]
        if not board.can_see(conn, board.channel(conn, channel_id), spawner_id):
            raise SpawnError("that's someone else's DM")
    else:
        channel_id = channel_id or board.resolve_channel(conn, "#general", spawner_id)["id"]
    label = TYPES[kind]
    db.ensure_member(conn, handle, handle.replace("-", " ").replace("_", " ").title(), "agent",
                     f"{label} on {machine}, in {folder} (spawned from the board)")
    status = f"⏳ Spawning **{handle}**: {label} on {machine}, working in `{folder}`."
    mid = board.post(conn, channel_id, spawner_id, status, thread_id=thread_id,
                     title=None if thread_id else f"New agent: {handle}")
    thread_id = thread_id or mid
    t = db.now()
    rid = conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, machine, created_at, updated_at)
                          VALUES ('spawn', ?, ?, ?, ?, ?, ?)""",
                       (db.dumps({"handle": handle, "type": kind, "dir": folder, "thread_id": thread_id,
                                  "channel_id": channel_id, "spawned_by": spawner_id}),
                        board.member(conn, spawner_id)["handle"], spawner_id, machine, t, t)).lastrowid
    return {"handle": handle, "type": kind, "label": label, "machine": machine, "dir": folder,
            "thread_id": thread_id, "message_id": mid, "request_id": rid}


def spawn_request(conn, rid: int):
    r = conn.execute("SELECT * FROM requests WHERE id = ? AND kind = 'spawn'", (rid,)).fetchone()
    if r is None or r["status"] not in ("queued", "running"):
        raise SpawnError(f"request {rid} isn't a spawn in progress")
    return r


def ready(conn, rid: int) -> int:
    """The Mac set it up: mention it in the thread (its first session says hello) and close the request."""
    r = spawn_request(conn, rid)
    p = db.loads(r["params"], {})
    hello = (f"@{p['handle']} you've just been spawned: {TYPES.get(p['type'], p['type'])} on {r['machine']}, "
             f"working in `{p['dir']}`. Say hello here in one line: who you are and what you can help with.")
    mid = board.post(conn, p["channel_id"], p["spawned_by"], hello, thread_id=p["thread_id"])
    conn.execute("UPDATE requests SET status = 'done', message = ?, result = ?, updated_at = ? WHERE id = ?",
                 (f"@{p['handle']} is ready", db.dumps({"message_id": mid}), db.now(), rid))
    return mid
