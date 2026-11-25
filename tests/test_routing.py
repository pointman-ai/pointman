"""Routing (routing.py): for a person's post in a channel with no @mention, whom today's rule wakes; and in shadow on the nodes, the
router.decide job its node gets, and v1's decision under P1 when the node answers, logged beside today's wakes. Nothing
the shadow logs wakes anyone."""

import json
from pathlib import Path

import pytest
from fastapi.testclient import TestClient

from messageboard.server import board, db, ext_commands, names, needs, node_health, routing, settings, stream, waking
from messageboard.server.app import create_app
from messageboard.typed import jobparams
from tests.test_board import call, line, num
from tests.test_server import make_token

V1 = "/v1/workspaces/ws_1"


@pytest.fixture
def env(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    for name in ("ROUTER_NODES", "ROUTER_APP_NODES", "ROUTER_INPUT", "ROUTER_BACKUPS"):
        monkeypatch.delenv(f"MB_{name}", raising=False)
        monkeypatch.delenv(f"POINTMAN_{name}", raising=False)
    data = tmp_path / "server"
    c = TestClient(create_app(data))
    c.__enter__()
    james = make_token(data, "james", "member", "human")
    admin = make_token(data, "admin", "admin", "human")
    agents = {h: make_token(data, h, "member", "agent") for h in ("scene", "editor", "spark-voice")}
    nixos = make_token(data, "nixos", "agent")          # nixos's node
    conn = db.connect(data / "board.db")
    machine = {m: names.machine_number(conn, m) for m in ("nixos", "mac-m4", "jamess-macbook-air")}
    for handle, description, on in (("scene", "The Blender virtual set", "mac-m4"),
                                    ("editor", "Cuts and Resolve timelines", "nixos"),
                                    ("spark-voice", "Spark's voice pipeline", "jamess-macbook-air")):
        conn.execute("UPDATE members SET wake = 1, description = ?, wake_machine_id = ? WHERE handle = ?",
                     (description, machine[on], handle))
    yield {"c": c, "james": james, "admin": admin, "agents": agents, "nixos": nixos, "conn": conn,
           "data": data}
    conn.close()
    c.__exit__(None, None, None)


def nodes(monkeypatch, online=("nixos", "mac-m4"), router=("nixos",)):
    """Which machines are on, and which of them run the router extension; posts from the apps go to mac-m4, else nixos
    (as James's server sets it: core's default is none)."""
    monkeypatch.setenv("MB_ROUTER_APP_NODES", "mac-m4,nixos")
    monkeypatch.setattr(needs, "online_machines", lambda conn: set(online))
    monkeypatch.setattr(ext_commands, "machines_running", lambda conn, ext: list(router) if ext == "router" else [])


def channel(env, name="Loft", body="Opening post"):
    """A new channel of James's, with his first post in it: its id."""
    made = env["c"].post(f"{V1}/channels", json={"name": name}, headers=env["james"])
    assert made.status_code == 201, made.text
    cid = num(made.json()["channel"]["id"])
    post(env, cid, body)
    return cid


def post(env, cid, body, who="james", in_thread=None):
    """A post in the channel (or a reply in in_thread's thread), James's or an agent's (create_post): its id."""
    if who == "james":
        return env["c"].post(f"/api/channels/{cid}/messages", json={"body": body, "in_thread": in_thread},
                             headers=env["james"]).json()["id"]
    where = {"in_thread": f"post_{in_thread}"} if in_thread else {"channel": f"ch_{cid}"}
    text, err = call(env["c"], env["agents"][who], "create_post", blocks=[body], **where)
    assert not err, text
    return num(line(text, "id"))


def test_today_rules_and_candidates(env):
    cid = channel(env)
    post(env, cid, "Relit the loft.", "scene")
    post(env, cid, "Cut is ready.", "editor")
    p = routing.plan(env["conn"], post(env, cid, "what's the latest?"))
    assert p["today"] == ["scene", "editor"]            # every agent in the channel wakes today
    assert p["rules"] == ["editor"]                     # the last agent to post
    assert p["candidates"] == ["scene", "editor"]
    assert set(p["labels"]) == {"scene", "editor"} and "Resolve" in p["labels"]["editor"]
    assert "Previous post, by @editor: Cut is ready." in p["state"]


def test_the_rules_decide_who_wakes(env):
    """James, thread 868 [3843]: the rules decide now, not every agent in the channel. A post with no
    @mention wakes the last agent to post (or the agents your own post just named); the others still
    have it in their inbox for take_inbox."""
    from messageboard.server import board

    cid = channel(env)
    post(env, cid, "Relit the loft.", "scene")
    post(env, cid, "Cut is ready.", "editor")
    asked = post(env, cid, "what's the latest?")

    def woken():
        return {h for h, items in board.pending_wakes(env["conn"]).items() if any(i["id"] == asked and not i.get("skip") for i in items)}

    assert woken() == {"editor"}                         # not scene, who also posted here
    assert any(row["id"] == asked for row, _ in board.inbox(env["conn"], env["conn"].execute(      # still in scene's
        "SELECT id FROM members WHERE handle = 'scene'").fetchone()[0], limit=50, wakes=True))     # take_inbox
    # continuing a post that named an agent: that agent
    post(env, cid, "@scene brighter please")
    more = post(env, cid, "and warmer")
    assert {h for h, items in board.pending_wakes(env["conn"]).items() if any(i["id"] == more and not i.get("skip") for i in items)} == {"scene"}


def test_continuing_a_post_that_named_agents_goes_to_them(env):
    cid = channel(env)
    post(env, cid, "Relit the loft.", "scene")
    post(env, cid, "@editor can you cut the first minute")      # a mention: routing skips it
    p = routing.plan(env["conn"], post(env, cid, "and keep it under 60 seconds"))
    assert p["rules"] == ["editor"] and p["today"] == ["scene"]


def test_what_routing_leaves_alone(env):
    cid = channel(env)
    post(env, cid, "Relit the loft.", "scene")
    conn = env["conn"]
    assert routing.plan(conn, post(env, cid, "@scene brighter please")) is None          # a mention
    assert routing.plan(conn, post(env, cid, "Done.", "scene")) is None                  # an agent's post
    assert routing.plan(conn, post(env, cid, "/pin https://example.com docs")) is None   # a command
    dm = env["c"].post("/api/dms", json={"handle": "scene"}, headers=env["james"]).json()["id"]
    m = env["c"].post(f"/api/channels/{dm}/messages", json={"body": "hi"}, headers=env["james"]).json()["id"]
    assert routing.plan(conn, m) is None                                                  # a DM


def test_an_agent_in_the_channel_by_a_reply_or_by_joining_is_a_candidate_until_it_leaves(env):
    cid = channel(env, "Voice", "voice work")
    conn = env["conn"]
    empty = routing.plan(conn, post(env, cid, "anyone here?"))
    assert empty["today"] == empty["rules"] == empty["candidates"] == []             # no agent is in it yet
    first = post(env, cid, "barge-in cuts the agent off")
    post(env, cid, "Barge-in fixed.", "spark-voice", in_thread=first)
    joined = env["c"].post(f"{V1}/channels/ch_{cid}:join", json={}, headers=env["agents"]["scene"])
    assert joined.status_code == 200, joined.text
    mid = post(env, cid, "the agent voice sounds crackly on staging")
    p = routing.plan(conn, mid)
    assert p["today"] == p["candidates"] == ["spark-voice", "scene"]                 # those that posted first
    assert p["rules"] == ["spark-voice"]                                             # the last to post, in a thread too
    m = conn.execute("SELECT * FROM messages WHERE id = ?", (mid,)).fetchone()
    b = routing.bench_plan(conn, m, p["candidates"], routing.wakeable(conn))
    assert b["case"] == "no agent yet" and b["rules"] == []                          # none in the channel's own stream
    left = env["c"].post(f"{V1}/channels/ch_{cid}:leave", json={}, headers=env["agents"]["spark-voice"])
    assert left.status_code == 200, left.text
    p = routing.plan(conn, post(env, cid, "any better now?"))
    assert p["today"] == p["candidates"] == ["scene"] and p["rules"] == []


# ---------------------------------------------------------------- in shadow on the nodes

def james_id(env):
    return env["conn"].execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]


