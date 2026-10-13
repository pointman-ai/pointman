"""An agent asking for an MCP server it doesn't have (James, thread 2255 [2780]), or a claude.ai connector
(James, thread 1018 [4229]: like Google Drive, which the person connected on claude.ai once).

A woken run gets the board and its project's own servers (`mcp = "board"`), and an agent can't widen
its own access. So it asks: `request_access(server, reason)` posts a decision from it in the thread it's
working in, for the workspace's owners, with "Allow <server>" and "Not now". When a person who's an
owner or admin there allows it (a tap in the apps, or a reply naming the option), the server goes on the
agent's `mcp_servers` in the registry (audited), and the answer, which @mentions the agent, wakes it in
that thread: its node resumes the session with the server added to its MCP config, so it carries on
where it was, with the tool. `mb wake grant` does the same from the machine.
"""

from __future__ import annotations

from . import agent_registry, audit, board, db, decisions

ALLOW = "Allow {server}"
NOT_NOW = "Not now"
CONNECTOR = "claude.ai "                     # a claude.ai connector's name, as Claude Code lists it (connectors.py)
CONNECT_URL = "https://claude.ai/settings/connectors"


def connector_name(asked: str, known: set[str] | None) -> str:
    """What an agent asked for, as a connector's full name when it named one: "Google Drive" or "claude.ai
    google drive" is "claude.ai Google Drive" when the machine lists that connector."""
    bare = asked[len(CONNECTOR):] if asked.lower().startswith(CONNECTOR) else asked
    for k in known or ():
        if k.startswith(CONNECTOR) and k[len(CONNECTOR):].lower() == bare.lower():
            return k
    return CONNECTOR + bare if asked.lower().startswith(CONNECTOR) else asked


def servers_on(conn, machine: str | None) -> set[str] | None:
    """The MCP servers its node last reported for a machine (node health's `mcp/<name>` parts, not the
    project-scoped `mcp/<name>@<folder>` ones); None if it hasn't reported."""
    if not machine:
        return None
    row = conn.execute("SELECT parts FROM node_health WHERE machine = ? ORDER BY reported_at DESC LIMIT 1",
                       (machine,)).fetchone()
    if row is None:
        return None
    ids = [p.get("id", "") for p in db.loads(row["parts"], []) or []]
    return {i[4:] for i in ids if i.startswith("mcp/") and "@" not in i}


def owners(conn, member_id: int) -> list[dict]:
    """Who decides: the agent's workspace's owners, else the board's owner."""
    ws = audit.workspace_of(conn, member_id)
    rows = conn.execute("""SELECT m.id, m.handle FROM workspace_members w JOIN members m ON m.id = w.member_id
                           WHERE w.workspace_id = ? AND w.role = 'owner' AND m.kind = 'human' ORDER BY m.id""",
                        (ws,)).fetchall()
    return [dict(r) for r in rows] or [dict(board.member(conn, db.owner_member(conn)))]


def request(conn, agent_id: int, server: str, reason: str, thread_id: int) -> int:
    """The agent's request, as a decision in its thread (inside the caller's transaction). Returns its id."""
    agent = board.member(conn, agent_id)
    if agent["kind"] != "agent":
        raise board.BoardError("request_access is for agents; a person changes an agent's settings in the apps")
    server = " ".join(str(server or "").split())
    machine = agent["wake_machine"] or agent["spawned_machine"] or agent["machine"]
    known = servers_on(conn, machine)
    server = connector_name(server, known)
    if not agent_registry.SERVER.match(server) or server in ("message-board", "pointman"):
        raise board.BoardError("server: an MCP server's name, as in the machine's Claude Code config (like "
                               "spacesheep), or a claude.ai connector (like \"claude.ai Google Drive\")")
    if server in agent_registry.mcp_servers_of(conn, agent_id):
        raise board.BoardError(f"you have {server} already: it's in your next run")
    connector = server.startswith(CONNECTOR)
    if known is not None and server not in known and not connector:
        have = ", ".join(sorted(known)) or "none"
        raise board.BoardError(f"{machine} has no MCP server called {server} (it has: {have}). A claude.ai connector "
                               f"is asked for as \"claude.ai <its name>\". Never ask a person to add a server by hand")
    reason = " ".join(str(reason or "").split())[:300]
    if not reason:
        raise board.BoardError("reason: what you need it for, in a line")
    root = board.message(conn, thread_id)
    who = " ".join(f"@{o['handle']}" for o in owners(conn, agent_id))
    if connector:
        name = server[len(CONNECTOR):]
        text = (f"{who} I'd like your claude.ai connector **{name}**: {reason}\n\n"
                f"If you allow it, my runs{f' on {machine}' if machine else ''} get it, and I carry on here with it.")
        if known is not None and server not in known:
            text += (f" It isn't connected on claude.ai yet: connect {name} at {CONNECT_URL} first, then allow it.")
    else:
        text = (f"{who} I'd like the **{server}** MCP server: {reason}\n\n"
                f"If you allow it, it's added to my runs{f' on {machine}' if machine else ''}, and I carry on here "
                f"with it.")
    mid = board.post(conn, root["channel_id"], agent_id, text, thread_id=root["thread_id"] or root["id"])
    meta = db.loads(board.message(conn, mid)["meta"], {}) or {}
    meta["access"] = {"agent": agent_id, "server": server}            # before attach, which reads it
    conn.execute("UPDATE messages SET meta = ? WHERE id = ?", (db.dumps(meta), mid))
    decisions.attach(conn, mid, [ALLOW.format(server=server), NOT_NOW], None)
    return mid


