"""An agent asks for an MCP server it doesn't have, a person allows it, and its next run has it
(mcp_access.py; James, thread 2255 [2780])."""

from messageboard.server import db, names
from tests.fake_waker import world  # noqa: F401  (a fixture)
from tests.test_board import call, channel_id, env, mcp  # noqa: F401  (env is a fixture)
from tests.test_typed_mcp import line
from tests.test_v1 import app_token, machine_ref

WS = "/v1/workspaces/ws_1"


def setup(env):
    """@scene on studio, which has these MCP servers, asked in a thread to publish the docs. With a node on the
    stream (`world`), the run that wakes is over, so the next post in the thread wakes it again."""
    c, james, mac, scene = env["client"], env["james"], env["mac"], env["scene"]
    conn = db.connect(env["data"] / "board.db")
    conn.execute(f"UPDATE members SET wake_machine_id = {names.machine_number(conn, 'studio')} WHERE handle = 'scene'")
    c.post("/v1/node/health", json={"machine": "studio", "parts": [
        {"id": "mcp/spacesheep", "kind": "mcp", "state": "ok"},
        {"id": "mcp/spark-local@~/spark", "kind": "mcp", "state": "ok"}]}, headers=mac)
    root = c.post(f"/api/channels/{channel_id(c, james, 'general')}/threads",
                  json={"title": "Docs", "body": "@scene publish the docs"}, headers=james).json()["id"]
    if node := env.get("node"):
        node.finish(node.take("agent.wake")["params"]["run_id"])
    return c, james, mac, scene, conn, root


def linear(c, james, **more):
    """The workspace's linear server, for no agent yet (CreateMcpServer; `more`: McpServer's fields)."""
    r = c.post("/v1/workspaces/ws_1/mcp-servers", headers=james, json={"name": "linear", "mcpServer": {
        "transport": "TRANSPORT_HTTP", "url": "https://mcp.linear.app/mcp", **more}})
    assert r.status_code == 201, r.text


def linear_agents(c, james) -> list[str]:
    """The handles of linear's agents (ListExtensions, each by its id in Linked)."""
    got = c.get(f"{WS}/extensions", headers=james).json()
    handles = {m["id"]: m["handle"] for m in got.get("linked", {}).get("members", [])}
    server = next(e for e in got["extensions"] if e["id"] == "linear")["mcpServer"]
    return [handles[a["id"]] for a in server.get("agents", [])]


def answer(c, james, post: int, choice: int) -> dict:
    """James's answer to the decision in post `post` (AnswerDecision): its reply and the ask, answered."""
    r = c.post(f"{WS}/decisions/post_{post}:answer", json={"choice": choice}, headers=james)
    assert r.status_code == 200, r.text
    return r.json()


def agent(c, james, handle: str = "scene") -> dict:
    return c.get(f"{WS}/agents/{handle}", headers=james).json()["agent"]


def audited(c, james) -> list[dict]:
    return c.get(f"{WS}/auditEvents", params={"limit": 200}, headers=james).json()["auditEvents"]


