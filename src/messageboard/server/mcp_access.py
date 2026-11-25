"""An agent asking for an MCP server it doesn't have (James, thread 2255 [2780]), or a claude.ai connector
(James, thread 1018 [4229]: like Google Drive, which the person connected on claude.ai once).

A woken run gets the board, its node's extensions and the workspace's MCP servers that are for it
(mcp_servers.py), and an agent can't widen its own access. So it asks: `ask_mcp_server(server, why, thread)` posts a
decision from it in the thread it's working in, for the workspace's owners, with "Allow <server>" and "Not
now". When a person who's an owner or admin there allows it (a tap in the apps, or a reply naming the option),
the agent goes on that server's `agents` (a claude.ai connector: on its own `mcp_servers` in the registry),
audited, and its node restarts its session with the server once it's idle; the answer, which @mentions the
agent, wakes it in that thread, so it carries on where it was, with the tool.

An extension in the workspace's catalogue is asked for the same way (EXT-173: one card to add a tool an agent found
with find_extensions): "Add <name>" says yes to it going on the agent's machine. The agent installs it then
(install_extension, as it may anyway), and one that signs in is signed in by the person who allowed it.
"""

from __future__ import annotations

from . import agent_registry, audit, board, db, decisions, mcp_servers, names

ALLOW = "Allow {server}"
NOT_NOW = "Not now"
CONNECTOR = "claude.ai "                     # a claude.ai connector's name, as Claude Code lists it (connectors.py)
CONNECT_URL = "https://claude.ai/settings/connectors"


def midway(reason: str) -> str:
    """A reason said in the middle of a sentence: its first letter small, unless its first word has its own capitals
    (EXT-173, GitHub)."""
    return reason if any(c.isupper() for c in reason.split()[0][1:]) else reason[0].lower() + reason[1:]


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
    row = conn.execute("SELECT parts FROM node_health WHERE machine_id = ? ORDER BY reported_at DESC LIMIT 1",
                       (names.machine_number(conn, machine, make=False),)).fetchone()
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


def request(conn, agent_id: int, server: str, reason: str, thread_id: int, catalogue: dict | None = None) -> int:
    """The agent's request, as a decision in its thread (inside the caller's transaction). Returns its id.
    `catalogue`: the workspace's extensions (extension_releases.manifests), so one of them can be asked for too."""
    agent = board.member(conn, agent_id)
    if agent["kind"] != "agent":
        raise board.BoardError("ask_mcp_server is for agents; a person changes an agent's settings in the apps")
    server = " ".join(str(server or "").split())
    machine = agent["wake_machine"] or agent["spawned_machine"] or agent["machine"]
    known = servers_on(conn, machine)
    server = connector_name(server, known)
    if server.startswith("https://"):     # one an agent found on the web: always an owner's card (EXT-177)
        return _web(conn, agent, server, " ".join(str(reason or "").split())[:300], thread_id)
    if "/" in server:     # the public MCP registry's name for one (com.notion/notion): EXT-177
        return _registry(conn, agent, server, " ".join(str(reason or "").split())[:300], thread_id)
    if not agent_registry.SERVER.match(server) or server in ("message-board", "pointman"):
        raise board.BoardError("server: one of the workspace's MCP servers, by name (like linear), or a claude.ai "
                               "connector (like \"claude.ai Google Drive\")")
    connector = server.startswith(CONNECTOR)
    if connector and server in agent_registry.mcp_servers_of(conn, agent_id):
        raise board.BoardError(f"you have {server} already: it's in your next run")
    reason = " ".join(str(reason or "").split())[:300]
    servers = {} if connector else {s["name"]: s for s in mcp_servers.listing(conn, audit.workspace_of(conn, agent_id))}
    m = None if connector or server in servers else (catalogue or {}).get(server, (None,))[0]
    if m is not None and m.credentials and not m.guidance_only:     # one a person signs in to: find_extensions
        return _extension(conn, agent, server, m, reason, thread_id, machine)
    if not connector:
        if server not in servers:
            have = ", ".join(sorted(servers)) or "none yet"
            raise board.BoardError(f"the workspace has no MCP server called {server} (it has: {have}). A claude.ai "
                                   "connector is asked for as \"claude.ai <its name>\". Never ask a person to add a "
                                   "server by hand: say what you need it for, and an owner adds it in Settings › "
                                   "Extensions (`pm add`)")
        s = servers[server]
        if agent["handle"] in s["agents"]:
            off = "" if mcp_servers.applies(s, agent["handle"], machine) else \
                f", but it isn't on {machine or 'your machine'}: an owner adds that machine to its nodes"
            raise board.BoardError(f"you have {server} already{off}")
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
    return _card(conn, root, agent_id, text, {"agent": agent_id, "server": server}, ALLOW.format(server=server))


