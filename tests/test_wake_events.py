"""A mention wakes its agent whoever posts it, and deliveries and job ends are wakes (PFE-20, PFE-21; editor,
thread 13661 [13681]). @mac's and @linux's posts (render scripts, and `pointman post` from background jobs) never
woke @editor: they're posted as a node's own member, and core's waker skipped every post by one. A job an agent
asked a machine for wakes it as it ends, with its files."""

import json
import time

from messageboard.server import db
from tests.test_core_wakes import command, core, general, node, queue, thread  # noqa: F401  (core is a fixture)
from tests.test_board import call, env  # noqa: F401  (env is a fixture)
from tests.test_typed_mcp import line
from tests.test_server import make_token, publish, upload
from tests.test_splits import ask, claim, farm, report  # noqa: F401  (farm is a fixture)


def wakes(core) -> list[dict]:
    """What core sent the agent's node, oldest first: each wake's or prompt's params."""
    conn = db.connect(core["data"] / "board.db")
    try:
        return [json.loads(r[0]) for r in conn.execute(
            "SELECT params FROM requests WHERE kind IN ('agent.wake', 'agent.prompt') ORDER BY id")]
    finally:
        conn.close()


def woken(core, ws, timeout: float = 8.0) -> dict:
    """The next wake or prompt core sends the agent's node. It fails when none comes, rather than hanging, as
    `command` alone would (receive_json has no timeout): core's requests are looked at first."""
    deadline = time.time() + timeout
    while len(wakes(core)) <= core.setdefault("taken", 0):
        if time.time() > deadline:
            raise AssertionError(f"nothing woke it: {queue(core, None)}")
        time.sleep(0.1)
    core["taken"] += 1
    return command(ws)


def said(cmd) -> str:
    return cmd["params"].get("prompt") or cmd["params"].get("text") or ""


def posts(core, root) -> list[tuple[str, str]]:
    """A thread's replies: (author, body)."""
    conn = db.connect(core["data"] / "board.db")
    try:
        return [(r[0], r[1]) for r in conn.execute("""SELECT a.handle, m.body FROM messages m JOIN members a ON
                                                      a.id = m.author_id WHERE m.thread_id = ? ORDER BY m.id""",
                                                   (root,))]
    finally:
        conn.close()


def done(c, mac, cmd):
    c.patch(f"/api/runs/{cmd['params']['run_id']}", headers=mac, json={"status": "done"})


def job_id(text: str) -> int:
    """The job create_job answers with, as a number: its `id: job_<n>` line."""
    return int(line(text, "id").removeprefix("job_"))


def online(c, mac):
    """The Mac's node says it's up and runs Blender (create_job and share_file need one that is)."""
    hb = {"hostname": "studio", "extensions": [{"id": "blender", "version": "0.1.0", "state": "running"}]}
    assert c.post("/api/agent/heartbeat", json={"info": hb}, headers=mac).status_code == 200


def asked(text: str) -> int:
    """The request a tool's answer names: "… (request 12) …"."""
    return int(text.split("request ")[1].split(")")[0])


def warm(c, james, ch):
    c.post(f"/api/channels/{ch}/messages", headers=james, json={"body": "warming up"})   # first sight: baseline
    time.sleep(0.3)


def test_a_machines_mention_wakes_its_agent_and_the_loop_guard_doesnt_count_it(core):
    """@mac's "@editor clean-voice job done" (12676) went unheard for 6 h. A node's own member posts what scripts and
    jobs say through it, and a node never answers a post, so its post can't be a hop in agents' loop: it wakes the
    agent, as a person's does, and isn't counted. An agent's post is still counted, and held at the limit."""
    c, mac, james = core["c"], core["mac"], core["james"]
    core["agents"][0]["max_runs_per_hour"] = 1
    editor = make_token(core["data"], "editor", "admin", "agent")
    ch = general(c, james)
    with node(c, mac) as ws:
        warm(c, james, ch)
        root = thread(c, james, ch, "Spacesheep v1", "the cut")["id"]
        c.post(f"/api/channels/{ch}/messages", headers=editor, json={"body": "@scene relight it", "thread_id": root})
        wake = woken(core, ws)
        assert wake["kind"] == "agent.wake", queue(core, wake)       # its one run this hour from agents' posts
        done(c, mac, wake)
        # a script on the machine posts, as `pointman post` does: through the node's routes, as the node's member
        job = c.post(f"/v1/node/channels/{ch}/messages", headers=mac,
                     json={"body": "@scene clean-voice job done 15:40 UTC", "thread_id": root}).json()
        wake = woken(core, ws)
        assert wake["kind"] == "agent.wake", queue(core, wake)
        assert f"[{job['id']}] mention from @mac in #general › “Spacesheep v1” (thread {root})" in said(wake)
        done(c, mac, wake)
        # it didn't count: an agent's post is still the one held, and @board says so once
        c.post(f"/api/channels/{ch}/messages", headers=editor, json={"body": "@scene and again", "thread_id": root})
        time.sleep(1.0)
        assert len(wakes(core)) == 2, queue(core, None)
        assert any(a == "board" and "loop guard" in b for a, b in posts(core, root))


