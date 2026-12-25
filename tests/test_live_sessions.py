"""An agent's live session in a voice call (VOICE-6, docs/dev/call.md "Live sessions"): the voice extension starts it
through its node with POST /v1/node/agents/{handle}/live, for a call pane a person opened. Core makes it a run, in the
call's channel, and answers what an agent.wake carries but its prompt, with the agent's voice. While it runs, the
agent's new posts wait, and wake it as usual once it ends (James, thread 17032 [17048]). The node is a fake one
(tests/fake_waker.py); the voice extension's half is in its own repo."""

import time

from messageboard.server import board, db, names, spawning
from messageboard.typed import jobparams
from tests.conftest import put_in_catalogue
from tests.fake_waker import general, kept, on_node, post, world  # noqa: F401  (world is a fixture)
from tests.test_board import call as call_tool
from tests.test_harnesses import FULL
from tests.test_server import make_token

ANSWER = {"run_id", "handle", "channel", "folder", "harness", "model", "mcp", "session", "behaviors", "mcp_servers",
          "mcp_records", "permissions", "profile", "notes", "missing", "voice", "voice_speed", "prompt"}


def live(http, headers, handle: str, pane: str, channel: int, machine: str = "studio"):
    return http.post(f"/v1/node/agents/{handle}/live", params={"machine": machine},
                     json={"pane": pane, "channel": channel}, headers=headers)


def call_pane(data, person: str = "james", machine: str = "studio", fmt: str = "call", closed: bool = False) -> str:
    """A pane `person` opened on `machine`, as core records one (panes.py): a call pane unless `fmt` says."""
    conn = db.connect(data / "board.db")
    try:
        with db.transaction(conn):
            mid = conn.execute("SELECT id FROM members WHERE handle = ?", (person,)).fetchone()[0]
            pid = conn.execute("""INSERT INTO panes (workspace_id, member_id, opened_by, machine_id, extension, pane,
                                                     target, key, format, title, opened_at, closed_at)
                                  VALUES (1, ?, ?, ?, 'voice', 'call', '', 'voice:call', ?, 'Call', ?, ?)
                                  RETURNING id""",
                               (mid, mid, names.machine_number(conn, machine), fmt, time.time(), time.time() if closed else None)).fetchone()[0]
    finally:
        conn.close()
    return f"pane_{pid}"


def active(http, headers) -> list[tuple]:
    return [(r["id"], r["handle"], r["activity"]) for r in
            http.get("/api/runs", params={"active": "true"}, headers=headers).json()]


def refused(r, status: int, code: str, words: str) -> None:
    assert r.status_code == status and r.json()["error"]["code"] == code and words in r.json()["error"]["message"], \
        r.text


def test_a_node_starts_an_agents_live_session_in_a_call(world):
    http, james, mac, node, data = (world[k] for k in ("http", "james", "mac", "node", "data"))
    on_node(data, "scene", "studio", "~/scene-project", behaviors=["karpathy"], notes="Keep it short.",
            voice="af_heart", voice_speed=1.2)
    ch = general(http, james)
    post(http, james, ch, "Call about the loft")
    pane = call_pane(data)
    r = live(http, mac, "@Scene", pane, ch)
    assert r.status_code == 201, r.text
    got = r.json()
    # agent.wake's params but `resident`, with its voice; its prompt is the call's primer (VOICE-49)
    assert set(got) == ANSWER, set(got) ^ ANSWER
    assert (got["handle"], got["channel"], got["folder"], got["harness"], got["model"], got["mcp"]) == \
        ("scene", ch, "~/scene-project", "claude", None, "board")
    assert (got["behaviors"], got["notes"], got["profile"], got["permissions"]) == (["karpathy"], "Keep it short.",
                                                                                     None, [])
    assert (got["voice"], got["voice_speed"]) == ("af_heart", 1.2)
    # a new session, kept as the agent's one session
    assert got["session"]["how"] == "new" and got["session"]["id"]
    assert kept(data, "SELECT session_id FROM agent_sessions WHERE member_id = (SELECT id FROM members "
                      "WHERE handle = 'scene')") == got["session"]["id"]
    # the run: going, in the call's channel, no post its trigger, in the call for the pane's person
    james_id = kept(data, "SELECT id FROM members WHERE handle = 'james'")
    conn = db.connect(data / "board.db")
    try:
        run = dict(conn.execute("SELECT *, (SELECT name FROM machines WHERE id = agent_runs.machine_id) AS machine FROM agent_runs WHERE id = ?", (got["run_id"],)).fetchone())
    finally:
        conn.close()
    assert (run["status"], run["channel_id"], run["trigger_message_id"], run["session_id"]) == \
        ("running", ch, None, got["session"]["id"])
    assert (run["activity"], run["call_pane"], run["asked_by"]) == ("In a call in “general”", pane, james_id)
    # the apps see it as any run; nothing goes to its node (the voice extension starts the session)
    assert active(http, james) == [(got["run_id"], "scene", "In a call in “general”")]
    node.quiet()
    # once it ends, the next call starts fresh too (VOICE-49)
    node.finish(got["run_id"])
    again = live(http, mac, "scene", pane, ch).json()
    assert again["session"]["how"] == "new" and again["session"]["id"] != got["session"]["id"]
    assert again["run_id"] != got["run_id"]