def grant(conn, agent_id: int, server: str, by: int, how: str) -> bool:
    """The server on the agent's list (inside the caller's transaction), audited. False if it was there."""
    have = agent_registry.mcp_servers_of(conn, agent_id)
    if server in have:
        return False
    ws = audit.workspace_of(conn, agent_id)
    agent_registry.edit(conn, agent_id, ws, by, {"mcp_servers": [*have, server]})
    audit.record(conn, by, "agent.mcp_grant", f"@{board.member(conn, agent_id)['handle']}",
                 {"server": server, "how": how}, workspace_id=ws)
    return True


ALLOW_RULE = "Allow for @{handle}"


def request_permission(conn, agent_id: int, rule: str, reason: str, thread_id: int) -> int:
    """An agent's ask for a Claude Code permission rule ("Bash(gh pr merge:*)": James, thread 649 [4359]),
    as a decision in its thread for the workspace's owners (inside the caller's transaction). Allowed, the
    rule goes on its registry entry and its node adds it to its runs' allowed tools. Returns the post's id."""
    agent = board.member(conn, agent_id)
    if agent["kind"] != "agent":
        raise board.BoardError("request_permission is for agents; a person changes an agent's settings in the apps")
    rule = " ".join(str(rule or "").split())
    if why := agent_registry.rule_problem(rule):
        raise board.BoardError(f"rule: {why}")
    if rule in agent_registry.permissions_of(conn, agent_id):
        raise board.BoardError(f"you have {rule} already: it's in your next run")
    reason = " ".join(str(reason or "").split())[:300]
    if not reason:
        raise board.BoardError("reason: what you need it for, in a line")
    machine = agent["wake_machine"] or agent["spawned_machine"] or agent["machine"]
    root = board.message(conn, thread_id)
    who = " ".join(f"@{o['handle']}" for o in owners(conn, agent_id))
    text = (f"{who} I'd like permission to run `{rule}` without asking: {reason}\n\n"
            f"If you allow it, my runs{f' on {machine}' if machine else ''} may do that from my next one on. "
            "You can take it back in my settings.")
    mid = board.post(conn, root["channel_id"], agent_id, text, thread_id=root["thread_id"] or root["id"])
    meta = db.loads(board.message(conn, mid)["meta"], {}) or {}
    meta["permission"] = {"agent": agent_id, "rule": rule}            # before attach, which reads it
    conn.execute("UPDATE messages SET meta = ? WHERE id = ?", (db.dumps(meta), mid))
    decisions.attach(conn, mid, [ALLOW_RULE.format(handle=agent["handle"]), NOT_NOW], None)
    return mid


def grant_permission(conn, agent_id: int, rule: str, by: int, how: str) -> bool:
    """The rule on the agent's list (inside the caller's transaction), audited. False if it was there."""
    have = agent_registry.permissions_of(conn, agent_id)
    if rule in have:
        return False
    ws = audit.workspace_of(conn, agent_id)
    agent_registry.edit(conn, agent_id, ws, by, {"permissions": [*have, rule]})
    audit.record(conn, by, "agent.permission_grant", f"@{board.member(conn, agent_id)['handle']}",
                 {"rule": rule, "how": how}, workspace_id=ws)
    return True


def _may_decide(conn, member_id: int, agent_id: int) -> bool:
    who = board.member(conn, member_id)
    ws = audit.workspace_of(conn, agent_id)
    role = conn.execute("SELECT role FROM workspace_members WHERE workspace_id = ? AND member_id = ?",
                        (ws, member_id)).fetchone()
    return who["kind"] == "human" and role is not None and role["role"] in ("owner", "admin")


def on_decided(conn, message_id: int, member_id: int, choice: int | None) -> bool:
    """A decision was answered or settled: if it's an access or permission request, allowed (option 1) by a
    person who's an owner or admin of the agent's workspace, grant it. Returns whether it granted."""
    meta = db.loads(board.message(conn, message_id)["meta"], {}) or {}
    if choice != 1:
        return False
    if (asked := meta.get("permission")) and _may_decide(conn, member_id, asked["agent"]):
        return grant_permission(conn, asked["agent"], asked["rule"], member_id, "decision")
    access = meta.get("access")
    if not access or not _may_decide(conn, member_id, access["agent"]):
        return False          # an agent, or someone without the say: the card records it, nothing changes
    return grant(conn, access["agent"], access["server"], member_id, "decision")
