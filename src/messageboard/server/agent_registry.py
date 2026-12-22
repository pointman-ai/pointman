"""The agent registry (PRD step 2): each agent's settings in core, where the apps can see and edit
them. Which machine runs it, in which folder, with which harness and model, its MCP mode, whether
it's resident, and its limits.

- **Seeded by spawning.** A /spawn its node has set up fills the agent's row (`from_spawn`, source
  `node`), but never over settings someone edited in core (source `core`).
- **Edited by owners and admins** (PATCH /v1/workspaces/{ws}/agents/{handle}), every change
  audited with what it was before.
- **The node has the last word** on how a session acts (its permission mode and tools, node-allow.toml). The
  registry says what's wanted, in any absolute folder (James, thread 649 [12181]).
- **Behaviours** (docs/dev/behaviors.md) are extension ids switched on for the agent. Core sends them
  with each run it starts; the node adds only those it has installed and allowed to the wake prompt.
- **MCP servers** are the workspace's (mcp_servers.py), each saying which agents it's for. `mcp_servers` here
  holds the claude.ai connectors a person granted it (mcp_access.py), which aren't servers core can describe;
  names granted before the workspace's servers wait there until a server of that name is made, which takes them.
- **Permissions** (`permissions`) are Claude Code permission rules ("Bash(gh pr merge:*)") a person set for it
  (an agent asks for its machine's settings file instead: permissions.py, MB-722): its node adds them to its runs'
  allowed tools, unless its node-allow.toml turns grants off. Nothing too broad (`rule_problem`).
- **Profile** (`profile`) is the id of the agent profile it's from (an extension with `[agent]`;
  docs/dev/extensions.md, "Agent profiles"): a spawn from one seeds it, and owners and admins can set it
  to another in the workspace's catalogue, or clear it. Core sends it with each wake, and the node adds
  the profile's persona to the prompt.
- **Notes** (`notes`; AP6, MB-404) are the workspace's own words for it, at most 4000 characters, set by owners and
  admins (PATCH, or `/agent <handle> notes <text>`). Core sends them with each wake, and the node adds them after
  the persona, so a profile's agent can be told this workspace's ways without forking the profile; an upgrade never
  touches them. Editing them alone leaves the row's source as it was, so a spawn still seeds it.
- **Voice** (`voice`, `voice_speed`; VOICE-4) is how it sounds in a call: the voice engine's id for one of its
  voices (Kokoro's, like `af_heart`; core keeps no list, the voice extension owns the engine) and how fast it
  speaks (0.5–2.0, 1 by default). Null is no voice yet. No two agents in a workspace share one (`Taken`); a
  despawned agent's is free to take. Set by owners and admins, like notes leaving the row's source as it was.
- **Memory seed** (`memory_seed`): the profile version whose memory folder seeded its memories, once
  (spawning.ready); not a setting.
"""

from __future__ import annotations

import re

from ..typed import jobparams
from . import board, db, names, sessions, extension_releases

# the registry's agents: those with a token of their own, and sessions' members once registered (a session that
# chose a name and posts under it, #board-eng [7940]); the other sessions aren't agents to set up. For a read with
# members as `m` and agent_settings as `s`, so every list of agents has the same ones (MB-777: /agent left out
# shipwright, a registered session's agent, that GET …/agents lists)
IN_REGISTRY = "(m.session_id IS NULL OR s.folder IS NOT NULL)"

MCP_MODES = ("board", "all")
# each limit is 0 to its top (iobugs, thread 7376): a run of a week, a budget no run comes near, a run a second
LIMIT_TOPS = {"max_minutes": 7 * 24 * 60, "max_budget_usd": 10_000, "max_runs_per_hour": 3600}
LIMITS = tuple(LIMIT_TOPS)
FIELDS = ("machine", "folder", "harness", "model", "mcp", "resident", "limits", "behaviors", "mcp_servers",
          "permissions", "profile", "notes", "voice", "voice_speed")
