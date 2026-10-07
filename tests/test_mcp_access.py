"""An agent asks for an MCP server it doesn't have, a person allows it, and its next run has it
(mcp_access.py; James, thread 2255 [2780])."""

import json
import types

from messageboard.agent import wake
from messageboard.server import db
from tests.test_board import call, channel_id, env  # noqa: F401  (env is a fixture)


def setup(env):
    c, james, mac, scene = env["client"], env["james"], env["mac"], env["scene"]
    conn = db.connect(env["data"] / "board.db")
    conn.execute("UPDATE members SET wake_machine = 'studio' WHERE handle = 'scene'")
    c.post("/v1/node/health", json={"machine": "studio", "parts": [
        {"id": "mcp/spacesheep", "kind": "mcp", "state": "ok"},
        {"id": "mcp/spark-local@~/spark", "kind": "mcp", "state": "ok"}]}, headers=mac)
    root = c.post(f"/api/channels/{channel_id(c, james, 'general')}/threads",
                  json={"title": "Docs", "body": "@scene publish the docs"}, headers=james).json()["id"]
    return c, james, mac, scene, conn, root


def test_an_agent_asks_a_person_allows_and_its_next_run_has_it(env):
    c, james, mac, scene, conn, root = setup(env)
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
    run = c.post("/v1/node/runs", json={"handle": "scene", "message_id": r.json()["reply"]["id"].replace("post_", "")},
                 headers=mac).json()
    assert run["mcp_servers"] == ["spacesheep"]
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


def test_the_node_adds_granted_servers_to_a_runs_config(tmp_path, monkeypatch):
    monkeypatch.setattr(wake, "MCP_DIR", tmp_path / "mcp")
    claude_json = tmp_path / ".claude.json"
    spacesheep = {"type": "stdio", "command": "mb", "args": ["mcp", "--server", "spacesheep"]}
    claude_json.write_text(json.dumps({"mcpServers": {
        "message-board": {"type": "http", "url": "https://b/mcp", "headers": {"Authorization": "Bearer scene"}},
        "spacesheep": spacesheep, "grafana": {"command": "grafana-mcp"}}}))
    agent = wake.WakeAgent("scene", tmp_path)
    path = wake.board_mcp_config(agent, claude_json, granted=["spacesheep", "missing"])
    servers = json.loads(path.read_text())["mcpServers"]
    assert servers["spacesheep"] == spacesheep and "grafana" not in servers and "missing" not in servers
    assert "pointman" in servers                                # the board, under its new name (MB-115)


def test_a_server_the_node_serves_goes_to_the_run_through_the_node(tmp_path, monkeypatch):
    """MB-256 (cairn, thread 2800 [3711]): Claude Code's own Spacesheep entry may never have been signed in,
    while the node serves Spacesheep itself, signed in as each session's person. A run granted it gets
    the node's, as its agent (the bridge asks core whose token it is), not Claude Code's entry."""
    monkeypatch.setattr(wake, "MCP_DIR", tmp_path / "mcp")
    claude_json = tmp_path / ".claude.json"
    claude_json.write_text(json.dumps({"mcpServers": {
        "message-board": {"type": "http", "url": "https://b/mcp", "headers": {"Authorization": "Bearer scene"}},
        "spacesheep": {"type": "http", "url": "https://mcp.spacesheep.dev/mcp"},             # never signed in
        "grafana": {"command": "grafana-mcp"}}}))
    monkeypatch.setattr(wake, "SERVED", lambda: {"spacesheep"})
    agent = wake.WakeAgent("scene", tmp_path)
    servers = json.loads(wake.board_mcp_config(agent, claude_json, granted=["spacesheep", "grafana"])
                         .read_text())["mcpServers"]
    assert servers["spacesheep"] == {"type": "stdio", "command": wake.mb_command(),
                                     "args": ["mcp", "--server", "spacesheep"], "env": {"MB_BOARD_TOKEN": "scene"}}
    assert servers["grafana"] == {"command": "grafana-mcp"}               # one the node doesn't serve: as it is
    monkeypatch.setattr(wake, "SERVED", lambda: set())                    # the node isn't running it: as before
    servers = json.loads(wake.board_mcp_config(agent, claude_json, granted=["spacesheep"]).read_text())["mcpServers"]
    assert servers["spacesheep"] == {"type": "http", "url": "https://mcp.spacesheep.dev/mcp"}