def test_a_cli_jobs_mention_wakes_its_agent(core):
    """11969: a background job's `pointman post @editor "…"` from another machine (@linux) is a DM from that
    machine (the CLI's `@handle`), and a reply in a thread (`--reply-to`) names it: each wakes it."""
    c, mac, james = core["c"], core["mac"], core["james"]
    linux = make_token(core["data"], "linux", "agent")       # nixos's node: posts as @linux
    ch = general(c, james)
    with node(c, mac) as ws:
        warm(c, james, ch)
        dm = c.post("/v1/node/dms", headers=linux, json={"handle": "scene"}).json()
        note = c.post(f"/v1/node/channels/{dm['id']}/messages", headers=linux,
                      json={"body": "declick job done: 6 files, same length"}).json()
        wake = woken(core, ws)
        assert wake["kind"] == "agent.wake", queue(core, wake)
        assert f"[{note['id']}] dm from @linux in DM with @linux" in said(wake)
        done(c, mac, wake)
        root = thread(c, james, ch, "Renders", "the window clips")["id"]
        time.sleep(0.5)
        reply = c.post(f"/v1/node/channels/{ch}/messages", headers=linux,
                       json={"body": "@scene C0029 (floor) delivered again", "thread_id": root}).json()
        wake = woken(core, ws)
        assert wake["kind"] == "agent.wake" and f"[{reply['id']}] mention from @linux" in said(wake), queue(core, wake)


def test_a_delivery_wakes_its_receiver_with_its_files(core):
    """13333: "@editor C0028 (window) again … Assets 1903,1904,1905 (shared as_is)" didn't wake it. A file posted
    naming an agent wakes it, whoever shares it (a machine's `pointman push`, an agent's share_file as_is), and its
    wake says which files: their asset ids."""
    c, mac, james = core["c"], core["mac"], core["james"]
    linux = make_token(core["data"], "linux", "agent")
    rtx = make_token(core["data"], "rtx", "member", "agent")
    ch = general(c, james)
    with node(c, mac) as ws:
        warm(c, james, ch)
        root = thread(c, james, ch, "Spacesheep v1", "the cut")["id"]
        time.sleep(0.5)
        # a machine's delivery, straight into the thread (`pointman push`)
        sha = upload(c, linux, b"C0028 window, frames 100-180")
        out = publish(c, linux, "deliver/C0028-f100.mov", [{"role": "file", "sha256": sha, "name": "C0028-f100.mov",
                                                            "mime": "video/quicktime"}],
                      kind="other", post={"thread_id": root, "text": "@scene C0028 (window) again"})
        wake = woken(core, ws)
        assert wake["kind"] == "agent.wake", queue(core, wake)
        assert f"[{out['message_id']}] mention from @linux" in said(wake)
        assert f"files: pointman://asset/{out['asset_id']} (C0028-f100.mov, v1)" in said(wake)
        # an agent's share_file(as_is=True), the Mac's node posting it as that agent, while scene's run goes
        online(c, mac)
        text, err = call(c, rtx, "share_file", path="deliver/C0029-f200.mov", thread_id=root, as_is=True,
                         text="@scene C0029 (floor), both ranges", wait_seconds=0)
        assert not err, text
        sha = upload(c, mac, b"C0029 floor, frames 200-260")
        floor = publish(c, mac, "deliver/C0029-f200.mov", [{"role": "file", "sha256": sha, "name": "C0029-f200.mov",
                                                            "mime": "video/quicktime"}],
                        kind="other", post={"request_id": asked(text)})
        cmd = woken(core, ws)
        assert cmd["kind"] == "agent.prompt", queue(core, cmd)
        assert f"[{floor['message_id']}] mention from @rtx" in said(cmd) and f"files {floor['asset_id']}" in said(cmd)


