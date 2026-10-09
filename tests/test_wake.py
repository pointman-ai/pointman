"""Core waking agents for posts (waking.py): a mention, a DM or a person's reply in a thread an agent is in
becomes a run, and an `agent.wake` for the node on the agent's machine with the prompt core writes. The node
is a fake one (tests/fake_waker.py) that answers as the Rust node does; what the Rust node does with a wake
(the command line, the session, its MCP config) is tested in node/."""

import threading
import time

from messageboard.server.wake_prompts import prompt_v4
from tests.fake_waker import general, kept, post, world  # noqa: F401  (world is a fixture)
from tests.test_board import call
from tests.test_server import make_token


def runs(http, headers, **params) -> list[dict]:
    return http.get("/api/runs", params=params, headers=headers).json()


def test_mention_starts_a_run_and_replies_resume_the_session(world):
    http, james, node = world["http"], world["james"], world["node"]
    ch = general(http, james)
    msg = post(http, james, ch, "@scene relight the loft please")
    cmd = node.take("agent.wake")
    p = cmd["params"]
    assert cmd["machine"] == "studio" and (p["handle"], p["thread"]) == ("scene", msg["id"])
    assert p["session"]["how"] == "new" and p["folder"] == "~/scene-project" and "relight the loft" in p["prompt"]
    assert p["resident"] is False                          # the node runs it as `claude -p` (agent.run)
    active = runs(http, james, active="true")
    assert [(r["id"], r["handle"], r["trigger_message_id"]) for r in active] == [(p["run_id"], "scene", msg["id"])]
    # the agent acknowledges with 👀
    got = http.get(f"/api/messages/{msg['id']}", headers=james).json()
    assert got["reactions"][0]["emoji"] == "👀" and got["reactions"][0]["handles"] == ["scene"]

    node.finish(p["run_id"])
    done = runs(http, james)[0]
    assert done["status"] == "done" and done["cost_usd"] == 0.02 and done["summary"] == "Replied in the thread."
    node.quiet()                       # the same post doesn't wake it again

    # a reply in the thread resumes the same session
    post(http, james, ch, "@scene and warmer light", thread_id=msg["id"])
    again = node.take("agent.wake")["params"]
    assert again["session"] == {"id": p["session"]["id"], "how": "resume"} and "and warmer light" in again["prompt"]
    assert again["run_id"] != p["run_id"]


def test_a_failed_run_says_why_and_the_nodes_own_posts_wake_no_one(world):
    http, james, mac, node = world["http"], world["james"], world["mac"], world["node"]
    ch = general(http, james)
    msg = post(http, james, ch, "@scene break")
    p = node.take("agent.wake")["params"]
    node.finish(p["run_id"], "failed", error="the session ended without a result")
    run = runs(http, james)[0]
    assert (run["status"], run["error"]) == ("failed", "the session ended without a result")
    # a post from the machine itself never wakes anyone, even naming the agent
    post(http, mac, ch, "@scene dailies are in", thread_id=msg["id"])
    node.quiet()


def test_runs_per_hour_cap(world):
    """Agents waking each other in a loop: past its runs an hour (core's registry), an agent waits."""
    from tests.fake_waker import on_node

    http, james, node = world["http"], world["james"], world["node"]
    on_node(world["data"], "scene", "studio", "~/scene-project", limits={"max_runs_per_hour": 3})
    ch = general(http, james)
    for i in range(4):
        post(http, james, ch, f"@scene task {i}")
        if i < 3:
            node.finish(node.take("agent.wake")["params"]["run_id"])
    node.quiet()                       # the fourth is held back
    assert len(runs(http, james)) == 3


def test_stopping_a_run_from_the_app(world):
    """Only a person stops an agent's run; it's cancelling until its node says it has stopped."""
    http, james, scene, node = world["http"], world["james"], world["scene"], world["node"]
    post(http, james, general(http, james), "@scene long job")
    rid = node.take("agent.wake")["params"]["run_id"]
    assert http.post(f"/api/runs/{rid}/cancel", headers=scene).status_code == 403
    assert http.post(f"/api/runs/{rid}/cancel", headers=james).json()["status"] == "cancelling"
    node.finish(rid, "cancelled")
    assert runs(http, james)[0]["status"] == "cancelled"


def test_thanks_in_a_thread_doesnt_start_a_session(world):
    http, james, node = world["http"], world["james"], world["node"]
    ch = general(http, james)
    msg = post(http, james, ch, "@scene relight the loft please")
    node.finish(node.take("agent.wake")["params"]["run_id"])
    post(http, james, ch, "@scene Perfect, thanks! That's all.", thread_id=msg["id"])
    node.quiet()
    # a follow-up with an actual question still wakes it
    post(http, james, ch, "@scene thanks! can you warm it up too?", thread_id=msg["id"])
    assert "warm it up too" in node.take("agent.wake")["params"]["prompt"]