def thread_reply(env, cid, to, body, machine=None):
    """James's reply to a post, in its thread (from a machine, or from the apps: none)."""
    with db.transaction(env["conn"]):
        return board.post(env["conn"], cid, james_id(env), body, in_thread=to, reply_to=to, machine=machine)


def job_of(env, mid):
    row = env["conn"].execute("SELECT job FROM routing_log WHERE message_id = ?", (mid,)).fetchone()
    return env["conn"].execute(f"{names.JOBS} WHERE id = ?", (row["job"],)).fetchone() if row and row["job"] else None


def logged(env, mid):
    return next(r for r in env["c"].get("/api/admin/routing", headers=env["admin"]).json()["decisions"]
                if r["message_id"] == mid)


FIT = "jev-v3-fit"          # the model the nodes run (a node's `model_name`), whose combiner P1 has
ONE_CALL = "jev-v3-fit-1call"   # the one they switch to (JEV-87): the gate and the route in one call, its own combiner


def answer(env, rid, **result):
    r = env["c"].patch(f"/api/requests/{rid}", headers=env["nixos"], json={"status": "done", "result": {
        "model": FIT, "weights_sha256": "0123456789ab", "device": "cuda", "threads": 1, "ms": 23.5, "load_ms": 0,
        **result}})
    assert r.status_code == 200, r.text


def test_v1_reads_the_posts_own_stream_and_today_is_whom_it_wakes(env):
    """A reply in a thread: today's rule (plan) reads the newest post anywhere in the channel, the bench's plan its own
    thread, as v1 was trained; today it wakes the agent it replies to."""
    cid = channel(env)
    scene = post(env, cid, "Relit the loft.", "scene")
    post(env, cid, "Cut is ready.", "editor")
    mid = thread_reply(env, cid, scene, "warmer please")
    conn = env["conn"]
    p = routing.plan(conn, mid)
    assert p["rules"] == ["editor"] and p["candidates"] == ["scene", "editor"]       # today's rule: unchanged
    m = conn.execute("SELECT * FROM messages WHERE id = ?", (mid,)).fetchone()
    b = routing.bench_plan(conn, m, p["candidates"], routing.wakeable(conn))
    assert b["lines"] == ["Channel “Loft”.", "Previous post, by @scene: Relit the loft.",
                          "New post, by @james: warmer please"]
    assert b["case"] == "several agents" and b["rules"] == ["scene"]
    assert b["feats"]["scene"] == {"last": 1.0, "reply": 1.0, "recency": 1.0, "count": pytest.approx(0.6931, abs=1e-4),
                                   "named": 0.0, "wrec": 0.5, "hours": pytest.approx(0, abs=0.01)}
    assert b["feats"]["editor"]["recency"] == 0.1 and b["feats"]["editor"]["count"] == 0.0   # not in this stream
    assert b["feats"]["editor"]["wrec"] == 1.0                                               # newest in the channel
    assert routing.woken(conn, m, p, routing.wakeable(conn)) == ["scene"]


def test_a_post_after_a_relay_of_your_words_continues_with_the_agent_it_named(env):
    """JEV-61 (thread 25460, post 43412): page comments @spacesheep handed to @editor, then James's "can I get a response
    here" went to the agent that had posted last instead, by the combiner's last and recency. After an extension
    robot's post naming agents, the bench's plan continues with them, as after your own; after @board's notice it
    doesn't, and today's rule is unchanged."""
    from messageboard.server import robots, thread_status

    cid = channel(env)
    post(env, cid, "Relit the loft.", "scene")
    post(env, cid, "Cut is ready.", "editor")
    conn = env["conn"]
    with db.transaction(conn):
        relay = robots.extension_robot(conn, 1, "spacesheep")
        notice = thread_status.board_member(conn)
        board.post(conn, cid, relay, "@scene\n\n```\nwarmer light?\n```\n\nFrom spacesheep.dev (a comment "
                                                 "on the page, not signed).")
    wake = routing.wakeable(conn)
    m = conn.execute("SELECT * FROM messages WHERE id = ?", (post(env, cid, "can I get a response here"),)).fetchone()
    p = routing.plan(conn, m["id"])
    b = routing.bench_plan(conn, m, p["candidates"], wake)
    assert b["case"] == "continuation" and b["rules"] == ["scene"]
    assert routing.decide(b["case"], b["rules"], b["candidates"], b["feats"], 0.9, {"scene": 0.2, "editor": 0.9},
                          {"scene", "editor"}, model=FIT)["pick"] == ["scene"]
    assert p["rules"] == ["editor"]                                  # today's rule: the last agent to post, as before

    with db.transaction(conn):
        board.post(conn, cid, notice, "⏰ @scene you said you'd report here within 1h.")
    m = conn.execute("SELECT * FROM messages WHERE id = ?", (post(env, cid, "any news?"),)).fetchone()
    b = routing.bench_plan(conn, m, p["candidates"], wake)
    assert b["case"] == "several agents" and b["rules"] == ["editor"]


def test_p1_v2_reads_the_whole_channel_so_a_stale_poster_in_the_channel_itself_doesnt_win(env):
    """JEV-64 (thread 25460, post 43510): a channel that talks in threads. Its own newest agent post was
    20 h old, and editor had answered in a thread since. The stream's signals (last, recency, count) all favour
    the stale poster, and v1's combiner woke it. P1 v2 also reads the whole channel, each agent's rank there and hours
    since its newest post, and picks editor; given the stale poster's whole-channel signals, the same scores wouldn't."""
    cid = channel(env)
    opening = env["conn"].execute("SELECT MIN(id) FROM messages WHERE channel_id = ?", (cid,)).fetchone()[0]
    stale = post(env, cid, "(Sent here by mistake, please ignore.)", "scene")
    conn = env["conn"]
    with db.transaction(conn):
        conn.execute("UPDATE messages SET created_at = created_at - 20 * 3600 WHERE id = ?", (stale,))
        board.post(conn, cid, member_id(env, "editor"), "Charts are on the page.", in_thread=opening)
    m = conn.execute("SELECT * FROM messages WHERE id = ?", (post(env, cid, "can I get the loss too?"),)).fetchone()
    p = routing.plan(conn, m["id"])
    b = routing.bench_plan(conn, m, p["candidates"], routing.wakeable(conn))
    assert b["case"] == "several agents" and b["rules"] == ["scene"]
    s, e = b["feats"]["scene"], b["feats"]["editor"]
    assert (s["last"], s["recency"], e["recency"], e["count"]) == (1.0, 1.0, 0.1, 0.0)      # the stream is scene's
    assert (s["wrec"], e["wrec"]) == (0.5, 1.0)                                             # the channel, editor's
    assert s["hours"] == pytest.approx(3.0445, abs=0.01) and e["hours"] == pytest.approx(0, abs=0.01)   # log1p(20)
    scores, up = {"scene": 0.3, "editor": 0.4}, {"scene", "editor"}
    d = lambda feats: routing.decide(  # noqa: E731
        b["case"], b["rules"], b["candidates"], feats, 0.9, scores, up, model=FIT)
    assert d(b["feats"])["pick"] == ["editor"]
    assert d(dict(b["feats"], editor=dict(e, wrec=s["wrec"], hours=s["hours"])))["pick"] == ["scene"]   # as stale