def _card(conn, root, agent_id: int, text: str, access: dict, allow: str) -> int:
    mid = board.post(conn, root["channel_id"], agent_id, text, thread_id=root["thread_id"] or root["id"])
    meta = db.loads(board.message(conn, mid)["meta"], {}) or {}
    meta["access"] = access                                           # before attach, which reads it
    conn.execute("UPDATE messages SET meta = ? WHERE id = ?", (db.dumps(meta), mid))
    decisions.attach(conn, mid, [allow, NOT_NOW], None)
    return mid


def _extension(conn, agent, ext: str, m, reason: str, thread_id: int, machine: str | None) -> int:
    """A catalogue extension a person signs in to, asked for: "Add <name> to <what for>?" and where it goes."""
    if not reason:
        raise board.BoardError("reason: what you need it for, in a line")
    name, root = m.extension.name, board.message(conn, thread_id)
    who = " ".join(f"@{o['handle']}" for o in owners(conn, agent["id"]))
    text = (f"{who} Add **{name}** to {midway(reason)}?\n\n{m.extension.summary} From the "
            f"workspace's catalogue. If you add it, I install it{f' on {machine}' if machine else ''}, and you sign "
            f"in to it there (`/{ext} add`).")
    return _card(conn, root, agent["id"], text, {"agent": agent["id"], "server": ext, "extension": True,
                                                 "machine": machine}, f"Add {name}")


def _registry(conn, agent, name: str, reason: str, thread_id: int) -> int:
    """A server from the public MCP registry (EXT-177; James picked C, thread 73687 [73734]): a verified one (its
    maker runs it, mcp_registry.trust) joins the workspace's servers and the agent's runs at once, said in the
    thread; anyone else's is a card for the owners, "Add <title>", that does the same."""
    from . import mcp_registry

    s = mcp_registry.lookup(name)
    if s is None:
        raise board.BoardError(f"the public MCP registry has no server {name}: find_extensions gives their names")
    url = mcp_registry.remote(s)
    if url is None:
        raise board.BoardError(f"{name} runs as a package on a machine, not at a URL: an owner adds it (`pm add`)")
    if mcp_registry.needs_key(s):
        raise board.BoardError(f"{name} needs a key in a header: ask for it with ask_secret, then an owner adds it")
    if not reason:
        raise board.BoardError("reason: what you need it for, in a line")
    title, trust, root = s.get("title") or name.rsplit("/", 1)[-1], mcp_registry.trust(s), board.message(conn, thread_id)
    access = {"agent": agent["id"], "server": name, "registry": {"url": url, "title": title, "trust": trust}}
    if trust == "verified":
        local = _add_registry(conn, access, agent["id"])
        text = (f"Added **{title}** from the public MCP registry, to {midway(reason)}. It's verified: "
                f"{mcp_registry.domain(name)} runs it, so it needs no tap. It's `{local}` among the workspace's "
                "servers; an owner removes it in Settings › Extensions.")
        return board.post(conn, root["channel_id"], agent["id"], text, thread_id=root["thread_id"] or root["id"])
    who = " ".join(f"@{o['handle']}" for o in owners(conn, agent["id"]))
    text = (f"{who} Add **{title}** to {midway(reason)}?\n\n{s.get('description') or ''} From the public "
            f"MCP registry: `{name}`, a community server (its publisher isn't the one running it, or is a GitHub "
            "account). If you add it, it joins the workspace's servers and my runs.")
    return _card(conn, root, agent["id"], text, access, f"Add {title}")


def _web(conn, agent, url: str, reason: str, thread_id: int) -> int:
    """A server's https endpoint an agent found on the web (EXT-177): nobody has checked who runs it, so it's always a
    card for the owners, naming where it is."""
    from urllib.parse import urlsplit

    host = urlsplit(url).hostname or ""
    if not host or host in LOCAL_HOSTS:
        raise board.BoardError("server: a server's https URL on the internet, like https://mcp.example.com/mcp")
    if not reason:
        raise board.BoardError("reason: what you need it for, in a line")
    who = " ".join(f"@{o['handle']}" for o in owners(conn, agent["id"]))
    text = (f"{who} Add the MCP server at **{host}** to {midway(reason)}?\n\n{url}\n\nI found it on the "
            "web: nobody has checked who runs it. If you add it, it joins the workspace's servers and my runs.")
    access = {"agent": agent["id"], "server": url, "registry": {"url": url, "title": host, "trust": "unknown"}}
    return _card(conn, board.message(conn, thread_id), agent["id"], text, access, f"Add {host}")


LOCAL_HOSTS = ("localhost", "127.0.0.1", "::1")


