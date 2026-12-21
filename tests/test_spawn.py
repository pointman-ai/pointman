"""Spawning agents from the board (a /spawn post, or an owner's `pointman spawn`): the member, then its machine's
node sets it up (its folder and token: tests/fake_waker.py does what the Rust node does), then the hello where its
card is wakes it."""

import json
import re
import time

import pytest
from fastapi.testclient import TestClient

from messageboard.server import board, db, names, spawning
from messageboard.server.app import create_app
from tests.fake_waker import FakeNode, channel, open_run, posts_in
from tests.test_board import call, mcp
from tests.test_server import make_token
from tests.test_typed_mcp import line

BASE = "/v1/workspaces/ws_1"


def members(c, who) -> list[dict]:
    """ListMembers: the workspace's people and agents, despawned ones left out."""
    return c.get(f"{BASE}/members", headers=who).json()["members"]


def menu(c, who) -> dict[str, dict]:
    """ListCommands: what "/" offers, by name."""
    return {cmd["name"]: cmd for cmd in c.get(f"{BASE}/commands", headers=who).json()["commands"]}


def run(c, who, text, channel: int | None = None):
    """RunCommand: the line's command (after its /) and the rest of it, and the channel it's run in, as `pointman
    spawn` sends it."""
    name, _, args = text.removeprefix("/").partition(" ")
    return c.post(f"{BASE}/commands/{name}:run", json={"args": args, **({"channel": {"id": f"ch_{channel}"}} if channel else {})},
                  headers=who)


def test_parse():
    assert spawning.parse("/spawn thumbs codex studio") == ("spawn", "thumbs", "codex", "studio", None, None)
    assert spawning.parse("/spawn thumbs codex M4 Max MacBook") == (
        "spawn", "thumbs", "codex", "M4 Max MacBook", None, None)
    assert spawning.parse("/spawn thumbs claude") == ("spawn", "thumbs", "claude", None, None, None)
    # a handle as shown is quoted (MB-948)
    assert spawning.parse('/spawn "Atlas [Grokbot]" grokbot mac-m4 ~/', harnesses=["grokbot"]) == (
        "spawn", "Atlas [Grokbot]", "grokbot", "mac-m4", "~/", None)
    # a last part starting with ~ or / is its folder (machine names never do)
    assert spawning.parse("/spawn docs claude M4 Max ~/Documents/message-board") == (
        "spawn", "docs", "claude", "M4 Max", "~/Documents/message-board", None)
    assert spawning.parse("/spawn docs claude /Users/j/work") == (
        "spawn", "docs", "claude", None, "/Users/j/work", None)
    assert spawning.parse("/despawn @thumbs") == ("despawn", "@thumbs")
    # only the first line is the command: a /spawn's other lines are the new agent's task
    task = "/spawn docs claude M4 Max ~/work\nWrite docs/dev/server.md.\nReply with the commit."
    assert spawning.parse(task) == ("spawn", "docs", "claude", "M4 Max", "~/work", None)
    assert spawning.brief(task) == "Write docs/dev/server.md.\nReply with the commit."
    assert spawning.brief("/spawn docs claude") is None and spawning.brief("/spawn docs claude\n  \n") is None
    assert spawning.parse("hello /spawn x y") is None and spawning.parse("/spawner x y") is None
    # just a name: bringing an agent back as it was (its type checked when it's spawned)
    assert spawning.parse("/spawn thumbs") == ("spawn", "thumbs", None, None, None, None)
    with pytest.raises(spawning.SpawnError, match="usage"):
        spawning.parse("/spawn")
    with pytest.raises(spawning.SpawnError, match="usage"):
        spawning.parse("/despawn a b")


@pytest.mark.parametrize("harness", ["vim", "gemini-cli", "newvendor:model"])
@pytest.mark.parametrize("harnesses", [[], ["claude", "codex", "gemini"]])
def test_unknown_harness_words_reach_catalogue_validation(harness, harnesses):
    assert spawning.parse(f"/spawn helper {harness} studio ~/work", machines=["studio"],
                          harnesses=harnesses) == (
        "spawn", "helper", harness, "studio", "~/work", None)


def test_a_known_machine_still_follows_a_respawn_without_a_client():
    for machine in ["studio", "M4 Max MacBook"]:
        assert spawning.parse(f"/spawn helper {machine} ~/work", machines=[machine]) == (
            "spawn", "helper", None, machine, "~/work", None)
    assert spawning.parse("/spawn helper ~/work", machines=["studio"]) == (
        "spawn", "helper", None, None, "~/work", None)


def test_catalogue_clients_and_known_models_fill_the_spawn_menu(monkeypatch):
    import sqlite3
    from messageboard.server import agent_registry

    c = sqlite3.connect(":memory:")
    c.executescript("""
        CREATE TABLE usage (tool TEXT, model TEXT, hour REAL);
        INSERT INTO usage VALUES ('claude', 'claude-native', 99), ('codex', 'codex-native', 98),
                                 ('gemini', 'gemini-native', 97), ('missingclient', 'hidden', 96);
    """)
    monkeypatch.setattr(agent_registry, 'harnesses', lambda conn, workspace_id: {
        'claude': 'Claude Code', 'codex': 'Codex CLI', 'gemini': 'Gemini CLI'})
    monkeypatch.setattr(spawning.db, 'now', lambda: 100)
    try:
        assert spawning.type_choices(c) == [
            'claude', 'codex', 'gemini', 'claude:fable', 'claude:opus', 'claude:sonnet', 'claude:haiku',
            'claude:claude-native', 'codex:codex-native', 'gemini:gemini-native']
    finally:
        c.close()


@pytest.fixture
def world(tmp_path, monkeypatch):
    """Core waking agents, and studio's node on the stream (a fake that answers as the Rust node does)."""
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    monkeypatch.setenv("MB_CORE_WAKES", "1")
    data = tmp_path / "server"
    with TestClient(create_app(data)) as c:
        mac = make_token(data, "mac", "agent")
        james = make_token(data, "james", "member", "human")
        c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [
            {"session_id": "S1", "name": "x", "cwd": "/tmp", "status": "idle", "pid": 1}]})
        ch = channel(data, "Agents", "james", "More hands")
        with FakeNode(c, mac, data) as node:
            yield {"c": c, "mac": mac, "james": james, "ch": ch, "node": node, "tmp": tmp_path, "data": data}


