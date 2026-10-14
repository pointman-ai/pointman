"""Each agent's extensions, from a thread or a terminal (James, thread 2484 [3458]): `/agent <name>
add|remove <extension>` in a thread, and `pointman agent <name> add|remove <extension>` in a terminal,
which runs it through POST …/commands/run and posts nothing. `/agent <name>` alone says what it has.

An agent's own are its behaviours (guidance its node adds to that agent's runs: the registry's `behaviors`)
and the workspace's MCP servers (mcp_servers.py: `/agent <name> add linear` puts it on that server's `agents`,
as Allow does). Any extension else (Blender, Rota, GitHub, an `[mcp]` one like Spacesheep, which every agent on
its node gets) is for a whole node or the workspace: `pointman add`. Only a workspace's owners and admins change
an agent's extensions, as with its other settings; each change is audited. The agent's node still adds only what
it has installed and allowed.
"""

from __future__ import annotations

from . import agent_registry, audit, board, extension_releases, mcp_servers

USAGE = "/agent <name> [add|remove <extension>]"


def parse(text: str) -> tuple[str, str, str | None] | None:
    """'/agent cairn add karpathy' -> ('cairn', 'add', 'karpathy'); '/agent cairn' -> ('cairn', 'list',
    None); None if the post isn't /agent."""
    parts = (text or "").strip().split()
    if not parts or parts[0].lower() != "/agent":
        return None
    if len(parts) == 2:
        return parts[1].lstrip("@").lower(), "list", None
    if len(parts) != 4 or parts[2].lower() not in ("add", "remove"):
        raise board.BoardError(f"usage: {USAGE}")
    return parts[1].lstrip("@").lower(), parts[2].lower(), parts[3].lower()


def per_agent(registry, conn, workspace_id: int) -> dict[str, str]:
    """The workspace's extensions an agent can have, by id: 'behavior' or 'mcp'."""
    out = {}
    for i, (m, _source) in extension_releases.manifests(registry, conn, workspace_id=workspace_id).items():
        if m.behavior is not None:
            out[i] = "behavior"
        elif m.mcp:
            out[i] = "mcp"
    return out


def agents(conn, workspace_id: int) -> list[str]:
    """The workspace's agents, by handle (not their sessions, nor despawned ones)."""
    return [r["handle"] for r in conn.execute(
        """SELECT m.handle FROM members m JOIN workspace_members w ON w.member_id = m.id
           WHERE w.workspace_id = ? AND m.kind = 'agent' AND m.session_id IS NULL AND m.despawned_at IS NULL
           ORDER BY m.handle""", (workspace_id,))]


def may(conn, p, workspace_id: int) -> None:
    role = conn.execute("SELECT role FROM workspace_members WHERE workspace_id = ? AND member_id = ?",
                        (workspace_id, p.member_id)).fetchone()
    if p.kind != "human" or role is None or role["role"] not in ("owner", "admin"):
        raise board.BoardError("only a workspace's owners and admins change an agent's extensions "
                               "(an agent asks for a server with request_access)")


