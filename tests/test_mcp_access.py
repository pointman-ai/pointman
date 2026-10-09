"""An agent asks for an MCP server it doesn't have, a person allows it, and its next run has it
(mcp_access.py; James, thread 2255 [2780])."""

from messageboard.server import db
from tests.fake_waker import world  # noqa: F401  (a fixture)
from tests.test_board import call, channel_id, env  # noqa: F401  (env is a fixture)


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


def test_an_agent_asks_a_person_allows_and_its_next_run_has_it(world):
    c, james, mac, scene, conn, root = setup(world)
    text, err = call(c, scene, "request_access", server="spacesheep", reason="to publish the docs pages",
                     thread_id=root)
    assert not err, text
    ask = c.get(f"/api/threads/{root}", headers=james).json()["posts"][-1]
    assert ask["author"]["handle"] == "scene" and "@james" in ask["body"] and "spacesheep" in ask["body"]
    assert ask["meta"]["decision"]["options"] == ["Allow spacesheep", "Not now"]
    # only servers its machine has, and not the board, and not twice
    for server, why in (("linear", "has no MCP server called linear"), ("message-board", "server:"),
                        ("spark-local", "has no MCP server")):
        text, err = call(c, scene, "request_access", server=server, reason="x", thread_id=root)
        assert err and why in text, server
    # the person allows it: it's on the agent's list, audited, and the answer @mentions it (which wakes it)
    r = c.post(f"/v1/workspaces/ws_1/posts/post_{ask['id']}/answer", json={"choice": 1}, headers=james)
    assert r.status_code == 200 and r.json()["reply"]["text"].startswith("@scene Option 1")
    assert c.get("/v1/workspaces/ws_1/agents/scene", headers=james).json()["mcp_servers"] == ["spacesheep"]
    audit = c.get("/v1/workspaces/ws_1/audit", headers=james).json()["items"]
    assert any(a["action"] == "agent.mcp_grant" and a["detail"]["server"] == "spacesheep" for a in audit)
    # the answer wakes it, and its node is told to give the run that server
    wake = world["node"].take("agent.wake")["params"]
    assert f"[{r.json()['reply']['id'].replace('post_', '')}]" in wake["prompt"]
    assert wake["mcp_servers"] == ["spacesheep"]
    text, err = call(c, scene, "request_access", server="spacesheep", reason="again", thread_id=root)
    assert err and "already" in text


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
    call(c, scene, "request_access", server="spacesheep", reason="to publish", thread_id=root)
    ask = c.get(f"/api/threads/{root}", headers=james).json()["posts"][-1]
    c.post(f"/v1/workspaces/ws_1/posts/post_{ask['id']}/answer", json={"choice": 2}, headers=james)
    assert c.get("/v1/workspaces/ws_1/agents/scene", headers=james).json()["mcp_servers"] == []
    # asking again, and the agent "settling" its own request as allowed changes nothing either
    call(c, scene, "request_access", server="spacesheep", reason="to publish, please", thread_id=root)
    ask = c.get(f"/api/threads/{root}", headers=james).json()["posts"][-1]
    text, err = call(c, scene, "post_message", thread_id=root, text="Allowed, going ahead.", settles=ask["id"],
                     choice=1)
    assert not err, text
    assert c.get("/v1/workspaces/ws_1/agents/scene", headers=james).json()["mcp_servers"] == []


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
