"""Each agent's extensions (James, thread 2484 [3458]; grants for every kind, thread 10562 [10785]): granted with
PUT /v1/workspaces/{ws}/extensions/{name}/agents/{handle}, taken away with its DELETE, or `/agent <name> add|remove
<extension>` (`pm agent <name> add|remove <extension>`, the same words: thread 7431 [13773]). `/agent <name>` alone says what it has. `/agent <name> notes <text>`
sets the workspace's notes for it (agent_registry.py; AP6, MB-404), which its node adds after its persona; with no text
it clears them. `/agent <name> profile <id>` sets the agent profile it's from (one in the workspace's catalogue), as
PATCH …/agents/{handle} {"profile": …} does, and `none` clears it (loupe, thread 7431 [13647]): an agent that wasn't
spawned from one gets its persona from its next run.

An agent's own are its behaviours (guidance its node adds to that agent's runs: the registry's `behaviors`), the
workspace's MCP servers (mcp_servers.py: a grant puts it on that server's `agents`, as Allow does) and claude.ai
connectors (Claude Code's own, `claude.ai Gmail`: on its registry entry's `mcp_servers`, with nothing core could
describe). Any extension else (Blender, Rota, GitHub, an `[mcp]` one like Spacesheep, which every agent on its node
gets) is for whole nodes or the workspace: `pm add`. Only a workspace's owners and admins grant, as they change an
agent's other settings; each change is audited. The agent's node still adds only what it has installed and allowed.
"""

from __future__ import annotations

from . import agent_registry, audit, board, ext_scope, extension_releases, mcp_servers

USAGE = "/agent <name> [add|remove <extension> | notes <text> | profile <id|none>]"


class Missing(LookupError):
    """No such agent, or no extension of a kind an agent is granted (a 404)."""


def parse(text: str) -> tuple[str, str, str | None] | None:
    """'/agent cairn add karpathy' -> ('cairn', 'add', 'karpathy'); '/agent cairn' -> ('cairn', 'list',
    None); '/agent cairn notes Ship on Fridays.' -> ('cairn', 'notes', 'Ship on Fridays.'), the text as written,
    lines and all ('' clears them); '/agent cairn profile cairn' -> ('cairn', 'profile', 'cairn') ('none' clears
    it); '/agent scene add claude.ai Gmail' -> ('scene', 'add', 'claude.ai Gmail'), a connector's name as Claude Code
    has it; None if the post isn't /agent."""
    parts = (text or "").strip().split()
    if not parts or parts[0].lower() != "/agent":
        return None
    if len(parts) == 2:
        return parts[1].lstrip("@").lower(), "list", None
    if len(parts) >= 3 and parts[2].lower() == "notes":
        rest = (text or "").strip()[len(parts[0]):].lstrip()[len(parts[1]):].lstrip()[len(parts[2]):]
        return parts[1].lstrip("@").lower(), "notes", rest.strip()
    name = " ".join(parts[3:])
    if len(parts) > 3 and parts[2].lower() in ("add", "remove") and name.startswith(agent_registry.CONNECTOR):
        return parts[1].lstrip("@").lower(), parts[2].lower(), name
    if len(parts) != 4 or parts[2].lower() not in ("add", "remove", "profile"):
        raise board.BoardError(f"usage: {USAGE}")
    return parts[1].lstrip("@").lower(), parts[2].lower(), parts[3].lower()


def behaviours(registry, conn, workspace_id: int) -> list[str]:
    """The workspace's behaviours, by id: the packaged extensions an agent is granted (not a process carrying a
    [behavior]: its guidance is every run's on its nodes)."""
    return sorted(i for i, (m, _source) in extension_releases.manifests(registry, conn, workspace_id=workspace_id).items()
                  if m.guidance_only)


def profiles(registry, conn, workspace_id: int) -> list[str]:
    """The workspace's agent profiles, by id: what an agent can be from."""
    return sorted(i for i, (m, _source) in extension_releases.manifests(registry, conn, workspace_id=workspace_id).items()
                  if m.agent is not None)


def agents(conn, workspace_id: int) -> list[str]:
    """The workspace's agents, by handle: the registry's (agent_registry.IN_REGISTRY), not despawned ones."""
    return [r["handle"] for r in conn.execute(
        f"""SELECT m.handle FROM members m JOIN workspace_members w ON w.member_id = m.id
           LEFT JOIN agent_settings s ON s.member_id = m.id
           WHERE w.workspace_id = ? AND m.kind = 'agent' AND {agent_registry.IN_REGISTRY} AND m.despawned_at IS NULL
           ORDER BY m.handle""", (workspace_id,))]


