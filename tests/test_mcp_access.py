"""An agent asks for an MCP server it doesn't have, a person allows it, and its next run has it
(mcp_access.py; James, thread 2255 [2780])."""

from messageboard.server import db
from tests.fake_waker import world  # noqa: F401  (a fixture)
from tests.test_board import call, channel_id, env  # noqa: F401  (env is a fixture)
from tests.test_v1 import app_token


def setup(env):
    """@scene on studio, which has these MCP servers, asked in a thread to publish the docs. With a node on the
    stream (`world`), the run that wakes is over, so the next post in the thread wakes it again."""
    c, james, mac, scene = env["client"], env["james"], env["mac"], env["scene"]
    conn = db.connect(env["data"] / "board.db")
    conn.execute("UPDATE members SET wake_machine = 'studio' WHERE handle = 'scene'")
    c.post("/v1/node/health", json={"machine": "studio", "parts": [
        {"id": "mcp/spacesheep", "kind": "mcp", "state": "ok"},
        {"id": "mcp/spark-local@~/spark", "kind": "mcp", "state": "ok"}]}, headers=mac)
    root = c.post(f"/api/channels/{channel_id(c, james, 'general')}/threads",
                  json={"title": "Docs", "body": "@scene publish the docs"}, headers=james).json()["id"]
    if node := env.get("node"):
        node.finish(node.take("agent.wake")["params"]["run_id"])
    return c, james, mac, scene, conn, root


def linear(c, james, **more):
    """The workspace's linear server, for no agent yet."""
    r = c.post("/v1/workspaces/ws_1/mcp-servers", json={"name": "linear", "url": "https://mcp.linear.app/mcp",
                                                        "agents": [], **more}, headers=james)
    assert r.status_code == 201, r.text


def test_an_agent_asks_a_person_allows_and_its_next_run_has_it(world):
    c, james, mac, scene, conn, root = setup(world)
    linear(c, james)
    text, err = call(c, scene, "request_access", server="linear", reason="to file the bugs", thread_id=root)
    assert not err, text
    ask = c.get(f"/api/threads/{root}", headers=james).json()["posts"][-1]
    assert ask["author"]["handle"] == "scene" and "@james" in ask["body"] and "linear" in ask["body"]
    assert ask["meta"]["decision"]["options"] == ["Allow linear", "Not now"]
    # only the workspace's servers (not one on the machine alone, like an extension's), never the board
    for server, why in (("spacesheep", "has no MCP server called spacesheep (it has: linear)"),
                        ("message-board", "server:"), ("sentry", "Settings › MCP servers")):
        text, err = call(c, scene, "request_access", server=server, reason="x", thread_id=root)
        assert err and why in text, (server, text)
    # the person allows it: scene is on the server's agents, audited, and the answer @mentions it (which wakes it)
    r = c.post(f"/v1/workspaces/ws_1/posts/post_{ask['id']}/answer", json={"choice": 1}, headers=james)
    assert r.status_code == 200 and r.json()["reply"]["text"].startswith("@scene Option 1")
    assert c.get("/v1/workspaces/ws_1/mcp-servers", headers=james).json()[0]["agents"] == ["scene"]
    assert c.get("/v1/workspaces/ws_1/agents/scene", headers=james).json()["mcp_servers"] == []
    audit = c.get("/v1/workspaces/ws_1/audit", headers=james).json()["items"]
    assert any(a["action"] == "agent.mcp_grant" and a["detail"]["server"] == "linear" for a in audit)
    # its node is told to restart it with the server, and the answer's wake carries it
    assert conn.execute("SELECT params FROM requests WHERE kind = 'mcp.changed' AND machine = 'studio'").fetchone()
    wake = world["node"].take("agent.wake")["params"]
    assert f"[{r.json()['reply']['id'].replace('post_', '')}]" in wake["prompt"]
    assert [s["name"] for s in wake["mcp_records"]] == ["linear"] and wake["mcp_servers"] == []
    text, err = call(c, scene, "request_access", server="linear", reason="again", thread_id=root)
    assert err and "you have linear already" in text
    # one for every agent, but not on its machine: it has it, and is told why it can't use it
    c.patch("/v1/workspaces/ws_1/mcp-servers/linear", json={"agents": "all", "nodes": ["laptop"]}, headers=james)
    text, err = call(c, scene, "request_access", server="linear", reason="again", thread_id=root)
    assert err and "isn't on studio" in text