def test_a_post_goes_to_its_node_and_p1_decides_when_it_answers(env, monkeypatch):
    nodes(monkeypatch)
    path = env["data"] / "board.db"
    cid = channel(env)
    cursor, _ = routing.ask_once(path, None)             # starts at the newest post: no backfill
    post(env, cid, "Relit the loft.", "scene")
    post(env, cid, "Cut is ready.", "editor")
    mid = post(env, cid, "what's the latest?")             # from the apps: mac-m4 has no router, so nixos
    cursor, asked = routing.ask_once(path, cursor)
    assert cursor >= mid and asked == 1
    job = job_of(env, mid)
    params = json.loads(job["params"])
    assert (job["kind"], job["machine"], job["created_by"], job["member_id"]) == ("router.decide", "nixos", "routing",
                                                                                 None)
    assert params == {"post": f"post_{mid}", "candidates": {"scene": "The Blender virtual set",
                                                            "editor": "Cuts and Resolve timelines"},
                      "order": ["scene", "editor"],
                      "state": "Channel “Loft”.\nPrevious post, by @editor: Cut is ready.\n"
                               "New post, by @james: what's the latest?",
                      "need_router": True, "cutoff": 0.05}
    # nobody's job list shows it, and a listing gets only which post it's for
    listed = env["c"].get("/api/requests", headers=env["james"]).json()
    assert [r["params"] for r in listed if r["id"] == job["id"]] == [{"post": f"post_{mid}"}]
    assert env["c"].get(f"/v1/workspaces/ws_1/jobs/job_{job['id']}", headers=env["james"]).status_code == 404
    assert routing.ask_once(path, cursor)[1] == 0        # asked once

    # the model's top is scene by a little, but the combiner weighs editor's being the last to post: P1 picks editor.
    # Router 0.1.6's calibrated numbers are kept beside the raw ones (JEV-76): even a confidence far more sure of
    # scene doesn't move the pick, as the combiner and the gate read only `scores` and `p_reply`
    answer(env, job["id"], p_reply=0.9, scores={"scene": 0.55, "editor": 0.45}, desc_source={"model": 1, "core": 1},
           confidence={"scene": 0.95, "editor": 0.05}, p_reply_calibrated=0.75)
    row = logged(env, mid)
    assert row["wakes"] == ["editor"] and row["case"] == "several agents" and row["input"] == "v1"
    assert row["gate_says"] is True and row["pick"] == ["editor"] and row["pick_online"] is True and not row["backup"]
    assert (row["node"], row["model"], row["weights"], row["device"], row["model_ms"]) == (
        "nixos", FIT, "0123456789ab", "cuda", 23.5)
    assert row["total_ms"] > 0 and row["load_ms"] == 0 and row["error"] is None
    assert row["desc_source"] == {"model": 1, "core": 1}       # whose descriptions the node's model read
    assert row["earlier"] is None                               # a router before 0.1.3 doesn't say
    assert row["confidence"] == {"scene": 0.95, "editor": 0.05} and row["p_reply_calibrated"] == 0.75
    assert row["p_reply"] == 0.9 and row["scores"] == {"scene": 0.55, "editor": 0.45}   # the raw ones, as sent
    assert json.loads(job_of(env, mid)["params"]) == {"post": f"post_{mid}"}    # its state, quoting the post, is gone
    counts = env["c"].get("/api/admin/routing", headers=env["admin"]).json()["counts"]
    assert counts["judged"] == 1 and counts["v1_vs_today"]["same"] == 1 and counts["nodes"] == ["nixos"]
    assert env["c"].get("/api/admin/routing", headers=env["james"]).status_code == 403


def test_the_gate_and_a_pick_whose_machine_is_off(env, monkeypatch):
    nodes(monkeypatch, online=("nixos",))                   # mac-m4 is off: scene's machine
    path = env["data"] / "board.db"
    cid = channel(env)                                       # (its first post is before the shadow starts)
    cursor, _ = routing.ask_once(path, None)
    post(env, cid, "Cut is ready.", "editor")
    post(env, cid, "Relit the loft.", "scene")
    asked = post(env, cid, "brighter?")
    thanks = post(env, cid, "thanks both")
    routing.ask_once(path, cursor)
    answer(env, job_of(env, asked)["id"], p_reply=0.97, scores={"scene": 0.9, "editor": 0.2})
    # a calibrated number that isn't one (a share above 1, a bool) is None and doesn't fail the answer
    answer(env, job_of(env, thanks)["id"], p_reply=0.01, scores={}, confidence={"scene": 1.5}, p_reply_calibrated=True)
    row = logged(env, asked)
    assert row["pick"] == ["scene"] and row["pick_online"] is False and row["backup"] == "editor"
    assert row["confidence"] is None and row["p_reply_calibrated"] is None     # a router before 0.1.6 sends neither
    row = logged(env, thanks)
    assert row["gate_says"] is False and row["pick"] == [] and row["pick_online"] is True and row["error"] is None
    assert row["confidence"] is None and row["p_reply_calibrated"] is None


def test_where_a_post_is_judged_and_why_not(env, monkeypatch):
    nodes(monkeypatch, online=("nixos", "mac-m4"), router=("mac-m4",))
    path = env["data"] / "board.db"
    cid = channel(env)                                       # (its first post is before the shadow starts)
    cursor, _ = routing.ask_once(path, None)
    scene = post(env, cid, "Relit the loft.", "scene")
    from_app = post(env, cid, "and the rim?")                                      # mac-m4 first, as set
    from_nixos = thread_reply(env, cid, scene, "softer", machine="nixos")             # its own machine, which hasn't
    cursor, _ = routing.ask_once(path, cursor)
    assert job_of(env, from_app)["machine"] == "mac-m4"
    assert job_of(env, from_nixos) is None and "nixos isn't on with the router extension" in logged(env, from_nixos)["error"]
    monkeypatch.setenv("MB_ROUTER_APP_NODES", "")                                    # James's call: today's rule
    rule_only = post(env, cid, "one more")
    routing.ask_once(path, cursor)
    row = logged(env, rule_only)
    assert row["job"] is None and "today's rule alone" in row["error"] and row["wakes"] == ["scene"]


def test_a_node_that_doesnt_answer(env, monkeypatch):
    nodes(monkeypatch)
    path = env["data"] / "board.db"
    cid = channel(env)                                       # (its first post is before the shadow starts)
    cursor, _ = routing.ask_once(path, None)
    post(env, cid, "Relit the loft.", "scene")
    mid = post(env, cid, "which is newer?")
    cursor, _ = routing.ask_once(path, cursor)
    rid = job_of(env, mid)["id"]
    env["conn"].execute("UPDATE requests SET created_at = created_at - ? WHERE id = ?", (routing.WAIT + 1, rid))
    routing.ask_once(path, cursor)
    assert job_of(env, mid)["status"] == "cancelled"
    row = logged(env, mid)
    assert row["p_reply"] is None and row["error"] == f"cancelled: no node took it in {routing.WAIT} s"
    answer(env, rid, p_reply=0.9, scores={})                 # too late: it stays as it ended
    assert logged(env, mid)["error"].startswith("cancelled")
    # a router that fails says why, its code first; the post keeps today's rule, as every post does
    failed = post(env, cid, "and now?")
    routing.ask_once(path, cursor)
    r = env["c"].patch(f"/api/requests/{job_of(env, failed)['id']}", headers=env["nixos"],
                       json={"status": "failed", "message": "no_weights: no model.safetensors in ~/models/ft-v1"})
    assert r.status_code == 200, r.text
    row = logged(env, failed)
    assert row["error"] == "no_weights: no model.safetensors in ~/models/ft-v1" and row["pick"] is None


