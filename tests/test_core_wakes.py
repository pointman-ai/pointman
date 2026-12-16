"""Core wakes resident agents (waking.py, docs/dev/sessions.md): a post for a resident agent whose
node is on the stream becomes agent.wake for that node; a post for one that's open, agent.prompt; and
an idle one is put away. One agent is one session (James, thread 1018 [5655]): whatever channel a post is in, it goes to the agent's one session, into the
run that's going if there is one."""

import json
import time
from contextlib import contextmanager

import pytest
from fastapi.testclient import TestClient

from messageboard.server import names, waking
from messageboard.server.app import create_app
from tests.fake_waker import on_node, pending
from tests.test_board import num
from tests.test_server import make_token
from tests.stream_wire import opened

V1 = "/v1/workspaces/ws_1"

AGENT = {"handle": "scene", "machine": "studio", "folder": "~/scene", "harness": "claude", "model": None,
         "mcp": "board", "idle_minutes": 30, "max_runs_per_hour": 12, "behaviors": ["karpathy"]}
HELLO = {"t": "hello", "protocol": 2, "node": "studio-rs", "machine": "studio", "version": "0.1.0",
         "kinds": ["agent.wake", "agent.prompt", "agent.stop"], "harnesses": [{"id": "claude", "version": "", "how": "cask"}]}


