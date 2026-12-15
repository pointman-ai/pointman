"""ListEvents' channel.status and channel.present payloads answer the same on both cores (MB-1071): with
MB_TEST_CORE=rust, a page of them is the Rust core's (status.rs) and is checked against Python's for the same
request on the same database. Each face's `until` is left out: it counts from when each core read it."""

import pytest

from messageboard.server import board, db, names, thread_status
from tests.test_rust_attention import same
from tests.test_server import make_token
from tests.test_thread_status import age, first_post, new_channel, post, run
from tests.test_board import env  # noqa: F401  (a fixture)

W = "/v1/workspaces/ws_1"
KINDS = ("channelStatus", "channelPresent")
# the kinds these tests make that aren't status or presence, left out so the page is only those two
OTHERS = "&".join(f"skip={k}" for k in ("channel_members", "post_created", "item_created", "item_updated",
                                         "run_updated", "member_updated", "agent_updated", "project_updated"))


def page(c, who, after: str) -> list[dict]:
    """The status and presence events after `after`, as both cores give them, without each face's `until`."""
    def cut(body):
        out = [e for e in body.get("events", []) if any(k in e for k in KINDS)]
        for e in out:
            for face in e.get("channelPresent", {}).get("present", []):
                face.pop("until", None)
        return out

    got = same(c, who, f"{W}/events?after={after}&limit=500&{OTHERS}", cut)
    return cut(got)


def agents(env, conn, *handles) -> dict[str, int]:
    for h in handles:
        make_token(env["data"], h, "member", "agent")
    return dict(conn.execute("SELECT handle, id FROM members").fetchall())


@pytest.mark.both_cores
def test_status_lines_on_both_cores(env):  # noqa: F811
    from messageboard.server import projects

    c, james = env["client"], env["james"]
    conn = db.connect(env["data"] / "board.db")
    root = new_channel(c, james, "Loft", "@scene relight the loft")
    elsewhere = new_channel(c, james, "Projects UI", "the design side")
    ids = agents(env, conn, "rig", "late", "lead", "kid", "nodeless", "owner", "gantt")
    after = c.get(f"{W}/events", headers=james).json()["next"]["id"]
    # working, with an agent's reasoning cut to a short line; quiet, with the time it promised
    run(conn, ids["scene"], root, activity="Porting the status lines of a channel into the Rust core, then (wiring "
                                           "them: into events)\nand more reasoning")
    post(conn, ids["editor"], root, "Grading, about 1h.", expect="1h")
    run(conn, ids["editor"], root, activity="grading", ago=20 * 60)
    post(conn, ids["rig"], root, "Asked james for the plates.", waiting_on=["@james"])          # waiting
    age(conn, post(conn, ids["late"], root, "Back in 1h.", expect="1h"), 75 * 60)              # overdue
    conn.execute("UPDATE members SET spawned_by = ? WHERE id = ?", (ids["lead"], ids["kid"]))
    post(conn, ids["lead"], root, "@kid build the rig.")
    run(conn, ids["kid"], root, activity="building")                                          # lead waits on kid
    run(conn, ids["nodeless"], root)                                                          # offline
    conn.execute(f"UPDATE members SET wake_machine_id = {names.machine_number(conn, 'studio')} WHERE id = ?",
                 (ids["nodeless"],))
    conn.execute("INSERT INTO agents (name, last_seen) VALUES ('studio', ?)", (db.now() - 600,))
    # an open task's channel: its owner waiting on a helper at work in another channel
    conn.execute("UPDATE members SET spawned_by = ? WHERE id = ?", (ids["owner"], ids["gantt"]))
    with db.transaction(conn):
        project = projects.create(conn, 1, ids["james"], level="project", title="Board", key="MB")
        task = projects.create(conn, 1, ids["james"], level="task", title="Gantt view", parent_id=project)
    conn.execute("UPDATE items SET owner_id = ?, channel_id = ? WHERE id = ?", (ids["owner"], root, task))
    run(conn, ids["gantt"], elsewhere, activity="running the iPad UI tests")
    assert thread_status.refresh(conn) >= 1
    conn.close()
    events = [e for e in page(c, james, after) if "channelStatus" in e and e["channel"]["id"] == f"ch_{root}"]
    lines = {x["member"]["id"]: x for x in events[-1]["channelStatus"]["status"]}
    states = {h: lines[f"mem_{ids[h]}"]["state"][6:] for h in
              ("scene", "editor", "rig", "late", "lead", "kid", "nodeless", "owner", "gantt")}
    assert states == {"scene": "WORKING", "editor": "QUIET", "rig": "WAITING", "late": "OVERDUE", "lead": "WAITING",
                      "kid": "WORKING", "nodeless": "OFFLINE", "owner": "WAITING", "gantt": "WORKING"}
    assert lines[f"mem_{ids['scene']}"]["doing"] == "Porting the status lines of a channel into the Rust core…"
    assert lines[f"mem_{ids['gantt']}"]["channel"] == {"id": f"ch_{elsewhere}"} and lines[f"mem_{ids['editor']}"]["expectBy"]


