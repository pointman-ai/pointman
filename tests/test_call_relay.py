"""Agents from other machines in a call (VOICE-23, docs/dev/calls.md "Agents from other machines"), and agents
starting calls (VOICE-25). The call's node (studio) keeps every sound; an agent registered on another machine (cairn,
on nixos) runs its live session on its own node, and only its words travel as `call_relay` frames through core,
which checks each one and keeps none of them."""

import base64
import json
import logging
import os
import time

import pytest

from messageboard.server import db
from messageboard.typed import calls
from tests.fake_waker import general, on_node, post, world  # noqa: F401  (world is a fixture)
from tests.test_calls import WS, core, jobs, member, ok, report, sql, start, thread  # noqa: F401  (core is a fixture)
from tests.test_terminals import eventually, next_of, stream
from tests.test_v1 import machine_ref as machine

HOST = {"t": "hello", "protocol": 2, "node": "studio-rs", "machine": "studio", "version": "0.1.0",
        "kinds": ["pane.open", "call.start", "call.relay"]}
FAR = {**HOST, "node": "nixos-rs", "machine": "nixos"}


def relay(call: str, agent: str, op: str, **fields) -> dict:
    return {"t": "call_relay", "call": call, "agent": agent, "op": op, **fields}


def received(ws, limit=100) -> dict:
    """The next call_relay frame on a node's stream, without its type."""
    got = next_of(ws, "call_relay", limit=limit)
    return {k: v for k, v in got.items() if k != "t"}


def far_call(core, agents=("cairn",)) -> str:  # noqa: F811
    """A live call on studio, its agents on nixos (cairn's registry machine)."""
    on_node(core["data"], "cairn", "nixos", "~/cairn")
    cid = start(core, thread(core), machine=machine({"data": core["data"]}, "studio"),
                agents=[{"name": a} for a in agents])["id"]
    report(core, cid, [])
    return cid


def hosting(cid: str) -> dict:
    """The call's node's hello: it hosts the call (a hello without it would end it SHUTDOWN)."""
    return {**HOST, "calls": [cid]}


def test_words_go_both_ways_in_order_and_core_keeps_none(core):  # noqa: F811
    c = core["c"]
    cid = far_call(core)
    with stream(c, core["mac"], hosting(cid)) as host, stream(c, core["nixos"], FAR) as far:
        host.send_json(relay(cid, "cairn", "join", instructions="Be brief.", effort="low"))
        assert received(far) == {"call": cid, "agent": "cairn", "op": "join", "instructions": "Be brief.",
                                 "effort": "low"}
        far.send_json(relay(cid, "cairn", "joined", live="run_7", voice="af_heart"))
        assert received(host) == {"call": cid, "agent": "cairn", "op": "joined", "live": "run_7", "voice": "af_heart"}
        host.send_json(relay(cid, "cairn", "say", text="What's left for tonight?"))
        assert received(far)["text"] == "What's left for tonight?"
        for n, words in enumerate(("The node", " release,", " then the apps.")):
            far.send_json(relay(cid, "cairn", "text", seq=n, text=words))
        far.send_json(relay(cid, "cairn", "turn", seq=3, text="The node release, then the apps.", interrupted=False))
        got = [received(host) for _ in range(4)]
        assert [(g["op"], g["seq"]) for g in got] == [("text", 0), ("text", 1), ("text", 2), ("turn", 3)]
        host.send_json(relay(cid, "cairn", "interrupt"))
        assert received(far)["op"] == "interrupt"
        far.send_json(relay(cid, "cairn", "left", seq=4, reason="stopped"))
        assert received(host) == {"call": cid, "agent": "cairn", "op": "left", "seq": 4, "reason": "stopped"}
        # over: the session is gone, and a late say is refused back to the host
        host.send_json(relay(cid, "cairn", "say", text="Still there?"))
        late = received(host)
        assert (late["op"], late["reason"]) == ("left", "refused") and "no relayed session" in late["error"]
    assert "Still there" not in str(sql(core, "SELECT * FROM call_captions"))      # no words kept