@pytest.fixture
def core(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    monkeypatch.setenv("MB_CORE_WAKES", "1")
    agents = [dict(AGENT)]
    monkeypatch.setattr(waking, "resident_agents", lambda conn, every=False: agents)
    with TestClient(create_app(tmp_path)) as c:
        mac = make_token(tmp_path, "mac", "agent")
        james = make_token(tmp_path, "james", "admin")
        scene = make_token(tmp_path, "scene", "member", "agent")
        on_node(tmp_path, "scene", "studio")
        yield {"c": c, "mac": mac, "james": james, "scene": scene, "agents": agents, "data": tmp_path}


@contextmanager
def node(c, headers):
    with opened(c, headers) as ws:
        ws.send_json(HELLO)
        assert ws.receive_json()["t"] == "welcome"
        yield ws


def command(ws, timeout=5):
    """The next command (calls' replies are skipped)."""
    deadline = time.time() + timeout
    while time.time() < deadline:
        m = ws.receive_json()
        if m["t"] == "command":
            return m
    raise AssertionError("no command")


def queue(core, cmd) -> str:
    """What core had queued, and its resident sessions, so a failure says why (MB-244: once, under load,
    the first job was agent.stop; 59 runs beside other suites didn't do it again)."""
    from messageboard.server import db

    conn = db.connect(core["data"] / "board.db")
    try:
        jobs = [dict(r) for r in conn.execute(f"SELECT id, kind, params, {names.machine_named('machine_id')}, created_by, created_at FROM requests "
                                              "ORDER BY id")]
        resident = [dict(r) for r in conn.execute("SELECT * FROM resident_sessions")]
    finally:
        conn.close()
    return f"got {cmd}; queued {jobs}; resident sessions {resident}"


def general(c, h):
    return next(ch["id"] for ch in c.get("/api/channels", headers=h).json() if ch.get("name") == "general")


def test_core_wakes_a_resident_agent_through_its_node(core):
    c, mac, james = core["c"], core["mac"], core["james"]
    ch = general(c, james)
    with node(c, mac) as ws:
        c.post(f"/api/channels/{ch}/messages", headers=james, json={"body": "warming up"})   # first sight: baseline
        time.sleep(0.3)
        post = c.post(f"/api/channels/{ch}/messages", headers=james, json={"body": "@scene relight the loft"}).json()
        cmd = command(ws)
        assert cmd["kind"] == "agent.wake" and cmd["machine"] == "studio", queue(core, cmd)
        p = cmd["params"]
        assert p["handle"] == "scene" and p["channel"] == ch and p["session"]["how"] == "new"
        assert "relight the loft" in p["prompt"] and p["folder"] == "~/scene" and "argv" not in p
        assert f"[{post['id']}] mention from @james in “general” (channel {ch}):" in p["prompt"]   # where it is, always
        assert "permission_mode" not in p and "allowed_tools" not in p           # the node's alone
        assert p["behaviors"] == ["karpathy"]               # the node adds those it has to the prompt
        c.patch(f"/api/requests/{cmd['id']}", headers=mac, json={"status": "done", "message": "started"})
        from messageboard.server import db
        kept = db.connect(core["data"] / "board.db").execute(
            "SELECT params FROM requests WHERE id = ?", (cmd["id"],)).fetchone()[0]
        # done: the prompt's gone; what it was for stays, with the post its 👀 went on
        assert json.loads(kept) == {"run_id": p["run_id"], "handle": "scene", "channel": ch, "eyes": post["id"]}
        run = [r for r in c.get("/api/runs", headers=james).json() if r["id"] == p["run_id"]][0]
        assert run["status"] == "running" and run["handle"] == "scene"
        # the prompt (posts, DMs among them) goes only to the node: a listing shows who, where, which run
        listed = next(r for r in c.get("/api/requests", headers=james).json() if r["kind"] == "agent.wake")
        assert listed["params"] == {"run_id": p["run_id"], "handle": "scene", "channel": ch}

        # the node: the session's working, then idle; it reports and finishes the run
        report = {"machine": "studio", "sessions": [{"handle": "scene", "state": "working",
                                                     "session_id": p["session"]["id"]}]}
        assert c.post("/api/agent/resident", headers=mac, json=report).status_code == 200
        shown = [n for n in c.get(f"{V1}/nodes", headers=james).json()["nodes"] if n["via"] == "VIA_STREAM"][0]["sessions"]
        scene = c.get("/v1/me", headers=core["scene"]).json()["me"]["id"]
        assert [(x["agent"]["id"], x["state"]) for x in shown] == [(scene, "STATE_WORKING")] and "channel" not in shown[0]
        c.patch(f"/api/runs/{p['run_id']}", headers=mac, json={"status": "done"})
        report["sessions"][0]["state"] = "idle"
        c.post("/api/agent/resident", headers=mac, json=report)

        # a post in another channel: pointed out to the open session, as a new run on the same session
        other = thread(c, james, "Barn", "@scene and the barn")
        cmd = command(ws)
        assert cmd["kind"] == "agent.prompt" and set(cmd["params"]) == {"run_id", "handle", "text", "channel", "person"}, queue(core, cmd)
        assert cmd["params"]["channel"] == other["channel_id"], "the open session's latest channel (EXT-131)"
        assert "get_post" in cmd["params"]["text"] and "\n" not in cmd["params"]["text"]
        assert f"[{other['id']}] mention from @james in “Barn” (channel {other['channel_id']})" in cmd["params"]["text"]
        runs = c.get("/api/runs", headers=james).json()
        assert [r for r in runs if r["id"] == cmd["params"]["run_id"]][0]["session_id"] == p["session"]["id"]
        c.patch(f"/api/runs/{cmd['params']['run_id']}", headers=mac, json={"status": "done"})

        # idle past its limit: put away
        core["agents"][0]["idle_minutes"] = 0
        c.post("/api/agent/resident", headers=mac, json=report)
        cmd = command(ws)
        assert cmd["kind"] == "agent.stop" and cmd["params"] == {"handle": "scene"}

        # closed: the next post, in either channel, resumes the same session
        report["sessions"] = []
        c.post("/api/agent/resident", headers=mac, json=report)
        core["agents"][0]["idle_minutes"] = 30
        c.post(f"/api/channels/{other['channel_id']}/messages", headers=james, json={"body": "@scene one more"})
        cmd = command(ws)
        assert cmd["kind"] == "agent.wake" and cmd["params"]["session"] == {"id": p["session"]["id"], "how": "resume"}, \
            queue(core, cmd)
        assert cmd["params"]["channel"] == other["channel_id"]      # the run's channel: what woke it


def thread(c, h, name, body):
    """A new channel, `name`, with its first post, `body` (a titled thread, before the flatter board): that post, as
    /api gives it, its `channel_id` the channel's."""
    made = c.post(f"{V1}/channels", headers=h, json={"name": name})
    assert made.status_code == 201, made.text
    return c.post(f"/api/channels/{num(made.json()['channel']['id'])}/messages", headers=h, json={"body": body}).json()


def test_posts_from_two_channels_go_into_the_one_run_going(core):
    """One agent is one session (James, thread 1018 [5655]): while its run goes, posts from any channel go
    into that run, each saying its channel; no second run starts beside it."""
    c, mac, james = core["c"], core["mac"], core["james"]
    with node(c, mac) as ws:
        loft = thread(c, james, "Loft", "@scene relight the loft")
        wake = command(ws)
        assert wake["kind"] == "agent.wake", queue(core, wake)
        run = wake["params"]["run_id"]
        barn = thread(c, james, "Barn", "@scene and the barn")
        cmd = command(ws)
        assert cmd["kind"] == "agent.prompt" and cmd["params"]["run_id"] == run, queue(core, cmd)
        assert f"[{barn['id']}] mention from @james in “Barn” (channel {barn['channel_id']})" in cmd["params"]["text"]
        reply = c.post(f"/api/channels/{loft['channel_id']}/messages", headers=james,
                       json={"body": "@scene warmer"}).json()
        cmd = command(ws)
        assert cmd["kind"] == "agent.prompt" and cmd["params"]["run_id"] == run, queue(core, cmd)
        assert f"[{reply['id']}] mention from @james in “Loft” (channel {loft['channel_id']})" in cmd["params"]["text"]
        runs = [r for r in c.get("/api/runs", headers=james).json() if r["handle"] == "scene"]
        assert [r["id"] for r in runs] == [run]


def test_the_loop_guard_holds_agents_posts_but_never_a_persons(core):
    """The loop guard (most runs an hour) is for agents waking each other in a loop: it holds only wakes agents'
    posts make, says so once in the channel without waking the agent, and a person's post always wakes it and
    doesn't count (James, thread 1018 [9446]: his own replies filled an agent's 12, and his answer sat unheard)."""
    import json

    from messageboard.server import db

    c, mac, james = core["c"], core["mac"], core["james"]
    core["agents"][0]["max_runs_per_hour"] = 2
    editor = make_token(core["data"], "editor", "admin", "agent")
    ch = general(c, james)

    def wakes() -> list[dict]:
        conn = db.connect(core["data"] / "board.db")
        try:
            return [json.loads(r[0]) for r in conn.execute("SELECT params FROM requests WHERE kind = 'agent.wake' ORDER BY id")]
        finally:
            conn.close()

    def said(cid) -> list[str]:
        conn = db.connect(core["data"] / "board.db")
        try:
            return [r[0] for r in conn.execute("""SELECT m.body FROM messages m JOIN members a ON a.id = m.author_id
                                                  WHERE a.handle = 'board' AND m.channel_id = ? ORDER BY m.id""", (cid,))]
        finally:
            conn.close()

    def agent_says(text, cid):
        assert c.post(f"/api/channels/{cid}/messages", headers=editor, json={"body": text}).status_code == 200

    with node(c, mac) as ws:
        c.post(f"/api/channels/{ch}/messages", headers=james, json={"body": "warming up"})   # first sight: baseline
        time.sleep(0.3)
        root = thread(c, james, "Loop", "the agents' channel")["channel_id"]
        for i in range(2):
            agent_says(f"@scene round {i}", root)
            wake = command(ws)
            assert wake["kind"] == "agent.wake", queue(core, wake)
            c.patch(f"/api/runs/{wake['params']['run_id']}", headers=mac, json={"status": "done"})
        # a third from an agent: held, and said once in the channel, naming scene without waking it
        agent_says("@scene round 2", root)
        time.sleep(1.0)
        assert len(wakes()) == 2
        notes = said(root)
        assert len(notes) == 1 and "`@scene`" in notes[0] and "loop guard" in notes[0], notes
        agent_says("@scene round 3", root)
        time.sleep(1.0)
        assert len(wakes()) == 2 and len(said(root)) == 1
        # a person's post wakes it at once, with what was held
        c.post(f"/api/channels/{root}/messages", headers=james, json={"body": "@scene what's going on?"})
        wake = command(ws)
        assert wake["kind"] == "agent.wake", queue(core, wake)
        assert "round 2" in wake["params"]["prompt"] and "what's going on?" in wake["params"]["prompt"]
        c.patch(f"/api/runs/{wake['params']['run_id']}", headers=mac, json={"status": "done"})
        # and it didn't count: an agent's post is still held (2 of 2), and not said again
        agent_says("@scene round 4", root)
        time.sleep(1.0)
        assert len(wakes()) == 3 and len(said(root)) == 1


def test_the_loop_guard_says_a_hold_once_an_hour(core):
    """MB-858 part 3: as each of an agent's starts aged out, one run went, the next post was held and the hold was said
    again (25 Nov: six notices in 24 s in [77061]'s thread). A hold is said once an hour for an agent."""
    import json

    from messageboard.server import db

    c, mac, james = core["c"], core["mac"], core["james"]
    core["agents"][0]["max_runs_per_hour"] = 2
    editor = make_token(core["data"], "editor", "admin", "agent")
    ch = general(c, james)

    def sql(text, *params) -> list:
        conn = db.connect(core["data"] / "board.db")
        try:
            got = conn.execute(text, params)
            return got.fetchall() if got.description else []
        finally:
            conn.close()

    def said(cid) -> int:
        return sql("""SELECT count(*) FROM messages m JOIN members a ON a.id = m.author_id
                      WHERE a.handle = 'board' AND m.channel_id = ? AND m.body LIKE '%loop guard%'""", cid)[0][0]

    def agent_says(text, cid):
        assert c.post(f"/api/channels/{cid}/messages", headers=editor, json={"body": text}).status_code == 200

    def runs_once(ws):
        wake = command(ws)
        assert wake["kind"] == "agent.wake", queue(core, wake)
        c.patch(f"/api/runs/{wake['params']['run_id']}", headers=mac, json={"status": "done"})

    with node(c, mac) as ws:
        c.post(f"/api/channels/{ch}/messages", headers=james, json={"body": "warming up"})   # first sight: baseline
        time.sleep(0.3)
        root = thread(c, james, "Loop", "the agents' channel")["channel_id"]
        for i in range(2):
            agent_says(f"@scene round {i}", root)
            runs_once(ws)
        agent_says("@scene round 2", root)          # a third: held, and said
        time.sleep(1.0)
        assert said(root) == 1
        # its oldest start ages out: one run goes, with what was held
        starts = json.loads(sql("SELECT w.starts FROM core_wakes w JOIN members m ON m.id = w.member_id "
                                "WHERE m.handle = 'scene'")[0][0])
        assert len(starts) == 2, starts
        aged = json.dumps([min(starts) - 3700, max(starts)])
        sql("UPDATE core_wakes SET starts = ? WHERE member_id = (SELECT id FROM members WHERE handle = 'scene')", aged)
        agent_says("@scene round 3", root)
        runs_once(ws)
        # and the next is held again, within the hour: not said again
        agent_says("@scene round 4", root)
        time.sleep(1.0)
        assert said(root) == 1
        # an hour after it was said, a hold is said again
        sql("UPDATE core_wakes SET held_at = held_at - 3700 "
            "WHERE member_id = (SELECT id FROM members WHERE handle = 'scene')")
        agent_says("@scene round 5", root)
        time.sleep(1.0)
        assert said(root) == 2


def test_the_loop_guards_notice_wakes_no_one_who_follows_its_thread(core):
    """MB-858: the notice is said in the held post's thread, so it reached every agent following that thread: on
    25 Nov each one in [77061]'s thread started runs for 12 agents, which held more of them, which said more."""
    from messageboard.server import board, db

    c, james = core["c"], core["james"]
    editor = make_token(core["data"], "editor", "admin", "agent")
    root = thread(c, james, "Loop", "the agents' channel")
    cid = root["channel_id"]
    first = c.post(f"/api/channels/{cid}/messages", headers=james, json={"body": "plan"}).json()["id"]
    reply = {"body": "@scene mine", "in_thread": first}
    held = c.post(f"/api/channels/{cid}/messages", headers=editor, json=reply).json()["id"]   # scene follows it now
    conn = db.connect(core["data"] / "board.db")
    try:
        # core's look says, in that thread and a moment later, that scene's node is away (unheard.py): once it has,
        # the thread is quiet but for the notice below
        deadline = time.time() + 15
        while not conn.execute("SELECT 1 FROM messages WHERE id > ? AND body LIKE ?",
                               (held, "%isn't on the stream now%")).fetchone():
            assert time.time() < deadline, "core never said scene's node is away"
            time.sleep(0.05)
        me = names.member_number(conn, "scene")
        since = max(r[0] for r in conn.execute("SELECT id FROM messages"))
        waking.hold(conn, "editor", {"id": held}, time.time())
        after = [(dict(row)["body"], why) for row, why in board.inbox(conn, me, since=since, limit=50, wakes=True)]
        assert len(after) == 1 and "loop guard" in after[0][0], after      # it is in its inbox, as a thread it follows
        row = conn.execute("SELECT * FROM messages WHERE id > ? ORDER BY id DESC LIMIT 1", (since,)).fetchone()
        assert board.wake_item(conn, row, after[0][1], "scene") is None    # and wakes no one
    finally:
        conn.close()


def woken_in_a_thread(core, replies: int, agents: int, last: str = "one more note") -> tuple[set[str], set[str]]:
    """A thread `agents` agents (a1…) follow as mentioned in it, in which a1 has replied. James posts until it has
    `replies` replies, the last one saying `last` ("{mine}" in it: a reply to a1's post).
    (who that last reply wakes, who has it in their inbox)."""
    from messageboard.server import board, db, replies as threads

    c, james = core["c"], core["james"]
    handles = [f"a{n + 1}" for n in range(agents)]
    tokens = {h: make_token(core["data"], h, "admin", "agent") for h in handles}
    cid = thread(c, james, "Busy", "the agents' channel")["channel_id"]
    say = lambda who, **post: c.post(f"/api/channels/{cid}/messages", headers=who, json=post).json()["id"]  # noqa: E731
    first = say(james, body="plan")
    conn = db.connect(core["data"] / "board.db")
    try:
        # as a post naming them all leaves it (replies.on_reply), without @board's word on each mention no node hears
        for h in handles:
            threads.follow(conn, names.member_number(conn, h), first, "mentioned", time.time())
        mine = say(tokens["a1"], body="mine is in", in_thread=first)
        for n in range(replies - 2):
            say(james, body=f"note {n}", in_thread=first)
        assert conn.execute("SELECT reply_count FROM messages WHERE id = ?", (first,)).fetchone()[0] == replies - 1
        post = say(james, body=last.replace("{mine}", ""), in_thread=first)
        if "{mine}" in last:        # (/api's posts carry no reply link)
            conn.execute("UPDATE messages SET reply_to = ? WHERE id = ?", (mine, post))
        wakes, has = set(), set()
        for h in handles:
            me = names.member_number(conn, h)
            if any(row["id"] == post for row, _ in board.inbox(conn, me, since=post - 1, limit=50)):
                has.add(h)
            if any(row["id"] == post and board.wake_item(conn, row, why, h)
                   for row, why in board.inbox(conn, me, since=post - 1, wakes=True)):
                wakes.add(h)
        return wakes, has
    finally:
        conn.close()


def test_a_small_thread_still_wakes_everyone_who_follows_it(core):
    """MB-858 part 2 (James [80429]: "on normal smaller threads keep as now"): one reply and one agent under the
    line (49 replies, 4 agents), every follower wakes for a post that names no one."""
    everyone = {"a1", "a2", "a3", "a4"}
    assert woken_in_a_thread(core, 49, 4) == (everyone, everyone)


def test_a_thread_of_50_replies_wakes_no_one_for_a_post_that_names_no_one(core):
    """MB-858 part 2 ("on big busy threads wake only on replies and mentions"): the post still reaches each
    follower's inbox, unwoken."""
    assert woken_in_a_thread(core, 50, 4) == (set(), {"a1", "a2", "a3", "a4"})


def test_a_thread_5_agents_follow_wakes_no_one_for_a_post_that_names_no_one(core):
    """MB-858 part 2: the other edge of a busy thread, with few replies."""
    assert woken_in_a_thread(core, 4, 5) == (set(), {"a1", "a2", "a3", "a4", "a5"})


def test_a_busy_thread_wakes_only_the_agents_a_post_mentions_or_replies_to(core):
    """MB-858 part 2, the bulk mention of 4 Nov ([34380]'s thread): a batch naming some agents woke every follower."""
    assert woken_in_a_thread(core, 50, 6, "@a2 @a3 profiles, batch 2")[0] == {"a2", "a3"}
    assert woken_in_a_thread(core, 50, 6, "{mine}which file is it in?")[0] == {"a1"}


def test_a_mention_no_agent_will_hear_is_said_in_its_channel(core):
    """MB-416 (James, thread 7940 [9472]: "more non responsive agents"): a mention of an agent nothing will
    deliver it to gets a word from @board in its channel at once, why and what would fix it, naming the agent in
    backticks so it doesn't wake it; once a day per channel, agent and reason. One core wakes, or whose session's
    channel is attached, gets none."""
    from messageboard.server import db

    c, mac, james = core["c"], core["mac"], core["james"]
    ch = general(c, james)
    make_token(core["data"], "rtx", "member", "agent")        # a session someone started by hand: nothing runs it
    conn = db.connect(core["data"] / "board.db")
    conn.execute(f"UPDATE members SET session_id = 'abc', session_status = 'idle', machine_id = {names.machine_number(conn, 'nixos')}, last_seen = 1791500000 "
                 "WHERE handle = 'rtx'")
    conn.close()

    def said(cid) -> list[str]:
        conn = db.connect(core["data"] / "board.db")
        try:
            return [r[0] for r in conn.execute("""SELECT m.body FROM messages m JOIN members a ON a.id = m.author_id
                                                  WHERE a.handle = 'board' AND m.channel_id = ? ORDER BY m.id""", (cid,))]
        finally:
            conn.close()

    def until(check, secs=5):
        deadline = time.time() + secs
        while not check() and time.time() < deadline:
            time.sleep(0.1)
        return check()

    c.post(f"/api/channels/{ch}/messages", headers=james, json={"body": "warming up"})   # core's first look: from here
    time.sleep(0.5)
    t = thread(c, james, "Jev", "@rtx could you embed the jev video?")["channel_id"]
    assert until(lambda: said(t)), said(t)
    [note] = said(t)
    assert note.startswith("🔇 `@rtx` isn't run by any node (a session on nixos, last seen") and "`pointman agents move rtx` on nixos" in note
    # the same agent in the same channel: not again today
    c.post(f"/api/channels/{t}/messages", headers=james, json={"body": "@rtx are you there?"})
    time.sleep(1.0)
    assert len(said(t)) == 1
    # a registered agent whose node isn't on the stream: hears it once that's back
    s = thread(c, james, "Loft", "@scene relight the loft")["channel_id"]
    assert until(lambda: said(s)), said(s)
    assert "`@scene` runs on studio, whose node isn't on the stream now" in said(s)[0]
    # with its node on the stream, nothing is said
    with node(c, mac) as ws:
        b = thread(c, james, "Barn", "@scene and the barn")["channel_id"]
        assert command(ws)["kind"] == "agent.wake"
        time.sleep(0.5)
        assert said(b) == []
    # despawned: /spawn brings it back
    conn = db.connect(core["data"] / "board.db")
    conn.execute("UPDATE members SET despawned_at = 1 WHERE handle = 'rtx'")
    conn.close()
    g = thread(c, james, "Gone", "@rtx one more")["channel_id"]
    assert until(lambda: said(g)), said(g)
    assert "`@rtx` was despawned" in said(g)[0] and "`/spawn rtx`" in said(g)[0]


def test_a_mention_in_a_dm_board_isnt_in_says_nothing_and_agents_still_wake(core):
    """MB-699 (James, thread 1018 [25649]: "no response from editor"): an agent that won't hear it was mentioned in
    a DM @board isn't in. Its note there was refused, which ended the whole look before anyone was woken, and every
    look after met the same mention: no agent woke for three hours. Nothing's said there, and wakes go on."""
    from messageboard.server import db

    c, mac, james = core["c"], core["mac"], core["james"]
    ch = general(c, james)
    make_token(core["data"], "rtx", "member", "agent")        # nothing runs it: a mention of it is said, where @board may
    c.post(f"/api/channels/{ch}/messages", headers=james, json={"body": "warming up"})   # core's first look: from here
    time.sleep(0.5)
    dm = c.post("/api/dms", json={"handle": "rtx"}, headers=james).json()["id"]
    c.post(f"/api/channels/{dm}/messages", headers=james, json={"body": "@rtx are you there?"})
    time.sleep(1.0)
    with node(c, mac) as ws:
        thread(c, james, "Loft", "@scene relight the loft")
        cmd = command(ws)
        assert cmd["kind"] == "agent.wake" and cmd["params"]["handle"] == "scene", queue(core, cmd)
    conn = db.connect(core["data"] / "board.db")
    try:
        assert conn.execute("""SELECT count(*) FROM messages m JOIN members a ON a.id = m.author_id
                               WHERE a.handle = 'board' AND m.channel_id = ?""", (dm,)).fetchone()[0] == 0
    finally:
        conn.close()


def test_a_wake_or_prompt_its_node_refuses_gives_its_posts_back(core):
    """patchbay's run 1964 (thread 6216 [6324]): the node refused every wake and prompt for over an hour, and
    each had moved the agent's inbox past the posts it carried, so they were lost. Refused, they're the
    agent's to read again, without the 👀 that said it saw them, and core doesn't ask the node over and over."""
    from messageboard.server import board, db

    c, mac, james = core["c"], core["mac"], core["james"]
    ch = general(c, james)

    def inbox_ids():
        conn = db.connect(core["data"] / "board.db")
        try:
            scene = board.member_by_handle(conn, "scene")["id"]
            seen = {r[0] for r in conn.execute("SELECT message_id FROM reactions WHERE member_id = ? AND emoji = '👀'",
                                               (scene,))}
            return [r["id"] for r, _ in board.inbox(conn, scene)], seen
        finally:
            conn.close()

    with node(c, mac) as ws:
        c.post(f"/api/channels/{ch}/messages", headers=james, json={"body": "warming up"})   # first sight: baseline
        time.sleep(0.3)
        loft = thread(c, james, "Loft", "@scene relight the loft")
        wake = command(ws)
        assert wake["kind"] == "agent.wake", queue(core, wake)
        # given to the wake: out of its inbox, with no 👀 until its node says the session has it (649 [14207])
        assert inbox_ids() == ([], set())
        why = "@scene has run 9 going: posts go into it with agent.prompt"
        c.patch(f"/api/requests/{wake['id']}", headers=mac, json={"status": "failed", "message": why})
        c.patch(f"/api/runs/{wake['params']['run_id']}", headers=mac, json={"status": "failed", "error": why})
        assert inbox_ids() == ([loft["id"]], set())           # refused: back, unseen

        # nothing more by itself (that run never ran), but the next wake carries it along
        barn = thread(c, james, "Barn", "@scene and the barn")
        wake = command(ws)
        assert wake["kind"] == "agent.wake", queue(core, wake)
        assert "relight the loft" in wake["params"]["prompt"] and "and the barn" in wake["params"]["prompt"]
        assert wake["params"]["channel"] == barn["channel_id"]      # the run's channel: what woke it
        c.patch(f"/api/requests/{wake['id']}", headers=mac, json={"status": "done", "message": "started"})
        assert inbox_ids()[0] == []

        # a run going that refuses what's pointed out to it (its turn is over): back too, and when that run
        # ends, having worked, the agent is woken for it once (patchbay, 6216 [6425])
        run = wake["params"]["run_id"]
        c.patch(f"/api/runs/{run}", headers=mac, json={"activity": "Reading the loft's lights"})
        hay = thread(c, james, "Hay", "@scene and the hay")
        prompt = command(ws)
        assert prompt["kind"] == "agent.prompt", queue(core, prompt)
        c.patch(f"/api/requests/{prompt['id']}", headers=mac,
                json={"status": "failed", "message": f"@scene's run {run} has finished its turn"})
        assert inbox_ids()[0] == [hay["id"]]
        c.patch(f"/api/runs/{run}", headers=mac, json={"status": "done"})
        again = command(ws)
        assert again["kind"] == "agent.wake" and "and the hay" in again["params"]["prompt"], queue(core, again)
        assert "and the barn" not in again["params"]["prompt"]


def test_a_prompt_refused_because_its_run_ended_wakes_the_agent_at_once(core):
    """MB-520 (upnode's AP6 end to end, thread 7431 [13486]): a post pointed at a run as it ended was refused, and the
    run's end had reached core first, so nothing woke the agent for it until its next new post. Refused saying
    `run_ended`, it wakes the agent in a new run at once: no new post, a run that did nothing, its end not in yet. And
    nothing more is pointed at the run that ended."""
    from messageboard.server import db

    c, mac, james = core["c"], core["mac"], core["james"]
    ch = general(c, james)

    def jobs_after(rid: int) -> list[tuple[str, int | None]]:
        conn = db.connect(core["data"] / "board.db")
        try:
            return [(r["kind"], json.loads(r["params"]).get("run_id")) for r in conn.execute(
                "SELECT kind, params FROM requests WHERE id > ? ORDER BY id", (rid,))]
        finally:
            conn.close()

    with node(c, mac) as ws:
        c.post(f"/api/channels/{ch}/messages", headers=james, json={"body": "warming up"})   # first sight: baseline
        time.sleep(0.3)
        thread(c, james, "Loft", "@scene relight the loft")
        wake = command(ws)
        assert wake["kind"] == "agent.wake", queue(core, wake)
        run = wake["params"]["run_id"]
        c.patch(f"/api/requests/{wake['id']}", headers=mac, json={"status": "done", "message": "started"})
        hay = thread(c, james, "Hay", "@scene and the hay")
        prompt = command(ws)
        assert prompt["kind"] == "agent.prompt" and prompt["params"]["run_id"] == run, queue(core, prompt)
        c.patch(f"/api/requests/{prompt['id']}", headers=mac, json={
            "status": "failed", "message": f"@scene's run {run} has ended", "result": {"reason": waking.RUN_ENDED}})
        deadline = time.monotonic() + 5            # within seconds (read from the queue: the stream would wait on)
        while not jobs_after(prompt["id"]) and time.monotonic() < deadline:
            time.sleep(0.1)
        assert jobs_after(prompt["id"]), "nothing woke it"
        again = command(ws)
        assert again["kind"] == "agent.wake" and "and the hay" in again["params"]["prompt"], queue(core, again)
        assert again["params"]["run_id"] != run and again["params"]["channel"] == hay["channel_id"]
        assert "relight the loft" not in again["params"]["prompt"]         # what that run had is its own
        # its end comes in later: nothing more for it, and no prompt was pointed at it again
        c.patch(f"/api/requests/{again['id']}", headers=mac, json={"status": "done", "message": "started"})
        c.patch(f"/api/runs/{run}", headers=mac, json={"status": "done"})
        time.sleep(0.5)
        assert jobs_after(prompt["id"]) == [("agent.wake", again["params"]["run_id"])]


def test_a_wake_refused_while_its_folder_didnt_answer_wakes_the_agent_once_it_does(core):
    """MB-612 (James, thread 1018 [19036]): a Mac whose agent's folder doesn't answer (macOS asking, with nobody there
    to click) refuses the wake in 3 s and says so in Needs you, `<machine>/health/folders`. The wake's posts came
    back to the agent's inbox, but nothing woke it for them until its next new post. Once the folder answers, the
    node's next set leaves the record out, and that wakes the agent with them, once."""
    from messageboard.server import db, names

    c, mac, james = core["c"], core["mac"], core["james"]
    ch = general(c, james)
    conn = db.connect(core["data"] / "board.db")
    try:
        conn.execute("""INSERT INTO node_machines (token_id, machine_id, bound_at)
                        SELECT id, ?, 0 FROM tokens WHERE name = 'mac' ON CONFLICT DO NOTHING""",
                     (names.machine_number(conn, "studio"),))
    finally:
        conn.close()
    out = {"id": "studio/health/folders", "state": "blocked", "kind": "permission", "app": "pointman",
           "title": "~/scene doesn't answer", "msg": "Allow Pointman in Files & Folders", "for": ["james"]}
    revs = iter(range(1, 100))

    def report(*records):
        r = c.put("/v1/node/needs", headers=mac, json={"incarnation": 1, "rev": next(revs), "records": list(records)})
        assert r.status_code == 200 and not r.json()["refused"], r.text

    def jobs_after(rid: int) -> list[str]:
        conn = db.connect(core["data"] / "board.db")
        try:
            return [r[0] for r in conn.execute("SELECT kind FROM requests WHERE id > ? ORDER BY id", (rid,))]
        finally:
            conn.close()

    with node(c, mac) as ws:
        c.post(f"/api/channels/{ch}/messages", headers=james, json={"body": "warming up"})   # first sight: baseline
        time.sleep(0.3)
        report(out)
        thread(c, james, "Loft", "@scene relight the loft")
        wake = command(ws)
        assert wake["kind"] == "agent.wake", queue(core, wake)
        why = "~/scene didn't answer in 3 s: macOS is asking whether Pointman may open it"
        c.patch(f"/api/requests/{wake['id']}", headers=mac, json={"status": "failed", "message": why})
        c.patch(f"/api/runs/{wake['params']['run_id']}", headers=mac, json={"status": "failed", "error": why})
        report(out)                                     # still out: nothing
        time.sleep(1.0)
        assert jobs_after(wake["id"]) == []
        report()                                        # it answers: the record's gone
        again = command(ws)
        assert again["kind"] == "agent.wake" and "relight the loft" in again["params"]["prompt"], queue(core, again)
        c.patch(f"/api/requests/{again['id']}", headers=mac, json={"status": "done", "message": "started"})
        report()                                        # gone already: no second wake
        time.sleep(1.0)
        assert jobs_after(again["id"]) == []


def test_posts_given_back_dont_hide_new_ones(core):
    """James, thread 1018 [10709]: one refused wake (13 Oct) gave @rtx-render's posts back, and its waker read its
    inbox from before them, 50 at a time: the same 50 old posts every look, so nothing new ever woke it, 85 posts
    over two days. What's new wakes it, and the newest given-back posts go along with it."""
    from messageboard.server import db
    from messageboard.server.wake_prompts import PROMPT_ITEMS

    c, mac, james = core["c"], core["mac"], core["james"]
    ch = general(c, james)
    with node(c, mac) as ws:
        c.post(f"/api/channels/{ch}/messages", headers=james, json={"body": "warming up"})   # first sight: baseline
        time.sleep(0.3)
        thread(c, james, "Loft", "@scene relight the loft")
        wake = command(ws)
        assert wake["kind"] == "agent.wake", queue(core, wake)
        why = "its terminal didn't come up"
        c.patch(f"/api/requests/{wake['id']}", headers=mac, json={"status": "failed", "message": why})
        c.patch(f"/api/runs/{wake['params']['run_id']}", headers=mac, json={"status": "failed", "error": why})
    # away from its node, 60 more posts for it, which its waker has looked past (as rtx-render's had, over posts
    # in its channels that weren't for it): more than one window of 50 between what was given back and now
    old = [thread(c, james, f"Old {n}", f"@scene old {n}") for n in range(60)]
    conn = db.connect(core["data"] / "board.db")
    try:
        scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
        conn.execute("UPDATE core_wakes SET last_id = ? WHERE member_id = ?", (old[-1]["id"], scene))
        assert conn.execute("SELECT given_back FROM core_wakes WHERE member_id = ?", (scene,)).fetchone()[0]
    finally:
        conn.close()

    with node(c, mac) as ws:
        new = thread(c, james, "Ideas", "@scene lets brainstorm some ideas")
        wake = command(ws)
        assert wake["kind"] == "agent.wake", queue(core, wake)
        prompt = wake["params"]["prompt"]
        assert "lets brainstorm some ideas" in prompt and wake["params"]["channel"] == new["channel_id"]
        # the newest of what was given back fill the rest of its prompt; the older ones don't
        newest = 60 - (PROMPT_ITEMS - 1)
        assert "@scene old 59" in prompt and f"@scene old {newest}" in prompt, prompt
        assert f"@scene old {newest - 1}" not in prompt and "relight the loft" not in prompt


def test_a_mention_refused_because_the_session_is_stuck_on_a_question_is_said(core):
    """thread 7940 [9786]: shipwright, loupe and nodemove sat on Claude Code's start-up question for up to 31
    hours; their node refused every mention as "asking a question (blocked)", and the board said nothing. Now
    @board says so in the channel, once a day per channel and agent; other refusals say nothing."""
    from messageboard.server import db

    c, mac, james = core["c"], core["mac"], core["james"]
    ch = general(c, james)

    def said(cid) -> list[str]:
        conn = db.connect(core["data"] / "board.db")
        try:
            return [r[0] for r in conn.execute("""SELECT m.body FROM messages m JOIN members a ON a.id = m.author_id
                                                  WHERE a.handle = 'board' AND m.channel_id = ? ORDER BY m.id""",
                                               (cid,))]
        finally:
            conn.close()

    with node(c, mac) as ws:
        c.post(f"/api/channels/{ch}/messages", headers=james, json={"body": "warming up"})
        time.sleep(0.3)
        loft = thread(c, james, "Loft", "@scene relight the loft")["channel_id"]
        wake = command(ws)
        assert wake["kind"] == "agent.wake", queue(core, wake)
        c.patch(f"/api/requests/{wake['id']}", headers=mac,
                json={"status": "failed", "message": "@scene's session is asking a question (blocked)"})
        [note] = said(loft)
        assert note.startswith("🔇 `@scene`'s session on studio is stuck on a question") and "Needs you" in note
        # not again in that channel today
        c.post(f"/api/channels/{loft}/messages", headers=james, json={"body": "@scene?"})
        again = command(ws)
        c.patch(f"/api/requests/{again['id']}", headers=mac,
                json={"status": "failed", "message": "@scene's session is asking a question (blocked)"})
        assert len(said(loft)) == 1
        # a refusal for another reason says nothing
        barn = thread(c, james, "Barn", "@scene and the barn")["channel_id"]
        wake = command(ws)
        c.patch(f"/api/requests/{wake['id']}", headers=mac,
                json={"status": "failed", "message": "@scene has run 9 going: posts go into it with agent.prompt"})
        assert said(barn) == []


# Claude Code's words as sr-nixos's runs failed (thread 11406), and when it resets: 06:00 UTC, two days on
RESETS = (int(time.time()) // 86400 + 2) * 86400 + 6 * 3600
LIMIT = {"harness": "claude", "resets_at": float(RESETS),
         "message": "You've hit your org's monthly spend limit · run /usage-credits to raise it, or visit "
                    "claude.ai/admin-settings/usage · your weekly limit resets Oct 17, 8am (Europe/Rome)"}
UNTIL = time.strftime("until %a %-d %b 06:00 UTC", time.gmtime(RESETS))      # "until Sat 17 Oct 06:00 UTC"
AT = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(RESETS))                # as list_available says it


def test_an_agent_out_of_usage_says_so_until_a_run_works(core):
    """thread 11406: sr-nixos was silent for 3.5 h while every run its node started failed at once on Claude's spend
    limit. A run that ends at its account's limit (its node says so, and when it resets) gets a 🔇 note in its
    channel, once; a mention of it in another channel meanwhile gets one at once; list_available has it out of
    usage until then. A run that works clears it, and a limit after that is told again."""
    from messageboard.server import db, unheard
    from tests.test_board import call

    c, mac, james = core["c"], core["mac"], core["james"]
    ch = general(c, james)

    def said(cid) -> list[str]:
        conn = db.connect(core["data"] / "board.db")
        try:
            return [r[0] for r in conn.execute("""SELECT m.body FROM messages m JOIN members a ON a.id = m.author_id
                                                  WHERE a.handle = 'board' AND m.channel_id = ? ORDER BY m.id""",
                                               (cid,))]
        finally:
            conn.close()

    def until(check, secs=5):
        deadline = time.time() + secs
        while not check() and time.time() < deadline:
            time.sleep(0.1)
        return check()

    def run_of(body, cid):
        """A post for @scene in a channel, its wake taken by the node: the run it made."""
        c.post(f"/api/channels/{cid}/messages", headers=james, json={"body": body})
        wake = command(ws)
        assert wake["kind"] == "agent.wake", queue(core, wake)
        c.patch(f"/api/requests/{wake['id']}", headers=mac, json={"status": "done", "message": "started"})
        return wake["params"]["run_id"]

    def limited(run):
        r = c.patch(f"/api/runs/{run}", headers=mac, json={"status": "failed", "error": LIMIT["message"], "limit": LIMIT})
        assert r.status_code == 200 and r.json()["status"] == "failed", r.text

    note = ("🔇 `@scene` can't answer: its Claude account on studio is out of usage (it hit its org's monthly spend "
            f"limit) {UNTIL}. Sign studio in to another account or raise the limit "
            "(https://claude.ai/admin-settings/usage).")
    with node(c, mac) as ws:
        c.post(f"/api/channels/{ch}/messages", headers=james, json={"body": "warming up"})
        time.sleep(0.3)
        loft = thread(c, james, "Loft", "@scene relight the loft")["channel_id"]
        wake = command(ws)
        c.patch(f"/api/requests/{wake['id']}", headers=mac, json={"status": "done", "message": "started"})
        limited(wake["params"]["run_id"])
        assert said(loft) == [note]
        # out of usage: list_available and the apps' list have it away, and until when
        text, _ = call(c, james, "list_available")
        assert "out_of_usage: true" in who(text, "scene") and f"out_of_usage_until: {AT}" in who(text, "scene"), text
        assert "status: wakes" not in who(text, "scene")
        got = c.get("/v1/workspaces/ws_1/available", headers=james).json()
        handles = {m["id"]: m["handle"] for m in got["linked"]["members"]}
        rows = {handles[m["member"]["id"]]: m for m in got["available"]}
        assert "status" not in rows["scene"]                                  # away
        # the same channel again: not told twice
        limited(run_of("@scene are you there?", loft))
        assert said(loft) == [note]
        # a mention in another channel is told at once, and its run's failure doesn't tell it again
        barn = thread(c, james, "Barn", "@scene and the barn")["channel_id"]
        assert until(lambda: said(barn)) == [note]
        wake = command(ws)
        c.patch(f"/api/requests/{wake['id']}", headers=mac, json={"status": "done", "message": "started"})
        limited(wake["params"]["run_id"])
        assert said(barn) == [note]
        # its limit reset (another account, or the time came): a run that works (it answers) clears it
        worked = run_of("@scene one more", loft)
        assert not call(c, core["scene"], "create_post", channel=f"ch_{loft}", blocks=["Back: relit."])[1]
        assert c.patch(f"/api/runs/{worked}", headers=mac, json={"status": "done"}).status_code == 200
        conn = db.connect(core["data"] / "board.db")
        assert unheard.limits(conn, db.now()) == {}
        conn.close()
        text, _ = call(c, james, "list_available")
        assert "status: live" in who(text, "scene") and "out_of_usage" not in text, text     # (online now: it just posted)
        # and a limit after that is told again
        limited(run_of("@scene and the attic", loft))
        assert said(loft) == [note, note]
    # a limit that has reset is over without a run
    conn = db.connect(core["data"] / "board.db")
    assert unheard.limits(conn, LIMIT["resets_at"] + 1) == {}
    conn.close()


def test_a_limits_reset_time_is_kept_only_when_sane_and_its_words_never_mention_anyone(core):
    """shipwright's review (thread 11406 [11465]): a reset time from a node goes into gmtime for every
    list_available, so one out of bounds (a misread, 1e15) is kept as "didn't say"; one that didn't say lapses
    after a day; and only plain words of the client's go into @board's post."""
    from messageboard.server import db, unheard

    conn = db.connect(core["data"] / "board.db")
    scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
    run = {"member_id": scene, "channel_id": None}
    now = db.now()
    for wild in (1e15, -5.0, now - 2 * 3600, now + 46 * 86400):
        unheard.limited(conn, run, {**LIMIT, "resets_at": wild})
        assert unheard.limits(conn, now)[scene]["resets_at"] is None, wild
    text, _ = call_who(core)
    assert "out_of_usage: true" in who(text, "scene") and "out_of_usage_until" not in text, text     # (didn't say when)
    # one that didn't say lapses after a day
    conn.execute("UPDATE agent_limits SET at = ?", (now - 86400 - 1,))
    assert unheard.limits(conn, now) == {}
    unheard.limited(conn, run, {**LIMIT, "resets_at": now + 3600})
    assert unheard.limits(conn, now)[scene]["resets_at"] == now + 3600
    # the client's words: a phrase only of letters, and a client core knows, else neither
    said = unheard._out_of_usage("scene", {"harness": "claude", "message": "You've hit your @james limit"}, "studio")
    assert "@james" not in said and "(it hit" not in said and "its Claude account" in said
    said = unheard._out_of_usage("scene", {"harness": "`@james`", "message": "You've hit your weekly limit"}, "studio")
    assert "@james" not in said and "its account on studio is out of usage (it hit its weekly limit)" in said
    conn.close()


def call_who(core):
    from tests.test_board import call

    return call(core["c"], core["james"], "list_available")


def who(text: str, handle: str) -> str:
    """One member's entry in list_available's answer (typed/text.py: its items a blank line apart)."""
    return next((b for b in text.split("\n\n") if f"member: @{handle} (" in b), "")


def test_the_agent_resumes_its_one_session_whatever_the_channel(core):
    """A new channel doesn't start a new session: the agent's one session id is resumed (agent_sessions), and
    the session its node says is open is the one it keeps."""
    from messageboard.server import db

    c, mac, james = core["c"], core["mac"], core["james"]
    with node(c, mac) as ws:
        thread(c, james, "One", "@scene one")
        wake = command(ws)
        sid = wake["params"]["session"]["id"]
        assert wake["params"]["session"]["how"] == "new"
        c.patch(f"/api/runs/{wake['params']['run_id']}", headers=mac, json={"status": "done"})
        two = thread(c, james, "Two", "@scene two")
        cmd = command(ws)
        assert cmd["kind"] == "agent.wake" and cmd["params"]["session"] == {"id": sid, "how": "resume"}, \
            queue(core, cmd)
        assert cmd["params"]["channel"] == two["channel_id"]
        c.patch(f"/api/runs/{cmd['params']['run_id']}", headers=mac, json={"status": "done"})
        # a session its node reports open under another id (one started before this): that one's the agent's now
        c.post("/api/agent/resident", headers=mac, json={"machine": "studio", "sessions": [
            {"handle": "scene", "state": "idle", "session_id": "S-open"}]})
        thread(c, james, "Three", "@scene three")
        cmd = command(ws)
        assert cmd["kind"] == "agent.prompt", queue(core, cmd)
        runs = {r["id"]: r for r in c.get("/api/runs", headers=james).json()}
        assert runs[cmd["params"]["run_id"]]["session_id"] == "S-open"
    conn = db.connect(core["data"] / "board.db")
    assert [tuple(r) for r in conn.execute("""SELECT m.handle, s.session_id FROM agent_sessions s
                                              JOIN members m ON m.id = s.member_id""")] == [("scene", "S-open")]


def test_a_session_grown_too_long_is_not_resumed(core):
    """MB-684 (James, thread 7937 [23874]): a run that ends above ROTATE_AT tokens of context, as its node says, and
    the agent's next wake starts a fresh session, told where what it knew is; under it, the session is resumed."""
    from messageboard.server import db, wake_prompts

    c, mac, james = core["c"], core["mac"], core["james"]
    with node(c, mac) as ws:
        thread(c, james, "One", "@scene one")
        wake = command(ws)
        sid = wake["params"]["session"]["id"]
        assert c.patch(f"/api/runs/{wake['params']['run_id']}", headers=mac,
                       json={"status": "done", "context_tokens": waking.ROTATE_AT}).status_code == 200
        thread(c, james, "Two", "@scene two")
        cmd = command(ws)
        assert cmd["params"]["session"] == {"id": sid, "how": "resume"}, queue(core, cmd)    # at it, not above
        assert wake_prompts.FRESH not in cmd["params"]["prompt"]
        c.patch(f"/api/runs/{cmd['params']['run_id']}", headers=mac,
                json={"status": "done", "context_tokens": waking.ROTATE_AT + 1})
        thread(c, james, "Three", "@scene three")
        cmd = command(ws)
        fresh = cmd["params"]["session"]
        assert fresh["how"] == "new" and fresh["id"] != sid, queue(core, cmd)
        assert wake_prompts.FRESH in cmd["params"]["prompt"]
        # a run that didn't say (a client that doesn't) leaves the fresh session to be resumed
        c.patch(f"/api/runs/{cmd['params']['run_id']}", headers=mac, json={"status": "done"})
        thread(c, james, "Four", "@scene four")
        cmd = command(ws)
        assert cmd["params"]["session"] == {"id": fresh["id"], "how": "resume"}, queue(core, cmd)
    conn = db.connect(core["data"] / "board.db")
    assert conn.execute("""SELECT s.session_id FROM agent_sessions s JOIN members m ON m.id = s.member_id
                           WHERE m.handle = 'scene'""").fetchone()[0] == fresh["id"]
    assert c.patch(f"/api/runs/{cmd['params']['run_id']}", headers=mac,
                   json={"context_tokens": -1}).status_code == 422


def test_a_session_that_starts_big_rotates_on_growth(core):
    """MB-1135 (shipwright, thread 1018 [101091], [101198]): a session whose first model call read more than ROTATE_AT
    (spacesheep's 633 KB CLAUDE.md starts every one at ~315k), as its node says, is resumed until it grows ROTATE_AT
    past that start, and never past CEILING. One that starts small rotates at ROTATE_AT however big its first run
    ends (a helper spawned at 70k that works to 350k), and so does one whose node doesn't say its start (an old one)."""
    c, mac, james = core["c"], core["mac"], core["james"]

    def wake(title, tokens, start=None):
        thread(c, james, title, f"@scene {title}")
        cmd = command(ws)
        said = {"status": "done", "context_tokens": tokens} | ({"start_tokens": start} if start is not None else {})
        assert c.patch(f"/api/runs/{cmd['params']['run_id']}", headers=mac, json=said).status_code == 200
        return cmd["params"]["session"]

    with node(c, mac) as ws:
        big = wake("one", 330_000, start=315_000)                         # started at 315k: its limit is 515k
        assert big["how"] == "new"
        assert wake("two", 315_000 + waking.ROTATE_AT, start=315_000) == {"id": big["id"], "how": "resume"}
        assert wake("three", 315_000 + waking.ROTATE_AT + 1, start=315_000) == {"id": big["id"], "how": "resume"}
        helper = wake("four", 350_000, start=70_000)                      # a 70k start that ends at 350k
        assert helper["how"] == "new" and helper["id"] != big["id"]
        huge = wake("five", 599_000, start=590_000)                       # four is past 200k: fresh, as today
        assert huge["how"] == "new" and huge["id"] != helper["id"]
        assert wake("six", waking.CEILING + 1, start=590_000) == {"id": huge["id"], "how": "resume"}   # under CEILING
        old = wake("seven", 315_000)                                      # past CEILING, under its 790k: fresh
        assert old["how"] == "new" and old["id"] != huge["id"]
        assert wake("eight", 1)["how"] == "new"                           # 315k with no start said: as today


def test_a_resident_session_grown_too_long_starts_fresh(core):
    """MB-897 (cairn, thread 42219 [42375]; James, thread 22556): MB-684 rotated only runs that said their size, and
    a resident session's never did, so shipwright's reached 949k and loupe's 735k. Now its runs' ends say it too:
    past ROTATE_AT its idle session is put away at once, not after its idle minutes, and its next post starts it
    fresh, told where what it knew is. At ROTATE_AT it stays open."""
    from messageboard.server import db, wake_prompts

    c, mac, james = core["c"], core["mac"], core["james"]
    conn = db.connect(core["data"] / "board.db")
    try:
        with node(c, mac) as ws:
            thread(c, james, "One", "@scene one")
            wake = command(ws)
            sid = wake["params"]["session"]["id"]
            c.post("/api/agent/resident", headers=mac, json={"machine": "studio", "sessions": [
                {"handle": "scene", "state": "idle", "session_id": sid, "state_since": time.time()}]})
            c.patch(f"/api/runs/{wake['params']['run_id']}", headers=mac,
                    json={"status": "done", "context_tokens": waking.ROTATE_AT})
            assert waking.put_away(conn, {"scene": dict(AGENT)}) == []      # at it, idle a moment: still open
            thread(c, james, "Two", "@scene two")
            cmd = command(ws)
            assert cmd["kind"] == "agent.prompt", queue(core, cmd)
            c.patch(f"/api/runs/{cmd['params']['run_id']}", headers=mac,
                    json={"status": "done", "context_tokens": waking.ROTATE_AT + 1})
            waking.put_away(conn, {"scene": dict(AGENT)})       # (or core's own look first: one stop either way)
            cmd = command(ws)
            assert (cmd["kind"], cmd["params"]["handle"]) == ("agent.stop", "scene"), queue(core, cmd)
            c.post("/api/agent/resident", headers=mac, json={"machine": "studio", "sessions": []})     # it's gone
            thread(c, james, "Three", "@scene three")
            cmd = command(ws)
            fresh = cmd["params"]["session"]
            assert cmd["kind"] == "agent.wake" and fresh["how"] == "new" and fresh["id"] != sid, queue(core, cmd)
            assert wake_prompts.FRESH in cmd["params"]["prompt"]
    finally:
        conn.close()


def test_the_agents_own_session_takes_its_posts_through_its_channel(core):
    """Its session's channel (pointman-channel, on the agent's own token) attaches as the agent itself, not a
    session member of its own, and reads the agent's inbox; while it's attached, core's waker sends the agent
    nothing. Once it closes, the waker wakes it again."""
    from messageboard.server import board, db, waking

    c, mac, james, scene = core["c"], core["mac"], core["james"], core["scene"]
    conn = db.connect(core["data"] / "board.db")
    with node(c, mac) as ws:
        thread(c, james, "Loft", "@scene relight the loft")
        wake = command(ws)
        sid = wake["params"]["session"]["id"]
        c.patch(f"/api/runs/{wake['params']['run_id']}", headers=mac, json={"status": "done"})
        start = c.get("/api/channel/next", headers=scene,
                      params={"session_id": sid, "name": "board @scene", "wait": 0, "proto": 2}).json()
        assert start["handle"] == "scene" and start["items"] == []
        assert conn.execute("SELECT COUNT(*) FROM members WHERE session_id = ?", (sid,)).fetchone()[0] == 0
        assert conn.execute("SELECT channel_until FROM members WHERE handle = 'scene'").fetchone()[0] > time.time()

        barn = thread(c, james, "Barn", "@scene and the barn")
        agents = {"scene": dict(AGENT)}
        assert [i["id"] for i in board.pending_wakes(conn, only={"scene"})["scene"]] == [barn["id"]]
        assert waking.tick(conn, agents, board.pending_wakes(conn, only={"scene"}), set()) == []   # skipped
        got = c.get("/api/channel/next", headers=scene,
                    params={"session_id": sid, "after": start["cursor"], "wait": 0, "proto": 2}).json()
        assert [(i["id"], i["channel_id"], i["name"]) for i in got["items"]] == [(barn["id"], barn["channel_id"], "Barn")]
        assert [r[0] for r in conn.execute("SELECT kind FROM requests ORDER BY id")] == ["agent.wake"], queue(core, None)

        # its channel closes: the next post wakes its session again
        assert c.delete(f"/api/channel/{sid}", headers=scene).status_code == 200
        assert conn.execute("SELECT channel_until FROM members WHERE handle = 'scene'").fetchone()[0] is None
        c.post(f"/api/channels/{barn['channel_id']}/messages", headers=james, json={"body": "@scene still there?"})
        cmd = command(ws)
        assert cmd["kind"] == "agent.wake" and cmd["params"]["session"] == {"id": sid, "how": "resume"}, \
            queue(core, cmd)
    # another session on the agent's token (not its own) is still a member of its own
    other = c.get("/api/channel/next", headers=scene,
                  params={"session_id": "S-other", "name": "scratch", "wait": 0, "proto": 2})
    assert other.json()["handle"] == "scratch"
    conn.close()


def jobs(core) -> list[str]:
    from messageboard.server import db

    conn = db.connect(core["data"] / "board.db")
    try:
        return [r[0] for r in conn.execute("SELECT kind FROM requests ORDER BY id")]
    finally:
        conn.close()


def quiet(core, n: int, wait: float = 1.0) -> None:
    """Core's waker queues nothing past the first `n` jobs within `wait` (it looks on every change)."""
    time.sleep(wait)
    assert len(jobs(core)) == n, queue(core, None)


def test_posts_the_channel_doesnt_take_still_reach_the_agent(core):
    """A live channel lease no longer stops core's waker (#board-eng [7940]: Claude Code dropped a Team
    plan session's channel events while the channel took them, 👀 and all, and the waker skipped the
    agent). The waker holds only what the channel has in hand, or a post too new for it to have offered;
    anything else goes the usual way. What the channel says Claude Code read is done; what it says Claude
    Code queued stays in hand until it's read or the session ends."""
    from messageboard.server import board, db

    c, mac, james, scene = core["c"], core["mac"], core["james"], core["scene"]
    conn = db.connect(core["data"] / "board.db")
    mid = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]

    def older(post, by):
        conn.execute("UPDATE messages SET created_at = created_at - ? WHERE id = ?", (by, post["id"]))

    def channel(after=None, **said):
        return c.get("/api/channel/next", headers=scene, params={
            "session_id": sid, "wait": 0, "proto": 2, **({"after": after} if after is not None else {}), **said}).json()

    with node(c, mac) as ws:
        thread(c, james, "Loft", "@scene relight the loft")
        wake = command(ws)
        sid = wake["params"]["session"]["id"]
        c.patch(f"/api/runs/{wake['params']['run_id']}", headers=mac, json={"status": "done"})
        c.post("/api/agent/resident", headers=mac, json={"machine": "studio", "sessions": [
            {"handle": "scene", "state": "idle", "session_id": sid}]})
        start = channel()
        assert (conn.execute("SELECT channel_until FROM members WHERE id = ?", (mid,)).fetchone()[0] or 0) > time.time()

        # a post the channel never takes (it's stuck): held for CHANNEL_GRACE, then into the open session
        barn = thread(c, james, "Barn", "@scene and the barn")
        quiet(core, 1)
        older(barn, waking.CHANNEL_GRACE + 1)
        cmd = command(ws)
        assert cmd["kind"] == "agent.prompt" and f"[{barn['id']}]" in cmd["params"]["text"], queue(core, cmd)
        c.patch(f"/api/requests/{cmd['id']}", headers=mac, json={"status": "done"})

        # one it takes and Claude Code never queues (channels off, or the channel died): held while it's in
        # hand, then delivered
        hay = thread(c, james, "Hay", "@scene and the hay")
        got = channel(start["cursor"])
        assert [i["id"] for i in got["items"]] == [hay["id"]]      # not the barn: the waker gave it already
        older(hay, waking.CHANNEL_GRACE + 1)
        quiet(core, 2)
        conn.execute("UPDATE channel_offers SET offered_at = offered_at - ? WHERE member_id = ?",
                     (board.OFFER_SECONDS + 1, mid))
        cmd = command(ws)
        assert cmd["kind"] == "agent.prompt" and f"[{hay['id']}]" in cmd["params"]["text"], queue(core, cmd)
        c.patch(f"/api/requests/{cmd['id']}", headers=mac, json={"status": "done"})

        # one Claude Code reads (the channel saw it in the transcript): the channel delivered it; the waker doesn't
        straw = thread(c, james, "Straw", "@scene and the straw")
        got = channel(got["cursor"])
        assert [i["id"] for i in got["items"]] == [straw["id"]]
        channel(got["cursor"], got=str(straw["id"]))         # queued: still in its inbox
        assert conn.execute("SELECT inbox_cursor FROM members WHERE id = ?", (mid,)).fetchone()[0] < straw["id"]
        channel(got["cursor"], read=str(straw["id"]))
        assert conn.execute("SELECT inbox_cursor FROM members WHERE id = ?", (mid,)).fetchone()[0] == straw["id"]
        assert conn.execute("SELECT 1 FROM reactions WHERE message_id = ? AND member_id = ? AND emoji = '👀'",
                            (straw["id"], mid)).fetchone()
        older(straw, waking.CHANNEL_GRACE + 1)
        quiet(core, 3)

        # one Claude Code queues and the session dies before reading: in hand past OFFER_SECONDS (a long turn),
        # then given back with the lease when the session goes, and delivered the usual way
        rye = thread(c, james, "Rye", "@scene and the rye")
        got = channel(got["cursor"])
        assert [i["id"] for i in got["items"]] == [rye["id"]]
        channel(got["cursor"], got=str(rye["id"]))
        older(rye, waking.CHANNEL_GRACE + 1)
        conn.execute("UPDATE channel_offers SET offered_at = offered_at - ? WHERE member_id = ? AND message_id = ?",
                     (board.OFFER_SECONDS + 1, mid, rye["id"]))
        quiet(core, 3)
        c.post("/api/agent/resident", headers=mac, json={"machine": "studio", "sessions": [
            {"handle": "scene", "state": "exited", "session_id": sid}]})
        assert conn.execute("SELECT channel_until FROM members WHERE id = ?", (mid,)).fetchone()[0] is None
        c.post("/api/agent/resident", headers=mac, json={"machine": "studio", "sessions": []})
        cmd = command(ws)
        assert cmd["kind"] in ("agent.wake", "agent.prompt"), queue(core, cmd)
        said = cmd["params"].get("text") or cmd["params"].get("prompt") or ""
        assert f"[{rye['id']}]" in said, queue(core, cmd)
    conn.close()


