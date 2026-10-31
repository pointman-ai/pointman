"""The workspace's MCP servers (mcp_servers.py; James, thread 9927 [10559]), extensions of kind mcp (thread 10562
[10780]): owners make, change and remove them (McpServerService: CreateMcpServer, UpdateMcpServer, DeleteMcpServer),
and grant them to agents (GrantAgentExtension, RevokeAgentExtension); each agent's wake carries those that apply to
it, its secrets as seals to its machine; each change is an extension.updated event and an mcp.changed job for the
nodes with an agent it changes for; the grants from before move into a server made under their name."""

import json
from pathlib import Path

from messageboard.server import db, mcp_servers, names, vault
from messageboard.typed import jobparams
from tests.fake_waker import general, post, world  # noqa: F401  (world is a fixture)
from tests.test_server import make_token
from tests.test_v1 import app_token

WS = "/v1/workspaces/ws_1"
LINEAR = {"url": "https://mcp.linear.app/mcp", "headers": {"Authorization": "secret:LINEAR_KEY"}}
# what an update changes: every one of them replaces the server whole, what it leaves out back to its default
WHOLE = "transport,url,command,args,oauth,headers,env,scope"


def connect(world):
    conn = db.connect(world["data"] / "board.db")
    for machine in ("studio", "laptop"):      # (machines core knows, as their nodes' reports make them: TYPES-19)
        names.machine_number(conn, machine)
    return conn


def approve(conn, machine: str, token: str = "mac") -> None:
    conn.execute("""INSERT INTO machine_keys (machine_id, public_key, token_name, updated_at, approved_key)
                    VALUES (?, ?, ?, ?, ?) ON CONFLICT (machine_id) DO UPDATE SET approved_key = excluded.approved_key""",
                 (names.machine_number(conn, machine), f"key-{machine}", token, db.now(), f"key-{machine}"))


def store(conn, name: str, seals: dict[str, str], owner: str = "james") -> int:
    """A vault item, a version of it ready with these seals (core never opens one: any text stands in)."""
    with db.transaction(conn):
        member = conn.execute("SELECT id FROM members WHERE handle = ?", (owner,)).fetchone()[0]
        sid = vault.store(conn, name=name, member_id=member, machine=next(iter(seals)), grant=[], hours=None,
                          note="", channel_id=None, thread_id=None, title=None, text="")
        vault.ready(conn, sid, seals, {"kind": "env", "name": name})
    return sid


def jobs(conn, kind: str = "mcp.changed") -> list[tuple[str, list]]:
    return [(r["machine"], db.loads(r["params"])) for r in
            conn.execute(f"SELECT {names.machine_named('machine_id')}, params FROM requests WHERE kind = ? ORDER BY id", (kind,))]


def cursor(c, who) -> str:
    return c.get(f"{WS}/events", headers=who).json()["next"]["id"]


def events(c, who, after: str) -> list[dict]:
    """The extension.updated events since `after` (ListEvents)."""
    got = c.get(f"{WS}/events", params={"after": after}, headers=who).json()
    return [e["extensionUpdated"] for e in got.get("events", []) if "extensionUpdated" in e]


def server(nodes=None, **fields) -> dict:
    """An McpServer of these fields: stdio with a command and no url, else http; its scope `nodes`, by machine name
    ([]: on no machine), or "all" (unset: every node too)."""
    out = {"transport": "TRANSPORT_STDIO" if "command" in fields and "url" not in fields else "TRANSPORT_HTTP",
           **fields}
    if nodes == "all":
        out["scope"] = {"all": True}
    elif nodes is not None:
        out["scope"] = {"machines": [{"name": m} for m in nodes]}
    return out


def add(c, who, name: str, **fields):
    """A new server (CreateMcpServer)."""
    return c.post(f"{WS}/mcp-servers", json={"name": name, "mcpServer": server(**fields)}, headers=who)


def replace(c, who, name: str, **fields):
    """The server, whole (UpdateMcpServer, every field in its mask): what `fields` leaves out goes back to its
    default, and its agents stay."""
    return c.patch(f"{WS}/mcp-servers/{name}", json={"updateMask": WHOLE, "changes": server(**fields)}, headers=who)