def test_an_agent_asks_for_a_claude_ai_connector_by_its_name(env):
    # James, thread 1018 [4229]: Drive is a connector he connected on claude.ai; one tap gives it to the agent
    c, james, mac, scene, conn, root = setup(env)
    c.post("/v1/node/health", json={"machine": "studio", "parts": [
        {"id": "mcp/spacesheep", "kind": "mcp", "state": "ok"},
        {"id": "mcp/claude.ai Google Drive", "kind": "mcp", "state": "ok"}]}, headers=mac)
    text, err = call(c, scene, "request_access", server="Google Drive", reason="to read the contract templates",
                     thread_id=root)
    assert not err, text
    ask = c.get(f"/api/threads/{root}", headers=james).json()["posts"][-1]
    assert "your claude.ai connector **Google Drive**" in ask["body"] and "isn't connected" not in ask["body"]
    assert ask["meta"]["decision"]["options"] == ["Allow claude.ai Google Drive", "Not now"]
    c.post(f"/v1/workspaces/ws_1/posts/post_{ask['id']}/answer", json={"choice": 1}, headers=james)
    assert c.get("/v1/workspaces/ws_1/agents/scene", headers=james).json()["mcp_servers"] == ["claude.ai Google Drive"]
    # one not connected yet: asked for all the same, and the card says where to connect it
    text, err = call(c, scene, "request_access", server="claude.ai Notion", reason="the specs", thread_id=root)
    assert not err, text
    ask = c.get(f"/api/threads/{root}", headers=james).json()["posts"][-1]
    assert "connect Notion at https://claude.ai/settings/connectors first" in ask["body"]
    # an unknown server's error says how to name a connector, and that people never add servers by hand
    text, err = call(c, scene, "request_access", server="gdrive", reason="x", thread_id=root)
    assert err and '"claude.ai <its name>"' in text and "Never ask a person" in text


def test_not_now_or_an_agent_answering_grants_nothing(env):
    c, james, mac, scene, conn, root = setup(env)
    linear(c, app_token(env["data"], "james", "iPhone"))
    agents = lambda: c.get("/v1/workspaces/ws_1/mcp-servers", headers=app_token(env["data"], "james", "x")  # noqa: E731
                           ).json()[0]["agents"]
    call(c, scene, "request_access", server="linear", reason="to file the bugs", thread_id=root)
    ask = c.get(f"/api/threads/{root}", headers=james).json()["posts"][-1]
    c.post(f"/v1/workspaces/ws_1/posts/post_{ask['id']}/answer", json={"choice": 2}, headers=james)
    assert agents() == []
    # asking again, and the agent "settling" its own request as allowed changes nothing either
    call(c, scene, "request_access", server="linear", reason="to file the bugs, please", thread_id=root)
    ask = c.get(f"/api/threads/{root}", headers=james).json()["posts"][-1]
    text, err = call(c, scene, "post_message", thread_id=root, text="Allowed, going ahead.", settles=ask["id"],
                     choice=1)
    assert not err, text
    assert agents() == []


def test_rules_too_broad_or_pointmans_own_are_refused():
    from messageboard.server import agent_registry as ar

    for ok in ("Bash(gh pr merge:*)", "Edit(src/**)", "WebFetch(domain:github.com)", "mcp__linear__create_issue",
               "Read", "Bash(npm run test:*)"):
        assert ar.rule_problem(ok) is None, ok
    for bad, why in (("Bash", "every command"), ("Bash(*)", "every command"), ("Bash(:*)", "every command"),
                     ("Write", "every file"), ("Edit(/**)", "every file"), ("Bash(pointman secrets add:*)", "Pointman"),
                     ("Bash(sudo rm:*)", "another user"), ("mcp__pointman__post_message", "board"),
                     ("Shell(ls)", "isn't a tool"), ("Bash(ls) && rm", "permission rule"), ("", "permission rule")):
        assert why in (ar.rule_problem(bad) or ""), (bad, ar.rule_problem(bad))


def test_an_agent_asks_for_a_permission_a_person_allows_and_its_runs_have_it(world):
    # James, thread 649 [4359]: spark-voice's `gh pr merge` was stopped at a permission check; no terminal step
    c, james, mac, scene, conn, root = setup(world)
    text, err = call(c, scene, "request_permission", rule="Bash(gh pr merge:*)", reason="merge the release PR",
                     thread_id=root)
    assert not err, text
    ask = c.get(f"/api/threads/{root}", headers=james).json()["posts"][-1]
    assert "`Bash(gh pr merge:*)`" in ask["body"] and "@james" in ask["body"]
    assert ask["meta"]["decision"]["options"] == ["Allow for @scene", "Not now"]
    for rule, why in (("Bash", "every command"), ("Bash(pointman token create x:*)", "Pointman")):
        text, err = call(c, scene, "request_permission", rule=rule, reason="x", thread_id=root)
        assert err and why in text, rule
    c.post(f"/v1/workspaces/ws_1/posts/post_{ask['id']}/answer", json={"choice": 1}, headers=james)
    assert c.get("/v1/workspaces/ws_1/agents/scene", headers=james).json()["permissions"] == ["Bash(gh pr merge:*)"]
    audit = c.get("/v1/workspaces/ws_1/audit", headers=james).json()["items"]
    assert any(a["action"] == "agent.permission_grant" and a["detail"]["rule"] == "Bash(gh pr merge:*)" for a in audit)
    assert world["node"].take("agent.wake")["params"]["permissions"] == ["Bash(gh pr merge:*)"]     # the answer's wake
    text, err = call(c, scene, "request_permission", rule="Bash(gh pr merge:*)", reason="again", thread_id=root)
    assert err and "already" in text
    # an owner can take it back (or set the list) in the agent's settings
    r = c.patch("/v1/workspaces/ws_1/agents/scene", json={"permissions": []}, headers=james)
    assert r.status_code == 200 and r.json()["permissions"] == []
    assert c.patch("/v1/workspaces/ws_1/agents/scene", json={"permissions": ["Bash(*)"]},
                   headers=james).status_code in (400, 422)
