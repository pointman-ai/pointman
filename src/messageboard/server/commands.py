"""Every board command, in one table (James, thread 7431 [13755]: the CLI and slash commands mirror each other).

`COMMANDS` names each one with its usage, what it does, its verbs (the words after its name, as the CLI's
subcommands), and `channel` when it acts in a channel (`/pin`). The "/" menu (GET …/commands), the run route (POST
…/commands/run, v1/commands.py) and `pointman`'s mirror test all read it: the test reads docs/dev/commands.json,
which `python -m messageboard.server.commands --json` writes from it (a pytest fails when the file is stale).
`LOCAL` lists what only a machine does for itself, so has no slash command (docs/dev/cli.md). An extension's own
commands (`/rota usage`) come from its manifest instead (ext_commands.py).

The .proto's groups (TYPES-8, docs/dev/types.md) are commands too, `typed`, made from the same doors as the CLI's
(typed/doors.py): `/tasks list --query x` is `pointman tasks list --query x`, run by typed/slash.py. A group that
shares a name with a hand-written command is one entry, its verbs both's: the typed verb wins where both have one
(`/secrets get`), and the hand-written handler keeps the rest (`/secrets add`). One that shares an extension's name
(`/github`: the API's get, the github extension's add) is folded with its verbs in the menu (ext_commands.py).

`app` ones make a token or a pairing, so only an app runs them, never `pointman` on a machine acting as you
(approvals.NEVER; v1/commands.py's `under_card`). `private` commands are run, never posted: the apps send them to …/commands/run, with the channel they're in, and show
the reply to the person who ran it only; one that acts in a channel (`/secrets share`) still posts there.

The menu gives each command's arguments, with what each can be right now: the agent types and their models,
the machines whose agent has checked in, the agents this member may despawn. A `rest` argument takes words (a
machine name has spaces) until one starts with a later argument's `prefixes`. A `flag` argument is an option
written `<flag> <value>`, after any of the arguments before it (/spawn's `--profile`). A new command is one entry
in HAND_WRITTEN, its arguments here, and its handling: posted ones in v1/conversations.py's `command`, run ones in
v1/commands.py.
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

from ..typed.doors import descriptors, doors
from . import approvals, board, secret_access, spawning

NODES = "[--nodes a,b|all]"

HAND_WRITTEN: list[dict] = [
    # posted: each makes a post in the channel (or a new agent's card)
    {"name": "spawn", "usage": spawning.USAGE,
     "summary": "Start a new agent in this channel, or bring back a despawned one; lines below the command are its task, "
                "which it starts on at once"},
    {"name": "despawn", "usage": "/despawn <name>", "summary": "Remove an agent spawned from the board (its posts stay)"},
    {"name": "pin", "usage": "/pin <link> [title]", "channel": True,
     "summary": "Pin a link to this channel's title bar (agents see it in get_channel)"},
    {"name": "unpin", "usage": "/unpin <link or title>", "channel": True, "summary": "Take a pinned link off this channel"},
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
     "usage": f"/add <extension>[==version|range] [--unverified] {NODES} · /add <name> --url <url> [--oauth] "
              f"[--header K=secret:NAME] {NODES} · /add <name> --command <program> [--env K=secret:NAME] {NODES} "
              "[--args …]",
     "summary": "Add an extension, a harness agents run on (claude, codex) or an MCP server, on every node or "
                "those named"},
    {"name": "remove", "private": True, "usage": f"/remove <extension> {NODES}",
     "summary": "Stop an extension and take it off every node or those named (the catalogue keeps it); an MCP server "
                "goes from every node"},
    {"name": "upgrade", "private": True, "usage": f"/upgrade [extension…] {NODES}",
     "summary": "Move extensions to the newest version in their range, then each node to core's build, on every node "
                "or those named"},
    {"name": "list", "private": True, "usage": f"/list {NODES}",
     "summary": "The workspace's extensions, harnesses and MCP servers, with the nodes that have each"},
    {"name": "sign-in", "private": True, "usage": f"/sign-in <name> {NODES}",
     "summary": "Sign in to an MCP server (OAuth) or an extension that runs in core, once for you: the link to open"},
    {"name": "ext", "private": True, "usage": "/ext list · /ext remove <id>", "verbs": ["list", "remove"],
     "cli": "core ext", "summary": "The workspace's catalogue of extensions: what its machines can install"},
    {"name": "secrets", "private": True, "verbs": ["add", "share"], "usage": secret_access.USAGE,
     "summary": "The vault: a value is sealed on your device and only its pointer is sent (the apps' form, or "
                "`pointman secrets add`); share posts one's pointer in the channel again, to reveal and copy"},
    {"name": "themes", "private": True, "verbs": ["new"], "usage": "/themes new <id> [--from <theme>] [--force]",
     "summary": "Themes: the built-in ones and yours, or a new one of yours copied from another"},
    {"name": "status", "private": True, "usage": f"/status {NODES}",
     "summary": "Each node: connected?, its agents' sessions, its jobs"},
]

# what only a machine does for itself, so `pointman` has it and "/" doesn't (docs/dev/cli.md): a command, or
# "command verb" when only that verb is
LOCAL = ["init", "run", "node", "restart", "connect", "gc", "hook", "allow", "channel", "push", "post", "import-mcp", "mcp",
         "agents restart", "agents export", "agents add", "agents remove", "machine fingerprint", "machine key",
         "devices add", "devices remove", "secrets run", "permissions add", "permissions remove", "config list",
         "config edit", "config set", "config unset", "themes check", "projects export", "projects apply",
         "projects check", "workflows edit", "traces backfill", "up", "down", "core run", "approve", "pair", "join",
         "view"]


def apps_only(d: dict) -> bool:
    """A door only an app runs: a person's, on a route no card may carry (approvals.NEVER: devices, pairings,
    approvals), so `pointman` never calls it as you."""
    return d["callers"] == ["people"] and bool(d["path"]) and approvals.never(d["path"])


def typed_commands(services: list[dict] | None = None) -> dict[str, dict]:
    """Each group of the .proto's doors (`services`: all of them) as a command (TYPES-8): its name the `cli`
    string's second word, its verbs the third words in door order, its usage each door's with `pointman ` as `/`,
    and its summary its service's doc (the first sentence), else the group and its verbs. A group whose every verb
    only an app runs is `app`, as /pair is; one with some of those and some not is refused, since the table marks
    whole commands."""
    groups: dict[str, dict] = {}
    for s in doors(descriptors())["services"] if services is None else services:
        doc = s["doc"].split(". ", 1)[0].rstrip(".")
        for d in s["methods"]:
            if d.get("from_machine"):   # on the caller's own machine: no command (options.proto `from_machine`)
                continue
            _, name, verb = d["cli"].split(" ", 2)
            g = groups.setdefault(name, {"name": name, "verbs": [], "usages": [], "doc": "", "apps": []})
            g["verbs"].append(verb)
            g["usages"].append("/" + d["usage"].removeprefix("pointman "))
            g["doc"] = g["doc"] or doc
            g["apps"].append(apps_only(d))
    for name, g in groups.items():
        if any(g["apps"]) and not all(g["apps"]):
            raise ValueError(f"/{name}: {', '.join(v for v, a in zip(g['verbs'], g['apps']) if a)} only an app runs, "
                             f"but not {', '.join(v for v, a in zip(g['verbs'], g['apps']) if not a)}: a command is "
                             "the apps' whole or not at all")
    return {name: {"name": name, "usage": " · ".join(g["usages"]),
                   "summary": g["doc"] or f"{name}: {', '.join(g['verbs'])}", "verbs": g["verbs"], "private": True,
                   "typed": True, **({"app": True} if all(g["apps"]) else {})}
            for name, g in groups.items()}


def merged(hand: list[dict], typed: dict[str, dict]) -> list[dict]:
    """The hand-written commands, then the typed groups. One that shares a hand-written command's name is one
    entry: its verbs the typed ones, then the hand-written ones the typed don't have (the typed verb wins), and its
    usage both's."""
    out = []
    for c in hand:
        t = typed.get(c["name"])
        own = [v for v in c.get("verbs", []) if t is None or v not in t["verbs"]]
        out.append(c if t is None else {**c, "usage": t["usage"] + " · " + c["usage"], "verbs": t["verbs"] + own,
                                        "typed": True})
    return out + [t for name, t in typed.items() if name not in {c["name"] for c in hand}]


