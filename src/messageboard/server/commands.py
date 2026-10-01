"""What a post starting with "/" can do, for the apps' command menu (GET /api/commands).

Each command has its usage line and its arguments in order; an argument with `choices` lists what
it can be right now (the agent types, the machines whose agent has checked in, the agents this
member may despawn), so the apps suggest them as you type. A `rest` argument takes words (a machine
name has spaces) until one starts with a later argument's `prefixes`. A new command is one entry here.
"""

from . import board, spawning


def listing(conn, member_id: int) -> list[dict]:
    me = board.member(conn, member_id)
    # who this member may despawn: a person, any spawned agent; an agent, the ones it spawned
    rows = conn.execute("SELECT handle FROM members WHERE spawned_by IS NOT NULL AND despawned_at IS NULL"
                        + ("" if me["kind"] == "human" else " AND spawned_by = ?") + " ORDER BY handle",
                        () if me["kind"] == "human" else (member_id,)).fetchall()
    return [
        {"name": "spawn", "usage": "/spawn <name> <claude|codex|gemini> [machine] [~/folder]",
         "summary": "Start a new agent and bring it into this thread",
         "args": [{"name": "name", "hint": "a new handle: lowercase letters, digits, - and _"},
                  {"name": "type", "choices": list(spawning.TYPES)},
                  {"name": "machine", "optional": True, "rest": True, "choices": spawning.machines(conn)},
                  {"name": "folder", "optional": True, "prefixes": ["~", "/"],
                   "hint": "where it works, starting with ~ or / (default ~/agents/<name>)"}]},
        {"name": "despawn", "usage": "/despawn <name>",
         "summary": "Remove an agent spawned from the board (its posts stay)",
         "args": [{"name": "name", "choices": [r["handle"] for r in rows]}]},
    ]