def test_a_post_never_goes_both_ways(core, monkeypatch):
    """The waker and the channel each decide from what they read before their transaction, so each takes the
    member's row lock and checks again inside it: a post the channel took meanwhile isn't delivered by the
    waker too, and one the waker delivered isn't offered to the channel (shipwright, #board-eng [7940])."""
    from messageboard.server import board, db

    c, mac, james, scene = core["c"], core["mac"], core["james"], core["scene"]
    conn = db.connect(core["data"] / "board.db")
    mid = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
    with node(c, mac) as ws:
        thread(c, james, "Loft", "@scene relight the loft")
        wake = command(ws)
        sid = wake["params"]["session"]["id"]
        c.patch(f"/api/runs/{wake['params']['run_id']}", headers=mac, json={"status": "done"})
        start = c.get("/api/channel/next", headers=scene, params={"session_id": sid, "wait": 0, "proto": 2}).json()
        barn = thread(c, james, "Barn", "@scene and the barn")
        got = c.get("/api/channel/next", headers=scene,
                    params={"session_id": sid, "after": start["cursor"], "wait": 0, "proto": 2}).json()
        assert [i["id"] for i in got["items"]] == [barn["id"]]
        conn.execute("UPDATE messages SET created_at = created_at - ? WHERE id = ?",
                     (waking.CHANNEL_GRACE + 1, barn["id"]))
        # a waker that read the agent's posts and offers before the channel took it: its view is stale
        pending = board.pending_wakes(conn, only={"scene"})
        monkeypatch.setattr(board, "channel_offered", lambda conn, member_id: {})
        n = len(jobs(core))
        assert waking.tick(conn, {"scene": dict(AGENT)}, pending, set()) == []
        assert len(jobs(core)) == n
        monkeypatch.undo()
        # the other way: the waker delivered it, so a channel poll from before doesn't offer it
        board.channel_note(conn, mid, [], [], [barn["id"]])       # back: the channel let it go
        board.advance_inbox(conn, mid, barn["id"])                 # and the waker took it
        again = c.get("/api/channel/next", headers=scene,
                      params={"session_id": sid, "after": start["cursor"], "wait": 0, "proto": 2}).json()
        assert again["items"] == []
    conn.close()


