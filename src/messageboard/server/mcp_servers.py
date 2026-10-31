"""The workspace's MCP servers (James, thread 9927 [10559]), extensions of kind `mcp` (James, thread 10562 [10780]):
set up in the apps and with `pm add`, and the only place an agent's servers come from besides the board's own, the
extensions installed on its node and the claude.ai connectors it was granted (those stay on its registry entry:
they're Claude Code's, with nothing core could describe).

- **A server** is `{name, transport, url | command + args, headers, env, auth, agents, nodes}`. A header's or an
  env variable's value names a vault item (`secret:LINEAR_KEY`) and never holds one: whoever adds a reference
  must be on that item's access list, since every agent the server applies to can read what it resolves to.
- **Applies to** an agent when `agents` names it (granted, one by one) and `nodes` is "all" or names its machine.
- **Its nodes** resolve the secrets themselves: core seals each referenced item to the machines the server is on
  (vault.machines counts them), and sends each seal with the server, to that machine only.
- **A change** is an `extension.updated` event for the apps (ext_scope.changed: which server, and how), and an
  `mcp.changed {agents}` job for each node with an agent it changes for: the node writes those agents' MCP
  configs again and restarts each session when it's next idle. A new version of a referenced secret, or one
  sealed for a node at last, sends the same job.
- **OAuth** servers sign in as `mcp` extensions do (oauth.py): the node runs one as an `[mcp]` extension named as
  the server, so `oauth_start`, `oauth_code` and the person's `oauth.<name>.<handle>` tokens work unchanged.
- **Grants** (PUT …/extensions/{name}/agents/{handle}, Allow, ask_mcp_server) put the agent on a server's
  `agents`; a PUT of the server itself never changes them. The per-agent grants from before move into a server
  when it's made under their name (`take_grants`): that's the migration, once.
"""

from __future__ import annotations

import re
from urllib.parse import urlsplit

from ..typed import jobparams
from . import agent_registry, board, db, ext_scope, names, sessions, vault

NAME = re.compile(r"^[a-z0-9][a-z0-9_-]{0,31}$")      # oauth.<name>.<handle> stays a vault item's name
BOARD = ("pointman", "message-board")
TRANSPORTS = ("http", "stdio")
AUTHS = ("none", "header", "oauth")
SECRET = re.compile(r"^secret:(?P<item>[A-Za-z0-9][A-Za-z0-9_.-]{0,63})$")      # vault.ITEM_NAME
HEADER = re.compile(r"^[A-Za-z0-9_-]{1,64}$")      # an HTTP header's name, as the node takes one (mcp_records.rs)
ENV = re.compile(r"^[A-Za-z_][A-Za-z0-9_]{0,63}$")
LOCAL = ("localhost", "127.0.0.1", "::1")
MAX_PAIRS, MAX_ARGS, MAX_ARG, MAX_COMMAND, MAX_URL = 32, 64, 1000, 500, 2000
MAX_AGENTS, MAX_NODES = 500, 64
FIELDS = ("transport", "url", "command", "args", "headers", "env", "auth", "agents", "nodes")
JOB = "mcp.changed"


class Invalid(ValueError):
    pass


class Conflict(ValueError):
    pass


class NotFound(LookupError):
    pass


def _control(s: str) -> bool:
    return any(ord(ch) < 32 or ord(ch) == 127 for ch in s)


def _url(value) -> str:
    if not isinstance(value, str) or not value or len(value) > MAX_URL or _control(value) or " " in value:
        raise Invalid(f"url: an https:// address (at most {MAX_URL} characters)")
    u = urlsplit(value)
    if u.scheme == "https" and u.hostname:
        return value
    if u.scheme == "http" and u.hostname in LOCAL:
        return value
    raise Invalid("url: https://, or http:// only on this machine (localhost)")


def _pairs(value, field: str, key: re.Pattern, what: str) -> dict:
    if value is None:
        return {}
    if not isinstance(value, dict) or len(value) > MAX_PAIRS:
        raise Invalid(f"{field}: up to {MAX_PAIRS} {what}s, each a vault secret (\"secret:NAME\")")
    for k, v in value.items():
        if not isinstance(k, str) or not key.match(k):
            raise Invalid(f"{field}: {k!r} isn't a {what}'s name")
        if not isinstance(v, str) or not SECRET.match(v):
            raise Invalid(f"{field}.{k}: a vault secret, as \"secret:NAME\" (never the value itself)")
    return dict(value)