def test_slash_spawn_in_a_channel_makes_an_agent_that_wakes(world):
    c, james, mac, ch, node = world["c"], world["james"], world["mac"], world["ch"], world["node"]
    post = c.post(f"/api/channels/{ch}/messages", json={"body": "/spawn thumbs codex studio"}, headers=james).json()
    assert post["body"] == "⏳ Spawning **thumbs**: Codex CLI on studio, working in `~/agents/thumbs`."
    member = next(m for m in members(c, james) if m["handle"] == "thumbs")
    assert member["kind"] == "KIND_AGENT"
    # mistakes are errors, not posts
    for bad, why in (("/spawn thumbs codex", "already exists"),
                     ("/spawn other vim", "harness 'vim' isn't a harness extension in the workspace's catalogue"),
                     ("/spawn other codex laptop", "no machine called 'laptop'"), ("/spawn Bad!Name codex", "handle")):
        r = c.post(f"/api/channels/{ch}/messages", json={"body": bad}, headers=james)
        assert r.status_code == 400 and why in r.json()["detail"], bad
    # the job is for studio's node alone, and holds no token
    req = c.get("/api/requests", headers=mac).json()[0]
    assert req["kind"] == "spawn" and "token" not in json.dumps(req)
    cmd = node.take("spawn")
    assert (cmd["machine"], cmd["params"]["handle"]) == ("studio", "thumbs") and "token" not in json.dumps(cmd)
    # its token, which only the node asked for, speaks as @thumbs
    me, err = call(c, {"Authorization": f"Bearer {node.tokens['thumbs']}"}, "get_me")
    assert not err and line(me, "handle") == "thumbs" and line(me, "kind") == "agent", me
    # the hello mention wakes it, on its machine, in its folder
    posts = posts_in(c, world["data"], james, ch)
    assert posts[-1]["body"].startswith("@thumbs you've just been spawned: Codex CLI on studio")
    assert cmd["ready"]["message_id"] == posts[-1]["id"]
    wake = node.take("agent.wake")
    p = wake["params"]
    assert (wake["machine"], p["handle"], p["channel"], p["folder"], p["harness"]) == (
        "studio", "thumbs", ch, "~/agents/thumbs", "codex")
    assert f"[{posts[-1]['id']}]" in p["prompt"]


def test_a_spawn_names_its_model(world):
    """James, thread 2484 [4732]: small models for small work, so /spawn takes one: `claude:haiku`. It's
    on the card and in core's registry, which its wakes get it from."""
    c, james, ch, node = world["c"], world["james"], world["ch"], world["node"]
    assert spawning.parse("/spawn scout claude:haiku studio") == ("spawn", "scout", "claude:haiku", "studio", None,
                                                                        None)
    post = c.post(f"/api/channels/{ch}/messages", json={"body": "/spawn scout codex:o4-mini studio"}, headers=james)
    assert post.json()["body"] == "⏳ Spawning **scout**: Codex CLI (o4-mini) on studio, working in `~/agents/scout`."
    r = c.post(f"/api/channels/{ch}/messages", json={"body": "/spawn other codex:bad!model studio"}, headers=james)
    assert r.status_code == 400 and "model" in r.json()["detail"]
    node.take("spawn")
    p = node.take("agent.wake")["params"]
    assert (p["handle"], p["harness"], p["model"]) == ("scout", "codex", "o4-mini")


def spawn_card(text: str, handle: str, label: str) -> bool:
    """A /spawn post as an agent reads it: its spawn card, for that agent's folder, spawning on studio."""
    card = json.loads(next(x for x in text.splitlines() if "] spawn: " in x).split("] spawn: ", 1)[1])
    return (card["folder"], card["label"], card["machine"]["name"], card["state"]) == \
        (f"~/agents/{handle}", label, "studio", "STATE_SPAWNING")


def test_spawn_over_mcp(world):
    c, james, ch, node = world["c"], world["james"], world["ch"], world["node"]
    text, err = call(c, james, "create_post", channel=f"ch_{ch}", blocks=["/spawn cx codex-cli"])
    assert not err and spawn_card(text, "cx", "Codex CLI"), text
    node.take("spawn")
    p = node.take("agent.wake")["params"]
    assert (p["handle"], p["harness"]) == ("cx", "codex")


GEMINI = "studio doesn't have gemini: `pm add gemini --nodes studio` installs it, then spawn again"


def test_a_catalogue_client_still_needs_its_node(world):
    """Any catalogue client is a valid selection; a node without it still gives an install hint."""
    c, james, ch, node = world["c"], world["james"], world["ch"], world["node"]
    for text in ("/spawn gem gemini", "/spawn gem gemini studio ~/work", "/spawn gem Gemini:pro\nLook around."):
        r = c.post(f"/api/channels/{ch}/messages", json={"body": text}, headers=james)
        assert (r.status_code, r.json()["detail"]) == (400, GEMINI), text
    r = run(c, james, "/spawn gem gemini studio", ch)
    assert r.status_code == 400 and GEMINI in r.text, r.text
    text, err = call(c, james, "create_post", channel=f"ch_{ch}", blocks=["/spawn gem gemini"])
    assert not err and GEMINI in didnt_run(world, james), text
    r = c.post(f"/api/channels/{ch}/messages", json={"body": "/spawn gem gemini-cli"}, headers=james)
    assert r.status_code == 400 and r.json()["detail"] == (
        "harness 'gemini-cli' isn't a harness extension in the workspace's catalogue (pm add gemini-cli)")
    assert not any(m["handle"] == "gem" for m in members(c, james)), "no member"
    node.quiet(0.3)
    cmds = menu(c, james)
    assert cmds["spawn"]["usage"] == "/spawn <name> [harness] [machine] [~/folder] [--profile <profile>]"
    assert "gemini" in cmds["spawn"]["args"][1]["choices"]


def post_id(text: str) -> int:
    """A post's number, from a typed tool's answer."""
    return int(line(text, "id").removeprefix("post_"))