def test_an_agent_asks_a_person_allows_and_its_next_run_has_it(world):
    c, james, mac, scene, conn, root = setup(world)
    linear(c, james)
    text, err = call(c, scene, "ask_mcp_server", server="linear", why="to file the bugs", thread=root)
    assert not err, text
    ask = c.get(f"/api/threads/{root}", headers=james).json()["posts"][-1]
    assert ask["author"]["handle"] == "scene" and "@james" in ask["body"] and "linear" in ask["body"]
    assert ask["meta"]["decision"]["options"] == ["Allow linear", "Not now"]
    # only the workspace's servers (not one on the machine alone, like an extension's), never the board
    for server, why in (("spacesheep", "has no MCP server called spacesheep (it has: linear)"),
                        ("message-board", "server:"), ("sentry", "Settings › Extensions")):
        text, err = call(c, scene, "ask_mcp_server", server=server, why="x", thread=root)
        assert err and why in text, (server, text)
    # the person allows it: scene is on the server's agents, audited, and the answer @mentions it (which wakes it)
    reply = answer(c, james, ask["id"], 1)["reply"]
    assert reply["blocks"][0]["text"]["markdown"].startswith("@scene Option 1"), reply
    assert linear_agents(c, james) == ["scene"]
    assert "mcpServers" not in agent(c, james)
    assert any(a["action"] == "agent.mcp_grant" and a["detail"]["server"] == "linear" for a in audited(c, james))
    # its node is told to restart it with the server, and the answer's wake carries it
    assert conn.execute("SELECT params FROM requests WHERE kind = 'mcp.changed' AND machine_id = (SELECT id FROM machines WHERE name = 'studio')").fetchone()
    wake = world["node"].take("agent.wake")["params"]
    assert f"[{reply['id'].replace('post_', '')}]" in wake["prompt"]
    assert [s["name"] for s in wake["mcp_records"]] == ["linear"] and wake.get("mcp_servers", []) == []
    text, err = call(c, scene, "ask_mcp_server", server="linear", why="again", thread=root)
    assert err and "you have linear already" in text
    # its, but not on its machine: it has it, and is told why it can't use it
    machine_ref(world, "laptop")   # (core knows a machine before a scope names it: TYPES-19)
    r = c.patch(f"{WS}/mcp-servers/linear", json={"changes": {"scope": {"machines": [{"name": "laptop"}]}}}, headers=james)
    assert r.status_code == 200, r.text
    text, err = call(c, scene, "ask_mcp_server", server="linear", why="again", thread=root)
    assert err and "isn't on studio" in text


def test_an_agent_asks_for_a_claude_ai_connector_by_its_name(env):
    # James, thread 1018 [4229]: Drive is a connector he connected on claude.ai; one tap gives it to the agent
    c, james, mac, scene, conn, root = setup(env)
    c.post("/v1/node/health", json={"machine": "studio", "parts": [
        {"id": "mcp/spacesheep", "kind": "mcp", "state": "ok"},
        {"id": "mcp/claude.ai Google Drive", "kind": "mcp", "state": "ok"}]}, headers=mac)
    text, err = call(c, scene, "ask_mcp_server", server="Google Drive", why="to read the contract templates",
                     thread=root)
    assert not err, text
    ask = c.get(f"/api/threads/{root}", headers=james).json()["posts"][-1]
    assert "your claude.ai connector **Google Drive**" in ask["body"] and "isn't connected" not in ask["body"]
    assert ask["meta"]["decision"]["options"] == ["Allow claude.ai Google Drive", "Not now"]
    answer(c, james, ask["id"], 1)
    assert agent(c, james)["mcpServers"] == ["claude.ai Google Drive"]
    # one not connected yet: asked for all the same, and the card says where to connect it
    text, err = call(c, scene, "ask_mcp_server", server="claude.ai Notion", why="the specs", thread=root)
    assert not err, text
    ask = c.get(f"/api/threads/{root}", headers=james).json()["posts"][-1]
    assert "connect Notion at https://claude.ai/settings/connectors first" in ask["body"]
    # an unknown server's error says how to name a connector, and that people never add servers by hand
    text, err = call(c, scene, "ask_mcp_server", server="gdrive", why="x", thread=root)
    assert err and '"claude.ai <its name>"' in text and "Never ask a person" in text


def test_not_now_or_an_agent_answering_grants_nothing(env):
    c, james, mac, scene, conn, root = setup(env)
    linear(c, app_token(env["data"], "james", "iPhone"))
    agents = lambda: linear_agents(c, app_token(env["data"], "james", "x"))  # noqa: E731
    call(c, scene, "ask_mcp_server", server="linear", why="to file the bugs", thread=root)
    ask = c.get(f"/api/threads/{root}", headers=james).json()["posts"][-1]
    answer(c, james, ask["id"], 2)
    assert agents() == []
    # asking again, and the agent "settling" its own request as allowed changes nothing either
    call(c, scene, "ask_mcp_server", server="linear", why="to file the bugs, please", thread=root)
    ask = c.get(f"/api/threads/{root}", headers=james).json()["posts"][-1]
    text, err = call(c, scene, "settle_decision", decision=ask["id"], choice=1)
    assert not err and line(text, "state") == "settled", text
    assert agents() == []