def grant(c, who, name: str, handle: str, on: bool = True):
    return c.post(f"{WS}/agents/{handle}/extensions:{'grant' if on else 'revoke'}", json={"name": name}, headers=who)


def servers(c, who) -> list[dict]:
    """The workspace's MCP servers as ListExtensions has them, each its McpServer with its agents' handles and the
    entry's summary and state."""
    got = c.get(f"{WS}/extensions", headers=who).json()
    handles = {m["id"]: m["handle"] for m in got.get("linked", {}).get("members", [])}
    return [{**e["mcpServer"], "agents": [handles[a["id"]] for a in e["mcpServer"].get("agents", [])],
             "summary": e.get("summary"), "state": e["state"]}
            for e in got["extensions"] if e["kind"] == "KIND_MCP"]


def agent(c, who, handle: str) -> dict:
    r = c.get(f"{WS}/agents/{handle}", headers=who)
    assert r.status_code == 200, r.text
    return r.json()["agent"]


def audited(c, who) -> list[dict]:
    return c.get(f"{WS}/auditEvents", params={"limit": 200}, headers=who).json()["auditEvents"]


def test_owners_add_replace_grant_and_remove_a_server(world):
    c, conn = world["client"], connect(world)
    james = app_token(world["data"], "james", "iPhone")
    sid = store(conn, "LINEAR_KEY", {"studio": "sealed-for-studio"})
    after = cursor(c, james)
    r = add(c, james, "linear", **LINEAR)
    assert r.status_code == 201, r.text
    # on every node, for no agent, not OAuth, nobody signed in
    assert r.json()["mcpServer"] == {"name": {"id": "linear"}, "transport": "TRANSPORT_HTTP", **LINEAR,
                                     "scope": {"all": True}}
    assert [x["name"]["id"] for x in servers(c, james)] == ["linear"]
    assert jobs(conn) == []                   # for no agent yet
    # granted: scene's node is told to write its config again and restart it when it's idle
    assert grant(c, james, "linear", "scene").status_code == 200
    assert grant(c, james, "linear", "scene").status_code == 200          # again: nothing changes
    assert servers(c, james)[0]["agents"] == ["scene"]
    assert jobs(conn) == [("studio", {"agents": ["scene"]})]
    assert events(c, james, after) == [{"extension": {"id": "linear"}, "change": "CHANGE_ADDED"},
                                       {"extension": {"id": "linear"}, "change": "CHANGE_GRANTED"}]
    # its node gets it, the secret sealed to its machine and to no other
    got = c.get("/v1/node/agent/mcp-servers", params={"machine": "studio"}, headers=world["mac"]).json()["servers"]
    assert got == [{"name": "linear", "transport": "http", "url": "https://mcp.linear.app/mcp", "command": None,
                    "args": [], "headers": {"Authorization": "secret:LINEAR_KEY"}, "env": {}, "auth": "header",
                    "secrets": {"LINEAR_KEY": {"secret_id": sid, "sealed": "sealed-for-studio"}},
                    "agents": ["scene"]}]
    assert c.get("/v1/node/agent/mcp-servers", params={"machine": "studio"}, headers=james).status_code == 403
    # replaced whole, grants kept: what it leaves out goes back to the default
    r = replace(c, james, "linear", url="https://mcp.linear.app/mcp", nodes=["studio"])
    assert r.status_code == 200, r.text
    got = r.json()["mcpServer"]
    assert [m["name"] for m in got["scope"]["machines"]] == ["studio"] and "headers" not in got
    assert got["scope"]["machines"][0]["id"].startswith("machine_")       # (an answer's reference: both halves)
    assert [a["id"] for a in got["agents"]] == [agent(c, james, "scene")["id"]] and \
        servers(c, james)[0]["agents"] == ["scene"]
    assert jobs(conn)[-1] == ("studio", {"agents": ["scene"]})
    r = c.patch(f"{WS}/mcp-servers/linear", headers=james, json={"updateMask": "agents", "changes": {
        "agents": [{"id": "mem_1"}]}})
    assert r.status_code == 400, r.text                                   # never its agents: they're granted
    # revoked, then removed: the agents it was for restart without it
    assert grant(c, james, "linear", "scene", on=False).status_code == 200
    assert servers(c, james)[0]["agents"] == []
    assert c.delete(f"{WS}/mcp-servers/linear", headers=james).status_code == 200
    assert servers(c, james) == []
    assert c.delete(f"{WS}/mcp-servers/linear", headers=james).status_code == 404
    assert [e["change"] for e in events(c, james, after)] == \
        ["CHANGE_ADDED", "CHANGE_GRANTED", "CHANGE_CHANGED", "CHANGE_REVOKED", "CHANGE_REMOVED"]
    assert len(jobs(conn)) == 3
    audit = {a["action"] for a in audited(c, james)}
    assert {"mcp_server.add", "mcp_server.edit", "mcp_server.remove", "agent.extension"} <= audit
    # the routes from before are gone, with no alias
    assert c.get(f"{WS}/mcp-servers", headers=james).status_code in (404, 405)