MAX_NOTES = 4000
VOICE = re.compile(r"^[a-z0-9_]{1,32}$")    # a voice's id in the engine (Kokoro's af_heart)
VOICE_SPEEDS = (0.5, 2.0)
# settings no node seeds (from_spawn): editing only these leaves the row's source as it was
UNSEEDED = ("notes", "voice", "voice_speed")
MODEL = re.compile(r"^[A-Za-z0-9._:\[\]/#-]{1,100}$")
MACHINE = re.compile(r"^[^\x00-\x1f/]{1,64}$")
BEHAVIOR = re.compile(r"^[a-z][a-z0-9_]{1,31}$")    # an extension's id (extensions/manifest.py)
MAX_BEHAVIORS = 16
# an MCP server's name in a Claude Code config, or a claude.ai connector as Claude Code lists it ("claude.ai Google
# Drive", agent/connectors.py; James, thread 1018 [4229])
SERVER = re.compile(r"^(?:[A-Za-z0-9][A-Za-z0-9_.-]{0,63}|claude\.ai [A-Za-z0-9][A-Za-z0-9 ._-]{0,60})$")
CONNECTOR = "claude.ai "
MAX_SERVERS = 20
MAX_PERMISSIONS = 30
# a Claude Code permission rule: a tool, or a tool and what it may do ("Bash(gh pr merge:*)", "Edit(src/**)")
RULE = re.compile(r"^(?P<tool>[A-Za-z][A-Za-z0-9_-]*(?:__[A-Za-z0-9_.-]+){0,2})(?:\((?P<arg>[^()\n\x00]{1,200})\))?$")
TOOLS = ("Bash", "Edit", "MultiEdit", "Write", "NotebookEdit", "Read", "Glob", "Grep", "WebFetch", "WebSearch")
NEEDS_ARG = ("Bash", "Edit", "MultiEdit", "Write", "NotebookEdit")       # bare, each lets it do anything of that kind
POINTMAN = ("pointman", "pm", "mb", "pointman-node", "mb-node")


def rule_problem(rule) -> str | None:
    """Why a permission rule can't be granted, or None: a known tool (or an MCP server's), never one so
    broad it's every command or every file, nor Pointman's own commands (those that act as a person
    stay with the person) or the board's tools (every run has them)."""
    if not isinstance(rule, str) or not (m := RULE.match(rule.strip())):
        return "a Claude Code permission rule, like Bash(gh pr merge:*) or Edit(src/**)"
    tool, arg = m["tool"], (m["arg"] or "").strip()
    if tool.startswith("mcp__"):
        if tool.split("__")[1] in ("pointman", "message-board"):
            return "the board's tools are every run's already"
        return None
    if tool not in TOOLS:
        return f"{tool} isn't a tool a rule can name ({', '.join(TOOLS)}, or mcp__<server>__<tool>)"
    if tool in NEEDS_ARG and (not arg or not arg.strip("*: /~.")):
        return f"{tool} on its own (or with only wildcards) is every {'command' if tool == 'Bash' else 'file'}: name what"
    if tool == "Bash":
        first = arg.split()[0].rstrip(":*") if arg.split() else ""
        if first in POINTMAN:
            return "Pointman's own commands: the ones agents may run are theirs already, and the rest act as a person"
        if first in ("sudo", "su", "doas"):
            return "nothing as another user"
    return None

class Invalid(ValueError):
    pass


class Taken(ValueError):
    """A voice another agent in the workspace has."""