def test_a_finished_job_wakes_the_agent_that_asked(core):
    """A render an agent asked a machine for (create_job) wakes it as it lands: its result is posted as the
    agent where it asked (as before), and that post is the agent's to wake for (`job`), with its file. A job that
    ends with nothing posted (failed, or no thread to post in) is said by the machine that ran it, naming the agent:
    in the job's thread, else in a DM. One a person asked for is theirs to follow, as before."""
    c, mac, james, scene = core["c"], core["mac"], core["james"], core["scene"]
    ch = general(c, james)
    online(c, mac)

    def render(**more) -> int:
        text, err = call(c, scene, "create_job", kind="blender.render",
                         params={"extension": {"file": "pointman://asset/5", "frames": "1-10"}}, **more)
        assert not err, text
        rid = job_id(text)
        assert c.post("/api/requests/claim", json={"kinds": ["blender.render"], "machine": "studio"},
                      headers=mac).json()["id"] == rid
        return rid

    with node(c, mac) as ws:
        warm(c, james, ch)
        root = thread(c, james, ch, "Loft", "the whole shot")["id"]
        time.sleep(0.5)
        # done, with its file: posted as scene in the thread it asked in (as the Rust node's outputs.rs does)
        rid = render(thread=root)
        sha = upload(c, mac, b"the loft, rendered")
        out = publish(c, mac, "blender/loft/loft.mp4", [{"role": "video", "sha256": sha, "name": "loft.mp4"}],
                      kind="video", post={"request_id": rid}, by="scene", caption="Rendered 10 frames")
        assert posts(core, root)[-1] == ("scene", "Rendered 10 frames")
        wake = woken(core, ws)
        assert wake["kind"] == "agent.wake", queue(core, wake)
        assert f"[{out['message_id']}] job {rid} (blender.render) done: its result, posted as you in #general" \
            in said(wake)
        assert f"files: pointman://asset/{out['asset_id']} (loft.mp4, v1)" in said(wake)
        done(c, mac, wake)
        before = len(posts(core, root))
        c.patch(f"/api/requests/{rid}", headers=mac, json={"status": "done", "message": "Rendered 10 frames",
                                                          "result": out})
        time.sleep(0.5)
        assert len(posts(core, root)) == before and len(wakes(core)) == 1      # said already: nothing more
        # failed: the machine says so in the thread, naming scene, which wakes it
        bad = render(thread=root)
        c.patch(f"/api/requests/{bad}", headers=mac, json={"status": "failed", "message": "Blender exited with 1"})
        assert posts(core, root)[-1] == ("mac", f"@scene blender.render (job {bad}) failed: Blender exited with 1")
        wake = woken(core, ws)
        assert wake["kind"] == "agent.wake" and f"blender.render (job {bad}) failed" in said(wake), queue(core, wake)
        done(c, mac, wake)
        # done with nothing posted (no thread to post in): a DM from the machine, with the file
        quiet = render()
        sha = upload(c, mac, b"the barn, rendered")
        barn = publish(c, mac, "blender/barn/barn.mp4", [{"role": "video", "sha256": sha, "name": "barn.mp4"}],
                       kind="video", post={"request_id": quiet}, by="scene")
        assert barn["message_id"] is None
        c.patch(f"/api/requests/{quiet}", headers=mac, json={"status": "done", "message": "Rendered 10 frames",
                                                            "result": barn})
        wake = woken(core, ws)
        assert wake["kind"] == "agent.wake", queue(core, wake)
        assert "from @mac in DM with @mac" in said(wake) and f"blender.render (job {quiet}) is done" in said(wake)
        assert f"files: pointman://asset/{barn['asset_id']}" in said(wake)
        done(c, mac, wake)
        # a person's job: no word from the machine
        mine = c.post("/api/requests", headers=james,
                      json={"kind": "resolve_render", "params": {"thread_id": root}}).json()
        n = len(posts(core, root))
        c.patch(f"/api/requests/{mine['id']}", headers=mac, json={"status": "failed", "message": "no"})
        time.sleep(0.5)
        assert len(posts(core, root)) == n and len(wakes(core)) == 3, queue(core, None)