def _who(conn, workspace_id: int, value, field: str, had=()):
    """agents: the workspace's agents, by handle (one it had stays, despawned since or not)."""
    if not isinstance(value, list) or len(value) > MAX_AGENTS or not all(isinstance(h, str) for h in value):
        raise Invalid(f"{field}: a list of agents' handles")
    handles = list(dict.fromkeys(h.strip().lstrip("@").lower() for h in value if h.strip()))
    have = set(agents_of(conn, workspace_id)) | set(had if isinstance(had, list) else ())
    if missing := [h for h in handles if h not in have]:
        raise Invalid(f"{field}: no agent {', '.join('@' + h for h in missing)} in this workspace")
    return handles


def _where(value, field: str):
    """nodes: "all" or machines' names (mac-m4, nixos)."""
    if value == "all":
        return "all"
    if not isinstance(value, list) or len(value) > MAX_NODES or not all(isinstance(m, str) for m in value):
        raise Invalid(f"{field}: \"all\", or a list of machines' names")
    names = list(dict.fromkeys(m.strip() for m in value if m.strip()))
    if bad := [m for m in names if not sessions.MACHINE_NAME.fullmatch(m)]:
        raise Invalid(f"{field}: {bad[0]!r} isn't a machine's name (letters, digits, - and _, like mac-m4)")
    return names


def check(conn, workspace_id: int, given: dict, current: dict | None = None) -> dict:
    """A server as core stores it, from `given` over `current` (an edit) or alone (a new one), or Invalid
    saying which field and why."""
    if unknown := set(given) - set(FIELDS):
        raise Invalid(f"{sorted(unknown)[0]}: not a field of an MCP server")
    s = {k: None for k in FIELDS} | (current or {}) | given
    if current and given.get("transport") and given["transport"] != current.get("transport"):
        # another kind of server: what the old kind had goes, unless it's given
        for k in ("command", "args", "env") if given["transport"] == "http" else ("url", "headers"):
            s[k] = given.get(k)
    s["transport"] = s["transport"] or ("stdio" if s.get("command") and not s.get("url") else "http")
    if s["transport"] not in TRANSPORTS:
        raise Invalid(f"transport: one of {', '.join(TRANSPORTS)}")
    s["headers"] = _pairs(s["headers"], "headers", HEADER, "header")
    s["env"] = _pairs(s["env"], "env", ENV, "variable")
    if s["transport"] == "http":
        s["url"] = _url(s["url"])
        if s["command"] or s["args"] or s["env"]:
            raise Invalid("command, args and env are a stdio server's: an http server has a url")
        s["command"], s["args"] = None, []
    else:
        command = s["command"]
        if not isinstance(command, str) or not command.strip() or len(command) > MAX_COMMAND or _control(command):
            raise Invalid(f"command: the program a stdio server runs (at most {MAX_COMMAND} characters)")
        args = s["args"] if s["args"] is not None else []
        if not isinstance(args, list) or len(args) > MAX_ARGS or \
                not all(isinstance(a, str) and len(a) <= MAX_ARG and not _control(a) for a in args):
            raise Invalid(f"args: up to {MAX_ARGS} arguments, each a line of at most {MAX_ARG} characters")
        if s["url"] or s["headers"]:
            raise Invalid("url and headers are an http server's: a stdio server has a command")
        s["command"], s["args"], s["url"] = command.strip(), list(args), None
    if "auth" not in given and (current is None or current.get("auth") != "oauth" or s["transport"] != "http"):
        s["auth"] = "header" if s["headers"] else "none"      # left out: what the headers say
    if s["auth"] not in AUTHS:
        raise Invalid(f"auth: one of {', '.join(AUTHS)}")
    if s["auth"] == "oauth" and (s["transport"] != "http" or s["headers"]):
        raise Invalid("auth oauth: an http server, signed in to (Sign in), with no headers")
    if s["auth"] == "header" and not s["headers"]:
        raise Invalid("auth header: give the headers, each a vault secret")
    if s["auth"] == "none" and s["headers"]:
        raise Invalid("auth none: an http server with headers is auth header")
    s["agents"] = _who(conn, workspace_id, s["agents"] if s["agents"] is not None else [], "agents",
                       (current or {}).get("agents") or ())
    s["nodes"] = _where(s["nodes"] if s["nodes"] is not None else "all", "nodes")
    return s


