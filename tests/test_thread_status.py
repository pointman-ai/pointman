"""A channel's status (thread_status.py, MB-101 and MB-102; James, thread 2484 [2575]): working, quiet,
waiting, overdue and offline lines from runs, posts' `expect` and `waiting_on`, helpers and nodes; core's
clock makes channel.status events and reminds an agent once its promised time has passed."""

import pytest

from messageboard.server import board, db, names, thread_status
from tests.test_board import call, env, num  # noqa: F401  (env is a fixture)
from tests.test_server import make_token


def new_channel(c, who, name, text) -> int:
    """A channel (CreateChannel's) with that first post: its number."""
    r = c.post("/v1/workspaces/ws_1/channels", json={"name": name, "blocks": [{"text": {"markdown": text}}]},
               headers=who)
    assert r.status_code == 201, r.text
    return num(r.json()["channel"]["id"])


def setup(env):
    """The board, and `root`: a channel named Loft, its first post james's "@scene relight the loft"."""
    c, james = env["client"], env["james"]
    conn = db.connect(env["data"] / "board.db")
    ids = dict(conn.execute("SELECT handle, id FROM members").fetchall())
    return c, james, conn, ids, new_channel(c, james, "Loft", "@scene relight the loft")


def first_post(conn, channel: int) -> int:
    return conn.execute("SELECT MIN(id) FROM messages WHERE channel_id = ?", (channel,)).fetchone()[0]


def thread(c, james, root):
    """GetChannel's status lines, with each one's member and whom it waits on by handle (from the members it links)."""
    got = c.get(f"/v1/workspaces/ws_1/channels/ch_{root}", headers=james).json()
    handles = {m["id"]: m["handle"] for m in got.get("linked", {}).get("members", [])}
    return [{**line, "member": handles[line["member"]["id"]],
             "waitingOn": [handles[w["id"]] for w in line.get("waitingOn", [])]} for line in got.get("status", [])]


def run(conn, member, root, *, activity="running UI tests", ago=0):
    """A run going on in channel `root`, woken by its first post."""
    t = db.now() - ago
    return conn.execute("""INSERT INTO agent_runs (member_id, channel_id, trigger_message_id, status, started_at,
                           activity, activity_at) VALUES (?, ?, ?, 'running', ?, ?, ?) RETURNING id""",
                        (member, root, first_post(conn, root), t, activity, t)).fetchone()[0]


def post(conn, member, root, text, **promise):
    """A post in channel `root`, with its promise."""
    mid = board.post(conn, root, member, text)
    thread_status.promise(conn, mid, **{"expect": None, "waiting_on": None, **promise})
    return mid


def age(conn, mid, seconds):
    """A post made `seconds` earlier, its promise too."""
    meta = db.loads(board.message(conn, mid)["meta"], {}) or {}
    if "expect_by" in meta:
        meta["expect_by"] -= seconds
    conn.execute("UPDATE messages SET created_at = created_at - ?, meta = ? WHERE id = ?",
                 (seconds, db.dumps(meta), mid))


def test_nothing_going_on_is_empty(env):
    c, james, conn, ids, root = setup(env)
    assert thread(c, james, root) == []


def test_a_run_is_working_then_quiet(env):
    c, james, conn, ids, root = setup(env)
    rid = run(conn, ids["scene"], root)
    line = thread(c, james, root)[0]
    assert line["member"] == "scene" and line["state"] == "STATE_WORKING"
    assert line["doing"] == "running UI tests" and line["run"] == {"id": f"run_{rid}"}
    conn.execute("UPDATE agent_runs SET activity_at = activity_at - 20 * 60 WHERE id = ?", (rid,))
    assert thread(c, james, root)[0]["state"] == "STATE_QUIET"    # nothing for 15 min: maybe stuck


def test_waiting_on_someone_until_they_post(env):
    c, james, conn, ids, root = setup(env)
    post(conn, ids["scene"], root, "Asked editor for the cut; back once it's in.", waiting_on=["@editor"])
    line = thread(c, james, root)[0]
    assert line["state"] == "STATE_WAITING" and line["waitingOn"] == ["editor"]
    post(conn, ids["editor"], root, "Cut v8 is up.")
    assert thread(c, james, root) == []