def test_every_call_starts_a_fresh_session_primed_with_the_agents_newest_posts(world):
    """VOICE-49 (James, thread 22556 [42608]: "a session for the call should load in the latest 10 messages for that
    agent"): resuming the agent's own session made its first words wait while all of it loaded (call_15: 735k tokens,
    36 of its first 39 s). Every call starts a fresh session, kept as the agent's one session, and the answer's prompt
    is its primer: who it is, where its memory is, then its 10 newest posts, oldest first, each with what came
    before it. A thanks alone is left out, and nothing says to post: in a call it speaks."""
    http, james, mac, node, data = (world[k] for k in ("http", "james", "mac", "node", "data"))
    conn = db.connect(data / "board.db")
    try:
        with db.transaction(conn):      # not woken by the posts below, so no run of theirs goes when the call starts
            conn.execute("UPDATE members SET wake = 0 WHERE handle = 'scene'")
    finally:
        conn.close()
    ch = general(http, james)
    root = post(http, james, ch, "Call about the loft")
    notes = [post(http, james, ch, f"@scene loft note {n}", in_thread=root["id"]) for n in range(12)]
    thanks = post(http, james, ch, "@scene thanks!", in_thread=root["id"])
    pane = call_pane(data)
    first = live(http, mac, "scene", pane, ch)
    assert first.status_code == 201, first.text
    first = first.json()
    assert first["session"]["how"] == "new"
    primer = first["prompt"]
    assert primer.startswith("You are @scene on Pointman") and "fresh session" in primer, primer
    assert "recall_memories" in primer and "search_posts" in primer
    assert [n["id"] for n in notes if f"[{n['id']}]" in primer] == [n["id"] for n in notes[2:]]   # the 10 newest
    assert primer.index(f"[{notes[2]['id']}]") < primer.index(f"[{notes[-1]['id']}]")              # oldest first
    assert "loft note 11" in primer and "thread so far:" in primer and "Call about the loft" in primer
    assert f"[{thanks['id']}]" not in primer and "create_post" not in primer
    # kept as its one session, which the next wake resumes; the next call starts fresh again
    scene_session = ("SELECT session_id FROM agent_sessions WHERE member_id = "
                     "(SELECT id FROM members WHERE handle = 'scene')")
    assert kept(data, scene_session) == first["session"]["id"]
    node.finish(first["run_id"])
    again = live(http, mac, "scene", pane, ch).json()
    assert again["session"]["how"] == "new" and again["session"]["id"] != first["session"]["id"]
    assert kept(data, scene_session) == again["session"]["id"]


def test_an_agent_with_no_posts_yet_gets_a_short_primer(world):
    """A call's primer with nothing in the agent's inbox: who it is and where its memory is, and no empty list."""
    http, james, mac, data = (world[k] for k in ("http", "james", "mac", "data"))
    ch = general(http, james)
    post(http, james, ch, "Call about the loft")
    got = live(http, mac, "scene", call_pane(data), ch).json()
    assert got["prompt"].startswith("You are @scene on Pointman") and "newest posts" not in got["prompt"]