def items_of(s: dict) -> list[str]:
    """The vault items a server's headers and env name."""
    return list(dict.fromkeys(SECRET.match(v)["item"] for v in [*s["headers"].values(), *s["env"].values()]))


def check_items(conn, workspace_id: int, names: list[str], member_id: int) -> None:
    """Every item a person adds a reference to is in this workspace's vault, and theirs to use: each agent the
    server applies to can read what it resolves to."""
    for name in names:
        it = vault.item(conn, name)
        if it is None or it["revoked_at"] is not None or it["workspace_id"] != workspace_id:
            raise Invalid(f"secret:{name}: there's no {name} in the workspace's vault (store it first)")
        if not vault.may_use_item(conn, name, member_id):
            raise Invalid(f"secret:{name}: {name} isn't shared with you, so you can't hand it to agents")


# ---------------------------------------------------------------- reading


def _row(r) -> dict:
    return {"id": r["id"], "workspace_id": r["workspace_id"], "name": r["name"], "transport": r["transport"],
            "url": r["url"], "command": r["command"], "args": db.loads(r["args"], []) or [],
            "headers": db.loads(r["headers"], {}) or {}, "env": db.loads(r["env"], {}) or {}, "auth": r["auth"],
            "agents": db.loads(r["agents"], []) or [], "nodes": db.loads(r["nodes"], "all"),
            "created_at": r["created_at"], "updated_at": r["updated_at"]}


def listing(conn, workspace_id: int) -> list[dict]:
    return [_row(r) for r in conn.execute("SELECT * FROM mcp_servers WHERE workspace_id = ? ORDER BY name",
                                          (workspace_id,))]


def get(conn, workspace_id: int, name: str) -> dict:
    r = conn.execute("SELECT * FROM mcp_servers WHERE workspace_id = ? AND name = ?", (workspace_id, name)).fetchone()
    if r is None:
        raise NotFound(f"there's no MCP server {name} in this workspace")
    return _row(r)


def agents_of(conn, workspace_id: int) -> dict[str, str | None]:
    """The workspace's agents (the registry's, agent_registry.IN_REGISTRY; not despawned ones), by handle: the machine
    each runs on."""
    return {r["handle"]: r["machine"] for r in conn.execute(
        f"""SELECT m.handle, {names.machine_named('s.machine_id')} FROM members m JOIN workspace_members w ON w.member_id = m.id
           LEFT JOIN agent_settings s ON s.member_id = m.id
           WHERE w.workspace_id = ? AND m.kind = 'agent' AND {agent_registry.IN_REGISTRY} AND m.despawned_at IS NULL
           ORDER BY m.handle""", (workspace_id,))}


def machines_of(conn, workspace_id: int) -> list[str]:
    """The machines with a node in the workspace: those its node tokens speak for, or sent keys from."""
    return sorted({r[0] for r in conn.execute(
        """SELECT mc.name FROM node_machines n JOIN machines mc ON mc.id = n.machine_id
           JOIN tokens t ON t.id = n.token_id
           JOIN workspace_members w ON w.member_id = t.member_id WHERE w.workspace_id = ?
           UNION SELECT mc.name FROM machine_keys k JOIN machines mc ON mc.id = k.machine_id
           JOIN tokens t ON t.name = k.token_name
           JOIN workspace_members w ON w.member_id = t.member_id WHERE w.workspace_id = ?""",
        (workspace_id, workspace_id)) if r[0]})


def nodes_of(conn, s: dict) -> list[str]:
    return machines_of(conn, s["workspace_id"]) if s["nodes"] == "all" else list(s["nodes"])


def applies(s: dict, handle: str, machine: str | None) -> bool:
    return bool(machine) and handle in s["agents"] and (s["nodes"] == "all" or machine in s["nodes"])


