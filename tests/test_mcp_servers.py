"""The workspace's MCP servers (mcp_servers.py; James, thread 9927 [10559]), extensions of kind mcp (thread 10562
[10780]): owners make, replace and remove them with PUT and DELETE …/extensions/{name}, and grant them to agents;
each agent's wake carries those that apply to it, its secrets as seals to its machine; each change is an
extension.updated event and an mcp.changed job for the nodes with an agent it changes for; the grants from before
move into a server made under their name."""

import json
from pathlib import Path

from messageboard.server import db, mcp_servers, vault
from tests.fake_waker import general, post, world  # noqa: F401  (world is a fixture)
from tests.test_server import make_token
from tests.test_v1 import app_token

LINEAR = {"url": "https://mcp.linear.app/mcp", "headers": {"Authorization": "secret:LINEAR_KEY"}}


def connect(world):
    return db.connect(world["data"] / "board.db")


def approve(conn, machine: str, token: str = "mac") -> None:
    conn.execute("""INSERT INTO machine_keys (machine, public_key, token_name, updated_at, approved_key)
                    VALUES (?, ?, ?, ?, ?) ON CONFLICT (machine) DO UPDATE SET approved_key = excluded.approved_key""",
                 (machine, f"key-{machine}", token, db.now(), f"key-{machine}"))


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
            conn.execute("SELECT machine, params FROM requests WHERE kind = ? ORDER BY id", (kind,))]


def events(c, who, after: str) -> list[dict]:
    return [e for e in c.get("/v1/workspaces/ws_1/events", params={"after": after}, headers=who).json()["items"]
            if e["type"] == "extension.updated"]


def put(c, who, name: str, **body):
    return c.put(f"/v1/workspaces/ws_1/extensions/{name}", json={"kind": "mcp", **body}, headers=who)


def grant(c, who, name: str, handle: str, on: bool = True):
    return (c.put if on else c.delete)(f"/v1/workspaces/ws_1/extensions/{name}/agents/{handle}", headers=who)


def servers(c, who) -> list[dict]:
    return [e for e in c.get("/v1/workspaces/ws_1/extensions", headers=who).json() if e["kind"] == "mcp"]


def test_owners_add_replace_grant_and_remove_a_server(world):
    c, conn = world["client"], connect(world)
    james = app_token(world["data"], "james", "iPhone")
    sid = store(conn, "LINEAR_KEY", {"studio": "sealed-for-studio"})
    cursor = c.get("/v1/workspaces/ws_1/events", headers=james).json()["next"]
    r = put(c, james, "linear", **LINEAR)
    assert r.status_code == 200, r.text
    s = r.json()
    assert (s["id"], s["kind"], s["oauth"], s["agents"], s["scope"], s["signed_in"], s["url"]) == \
        ("linear", "mcp", False, [], "all", [], "https://mcp.linear.app/mcp")
    assert s["headers"] == {"Authorization": "secret:LINEAR_KEY"} and s["command"] is None and s["args"] == []
    assert [x["id"] for x in servers(c, james)] == ["linear"]
    assert jobs(conn) == []                   # for no agent yet
    # granted: scene's node is told to write its config again and restart it when it's idle
    assert grant(c, james, "linear", "scene").status_code == 204
    assert grant(c, james, "linear", "scene").status_code == 204          # again: nothing changes
    assert servers(c, james)[0]["agents"] == ["scene"]
    assert jobs(conn) == [("studio", {"agents": ["scene"]})]
    assert [e["extension"] for e in events(c, james, cursor)] == [{"id": "linear", "change": "added", "by": None},
                                                                  {"id": "linear", "change": "granted", "by": None}]
    # its node gets it, the secret sealed to its machine and to no other
    got = c.get("/v1/node/agent/mcp-servers", params={"machine": "studio"}, headers=world["mac"]).json()["servers"]
    assert got == [{"name": "linear", "transport": "http", "url": "https://mcp.linear.app/mcp", "command": None,
                    "args": [], "headers": {"Authorization": "secret:LINEAR_KEY"}, "env": {}, "auth": "header",
                    "secrets": {"LINEAR_KEY": {"secret_id": sid, "sealed": "sealed-for-studio"}},
                    "agents": ["scene"]}]
    assert c.get("/v1/node/agent/mcp-servers", params={"machine": "studio"}, headers=james).status_code == 403
    # a PUT replaces it whole, grants kept: what it leaves out goes back to the default
    r = put(c, james, "linear", url="https://mcp.linear.app/mcp", nodes=["studio"])
    assert r.status_code == 200 and r.json()["agents"] == ["scene"] and r.json()["scope"] == ["studio"]
    assert r.json()["headers"] == {}
    assert jobs(conn)[-1] == ("studio", {"agents": ["scene"]})
    assert put(c, james, "linear", url="https://x.dev", agents=["scene"]).status_code == 422     # never its agents
    # revoked, then removed: the agents it was for restart without it
    assert grant(c, james, "linear", "scene", on=False).status_code == 204
    assert servers(c, james)[0]["agents"] == []
    assert c.delete("/v1/workspaces/ws_1/extensions/linear", headers=james).status_code == 204
    assert servers(c, james) == []
    assert c.delete("/v1/workspaces/ws_1/extensions/linear", headers=james).status_code == 404
    assert [e["extension"]["change"] for e in events(c, james, cursor)] == \
        ["added", "granted", "changed", "revoked", "removed"]
    assert len(jobs(conn)) == 3
    audit = {a["action"] for a in c.get("/v1/workspaces/ws_1/audit", headers=james).json()["items"]}
    assert {"mcp_server.add", "mcp_server.edit", "mcp_server.remove", "agent.extension"} <= audit
    # the routes from before are gone, with no alias
    assert c.get("/v1/workspaces/ws_1/mcp-servers", headers=james).status_code in (404, 405)