def check(changes: dict) -> dict:
    """Settings as core stores them, or Invalid saying which one and why."""
    out = {}
    for key, value in changes.items():
        if key == "machine":
            if value is not None and not MACHINE.match(str(value)):
                raise Invalid("machine: a machine's name (no slashes, at most 64 characters)")
        elif key == "folder":
            if value is not None:
                value = str(value)
                # ~ alone is the home folder, as the node takes it (MB-587: a /spawn into ~ was never registered)
                if not (value == "~" or value.startswith("/") or value.startswith("~/")) or "\x00" in value \
                        or "\n" in value or len(value) > 500 or "/../" in value + "/":
                    raise Invalid("folder: an absolute path (or ~, or ~/…), without ..")
        elif key == "harness":
            if not isinstance(value, str) or not BEHAVIOR.fullmatch(value):
                raise Invalid("harness: a harness extension's id (a-z, 0-9 and _)")
        elif key == "model":
            if value is not None and not MODEL.match(str(value)):
                raise Invalid("model: a model's name")
        elif key == "mcp":
            if value not in MCP_MODES:
                raise Invalid(f"mcp: one of {', '.join(MCP_MODES)}")
        elif key == "resident":
            value = 1 if value else 0
        elif key == "limits":
            if value is not None:
                if not isinstance(value, dict) or set(value) - set(LIMITS):
                    raise Invalid(f"limits: any of {', '.join(LIMITS)}")
                for k, v in value.items():
                    if v is not None and not board.within(v, 0, LIMIT_TOPS[k]):
                        raise Invalid(f"limits.{k}: a number from 0 to {LIMIT_TOPS[k]}")
                value = db.dumps({k: v for k, v in value.items() if v is not None}) or None
        elif key == "behaviors":
            if value is not None:
                if not isinstance(value, list) or len(value) > MAX_BEHAVIORS \
                        or not all(isinstance(b, str) and BEHAVIOR.match(b) for b in value):
                    raise Invalid(f"behaviors: up to {MAX_BEHAVIORS} extension ids (a-z, 0-9 and _)")
                value = db.dumps(list(dict.fromkeys(value))) if value else None
        elif key == "mcp_servers":
            if value is not None:
                if not isinstance(value, list) or len(value) > MAX_SERVERS \
                        or not all(isinstance(s, str) and SERVER.match(s) and s not in ("message-board", "pointman")
                                   for s in value):
                    raise Invalid(f"mcp_servers: up to {MAX_SERVERS} MCP servers' names, as in the machine's "
                                  "Claude Code config")
                value = db.dumps(list(dict.fromkeys(value))) if value else None
        elif key == "permissions":
            if value is not None:
                if not isinstance(value, list) or len(value) > MAX_PERMISSIONS:
                    raise Invalid(f"permissions: up to {MAX_PERMISSIONS} Claude Code permission rules")
                for r in value:
                    if why := rule_problem(r):
                        raise Invalid(f"permissions: {r!r}: {why}")
                value = db.dumps(list(dict.fromkeys(r.strip() for r in value))) if value else None
        elif key == "profile":
            # that it's a profile in the workspace's catalogue is the route's to check (extension_releases)
            if value is not None and not (isinstance(value, str) and BEHAVIOR.match(value)):
                raise Invalid("profile: an agent profile's id (a-z, 0-9 and _)")
        elif key == "notes":
            if value is not None:
                if not isinstance(value, str) or len(value.strip()) > MAX_NOTES or "\x00" in value:
                    raise Invalid(f"notes: text of at most {MAX_NOTES} characters")
                value = value.strip() or None
        elif key == "voice":
            if value is not None and not (isinstance(value, str) and VOICE.match(value)):
                raise Invalid("voice: a voice's id in the voice engine, like af_heart (a-z, 0-9 and _, at most 32)")
        elif key == "voice_speed":
            if value is None:
                value = 1.0
            elif not board.within(value, *VOICE_SPEEDS):
                raise Invalid(f"voice_speed: a number from {VOICE_SPEEDS[0]} to {VOICE_SPEEDS[1]} (1: as the engine "
                              "speaks)")
            value = float(value)
        else:
            raise Invalid(f"{key}: not a setting")
        out[key] = value
    return out


def limits(value: str | None) -> dict:
    """A row's limits, those within bounds (one stored before limits had tops is left out)."""
    return {k: v for k, v in (db.loads(value, {}) or {}).items()
            if k in LIMIT_TOPS and board.within(v, 0, LIMIT_TOPS[k])}


def behaviors(value: str | None) -> list[str]:
    """A row's behaviours, as a list."""
    return db.loads(value, []) or []


def behaviors_of(conn, member_id: int) -> list[str]:
    row = conn.execute("SELECT behaviors FROM agent_settings WHERE member_id = ?", (member_id,)).fetchone()
    return behaviors(row["behaviors"]) if row else []


def mcp_servers_of(conn, member_id: int) -> list[str]:
    row = conn.execute("SELECT mcp_servers FROM agent_settings WHERE member_id = ?", (member_id,)).fetchone()
    return behaviors(row["mcp_servers"]) if row else []