def signed_in(conn, s: dict, person_id: int) -> list[str]:
    """The machines it's on that hold the person's tokens (an OAuth server's; their agents use them)."""
    if s["auth"] != "oauth":
        return []
    from . import oauth

    on = set(oauth.signed_in_on(conn, s["name"], person_id))
    return [m for m in nodes_of(conn, s) if m in on]


def for_node(conn, s: dict, machine: str) -> dict:
    """A server as a node gets it: each referenced item with its newest version's seal to that machine (None
    until there's one), so the node resolves them itself and never asks for a value."""
    secrets = {}
    for name in items_of(s):
        it = vault.item(conn, name)
        cur = vault.current(conn, name) if it is not None and it["revoked_at"] is None \
            and it["workspace_id"] == s["workspace_id"] else None
        sealed = vault.seal_for(conn, cur["id"], machine) if cur is not None and not vault.expired(cur) else None
        secrets[name] = {"secret_id": cur["id"], "sealed": sealed} if sealed else None
    return {k: s[k] for k in ("name", "transport", "url", "command", "args", "headers", "env", "auth")} | \
        {"secrets": secrets}


def for_agent(conn, workspace_id: int, handle: str, machine: str | None) -> list[dict]:
    """What an agent's wake carries: the servers that apply to it on its machine, as its node gets them."""
    if not machine:
        return []
    return [for_node(conn, s, machine) for s in listing(conn, workspace_id) if applies(s, handle, machine)]


def for_machine(conn, machine: str) -> list[dict]:
    """Every server on a machine (GET /v1/node/agent/mcp-servers), each with the handles of the machine's agents
    it applies to."""
    from . import node_binding

    ws = node_binding.workspace_of_machine(conn, machine)
    here = [h for h, m in agents_of(conn, ws).items() if m == machine]
    return [for_node(conn, s, machine) | {"agents": [h for h in here if applies(s, h, machine)]}
            for s in listing(conn, ws) if s["nodes"] == "all" or machine in s["nodes"]]


# ---------------------------------------------------------------- changing (inside the caller's transaction)


def _store(s: dict) -> tuple:
    return (s["transport"], s["url"], s["command"], db.dumps(s["args"]), db.dumps(s["headers"]),
            db.dumps(s["env"]), s["auth"], db.dumps(s["agents"]), db.dumps(s["nodes"]))


def take_grants(conn, workspace_id: int, name: str) -> list[str]:
    """The agents granted `name` the way it was before servers were the workspace's (Allow, ask_mcp_server,
    `agents grant`: the name on their registry entry's mcp_servers), taken off their entries: they're the new
    server's from now on. Once, when a server of that name is made."""
    out = []
    for r in conn.execute("""SELECT m.handle, s.member_id, s.mcp_servers FROM agent_settings s
                             JOIN members m ON m.id = s.member_id
                             WHERE s.workspace_id = ? AND s.mcp_servers IS NOT NULL ORDER BY m.handle""",
                          (workspace_id,)).fetchall():
        had = db.loads(r["mcp_servers"], []) or []
        if name in had:
            left = [x for x in had if x != name]
            conn.execute("UPDATE agent_settings SET mcp_servers = ? WHERE member_id = ?",
                         (db.dumps(left) if left else None, r["member_id"]))
            out.append(r["handle"])
    return out