def test_core_refuses_the_wrong_side_an_agent_not_asked_and_a_call_not_live(core):  # noqa: F811
    c = core["c"]
    cid = far_call(core)
    sql(core, "INSERT INTO members (handle, name, kind, created_at) VALUES ('scene', 'Scene', 'agent', 0)")
    on_node(core["data"], "scene", "nixos", "~/scene")
    with stream(c, core["mac"], hosting(cid)) as host, stream(c, core["nixos"], FAR) as far:
        far.send_json(relay(cid, "cairn", "join"))                    # a join is the call's node's
        got = received(far)
        assert (got["reason"], got["op"]) == ("refused", "left") and "studio" in got["error"]
        host.send_json(relay(cid, "scene", "join"))                   # scene wasn't asked in
        assert "wasn't asked" in received(host)["error"]
        host.send_json(relay("call_999", "cairn", "join"))
        assert "no call_999" in received(host)["error"]
        host.send_json(relay(cid, "cairn", "join"))
        assert received(far)["op"] == "join"
        host.send_json(relay(cid, "cairn", "text", seq=0, text="I'm cairn"))   # the agent's words are its node's
        got = received(host)
        assert got["reason"] == "refused" and "nixos" in got["error"]
        far.send_json(relay(cid, "cairn", "say", text="hello"))       # and what it hears the host's
        assert received(far)["reason"] == "refused"
        # a call that's starting isn't live yet
        waiting = start(core, thread(core), machine=machine({"data": core["data"]}, "studio"),
                        agents=[{"name": "cairn"}])["id"]
        host.send_json(relay(waiting, "cairn", "join"))
        assert "isn't live" in received(host)["error"]


def test_an_agent_node_not_there_or_going_away_ends_its_sessions(core):  # noqa: F811
    c = core["c"]
    cid = far_call(core)
    with stream(c, core["mac"], hosting(cid)) as host:
        host.send_json(relay(cid, "cairn", "join"))                   # no node on nixos: unreachable
        got = received(host)
        assert (got["op"], got["reason"]) == ("left", "unreachable") and "nixos" in got["error"]
        with stream(c, core["nixos"], FAR) as far:
            host.send_json(relay(cid, "cairn", "join"))
            assert received(far)["op"] == "join"
        # nixos's stream dropped: the host hears the session is gone, and the call carries on
        got = received(host)
        assert (got["op"], got["reason"]) == ("left", "unreachable")
        assert ok(c.get(f"{WS}/calls/{cid}", headers=core["james"]))["call"]["state"] == "STATE_LIVE"
        relay_ = c.app.state.ctx.streams.calls
        assert relay_.sessions == {}


def test_the_host_going_or_the_call_ending_leaves_each_agent(core):  # noqa: F811
    c = core["c"]
    cid = far_call(core)
    with stream(c, core["nixos"], FAR) as far:
        with stream(c, core["mac"], hosting(cid)) as host:
            host.send_json(relay(cid, "cairn", "join"))
            assert received(far)["op"] == "join"
        assert received(far) == {"call": cid, "agent": "cairn", "op": "leave"}     # its host's stream dropped
        with stream(c, core["mac"], hosting(cid)) as host:
            host.send_json(relay(cid, "cairn", "join"))               # the host invites it again
            assert received(far)["op"] == "join"
            ok(c.post(f"{WS}/calls/{cid}:end", headers=core["james"]))
            assert received(far) == {"call": cid, "agent": "cairn", "op": "leave"}
            eventually(lambda: c.app.state.ctx.streams.calls.sessions == {})