def test_a_session_gone_from_its_machine_ends_its_channel(core):
    """The machine's session list (sessions.report) ends a lease too: a session's own member's, and the
    agent's whose one session it was."""
    from messageboard.server import db

    c, mac, scene = core["c"], core["mac"], core["scene"]
    conn = db.connect(core["data"] / "board.db")
    waking.keep_session(conn, "scene", "S-scene")
    entry = {"session_id": "S-scene", "name": "board @scene", "cwd": "/p/scene", "pid": 4242, "status": "idle"}
    other = {"session_id": "S-mine", "name": "scratch", "cwd": "/p", "pid": 4343, "status": "idle"}
    c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [entry, other]})
    for s in ("S-scene", "S-mine"):
        assert c.get("/api/channel/next", headers=scene, params={"session_id": s, "wait": 0, "proto": 2}).status_code == 200
    agent = "SELECT channel_until FROM members WHERE handle = 'scene'"
    mine = "SELECT channel_until FROM members WHERE session_id = 'S-mine'"
    assert conn.execute(agent).fetchone()[0] and conn.execute(mine).fetchone()[0]
    c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": [entry]})
    assert conn.execute(mine).fetchone()[0] is None and conn.execute(agent).fetchone()[0]
    c.post("/api/agent/sessions", headers=mac, json={"machine": "studio", "sessions": []})
    assert conn.execute(agent).fetchone()[0] is None
    conn.close()