def test_rules_too_broad_or_pointmans_own_are_refused():
    from messageboard.server import agent_registry as ar

    for ok in ("Bash(gh pr merge:*)", "Edit(src/**)", "WebFetch(domain:github.com)", "mcp__linear__create_issue",
               "Read", "Bash(npm run test:*)"):
        assert ar.rule_problem(ok) is None, ok
    for bad, why in (("Bash", "every command"), ("Bash(*)", "every command"), ("Bash(:*)", "every command"),
                     ("Write", "every file"), ("Edit(/**)", "every file"), ("Bash(pointman secrets add:*)", "Pointman"),
                     ("Bash(sudo rm:*)", "another user"), ("mcp__pointman__create_post", "board"),
                     ("Shell(ls)", "isn't a tool"), ("Bash(ls) && rm", "permission rule"), ("", "permission rule")):
        assert why in (ar.rule_problem(bad) or ""), (bad, ar.rule_problem(bad))


def test_an_agent_asks_for_a_permission_a_person_allows_and_its_runs_have_it(world):
    # James, thread 649 [4359]: spark-voice's `gh pr merge` was stopped at a permission check; no terminal step
    c, james, mac, scene, conn, root = setup(world)
    text, err = call(c, scene, "create_permission", rule="Bash(gh pr merge:*)", why="merge the release PR",
                     thread=root)
    assert not err, text
    ask = c.get(f"/api/threads/{root}", headers=james).json()["posts"][-1]
    assert "`Bash(gh pr merge:*)`" in ask["body"] and "@james" in ask["body"]
    assert ask["meta"]["decision"]["options"] == ["Allow for @scene", "Not now"]
    for rule, why in (("Bash", "every command"), ("Bash(pointman token create x:*)", "Pointman")):
        text, err = call(c, scene, "create_permission", rule=rule, why="x", thread=root)
        assert err and why in text, rule
    answer(c, james, ask["id"], 1)
    assert agent(c, james)["permissions"] == ["Bash(gh pr merge:*)"]
    assert any(a["action"] == "agent.permission_grant" and a["detail"]["rule"] == "Bash(gh pr merge:*)"
               for a in audited(c, james))
    wake = world["node"].take("agent.wake")                                                          # the answer's wake
    # (MB-639: on Actions the wake taken here had no permissions; say which it was, and what else was queued)
    assert wake["params"].get("permissions") == ["Bash(gh pr merge:*)"], (wake, world["node"].queued())
    text, err = call(c, scene, "create_permission", rule="Bash(gh pr merge:*)", why="again", thread=root)
    assert err and "already" in text
    # an owner can take it back (or set the list) in the agent's settings
    r = c.patch(f"{WS}/agents/scene", json={"updateMask": "permissions", "changes": {}}, headers=james)
    assert r.status_code == 200 and "permissions" not in r.json()["agent"], r.text
    assert c.patch(f"{WS}/agents/scene", json={"updateMask": "permissions", "changes": {"permissions": ["Bash(*)"]}},
                   headers=james).status_code in (400, 422)