def test_an_agent_node_takes_its_part_by_call_relay_not_call_start(core):  # noqa: F811
    """VOICE-27: an agent's node runs its relayed session by listing call.relay (no job), whether or not it hosts calls
    itself; one that doesn't list it (an older node) is refused at once, saying why, not left to time out."""
    c = core["c"]
    cid = far_call(core)
    relays_only = {**FAR, "kinds": ["call.relay"]}                    # no extensions, no engine: hosts no calls
    older = {**FAR, "kinds": ["pane.open", "call.start"]}            # hosts calls, but runs no relayed sessions
    with stream(c, core["mac"], hosting(cid)) as host:
        with stream(c, core["nixos"], relays_only) as far:
            host.send_json(relay(cid, "cairn", "join"))
            assert received(far)["op"] == "join"
            far.send_json(relay(cid, "cairn", "joined", live="run_7"))
            assert received(host)["op"] == "joined"
            far.send_json(relay(cid, "cairn", "left", seq=0, reason="left"))
            assert received(host)["op"] == "left"
        with stream(c, core["nixos"], older):
            host.send_json(relay(cid, "cairn", "join"))
            got = received(host)
            assert (got["op"], got["reason"]) == ("left", "refused")
            assert got["error"] == "nixos's node doesn't run relayed sessions (an older node): it doesn't list call.relay"
        host.send_json(relay(cid, "cairn", "join"))
        got = received(host)
        assert (got["op"], got["reason"], got["error"]) == ("left", "unreachable", "nixos's node isn't on the stream")
    assert c.app.state.ctx.streams.calls.sessions == {}


def test_core_passes_the_direct_path_and_secret_on_whole_keeps_neither_and_drops_hello_and_ack(core, caplog):  # noqa: F811
    """VOICE-28: the host's join carries its direct path and the session's secret, and each frame its n. Core passes
    them to the agent's node as sent and keeps none of them, in a log line or a row. hello and ack go on the direct
    stream between the two nodes only: through core they're dropped with a log line, never answered with left (which
    would end the session), and the session carries on."""
    caplog.set_level(logging.DEBUG)
    c = core["c"]
    cid = far_call(core)
    secret = os.urandom(32)
    b64 = base64.b64encode(secret).decode()
    direct = {"port": 7431, "addrs": ["192.168.1.20"], "iroh": "k3jd8s2l", "relay": "https://euw1-1.relay.iroh.network/"}
    with stream(c, core["mac"], hosting(cid)) as host, stream(c, core["nixos"], FAR) as far:
        host.send_json(relay(cid, "cairn", "join", n=1, effort="low", direct=direct, secret=b64))
        assert received(far) == {"call": cid, "agent": "cairn", "op": "join", "n": 1, "effort": "low",
                                 "direct": direct, "secret": b64}
        far.send_json(relay(cid, "cairn", "joined", n=1, live="run_7"))
        assert received(host) == {"call": cid, "agent": "cairn", "op": "joined", "n": 1, "live": "run_7"}
        far.send_json(relay(cid, "cairn", "hello", secret=b64))                     # misrouted: dropped, no answer
        far.send_json(relay(cid, "cairn", "ack", acked=1))
        host.send_json(relay(cid, "cairn", "ack", acked=1))
        host.send_json(relay(cid, "cairn", "say", n=2, text="Still there?"))       # no left came: it goes on, both ways
        assert received(far) == {"call": cid, "agent": "cairn", "op": "say", "n": 2, "text": "Still there?"}
        far.send_json(relay(cid, "cairn", "text", n=2, seq=0, text="Still here"))
        assert received(host) == {"call": cid, "agent": "cairn", "op": "text", "n": 2, "seq": 0, "text": "Still here"}
    dropped = [r.getMessage() for r in caplog.records if "through core: dropped" in r.getMessage()]
    assert [m.split(" sent ")[1].split(" ")[0] for m in dropped] == ["hello", "ack", "ack"]
    assert "connected as" in caplog.text                                               # the log was caught
    assert b64 not in caplog.text and secret.hex() not in caplog.text
    tables = sql(core, "SELECT table_name FROM information_schema.tables WHERE table_schema = current_schema() "
                       "AND table_type = 'BASE TABLE'")
    assert len(tables) > 20
    for t in tables:
        name = t["table_name"]
        kept = sql(core, f'SELECT count(*) AS n FROM "{name}" r WHERE r::text LIKE ? OR r::text LIKE ?',
                   (f"%{b64}%", f"%{secret.hex()}%"))
        assert kept[0]["n"] == 0, name


