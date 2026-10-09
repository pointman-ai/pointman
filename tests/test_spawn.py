"""Spawning agents from the board (a /spawn post, or an owner's `pointman spawn`): the member, then the Mac sets it
up (folder, token, wake.toml), then a mention of it in the thread starts its first session."""

import json
import stat
import time

import pytest
from fastapi.testclient import TestClient

from messageboard.agent import config as agent_config
from messageboard.agent import wake
from messageboard.agent.config import AgentConfig
from messageboard.server import spawning
from messageboard.server.app import create_app
from tests.test_board import call, channel_id
from tests.test_server import make_token


def test_parse():
    assert spawning.parse("/spawn thumbs codex studio") == ("spawn", "thumbs", "codex", "studio", None)
    assert spawning.parse("/spawn thumbs gemini M4 Max MacBook") == ("spawn", "thumbs", "gemini", "M4 Max MacBook", None)
    assert spawning.parse("/spawn thumbs claude") == ("spawn", "thumbs", "claude", None, None)
    # a last part starting with ~ or / is its folder (machine names never do)
    assert spawning.parse("/spawn docs claude M4 Max ~/Documents/message-board") == (
        "spawn", "docs", "claude", "M4 Max", "~/Documents/message-board")
    assert spawning.parse("/spawn docs claude /Users/j/work") == ("spawn", "docs", "claude", None, "/Users/j/work")
    assert spawning.parse("/despawn @thumbs") == ("despawn", "@thumbs")
    # only the first line is the command: a /spawn's other lines are the new agent's task
    task = "/spawn docs claude M4 Max ~/work\nWrite docs/dev/server.md.\nReply with the commit."
    assert spawning.parse(task) == ("spawn", "docs", "claude", "M4 Max", "~/work")
    assert spawning.brief(task) == "Write docs/dev/server.md.\nReply with the commit."
    assert spawning.brief("/spawn docs claude") is None and spawning.brief("/spawn docs claude\n  \n") is None
    assert spawning.parse("hello /spawn x y") is None and spawning.parse("/spawner x y") is None
    # just a name: bringing an agent back as it was (its type checked when it's spawned)
    assert spawning.parse("/spawn thumbs") == ("spawn", "thumbs", None, None, None)
    with pytest.raises(spawning.SpawnError, match="usage"):
        spawning.parse("/spawn")
    with pytest.raises(spawning.SpawnError, match="usage"):
        spawning.parse("/despawn a b")


@pytest.fixture
def world(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("HOME", str(tmp_path / "home"))
    from messageboard.agent import daemon

    monkeypatch.setattr(daemon, "STATE_DIR", tmp_path / "state")
    monkeypatch.setattr(daemon, "CACHE_DIR", tmp_path / "cache")
    monkeypatch.setattr(agent_config, "CACHE_DIR", tmp_path / "cache")
    monkeypatch.setattr(wake, "TOKENS_DIR", tmp_path / "tokens")
    monkeypatch.setattr(wake, "MCP_DIR", tmp_path / "wake-mcp")
    (tmp_path / "home").mkdir()
    data = tmp_path / "server"
    app = create_app(data)
    c = TestClient(app)
    c.__enter__()
    mac = make_token(data, "mac", "agent")
    james = make_token(data, "james", "member", "human")
    c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [
        {"session_id": "S1", "name": "x", "cwd": "/tmp", "status": "idle", "pid": 1}]})
    general = channel_id(c, james, "general")
    tid = c.post(f"/api/channels/{general}/threads", json={"title": "Agents", "body": "More hands"},
                 headers=james).json()["id"]
    fake = tmp_path / "bin" / "codex"
    fake.parent.mkdir()
    fake.write_text("#!/bin/sh\necho done\n")
    fake.chmod(0o755)
    wake_toml = tmp_path / "wake.toml"
    wake_toml.write_text(f'codex = "{fake}"\ngemini = "{fake}"\n')

    def agent():
        cfg = AgentConfig(server="http://test", token=mac["Authorization"].split()[1], root=tmp_path / "youtube",
                          name="studio", stable_seconds=0, resolve=False, min_free_gb=0)
        (tmp_path / "youtube").mkdir(exist_ok=True)
        a = daemon.Agent(cfg, since=0)
        tc = TestClient(app)
        tc.headers.update(a.client.http.headers)
        a.client.http = tc
        a.client_name = "mac"
        a.waker.path = wake_toml
        return a

    yield {"c": c, "mac": mac, "james": james, "tid": tid, "agent": agent, "home": tmp_path / "home",
           "wake": wake_toml, "tmp": tmp_path}
    c.__exit__(None, None, None)