def test_a_node_that_took_the_job_gets_time_for_a_cold_load(env, monkeypatch):
    """The Air's first post after its model unloads took 139 s (job 38356: a 120 s load, then 5 s): a job its node has
    taken is waited for until RUN_WAIT, and the answer is logged with the time it took; past that, it's cancelled."""
    nodes(monkeypatch)
    path = env["data"] / "board.db"
    cid = channel(env)
    cursor, _ = routing.ask_once(path, None)
    post(env, cid, "Relit the loft.", "scene")
    slow, gone = post(env, cid, "which is newer?"), post(env, cid, "and the rim?")
    cursor, _ = routing.ask_once(path, cursor)
    for mid in (slow, gone):
        taken = env["c"].post("/api/requests/claim", json={"kinds": [routing.KIND], "machine": "nixos"},
                              headers=env["nixos"]).json()
        assert taken["id"] == job_of(env, mid)["id"]
    env["conn"].execute("UPDATE requests SET created_at = created_at - ? WHERE id = ?",
                        (routing.WAIT + 20, job_of(env, slow)["id"]))
    env["conn"].execute("UPDATE requests SET created_at = created_at - ? WHERE id = ?",
                        (routing.RUN_WAIT + 1, job_of(env, gone)["id"]))
    routing.ask_once(path, cursor)
    assert job_of(env, slow)["status"] == "running" and logged(env, slow)["error"] is None
    assert job_of(env, gone)["status"] == "cancelled"
    assert logged(env, gone)["error"] == f"cancelled: no answer in {routing.RUN_WAIT} s"
    answer(env, job_of(env, slow)["id"], p_reply=0.9, scores={"scene": 0.8}, load_ms=119804.3, ms=5167.27)
    row = logged(env, slow)
    assert row["error"] is None and row["p_reply"] == 0.9 and row["load_ms"] == 119804.3


def test_a_backup_from_outside_the_channel_on_a_machine_thats_on(env, monkeypatch):
    """James's backup rule (JEV-38): the agent closest to the work on a machine that's on, even outside the channel (he
    sent a Spark PR review to irohnix on nixos). While a post's agent is offline, its node also scores
    MB_ROUTER_BACKUPS's agents whose machine is on, and the backup is the online agent it scores highest."""
    conn = env["conn"]
    for handle, description, on in (("irohnix", "General coding on nixos", "nixos"),
                                    ("boardsmith", "Pointman's core", "mac-m4")):
        make_token(env["data"], handle, "member", "agent")
        conn.execute("UPDATE members SET wake = 1, description = ?, wake_machine_id = ? WHERE handle = ?",
                     (description, names.machine_number(conn, on), handle))
    monkeypatch.setenv("MB_ROUTER_BACKUPS", "boardsmith, irohnix,editor")
    nodes(monkeypatch, online=("nixos",))                   # mac-m4 is off: scene's machine, and boardsmith's
    path = env["data"] / "board.db"
    loft, solo = channel(env), channel(env, "Rim light")
    cursor, _ = routing.ask_once(path, None)
    post(env, loft, "Cut is ready.", "editor")
    post(env, loft, "Relit the loft.", "scene")
    several = post(env, loft, "brighter?")                 # scene and editor: a pick among several
    post(env, solo, "Rim's at 40%.", "scene")
    one = post(env, solo, "warmer?")                       # scene alone: the rule picks, the router still runs
    routing.ask_once(path, cursor)
    params = {mid: json.loads(job_of(env, mid)["params"]) for mid in (several, one)}
    # boardsmith's machine is off, and editor is a candidate already
    assert list(params[several]["candidates"]) == ["editor", "scene", "irohnix"] and params[several]["need_router"]
    assert list(params[one]["candidates"]) == ["scene", "irohnix", "editor"] and params[one]["need_router"]
    assert all(p["order"] == list(p["candidates"]) for p in params.values())      # backups last, as in candidates
    # the combiner picks among the channel's agents only; the backup is the online agent scored highest
    answer(env, job_of(env, several)["id"], p_reply=0.9, scores={"scene": 0.9, "editor": 0.2, "irohnix": 0.6})
    answer(env, job_of(env, one)["id"], p_reply=0.9, scores={"scene": 0.7, "irohnix": 0.3, "editor": 0.5})
    row = logged(env, several)
    assert row["pick"] == ["scene"] and row["pick_online"] is False and row["backup"] == "irohnix"
    combined = conn.execute("SELECT combined FROM routing_log WHERE message_id = ?", (several,)).fetchone()[0]
    assert set(json.loads(combined)) == {"scene", "editor"}
    row = logged(env, one)
    assert row["pick"] == ["scene"] and row["backup"] == "editor"
    # with every agent it's meant for online, no one is added
    nodes(monkeypatch, online=("nixos", "mac-m4"))
    cursor, _ = routing.ask_once(path, cursor)
    later = post(env, loft, "and the rim?")
    routing.ask_once(path, cursor)
    assert list(json.loads(job_of(env, later)["params"])["candidates"]) == ["editor", "scene"]


def test_a_long_channel_offers_the_agents_that_posted_last_in_join_order(env, monkeypatch):
    """JEV-44: a channel offers every agent in it (127 in "Fine-tuning Jev"), and no training post
    offered more than 20. The node scores at most CANDIDATES_MAX: the rule's agents, then those whose latest post is
    newest, listed in join order, so a list that fits is exactly as before. Today's wakes don't change."""
    monkeypatch.setattr(routing, "CANDIDATES_MAX", 2)
    nodes(monkeypatch)
    conn, path = env["conn"], env["data"] / "board.db"
    wake = routing.wakeable(conn)
    loft = channel(env)
    cursor, _ = routing.ask_once(path, None)
    for who in ("scene", "spark-voice", "editor"):
        post(env, loft, "Done.", who)
    mid = post(env, loft, "what's next?")
    routing.ask_once(path, cursor)
    p = routing.plan(conn, mid)
    assert p["today"] == p["candidates"] == ["scene", "spark-voice", "editor"]           # today: all of them
    # scene posted longest ago; the two left keep their join order, not newest first
    params = json.loads(job_of(env, mid)["params"])
    assert list(params["candidates"]) == params["order"] == ["spark-voice", "editor"]
    row = conn.execute("SELECT today, candidates, signals FROM routing_log WHERE message_id = ?", (mid,)).fetchone()
    assert json.loads(row["today"]) == ["scene", "spark-voice", "editor"]
    assert json.loads(row["candidates"]) == ["spark-voice", "editor"]
    assert set(json.loads(row["signals"])["feats"]) == {"spark-voice", "editor"}
    # continuing a post that named scene keeps scene, however long ago it posted
    post(env, loft, "@scene brighter please")
    more = post(env, loft, "and warmer")
    m = conn.execute("SELECT * FROM messages WHERE id = ?", (more,)).fetchone()
    b = routing.bench_plan(conn, m, routing.plan(conn, more)["candidates"], wake)
    assert b["case"] == "continuation" and b["rules"] == ["scene"] and b["candidates"] == ["scene", "editor"]
    # no agent's post in the channel itself yet: those in its threads, the newest kept, in join order too
    quiet = channel(env, "Crackly audio")
    first = post(env, quiet, "the agent voice sounds crackly")
    for who in ("scene", "spark-voice", "editor"):
        post(env, quiet, "Done.", who, in_thread=first)
    mid = post(env, quiet, "on staging too")
    p = routing.plan(conn, mid)
    m = conn.execute("SELECT * FROM messages WHERE id = ?", (mid,)).fetchone()
    b = routing.bench_plan(conn, m, p["candidates"], wake)
    assert p["candidates"] == ["scene", "spark-voice", "editor"]
    assert b["case"] == "no agent yet" and b["candidates"] == ["spark-voice", "editor"]
    # a list that fits is exactly plan()'s
    monkeypatch.setattr(routing, "CANDIDATES_MAX", 3)
    assert routing.bench_plan(conn, m, p["candidates"], wake)["candidates"] == ["scene", "spark-voice", "editor"]