def test_a_jobs_result_wakes_its_agent_in_a_dm_and_a_side_thread_too(core):
    """shipwright, 13661 [13754]: the result is the agent's own post, which only the `job` rule lets through, and a
    post is in the inbox for the first rule that has it. In a DM, or a side thread the agent follows, `dm` or `side`
    had it first, and its author dropped it: an agent that asked for a render while talking with James in a DM never
    heard the result. `job` comes first, and only for the agent's own posts."""
    from messageboard.server import board

    c, mac, james, scene = core["c"], core["mac"], core["james"], core["scene"]
    ch = general(c, james)
    online(c, mac)
    with node(c, mac) as ws:
        warm(c, james, ch)
        dm = c.post("/api/dms", headers=james, json={"handle": "scene"}).json()["id"]
        root = c.post(f"/api/channels/{dm}/messages", headers=james, json={"body": "@scene render the loft?",
                                                                           "title": "Loft"}).json()["id"]
        done(c, mac, woken(core, ws))
        text, err = call(c, scene, "create_job", kind="blender.render", thread=root,
                         params={"extension": {"file": "pointman://asset/5", "frames": "1-10"}})
        assert not err, text
        rid = job_id(text)
        sha = upload(c, mac, b"the loft, for the DM")
        out = publish(c, mac, "blender/loft/dm.mp4", [{"role": "video", "sha256": sha, "name": "dm.mp4"}],
                      kind="video", post={"request_id": rid}, by="scene", caption="Rendered 10 frames")
        wake = woken(core, ws)
        assert wake["kind"] == "agent.wake", queue(core, wake)
        assert f"[{out['message_id']}] job {rid} (blender.render) done: its result, posted as you in DM with @scene" \
            in said(wake)
        done(c, mac, wake)
        # a side thread it follows: its own post there, carrying a job's result (as a node's could, by hand)
        top = thread(c, james, ch, "Barn", "the barn")["id"]
        under = c.post(f"/api/channels/{ch}/messages", headers=james, json={"body": "the roof", "thread_id": top}).json()
        conn = db.connect(core["data"] / "board.db")
        try:
            me = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
            side = board.post(conn, ch, me, "Rendered the roof", thread_id=top, side_of=under["id"],
                              meta={"job": {"id": 999, "kind": "blender.render", "for": me}})
        finally:
            conn.close()
        wake = woken(core, ws)
        assert wake["kind"] == "agent.wake", queue(core, wake)
        assert f"[{side}] job 999 (blender.render) done" in said(wake)


def test_a_failed_split_render_is_said_to_the_agent_that_asked(farm):
    """A render split across machines (splits.py) ends when a part fails: its asker hears, from the machine whose
    part failed, in the render's thread; its parts, done one by one, say nothing."""
    rid, _ = ask(farm)
    first = claim(farm, "studio")
    part = claim(farm, "nixos")
    report(farm, "studio", first["id"], status="done", progress=100, message="Rendered 5 frames",
           result={"rendered": 5, "segment": {"sha256": "a" * 64, "name": "part-001.mp4"}})
    report(farm, "nixos", part["id"], status="failed", message="Blender exited with 1")
    conn = db.connect(farm["data"] / "board.db")
    try:
        told = [(r[0], r[1]) for r in conn.execute("""SELECT a.handle, m.body FROM messages m JOIN members a
                                                      ON a.id = m.author_id WHERE m.thread_id = ? ORDER BY m.id""",
                                                   (farm["thread"],))]
    finally:
        conn.close()
    assert told == [("nixos", f"@scene blender.render (job {rid}) failed: part 2 failed on nixos: "
                              "Blender exited with 1")]


