"""Agents' calls from agents_service.proto (TYPES-5): the registry, runs, who's at work and who's available, under
/next until the switch, over today's /v1 routes. An agent is named by its id or handle; changing, registering,
moving and stopping are a person's."""

import json
import time

import pytest

from messageboard.server import db, names
from tests import fake_waker
from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_v1 import ok

NEXT = "/v1/workspaces/ws_1"


def member(conn, handle) -> int:
    return conn.execute("SELECT id FROM members WHERE handle = ?", (handle,)).fetchone()["id"]


def test_an_agent_through_the_typed_routes(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    r = c.get(f"{NEXT}/agents", headers=scene)
    assert r.status_code == 200, r.text
    listed = {a["handle"]: a for a in r.json()["agents"]}
    agent = listed["scene"]
    assert agent["id"].startswith("mem_") and agent["harness"] == {"id": "claude"} and agent["tools"] == "TOOLS_BOARD"
    # by its handle or its id, the same agent
    assert c.get(f"{NEXT}/agents/scene", headers=james).json()["agent"] == agent
    assert c.get(f"{NEXT}/agents/{agent['id']}", headers=james).json()["agent"] == agent
    assert c.get(f"{NEXT}/agents/nobody", headers=james).status_code == 404

    # a person changes its settings: the fields given, the lists by what's added
    r = c.patch(f"{NEXT}/agents/scene", headers=james, json={
        "changes": {"notes": "Be brief.", "tools": "TOOLS_ALL", "limits": {"maxDuration": "600s", "maxRunsPerHour": 4}},
        "permissionsAdd": ["Bash(ls:*)"]})
    assert r.status_code == 200, r.text
    got = r.json()["agent"]
    assert (got["notes"], got["tools"], got["limits"], got["permissions"]) == (
        "Be brief.", "TOOLS_ALL", {"maxDuration": "600s", "maxRunsPerHour": 4}, ["Bash(ls:*)"])
    assert got["updatedBy"]["id"].startswith("mem_") and got["updatedBy"]["name"] == "james" and got["source"] == "SOURCE_CORE"
    assert ok(c.get(f"{NEXT}/agents/scene", headers=james))["agent"] == got   # kept: read back the same
    # a field in the mask but not given is cleared; what others put in a list stays
    r = c.patch(f"{NEXT}/agents/scene", headers=james, json={"updateMask": "notes", "permissionsAdd": ["Bash(pwd)"]})
    assert r.status_code == 200, r.text
    assert "notes" not in r.json()["agent"] and r.json()["agent"]["permissions"] == ["Bash(ls:*)", "Bash(pwd)"]
    r = c.patch(f"{NEXT}/agents/scene", headers=james, json={"permissionsRemove": ["Bash(ls:*)"]})
    assert r.json()["agent"]["permissions"] == ["Bash(pwd)"]


@pytest.mark.both_cores     # ListAgents: the Rust core answers it too; GetAgent is Python's
def test_the_agents_list_pages_each_agent_as_get_agent_has_it(env):  # noqa: F811
    c, james = env["client"], env["james"]
    names.machine_number(db.connect(env["data"] / "board.db"), "studio")
    ok(c.post(f"{NEXT}/agents/scene:register", headers=james,
              json={"machine": {"name": "studio"}, "folder": "/work/scene", "harness": {"id": "codex"}}))
    ok(c.patch(f"{NEXT}/agents/scene", headers=james, json={"changes": {
        "notes": "Brief.", "voiceSpeed": 1.5, "limits": {"maxDuration": "90.5s", "maxBudgetUsd": 2.5, "maxRunsPerHour": 3}}}))
    for who in (james, env["scene"], env["mac"]):       # a person's token, an agent's and a node's
        listed, after = [], None
        while True:
            got = ok(c.get(f"{NEXT}/agents", params={"limit": 1, **({"after": after} if after else {})}, headers=who))
            for a in got["agents"]:
                one = ok(c.get(f"{NEXT}/agents/{a['id']}", headers=who))
                assert (a, got["linked"]) == (one["agent"], one["linked"])
            listed += [a["handle"] for a in got["agents"]]
            if not (after := got.get("page", {}).get("next")):
                break
        assert listed == ["editor", "mac", "scene"]
    assert c.get(f"{NEXT}/agents", params={"after": "nobody"}, headers=james).status_code == 400


def test_what_an_agent_update_refuses(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    r = c.patch(f"{NEXT}/agents/scene", headers=scene, json={"changes": {"notes": "Mine now"}})
    assert r.status_code == 403 and "people" in r.text                # a person's
    r = c.patch(f"{NEXT}/agents/scene", headers=james, json={"changes": {"voiceSpeed": 3}})
    assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "changes.voice_speed"
    r = c.patch(f"{NEXT}/agents/scene", headers=james, json={"changes": {"notes": "x" * 4001}})
    assert r.status_code == 422 and "notes" in r.text
    r = c.patch(f"{NEXT}/agents/scene", headers=james, json={"updateMask": "handle"})
    assert r.status_code == 400 and "handle" in r.text                 # core sets it
    r = c.patch(f"{NEXT}/agents/scene", headers=james, json={"changes": {"mcp": "all"}})
    assert r.status_code == 400                                        # /v1's name for it isn't a field here
    r = c.patch(f"{NEXT}/agents/scene", headers=james, json={"changes": {"profile": {"id": "nothere"}}})
    assert r.status_code == 400 and "isn't an agent profile" in r.text   # /v1's own check, through


def test_registering_and_moving_are_a_persons(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    studio = {"id": f"machine_{names.machine_number(db.connect(env['data'] / 'board.db'), 'studio')}", "name": "studio"}
    body = {"machine": {"name": "studio"}, "folder": "/work/scene", "harness": {"id": "codex"}}
    r = c.post(f"{NEXT}/agents/scene:register", headers=scene, json=body)
    assert r.status_code == 403 and "people" in r.text
    r = c.post(f"{NEXT}/agents/scene:register", headers=james, json={"machine": {"name": "studio"}})
    assert r.status_code == 422 and "folder" in r.text
    r = c.post(f"{NEXT}/agents/scene:register", headers=james, json=body)
    assert r.status_code == 200, r.text
    got = r.json()["agent"]
    assert (got["machine"], got["folder"], got["harness"]) == (studio, "/work/scene", {"id": "codex"})
    assert ok(c.get(f"{NEXT}/agents/scene", headers=james))["agent"]["machine"] == studio

    s = c.get(f"{NEXT}/agents/scene/session", headers=james)
    assert s.status_code == 200, s.text
    assert s.json()["session"]["agent"] == {"id": got["id"], "name": "scene"} and s.json()["session"]["machine"] == studio
    assert c.get(f"{NEXT}/agents/scene/session", headers=scene).status_code == 403

    # a move is a job for the node it runs on: refused while that node isn't on the stream
    move = {"dryRun": True, "signed": {"device": "1A2B-3C4D-5E6F-7A8B", "payload": "{}", "signature": "c2ln"}}
    assert c.post(f"{NEXT}/agents/scene:move", headers=scene, json=move).status_code == 403
    r = c.post(f"{NEXT}/agents/scene:move", headers=james, json=move)
    assert r.status_code == 409 and "studio" in r.text, r.text
    r = c.post(f"{NEXT}/agents/scene:move", headers=james, json={"signed": {"device": "x"}})
    assert r.status_code == 422 and "signed.payload" in r.text


def test_unregistered_agents(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    channel, _ = work(env)
    fake_waker.post(c, scene, channel, "On it")
    fake_waker.post(c, env["editor"], channel, "Me too")
    r = c.get(f"{NEXT}/unregistered-agents", headers=james)
    assert r.status_code == 200, r.text
    got = {a["handle"]: a for a in r.json()["agents"]}
    assert {"scene", "editor"} <= set(got) and got["scene"]["id"].startswith("mem_")
    assert got["scene"]["lastPostAt"].endswith("Z") and "session" not in got["scene"]
    first = c.get(f"{NEXT}/unregistered-agents", headers=james, params={"limit": 1}).json()
    rest = c.get(f"{NEXT}/unregistered-agents", headers=james, params={"after": first["page"]["next"]}).json()
    assert first["agents"] + rest["agents"] == r.json()["agents"]


def work(env):  # noqa: F811
    """A task, and a channel "Work" whose first post names it: a run woken there is on it. (The channel, the post.)"""
    c, james = env["client"], env["james"]
    ok(c.post(f"{NEXT}/projects", headers=james, json={"project": {"key": "MB", "work": {"title": "Message Board"}}}), 201)
    ok(c.post(f"{NEXT}/tasks", headers=james, json={"project": {"name": "MB"}, "task": {"work": {"title": "At work"}}}),
       201)                                                                                                    # MB-1
    channel = fake_waker.channel(env["data"], "Work", "james", "@scene MB-1 please")
    return channel, fake_waker.kept(env["data"], "SELECT last_post_id FROM channels WHERE id = ?", channel)


@pytest.mark.both_cores
def test_runs_and_who_is_at_work(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    channel, first = work(env)
    conn = db.connect(env["data"] / "board.db")
    agent = member(conn, "scene")
    run = conn.execute("""INSERT INTO agent_runs (member_id, channel_id, trigger_message_id, status, started_at,
                          activity) VALUES (?, ?, ?, 'running', ?, 'Reading the channel') RETURNING id""",
                       (agent, channel, first, time.time() - 60)).fetchone()[0]
    for doing in ("Editing agents.py", "Running the suite"):
        conn.execute("UPDATE agent_runs SET activity = ? WHERE id = ?", (doing, run))

    r = c.get(f"{NEXT}/runs", headers=james, params={"active": "true"})
    assert r.status_code == 200, r.text
    (got,) = r.json()["runs"]
    assert got["id"] == f"run_{run}" and got["agent"] == {"id": f"mem_{agent}", "name": "scene"}
    assert (got["state"], got["channel"], got["trigger"]) == (
        "STATE_RUNNING", {"id": f"ch_{channel}"}, {"id": f"post_{first}"})          # a channel by id only
    task = got["item"]["item"]["id"]
    assert got["item"]["how"] == "HOW_MENTIONED" and task.startswith("task_") and got["item"]["item"]["name"] == "MB-1"
    linked = r.json()["linked"]
    # what it links, once each (convert.linked): the agent, the post that woke it and its author, its channel, its task
    kinds = {m["handle"]: m["kind"] for m in linked["members"]}
    assert kinds == {"scene": "KIND_AGENT", "james": "KIND_PERSON"}
    assert [p["id"] for p in linked["posts"]] == [got["trigger"]["id"]]
    assert {"id": f"ch_{channel}", "kind": "KIND_CHANNEL", "name": "Work"} in linked["channels"]
    assert [(t["id"], t["ref"], t["state"]["category"]) for t in linked["tasks"]] == [(task, "MB-1", "CATEGORY_BACKLOG")]
    assert c.get(f"{NEXT}/runs/run_{run}", headers=scene).json()["run"] == got
    # filters and pages: by agent (an id or a handle), since a time, a page at a time
    assert len(c.get(f"{NEXT}/runs", headers=james, params={"agent": "@scene"}).json()["runs"]) == 1
    assert c.get(f"{NEXT}/runs", headers=james, params={"agent": "editor"}).json() == {"linked": {}}
    assert len(c.get(f"{NEXT}/runs", headers=james, params={"since": "2026-01-01T00:00:00Z"}).json()["runs"]) == 1
    assert c.get(f"{NEXT}/runs", headers=james, params={"since": "yesterday"}).status_code == 400
    steps = c.get(f"{NEXT}/runs/run_{run}/activity", headers=james)
    assert steps.status_code == 200, steps.text
    assert [a["activity"] for a in steps.json()["activity"]][-2:] == ["Editing agents.py", "Running the suite"]
    first = c.get(f"{NEXT}/runs/run_{run}/activity", headers=james, params={"limit": 1}).json()
    assert len(first["activity"]) == 1 and first["page"]["next"]
    rest = c.get(f"{NEXT}/runs/run_{run}/activity", headers=james, params={"after": first["page"]["next"]}).json()
    assert [a["activity"] for a in first["activity"] + rest["activity"]] == [a["activity"] for a in steps.json()["activity"]]
    assert c.get(f"{NEXT}/runs/run_{run}/activity", headers=james, params={"after": "x"}).status_code == 400

    # at work now: the run, in its channel, on its task, with what it did just before
    r = c.get(f"{NEXT}/at-work", headers=james)
    assert r.status_code == 200, r.text
    (row,) = r.json()["atWork"]
    assert (row["agent"], row["how"], row["state"], row["run"]) == (
        {"id": f"mem_{agent}", "name": "scene"}, "HOW_RUN", "STATE_WORKING", {"id": f"run_{run}"})
    assert row["activity"] == "Running the suite" and row["recent"][0]["text"] == "Editing agents.py"
    assert row["channel"] == {"id": f"ch_{channel}"}
    assert {"id": f"ch_{channel}", "kind": "KIND_CHANNEL", "name": "Work"} in r.json()["linked"]["channels"]
    assert c.get(f"{NEXT}/at-work/scene", headers=james).json()["atWork"] == row
    assert c.get(f"{NEXT}/at-work/mem_{agent}", headers=james).json()["atWork"] == row

    # stopping is a person's
    r = c.post(f"{NEXT}/runs/run_{run}:stop", headers=scene)
    assert r.status_code == 403 and "people" in r.text
    r = c.post(f"{NEXT}/runs/run_{run}:stop", headers=james)
    assert r.status_code == 200 and r.json()["run"]["state"] == "STATE_CANCELLING", r.text
    conn.execute("UPDATE agent_runs SET status = 'done', finished_at = ? WHERE id = ?", (time.time(), run))
    assert c.get(f"{NEXT}/at-work/scene", headers=james).status_code == 404
    assert c.get(f"{NEXT}/runs/run_99999", headers=james).status_code == 404
    assert c.get(f"{NEXT}/runs/99", headers=james).status_code == 422      # not a run's id


def test_list_available(env):  # noqa: F811
    c, james = env["client"], env["james"]
    channel, _ = work(env)
    r = c.get(f"{NEXT}/available", headers=james, params={"channel": f"ch_{channel}"})
    assert r.status_code == 200, r.text
    shown = {m["handle"]: m for m in r.json()["linked"]["members"]}
    assert "scene" in shown and {a["member"]["id"] for a in r.json()["available"]} == {m["id"] for m in
                                                                                          shown.values()}
    assert c.get(f"{NEXT}/available", headers=james, params={"channel": "ch_99999"}).status_code == 404
    # a channel is named by its id only (MB-822: names repeat), so a name is refused, not looked up
    assert c.get(f"{NEXT}/available", headers=james, params={"channel": "general"}).status_code in (400, 422)
    assert c.get(f"{NEXT}/available", headers=env["mac"]).status_code == 200       # a node reads, as /v1


def test_available_says_what_to_type_for_a_handle_as_shown(env):  # noqa: F811
    """MB-948: the @ pickers type `@Atlas [Grokbot]` for an agent that chose it, and the handle for everyone else."""
    from messageboard.server import board
    from tests.test_server import make_token

    c, james = env["client"], env["james"]
    make_token(env["data"], "atlas-grokbot", "member", "agent")
    conn = db.connect(env["data"] / "board.db")
    board.rename(conn, member(conn, "atlas-grokbot"), "Atlas [Grokbot]")
    conn.commit()
    got = ok(c.get(f"{NEXT}/available", headers=james))
    handle = {m["id"]: m["handle"] for m in got["linked"]["members"]}
    mention = {handle[a["member"]["id"]]: a.get("mention") for a in got["available"]}
    assert mention["atlas-grokbot"] == "Atlas [Grokbot]" and mention["scene"] is None
    # the member list the apps link mentions from carries it too: a person's own display name isn't one
    listed = {m["handle"]: m.get("mention") for m in ok(c.get(f"{NEXT}/members", headers=james))["members"]}
    assert listed["atlas-grokbot"] == "Atlas [Grokbot]" and listed["james"] is None


def test_an_update_command_answers_with_what_changed(env):  # noqa: F811
    """`/agents update scene --model …` from an app: done, on whom, and only the fields that changed, as a diff of
    their old and new values, not the whole agent (MB-959: James, thread 1018 [73729])."""
    c, james = env["client"], env["james"]
    run = lambda line: ok(c.post(f"{NEXT}/commands/agents:run", json={"args": line}, headers=james))["reply"]
    said = run("update scene --model claude-opus-5-5")
    assert said == "**@scene: updated.**\n```diff\n+ model: claude-opus-5-5\n```", said
    said = run("update scene --model claude-sonnet-5-5 --notes Brief")
    assert said == ("**@scene: updated.**\n```diff\n- model: claude-opus-5-5\n+ model: claude-sonnet-5-5\n"
                    "+ notes: Brief\n```"), said
    assert run("update scene --notes Brief") == "**@scene: nothing changed.**"
    # what changed is kept, as the agent shows it
    assert ok(c.get(f"{NEXT}/agents/scene", headers=james))["agent"]["model"] == "claude-sonnet-5-5"


def test_every_update_door_answers_so(env):  # noqa: F811
    """Not only /agents: a task's update says the same, on its ref (MB-959: "whenever we're making updates")."""
    c, james = env["client"], env["james"]
    run = lambda name, line: ok(c.post(f"{NEXT}/commands/{name}:run", json={"args": line}, headers=james))["reply"]
    run("projects", "create MB --title Board")
    said = run("tasks", "create Old --project MB")
    ref = json.loads(said.split("```json\n", 1)[1].rsplit("```", 1)[0])["task"]["ref"]
    said = run("tasks", f"update {ref} --title New")
    assert said == f"**{ref}: updated.**\n```diff\n- work.title: Old\n+ work.title: New\n```", said
    # a value as people type it (`--priority high`), not its proto name (PRIORITY_HIGH)
    said = run("tasks", f"update {ref} --priority high")
    assert "PRIORITY_" not in said and said.endswith("+ priority: high\n```"), said


def test_an_update_with_no_get_says_what_it_set():
    """A group with no get to read the record before: the fields the request set, new values only (MB-959)."""
    from messageboard.typed import slash
    from pointman.v1 import agents_pb2, agents_service_pb2

    out = agents_service_pb2.UpdateAgentResponse(agent=agents_pb2.Agent(handle="scene", model="opus"))
    assert slash.changed(out, None, {"changes": {"model": "opus"}}) == \
        "**@scene: updated.**\n```diff\n+ model: opus\n```"


def settings(env, **by_handle) -> None:
    """Each agent's harness, model, machine and profile as the registry keeps them (None: none saved)."""
    conn = db.connect(env["data"] / "board.db")
    with db.transaction(conn):
        for handle, (harness, model, machine, profile) in by_handle.items():
            mid = member(conn, handle)
            conn.execute("DELETE FROM agent_settings WHERE member_id = ?", (mid,))
            conn.execute("""INSERT INTO agent_settings (member_id, workspace_id, machine_id, folder, harness, model,
                            profile, source, updated_at) VALUES (?, 1, ?, '/w', ?, ?, ?, 'core', ?)""",
                         (mid, names.machine_number(conn, machine) if machine else None, harness, model, profile,
                          time.time()))
    conn.close()


def despawn(env, handle: str) -> None:
    conn = db.connect(env["data"] / "board.db")
    with db.transaction(conn):
        conn.execute("UPDATE members SET despawned_at = ? WHERE handle = ?", (time.time(), handle))
    conn.close()


@pytest.mark.both_cores     # ListAgents' filters: the Rust core answers it too
def test_the_agents_list_takes_harness_model_machine_and_profile_and_all(env):  # noqa: F811
    """AGC-107 (James, 84733 [115823]): each filter alone and together; a model of `default` is an agent with none
    saved; a despawned agent only with `all`, with when it was."""
    c, james = env["client"], env["james"]
    settings(env, editor=("claude", "claude-opus-5-5", "studio", None), scene=("claude", None, "studio", "cairn"),
             mac=("codex", "gpt-5", None, None))

    def handles(**params) -> list[str]:
        return [a["handle"] for a in ok(c.get(f"{NEXT}/agents", params=params, headers=env["scene"])).get("agents", [])]
    assert handles() == ["editor", "mac", "scene"]
    assert handles(harness="claude") == ["editor", "scene"]
    assert handles(model="default") == ["scene"]
    assert handles(model="gpt-5") == ["mac"]
    assert handles(machine="studio") == ["editor", "scene"]
    assert handles(profile="cairn") == ["scene"]
    assert handles(harness="claude", machine="studio", model="claude-opus-5-5") == ["editor"]
    assert handles(harness="codex", machine="studio") == []
    assert c.get(f"{NEXT}/agents", params={"machine": "nowhere"}, headers=james).status_code == 404

    despawn(env, "editor")
    assert handles() == ["mac", "scene"] and handles(harness="claude") == ["scene"]
    every = ok(c.get(f"{NEXT}/agents", params={"all": "true", "harness": "claude"}, headers=james))["agents"]
    assert [(a["handle"], "despawnedAt" in a) for a in every] == [("editor", True), ("scene", False)]


def test_count_agents_by_each_field_with_the_lists_filters(env):  # noqa: F811
    """AGC-107: CountAgents counts the agents ListAgents would list, by harness, model, machine or profile, most
    first; none saved is `default` (a model) or `none`; the same filters, and `all` for despawned ones."""
    c = env["client"]
    settings(env, editor=("claude", "claude-opus-5-5", "studio", None), scene=("claude", None, "studio", "cairn"),
             mac=("claude", "claude-opus-5-5", None, None))

    def counted(by: str, **filters) -> tuple[list, int]:
        got = ok(c.post(f"{NEXT}/agents:count", json={"by": by, **filters}, headers=env["scene"]))
        return [(n["value"], n["agents"]) for n in got.get("counts", [])], got.get("total", 0)
    assert counted("AGENT_FIELD_MODEL") == ([("claude-opus-5-5", 2), ("default", 1)], 3)
    assert counted("AGENT_FIELD_HARNESS") == ([("claude", 3)], 3)
    assert counted("AGENT_FIELD_MACHINE") == ([("studio", 2), ("none", 1)], 3)
    assert counted("AGENT_FIELD_PROFILE") == ([("none", 2), ("cairn", 1)], 3)
    # filters, alone and together
    assert counted("AGENT_FIELD_MODEL", harness={"id": "claude"}, machine={"name": "studio"}) == (
        [("claude-opus-5-5", 1), ("default", 1)], 2)
    assert counted("AGENT_FIELD_MACHINE", model="default") == ([("studio", 1)], 1)
    assert counted("AGENT_FIELD_MODEL", harness={"id": "codex"}) == ([], 0)
    # a despawned agent only with `all`
    despawn(env, "editor")
    assert counted("AGENT_FIELD_MODEL") == ([("claude-opus-5-5", 1), ("default", 1)], 2)
    assert counted("AGENT_FIELD_MODEL", all=True) == ([("claude-opus-5-5", 2), ("default", 1)], 3)
    # `by` is required
    assert c.post(f"{NEXT}/agents:count", json={}, headers=env["scene"]).status_code == 422


def test_slash_agents_count_and_list_take_the_same_filters_and_the_menu_suggests_them(env):  # noqa: F811
    """AGC-107: `/agents count --by model --harness claude` and `/agents list …` are the calls' own (typed/slash.py),
    so the CLI and MCP say the same; the "/" menu suggests `--by`'s fields and each filter's values the agents have."""
    c = env["client"]
    settings(env, editor=("claude", "claude-opus-5-5", "studio", None), scene=("claude", None, "studio", "cairn"),
             mac=("codex", "gpt-5", None, None))
    despawn(env, "mac")

    def run(text: str) -> dict:
        name, _, args = text.removeprefix("/").partition(" ")
        r = c.post(f"{NEXT}/commands/{name}:run", headers=env["scene"], json={"args": args})
        assert r.status_code == 200, r.text
        reply = r.json()["reply"]
        return json.loads(reply.removeprefix("```json\n").removesuffix("\n```"))
    got = run("/agents count --by model --harness claude")
    assert [(n["value"], n["agents"]) for n in got["counts"]] == [("claude-opus-5-5", 1), ("default", 1)]
    assert run("/agents count --by harness --all")["counts"] == [{"value": "claude", "agents": 2},
                                                                 {"value": "codex", "agents": 1}]
    listed = run("/agents list --harness claude --model default --machine studio")["agents"]
    assert [a["handle"] for a in listed] == ["scene"]
    assert [a["handle"] for a in run("/agents list --model gpt-5 --all")["agents"]] == ["mac"]

    menu = next(m for m in c.get(f"{NEXT}/commands", headers=env["scene"]).json()["commands"] if m["name"] == "agents")
    args = {a["name"]: a for a in menu["args"]}
    assert args["verb"]["choices"][:2] == ["list", "count"] and {v["name"] for v in menu["verbs"]} >= {"list", "count"}
    assert (args["by"]["flag"], args["by"]["choices"], args["by"]["verbs"]) == (
        "--by", ["harness", "model", "machine", "profile"], ["count"])
    # each filter, for list and count, with what the agents have (a despawned one's too), most first
    assert {n: (args[n]["flag"], args[n]["choices"], args[n]["verbs"]) for n in ("harness", "model", "machine", "profile")} == {
        "harness": ("--harness", ["claude", "codex"], ["list", "count"]),
        "model": ("--model", ["claude-opus-5-5", "default", "gpt-5"], ["list", "count"]),
        "machine": ("--machine", ["studio"], ["list", "count"]),
        "profile": ("--profile", ["cairn"], ["list", "count"])}
    assert args["words"]["verbs"] == ["get", "update", "register", "move"]