def test_core_drops_a_turns_frames_and_look_and_looked_and_logs_no_image(core, caplog):  # noqa: F811
    """VOICE-32 (call-video.md, "Never through core"): what's shown goes on the direct stream only. A say with
    `shown`, a look and its looked that come through core are dropped with a log line naming them, never `left`; the
    line has no image, and the session carries on. A say with no `shown` goes on as before."""
    caplog.set_level(logging.DEBUG)
    c = core["c"]
    cid = far_call(core)
    jpeg = base64.b64encode(b"\xff\xd8\xff\xe0" + os.urandom(64)).decode()
    shown = [{"caption": "James's screen (Display 1)", "jpeg": jpeg}]
    with stream(c, core["mac"], hosting(cid)) as host, stream(c, core["nixos"], FAR) as far:
        host.send_json(relay(cid, "cairn", "join", n=1))
        assert received(far)["op"] == "join"
        host.send_json(relay(cid, "cairn", "say", n=2, text="What's this?", shown=shown))      # dropped, frames and all
        far.send_json(relay(cid, "cairn", "look", id=4, share="share_7", region={"x": 0, "y": 0, "w": 0.5, "h": 0.5}))
        host.send_json(relay(cid, "cairn", "looked", id=4, shown=shown))
        host.send_json(relay(cid, "cairn", "looked", id=5, error="nothing is shared"))
        host.send_json(relay(cid, "cairn", "say", n=3, text="Still there?"))                   # no left came: it goes on
        assert received(far) == {"call": cid, "agent": "cairn", "op": "say", "n": 3, "text": "Still there?"}
        far.send_json(relay(cid, "cairn", "text", n=3, seq=0, text="Still here"))
        assert received(host)["text"] == "Still here"
    dropped = [r.getMessage() for r in caplog.records if "through core: dropped" in r.getMessage()]
    assert [m.split(" sent ")[1].split(" ")[0] for m in dropped] == ["say", "look", "looked", "looked"]
    assert "with 1 frame(s)" in dropped[0]
    assert jpeg not in caplog.text and jpeg[:40] not in caplog.text


def live(c, headers, handle, machine, **body):
    return c.post(f"/v1/node/agents/{handle}/live", params={"machine": machine}, json=body, headers=headers)


def test_the_agents_own_node_starts_its_session_for_the_calls_starter(core):  # noqa: F811
    c = core["c"]
    cid = far_call(core)
    root = int(ok(c.get(f"{WS}/calls/{cid}", headers=core["james"]))["call"]["thread"]["id"][4:])
    r = live(c, core["nixos"], "cairn", "nixos", call=cid, thread=root)
    assert r.status_code == 201, r.text
    run = sql(core, "SELECT *, (SELECT name FROM machines WHERE id = agent_runs.machine_id) AS machine FROM agent_runs WHERE id = ?", (r.json()["run_id"],))[0]
    assert run["call_pane"] == cid and run["asked_by"] == int(member(core, "james")[4:])     # the starter's
    assert run["status"] == "running" and run["activity"].startswith("In a call in #")
    sql(core, "UPDATE agent_runs SET status = 'done' WHERE id = ?", (run["id"],))
    # only the agent's own machine, a call hosted elsewhere, an agent asked in, a call that's live, one of the two
    assert live(c, core["mac"], "cairn", "studio", call=cid, thread=root).status_code == 404     # not studio's agent
    on_node(core["data"], "cairn", "studio", "~/cairn")
    assert live(c, core["mac"], "cairn", "studio", call=cid, thread=root).status_code == 409     # hosted right here
    on_node(core["data"], "cairn", "nixos", "~/cairn")
    other = start(core, thread(core), machine=machine({"data": core["data"]}, "studio"))["id"]
    report(core, other, [])
    r = live(c, core["nixos"], "cairn", "nixos", call=other, thread=root)
    assert r.status_code == 403 and "wasn't asked" in r.text
    assert live(c, core["nixos"], "cairn", "nixos", call="call_999", thread=root).status_code == 404
    assert live(c, core["nixos"], "cairn", "nixos", call=cid, pane="pane_1", thread=root).status_code == 422
    assert live(c, core["nixos"], "cairn", "nixos", thread=root).status_code == 422