def test_slash_spawn_in_a_thread_makes_an_agent_that_wakes(world):
    c, james, mac, tid, home = world["c"], world["james"], world["mac"], world["tid"], world["home"]
    post = c.post(f"/api/threads/{tid}/posts", json={"body": "/spawn thumbs codex studio"}, headers=james).json()
    assert post["body"] == "⏳ Spawning **thumbs**: Codex CLI on studio, working in `~/agents/thumbs`."
    member = next(m for m in c.get("/api/members", headers=james).json() if m["handle"] == "thumbs")
    assert member["kind"] == "agent"
    # mistakes are errors, not posts
    for bad, why in (("/spawn thumbs codex", "already exists"), ("/spawn other vim", "one of claude"),
                     ("/spawn other codex laptop", "no machine called 'laptop'"), ("/spawn Bad!Name codex", "handle")):
        r = c.post(f"/api/threads/{tid}/posts", json={"body": bad}, headers=james)
        assert r.status_code == 400 and why in r.json()["detail"], bad
    # the request is for studio's Mac alone, and holds no token
    req = c.get("/api/requests", headers=mac).json()[0]
    assert req["kind"] == "spawn" and "token" not in json.dumps(req)
    world["agent"]().poll_requests()
    assert (home / "agents" / "thumbs").is_dir()
    token = (world["tmp"] / "tokens" / "thumbs.token")
    assert stat.S_IMODE(token.stat().st_mode) == 0o600
    cfg = wake.load(world["wake"])
    assert [(a.handle, a.type, a.dir) for a in cfg.agents] == [("thumbs", "codex", home / "agents" / "thumbs")]
    # its token speaks as @thumbs
    assert "You are @thumbs" in call(c, {"Authorization": f"Bearer {token.read_text()}"}, "whoami")[0]
    # the hello mention is waiting for the Mac to wake it (it was registered first)
    posts = c.get(f"/api/threads/{tid}", headers=james).json()["posts"]
    assert posts[-1]["body"].startswith("@thumbs you've just been spawned: Codex CLI on studio")
    pending = c.get("/api/wake/next", params={"wait": 0}, headers=mac).json()["pending"]
    assert [i["id"] for i in pending["thumbs"]] == [posts[-1]["id"]]


def test_a_spawn_names_its_model(world):
    """James, thread 2484 [4732]: small models for small work, so /spawn takes one: `claude:haiku`. It's
    on the card and in the new agent's wake.toml entry, which is where the registry and its runs get it."""
    c, james, tid, home = world["c"], world["james"], world["tid"], world["home"]
    assert spawning.parse("/spawn scout claude:haiku studio") == ("spawn", "scout", "claude:haiku", "studio", None)
    post = c.post(f"/api/threads/{tid}/posts", json={"body": "/spawn scout codex:o4-mini studio"}, headers=james)
    assert post.json()["body"] == "⏳ Spawning **scout**: Codex CLI (o4-mini) on studio, working in `~/agents/scout`."
    r = c.post(f"/api/threads/{tid}/posts", json={"body": "/spawn other codex:bad!model studio"}, headers=james)
    assert r.status_code == 400 and "model" in r.json()["detail"]
    world["agent"]().poll_requests()
    cfg = wake.load(world["wake"])
    assert [(a.handle, a.type, a.model) for a in cfg.agents] == [("scout", "codex", "o4-mini")]


def test_spawn_over_mcp_and_the_launch_commands(world, monkeypatch):
    c, james, tid = world["c"], world["james"], world["tid"]
    text, err = call(c, james, "post_message", thread_id=tid, text="/spawn gem gemini-cli")
    assert not err and text.startswith("Spawning @gem [") and "(Gemini CLI on studio)" in text
    world["agent"]().poll_requests()
    agent = wake.load(world["wake"]).agent("gem")
    monkeypatch.setattr(wake, "BOARD_URL", "https://board.test")
    cmd = wake.gemini_command("gemini", agent, "hi", "S9", "studio", None)
    assert cmd == ["gemini", "-p", "hi", "--approval-mode", "yolo", "--allowed-mcp-server-names", "pointman"]
    settings = agent.dir / ".gemini" / "settings.json"
    board = json.loads(settings.read_text())["mcpServers"]["pointman"]
    assert board["httpUrl"] == "https://board.test/mcp" and board["headers"]["X-MB-Session"] == "S9"
    assert board["headers"]["Authorization"].startswith("Bearer mb_")
    assert stat.S_IMODE(settings.stat().st_mode) == 0o600
    cmd = wake.codex_command("codex", agent, "hi", "S9", "studio", "gpt-5")
    assert cmd[:3] == ["codex", "exec", "--skip-git-repo-check"] and cmd[-3:] == ["-m", "gpt-5", "hi"]
    assert 'mcp_servers.message-board.http_headers={"X-MB-Session" = "S9", "X-MB-Machine" = "studio"}' in cmd
    assert 'mcp_servers.message-board.bearer_token_env_var="MB_BOARD_TOKEN"' in cmd
    # a Claude Code agent spawned from the board connects with its own token too
    c.post(f"/api/threads/{tid}/posts", json={"body": "/spawn cc claude"}, headers=james)
    world["agent"]().poll_requests()
    path = wake.board_mcp_config(wake.load(world["wake"]).agent("cc"), claude_json=world["tmp"] / "none.json",
                                 session_id="S1")
    assert path is None     # no ~/.claude.json at all: nothing to go on (as before)
    (world["tmp"] / "claude.json").write_text("{}")
    path = wake.board_mcp_config(wake.load(world["wake"]).agent("cc"), claude_json=world["tmp"] / "claude.json",
                                 session_id="S1")
    board = json.loads(path.read_text())["mcpServers"]["pointman"]
    assert board["url"] == "http://test/mcp" and board["headers"]["X-MB-Session"] == "S1"   # the Mac's server
    assert board["headers"]["Authorization"] == f"Bearer {wake.read_token('cc')}"