def test_what_a_server_may_be(world):
    c, conn = world["client"], connect(world)
    james = app_token(world["data"], "james", "iPhone")
    store(conn, "LINEAR_KEY", {"studio": "s"})
    store(conn, "OLIVES", {"studio": "s"}, owner="scene")       # scene's alone: not james's to hand out

    for fields, status, said in (
            # a header and an env value are a vault secret's name, never a value, by the .proto's own rule
            ({"url": "https://x.dev/mcp", "headers": {"Authorization": "Bearer abc123"}}, 422, "mcp_server.headers"),
            ({"url": "https://x.dev/mcp", "headers": {"X.Key": "secret:LINEAR_KEY"}}, 422, "mcp_server.headers"),
            ({"url": "http://x.dev/mcp"}, 400, "localhost"),
            ({"url": "https://x.dev/mcp", "oauth": True, "headers": {"A": "secret:LINEAR_KEY"}}, 400, "no headers"),
            ({"command": "npx", "oauth": True}, 400, "an http server"),
            ({"url": "https://x.dev/mcp", "command": "npx"}, 400, "stdio server's"),
            ({"command": "npx", "headers": {"A": "secret:LINEAR_KEY"}}, 400, "http server's"),
            ({}, 400, "url"),
            ({"url": "https://x.dev/mcp", "nodes": ["mac m4"]}, 422, "mcp_server.scope.machines.name"),   # (a name's rule)
            ({"url": "https://x.dev/mcp", "headers": {"A": "secret:NOPE"}}, 400, "no NOPE in the workspace's vault"),
            ({"url": "https://x.dev/mcp", "headers": {"A": "secret:OLIVES"}}, 400, "isn't shared with you"),
            ({"url": "https://x.dev/mcp", "colour": "red"}, 400, 'no field named \\"colour\\"')):
        r = add(c, james, "x", **fields)
        assert r.status_code == status and said in r.text, (fields, r.text)
    for name, status in (("pointman", 409), ("pointman-agent-channel", 409), ("message-board", 409), ("Linear", 422),
                         ("a" * 33, 422), ("blender", 409), ("github", 409)):
        r = add(c, james, name, url="https://x.dev")
        assert r.status_code == status, (name, r.text)
    r = c.post(f"{WS}/mcp-servers", json={"name": "x"}, headers=james)
    assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "mcp_server", r.text
    # stdio, its env from the vault; a localhost http one; an OAuth one
    r = add(c, james, "x", command="npx", args=["-y", "@sentry/mcp-server"], env={"SENTRY_TOKEN": "secret:LINEAR_KEY"})
    assert r.status_code == 201, r.text
    got = r.json()["mcpServer"]
    assert (got["transport"], got["command"], "oauth" in got, "url" in got) == ("TRANSPORT_STDIO", "npx", False, False)
    assert got["env"] == {"SENTRY_TOKEN": "secret:LINEAR_KEY"}
    assert next(x for x in servers(c, james) if x["name"]["id"] == "x")["summary"] == "npx -y @sentry/mcp-server"
    assert add(c, james, "y", url="http://localhost:3845/mcp").status_code == 201
    r = add(c, james, "notion", url="https://mcp.notion.com/mcp", oauth=True)
    assert r.status_code == 201 and r.json()["mcpServer"]["oauth"], r.text
    assert next(x for x in servers(c, james) if x["name"]["id"] == "notion")["state"] == "STATE_NEEDS_SIGN_IN"
    r = replace(c, james, "x", url="https://x.dev")                 # x again: an http one, the stdio half gone
    assert r.status_code == 200, r.text
    assert not {"command", "args", "env"} & set(r.json()["mcpServer"])
    # only owners and admins, and never an agent
    olive = make_token(world["data"], "olive", "member", "human")
    for who in (olive, world["scene"]):
        assert add(c, who, "z", url="https://z.dev").status_code == 403
        assert c.delete(f"{WS}/mcp-servers/x", headers=who).status_code == 403
        assert grant(c, who, "x", "scene").status_code == 403
    # grants: a server, a behaviour or a claude.ai connector, to one of the workspace's agents
    assert grant(c, james, "x", "ghost").status_code == 404
    assert grant(c, james, "nope", "scene").status_code == 404
    assert grant(c, james, "blender", "scene").status_code == 400          # for whole nodes, not one agent