def test_the_agents_node_names_only_the_call_and_core_takes_its_thread(core):  # noqa: F811
    c = core["c"]
    cid = far_call(core)
    root = int(ok(c.get(f"{WS}/calls/{cid}", headers=core["james"]))["call"]["thread"]["id"][4:])
    r = live(c, core["nixos"], "cairn", "nixos", call=cid)           # a join frame has no thread: the call's own
    assert r.status_code == 201, r.text
    assert r.json()["thread"] == root
    run = sql(core, "SELECT *, (SELECT name FROM machines WHERE id = agent_runs.machine_id) AS machine FROM agent_runs WHERE id = ?", (r.json()["run_id"],))[0]
    assert run["thread_id"] == root and run["call_pane"] == cid
    sql(core, "UPDATE agent_runs SET status = 'done' WHERE id = ?", (run["id"],))
    elsewhere = int(thread(core)[4:])
    r = live(c, core["nixos"], "cairn", "nixos", call=cid, thread=elsewhere)   # one given must be the call's
    assert r.status_code == 403 and f"isn't in thread {elsewhere}" in r.text
    r = live(c, core["nixos"], "cairn", "nixos", pane="pane_1")      # a pane's session still names its thread
    assert r.status_code == 422 and "names the call's thread" in r.text


def test_an_agent_starts_a_call_and_its_seat_joins_when_its_run_ends(core):  # noqa: F811
    c = core["c"]
    on_node(core["data"], "cairn", "nixos", "~/cairn")
    thr = thread(core)                                       # james posted it: he's the thread's people
    sql(core, "INSERT INTO agent_runs (member_id, status, started_at) SELECT id, 'running', ? FROM members "
              "WHERE handle = 'cairn'", (time.time(),))       # the run it starts the call from
    call = start(core, thr, who="cairn")
    cid = call["id"]
    assert call["startedBy"]["id"] == member(core, "cairn") and call["agents"] == [{"id": member(core, "cairn"),
                                                                                    "name": "cairn"}]
    assert call["machine"]["name"] == "nixos"               # its own machine, as the first agent's
    [job] = jobs(core, "call.start")
    assert "agents" not in job["params"] and job["params"]["wait_for_people"] == 600   # it waits; 10 min for people
    card = ok(c.get(f"{WS}/posts/{call['post']['id']}", headers=core["james"]))["post"]
    assert "Cairn started a call" in card["blocks"][0]["text"]["markdown"]
    # one call of its own at a time
    r = c.post(f"{WS}/calls:start", headers=core["cairn"], json={"thread": {"id": thread(core)}})
    assert r.status_code == 409 and r.json()["error"]["call"]["id"] == cid
    # on the thread's people's Needs you, with Join
    [rec] = sql(core, "SELECT * FROM needs_records WHERE id = ?", (f"core/calls/{cid}",))
    assert rec["state"] == "blocked" and "Join" in rec["action"]
    assert f"pointman://thread/{thr[4:]}?post={call['post']['id'][5:]}" in rec["action"]     # on its card
    assert int(member(core, "james")[4:]) in json.loads(rec["members"])
    [audited] = sql(core, "SELECT * FROM audit WHERE action = 'call.start'")
    assert audited["member_id"] == int(member(core, "cairn")[4:])
    # live, but its run goes on: no invite yet; its run ends: its seat joins
    report(core, cid, [], who="nixos")
    conn = db.connect(core["data"] / "board.db")
    try:
        calls.tick(conn, lambda m: None)
        assert jobs(core, "call.invite") == []
        sql(core, "UPDATE agent_runs SET status = 'done' WHERE member_id = ?", (int(member(core, "cairn")[4:]),))
        calls.tick(conn, lambda m: None)
        calls.tick(conn, lambda m: None)                     # once only
    finally:
        conn.close()
    [invite] = jobs(core, "call.invite")
    assert invite["params"] == {"call": cid, "agents": ["cairn"]} and invite["machine"] == "nixos"
    # an agent ends only a call it started; ended: off Needs you
    theirs = start(core, thread(core), machine=machine({"data": core["data"]}, "studio"))["id"]
    assert c.post(f"{WS}/calls/{theirs}:end", headers=core["cairn"]).status_code == 403
    ended = ok(c.post(f"{WS}/calls/{cid}:end", headers=core["cairn"]))["call"]
    assert ended["endReason"] == "END_REASON_ENDED" and ended["endedBy"]["id"] == member(core, "cairn")
    assert sql(core, "SELECT * FROM needs_records WHERE id = ?", (f"core/calls/{cid}",)) == []