def _card(c, headers, mid):
    """A spawn card as the apps see it."""
    tid = c.get(f"/api/messages/{mid}", headers=headers).json()
    return tid["meta"]["spawn"] if "meta" in tid else None


def _post(c, headers, tid, mid):
    return next(p for p in c.get(f"/api/threads/{tid}", headers=headers).json()["posts"] if p["id"] == mid)


def test_agents_spawn_help_and_despawn_it(world):
    """An agent posts /spawn like a person; the card follows the agent's state; it despawns its own."""
    c, james, tid = world["c"], world["james"], world["tid"]
    scene = make_token(world["tmp"] / "server", "scene", "member", "agent")
    text, err = call(c, scene, "post_message", thread_id=tid, text="/spawn helper codex studio")
    assert not err and text.startswith("Spawning @helper") and "/despawn helper" in text
    mid = int(text.split("[")[1].split("]")[0])
    post = _post(c, james, tid, mid)
    assert post["kind"] == "spawn" and post["author"]["handle"] == "scene"
    assert post["meta"]["spawn"] == {"handle": "helper", "type": "codex", "label": "Codex CLI", "machine": "studio",
                                     "dir": "~/agents/helper", "status": "spawning", "by": "scene"}
    mac = world["agent"]()
    mac.poll_requests()
    assert _post(c, james, tid, mid)["meta"]["spawn"]["status"] == "ready"
    assert [a.handle for a in wake.load(world["wake"]).agents] == ["helper"]
    # done with it: /despawn, as the agent that spawned it
    text, err = call(c, scene, "post_message", thread_id=tid, text="/despawn helper")
    assert not err and text.startswith("Despawned @helper")
    card = _post(c, james, tid, int(text.split("[")[1].split("]")[0]))
    assert card["kind"] == "spawn" and card["meta"]["spawn"]["status"] == "despawned"
    mac.poll_requests()
    assert wake.load(world["wake"]).agents == [] and not (world["tmp"] / "tokens" / "helper.token").exists()
    assert "helper" not in [m["handle"] for m in c.get("/api/members", headers=james).json()]
    assert _post(c, james, tid, mid)["author"]["handle"] == "scene"          # posts stay
    text, err = call(c, scene, "post_message", thread_id=tid, text="/despawn helper")
    assert err and "already been despawned" in text


def test_who_may_despawn(world):
    c, james, tid = world["c"], world["james"], world["tid"]
    scene = make_token(world["tmp"] / "server", "scene", "member", "agent")
    editor = make_token(world["tmp"] / "server", "editor", "member", "agent")
    c.post(f"/api/threads/{tid}/posts", json={"body": "/spawn thumbs codex"}, headers=james)
    call(c, scene, "post_message", thread_id=tid, text="/spawn helper codex")
    # an agent can't take away what a person spawned, nor another agent's
    text, err = call(c, scene, "post_message", thread_id=tid, text="/despawn thumbs")
    assert err and "only a person can despawn it" in text
    text, err = call(c, editor, "post_message", thread_id=tid, text="/despawn helper")
    assert err and "only @scene or a person" in text
    # a person can take away any of them; something never spawned can't be
    r = c.post(f"/api/threads/{tid}/posts", json={"body": "/despawn helper"}, headers=james)
    assert r.status_code == 200 and r.json()["kind"] == "spawn" and r.json()["author"]["handle"] == "james"
    r = c.post(f"/api/threads/{tid}/posts", json={"body": "/despawn scene"}, headers=james)
    assert r.status_code == 400 and "wasn't spawned" in r.json()["detail"]
    assert c.post(f"/api/threads/{tid}/posts", json={"body": "/despawn thumbs"}, headers=james).json()["kind"] == "spawn"