def test_another_machines_node_cant_start_one(world, monkeypatch):
    http, james, mac, data = (world[k] for k in ("http", "james", "mac", "data"))
    monkeypatch.setenv("MB_NODE_BINDING", "enforce")
    ch = general(http, james)
    pane = call_pane(data)
    linux = make_token(data, "linux", "agent")
    assert http.get("/v1/node/agents", params={"machine": "nixos"}, headers=linux).status_code == 200  # bound: nixos
    refused(live(http, linux, "scene", pane, ch), 403, "forbidden", "speaks for nixos")
    # a person's token isn't a node's
    refused(live(http, james, "scene", pane, ch), 403, "forbidden", "node's token")
    assert active(http, james) == []


def test_only_an_agent_registered_on_the_nodes_machine(world):
    http, james, mac, data = (world[k] for k in ("http", "james", "mac", "data"))
    ch = general(http, james)
    pane = call_pane(data)
    for handle in ("rover", "ghost", "loner"):
        make_token(data, handle, "member", "agent")
    on_node(data, "rover", "nixos")                         # runs on another machine
    on_node(data, "ghost", "studio")                        # despawned
    conn = db.connect(data / "board.db")
    try:
        conn.execute("UPDATE members SET despawned_at = ? WHERE handle = 'ghost'", (time.time(),))
    finally:
        conn.close()
    for handle in ("rover", "ghost", "loner", "nobody"):    # (loner: not in the registry)
        refused(live(http, mac, handle, pane, ch), 404, "not_found", "no such agent")
    assert active(http, james) == []


def test_only_an_open_call_pane_on_the_nodes_machine(world):
    http, james, mac, data = (world[k] for k in ("http", "james", "mac", "data"))
    ch = general(http, james)
    for pane in (call_pane(data, closed=True), call_pane(data, fmt="video"), call_pane(data, machine="nixos"),
                 "pane_999999", "pane_x", "40"):
        refused(live(http, mac, "scene", pane, ch), 404, "not_found", "pane")
    assert active(http, james) == []


def test_only_in_a_channel_the_calls_person_can_see(world):
    http, james, mac, node, data = (world[k] for k in ("http", "james", "mac", "node", "data"))
    make_token(data, "olive", "member", "human")
    conn = db.connect(data / "board.db")
    try:
        with db.transaction(conn):
            ids = [conn.execute("SELECT id FROM members WHERE handle = ?", (h,)).fetchone()[0] for h in ("james",
                                                                                                         "scene")]
            dm = board.open_dm(conn, 1, ids)
            board.post(conn, dm, ids[0], "a private word")
    finally:
        conn.close()
    node.finish(node.take("agent.wake")["params"]["run_id"])     # (a DM wakes it)
    olives = call_pane(data, "olive")
    for channel in (dm, 999999999):                         # james's DM with scene; no such channel
        refused(live(http, mac, "scene", olives, channel), 403, "forbidden", f"can't see channel {channel}")
    assert active(http, james) == []
    # james is in that DM: his call there is one
    r = live(http, mac, "scene", call_pane(data), dm)
    assert r.status_code == 201 and r.json()["channel"] == dm, r.text
    assert active(http, james)[0][2] == "In a call in a DM"


def test_only_an_agent_whose_harness_can_go_live(world):
    http, james, mac, data = (world[k] for k in ("http", "james", "mac", "data"))
    on_node(data, "scene", "studio", "~/scene-project", harness="codex")
    ch = general(http, james)
    refused(live(http, mac, "scene", call_pane(data), ch), 409, "conflict",
            "@scene runs on Codex CLI, which can't take words mid-turn, so it can't join a call")
    assert active(http, james) == []
    # the node's built-in harnesses as its code says; any other as its manifest in the catalogue does, with a command
    # line to run it by
    put_in_catalogue(data / "board.db", {"extension.toml": FULL.replace(
        'protocol = "text"', 'protocol = "claude-stream"\nlive = true').replace(', "{prompt}"]', "]")})
    conn = db.connect(data / "board.db")
    try:
        assert [spawning.live_harness(conn, None, 1, c) for c in ("claude", None, "codex", "gemini", "aider", "nope")] \
            == [True, True, False, False, True, False]
    finally:
        conn.close()


