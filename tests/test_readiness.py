"""Agents nothing wakes (boardsmith, #board-eng [7940]): shipwright and spark-triage posted under their names,
but weren't in core's agent registry, so their posts waited unread. Core lists them, a person registers one
where it runs (the CLI, or a node doing an `agents.register` job), and list_available stops saying they
wake when nothing would."""

import time

from messageboard.server import agent_registry, board, db, names, sessions, waking
from tests.fake_waker import on_node
from tests.test_board import available, call, channel_id, env, line  # noqa: F401  (env is a fixture)
from tests.test_server import make_token


W = "/v1/workspaces/ws_1"


def ok(r, status=200) -> dict:
    assert r.status_code == status, r.text
    return r.json()


def handles(got: dict) -> dict[str, str]:
    """Each member id an answer names, as its handle (from its Linked)."""
    return {m["id"]: m["handle"] for m in got.get("linked", {}).get("members", [])}


def availability(c, who) -> dict[str, dict]:
    """ListAvailable's rows by handle."""
    got = ok(c.get(f"{W}/available", headers=who))
    named = handles(got)
    return {named[m["member"]["id"]]: m for m in got["available"]}


def register(c, who, handle, body):
    """RegisterAgent, from today's registration body ({"machine": "studio", "folder": …})."""
    return c.post(f"{W}/agents/{handle}:register", headers=who,
                  json={**body, "machine": {"name": body["machine"]}})


def last_audit(c, who) -> dict:
    got = ok(c.get(f"{W}/auditEvents", headers=who, params={"limit": 1}))
    (a,) = got["auditEvents"]
    return {**a, "by": handles(got).get(a.get("by", {}).get("id"))}


def ids(conn, *handles):
    return [conn.execute("SELECT id FROM members WHERE handle = ?", (h,)).fetchone()[0] for h in handles]


def a_named_session(conn, general, james_id, session_id="S-ship", name="message-board-12", handle="shipwright",
                    machine="studio", cwd="/Users/j/message-board", status="idle") -> int:
    """A Claude Code session on `machine` that used the board, chose a name and posted under it."""
    sessions.report(conn, machine, [{"session_id": session_id, "name": name, "cwd": cwd, "status": status}])
    mid = sessions.create(conn, session_id, james_id, name, cwd, machine, status)
    board.rename(conn, mid, handle)
    board.post(conn, general, mid, "on it")
    return mid


def test_agents_that_post_under_a_name_nothing_wakes_are_listed(env):
    c, james = env["client"], env["james"]
    conn = db.connect(env["data"] / "board.db")
    general = int(channel_id(c, james, "general"))
    jid, scene, editor = ids(conn, "james", "scene", "editor")
    ship = a_named_session(conn, general, jid)
    # a session still on its automatic name is someone's passing session; it isn't listed
    auto = sessions.create(conn, "S-auto", jid, "notes-4f", "/Users/j/notes", "studio", "closed")
    board.post(conn, general, auto, "done")
    # agents with their own tokens: @scene posted and is in no registry; @editor is registered (a /spawn)
    board.post(conn, general, scene, "rendering")
    board.post(conn, general, editor, "cut")
    on_node(env["data"], "editor", "studio", "/Users/j/youtube/editor")
    # @board posts as core does (no token of its own): never listed; nor a despawned agent; nor one quiet
    # for over two weeks
    from messageboard.server import thread_status
    board.post(conn, general, thread_status.board_member(conn), "a reminder")
    gone = sessions.create(conn, "S-gone", jid, "old-1", "/tmp/x", "studio", "closed")
    board.rename(conn, gone, "oldie")
    board.post(conn, general, gone, "hi")
    conn.execute("UPDATE members SET despawned_at = ? WHERE id = ?", (time.time(), gone))
    quiet = sessions.create(conn, "S-quiet", jid, "q-1", "/tmp/q", "studio", "closed")
    board.rename(conn, quiet, "quiet")
    board.post(conn, general, quiet, "long ago")
    conn.execute("UPDATE messages SET created_at = created_at - 15 * 86400 WHERE author_id = ?", (quiet,))
    conn.execute("UPDATE members SET renamed_at = renamed_at - 15 * 86400 WHERE id = ?", (quiet,))

    got = {a["handle"]: a for a in agent_registry.unregistered(conn, 1)}
    assert set(got) == {"shipwright", "scene"}, got
    # where it seems to run: its session as its machine reported it
    assert (got["shipwright"]["machine"], got["shipwright"]["folder"]) == ("studio", "/Users/j/message-board")
    assert got["shipwright"]["member_id"] == ship and got["shipwright"]["open"]
    assert got["scene"]["session_id"] is None and not got["scene"]["open"]

    listed = ok(c.get(f"{W}/unregistered-agents", headers=james))["agents"]
    assert [(a["handle"], a.get("session", False), a.get("machine")) for a in listed] == [
        ("scene", False, None), ("shipwright", True, {"id": f"machine_{names.machine_number(conn, 'studio')}", "name": "studio"})]
    assert listed[1]["folder"] == "/Users/j/message-board" and listed[1]["lastPostAt"]