def test_a_wake_carries_the_servers_that_apply_and_connectors_alone(world):
    c, conn, node = world["client"], connect(world), world["node"]
    james = app_token(world["data"], "james", "iPhone")
    sid = store(conn, "LINEAR_KEY", {"studio": "sealed-for-studio"})
    conn.execute("""UPDATE agent_settings SET mcp_servers = '["claude.ai Google Drive","workos"]'
                    WHERE member_id = (SELECT id FROM members WHERE handle = 'scene')""")
    assert add(c, james, "linear", **LINEAR).status_code == 201
    for name, nodes in (("linear", None), ("elsewhere", ["laptop"]), ("everyone", "all"), ("nobody", "all")):
        if name != "linear":
            assert add(c, james, name, url=f"https://{name}.dev/mcp", nodes=nodes).status_code == 201
        if name != "nobody":
            assert grant(c, james, name, "scene").status_code == 200
    post(c, world["james"], general(c, world["james"]), "@scene the issues, please")
    wake = node.take("agent.wake")["params"]
    # its connector, not the name granted from before servers were the workspace's (no server has it yet)
    assert wake["mcp_servers"] == ["claude.ai Google Drive"]
    assert [(s["name"], s.get("secrets", {})) for s in wake["mcp_records"]] == [
        ("everyone", {}), ("linear", {"LINEAR_KEY": {"secret_id": sid, "sealed": "sealed-for-studio"}})]


def test_the_grants_from_before_move_into_a_server_made_under_their_name(world):
    c, conn = world["client"], connect(world)
    james = app_token(world["data"], "james", "iPhone")
    conn.execute("""UPDATE agent_settings SET mcp_servers = '["claude.ai Google Drive","workos"]'
                    WHERE member_id = (SELECT id FROM members WHERE handle = 'scene')""")
    r = add(c, james, "workos", url="https://mcp.workos.com/mcp", oauth=True)
    assert r.status_code == 201, r.text
    assert [a["id"] for a in r.json()["mcpServer"]["agents"]] == [agent(c, james, "scene")["id"]]
    assert servers(c, james)[0]["agents"] == ["scene"]
    assert agent(c, james, "scene")["mcpServers"] == ["claude.ai Google Drive"]
    assert next(a for a in audited(c, james) if a["action"] == "mcp_server.add")["detail"]["from_grants"] == ["scene"]
    # connectors are granted as servers are, onto the agent's own list; an agent's update no longer takes them
    assert grant(c, james, "claude.ai Gmail", "scene").status_code == 200
    assert agent(c, james, "scene")["mcpServers"] == ["claude.ai Google Drive", "claude.ai Gmail"]
    assert grant(c, james, "claude.ai Google Drive", "scene", on=False).status_code == 200
    assert agent(c, james, "scene")["mcpServers"] == ["claude.ai Gmail"]
    for field in ("mcpServers", "behaviors"):
        r = c.patch(f"{WS}/agents/scene", json={"updateMask": field, "changes": {}}, headers=james)
        assert r.status_code == 400 and "isn't a setting an update changes" in r.text, (field, r.text)