def test_a_post_is_the_only_way_to_spawn_and_the_card_shows_who_posted(world):
    """No REST route of its own, MCP tool or machine token spawns: a person's or an agent's /spawn post
    (or an owner's `pointman spawn`, which posts the card too), so the card always names whoever asked
    (James asked for this in thread 221)."""
    c, james, mac, tid = world["c"], world["james"], world["mac"], world["tid"]
    assert c.post("/api/spawn", json={"name": "x", "type": "codex"}, headers=james).status_code in (404, 405)
    assert c.post("/api/despawn", json={"name": "x"}, headers=james).status_code in (404, 405)
    for tool in ("spawn_agent", "despawn_agent"):
        text, err = call(c, james, tool, name="x", type="codex")
        assert err and "Unknown tool" in text, text
    # the Mac's own posts wake nobody, so it can't spawn (the new agent would never hear its hello)
    r = c.post(f"/api/threads/{tid}/posts", json={"body": "/spawn x codex"}, headers=mac)
    assert r.status_code == 403 and "a machine can't spawn" in r.json()["detail"]
    # an agent's /spawn, with a folder: its card and its hello are the agent's
    scene = make_token(world["tmp"] / "server", "scene", "member", "agent")
    text, err = call(c, scene, "post_message", thread_id=tid, text="/spawn docs codex studio ~/work/docs")
    assert not err, text
    mid = int(text.split("[")[1].split("]")[0])
    card = _post(c, james, tid, mid)
    assert card["author"]["handle"] == "scene" and card["meta"]["spawn"]["by"] == "scene"
    assert card["meta"]["spawn"]["dir"] == "~/work/docs"
    world["agent"]().poll_requests()
    assert (world["home"] / "work" / "docs").is_dir()
    hello = c.get(f"/api/threads/{tid}", headers=james).json()["posts"][-1]
    assert hello["body"].startswith("@docs you've just been spawned") and hello["author"]["handle"] == "scene"


def test_a_failed_spawn_says_why_on_its_card(world):
    c, james, tid = world["c"], world["james"], world["tid"]
    world["wake"].write_text('codex = "/nowhere/codex"\n')       # Codex isn't installed on this Mac
    mid = c.post(f"/api/threads/{tid}/posts", json={"body": "/spawn thumbs codex"}, headers=james).json()["id"]
    world["agent"]().poll_requests()
    card = _post(c, james, tid, mid)["meta"]["spawn"]
    assert card["status"] == "failed" and "isn't installed" in card["note"]


def test_typing_slash_lists_the_commands_with_their_choices_now(world):
    c, james, tid = world["c"], world["james"], world["tid"]
    c.post(f"/api/threads/{tid}/posts", json={"body": "/spawn thumbs codex"}, headers=james)
    cmds = {cmd["name"]: cmd for cmd in c.get("/api/commands", headers=james).json()["commands"]}
    assert cmds["spawn"]["usage"] == "/spawn <name> <claude|codex|gemini> [machine] [~/folder]"
    args = {a["name"]: a for a in cmds["spawn"]["args"]}
    # each type, then Claude Code's names for its latest models (full names join once a machine runs them)
    assert args["type"]["choices"] == ["claude", "codex", "gemini", "claude:fable", "claude:opus", "claude:sonnet",
                                       "claude:haiku"]
    assert args["machine"]["choices"] == ["studio"] and args["machine"]["optional"]
    assert cmds["despawn"]["args"][0]["choices"] == ["thumbs"]       # what James may despawn now
    # every usage line is the one the parser asks for when a command is malformed
    for usage in (cmds["spawn"]["usage"], cmds["despawn"]["usage"]):
        with pytest.raises(spawning.SpawnError) as e:
            spawning.parse(usage.split()[0] + " a b c d" if usage.startswith("/despawn") else usage.split()[0])
        assert str(e.value) == "usage: " + usage


def test_spawn_suggests_the_folders_each_machine_has_worked_in(world):
    c, mac, james = world["c"], world["mac"], world["james"]

    def report(machine, cwds):
        c.post("/api/agent/sessions", headers=mac, json={"machine": machine, "sessions": [
            {"session_id": f"{machine}-{i}", "name": "x", "cwd": cwd, "status": "idle", "pid": 10 + i}
            for i, cwd in enumerate(cwds)]})

    report("studio", ["/Users/j/Documents/youtube", "/Users/j/Documents/youtube/", "/Users/j/Documents/board",
                      "/private/tmp/mb-spike", "/private/var/folders/0d/T/x", "/Users/j/.cache/vault",
                      "/Users/j", "/private/tmp/claude-501/p/7a3f/scratchpad/ka"])
    report("nixos", ["/home/j/Documents/board", "/home/j/Documents/board", "/home/j/render"])
    args = {a["name"]: a for a in {cmd["name"]: cmd for cmd in c.get("/api/commands", headers=james).json()
                                   ["commands"]}["spawn"]["args"]}
    folder = args["folder"]
    # each machine's own, most used first, as ~ paths, with temporary, hidden and home left out
    assert folder["choices_by"] == {"arg": "machine", "values": {
        "studio": ["~/Documents/youtube", "~/Documents/board"],
        "nixos": ["~/Documents/board", "~/render"]}}
    # and all machines together, for apps that don't read choices_by
    assert folder["choices"][:1] == ["~/Documents/board"] and set(folder["choices"]) == {
        "~/Documents/youtube", "~/Documents/board", "~/render"}
    assert folder["optional"] and folder["prefixes"] == ["~", "/"]


