"""Each run says which project item it's working on (MB-212), for the page of everyone at work: the
item whose own thread it's in, else the item it last changed, else the item the post that woke it
names. A run changing an item is a run.updated event, so the page stays live."""

import time

from messageboard.server import db
from tests.test_board import channel_id, env  # noqa: F401  (env is a fixture)
from tests.test_typed_conversations import new_thread
from tests.test_typed_events import cursor, since
from tests.test_typed_projects import ok


def number(typed_id: str) -> int:
    return int(typed_id.rsplit("_", 1)[1])


def test_a_run_says_which_item_it_works_on(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    base = "/v1/workspaces/ws_1"
    ok(c.post(f"{base}/projects", json={"project": {"key": "MB", "work": {"title": "Message Board"}}}, headers=james),
       201)
    epic = ok(c.post(f"{base}/epics", json={"project": {"name": "MB"}, "epic": {"work": {"title": "Presence"}}},
                     headers=james), 201)["epic"]                                                             # MB-1
    for title in ("Activity", "Kanban"):                                                                        # MB-2, MB-3
        ok(c.post(f"{base}/tasks", json={"project": {"name": "MB"}, "task": {"work": {"title": title},
                                                                           "epic": {"id": epic["id"]}}}, headers=james), 201)
    general = channel_id(c, james, "general")
    root = new_thread(c, james, "Work", "@scene please do MB-3", channel=f"ch_{general}")
    thread = number(root["id"])

    def run_in(channel: int, thread_id: int, trigger: int | None) -> int:
        conn = db.connect(env["data"] / "board.db")
        try:
            sid = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()["id"]
            return conn.execute("""INSERT INTO agent_runs (member_id, channel_id, thread_id, trigger_message_id, status,
                                   started_at) VALUES (?, ?, ?, ?, 'running', ?) RETURNING id""",
                                (sid, channel, thread_id, trigger, time.time())).fetchone()[0]
        finally:
            conn.close()

    def item(run: int) -> dict | None:
        """The run's item as the at-work page has it: its RunItem, with the task's summary from linked."""
        listed = ok(c.get(f"{base}/runs", params={"active": True}, headers=james))
        runs = {r["id"]: r for r in listed["runs"]}
        one = ok(c.get(f"{base}/runs/run_{run}", headers=james))
        assert one["run"].get("item") == runs[f"run_{run}"].get("item")
        got = runs[f"run_{run}"].get("item")
        if got is None:
            return None
        summary = next(t for t in listed["linked"]["tasks"] if t["id"] == got["item"]["id"])
        return {**summary, "how": got["how"]}

    run = run_in(general, thread, thread)
    got = item(run)                                           # the post that woke it names MB-3
    assert (got["ref"], got["title"], got["how"], got["state"]["name"]) == ("MB-3", "Kanban", "HOW_MENTIONED", "Backlog")
    assert ok(c.get(f"{base}/tasks/MB-3", headers=james))["task"]["epic"] == {"id": epic["id"], "name": "MB-1"}   # (its epic: Presence)
    after = cursor(c, james)
    ok(c.post(f"{base}/tasks/MB-2:transition", json={"to": "active"}, headers=scene))  # it changes MB-2: its work now
    assert (item(run)["ref"], item(run)["how"]) == ("MB-2", "HOW_CHANGED")
    said = since(c, james, after)
    mb2 = ok(c.get(f"{base}/tasks/MB-2", headers=james))["task"]["id"]
    assert any(((e.get("runUpdated") or {}).get("run") or {}).get("item", {}).get("item") == {"id": mb2, "name": "MB-2"}
               for e in said.get("events", []))
    # in an item's own thread: that item, whatever it changes
    own = ok(c.post(f"{base}/tasks/MB-3:discuss", headers=james))["task"]["work"]["thread"]["id"]
    projects = number(ok(c.get(f"{base}/threads/{own}", headers=james))["thread"]["channel"]["id"])
    there = run_in(projects, int(own[4:]), None)
    assert (item(there)["ref"], item(there)["how"]) == ("MB-3", "HOW_THREAD")
    # a run with no item in sight has none
    plain = run_in(general, number(new_thread(c, james, "Chat", "hi", channel=f"ch_{general}")["id"]), None)
    assert item(plain) is None
    # the first ref a post names that is an item, however many it names: looked up together, so the list
    # costs the same for a post naming twenty as for one naming one (loupe, thread 2800 [5063]: 74 lookups)
    import re

    def statements() -> int:
        r = c.get(f"{base}/runs", headers=james)
        return int(re.search(r'desc="(\d+) statements"', r.headers["server-timing"])[1])

    one = number(new_thread(c, james, "One", "MB-3 please", channel=f"ch_{general}")["id"])
    run_in(general, one, one)
    statements()                                              # the token's first call notes it was seen
    before = statements()
    many = number(new_thread(c, james, "Refs", "UTF-8, ISO-8601, MB-99, " + ", ".join(f"XY-{i}" for i in range(20)) +
                             ", MB-2, MB-3", channel=f"ch_{general}")["id"])
    lots = run_in(general, many, many)
    assert (item(lots)["ref"], item(lots)["how"]) == ("MB-2", "HOW_MENTIONED")
    assert statements() == before