def from_spawn(conn, member_id: int, machine: str, folder: str, harness: str, model: str | None,
               profile: str | None = None, resident: bool | None = None) -> None:
    """A spawned agent its machine has set up (spawning.ready): its machine, folder, harness and model as the
    /spawn gave them, and the profile it's from (none: it isn't), as a node's wake.toml would have said
    (source `node`, so never over settings edited in core). `resident` is a profile's say; None leaves it
    as it was, as are its other settings. The Rust node keeps no wake.toml (MB-349): core's wakes learn
    them here. Invalid for a setting the registry can't keep: the spawn says so (MB-587), never "ready" for an
    agent nothing would wake."""
    row = check({"machine": machine, "folder": folder, "harness": harness, "model": model, "profile": profile,
                 "resident": bool(resident)})
    keep = "agent_settings.resident" if resident is None else "excluded.resident"
    ws = conn.execute("SELECT workspace_id FROM workspace_members WHERE member_id = ? ORDER BY workspace_id "
                      "LIMIT 1", (member_id,)).fetchone()
    conn.execute(f"""INSERT INTO agent_settings (member_id, workspace_id, machine_id, folder, harness, model, profile,
                                                resident, source, updated_at)
                    VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'node', ?)
                    ON CONFLICT(member_id) DO UPDATE SET machine_id = excluded.machine_id, folder = excluded.folder,
                        harness = excluded.harness, model = excluded.model, profile = excluded.profile,
                        resident = {keep}, updated_at = excluded.updated_at
                    WHERE agent_settings.source = 'node'""",
                 (member_id, ws[0] if ws else 1, names.known_machine(conn, row["machine"]), row["folder"],
                  row["harness"], row["model"],
                  row["profile"], row["resident"], db.now()))


def harnesses(conn, workspace_id: int) -> dict[str, str]:
    """Harnesses in this workspace's catalogue, by extension id."""
    return {i: e.manifest.extension.name for i, e in
            sorted(extension_releases.catalogue(conn, workspace_id=workspace_id).items()) if e.manifest.harness is not None}


# what ListAgents and CountAgents filter by and count by (AGC-107): an agent with no model saved is on its harness's
# own, "default"; one with no machine or profile is "none"
BY = {"harness": "coalesce(s.harness, 'claude')", "model": "coalesce(nullif(s.model, ''), 'default')",
      "machine": "coalesce((SELECT name FROM machines WHERE id = s.machine_id), 'none')",
      "profile": "coalesce(nullif(s.profile, ''), 'none')"}
DEFAULT_MODEL = "default"


def filtered(workspace_id: int, *, harness: str | None = None, model: str | None = None, machine: str | None = None,
             profile: str | None = None, all: bool = False) -> tuple[str, list]:
    """SQL for a WHERE over members `m` and agent_settings `s` (LEFT JOINed), and its args: the workspace's agents in
    the registry with these settings, each given one exact (model `default`: none saved), despawned ones only with
    `all` (James, 84733 [115823]: /agents count and list, AGC-107)."""
    where = ["m.kind = 'agent'", IN_REGISTRY,
             "m.id IN (SELECT member_id FROM workspace_members WHERE workspace_id = ?)"]
    args: list = [workspace_id]
    if not all:
        where.append("m.despawned_at IS NULL")
    for name, value in (("harness", harness), ("machine", machine), ("profile", profile)):
        if value is not None:
            where.append(f"{BY[name]} = ?")
            args.append(value)
    if model is not None:
        where.append(f"{BY['model']} = ?" if model == DEFAULT_MODEL else "s.model = ?")
        args.append(model)
    return " AND ".join(where), args


def counts(conn, workspace_id: int, by: str, **filters) -> list[tuple[str, int]]:
    """How many of the workspace's agents (`filtered`) have each value of `by` (harness, model, machine or profile),
    most first, then by value: CountAgents, and `/<harness> migrate` alone."""
    where, args = filtered(workspace_id, **filters)
    return [(r[0], r[1]) for r in conn.execute(
        f"""SELECT {BY[by]}, count(*) FROM members m LEFT JOIN agent_settings s ON s.member_id = m.id
            WHERE {where} GROUP BY 1 ORDER BY 2 DESC, 1""", args)]


def member_harness_columns(alias: str = "m") -> str:
    """An agent or session's harness, read with its member row (never for people or robots)."""
    return (f"CASE WHEN {alias}.kind = 'agent' THEN COALESCE(cs.harness, cps.harness, "
            f"CASE WHEN cs.member_id IS NOT NULL OR cps.member_id IS NOT NULL THEN 'claude' END) "
            f"END AS harness")