def change(conn, registry, p, workspace_id: int, handle: str, action: str, ext: str | None) -> str:
    """Do it, as person `p` (inside the caller's transaction): what to tell them, in markdown."""
    may(conn, p, workspace_id)
    if handle not in agents(conn, workspace_id):
        raise board.BoardError(f"there's no agent @{handle} here")
    agent_id = board.member_by_handle(conn, handle)["id"]
    behaviors = agent_registry.behaviors_of(conn, agent_id)
    granted = agent_registry.mcp_servers_of(conn, agent_id)      # claude.ai connectors (and names from before)
    servers = {s["name"]: s for s in mcp_servers.listing(conn, workspace_id)}
    if action == "list":
        has = [n for n, s in servers.items() if s["agents"] == "all" or handle in s["agents"]]
        return (f"**{handle}** has behaviours: {', '.join(behaviors) or 'none'}; "
                f"MCP servers: {', '.join([*has, *granted]) or 'none'}")
    if ext in servers:
        if action == "remove" and servers[ext]["agents"] == "all":
            raise board.BoardError(f"{ext} is for every agent: change its agents in Settings › MCP servers")
        done = (mcp_servers.add_agent if action == "add" else mcp_servers.remove_agent)(
            conn, workspace_id, p.member_id, ext, handle)
        if not done:
            return f"**{handle}** {'already has' if action == 'add' else 'has no'} {ext}."
        audit.by(conn, p, "agent.extension", f"@{handle}", {"action": action, "extension": ext, "kind": "server"},
                 workspace_id)
        if action == "remove":
            return f"**{handle}** no longer has {ext}: its session restarts without it once it's idle."
        return f"**{handle}** has the {ext} MCP server now: its session restarts with it once it's idle."
    kinds = per_agent(registry, conn, workspace_id)
    kind = kinds.get(ext) or ("behavior" if ext in behaviors else "granted" if ext in granted else None)
    if kind == "mcp":
        raise board.BoardError(f"{ext} serves every agent on a node it's installed on: `pointman add {ext}` (or Add "
                               "in the app's Extensions)")
    if kind is None:
        every = extension_releases.manifests(registry, conn, workspace_id=workspace_id)
        if ext in every or ext == "github":
            raise board.BoardError(f"{ext} is for a whole node or the workspace, not one agent: "
                                   f"`pointman add {ext}` (or Add in the app's Extensions)")
        own = sorted([k for k, v in kinds.items() if v == "behavior"] + list(servers))
        raise board.BoardError(f"there's no behaviour or MCP server {ext} in the workspace "
                               f"(an agent's own: {', '.join(own) or 'none yet'})")
    if kind == "granted" and action == "add":
        raise board.BoardError(f"there's no MCP server {ext} in the workspace: add it in Settings › MCP servers")
    have = behaviors if kind == "behavior" else granted
    if (ext in have) == (action == "add"):
        return f"**{handle}** {'already has' if action == 'add' else 'has no'} {ext}."
    field = "behaviors" if kind == "behavior" else "mcp_servers"
    new = [*have, ext] if action == "add" else [x for x in have if x != ext]
    agent_registry.edit(conn, agent_id, workspace_id, p.member_id, {field: new})
    audit.by(conn, p, "agent.extension", f"@{handle}", {"action": action, "extension": ext, "kind": kind},
             workspace_id)
    if action == "remove":
        return f"**{handle}** no longer has {ext}: its next runs go without it."
    return f"**{handle}** has {ext} now: its node adds its guidance to every run it starts for it."


def run(conn, registry, p, text: str, *, thread_id: int | None, workspace_id: int) -> int | None:
    """A post that's /agent does that, and is posted as a note of it: returns the note's id, or None if
    the text is an ordinary post. Inside the caller's transaction."""
    parsed = parse(text)
    if parsed is None:
        return None
    if thread_id is None:
        raise board.BoardError("/agent goes in a thread: reply with it there")
    said = change(conn, registry, p, workspace_id, *parsed)
    root = board.message(conn, thread_id)
    return board.post(conn, root["channel_id"], p.member_id, f"🧩 {said}", thread_id=root["thread_id"] or root["id"],
                      meta={"agent_extension": dict(zip(("agent", "action", "extension"), parsed))})


def listing(conn, registry, workspace_id: int) -> dict:
    """/agent in the "/" menu, for owners and admins: its agents, then what each can add or remove."""
    names = agents(conn, workspace_id)
    exts = sorted([k for k, v in per_agent(registry, conn, workspace_id).items() if v == "behavior"]
                  + [s["name"] for s in mcp_servers.listing(conn, workspace_id)])
    return {"name": "agent", "usage": "/agent <name> add|remove <extension> · /agent <name>",
            "summary": "An agent's own extensions: a behaviour's guidance in its runs, or an MCP server for them",
            "args": [{"name": "name", "choices": names},
                     {"name": "action", "optional": True, "choices": ["add", "remove"]},
                     {"name": "extension", "optional": True, "choices": exts,
                      "hint": "a behaviour (like karpathy) or an MCP server (like linear)"}]}