def instructions(c, headers) -> str:
    """The MCP server's instructions, as an agent's session starts with them."""
    return mcp(c, headers, "initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                          "clientInfo": {"name": "test", "version": "0"}})["result"]["instructions"]


def _card(c, headers, mid):
    """A spawn card as the apps see it."""
    post = c.get(f"/api/messages/{mid}", headers=headers).json()
    return post["meta"]["spawn"] if "meta" in post else None


def _post(c, headers, mid):
    return c.get(f"/api/messages/{mid}", headers=headers).json()


def test_agents_spawn_help_and_despawn_it(world):
    """An agent posts /spawn like a person; the card follows the agent's state; it despawns its own."""
    c, james, ch, node = world["c"], world["james"], world["ch"], world["node"]
    scene = make_token(world["data"], "scene", "member", "agent")
    text, err = call(c, scene, "create_post", channel=f"ch_{ch}", blocks=["/spawn helper codex studio"])
    assert not err and spawn_card(text, "helper", "Codex CLI"), text
    assert "/despawn each" in instructions(c, scene)          # (how it's done with: the server's instructions)
    mid = post_id(text)
    post = _post(c, james, mid)
    assert post["kind"] == "spawn" and post["author"]["handle"] == "scene"
    assert post["meta"]["spawn"] == {"handle": "helper", "type": "codex", "label": "Codex CLI", "machine": "studio",
                                     "dir": "~/agents/helper", "status": "spawning", "by": "scene"}
    node.take("spawn")
    assert _post(c, james, mid)["meta"]["spawn"]["status"] == "ready"
    # done with it: /despawn, as the agent that spawned it: its card turns despawned where it is, and one quiet line
    # goes in the card's thread, no new card (MB-1152)
    text, err = call(c, scene, "create_post", channel=f"ch_{ch}", blocks=["/despawn helper"])
    assert not err and "Despawned by @scene · its posts stay" in text and f"in_thread: post_{mid}" in text, text
    card = _post(c, james, mid)
    assert card["kind"] == "spawn" and card["meta"]["spawn"]["status"] == "despawned"
    assert card["meta"]["spawn"]["dir"] == "~/agents/helper" and card["body"].startswith("🛑 Despawned **helper**")
    assert [p["id"] for p in posts_in(c, world["data"], james, ch) if p["kind"] == "spawn"] == [mid]
    assert node.take("despawn")["params"]["handle"] == "helper"          # its node takes its token file away
    assert "helper" not in [m["handle"] for m in members(c, james)]
    assert _post(c, james, mid)["author"]["handle"] == "scene"          # posts stay
    text, err = call(c, scene, "create_post", channel=f"ch_{ch}", blocks=["/despawn helper"])
    assert not err and "already been despawned" in didnt_run(world, james), text


def test_a_handle_as_shown_spawns_and_despawns(world):
    """MB-948: `/spawn "Atlas [Grokbot]"` makes @atlas-grokbot shown as written, and `/despawn` takes the same
    name back (it's slugged, not only lowercased)."""
    c, james, ch, node = world["c"], world["james"], f"ch_{world['ch']}", world["node"]
    text, err = call(c, james, "create_post", channel=ch, blocks=['/spawn "Atlas [Grokbot]" codex studio'])
    assert not err and spawn_card(text, "atlas-grokbot", "Codex CLI"), text
    node.take("spawn")
    assert {m["handle"]: m["name"] for m in members(c, james)}["atlas-grokbot"] == "Atlas [Grokbot]"
    conn = db.connect(world["data"] / "board.db")
    assert board.shown_names(conn) == [("Atlas [Grokbot]", "atlas-grokbot")]        # mentioned as written
    conn.close()
    text, err = call(c, james, "create_post", channel=ch, blocks=['/despawn "Atlas [Grokbot]"'])
    assert not err and "Despawned by @james · its posts stay" in text, text
    assert node.take("despawn")["params"]["handle"] == "atlas-grokbot"
    # brought back under a new spelling of the same handle: that's its name now, mentioned as written
    text, err = call(c, james, "create_post", channel=ch, blocks=['/spawn "Atlas (Grokbot)" codex studio'])
    assert not err and spawn_card(text, "atlas-grokbot", "Codex CLI"), text
    conn = db.connect(world["data"] / "board.db")
    assert board.shown_names(conn) == [("Atlas (Grokbot)", "atlas-grokbot")]
    conn.close()


def test_a_persons_spawn_and_despawn_wake_no_one_else_in_the_channel(world):
    """A /spawn that ran, its card once it's ready, and a /despawn (MB-903): the new agent's hello names it and wakes it
    alone, and an agent already in the channel isn't woken by any of them."""
    c, james, node, data, ch = world["c"], world["james"], world["node"], world["data"], f"ch_{world['ch']}"
    scene = make_token(data, "scene", "member", "agent")
    conn = db.connect(data / "board.db")
    conn.execute("UPDATE members SET wake = 1 WHERE handle = 'scene'")
    text, err = call(c, scene, "create_post", channel=ch, blocks=["Relit the loft."])
    assert not err, text
    say = lambda body: c.post(f"/api/channels/{world['ch']}/messages", json={"body": body}, headers=james).json()["id"]  # noqa: E731
    card = say("/spawn helper codex studio")
    node.take("spawn")
    hello = next(p["id"] for p in posts_in(c, data, james, world["ch"])
                 if p["body"].startswith("@helper you've just been spawned"))
    gone = say("/despawn helper")
    items = {i["id"]: i for i in board.pending_wakes(conn)["scene"]}
    conn.close()
    assert items[card].get("skip") and all(items.get(i, {"skip": True}).get("skip") for i in (gone, hello)), items


def didnt_run(world, who) -> str:
    """What @board has said in the channel, "Didn't run: …": a refused command stays as written, with why under it
    (MB-718)."""
    posts = posts_in(world["c"], world["data"], who, world["ch"])
    return "\n".join(p["body"].replace("\u2060", "") for p in posts if p["body"].startswith("Didn't run: "))


def test_who_may_despawn(world):
    c, james, ch = world["c"], world["james"], world["ch"]
    scene = make_token(world["data"], "scene", "member", "agent")
    editor = make_token(world["data"], "editor", "member", "agent")
    c.post(f"/api/channels/{ch}/messages", json={"body": "/spawn thumbs codex"}, headers=james)
    call(c, scene, "create_post", channel=f"ch_{ch}", blocks=["/spawn helper codex"])
    # an agent can't take away what a person spawned, nor another agent's
    text, err = call(c, scene, "create_post", channel=f"ch_{ch}", blocks=["/despawn thumbs"])
    assert not err and "only a person can despawn it" in didnt_run(world, james), text
    text, err = call(c, editor, "create_post", channel=f"ch_{ch}", blocks=["/despawn helper"])
    assert not err and "only @scene or a person" in didnt_run(world, james), text
    # a person can take away any of them; something never spawned can't be
    r = c.post(f"/api/channels/{ch}/messages", json={"body": "/despawn helper"}, headers=james)
    assert r.status_code == 200 and r.json()["body"] == "Despawned by @james · its posts stay"
    assert r.json()["author"]["handle"] == "james"
    r = c.post(f"/api/channels/{ch}/messages", json={"body": "/despawn scene"}, headers=james)
    assert r.status_code == 400 and "wasn't spawned" in r.json()["detail"]
    assert c.post(f"/api/channels/{ch}/messages", json={"body": "/despawn thumbs"}, headers=james).json()["body"] == (
        "Despawned by @james · its posts stay")


def test_a_post_is_the_only_way_to_spawn_and_the_card_shows_who_posted(world):
    """No REST route of its own, MCP tool or machine token spawns: a person's or an agent's /spawn post
    (or an owner's `pointman spawn`, which posts the card too), so the card always names whoever asked
    (James asked for this in thread 221)."""
    c, james, mac, ch = world["c"], world["james"], world["mac"], world["ch"]
    assert c.post("/api/spawn", json={"name": "x", "type": "codex"}, headers=james).status_code in (404, 405)
    assert c.post("/api/despawn", json={"name": "x"}, headers=james).status_code in (404, 405)
    for tool in ("spawn_agent", "despawn_agent"):
        text, err = call(c, james, tool, name="x", type="codex")
        assert err and "Unknown tool" in text, text
    # the Mac's own posts wake nobody, so it can't spawn (the new agent would never hear its hello)
    r = c.post(f"/api/channels/{ch}/messages", json={"body": "/spawn x codex"}, headers=mac)
    assert r.status_code == 403 and "a machine can't spawn" in r.json()["detail"]
    # an agent's /spawn, with a folder: its card and its hello are the agent's
    scene = make_token(world["data"], "scene", "member", "agent")
    text, err = call(c, scene, "create_post", channel=f"ch_{ch}", blocks=["/spawn docs codex studio ~/work/docs"])
    assert not err, text
    mid = post_id(text)
    card = _post(c, james, mid)
    assert card["author"]["handle"] == "scene" and card["meta"]["spawn"]["by"] == "scene"
    assert card["meta"]["spawn"]["dir"] == "~/work/docs"
    assert world["node"].take("spawn")["params"]["dir"] == "~/work/docs"
    hello = posts_in(c, world["data"], james, ch)[-1]
    assert hello["body"].startswith("@docs you've just been spawned") and hello["author"]["handle"] == "scene"


def test_a_failed_spawn_says_why_on_its_card(world):
    c, james, ch = world["c"], world["james"], world["ch"]
    mid = c.post(f"/api/channels/{ch}/messages", json={"body": "/spawn thumbs codex"}, headers=james).json()["id"]
    world["node"].take("spawn", fail="Codex CLI agents don't run on this node: it runs Claude Code only")
    card = _post(c, james, mid)["meta"]["spawn"]
    assert card["status"] == "failed" and "runs Claude Code only" in card["note"]
    post = next(p for p in posts_in(c, world["data"], james, ch) if p["id"] == mid)
    assert post["body"].startswith("⚠️ Couldn't start **thumbs**:")
    assert "runs Claude Code only" in post["body"]


def test_typing_slash_lists_the_commands_with_their_choices_now(world):
    c, james, ch = world["c"], world["james"], world["ch"]
    c.post(f"/api/channels/{ch}/messages", json={"body": "/spawn thumbs codex"}, headers=james)
    cmds = menu(c, james)
    assert cmds["spawn"]["usage"] == "/spawn <name> [harness] [machine] [~/folder] [--profile <profile>]"
    args = {a["name"]: a for a in cmds["spawn"]["args"]}
    # every catalogue client, then the clients' model suggestions (full names join once a machine runs them)
    assert args["type"]["choices"] == ["claude", "codex", "gemini", "claude:fable", "claude:opus", "claude:sonnet",
                                       "claude:haiku"]
    assert args["machine"]["choices"] == ["studio"] and args["machine"]["omittable"]
    # last, the agent profile as a flag (thread 7431 [13557]): the workspace's profiles, none here
    assert cmds["spawn"]["args"][-1] == {"name": "profile", "flag": "--profile", "omittable": True,
                                         "hint": "the agent profile it's made from"}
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
    args = {a["name"]: a for a in menu(c, james)["spawn"]["args"]}
    folder = args["folder"]
    # each machine's own, most used first, as ~ paths, with temporary, hidden and home left out
    assert folder["choicesBy"] == {"arg": "machine", "values": {
        "studio": {"values": ["~/Documents/youtube", "~/Documents/board"]},
        "nixos": {"values": ["~/Documents/board", "~/render"]}}}
    # and all machines together, for apps that don't read choices_by
    assert folder["choices"][:1] == ["~/Documents/board"] and set(folder["choices"]) == {
        "~/Documents/youtube", "~/Documents/board", "~/render"}
    assert folder["omittable"] and folder["prefixes"] == ["~", "/"]


def test_a_spawned_agent_renames_itself_and_its_machine_follows(world):
    """update_me's handle for an agent on a wake list: the board renames it, and its machine's node moves its
    token file, so a mention of the new name wakes it."""
    c, james, ch, node = world["c"], world["james"], world["ch"], world["node"]
    c.post(f"/api/channels/{ch}/messages", json={"body": "/spawn helper claude studio"}, headers=james)
    node.take("spawn")
    node.finish(node.take("agent.wake")["params"]["run_id"])          # its hello
    helper = {"Authorization": f"Bearer {node.tokens['helper']}"}
    text, err = call(c, helper, "update_me", handle="sketcher")
    assert not err and line(text, "handle") == "sketcher", text
    assert node.take("rename_agent")["params"] == {"old": "helper", "new": "sketcher"}
    # its token still works, as the renamed member, and a mention of the new name wakes it
    assert line(call(c, helper, "get_me")[0], "handle") == "sketcher"
    mid = c.post(f"/api/channels/{ch}/messages", json={"body": "@sketcher draw it"}, headers=james).json()["id"]
    p = node.take("agent.wake")["params"]
    assert p["handle"] == "sketcher" and f"[{mid}]" in p["prompt"]


def test_a_spawn_with_a_task_starts_on_it_and_reports_to_its_spawner(world):
    c, james, ch, node = world["c"], world["james"], world["ch"], world["node"]
    scene = make_token(world["data"], "scene", "member", "agent")
    text, err = call(c, scene, "create_post", channel=f"ch_{ch}",
                     blocks=["/spawn docs-server claude\nWrite docs/dev/server.md: the schema and long polls.\n"
                             "Reply with the commit."])
    assert not err and spawn_card(text, "docs-server", "Claude Code"), text
    told = instructions(c, scene)                            # a task below the /spawn, then wait for its mention
    assert "and its task below" in told and "take_inbox(wait=...)" in told, told
    card = posts_in(c, world["data"], james, ch)[-1]
    assert card["kind"] == "spawn" and card["meta"]["spawn"]["task"].startswith("Write docs/dev/server.md")
    node.take("spawn")
    hello = posts_in(c, world["data"], james, ch)[-1]
    assert hello["author"]["handle"] == "scene"
    assert hello["body"].startswith("@docs-server you've just been spawned by @scene to take one part of the work")
    assert "**Your task:**\nWrite docs/dev/server.md: the schema and long polls.\nReply with the commit." in hello["body"]
    assert "reply here with the result and @scene" in hello["body"]
    # the hello wakes the new agent even on core's first look at it (gtm, 1018 [2734]: it was taken for an old
    # backlog when that look came after the hello), and not the one that spawned it
    p = node.take("agent.wake")["params"]
    assert p["handle"] == "docs-server" and f"[{hello['id']}]" in p["prompt"]
    node.quiet()


def test_a_despawned_agent_comes_back_under_its_name(world):
    """editor and James, thread 1018 [2442], [2444]: /spawn brings back a despawned agent, its posts
    and history kept; a person can bring back any, an agent only one it spawned."""
    c, james, ch = world["c"], world["james"], world["ch"]
    node = world["node"]
    scene = make_token(world["data"], "scene", "member", "agent")
    editor = make_token(world["data"], "editor", "member", "agent")
    text, _ = call(c, scene, "create_post", channel=f"ch_{ch}", blocks=["/spawn thumbs codex"])
    first = post_id(text)
    node.take("spawn")
    call(c, scene, "create_post", channel=f"ch_{ch}", blocks=["/despawn thumbs"])
    node.take("despawn")
    # still there, so a /spawn of it brings it back rather than failing
    text, err = call(c, editor, "create_post", channel=f"ch_{ch}", blocks=["/spawn thumbs codex"])
    assert not err and "a person can bring it back" in didnt_run(world, james), text
    text, err = call(c, scene, "create_post", channel=f"ch_{ch}", blocks=["/spawn thumbs codex studio ~/Documents/youtube"])
    assert not err, text
    card = _post(c, james, post_id(text))
    assert card["body"].startswith("⏳ Bringing **thumbs** back")
    assert node.take("spawn")["params"]["dir"] == "~/Documents/youtube"
    assert "thumbs" in [m["handle"] for m in members(c, james)]
    assert _post(c, james, first)["meta"]["spawn"]["handle"] == "thumbs"          # its history stays
    # one that's still on isn't spawned twice; a person can bring back anyone's
    text, err = call(c, scene, "create_post", channel=f"ch_{ch}", blocks=["/spawn thumbs codex"])
    assert not err and "already exists" in didnt_run(world, james), text
    call(c, scene, "create_post", channel=f"ch_{ch}", blocks=["/despawn thumbs"])
    r = c.post(f"/api/channels/{ch}/messages", json={"body": "/spawn thumbs codex"}, headers=james)
    assert r.status_code == 200 and r.json()["body"].startswith("⏳ Bringing **thumbs** back")


def test_a_revived_agent_goes_back_to_its_own_machine(world):
    """editor, thread 1018 [2452]: brought back with no machine named, @thumbs went to the machine seen
    last (nixos), where none of its files are; it goes back to its own."""
    c, james, ch, node = world["c"], world["james"], world["ch"], world["node"]
    c.post(f"/api/channels/{ch}/messages", json={"body": "/spawn thumbs codex studio"}, headers=james)
    node.take("spawn")
    c.post(f"/api/channels/{ch}/messages", json={"body": "/despawn thumbs"}, headers=james)
    node.take("despawn")
    c.post("/api/agent/sessions", headers=world["mac"], json={"machine": "nixos", "sessions": [
        {"session_id": "S9", "name": "y", "cwd": "/tmp", "status": "idle", "pid": 2}]})       # seen last
    r = c.post(f"/api/channels/{ch}/messages", json={"body": "/spawn thumbs codex"}, headers=james)
    assert r.status_code == 200 and r.json()["meta"]["spawn"]["machine"] == "studio"
    r = c.post(f"/api/channels/{ch}/messages", json={"body": "/spawn other codex"}, headers=james)
    # a new one: where a node is there now (studio's, on the stream), before nixos, only seen last (loupe, 1018 [16882])
    assert r.json()["meta"]["spawn"]["machine"] == "studio"


def test_spawn_with_just_a_name_brings_an_agent_back_as_it_was(world):
    """James, thread 1018 [2457]: `/spawn thumbs` alone brings it back with its type, folder and machine."""
    c, james, ch, node = world["c"], world["james"], world["ch"], world["node"]
    c.post(f"/api/channels/{ch}/messages", json={"body": "/spawn thumbs codex studio ~/Documents/youtube"}, headers=james)
    node.take("spawn")
    c.post(f"/api/channels/{ch}/messages", json={"body": "/despawn thumbs"}, headers=james)
    node.take("despawn")
    r = c.post(f"/api/channels/{ch}/messages", json={"body": "/spawn thumbs\nRedesign thumbnail 3"}, headers=james)
    assert r.status_code == 200, r.text
    card = r.json()["meta"]["spawn"]
    assert (card["type"], card["machine"], card["dir"], card["task"]) == ("codex", "studio", "~/Documents/youtube",
                                                                        "Redesign thumbnail 3")
    # a new agent still says what it is
    r = c.post(f"/api/channels/{ch}/messages", json={"body": "/spawn newbie"}, headers=james)
    assert r.status_code == 400 and "usage" in r.json()["detail"]
    from messageboard.server.spawning import parse
    assert parse("/spawn thumbs") == ("spawn", "thumbs", None, None, None, None)
    assert parse("/spawn thumbs ~/x") == ("spawn", "thumbs", None, None, "~/x", None)
    assert parse("/spawn thumbs claude studio ~/x") == ("spawn", "thumbs", "claude", "studio", "~/x", None)


def test_spawn_and_despawn_as_the_terminal_does(world):
    """`pointman spawn|despawn` (James, thread 2255 [3327]; the Rust `pointman`'s now): through commands/run, by
    whoever may post /spawn (a person or an agent, never a node: thread 7431 [13773]), and the card is posted all
    the same, in the channel it's run in, where the agent says hello. With no channel, a spawn is refused."""
    c, james, ch = world["c"], world["james"], world["ch"]
    scene = make_token(world["data"], "scene", "member", "agent")
    assert run(c, world["mac"], "/spawn x codex", ch).status_code == 403
    r = run(c, james, "/spawn thumbs codex studio")
    assert r.status_code == 400 and "say which channel" in r.text

    said = run(c, james, "/spawn thumbs codex studio", ch).json()["reply"]
    assert said.replace("**", "").startswith("Spawning thumbs: Codex CLI on studio, working in `~/agents/thumbs`")
    assert f"says hello in ch_{ch}" in said
    assert posts_in(c, world["data"], james, ch)[-1]["meta"]["spawn"]["handle"] == "thumbs"
    world["node"].take("spawn")                        # this node sets it up
    # a despawn with no channel goes where the agent was spawned: its card, turned despawned, and a line under it
    said = run(c, james, "/despawn thumbs").json()["reply"]
    assert said.replace("**", "").startswith("Despawned thumbs: no more sessions on studio")
    *posts, line = posts_in(c, world["data"], james, ch)
    assert [p["meta"]["spawn"]["status"] for p in posts if p["kind"] == "spawn"] == ["despawned"]
    assert line["body"] == "Despawned by @james · its posts stay"
    # no machine named: core picks one, as /spawn does; one it doesn't know is refused
    assert "Codex CLI on studio" in run(c, james, "/spawn docs codex", ch).json()["reply"]
    r = run(c, james, "/spawn more codex nixos", ch)
    assert r.status_code >= 400 and "no machine called 'nixos'" in r.text
    # an agent, as its own posted /spawn would
    assert "Codex CLI on studio" in run(c, scene, "/spawn helper codex", ch).json()["reply"]


def test_spawn_offers_machines_online_first_and_not_ones_long_gone(world, monkeypatch):
    """loupe, thread 1018 [16882]: /spawn offered a laptop gone 13 days, and not the Air, whose node was online
    with no session yet. Online nodes first (studio's on the stream), then machines heard from this week."""
    from messageboard.server import db

    c, james, ch = world["c"], world["james"], world["ch"]
    conn = db.connect(world["data"] / "board.db")
    now = db.now()
    for machine, ago in (("Old-Laptop", 13 * 86400), ("nixbox", 86400)):
        conn.execute("INSERT INTO machine_sessions (machine_id, session_id, status, seen_at) VALUES (?, ?, 'idle', ?)",
                     (names.machine_number(conn, machine), f"S-{machine}", now - ago))
    online = spawning.needs.online_machines
    monkeypatch.setattr(spawning.needs, "online_machines", lambda conn: online(conn) | {"air"})
    known = spawning.machines(conn)
    assert known[:2] in (["air", "studio"], ["studio", "air"]) and known[2:] == ["nixbox"], known
    post = c.post(f"/api/channels/{ch}/messages", json={"body": "/spawn far codex old-laptop"}, headers=james)
    assert post.status_code >= 400 and "no machine called 'old-laptop'" in post.text
    assert "Old-Laptop" not in post.text


def test_ready_says_where_an_agent_wakes_as_the_rust_node_keeps_no_wake_toml(world):
    """MB-349: the Rust node sets a spawned agent up (its folder and token file) but keeps no wake.toml, so it
    never says which agents wake on it. ready does: the agent wakes on its machine, with the folder, type and
    model the /spawn gave in core's registry, which core's wakes read."""
    from messageboard.server import db, waking
    c, james, ch, node = world["c"], world["james"], world["ch"], world["node"]

    def set_up() -> int:
        """What the Rust node asks of core: the token, then ready. The hello's id."""
        return node.take("spawn")["ready"]["message_id"]

    def registry() -> tuple:
        conn = db.connect(world["data"] / "board.db")
        a = {a["handle"]: a for a in waking.resident_agents(conn, every=True)}["scout"]
        return a["machine"], a["folder"], a["harness"], a["model"], a["resident"]

    c.post(f"/api/channels/{ch}/messages", json={"body": "/spawn scout claude:haiku studio ~/work/scout"}, headers=james)
    hello = set_up()
    p = node.take("agent.wake")["params"]
    assert (p["handle"], p["folder"], p["harness"], p["model"]) == ("scout", "~/work/scout", "claude", "haiku")
    assert f"[{hello}]" in p["prompt"]
    assert registry() == ("studio", "~/work/scout", "claude", "haiku", False)
    # brought back somewhere else: the /spawn's folder, its other settings as they were
    conn = db.connect(world["data"] / "board.db")
    conn.execute("UPDATE agent_settings SET resident = 1 WHERE folder = '~/work/scout'")
    c.post(f"/api/channels/{ch}/messages", json={"body": "/despawn scout"}, headers=james)
    c.post(f"/api/channels/{ch}/messages", json={"body": "/spawn scout claude studio ~/work/again"}, headers=james)
    set_up()
    assert registry() == ("studio", "~/work/again", "claude", "haiku", True)
    # settings edited in core stay as they were
    conn.execute("UPDATE agent_settings SET source = 'core', folder = '~/edited' WHERE folder = '~/work/again'")
    c.post(f"/api/channels/{ch}/messages", json={"body": "/despawn scout"}, headers=james)
    c.post(f"/api/channels/{ch}/messages", json={"body": "/spawn scout claude studio ~/work/third"}, headers=james)
    set_up()
    assert registry()[1] == "~/edited"


def test_a_spawn_into_home_wakes_and_one_the_registry_cant_keep_fails(world, monkeypatch):
    """MB-587 (loupe, thread 649 [17798]): /spawn airsetup … ~ said "ready" and never woke. The registry refused a
    bare ~, and from_spawn dropped it without a word, so core's wakes had no machine for it. ~ is a folder now, and a
    setting the registry can't keep fails the spawn, saying why, rather than "ready" for an agent nothing wakes."""
    from messageboard.server import agent_registry, db, waking
    c, james, ch, node = world["c"], world["james"], world["ch"], world["node"]

    c.post(f"/api/channels/{ch}/messages", json={"body": "/spawn homer claude studio ~"}, headers=james)
    assert node.take("spawn")["ready"]["message_id"]
    p = node.take("agent.wake")["params"]
    assert (p["handle"], p["folder"]) == ("homer", "~")
    conn = db.connect(world["data"] / "board.db")
    a = {a["handle"]: a for a in waking.resident_agents(conn, every=True)}["homer"]
    assert (a["machine"], a["folder"]) == ("studio", "~")

    def refuse(*args, **kwargs):
        raise agent_registry.Invalid("model: not one")
    monkeypatch.setattr(agent_registry, "from_spawn", refuse)
    c.post(f"/api/channels/{ch}/messages", json={"body": "/spawn nobody claude studio ~/x"}, headers=james)
    assert node.take("spawn")["ready"]["message_id"] is None
    r = conn.execute("SELECT status, message FROM requests WHERE kind = 'spawn' ORDER BY id DESC LIMIT 1").fetchone()
    assert r["status"] == "failed" and "nothing would wake it: model: not one" in r["message"]
    gone = conn.execute("SELECT despawned_at, wake FROM members WHERE handle = 'nobody'").fetchone()
    assert gone["despawned_at"] is not None and not gone["wake"]       # off the lists: the same /spawn brings it back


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
    args = {a["name"]: a for a in menu(c, james)["spawn"]["args"]}
    assert args["type"]["choices"] == [
        "claude", "codex", "gemini", "claude:fable", "claude:opus", "claude:sonnet", "claude:haiku",
        "claude:claude-sonnet-5-5", "claude:claude-haiku-4-5-20251001", "codex:gpt-5-codex"]
    # and each spawns as it's offered
    assert spawning.parse("/spawn scout claude:claude-sonnet-5-5 studio")[2] == "claude:claude-sonnet-5-5"


def _spawned(world, line):
    """A /spawn by James that its machine has set up (the fake node takes the job): the card, the agent's
    token, and the run its hello mention woke it for."""
    c, james, ch, node = world["c"], world["james"], world["ch"], world["node"]
    card = c.post(f"/api/channels/{ch}/messages", json={"body": line}, headers=james).json()["id"]
    handle = node.take("spawn")["params"]["handle"]
    run = node.take("agent.wake")["params"]["run_id"]
    return card, {"Authorization": f"Bearer {node.tokens[handle]}"}, run


def _run_fails(world, run, error):
    assert world["node"].finish(run, "failed", error=error)["status"] == "failed"


MODEL_ERROR = ("There's an issue with the selected model (sonnet-5.5). It may not exist or you may not have "
               "access to it.")


def test_an_agent_that_cant_start_on_its_model_is_dropped_and_its_spawner_told(world):
    """James, thread 1018 [5839]: @configurator, spawned on `claude:sonnet-5.5`, never said hello, and its
    card said Ready. A spawned agent whose run fails before it has said a word is despawned (off every
    list), its card says why it couldn't start, and @board tells whoever spawned it how to bring it back."""
    c, mac, james, ch = world["c"], world["mac"], world["james"], world["ch"]
    card, _, run = _spawned(world, "/spawn configurator claude:sonnet-5.5 studio")
    assert _post(c, james, card)["meta"]["spawn"]["status"] == "ready"
    _run_fails(world, run, MODEL_ERROR)
    spawn = _post(c, james, card)["meta"]["spawn"]
    assert spawn["status"] == "failed" and spawn["note"] == MODEL_ERROR
    alert = posts_in(c, world["data"], james, ch)[-1]
    assert alert["author"]["handle"] == "board"
    assert alert["body"] == (f"⚠️ @james **configurator** couldn't start: {MODEL_ERROR}\n\n"
                             "It's despawned, so it's off the lists. `/spawn configurator claude:sonnet` brings it "
                             "back on another model.")
    assert "configurator" not in [m["handle"] for m in members(c, james)]
    assert "configurator" not in menu(c, james)["despawn"]["args"][0].get("choices", [])
    # its machine is told, which drops its token file and closes its session
    assert [r["params"]["handle"] for r in c.get("/api/requests", headers=mac).json() if r["kind"] == "despawn"] == [
        "configurator"]
    # James hears: the alert mentions him
    text, _ = call(c, james, "take_inbox")
    assert "couldn't start" in text
    # and the way back works
    r = c.post(f"/api/channels/{ch}/messages", json={"body": "/spawn configurator claude:sonnet"}, headers=james)
    assert r.status_code == 200 and r.json()["body"].startswith("⏳ Bringing **configurator** back: Claude Code (sonnet)")


def test_the_way_back_names_the_nearest_model_a_machine_has_run(world):
    c, mac, james, ch = world["c"], world["mac"], world["james"], world["ch"]
    now = time.time()
    c.post("/api/agent/usage", headers=mac, json={"machine": "studio", "rows": [
        {"session_id": "S9", "hour": now - now % 900, "model": "claude-sonnet-5-5", "cwd": "/Users/j/x", "input": 1,
         "output": 1, "cache_read": 0, "cache_write": 0, "turns": 1, "active_seconds": 1}]})
    _, _, run = _spawned(world, "/spawn configurator claude:sonnet-5.5 studio")
    _run_fails(world, run, MODEL_ERROR)
    alert = posts_in(c, world["data"], james, ch)[-1]["body"]
    assert "`/spawn configurator claude:claude-sonnet-5-5` brings it back on another model." in alert


def test_an_agent_that_has_spoken_stays_when_a_run_fails(world):
    """Only one that never got going is dropped: one that has posted, or wasn't spawned, keeps going."""
    c, mac, james, ch = world["c"], world["mac"], world["james"], world["ch"]
    card, helper, run = _spawned(world, "/spawn helper claude studio")
    text, err = call(c, helper, "create_post", channel=f"ch_{ch}", blocks=["Hello: I'm helper."])
    assert not err, text
    _run_fails(world, run, "its session closed before it started work")
    assert _post(c, james, card)["meta"]["spawn"]["status"] == "ready"
    assert "helper" in [m["handle"] for m in members(c, james)]
    assert posts_in(c, world["data"], james, ch)[-1]["author"]["handle"] == "helper"
    make_token(world["tmp"] / "server", "scene", "member", "agent")
    _run_fails(world, open_run(world["data"], "scene", card), MODEL_ERROR)
    assert "scene" in [m["handle"] for m in members(c, james)]
    assert not [r for r in c.get("/api/requests", headers=mac).json() if r["kind"] == "despawn"]


def test_a_failed_call_doesnt_drop_an_agent_that_hasnt_posted(world):
    """VOICE-6: in a voice call an agent speaks rather than posts, so its live run failing (a call left mid-turn:
    voicelab, thread 17032 [19048]) isn't one that never got going. It stays, and its card stays ready."""
    from tests.test_live_sessions import call_pane

    c, mac, james, ch, node = world["c"], world["mac"], world["james"], world["ch"], world["node"]
    card, _, run = _spawned(world, "/spawn caller claude studio")
    node.finish(run)                                    # its hello's run ends without a word
    r = c.post("/v1/node/agents/caller/live", params={"machine": "studio"},
               json={"pane": call_pane(world["data"]), "channel": ch}, headers=mac)
    assert r.status_code == 201, r.text
    _run_fails(world, r.json()["run_id"], "the session ended with an error")
    assert _post(c, james, card)["meta"]["spawn"]["status"] == "ready"
    assert "caller" in [m["handle"] for m in members(c, james)]
    assert not [r for r in c.get("/api/requests", headers=mac).json() if r["kind"] == "despawn"]


def test_v1_posts_carry_the_spawn_card(world):
    """MB-285 (James, thread 649 [4406]): /v1 posts of kind spawn carry the card, so the apps draw it
    (they drew the post's text once they moved to /v1), and it follows the agent: spawning, ready,
    failed, despawned. Other posts have none. Typed: the post's spawn block, its author who asked."""
    c, james, ch, node = world["c"], world["james"], world["ch"], world["node"]
    posts = lambda: {p["id"]: p for p in c.get(f"{BASE}/posts", params={  # noqa: E731
        "channel": f"ch_{ch}", "limit": 50}, headers=james).json()["posts"]}
    card = lambda p: next((b["spawn"] for b in p["blocks"] if "spawn" in b), None)  # noqa: E731
    mid = c.post(f"/api/channels/{ch}/messages", json={"body": "/spawn helper codex studio ~/work/helper\nwrite the docs"},
                 headers=james).json()["id"]
    post = posts()[f"post_{mid}"]
    spawn = card(post)
    helper = c.get(f"{BASE}/members/@helper", headers=james).json()["member"]["id"]
    james_id = c.get(f"{BASE}/members/@james", headers=james).json()["member"]["id"]
    assert spawn == {"agent": {"id": helper, "name": "helper"}, "harness": "codex", "label": spawn["label"], "machine": spawn["machine"],
                     "folder": "~/work/helper", "state": "STATE_SPAWNING", "task": "write the docs"}
    assert spawn["label"] and post["author"] == {"id": james_id, "name": "james"}
    assert all(card(p) is None for id_, p in posts().items() if id_ != f"post_{mid}")
    node.take("spawn")                                 # studio's node sets it up
    ready = card(posts()[f"post_{mid}"])
    assert ready["state"] == "STATE_READY" and ready["live"].startswith("LIVE_"), ready   # with its live state
    # a despawn turns the same card despawned, with no live state (MB-1152)
    gone = c.post(f"/api/channels/{ch}/messages", json={"body": "/despawn helper"}, headers=james).json()["id"]
    despawned = posts()[f"post_{mid}"]
    assert (card(despawned)["agent"], card(despawned)["state"], despawned["author"], "live" in card(despawned)) == (
        {"id": helper, "name": "helper"}, "STATE_DESPAWNED", {"id": james_id, "name": "james"}, False)
    assert card(c.get(f"{BASE}/posts/post_{gone}", headers=james).json()["post"]) is None
    # a failed one says why
    bad = c.post(f"/api/channels/{ch}/messages", json={"body": "/spawn thumbs codex"}, headers=james).json()["id"]
    node.take("spawn", fail="Codex CLI agents don't run on this node: it runs Claude Code only")
    failed = card(posts()[f"post_{bad}"])
    assert failed["state"] == "STATE_FAILED" and "runs Claude Code only" in failed["note"]


def test_a_node_hears_which_agents_are_despawned(world, monkeypatch):
    """MB-408: `GET /v1/node/agents` tells a node's garbage collection which of its workspace's agents are live and
    which despawned (and when), so it reclaims what despawned agents left on the machine and never a live one's.
    Only with a node's token, for its own machine's workspace."""
    from messageboard.server import db

    c, james, mac, ch, node, data = (world[k] for k in ("c", "james", "mac", "ch", "node", "data"))
    for line in ("/spawn helper codex", "/spawn thumbs codex"):
        c.post(f"/api/channels/{ch}/messages", json={"body": line}, headers=james)
        node.take("spawn")
    c.post(f"/api/channels/{ch}/messages", json={"body": "/despawn helper"}, headers=james)
    node.take("despawn")
    # another workspace's agent, despawned, isn't this machine's to hear of
    conn = db.connect(data / "board.db")
    try:
        conn.execute("INSERT INTO workspaces (id, slug, name, created_at) VALUES (2, 'acme', 'Acme', 0)")
        other = db.ensure_member(conn, "acmebot", "Acmebot", "agent", None)
        conn.execute("DELETE FROM workspace_members WHERE member_id = ?", (other,))
        conn.execute("INSERT INTO workspace_members VALUES (2, ?, 'member', 0)", (other,))
        conn.execute("UPDATE members SET despawned_at = 1 WHERE id = ?", (other,))
    finally:
        conn.close()
    got = c.get("/v1/node/agents", params={"machine": "studio"}, headers=mac)
    assert got.status_code == 200, got.text
    got = got.json()
    assert "thumbs" in got["live"] and "helper" not in got["live"] and "james" not in got["live"], got
    assert [d["handle"] for d in got["despawned"]] == ["helper"], got
    assert got["despawned"][0]["at"].endswith("Z")
    # brought back, it's live again
    c.post(f"/api/channels/{ch}/messages", json={"body": "/spawn helper"}, headers=james)
    got = c.get("/v1/node/agents", params={"machine": "studio"}, headers=mac).json()
    assert "helper" in got["live"] and got["despawned"] == [], got
    # a person's token is refused; so is another machine than the node's own, and no machine at all
    r = c.get("/v1/node/agents", params={"machine": "studio"}, headers=james)
    assert r.status_code == 403 and "node" in r.json()["error"]["message"], r.text
    monkeypatch.setenv("MB_NODE_BINDING", "enforce")
    r = c.get("/v1/node/agents", params={"machine": "laptop"}, headers=mac)
    assert r.status_code == 403 and "studio" in r.json()["error"]["message"], r.text
    assert c.get("/v1/node/agents", headers=mac).status_code == 422


def test_a_spawn_card_shows_its_agents_live_state(world):
    """MB-1152 (MB-1151's Agent Thread): a READY card carries what its agent is doing now, from what core knows: its
    runs, its resident panes and questions, and its machine's node. A change gives its card a post.edited, so the
    apps redraw it with no polling."""
    from messageboard.server import spawn_live

    c, james, ch, node, data = (world[k] for k in ("c", "james", "ch", "node", "data"))
    mid = c.post(f"/api/channels/{ch}/messages", json={"body": "/spawn helper codex studio"}, headers=james).json()["id"]
    node.take("spawn")
    conn = db.connect(data / "board.db")
    helper = board.member_by_handle(conn, "helper")["id"]
    studio = names.known_machine(conn, "studio")
    now = db.now()

    def state(sql: str = "", *args) -> str:
        if sql:
            conn.execute(sql, args)
        return spawn_live.live(conn, [helper], now)[helper]

    conn.execute("INSERT INTO agents (name, last_seen) VALUES ('studio', ?) ON CONFLICT (name) DO UPDATE "
                 "SET last_seen = excluded.last_seen", (now,))
    conn.execute("UPDATE agent_runs SET status = 'done' WHERE member_id = ?", (helper,))
    known: dict[int, str] = {}
    assert spawn_live.changed(conn, known, now) == [] and known[helper] == "online"   # the first pass only learns
    assert state() == "online"
    assert state("INSERT INTO resident_sessions (machine_id, member_id, state, updated_at) VALUES (?, ?, 'idle', ?)",
                 studio, helper, now) == "idle"
    assert state("UPDATE resident_sessions SET state = 'working' WHERE member_id = ?", helper) == "working"
    assert state("UPDATE resident_sessions SET state = 'blocked' WHERE member_id = ?", helper) == "needs_you"
    assert state("DELETE FROM resident_sessions WHERE member_id = ?", helper) == "online"
    run = open_run(data, "helper", mid)
    assert state() == "working"
    # stopped on a person: a permission it asked for since its run started; one from before it doesn't count
    conn.execute("""INSERT INTO permission_requests (workspace_id, channel_id, message_id, asked_by, machine_id, rule,
                    list, file, why, created_at, updated_at) VALUES (1, ?, ?, ?, ?, 'Bash(x)', 'allow', 'f', 'w', ?, ?)""",
                 (ch, mid, helper, studio, now + 1, now + 1))
    assert state() == "needs_you"
    assert state("UPDATE permission_requests SET created_at = 0 WHERE asked_by = ?", helper) == "working"
    # its node unseen for 2 minutes: offline, whatever else
    assert state("UPDATE agents SET last_seen = ? WHERE name = 'studio'", now - 121) == "offline"
    # the card says so, and the change was the card's post.edited
    edited = conn.execute("SELECT COALESCE(MAX(id), 0) FROM events WHERE kind = 'post.edited' AND subject = ?",
                          (mid,)).fetchone()[0]
    assert spawn_live.changed(conn, known, now) == [mid] and known[helper] == "offline"
    assert conn.execute("SELECT 1 FROM events WHERE kind = 'post.edited' AND subject = ? AND id > ?",
                        (mid, edited)).fetchone()
    assert spawn_live.changed(conn, known, now) == []          # nothing new, nothing sent
    spawn = next(b["spawn"] for b in c.get(f"{BASE}/posts/post_{mid}", headers=james).json()["post"]["blocks"]
                 if "spawn" in b)
    assert (spawn["state"], spawn["live"]) == ("STATE_READY", "LIVE_OFFLINE")
    conn.execute("UPDATE agent_runs SET status = 'done' WHERE id = ?", (run,))
    conn.close()


def test_a_despawn_line_wakes_no_one_following_the_cards_thread(world):
    """MB-1152: the despawn's quiet line goes in its card's thread, where other agents may follow: it's for people,
    and wakes none of them. An agent with no card to find (its card deleted) gets today's card where it was asked."""
    c, james, ch, node, data = (world[k] for k in ("c", "james", "ch", "node", "data"))
    say = lambda body, **kw: c.post(f"/api/channels/{ch}/messages", json={"body": body, **kw},  # noqa: E731
                                   headers=james).json()["id"]
    card = say("/spawn helper codex studio")
    node.take("spawn")
    scene = make_token(data, "scene", "member", "agent")
    conn = db.connect(data / "board.db")
    conn.execute("UPDATE members SET wake = 1 WHERE handle = 'scene'")
    conn.execute("INSERT INTO thread_follows (member_id, post_id, reason, followed_at) VALUES "
                 "((SELECT id FROM members WHERE handle = 'scene'), ?, 'manual', 0)", (card,))
    line = say("/despawn helper")
    assert board.message(conn, line)["in_thread"] == card and board.message(conn, line)["kind"] == "message"
    assert all(i["id"] != line or i.get("skip") for i in board.pending_wakes(conn).get("scene", []))
    say("/spawn thumbs codex studio")
    node.take("spawn")
    conn.execute("UPDATE messages SET deleted = 1 WHERE kind = 'spawn' AND body LIKE '%thumbs%'")
    gone = say("/despawn thumbs")
    assert board.message(conn, gone)["kind"] == "spawn" and board.message(conn, gone)["in_thread"] is None
    conn.close()