def test_a_spawner_waits_on_its_helpers_runs(env):
    c, james, conn, ids, root = setup(env)
    make_token(env["data"], "gantt", "member", "agent")
    gantt = conn.execute("SELECT id FROM members WHERE handle = 'gantt'").fetchone()[0]
    conn.execute("UPDATE members SET spawned_by = ? WHERE id = ?", (ids["scene"], gantt))
    post(conn, ids["scene"], root, "@gantt build the timeline; mention me when it's done.")
    run(conn, gantt, root, activity="writing GanttChart.swift")
    lines = {x["member"]: x for x in thread(c, james, root)}
    assert lines["gantt"]["state"] == "STATE_WORKING"
    assert lines["scene"]["state"] == "STATE_WAITING" and lines["scene"]["waitingOn"] == ["gantt"]


def test_an_overdue_promise_gets_one_reminder(env):
    c, james, conn, ids, root = setup(env)
    mid = post(conn, ids["scene"], root, "On it: relighting, about 1h.", expect="1h")
    assert thread(c, james, root) == []                  # promised, not due: nothing to show
    age(conn, mid, 75 * 60)
    line = thread(c, james, root)[0]
    assert line["state"] == "STATE_OVERDUE" and line["expectBy"]
    made = thread_status.remind(conn)
    reminder = board.message(conn, made[0])
    assert len(made) == 1 and "@scene" in reminder["body"] and "within 1h" in reminder["body"]
    assert conn.execute("SELECT handle FROM members WHERE id = ?", (reminder["author_id"],)).fetchone()[0] == "board"
    # in @board's DM with the agent, linking the channel and the promise; nothing new in the channel (MB-795)
    dm = board.channel(conn, reminder["channel_id"])
    assert dm["kind"] == "dm" and {m["handle"] for m in board.members_of(conn, dm["id"])} == {"board", "scene"}
    assert f"pointman://channel/{root}?post={mid}" in reminder["body"] and "“Loft”" in reminder["body"]
    assert db.loads(reminder["meta"])["reminder"] == {"channel": root, "post": mid, "in_thread": None}  # the channel
    assert not conn.execute("SELECT 1 FROM messages WHERE channel_id = ? AND author_id = ?",
                            (root, reminder["author_id"])).fetchone()
    assert thread_status.remind(conn) == []              # once per promise
    post(conn, ids["scene"], root, "Render's at 80%, 20 more min.", expect="20m")
    assert thread(c, james, root) == []


def test_a_promise_in_a_thread_reply_to_a_person_isnt_in_their_inbox(env):
    """Agents answer a person in the thread of their post, so the person follows it: the reminder stays out of it,
    and so out of their Inbox (cairn, 2800 [31084])."""
    c, james, conn, ids, root = setup(env)
    top = board.post(conn, root, ids["james"], "@scene the loft looks flat")
    mid = board.post(conn, root, ids["scene"], "On it, about 1h.", in_thread=top, reply_to=top)
    thread_status.promise(conn, mid, expect="1h", waiting_on=None)
    age(conn, mid, 75 * 60)
    reminder = board.message(conn, thread_status.remind(conn)[0])
    assert reminder["in_thread"] is None and reminder["reply_to"] is None
    assert board.channel(conn, reminder["channel_id"])["kind"] == "dm"
    assert db.loads(reminder["meta"])["reminder"] == {"channel": root, "post": mid, "in_thread": top}  # answered there
    assert f"pointman://channel/{root}?thread={top}&post={mid}" in reminder["body"]
    assert not conn.execute("SELECT 1 FROM messages WHERE in_thread = ? AND author_id = ?",
                            (top, reminder["author_id"])).fetchone()