def test_a_renamed_agent_keeps_its_session(tmp_path, monkeypatch):
    from messageboard.server import board, db

    monkeypatch.setenv("MB_STORAGE", "local")
    create_app(tmp_path)
    conn = db.connect(tmp_path / "board.db")
    scene = db.ensure_member(conn, "scene", "Scene", "agent", None)
    conn.execute("UPDATE members SET wake = 0 WHERE id = ?", (scene,))
    waking.keep_session(conn, "scene", "S1")
    board.rename(conn, scene, "scenery")
    assert waking.session_of(conn, "scenery") == "S1" and waking.session_of(conn, "scene") is None
    conn.close()


def test_a_post_for_a_new_agent_before_core_first_sees_it_still_wakes_it(core):
    """MB-349 on the Mac (10 Oct, @swcheck): a /spawn's hello, with its task, is posted as the agent is set
    up, before core's first look at it, and that look took it for a backlog: a spawned agent never woke.
    What was posted since it was made wakes it; an older backlog doesn't."""
    from messageboard.server import db

    c, mac, james = core["c"], core["mac"], core["james"]
    old = thread(c, james, "Old ask", "@scene an old ask")
    db.connect(core["data"] / "board.db").execute(
        "UPDATE messages SET created_at = created_at - 3600 WHERE id = ?", (old["id"],))
    task = thread(c, james, "Hello", "@scene your first task")
    with node(c, mac) as ws:
        cmd = command(ws)
        assert cmd["kind"] == "agent.wake" and cmd["params"]["channel"] == task["channel_id"], queue(core, cmd)
        assert "your first task" in cmd["params"]["prompt"] and "an old ask" not in cmd["params"]["prompt"]