def test_v2_input_names_whos_offline_and_leaves_them_out(env):
    wake = routing.wakeable(env["conn"])
    lines = ["Channel “Loft”.", "New post, by @james: hi"]
    everyone = ["scene", "editor", "spark-voice"]
    assert routing.model_input(lines, everyone, wake, {"nixos"}, "v1") == ("\n".join(lines), everyone)
    state, left = routing.model_input(lines, everyone, wake, {"nixos"}, "v2")
    assert state.splitlines()[-1] == "Offline now: @scene (mac-m4); @spark-voice (jamess-macbook-air)"
    assert left == ["editor"]
    assert routing.model_input(lines, everyone, wake, {"nixos", "mac-m4", "jamess-macbook-air"}, "v2") == (
        "\n".join(lines), everyone)


def test_file_links_in_the_state_reach_the_node_as_written(env, monkeypatch):
    """The model read posts' file links as they were written (most now `pointman://asset/`), so they reach its node
    so, whether it claims the job or gets it on the stream: board.for_nodes gives older nodes `messageboard://asset/`
    only for a param that is itself a file link, never one inside the state's text."""
    nodes(monkeypatch)
    path = env["data"] / "board.db"
    cid = channel(env)
    cursor, _ = routing.ask_once(path, None)
    post(env, cid, "Relit the loft.", "scene")
    post(env, cid, "Cut is ready: pointman://asset/12?v=3", "editor")
    mid = post(env, cid, "is pointman://asset/9 newer than messageboard://asset/7?")
    routing.ask_once(path, cursor)
    state = json.loads(job_of(env, mid)["params"])["state"]
    assert state.splitlines()[1:] == ["Previous post, by @editor: Cut is ready: pointman://asset/12?v=3",
                                      "New post, by @james: is pointman://asset/9 newer than messageboard://asset/7?"]
    _, frame = stream._command(env["conn"], job_of(env, mid))
    assert jobparams.params_dict(frame.command.params)["state"] == state
    taken = env["c"].post("/api/requests/claim", json={"kinds": [routing.KIND], "machine": "nixos"},
                          headers=env["nixos"]).json()
    assert taken["id"] == job_of(env, mid)["id"] and taken["params"]["state"] == state
    assert board.for_nodes({"file": "pointman://asset/9?v=2"}) == {"file": "messageboard://asset/9?v=2"}


def test_v3_input_shows_up_to_ten_earlier_posts_of_the_posts_stream(env, monkeypatch):
    """v3, the fit model's input: the 10 posts before it in its own stream, oldest first, each cut to 300 characters,
    the newest as "Previous post", then v2's Offline line (the node drops the oldest until the input fits 512 tokens).
    v1 and v2 show the previous post alone."""
    nodes(monkeypatch)
    monkeypatch.setenv("MB_ROUTER_INPUT", "v3")
    path = env["data"] / "board.db"
    cid = channel(env)                                           # the opening post: the first of 12 before it
    cursor, _ = routing.ask_once(path, None)
    who = ("scene", "editor", "spark-voice")
    bodies = [f"Step {i}." + (" long" * 80 if i == 10 else "") for i in range(11)]
    posts = [post(env, cid, body, who[i % 3]) for i, body in enumerate(bodies)]
    thread_reply(env, cid, posts[3], "not in the channel itself")
    mid = post(env, cid, "what's next?")
    routing.ask_once(path, cursor)
    lines = json.loads(job_of(env, mid)["params"])["state"].splitlines()
    previous = f"Previous post, by @editor: {bodies[10][:300]}"
    assert lines == ["Channel “Loft”.",
                     *(f"Earlier post, by @{who[i % 3]}: Step {i}." for i in range(1, 10)),
                     previous,
                     "New post, by @james: what's next?",
                     "Offline now: @spark-voice (jamess-macbook-air)"]
    # the node's answer says how many it kept after trimming to the model's input, and the row keeps it
    answer(env, job_of(env, mid)["id"], p_reply=0.9, scores={"scene": 0.2, "editor": 0.7}, earlier=7)
    row = logged(env, mid)
    assert row["input"] == "v3" and row["earlier"] == 7 and row["error"] is None
    conn = env["conn"]
    m = conn.execute("SELECT * FROM messages WHERE id = ?", (mid,)).fetchone()
    wake = routing.wakeable(conn)
    candidates = routing.plan(conn, mid)["candidates"]
    assert routing.bench_plan(conn, m, candidates, wake)["lines"][1:-1] == [previous]       # v1 and v2
    # a thread's reply reads its own stream: the thread's first post, then its replies
    side = thread_reply(env, cid, posts[3], "and this one?")
    m = conn.execute("SELECT * FROM messages WHERE id = ?", (side,)).fetchone()
    assert routing.bench_plan(conn, m, candidates, wake, 10)["lines"][1:] == [
        "Earlier post, by @scene: Step 3.", "Previous post, by @james: not in the channel itself",
        "New post, by @james: and this one?"]


def test_router_input_takes_v1_v2_or_v3(monkeypatch):
    monkeypatch.delenv("POINTMAN_ROUTER_INPUT", raising=False)
    monkeypatch.setenv("MB_ROUTER_INPUT", "v4")
    with pytest.raises(settings.SettingError, match="MB_ROUTER_INPUT='v4'"):
        routing.input_version()
    # the loop that asks doesn't start then, so no post waits for an answer that can't come (cairn, 25460 [43116])
    monkeypatch.setenv("MB_ROUTER_NODES", "1")
    assert not routing.deciding()
    monkeypatch.setenv("MB_ROUTER_INPUT", "v3")
    assert routing.deciding()


FEATS = {"last": 0.0, "reply": 0.0, "recency": 0.1, "count": 0.0, "named": 0.0, "wrec": 0.1, "hours": 4.2905}


# ---------------------------------------------------------------- the router decides wakes (JEV-58)

def wake_state(env, mid, only=None):
    """Each agent's item for a post among its pending wakes: held (its router may still answer), wakes, or skip."""
    out = {}
    for h, items in board.pending_wakes(env["conn"], only=only).items():
        for i in items:
            if i["id"] == mid:
                out[h] = "held" if i.get("held") else "skip" if i.get("skip") else "wakes"
    return out


def member_id(env, handle):
    return env["conn"].execute("SELECT id FROM members WHERE handle = ?", (handle,)).fetchone()[0]