def may(conn, p, workspace_id: int) -> None:
    role = conn.execute("SELECT role FROM workspace_members WHERE workspace_id = ? AND member_id = ?",
                        (workspace_id, p.member_id)).fetchone()
    if p.kind != "human" or role is None or role["role"] not in ("owner", "admin"):
        raise PermissionError("only a workspace's owners and admins grant an agent extensions (an agent asks for "
                              "an MCP server with ask_mcp_server)")


def kind_of(registry, conn, workspace_id: int, name: str) -> str | None:
    """What granting `name` to an agent means: mcp (a server's agents), behaviour, connector, or None."""
    if name.startswith(agent_registry.CONNECTOR):
        return "connector"
    if conn.execute("SELECT 1 FROM mcp_servers WHERE workspace_id = ? AND name = ?", (workspace_id, name)).fetchone():
        return "mcp"
    if name in behaviours(registry, conn, workspace_id):
        return "behaviour"
    return None


def grant(conn, registry, p, workspace_id: int, name: str, handle: str, on: bool) -> bool:
    """Give an agent an extension (`on`) or take it away, as person `p`, inside the caller's transaction. False when
    it had it already (or didn't). PermissionError for anyone but an owner or admin; Missing for an agent or an
    extension that isn't there; board.BoardError for a name that's no extension of an agent's kind."""
    may(conn, p, workspace_id)
    handle = handle.strip().lstrip("@").lower()
    if handle not in agents(conn, workspace_id):
        raise Missing(f"there's no agent @{handle} here")
    kind = kind_of(registry, conn, workspace_id, name)
    if kind is None:
        if name in extension_releases.manifests(registry, conn, workspace_id=workspace_id) or name == "github":
            raise board.BoardError(f"{name} is for whole nodes or the workspace, not one agent: `pm add {name}` (or "
                                   "Add in the app's Extensions)")
        raise Missing(f"there's no behaviour or MCP server {name} in the workspace")
    agent_id = board.member_by_handle(conn, handle)["id"]
    if kind == "mcp":
        done = (mcp_servers.add_agent if on else mcp_servers.remove_agent)(conn, workspace_id, p.member_id, name,
                                                                           handle)
    else:
        field = "behaviors" if kind == "behaviour" else "mcp_servers"
        have = agent_registry.behaviors_of(conn, agent_id) if kind == "behaviour" \
            else agent_registry.mcp_servers_of(conn, agent_id)
        done = (name in have) != on
        if done:
            agent_registry.edit(conn, agent_id, workspace_id, p.member_id,
                                {field: [*have, name] if on else [x for x in have if x != name]})
            if kind == "behaviour":       # its entry's agents changed
                ext_scope.changed(conn, workspace_id, name, "granted" if on else "revoked")
    if done:
        audit.by(conn, p, "agent.extension", f"@{handle}", {"action": "add" if on else "remove", "extension": name,
                                                            "kind": kind}, workspace_id)
    return done


def notes(conn, p, workspace_id: int, handle: str, text: str) -> str:
    """`/agent <name> notes <text>`, as person `p` (inside the caller's transaction): the agent's notes set, or
    cleared with no text, audited as a PATCH is. What to tell them."""
    may(conn, p, workspace_id)
    if handle not in agents(conn, workspace_id):
        raise Missing(f"there's no agent @{handle} here")
    agent_id = board.member_by_handle(conn, handle)["id"]
    try:
        before, after = agent_registry.edit(conn, agent_id, workspace_id, p.member_id, {"notes": text or None})
    except agent_registry.Invalid as e:
        raise board.BoardError(str(e)) from None
    audit.by(conn, p, "agent.settings", f"mem_{agent_id}", {"handle": handle, "before": before, "after": after},
             workspace_id)
    return (f"**{handle}** has the workspace's notes now ({len(after['notes'])} characters): its node adds them to "
            "its next runs, after its persona.") if after["notes"] else \
        f"**{handle}** has no notes from the workspace now."