def test_woken_sessions_get_the_thread_and_are_told_how_to_reply(world):
    http, james, node, data = world["http"], world["james"], world["node"], world["data"]
    ch = general(http, james)
    root = post(http, james, ch, "Loft v3 is up")
    ask = post(http, james, ch, "@scene the window light is too blue, warm it up?", thread_id=root["id"])
    prompt = node.take("agent.wake")["params"]["prompt"]
    # the prompt carries the thread so far and says exactly how to reply
    assert "Loft v3 is up" in prompt and f"post_message(thread_id={root['id']}" in prompt
    assert "leave the @ off" in prompt
    # and core took the post from the agent's inbox for it
    assert kept(data, "SELECT inbox_cursor FROM members WHERE handle = 'scene'") == ask["id"]


def test_thanks_detection():
    from messageboard.server.board import is_thanks

    for text in ["thanks!", "Perfect, thanks! That's all.", "thank you so much @claude", "cheers", "great work, thx",
                 "Thanks, that's exactly what I needed"]:
        assert is_thanks(text), text
    for text in ["ok", "yes do it", "thanks, go ahead", "thanks? did it work", "thanks, now make it warmer",
                 "👍", "", "Thanks. Next: render the loft at 4K and post it in #scene when it's done please"]:
        assert not is_thanks(text), text


def test_a_mention_reaches_the_node_at_once(world):
    http, james, node = world["http"], world["james"], world["node"]
    ch = general(http, james)
    t = time.monotonic()
    msg = post(http, james, ch, "@scene quick one")
    cmd = node.take("agent.wake", timeout=5)
    assert cmd["params"]["thread"] == msg["id"] and time.monotonic() - t < 3


def test_the_wake_long_poll_returns_as_soon_as_theres_a_mention(world):
    """GET /v1/node/wake/next: an agent no node on the stream wakes (here @editor: no folder in the registry)
    is listed as soon as it's mentioned."""
    http, james, mac, data = world["http"], world["james"], world["mac"], world["data"]
    make_token(data, "editor", "member", "agent")
    r = http.put("/v1/node/wake/agents", headers=mac, json={"handles": ["editor"], "machine": "laptop"})
    assert r.status_code == 200
    ch = general(http, james)
    first = http.get("/v1/node/wake/next", params={"wait": 0}, headers=mac).json()     # at once: the state now
    assert "scene" not in first["pending"]                 # core wakes scene itself
    got = {}

    def wait():
        t = time.monotonic()
        got["r"] = http.get("/v1/node/wake/next", params={"after": first["etag"], "wait": 15}, headers=mac).json()
        got["s"] = time.monotonic() - t

    th = threading.Thread(target=wait)
    th.start()
    time.sleep(0.5)
    msg = post(http, james, ch, "@editor quick one")
    th.join(10)
    assert got["s"] < 3 and [i["id"] for i in got["r"]["pending"]["editor"]] == [msg["id"]], got


def test_waker_takes_only_what_the_prompt_shows(world):
    """More than 10 new posts at once: the wake's prompt carries 10 and says how many more there are; the rest
    go into that run as it starts (one agent is one session: James, thread 1018 [5655])."""
    from messageboard.server import board, db

    http, james, node, data = world["http"], world["james"], world["node"], world["data"]
    ch = general(http, james)
    conn = db.connect(data / "board.db")
    jid = kept(data, "SELECT id FROM members WHERE handle = 'james'")
    long = "@scene " + "please check this very carefully " * 80      # ~2,600 characters
    with db.transaction(conn):                                       # in at once, as core's look sees them
        ids = [board.post(conn, ch, jid, f"@scene item {n}") for n in range(12)] + [board.post(conn, ch, jid, long)]
    conn.close()
    p = node.take("agent.wake")["params"]
    assert "item 9" in p["prompt"] and "item 10" not in p["prompt"] and "3 more still in your inbox" in p["prompt"]
    rest = node.take("agent.prompt")["params"]
    assert rest["run_id"] == p["run_id"] and f"[{ids[9]}]" not in rest["text"]
    assert all(f"[{i}] mention from @james in #general" in rest["text"] for i in ids[10:]), rest["text"]
    assert kept(data, "SELECT inbox_cursor FROM members WHERE handle = 'scene'") == ids[12]
    node.quiet()


def test_long_messages_are_marked_as_cut_in_the_prompt():
    item = {"id": 7, "thread_id": None, "why": "mention", "author": "james", "channel": "#general",
            "body": "x " * 3000, "length": 6000, "root": 7, "context": []}
    text = prompt_v4("scene", [item])
    assert "cut short: get_message(7) has all of it" in text
    short = {**item, "body": "hi", "length": 2}
    assert "cut short" not in prompt_v4("scene", [short])