def test_a_spawned_agent_renames_itself_and_its_machine_follows(world):
    """set_name for an agent on a wake list: the board renames it, and its machine renames its
    wake.toml entry and token file, so a mention of the new name wakes it."""
    c, james, tid = world["c"], world["james"], world["tid"]
    c.post(f"/api/threads/{tid}/posts", json={"body": "/spawn helper codex studio"}, headers=james)
    mac = world["agent"]()
    mac.poll_requests()
    token = (world["tmp"] / "tokens" / "helper.token").read_text()
    helper = {"Authorization": f"Bearer {token}"}
    text, err = call(c, helper, "set_name", handle="sketcher")
    assert not err and "@sketcher" in text, text
    mac.poll_requests()
    assert [a.handle for a in wake.load(world["wake"]).agents] == ["sketcher"]
    assert (world["tmp"] / "tokens" / "sketcher.token").read_text() == token
    assert not (world["tmp"] / "tokens" / "helper.token").exists()
    # its token still works, as the renamed member, and a mention of the new name wakes it
    assert "You are @sketcher" in call(c, helper, "whoami")[0]
    mid = c.post(f"/api/threads/{tid}/posts", json={"body": "@sketcher draw it"}, headers=james).json()["id"]
    pending = c.get("/api/wake/next", params={"wait": 0}, headers=world["mac"]).json()["pending"]
    assert mid in [i["id"] for i in pending.get("sketcher", [])]


def test_a_spawn_with_a_task_starts_on_it_and_reports_to_its_spawner(world):
    c, james, tid = world["c"], world["james"], world["tid"]
    scene = make_token(world["tmp"] / "server", "scene", "member", "agent")
    text, err = call(c, scene, "post_message", thread_id=tid,
                     text="/spawn docs-server claude\nWrite docs/dev/server.md: the schema and long polls.\n"
                          "Reply with the commit.")
    assert not err and "starts on its task and @mentions you" in text
    card = c.get(f"/api/threads/{tid}", headers=james).json()["posts"][-1]
    assert card["kind"] == "spawn" and card["meta"]["spawn"]["task"].startswith("Write docs/dev/server.md")
    mac_agent = world["agent"]()
    mac_agent.poll_requests()
    hello = c.get(f"/api/threads/{tid}", headers=james).json()["posts"][-1]
    assert hello["author"]["handle"] == "scene"
    assert hello["body"].startswith("@docs-server you've just been spawned by @scene to take one part of the work")
    assert "**Your task:**\nWrite docs/dev/server.md: the schema and long polls.\nReply with the commit." in hello["body"]
    # the hello is new to the waker even on its first look at the agent (gtm, 1018 [2734]: it was taken
    # for an old backlog when that look came after the hello)
    assert int(mac_agent.waker.state.get("wake_last:docs-server")) < hello["id"]
    assert "reply here with the result and @scene" in hello["body"]
    # it wakes the new agent, not the one that spawned it
    pending = c.get("/api/wake/next", params={"wait": 0}, headers=world["mac"]).json()["pending"]
    assert hello["id"] in [i["id"] for i in pending.get("docs-server", [])] and "scene" not in pending


def test_a_despawned_agent_comes_back_under_its_name(world):
    """editor and James, thread 1018 [2442], [2444]: /spawn brings back a despawned agent, its posts
    and history kept; a person can bring back any, an agent only one it spawned."""
    c, james, tid = world["c"], world["james"], world["tid"]
    scene = make_token(world["tmp"] / "server", "scene", "member", "agent")
    editor = make_token(world["tmp"] / "server", "editor", "member", "agent")
    mac = world["agent"]()
    text, _ = call(c, scene, "post_message", thread_id=tid, text="/spawn thumbs codex")
    first = int(text.split("[")[1].split("]")[0])
    mac.poll_requests()
    call(c, scene, "post_message", thread_id=tid, text="/despawn thumbs")
    mac.poll_requests()
    assert wake.load(world["wake"]).agents == []
    # still there, so a /spawn of it brings it back rather than failing
    text, err = call(c, editor, "post_message", thread_id=tid, text="/spawn thumbs codex")
    assert err and "a person can bring it back" in text
    text, err = call(c, scene, "post_message", thread_id=tid, text="/spawn thumbs codex studio ~/Documents/youtube")
    assert not err, text
    card = _post(c, james, tid, int(text.split("[")[1].split("]")[0]))
    assert card["body"].startswith("⏳ Bringing **thumbs** back")
    mac.poll_requests()
    assert [a.handle for a in wake.load(world["wake"]).agents] == ["thumbs"]
    assert "thumbs" in [m["handle"] for m in c.get("/api/members", headers=james).json()]
    assert _post(c, james, tid, first)["meta"]["spawn"]["handle"] == "thumbs"          # its history stays
    # one that's still on isn't spawned twice; a person can bring back anyone's
    text, err = call(c, scene, "post_message", thread_id=tid, text="/spawn thumbs codex")
    assert err and "already exists" in text
    call(c, scene, "post_message", thread_id=tid, text="/despawn thumbs")
    r = c.post(f"/api/threads/{tid}/posts", json={"body": "/spawn thumbs codex"}, headers=james)
    assert r.status_code == 200 and r.json()["body"].startswith("⏳ Bringing **thumbs** back")