def profile(conn, registry, p, workspace_id: int, handle: str, name: str) -> str:
    """`/agent <name> profile <id>`, as person `p` (inside the caller's transaction): the agent profile it's from
    set, as PATCH …/agents/{handle} sets it (one in the workspace's catalogue), or cleared with `none`, audited as a
    PATCH is. What to tell them."""
    may(conn, p, workspace_id)
    if handle not in agents(conn, workspace_id):
        raise Missing(f"there's no agent @{handle} here")
    name = None if name == "none" else name
    there = profiles(registry, conn, workspace_id)
    if name is not None and name not in there:
        raise board.BoardError(f"{name} isn't an agent profile in the workspace's catalogue ("
                               + (f"its profiles: {', '.join(there)}" if there else "it has none")
                               + "): `pointman add <id>` adds one")
    agent_id = board.member_by_handle(conn, handle)["id"]
    try:
        before, after = agent_registry.edit(conn, agent_id, workspace_id, p.member_id, {"profile": name})
    except agent_registry.Invalid as e:
        raise board.BoardError(str(e)) from None
    audit.by(conn, p, "agent.settings", f"mem_{agent_id}", {"handle": handle, "before": before, "after": after},
             workspace_id)
    return (f"**{handle}** is from the {name} profile now: its next runs get its persona, skills and rules.") if name \
        else f"**{handle}** isn't from a profile now: its next runs go without one's persona."


def change(conn, registry, p, workspace_id: int, handle: str, action: str, ext: str | None) -> str:
    """/agent, as person `p` (inside the caller's transaction): what to tell them, in markdown."""
    try:
        if action == "notes":
            return notes(conn, p, workspace_id, handle, ext or "")
        if action == "profile":
            return profile(conn, registry, p, workspace_id, handle, ext or "")
        if action == "list":
            may(conn, p, workspace_id)
            if handle not in agents(conn, workspace_id):
                raise Missing(f"there's no agent @{handle} here")
            agent_id = board.member_by_handle(conn, handle)["id"]
            servers = [s["name"] for s in mcp_servers.listing(conn, workspace_id) if handle in s["agents"]]
            row = conn.execute("SELECT profile FROM agent_settings WHERE member_id = ?", (agent_id,)).fetchone()
            return (f"**{handle}** has profile: {(row and row['profile']) or 'none'}; behaviours: "
                    f"{', '.join(agent_registry.behaviors_of(conn, agent_id)) or 'none'}; MCP servers: "
                    f"{', '.join([*servers, *agent_registry.mcp_servers_of(conn, agent_id)]) or 'none'}")
        on = action == "add"
        kind = kind_of(registry, conn, workspace_id, ext)
        if not grant(conn, registry, p, workspace_id, ext, handle, on):
            return f"**{handle}** {'already has' if on else 'has no'} {ext}."
    except (PermissionError, Missing) as e:
        raise board.BoardError(str(e)) from None
    if kind == "behaviour":
        return f"**{handle}** has {ext} now: its node adds its guidance to every run it starts for it." if on else \
            f"**{handle}** no longer has {ext}: its next runs go without it."
    return f"**{handle}** has the {ext} MCP server now: its session restarts with it once it's idle." if on else \
        f"**{handle}** no longer has {ext}: its session restarts without it once it's idle."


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
    meta = {"agent_notes": {"agent": parsed[0]}} if parsed[1] == "notes" else \
        {"agent_profile": {"agent": parsed[0], "profile": None if parsed[2] == "none" else parsed[2]}} \
        if parsed[1] == "profile" else {"agent_extension": dict(zip(("agent", "action", "extension"), parsed))}
    return board.post(conn, root["channel_id"], p.member_id, f"🧩 {said}", thread_id=root["thread_id"] or root["id"],
                      meta=meta)


def listing(conn, registry, workspace_id: int) -> dict:
    """/agent in the "/" menu, for owners and admins: its agents, then what each can add or remove, or the profiles
    it can be from."""
    from .commands import menu

    names = agents(conn, workspace_id)
    exts = sorted(behaviours(registry, conn, workspace_id) + [s["name"] for s in mcp_servers.listing(conn, workspace_id)])
    return menu("agent", [{"name": "name", "choices": names},
                          {"name": "action", "optional": True, "choices": ["add", "remove", "notes", "profile"]},
                          {"name": "extension", "optional": True, "choices": exts,
                           "choices_by": {"arg": "action",
                                          "values": {"profile": [*profiles(registry, conn, workspace_id), "none"]}},
                           "hint": "a behaviour (like karpathy) or an MCP server (like linear); after profile, a profile"}])