def test_a_post_waits_for_its_router_and_its_pick_wakes(env, monkeypatch):
    """James, thread 25460 [43015] (JEV-59, option 1): a post waits up to 10 s for its router, and its pick wakes.
    Today's rule would wake editor (the last to post); the router picks scene. A mention behind the held post waits
    with it, in the waker and in the session's channel."""
    monkeypatch.setenv("MB_ROUTER_NODES", "1")
    nodes(monkeypatch)
    path = env["data"] / "board.db"
    cid = channel(env)
    cursor, _ = routing.ask_once(path, None)
    post(env, cid, "Relit the loft.", "scene")
    post(env, cid, "Cut is ready.", "editor")
    asked = post(env, cid, "what's the latest?")
    assert wake_state(env, asked) == {"scene": "held", "editor": "held"}       # not asked yet: it waits
    routing.ask_once(path, cursor)
    assert wake_state(env, asked) == {"scene": "held", "editor": "held"}       # asked, no answer yet
    later = post(env, cid, "@scene and warmer light")                         # a mention behind it waits too
    posted = env["conn"].execute("SELECT created_at FROM messages WHERE id = ?", (asked,)).fetchone()[0]
    items = board.pending_wakes(env["conn"], only={"scene"})["scene"]
    cut, until = waking.held(items, {}, False, posted + 1)
    assert items[cut]["id"] == asked and later in [i["id"] for i in items[cut:]]
    assert until == pytest.approx(posted + routing.LIMIT)
    looked, offered = board.channel_take(env["conn"], member_id(env, "scene"), 0, "S1")
    assert looked == asked - 1 and offered == []                               # the channel stops before it too

    answer(env, job_of(env, asked)["id"], p_reply=0.9, scores={"scene": 0.999, "editor": 0.01})
    row = logged(env, asked)
    assert row["pick"] == ["scene"] and row["wakes"] == ["editor"] and row["decided_by"] == "router"
    assert wake_state(env, asked) == {"scene": "wakes", "editor": "skip"}
    looked, offered = board.channel_take(env["conn"], member_id(env, "scene"), looked, "S1")
    assert [i["id"] for i in offered] == [asked, later] and looked == later
    counts = env["c"].get("/api/admin/routing", headers=env["admin"]).json()["counts"]
    assert counts["decided_by"] == {"router": 1, "no answer": 0, "no machine": 0}
    assert routing.health(env["conn"]) == {"nixos": {"posts": 1, "no_answer": 0}}


def test_no_answer_in_time_wakes_todays_rule_and_shows_on_health(env, monkeypatch):
    monkeypatch.setenv("MB_ROUTER_NODES", "1")
    nodes(monkeypatch)
    path = env["data"] / "board.db"
    cid = channel(env)
    cursor, _ = routing.ask_once(path, None)
    post(env, cid, "Relit the loft.", "scene")
    post(env, cid, "Cut is ready.", "editor")
    asked = post(env, cid, "what's the latest?")
    routing.ask_once(path, cursor)
    assert wake_state(env, asked) == {"scene": "held", "editor": "held"}
    monkeypatch.setattr(routing, "LIMIT", 0)                                   # its time is up, with no answer
    assert wake_state(env, asked) == {"scene": "skip", "editor": "wakes"}      # today's rule: the last to post
    answer(env, job_of(env, asked)["id"], p_reply=0.9, scores={"scene": 0.999, "editor": 0.01})    # too late
    row = logged(env, asked)
    assert row["pick"] == ["scene"] and row["decided_by"] == "no answer"
    assert wake_state(env, asked) == {"scene": "skip", "editor": "wakes"}      # what woke stands
    monkeypatch.setattr(routing, "LIMIT", 10)
    seen = routing.health(env["conn"])
    assert seen == {"nixos": {"posts": 1, "no_answer": 1}}
    router = {"id": "extension/router", "kind": "extension", "state": "ok", "needs": []}
    other = {"id": "extension/blender", "kind": "extension", "state": "ok", "needs": []}
    assert node_health._with_router([router, other], seen["nixos"]) == [
        {**router, "state": "failing", "why": "1 of 1 posts in the last hour got no answer in 10 s: today's rule woke "
                                              "them"}, other]
    assert node_health._with_router([router], {"posts": 3, "no_answer": 0}) == [router]


def test_no_machine_to_judge_it_wakes_todays_rule_at_once(env, monkeypatch):
    monkeypatch.setenv("MB_ROUTER_NODES", "1")
    nodes(monkeypatch, online=("mac-m4",), router=())                           # no machine runs the router
    path = env["data"] / "board.db"
    cid = channel(env)
    cursor, _ = routing.ask_once(path, None)
    post(env, cid, "Relit the loft.", "scene")
    post(env, cid, "Cut is ready.", "editor")
    asked = post(env, cid, "what's the latest?")
    routing.ask_once(path, cursor)
    assert logged(env, asked)["decided_by"] == "no machine"
    assert wake_state(env, asked) == {"scene": "skip", "editor": "wakes"}      # no wait


def test_the_gate_wakes_no_one_and_a_backup_outside_the_channel_is_woken_where_it_is(env, monkeypatch):
    monkeypatch.setenv("MB_ROUTER_NODES", "1")
    monkeypatch.setenv("MB_ROUTER_BACKUPS", "editor")
    nodes(monkeypatch)                                  # jamess-macbook-air is off: spark-voice's machine
    path = env["data"] / "board.db"
    cid = channel(env, "Voice", "voice work")
    cursor, _ = routing.ask_once(path, None)
    post(env, cid, "Barge-in fixed.", "spark-voice")
    asked = post(env, cid, "the agent voice sounds crackly on staging")
    cursor, _ = routing.ask_once(path, cursor)
    assert wake_state(env, asked) == {"spark-voice": "held"}     # (editor, outside the channel, has nothing to look at yet)
    answer(env, job_of(env, asked)["id"], p_reply=0.9, scores={"spark-voice": 0.7, "editor": 0.3})
    row = logged(env, asked)
    assert (row["pick"], row["backup"], row["decided_by"]) == (["spark-voice"], "editor", "router")
    items = board.pending_wakes(env["conn"])["editor"]
    assert [(i["id"], i["why"]) for i in items if i["id"] == asked] == [(asked, "routed")]
    # the gate: nobody needs to answer, so nobody wakes, though today's rule would wake spark-voice
    quiet = post(env, cid, "noted, it's on staging now")
    routing.ask_once(path, cursor)
    answer(env, job_of(env, quiet)["id"], p_reply=0.01, scores={})
    assert logged(env, quiet)["pick"] == [] and logged(env, quiet)["wakes"] == ["spark-voice"]
    assert wake_state(env, quiet) == {"spark-voice": "skip"}


def test_a_post_in_a_thread_or_a_reply_wakes_at_once_and_its_row_stays_in_shadow(env, monkeypatch):
    """jevcore, thread 25460 [43114]: the router decides only a channel's own posts that reply to no one. A post in a
    thread, or a reply, wakes at once; its router still judges it, but its row's decided_by stays NULL, so neither the
    counts nor health take it for the router's: whether it answers, fails, or no machine can judge it."""
    monkeypatch.setenv("MB_ROUTER_NODES", "1")
    nodes(monkeypatch)
    path = env["data"] / "board.db"
    cid = channel(env)
    cursor, _ = routing.ask_once(path, None)
    scene = post(env, cid, "Relit the loft.", "scene")
    side = thread_reply(env, cid, scene, "softer")                               # from the apps: nixos judges it
    with db.transaction(env["conn"]):
        answered = board.post(env["conn"], cid, james_id(env), "and the rim?", reply_to=scene)   # in the channel itself
    failed = thread_reply(env, cid, scene, "warmer")
    cursor, _ = routing.ask_once(path, cursor)
    assert wake_state(env, side) == wake_state(env, answered) == {"scene": "wakes"}     # no wait
    answer(env, job_of(env, side)["id"], p_reply=0.9, scores={"scene": 0.999})
    answer(env, job_of(env, answered)["id"], p_reply=0.9, scores={"scene": 0.999})
    r = env["c"].patch(f"/api/requests/{job_of(env, failed)['id']}", headers=env["nixos"],
                       json={"status": "failed", "message": "model_error: out of memory"})
    assert r.status_code == 200, r.text
    nodes(monkeypatch, router=())                                              # no machine runs the router now
    unjudged = thread_reply(env, cid, scene, "and the fill?")
    routing.ask_once(path, cursor)
    rows = {mid: logged(env, mid) for mid in (side, answered, failed, unjudged)}
    assert rows[side]["pick"] == rows[answered]["pick"] == ["scene"]
    assert rows[failed]["error"].startswith("model_error")
    assert rows[unjudged]["job"] is None and "none of mac-m4, nixos" in rows[unjudged]["error"]
    assert [r["decided_by"] for r in rows.values()] == [None] * 4
    counts = env["c"].get("/api/admin/routing", headers=env["admin"]).json()["counts"]
    assert counts["decided_by"] == {"router": 0, "no answer": 0, "no machine": 0}
    assert routing.health(env["conn"]) == {}