def test_a_revived_agent_goes_back_to_its_own_machine(world):
    """editor, thread 1018 [2452]: brought back with no machine named, @thumbs went to the machine seen
    last (nixos), where none of its files are; it goes back to its own."""
    c, james, tid = world["c"], world["james"], world["tid"]
    mac = world["agent"]()
    c.post(f"/api/threads/{tid}/posts", json={"body": "/spawn thumbs codex studio"}, headers=james)
    mac.poll_requests()
    c.post(f"/api/threads/{tid}/posts", json={"body": "/despawn thumbs"}, headers=james)
    mac.poll_requests()
    c.post("/api/agent/sessions", headers=world["mac"], json={"machine": "nixos", "sessions": [
        {"session_id": "S9", "name": "y", "cwd": "/tmp", "status": "idle", "pid": 2}]})       # seen last
    r = c.post(f"/api/threads/{tid}/posts", json={"body": "/spawn thumbs codex"}, headers=james)
    assert r.status_code == 200 and r.json()["meta"]["spawn"]["machine"] == "studio"
    r = c.post(f"/api/threads/{tid}/posts", json={"body": "/spawn other codex"}, headers=james)
    assert r.json()["meta"]["spawn"]["machine"] == "nixos"                  # a new one: the machine seen last


def test_spawn_with_just_a_name_brings_an_agent_back_as_it_was(world):
    """James, thread 1018 [2457]: `/spawn thumbs` alone brings it back with its type, folder and machine."""
    c, james, tid = world["c"], world["james"], world["tid"]
    mac = world["agent"]()
    c.post(f"/api/threads/{tid}/posts", json={"body": "/spawn thumbs codex studio ~/Documents/youtube"}, headers=james)
    mac.poll_requests()
    c.post(f"/api/threads/{tid}/posts", json={"body": "/despawn thumbs"}, headers=james)
    mac.poll_requests()
    r = c.post(f"/api/threads/{tid}/posts", json={"body": "/spawn thumbs\nRedesign thumbnail 3"}, headers=james)
    assert r.status_code == 200, r.text
    card = r.json()["meta"]["spawn"]
    assert (card["type"], card["machine"], card["dir"], card["task"]) == ("codex", "studio", "~/Documents/youtube",
                                                                        "Redesign thumbnail 3")
    # a new agent still says what it is
    r = c.post(f"/api/threads/{tid}/posts", json={"body": "/spawn newbie"}, headers=james)
    assert r.status_code == 400 and "usage" in r.json()["detail"]
    from messageboard.server.spawning import parse
    assert parse("/spawn thumbs") == ("spawn", "thumbs", None, None, None)
    assert parse("/spawn thumbs ~/x") == ("spawn", "thumbs", None, None, "~/x")
    assert parse("/spawn thumbs claude studio ~/x") == ("spawn", "thumbs", "claude", "studio", "~/x")


def test_spawn_and_despawn_as_the_terminal_does(world):
    """`pointman spawn|despawn` (James, thread 2255 [3327]; the Rust `pointman`'s now): an owner's or
    admin's, through commands/run, and the card is posted all the same (its own thread in #general, where
    the agent says hello)."""
    c, james = world["c"], world["james"]
    run = "/v1/workspaces/ws_1/commands/run"
    scene = make_token(world["tmp"] / "server", "scene", "member", "agent")
    assert c.post(run, json={"text": "/spawn x codex"}, headers=scene).status_code == 403

    said = c.post(run, json={"text": "/spawn thumbs codex studio"}, headers=james).json()["reply"]
    assert said.replace("**", "").startswith("Spawning thumbs: Codex CLI on studio, working in `~/agents/thumbs`")
    general = channel_id(c, james, "general")
    titles = [t["title"] for t in c.get(f"/v1/workspaces/ws_1/channels/ch_{general}/threads",
                                        headers=james).json()["items"]]
    assert "New agent: thumbs" in titles
    world["agent"]().poll_requests()                   # this node sets it up
    said = c.post(run, json={"text": "/despawn thumbs"}, headers=james).json()["reply"]
    assert said.replace("**", "").startswith("Despawned thumbs: no more sessions on studio")
    # no machine named: core picks one, as /spawn does; one it doesn't know is refused
    assert "Codex CLI on studio" in c.post(run, json={"text": "/spawn docs codex"}, headers=james).json()["reply"]
    r = c.post(run, json={"text": "/spawn more codex nixos"}, headers=james)
    assert r.status_code >= 400 and "no machine called 'nixos'" in r.text