def member_harness_joins(alias: str = "m") -> str:
    return (f"LEFT JOIN agent_settings cs ON cs.member_id = {alias}.id "
            f"LEFT JOIN agent_settings cps ON cps.member_id = {alias}.parent_id")


def require_harness(conn, workspace_id: int, harness: str) -> None:
    if harness not in harnesses(conn, workspace_id):
        raise Invalid(f"harness: {harness!r} isn't a harness extension in the workspace's catalogue (pm add {harness})")


def edit(conn, member_id: int, workspace_id: int, editor_id: int, changes: dict) -> tuple[dict, dict]:
    """Change an agent's settings (checked first). Returns (before, after), for the audit."""
    changes = check(changes)
    if "harness" in changes:
        require_harness(conn, workspace_id, changes["harness"])
    old = conn.execute(f"SELECT *, {names.machine_named('machine_id')} FROM agent_settings WHERE member_id = ?",
                       (member_id,)).fetchone()
    before = {k: old[k] for k in FIELDS} if old else {}
    if changes.get("mcp_servers"):
        # connectors only: any other server is the workspace's, which says its agents (one granted before stays)
        had = set(behaviors(old["mcp_servers"])) if old else set()
        if new := [s for s in behaviors(changes["mcp_servers"]) if not s.startswith(CONNECTOR) and s not in had]:
            raise Invalid(f"mcp_servers: {new[0]} isn't a claude.ai connector. The workspace's MCP servers are "
                          f"granted to agents themselves: `pm agent <agent> add {new[0]}`")
    if changes.get("voice"):
        take_voice(conn, member_id, old["workspace_id"] if old else workspace_id, changes["voice"])
    # notes and a voice aren't anything a node seeds (from_spawn), so they leave the row's source as it was
    core = bool(set(changes) - set(UNSEEDED))
    if old is None:
        conn.execute("""INSERT INTO agent_settings (member_id, workspace_id, source, updated_at, updated_by)
                        VALUES (?, ?, ?, ?, ?)""", (member_id, workspace_id, "core" if core or not changes else "node",
                                                    db.now(), editor_id))
    if changes:
        # its machine by number (TYPES-19): one core knows, else "no machine called X" (register makes one first)
        cols = {("machine_id" if k == "machine" else k): (names.known_machine(conn, v) if k == "machine" else v)
                for k, v in changes.items()}
        sets = ", ".join(f"{k} = ?" for k in cols) + (", source = 'core'" if core else "")
        conn.execute(f"UPDATE agent_settings SET {sets}, updated_at = ?, updated_by = ? "
                     f"WHERE member_id = ?", (*cols.values(), db.now(), editor_id, member_id))
    new = conn.execute(f"SELECT *, {names.machine_named('machine_id')} FROM agent_settings WHERE member_id = ?",
                       (member_id,)).fetchone()
    return before, {k: new[k] for k in FIELDS}


def take_voice(conn, member_id: int, workspace_id: int, voice: str) -> None:
    """Taken when another agent in the workspace has the voice; a despawned one's (or one's no longer in the
    workspace) is cleared, so it's free to take."""
    for r in conn.execute("""SELECT s.member_id, m.handle, m.despawned_at, w.member_id AS here
                             FROM agent_settings s JOIN members m ON m.id = s.member_id
                             LEFT JOIN workspace_members w ON w.member_id = s.member_id AND w.workspace_id = ?
                             WHERE s.workspace_id = ? AND s.voice = ? AND s.member_id <> ?""",
                          (workspace_id, workspace_id, voice, member_id)).fetchall():
        if r["despawned_at"] is None and r["here"] is not None:
            raise Taken(f"{voice} is @{r['handle']}'s voice already: give @{r['handle']} another first, or pick "
                        "another")
        conn.execute("UPDATE agent_settings SET voice = NULL WHERE member_id = ?", (r["member_id"],))


# ---------------------------------------------------------------- registering agents nothing wakes (#board-eng [7940])

UNREGISTERED_DAYS = 14     # an agent that posted (or was renamed) this recently and that nothing wakes is listed