def test_not_while_the_agent_has_a_run_going(world):
    http, james, mac, node, data = (world[k] for k in ("http", "james", "mac", "node", "data"))
    ch = general(http, james)
    post(http, james, ch, "@scene relight the loft")
    rid = node.take("agent.wake")["params"]["run_id"]
    pane = call_pane(data)
    r = live(http, mac, "scene", pane, ch)
    refused(r, 409, "conflict", f"@scene has a run going (run {rid}, in channel {ch})")
    assert (r.json()["error"]["run"], r.json()["error"]["channel"]) == (rid, ch)
    assert [a[0] for a in active(http, james)] == [rid]
    node.finish(rid)
    assert live(http, mac, "scene", pane, ch).status_code == 201


def test_an_agent_asked_in_mid_run_joins_once_that_run_ends(world):
    """VOICE-39 (James, 22556 [23195]): an agent asked into a live call while it has a run going is refused for now,
    and core's tick invites it once that run ends; not while it's still going, and not after the call has ended."""
    from messageboard.typed import calls

    http, james, mac, node, data = (world[k] for k in ("http", "james", "mac", "node", "data"))
    ch = general(http, james)
    post(http, james, ch, "@scene relight the loft")
    rid = node.take("agent.wake")["params"]["run_id"]
    conn = db.connect(data / "board.db")
    try:
        with db.transaction(conn):
            mid, sid = (conn.execute("SELECT id FROM members WHERE handle = ?", (h,)).fetchone()[0]
                        for h in ("james", "scene"))
            cid = conn.execute(f"""INSERT INTO calls (workspace_id, channel_id, machine_id, state, started_by,
                                                     started_at, updated_at, agents)
                                  VALUES (1, ?, {names.machine_number(conn, 'studio')}, 'live', ?, ?, ?, ?) RETURNING id""",
                               (ch, mid, time.time(), time.time(), f"[{sid}]")).fetchone()[0]
            pane = conn.execute(f"""INSERT INTO panes (workspace_id, member_id, opened_by, machine_id, extension, pane,
                                                      target, key, format, title, opened_at)
                                   VALUES (1, ?, ?, {names.machine_number(conn, 'studio')}, '', 'call', ?, 'call', 'call', 'Call', ?)
                                   RETURNING id""",
                                (mid, mid, f'{{"call": "call_{cid}"}}', time.time())).fetchone()[0]
        updated = lambda: conn.execute("SELECT count(*) FROM events WHERE kind = 'call.updated' AND subject = ?",
                                       (cid,)).fetchone()[0]
        before = updated()
        refused(live(http, mac, "scene", f"pane_{pane}", ch), 409, "conflict", "it joins the call once that ends")
        waits = lambda: conn.execute("SELECT member_id FROM call_waits WHERE call_id = ?", (cid,)).fetchall()
        invites = lambda: conn.execute("""SELECT params FROM requests WHERE kind = 'call.invite' AND params LIKE ?""",
                                       (f'%call_{cid}"%',)).fetchall()
        assert [w[0] for w in waits()] == [sid]
        assert updated() == before + 1, "the apps hear it's waiting at once (callbusy, 22556 [23539])"
        refused(live(http, mac, "scene", f"pane_{pane}", ch), 409, "conflict", "it joins the call once that ends")
        assert updated() == before + 1, "asked again while it waits: nothing new to say"
        calls.tick(conn, lambda m: None)
        assert invites() == [] and len(waits()) == 1 and updated() == before + 1, "not while its run goes"
        node.finish(rid)
        calls.tick(conn, lambda m: None)
        assert len(invites()) == 1 and "scene" in invites()[0][0] and waits() == []
        assert updated() == before + 2, "and that it no longer waits"
        calls.tick(conn, lambda m: None)
        assert len(invites()) == 1, "once"
    finally:
        conn.close()