def test_what_a_server_may_be(world):
    c, conn = world["client"], connect(world)
    james = app_token(world["data"], "james", "iPhone")
    store(conn, "LINEAR_KEY", {"studio": "s"})
    store(conn, "OLIVES", {"studio": "s"}, owner="scene")       # scene's alone: not james's to hand out

    def add(name="x", **body):
        return put(c, james, name, **body)

    for body, status, said in (
            ({"url": "https://x.dev/mcp", "headers": {"Authorization": "Bearer abc123"}}, 400, "vault secret"),
            ({"url": "https://x.dev/mcp", "headers": {"X.Key": "secret:LINEAR_KEY"}}, 400, "isn't a header's name"),
            ({"url": "http://x.dev/mcp"}, 400, "localhost"),
            ({"url": "https://x.dev/mcp", "oauth": True, "headers": {"A": "secret:LINEAR_KEY"}}, 400, "no headers"),
            ({"command": "npx", "oauth": True}, 400, "an http server"),
            ({"url": "https://x.dev/mcp", "command": "npx"}, 400, "stdio server's"),
            ({"command": "npx", "headers": {"A": "secret:LINEAR_KEY"}}, 400, "http server's"),
            ({}, 400, "url"),
            ({"url": "https://x.dev/mcp", "nodes": ["mac m4"]}, 400, "machine's name"),
            ({"url": "https://x.dev/mcp", "headers": {"A": "secret:NOPE"}}, 400, "no NOPE in the workspace's vault"),
            ({"url": "https://x.dev/mcp", "headers": {"A": "secret:OLIVES"}}, 400, "isn't shared with you"),
            ({"url": "https://x.dev/mcp", "colour": "red"}, 422, "")):
        r = add(**body)
        assert r.status_code == status and said in r.text, (body, r.text)
    for name, status in (("pointman", 409), ("pointman-agent-channel", 409), ("message-board", 409), ("Linear", 400),
                         ("a" * 33, 400), ("blender", 409), ("github", 409)):
        r = put(c, james, name, url="https://x.dev")
        assert r.status_code == status, (name, r.text)
    assert c.put("/v1/workspaces/ws_1/extensions/x", json={"url": "https://x.dev"}, headers=james).status_code == 422
    # stdio, its env from the vault; a localhost http one; an OAuth one
    r = add(command="npx", args=["-y", "@sentry/mcp-server"], env={"SENTRY_TOKEN": "secret:LINEAR_KEY"})
    assert r.status_code == 200 and (r.json()["command"], r.json()["oauth"], r.json()["url"]) == ("npx", False, None)
    assert r.json()["summary"] == "npx -y @sentry/mcp-server" and r.json()["env"] == {"SENTRY_TOKEN": "secret:LINEAR_KEY"}
    assert add(name="y", url="http://localhost:3845/mcp").status_code == 200
    r = add(name="notion", url="https://mcp.notion.com/mcp", oauth=True)
    assert r.status_code == 200 and r.json()["oauth"] and r.json()["state"] == "needs_sign_in"
    r = add(url="https://x.dev")                                  # x again: made an http one, the stdio half gone
    assert r.status_code == 200 and (r.json()["command"], r.json()["args"], r.json()["env"]) == (None, [], {})
    # only owners and admins, and never an agent
    olive = make_token(world["data"], "olive", "member", "human")
    for who in (olive, world["scene"]):
        assert put(c, who, "z", url="https://z.dev").status_code == 403
        assert c.delete("/v1/workspaces/ws_1/extensions/x", headers=who).status_code == 403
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
    assert put(c, james, "linear", **LINEAR).status_code == 200
    for name, nodes in (("linear", None), ("elsewhere", ["laptop"]), ("everyone", "all"), ("nobody", "all")):
        if name != "linear":
            put(c, james, name, url=f"https://{name}.dev/mcp", nodes=nodes)
        if name != "nobody":
            assert grant(c, james, name, "scene").status_code == 204
    post(c, world["james"], general(c, world["james"]), "@scene the issues, please")
    wake = node.take("agent.wake")["params"]
    # its connector, not the name granted from before servers were the workspace's (no server has it yet)
    assert wake["mcp_servers"] == ["claude.ai Google Drive"]
    assert [(s["name"], s["secrets"]) for s in wake["mcp_records"]] == [
        ("everyone", {}), ("linear", {"LINEAR_KEY": {"secret_id": sid, "sealed": "sealed-for-studio"}})]