def test_a_run_that_asked_starts_again_with_what_its_person_allowed(world):
    """thread 1018 [11560]: @camgrab asked for ffmpeg, kept its run going, and James allowed it twice. Claude Code takes
    its allowed tools only as it starts, and posts went on into the run that asked, so the rule never reached it.
    Allowed, the run going is stopped and the answer waits for it, then wakes a new run that has the rule."""
    c, james, node = world["client"], world["james"], world["node"]
    scene = world["scene"]
    root = c.post(f"/api/channels/{channel_id(c, james, 'general')}/threads",
                  json={"title": "Cam", "body": "@scene grab a frame"}, headers=james).json()["id"]
    run = node.take("agent.wake")["params"]["run_id"]          # its run, going: it asks, and waits
    text, err = call(c, scene, "create_permission", rule="Bash(ffmpeg:*)", why="grab frames", thread=root)
    assert not err and line(text, "state") == "open" and line(text, "post").startswith("post_"), text
    # what comes next is in its description, read before the call: allowed, the session starts again
    tools = mcp(c, scene, "tools/list")["result"]["tools"]
    told = next(t["description"] for t in tools if t["name"] == "create_permission")
    assert "starts again" in told and "end your turn" in told, told
    ask = c.get(f"/api/threads/{root}", headers=james).json()["posts"][-1]
    assert "starts again with it" in ask["body"] and "next one" not in ask["body"]
    answer(c, james, ask["id"], 1)
    # its node ends the run that asked; the answer goes into no run meanwhile
    stop = node.take("agent.stop")
    assert stop["params"] == {"handle": "scene"} and stop["machine"] == "studio"
    node.quiet(1.5)
    node.finish(run, status="cancelled", error="stopped from the app")
    wake = node.take("agent.wake")["params"]                    # the answer, in a new run, with the rule
    assert "Bash(ffmpeg:*)" in wake["permissions"] and "Option 1" in wake["prompt"], wake["prompt"][-300:]
    # an allow that changes nothing (allowed already) stops nothing
    node.finish(wake["run_id"])
    text, err = call(c, scene, "create_permission", rule="Bash(ffmpeg:*)", why="again", thread=root)
    assert err and "already" in text


def test_a_rule_of_one_bare_word_is_refused_with_the_one_it_meant(world):
    """Claude Code takes Bash(ffmpeg) as `ffmpeg` with nothing after it: camgrab's run 3308 had it, and
    `ffmpeg -f avfoundation …` still needed approval."""
    c, james, mac, scene, conn, root = setup(world)
    for rule in ("Bash(ffmpeg)", "Bash( ffmpeg )", "Bash(./run.sh)"):
        text, err = call(c, scene, "create_permission", rule=rule, why="x", thread=root)
        word = rule[5:-1].strip()
        assert err and f"Bash({word}:*)" in text and "nothing after it" in text, (rule, text)
    for rule in ("Bash(ffmpeg:*)", "Bash(npm run build)"):           # a prefix, or an exact command with arguments
        text, err = call(c, scene, "create_permission", rule=rule, why="x", thread=root)
        assert not err, (rule, text)


def test_a_resident_session_that_asked_is_stopped_and_the_answer_waits_for_it(world):
    """A resident session open on its node (no run of its own going) is stopped the same way, and stays
    "restarting" for a while whatever the node reports, so the answer goes to the new one."""
    from messageboard.server import waking

    c, james, mac, scene, conn, root = setup(world)
    node = world["node"]
    c.post("/api/agent/resident", headers=mac, json={"machine": "studio", "sessions": [
        {"handle": "scene", "state": "working", "session_id": "3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c"}]})
    text, err = call(c, scene, "create_permission", rule="Bash(ffmpeg:*)", why="grab frames", thread=root)
    assert not err, text
    ask = c.get(f"/api/threads/{root}", headers=james).json()["posts"][-1]
    answer(c, james, ask["id"], 1)
    assert node.take("agent.stop")["params"] == {"handle": "scene"}
    # a report from before the node got there doesn't undo it, and the answer waits
    c.post("/api/agent/resident", headers=mac, json={"machine": "studio", "sessions": [
        {"handle": "scene", "state": "working", "session_id": "3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c"}]})
    assert conn.execute("""SELECT state FROM resident_sessions
                           WHERE member_id = (SELECT id FROM members WHERE handle = 'scene')""").fetchone()[0] \
        == "restarting"
    node.quiet(1.5)
    # gone: the answer wakes it in a new session, with the rule
    c.post("/api/agent/resident", headers=mac, json={"machine": "studio", "sessions": []})
    wake = node.take("agent.wake")["params"]
    assert "Bash(ffmpeg:*)" in wake["permissions"]
    assert waking.RESTARTING == 120