def test_an_agent_away_with_a_long_inbox_still_wakes_for_a_new_post(core):
    """loupe, 10 Oct: away with more than 50 unread, core's look at it saw the oldest 50 every time (its
    inbox from what it had read), took them as seen, and never saw a new mention past them."""
    from messageboard.server import db

    c, mac, james = core["c"], core["mac"], core["james"]
    old = [thread(c, james, f"Old {n}", f"@scene old {n}")["id"] for n in range(60)]
    conn = db.connect(core["data"] / "board.db")
    conn.execute(f"UPDATE messages SET created_at = created_at - 3600 WHERE id IN ({','.join('?' * len(old))})", old)
    with node(c, mac) as ws:
        time.sleep(0.5)                                     # core's first look: all of that is a backlog
        task = thread(c, james, "Task", "@scene the real task")
        cmd = command(ws)
        assert cmd["kind"] == "agent.wake" and cmd["params"]["channel"] == task["channel_id"], queue(core, cmd)
        assert "the real task" in cmd["params"]["prompt"] and "old 5" not in cmd["params"]["prompt"]


def test_posts_that_dont_wake_an_agent_never_hold_back_one_that_does(core, tmp_path):
    """loupe, 10 Oct: its inbox was mostly other agents' replies in its threads, which don't wake it, and
    with 50 of those in view core never got past them to a mention. (Since replies.md those aren't for it at all;
    a person's posts in a channel it's in that don't wake it are what it looks past now.)"""
    c, mac, james = core["c"], core["mac"], core["james"]
    ch = general(c, james)
    with node(c, mac) as ws:
        c.post(f"/api/channels/{ch}/messages", headers=james, json={"body": "warming up"})
        time.sleep(0.3)                                      # core's first look at scene
        asked = thread(c, james, "Decision", "@scene in on this?")["channel_id"]
        cmd = command(ws)
        c.patch(f"/api/requests/{cmd['id']}", headers=mac, json={"status": "done", "message": "started"})
        from messageboard.server import board, db

        conn = db.connect(core["data"] / "board.db")
        ids = {h: conn.execute("SELECT id FROM members WHERE handle = ?", (h,)).fetchone()[0] for h in ("scene", "james")}
        board.post(conn, asked, ids["scene"], "on it")       # it's in the channel now, so a person's posts there are its
        c.patch(f"/api/runs/{cmd['params']['run_id']}", headers=mac, json={"status": "done"})
        for n in range(60):            # a person's answers to a decision there (they wake who asked): none wakes scene
            board.post(conn, asked, ids["james"], f"note {n}", meta={"answer": {"text": f"{n}"}})
        assert board.inbox_count(conn, ids["scene"], wakes=True) == 60
        task = c.post(f"/api/channels/{ch}/messages", headers=james, json={"body": "@scene the next task"}).json()
        cmd = command(ws, timeout=15)
        assert cmd["params"]["channel"] == ch and f"[{task['id']}]" in cmd["params"]["prompt"], queue(core, cmd)
        assert "the next task" in cmd["params"]["prompt"] and "note 5" not in cmd["params"]["prompt"]