def test_its_secrets_go_where_it_is_and_a_new_version_reaches_its_agents(world):
    c, conn = world["client"], connect(world)
    james = app_token(world["data"], "james", "iPhone")
    laptop = make_token(world["data"], "laptop", "daemon", "agent")
    approve(conn, "studio")
    approve(conn, "laptop", "laptop")
    c.post("/api/agent/heartbeat", json={"info": {"hostname": "laptop"}}, headers=laptop)     # online, to reseal
    sid = store(conn, "LINEAR_KEY", {"laptop": "sealed-for-laptop"})
    assert vault.holders(conn, sid) == ["laptop"]
    assert add(c, james, "linear", **LINEAR, nodes=["studio"]).status_code == 201
    assert grant(c, james, "linear", "scene").status_code == 200
    # studio's node will resolve it: laptop, which holds it, is asked to seal it for studio, and the vault counts
    # studio as somewhere it goes
    assert jobs(conn, "secret_reseal") == [("laptop", {"secret_id": sid, "machines": ["studio"]})]
    assert "studio" in vault.machines(conn, vault.get(conn, sid))
    assert mcp_servers.for_agent(conn, 1, "scene", "studio")[0]["secrets"] == {"LINEAR_KEY": None}
    # laptop seals it: scene's node is told, and its next look has the seal
    rid = conn.execute("SELECT id FROM requests WHERE kind = 'secret_reseal'").fetchone()[0]
    claim = c.patch(f"/api/requests/{rid}", json={"status": "running"}, headers=laptop)
    assert claim.status_code == 200, claim.text
    assert c.put(f"/api/agent/secrets/{sid}/seals", json={"seals": {"studio": "sealed-for-studio"}},
                 headers=laptop).status_code == 200
    before = len(jobs(conn))
    assert c.patch(f"/api/requests/{rid}", json={"status": "done"}, headers=laptop).status_code == 200
    assert jobs(conn)[before:] == [("studio", {"agents": ["scene"]})]
    assert mcp_servers.for_agent(conn, 1, "scene", "studio")[0]["secrets"]["LINEAR_KEY"]["sealed"] == \
        "sealed-for-studio"
    # a new version, sealed where it goes: the agents there restart with it
    before = len(jobs(conn))
    with db.transaction(conn):
        v2 = vault.store(conn, name="LINEAR_KEY", member_id=conn.execute(
            "SELECT id FROM members WHERE handle = 'james'").fetchone()[0], machine="laptop", grant=[], hours=None,
            note="", channel_id=None, thread_id=None, title=None, text="")
        vault.ready(conn, v2, {"laptop": "v2-laptop", "studio": "v2-studio"}, {"kind": "env", "name": "LINEAR_KEY"})
    assert set(vault.holders(conn, v2)) == {"laptop", "studio"}       # studio's kept: a server there names it
    assert jobs(conn)[before:] == [("studio", {"agents": ["scene"]})]


def test_a_server_keeps_an_agent_taken_away_since(world):
    c, conn = world["client"], connect(world)
    james = app_token(world["data"], "james", "iPhone")
    store(conn, "LINEAR_KEY", {"studio": "s"})
    r = add(c, james, "x", command="npx", args=["-y", "x-mcp"], env={"X_KEY": "secret:LINEAR_KEY"})
    assert r.status_code == 201, r.text
    assert grant(c, james, "x", "scene").status_code == 200
    scene = agent(c, james, "scene")["id"]
    # scene is taken away: the server still lists it, and an update of the rest goes through
    conn.execute("UPDATE members SET despawned_at = ? WHERE handle = 'scene'", (db.now(),))
    r = replace(c, james, "x", command="npx", args=["-y", "x-mcp"], nodes=["studio"])
    assert r.status_code == 200 and [a["id"] for a in r.json()["mcpServer"]["agents"]] == [scene], r.text
    assert grant(c, james, "x", "scene", on=False).status_code == 404       # no agent @scene here now