def test_the_bridge_takes_a_runs_own_token(monkeypatch):
    """A woken run's entry names its agent's token (MB-256), so the bridge needn't find it in Claude Code's
    config, which has no entry for a spawned agent."""
    from messageboard.agent import mcp_bridge

    got = []
    monkeypatch.setenv("MB_BOARD_TOKEN", "agent-token")
    monkeypatch.setattr(mcp_bridge, "Bridge", lambda server, token, path: types.SimpleNamespace(
        serve=lambda stdin: got.append((server, token))))
    mcp_bridge.run("spacesheep")
    assert got == [("spacesheep", "agent-token")]


def test_wake_toml_keeps_an_agents_granted_servers(tmp_path):
    path = tmp_path / "wake.toml"
    cfg = wake.WakeConfig(claude="claude")
    cfg.agents = [wake.WakeAgent("cairn", tmp_path, mcp_servers=["spacesheep"], behaviors=["karpathy"])]
    wake.save(cfg, path)
    back = wake.load(path).agents[0]
    assert back.mcp_servers == ["spacesheep"] and back.behaviors == ["karpathy"]


def test_the_board_is_found_under_its_new_name_too(tmp_path, monkeypatch):
    """MB-115: a machine may rename its board entry to `pointman` before every node writes that name:
    the node finds it under either, and a run gets the board once."""
    from messageboard.agent import sessions

    monkeypatch.setattr(wake, "MCP_DIR", tmp_path / "mcp")
    board = {"type": "http", "url": "https://b/mcp", "headers": {"Authorization": "Bearer scene"}}
    claude_json = tmp_path / ".claude.json"
    claude_json.write_text(json.dumps({"mcpServers": {"pointman": board},
                                       "projects": {str(tmp_path): {"mcpServers": {"pointman": board,
                                                                                    "own": {"command": "x"}}}}}))
    assert sessions.board_entry({"pointman": board}) == board and sessions.board_entry({}) is None
    user, local = sessions.board_tokens(claude_json)
    assert user and local[str(tmp_path)] == user
    servers = json.loads(wake.board_mcp_config(wake.WakeAgent("scene", tmp_path), claude_json).read_text())["mcpServers"]
    assert set(servers) == {"pointman", "own"}                 # the board once, under the name runs use (MB-115)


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


def test_an_agent_asks_for_a_permission_a_person_allows_and_its_runs_have_it(env):
    # James, thread 649 [4359]: spark-voice's `gh pr merge` was stopped at a permission check; no terminal step
    c, james, mac, scene, conn, root = setup(env)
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
    run = c.post("/v1/node/runs", json={"handle": "scene", "message_id": root}, headers=mac).json()
    assert run["permissions"] == ["Bash(gh pr merge:*)"]
    text, err = call(c, scene, "request_permission", rule="Bash(gh pr merge:*)", reason="again", thread_id=root)
    assert err and "already" in text
    # an owner can take it back (or set the list) in the agent's settings
    r = c.patch("/v1/workspaces/ws_1/agents/scene", json={"permissions": []}, headers=james)
    assert r.status_code == 200 and r.json()["permissions"] == []
    assert c.patch("/v1/workspaces/ws_1/agents/scene", json={"permissions": ["Bash(*)"]},
                   headers=james).status_code in (400, 422)


def test_the_python_node_adds_granted_rules_unless_this_machine_says_no(tmp_path, monkeypatch):
    allow = tmp_path / "node-allow.toml"
    monkeypatch.setenv("MB_NODE_ALLOW", str(allow))
    rules = ["Bash(gh pr merge:*)", "Bash(*)", "Edit(src/**)"]
    assert wake.granted_rules(rules) == ["Bash(gh pr merge:*)", "Edit(src/**)"]      # no file: on; too broad: dropped
    allow.write_text("permission_grants = false\n")
    assert wake.granted_rules(rules) == []
    allow.write_text('extensions = ["karpathy"]\n')
    assert wake.granted_rules(rules) == ["Bash(gh pr merge:*)", "Edit(src/**)"]