def test_an_owner_registers_one_where_it_runs(env):
    c, james, scene, mac = env["client"], env["james"], env["scene"], env["mac"]
    conn = db.connect(env["data"] / "board.db")
    general = int(channel_id(c, james, "general"))
    (jid,) = ids(conn, "james")
    ship = a_named_session(conn, general, jid, status="closed")
    # not in the registry: no profile there yet
    assert c.get(f"{W}/agents/shipwright", headers=james).status_code == 404
    body = {"machine": "studio", "folder": "/Users/j/message-board"}
    # owners and admins only, through an app
    olive = make_token(env["data"], "olive", "member", "human")
    for who in (scene, mac, olive):
        assert register(c, who, "shipwright", body).status_code == 403
    for bad in ({"machine": "studio", "folder": "relative"}, {"machine": "a/b", "folder": "/x"},
                {**body, "clientExtension": {"id": "bash"}}):
        r = register(c, james, "shipwright", bad)
        # a machine's name breaking MachineRef's pattern is the request's own check (422), as every Ref's is
        assert r.status_code == (422 if bad["machine"] == "a/b" else 400), (bad, r.text)
        assert r.json()["error"]["code"] == "invalid_request", (bad, r.text)
    r = register(c, james, "shipwright", body)
    out = ok(r)["agent"]
    assert (out["machine"], out["folder"], out["clientExtension"], out["source"], handles(r.json())[out["updatedBy"]["id"]]) == \
        ({"id": f"machine_{names.machine_number(conn, 'studio')}", "name": "studio"}, "/Users/j/message-board", {"id": "claude"}, "SOURCE_CORE", "james")
    # it wakes from that machine now, as a /spawn's agent does, and it's in the registry like one
    m = conn.execute(f"SELECT wake, {names.machine_named('wake_machine_id')} FROM members WHERE id = ?", (ship,)).fetchone()
    assert (m["wake"], m["wake_machine"]) == (1, "studio")
    assert waking.resident_agents(conn, every=True)[0]["handle"] == "shipwright"
    assert "shipwright" in {a["handle"] for a in ok(c.get(f"{W}/agents", headers=james))["agents"]}
    assert ok(c.get(f"{W}/agents/shipwright", headers=james))["agent"]["folder"] == "/Users/j/message-board"
    assert ok(c.get(f"{W}/unregistered-agents", headers=james)).get("agents", []) == []
    audit = last_audit(c, james)
    assert audit["action"] == "agent.settings" and audit["detail"]["registered"] and audit["detail"]["before"] == {}
    # an unknown agent, or a person, isn't one to register
    assert register(c, james, "nobody", body).status_code == 404
    assert register(c, james, "olive", body).status_code == 404