TYPED = typed_commands()
# each typed verb's own words, the first sentence of its call's doc: `/agents count`'s in the menu
VERB_DOCS = {tuple(d["cli"].split(" ", 2)[1:]): d["doc"].split(". ", 1)[0].rstrip(".")
             for s in doors(descriptors())["services"] for d in s["methods"] if not d.get("from_machine")}
HAND = {c["name"]: c for c in HAND_WRITTEN}
COMMANDS: list[dict] = merged(HAND_WRITTEN, TYPED)
BY_NAME = {c["name"]: c for c in COMMANDS}
JSON_PATH = Path(__file__).resolve().parents[3] / "docs" / "dev" / "commands.json"


def table() -> dict:
    """What docs/dev/commands.json holds: each command's name, usage and verbs (no live choices), and LOCAL."""
    return {"commands": [{"name": c["name"], "usage": c["usage"], "summary": c["summary"], "verbs": c.get("verbs", []),
                          "channel": c.get("channel", False), **({"cli": c["cli"]} if "cli" in c else {}),
                          **({"app": True} if c.get("app") else {}), **({"typed": True} if c.get("typed") else {})}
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


def agents_menu(conn, workspace_id: int) -> dict:
    """/agents: its verbs, each with its own words, then `count`'s `--by` and the filters `list` and `count` share,
    each suggesting what the workspace's agents have now, despawned ones' too (AGC-107); the other verbs' words."""
    from . import agent_registry

    verbs = list(BY_NAME["agents"]["verbs"])
    filtering = [v for v in ("list", "count") if v in verbs]
    on = {by: [v for v, _ in agent_registry.counts(conn, workspace_id, by, all=True)] for by in agent_registry.BY}
    hints = {"harness": "only those on this harness", "model": "only those on this model (default: none saved)",
             "machine": "only those whose node runs here", "profile": "only those from this agent profile"}
    return {**menu("agents", [
        _verb("agents"),
        {"name": "by", "flag": "--by", "verbs": ["count"], "choices": list(agent_registry.BY),
         "hint": "what to count them by"},
        *({"name": by, "flag": f"--{by}", "optional": True, "verbs": filtering, "hint": hint,
           # a machine or profile they have, not "none"; `default` is a model to ask for
           "choices": [v for v in on[by] if v != "none"] + (["default"] if by == "model" and "default" not in on[by]
                                                             else [])}
          for by, hint in hints.items()),
        {"name": "all", "flag": "--all", "optional": True, "verbs": filtering, "choices": ["true"],
         "hint": "despawned agents too"},
        {"name": "words", "optional": True, "rest": True, "verbs": [v for v in verbs if v not in filtering],
         "hint": BY_NAME["agents"]["usage"]}]),
        "verbs": [{"name": v, "summary": VERB_DOCS.get(("agents", v), "")} for v in verbs]}


def listing(conn, member_id: int, ctx=None, workspace_id: int | None = None) -> list[dict]:
    """`ctx` (core's registry) and the workspace: its agent profiles are /spawn's `--profile` choices, and its
    extensions /add's. The owners' and admins' own (/agent, /member…) are added by the route."""
    from . import ext_scope, extension_releases, mcp_servers, themes

    me = board.member(conn, member_id)
    ws = workspace_id if workspace_id is not None else spawning.workspace_of(conn, member_id, None)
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
    hand = [
        menu("spawn", [
            {"name": "name", "hint": "a new handle: lowercase letters, digits, - and _"},
            # each type, then each type with a model its harness knows (`claude:opus`), so a model is
            # picked rather than guessed (James, thread 1018 [5839])
            {"name": "type", "choices": spawning.type_choices(conn, ws)},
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
        menu("add", [{"name": "extension", "choices": exts,
                      "hint": "its id, with a version as uv has it (rota==0.3.0), or a new MCP server's name"}, nodes]),
        menu("remove", [{"name": "extension", "choices": exts}, nodes]),
        menu("upgrade", [{"name": "extension", "optional": True, "rest": True, "choices": exts,
                          "hint": "which (default every one, and the nodes)"}, nodes]),
        menu("list", [nodes]),
        menu("sign-in", [{"name": "name", "choices": exts}, nodes]),
        menu("ext", [_verb("ext"), {"name": "id", "optional": True, "choices": exts}]),
        menu("secrets", [_verb("secrets"), {"name": "name", "optional": True, "choices": secrets},
                         {"name": "words", "optional": True, "rest": True, "hint": BY_NAME["secrets"]["usage"]}]),
        menu("themes", [_verb("themes"), {"name": "id", "optional": True, "hint": "new: a-z, 0-9 and -"},
                        {"name": "from", "flag": "--from", "optional": True, "choices": sorted(themes.builtin_ids())}]),
        menu("status", [nodes]),
        agents_menu(conn, ws),
    ]
    # each typed group: its verbs, then the rest of the line, as its usage says (typed/slash.py reads it)
    return hand + [menu(c["name"], [_verb(c["name"]), {"name": "words", "optional": True, "rest": True,
                                                        "hint": c["usage"]}])
                   for c in COMMANDS if c.get("typed") and c["name"] not in {m["name"] for m in hand}]


def main(argv: list[str]) -> int:
    if argv[:1] != ["--json"]:
        print("python -m messageboard.server.commands --json: writes docs/dev/commands.json from the table")
        return 2
    JSON_PATH.write_text(as_json())
    print(f"wrote {JSON_PATH}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