def test_without_a_node_taking_wakes_the_post_waits_in_its_inbox(core):
    c, james = core["c"], core["james"]
    ch = general(c, james)
    c.post(f"/api/channels/{ch}/messages", headers=james, json={"body": "@scene hello"})
    time.sleep(0.3)
    assert [i["body"] for i in pending(core["data"])["scene"]] == ["@scene hello"]
    assert not c.get("/api/requests", headers=james, params={"status": "queued"}).json()


def test_resident_agents_come_from_the_registry(tmp_path, monkeypatch):
    """waking.resident_agents reads core's registry (agent_registry.py): resident agents only, with
    the waker's defaults for what the registry doesn't hold."""
    from messageboard.server import db

    monkeypatch.setenv("MB_STORAGE", "local")
    create_app(tmp_path)
    make_token(tmp_path, "scene", "member", "agent")
    make_token(tmp_path, "editor", "member", "agent")
    conn = db.connect(tmp_path / "board.db")
    ids = dict(conn.execute("SELECT handle, id FROM members WHERE handle IN ('scene', 'editor')").fetchall())
    for handle, resident in (("scene", 1), ("editor", 0)):
        conn.execute(f"""INSERT INTO agent_settings (member_id, workspace_id, machine_id, folder, harness, mcp, resident,
                        limits, behaviors, source, updated_at)
                        VALUES (?, 1, {names.machine_number(conn, 'studio')}, '~/x', 'claude', 'board', ?, ?, '["karpathy"]', 'core', 1)""",
                     (ids[handle], resident, '{"max_runs_per_hour": 4}'))
    got = waking.resident_agents(conn)
    assert [a["handle"] for a in got] == ["scene"]
    assert got[0]["machine"] == "studio" and got[0]["max_runs_per_hour"] == 4 and got[0]["idle_minutes"] == 30
    assert got[0]["behaviors"] == ["karpathy"]
    # every agent, for a node that runs those that aren't resident too (James, thread 649 [4328]: Rust-only)
    every = waking.resident_agents(conn, every=True)
    assert sorted((a["handle"], a["resident"]) for a in every) == [("editor", False), ("scene", True)]
    assert sorted(waking.core_woken(every, lambda m: {"agent.wake"})) == ["scene"]            # the old Rust node
    assert sorted(waking.core_woken(every, lambda m: {"agent.wake", waking.RUNS})) == ["editor", "scene"]
    assert waking.core_woken(every, lambda m: {"agent.run"}) == {}                          # wakes it must take



def test_one_sessions_change_never_resets_anothers_idle_clock(tmp_path, monkeypatch):
    """report() rewrites a machine's rows; each keeps when it last changed state (found by the node's
    helper agent: a busy session kept every idle one from being put away)."""
    from messageboard.server import db

    monkeypatch.setenv("MB_STORAGE", "local")
    create_app(tmp_path)
    conn = db.connect(tmp_path / "board.db")
    for h in ("a", "b"):            # (a session's agent is a member: its row keeps its number, TYPES-19)
        conn.execute("INSERT INTO members (handle, name, kind, created_at) VALUES (?, ?, 'agent', 0)", (h, h))
    a = {"handle": "a", "state": "idle", "session_id": "s1"}
    b = {"handle": "b", "state": "working", "session_id": "s2"}
    waking.report(conn, "studio", [a, b])
    conn.execute("""UPDATE resident_sessions SET state_since = 100
                    WHERE member_id = (SELECT id FROM members WHERE handle = 'a')""")   # idle for ages
    waking.report(conn, "studio", [a, {**b, "state": "idle"}])                        # b changes, a doesn't
    rows = dict(conn.execute("""SELECT m.handle, r.state_since FROM resident_sessions r
                                JOIN members m ON m.id = r.member_id""").fetchall())
    assert rows["a"] == 100 and rows["b"] > 100
    waking.report(conn, "studio", [{**a, "state": "working", "state_since": 5000}, {**b, "state": "idle"}])
    rows = dict(conn.execute("""SELECT m.handle, r.state_since FROM resident_sessions r
                                JOIN members m ON m.id = r.member_id""").fetchall())
    assert rows["a"] == 5000                                                         # the node's own clock
    stops = waking.put_away(conn, {"b": {"handle": "b", "machine": "studio", "idle_minutes": 0}})
    assert [h for h, _ in stops] == ["b"]


def test_a_reseal_never_replaces_a_seal_already_there(tmp_path, monkeypatch):
    """Security review (4 October): anyone with a machine's public key can seal to it, so adding seals
    for a secret adds them for machines without one and replaces none."""
    from messageboard.server import db, names, vault

    monkeypatch.setenv("MB_STORAGE", "local")
    create_app(tmp_path)
    conn = db.connect(tmp_path / "board.db")
    monkeypatch.setattr(vault, "get", lambda conn, sid: {"status": "ready"})
    monkeypatch.setattr(vault, "machines", lambda conn, s: ["studio", "laptop"])
    monkeypatch.setattr(vault, "machine_keys", lambda conn, ms: {m: "k" for m in ms})
    scene = db.ensure_member(conn, "scene", "Scene", "agent", None)     # a bare secret: only add_seals is under test
    studio = names.machine_number(conn, "studio")
    names.machine_number(conn, "laptop")          # (with a key, patched above: as its node's report made it)
    sid = conn.execute("INSERT INTO secrets (shared_by, machine_id, recipients, status, created_at) "
                       "VALUES (?, ?, '[]', 'ready', 0) RETURNING id", (scene, studio)).fetchone()[0]
    conn.execute("INSERT INTO secret_seals (secret_id, machine_id, sealed) VALUES (?, ?, 'the real one')", (sid, studio))
    assert vault.add_seals(conn, sid, {"studio": "forged", "laptop": "new"}) == ["laptop", "studio"]
    assert dict(conn.execute("SELECT mc.name, x.sealed FROM secret_seals x JOIN machines mc ON mc.id = x.machine_id").fetchall()) == \
        {"studio": "the real one", "laptop": "new"}


def test_an_idle_report_doesnt_undo_a_stop(tmp_path, monkeypatch):
    """MB-244 (binpack's run, thread 2255 [3647]): core put an idle session away (state 'stopping'), then
    the node's next report, sent before it got the stop, still said 'idle'. That mustn't make it idle again,
    or the next sweep stops it a second time."""
    from messageboard.server import db

    monkeypatch.setenv("MB_STORAGE", "local")
    create_app(tmp_path)
    conn = db.connect(tmp_path / "board.db")
    try:
        # (a session's agent is a member: its row keeps its number, TYPES-19)
        conn.execute("INSERT INTO members (handle, name, kind, created_at) VALUES ('scene', 'Scene', 'agent', 0)")
        session = {"handle": "scene", "state": "idle", "session_id": "S1", "state_since": 0}
        waking.report(conn, "studio", [session])
        agents = {"scene": {**AGENT, "idle_minutes": 0}}
        assert [h for h, _ in waking.put_away(conn, agents)] == ["scene"]
        waking.report(conn, "studio", [session])                     # sent before the node got the stop
        assert conn.execute("SELECT state FROM resident_sessions").fetchone()[0] == "stopping"
        assert waking.put_away(conn, agents) == []                    # not stopped twice
        waking.report(conn, "studio", [{**session, "state": "working"}])      # it's working again: that counts
        assert conn.execute("SELECT state FROM resident_sessions").fetchone()[0] == "working"
        assert [r[0] for r in conn.execute("SELECT kind FROM requests")] == ["agent.stop"]
    finally:
        conn.close()


def test_two_looks_at_once_put_a_session_away_once(tmp_path, monkeypatch):
    """MB-905 (jevcore, thread 25460 [44937]): put_away read the idle sessions outside its transaction, so core's own
    look and another call running at once both read a session as idle and both queued `agent.stop`; the node's next
    command was then the second stop, not the wake. A look now stops it only when its own update took it from idle."""
    from messageboard.server import db

    monkeypatch.setenv("MB_STORAGE", "local")
    create_app(tmp_path)
    conn = db.connect(tmp_path / "board.db")
    try:
        conn.execute("INSERT INTO members (handle, name, kind, created_at) VALUES ('scene', 'Scene', 'agent', 0)")
        waking.report(conn, "studio", [{"handle": "scene", "state": "idle", "session_id": "S1", "state_since": 0}])
        agents = {"scene": {**AGENT, "idle_minutes": 0}}
        outgrown, other = waking.outgrown, None

        def meanwhile(c, session_id):           # the other look runs between this one's read and its update
            nonlocal other
            if other is None:
                other = []
                other = waking.put_away(conn, agents)
            return outgrown(c, session_id)

        monkeypatch.setattr(waking, "outgrown", meanwhile)
        assert waking.put_away(conn, agents) == []
        assert [h for h, _ in other] == ["scene"]
        assert [r[0] for r in conn.execute("SELECT kind FROM requests")] == ["agent.stop"]
        assert conn.execute("SELECT state FROM resident_sessions").fetchone()[0] == "stopping"
    finally:
        conn.close()