def test_a_node_registers_for_the_person_who_tapped(env, monkeypatch):
    """The `agents.register` job (a Needs you button): the node checks the folder against its allowlist and
    registers through /v1/node, only what the job names, on its own machine, as the owner who tapped."""
    c, james, mac = env["client"], env["james"], env["mac"]
    conn = db.connect(env["data"] / "board.db")
    general = int(channel_id(c, james, "general"))
    (jid,) = ids(conn, "james")
    a_named_session(conn, general, jid, status="closed")
    olive = make_token(env["data"], "olive", "member", "human")
    (oid,) = ids(conn, "olive")

    def job(by: int, status: str = "running", machine: str = "studio", folder: str = "/Users/j/message-board") -> int:
        t = time.time()
        return conn.execute("""INSERT INTO requests (kind, params, status, created_by, claimed_by, member_id, machine_id,
                               workspace_id, created_at, updated_at)
                               VALUES ('agents.register', ?, ?, 'x', 'mac', ?, ?, 1, ?, ?) RETURNING id""",
                            (db.dumps({"handles": ["shipwright"], "folders": {"shipwright": folder}}), status, by,
                             names.machine_number(conn, machine), t, t)).fetchone()[0]

    def put(handle: str, j: int, headers=mac, **over):
        body = {"job": j, "machine": "studio", "folder": "/Users/j/message-board", **over}
        return c.put(f"/v1/node/agents/{handle}/registration", json=body, headers=headers)

    mine = job(jid)
    assert put("shipwright", mine, headers=james).status_code == 403            # a node's, not an app's
    assert put("scene", mine).status_code == 403                                 # not one the job names
    assert put("shipwright", mine, folder="/Users/j/elsewhere").status_code == 403   # not where it said
    assert put("shipwright", job(jid, status="queued")).status_code == 403       # not one it's doing
    assert put("shipwright", job(oid)).status_code == 403                        # olive isn't an owner
    assert olive
    r = put("shipwright", mine)
    assert r.status_code == 200, r.text
    assert (r.json()["machine"], r.json()["updated_by"]) == ("studio", "james")
    audit = last_audit(c, james)
    assert audit["action"] == "agent.settings" and audit["by"] == "james" and audit["detail"]["job"] == mine
    # the node's token speaks for studio (bound by its first call): never for another machine's job
    monkeypatch.setenv("MB_NODE_BINDING", "enforce")
    assert put("shipwright", job(jid, machine="laptop"), machine="laptop").status_code == 403


def test_list_available_says_who_nothing_wakes(env, monkeypatch):
    """"wakes when mentioned" only for agents core wakes now: in the registry, and their machine's node on the
    stream taking wakes. An unregistered agent whose session is closed is away, "not registered"."""
    c, james = env["client"], env["james"]
    conn = db.connect(env["data"] / "board.db")
    general = int(channel_id(c, james, "general"))
    (jid,) = ids(conn, "james")
    a_named_session(conn, general, jid, status="closed")
    c.post("/api/agent/heartbeat", json={"info": {}}, headers=env["mac"])     # its machine is up: still not
    rows = availability(c, james)
    assert "status" not in rows["shipwright"] and rows["shipwright"]["registered"] is False
    olive = make_token(env["data"], "olive", "member", "human")
    rows = availability(c, olive)
    assert rows["scene"]["registered"] is False and "registered" not in rows["james"]
    text, err = call(c, env["editor"], "list_available")
    assert not err and "registered: false" in available(text)["@shipwright"], text

    # registered, and core wakes agents on studio (its node takes agent.wake and runs): it wakes when mentioned
    ok(register(c, james, "shipwright", {"machine": "studio", "folder": "/Users/j/message-board"}))
    monkeypatch.setenv("MB_CORE_WAKES", "1")
    monkeypatch.setattr(waking, "stream_kinds", lambda m: {"agent.wake", "agent.run"} if m == "studio" else set())
    rows = availability(c, james)
    assert rows["shipwright"]["status"] == "STATUS_WAKES" and rows["shipwright"]["registered"] is True
    text, _ = call(c, env["editor"], "list_available")
    assert line(available(text)["@shipwright"], "status") == "wakes", text
    # its node gone from the stream: nothing wakes it now
    monkeypatch.setattr(waking, "stream_kinds", lambda m: set())
    rows = availability(c, james)
    assert "status" not in rows["shipwright"] and rows["shipwright"]["registered"] is True