@pytest.mark.both_cores
def test_whos_present_on_both_cores(env):  # noqa: F811
    c, james = env["client"], env["james"]
    conn = db.connect(env["data"] / "board.db")
    root = new_channel(c, james, "Loft", "@scene relight the loft")
    elsewhere = new_channel(c, james, "Elsewhere", "another")
    ids = agents(env, conn, "reader", "w1", "w2", "w3", "w4", "shut", "busy")
    after = c.get(f"{W}/events", headers=james).json()["next"]["id"]
    run(conn, ids["scene"], root, activity="")                         # active, working (and "working" as its doing)
    board.in_channel(conn, ids["reader"], root, "reading the brief")   # active, seen just now
    board.in_channel(conn, ids["w4"], root, "reading")                 # seen 5 min ago, session open: watching
    conn.execute("UPDATE channel_presence SET seen_at = seen_at - 300 WHERE member_id = ?", (ids["w4"],))
    # members watching, listed by id: two with an open session, one seen lately without one, one busy elsewhere
    for h in ("w3", "w1", "w2", "shut", "busy"):
        conn.execute("INSERT INTO channel_members (channel_id, member_id, joined_at) VALUES (?, ?, ?)",
                     (root, ids[h], db.now()))
    conn.execute("UPDATE members SET session_id = 'sw1', session_status = 'idle' WHERE id = ?", (ids["w1"],))
    conn.execute("UPDATE members SET session_id = 'sw4', session_status = 'busy' WHERE id = ?", (ids["w4"],))
    conn.execute("UPDATE members SET session_id = NULL, last_seen = ? WHERE id = ?", (db.now() - 60, ids["w2"]))
    conn.execute("UPDATE members SET session_id = 'sw3', session_status = 'waiting' WHERE id = ?", (ids["w3"],))
    conn.execute("UPDATE members SET session_id = 'sshut', session_status = 'closed' WHERE id = ?", (ids["shut"],))
    conn.execute("UPDATE members SET session_id = 'sbusy', session_status = 'closed' WHERE id = ?", (ids["busy"],))
    run(conn, ids["busy"], elsewhere)
    board.in_channel(conn, ids["reader"], root, "reading the cut")     # a channel.present now, with all of them
    conn.close()
    events = [e for e in page(c, james, after) if "channelPresent" in e and e["channel"]["id"] == f"ch_{root}"]
    faces = [(f["member"]["id"], f["state"][6:], f.get("doing"), f.get("working", False))
             for f in events[-1]["channelPresent"]["present"]]
    watching = sorted(ids[h] for h in ("w1", "w2", "w3", "w4", "busy"))
    assert faces[:2] == [(f"mem_{ids['scene']}", "ACTIVE", "working", True),
                         (f"mem_{ids['reader']}", "ACTIVE", "reading the cut", False)]
    assert faces[2:] == [(f"mem_{m}", "WATCHING", "watching", False) for m in watching]


@pytest.mark.both_cores
def test_waiting_overdue_and_helper_lines_carry_their_post_on_both_cores(env):  # noqa: F811
    c, james = env["client"], env["james"]
    conn = db.connect(env["data"] / "board.db")
    root = new_channel(c, james, "Loft", "@scene relight the loft")
    ids = agents(env, conn, "rig", "late", "lead", "kid")
    after = c.get(f"{W}/events", headers=james).json()["next"]["id"]
    waits = post(conn, ids["rig"], root, "Asked james for the plates.", waiting_on=["@james"])
    promised = post(conn, ids["late"], root, "Back in 1h.", expect="1h")
    age(conn, promised, 75 * 60)
    conn.execute("UPDATE members SET spawned_by = ? WHERE id = ?", (ids["lead"], ids["kid"]))
    post(conn, ids["lead"], root, "@kid build the rig.")
    newest = post(conn, ids["lead"], root, "Kid is on it.")
    run(conn, ids["kid"], root, activity="building")
    assert thread_status.refresh(conn) >= 1
    conn.close()
    events = [e for e in page(c, james, after) if "channelStatus" in e and e["channel"]["id"] == f"ch_{root}"]
    lines = {x["member"]["id"]: x for x in events[-1]["channelStatus"]["status"]}
    assert lines[f"mem_{ids['rig']}"]["post"] == {"id": f"post_{waits}"}
    assert lines[f"mem_{ids['late']}"]["state"] == "STATE_OVERDUE" and lines[f"mem_{ids['late']}"]["post"] == {"id": f"post_{promised}"}
    assert lines[f"mem_{ids['lead']}"]["post"] == {"id": f"post_{newest}"}
    assert "post" not in lines[f"mem_{ids['kid']}"]