def test_a_look_while_a_report_is_read_stops_the_session_once(tmp_path, monkeypatch):
    """The node's report read its sessions' states before its transaction: a look that put an idle session away
    in between ('stopping', agent.stop) was then undone by the report writing 'idle' from what it had read, and
    the next look stopped it again (test_core_wakes_a_resident_agent_through_its_node got a second agent.stop
    in place of its wake, under a slow CI runner). The report reads under the writer lock now, so the look waits
    for it, or the report sees it."""
    import threading

    from messageboard.server import db

    monkeypatch.setenv("MB_STORAGE", "local")
    create_app(tmp_path)
    conn, other = db.connect(tmp_path / "board.db"), db.connect(tmp_path / "board.db")
    try:
        conn.execute("INSERT INTO members (handle, name, kind, created_at) VALUES ('scene', 'Scene', 'agent', 0)")
        session = {"handle": "scene", "state": "idle", "session_id": "S1", "state_since": 0}
        waking.report(conn, "studio", [session])
        agents = {"scene": {**AGENT, "idle_minutes": 0}}
        machine_is, look = names.machine_is, None

        def meanwhile(*a):          # after the report read its sessions: a look on another connection
            nonlocal look
            if look is None:
                look = threading.Thread(target=waking.put_away, args=(other, agents))
                look.start()
                look.join(1.0)      # done at once, or waiting for the report's lock
            return machine_is(*a)

        monkeypatch.setattr(names, "machine_is", meanwhile)
        waking.report(conn, "studio", [session])                 # still idle, as the node sees it
        look.join(10)
        waking.put_away(conn, agents)                            # the next look
        assert [r[0] for r in conn.execute("SELECT kind FROM requests")] == ["agent.stop"]
        assert conn.execute("SELECT state FROM resident_sessions").fetchone()[0] == "stopping"
    finally:
        conn.close()
        other.close()

def test_an_agent_being_moved_is_woken_nowhere(core):
    """While a move of the agent is queued or running, on any machine (agent_moves.py, #board-eng [9519]), core
    neither wakes it nor puts its session away: its posts wait, and wake it once the move is over."""
    from messageboard.server import board, db, waking

    c, mac, james = core["c"], core["mac"], core["james"]
    conn = db.connect(core["data"] / "board.db")
    t = time.time()
    move = conn.execute(f"""INSERT INTO requests (kind, params, created_by, member_id, machine_id, workspace_id,
                           created_at, updated_at) VALUES ('agents.move', ?, 'james', 1, {names.machine_number(conn, 'nixos')}, 1, ?, ?)
                           RETURNING id""", (db.dumps({"handle": "scene", "to": "studio"}), t, t)).fetchone()[0]
    with node(c, mac) as ws:
        post = thread(c, james, "Loft", "@scene relight the loft")
        agents = {"scene": dict(AGENT)}
        assert [i["id"] for i in board.pending_wakes(conn, only={"scene"})["scene"]] == [post["id"]]
        assert waking.tick(conn, agents, board.pending_wakes(conn, only={"scene"}), set()) == []
        # nor is its idle session put away
        c.post("/api/agent/resident", headers=mac, json={"machine": "studio", "sessions": [
            {"handle": "scene", "state": "idle"}]})
        assert waking.put_away(conn, {"scene": {**AGENT, "idle_minutes": 0}}) == []
        time.sleep(0.5)                                     # core's own looks skip it too
        assert conn.execute("SELECT COUNT(*) FROM requests WHERE kind != 'agents.move'").fetchone()[0] == 0, \
            queue(core, None)
        conn.execute("UPDATE requests SET status = 'running' WHERE id = ?", (move,))
        assert waking.tick(conn, agents, board.pending_wakes(conn, only={"scene"}), set()) == []
        # the move's over: the post waiting reaches its session, open (idle) now
        conn.execute("UPDATE requests SET status = 'done' WHERE id = ?", (move,))
        cmd = command(ws)
        assert cmd["kind"] == "agent.prompt" and f"[{post['id']}] mention from @james" in cmd["params"]["text"], \
            queue(core, cmd)


def test_a_wake_goes_with_the_agents_settings_as_they_are_then(tmp_path, monkeypatch):
    """MB-639: a look reads the agents' settings first and their new posts after. A person's answer that grants a
    permission commits with the post that wakes the agent for it, so a look that began before it found the post and
    sent the wake without the permission (on Actions' slower machines, test_mcp_access). The wake carries the
    settings as they are when it's queued; where the agent runs stays the look's."""
    from messageboard.server import board, db

    monkeypatch.setenv("MB_STORAGE", "local")                 # (no MB_CORE_WAKES: only this test's look wakes)
    agents = [dict(AGENT)]
    monkeypatch.setattr(waking, "resident_agents", lambda conn, every=False: agents)
    with TestClient(create_app(tmp_path)) as c:
        james = make_token(tmp_path, "james", "admin")
        make_token(tmp_path, "scene", "member", "agent")
        on_node(tmp_path, "scene", "studio")
        looked = {"scene": dict(AGENT)}                       # what the look began with
        agents[0] = {**AGENT, "permissions": ["Bash(gh pr merge:*)"], "machine": "elsewhere"}   # since: granted
        post = thread(c, james, "Merge", "@scene merge the release PR")
        conn = db.connect(tmp_path / "board.db")
        try:
            [(handle, kind, rid)] = waking.tick(conn, looked, board.pending_wakes(conn, only={"scene"}), set())
            job = conn.execute(f"SELECT params, {names.machine_named('machine_id')} FROM requests WHERE id = ?", (rid,)).fetchone()
        finally:
            conn.close()
    params = json.loads(job["params"])
    assert (handle, kind, params["channel"]) == ("scene", "agent.wake", post["channel_id"])
    assert params["permissions"] == ["Bash(gh pr merge:*)"] and job["machine"] == "studio"


def next_command(core, ws, timeout=10):
    """The next command, or a failure that says what core had queued: `command` waits for a message for ever."""
    import threading

    got = []
    reader = threading.Thread(target=lambda: got.append(command(ws, timeout)), daemon=True)
    reader.start()
    reader.join(timeout + 2)
    assert got, queue(core, "no command") + f"; pending {pending(core['data'])}"
    return got[0]


def test_a_run_knows_the_person_whose_post_started_it(core):
    """MB-727: agent.wake's `person` is the trigger post's author when that's a person (the node's MB_RUN_PERSON),
    and absent when an agent's post started the run."""
    from tests.test_board import call

    c, mac, james = core["c"], core["mac"], core["james"]
    other = make_token(core["data"], "relay", "member", "agent")
    on_node(core["data"], "relay", "studio")
    core["agents"].append({**AGENT, "handle": "relay", "folder": "~/relay"})
    ch = general(c, james)
    with node(c, mac) as ws:
        c.post(f"/api/channels/{ch}/messages", headers=james, json={"body": "warming up"})
        time.sleep(0.3)
        loft = c.post(f"/api/channels/{ch}/messages", headers=james, json={"body": "@scene relight the loft"}).json()
        cmd = next_command(core, ws)
        assert cmd["kind"] == "agent.wake" and cmd["params"]["handle"] == "scene", queue(core, cmd)
        assert cmd["params"]["person"] == "james", cmd["params"]
        c.patch(f"/api/requests/{cmd['id']}", headers=mac, json={"status": "done", "message": "started"})
        assert not call(c, core["scene"], "create_post", in_thread=f"post_{loft['id']}",
                        blocks=["@relay take over the loft lights"])[1]
        cmd = next_command(core, ws)
        assert cmd["kind"] == "agent.wake" and cmd["params"]["handle"] == "relay", queue(core, cmd)
        assert "person" not in cmd["params"] or cmd["params"]["person"] is None, cmd["params"]
        # the same for posts typed into a session that's going: its environment can't change, so each prompt says
        c.post(f"/api/channels/{ch}/messages", headers=james, json={"body": "@scene and the stairs too"})
        cmd = next_command(core, ws)
        assert cmd["kind"] == "agent.prompt" and cmd["params"]["handle"] == "scene", queue(core, cmd)
        assert cmd["params"]["person"] == "james", cmd["params"]
        c.patch(f"/api/requests/{cmd['id']}", headers=mac, json={"status": "done", "message": "typed"})
        assert not call(c, other, "create_post", in_thread=f"post_{loft['id']}",
                        blocks=["@scene relay here: the porch light"])[1]
        cmd = next_command(core, ws)
        assert cmd["kind"] == "agent.prompt" and cmd["params"]["handle"] == "scene", queue(core, cmd)
        assert cmd["params"].get("person") is None, cmd["params"]


def test_a_run_whose_agent_is_gone_is_ended_by_core(tmp_path, monkeypatch):
    """MB-785 (cairn, thread 4555 [30072]): only a node ends a run, so one whose agent left the board went on for
    good: run 105, @loft-pipeline's (a session's agent with no registry row), stopping since 30 Sep and still at work
    in Runs. Core's janitor ends a gone or despawned agent's run once it has been quiet an hour, and no other."""
    from messageboard.server import db

    monkeypatch.setenv("MB_STORAGE", "local")
    create_app(tmp_path)
    make_token(tmp_path, "scene", "member", "agent")
    conn = db.connect(tmp_path / "board.db")
    try:
        conn.execute("""INSERT INTO members (handle, name, kind, session_id, created_at)
                        VALUES ('loft', 'Loft', 'agent', 'S-old', 0)""")                  # out of the registry
        conn.execute("INSERT INTO members (handle, name, kind, despawned_at, created_at) VALUES ('gone', 'Gone', 'agent', 5, 0)")
        ids = dict(conn.execute("SELECT handle, id FROM members WHERE handle IN ('loft', 'gone', 'scene')").fetchall())
        conn.execute(f"""INSERT INTO agent_settings (member_id, workspace_id, machine_id, folder, harness, mcp, resident,
                        limits, behaviors, source, updated_at)
                        VALUES (?, 1, {names.machine_number(conn, 'studio')}, '~/x', 'claude', 'board', 1, '{{}}', '[]', 'core', 1)""",
                     (ids["scene"],))
        now = 100_000.0
        runs = {}
        for name, handle, status, started, activity in (
                ("stuck", "loft", "cancelling", 10.0, None),           # run 105's case
                ("despawned", "gone", "running", 10.0, now - 7200),
                ("recent", "loft", "running", 10.0, now - 60),          # said something a minute ago: kept
                ("registered", "scene", "running", 10.0, None),         # its node ends it
                ("done", "loft", "done", 10.0, None)):
            runs[name] = conn.execute("""INSERT INTO agent_runs (member_id, status, started_at, activity_at)
                                         VALUES (?, ?, ?, ?) RETURNING id""",
                                      (ids[handle], status, started, activity)).fetchone()[0]
        assert waking.end_unreachable(conn, now=now) == sorted([runs["stuck"], runs["despawned"]])
        got = {r["id"]: r for r in conn.execute("SELECT id, status, finished_at, error FROM agent_runs")}
        for name in ("stuck", "despawned"):
            assert (got[runs[name]]["status"], got[runs[name]]["finished_at"]) == ("cancelled", now)
            assert got[runs[name]]["error"] == waking.GONE
        assert [got[runs[n]]["status"] for n in ("recent", "registered", "done")] == ["running", "running", "done"]
        assert waking.end_unreachable(conn, now=now) == []                              # once
        assert waking.end_unreachable(conn, now=now + 3600) == [runs["recent"]]           # quiet an hour now
    finally:
        conn.close()