def test_a_session_nothing_hears_isnt_online_however_open_it_last_said_it_was(env):
    """A session started by hand keeps "open" long after it's gone (thread 7940 [9473]: rtx-render, ^Z'd on 4 Oct,
    was "online"): it's online only while something hears it (a node runs it, its channel's attached) or it's
    using the board now."""
    c, james = env["client"], env["james"]
    conn = db.connect(env["data"] / "board.db")
    general = int(channel_id(c, james, "general"))
    (jid,) = ids(conn, "james")
    ship = a_named_session(conn, general, jid, status="idle")
    conn.execute("UPDATE members SET last_seen = ? WHERE id = ?", (db.now() - 4 * 86400, ship))
    rows = availability(c, james)
    assert "status" not in rows["shipwright"]
    text, _ = call(c, env["editor"], "list_available")
    row = available(text)["@shipwright"]
    assert "status:" not in row and "registered: false" in row, text      # away, not online
    # its channel attached: it hears, so it's online
    conn.execute("UPDATE members SET channel_until = ? WHERE id = ?", (db.now() + 60, ship))
    rows = availability(c, james)
    assert rows["shipwright"]["status"] == "STATUS_LIVE"
    # or using the board now
    conn.execute("UPDATE members SET channel_until = NULL, last_seen = ? WHERE id = ?", (db.now(), ship))
    rows = availability(c, james)
    assert rows["shipwright"]["status"] == "STATUS_LIVE"


def test_needs_you_records_one_per_machine_with_its_register_button():
    a = lambda h, m, f: {"handle": h, "machine": m, "folder": f}   # noqa: E731
    got = agent_registry.unregistered_records([
        a("shipwright", "mac-m4", "/Users/j/message-board"), a("spark-triage", "mac-m4", "/Users/j/spark"),
        a("irohnix", "nixos", "/home/j/iroh"), a("nightly", None, None), a("drifter", "mac-m4", None)])
    assert [r["key"] for r in got] == ["agents/unregistered/mac-m4", "agents/unregistered/nixos",
                                       "agents/unregistered/unplaced"]
    mac = got[0]
    assert (mac["state"], mac["kind"], mac["title"]) == ("blocked", "setup", "Nothing wakes 2 agents on mac-m4")
    assert mac["msg"].startswith("@shipwright and @spark-triage post under their names, but they aren't registered")
    assert mac["actions"] == [{"title": "Register", "type": "job", "kind": "agents.register", "machine": "mac-m4",
                               "params": {"handles": ["shipwright", "spark-triage"],
                                          "folders": {"shipwright": "/Users/j/message-board",
                                                      "spark-triage": "/Users/j/spark"}}}]
    assert got[1]["title"] == "Nothing wakes @irohnix on nixos" and "@irohnix posts under its name" in got[1]["msg"]
    # nothing places them: no button, the CLI's words
    assert got[2]["actions"] == [] and got[2]["title"] == "Nothing wakes 2 agents"
    assert "@nightly and @drifter post on the board" in got[2]["msg"]
    # a machine named before names had rules, as a key's segment; at most 20 to a button
    many = agent_registry.unregistered_records([a(f"a{i}", "M4 Max MacBook", f"/x/{i}") for i in range(23)])
    assert many[0]["key"] == "agents/unregistered/M4-Max-MacBook"
    assert len(many[0]["actions"][0]["params"]["handles"]) == 20 and "3 more" in many[0]["msg"]
    assert agent_registry.unregistered_records([]) == []