def test_the_grants_from_before_move_into_a_server_made_under_their_name(world):
    c, conn = world["client"], connect(world)
    james = app_token(world["data"], "james", "iPhone")
    conn.execute("""UPDATE agent_settings SET mcp_servers = '["claude.ai Google Drive","workos"]'
                    WHERE member_id = (SELECT id FROM members WHERE handle = 'scene')""")
    r = put(c, james, "workos", url="https://mcp.workos.com/mcp", oauth=True)
    assert r.status_code == 200 and r.json()["agents"] == ["scene"]
    assert c.get("/v1/workspaces/ws_1/agents/scene", headers=james).json()["mcp_servers"] == ["claude.ai Google Drive"]
    audit = c.get("/v1/workspaces/ws_1/audit", headers=james).json()["items"]
    assert next(a for a in audit if a["action"] == "mcp_server.add")["detail"]["from_grants"] == ["scene"]
    # connectors are granted as servers are, onto the agent's own list; an agent's PATCH no longer takes them
    assert grant(c, james, "claude.ai Gmail", "scene").status_code == 204
    assert c.get("/v1/workspaces/ws_1/agents/scene", headers=james).json()["mcp_servers"] == \
        ["claude.ai Google Drive", "claude.ai Gmail"]
    assert grant(c, james, "claude.ai Google Drive", "scene", on=False).status_code == 204
    assert c.get("/v1/workspaces/ws_1/agents/scene", headers=james).json()["mcp_servers"] == ["claude.ai Gmail"]
    for field in ("mcp_servers", "behaviors"):
        r = c.patch("/v1/workspaces/ws_1/agents/scene", json={field: []}, headers=james)
        assert r.status_code == 422, (field, r.text)


def test_its_secrets_go_where_it_is_and_a_new_version_reaches_its_agents(world):
    c, conn = world["client"], connect(world)
    james = app_token(world["data"], "james", "iPhone")
    laptop = make_token(world["data"], "laptop", "daemon", "agent")
    approve(conn, "studio")
    approve(conn, "laptop", "laptop")
    c.post("/api/agent/heartbeat", json={"info": {"hostname": "laptop"}}, headers=laptop)     # online, to reseal
    sid = store(conn, "LINEAR_KEY", {"laptop": "sealed-for-laptop"})
    assert vault.holders(conn, sid) == ["laptop"]
    put(c, james, "linear", **LINEAR, nodes=["studio"])
    grant(c, james, "linear", "scene")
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
    put(c, james, "x", command="npx", args=["-y", "x-mcp"], env={"X_KEY": "secret:LINEAR_KEY"})
    grant(c, james, "x", "scene")
    # scene is taken away: the server still lists it, and a PUT of the rest goes through
    conn.execute("UPDATE members SET despawned_at = ? WHERE handle = 'scene'", (db.now(),))
    r = put(c, james, "x", command="npx", args=["-y", "x-mcp"], nodes=["studio"])
    assert r.status_code == 200 and r.json()["agents"] == ["scene"], r.text
    assert grant(c, james, "x", "scene", on=False).status_code == 404       # no agent @scene here now

def test_a_node_that_asks_gets_its_secrets_sealed(world):
    c, conn = world["client"], connect(world)
    james = app_token(world["data"], "james", "iPhone")
    laptop = make_token(world["data"], "laptop", "daemon", "agent")
    approve(conn, "laptop", "laptop")
    c.post("/api/agent/heartbeat", json={"info": {"hostname": "laptop"}}, headers=laptop)
    sid = store(conn, "LINEAR_KEY", {"laptop": "sealed-for-laptop"})
    put(c, james, "linear", **LINEAR, nodes=["studio"])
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
        assert put(c, james, name, **body).status_code == 200
        assert grant(c, james, name, "scene").status_code == 204
    post(c, world["james"], general(c, world["james"]), "@scene the notes, please")
    wake = node.take("agent.wake")["params"]
    got = c.get("/v1/node/agent/mcp-servers", params={"machine": "studio"}, headers=world["mac"]).json()
    said = {"wake": {k: wake[k] for k in ("mcp_servers", "mcp_records")}, "node": got}
    for s in said["wake"]["mcp_records"] + said["node"]["servers"]:
        for sealed in filter(None, s["secrets"].values()):
            sealed["secret_id"] = ids[sealed["secret_id"]]           # the database's ids, as the file has them
    want = json.loads(CONTRACT.read_text())
    want.pop("_about")
    assert said == want
