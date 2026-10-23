"""Every board command, in one table (James, thread 7431 [13755]: the CLI and slash commands mirror each other).

`COMMANDS` names each one with its usage, what it does, its verbs (the words after its name, as the CLI's
subcommands), and `thread` when it acts in a thread (`/pin`). The "/" menu (GET …/commands), the run route (POST
…/commands/run, v1/commands.py) and `pointman`'s mirror test all read it: the test reads docs/dev/commands.json,
which `python -m messageboard.server.commands --json` writes from it (a pytest fails when the file is stale).
`LOCAL` lists what only a machine does for itself, so has no slash command (docs/dev/cli.md). An extension's own
commands (`/rota usage`) come from its manifest instead (ext_commands.py).

`app` ones make a token or a pairing, so only an app runs them, never `pointman` on a machine acting as you
(approvals.NEVER; v1/commands.py's `under_card`). `private` commands are run, never posted: the apps send them to …/commands/run, with the thread they're in, and show
the reply to the person who ran it only; one that acts in a thread (`/secrets allow`) still posts its note there.

The menu gives each command's arguments, with what each can be right now: the agent types and their models,
the machines whose agent has checked in, the agents this member may despawn. A `rest` argument takes words (a
machine name has spaces) until one starts with a later argument's `prefixes`. A `flag` argument is an option
written `<flag> <value>`, after any of the arguments before it (/spawn's `--profile`). A new command is one entry
in COMMANDS, its arguments here, and its handling: posted ones in v1/conversations.py's `command`, run ones in
v1/commands.py.
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

from . import board, secret_access, spawning

NODES = "[--nodes a,b|all]"

COMMANDS: list[dict] = [
    # posted: each makes a post in the thread (or a new agent's card)
    {"name": "spawn", "usage": spawning.USAGE,
     "summary": "Start a new agent in this thread, or bring back a despawned one; lines below the command are its task, "
                "which it starts on at once"},
    {"name": "despawn", "usage": "/despawn <name>", "summary": "Remove an agent spawned from the board (its posts stay)"},
    {"name": "pin", "usage": "/pin <link> [title]", "thread": True,
     "summary": "Pin a link to this thread's title bar (agents see it in read_thread)"},
    {"name": "unpin", "usage": "/unpin <link or title>", "thread": True, "summary": "Take a pinned link off this thread"},
    {"name": "github", "usage": "/github watch <PR link or #123> · /github unwatch [PR] · /github watching",
     "verbs": ["watch", "unwatch", "watching"], "thread": True,
     "summary": "Watch a PR's CI from this thread: when every check has finished, the result comes here with an "
                "@mention of you"},
    {"name": "agent", "usage": "/agent <name> add|remove <extension> · /agent <name> notes <text> · /agent <name> "
                               "profile <id|none> · /agent <name>",
     "verbs": ["add", "remove", "notes", "profile"],
     "summary": "An agent's own extensions (a behaviour's guidance in its runs, or an MCP server for them), the "
                "workspace's notes for it, and the agent profile it's from"},
    # an owner's or admin's, run (admin_commands.py)
    {"name": "member", "private": True, "app": True, "verbs": ["list", "add", "remove"],
     "usage": "/member list · /member add <handle> [agent|human] [what it does] · /member remove <handle>",
     "summary": "People and agents on the board: a new one's token is shown to you only"},
    {"name": "token", "private": True, "app": True, "verbs": ["list", "create", "revoke"],
     "usage": "/token list · /token create <name> [member|reader|projects|daemon|admin] [@handle] · /token revoke <name>",
     "summary": "Access tokens: a new one is shown to you only"},
    {"name": "machine", "private": True, "verbs": ["list", "approve", "reject", "rename"],
     "usage": "/machine list · /machine approve <machine> <fingerprint> · /machine reject <machine> · "
              "/machine rename <old> <new>",
     "summary": "Machines and their keys for secrets: compare a fingerprint with what the machine shows first"},
    {"name": "pair", "private": True, "app": True, "usage": "/pair [name]",
     "summary": "A one-time link to sign a new device in as you (shown to you only, works once for 10 minutes)"},
    # the CLI's board commands (James, thread 7431 [13773]), run
    {"name": "add", "private": True,
     "usage": f"/add <extension>[==version|range] {NODES} · /add <name> --url <url> [--oauth] [--header K=secret:NAME] "
              f"{NODES} · /add <name> --command <program> [--env K=secret:NAME] {NODES} [--args …]",
     "summary": "Add an extension, a client agents run on (claude, codex) or an MCP server, on every node or "
                "those named"},
    {"name": "remove", "private": True, "usage": f"/remove <extension> {NODES}",
     "summary": "Stop an extension and take it off every node or those named (the catalogue keeps it); an MCP server "
                "goes from every node"},
    {"name": "upgrade", "private": True, "usage": f"/upgrade [extension…] {NODES}",
     "summary": "Move extensions to the newest version in their range, then each node to core's build, on every node "
                "or those named"},
    {"name": "list", "private": True, "usage": f"/list {NODES}",
     "summary": "The workspace's extensions, clients and MCP servers, with the nodes that have each"},
    {"name": "sign-in", "private": True, "usage": f"/sign-in <name> {NODES}",
     "summary": "Sign in to an MCP server (OAuth) or an extension that runs in core, once for you: the link to open"},
    {"name": "ext", "private": True, "usage": "/ext list · /ext remove <id>", "verbs": ["list", "remove"],
     "cli": "core ext", "summary": "The workspace's catalogue of extensions: what its machines can install"},
    {"name": "secrets", "private": True, "verbs": ["list", "add", "get", "remove", "allow", "disallow"],
     "usage": secret_access.USAGE,
     "summary": "The vault: a value is sealed on your device and only its pointer is sent (the apps' form, or "
                "`pointman secrets add`); get posts one's pointer again, to reveal and copy; who may use each"},
    {"name": "permissions", "private": True, "verbs": ["list", "request"],
     "usage": "/permissions list [--machine M] · /permissions request <list> <rule> --why <why> [--machine M]",
     "summary": "Claude Code permission rules on a machine: what's there, or ask for one (a card in this thread for a "
                "person to approve)"},
    {"name": "config", "private": True, "verbs": ["list", "get", "set", "unset"],
     "usage": "/config list [key] [--on L] · /config get <key> [--on L] · /config set <key> <value> [--on L] · "
              "/config unset <key> [--on L]",
     "summary": "Your app settings, which follow you to every device (--on: a group's or a device's)"},
    {"name": "themes", "private": True, "verbs": ["list", "new"],
     "usage": "/themes list · /themes new <id> [--from <theme>] [--force]",
     "summary": "Themes: the built-in ones and yours, or a new one of yours copied from another"},
    {"name": "health", "private": True, "verbs": ["show", "check", "fix"],
     "usage": "/health [show|check|fix] [machine] [part] [--what update|auth|restart] [--force] [--all]",
     "summary": "What each node runs that's outdated, needs signing in or a restart; check again; fix it"},
    {"name": "nodes", "private": True, "usage": "/nodes",
     "summary": "The nodes core knows: how each reaches it, its jobs, its resident sessions"},
    {"name": "status", "private": True, "usage": f"/status {NODES}",
     "summary": "Each node: connected?, its agents' sessions, its jobs"},
    {"name": "devices", "private": True, "usage": "/devices [list]", "verbs": ["list"],
     "summary": "Your devices and machines, in or waiting"},
    {"name": "tasks", "private": True, "verbs": ["search"],
     "usage": "/tasks search <words> [--project KEY] [--all] [--mine] [--limit N]",
     "summary": "Find tasks: by number as typed (286, MB-28) or by words, best match first"},
    # TYPES-4: posts_service.proto's PostService as commands, the CLI's from the same file (docs/dev/types.md)
    {"name": "posts", "private": True, "verbs": ["create", "list", "get", "delete"],
     "usage": "/posts create <blocks>... [--thread ID] [--reply-to ID] · /posts list [--thread ID] · /posts get <post> · "
              "/posts delete <post>",
     "summary": "Posts as the API has them: post in a thread (each block's words), its posts, one post, or delete one"},
    {"name": "projects", "private": True, "usage": "/projects list · /projects archive <KEY> · /projects restore <KEY>",
     "verbs": ["list", "archive", "restore"],
     "summary": "The workspace's projects; archive one (out of the lists, task search and auto mode) or restore it"},
    # FLOW-5 (docs/dev/workflows.md, "The API and CLI"): `edit` edits a file, so it's `pointman`'s alone (LOCAL)
    {"name": "workflows", "private": True, "verbs": ["list", "show", "test", "runs"],
     "usage": "/workflows list · /workflows show <name> · /workflows test <name> · /workflows runs <name> [<run>]",
     "summary": "Workflows: each one's trigger and last run, its file, a dry run step by step, its runs and logs"},
]

# what only a machine does for itself, so `pointman` has it and "/" doesn't (docs/dev/cli.md): a command, or
# "command verb" when only that verb is
LOCAL = ["init", "run", "node", "restart", "gc", "hook", "allow", "channel", "push", "post", "import-mcp", "mcp",
         "agents", "machine fingerprint", "machine key", "devices add", "devices remove", "secrets run",
         "permissions add", "permissions remove", "config edit", "themes check", "projects export", "projects apply",
         "projects check", "workflows edit"]

BY_NAME = {c["name"]: c for c in COMMANDS}
JSON_PATH = Path(__file__).resolve().parents[3] / "docs" / "dev" / "commands.json"


def table() -> dict:
    """What docs/dev/commands.json holds: each command's name, usage and verbs (no live choices), and LOCAL."""
    return {"commands": [{"name": c["name"], "usage": c["usage"], "summary": c["summary"], "verbs": c.get("verbs", []),
                          "thread": c.get("thread", False), **({"cli": c["cli"]} if "cli" in c else {}),
                          **({"app": True} if c.get("app") else {})}
                         for c in COMMANDS],
            "local": LOCAL}