def create(conn, workspace_id: int, by: int, name: str, given: dict, *, taken: set[str] = frozenset()) -> dict:
    """A new server (by an owner or admin). Agents granted its name before have it now (take_grants). `taken`:
    names it can't have besides the board's (the workspace's extensions, which serve under their ids)."""
    name = str(name or "").strip()
    if not NAME.match(name):
        raise Invalid("name: a short name, lower case: letters, digits, - and _ (at most 32), like linear")
    if name in BOARD or name.startswith("pointman-") or name in taken:
        raise Conflict(f"{name} is taken: {'the board' if name in BOARD or name.startswith('pointman') else 'an extension'}"
                       " serves under that name")
    if conn.execute("SELECT 1 FROM mcp_servers WHERE workspace_id = ? AND name = ?", (workspace_id, name)).fetchone():
        raise Conflict(f"there's an MCP server {name} already: edit it")
    s = check(conn, workspace_id, given)
    check_items(conn, workspace_id, items_of(s), by)
    granted = take_grants(conn, workspace_id, name)
    s["agents"] = list(dict.fromkeys([*s["agents"], *granted]))
    t = db.now()
    sid = conn.execute("""INSERT INTO mcp_servers (workspace_id, name, transport, url, command, args, headers, env,
                                                   auth, agents, nodes, created_by, created_at, updated_by, updated_at)
                          VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                       (workspace_id, name, *_store(s), by, t, by, t)).fetchone()[0]
    after = get(conn, workspace_id, name)
    changed(conn, None, after, "added")
    return after | {"granted": granted, "id": sid}


def edit(conn, workspace_id: int, by: int, name: str, given: dict, change: str = "changed") -> dict:
    """Each field given replaces the one there whole (the name stays: it's how agents' sessions know it)."""
    before = get(conn, workspace_id, name)
    s = check(conn, workspace_id, given, {k: before[k] for k in FIELDS})
    check_items(conn, workspace_id, [i for i in items_of(s) if i not in items_of(before)], by)
    conn.execute("""UPDATE mcp_servers SET transport = ?, url = ?, command = ?, args = ?, headers = ?, env = ?,
                                           auth = ?, agents = ?, nodes = ?, updated_by = ?, updated_at = ?
                    WHERE id = ?""", (*_store(s), by, db.now(), before["id"]))
    after = get(conn, workspace_id, name)
    changed(conn, before, after, change)
    return after


def from_put(body: dict) -> dict:
    """A PUT's body (`{url | command + args, oauth, headers, env, nodes}`) as a server's fields, whole: whatever
    it leaves out is the default (no headers, no env, nodes "all"). Never its agents: grants are their own."""
    headers = body.get("headers") or {}
    return {"transport": "stdio" if body.get("command") and not body.get("url") else "http",
            "url": body.get("url"), "command": body.get("command"), "args": body.get("args") or [],
            "headers": headers, "env": body.get("env") or {},
            "auth": "oauth" if body.get("oauth") else "header" if headers else "none",
            "nodes": "all" if body.get("nodes") is None else body["nodes"]}


def put(conn, workspace_id: int, by: int, name: str, fields: dict, *, taken: set[str] = frozenset()) -> tuple[dict, bool]:
    """A server as a PUT says, made or replaced whole, its grants kept (a new one has those its name had before:
    take_grants). Returns it, and whether it's new."""
    try:
        get(conn, workspace_id, name)
    except NotFound:
        return create(conn, workspace_id, by, name, fields, taken=taken), True
    return edit(conn, workspace_id, by, name, fields), False


def remove(conn, workspace_id: int, name: str) -> dict:
    before = get(conn, workspace_id, name)
    conn.execute("DELETE FROM mcp_servers WHERE id = ?", (before["id"],))
    changed(conn, before, None, "removed")
    return before


def add_agent(conn, workspace_id: int, by: int, name: str, handle: str) -> bool:
    """A grant (PUT …/extensions/{name}/agents/{handle}, Allow, ask_mcp_server): the agent on the server's
    `agents`. False if it had it."""
    s = get(conn, workspace_id, name)
    if handle in s["agents"]:
        return False
    edit(conn, workspace_id, by, name, {"agents": [*s["agents"], handle]}, "granted")
    return True


def remove_agent(conn, workspace_id: int, by: int, name: str, handle: str) -> bool:
    """The agent off a server's list of agents. False if it wasn't on it."""
    s = get(conn, workspace_id, name)
    if handle not in s["agents"]:
        return False
    edit(conn, workspace_id, by, name, {"agents": [h for h in s["agents"] if h != handle]}, "revoked")
    return True


def changed(conn, before: dict | None, after: dict | None, change: str) -> list[int]:
    """A server added, changed or removed: the apps' event, its secrets sealed where it's on now, and each node
    with an agent it changes for told which (one `mcp.changed` job per machine). Returns the jobs."""
    s = after or before
    ext_scope.changed(conn, s["workspace_id"], s["name"], change)
    if after is not None:
        seal_where_needed(conn, after)
    if before is not None and after is not None and {k: before[k] for k in FIELDS} == {k: after[k] for k in FIELDS}:
        return []
    by_machine: dict[str, list[str]] = {}
    for handle, machine in agents_of(conn, s["workspace_id"]).items():
        if any(x is not None and applies(x, handle, machine) for x in (before, after)):
            by_machine.setdefault(machine, []).append(handle)
    return tell(conn, s["workspace_id"], by_machine)


def tell(conn, workspace_id: int, by_machine: dict[str, list[str]]) -> list[int]:
    """`mcp.changed {agents}` for each machine's node: it gets its servers again and restarts those agents."""
    t = db.now()
    return [conn.execute("""INSERT INTO requests (kind, params, created_by, machine_id, workspace_id, created_at,
                                                  updated_at) VALUES (?, ?, 'core', ?, ?, ?, ?) RETURNING id""",
                         (JOB, db.dumps(jobparams.params(JOB, {"agents": sorted(handles)})),
                          names.known_machine(conn, machine), workspace_id, t, t)).fetchone()[0]
            for machine, handles in sorted(by_machine.items()) if handles]


# ---------------------------------------------------------------- secrets, sealed where the servers are


def machines_for_item(conn, name: str) -> set[str]:
    """The machines a vault item goes to for the servers that name it, and a person's OAuth tokens to wherever
    their extension is (oauth.machines_for_item; vault.machines adds them)."""
    from . import oauth

    it = vault.item(conn, name)
    if it is None:
        return set()
    out = oauth.machines_for_item(conn, name)
    for s in listing(conn, it["workspace_id"]):
        if name in items_of(s):
            out |= set(nodes_of(conn, s))
    return out


def seal_where_needed(conn, s: dict) -> list[int]:
    """Each item the server names, sealed for each of its machines that has an approved key and no seal yet (a
    `secret_reseal` job each). Returns the jobs."""
    machines = nodes_of(conn, s)
    return [j for name in items_of(s) if (j := reseal(conn, s["workspace_id"], name, machines)) is not None]


def reseal(conn, workspace_id: int, name: str, machines: list[str]) -> int | None:
    """An item's newest version sealed for each of these machines that has an approved key and no seal of it, by a
    machine that holds it and is online (a `secret_reseal` job), unless one is under way. Returns the job."""
    it = vault.item(conn, name)
    cur = vault.current(conn, name) if it is not None and it["revoked_at"] is None else None
    if cur is None or vault.expired(cur) or not machines:
        return None
    need = sorted(m for m in vault.machine_keys(conn, machines) if vault.seal_for(conn, cur["id"], m) is None)
    source = vault.reseal_source(conn, cur["id"]) if need else None
    if source is None or _resealing(conn, cur["id"], need):
        return None
    t, params = db.now(), db.dumps(jobparams.params("secret_reseal", {"secret_id": cur["id"], "machines": need}))
    return conn.execute("""INSERT INTO requests (kind, params, created_by, machine_id, workspace_id, created_at,
                                                 updated_at) VALUES ('secret_reseal', ?, 'core', ?, ?, ?, ?)
                           RETURNING id""", (params, names.known_machine(conn, source), workspace_id, t,
                                             t)).fetchone()[0]


def _resealing(conn, secret_id: int, machines: list[str]) -> bool:
    """A reseal of this version for these machines is queued or under way already."""
    for r in conn.execute("SELECT params FROM requests WHERE kind = 'secret_reseal' AND status IN ('queued', 'running') "
                          f"AND {db.json_number('params', 'secret_id')} = ?", (secret_id,)):
        if set(machines) <= set((db.loads(r["params"], {}) or {}).get("machines") or []):
            return True
    return False


def sealed(conn, secret_id: int, machines: list[str]) -> list[int]:
    """A version of an item got seals for these machines (a new version, or a reseal): the agents there whose
    servers name it get them (an `mcp.changed` job for each machine)."""
    s = vault.get(conn, secret_id)
    if s is None or not s["item"] or not machines:
        return []
    it = vault.item(conn, s["item"])
    if it is None:
        return []
    ws = it["workspace_id"]
    naming = [x for x in listing(conn, ws) if s["item"] in items_of(x)]
    by_machine: dict[str, list[str]] = {}
    for handle, machine in agents_of(conn, ws).items():
        if machine in machines and any(applies(x, handle, machine) for x in naming):
            by_machine.setdefault(machine, []).append(handle)
    return tell(conn, ws, by_machine)