def test_a_despawned_agent_isnt_reminded(env):
    """Its work is handed back or done: a ⏰ for it would wake nothing and only fill the channel (MB-795)."""
    c, james, conn, ids, root = setup(env)
    mid = post(conn, ids["scene"], root, "On it: relighting, about 1h.", expect="1h")
    age(conn, mid, 75 * 60)
    conn.execute("UPDATE members SET despawned_at = ? WHERE id = ?", (db.now(), ids["scene"]))
    assert thread_status.remind(conn) == []


def test_an_agent_out_of_usage_isnt_reminded_until_its_limit_resets(env):
    """thread 11406: a ⏰ to an agent whose account is out of usage only wakes a run that fails at once (unheard.py
    has it out of usage until its limit resets): it's reminded once the limit has reset."""
    c, james, conn, ids, root = setup(env)
    mid = post(conn, ids["scene"], root, "On it: relighting, about 1h.", expect="1h")
    age(conn, mid, 75 * 60)
    conn.execute("INSERT INTO agent_limits (member_id, harness, resets_at, message, at) VALUES (?, 'claude', ?, '', ?)",
                 (ids["scene"], db.now() + 3600, db.now()))
    assert thread_status.remind(conn) == []
    conn.execute("UPDATE agent_limits SET resets_at = ?", (db.now() - 1,))
    assert len(thread_status.remind(conn)) == 1


def lead_and_helper(env):
    """scene, a lead that spawned gantt, which is at work in Loft: (c, james, conn, ids, root, the lead's post)."""
    c, james, conn, ids, root = setup(env)
    make_token(env["data"], "gantt", "member", "agent")
    gantt = conn.execute("SELECT id FROM members WHERE handle = 'gantt'").fetchone()[0]
    conn.execute("UPDATE members SET spawned_by = ? WHERE id = ?", (ids["scene"], gantt))
    mid = post(conn, ids["scene"], root, "/spawn gantt claude\nBuild the timeline; mention me when it's done.")
    ids["gantt"] = gantt
    return c, james, conn, ids, root, mid, run(conn, gantt, root, activity="writing GanttChart.swift")


def test_a_lead_whose_helpers_are_at_work_is_nudged_for_a_status_every_30_min(env):
    """MB-1126 (James, 649 [100382]): a lead that goes quiet while its helpers work is asked for a status in the
    channel, in @board's DM as any reminder (MB-795); the helpers aren't @mentioned, which would wake them."""
    c, james, conn, ids, root, mid, _ = lead_and_helper(env)
    assert thread_status.remind(conn) == []              # it just posted
    age(conn, mid, 31 * 60)
    made = thread_status.remind(conn)
    reminder = board.message(conn, made[0])
    assert len(made) == 1 and "@scene" in reminder["body"] and "(gantt)" in reminder["body"]
    assert "@gantt" not in reminder["body"] and "31 min ago" in reminder["body"]
    assert board.channel(conn, reminder["channel_id"])["kind"] == "dm"
    assert db.loads(reminder["meta"])["reminder"] == {"channel": root, "post": mid, "in_thread": None}
    assert thread_status.remind(conn) == []              # once per post: a lead that doesn't answer is stuck, not nudged
    status_post = post(conn, ids["scene"], root, "Timeline: 2 of 3 views done, next update in 30 min.")
    age(conn, status_post, 10 * 60)
    assert thread_status.remind(conn) == []              # its status starts the clock again
    age(conn, status_post, 25 * 60)
    assert len(thread_status.remind(conn)) == 1


def test_a_leads_own_expect_sets_when_its_status_is_due(env):
    c, james, conn, ids, root, _, _ = lead_and_helper(env)
    mid = post(conn, ids["scene"], root, "gantt is on the timeline; I report in 1h.", expect="1h")
    age(conn, mid, 45 * 60)
    assert thread_status.remind(conn) == []
    age(conn, mid, 20 * 60)
    assert "your helpers (gantt)" in board.message(conn, thread_status.remind(conn)[0])["body"]