def as_json() -> str:
    return json.dumps(table(), indent=2, ensure_ascii=False) + "\n"


def menu(name: str, args: list[dict]) -> dict:
    """One command in the "/" menu: the table's words, with its arguments."""
    c = BY_NAME[name]
    return {"name": name, "usage": c["usage"], "summary": c["summary"], "private": c.get("private", False),
            "args": args}


def _verb(name: str) -> dict:
    return {"name": "verb", "choices": list(BY_NAME[name]["verbs"])}


def listing(conn, member_id: int, ctx=None, workspace_id: int | None = None) -> list[dict]:
    """`ctx` (core's registry) and the workspace: its agent profiles are /spawn's `--profile` choices, and its
    extensions /add's. The owners' and admins' own (/agent, /member…) are added by the route."""
    from . import ext_scope, extension_releases, mcp_servers, themes

    me = board.member(conn, member_id)
    ws = workspace_id if workspace_id is not None else spawning.workspace_of(conn, member_id, None, None)
    # who this member may despawn: a person, any spawned agent; an agent, the ones it spawned
    rows = conn.execute("SELECT handle FROM members WHERE spawned_by IS NOT NULL AND despawned_at IS NULL"
                        + ("" if me["kind"] == "human" else " AND spawned_by = ?") + " ORDER BY handle",
                        () if me["kind"] == "human" else (member_id,)).fetchall()
    folders, by_machine = spawning.folders(conn)
    registry = getattr(ctx, "registry", None)
    exts = sorted({*extension_releases.manifests(registry, conn, workspace_id=ws),
                   *(s["name"] for s in mcp_servers.listing(conn, ws))})
    machines = sorted(set(mcp_servers.machines_of(conn, ws)) | set(spawning.machines(conn)))
    nodes = {"name": "nodes", "flag": "--nodes", "optional": True, "choices": [ext_scope.ALL, *machines],
             "hint": "a,b: only those nodes (default every one)"}
    secrets = [r[0] for r in conn.execute("SELECT name FROM vault_items WHERE workspace_id = ? AND revoked_at IS NULL "
                                          "ORDER BY name", (ws,))]
    live, archived = [], []         # projects' keys: /projects archive's choices, and restore's
    for key, gone in conn.execute("SELECT ref, archived_at IS NOT NULL FROM items WHERE workspace_id = ? "
                                  "AND level = 'project' ORDER BY ref", (ws,)):
        (archived if gone else live).append(key)
    flows = [r[0] for r in conn.execute("SELECT name FROM workflows WHERE workspace_id = ? ORDER BY name", (ws,))]
    handles = [f"@{r[0]}" for r in conn.execute(
        "SELECT m.handle FROM members m JOIN workspace_members w ON w.member_id = m.id AND w.workspace_id = ? "
        "ORDER BY m.handle", (ws,))]
    return [
        menu("spawn", [
            {"name": "name", "hint": "a new handle: lowercase letters, digits, - and _"},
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
             "choices": sorted(spawning.profiles(conn, ctx, ws)), "hint": "the agent profile it's made from"}]),
        menu("despawn", [{"name": "name", "choices": [r["handle"] for r in rows]}]),
        menu("pin", [{"name": "link", "hint": "https://… or pointman://…"},
                     {"name": "title", "optional": True, "rest": True, "hint": "what to call it (default: from the link)"}]),
        menu("unpin", [{"name": "pin", "rest": True, "hint": "the pinned link, or its title"}]),
        menu("github", [{"name": "action", "choices": ["watch", "unwatch", "watching"]},
                        {"name": "pr", "optional": True, "hint": "the PR's link, owner/repo#123, or #123 in a PR's thread"}]),
        menu("add", [{"name": "extension", "choices": exts,
                      "hint": "its id, with a version as uv has it (rota==0.3.0), or a new MCP server's name"}, nodes]),
        menu("remove", [{"name": "extension", "choices": exts}, nodes]),
        menu("upgrade", [{"name": "extension", "optional": True, "rest": True, "choices": exts,
                          "hint": "which (default every one, and the nodes)"}, nodes]),
        menu("list", [nodes]),
        menu("sign-in", [{"name": "name", "choices": exts}, nodes]),
        menu("ext", [_verb("ext"), {"name": "id", "optional": True, "choices": exts}]),
        menu("secrets", [_verb("secrets"), {"name": "name", "optional": True, "choices": secrets},
                         {"name": "who", "optional": True, "rest": True, "prefixes": ["@"], "choices": handles,
                          "hint": "allow, disallow: @handle …"}]),
        menu("permissions", [_verb("permissions"),
                             {"name": "list", "optional": True,
                              "choices": ["allow", "ask", "deny", "autoMode.allow", "autoMode.environment"]},
                             {"name": "rule", "optional": True, "hint": "Bash(gh pr merge:*)"},
                             {"name": "why", "flag": "--why", "optional": True, "hint": "what it's for, in a line"},
                             {"name": "machine", "flag": "--machine", "optional": True, "choices": machines}]),
        menu("config", [_verb("config"), {"name": "key", "optional": True, "hint": "app.theme"},
                        {"name": "value", "optional": True, "rest": True},
                        {"name": "on", "flag": "--on", "optional": True,
                         "hint": "a layer: mobile, desktop, one of your groups or devices"}]),
        menu("themes", [_verb("themes"), {"name": "id", "optional": True, "hint": "a-z, 0-9 and -"},
                        {"name": "from", "flag": "--from", "optional": True, "choices": sorted(themes.builtin_ids())}]),
        menu("health", [{"name": "action", "optional": True, "choices": ["show", "check", "fix"]},
                        {"name": "machine", "optional": True, "choices": machines},
                        {"name": "part", "optional": True, "hint": "fix: one part, like client/claude"}]),
        menu("nodes", []),
        menu("status", [nodes]),
        menu("devices", [{"name": "verb", "optional": True, "choices": ["list"]}]),
        menu("tasks", [_verb("tasks"), {"name": "words", "rest": True, "hint": "286, MB-28, or words"}]),
        menu("posts", [_verb("posts"), {"name": "words", "rest": True,
                                        "hint": "create: its words; get, delete: a post (post_1803)"}]),
        menu("projects", [_verb("projects"),
                          {"name": "key", "optional": True, "choices": live + archived,
                           "choices_by": {"arg": "verb", "values": {"archive": live, "restore": archived}},
                           "hint": "archive, restore: a project's key (MB)"}]),
        menu("workflows", [_verb("workflows"),
                           {"name": "name", "optional": True, "choices": flows, "hint": "show, test, runs: its name"},
                           {"name": "run", "optional": True, "hint": "runs: one run's number, for its log"}]),
    ]


def main(argv: list[str]) -> int:
    if argv[:1] != ["--json"]:
        print("python -m messageboard.server.commands --json: writes docs/dev/commands.json from the table")
        return 2
    JSON_PATH.write_text(as_json())
    print(f"wrote {JSON_PATH}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