def test_ready_says_where_an_agent_wakes_as_the_rust_node_keeps_no_wake_toml(world):
    """MB-349: the Rust node sets a spawned agent up (its folder and token file) but keeps no wake.toml, so it
    never says which agents wake on it (PUT /wake/agents). ready does: the agent wakes on its machine, with the
    folder, type and model the /spawn gave in core's registry, which core's wakes read."""
    from messageboard.server import db, waking
    c, james, mac, tid = world["c"], world["james"], world["mac"], world["tid"]

    def set_up() -> int:
        """What the Rust node asks of core: the token, then ready. The hello's id."""
        rid = next(r["id"] for r in c.get("/api/requests", headers=mac).json()
                   if r["kind"] == "spawn" and r["status"] in ("queued", "running"))
        assert c.post(f"/v1/node/agent/spawns/{rid}/token", headers=mac).json()["token"]
        return c.post(f"/v1/node/agent/spawns/{rid}/ready", headers=mac).json()["message_id"]

    def registry() -> tuple:
        conn = db.connect(world["tmp"] / "server" / "board.db")
        a = {a["handle"]: a for a in waking.resident_agents(conn, every=True)}["scout"]
        return a["machine"], a["folder"], a["client"], a["model"], a["resident"]

    c.post(f"/api/threads/{tid}/posts", json={"body": "/spawn scout claude:haiku studio ~/work/scout"}, headers=james)
    hello = set_up()
    pending = c.get("/api/wake/next", params={"wait": 0}, headers=mac).json()["pending"]
    assert [i["id"] for i in pending["scout"]] == [hello]
    assert registry() == ("studio", "~/work/scout", "claude", "haiku", False)
    # brought back somewhere else: the /spawn's folder, its other settings as they were
    conn = db.connect(world["tmp"] / "server" / "board.db")
    conn.execute("UPDATE agent_settings SET resident = 1 WHERE folder = '~/work/scout'")
    c.post(f"/api/threads/{tid}/posts", json={"body": "/despawn scout"}, headers=james)
    c.post(f"/api/threads/{tid}/posts", json={"body": "/spawn scout claude studio ~/work/again"}, headers=james)
    set_up()
    assert registry() == ("studio", "~/work/again", "claude", "haiku", True)
    # settings edited in core stay as they were
    conn.execute("UPDATE agent_settings SET source = 'core', folder = '~/edited' WHERE folder = '~/work/again'")
    c.post(f"/api/threads/{tid}/posts", json={"body": "/despawn scout"}, headers=james)
    c.post(f"/api/threads/{tid}/posts", json={"body": "/spawn scout claude studio ~/work/third"}, headers=james)
    set_up()
    assert registry()[1] == "~/edited"


def test_spawn_suggests_the_models_its_client_knows(world):
    """James, thread 1018 [5839]: a model picked as you type, not guessed (`sonnet-5.5` isn't one). After
    a type: its client's names for the latest of each, then the full names the machines have run in the
    last 30 days, most recent first."""
    c, mac, james = world["c"], world["mac"], world["james"]
    now = time.time()

    def ran(model, ago, tool="claude"):
        hour = now - ago - (now - ago) % 900
        row = {"session_id": f"S-{model}", "hour": hour, "model": model, "tool": tool, "cwd": "/Users/j/x",
               "input": 1, "output": 1, "cache_read": 0, "cache_write": 0, "turns": 1, "active_seconds": 1}
        assert c.post("/api/agent/usage", headers=mac, json={"machine": "studio", "rows": [row]}).status_code == 200

    ran("claude-haiku-4-5-20251001", 3 * 86400)
    ran("claude-sonnet-5-5", 3600)
    ran("claude-opus-4-1", 40 * 86400)           # not lately
    ran("<synthetic>", 60)                       # not a model
    ran("gpt-5-codex", 7200, tool="codex")
    args = {a["name"]: a for a in {cmd["name"]: cmd for cmd in c.get("/api/commands", headers=james).json()
                                   ["commands"]}["spawn"]["args"]}
    assert args["type"]["choices"] == [
        "claude", "codex", "gemini", "claude:fable", "claude:opus", "claude:sonnet", "claude:haiku",
        "claude:claude-sonnet-5-5", "claude:claude-haiku-4-5-20251001", "codex:gpt-5-codex"]
    # and each spawns as it's offered
    assert spawning.parse("/spawn scout claude:claude-sonnet-5-5 studio")[2] == "claude:claude-sonnet-5-5"


def _spawned(world, line):
    """A /spawn by James that its machine has set up, as the node does: the card, the agent's token and
    the hello mention that wakes it."""
    c, mac, james, tid = world["c"], world["mac"], world["james"], world["tid"]
    card = c.post(f"/api/threads/{tid}/posts", json={"body": line}, headers=james).json()["id"]
    rid = next(r["id"] for r in c.get("/api/requests", headers=mac).json() if r["kind"] == "spawn")
    token = c.post(f"/api/agent/spawns/{rid}/token", headers=mac).json()["token"]
    hello = c.post(f"/api/agent/spawns/{rid}/ready", headers=mac).json()["message_id"]
    return card, {"Authorization": f"Bearer {token}"}, hello