def test_a_node_that_asks_gets_its_secrets_sealed(world):
    c, conn = world["client"], connect(world)
    james = app_token(world["data"], "james", "iPhone")
    laptop = make_token(world["data"], "laptop", "daemon", "agent")
    approve(conn, "laptop", "laptop")
    c.post("/api/agent/heartbeat", json={"info": {"hostname": "laptop"}}, headers=laptop)
    sid = store(conn, "LINEAR_KEY", {"laptop": "sealed-for-laptop"})
    assert add(c, james, "linear", **LINEAR, nodes=["studio"]).status_code == 201
    assert jobs(conn, "secret_reseal") == []          # studio has no approved key yet: nothing to seal to
    approve(conn, "studio")
    got = c.get("/v1/node/agent/mcp-servers", params={"machine": "studio"}, headers=world["mac"]).json()["servers"]
    assert got[0]["secrets"] == {"LINEAR_KEY": None}
    assert jobs(conn, "secret_reseal") == [("laptop", {"secret_id": sid, "machines": ["studio"]})]
    c.get("/v1/node/agent/mcp-servers", params={"machine": "studio"}, headers=world["mac"])
    assert len(jobs(conn, "secret_reseal")) == 1      # asked once


CONTRACT = Path(__file__).parent / "fixtures" / "mcp_servers_contract.json"


def test_what_core_sends_a_node_is_the_contract_its_tests_read(world):
    """tests/fixtures/mcp_servers_contract.json is what a wake and the node's GET carry, word for word: the
    node's tests parse the same file (node/src/mcp_records.rs), so neither side drifts from the other."""
    c, conn, node = world["client"], connect(world), world["node"]
    james = app_token(world["data"], "james", "iPhone")
    ids = {store(conn, "LINEAR_KEY", {"studio": "sealed-for-studio"}): 1,
           store(conn, "SENTRY_KEY", {"laptop": "sealed-for-laptop"}): 2}       # not sealed to studio yet
    conn.execute("""UPDATE agent_settings SET mcp_servers = '["claude.ai Google Drive"]'
                    WHERE member_id = (SELECT id FROM members WHERE handle = 'scene')""")
    for name, body in (("linear", LINEAR),
                       ("sentry", {"url": "https://mcp.sentry.dev/mcp",
                                   "headers": {"Authorization": "secret:SENTRY_KEY"}}),
                       ("notes", {"command": "npx", "args": ["-y", "notes-mcp"], "env": {"NOTES_KEY": "secret:LINEAR_KEY"},
                                  "nodes": ["studio"]}),
                       ("notion", {"url": "https://mcp.notion.com/mcp", "oauth": True})):
        assert add(c, james, name, **body).status_code == 201
        assert grant(c, james, name, "scene").status_code == 200
    post(c, world["james"], general(c, world["james"]), "@scene the notes, please")
    wake = node.take("agent.wake")["params"]
    got = c.get("/v1/node/agent/mcp-servers", params={"machine": "studio"}, headers=world["mac"]).json()
    said = {"wake": {k: wake[k] for k in ("mcp_servers", "mcp_records")}, "node": got}
    for s in said["wake"]["mcp_records"] + said["node"]["servers"]:
        for sealed in filter(None, s.get("secrets", {}).values()):
            sealed["secret_id"] = ids[sealed["secret_id"]]           # the database's ids, as the file has them
    want = json.loads(CONTRACT.read_text())
    want.pop("_about")
    # the wake as the stream carries it, typed: what's null or empty is left out (jobparams.bare)
    assert jobparams.bare(said.pop("wake")) == jobparams.bare(want.pop("wake")) and said == want