def test_a_machines_post_reaches_the_agents_session_through_its_channel(core):
    """The session's channel took no machine's posts either ("nor the Mac's posts"): it takes them now."""
    c, mac, james, scene = core["c"], core["mac"], core["james"], core["scene"]
    ch = general(c, james)
    with node(c, mac) as ws:
        thread(c, james, ch, "Loft", "@scene relight the loft")
        wake = woken(core, ws)
        sid = wake["params"]["session"]["id"]
        done(c, mac, wake)
        start = c.get("/api/channel/next", headers=scene,
                      params={"session_id": sid, "name": "board @scene", "wait": 0, "proto": 2}).json()
        note = c.post(f"/v1/node/channels/{ch}/messages", headers=mac,
                      json={"body": "@scene loft render done", "title": "Loft render"}).json()
        got = c.get("/api/channel/next", headers=scene,
                    params={"session_id": sid, "after": start["cursor"], "wait": 0, "proto": 2}).json()
        assert [(i["id"], i["author"]) for i in got["items"]] == [(note["id"], "mac")]


def test_a_mention_of_a_machine_says_it_reads_nothing(core):
    """PFE-29: a mention of @mac or @linux (a node's own member, which scripts and jobs post as) got "isn't run by any
    node … run `pointman agents move mac`", which can't help: a machine reads no posts. It says so, and whom to
    mention instead, once a day per thread, as the other notices do."""
    c, james = core["c"], core["james"]
    ch = general(c, james)
    warm(c, james, ch)
    root = thread(c, james, ch, "Renders", "@mac render the loft")["id"]
    deadline = time.time() + 8
    while not [b for a, b in posts(core, root) if a == "board"] and time.time() < deadline:
        time.sleep(0.1)
    assert posts(core, root) == [("board", "🔇 `@mac` is a machine: scripts and jobs there post as it, but it doesn't "
                                           "read posts, so nothing hears this. Mention the agent it's for.")]
    c.post(f"/api/channels/{ch}/messages", headers=james, json={"body": "@mac are you there?", "thread_id": root})
    time.sleep(1.0)
    assert len([a for a, _ in posts(core, root) if a == "board"]) == 1


def test_a_jobs_end_quotes_its_result(core):
    """PFE-31 (cairn, 13661 [14070]): job 6461's end said "rota.status (job 6461) is done: rota.status", its kind
    and nothing else, so the agent had to look the result up. The machine's word quotes a short form of the result
    (its own words, else its JSON), in a code block nothing in it can @mention anyone from; a long one is cut, and
    says get_job has all of it, which it does."""
    from messageboard.server import waking

    c, mac, james, scene = core["c"], core["mac"], core["james"], core["scene"]
    make_token(core["data"], "editor", "member", "agent")
    ch = general(c, james)
    online(c, mac)

    def render() -> int:
        text, err = call(c, scene, "create_job", kind="blender.render", thread=root,
                         params={"extension": {"file": "pointman://asset/5", "frames": "1-10"}})
        assert not err, text
        return job_id(text)

    with node(c, mac) as ws:
        warm(c, james, ch)
        root = thread(c, james, ch, "Loft", "the whole shot")["id"]
        time.sleep(0.5)
        # a short result, all of it: its JSON, compact; the node's message only its kind, so not said again
        rid = render()
        c.patch(f"/api/requests/{rid}", headers=mac, json={
            "status": "done", "message": "blender.render",
            "result": {"rendered": 10, "folder": "/renders/studio", "note": "for @editor"}})
        assert posts(core, root)[-1] == ("mac", f"@scene blender.render (job {rid}) is done\n\n```\n"
                                                '{"rendered":10,"folder":"/renders/studio","note":"for @editor"}\n```')
        conn = db.connect(core["data"] / "board.db")
        try:
            named = [r[0] for r in conn.execute("""SELECT m.handle FROM mentions x JOIN members m ON m.id = x.member_id
                                                   WHERE x.message_id = (SELECT MAX(id) FROM messages)""")]
        finally:
            conn.close()
        assert named == ["scene"]                   # the quote's @editor is code: nobody else wakes
        wake = woken(core, ws)
        assert wake["kind"] == "agent.wake" and '"rendered":10' in said(wake), queue(core, wake)
        done(c, mac, wake)
        # a long one, in its own words (an extension's answer's `text`), with backticks of its own: cut, and where
        # the rest is
        long = "accounts: " + "aurelio-max 5h 26% · " * 40 + "```end```"
        rid = render()
        c.patch(f"/api/requests/{rid}", headers=mac, json={"status": "done", "message": "blender.render",
                                                          "result": {"text": long, "accounts": [1, 2, 3]}})
        body = posts(core, root)[-1][1]
        assert body.startswith(f"@scene blender.render (job {rid}) is done\n\n```\naccounts: aurelio-max 5h 26%")
        assert body.endswith(f"…\n```\n(cut short: get_job({rid}) has all of it)")
        assert len(body.split("```\n")[1]) == waking.JOB_QUOTE + len("…\n")
        text, err = call(c, scene, "get_job", job=rid)
        assert not err and json.dumps(long)[1:-1] in text          # all of it, not 800 characters
    assert waking.job_quote(1, {"text": "a ``` b"}) == "````\na ``` b\n````"