def test_a_lead_isnt_nudged_once_its_helpers_stop_or_while_it_works(env):
    """Its helpers' @mentions wake it with their results; a lead with a run going is at work already."""
    c, james, conn, ids, root, mid, helper_run = lead_and_helper(env)
    age(conn, mid, 40 * 60)
    lead_run = run(conn, ids["scene"], root, activity="reviewing the timeline")
    assert thread_status.remind(conn) == []
    conn.execute("UPDATE agent_runs SET status = 'done' WHERE id = ?", (lead_run,))
    conn.execute("UPDATE agent_runs SET status = 'done' WHERE id = ?", (helper_run,))
    assert thread_status.remind(conn) == []


def test_a_run_going_or_a_helper_at_work_isnt_overdue(env):
    c, james, conn, ids, root = setup(env)
    mid = post(conn, ids["scene"], root, "On it, about 30 min.", expect="30m")
    age(conn, mid, 60 * 60)
    run(conn, ids["scene"], root)
    assert thread(c, james, root)[0]["state"] == "STATE_WORKING"
    assert thread_status.remind(conn) == []


def test_offline_when_the_agents_node_is_gone(env):
    c, james, conn, ids, root = setup(env)
    run(conn, ids["scene"], root)
    conn.execute(f"UPDATE members SET wake_machine_id = {names.machine_number(conn, 'studio')} WHERE id = ?", (ids["scene"],))
    conn.execute("INSERT INTO agents (name, last_seen) VALUES ('studio', ?)", (db.now() - 600,))
    line = thread(c, james, root)[0]
    assert line["state"] == "STATE_OFFLINE"


def test_an_items_channel_shows_its_people_at_work_elsewhere(env):
    """James, 2484 [2706]: gantt was building MB-81 in 2141, where loupe spawned it, and MB-81's own thread
    showed nothing. An open item's channel shows its owner waiting on its helper, and the helper at work,
    with the channel it's in."""
    from messageboard.server import projects

    c, james, conn, ids, root = setup(env)
    elsewhere = new_channel(c, james, "Projects UI", "the design side")
    make_token(env["data"], "gantt", "member", "agent")
    ids = dict(conn.execute("SELECT handle, id FROM members").fetchall())
    conn.execute("UPDATE members SET spawned_by = ? WHERE id = ?", (ids["scene"], ids["gantt"]))
    with db.transaction(conn):
        project = projects.create(conn, 1, ids["james"], level="project", title="Board", key="MB")
        task = projects.create(conn, 1, ids["james"], level="task", title="Gantt view", parent_id=project)
    conn.execute("UPDATE items SET owner_id = ?, channel_id = ? WHERE id = ?", (ids["scene"], root, task))
    run(conn, ids["gantt"], elsewhere, activity="running the iPad UI tests")
    lines = {x["member"]: x for x in thread(c, james, root)}
    assert lines["scene"]["state"] == "STATE_WAITING" and lines["scene"]["waitingOn"] == ["gantt"]
    assert lines["gantt"]["state"] == "STATE_WORKING" and lines["gantt"]["doing"] == "running the iPad UI tests"
    assert lines["gantt"]["channel"] == {"id": f"ch_{elsewhere}"}      # where it's at work
    assert thread_status.refresh(conn) >= 1                                # the clock watches the item's channel
    conn.execute("UPDATE items SET category = 'done' WHERE id = ?", (task,))
    assert thread(c, james, root) == []                                   # done: nothing to show


def test_the_clock_says_when_a_channels_status_changes(env):
    c, james, conn, ids, root = setup(env)
    after = c.get("/v1/workspaces/ws_1/events", headers=james).json()["next"]["id"]
    rid = run(conn, ids["scene"], root)
    assert thread_status.refresh(conn) == 1 and thread_status.refresh(conn) == 0      # unchanged: no event
    conn.execute("UPDATE agent_runs SET status = 'done', finished_at = ? WHERE id = ?", (db.now(), rid))
    assert thread_status.refresh(conn) == 1                                           # back to nothing
    events = [e for e in c.get("/v1/workspaces/ws_1/events", params={"after": after}, headers=james).json()["events"]
              if "channelStatus" in e]
    # each event carries the status as it is when read, like channel.present: the run has finished now
    assert len(events) == 2 and events[0]["channel"] == {"id": f"ch_{root}"}
    assert events[1]["channelStatus"].get("status", []) == []