def register(conn, member_id: int, workspace_id: int, editor_id: int, machine: str, folder: str,
             harness: str | None = None, model: str | None = None, resident: bool | None = None,
             own: bool = False) -> tuple[dict, dict]:
    """An agent core wakes from now on: its machine and folder in the registry (edit(), checked and audited by
    the caller), and woken on that machine as spawning.ready does for a spawned one. A session's member too: a
    session that chose a name posts under it, and once it's registered a mention wakes it there when its
    session is closed. `own`: the machine is the caller's own, vouched for by its node (the node's route), so
    one core hasn't met is made; else it's looked up, names.NotFound for a name no machine has. Returns
    (before, after)."""
    if not machine or not folder:
        raise Invalid("machine and folder: where it runs")
    changes = {"machine": machine, "folder": folder}
    changes |= {k: v for k, v in (("harness", harness), ("model", model), ("resident", resident)) if v is not None}
    # a person or an agent naming another machine: a lookup ("no machine called X"); only a node registering on its
    # own machine makes one (shipwright, thread 24392 [25253])
    machine = check(changes)["machine"]
    number = names.machine_number(conn, machine, make=True) if own else names.known_machine(conn, machine)
    before, after = edit(conn, member_id, workspace_id, editor_id, changes)
    conn.execute("UPDATE members SET wake = 1, wake_machine_id = ? WHERE id = ?", (number, member_id))
    return before, after


def unregistered(conn, workspace_id: int) -> list[dict]:
    """Agents that post under a name nothing wakes (James, #board-eng [7940]: shipwright and spark-triage lost
    their posts): the workspace's agent members, not despawned, with no folder in the registry, that posted in
    the last UNREGISTERED_DAYS days or were renamed then. Only agents that speak for themselves: a session's
    member once it has chosen a name (one still on its automatic one, message-board-56, is someone's passing
    session), or an agent with a token of its own (not @board or @github, which core posts as, nor a node's).

    Each is {member_id, handle, session_id, machine, folder, last_post_at, renamed_at, open}: where it seems to
    run, from its session as its machine reports it (machine_sessions, not one of a node's agents), else the
    member's own machine and folder, else (an agent's own token) its newest session's or post's machine. Either
    can be None when nothing says."""
    since = db.now() - UNREGISTERED_DAYS * 86400
    rows = conn.execute(f"""
        SELECT m.id, m.handle, m.session_id, {names.machine_named('m.machine_id')}, m.cwd, m.renamed_at,
               m.session_status, {names.machine_named('m.wake_machine_id')},
               (SELECT x.created_at FROM messages x WHERE x.id = (SELECT MAX(y.id) FROM messages y
                                                                  WHERE y.author_id = m.id AND y.deleted = 0))
                   AS last_post_at,
               (SELECT mc.name FROM messages x JOIN machines mc ON mc.id = x.machine_id
                WHERE x.id = (SELECT MAX(y.id) FROM messages y WHERE y.author_id = m.id AND y.machine_id IS NOT NULL))
                   AS post_machine
        FROM members m LEFT JOIN agent_settings s ON s.member_id = m.id
        WHERE m.kind = 'agent' AND m.despawned_at IS NULL AND s.folder IS NULL
          AND m.id IN (SELECT member_id FROM workspace_members WHERE workspace_id = ?)
          AND (CASE WHEN m.session_id IS NOT NULL THEN m.renamed_at IS NOT NULL
                    ELSE EXISTS (SELECT 1 FROM tokens t WHERE t.member_id = m.id AND t.kind = 'agent') END)
        ORDER BY m.handle""", (workspace_id,)).fetchall()
    out = []
    for r in rows:
        if not ((r["last_post_at"] or 0) > since or (r["renamed_at"] or 0) > since):
            continue
        machine, folder = None, None
        if r["session_id"]:
            s = conn.execute("""SELECT mc.name AS machine, s.cwd FROM machine_sessions s
                                JOIN machines mc ON mc.id = s.machine_id WHERE s.session_id = ? AND s.member_id IS NULL
                                ORDER BY s.seen_at DESC LIMIT 1""", (r["session_id"],)).fetchone()
            machine, folder = (s["machine"], s["cwd"]) if s else (None, None)
        else:
            # an agent with a token of its own: the newest session that spoke as it (one of its sessions' members)
            s = conn.execute(f"""SELECT {names.machine_named('machine_id')}, cwd FROM members WHERE parent_id = ?
                                AND session_id IS NOT NULL AND cwd IS NOT NULL
                                ORDER BY COALESCE(session_seen, created_at) DESC LIMIT 1""",
                             (r["id"],)).fetchone()
            machine, folder = (s["machine"], s["cwd"]) if s else (None, None)
        machine = machine or r["machine"] or r["wake_machine"] or r["post_machine"]
        folder = folder or r["cwd"]
        out.append({"member_id": r["id"], "handle": r["handle"], "session_id": r["session_id"], "machine": machine,
                    "folder": folder, "last_post_at": r["last_post_at"], "renamed_at": r["renamed_at"],
                    "open": bool(r["session_id"]) and r["session_status"] in sessions.OPEN})
    return out