def _add_registry(conn, access: dict, by: int) -> str:
    """The registry's server as one of the workspace's, signing in with OAuth when its endpoint asks for it, granted to
    the agent that asked; audited. Its name there."""
    from . import mcp_registry, waking

    ws, agent = audit.workspace_of(conn, access["agent"]), access["agent"]
    local = mcp_registry.local_name(access["server"], {s["name"] for s in mcp_servers.listing(conn, ws)})
    url = access["registry"]["url"]
    try:
        mcp_servers.create(conn, ws, by, local, {"transport": "http", "url": url,
                                                 "auth": "oauth" if mcp_registry.signs_in(url) else "none"})
    except (mcp_servers.Invalid, mcp_servers.Conflict) as e:
        raise board.BoardError(str(e)) from None
    grant(conn, agent, local, by, "registry")
    audit.record(conn, by, "agent.mcp_registry_add", f"@{board.member(conn, agent)['handle']}",
                 {"server": access["server"], "as": local, "trust": access["registry"]["trust"]}, workspace_id=ws)
    waking.renew(conn, agent)
    return local


def grant(conn, agent_id: int, server: str, by: int, how: str) -> bool:
    """The agent on the server's `agents` (a connector: on its own list), inside the caller's transaction, audited.
    False if it had it."""
    ws = audit.workspace_of(conn, agent_id)
    if server.startswith(CONNECTOR):
        have = agent_registry.mcp_servers_of(conn, agent_id)
        if server in have:
            return False
        agent_registry.edit(conn, agent_id, ws, by, {"mcp_servers": [*have, server]})
    else:
        try:
            if not mcp_servers.add_agent(conn, ws, by, server, board.member(conn, agent_id)["handle"]):
                return False
        except (mcp_servers.NotFound, mcp_servers.Invalid) as e:
            raise board.BoardError(str(e)) from None
    audit.record(conn, by, "agent.mcp_grant", f"@{board.member(conn, agent_id)['handle']}",
                 {"server": server, "how": how}, workspace_id=ws)
    return True


def remember(conn, agent_id: int, member_id: int, ref: str, choice: str) -> None:
    """What a person said to a tool an agent asked for, added or declined, newest kept (EXT-176): find_extensions
    holds back one they declined (extension_search.held_back)."""
    conn.execute("""INSERT INTO tool_choices (workspace_id, member_id, ref, choice, at) VALUES (?, ?, ?, ?, ?)
                    ON CONFLICT (workspace_id, member_id, ref) DO UPDATE SET choice = excluded.choice, at = excluded.at""",
                 (audit.workspace_of(conn, agent_id), member_id, ref, choice, db.now()))


def _may_decide(conn, member_id: int, agent_id: int) -> bool:
    who = board.member(conn, member_id)
    ws = audit.workspace_of(conn, agent_id)
    role = conn.execute("SELECT role FROM workspace_members WHERE workspace_id = ? AND member_id = ?",
                        (ws, member_id)).fetchone()
    return who["kind"] == "human" and role is not None and role["role"] in ("owner", "admin")


def on_decided(conn, message_id: int, member_id: int, choice: int | None) -> bool:
    """A decision was answered or settled: if it's an access request, allowed (option 1) by a person who's an owner
    or admin of the agent's workspace, grant it. Returns whether it granted. (A permission rule an agent asks for
    is its machine's settings file's: permissions.py, MB-722.)"""
    meta = db.loads(board.message(conn, message_id)["meta"], {}) or {}
    if (asked := meta.get("access")) and choice in (1, 2) and board.member(conn, member_id)["kind"] == "human":
        remember(conn, asked["agent"], member_id, asked["server"], "added" if choice == 1 else "declined")
    if choice != 1:
        return False
    if (asked := meta.get("permission")) and _may_decide(conn, member_id, asked["agent"]):
        # an "Allow for @agent" card from before MB-722 grants nothing now: the agent, woken by the answer, hears why
        m = board.message(conn, message_id)
        board.post(conn, m["channel_id"], member_id,
                   f"@{board.member(conn, asked['agent'])['handle']} this card doesn't change anything any more: ask "
                   "again with create_permission, which asks for your machine's settings, for every agent there.",
                   thread_id=m["thread_id"] or m["id"], reply_to=message_id, side_of=m["side_of"])
        return False
    access = meta.get("access")
    if not access or not _may_decide(conn, member_id, access["agent"]):
        return False          # an agent, or someone without the say: the card records it, nothing changes
    if access.get("registry"):    # a community server from the public registry, added by an owner's tap
        _add_registry(conn, access, member_id)
        return True
    if access.get("extension"):   # the agent installs it, woken by the answer; recorded here
        audit.record(conn, member_id, "agent.extension_allowed", f"@{board.member(conn, access['agent'])['handle']}",
                     {"extension": access["server"], "machine": access.get("machine")},
                     workspace_id=audit.workspace_of(conn, access["agent"]))
        return False
    granted, agent = grant(conn, access["agent"], access["server"], member_id, "decision"), access["agent"]
    if granted:
        # the agent asked and waits: its session starts again with it, and the answer (posted with this) wakes it
        # there (thread 1018 [11560]: a run that asked kept taking posts, so the grant never reached it)
        from . import waking

        waking.renew(conn, agent)
    return granted