def test_a_session_mentioned_by_name_is_offered_to_its_own_machine(world):
    """An agent session that's a member of its own (server/sessions.py) wakes as itself: wake/next lists its
    post with its session, folder and machine, and whether it's open (forked, so the open one isn't disturbed)
    or closed (resumed)."""
    http, james, mac, data = world["http"], world["james"], world["mac"], world["data"]
    from messageboard.server import db as _db
    conn = _db.connect(data / "board.db")
    claude = conn.execute("INSERT INTO members (handle, name, kind, created_at) VALUES ('claude', 'Claude', 'agent', 0) "
                          "RETURNING id").fetchone()[0]
    conn.execute("""INSERT INTO members (handle, name, kind, created_at, wake, session_id, parent_id, cwd, machine,
                    session_status) VALUES ('message-board-56', 'message-board-56', 'agent', 0, 1, 'S1', ?, ?, ?,
                    'idle')""", (claude, "/Users/j/message-board", "studio"))
    ch = general(http, james)
    msg = post(http, james, ch, "@message-board-56 status?")
    got = http.get("/v1/node/wake/next", params={"wait": 0}, headers=mac).json()
    assert [i["id"] for i in got["pending"]["message-board-56"]] == [msg["id"]]
    assert got["sessions"]["message-board-56"] == {"session_id": "S1", "cwd": "/Users/j/message-board",
                                                   "machine": "studio", "open": True, "parent": "claude"}
    conn.execute("UPDATE members SET session_status = 'closed' WHERE handle = 'message-board-56'")
    got = http.get("/v1/node/wake/next", params={"wait": 0}, headers=mac).json()
    assert got["sessions"]["message-board-56"]["open"] is False
    conn.close()


def test_another_agents_post_in_a_thread_doesnt_wake_the_agents_in_it(world):
    """A person's reply in a thread an agent is in wakes it; another agent's post there doesn't
    (that agent @mentions it to ask for something)."""
    http, james, node, data = world["http"], world["james"], world["node"], world["data"]
    editor = make_token(data, "editor", "member", "agent")
    ch = general(http, james)
    msg = post(http, james, ch, "@scene relight the loft please")
    node.finish(node.take("agent.wake")["params"]["run_id"])
    # scene is in the thread now (it replied); an update from another agent doesn't wake it
    assert not call(http, world["scene"], "post_message", thread_id=msg["id"], text="Relit, 4200K.")[1]
    assert not call(http, editor, "post_message", thread_id=msg["id"], text="FYI the cut uses this shot.")[1]
    node.quiet()
    # James answering in the thread does
    post(http, james, ch, "Can you make it a bit warmer?", thread_id=msg["id"])
    assert "a bit warmer" in node.take("agent.wake")["params"]["prompt"]


def test_the_board_hears_what_a_woken_session_is_doing(world):
    http, james, node = world["http"], world["james"], world["node"]
    ch = general(http, james)
    post(http, james, ch, "@scene relight the loft please")
    rid = node.take("agent.wake")["params"]["run_id"]

    def rev():
        return next(c["rev"] for c in http.get("/api/changes", params={"wait": 0}, headers=james).json()["channels"]
                    if c["id"] == ch)
    before = rev()
    assert runs(http, james, active="true")[0]["activity"] is None       # nothing said yet
    node.run(rid, activity="Rendering the loft", steps=1)
    run = runs(http, james, active="true")[0]
    assert (run["activity"], run["steps"]) == ("Rendering the loft", 1)
    assert rev() != before                        # so an open app reloads the thread and shows it


def test_a_post_in_any_thread_goes_into_the_running_run(world):
    """One agent is one session (James, thread 1018 [5655]): while its run goes, a reply in its thread and a
    post in another thread both go into that run at once (agent.prompt), each saying its thread, so there's
    one run, not one per thread."""
    http, james, node, data = world["http"], world["james"], world["node"], world["data"]
    ch = general(http, james)
    root = post(http, james, ch, "@scene relight the loft")
    first = node.take("agent.wake")["params"]
    reply = post(http, james, ch, "@scene and warmer, please", thread_id=root["id"])
    into = node.take("agent.prompt")["params"]
    assert into["run_id"] == first["run_id"] and "thread" not in into
    assert f"[{reply['id']}] mention from @james in #general" in into["text"] and f"(thread {root['id']})" in into["text"]
    # out of its inbox, so it won't start another run
    assert kept(data, "SELECT inbox_cursor FROM members WHERE handle = 'scene'") == reply["id"]
    other = post(http, james, ch, "@scene and the barn?")
    also = node.take("agent.prompt")["params"]
    assert also["run_id"] == first["run_id"] and f"[{other['id']}]" in also["text"] \
        and f"(thread {other['id']})" in also["text"]
    node.quiet()
    node.finish(first["run_id"])
    node.quiet()
    # one run: both posts went into it
    assert [(r["trigger_message_id"], r["status"]) for r in runs(http, james)] == [(root["id"], "done")]