def test_agents_promise_through_create_post(env):
    c, james, conn, ids, root = setup(env)
    text, err = call(c, env["scene"], "create_post", channel=f"ch_{root}", blocks=["Handing the grade to editor."],
                     expect="45m", waiting_on=["@editor"])
    assert not err, text
    line = thread(c, james, root)[0]
    assert line["state"] == "STATE_WAITING" and line["expectBy"]
    posted = conn.execute("SELECT COUNT(*) FROM messages WHERE channel_id = ?", (root,)).fetchone()[0]
    text, err = call(c, env["scene"], "create_post", channel=f"ch_{root}", blocks=["x"], expect="soon")
    assert err and "expect: a duration, such as 45m" in text, text          # what a duration is, as before
    assert conn.execute("SELECT COUNT(*) FROM messages WHERE channel_id = ?", (root,)).fetchone()[0] == posted


@pytest.mark.parametrize("text,secs", [("45m", 2700), ("1h", 3600), ("1h30m", 5400), ("2 hours", 7200),
                                       ("90 min", 5400)])
def test_expect_takes_hours_and_minutes(text, secs):
    assert thread_status.seconds(text) == secs


@pytest.mark.parametrize("text", ["soon", "0m", "25h", "", "-5m"])
def test_expect_refuses_the_rest(text):
    with pytest.raises(board.BoardError):
        thread_status.seconds(text)


def test_a_stuck_or_offline_run_is_in_its_wakers_needs_you(env):
    """MB-102: a run your post woke that's done nothing for 30 min, or whose node is gone, is in your Needs
    you, with that post; it drops out once the run moves again or ends."""
    c, james, conn, ids, root = setup(env)

    def needs():
        return [(x["kind"], x["post"]["id"])
                for x in c.get("/v1/workspaces/ws_1/needsYou", headers=james).json().get("items", [])]

    rid = run(conn, ids["scene"], root)
    assert needs() == []
    conn.execute("UPDATE agent_runs SET activity_at = activity_at - 40 * 60 WHERE id = ?", (rid,))
    assert needs() == [("KIND_STUCK", f"post_{first_post(conn, root)}")]
    conn.execute("UPDATE agent_runs SET activity_at = ? WHERE id = ?", (db.now(), rid))    # it moved again
    assert needs() == []
    conn.execute(f"UPDATE members SET wake_machine_id = {names.machine_number(conn, 'studio')} WHERE id = ?", (ids["scene"],))
    conn.execute("INSERT INTO agents (name, last_seen) VALUES ('studio', ?)", (db.now() - 600,))
    assert needs() == [("KIND_OFFLINE", f"post_{first_post(conn, root)}")]
    conn.execute("UPDATE agent_runs SET status = 'done', finished_at = ? WHERE id = ?", (db.now(), rid))
    assert needs() == []


def test_a_line_shows_a_short_activity_not_an_agents_reasoning(env):
    """James, thread 1018 [2848]: the node reports a run's latest text as its activity, which can be the
    agent's reasoning. Faces and status lines show its first line, at most 60 characters."""
    c, james, conn, ids, root = setup(env)
    long = ("James's post ([2848], \"weird ui here\") is addressed to loupe and is about the Mac app's UI, "
            "which is loupe's area.\nThere's nothing for me in it.")
    run(conn, ids["scene"], root, activity=long)
    line = thread(c, james, root)[0]
    assert line["doing"].endswith("…") and len(line["doing"]) <= 60 and "\n" not in line["doing"]
    face = c.get(f"/v1/workspaces/ws_1/channels/ch_{root}", headers=james).json()["present"][0]
    assert face["doing"] == line["doing"]
    assert board.short_activity("Running xcodebuild test") == "Running xcodebuild test"