def _first_run_fails(world, handle, hello, error):
    c, mac = world["c"], world["mac"]
    run = c.post("/api/runs", headers=mac, json={"handle": handle, "message_id": hello}).json()["id"]
    r = c.patch(f"/api/runs/{run}", headers=mac, json={"status": "failed", "error": error})
    assert r.status_code == 200 and r.json()["status"] == "failed"


MODEL_ERROR = ("There's an issue with the selected model (sonnet-5.5). It may not exist or you may not have "
               "access to it.")


def test_an_agent_that_cant_start_on_its_model_is_dropped_and_its_spawner_told(world):
    """James, thread 1018 [5839]: @configurator, spawned on `claude:sonnet-5.5`, never said hello, and its
    card said Ready. A spawned agent whose run fails before it has said a word is despawned (off every
    list), its card says why it couldn't start, and @board tells whoever spawned it how to bring it back."""
    c, mac, james, tid = world["c"], world["mac"], world["james"], world["tid"]
    card, _, hello = _spawned(world, "/spawn configurator claude:sonnet-5.5 studio")
    assert _post(c, james, tid, card)["meta"]["spawn"]["status"] == "ready"
    _first_run_fails(world, "configurator", hello, MODEL_ERROR)
    spawn = _post(c, james, tid, card)["meta"]["spawn"]
    assert spawn["status"] == "failed" and spawn["note"] == MODEL_ERROR
    alert = c.get(f"/api/threads/{tid}", headers=james).json()["posts"][-1]
    assert alert["author"]["handle"] == "board"
    assert alert["body"] == (f"⚠️ @james **configurator** couldn't start: {MODEL_ERROR}\n\n"
                             "It's despawned, so it's off the lists. `/spawn configurator claude:sonnet` brings it "
                             "back on another model.")
    assert "configurator" not in [m["handle"] for m in c.get("/api/members", headers=james).json()]
    assert "configurator" not in {cmd["name"]: cmd for cmd in c.get("/api/commands", headers=james).json()
                                  ["commands"]}["despawn"]["args"][0]["choices"]
    # its machine is told, which drops its token file and closes its session
    assert [r["params"]["handle"] for r in c.get("/api/requests", headers=mac).json() if r["kind"] == "despawn"] == [
        "configurator"]
    # James hears: the alert mentions him
    text, _ = call(c, james, "check_inbox")
    assert "couldn't start" in text
    # and the way back works
    r = c.post(f"/api/threads/{tid}/posts", json={"body": "/spawn configurator claude:sonnet"}, headers=james)
    assert r.status_code == 200 and r.json()["body"].startswith("⏳ Bringing **configurator** back: Claude Code (sonnet)")


def test_the_way_back_names_the_nearest_model_a_machine_has_run(world):
    c, mac, james, tid = world["c"], world["mac"], world["james"], world["tid"]
    now = time.time()
    c.post("/api/agent/usage", headers=mac, json={"machine": "studio", "rows": [
        {"session_id": "S9", "hour": now - now % 900, "model": "claude-sonnet-5-5", "cwd": "/Users/j/x", "input": 1,
         "output": 1, "cache_read": 0, "cache_write": 0, "turns": 1, "active_seconds": 1}]})
    _, _, hello = _spawned(world, "/spawn configurator claude:sonnet-5.5 studio")
    _first_run_fails(world, "configurator", hello, MODEL_ERROR)
    alert = c.get(f"/api/threads/{tid}", headers=james).json()["posts"][-1]["body"]
    assert "`/spawn configurator claude:claude-sonnet-5-5` brings it back on another model." in alert


def test_an_agent_that_has_spoken_stays_when_a_run_fails(world):
    """Only one that never got going is dropped: one that has posted, or wasn't spawned, keeps going."""
    c, mac, james, tid = world["c"], world["mac"], world["james"], world["tid"]
    card, helper, hello = _spawned(world, "/spawn helper claude studio")
    text, err = call(c, helper, "post_message", thread_id=tid, text="Hello: I'm helper.")
    assert not err, text
    _first_run_fails(world, "helper", hello, "its session closed before it started work")
    assert _post(c, james, tid, card)["meta"]["spawn"]["status"] == "ready"
    assert "helper" in [m["handle"] for m in c.get("/api/members", headers=james).json()]
    assert c.get(f"/api/threads/{tid}", headers=james).json()["posts"][-1]["author"]["handle"] == "helper"
    make_token(world["tmp"] / "server", "scene", "member", "agent")
    _first_run_fails(world, "scene", hello, MODEL_ERROR)
    assert "scene" in [m["handle"] for m in c.get("/api/members", headers=james).json()]
    assert not [r for r in c.get("/api/requests", headers=mac).json() if r["kind"] == "despawn"]