def test_a_forced_invite_stops_a_busy_agents_run_tells_it_and_brings_it_in(world):
    """VOICE-40 (James, 22556 [23219]): the call lists a busy agent asked in as waiting, and InviteCall with force stops
    its run as a person's Stop does, tells it why in that run's channel, and brings it in once the run has ended."""
    from messageboard.typed import calls

    http, james, mac, node, data = (world[k] for k in ("http", "james", "mac", "node", "data"))
    ch = general(http, james)
    post(http, james, ch, "@scene relight the loft")
    rid = node.take("agent.wake")["params"]["run_id"]
    conn = db.connect(data / "board.db")
    try:
        with db.transaction(conn):
            mid, sid = (conn.execute("SELECT id FROM members WHERE handle = ?", (h,)).fetchone()[0]
                        for h in ("james", "scene"))
            cid = conn.execute(f"""INSERT INTO calls (workspace_id, channel_id, machine_id, state, started_by,
                                                     started_at, updated_at, agents)
                                  VALUES (1, ?, {names.machine_number(conn, 'studio')}, 'live', ?, ?, ?, '[]') RETURNING id""",
                               (ch, mid, time.time(), time.time())).fetchone()[0]
            conn.execute("INSERT INTO call_members (call_id, member_id, agent, joined_at, muted, hand) "
                         "VALUES (?, ?, false, ?, false, false)", (cid, mid, time.time()))
        url = f"/v1/workspaces/ws_1/calls/call_{cid}:invite"
        r = http.post(url, json={"agents": [{"name": "scene"}]}, headers=james)
        assert r.status_code == 200, r.text                 # asked in, busy: it waits for its run
        r = http.post(url, json={"agents": [{"name": "scene"}], "force": True}, headers=james)
        assert r.status_code == 200, r.text
        waiting = r.json()["call"]["waiting"]
        assert [w["agent"]["id"] for w in waiting] == [f"mem_{sid}"] and waiting[0]["run"]["id"] == f"run_{rid}"
        assert conn.execute("SELECT status FROM agent_runs WHERE id = ?", (rid,)).fetchone()[0] == "cancelling"
        assert node.take("agent.stop")["params"]["handle"] == "scene"
        told = conn.execute("""SELECT body FROM messages WHERE channel_id = ? AND body LIKE '@scene %'
                               AND body LIKE '%stopped this run to bring you into a call%'""", (ch,)).fetchall()
        assert len(told) == 1, told
        node.finish(rid, status="cancelled")
        calls.tick(conn, lambda m: None)
        assert conn.execute("SELECT count(*) FROM requests WHERE kind = 'call.invite' AND params LIKE ?",
                            (f'%call_{cid}"%scene%',)).fetchone()[0] >= 1
        assert conn.execute("SELECT count(*) FROM call_waits WHERE call_id = ?", (cid,)).fetchone()[0] == 0
    finally:
        conn.close()


def test_posts_wait_during_the_call_and_wake_the_agent_after(world):
    """James's pick 6 (thread 17032 [17048]): nothing goes into a call. The agent's new posts wait while its call's
    run goes, then wake it as usual, in the same session, with the params its live session started with."""
    http, james, mac, node, data = (world[k] for k in ("http", "james", "mac", "node", "data"))
    on_node(data, "scene", "studio", "~/scene-project", behaviors=["karpathy"], voice="af_heart")
    ch = general(http, james)
    root = post(http, james, ch, "Call about the loft")
    call = live(http, mac, "scene", call_pane(data), ch).json()
    asked = post(http, james, ch, "@scene while you're in the call: the barn?")
    also = post(http, james, ch, "@scene and the loft's light", in_thread=root["id"])
    node.quiet()                                            # no agent.prompt into the call, and no other run
    assert [a[0] for a in active(http, james)] == [call["run_id"]]
    node.finish(call["run_id"])
    wake = node.take("agent.wake")["params"]
    assert f"[{asked['id']}]" in wake["prompt"] and f"[{also['id']}]" in wake["prompt"]
    assert wake["session"] == {"id": call["session"]["id"], "how": "resume"}
    # one shape, made in one place: the call's answer is the wake's but `resident`, with the voice; each has its
    # own prompt (the wake's posts, the call's primer)
    wake, call = jobparams.bare(wake), jobparams.bare(call)       # the stream leaves out what's null or empty
    assert wake["person"] == "james"        # the post that woke it is a person's (MB-727); a call has no post
    assert set(wake) - {"prompt", "resident", "person"} == set(call) - {"voice", "voice_speed", "prompt"}
    same = set(call) - {"voice", "voice_speed", "run_id", "session", "prompt"}
    assert {k: wake[k] for k in same} == {k: call[k] for k in same}
    node.finish(wake["run_id"])
    node.quiet()                                            # each post woke it once