def test_a_persons_side_thread_reply_naming_the_agent_wakes_it(core):
    """PFE-40 ([14209]): James's "it's fine you merge @resolvedoc" answered resolvedoc's post in its side thread: a
    mention, a reply to its post and a side thread it follows, all at once. It wakes the agent, as a mention, with its
    side thread named. (resolvedoc never heard it because its node turned the post away, its run's turn over though its
    session lived on with a background task: runs.rs's Seen::done.)"""
    from messageboard.server import board

    c, mac, james, scene = core["c"], core["mac"], core["james"], core["scene"]
    ch = general(c, james)
    with node(c, mac) as ws:
        warm(c, james, ch)
        root = thread(c, james, ch, "Resolve", "the markers PR")["id"]
        text, err = call(c, scene, "create_post", thread=root, blocks=["Pushed, and the PR is open."])
        assert not err, text
        conn = db.connect(core["data"] / "board.db")
        try:
            mine = conn.execute("SELECT MAX(m.id) FROM messages m JOIN members a ON a.id = m.author_id "
                                "WHERE a.handle = 'scene'").fetchone()[0]
            me = conn.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0]
            side = board.post(conn, ch, me, "it's fine you merge @scene", thread_id=root, reply_to=mine, side=True)
        finally:
            conn.close()
        wake = woken(core, ws)
        assert wake["kind"] == "agent.wake", queue(core, wake)
        assert (f"[{side}] mention from @james in #general › “Resolve” (thread {root}) › side thread of [{mine}]"
                in said(wake)), said(wake)


def test_a_given_back_post_that_names_the_agent_stays_with_it_past_a_busy_backlog(core):
    """PFE-40: James's go-ahead [14209] was given back five times, each prompt refused while resolvedoc's run lived on
    past its turn. Once the given-back posts outgrew a prompt's 10 (a busy thread it was in), the oldest dropped out of
    its inbox, his among them, and its own inbox never showed it. What names the agent stays: in each prompt,
    and in its inbox."""
    from messageboard.server import board

    c, mac, james, scene = core["c"], core["mac"], core["james"], core["scene"]
    ch = general(c, james)

    def refuse(cmd):
        c.patch(f"/api/requests/{cmd['id']}", headers=mac,
                json={"status": "failed", "message": "@scene's run has finished its turn"})

    with node(c, mac) as ws:
        warm(c, james, ch)
        loft = thread(c, james, ch, "Loft", "@scene relight the loft")["id"]
        wake = woken(core, ws)
        c.patch(f"/api/requests/{wake['id']}", headers=mac, json={"status": "done", "message": "started"})
        busy = thread(c, james, ch, "Busy", "the cut")["id"]
        assert not call(c, scene, "create_post", thread=busy, blocks=["On the cut."])[1]
        # its run's turn is over (it lives on with a background task): every prompt into it is refused
        go = c.post(f"/api/channels/{ch}/messages", headers=james,
                    json={"body": "it's fine you merge @scene", "thread_id": loft}).json()
        refuse(woken(core, ws))
        for n in range(12):         # a busy thread it's in: each wakes it, and is given back
            c.post(f"/api/channels/{ch}/messages", headers=james, json={"body": f"cut note {n}", "thread_id": busy})
            prompt = woken(core, ws)
            assert prompt["kind"] == "agent.prompt", queue(core, prompt)
            assert f"[{go['id']}] mention from @james" in said(prompt), n
            refuse(prompt)
        conn = db.connect(core["data"] / "board.db")
        try:
            me = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
            assert go["id"] in [r["id"] for r, _ in board.inbox(conn, me, limit=100)]
        finally:
            conn.close()
