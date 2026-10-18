"""What a post starting with "/" can do, for the apps' command menu (GET /api/commands).

Each command has its usage line and its arguments in order; an argument with `choices` lists what
it can be right now (the agent types and their models, the machines whose agent has checked in, the
agents this member may despawn), so the apps suggest them as you type. A `rest` argument takes words
(a machine name has spaces) until one starts with a later argument's `prefixes`. A `flag` argument is an
option written `<flag> <value>`, after any of the arguments before it (/spawn's `--profile`). A new command is one
entry here (and its handling: spawning.py for /spawn and /despawn, pins.py for /pin and /unpin,
github_watch.py for /github).
"""

from . import board, spawning


def listing(conn, member_id: int, ctx=None, workspace_id: int | None = None) -> list[dict]:
    """`ctx` (core's registry) and the workspace: its agent profiles are /spawn's `--profile` choices."""
    me = board.member(conn, member_id)
    # who this member may despawn: a person, any spawned agent; an agent, the ones it spawned
    rows = conn.execute("SELECT handle FROM members WHERE spawned_by IS NOT NULL AND despawned_at IS NULL"
                        + ("" if me["kind"] == "human" else " AND spawned_by = ?") + " ORDER BY handle",
                        () if me["kind"] == "human" else (member_id,)).fetchall()
    folders, by_machine = spawning.folders(conn)
    return [
        {"name": "spawn", "usage": spawning.USAGE,
         "summary": "Start a new agent in this thread, or bring back a despawned one; lines below the command are "
                    "its task, which it starts on at once",
         "args": [{"name": "name", "hint": "a new handle: lowercase letters, digits, - and _"},
                  # each type, then each type with a model its client knows (`claude:opus`), so a model is
                  # picked rather than guessed (James, thread 1018 [5839])
                  {"name": "type", "choices": spawning.type_choices(conn)},
                  {"name": "machine", "optional": True, "rest": True, "choices": spawning.machines(conn)},
                  {"name": "folder", "optional": True, "prefixes": ["~", "/"],
                   "hint": "where it works, starting with ~ or / (default ~/agents/<name>)",
                   # suggestions, not a closed list: folders sessions have worked in, most used first
                   "choices": folders, "choices_by": {"arg": "machine", "values": by_machine}},
                  # the agent profile, as a flag (James, thread 7431 [13557])
                  {"name": "profile", "flag": "--profile", "optional": True,
                   "choices": sorted(spawning.profiles(conn, ctx, workspace_id if workspace_id is not None else
                                                       spawning.workspace_of(conn, member_id, None, None))),
                   "hint": "the agent profile it's made from"}]},
        {"name": "despawn", "usage": "/despawn <name>",
         "summary": "Remove an agent spawned from the board (its posts stay)",
         "args": [{"name": "name", "choices": [r["handle"] for r in rows]}]},
        {"name": "pin", "usage": "/pin <link> [title]",
         "summary": "Pin a link to this thread's title bar (agents see it in read_thread)",
         "args": [{"name": "link", "hint": "https://… or pointman://…"},
                  {"name": "title", "optional": True, "rest": True, "hint": "what to call it (default: from the link)"}]},
        {"name": "unpin", "usage": "/unpin <link or title>",
         "summary": "Take a pinned link off this thread",
         "args": [{"name": "pin", "rest": True, "hint": "the pinned link, or its title"}]},
        {"name": "github", "usage": "/github watch <PR link or #123> · /github unwatch [PR] · /github watching",
         "summary": "Watch a PR's CI from this thread: when every check has finished, the result comes here "
                    "with an @mention of you",
         "args": [{"name": "action", "choices": ["watch", "unwatch", "watching"]},
                  {"name": "pr", "optional": True,
                   "hint": "the PR's link, owner/repo#123, or #123 in a PR's thread"}]},
    ]