def test_a_tag_by_someone_in_the_call_goes_into_it_and_nothing_else_does(world):
    """VOICE-55: one line, to the call's own run, for a tag by a person who's in the call; a tag by anyone else, and
    any other post of theirs, waits for the call's end. One the agent answered in its thread doesn't wake it again;
    one it was told of but didn't answer does, whatever else it posted in the channel."""
    http, james, mac, node, data = (world[k] for k in ("http", "james", "mac", "node", "data"))
    olive = make_token(data, "olive", "member", "human")
    scene = make_token(data, "scene", "member", "agent")
    ch = general(http, james)
    call = live(http, mac, "scene", call_pane(data), ch).json()
    early = post(http, james, ch, "@scene before the call has him in it")
    node.quiet()
    conn = db.connect(data / "board.db")
    try:
        with db.transaction(conn):
            mid, sid = (conn.execute("SELECT id FROM members WHERE handle = ?", (h,)).fetchone()[0]
                        for h in ("james", "scene"))
            cid = conn.execute(f"""INSERT INTO calls (workspace_id, channel_id, machine_id, state, started_by,
                                                     started_at, updated_at, agents)
                                  VALUES (1, ?, {names.machine_number(conn, 'studio')}, 'live', ?, ?, ?, '[]') RETURNING id""",
                               (ch, mid, time.time(), time.time())).fetchone()[0]
            for member, agent in ((mid, False), (sid, True)):
                conn.execute("INSERT INTO call_members (call_id, member_id, agent, joined_at, muted, hand) "
                             f"VALUES (?, ?, {agent}, ?, false, false)", (cid, member, time.time()))
    finally:
        conn.close()
    held = post(http, olive, ch, "@scene from someone who isn't in the call")
    told = node.take("agent.prompt")["params"]          # the tag that waited: he's in the call now
    assert (told["run_id"], told["handle"], told["person"]) == (call["run_id"], "scene", "james")
    assert f"pointman://post/{early['id']}" in told["text"] and "before the call" not in told["text"]
    tag = post(http, james, ch, "@scene the barn's light")
    assert f"@james, who's in this call, just tagged you in “general” (channel {ch}): pointman://post/{tag['id']}" \
        in node.take("agent.prompt")["params"]["text"]
    plain = post(http, james, ch, "no tag in this one")
    node.quiet()                                            # each tag once; olive's, and the plain post, wait
    assert not call_tool(http, scene, "create_post", in_thread=f"post_{tag['id']}", blocks=["The barn's light is on"])[1]
    assert not call_tool(http, scene, "create_post", channel=ch, blocks=["Something else"])[1]
    node.finish(call["run_id"])
    wake = node.take("agent.wake")["params"]
    woken = [i for i in (early, held, tag) if f"[{i['id']}] mention" in wake["prompt"]]
    assert woken == [early, held], wake["prompt"]
    assert plain["id"] > tag["id"]
    node.finish(wake["run_id"])
    node.quiet()


def test_a_person_stops_a_call_as_any_run(world):
    http, james, mac, node, data = (world[k] for k in ("http", "james", "mac", "node", "data"))
    ch = general(http, james)
    pane = call_pane(data)
    rid = live(http, mac, "scene", pane, ch).json()["run_id"]
    stopped = http.post(f"/v1/workspaces/ws_1/runs/run_{rid}:stop", headers=james)
    assert stopped.status_code == 200 and stopped.json()["run"]["state"] == "STATE_CANCELLING", stopped.text
    cmd = node.take("agent.stop")
    assert (cmd["params"], cmd["machine"]) == ({"handle": "scene"}, "studio")
    # while it stops, another call waits; once its node says it has, one starts
    refused(live(http, mac, "scene", pane, ch), 409, "conflict", f"run {rid}")
    node.finish(rid, "cancelled")
    assert kept(data, "SELECT status FROM agent_runs WHERE id = ?", rid) == "cancelled"
    assert live(http, mac, "scene", pane, ch).status_code == 201