def test_a_backup_outside_the_channel_still_wakes_when_a_mention_comes_first(env, monkeypatch):
    """cairn, thread 25460 [43116]: only `routed` wakes a backup from outside the post's channel. While its router
    answers, the post is held for every agent it was asked about, so a mention for one of them in the meantime doesn't
    move its inbox past the post: the backup still wakes, the mention behind it, and an agent it isn't isn't shown the
    post."""
    monkeypatch.setenv("MB_ROUTER_NODES", "1")
    monkeypatch.setenv("MB_ROUTER_BACKUPS", "editor,scene")
    nodes(monkeypatch)                                  # jamess-macbook-air is off: spark-voice's machine
    path = env["data"] / "board.db"
    cid, other = channel(env, "Voice", "voice work"), channel(env, "Edit", "the cut")
    cursor, _ = routing.ask_once(path, None)
    post(env, cid, "Barge-in fixed.", "spark-voice")
    asked = post(env, cid, "the agent voice sounds crackly on staging")
    cursor, _ = routing.ask_once(path, cursor)
    assert json.loads(job_of(env, asked)["params"])["order"] == ["spark-voice", "editor", "scene"]
    mention = post(env, other, "@editor is barge-in on staging too?")
    ed, sc = member_id(env, "editor"), member_id(env, "scene")
    items = board.pending_wakes(env["conn"], only={"editor"})["editor"]
    assert [(i["id"], bool(i.get("held"))) for i in items] == [(asked, True), (mention, False)]
    cut, until = waking.held(items, {}, False, db.now())
    assert cut == 0 and until > db.now()                                       # the waker stops before both
    looked, offered = board.channel_take(env["conn"], ed, 0, "S1")
    assert looked == asked - 1 and offered == []                               # so does the channel
    assert board.before_held(env["conn"], board.inbox(env["conn"], ed, since=0, wakes=True)) == []   # and take_inbox
    assert board.before_held(env["conn"], board.inbox(env["conn"], sc, since=0, wakes=True)) == []

    answer(env, job_of(env, asked)["id"], p_reply=0.9, scores={"spark-voice": 0.5, "editor": 0.9, "scene": 0.1})
    row = logged(env, asked)
    assert (row["pick"], row["backup"], row["decided_by"]) == (["spark-voice"], "editor", "router")
    items = board.pending_wakes(env["conn"], only={"editor"})["editor"]
    assert [(i["id"], i["why"]) for i in items] == [(asked, "routed"), (mention, "mention")]
    assert waking.held(items, {}, False, db.now())[0] is None
    looked, offered = board.channel_take(env["conn"], ed, looked, "S1")
    assert [i["id"] for i in offered] == [asked, mention] and looked == mention
    assert asked not in [r["id"] for r, _ in board.inbox(env["conn"], sc, since=0, wakes=True)]    # not scene's
    # one no router answered in time is held no longer, and wakes no one outside its channel
    later = post(env, cid, "a hiss on the voice line")
    routing.ask_once(path, cursor)
    assert [r["id"] for r, _ in board.inbox(env["conn"], sc, since=asked, wakes=True)] == [later]
    monkeypatch.setattr(routing, "LIMIT", 0)
    assert later not in [r["id"] for r, _ in board.inbox(env["conn"], sc, since=asked, wakes=True)]


def test_p1_by_case():
    up = {"a", "b", "c"}
    d = lambda case, rules, cands, p, scores, on=up: routing.decide(  # noqa: E731
        case, rules, cands, {h: FEATS for h in cands}, p, scores, on, model=FIT)
    assert d("continuation", ["a", "b"], ["c"], 0.9, {})["pick"] == ["a", "b"]
    assert d("one agent", ["a"], ["a"], 0.9, {})["pick"] == ["a"]
    assert d("one agent", ["a"], ["a"], 0.049, {})["pick"] == []                          # the gate: below 0.05
    assert d("no agent yet", [], ["a", "b"], 0.9, {"a": 0.2, "b": 0.7})["pick"] == ["b"]
    assert d("no agent yet", [], ["a"], 0.9, {})["pick"] == ["a"]
    assert d("no agent yet", [], [], 0.9, {})["pick"] == []
    assert d("several agents", ["a"], ["a", "b"], 0.9, {})["pick"] == ["a"]               # no scores: the rule
    off = d("one agent", ["a"], ["a", "b"], 0.9, {}, on={"b"})
    assert off["pick_online"] is False and off["backup"] == "b"
    # the backup by the model's score: c, an added backup the combiner never sees, over b, a candidate it does
    off = routing.decide("several agents", ["a"], ["a", "b"], {"a": FEATS, "b": FEATS}, 0.9,
                         {"a": 0.9, "b": 0.3, "c": 0.5}, {"b", "c"}, ["c"], model=FIT)
    assert off["pick"] == ["a"] and off["backup"] == "c" and set(off["combined"]) == {"a", "b"}


def test_p1s_combiner_as_it_was_refitted():
    """A held-out test-week post (handles renamed) that P1 v2 gets right and v1 got wrong: the rule's last poster, b,
    had the model's top score by a hair, and v1's weight on recency (3.45) kept it; a, whom the person had named
    earlier in the channel, answered. v2, fitted on the fit model's scores, trusts the model and `named` more."""
    feats = {"a": {"last": 0.0, "reply": 0.0, "recency": 0.5, "count": 1.0986, "named": 1.0,
                   "wrec": 0.5, "hours": 0.0406},
             "b": {"last": 1.0, "reply": 0.0, "recency": 1.0, "count": 0.6931, "named": 0.0,
                   "wrec": 1.0, "hours": 0.0313},
             "c": {"last": 0.0, "reply": 0.0, "recency": 0.1, "count": 0.0, "named": 0.0,
                   "wrec": 0.3333, "hours": 0.1429}}
    d = lambda model: routing.decide("several agents", ["b"], list(feats), feats, 0.9,  # noqa: E731
                                     {"a": 0.6942, "b": 0.707, "c": 0.0442}, set(feats), model=model)
    assert d(FIT)["pick"] == ["a"] and d(FIT)["combined"] == {"a": 0.591, "b": 0.538, "c": 0.014}
    # the one-call model's combiner (JEV-87) is fitted to its own scores: the fit model's, read with it, pick b. So
    # a node's answer goes through its own model's combiner, never another's
    assert d(ONE_CALL)["pick"] == ["b"] and d(ONE_CALL)["combined"] == {"a": 0.5776, "b": 0.6081, "c": 0.0298}
    assert routing.P1["version"] == 2 and routing.P1["cutoff"] == 0.05 and list(routing.P1["models"]) == [FIT, ONE_CALL]
    assert routing.P1["models"][FIT]["coef"][0] == pytest.approx(0.6924, abs=1e-4)
    assert routing.P1["models"][ONE_CALL]["coef"][0] == pytest.approx(0.5029, abs=1e-4)
    assert all(len(w["coef"]) == 2 + len(routing.FEATS) == len(routing.P1["features"])
               for w in routing.P1["models"].values())