def test_a_person_starts_with_no_wait_and_an_idle_agent_joins_at_once(core):  # noqa: F811
    on_node(core["data"], "cairn", "nixos", "~/cairn")
    cid = start(core, thread(core), who="cairn")["id"]     # no run going: its seat is in call.start
    [job] = jobs(core, "call.start")
    assert job["params"]["agents"] == ["cairn"] and sql(core, "SELECT starter_waits FROM calls")[0]["starter_waits"] is False
    assert cid.startswith("call_")


@pytest.fixture
def agent_rest(monkeypatch):
    """Agents' tokens on the REST routes (MB_AGENT_REST), set before the app starts: the typed calls an agent makes
    through MCP, made here over HTTP."""
    monkeypatch.setenv("MB_AGENT_REST", "1")


def test_a_mention_between_its_run_and_its_seat_doesnt_wake_the_starter(agent_rest, world):  # noqa: F811
    """shipwright [22020]: once the run an agent started its call from ends, its seat joins (call.invite); a mention
    in between mustn't wake it, or its seat meets a run going and never joins. What's new waits until the call ends,
    as for any call's live session."""
    http, james, scene, mac, node, data = (world[k] for k in ("http", "james", "scene", "mac", "node", "data"))
    ch = general(http, james)
    root = post(http, james, ch, "@scene start a call about the loft")
    run = node.take("agent.wake")["params"]["run_id"]                 # the run it starts the call from
    r = http.post(f"{WS}/calls:start", headers=scene, json={"thread": {"id": f"thr_{root['id']}"}})
    assert r.status_code == 200, r.text
    cid = r.json()["call"]["id"]
    node.finish(run)
    gap = post(http, james, ch, "@scene the barn too, while you're joining")
    node.quiet()                                                      # held: no wake into the gap
    conn = db.connect(data / "board.db")
    try:
        ok(http.post(f"{WS}/calls/{cid}:report", headers=mac, json={"members": []}))
        calls.tick(conn, lambda m: None)
    finally:
        conn.close()
    assert [j["params"]["agents"] for j in jobs({"data": data}, "call.invite")] == [["scene"]]
    node.quiet()
    ok(http.post(f"{WS}/calls/{cid}:end", headers=scene))            # its own call, ended: what waited wakes it
    wake = node.take("agent.wake")["params"]
    assert f"[{gap['id']}]" in wake["prompt"]