UNREGISTERED_KEY = "agents/unregistered"     # core's records of them, one per machine (needs.py)
REGISTER_AT_ONCE = 20                         # handles one Register button names (a job's params stay small)


def _segment(machine: str) -> str:
    """A machine's name as one segment of a record's key (`[A-Za-z0-9_.+-]{1,32}`)."""
    return re.sub(r"[^A-Za-z0-9_.+-]", "-", machine)[:32] or "unknown"


def _named(handles: list[str]) -> str:
    """'@a', '@a and @b', '@a, @b and @c'."""
    at = [f"@{h}" for h in handles]
    return at[0] if len(at) == 1 else ", ".join(at[:-1]) + " and " + at[-1]


def unregistered_records(agents: list[dict]) -> list[dict]:
    """Core's Needs you records for unregistered() agents (#board-eng [7940]), for the workspace's owners and
    admins: one per machine they run on (`agents/unregistered/<machine>`), whose Register button has that
    machine's node register them (`agents.register`), and one for
    those nothing places (`agents/unregistered/unplaced`), registered from the CLI."""
    placed: dict[str, list[dict]] = {}
    unplaced = []
    for a in agents:
        if a["machine"] and a["folder"]:
            placed.setdefault(a["machine"], []).append(a)
        else:
            unplaced.append(a)
    out = []
    for machine in sorted(placed):
        group = placed[machine]
        now, later = group[:REGISTER_AT_ONCE], group[REGISTER_AT_ONCE:]
        handles = [a["handle"] for a in now]
        one = len(group) == 1
        title = (f"Nothing wakes @{handles[0]} on {machine}" if one
                 else f"Nothing wakes {len(group)} agents on {machine}")
        where = "; ".join(f"@{a['handle']} in {a['folder']}" for a in now)
        it, its, posts, is_not, runs = (("it", "its", "posts under its name", "isn't", "it runs") if one else
                                        ("them", "their", "post under their names", "aren't", "they run"))
        msg = (f"{_named(handles)} {posts}, but {'it' if one else 'they'} {is_not} registered, so a mention reaches "
               f"{it} only while {its} session is open. Register {it} where {runs} ({where}) and a mention wakes "
               f"{it} there.")
        if later:
            msg += f" {len(later)} more: on {machine}, pointman agents register <agent> --machine {machine} --folder F."
        out.append({"key": f"{UNREGISTERED_KEY}/{_segment(machine)}", "state": "blocked", "kind": "setup",
                    "app": "pointman", "title": title[:192], "msg": msg[:2048],
                    "actions": [{"title": "Register", "type": "job", "kind": "agents.register", "machine": machine,
                                 "params": jobparams.params("agents.register", {
                                     "handles": handles, "folders": {a["handle"]: a["folder"] for a in now}})}]})
    if unplaced:
        handles = [a["handle"] for a in unplaced]
        one = len(handles) == 1
        out.append({"key": f"{UNREGISTERED_KEY}/unplaced", "state": "blocked", "kind": "setup", "app": "pointman",
                    "title": (f"Nothing wakes @{handles[0]}" if one else f"Nothing wakes {len(handles)} agents")[:192],
                    "msg": (f"{_named(handles)} {'posts' if one else 'post'} on the board, but nothing wakes "
                            f"{'it' if one else 'them'}, and core can't tell where {'it runs' if one else 'they run'}. "
                            f"Register each where it runs: pointman agents register <agent> --machine M --folder F."
                            )[:2048],
                    "actions": []})
    return out