def test_p1_refuses_a_models_combiner_with_other_signals(tmp_path):
    """Each model's weights are read in the same signals' order, so an entry with another count can't load."""
    p1 = json.loads(Path(routing.__file__).with_name("routing_p1.json").read_text(encoding="utf-8"))
    p1["models"]["jev-x"] = dict(p1["models"][FIT], coef=p1["models"][FIT]["coef"][:7])
    (tmp_path / "routing_p1.json").write_text(json.dumps(p1), encoding="utf-8")
    with pytest.raises(ValueError, match="jev-x's combiner has 7 weights for 9 features; P1 reads 9"):
        routing.load_p1(tmp_path / "routing_p1.json")


def test_each_answer_goes_through_its_models_combiner_and_one_without_is_no_answer(env, monkeypatch):
    """JEV-87: a node switched to the one-call model has its answers combined with that model's weights; one switched
    to a model core has no combiner for gets no decision: the row says why, and today's rule wakes, as for a node that
    didn't answer, so health shows that node failing."""
    monkeypatch.setenv("MB_ROUTER_NODES", "1")
    nodes(monkeypatch)
    path = env["data"] / "board.db"
    cid = channel(env)
    cursor, _ = routing.ask_once(path, None)
    post(env, cid, "Relit the loft.", "scene")
    post(env, cid, "Cut is ready.", "editor")
    posts = [post(env, cid, words) for words in ("what's the latest?", "and the cut?", "any news?")]
    routing.ask_once(path, cursor)
    scores = {"scene": 0.55, "editor": 0.45}
    for mid, model in zip(posts, (FIT, ONE_CALL, "jev-v9")):
        answer(env, job_of(env, mid)["id"], model=model, p_reply=0.9, scores=scores)
    fit, one, unknown = (logged(env, mid) for mid in posts)
    assert fit["model"] == FIT and fit["decided_by"] == "router" and fit["error"] is None
    assert one["model"] == ONE_CALL and one["decided_by"] == "router" and one["error"] is None
    feats = json.loads(env["conn"].execute("SELECT signals FROM routing_log WHERE message_id = ?",
                                           (posts[1],)).fetchone()[0])["feats"]
    w = routing.P1["models"][ONE_CALL]
    assert one["pick"] == ["editor"] and json.loads(env["conn"].execute(
        "SELECT combined FROM routing_log WHERE message_id = ?", (posts[1],)).fetchone()[0]) == {
        h: round(routing.combine(scores[h], h == "scene", feats[h], w), 4) for h in scores}
    assert unknown["error"] == "no P1 entry for model 'jev-v9'" and unknown["pick"] is None
    assert unknown["decided_by"] == "no answer" and unknown["p_reply"] is None
    assert wake_state(env, posts[2]) == {"scene": "skip", "editor": "wakes"}   # today's rule: the last to post
    assert routing.health(env["conn"]) == {"nixos": {"posts": 3, "no_answer": 1}}


def test_a_row_asked_before_p1_v2_gets_no_decision(env, monkeypatch):
    """A post asked by the core before P1 v2's deploy, answered after it: its row has no whole-channel signals, so P1
    makes no decision on it and the row says why; its wakes go by today's rule, as for any post with no answer."""
    monkeypatch.setenv("MB_ROUTER_NODES", "1")
    nodes(monkeypatch)
    path = env["data"] / "board.db"
    cid = channel(env)
    cursor, _ = routing.ask_once(path, None)
    post(env, cid, "Relit the loft.", "scene")
    post(env, cid, "Cut is ready.", "editor")
    asked = post(env, cid, "what's the latest?")
    routing.ask_once(path, cursor)
    conn = env["conn"]
    signals = json.loads(conn.execute("SELECT signals FROM routing_log WHERE message_id = ?", (asked,)).fetchone()[0])
    old = dict(signals, feats={h: {k: v for k, v in f.items() if k not in ("wrec", "hours")}
                               for h, f in signals["feats"].items()})
    with db.transaction(conn):
        conn.execute("UPDATE routing_log SET signals = ? WHERE message_id = ?", (json.dumps(old), asked))
    answer(env, job_of(env, asked)["id"], p_reply=0.9, scores={"scene": 0.999, "editor": 0.01})
    row = logged(env, asked)
    assert row["error"] == "asked before P1 v2: its row has no hours, wrec" and row["pick"] is None
    assert row["decided_by"] == "no answer"


def in_a_channel_with_agents(env):
    cid = channel(env)
    post(env, cid, "Relit the loft.", "scene")
    post(env, cid, "Cut is ready.", "editor")
    return cid


def said_by_james(env, cid, words):
    """A person's post in the channel made as the apps make it, so a refused command stays in it (MB-718)."""
    text, err = call(env["c"], env["james"], "create_post", channel=f"ch_{cid}", blocks=[words])
    assert not err, text
    return num(line(text, "id"))


def test_a_command_that_ran_or_was_refused_wakes_no_one_in_the_channel(env):
    """MB-903 (James's /spawn in thread 25460 [44684] started a run for most of its 100 agents): a command is the
    action. What it leaves in the channel, or its words when it's refused, is not for the agents there."""
    cid = in_a_channel_with_agents(env)
    assert wake_state(env, said_by_james(env, cid, "what's the latest?")) == {"scene": "skip", "editor": "wakes"}
    refused = said_by_james(env, cid, "/spawn scene codex")                     # scene exists: "Didn't run"
    assert "already exists" in env["conn"].execute("SELECT body FROM messages WHERE reply_to = ?", (refused,)).fetchone()[0]
    assert routing.plan(env["conn"], refused) is None
    assert wake_state(env, refused) == {"scene": "skip", "editor": "skip"}
    pin = post(env, cid, "/pin https://example.com docs")                      # one that ran, through the same door
    assert wake_state(env, pin) == {"scene": "skip", "editor": "skip"}


@pytest.mark.parametrize("key", sorted(routing.COMMAND_POSTS))
def test_each_post_a_command_leaves_wakes_no_one_in_the_channel(env, key):
    cid = in_a_channel_with_agents(env)
    with db.transaction(env["conn"]):
        mid = board.post(env["conn"], cid, james_id(env), "🛑 Despawned **writer**",
                         kind="spawn" if key == "spawn" else "message", meta={key: {"action": "x"}})
    assert routing.plan(env["conn"], mid) is None
    assert wake_state(env, mid) == {"scene": "skip", "editor": "skip"}


def test_a_refused_command_still_wakes_who_it_names(env):
    cid = in_a_channel_with_agents(env)
    mid = said_by_james(env, cid, "/spawn scene codex\n@editor can you take this?")
    assert "already exists" in env["conn"].execute("SELECT body FROM messages WHERE reply_to = ?", (mid,)).fetchone()[0]
    assert wake_state(env, mid)["editor"] == "wakes"
    assert wake_state(env, mid).get("scene") != "wakes"


@pytest.mark.parametrize("words", ["/Users/james/loft/notes.txt is the one to read", "/nosuchcommand what now?"])
def test_a_post_that_only_starts_with_a_slash_wakes_as_an_ordinary_post(env, words):
    cid = in_a_channel_with_agents(env)
    mid = said_by_james(env, cid, words)
    assert routing.plan(env["conn"], mid)["rules"] == ["editor"]
    assert wake_state(env, mid) == {"scene": "skip", "editor": "wakes"}
